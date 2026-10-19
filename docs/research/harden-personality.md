# Utwardzenie: szkielet personality (op-5xv.6)

Review linia po linii kodu z `main` @ `3bbc86f`. Data: 2026-10-18. Gałąź `harden/personality`.

Zakres:

- `kernel/sys/compat/orbis/*`: sysvec, `syscalls.master`, pliki generowane, adaptery 477, 73, 74
  i 202;
- `kernel/sys/compat/sce/*` bez `sce_dynlib*` (to op-s98.1): `imgact_sce.c`, `sce_vm.c`,
  `sce_event.c`, `sce_mdbg.c` (601), `sce_dbg.c` (dostawca DTrace i sysctl);
- `kernel/sys/modules/*`.

Kod prototypów S02/S05 z gałęzi spike'ów nie wchodzi.

Wyjątek od zakresu: poprawka F2 wymaga licznika referencji w `struct sce_proc`. Ta struktura
mieszka w `sce_dynlib.{c,h}`. Zmiana tam to 40 linii: `sce_proc_hold`, `sce_proc_release`
i `sce_proc_free`, które zostaje tylko odłączeniem. Reszty `sce_dynlib*` nie przeglądałem.

## Wynik w skrócie

- **18 znalezisk:** 5 bug, 5 ABI risk, 3 FreeBSD-style, 1 dead code, 4 test gap.
- **9 poprawionych, 9 won't fix** z uzasadnieniem.
- **VM:** `tests/orbis/run.py` daje **39/39** (MEASURED, QEMU TCG): 34 dotychczasowe i 5 nowych.
  Nowe sprawdzenia są też w obrazach: 3 w `events.c` i 1 w `pages.c`. Sondy DTrace (`systrace`,
  `orbis:::nosys`, `sce:::mdbg-out-text`) przechodzą.
- **`sce_event`:** zostaje slot −12 plus złożenie filtra w górny bajt identu, z dowodem
  różnowartościowości (punkt 3) i z odrzucaniem identów spoza dowodu. Haka w `kern_event.c` nie
  proponuję.

## 1. Znaleziska

Numery linii z `main` @ `3bbc86f`.

