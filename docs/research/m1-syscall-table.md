# M1: tablica syscalli Orbis z ATL-88 (`op-5xv.2`) — projekt

Stan: **zaakceptowany i zaimplementowany** (decyzje w punkcie 9, wyniki implementacji w punkcie 10). Oznaczenia: **MEASURED** (zmierzone),
**READ** (przeczytane w źródle), **ASSUMED** (założone). Dane: orbdata `f35563c` (blokada
`contracts/orbdata.lock`), FreeBSD `03d26200a599` (`tools/pins`), tabela S06
(`docs/research/s06-syscalls-orbis.md`), generator `tools/contracts` z `op-5xv.1` (`23e57cd`).

## 1. Zakres: które numery dostają rekord

MEASURED:

- orbdata osiąga 385 numerów: stuby w 22 bibliotekach plus wywołania przez stuby.
- S06 klasyfikuje 369 numerów: 215 `freebsd`, 139 `sony`, 10 `adapter` i 5 `undecided` (417,
  421, 422, 423, 454).
- Różnice:
  - 26 (`ptrace`), 66 (`vfork`), 251 (`rfork`) i 421 (`getcontext`) są w S06, ale bez stubu w
    żadnym `kernel.json`. Każdy z nich ma eksport libkernel, który wykonuje dokładnie ten jeden
    numer (`core.json`: `ZtQi1QZANgc`, `9jJTRrWCWK0`, `bSDxEpGzmUE`, `dar03AOn+nM`).
  - 20 numerów ma stub, a nie ma ich w S06: 14, 132, 377, 384–389, 409–411, 415, 497, 498, 516,
    517, 589, 590, 597. Wszystkie to nieeksportowane stuby w `libkernel_devtoollog`; żaden eksport
    ich nie osiąga, a S06 brało numery osiągane przez eksporty i stuby libkernel.

**Propozycja (zatwierdzona):**

- Rekord dostaje każdy numer S06 z klasą `freebsd`, `adapter` albo `sony`: 364 rekordy (21
  istniejących plus 343 nowe, wszystkie nowe ze `status = "missing"`).
- 5 `undecided` nie dostaje rekordu, dopóki eksperymenty E1/E2 ich nie rozstrzygną; zostają
  `UNIMPL`. Raport pokazuje je jako „undecided (S06)”.
- 20 numerów tylko z `libkernel_devtoollog` nie dostaje rekordu. Raport pokazuje je jako
  „osiągane, bez klasy”. Gdy S06 albo nowy spike je sklasyfikuje, dostaną rekord.
- Numer bez stubu (26, 66, 251, 421) dostaje fakt eksportu (punkt 5); 421 i tak nie ma rekordu
  (`undecided`).

## 2. Co rekord robi z tablicą

- **Reguła (zatwierdzona):** wpis żywy (`NOPROTO`/`STD`) generuje tylko rekord ze `status` równym
  `partial` albo `implemented`. Rekord `missing` zostaje `UNIMPL`, czyli `ENOSYS` z linią
  diagnostyczną i sondą `orbis:::nosys`, jak numer bez rekordu.
- Uzasadnienie z rozdziału 03:
  - „Tablica personality zawiera dokładnie te numery, które są potrzebne; reszta zwraca `ENOSYS`
    z wpisem diagnostycznym”;
  - „Nie udajemy sukcesu dla nieznanego numeru”;
  - „Numer nie oznacza semantyki FreeBSD”: klasa `freebsd` z S06 opiera się na zgodnej nazwie i
    arności (MEASURED/READ), a nie na sprawdzonym zachowaniu.
  - Włączenie 215 implementacji FreeBSD naraz zmieniłoby zachowanie prawdziwego userspace Sony
    bez testu. Numer przechodzi na `partial`/`implemented` dopiero z testem (punkt 4).
- Pola: `proto` (dla `adapter`/`sony`), `test` i `overrides_freebsd` są wymagane tylko dla
  statusów żywych; dla `missing` są dozwolone, ale nieobowiązkowe. `check` sprawdza fakt każdego
  rekordu, także `missing`.

## 3. Wpisy `COMPATn` i `NOSTD`

### Których numerów to dotyczy (MEASURED przy pinie, parser poprawiony, punkt 7)

Wśród numerów S06 klasy `freebsd` FreeBSD pod pinem ma wpis inny niż `STD`:

