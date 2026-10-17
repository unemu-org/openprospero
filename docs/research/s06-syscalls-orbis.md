# S06: numery syscalli Orbis a semantyka FreeBSD

Spike `op-5ry.10`. Data: 2026-10-17. Mac, bez konsoli. Gałąź `spike/s06` od `c138618`.

Oznaczenia:

- **MEASURED**: pomiar w orbdata (arność, ABI-5), podsumowanie ATL-88 albo przebieg VM z wcześniejszych
  spike'ów.
- **READ**: przeczytane w `syscalls.master` FreeBSD, w lokalnej deasemblacji `libkernel.sprx` 11.00
  albo w notatkach S02/S03/S04/S07.
- **ASSUMED**: wniosek, który nie został sprawdzony.

## Wynik w skrócie

**369 numerów: freebsd 215, adapter 10, sony 139, undecided 5.**

Źródła numerów:

- 349 numerów to te, które osiągają eksporty 22 bibliotek PS4 11.00 według ATL-88 etap 1
  (`kernel-syscalls.csv`, MEASURED);
- 20 kolejnych to stuby syscalli w `libkernel.sprx`, których ATL-88 nie osiąga przez żaden eksport,
  bo woła je kod wewnętrzny, na przykład `thr_new` (455) albo 586, 596 i 599 (READ).

Hipoteza się potwierdza. Numery do 531 to w większości FreeBSD 9/11 o tej samej nazwie i zgodnej
arności (195 z 215 klasy freebsd ma zmierzoną arność ≤ prototyp FreeBSD 11). Wyjątki są
w czterech grupach:

1. **Sony wykorzystuje stare sloty 4.3BSD `COMPAT`:** 99, 101, 102, 113, 114, 125 (sieć Sony) i 141
   (`kqueueex`).
2. **Sony ma własny zakres od 532 w górę.** FreeBSD 10/11 zajął te numery innymi wywołaniami
   (`wait6`, `cap_*`, `bindat`… do `fdatasync`), a stable/15 dalszymi (`setcred`, `pdwait`…).
   Tablica personality jest osobna, więc to nie konflikt, ale te numery nigdy nie mogą przejść do
   natywnych `sys_*`.
3. **Adaptery wynikające z modelu Sony:**
   - 16 KiB stron: 65, 73, 74, 78, 477;
   - sysctl: 202;
   - `kevent` z filtrami Sony: 363;
   - identyfikatory zegarów Sony ≥ 15: 232, 234, 235.
4. **Nierozstrzygnięte:** `_umtx_op` (454) i układ `ucontext` (417, 421–423). Rozstrzygają je
   eksperymenty E1/E2.

