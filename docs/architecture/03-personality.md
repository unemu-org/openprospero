# 03 — Personality ABI

## Cel

Proces Sony dostaje przy `exec` własny `sysentvec`: własną tablicę syscalli, własne typy, własne
kody błędów i własny układ startu procesu. Natywne ABI FreeBSD zostaje nietknięte. Personality jest
cienkim adapterem: tłumaczy argumenty i wynik, a pracę wykonuje kod FreeBSD.

## Decyzje

- **Tablica syscalli z numerów zmierzonych, nie z założeń.** ATL-88 zna 349 numerów syscalli
  wołanych przez biblioteki PS4 11.00 (374 dla PS5 7.00). Tablica personality zawiera dokładnie te
  numery, które są potrzebne; reszta zwraca `ENOSYS` z wpisem diagnostycznym.
- **Numer nie oznacza semantyki FreeBSD.** Sony przenumerowało część wywołań: surowy `_umtx_op` 454
  zwraca `ENOSYS`, a działa tylko eksport libkernel (orbsdk `abi/orbis_abi.h`). Każdy numer ma w
  `contracts/` stan: *FreeBSD-identyczny* (potwierdzony pomiarem), *adapter* albo *własny Sony*.
  ABI-146 z ps4-abi pokazało, że 127 cienkich wrapperów używa numerów wspólnych dla FreeBSD 9 i 11.
- **Klasyfikacja 369 numerów PS4 11.00 (S06 (`op-5ry.10`), tabela w
  `docs/research/s06-syscalls-orbis.md`):** 215 `freebsd`, 10 `adapter`, 139 `sony`, 5 nierozstrzygniętych
  (454 `_umtx_op` oraz 417, 421–423, gdzie nie wiadomo, który układ `mcontext_t` wypełnia Sony).
  Dwie grupy numerów, które Sony użyło inaczej niż FreeBSD i które **nigdy** nie mogą trafić do
  natywnych `sys_*`: stare sloty COMPAT 4.3BSD (99, 101, 102, 113, 114, 125 — sieć Sony; 141
  `kqueueex`) i cały zakres od 532 w górę (FreeBSD 10/11 dał 532–550 innym wywołaniom, a `stable/15`
  używa dużej części od 551, np. 591 `setcred`, 601 `pdwait`).
- **Kontrakty i tablica (op-5xv.2, `docs/research/m1-syscall-table.md`):** każdy z 364
  sklasyfikowanych numerów ma rekord w `contracts/orbis/syscalls.toml` z faktem z orbdata; 5
  nierozstrzygniętych jest na liście `undecided` i nie ma rekordu. Żywy wpis w tablicy dają tylko
  rekordy `partial` i `implemented`, każdy z testem `ścieżka#nazwa`, którego przejście sprawdza
  `tests/orbis/run.py`; rekord `missing` zostaje `UNIMPL` (`ENOSYS` z wpisem diagnostycznym), więc
  dopisanie rekordu nie zmienia zachowania procesu Sony. Numer używany przez test jako sonda `ENOSYS`
  (`ENOSYS_PROBE_*`) nie może być żywy. Wpisy, które w `stable/15` są `COMPATn` (15 numerów, np. 188
  `stat`), stają się żywe jako `COMPATn|NOPROTO` dopiero z `compat_set="native"` i opcją
  `COMPAT_FREEBSDn` w efektywnej konfiguracji kernela (bez niej makro po cichu daje `nosys`).
  Wpisy `NOSTD` z modułów (`ksem` 400–408, 441; `kmq` 457–462) wymagają `requires_module` i
  `MODULE_DEPEND(orbis, …)`, jak warstwa linux.
- **Syscalle startu libkernel (op-gf6.10, `docs/research/m3-start-syscalls.md`):** numery FreeBSD,
  których prawdziwy libkernel 11.00 używa przy starcie (3, 20, 121, 240, 253, 331, 340, 416,
  431–435, 455, 464, 466, 478, 482, 487), są żywe: natywne `sys_*`, 434/435 przez COMPAT10, 482 przez
  COMPAT12, a 433 i 464 przez adaptery tylko dla procesów Sony w przypadkach, w których pomiar PS4
  różni się od FreeBSD. Układ struktur, które te wywołania przyjmują, sprawdzają asercje w
  `orbis_start_layout.h`. 454 (`_umtx_op`) oraz 417, 421–423 zostają `UNIMPL`: 454 dostanie adapter
  ograniczony do konkretnej operacji dopiero po ustaleniu numeracji operacji i układu obiektów.
