# S05: inicjalizacja libkernel i libc na PS4 11.00

Spike `op-5ry.9`. Data: 2026-10-18. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @ `03d26200a599`,
gałąź `spike/s05` od `27d2eb0`.

Oznaczenia:

- **MEASURED**: przebieg w VM (prototyp na gałęzi) albo pomiar orbdata/orbsdk.
- **READ**: lokalna deasemblacja `libkernel.sprx` i `libSceLibcInternal.sprx` 11.00.
- **ASSUMED**: wniosek, który nie został sprawdzony.

Adresy to adresy wirtualne danej biblioteki i służą tylko jako odnośniki. Opis jest własnymi
słowami, bez kodu i bajtów Sony. Klasy numerów pochodzą z S06 (`docs/research/s06-syscalls-orbis.md`).

## Wynik w skrócie

**Prawdziwy libkernel 11.00 przechodzi w VM całą inicjalizację i wywołuje `main` homebrew
(MEASURED).** Pusty program orbsdk (`int main(void) { return 7; }`) kończy się kodem **7**.
Prototyp jest tylko na gałęzi `spike/s05`.

Przebieg (MEASURED, DTrace na `syscall:orbis`):

- **838 wywołań**, w tym **43 różne numery**;
- **17 sysctl**, w tym 5 przez nazwę: `kern.smp.cpus`, `kern.proc.ptc`, `kern.sched.cpusetsize`,
  `machdep.tsc_freq`, `vm.ps4dev.trcmem_total`;
- **44 otwarcia plików i urządzeń**, 16 różnych ścieżek;
- **27 modułów** z `/system/common/lib`, które ładuje `libSceSysmodule` (`sceSysmodulePreloadModuleForLibkernel`);
- 10 modułów ładuje 599: libkernel, `libSceLibcInternal`, `libSceGnmDriver` i ich zależności.

Statycznie (READ, punkt 2) inicjalizacja samego libkernel to 30 kroków od wejścia do skoku pod
`AT_ENTRY`. Mapa kroków na syscalle, sysctl i pliki jest w tabelach punktu 2. libc
(`libSceLibcInternal`) ma 3 kroki inicjalizacji przed `module_start`.

**Blokery dla M3** (bez nich proces nie dochodzi do `main`; każdy był w VM błędem krytycznym, zanim
go dodałem):

1. exec ładuje libkernel i startuje w jego wejściu (op-s98.1);
2. 599 ładuje też zależności libkernel;
3. import bez eksportu wiąże się z 0, zamiast przerywać ładowanie (op-s98.2; nowe ustalenie:
   `libSceLibcInternal` importuje `fork` i 9 innych symboli, których libkernel nie eksportuje);
4. sysctl app info `{1, 14, 35, pid}` i `{1, 14, 41}` w adapterze 202 (op-gf6.5);
5. 557/558 `namedobj` (op-gf6.6) i 588 `mname` (op-gf6.8);
6. 0x2000 `MAP_SYSTEM` w 477 i cała pamięć direct z S02: `/dev/dmem0..2`, 586, ioctl
   (op-gf6.7);
7. syscalle FreeBSD wołane od pierwszych kroków: 20, 340, 165, 416, 432, 466, 5, 54
   i pozostałe z punktu 5.

Wywołania, które zwracały `ENOSYS`, a libkernel i biblioteki szły dalej:

- 587 `get_authinfo` (147×), 532 `regmgr_call` (6×), 610 `budget_get_ptype` (3×);
- 487 `cpuset_getaffinity`, 482 `shm_open`;
- 99 `netcontrol`, 113 `socketex`, 538 `evf_create`;
- 593, 602, 612, 653 `blockpool_open`, 253 `issetugid`.

Brakujące urządzenia (`/dev/gc`, `/dev/dipsw`, `/dev/notification*`, `/dev/camera`,
`/dev/rng`) też nie zatrzymują startu. Biblioteki wypisują błąd i idą dalej.

## 1. Stos i auxv przy wejściu (READ, wejście 0x286c8 i funkcja 0x29780)