| # | Plik:linia | Ciężar | Znalezisko | Poprawka |
|---|---|---|---|---|
| F1 | `sce/imgact_sce.c:100–114` | bug | Exec obrazu Sony z procesu natywnego, który pada po `exec_new_vmspace` (zły `e_entry`, błąd ładowania, `exec_map_stack`), zostawia `p_emuldata` z nową tablicą. Proces ginie ze starym sysvec, którego `sv_onexit` jej nie zwalnia: wyciek `sce_proc` na każdą taką próbę | **poprawione**: `sce_proc_free(imgp->proc)` na każdej ścieżce błędu po `sce_proc_get`. Test: `badentry` ×10, `vmstat -m` dla `sce_dynlib` bez zmian; komunikat `outside the text segment` |
| F2 | `sce/sce_dbg.c:67–83` | bug | `kern.sce.dynlib_maps` bierze `p_emuldata` pod `PROC_LOCK`, puszcza blokadę i czyta tablicę. `_PHOLD` chroni przed wyjściem (exit czeka na `p_lock` po `P_WEXIT`), ale nie przed exec: `sv_onexec_old` → `sce_proc_free` może zwolnić tablicę pod czytającym (use-after-free). Dziś osiągalne dopiero z exec obrazu Sony z procesu Sony (59 nie jest jeszcze w tablicy), ale `sce_proc_free` jest też wołane z exit | **poprawione**: licznik referencji w `sce_proc` (`sce_proc_hold` pod `PROC_LOCK`, `sce_proc_release`); `sce_proc_free` tylko odłącza. Test: 200 odczytów sysctl równolegle z 20 procesami Sony |
| F3 | `sce/imgact_sce.c:143`, `orbis/orbis_sysvec.c:165–170`, `sce/sce_event.c:356–362` | bug | `kldunload orbis` przy żywym procesie Sony zwalnia sysvec, statyczne wpisy `sysent` i `filterops`, na które proces dalej wskazuje (panika przy następnym syscallu). `kqueue_del_filteropts` zwraca `EBUSY` przy żywych knotach, ale `SYSUNINIT` wynik ignoruje | **poprawione**: własny `modevent` zamiast `EXEC_SET`. `MOD_QUIESCE`/`MOD_UNLOAD` dają `EBUSY`, gdy jakikolwiek proces (także zombie) ma sysvec Sony. `sce_event_unload()` oddaje slot albo zwraca `EBUSY`. Test: `kldunload orbis` przy `spin` → `Device busy`; po `pkill` → 0; `kldload` znowu działa |
| F4 | `sce/sce_event.c:227` | bug | `bt.sec * 1000000000` dla ogromnego `sec` przepełnia `int64_t` (UB w C, w praktyce zawinięty, ujemny albo mały timeout) | **poprawione**: `sec < 0` albo `sec ≥ INT64_MAX/10^9` → zdarzenie `EV_ERROR` `EINVAL`. Test: `events.c`, timer 2^63−1 s |
| F5 | `sce/sce_event.c:204–235` | bug | `sce_fold()` nie jest różnowartościowy dla identów z niezerowym górnym bajtem. Dwa knoty Sony mogły dzielić jeden knot hosta (punkt 3) | **poprawione**: filtry podnoszone przez kernel przyjmują tylko identy z górnym bajtem 0; −15 tylko identy, które są rozszerzonym ze znakiem `int32`. Inne → `EV_ERROR` `EINVAL`. Testy: `events.c` (2 przypadki) |
| F6 | `sce/sce_vm.c:174–175` | ABI risk | `hw.pagesize` z buforem i bez wskaźnika długości zwraca 0 bez kopiowania. `userland_sysctl` traktuje to jak bufor 0 B i zwraca `ENOMEM` | **poprawione**: `ENOMEM`, gdy `old != NULL`. Test: `pages.c` |
| F7 | `orbis/orbis_sysvec.c` (brak `sv_onfork`) | ABI risk | `fork` nie kopiuje `p_emuldata`: dziecko procesu Sony dostaje pustą tablicę dynlib. Dziś nieosiągalne, bo 2, 66 i 251 nie są w tablicy Orbis | **won't fix** teraz: przy podłączaniu 2/66/251 adapter musi skopiować albo odtworzyć tablicę (propozycja beada) |
| F8 | `orbis/orbis_sysvec.c:83` | ABI risk | `cpu_fetch_syscall_args` obsługuje pośrednie 0 (`syscall`) i 198 (`__syscall`): numer w `%rdi`. Dla Orbis to zachowanie FreeBSD 9; czy konsola ma 198, nie wiadomo (S06 go nie widzi) | **won't fix**: zgodne z FreeBSD 9/11; zapis do tabeli S06 |
| F9 | `sce/sce_event.c:223–226` | ABI risk | Błąd `copyin` `bintime` (zły wskaźnik w `data` przy −15) przerywa całe wywołanie `EFAULT`, zamiast dać `EV_ERROR` dla jednej zmiany | **won't fix**: zachowanie konsoli nieznane; eksperyment S03 E1 może to dodać |
| F10 | `sce/sce_event.c:175` | ABI risk | `sce_event_post()` czyta `p_emuldata` bez blokady i referencji. Dziś woła go tylko sysctl testowy dla własnego procesu. Przyszły `gc`/`dce` (z kontekstu innego procesu) potrzebuje referencji | **won't fix** w tym zadaniu; API `sce_proc_hold`/`release` z F2 to umożliwia. Wymaganie wpisuję do komentarza w `sce_event.h` przy `gc` (op-gf6, M5) |
| F11 | `sce/sce_dbg.c:6–18, 42–43, 48–49, 61, 91–94`; `sce/sce_event.c:309, 341`; `sce/sce_event.h:19–21, 32` | FreeBSD-style | Linie dłuższe niż 80 kolumn (style(9)) | **poprawione** |
| F12 | `orbis/syscalls.conf:1` | FreeBSD-style | Komentarz odsyła do „Makefile”, którego nie ma; tablice generuje `tools/build/sysent.sh` | **poprawione** |
| F13 | `orbis/orbis_sysvec.c:172` | FreeBSD-style | Komentarz o `EXEC_SET` po F3 nieaktualny | **poprawione** |
| F14 | `sce/sce_event.c:318–339` | dead code | `debug.sce_event_post` to hak testowy w module produkcyjnym (ADR-010). Używa go tylko `events.c` | **won't fix**: jedyny sposób testu filtrów −13/−14, dopóki nie ma `gc`/`dce`; tylko root, tylko proces Sony, na siebie. Usunąć przy `gc` (M5) |
| F15 | `sce/sce_mdbg.c:82` | test gap | 601 op 7 wypisuje tekst procesu przez `printf` bez limitu (zalew konsoli) | **won't fix**: to celowe lustro klogu konsoli (S04/F3). `sce_unsupported` ma limit, linie tekstu nie |
| F16 | `sce/sce_vm.c` (`hw.pagesizes`) | test gap | `hw.pagesizes` dalej podaje 4 KiB (S07, `status = partial`) | **won't fix** tu: osobna pozycja S07 |
| F17 | `sce/sce_vm.c:65–70` | test gap | Bity Sony 477 (0x80, 0x100, 0x2000, 0x200000, 0x400000, `prot` 0x10/0x20) dają `EINVAL` | **won't fix** tu: implementacja to op-gf6.7 (S02) |
| F18 | `sce/sce_event.c:348` | test gap | ADR-011: `kqueue_add_filteropts(EVFILT_SENDFILE)` zajmuje slot tablicy FreeBSD. To nie łatka, więc nie ma jej w rejestrze z rozdziału 02, ale to zależność od wewnętrznego układu `kern_event.c` (slot −12 wolny w stable/15) | **won't fix** w kodzie; dodałem log przy zajętym slocie (już był) i propozycję wpisu do rejestru ADR-011 (punkt 4) |

