# S17: DTrace systrace dla personality Orbis

Spike `op-5ry.21`. Data: 2026-10-16. Mac (M5 Pro), QEMU 11.1.2 TCG, FreeBSD `stable/15` @
`03d26200a599`, obraz i skrypty z S08. Wszystko poniżej zostało zmierzone w gościu, chyba że
napisano „założenie”.

## Wynik w skrócie

- **Hipoteza trzyma się w części dotyczącej mechanizmu.** Tabele generowane z `syscalls.master`
  dają *_systrace_args.c* z typami argumentów. Sondy dają argumenty, wynik i `errno`, a personality
  nie ma ani linii kodu tracingu w ścieżce syscalla. Sondę odpala wspólny `syscallenter()`
  (`sys/kern/subr_syscall.c`) dla każdego ABI.
- **Hipoteza nie trzyma się w szczegółach, co ma znaczenie dla rozdziałów 02 i 10:**
  1. **Nazwa.** Provider nie nazywa się `systrace_orbis`. Każde ABI rejestruje provider `syscall`,
     a ABI rozróżnia pole *module*. Sondy to `syscall:orbis:<nazwa>:entry|return`, tak samo jak
     `syscall:linux:read:entry` dla Linuksa. `systrace_orbis` to nazwa modułu kernela.
     `dtrace -l -n 'systrace_orbis:::entry'` → `No probe matches description`.
  2. **Zmiana poza `sys/compat`.** `sys/cddl/dev/systrace/systrace.c` zna tylko ABI wpisane w nim
     na sztywno w `#ifdef` (native, linux, linux32, freebsd32). Dla nowego ABI potrzebny jest
     ogólny hak, 20 linii w jednym pliku (`SYSTRACE_ABI_HEADER`, opis niżej). Alternatywą bez haka
     jest własna kopia około 150 linii providera w `sys/compat/orbis` (nie zrobione; łamie zasadę
     jednego źródła).
  3. **Błąd w upstreamie (zmierzony).** Moduły systrace dla ABI innych niż natywne
     (`systrace_linux`, `systrace_freebsd32`) nie zależą od natywnego modułu `systrace`, a tylko on
     ustawia `systrace_probe_func`. Wystarczy `kldload linux64 systrace_linux`, a potem
     `dtrace -n 'syscall:linux::entry'` i dowolny syscall Linuksa: wywołanie wskaźnika NULL i panic.
     Hak z punktu 2 dodaje tę zależność dla Orbis.
  4. **`imgact_elf` nie przyjmie `e_type` Sony.** `imgact_elf.c:1142` odrzuca każdy `e_type` inny
     niż `ET_EXEC` i `ET_DYN`, zanim zapyta brandy. Zarówno `execsw`, jak i aktywator ELF64 są
     `static`. Mechanizm brandów (`elf_brand_list`) nie wystarcza; personality potrzebuje własnego
     aktywatora (`EXEC_SET`). Prototyp ma minimalny aktywator w `sys/compat/orbis`, bez zmian
     w drzewie.
  5. **Narzędzia oparte na libproc nie działają z procesem Sony.** `dtrace -c` daje
     `failed to control pid …`, `truss` daje `ABI Orbis ELF64 for pid … is not supported`.
     Sondy działają, kiedy dtrace jest uruchomiony osobno i filtruje po `execname` albo `pid`.
- **Nieznany syscall** zwraca `ENOSYS` (nie `SIGSYS`) i daje jedną linię w logu kernela z PID,
  nazwą, numerem i `rip`, z limitem 10 linii na sekundę. Daje też sondę SDT `orbis:::nosys`.
- **Build bez zmian w drzewie FreeBSD.** Moduły `orbis.ko` i `systrace_orbis.ko` budują się
  z repozytorium przez mechanizm `LOCAL_MODULES` w `kern.post.mk`, razem z `buildkernel`.

## Jak to jest zrobione dla Linuksa i freebsd32 (stable/15)