- **Dwa ABI naraz (op-5xv.4, `docs/research/m1-parallel-abi.md`):** proces Orbis i proces FreeBSD
  działają w jednym kernelu jednocześnie, każdy zablokowany w syscallu własnej tablicy (`ps -o emul`:
  „Orbis ELF64” i „FreeBSD ELF64”), a te same numery dają semantykę swojego ABI (591: `setcred`
  EINVAL kontra dynlib ESRCH; 304: ENOENT kontra ENOSYS bez sygnału). Proces Orbis nie dostaje
  SIGSYS za nieznany numer (`SV_SIGSYS` wyłączone). Test: `tests/orbis/parallel.sh` w kroku `orbis`
  `tools/check.sh`. Fork, exec i wait z procesu Orbis oraz kopia tablicy dynlib przy `fork`
  (`EVENTHANDLER(process_fork)`, `rfork(RFMEM)` jako nazwany błąd) są w `op-s98.9`.
- **Identyfikatory zegarów (op-5xv.7, `docs/research/m1-clocks.md`, pomiar PS4 11.00
  2026-10-19):** 232 i 234 to adaptery tylko dla procesów Sony. Id 0–2, 4, 5, 7–14 idą do FreeBSD
  (ten sam rodzaj zegara co na konsoli). Id 15 to czas od startu procesu (uptime minus `p_start`;
  zdarzenie startu, fork czy exec, ASSUMED), bo tak liczy go `sceKernelGetProcessTime`; w
  `stable/15` 15 to `CLOCK_PROCESS_CPUTIME_ID`. Id 16–19 dają `EIO` jak na konsoli (woła je
  libSceRtc), 3, 6, 20 i reszta `EINVAL`. `clock_getres` zwraca wartości konsoli (81 ns, 1 ms, 1 s,
  1000 ns). Odrzucony id jest logowany raz na proces. Timery 235–239 i `sigevent`: `op-s98.12`.