Sprawdzone bez znalezisk:

- **Sloty UNIMPL:** każdy wpis `nosys` z generatora staje się statycznym `orbis_nosys` (`ENOSYS`,
  log z limitem, `orbis:::nosys`). Numery poza tablicą idą tą samą drogą przez
  `orbis_fetch_syscall_args`. SIGSYS jest wyłączony. Testy F3 (650, 5000).
- **477/73/74:** przepełnienia długości (`len + pageoff`, `roundup2`) łapie `size < len`; adresy
  poza przestrzenią użytkownika odrzuca `kern_mmap`/`kern_munmap`/`kern_mprotect`.
- **601:** `copyinstr` ograniczony `SCE_MDBG_LINE_MAX`, terminator przy `ENAMETOOLONG`.
- **`orbis_copyout_auxargs`:** długość `AT_PAGESIZES` ograniczona `pagesizeslen`.
- **Wygenerowane tablice** są zgodne z `syscalls.master` (`tools/build/sysent.sh` nie daje
  różnic).
- **Moduły:** `systrace_orbis` zależy od `orbis` i `systrace` (S17); `kldunload systrace_orbis`
  działa przed `orbis`.

## 2. `p_emuldata`: fork, exec, exit

| Moment | Co się dzieje | Stan po poprawkach |
|---|---|---|
| exec obrazu Sony | `exec_new_vmspace` → stary `sv_onexec_old` (Orbis: `sce_proc_free`), potem `sce_proc_get` tworzy nową tablicę | błąd po `sce_proc_get` zwalnia ją (F1) |
| exec obrazu natywnego z Sony | `orbis_onexec_old` → `sce_proc_free` | bez zmian |
| exit | `P_WEXIT`, czekanie na `p_lock`, `sv_onexit` → `sce_proc_free` (knoty `knlist_clear`) | czytający z referencją zwalnia ostatni (F2) |
| fork | `p_emuldata` dziecka to NULL (pole spoza `p_startcopy`, struktura z pustego wpisu strefy) | F7: do zrobienia przy 2/66/251 |
| kldunload | odmowa przy żywych procesach Sony i knotach w slocie | F3 |

## 3. `sce_event`: złożenie filtra w ident (ADR-011)

Host ident to `ident ^ (t << 56)`, gdzie `t = ~filter & 0xff`:

| Filtr Sony | t |
|---|---|
| −13 | 12 |
| −14 | 13 |
| −15 | 14 |
| −20 | 19 |
| −23 | 22 |

Wartości t są różne dla różnych filtrów.

**Teza:** po walidacji z F5 różne pary (filtr Sony, ident) dają różne pary (filtr hosta, ident
hosta) w jednej kqueue.

**Dowód.**