| Typ wpisu FreeBSD | Numery (nazwa) |
|---|---|
| `COMPAT10` | 42 `pipe`, 434 `_umtx_lock`, 435 `_umtx_unlock` |
| `COMPAT11` | 188 `stat`, 189 `fstat`, 190 `lstat`, 196 `getdirentries`, 272 `getdents`, 395 `getfsstat`, 396 `statfs`, 397 `fstatfs`, 493 `fstatat` |
| `COMPAT12` | 482 `shm_open` |
| `COMPAT14` | 79 `getgroups`, 80 `setgroups` |
| `NOSTD` (moduł `sem`) | 400–408, 441 (`ksem_*`) |
| `NOSTD` (moduł `mqueuefs`) | 457–462 (`kmq_*`) |

Do tego 363 `kevent` (`COMPAT11`), ale to `adapter` z własnym prototypem, więc go nie dotyczy.

### Forma `COMPATn` (eksperyment, MEASURED)

Ręczny wpis 188 w kopii `syscalls.master` w świeżym katalogu tymczasowym, przepuszczony przez
`tools/build/sysent.sh`:

```
188	AUE_STAT	COMPAT11|NOPROTO {
		int stat(
		    _In_z_ const char *path,
		    _Out_ struct freebsd11_stat *ub
		);
	}
```

- `syscalls.conf` z `compat_set=""` (dziś): generator FreeBSD kończy się błędem Lua
  (`init_sysent.lua:139`), kod 1. Wpis `COMPATn` wymaga więc `compat_set="native"`.
- Z `compat_set="native"`: `orbis_sysent.c` dostaje
  `{ compat11(AS(freebsd11_stat_args),stat), .sy_auevent = AUE_STAT, … }` i makro
  `compat11(n, name)` → `freebsd11_##name` pod `#ifdef COMPAT_FREEBSD11`, a `nosys` w przeciwnym
  razie. `orbis_proto.h` nie deklaruje `freebsd11_stat_args` (`NOPROTO`); deklaracja pochodzi z
  `sys/sysproto.h`. Nazwa w `orbis_syscalls.c`: `"compat11.stat"`.
- Build kernela z tym wariantem (`tools/build/build.sh kernel` z katalogu worktree, potem
  przywrócony): przechodzi; `llvm-nm orbis.ko` pokazuje `U freebsd11_stat`, czyli moduł
  rozwiązuje wpis do implementacji FreeBSD 11. Kernel ma `T freebsd11_stat`, `freebsd10_pipe`,
  `freebsd10__umtx_lock`, `freebsd11_getdirentries`, `freebsd12_shm_open`, `freebsd14_getgroups`
  (MEASURED `llvm-nm`); GENERIC, które `OPENPROSPERO` dołącza, ma `COMPAT_FREEBSD10`, `11`, `12`,
  `14` (READ).
- Wykonanie (że wywołanie 188 z procesu Sony trafia do `freebsd11_stat`) nie jest jeszcze
  sprawdzone: to test pierwszego rekordu `COMPATn` przy implementacji (punkt 4).
- **Propozycja:**
  - `syscalls.conf`: `compat_set="native"`.
  - Rekord `freebsd` nad wpisem `COMPATn` generuje `<nr>\t<AUE>\tCOMPATn|NOPROTO { <prototyp
    FreeBSD> }`, z `NORETURN`, jeśli FreeBSD go ma, i bez `CAPENABLED`.
  - `check` sprawdza, że opcja `COMPAT_FREEBSDn` jest w konfiguracji kernela (`OPENPROSPERO`
    plus dołączony `GENERIC` pod pinem). Bez niej makro po cichu daje `nosys`, które omija
    `orbis_nosys` (bez linii i sondy).
  - `OPENPROSPERO` dziś wymienia jawnie tylko `COMPAT_FREEBSD11`; pozostałe trzy przychodzą z
    GENERIC. Czy dopisać je jawnie, decyduje właściciel rozdziału 02 (konfiguracja kernela),
    zgodnie z jego zasadą „opcje wymienione jawnie”.

### `NOSTD` (`ksem_*`, `kmq_*`)

READ:

- Natywnie te sloty są w `sysent` jako `lkmressys` z `SY_THR_ABSENT`. Moduł `sem`
  (`kern/uipc_sem.c`, `optional p1003_1b_semaphores`, nie w GENERIC) przy ładowaniu wpisuje swoje
  handlery przez `syscall_helper_register(ksem_syscalls, …)`, czyli do tablicy natywnej. Tablica
  `ksem_syscalls` jest `static`.