| Element | Linux (amd64) | freebsd32 | Generowane? |
|---|---|---|---|
| Tabela | `sys/amd64/linux/syscalls.master` | `sys/kern/syscalls.master` (wspólna) | ręcznie |
| Konfiguracja generatora | `sys/amd64/linux/syscalls.conf` | `sys/compat/freebsd32/syscalls.conf` (`abi_flags`, `abi_func_prefix=freebsd32_`, …) | ręcznie |
| Reguła | `sys/amd64/linux/Makefile`: `GENERATED_PREFIX=linux_`, `.include "../../conf/sysent.mk"` | `sys/compat/freebsd32/Makefile` | — |
| Generator | `sys/tools/syscalls/main.lua` (flua; `make sysent`) | to samo | — |
| Wynik | `linux_{proto.h,syscall.h,syscalls.c,sysent.c,systrace_args.c}` | `freebsd32_*` | **tak, commitowane do drzewa** |
| Provider | `sys/cddl/dev/systrace/systrace.c` z `-DLINUX_SYSTRACE` (`sys/modules/dtrace/systrace_linux`) | `-DFREEBSD32_SYSTRACE` | ręcznie, blok `#ifdef` na ABI |
| Odpalenie sondy | `syscallenter()`: `if (se->sy_entry != 0) (*systrace_probe_func)(sa, …)` | to samo | wspólne |

Co robi `systrace.c` dla ABI innego niż natywne (zmierzone czytaniem kodu):

- `systrace_provide()` tworzy sondy `syscall:<MODNAME>:<SYSCALLNAMES[i]>:entry|return`
  (`PROVNAME` jest zawsze `"syscall"`).
- `systrace_enable()` wpisuje id sondy do `SYSENT[n].sy_entry` / `sy_return` i ustawia
  `sy_systrace_args_func = systrace_args` (wygenerowana funkcja ABI).
- Funkcję `systrace_probe()`, która konwertuje argumenty i woła `dtrace_probe()`, instaluje do
  `systrace_probe_func` **tylko** wariant natywny (`#ifdef NATIVE_ABI` w `systrace_load()`).
  Moduł ABI jest więc zależny od modułu natywnego, choć tego nie deklaruje.
- Sonda `return` dostaje `arg0 = arg1 = error ? -1 : td_retval[0]`, a `errno` w D czyta
  `td_errno`.
- Pola `sysentvec` i `sysent`, których to dotyczy: `sv_table`, `sv_size`, `sv_syscallnames`
  i `sv_fetch_syscall_args` (ustawia `sa->callp`); w `struct sysent`: `sy_entry`, `sy_return`
  i `sy_systrace_args_func`.

Generator na Macu: brew `lua@5.4` uruchamia `main.lua` i odtwarza wszystkie 5 plików Linuksa
**bajt w bajt** (`cmp` na `linux_*`). Lua 5.5 nie działa: `config.lua:159: attempt to assign to
const variable 'nextline'`. flua to Lua 5.4.

## Prototyp (gałąź `spike/s17`)

Kod w repozytorium, w układzie drzewa FreeBSD:

| Plik | Rola | Generowany? |
|---|---|---|
| `kernel/sys/compat/orbis/syscalls.master` | `_exit` (1), `write` (4), `orbis_test` (700), reszta 0–699 `UNIMPL` | ręcznie |
| `kernel/sys/compat/orbis/syscalls.conf` | prefiksy `orbis_`, `ORBIS_SYS_` | ręcznie |
| `kernel/sys/compat/orbis/orbis_{proto.h,syscall.h,syscalls.c,sysent.c,systrace_args.c}` | tabele i opis argumentów dla DTrace | **tak**, `tools/build/sysent.sh` |
| `kernel/sys/compat/orbis/orbis_sysvec.c` | `sysentvec`, aktywator, `orbis_nosys`, `sys_orbis_test`, SDT `orbis:::nosys` | ręcznie (269 linii) |
| `kernel/sys/compat/orbis/orbis_systrace.h` | 6 makr dla haka `SYSTRACE_ABI_HEADER` | ręcznie (25 linii) |
| `kernel/sys/modules/orbis/Makefile` | moduł personality | ręcznie |
| `kernel/sys/modules/systrace_orbis/Makefile` | upstreamowy `systrace.c` z `-DSYSTRACE_ABI_HEADER=<compat/orbis/orbis_systrace.h>` | ręcznie |
| `tools/build/patches/systrace-abi-header.patch` | jedyna zmiana w drzewie FreeBSD | — |
| `tests/orbis/s17/` | program testowy (asm + skrypt linkera + `build.sh`), scenariusz `run_s17.py` | — |
| `tools/diagnostics/orbis-syscalls.d` | skrypt D: wejście, wynik, errno, nieznane syscalle | — |