Bez zmian w `contracts/` (reguła spike'ów). Zadanie M1 `op-5xv.2` przeniesie tabelę z punktu 5
do rekordów.

## 1. Metoda

1. Numery i eksporty z `~/src/orbkit-dev/obj/atl88-summary/orbis/kernel-syscalls.csv` (orbdata
   `e003052`, 1116 wierszy). Nazwy eksportów z NID przez ps4libdoc.
2. Arność z `orbdata/measured/*.json` (`syscalls[].kernel_arity`) porównana z liczbą argumentów
   prototypu w `syscalls.master` FreeBSD 11. Arność mniejsza lub równa prototypowi to zgodny kształt.
   Większa byłaby sprzeczna; takich przypadków nie ma.
3. Nazwy z trzech `syscalls.master`:
   - FreeBSD 9.0 (pin orbatlas `4e26149e5c0c`);
   - FreeBSD 11 (pin `5ed7eb0d97ba`);
   - stable/15 (`03d26200a599`).
4. Nazwy Sony z dwóch źródeł:
   - nazwy eksportów stubów syscalli w libkernel (np. `__sys_namedobj_create`, READ);
   - lista społeczności z `unemups4/data/wiki_syscalls.txt`, oznaczona ASSUMED, gdy jest jedynym
     źródłem.
5. Reguły klasy, w kolejności:
   - fakt z wcześniejszego spike'u (S02, S03, S04, S07, F3);
   - brak natywnego wywołania FreeBSD 9 i 11 pod numerem (albo stary slot `COMPAT`) → `sony`;
   - nazwa Sony inna niż FreeBSD → `sony`;
   - nazwy 9/11/15 zgodne (natywnie albo przez `COMPATn`, które GENERIC ma od 4 do 14) i arność
     zgodna → `freebsd`;
   - semantyczny powód z odczytu (strona 16 KiB, identyfikatory zegarów, struktura) → `adapter`
     albo `undecided`.
6. Inicjalizacja libkernel: statyczna osiągalność z wejścia 0x286c8 po bezpośrednich wywołaniach
   (READ). To jednocześnie górne i dolne ograniczenie. Wywołania pośrednie (np. `pthread_once`
   z funkcją dmem) nie są widoczne; dlatego 586 i 653 dodałem z S02. Kolumna „init” w tabeli.

## 2. Różnice FreeBSD 9 / 11 / stable/15

Numery, które stable/15 obsługuje tylko przez `COMPAT_FREEBSDn` (struktury `ino64`, stary `kevent`
i inne). Wszystkie są w GENERIC, z którego dziedziczy `OPENPROSPERO`:

| nr | wywołanie | stable/15 |
|---|---|---|
| 42 | `pipe` | COMPAT10 (`freebsd10_pipe`) |
| 79, 80 | `getgroups`, `setgroups` | COMPAT14 |
| 188, 189, 190 | `stat`, `fstat`, `lstat` | COMPAT11 |
| 196, 272 | `getdirentries`, `getdents` | COMPAT11 |
| 363 | `kevent` | COMPAT11 (Sony i tak przez adapter S03) |
| 395, 396, 397 | `getfsstat`, `statfs`, `fstatfs` | COMPAT11 |
| 434, 435 | `_umtx_lock`, `_umtx_unlock` | COMPAT10; w FreeBSD 11 usunięte |
| 482 | `shm_open` | COMPAT12 |
| 493 | `fstatat` | COMPAT11 |

Inne różnice wersji:

- **`mcontext_t`:** 800 B wszędzie. Zapasowe pola: 9 ma `mc_spare[6]`; 11 ma `mc_flags`,
  `mc_xfpustate` i `mc_xfpustate_len`; 15 dodaje `mc_tlsbase`. Dotyczy 417 i 421–423 oraz
  dostarczania sygnałów (S05).
- **Zegary:** FreeBSD 9 zna identyfikatory 0–14. stable/15 dodaje 15 `PROCESS_CPUTIME_ID` i 16
  `TAI`. libkernel używa 15 jako zegara do odliczania timeoutu w `sceKernelWaitEqueue` (READ
  0x1acf0), czyli w innym znaczeniu.
- **Nazwa:** 1 to `exit` w 9/11 i `_exit` w 15; to samo wywołanie.

## 3. Numery, którym Sony nadało inne znaczenie

- **Stare sloty `COMPAT` (4.3BSD), nieobsługiwane natywnie:** 99 `netcontrol`, 101 `netabort`,
  102 `netgetsockinfo`, 113 `socketex`, 114 `socketclose`, 125 `netgetiflist`, 141 `kqueueex`
  (nazwy z listy społeczności; 141 też READ).
- **Zakres 532–550, w FreeBSD 10/11 zajęty innymi wywołaniami:**
  - 532 `regmgr_call` (FreeBSD: `wait6`);
  - 533/534 `jitshm_*` (`cap_rights_limit`, `cap_ioctls_limit`);
  - 535/536 `dl_get_*` (`cap_ioctls_get`, `cap_fcntls_limit`);
  - 538–546 `evf_*` (`bindat` … `futimens`);
  - 547 `query_memory_protection` (`utimensat`);
  - 548 `batch_map`, 549/550 `osem_*` (550 to w FreeBSD `fdatasync`; Sony ma `fdatasync` pod 658).
- **Zakres 551–679** nie istnieje w FreeBSD 11, a w stable/15 jest częściowo zajęty: 591
  `setcred`, 592 `exterrctl`, 595/596 `getgroups`/`setgroups`, 601 `pdwait`… (pełna lista
  w tabeli, kolumna stable/15).
- **Ta sama nazwa, inne zachowanie albo niepewne:**
  - 454 `_umtx_op`: orbsdk nie zdołał wywołać surowego 454 spoza tekstu libkernel (doc-8);
    numeracja operacji Sony nieznana;
  - 232/234/235: identyfikatory zegarów.

## 4. Numery inicjalizacji libkernel (do S05)

Statycznie osiągalne z wejścia 0x286c8 (READ, bez wywołań pośrednich), plus 586 i 653 z S02:

> 4, 5, 6, 20, 50, 54, 56, 121, 147, 165, 202, 232, 240, 331, 340, 416, 417, 421, 422, 431,
> 432, 433, 434, 435, 443, 444, 454, 464, 466, 475, 476, 477, 478, 479, 480, 481, 532, 547, 585,
> 586, 587, 588, 591, 592, 594, 595, 596, 598, 599, 601, 602, 605, 608, 616, 617, 649, 652, 653

Spośród nich:

- **nierozstrzygnięte:** 454, 417, 421, 422;
- **adaptery:** 202, 232, 477;
- **sony:** 532, 547, 585–608, 616, 617, 649, 652, 653.

S05 musi je potwierdzić przebiegiem. Eksperyment E1 sprawdza błędy wszystkich numerów klasy
`freebsd` z tej listy.

## 5. Tabela

Kolumny:

- „FreeBSD 9/11”: nazwa w danej wersji, albo `compat`/`unimpl`/`obsol` dla slotu bez natywnego
  wywołania;
- „stable/15”: nazwa, z `(COMPATn)`, gdy jest tylko w kompatybilności;
- „Sony”: nazwa z libkernel albo z listy społeczności;
- „init”: numer z punktu 4;
- „eksporty”: do trzech eksportów, które go osiągają, i liczba pozostałych.

| nr | FreeBSD 9 | FreeBSD 11 | stable/15 | Sony | klasa | dowód | potrzebne | init | eksporty (przykład) |
|---|---|---|---|---|---|---|---|---|---|
| 1 | exit | exit | _exit |  | freebsd | MEASURED VM F3 (`syscalls.c`) | M1 |  | _exit, system |
| 2 | fork | fork | fork |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | system, fork |
| 3 | read | read | read |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | read, sceKernelRead, _read |
| 4 | write | write | write |  | freebsd | MEASURED VM F3 | M1 | tak | sceKernelQueryTraceMemory, sceKernelInternalMapNamedDirectMemory, scePthreadOnce (+75) |
| 5 | open | open | open |  | freebsd | MEASURED VM S02 (`dmem.c`) | S02/M3 | tak | sceKernelSwitchToNeoMode, sceKernelHwHasWlanBt, sceKernelIccReadPowerBootMessage (+42) |
| 6 | close | close | close |  | freebsd | MEASURED VM S03 (`events.c`) | S03/M3 | tak | sceKernelSwitchToNeoMode, sceKernelHwHasWlanBt, sceKernelIccReadPowerBootMessage (+42) |
| 7 | wait4 | wait4 | wait4 |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | wait3, _wait4, wait4 (+2) |
| 9 | link | link | link |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | link |
| 10 | unlink | unlink | unlink |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | sceKernelUnlink, sem_unlink, unlink |
| 12 | chdir | chdir | chdir |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | chdir |
| 13 | fchdir | fchdir | fchdir |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | fchdir |
| 15 | chmod | chmod | chmod |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | sceKernelChmod, chmod |
| 16 | chown | chown | chown |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | chown |
| 20 | getpid | getpid | getpid |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | sceKernelQueryTraceMemory, sceKernelInternalMemoryGetModuleSegmentInfo, sceKernelInternalMapNamedDirectMemory (+83) |
| 21 | mount | mount | mount |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | ? |  | mount |
| 22 | unmount | unmount | unmount |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | unmount |
| 23 | setuid | setuid | setuid |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | setuid |
| 24 | getuid | getuid | getuid |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | getuid |
| 25 | geteuid | geteuid | geteuid |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | geteuid |
| 26 | ptrace | ptrace | ptrace |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | ptrace |
| 27 | recvmsg | recvmsg | recvmsg |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | _recvmsg, recvmsg |
| 28 | sendmsg | sendmsg | sendmsg |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | _sendmsg, sendmsg |
| 29 | recvfrom | recvfrom | recvfrom |  | freebsd | MEASURED arność [6] ≤ 6; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | recv, _recvfrom, recvfrom |
| 30 | accept | accept | accept |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | accept, _accept |
| 31 | getpeername | getpeername | getpeername |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | _getpeername, getpeername |
| 32 | getsockname | getsockname | getsockname |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | _getsockname, getsockname |
| 33 | access | access | access |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | access |
| 34 | chflags | chflags | chflags |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | chflags |
| 35 | fchflags | fchflags | fchflags |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | fchflags |
| 36 | sync | sync | sync |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | ? |  | sync, sceKernelSync |
| 37 | kill | kill | kill |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | kill |
| 39 | getppid | getppid | getppid |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | ? |  | getppid |
| 41 | dup | dup | dup |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | dup |
| 42 | pipe | pipe | pipe (COMPAT10) |  | freebsd | MEASURED arność [0] ≤ 0; READ; stable/15: COMPAT10 | M3 (pliki, rozdz. 07) |  | pipe |
| 43 | getegid | getegid | getegid |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | getegid |
| 44 | profil | profil | profil |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | ? |  | profil |
| 45 | ktrace | ktrace | ktrace |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | ? |  | ktrace |
| 47 | getgid | getgid | getgid |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | getgid |
| 49 | getlogin | getlogin | getlogin |  | freebsd | READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | tylko stub libkernel @0x28d0 (brak w ATL-88) |
| 50 | setlogin | setlogin | setlogin |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? | tak | setlogin |
| 53 | sigaltstack | sigaltstack | sigaltstack |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sigaltstack |
| 54 | ioctl | ioctl | ioctl |  | freebsd | MEASURED VM S02; ioctl urządzeń należą do sterowników | S01/S02 | tak | sceKernelQueryTraceMemory, sceKernelSwitchToNeoMode, sceKernelIccReadPowerBootMessage (+84) |
| 55 | reboot | reboot | reboot |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | sceKernelReboot, reboot, 2wKjID0iGVM |
| 56 | revoke | revoke | revoke |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? | tak | revoke |
| 57 | symlink | symlink | symlink |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | symlink |
| 58 | readlink | readlink | readlink |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | readlink |
| 59 | execve | execve | execve |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | _execve, execvp, system (+3) |
| 60 | umask | umask | umask |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | umask |
| 61 | chroot | chroot | chroot |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | chroot |
| 65 | msync | msync | msync |  | adapter | READ: `msync` odrzuca adres niewyrównany do strony; strona 16 KiB (reguła S07) | S07 |  | sceKernelMsync, msync |
| 66 | vfork | vfork | vfork |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | vfork |
| 73 | munmap | munmap | munmap |  | adapter | MEASURED VM S07: strony 16 KiB | S07 |  | munmap, sceKernelMunmap |
| 74 | mprotect | mprotect | mprotect |  | adapter | MEASURED VM S07/S02: 16 KiB, bity GPU w `prot` | S07/S02 |  | mprotect, sceKernelMprotect |
| 75 | madvise | madvise | madvise |  | freebsd | MEASURED VM S02 (`MADV_FREE`); zwrot budżetu ASSUMED | S02 |  | madvise, sceKernelReleaseFlexibleMemory |
| 78 | mincore | mincore | mincore |  | adapter | READ: `mincore` daje bajt na stronę; strona 16 KiB (reguła S07) | S07 |  | mincore |
| 79 | getgroups | getgroups | getgroups (COMPAT14) |  | freebsd | MEASURED arność [2] ≤ 2; READ; stable/15: COMPAT14 | M1/M3 (system) |  | getgroups |
| 80 | setgroups | setgroups | setgroups (COMPAT14) |  | freebsd | MEASURED arność [2] ≤ 2; READ; stable/15: COMPAT14 | ? |  | setgroups |
| 82 | setpgid | setpgid | setpgid |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | setpgid |
| 83 | setitimer | setitimer | setitimer |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | setitimer |
| 85 | swapon | swapon | swapon |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | swapon |
| 86 | getitimer | getitimer | getitimer |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | getitimer |
| 89 | getdtablesize | getdtablesize | getdtablesize |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | getdtablesize |
| 90 | dup2 | dup2 | dup2 |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | _dup2, dup2 |
| 92 | fcntl | fcntl | fcntl |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | fcntl, sceKernelFcntl, _fcntl |
| 93 | select | select | select |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | select, tcsendbreak |
| 95 | fsync | fsync | fsync |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | sceKernelFsync, fsync |
| 96 | setpriority | setpriority | setpriority |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | setpriority |
| 97 | socket | socket | socket |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | socket |
| 98 | connect | connect | connect |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | _connect, connect |
| 99 | compat accept | compat accept | accept (COMPAT) | netcontrol | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `netcontrol` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_netcontrol | później (sieć) |  | __sys_netcontrol |
| 100 | getpriority | getpriority | getpriority |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | getpriority |
| 101 | compat send | compat send | send (COMPAT) | netabort | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `netabort` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_netabort | później (sieć) |  | __sys_netabort |
| 102 | compat recv | compat recv | recv (COMPAT) | netgetsockinfo | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `netgetsockinfo` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_netgetsockinfo | później (sieć) |  | __sys_netgetsockinfo |
| 104 | bind | bind | bind |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | _bind, bind |
| 105 | setsockopt | setsockopt | setsockopt |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | _setsockopt, setsockopt |
| 106 | listen | listen | listen |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | _listen, listen |
| 113 | compat recvmsg | compat recvmsg | recvmsg (COMPAT) | socketex | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `socketex` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_socketex | później (sieć) |  | __sys_socketex |
| 114 | compat sendmsg | compat sendmsg | sendmsg (COMPAT) | socketclose | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `socketclose` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_socketclose | później (sieć) |  | __sys_socketclose |
| 116 | gettimeofday | gettimeofday | gettimeofday |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | sceKernelGettimeofday, sceKernelGettimezone, gettimeofday |
| 117 | getrusage | getrusage | getrusage |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | getrusage |
| 118 | getsockopt | getsockopt | getsockopt |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | getsockopt, _getsockopt |
| 120 | readv | readv | readv |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | _readv, readv, sceKernelReadv |
| 121 | writev | writev | writev |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) | tak | _writev, writev, sceKernelWritev |
| 122 | settimeofday | settimeofday | settimeofday |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | sceKernelSettimeofday, settimeofday |
| 123 | fchown | fchown | fchown |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | fchown |
| 124 | fchmod | fchmod | fchmod |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | sceKernelFchmod, fchmod |
| 125 | compat recvfrom | compat recvfrom | recvfrom (COMPAT) | netgetiflist | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `netgetiflist` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_netgetiflist | później (sieć) |  | __sys_netgetiflist |
| 126 | setreuid | setreuid | setreuid |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | setreuid |
| 127 | setregid | setregid | setregid |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | setregid |
| 128 | rename | rename | rename |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | sceKernelRename, rename |
| 131 | flock | flock | flock |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | flock, sceKernelFlock |
| 133 | sendto | sendto | sendto |  | freebsd | MEASURED arność [6] ≤ 6; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | send, _sendto, sendto |
| 134 | shutdown | shutdown | shutdown |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | shutdown |
| 135 | socketpair | socketpair | socketpair |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | socketpair |
| 136 | mkdir | mkdir | mkdir |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | sceKernelMkdir, mkdir |
| 137 | rmdir | rmdir | rmdir |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | rmdir, sceKernelRmdir |
| 138 | utimes | utimes | utimes |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | sceKernelUtimes, utimes |
| 140 | adjtime | adjtime | adjtime |  | freebsd | READ: ta sama nazwa w 9/11/15 | ? |  | tylko stub libkernel @0xe90 (brak w ATL-88) |
| 141 | compat getpeername | compat getpeername | getpeername (COMPAT) | kqueueex | sony | READ S03 (`__sys_kqueueex` @0xeb0); w FreeBSD 9/11 stary slot COMPAT `getpeername` | S03 |  | __sys_kqueueex |
| 147 | setsid | setsid | setsid |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) | tak | setsid |
| 165 | sysarch | sysarch | sysarch |  | freebsd | MEASURED VM S04 (`AMD64_SET_FSBASE`) | S04 | tak | amd64_set_fsbase, sysarch |
| 182 | setegid | setegid | setegid |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | setegid |
| 183 | seteuid | seteuid | seteuid |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | seteuid |
| 188 | stat | stat | stat (COMPAT11) |  | freebsd | MEASURED arność [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (pliki, rozdz. 07) |  | execvp, stat, _execvpe (+1) |
| 189 | fstat | fstat | fstat (COMPAT11) |  | freebsd | MEASURED arność [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (pliki, rozdz. 07) |  | _fstat, sceKernelFstat, fstat |
| 190 | lstat | lstat | lstat (COMPAT11) |  | freebsd | MEASURED arność [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (pliki, rozdz. 07) |  | lstat |
| 191 | pathconf | pathconf | pathconf |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | pathconf |
| 192 | fpathconf | fpathconf | fpathconf |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | fpathconf, _fpathconf |
| 194 | getrlimit | getrlimit | getrlimit |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | getrlimit |
| 195 | setrlimit | setrlimit | setrlimit |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | setrlimit |
| 196 | getdirentries | getdirentries | getdirentries (COMPAT11) |  | freebsd | MEASURED arność [4] ≤ 4; READ; stable/15: COMPAT11 | M3 (pliki, rozdz. 07) |  | getdirentries, _getdirentries, sceKernelGetdirentries |
| 202 | __sysctl | __sysctl | __sysctl |  | adapter | MEASURED VM S07: `hw.pagesize`; nazwy Sony `vm.budgets.*`, `kern.dmem.*` (S02) | S07/S02 | tak | sceKernelSwitchToNeoMode, sceKernelGetUtokenNpEnvSwitchingForRcmgr, sceKernelInternalMemoryGetModuleSegmentInfo (+103) |
| 203 | mlock | mlock | mlock |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S02/S07 (pamięć) |  | sceKernelMlock, mlock |
| 204 | munlock | munlock | munlock |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S02/S07 (pamięć) |  | munlock, sceKernelMunlock |
| 206 | futimes | futimes | futimes |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | futimes, sceKernelFutimes |
| 209 | poll | poll | poll |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | poll |
| 232 | clock_gettime | clock_gettime | clock_gettime |  | adapter | READ: `sceKernelWaitEqueue` (0x1acf0) mierzy czas zegarem 15; FreeBSD 9 ma zegary 0–14, stable/15: 15 = `CLOCK_PROCESS_CPUTIME_ID`. Identyfikatory Sony ≥ 15 trzeba tłumaczyć | S05/M3 | tak | sceKernelGetProcessTime, sceKernelClockGettime, sceKernelNotifySystemSuspendResumeProgress (+1) |
| 233 | clock_settime | clock_settime | clock_settime |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | clock_settime, sceKernelNotifySystemSuspendStart |
| 234 | clock_getres | clock_getres | clock_getres |  | adapter | READ: te same identyfikatory zegarów co 232 | S05/M3 |  | clock_getres, sceKernelClockGetres |
| 235 | ktimer_create | ktimer_create | ktimer_create |  | adapter | READ: `ktimer_create` bierze identyfikator zegara (zob. 232) | S05/M3 |  | ktimer_create |
| 236 | ktimer_delete | ktimer_delete | ktimer_delete |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | ktimer_delete |
| 237 | ktimer_settime | ktimer_settime | ktimer_settime |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | ktimer_settime |
| 238 | ktimer_gettime | ktimer_gettime | ktimer_gettime |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | ktimer_gettime |
| 239 | ktimer_getoverrun | ktimer_getoverrun | ktimer_getoverrun |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | ktimer_getoverrun |
| 240 | nanosleep | nanosleep | nanosleep |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) | tak | sceKernelSleep, sleep, sceKernelUsleep (+6) |
| 251 | rfork | rfork | rfork |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | rfork_thread, sceKernelSpawn |
| 253 | issetugid | issetugid | issetugid |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | issetugid |
| 254 | lchown | lchown | lchown |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | lchown |
| 255 | aio_read | aio_read | aio_read |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | aio_read |
| 256 | aio_write | aio_write | aio_write |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | aio_write |
| 272 | getdents | getdents | getdents (COMPAT11) |  | freebsd | MEASURED arność [3] ≤ 3; READ; stable/15: COMPAT11 | M3 (pliki, rozdz. 07) |  | getdents, sceKernelGetdents |
| 274 | lchmod | lchmod | lchmod |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | lchmod |
| 276 | lutimes | lutimes | lutimes |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | lutimes |
| 289 | preadv | preadv | preadv |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | preadv, sceKernelPreadv |
| 290 | pwritev | pwritev | pwritev |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | pwritev, sceKernelPwritev |
| 304 | kldload | kldload | kldload |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | kldload |
| 305 | kldunload | kldunload | kldunload |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | kldunload |
| 306 | kldfind | kldfind | kldfind |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | kldfind |
| 307 | kldnext | kldnext | kldnext |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | kldnext |
| 308 | kldstat | kldstat | kldstat |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | kldstat |
| 309 | kldfirstmod | kldfirstmod | kldfirstmod |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | kldfirstmod |
| 310 | getsid | getsid | getsid |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | tcsetsid, getsid |
| 314 | aio_return | aio_return | aio_return |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | aio_return |
| 315 | aio_suspend | aio_suspend | aio_suspend |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | aio_suspend |
| 316 | aio_cancel | aio_cancel | aio_cancel |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | aio_cancel |
| 317 | aio_error | aio_error | aio_error |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | aio_error |
| 324 | mlockall | mlockall | mlockall |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | S02/S07 (pamięć) |  | sceKernelMlockall, mlockall |
| 325 | munlockall | munlockall | munlockall |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | S02/S07 (pamięć) |  | munlockall, sceKernelMunlockall |
| 326 | __getcwd | __getcwd | __getcwd |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | __getcwd |
| 327 | sched_setparam | sched_setparam | sched_setparam |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sched_setparam |
| 328 | sched_getparam | sched_getparam | sched_getparam |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sched_getparam |
| 329 | sched_setscheduler | sched_setscheduler | sched_setscheduler |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sched_setscheduler |
| 330 | sched_getscheduler | sched_getscheduler | sched_getscheduler |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sched_getscheduler |
| 331 | sched_yield | sched_yield | sched_yield |  | freebsd | MEASURED arność [0] ≤ 0; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | sched_yield, pthread_yield, scePthreadYield |
| 332 | sched_get_priority_max | sched_get_priority_max | sched_get_priority_max |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sched_get_priority_max |
| 333 | sched_get_priority_min | sched_get_priority_min | sched_get_priority_min |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sched_get_priority_min |
| 334 | sched_rr_get_interval | sched_rr_get_interval | sched_rr_get_interval |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sched_rr_get_interval |
| 335 | utrace | utrace | utrace |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | utrace |
| 337 | kldsym | kldsym | kldsym |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | ? |  | kldsym |
| 340 | sigprocmask | sigprocmask | sigprocmask |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | _sigprocmask, pause, pthread_sigmask (+7) |
| 341 | sigsuspend | sigsuspend | sigsuspend |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | _sigsuspend, pause, sigsuspend |
| 343 | sigpending | sigpending | sigpending |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | sigpending |
| 345 | sigtimedwait | sigtimedwait | sigtimedwait |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sigtimedwait |
| 346 | sigwaitinfo | sigwaitinfo | sigwaitinfo |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sigwaitinfo |
| 359 | aio_waitcomplete | aio_waitcomplete | aio_waitcomplete |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | aio_waitcomplete |
| 362 | kqueue | kqueue | kqueue |  | freebsd | MEASURED VM S03 | S03 |  | sceKernelCreateEqueue, kqueue, sceKernelSpawn |
| 363 | kevent | kevent | kevent (COMPAT11) |  | adapter | MEASURED VM S03: 32-bajtowy `kevent`, filtry Sony −13…−23 | S03 |  | sceKernelAddUserEvent, sceKernelAddTimerEvent, sceKernelDeleteGpuExceptionEvent (+17) |
| 378 | nmount | nmount | nmount |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | ? |  | nmount |
| 379 | unimpl | unimpl | obsol | mtypeprotect | sony | READ S02 (`sceKernelMtypeprotect`) | S02 |  | sceKernelMtypeprotect |
| 390 | kenv | kenv | kenv |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | kenv |
| 391 | lchflags | lchflags | lchflags |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | lchflags |
| 392 | uuidgen | uuidgen | uuidgen |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M1/M3 (system) |  | uuidgen, sceKernelUuidCreate |
| 393 | sendfile | sendfile | sendfile |  | freebsd | MEASURED arność [7] ≤ 7; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | sendfile |
| 395 | getfsstat | getfsstat | getfsstat (COMPAT11) |  | freebsd | MEASURED arność [3] ≤ 3; READ; stable/15: COMPAT11 | M3 (pliki, rozdz. 07) |  | getfsstat |
| 396 | statfs | statfs | statfs (COMPAT11) |  | freebsd | MEASURED arność [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (pliki, rozdz. 07) |  | statfs |
| 397 | fstatfs | fstatfs | fstatfs (COMPAT11) |  | freebsd | MEASURED arność [2] ≤ 2; READ; stable/15: COMPAT11 | M3 (pliki, rozdz. 07) |  | fstatfs, _fstatfs |
| 400 | ksem_close | ksem_close | ksem_close |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | ksem_close |
| 401 | ksem_post | ksem_post | ksem_post |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | ksem_post |
| 402 | ksem_wait | ksem_wait | ksem_wait |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | ksem_wait |
| 403 | ksem_trywait | ksem_trywait | ksem_trywait |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | ksem_trywait |
| 404 | ksem_init | ksem_init | ksem_init |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | ksem_init |
| 405 | ksem_open | ksem_open | ksem_open |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | ksem_open |
| 406 | ksem_unlink | ksem_unlink | ksem_unlink |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | ksem_unlink |
| 407 | ksem_getvalue | ksem_getvalue | ksem_getvalue |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | ksem_getvalue |
| 408 | ksem_destroy | ksem_destroy | ksem_destroy |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | ? |  | ksem_destroy |
| 416 | sigaction | sigaction | sigaction |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | system, sigaction, _sigaction |
| 417 | sigreturn | sigreturn | sigreturn |  | undecided | READ: `mcontext_t` ma 800 B w 9, 11 i 15, ale zapasowe pola się zmieniły (9: `mc_spare[6]`; 11: `mc_flags`, `mc_xfpustate`; 15: `mc_tlsbase`). Nie wiadomo, który układ wypełnia userspace Sony | S05/M3 | tak | sigreturn |
| 421 | getcontext | getcontext | getcontext |  | undecided | READ: układ `ucontext`, zob. 417 | S05/M3 | tak | getcontext |
| 422 | setcontext | setcontext | setcontext |  | undecided | READ: układ `ucontext`, zob. 417 | S05/M3 | tak | setcontext |
| 423 | swapcontext | swapcontext | swapcontext |  | undecided | READ: układ `ucontext`, zob. 417 | S05/M3 |  | swapcontext |
| 429 | sigwait | sigwait | sigwait |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sigwait |
| 430 | thr_create | thr_create | thr_create |  | freebsd | READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | tylko stub libkernel @0x1550 (brak w ATL-88) |
| 431 | thr_exit | thr_exit | thr_exit |  | freebsd | READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | tylko stub libkernel @0x1570 (brak w ATL-88) |
| 432 | thr_self | thr_self | thr_self |  | freebsd | READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | tylko stub libkernel @0x1590 (brak w ATL-88) |
| 433 | thr_kill | thr_kill | thr_kill |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | raise, pthread_single_np, scePthreadSuspendAll (+2) |
| 434 | _umtx_lock | unimpl | _umtx_lock (COMPAT10) |  | freebsd | READ: FreeBSD 9 `_umtx_lock`; w 11 usunięte; stable/15 trzyma pod COMPAT10; stub libkernel @0x15d0 | S05/M3 | tak | tylko stub libkernel @0x15d0 (brak w ATL-88) |
| 435 | _umtx_unlock | unimpl | _umtx_unlock (COMPAT10) |  | freebsd | READ: jak 434 (`_umtx_unlock`, COMPAT10); stub @0x15f0 | S05/M3 | tak | tylko stub libkernel @0x15f0 (brak w ATL-88) |
| 441 | ksem_timedwait | ksem_timedwait | ksem_timedwait |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | ksem_timedwait |
| 442 | thr_suspend | thr_suspend | thr_suspend |  | freebsd | READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | tylko stub libkernel @0x1630 (brak w ATL-88) |
| 443 | thr_wake | thr_wake | thr_wake |  | freebsd | READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | tylko stub libkernel @0x1650 (brak w ATL-88) |
| 444 | kldunloadf | kldunloadf | kldunloadf |  | freebsd | READ: ta sama nazwa w 9/11/15 | ? | tak | tylko stub libkernel @0x1670 (brak w ATL-88) |
| 454 | _umtx_op | _umtx_op | _umtx_op |  | undecided | READ: nazwa `_umtx_op` w libkernel; surowego wywołania spoza tekstu libkernel nie dało się wykonać (orbsdk doc-8); numery operacji Sony nieznane | S05/M3 | tak | _umtx_op |
| 455 | thr_new | thr_new | thr_new |  | freebsd | READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | tylko stub libkernel @0x16b0 (brak w ATL-88) |
| 456 | sigqueue | sigqueue | sigqueue |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | sigqueue |
| 457 | kmq_open | kmq_open | kmq_open |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | kmq_open |
| 458 | kmq_setattr | kmq_setattr | kmq_setattr |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | ? |  | kmq_setattr |
| 459 | kmq_timedreceive | kmq_timedreceive | kmq_timedreceive |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | ? |  | kmq_timedreceive |
| 460 | kmq_timedsend | kmq_timedsend | kmq_timedsend |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | później (sieć) |  | kmq_timedsend |
| 461 | kmq_notify | kmq_notify | kmq_notify |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | ? |  | kmq_notify |
| 462 | kmq_unlink | kmq_unlink | kmq_unlink |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | kmq_unlink |
| 464 | thr_set_name | thr_set_name | thr_set_name |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | sceKernelSetProcessName |
| 465 | aio_fsync | aio_fsync | aio_fsync |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | aio_fsync |
| 466 | rtprio_thread | rtprio_thread | rtprio_thread |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | rtprio_thread, sceKernelSetBesteffort |
| 475 | pread | pread | pread |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) | tak | sceKernelHwHasWlanBt, sceKernelPread, pread |
| 476 | pwrite | pwrite | pwrite |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) | tak | pwrite, sceKernelPwrite |
| 477 | mmap | mmap | mmap |  | adapter | MEASURED VM S07/S02: 16 KiB, bity flag/`prot` Sony, fd dmem | S07/S02 | tak | mmap, sceKernelMmap, sceKernelJitMapSharedMemory |
| 478 | lseek | lseek | lseek |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) | tak | lseek, sceKernelLseek |
| 479 | truncate | truncate | truncate |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) | tak | sceKernelTruncate, truncate |
| 480 | ftruncate | ftruncate | ftruncate |  | freebsd | MEASURED arność [2] ≤ 2; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) | tak | sceKernelFtruncate, ftruncate |
| 481 | thr_kill2 | thr_kill2 | thr_kill2 |  | freebsd | READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) | tak | tylko stub libkernel @0x1730 (brak w ATL-88) |
| 482 | shm_open | shm_open | shm_open (COMPAT12) |  | freebsd | MEASURED arność [3] ≤ 3; READ; stable/15: COMPAT12 | M3 (pliki, rozdz. 07) |  | shm_open |
| 483 | shm_unlink | shm_unlink | shm_unlink |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | shm_unlink |
| 484 | cpuset | cpuset | cpuset |  | freebsd | MEASURED arność [1] ≤ 1; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | cpuset |
| 485 | cpuset_setid | cpuset_setid | cpuset_setid |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | cpuset_setid |
| 486 | cpuset_getid | cpuset_getid | cpuset_getid |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | cpuset_getid |
| 487 | cpuset_getaffinity | cpuset_getaffinity | cpuset_getaffinity |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | pthread_getaffinity_np, cpuset_getaffinity |
| 488 | cpuset_setaffinity | cpuset_setaffinity | cpuset_setaffinity |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | S05/M3 (wątki, sygnały, procesy) |  | cpuset_setaffinity, pthread_setaffinity_np |
| 490 | fchmodat | fchmodat | fchmodat |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | fchmodat |
| 491 | fchownat | fchownat | fchownat |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | fchownat |
| 493 | fstatat | fstatat | fstatat (COMPAT11) |  | freebsd | MEASURED arność [4] ≤ 4; READ; stable/15: COMPAT11 | M3 (pliki, rozdz. 07) |  | fstatat |
| 494 | futimesat | futimesat | futimesat |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | futimesat |
| 495 | linkat | linkat | linkat |  | freebsd | MEASURED arność [5] ≤ 5; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | linkat |
| 496 | mkdirat | mkdirat | mkdirat |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | mkdirat |
| 499 | openat | openat | openat |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | openat, _openat |
| 501 | renameat | renameat | renameat |  | freebsd | MEASURED arność [4] ≤ 4; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | renameat |
| 502 | symlinkat | symlinkat | symlinkat |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | symlinkat |
| 503 | unlinkat | unlinkat | unlinkat |  | freebsd | MEASURED arność [3] ≤ 3; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | unlinkat |
| 522 | pselect | pselect | pselect |  | freebsd | MEASURED arność [6] ≤ 6; READ: ta sama nazwa w 9/11/15 | M3 (pliki, rozdz. 07) |  | pselect |
| 532 | — | wait6 | wait6 | regmgr_call | sony | READ: nazwa z listy społeczności `regmgr_call` ≠ FreeBSD `wait6` (ASSUMED) | M3 (usługi) | tak | sceKernelSetDataTransferMode, sceKernelGetGPI, __sys_regmgr_call (+4) |
| 533 | — | cap_rights_limit | cap_rights_limit | jitshm_create | sony | READ S02 (`sceKernelJitCreateSharedMemory`) | rozdz. 05/M3 |  | sceKernelJitCreateSharedMemory |
| 534 | — | cap_ioctls_limit | cap_ioctls_limit | jitshm_alias | sony | READ S02 | rozdz. 05/M3 |  | sceKernelJitCreateAliasOfSharedMemory |
| 535 | — | cap_ioctls_get | cap_ioctls_get | dl_get_list | sony | READ: nazwa z listy społeczności `dl_get_list` ≠ FreeBSD `cap_ioctls_get` (ASSUMED) | S04/M2 |  | __sys_dl_get_list |
| 536 | — | cap_fcntls_limit | cap_fcntls_limit | dl_get_info | sony | READ: nazwa z listy społeczności `dl_get_info` ≠ FreeBSD `cap_fcntls_limit` (ASSUMED) | S04/M2 |  | __sys_dl_get_info |
| 538 | — | bindat | bindat | evf_create | sony | READ: nazwa z listy społeczności `evf_create` ≠ FreeBSD `bindat` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelCreateEventFlag |
| 539 | — | connectat | connectat | evf_delete | sony | READ: nazwa z listy społeczności `evf_delete` ≠ FreeBSD `connectat` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelDeleteEventFlag |
| 540 | — | chflagsat | chflagsat | evf_open | sony | READ: nazwa z listy społeczności `evf_open` ≠ FreeBSD `chflagsat` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelOpenEventFlag |
| 541 | — | accept4 | accept4 | evf_close | sony | READ: nazwa z listy społeczności `evf_close` ≠ FreeBSD `accept4` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelCloseEventFlag |
| 542 | — | pipe2 | pipe2 | evf_wait | sony | READ: nazwa z listy społeczności `evf_wait` ≠ FreeBSD `pipe2` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelWaitEventFlag |
| 543 | — | aio_mlock | aio_mlock | evf_trywait | sony | READ: nazwa z listy społeczności `evf_trywait` ≠ FreeBSD `aio_mlock` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelPollEventFlag |
| 544 | — | procctl | procctl | evf_set | sony | READ: nazwa z listy społeczności `evf_set` ≠ FreeBSD `procctl` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelSetEventFlag |
| 545 | — | ppoll | ppoll | evf_clear | sony | READ: nazwa z listy społeczności `evf_clear` ≠ FreeBSD `ppoll` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelClearEventFlag |
| 546 | — | futimens | futimens | evf_cancel | sony | READ: nazwa z listy społeczności `evf_cancel` ≠ FreeBSD `futimens` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelCancelEventFlag |
| 547 | — | utimensat | utimensat | query_memory_protection | sony | READ S02 | S02 | tak | sceKernelQueryMemoryProtection, _is_signal_return, sceKernelIsStack |
| 548 | — | numa_getaffinity | obsol | batch_map | sony | READ S02 | S02 |  | sceKernelBatchMap, sceKernelBatchMap2 |
| 549 | — | numa_setaffinity | obsol | osem_create | sony | READ: nazwa z listy społeczności `osem_create` ≠ FreeBSD `numa_setaffinity` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelCreateSema |
| 550 | — | fdatasync | fdatasync | osem_delete | sony | READ: nazwa z listy społeczności `osem_delete` ≠ FreeBSD `fdatasync` (ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelDeleteSema |
| 551 | — | — | fstat | osem_open | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `osem_open` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_osem_open | S05/M3 (wątki, procesy) |  | sceKernelOpenSema, __sys_osem_open |
| 552 | — | — | fstatat | osem_close | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `osem_close` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_osem_close | S05/M3 (wątki, procesy) |  | sceKernelCloseSema, __sys_osem_close |
| 553 | — | — | fhstat | osem_wait | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `osem_wait` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelWaitSema |
| 554 | — | — | getdirentries | osem_trywait | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `osem_trywait` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelPollSema |
| 555 | — | — | statfs | osem_post | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `osem_post` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelSignalSema |
| 556 | — | — | fstatfs | osem_cancel | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `osem_cancel` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelCancelSema |
| 557 | — | — | getfsstat | namedobj_create | sony | READ S03 (`sceKernelCreateEqueue`) | S03/M3 |  | scePthreadCondInit, __sys_namedobj_create, scePthreadBarrierInit (+7) |
| 558 | — | — | fhstatfs | namedobj_delete | sony | READ S03 | S03/M3 |  | pthread_rwlock_destroy, __sys_namedobj_delete, pthread_cond_setname_np (+5) |
| 559 | — | — | mknodat | set_vm_container | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `set_vm_container` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelSetVmContainer |
| 560 | — | — | kevent | debug_init | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `debug_init` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_debug_init | M1 (diagnostyka, rozdz. 10) |  | __sys_debug_init |
| 561 | — | — | cpuset_getdomain | suspend_process | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `suspend_process` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | __sys_suspend_process, sceKernelSuspendProcess |
| 562 | — | — | cpuset_setdomain | resume_process | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `resume_process` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | __sys_resume_process, sceKernelResumeProcess |
| 563 | — | — | getrandom | opmc_enable | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `opmc_enable` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_opmc_enable | M1 (diagnostyka, rozdz. 10) |  | __sys_opmc_enable |
| 564 | — | — | getfhat | opmc_disable | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `opmc_disable` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_opmc_disable | M1 (diagnostyka, rozdz. 10) |  | __sys_opmc_disable |
| 565 | — | — | fhlink | opmc_set_ctl | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `opmc_set_ctl` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_opmc_set_ctl | M1 (diagnostyka, rozdz. 10) |  | __sys_opmc_set_ctl |
| 566 | — | — | fhlinkat | opmc_set_ctr | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `opmc_set_ctr` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_opmc_set_ctr | M1 (diagnostyka, rozdz. 10) |  | __sys_opmc_set_ctr |
| 567 | — | — | fhreadlink | opmc_get_ctr | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `opmc_get_ctr` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_opmc_get_ctr | M1 (diagnostyka, rozdz. 10) |  | __sys_opmc_get_ctr |
| 568 | — | — | funlinkat | budget_create | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `budget_create` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelCreateBudget |
| 569 | — | — | copy_file_range | budget_delete | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `budget_delete` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelDeleteBudget |
| 570 | — | — | __sysctlbyname | budget_get | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `budget_get` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelGetResource, sceKernelGetResourceLimit, sceKernelGetResourceOne |
| 571 | — | — | shm_open2 | budget_set | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `budget_set` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelSetBudget |
| 572 | — | — | shm_rename | virtual_query | sony | READ S02; MEASURED VM (`dmem.c`) | S02 |  | sceKernelVirtualQuery |
| 573 | — | — | sigfastblock | mdbg_call | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `mdbg_call` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | sceKernelDebugInjectProcessEvent, mdbg_call, sceKernelDebugGetSdkLogText (+4) |
| 585 | — | — | timerfd_create | is_in_sandbox | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `is_in_sandbox` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel is_in_sandbox | M3 (usługi) | tak | is_in_sandbox, sceKernelIsInSandbox |
| 586 | — | — | timerfd_gettime | dmem_container | sony | READ S02 (inicjalizacja dmem libkernel); MEASURED VM | S02/S05 | tak | tylko stub libkernel @0x1c50 (brak w ATL-88) |
| 587 | — | — | timerfd_settime | get_authinfo | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_authinfo` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel get_authinfo | M3 (usługi) | tak | scePthreadMutexSetspinloops, pthread_mutex_setspinloops_np, scePthreadMutexGetyieldloops (+12) |
| 588 | — | — | kcmp | mname | sony | READ S02 (`Map*Named*`) | S02 | tak | sceKernelInternalMapNamedDirectMemory, sceKernelSetVirtualRangeName, sceKernelMapNamedDirectMemory (+2) |
| 591 | — | — | setcred | dynlib_dlsym | sony | MEASURED VM S04 | S04 | tak | sceKernelDlsym |
| 592 | — | — | exterrctl | dynlib_get_list | sony | MEASURED VM S04; konsola (orbsdk) | S04/S05 | tak | sceKernelGetModuleList, sceKernelGetModuleListInternal |
| 593 | — | — | inotify_add_watch_at | dynlib_get_info | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `dynlib_get_info` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S04/M2 |  | tylko stub libkernel @0x1cf0 (brak w ATL-88) |
| 594 | — | — | inotify_rm_watch | dynlib_load_prx | sony | MEASURED VM S04 | S04 | tak | __sys_dynlib_load_prx |
| 595 | — | — | getgroups | dynlib_unload_prx | sony | MEASURED VM S04 | S04 | tak | sceKernelStopUnloadModule, GQli4UAXTfQ |
| 596 | — | — | setgroups | dynlib_do_copy_relocations | sony | MEASURED VM S04 | S04/S05 | tak | tylko stub libkernel @0x1d50 (brak w ATL-88) |
| 598 | — | — | jail_remove_jd | dynlib_get_proc_param | sony | MEASURED VM S04 | S04/S05 | tak | scePthreadMutexSetspinloops, pthread_mutex_setspinloops_np, sceKernelGetProcParam (+13) |
| 599 | — | — | unimpl | dynlib_process_needed_and_relocate | sony | MEASURED VM S04 | S04/S05 | tak | tylko stub libkernel @0x1d90 (brak w ATL-88) |
| 600 | — | — | pdrfork | sandbox_path | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `sandbox_path` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (usługi) |  | sceKernelSandboxPath |
| 601 | — | — | pdwait | mdbg_service | sony | MEASURED konsola (op 7) i VM F3 | F3 | tak | sceKernelQueryTraceMemory, sceKernelDebugGpuPaDebugIsInProgress, sceKernelSetProcessProperty (+84) |
| 602 | — | — | renameat2 | randomized_path | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `randomized_path` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_randomized_path | M3 (usługi) | tak | sceKernelGetFsSandboxRandomWord, __sys_randomized_path, sceKernelRandomizedPath |
| 603 | — | — | pdopenpid | rdup | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `rdup` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_rdup | M3 (usługi) |  | __sys_rdup, sceKernelRdup |
| 604 | — | — | pddupfd | dl_get_metadata | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `dl_get_metadata` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_dl_get_metadata | S04/M2 |  | __sys_dl_get_metadata |
| 605 | — | — | pdptrace | workaround8849 | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `workaround8849` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_workaround8849 | M3 (usługi) | tak | __sys_workaround8849 |
| 606 | — | — | — | is_development_mode | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `is_development_mode` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_is_development_mode | M3 (usługi) |  | __sys_is_development_mode |
| 607 | — | — | — | get_self_auth_info | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_self_auth_info` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel get_self_auth_info | M3 (usługi) |  | get_self_auth_info |
| 608 | — | — | — | dynlib_get_info_ex | sony | MEASURED VM S04 | S04/S05 | tak | sceKernelGetModuleInfoInternal |
| 609 | — | — | — | budget_getid | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `budget_getid` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelGetBudget |
| 610 | — | — | — | budget_get_ptype | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `budget_get_ptype` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelGetProcessType |
| 611 | — | — | — | get_paging_stats_of_all_threads | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_paging_stats_of_all_threads` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | sceKernelGetPagingStatsOfAllThreads |
| 612 | — | — | — | get_proc_type_info | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_proc_type_info` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_get_proc_type_info | S05/M3 (wątki, procesy) |  | __sys_get_proc_type_info |
| 613 | — | — | — | get_resident_count | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_resident_count` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | sceKernelGetResidentCount |
| 614 | — | — | — | prepare_to_suspend_process | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `prepare_to_suspend_process` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelPrepareToSuspendProcess |
| 615 | — | — | — | get_resident_fmem_count | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_resident_fmem_count` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelGetResidentFmemCount |
| 616 | — | — | — | thr_get_name | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `thr_get_name` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) | tak | sceKernelGetThreadName, pthread_getname_np, sceKernelGetProcessName |
| 617 | — | — | — | set_gpo | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `set_gpo` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (usługi) | tak | sceKernelSetGPO |
| 618 | — | — | — | get_paging_stats_of_all_objects | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_paging_stats_of_all_objects` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | sceKernelGetPagingStatsOfAllObjects |
| 619 | — | — | — | test_debug_rwmem | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `test_debug_rwmem` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_test_debug_rwmem | M1 (diagnostyka, rozdz. 10) |  | __sys_test_debug_rwmem |
| 620 | — | — | — | free_stack | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `free_stack` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | -PNB3tfnD8c |
| 621 | — | — | — | suspend_system | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `suspend_system` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelSuspendSystem |
| 622 | — | — | — | ipmimgr_call | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `ipmimgr_call` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel ipmimgr_call | M3 (usługi) |  | ipmimgr_call |
| 623 | — | — | — | get_gpo | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_gpo` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (usługi) |  | sceKernelGetGPO |
| 624 | — | — | — | get_vm_map_timestamp | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_vm_map_timestamp` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel get_vm_map_timestamp | M1 (diagnostyka, rozdz. 10) |  | get_vm_map_timestamp |
| 625 | — | — | — | opmc_set_hw | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `opmc_set_hw` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_opmc_set_hw | M1 (diagnostyka, rozdz. 10) |  | __sys_opmc_set_hw |
| 626 | — | — | — | opmc_get_hw | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `opmc_get_hw` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_opmc_get_hw | M1 (diagnostyka, rozdz. 10) |  | __sys_opmc_get_hw |
| 627 | — | — | — | get_cpu_usage_all | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_cpu_usage_all` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | sceKernelGetCpuUsageAll, sceKernelGetCpuUsage |
| 628 | — | — | — | mmap_dmem | sony | READ S02 (`sceKernelMapDirectMemory2`) | S02 |  | sceKernelMapDirectMemory2 |
| 629 | — | — | — | physhm_open | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `physhm_open` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel physhm_open | S02/M3 (pamięć) |  | physhm_open |
| 630 | — | — | — | physhm_unlink | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `physhm_unlink` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel physhm_unlink | S02/M3 (pamięć) |  | physhm_unlink |
| 631 | — | — | — | resume_internal_hdd | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `resume_internal_hdd` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | __sys_resume_internal_hdd |
| 632 | — | — | — | thr_suspend_ucontext | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `thr_suspend_ucontext` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | pthread_suspend_user_context_np |
| 633 | — | — | — | thr_resume_ucontext | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `thr_resume_ucontext` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | pthread_resume_user_context_np |
| 634 | — | — | — | thr_get_ucontext | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `thr_get_ucontext` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | pthread_get_user_context_np |
| 635 | — | — | — | thr_set_ucontext | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `thr_set_ucontext` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | pthread_set_user_context_np |
| 636 | — | — | — | set_timezone_info | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `set_timezone_info` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (usługi) |  | sceKernelSetTimezoneInfo |
| 637 | — | — | — | set_phys_fmem_limit | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `set_phys_fmem_limit` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel set_phys_fmem_limit | S02/M3 (pamięć) |  | sceKernelSetPhysFmemLimit, set_phys_fmem_limit |
| 638 | — | — | — | utc_to_localtime | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `utc_to_localtime` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (usługi) |  | sceKernelConvertUtcToLocaltime |
| 639 | — | — | — | localtime_to_utc | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `localtime_to_utc` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (usługi) |  | sceKernelConvertLocaltimeToUtc |
| 640 | — | — | — | set_uevt | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `set_uevt` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_set_uevt | M3 (usługi) |  | __sys_set_uevt |
| 641 | — | — | — | get_cpu_usage_proc | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_cpu_usage_proc` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | sceKernelGetCpuUsageProc2, sceKernelGetCpuUsageProc, sceKernelGetCpuUsageThread |
| 642 | — | — | — | get_map_statistics | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_map_statistics` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | sceKernelInternalGetMapStatistics |
| 643 | — | — | — | enable_dmem_aliasing | sony | READ S02; MEASURED VM | S02 |  | sceKernelEnableDmemAliasing, sceKernelEnableDmemAliasing2, RbhD-epf6c0 (+1) |
| 646 | — | — | — | get_kernel_mem_statistics | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_kernel_mem_statistics` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | sceKernelInternalGetKmemStatistics |
| 647 | — | — | — | get_sdk_compiled_version | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_sdk_compiled_version` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel get_sdk_compiled_version | M3 (usługi) |  | get_sdk_compiled_version, sceKernelGetCompiledSdkVersionByPath |
| 648 | — | — | — | app_state_change | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `app_state_change` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | tylko stub libkernel @0x22f0 (brak w ATL-88) |
| 649 | — | — | — | dynlib_get_obj_member | sony | MEASURED VM S04 | S04/S05 | tak | dynlib_get_obj_member, sceKernelStopUnloadModule |
| 650 | — | — | — | budget_get_ptype_of_budget | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `budget_get_ptype_of_budget` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelGetProcessTypeOfBudget |
| 651 | — | — | — | prepare_to_resume_process | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `prepare_to_resume_process` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelPrepareToResumeProcess |
| 652 | — | — | — | process_terminate | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `process_terminate` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) | tak | sceKernelTerminateProcess |
| 653 | — | — | — | blockpool_open | sony | READ S02 (inicjalizacja dmem) | S02/S05 | tak | blockpool_open |
| 654 | — | — | — | blockpool_map | sony | READ S02 | S02 |  | blockpool_map, sceKernelMemoryPoolCommit |
| 655 | — | — | — | blockpool_unmap | sony | READ S02 | S02 |  | blockpool_unmap, sceKernelMemoryPoolDecommit |
| 656 | — | — | — | dynlib_get_info_for_libdbg | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `dynlib_get_info_for_libdbg` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_dynlib_get_info_for_libdbg | S04/M2 |  | __sys_dynlib_get_info_for_libdbg |
| 657 | — | — | — | blockpool_batch | sony | READ S02 | S02 |  | blockpool_batch, sceKernelMemoryPoolBatch |
| 658 | — | — | — | fdatasync | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `fdatasync` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel fdatasync | ? |  | sceKernelFdatasync, fdatasync |
| 659 | — | — | — | dynlib_get_list2 | sony | MEASURED VM S04 | S04 |  | sceKernelGetModuleList, __sys_dynlib_get_list2 |
| 660 | — | — | — | dynlib_get_info2 | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `dynlib_get_info2` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_dynlib_get_info2 | S04/M2 |  | __sys_dynlib_get_info2 |
| 661 | — | — | — | aio_submit | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `aio_submit` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (pliki) |  | tylko stub libkernel @0x2450 (brak w ATL-88) |
| 662 | — | — | — | aio_multi_delete | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `aio_multi_delete` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (pliki) |  | sceKernelAioDeleteRequest, sceKernelAioDeleteRequests |
| 663 | — | — | — | aio_multi_wait | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `aio_multi_wait` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (pliki) |  | sceKernelAioWaitRequest |
| 664 | — | — | — | aio_multi_poll | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `aio_multi_poll` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (pliki) |  | sceKernelAioPollRequest, sceKernelAioPollRequests |
| 665 | — | — | — | aio_get_data | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `aio_get_data` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (pliki) |  | tylko stub libkernel @0x24d0 (brak w ATL-88) |
| 666 | — | — | — | aio_multi_cancel | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `aio_multi_cancel` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (pliki) |  | sceKernelAioCancelRequests, sceKernelAioCancelRequest |
| 667 | — | — | — | get_bio_usage_all | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_bio_usage_all` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M1 (diagnostyka, rozdz. 10) |  | sceKernelGetBioUsageAll |
| 668 | — | — | — | aio_create | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `aio_create` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (pliki) |  | tylko stub libkernel @0x2530 (brak w ATL-88) |
| 669 | — | — | — | aio_submit_cmd | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `aio_submit_cmd` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (pliki) |  | sceKernelAioSubmitReadCommands, sceKernelAioSubmitWriteCommands, sceKernelAioSubmitReadCommandsMultiple (+1) |
| 670 | — | — | — | aio_init | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `aio_init` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | M3 (pliki) |  | sceKernelAioInitializeImpl |
| 671 | — | — | — | get_page_table_stats | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_page_table_stats` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel get_page_table_stats | M1 (diagnostyka, rozdz. 10) |  | get_page_table_stats, sceKernelGetPageTableStats |
| 672 | — | — | — | dynlib_get_list_for_libdbg | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `dynlib_get_list_for_libdbg` (unemups4 `data/wiki_syscalls.txt`, ASSUMED); stub libkernel __sys_dynlib_get_list_for_libdbg | S04/M2 |  | __sys_dynlib_get_list_for_libdbg |
| 673 | — | — | — | blockpool_move | sony | READ S02 | S02 |  | sceKernelMemoryPoolMove |
| 674 | — | — | — | virtual_query_all | sony | READ S02 | S02 |  | sceKernelVirtualQueryAll |
| 675 | — | — | — | reserve_2mb_page | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `reserve_2mb_page` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelReserve2mbPage |
| 676 | — | — | — | cpumode_yield | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `cpumode_yield` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S05/M3 (wątki, procesy) |  | sceKernelYieldCpumode |
| 677 | — | — | — | get_phys_page_size | sony | READ: brak natywnego wywołania FreeBSD 9/11; nazwa z listy społeczności `get_phys_page_size` (unemups4 `data/wiki_syscalls.txt`, ASSUMED) | S02/M3 (pamięć) |  | sceKernelGetPhysPageSize |
| 678 | — | — | — |  | sony | READ: brak natywnego wywołania FreeBSD 9/11 | ? |  | uepHNAxXJ6s |
| 679 | — | — | — |  | sony | READ: brak natywnego wywołania FreeBSD 9/11 | ? |  | iWe19fLnD0Y |