- **freebsd32:** tabela ma te same sloty jako `lkmressys`/`SY_THR_ABSENT`, a moduł `sem` rejestruje
  osobną listę `ksem32_syscalls` przez `syscall32_helper_register` (uipc_sem.c, sekcja
  `COMPAT_FREEBSD32`). Moduł zna tablicę freebsd32 z nazwy.
- **linux:** `linux_misc.c` wywołuje `sys_kmq_unlink` i `kern_kmq_*` bezpośrednio, a
  `MODULE_DEPEND(linux, mqueuefs, 1, 1, 1)` sprawia, że linker kld ładuje `mqueuefs` i
  rozwiązuje symbole między modułami.
- **Czy personality może odwołać się do sysent modułu:** do tablicy nie (jest `static` i
  rejestrowana tylko w tablicach natywnej i freebsd32). Do funkcji `sys_ksem_*` i `sys_kmq_*` tak,
  tak jak linux: przez `MODULE_DEPEND` i zwykłe symbole.

**Propozycja (do decyzji):**

- Rekordy `ksem`/`kmq` dostają nowe pole `requires_module = "sem"` / `"mqueuefs"`.
- Gdy rekord jest żywy, generator robi z niego zwykły wpis `NOPROTO` (bez `NOSTD`), a `check`
  wymaga `MODULE_DEPEND(orbis, <moduł>, 1, 1, 1)` w kodzie personality (wzór linux).
- Do decyzji wszystkie 16 rekordów zostaje `missing`, a generator odmawia żywego rekordu nad
  `NOSTD` (dzisiejsza lista dozwolonych flag).

## 4. Testy

- **Pole `test` dla przejścia `freebsd`:** test to program w `tests/orbis/` uruchamiany jako obraz
  Sony (plik ELF z `e_type` Sony, jak `tests/orbis/images/syscalls.c`). Wykonuje surowy
  `syscall(nr, …)` z procesu Orbis i sprawdza:
  - jedną ścieżkę udaną z wynikiem znanym z FreeBSD (np. `getpid` = pid z `getppid` rodzica,
    `dup` zwraca nowy deskryptor);
  - jedną ścieżkę błędu z errno FreeBSD (np. zły deskryptor → `EBADF`).
  - Dla `COMPATn` również układ starej struktury (np. rozmiar `freebsd11_stat`).
  - Sam fakt, że numer nie zwraca `ENOSYS`, nie wystarcza.
- **Postać pola:** ścieżka pliku testu jak dziś, z opcjonalną kotwicą `#<nazwa sprawdzenia>`
  (`tests/orbis/images/syscalls.c#getpid`). `check` sprawdza, że plik istnieje, a kotwica
  występuje w pliku jako nazwa sprawdzenia. Statusy żywe wymagają `test`.
- **`tests/orbis/run.py`:** dziś ma stałą listę sprawdzeń. Propozycja: obrazy testowe wypisują
  nazwę sprawdzenia, a `run.py` po przebiegu porównuje zbiór kotwic z rekordów żywych ze zbiorem
  sprawdzeń, które przeszły. Rekord żywy bez zaliczonego sprawdzenia to FAIL.
- **ATF (`op-5xv.5`):** ten sam klucz. `Kyuafile` w gościu generuje się z rekordów żywych (jedna
  pozycja na plik testu), a kotwice stają się nazwami przypadków ATF.
- **Raport pokrycia:** kolumny nr, nazwa, klasa, status, żywy w tablicy (tak/nie), rodzaj faktu
  (stub/eksport), typ wpisu FreeBSD (`STD`/`COMPATn`/`NOSTD`/brak), test. Sumy: żywe według klasy,
  `missing` według klasy, `undecided (S06)`, osiągane bez klasy (devtoollog), `COMPATn` i `NOSTD`
  oczekujące.

## 5. Fakty

MEASURED dla 369 numerów S06:

| Rodzaj faktu | Liczba | Uwagi |
|---|---|---|
| stub libkernel (`measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=…]`) | 296 | 454 ma dwa stuby (0x1690 eksportowany, 0x2ba0 wewnętrzny); selektor po adresie wybiera jeden |
| eksport libkernel z jednym numerem (`measured/ps4/libkernel/core.json#functions.<NID>`) | 73 | w tym 26, 66, 251, 421, które nie mają stubu nigdzie |
| stub tylko w `libkernel_devtoollog` | 0 | niepotrzebny |
| tylko `read:` | 0 | |