### `sysentvec`

`orbis_sysvec` to kopia natywnego `elf64_freebsd_sysvec_la48` (albo `_la57`) zrobiona przy
ładowaniu modułu. Daje to układ stosu, trampolinę sygnałów i shared page. Kopia zmienia:
`sv_table`/`sv_size`/`sv_syscallnames` (tabele orbis), `sv_fetch_syscall_args` (natywny
`cpu_fetch_syscall_args` z przekierowaniem `nosys_sysent` na `orbis_nosys`), `sv_name =
"Orbis ELF64"`, `sv_flags &= ~SV_SIGSYS` i `sv_coredump = NULL`.

Dwie pułapki znalezione w trakcie:

- **Wygenerowane wpisy `UNIMPL` mają `sy_thrcnt = SY_THR_ABSENT`.** `syscall_thread_enter()`
  podmienia je wtedy na natywny `nosys_sysent` (`kern_syscalls.c:100`). Samo podstawienie `sy_call`
  nie wystarcza, trzeba też ustawić `SY_THR_STATIC`.
- **`elf64_coredump()` wymaga `p_elf_brandinfo`.** Bez brandu ELF zrzut rdzenia dał panic
  w `elf64_puthdr` (`fault virtual address = 0x4`). Prototyp wyłącza zrzuty; docelowy `imgact_sce`
  musi to rozwiązać.

### Aktywator obrazu

Bierze ELF64 x86-64 z `e_type == 0xFE10` i nagłówkiem `PT_SCE_PROCPARAM`. Mapuje segmenty
`PT_LOAD` wyrównane do strony pod ich `p_vaddr` (`vm_map_insert` COW z obiektu vnode, tak jak
`imgact_aout.c`), robi `exec_map_stack` i skacze do `e_entry`. Bez relokacji, dynlib i auxv. To
zalążek `imgact_sce` z rozdziału 04. Bez modułu ten sam plik daje `Exec format error`
(zmierzone).

### Program testowy

`tests/orbis/s17/build.sh` asembluje i linkuje statyczny ELF przez `llvm@21`/`lld@21`. Skrypt
linkera ma `PHDRS { … procparam 0x61000001; }`, a na końcu Python ustawia `e_type = 0xFE10`.
`llvm-readelf`: `Type: OS Specific: (fe10)`, `LOAD 0x000000 0x400000 … R E 0x1000`,
`<unknown>: 0x61000001 … 0x40`.

Nie użyłem orbsdk `tools/orbis-elf.py`. Oczekuje on zlinkowanego PIE z metadanymi dynlib, czego
loader prototypu nie obsługuje. Program wywołuje kolejno: `write`, `orbis_test(7,"hello",35)`,
`orbis_test(-1,…)`, nieznany 650, nieznany 5000 i `_exit`, a kod wyjścia to maska nieudanych
sprawdzeń. Zmierzone: `rc=0`.

## Dowody (konsola szeregowa, `s17-console-4.log` i `-5.log`)