- Kernel startuje proces w wejściu libkernel (rozdział 04). Rejestry przy wejściu:
  - `%rdi` = wskaźnik na `argc` na stosie (konwencja FreeBSD amd64: `exec_setregs` ustawia
    `%rdi` na stos);
  - `%rbp` libkernel sam zeruje.
- Pierwsze wywołanie to **599**. Jeśli zwróci błąd, libkernel kończy proces pułapką `int $0x44`.
  W VM daje to SIGBUS (MEASURED).
- 0x29780 czyta ze stosu:
  - `argc` z `ap[0]` i `argv` = `ap + 8`;
  - `envp` = `ap + 8 × (argc + 2)`; zapisuje go w globalnej 0x8e420 (`environ`);
  - za zerem kończącym `envp` są pary auxv. Wpisy typów 0–23 zbiera do tablicy na stosie.
- **Z auxv używa tylko `AT_ENTRY` (9).** Zero albo brak kończy proces (`int $0x44`). Innych
  pól auxv nie czyta (READ: jedyny odczyt tablicy to 0x299f7). `AT_PAGESZ`/`AT_PAGESIZES`
  czytają dalej libc i `getpagesize` (S07).
- Na koniec libkernel zeruje rejestry (MMX, AVX, ogólne) i skacze do `AT_ENTRY` z:
  - `%rdi` = ten sam `ap`;
  - `%rsi` = wskaźnik na funkcję sprzątającą 0x2a540 (procedura `atexit` libkernel).

  Zgadza się to z crt orbsdk: wejście dostaje `rdi = ap`, `rsi = cleanup`.
- **procparam:** `sceKernelGetProcParam` (598) i `sceKernelGetCompiledSdkVersion` (598, wersja
  SDK do globalnej 0x617a0) czyta libkernel. Z pól procparam korzysta potem libc, przez wskaźnik
  na `_sceLibcParam` (READ `libSceLibcInternal` 0x28210, 0xaf020). orbsdk opisuje układ: 0x50 B,
  magia „ORBI”, `sdk_version` i wskaźniki `libc_param`, `mem_param`, `fs_param`.
  Kernel zwraca w 598 adres `PT_SCE_PROCPARAM` pliku wykonywalnego (S04, MEASURED w VM).

## 2. Kolejność kroków libkernel (READ, 0x286c8 → 0x29780)

Numery syscalli z S06. „Klasa” to klasa z S06. Kroki w nawiasach kwadratowych są warunkowe.