- Kolejność wyboru: stub libkernel (z NID, jeśli jest), inaczej eksport libkernel z dokładnie
  jednym numerem.
- **S06 a FreeBSD pod pinem (klasy `freebsd` i `adapter`):** nazwa wpisu FreeBSD równa się nazwie
  z kolumny „stable/15” S06 dla wszystkich numerów; 0 rozbieżności (po poprawce parsera).
- **S06 a orbdata (numery):** 4 numery S06 bez stubu (wyżej, mają fakt eksportu); 20 numerów
  orbdata bez klasy S06 (devtoollog). Rozbieżności klasy nie da się zmierzyć z orbdata: orbdata nie
  ma klas, a klasy S06 to decyzje S06.

## 6. Co się zmienia dla userspace Sony

- Według punktu 2 dodanie 343 rekordów `missing` nie zmienia wygenerowanej tablicy ani
  `orbis_*.c/h`: każdy z tych numerów był i zostaje `UNIMPL`. Przy implementacji to sprawdzenie:
  `syscalls.master` i wyjścia `sysent.sh` bajt w bajt jak przed (oczekiwane, do zmierzenia).
- Działają dalej dokładnie te same 21 numerów co dziś. Nowe numery zaczynają działać dopiero
  wtedy, gdy rekord przejdzie na `partial`/`implemented` z testem; każdy taki krok to osobna
  zmiana z własnym testem.
- **Istniejące 56 sprawdzeń `tests/orbis`** pokażą brak regresji, w tym:
  - `syscall 650 (inside the table) fails ENOSYS` i `orbis:::nosys inside the table` (650 to w S06
    `sony` `budget_get_ptype_of_budget`, który zostaje `missing`, więc `UNIMPL`);
  - `5000 beyond the table`.
  - Nowych numerów te sprawdzenia nie pokażą. Uwaga: gdy 650 kiedyś stanie się żywy, test musi
    wybrać inny numer bez rekordu; `check` może to pilnować (numer z testu nie ma żywego
    rekordu).

## 7. Znalezisko w scalonym kodzie: `parse_master` gubi wpisy

- MEASURED: wyrażenie `ENTRY` w `tools/contracts/contracts.py` wymaga dokładnie jednego tabulatora
  między kolumnami. W `sys/kern/syscalls.master` FreeBSD pod pinem są 606 numery we wpisach, a
  parser widział 603. Pominięte:
  - 41 `AUE_DUP\t\tSTD` (dwa tabulatory);
  - 554 `AUE_GETDIRENTRIES STD` (spacja);
  - 600 z wyrównaniem spacjami.
- Skutek: rekord `freebsd` dla 41 (`dup`, klasa `freebsd` w S06) dostałby błąd „FreeBSD has no
  entry”, a rekord `adapter`/`sony` na 554 albo 600 ominąłby sprawdzenie `overrides_freebsd`.
- **Poprawka w tym zadaniu (zatwierdzona):**
  - dowolne białe znaki między kolumnami;
  - test z kształtami 41, 554 i 600;
  - nowe sprawdzenie: liczba numerów z `parse_master` musi równać się liczbie numerów z linii
    wpisów (bez komentarzy) w pliku FreeBSD pod pinem; różnica to nazwany błąd, nie ciche
    pominięcie.

## 8. Plan implementacji (po akceptacji)

1. Poprawka `parse_master` z testami i sprawdzeniem liczby (punkt 7).
2. Generator: reguła statusu (punkt 2), `compat_set="native"` i wpis `COMPATn|NOPROTO` (punkt 3),
   sprawdzenie opcji `COMPAT_FREEBSDn`; odmowa `NOSTD` do decyzji.
3. 343 nowe rekordy z S06 (klasa, nazwa, fakt według punktu 5, `status = "missing"`), dopisane
   skryptem jednorazowym w katalogu tymczasowym, nie w repozytorium; `check` sprawdza każdy fakt.
4. Pole `test` z kotwicą i sprawdzenie w `run.py` (punkt 4); raport z nowymi kolumnami.
5. Bramki: `unittest -W error`, `contracts.py check`, build, pełny `tools/check.sh`; dowód, że
   tablica i `orbis_*.c/h` są bajt w bajt jak przed dodaniem rekordów.