```
root@openprospero:~/s17 # ./systrace_test            (bez modułu)
-sh: ./systrace_test: Exec format error
root@openprospero:~/s17 # kldload orbis && ./systrace_test; echo rc=$?
orbis: hello from an ET_SCE_EXEC_ASLR image
rc=0
orbis: pid 1250 (systrace_test): unknown syscall 650, rip 0x400121
orbis: pid 1250 (systrace_test): unknown syscall 5000, rip 0x400134

root@openprospero:~/s17 # kldload systrace_orbis && kldstat | grep -E 'systrace|dtrace'
 5    1 0xffffffff82a2a000     2224 systrace_orbis.ko
 6    1 0xffffffff82a2d000     91cc systrace.ko          <- zależność z haka
 7    2 0xffffffff82a37000    3fbe0 dtrace.ko

root@openprospero:~/s17 # dtrace -l -n 'syscall:orbis::' | head -5
   ID   PROVIDER            MODULE                          FUNCTION NAME
    4    syscall             orbis                                #0 entry
    5    syscall             orbis                                #0 return
    6    syscall             orbis                             _exit entry
    7    syscall             orbis                             _exit return
(1402 sondy = 701 numerów × entry/return)

root@openprospero:~/s17 # dtrace -lv -n 'syscall:orbis:orbis_test:entry'
        Argument Types
                args[0]: int
                args[1]: userland char *
                args[2]: uint64_t
(return: args[0]: int, args[1]: int)

root@openprospero:~/s17 # dtrace -q -n 'syscall:orbis:orbis_test:entry { printf("entry a=%d s=%s c=%d\n",
    arg0, copyinstr(arg1), arg2); }' -n 'syscall:orbis:orbis_test:return { printf("return %d errno %d\n",
    (int)arg0, errno); }' -o /tmp/t1.out & sleep 8; ./systrace_test; ...
entry a=7 s=hello c=35
return 42 errno 0
entry a=-1 s=hello c=0
return -1 errno 22

root@openprospero:~/s17 # dtrace -q -s ./orbis-syscalls.d ...   (z kldload sdt)
1250 systrace_test write(0x1, 0x40014b, 0x2c, 0x0, 0x0)
1250 systrace_test write = 44 errno 0
1250 systrace_test orbis_test(0x7, 0x400177, 0x23, 0x0, 0x0)
1250 systrace_test orbis_test = 42 errno 0
1250 systrace_test orbis_test(0xffffffffffffffff, 0x400177, 0x0, 0x0, 0x0)
1250 systrace_test orbis_test = -1 errno 22
1250 systrace_test #650(0x0, 0x0, 0x0, 0x0, 0x0)
1250 systrace_test unknown syscall 650 rip 0x400121
1250 systrace_test #650 = -1 errno 78
1250 systrace_test unknown syscall 5000 rip 0x400134
1250 systrace_test _exit(0x0, 0x0, 0x0, 0x0, 0x0)

syscall:freebsd:write:entry /execname == "systrace_test"/  -> nic
syscall:orbis:write:entry   /execname == "systrace_test"/  -> orbis write fd=1 len=44

dmesg -c; 40 × ./systrace_test (80 nieznanych wywołań); dmesg | grep -c 'unknown syscall'
10

dtrace -c ./systrace_test ...  -> dtrace: failed to control pid 1282: process exited with status 0
truss ./systrace_test          -> truss: ABI Orbis ELF64 for pid 1285 is not supported
```

Uwagi do dowodów:

- Numer 5000 jest poza tabelą (`sv_size = 701`), więc nie ma dla niego sondy systrace. Widać go
  tylko przez SDT `orbis:::nosys` i log. Numer 650 w tabeli ma sondę `#650` bez argumentów, bo
  `UNIMPL` ma `narg = 0`.
- `errno 78` to `ENOSYS`, a `errno 22` to `EINVAL`.
- `kern.lognosys: 0`. Linia pochodzi z `orbis_nosys()` (`log(LOG_WARNING)` + `ppsratecheck`), nie
  z natywnego `nosys`.
- `orbis:::nosys` wymaga `sdt.ko`. Ładuje go `dtraceall`, ale nie zależność `systrace_orbis`.
  Pierwszy przebieg bez `sdt` dał `probe description orbis:::nosys does not match any probes`.

