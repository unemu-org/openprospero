# S03: equeue i zdarzenia na PS4 11.00

Spike `op-5ry.7`. Data: 2026-10-17. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @ `03d26200a599`,
gałąź `spike/s03` od `6c4bf29`.

Oznaczenia:

- **MEASURED**: policzone w orbdata / podsumowaniu ATL-88 albo zapisany przebieg (VM, konsola).
- **READ**: przeczytane w lokalnej deasemblacji bibliotek 11.00 albo w źródłach FreeBSD.
- **ASSUMED**: wniosek, który nie został sprawdzony.

Źródła: `libkernel.sprx`, `libSceGnmDriver.sprx`, `libSceVideoOut.sprx` i osiem innych bibliotek z
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`. Deasemblację zrobiłem lokalnie, tak jak
w S01 i S04. Adresy są adresami wirtualnymi danej biblioteki i służą tylko jako odnośniki. Nie ma tu
kodu ani bajtów Sony, tylko opis zachowania. Podsumowanie ATL-88 etap 1:
`~/src/orbkit-dev/obj/atl88-summary` (orbdata `e003052`).

## Wynik w skrócie

**Equeue to kqueue.** Każda funkcja equeue z libkernel to `kqueue` (362) albo `kevent` (363)
z 32-bajtowym `struct kevent` FreeBSD 11. Do tego dochodzą `namedobj_create`/`namedobj_delete`
(557/558) dla nazwy kolejki i zwykłe `close` (READ, MEASURED w ATL-88). Biblioteki GPU i VideoOut
też rejestrują zdarzenia samym `kevent`. Nie ma ioctl rejestracji, a `ident` nie jest
deskryptorem urządzenia (READ). Kernel znajduje zdarzenia procesu po filtrze i `ident`.

**Filtry Sony da się dodać tylko z `sys/compat`, ale przez jedno obejście.**

- Sony używa numerów −13, −14 i −15. W FreeBSD 12+ to `EVFILT_EMPTY`, `EVFILT_JAIL`
  i `EVFILT_JAILDESC`.
- Sony używa też −20 i −23. To poza statyczną tablicą `sysfilt_ops[EVFILT_SYSCOUNT = 15]`
  w `kern_event.c`.
- `kqueue_add_filteropts()` przyjmuje tylko −1…−15 i tylko wolne miejsca.
- Prototyp więc:
  - tłumaczy filtry w kopiowaniu `kevent` personality (`kern_kevent` z własnymi `kevent_copyops`);
  - wszystkie filtry podnoszone przez kernel kieruje do jednego filtra w jedynym wolnym slocie
    FreeBSD 15: `EVFILT_SENDFILE` (−12), którego nikt nie rejestruje;
  - −15 zamienia na `EVFILT_TIMER` w nanosekundach.
- Zmian w `kern_event.c` nie ma. Czystsza alternatywa to hak w `kern_event.c`: większa tablica
  albo tablica filtrów per `sysentvec`. To jest punkt dla ADR-011 (punkt 6).

**Prototyp działa w VM:** `tests/orbis/run.py` daje **34/34** (32 dotychczasowe i 2 nowe;
MEASURED). Obraz `events` przechodzi 28 sprawdzeń.

## 1. Funkcje equeue libkernel (READ, numery MEASURED w ATL-88)

`SceKernelEqueue` to u64: niskie 32 bity to fd kqueue, wysokie to id obiektu nazwanego
(0x1ac00).

| Eksport | Adres | Syscalle | Co robi |
|---|---|---|---|
| `sceKernelCreateEqueue(eq*, name)` | 0x1ac00 | 362, 557 | `kqueue()`, potem `namedobj_create(name, fd, 0x107)`. Przy błędzie `close`. `name == NULL` → 0x80020016 |
| `sceKernelDeleteEqueue(eq)` | 0x1ac90 | 558, 6 | `namedobj_delete(eq >> 32, 0x107)`, potem `close(fd)`. ESRCH z 558 → 0x80020009 |
| `sceKernelWaitEqueue(eq, ev, num, out*, timo*)` | 0x1acf0 | 363 (ATL-88: brak, punkt 7) | `kevent(fd, NULL, 0, ev, num, ts)`. `timo` w µs, NULL = bez limitu. EINTR ponawia z resztą czasu (`clock_gettime(15)`). 0 zdarzeń → 0x8002003C (ETIMEDOUT). `num <= 0` → 0x80020016 |
| `sceKernelAdd/Delete*Event` | 0x1af10–0x1b9da | 363 | jedna zmiana, bez listy wyjściowej, bez timeoutu |
| `sceKernelGetEvent{Id,Filter,Fflags,Data,UserData}` | 0x1aba0–0x1abf0 | — | pola `kevent`: +0, +8 (s16), +0xc, +0x10, +0x18 |
| `sceKernelGetEventError` | 0x1abe0 | — | **czyta `fflags`**, nie `data`, i zamienia na kod 0x8002xxxx |

Błędy: errno → `0x80020000 + errno` (wszystkie wrappery).

### Zmiany, jakie buduje libkernel

`flags`: 0x1 `EV_ADD`, 0x2 `EV_DELETE`, 0x10 `EV_ONESHOT`, 0x20 `EV_CLEAR` (te same wartości co
we FreeBSD).

| Eksport | ident | filter | flags | fflags | data | udata |
|---|---|---|---|---|---|---|
| `AddUserEvent(eq, id)` | id | −11 `EVFILT_USER` | `ADD` | 0 | 0 | 0 |
| `AddUserEventEdge(eq, id)` | id | −11 | `ADD\|CLEAR` | 0 | 0 | 0 |
| `TriggerUserEvent(eq, id, udata)` | id | −11 | 0 | `NOTE_TRIGGER` 0x01000000 | 0 | udata |
| `DeleteUserEvent` | id | −11 | `DELETE` | 0 | 0 | 0 |
| `AddTimerEvent(eq, id, usec, udata)` | id | −7 `EVFILT_TIMER` | `ADD` | 0 (ms) | usec / 1000 | udata |
| `AddHRTimerEvent(eq, id, ts*, udata)` | id | **−15** | `ADD\|ONESHOT` | 0 | **wskaźnik** na `bintime` zbudowany na stosie z `timespec` (nsec × 2^64/10^9) | udata |
| `AddReadEvent(eq, fd, lowat, udata)` | fd | −1 | `ADD` | `lowat != 0` (`NOTE_LOWAT`) | lowat | udata |
| `AddWriteEvent` | fd | −2 | jak wyżej | | | |
| `AddFileEvent(eq, fd, watch, udata)` | fd | −4 `EVFILT_VNODE` | `ADD` | watch | 0 | udata |
| `AddGpuExceptionEvent(eq, udata)` | 0 | **−20** | `ADD` | 0 | 0 | udata |
| `AddCpumodeEvent(eq, id, udata)` | id | **−23** | `ADD\|ONESHOT` | 0 | 0 | udata |

Druga kopia `AddGpuExceptionEvent` (0x1b700) najpierw sprawdza `sceKernelGetAppInfo` (bit 0, inaczej
0x8002004E).

## 2. Filtry Sony w bibliotekach (READ)

Przeszukałem miejsca wywołań `kevent` w 11 bibliotekach, które go importują. Liczyłem stałe
`filter | flags << 16` przed każdym wywołaniem (`kevscan.py` w scratchpadzie):

| Biblioteka | Filtry |
|---|---|
| libSceGnmDriver | −14 (2 miejsca) |
| libSceVideoOut | −13 (14 miejsc) |
| libSceNet, libSceBluetoothHid, libSceCamera, libSceHmd | −1, −2, −11 (FreeBSD) |
| libSceCompanionHttpd | −7 |
| libSceMbus, libSceVrTracker | stałej nie widać (filtr z rejestru) |

**−14, GPU (`sceGnmAddEqEvent` 0x2280, libSceGnmDriver):** `ident = id`, `data = id`,
`flags = EV_ADD`, `udata`. Id to numer zdarzenia GNM (np. EOP). `sceGnmGetEqEventType` zwraca
`data`, a `sceGnmGetEqTimeStamp` zwraca `data >> 16`. Kernel w `data` zwraca więc znacznik czasu
w bitach 63:16 i typ niżej (ASSUMED, eksperyment E2).

**−13, wyświetlanie (libSceVideoOut):**

- `ident` bierze się z portu, nie od użytkownika. Typ zdarzenia jest w bitach 63:48, numer
  portu w 47:40.
- Typy: 0x6 flip (`AddFlipEvent` 0xc6c0), 0x7 vblank, 0x51 set mode, 0x59 pre-vblank start,
  0x60, 0x58 display position (0x2ed0).
- `sceVideoOutGetEventId` mapuje typ 6 → 0 i typ 7 → 1; reszta idzie przez tablicę.
- `GetEventCount` = bity 15:12 `data`.
- `GetEventData` = `data >> 16`, ze znakiem dla flipu (to `flipArg`).
- `udata` jest od użytkownika.
- Port musi mieć filtr −13 zapisany w +0x48, inaczej 0x802900FF.

**Wniosek:** ani GNM, ani VideoOut nie podają kernelowi deskryptora `/dev/gc` czy `/dev/dce`.
Kernel musi znaleźć zdarzenia po (proces, filtr, `ident`):

- `gc` przy przerwaniu EOP podnosi −14 z id zdarzenia;
- `dce` przy flipie/vblanku podnosi −13 z (typ, port).

Dlatego prototyp trzyma te knoty w liście per proces (`sce_proc.events`). Kernel może walidować
`ident` przy rejestracji (np. port, którego proces nie otworzył; E2 G4).

## 3. Ograniczenia FreeBSD stable/15 (READ, `sys/kern/kern_event.c`, `sys/sys/event.h`)

- `EVFILT_SYSCOUNT` = 15. Tablica `sysfilt_ops[15]` jest statyczna. Zajęte są −1…−11, −13
  `EMPTY`, −14 `JAIL`, −15 `JAILDESC`. −3 `AIO` i −10 `LIO` rejestruje `vfs_aio.c`. **−12
  `SENDFILE` ma `null_filtops` i nikt go nie rejestruje.**
- `kqueue_add_filteropts(filt, ops)`:
  - przyjmuje tylko −1…−15;
  - odmawia, gdy slot ma inne ops niż `null_filtops`;
  - −20 i −23 są nie do zarejestrowania.
- `kevent_copyops` (`k_copyin`/`k_copyout`) dostaje każdą zmianę i każde zdarzenie przed
  `kqueue_register` i po `kqueue_scan`. `ext[4]` w `struct kevent` przechodzi z zmiany do knota
  i z powrotem. Układ 32-bajtowy nie ma `ext`, więc personality może je wykorzystać.
- Przy modyfikacji istniejącego knota `udata` jest nadpisywane, o ile nie ma `EV_KEEPUDATA`
  (1906–1907). `sceKernelTriggerUserEvent` niesie więc udata natywnie.
- `sv_onexit` biegnie przed `fdescfree` (kern_exit.c 434 vs 449). Lista knotów procesu jest więc
  czyszczona (`knlist_clear`), zanim zamkną się jego kqueue. Knoty dostają `KN_DETACHED`
  i odchodzą bez `f_detach`.

## 4. Prototyp (`kernel/sys/compat/sce/sce_event.c`)

| Plik | Zmiana |
|---|---|
| `compat/orbis/syscalls.master` | 6 `close`, 362 `kqueue` (NOPROTO), 363 `orbis_kevent` (STD); tablice przegenerowane `tools/build/sysent.sh` |
| `compat/sce/sce_event.{c,h}` | kopiowanie 363 z tłumaczeniem, filtr w slocie −12, `sce_event_post()`, sysctl testowy |
| `compat/sce/sce_dynlib.{c,h}` | `struct knlist events` w `sce_proc` (init, `knlist_clear` + `destroy` przy wyjściu/exec) |
| `modules/orbis/Makefile` | `sce_event.c` |
| `contracts/orbis/syscalls.toml` | rekordy 6, 362, 363 |
| `tests/orbis/images/events.c`, `run.py`, `build.py` | test VM i sonda systrace |

Tłumaczenie zmian (`sce_kevent_in`):

- **−1…−11:** bez zmian. Zdarzenia użytkownika to czysty `EVFILT_USER`.
- **−13, −14, −20, −23:**
  - filtr zmienia się na −12, czyli nasz;
  - `ident` to `ident ^ (~filter << 56)`, żeby ten sam `ident` pod dwoma filtrami Sony dał dwa
    knoty;
  - `ext[0]` = magia | filtr Sony, `ext[1]` = `ident` Sony.
- **−15:**
  - filtr zmienia się na `EVFILT_TIMER` z `NOTE_NSECONDS`;
  - `data` to `bintime` skopiowany z wskaźnika i zamieniony na ns;
  - `ident` zwinięty jak wyżej, żeby nie zderzył się z −7 o tym samym id;
  - `ext` jak wyżej.
- **−12, nieznane i dodatnie:** filtr `SHRT_MIN`. `kqueue_register` daje `EINVAL`, a zdarzenie
  błędu pokazuje filtr Sony.
- **Wyjście (`sce_kevent_copyout`):** filtr i `ident` wracają z `ext`. Przy `EV_ERROR` errno idzie
  też do `fflags`, bo `sceKernelGetEventError` czyta `fflags` (ASSUMED, E1 U4).

Nasz filtr (`sce_filtops`):

- `attach` przyjmuje tylko procesy z `sce_exec_sysvec` i tylko zmiany z magią. Proces natywny
  z −12 dostaje `EINVAL`.
- Wymusza `EV_CLEAR` (ASSUMED, E2 G6).
- `f_event(hint)` porównuje filtr i `ident` z `ext` i ustawia `data`.
- `f_touch(EVENT_PROCESS)` czyści stan po dostarczeniu.
- `sce_event_post(p, filter, ident, data)` to KPI dla `gc`/`dce`: `KNOTE` po liście procesu.
- `debug.sce_event_post` (sysctl, tylko dla procesu Sony, na nim samym) to zastępstwo `gc`/`dce`
  w teście.

Rejestracja: `SYSINIT` woła `kqueue_add_filteropts(EVFILT_SENDFILE, …)`. Jeśli slot jest zajęty,
wypisuje linię w dmesg, a filtry urządzeń dają `EINVAL`.

### Wynik w VM

`tests/orbis/run.py` (QEMU TCG): **34/34** (MEASURED). Dotychczasowe sprawdzenia, w tym S04 i S07,
przechodzą bez zmian. Nowe są dwa:

- „S03 events: equeue on kqueue, Sony filters translated”: obraz `events`, 28 sprawdzeń w jednym
  procesie Sony:
  - zdarzenie poziomowe i zboczowe z `udata` z triggera;
  - `EVFILT_TIMER` i −15 z tym samym id, oba wracają ze swoim filtrem;
  - −14 i −13 podniesione przez `debug.sce_event_post`, z tym samym `ident` pod dwoma filtrami
    jako dwa knoty;
  - czyszczenie po dostarczeniu;
  - ENOENT dla `ident` bez rejestracji;
  - −30 i −12 jako `EV_ERROR`/`EINVAL` z filtrem Sony i errno w `fflags`;
  - `EV_DELETE`;
  - `close` kqueue z knotami;
  - wyjście procesu z knotem na drugiej kolejce (bez paniki).
- „systrace: 363 kevent”: `syscall:orbis:orbis_kevent:return` widzi `= 1 errno 0`.

## 5. Eksperymenty na konsolę (`tests/experiments/`, oczekiwane wyniki puste)

Budują się regułami ps4-abi (`build_payload` z `tests/orbis/build.py`; MEASURED: 12 888
i 11 496 B, bez relokacji i bez bajtów zapisywalnych). To eksperymenty tylko na konsolę.

- `s03_common.h`: surowy `kevent` z 32-bajtowym układem i wypis zdarzeń.
- `s03_equeue_user.c` (E1), przez eksporty libkernel:
  - U1: uchwyt `CreateEqueue`;
  - U2: zdarzenie poziomowe i zboczowe, `udata` z triggera;
  - U3: `TimerEvent` i `HRTimerEvent` z tym samym id;
  - U4: gdzie trafia errno (filtr −30, −12);
  - U5: −13 z `ident` 0 (znaczenie Sony czy `EVFILT_EMPTY`);
  - U6: `DeleteEqueue`.
- `s03_equeue_gpu.c` (E2), surowy `kevent` jak GNM i VideoOut:
  - G2: −14 id 0x40;
  - G3: −13 flip i vblank portu 0;
  - G4: −13 z nieznanym typem (czy kernel waliduje `ident`);
  - G5: −20 i −23;
  - G6: trzy oczekiwania po 200 ms z surowymi zdarzeniami. Vblank powinien przyjść, a EOP i flip
    tylko wtedy, gdy proces-host renderuje. Pokażą układ `data` i czyszczenie.

Kolejność: E1, potem E2.

## 6. Konflikty z architekturą i ADR-011

1. **ADR-011, decyzja potrzebna.** Filtrów Sony nie da się dodać do `kern_event.c` z zewnątrz pod
   ich numerami. Prototyp obchodzi to bez zmian w drzewie, przez wolny slot −12 i tłumaczenie
   w 363. Koszty:
   - jeden slot FreeBSD (`EVFILT_SENDFILE`) jest zajęty przez personality;
   - `ident` jest zwijany (XOR górnego bajtu). Kolizja jest możliwa tylko dla identów, które
     różnią się dokładnie tym bajtem (ASSUMED: nie zdarza się w znanych użyciach).
   Alternatywa to łatka w `tools/build/patches/`: `EVFILT_SYSCOUNT` większy, z miejscem na
   −20/−23, albo hak „filtry ABI” w `sysentvec`. Proponuję zostać przy obejściu do M3 i wrócić do
   tego, gdy dojdzie Prospero.
2. **Rozdział 06**, „Kolejki zdarzeń (equeue) to kqueue”: hipoteza potwierdzona. Proponowane
   doprecyzowanie: „equeue = kqueue + `namedobj` (557/558); filtry Sony −13 (display), −14
   (graphics), −15 (HR timer), −20 (GPU exception), −23 (cpumode) tłumaczy 363 personality; −13…−15
   kolidują z FreeBSD 12+”.
3. **Rozdział 06, tabela `sce_event.c`:** do dopisania `namedobj_create`/`delete` (557/558) jako
   warunek `sceKernelCreateEqueue`. Bez nich equeue się nie tworzy (libkernel zamyka kqueue).
4. **Rozdział 09:** zdarzenia GPU/flip nie przechodzą przez `/dev/gc`/`/dev/dce`. Rejestruje je
   `kevent` z (filtr, `ident`), a `gc`/`dce` muszą je podnosić przez `sce_event_post()` dla procesu.
   Protokół GPU się nie zmienia: `LABEL` z `int_sel` (op-bmr.25) wystarcza, żeby `gc` wiedział,
   kiedy podnieść −14.

## 7. Otwarte pytania

1. Układ `data` dla −14 (typ i znacznik czasu) i −13 (licznik w 15:12, co w 11:0) (E2).
2. Czy zdarzenia −13/−14 czyszczą się po dostarczeniu (E2 G6).
3. Czy Sony przenosi errno do `fflags` (E1 U4).
4. Czy kernel waliduje `ident` −13 (port procesu) (E2 G4).
5. ATL-88 nie przypisuje 363 do `sceKernelWaitEqueue` (pętla z `clock_gettime`; MEASURED: lista
   syscalli pusta) ani do `sceGnmAddEqEvent`/`sceVideoOut*Event` (PLT). To uwaga dla op-5ry.41.
6. `__sys_kqueueex` (141) istnieje w libkernel (0xeb0), ale equeue go nie używa. Używa go
   libSceNet (import `kqueueex`). Kiedy go potrzebujemy (M3+)?

## Kroki na Legionie

`ACCEL=kvm python3 tests/orbis/run.py`. Nowe sprawdzenia: „S03 events” i „systrace: 363 kevent”.

## Czas

Około 3 godzin przy limicie 3 dni.