| # | Krok (adres) | Wywołania kernela | Oczekiwany wynik | Klasa |
|---|---|---|---|---|
| 1 | wejście 0x286d2 | **599** `dynlib_process_needed_and_relocate` | 0; kernel ładuje i relokuje zależności (`libSceLibcInternal`, `libSceGnmDriver`, …) | sony |
| 2 | 0xee40 | **202** sysctl `{CTL_KERN, 37}` (`kern.arandom`), 64 B | dokładnie 64 B, inaczej `abort` | freebsd |
| 3 | 0x29780: stos, `environ`, auxv | — | `AT_ENTRY` ≠ 0 | — |
| 4 | `sceKernelGetCompiledSdkVersion` (0x1a920) | **598** | procparam pliku wykonywalnego | sony |
| 5 | 0x2f640 | 20 `getpid`, 4 `write` (log) | — | freebsd |
| 6 | 0x2afc0, lista modułów | **592** `dynlib_get_list`, **608** `get_info_ex` | uchwyty w kolejności `DT_INIT` | sony |
| 7 | `sceKernelGetAppInfo` (0x1e060) | **202** sysctl `{CTL_KERN, KERN_PROC, 35, pid}`, 0x48 B | struktura app info do 0x8e488 (bit 0x2 w +4 zmienia podpowiedź adresu w `mmap`, S02) | adapter: we FreeBSD 35 to `KERN_PROC_ENV` |
| 8 | `sceKernelTitleWorkaroundIsEnabled` | (sysctl/app info) | — | — |
| 9 | `_malloc_init` (import z libc) | wywołania libc | — | — |
| 10 | `sceKernelIsInSandbox`, `sceKernelGetFsSandboxRandomWord` | **585** `is_in_sandbox`, **602** `randomized_path` | ścieżka `/%s/common/lib/libSceSysmodule.sprx` albo `/system/common/lib/libSceSysmodule.sprx` | sony |
| 11 | 0x332c0, ładowanie libSceSysmodule | **594** `dynlib_load_prx`, **591** `dlsym`, 5/6 open/close, 54 ioctl, 588 `mname` | moduł załadowany | sony/freebsd |
| 12 | 0x29b77, `get_module_info_list` | **592**, **608** | — | sony |
| 13 | `_rtld_allocate_tls_for_primary_thread` (0x2b6d0, 0x292b0) | 477 `mmap` (TLS), **165** `sysarch(AMD64_SET_FSBASE)` | TCB pod `%fs:0` (S04) | adapter/freebsd |
| 14 | 0x33770 | 340 `sigprocmask`, 416 `sigaction`, 454 `_umtx_op` | sygnały i pierwszy wątek | freebsd/undecided |
| 15 | `call_preloaded_init` (0x2a440) | **591**, **649** `get_obj_member`, **652** | `DT_INIT` i `module_start` modułów załadowanych przez 599 | sony |
| 16 | 0x1d50 | **596** `dynlib_do_copy_relocations` | 0 | sony |
| 17 | `sceKernelGetProcParam` | **598** | — | sony |
| 18 | `sceKernelSetProcessName`, `scePthreadSelf/SetName/Setprio` | **464** `thr_set_name`, **466** `rtprio_thread` | — | freebsd |
| 19 | `__sys_workaround8849` | **605** | 0 ustawia flagę 0x71274 | sony |
| 20 | 0x29fe8 | **202** sysctl `{CTL_KERN, KERN_PROC, 41}`, 4 B | wartość 32-bitowa (znaczenie nieznane; we FreeBSD 41 to `KERN_PROC_SIGTRAMP` z pid) | adapter |
| 21 | [sandbox] | **585**, **602** | ścieżka `libSceDbgUBSanitizer.sprx` (warunkowo) | sony |
| 22 | `sceKernelLoadStartModuleForSysmodule` ×2 | **594**, 591, `module_start` | moduły systemowe | sony |
| 23 | `sceSysmoduleIsCameraPreloaded` (dlsym, wywołanie) | 591 | — | sony |
| 24 | `sceKernelGetDirectMemorySize` | **586**(−1), open `/dev/dmem0..2`, ioctl 0x4008800a, **653** `blockpool_open` (S02) | rozmiar puli; błąd = `exit(1)` | sony |
| 25 | `sceKernelAvailableDirectMemorySize` | ioctl 0xc0208016 | — | sony |
| 26 | 0x360e0 | **532** `regmgr_call` | — | sony |
| 27 | `sceSysmodulePreloadModuleForLibkernel` (dlsym, wywołanie) | 591; moduły z sysmodule | — | sony |
| 28 | `sceKernelIsNeoMode`, 0x1e590, 0x1f510 | **587** `get_authinfo` | — | sony |
| 29 | [`sceKernelReserveSystemDirectMemory`] | ioctl 0x4008800a, 0xc010801a | — | sony |
| 30 | skok do `AT_ENTRY` | — | `rdi = ap`, `rsi = 0x2a540` | — |

Sysctl używane przez inicjalizację:

| MIB / nazwa | Gdzie | Oczekiwane |
|---|---|---|
| `{1, 37}` kern.arandom | krok 2 | 64 B |
| `{1, 14, 35, pid}` | krok 7 | 0x48 B app info (Sony) |
| `{1, 14, 41}` | krok 20 | 4 B (Sony) |
| `vm.ps4dev.trcmem_total`, `vm.ps4dev.trcmem_avail` | inicjalizacja dmem (S02) | MIB; brak nie jest błędem |
| `hw.pagesize` | libc, `getpagesize` (S07) | 16384 |
| `vm.budgets.mlock_*`, `kern.dmem.game_budget_limit` | eksporty pamięci (S02) | budżety |