1. Filtry podnoszone przez kernel (−13, −14, −20, −23) idą do jednego filtra hosta (−12).
   Walidacja wymusza `ident >> 56 == 0`. Wtedy górny bajt identu hosta to dokładnie t, a dolne
   56 bitów to ident Sony. Ident hosta wyznacza więc t, a t wyznacza filtr Sony; dolne bity
   wyznaczają ident. Odwzorowanie jest różnowartościowe.
2. −15 idzie do `EVFILT_TIMER` (−7), razem z natywnymi timerami −7 procesu. Walidacja wymusza
   ident będący rozszerzonym ze znakiem `int32`: górne 33 bity same zera albo same jedynki, czyli
   górny bajt 0x00 albo 0xff. Po złożeniu górny bajt to 0x0e albo 0xf1.
   - Dwa różne identy −15 dają różne identy hosta (XOR z tą samą stałą).
   - Kolizja z natywnym −7 wymagałaby timera −7 z górnym bajtem 0x0e/0xf1 i tymi samymi
     dolnymi bitami. libkernel nie tworzy takich timerów: `sceKernelAddTimerEvent` przekazuje
     `int` przez `movslq`, więc ident −7 ma górny bajt 0x00 albo 0xff (READ S03, 0x1af10).
   - Kolizja jest możliwa tylko wtedy, gdy proces Sony woła surowe 363 z −7 i takim identem.
     Szkodzi wtedy wyłącznie sobie, we własnej kqueue.
3. Filtry FreeBSD −1…−11 przechodzą bez zmian i bez składania, więc nie dzielą knota z niczym
   powyżej.

**Dlaczego walidacja nie odbiera konsoli niczego:** identy używane przez Sony mieszczą się
w dowodzie (READ, S03).

- GNM: ident = id zdarzenia, małe liczby.
- VideoOut: `typ << 48 | port << 40`, typy ≤ 0x60, więc bity 48–54.
- GPU exception: 0.
- cpumode i HR timer: `int`.

**Rekomendacja:** zostać przy slocie −12 i złożeniu z walidacją. Hak w `kern_event.c` (większa
`EVFILT_SYSCOUNT` albo tablica filtrów per `sysentvec`) nie jest potrzebny dla PS4. Wrócić do
niego, jeśli:

- Prospero (S13/M4) wniesie więcej filtrów niż jeden slot,
- albo jeśli FreeBSD zarejestruje `EVFILT_SENDFILE`.

Init modułu wypisuje wtedy błąd, a filtry urządzeń dają `EINVAL`.

## 4. Propozycje (do beadów, bez zmian w `docs/architecture/`)

1. Rejestr ADR-011 w rozdziale 02: wpis „zajęty slot `EVFILT_SENDFILE` (−12) przez
   `kqueue_add_filteropts`; bez łatki; zależny od tego, że stable/15 go nie rejestruje”.
2. Przy podłączaniu `fork`/`vfork`/`rfork` (2/66/251): kopia albo odtworzenie `sce_proc` w
   dziecku (F7).
3. `gc`/`dce` (M5): `sce_event_post` z referencją `sce_proc_hold` i usunięcie
   `debug.sce_event_post` (F10, F14).
4. Eksperyment konsolowy: błąd `copyin` przy −15 — `EFAULT` całego wywołania czy `EV_ERROR`
   (F9).

## 5. Testy (MEASURED)

`tests/orbis/run.py` (QEMU TCG, kernel z gałęzi): **39/39**.

Nowe w `run.py`:

1. `imgact_sce refuses an entry outside the text segment`;
2. `a refused Sony exec from a native shell frees its table (no sce_dynlib leak)`;
3. `kern.sce.dynlib_maps while Sony processes come and go`;
4. `kldunload orbis refused while a Sony process runs`;
5. `kldunload orbis succeeds once no Sony process is left, and it loads again` (od 2026-10-19, gdy
   `orbis.ko` ładuje się przy starcie: `kldunload of the boot-loaded orbis succeeds once no Sony
   process is left` i `orbis loads again and runs the syscalls image`, op-s98.13).

Nowe w obrazach:

- `events.c`: ident −14 z niezerowym górnym bajtem, ident −15 spoza `int32`, timer 2^63−1 s;
- `pages.c`: `hw.pagesize` z buforem bez długości → `ENOMEM`.

`build.py` robi `badentry` z obrazu `syscalls` z `e_entry = 0`.

## Kroki na Legionie

`ACCEL=kvm python3 tests/orbis/run.py`.

## Czas

Około 3 godzin.