## Błąd w upstreamie: moduł systrace ABI bez natywnego `systrace`

Pierwszy przebieg z providerem (`s17-console-3.log`, jeszcze bez zależności w haku) skończył się
panic przy pierwszym `orbis_test`:

```
fault virtual address = 0x0 ... instruction pointer = 0x20:0
??() at 0/frame 0xfffffe0069405f30
fast_syscall_common() at fast_syscall_common+0xf8
--- syscall (700, Orbis ELF64, orbis_test), rip = 0x4000ed ...
```

Ten sam błąd odtworzony na **niezmienionym** Linux compat (`s17-linux-repro-2.log`). Program testowy
to statyczny ELF bez noty ABI z `EI_OSABI = 3`:

```
root@openprospero:~/s17 # kldload linux64 systrace_linux; kldstat | grep -E 'systrace|dtrace'
 7    1 0xffffffff82a65000     9024 systrace_linux.ko
 8    1 0xffffffff82a6f000    3fbe0 dtrace.ko
root@openprospero:~/s17 # dtrace -q -n 'syscall:linux::entry { @[probefunc] = count(); }' ... ; ./linux_test
Fatal trap 12: page fault while in kernel mode ... instruction pointer = 0x20:0
--- syscall (1, Linux ELF64, linux_write), rip = 0x401018 ...
```

Przyczyna: `kldload systrace_linux` ładuje `dtrace.ko` jako zależność. Wtedy `/dev/dtrace/dtrace`
już istnieje, więc libdtrace nie ładuje `dtraceall` (`dt_open.c:1123`: tylko przy `ENOENT`).
Natywny `systrace.ko` nie jest więc załadowany i `systrace_probe_func == NULL`, a `sy_entry` jest
już ustawione. Poprawka dla Orbis (w haku): `MODULE_DEPEND(mod, systrace, 1, 1, 1)`. Ta sama linia
naprawiłaby `systrace_linux`, `systrace_linux32` i `systrace_freebsd32`. Nadaje się na zgłoszenie
do FreeBSD.

## Co dotknęło drzewa FreeBSD

Dokładnie jeden plik: `sys/cddl/dev/systrace/systrace.c`, +20 linii
(`tools/build/patches/systrace-abi-header.patch`):

1. Nowa gałąź `#elif defined(SYSTRACE_ABI_HEADER)` z `#include SYSTRACE_ABI_HEADER`. Nagłówek ABI
   dostarcza `MODNAME`, `MAXSYSCALL`, `SYSCALLNAMES` i `SYSENT` oraz dołącza wygenerowane
   `*_systrace_args.c`.
2. Deklaracja modułu `SYSTRACE_ABI_MODULE` z zależnościami od `SYSTRACE_ABI_DEPEND`, natywnego
   `systrace`, `dtrace` i `opensolaris`. Potrzebne są dwa poziomy makr, bo `MODULE_DEPEND`
   stringifikuje argumenty (`#mdepend`) bez ich rozwinięcia.

W haku nie ma nazw OpenProspero; ten sam hak obsłuży `prospero`. Reszta nie zmienia drzewa:

- Build modułów idzie przez `kern.post.mk` `LOCAL_MODULES` (`-DWITH_LOCAL_MODULES
  LOCAL_MODULES_DIR=<repo>/kernel/sys/modules LOCAL_MODULES="orbis systrace_orbis"`). Przy
  cross-buildzie `Makefile.inc1:740` czyści `LOCAL_MODULES`, chyba że podano `WITH_LOCAL_MODULES`.
  Moduły instalują się razem z kernelem do `/boot/kernel`, a `.debug` do `/usr/lib/debug`.
- Generator syscalli jest używany bez zmian. Jedyna niedogodność: nazwy funkcji z prefiksem `sys_`
  są wybierane przez sztywne wzorce `^linux` i `^freebsd` w `init_sysent.lua` i `sysproto_h.lua`.
  Dla Orbis handler nazywa się więc `sys_orbis_test`, a nie `orbis_test`. To kosmetyka, ale żeby
  to zmienić, trzeba by ruszyć generator.