Pliki i urządzenia:

| Ścieżka | Krok |
|---|---|
| `/system/common/lib/libSceLibcInternal.sprx`, `libSceGnmDriver.sprx` (DT_NEEDED libkernel), `libkernel.sprx` | 599 |
| `/system/common/lib/libSceSysmodule.sprx` albo `/<randomized>/common/lib/…` | 10–11 |
| `/system/common/lib/libSceDbgUBSanitizer.sprx` (warunkowo) | 21 |
| `/dev/dmem0`, `/dev/dmem1`, `/dev/dmem2` | 24 (S02) |
| `/dev/dipsw` | `EnableDmemAliasing` (S02), nie w inicjalizacji |

Globalne libkernel ustawiane po drodze (READ):

- 0x8e420 `environ`;
- 0x617a0 wersja SDK;
- 0x8e488 app info;
- 0x8e418 lista modułów;
- 0x71274 flaga workaround 8849;
- 0x71278 / 0x7127c etapy startu;
- 0x5803c / 0x58038 kontener i fd dmem (S02);
- 0x580b0 fd blockpool.

## 3. Inicjalizacja libc (`libSceLibcInternal.sprx`, READ)

`libSceLibcInternal` to libc ładowana do każdego procesu (orbsdk doc-19). Ładuje ją 599 jako
DT_NEEDED libkernel. Homebrew orbsdk ma własną, statyczną libc (MEASURED: `empty.oelf` potrzebuje
tylko `libkernel.prx`). Inicjalizację uruchamia krok 15 libkernel:

1. `_init` (adres 0) uruchamia tablicę z 0x145ff8. Wpis 0x940 tworzy mutex `Atexit`, czyta
   procparam (`_sceLibcParam`) i ustawia muteksy `std::execution`.
2. Konstruktory, od końca tablicy: 0x4baf0, 0x48130 (lokalizacje: `setlocale`, fasety), 0x83260
   (atrybuty wątku głównego i afinicja), 0x829f0.
3. `module_start` (trzeci argument `_init`, S04).

Wywołania kernela libc idą przez libkernel:

- muteksy i warunki `scePthread*` (454 `_umtx_op`);
- afinicja (487 `cpuset_getaffinity`);
- procparam (598);
- wersja SDK (598).

Bez `_sceLibcParam` libc się nie inicjalizuje (orbsdk doc-19).

## 4. Prototyp na gałęzi: prawdziwy libkernel w VM

Gałąź `spike/s05`, nie trafia do `main`.

Zmiany prototypu:

- `imgact_sce.c`: przy `debug.sce_exec_libkernel=1` exec ładuje
  `/system/common/lib/libkernel.sprx` przez loader S04. Startuje w wejściu libkernel, a w
  `AT_ENTRY` daje wejście pliku wykonywalnego; `AT_BASE` = baza libkernel.
- `sce_dynlib*.c`:
  - 599 ładuje zależności każdego załadowanego obiektu;
  - niezwiązany import wiąże się z 0 i trafia do logu.
- Tablica Orbis:
  - FreeBSD (NOPROTO): 3, 20, 121, 232, 240, 331, 340, 416, 431, 432, 433, 454, 455, 464, 466,
    478;
  - zaślepki Sony (`sce_s05.c`, wartości ASSUMED): 585 → 0, 605 → 0, 557 → kolejne id,
    558 → 0, 588 → 0;
  - sysctl 35/41 zwracają zera.
- Wzięte z `spike/s02` (cherry-pick `ca4d8c1`): `/dev/dmem0..2`, 5, 54, 75, 572, 586, 643
  i tłumaczenie bitów 477.