## 9. Decyzje (akceptacja projektu)

- **`NOSTD`:** pole `requires_module` plus `MODULE_DEPEND(orbis, <moduł>, 1, 1, 1)` sprawdzane
  przez `check`. Żywy rekord `NOSTD` może odwołać się tylko do funkcji widocznej na zewnątrz w
  kernelu albo module. Teraz nic nie staje się żywe: wszystkie 16 rekordów zostaje `missing`.
- **`test` = ścieżka#kotwica:** `check` sprawdza, że kotwica istnieje; `run.py` kończy się błędem,
  gdy kotwicy żywego rekordu nie ma wśród zaliczonych sprawdzeń. Generowany `Kyuafile` czeka na
  `op-5xv.5`; tutaj tylko reguła (niżej).
- **`COMPATn`:** `check` czyta efektywną konfigurację kernela i odrzuca żywy rekord `COMPATn` bez
  opcji. `OPENPROSPERO` bez zmian. Przełączenie `compat_set="native"` tylko wtedy, gdy wyjście
  zostaje bajt w bajt takie samo; inaczej odłożone do pierwszego żywego rekordu `COMPATn`.
- **Sondy `ENOSYS`:** `check` odrzuca żywy rekord na numerze, którego test używa jako sondy
  `ENOSYS`; numery pochodzą z testów.

## 10. Implementacja (`op-5xv.2`)

### Co zrobiono

- **`parse_master`:** dowolne białe znaki między kolumnami. Nowe sprawdzenie: każdy numer z linii
  wpisu (linia zaczynająca się od numeru) musi zostać odczytany; inaczej nazwany błąd `freebsd`
  z listą numerów. MEASURED: przy pinie parser czyta 606 numerów (wcześniej 603); 41, 554 i 600
  są w teście jednostkowym.
- **Reguła statusu:** wpis żywy generuje tylko `partial`/`implemented`; `missing` daje to samo co
  brak rekordu (test jednostkowy porównuje całe wyjście). `proto` (`adapter`/`sony`) i `test` są
  wymagane tylko dla statusów żywych. Fakt i nazwa FreeBSD (dla klasy `freebsd`) są sprawdzane
  dla każdego rekordu.
- **`COMPATn`:** rekord `freebsd` nad wpisem `COMPATn` generuje `COMPATn|NOPROTO` (z `NORETURN`,
  bez `CAPENABLED`). Żywy taki rekord wymaga:
  - `compat_set="native"` w `syscalls.conf` (inaczej generator FreeBSD kończy się błędem Lua,
    punkt 3);
  - opcji `COMPAT_FREEBSDn` w efektywnej konfiguracji: `DEFAULTS` config(8), potem
    `kernel/conf/OPENPROSPERO` z rozwiązanymi `include` (najpierw `kernel/conf`, potem
    `sys/amd64/conf` FreeBSD pod pinem), `nooptions` usuwa.
  MEASURED: efektywna konfiguracja ma `COMPAT_FREEBSD4`, `5`, `6`, `7`, `9`, `10`, `11`, `12`,
  `13`, `14` i `32`.
- **`compat_set="native"` nie jest włączone.** MEASURED (dzisiejszy `syscalls.master` w świeżym
  katalogu przez `tools/build/sysent.sh`): z `native` `orbis_sysent.c` dostaje 54 nowe linie
  (definicje makr `compat*`), a `orbis_proto.h` puste bloki `#ifdef COMPAT_*`;
  `orbis_syscall.h`, `orbis_syscalls.c` i `orbis_systrace_args.c` bez zmian. Wyjście nie jest bajt
  w bajt takie samo, więc przełączenie czeka na pierwszy żywy rekord `COMPATn`; do tego czasu
  `check` odrzuca taki rekord nazwanym błędem `compat`.