- **Privileged calls (op-5xv.8, `docs/research/m1-privileged.md`; jail since op-gf6.24,
  `docs/research/m3-sony-jail.md`, owner decision 2026-10-21):** 18 numbers are `withheld` in the
  contract and cannot become live: `kld*` (304–309, 337, 444), `mount`, `unmount`, `nmount` (21, 22,
  378), `reboot` (55), `swapon` (85), `chroot` (61), `ktrace` (45), `kenv` (390), `setlogin` (50),
  `ptrace` (26). They stay `UNIMPL` (`ENOSYS`); PS4 11.00 also answers `ENOSYS` to `kld*`
  (MEASURED). Setting the time (122, 233, 140) is not withheld, because libSceRtc calls it. **The
  privileges that live calls reach are limited by a FreeBSD jail**, not by a MAC hook and not by
  per-call adapters: `imgact_sce` refuses to exec a Sony image in prison0 (`EPERM`, one log line a
  second), so every Sony process is a jailed process, and the jail (`tools/build/jail.conf`) gives
  `prison_priv_check`, process visibility only inside the jail and sysctl writes only for
  `CTLFLAG_PRISON`. This closed the 202 sysctl-write gap (op-s98.11). 165 `sysarch` keeps its
  adapter (only FSBASE; `I386_SET_IOPERM` `EPERM`) as a contract on the operations, no longer as a
  privilege guard. Step 1b (op-gf6.27) gives the jail a distinct nullfs root and a separate
  filtered devfs (chapter 07): memory, I/O ports and raw disks are hidden. Host file contents
  remain shared and writable until op-gf6.20 (the supervisor's full tree, `/system` read-only)
  and op-gf6.25 (title uid). `fork`, `vfork`, `rfork` with personality data: `op-s98.9`.
- **Rodowód FreeBSD 9.** Orbis wywodzi się z linii FreeBSD 9 z backportami. Struktury sprzed ino64
  (`stat`, `dirent`, `kevent` 32 B) są identyczne w 9 i 11, więc `COMPAT_FREEBSD11` je pokrywa.
- **Rozpoznanie ABI przy `exec`:** `e_type` Sony (`ET_SCE_EXEC` 0xFE00, `ET_SCE_EXEC_ASLR` 0xFE10,
  `ET_SCE_DYNAMIC` 0xFE18) plus obecność `PT_SCE_PROCPARAM`. Platformę (Orbis czy Prospero)
  rozróżnia format modułu (rozdział 14), nie flaga w konfiguracji. Rozpoznaje je własny aktywator
  `imgact_sce` zarejestrowany przez `EXEC_SET`, bo `imgact_elf.c` odrzuca `e_type` Sony (S17).
- **Własny aktywator niesie wszystko, co `imgact_elf` daje za darmo:** `sv_coredump` (bo
  `elf64_coredump` zakłada brandinfo ELF) i sloty UNIMPL tablicy jako `SY_THR_STATIC`, żeby
  nieznany numer trafiał do handlera personality, a nie do natywnego `nosys` (S17).
- **Stos startowy i auxv (S05 (`op-5ry.9`)):** libkernel dostaje w `rdi` adres `argc`, zbiera
  auxv typów 0–23, ale używa tylko `AT_ENTRY` (0 albo brak to pułapka). Procparam czyta przez 598,
  nie z auxv. Do wejścia programu skacze z `rdi` = wskaźnik stosu i `rsi` = funkcja sprzątająca.
- **Sysctl Sony w adapterze 202 (S05):** `{CTL_KERN, KERN_PROC, 35, pid}` to w Sony informacje o
  aplikacji (0x48 B), a we FreeBSD `KERN_PROC_ENV`; `{CTL_KERN, KERN_PROC, 41}` (4 B) też ma
  znaczenie Sony. Start woła też po nazwie `kern.proc.ptc`, `vm.ps4dev.trcmem_total` i
  `machdep.tsc_freq`. Adapter 202 tłumaczy te nazwy i numery, zanim sysctl trafi do FreeBSD.
  Stan (op-gf6.9, `docs/research/m3-sysctl-sony.md`, `sce_sysctl.c`): tylko dla procesów Sony
  appinfo to blob 0x48 B na proces, zerowany przy `exec` (wartości pól to założenie; wypełni je
  op-gf6.5), czytany dla widocznego procesu Sony (`p_cansee`, inaczej `ESRCH`); `{1,14,41}` daje 4 B
  zera (pomiar); `kern.sdk_version` daje `0x11008001`; `kern.proc.ptc` i `vm.ps4dev.trcmem_*` dają
  `ENOENT` z wpisem w logu, bo wartości nie są zmierzone. Metadane tych OID (`{0,1}`, `{0,2}`, `{0,4}`,
  opis) są spójne z adapterem. Zapis przez 202 nie dotyka bloba. Writes through 202 reach FreeBSD's sysctl, which a jailed Sony process may use only for `CTLFLAG_PRISON` and `CTLFLAG_ANYBODY` OIDs (op-gf6.24; op-s98.11 closed).
- **Typy jako kod generowany.** Każda struktura przekazywana przez ABI ma w nagłówku personality
  `_Static_assert` rozmiaru, wyrównania i offsetów pól. Pierwszy zestaw pochodzi z asercji orbsdk,
  zmierzonych na konsoli.
- **Kody błędów:** errno FreeBSD w kernelu; mapowanie na kody `SCE_KERNEL_ERROR_*` robi libkernel w
  userspace (orbatlas decision-17). Kernel nie zna kodów Sony.

## Elementy

| Element | Plik | Zawartość |
|---|---|---|
| `orbis_syscalls.master` | `sys/compat/orbis` | Numery, sygnatury, odnośnik do faktu w orbdata |
| `orbis_sysvec.c` | `sys/compat/orbis` | `sysentvec`, brand, układ stosu startowego, `sv_fixup` |
| `orbis_misc.c` itd. | `sys/compat/orbis` | Adaptery syscalli własnych Sony |
| `orbis_types.h` | generowany | Typy ABI z asercjami układu |

## Interfejsy

- Wejście: numer syscalla i argumenty w rejestrach zgodnie z konwencją amd64 FreeBSD (`syscall`,
  numer w `rax`, argumenty w `rdi, rsi, rdx, r10, r8, r9`). Konwencja jest ta sama co FreeBSD;
  ps4-abi-console-run potwierdził, że `syscall` niszczy `r8`, `r9` i `r10`.
- Start procesu: `sv_fixup` buduje stos i auxv tak, jak oczekuje crt Sony. orbsdk zmierzył, że
  punkt wejścia pliku wykonywalnego dostaje `rdi = ap`, `rsi = cleanup` (jak `_start` rtld FreeBSD).
- Wyjście: errno FreeBSD w `rax` z flagą carry, jak w natywnym ABI.

## Czego nie robimy

- Nie kopiujemy tablicy syscalli FreeBSD 9 w całości „na zapas”.
- Nie udajemy sukcesu dla nieznanego numeru.
- Nie mapujemy kodów błędów Sony w kernelu.

## Niewiadome

- Które numery mają semantykę FreeBSD, a które własną: S06 (`op-5ry.10`).

## Źródła

- orbatlas ATL-88, `.research/kernel-interfaces-survey.md`.
- orbsdk `abi/orbis_abi.h`, `runtime/crt/start.S`.
- ps4-abi ABI-146, orbatlas decision-4, decision-17, decision-20.