- `tests/orbis/run_s05.py`:
  - obraz VM z lokalnymi bibliotekami 11.00 (`IMAGE_EXTRA`, poza repozytorium);
  - DTrace na wszystkie `syscall:orbis`, z `copyinstr` dla `open`/`dynlib_load_prx` i nazw
    sysctl;
  - kolejne iteracje podają moduły jądra z dysku FAT, więc obraz budowany jest raz.

Przebieg iteracji (każda kończyła się na kolejnym brakującym elemencie):

| Iteracja | Gdzie stanęła | Co dodałem |
|---|---|---|
| 1 | 599: `libkernel: cannot bind ZT4ODD2Ts9o` (`Need_sceLibcInternal`) | 599 ładuje zależności libkernel |
| 2 | 599: `libSceLibcInternal: cannot bind fork` | niezwiązany import → 0 |
| 3 | `getpid` ENOSYS → sysctl app info z pid −1 → `int $0x44` (SIGBUS) | 20, 340 i inne FreeBSD; sysctl 35/41 |
| 4 | 557 ENOSYS → SIGBUS | 557/558 |
| 5 | `mmap(0x880000000, 16 MiB, RW, MAP_ANON \| MAP_SYSTEM)` EINVAL → `mdbg_service(3)` → SIGILL | 0x2000 zdejmowane |
| 6 | 588 ENOSYS → SIGILL | 588 |
| 7 | `open` ENOSYS przy `/dev/dmem*` → „failed to choose direct memory pool” → `exit(1)` | S02: dmem, 5, 54, 586 |
| 8 | **`main` wywołane, kod 7** | — |

Kolejność z ostatniego przebiegu (MEASURED; skrót, pełny log w `obj/s05-r4/s05.txt`):

1. 599 → sysctl `kern.arandom` (64 B) → 598 → 340 → 592 → 608 ×10;
2. 20 + sysctl `{1, 14, 35, pid}` ×2 → 598, 610, 532, 587;
3. 557 + `mmap(0x880000000, 16 MiB, MAP_SYSTEM)` + 588 (sterta libc w pamięci systemowej);
4. 585 → sysctl `kern.smp.cpus` i `{6, 7}` `hw.pagesize` → 432 `thr_self` → `mmap` stosu
   (16 KiB) → 466 → 165 `sysarch` (fsbase) → 416 → 340 ×3;
5. 591 `module_start` dla każdego modułu (ESRCH, bez skutków), sysctl `kern.proc.ptc` (ENOENT),
   `open /dev/console`;
6. 557 ×12 (muteksy libc) → sysctl `kern.sched.cpusetsize` → 487;
7. `open /dev/gc` (ENOENT) i ioctl `/dev/gc` (`Gnm Initialize() error:0`), czyli to
   `libSceGnmDriver`, DT_NEEDED libkernel;
8. sysctl `vm.ps4dev.trcmem_total` (ENOENT) → 586(−1) → open `/dev/dmem0..2` → ioctl 0x4008800a
   → 653 (ENOSYS, „failed to initialize blockpool”);
9. ioctl 0xc0288001 (przydział) → `mmap(0xfe0000000, 64 KiB, prot 0x13, …)` + 588 + `mprotect`
   (0x10, GPU-R);
10. 594 `libSceSysmodule.sprx`, potem 26 modułów preload. Każdy otwiera `/dev/dipsw`; niektóre
    otwierają `/app0/sce_discmap*.plt`, `/dev/notification0/1`, `/dev/camera`, `/dev/rng`;
    `libSceNpCommon` potrzebuje `libSceDipsw` (brak w zrzucie `common/lib`);
11. crt orbsdk: `/data/*-env.txt`;
12. `main` → `_exit(7)`.

## 5. Lista dla kernela (checklista M2/M3)

Co kernel musi dać, żeby oryginalny libkernel z libc doszedł do `main`. Klasy z S06.
✔ oznacza element, który już jest na `main`.