- **`NOSTD`:** pole `requires_module` (`sem` albo `mqueuefs`) idzie w parze z wpisem `NOSTD`, w
  każdym statusie. Żywy rekord wymaga `MODULE_DEPEND(orbis, <moduł>, 1, 1, 1)` w
  `kernel/sys/compat/orbis/*.c` (poza komentarzami) i tego, że `sys_<nazwa>` nie jest `static` w
  źródle modułu pod pinem (`uipc_sem.c`, `uipc_mqueue.c`; plik musi deklarować moduł w wersji 1).
  Generator robi z niego zwykły `NOPROTO`. READ/MEASURED: `sys_ksem_*` (10) i `sys_kmq_*` (6) są
  przy pinie widoczne na zewnątrz (`int` w linii nad definicją), więc żywy rekord `ksem` nie jest
  dziś błędem widoczności; zatrzymuje go brak `MODULE_DEPEND`. Wszystkie 16 rekordów zostaje
  `missing`.
- **343 nowe rekordy** (skrypt jednorazowy poza repozytorium, orbdata tylko do odczytu przez
  git): 210 `freebsd`, 5 `adapter`, 128 `sony`, wszystkie `missing`. Fakty: 271 stubów libkernel,
  72 eksporty libkernel z jednym numerem. Nazwa z kolumny „Sony” S06, inaczej z kolumny
  FreeBSD 9; 678 i 679 nie mają nazwy w S06 i dostały `unnamed_678`/`unnamed_679` z komentarzem.
  Klasy istniejących 21 rekordów zgadzają się z S06. Liczby razem: 215 `freebsd`, 10 `adapter`,
  139 `sony` = 364. Pięć numerów `undecided` stoi w polu `undecided` w `syscalls.toml`; `check`
  pilnuje, że nie mają rekordu.
- **`test` z kotwicą:** `tests/<plik>#<nazwa sprawdzenia>`. `check` sprawdza, że nazwa występuje
  w pliku jako literał napisu (`check(…, "<nazwa>")` w obrazie, `r.check("<nazwa>", …)` w
  `run.py`). `run.py` zbiera sprawdzenia, które przeszły: linie `ok   <nazwa>` z obrazów
  `syscalls`, `pages`, `events` i `dynlib_test` oraz własne sprawdzenia, i dodaje jedno
  sprawdzenie: każdy żywy rekord z kotwicą ma zaliczone sprawdzenie o tej nazwie. Dziś żaden
  rekord nie ma kotwicy (21 żywych wskazuje plik), więc to sprawdzenie liczy 0.
- **Reguła dla `Kyuafile` (`op-5xv.5`, nie zaimplementowana):** jedna pozycja na plik testu
  żywych rekordów; kotwice stają się nazwami przypadków ATF, a rekord żywy bez przypadku o tej
  nazwie to błąd generatora.
- **Sondy `ENOSYS`:** numery pochodzą z testu: `tests/orbis/images/syscalls.c` definiuje
  `ENOSYS_PROBE_INSIDE 650` i `ENOSYS_PROBE_BEYOND 5000` i używa ich w wywołaniach i nazwach
  sprawdzeń; `run.py` czyta te same linie dla sprawdzeń DTrace i dziennika; `check` zbiera każde
  `#define ENOSYS_PROBE_*` z `tests/orbis/images/*.c` i odrzuca żywy rekord na takim numerze
  (brak definicji to też błąd, żeby sprawdzenie nie zniknęło po cichu).
- **Raport:** kolumny nr, nazwa, biblioteki, klasa, status, żywy, fakt (`stub`/`export`/`read:`),
  wpis FreeBSD (`STD`/`COMPATn`/`NOSTD`/inne flagi/`none`), test. Sumy (MEASURED przy blokadzie
  `f35563c`): 385 numerów osiąganych; 364 rekordy, 21 żywych; `freebsd` 5 żywych / 210 `missing`,
  `adapter` 5 / 5, `sony` 11 / 128; `undecided` 5; osiągane bez klasy 20 (devtoollog); fakty: 292
  stuby, 72 eksporty; `COMPATn` oczekujące 15, `NOSTD` oczekujące 16.

### Sprawdzenia (MEASURED)

- `syscalls.master` i wyjścia `sysent.sh` (`orbis_proto.h`, `orbis_syscall.h`,
  `orbis_syscalls.c`, `orbis_sysent.c`, `orbis_systrace_args.c`) wygenerowane z 364 rekordów w
  świeżym katalogu są bajt w bajt takie jak na `main`; `kernel/` nie ma różnic względem `main`.
- Nazwane błędy na prawdziwych danych (rekord zmieniony tylko w pamięci): 188 żywy →
  `compat_set="native"`; 400 żywy → `MODULE_DEPEND(orbis, sem, 1, 1, 1)`; 650 żywy → sonda
  `ENOSYS`; 41 żywy → przechodzi (po poprawce parsera).