## 6. Eksperymenty na konsolę (`tests/experiments/`, oczekiwane wyniki puste)

Budują się regułami ps4-abi (`build_payload` z `tests/orbis/build.py`; MEASURED: 13 736 i 10 952 B,
bez relokacji i bez bajtów zapisywalnych).

- `s06_edge.c` (E1): każdy numer klasy `freebsd` z inicjalizacji libkernel z wejściem brzegowym
  (zły fd, NULL, zły kod). Odpowiedź FreeBSD 11.4 jest w każdej linii. Do tego `clock_gettime`
  dla zegarów 0–20 i `clock_getres` dla 13–20. Inny errno przenosi numer do `adapter`.
- `s06_umtx_ctx.c` (E2):
  - U1: `_umtx_op` przez eksport libkernel, tylko operacje, które nie mogą zablokować (0, 1, 2,
    3, 11, 15, 16 i nieznane 27, 40, 100), plus surowe 454 z payloadu;
  - U2: `getcontext` przez eksport libkernel i wypis `mcontext`, z którego widać, który układ
    (9, 11 czy 15) wypełnia Sony.

## 7. Liczby

| klasa | z ATL-88 (349) | tylko stub libkernel (20) | razem |
|---|---|---|---|
| freebsd | 203 | 12 | 215 |
| adapter | 10 | 0 | 10 |
| sony | 131 | 8 | 139 |
| undecided | 5 | 0 | 5 |

Zastrzeżenia:

- **Klasa `freebsd` to w 195 przypadkach zgodny kształt (MEASURED arność), nie zachowanie.**
  Zachowanie sprawdza E1, i tylko dla numerów inicjalizacji.
- Część numerów `freebsd` wymaga polityki, nie tłumaczenia:
  - `kld*` (304–309, 337, 444), `mount` (21, 22, 378), `reboot` (55), `swapon` (85), `chroot`
    (61) i `ktrace` (45) proces Sony powinien dostawać odmowę (decyzja do rozdziału 03,
    ASSUMED);
  - `fork`/`vfork`/`rfork` (2, 66, 251) muszą skopiować albo wyzerować `p_emuldata`
    personality.
- 3 numery `sony` nie mają nazwy: 678 i 679 są osiągane przez eksporty bez nazwy (NID
  `uepHNAxXJ6s`, `iWe19fLnD0Y`); 677 to `get_phys_page_size`.

## Kroki na Legionie

Brak.

## Czas

Około 2,5 godziny przy limicie 5 dni.