| # | Element | Klasa | Bead |
|---|---|---|---|
| 1 | exec: libkernel z `/system/common/lib`, start w jego wejściu, `AT_ENTRY`, `AT_BASE`, `rdi` = stos | personality | op-s98.1 |
| 2 | 599: zależności wszystkich obiektów, w tym libkernel (`libSceLibcInternal`, `libSceGnmDriver` + ich zależności, 10 modułów) | sony | op-s98.2 |
| 3 | Wiązanie importu bez eksportu: zachowanie konsoli nieznane (prototyp: 0) | sony | **nowy** (S04 dalej) |
| 4 | 592, 608, 598, 591, 649, 594, 596 (dynlib z S04) | sony | ✔ S04 / op-s98.2 |
| 5 | 202: `kern.arandom` 64 B, `hw.pagesize`, `{1, 14, 35, pid}` app info 0x48 B, `{1, 14, 41}` 4 B, `kern.smp.cpus`, `kern.sched.cpusetsize`, `machdep.tsc_freq`, `kern.proc.ptc`, `vm.ps4dev.trcmem_*` | adapter | op-gf6.5 (35), **nowy** (41, ptc, trcmem) |
| 6 | 557/558 | sony | op-gf6.6 |
| 7 | 588 `mname` | sony | op-gf6.8 |
| 8 | 477 z `MAP_SYSTEM`, GPU `prot`, dmem; 73/74; 586; `/dev/dmem0..2`; ioctl S02 | adapter/sony | op-gf6.7 |
| 9 | 653 `blockpool_open` (bez niego libkernel pisze błąd i idzie dalej) | sony | op-gf6.8 |
| 10 | FreeBSD: 3, 4, 5, 6, 20, 54, 121, 165, 232, 240, 331, 340, 416, 431, 432, 433, 454, 455, 464, 466, 478 | freebsd | **nowy** (M3.1: tabela z S06) |
| 11 | 585 `is_in_sandbox` (0), 605 `workaround8849` (0) | sony | **nowy** |
| 12 | 587, 610 (authinfo, ptype) | sony | op-gf6.5 |
| 13 | 532 `regmgr_call`, 612, 593, 602 | sony | **nowy** (usługi M3) |
| 14 | 487 `cpuset_getaffinity`, 482 `shm_open` (COMPAT12), 253 `issetugid` | freebsd | **nowy** (razem z 10) |
| 15 | Urządzenia, których brak nie blokuje: `/dev/gc` (M5), `/dev/dipsw`, `/dev/notification0/1`, `/dev/camera`, `/dev/rng`, `/dev/console` | — | **nowy** (`dipsw` + `console` dla M3) |
| 16 | Pliki: `/app0/sce_discmap*.plt` (montowanie `/app0`) | — | op-gf6.3 |

## 6. Eksperymenty na konsolę

`s05_init_values.c` (E1; buduje się regułami ps4-abi, MEASURED 12 184 B). Payload działa po
inicjalizacji, więc zadaje te same pytania ponownie:

- V1: `kern.arandom` 64 B;
- V2: app info `{1, 14, 35, pid}` (0x48 B, surowo);
- V3: `{1, 14, 41}`;
- V4: auxv procesu przez `{1, 14, 36, pid}`;
- V5: 598, procparam (10 qwordów), wersja SDK;
- V6: 585, 602, 586(−1), 612, 605.

## 7. Otwarte pytania

1. Treść app info (35) i wartości `{1, 14, 41}` (E1 V2, V3).
2. Jak konsola wiąże import bez eksportu (`fork` w `libSceLibcInternal`; libkernel go nie
   eksportuje). Prototyp wiąże go z 0.
3. Które moduły ładuje `sceSysmodulePreloadModuleForLibkernel`.
4. Czy `libSceGnmDriver` (DT_NEEDED libkernel) jest ładowany w każdym procesie i z jakimi
   zależnościami.

## Kroki na Legionie

`ACCEL=kvm python3 tests/orbis/run_s05.py --exe <empty.oelf>` (tylko gałąź `spike/s05`; biblioteki
z lokalnego zrzutu 11.00, nigdy w repozytorium).

## Czas

Około 5 godzin (statycznie 1,5 h, prototyp i 10 przebiegów VM 3,5 h) przy limicie 4 dni.