- `python3 -W error -m unittest` w `tools/contracts`: 58 testów, OK. `contracts.py check`: ok.
- Pełny `tools/check.sh` (wszystkie kroki): PASS w 323 s; `tests/orbis/run.py` 57/57 (56 jak
  dotąd plus nowe sprawdzenie kotwic, dziś 0 kotwic); sprawdzenia sond 650 i 5000 przechodzą z
  numerami czytanymi z `syscalls.c`.


### Przegląd, runda 1: poprawki bramek (jeszcze nieaktywnych)

- **Słowa kluczowe config(8):** `option`/`nooption` obok `options`/`nooptions` (READ: `lang.l`,
  tablica słów kluczowych). Listy opcji są czytane z wartościami w cudzysłowie (`A="x, y"`);
  lista, której nie da się odczytać, to nazwany błąd.
- **Kolejność `include` jak w config(8)** (READ: `Makefile.inc1` uruchamia `config` w
  `sys/amd64/conf` z `-I KERNCONFDIR -I KRNLCONFDIR`; `main.cc` dokłada każde `-I` przez
  `SLIST_INSERT_HEAD`, więc ostatnie jest pierwsze; `lang.l` `include()` próbuje bieżącego
  katalogu, potem `../../conf`, potem ścieżek `-I`): `sys/amd64/conf`, `sys/conf`,
  `sys/amd64/conf`, `kernel/conf`. Plik w `kernel/conf` nie przesłania więc pliku FreeBSD o tej
  samej nazwie. `DEFAULTS` tylko z `sys/amd64/conf` (`main.cc`). Test z plikami przesłaniającymi.
- **`MODULE_DEPEND`:** liczy się tylko linia od kolumny 0, poza każdym warunkiem preprocesora
  (`#if`/`#ifdef`/`#ifndef` … `#endif`), po zamaskowaniu komentarzy i literałów napisowych.
  Szukane we wszystkich plikach `.c` z `SRCS` `kernel/sys/modules/orbis/Makefile` (przez
  `.PATH`, więc także `compat/sce`). Testy: `#if 0`, `#ifdef`, gałąź `#else`, literał napisowy,
  `"/*"` w literale, komentarze, wcięcie, inna wersja, inny moduł, `#define` z kontynuacją, plik
  spoza `SRCS`.
- **Sondy `ENOSYS`:** `#define ENOSYS_PROBE_*` z plików `.c` i `.h` w `tests/orbis/images`, wartość
  jako stała całkowita C (dziesiętna, `0x`, ósemkowa, przyrostki `u`/`l`). Wartość nieczytelna,
  brak wartości, makro funkcyjne i dwie różne wartości jednej nazwy to nazwane błędy; brak
  jakiejkolwiek definicji nadal też. `run.py` bierze numery z tej samej funkcji
  (`contracts.probe_defines`).
- **Kotwice:** liczy się tylko zwykły literał napisowy w miejscu nazwy sprawdzenia: ostatni
  argument `check(…)` w C, pierwszy argument `r.check(…)` w `run.py`. Literał w `printf`, w
  komentarzu, w innym napisie albo w argumencie szczegółów nie jest nazwą. Nazwa zbudowana makrem
  (`"syscall " STR(…)`) albo f-stringiem nie może być kotwicą (zapisane też w nagłówku
  `syscalls.toml`). MEASURED: w plikach testów jest 9 (`syscalls.c`), 15 (`pages.c`), 31
  (`events.c`), 31 (`dynlib/main.c`) i 26 (`run.py`) nazw nadających się na kotwice.
- **Linia wpisu:** każda linia zaczynająca się od cyfry jest linią wpisu, więc `77` albo
  `12abc` to nazwany błąd `parse_master`.
- **`compat_set`:** czytany jak w `sys/tools/syscalls/config.lua`: wartość w cudzysłowie albo
  bez, komentarz `#` dozwolony; brak to domyślne `native` z `config.lua`; dwie linie
  `compat_set` albo linia, na której `config.lua` by przerwał, to błąd.
- Sprawdzenia po rundzie (MEASURED): `unittest -W error` 62 testy OK; `contracts.py check` ok;
  wygenerowane pliki bajt w bajt jak `main`; pełny `tools/check.sh` PASS w 392 s, `run.py` 57/57.