- Aktywator, `sysentvec` i nosys są w całości w `sys/compat/orbis`.

## Co zmienić w architekturze

1. **Rozdział 10, Decyzje, pierwszy punkt.** „Personality dostarcza provider `systrace_orbis`”
   zastąpić zdaniem: „Personality dostarcza moduł `systrace_orbis`, który rejestruje sondy
   `syscall:orbis:<syscall>:entry|return` (provider `syscall`, moduł `orbis`, tak jak
   `syscall:linux:…`); wymaga ogólnego haka `SYSTRACE_ABI_HEADER` w `sys/cddl/dev/systrace/systrace.c`
   (ADR) i zależności od natywnego `systrace`.” Tabelę „Elementy” poprawić tak samo.
2. **Rozdział 10.** Dopisać, że `dtrace -c`/`-p` (libproc) i `truss` nie obsługują procesu Sony.
   Tracing personality działa z `dtrace` uruchomionym osobno (filtr `pid`/`execname`). Wpływ na
   `ustack()` i provider `pid` jest nieznany (to założenie; nowy spike).
3. **Rozdział 02, „Haki poza sys/compat tylko przez ADR”.** Znana kandydatka numer jeden to hak
   `SYSTRACE_ABI_HEADER` w `systrace.c` (20 linii, nadaje się do upstreamu). W tabeli „Elementy”
   wiersz „`imgact` / brand ELF: `imgact_elf.c`, `elf_brand_list`” jest niewykonalny w tej postaci:
   `imgact_elf` odrzuca `e_type` Sony przed brandami. Personality potrzebuje własnego aktywatora
   (`EXEC_SET`, w rozdziale 04 to `imgact_sce`), nie wpisu w `elf_brand_list`.
4. **Rozdział 02, build.** Personality budowana jako `LOCAL_MODULES` z `kernel/sys/modules` nie
   wymaga zmian w drzewie FreeBSD poza hakami.
5. **Rozdział 03, „Rozpoznanie ABI przy exec”.** Prototyp potwierdza, że rozpoznanie po `e_type`
   oraz `PT_SCE_PROCPARAM` działa jako osobny aktywator. Własny aktywator musi też dać rdzeń
   (`sv_coredump`), bo `elf64_coredump` wymaga `p_elf_brandinfo`.

## Instrukcja: dodanie syscalla i jego sondy

1. Dopisać wpis do `kernel/sys/compat/orbis/syscalls.master` (STD z sygnaturą, ewentualnie
   NOPROTO dla wywołań identycznych z FreeBSD).
2. `tools/build/sysent.sh` (Lua 5.4) generuje tabele i `orbis_systrace_args.c`. Wynik trzeba
   commitować.
3. Napisać handler `sys_<nazwa>()` w `sys/compat/orbis`.
4. Przebudować kernel (`tools/build/build.sh kernel`). Sondy `syscall:orbis:<nazwa>:entry|return`
   z typami argumentów powstają same; nie trzeba pisać kodu tracingu.
5. Dla miejsc, których nie widać w syscallu (ioctl, dynlib, nieznane urządzenie), dodać
   `SDT_PROBE_DEFINEn(orbis, …)` w kodzie personality. Wymaga to `sdt.ko` (ładuje go `dtraceall`).

## Co jest zmierzone, a co założone

- Zmierzone: wszystko w sekcjach „Dowody”, „Błąd w upstreamie” i „Co dotknęło drzewa”, poza tym:
  regeneracja tabel Linuksa przez `lua@5.4` dała identyczne pliki.
- Założone: alternatywa „kopia providera w `sys/compat/orbis`” ma około 150 linii (szacunek
  z `systrace.c`, nie napisana); KVM zachowa się tak samo (nie testowane); wpływ braku libproc na
  `ustack()` i provider `pid`.

## Czas

Około 1,5 godziny, przy limicie 2 dni.
