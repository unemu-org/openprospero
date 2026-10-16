# S08: build stable/15 i boot w TCG (pomiary z Maca)

Spike `op-5ry.12`. Data: 2026-10-16. Wykonane na MacBooku Pro M5 Pro (18 rdzeni, 64 GiB,
macOS 27.0.1, APFS bez rozróżniania wielkości liter). Na Legionie nic nie było uruchamiane; kroki
do powtórzenia tam są na końcu.

Spike zakładał build z Linuksa na Legionie. Tutaj zrobiony jest odpowiednik na macOS. Oba hosty
używają tej samej ścieżki: upstreamowy `tools/build/make.py` z zewnętrznym LLVM. Różnice między
hostami opisuje sekcja „Mac a Linux”.

## Wynik w skrócie

- **Zmierzone:** z czystego katalogu obj, na niespatchowanym drzewie, `build.sh all` i potem
  `mkimage.sh` dają bootowalny obraz w **1199 s (20 min)**: buildworld 996 s, buildkernel 128 s,
  obraz 75 s.
- **Zmierzone:** obraz bootuje w QEMU 11.1.2 TCG z `-cpu EPYC-Rome`, `-smp 4`, `-m 4G`. Prompt
  `login:` pojawia się po **12,9–13,9 s**, powłoka roota po 15,0–16,0 s (3 przebiegi). Ta druga
  liczba zawiera około 2 s wolnego wpisywania przez skrypt.
- **Zmierzone:** `sysctl debug.kdb.panic=1` daje na konsoli szeregowej pełny backtrace
  (`KDB: stack backtrace:`) i prompt `db>`, a `bt` w DDB działa.
- **Zmierzone:** gdbstub QEMU (`-s -S`) działa z gdb 18.1 z Homebrew: CPU stoi na wektorze resetu
  `0xfff0`, `hbreak mi_startup` i `hbreak vfs_mountroot` trafiają, backtrace ma symbole i numery
  linii.
- **Hipoteza się trzyma, z dwiema poprawkami** (sekcja „Co zmienić w architekturze”):
  1. Na macOS potrzebny był jeden patch w drzewie FreeBSD (`lib/libsysdecode/mktables`). Bez niego
     buildworld się nie kończy.
  2. Nazwa `EPYC-Rome` sama w sobie nie daje „tego samego CPUID na Macu i Legionie”.

## Źródła i wersje

| Rzecz | Wartość | Jak sprawdzone |
|---|---|---|
| FreeBSD | `stable/15` @ `03d26200a599dfab5dfe4a1b5f1d2356d6210ef7` (2026-10-15), klon `--depth 1` | `git log -1` |
| `uname` gościa | `FreeBSD 15.1-STABLE #0 stable/15-03d26200a599-dirty`, `kern.osreldate: 1501503` | konsola |
| Kompilator bazowy drzewa | LLVM 21.1.8 | `lib/clang/include/llvm/Support/VCSRevision.h` |
| Cross toolchain | Homebrew `llvm@21` + `lld@21` 21.1.8 | `brew info` |
| Kompilator hosta | Apple clang z Xcode (`/usr/bin/cc`), wybierany przez `make.py` | log buildu |
| QEMU | 11.1.2 (Homebrew), maszyna `q35` = `pc-q35-11.1` | `qemu-system-x86_64 --version` |
| gdb | 18.1 (Homebrew) | `gdb --version` |

Domyślny `llvm` w Homebrew to 23.1.2. Świadomie użyłem `llvm@21`, żeby wersja zgadzała się
z kompilatorem w drzewie. Nie sprawdzałem, czy LLVM 23 też zbuduje world (to tylko hipoteza).

## Konfiguracja kernela

Plik `kernel/conf/OPENPROSPERO` zawiera `include GENERIC`, `ident OPENPROSPERO` i jawną listę
opcji. Stan opcji w `sys/amd64/conf/GENERIC` na `stable/15`:

| Opcja | W GENERIC stable/15? | Uwagi |
|---|---|---|
| `COMPAT_FREEBSD11` | tak (linia 70) | |
| `KDTRACE_HOOKS` | tak (linia 89) | |
| `KDB` | tak (linia 97) | |
| `KDB_TRACE` | tak (linia 98) | dopisana jawnie, bo to ona drukuje backtrace przy panic |
| `DDB` | **nie** | jest tylko w `sys/conf/std.debug`, który GENERIC na stable nie włącza |
| `GDB` | **nie** | jak wyżej |

Pliki `opt_*.h` zbudowanego kernela potwierdzają, że wszystkie sześć opcji jest aktywnych
(`opt_ddb.h: #define DDB 1`, `opt_gdb.h: #define GDB 1`, `opt_global.h: COMPAT_FREEBSD11,
KDTRACE_HOOKS, KDB`, `opt_kdb.h: KDB_TRACE`).

Konfiguracja nie musi być kopiowana do drzewa FreeBSD. `Makefile.inc1` (linie 1720 i 1801)
uruchamia `config(8)` z `-I '${KERNCONFDIR}' -I '${KRNLCONFDIR}'`. Wystarczy więc
`KERNCONFDIR=<repo>/kernel/conf`, a `include GENERIC` znajdzie plik w `sys/amd64/conf`.

## Skrypty (gałąź `spike/s08`)

- `tools/build/build.sh [world|kernel|all]` wywołuje `make.py` z `TARGET=amd64`,
  `KERNCONF=OPENPROSPERO`, `KERNCONFDIR=kernel/conf` i `-DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP`. Na macOS
  używa `--cross-toolchain=llvm@21`, na Linuksie `--cross-bindir=/usr/lib/llvm-21/bin`. Domyślnie
  przekazuje `--no-clean`, bo bez `--clean` albo `--no-clean` `make.py` zatrzymuje się
  i interaktywnie pyta, czy zrobić czysty build. Na macOS najpierw nakłada patche
  z `tools/build/patches/macos-*.patch`, a gdy patch jest już nałożony, nic nie robi.
- `tools/build/mkimage.sh` robi `installworld`, `installkernel` i `distribution` z `-DNO_ROOT`
  (powstaje METALOG), dopisuje `etc/fstab`, `etc/rc.conf` i `boot/loader.conf`
  (`console="comconsole"`), sortuje METALOG, a potem robi
  `makefs -t ffs -o label=rootfs -o version=2 -o softupdates=1 -s 6g` i `mkimg -s gpt`
  (pmbr, gptboot, `freebsd-ufs/rootfs`), na końcu `qemu-img convert` do QCOW2. To ta sama metoda co
  `release/tools/vmimage.subr`, bez roota, bez `mdconfig` i bez pkgbase. Używa `makefs` i `mkimg`
  zbudowanych w etapie bootstrap.
- `tools/qemu/run.sh` uruchamia `qemu-system-x86_64 -accel $ACCEL -cpu ${CPU:-EPYC-Rome} -machine q35
  -nographic -no-reboot` z dyskiem virtio, domyślnie z `-snapshot`. ACCEL na Linuksie z `/dev/kvm`
  to `kvm`, w pozostałych przypadkach `tcg`. Dodatkowe argumenty przechodzą do QEMU, np. `-s -S`.
- `tools/qemu/smoke.py` to test dymny w samym Pythonie (stdlib). Bootuje obraz, loguje się jako
  root, wypisuje `uname`, `hw.model` i cechy CPU z `dmesg.boot`, wywołuje panic, sprawdza backtrace
  i robi `bt` w DDB. Wypisuje czasy i zapisuje pełny log konsoli. Zwraca 0 tylko wtedy, gdy był
  backtrace.
- `tools/qemu/gdb.sh` uruchamia gdb na `kernel.full` z `set substitute-path /usr/src <checkout>`
  i `target remote :1234`. Kernel jest kompilowany z `-ffile-prefix-map=...=/usr/src`.

## Obejścia (wszystkie potrzebne na macOS)

1. **`lib/libsysdecode/mktables` i `\>` w `sed -E`.** Pierwszy build (`s08-build-1.log`) padł
   w `lib/libsysdecode/flags.c`: `tables.h:20:36: error: '/*' within block comment` i
   `'POLLSTANDARD' macro redefined`. Wygenerowany `tables.h` zawierał surowe linie `#define`
   zamiast `TABLE_ENTRY(...)`. Przyczyna: `mktables` używa GNU-owego `\>` (granica słowa)
   w `sed -E`. `sed` zbudowany w bootstrapie na macOS linkuje regex z libc macOS, który przyjmuje
   `\<` i `\>` tylko z `REG_ENHANCED`, więc podstawienie po cichu nic nie robi. Test:
   `echo 'foo bar' | sed -E 's/foo\>/X/'` daje `foo bar` zarówno dla `/usr/bin/sed`, jak i dla
   bootstrapowego `sed`. Poprawka (`tools/build/patches/macos-libsysdecode-mktables.patch`, dwie
   linie) zastępuje `\>` klasami `[[:alnum:]_]`. Weryfikacja: `tables.h` z poprawionego skryptu
   na macOS jest bajt w bajt taki sam jak z oryginalnego skryptu uruchomionego z GNU sed
   (`diff` pusty, 1847 linii). W `main` FreeBSD jest ten sam kod (sprawdzone na cgit), więc problem
   nie jest specyficzny dla stable/15. Upstreamowe CI (`.github/workflows/cross-bootstrap-tools.yml`)
   na macOS robi tylko `kernel-toolchain` i `buildkernel`, nie `buildworld`, dlatego tego nie łapie.
   Na Linuksie bootstrapowy `sed` linkuje regex z glibc, który obsługuje `\>`, więc patch nie
   powinien być potrzebny (to założenie, niezmierzone).
2. **`makefs` nie jest domyślnie bootstrapowany.** Po zwykłym buildworld w `tmp/legacy` były
   `mkimg`, `pwd_mkdb`, `cap_mkdb` i `install`, ale nie `makefs`. Rozwiązanie bez patcha:
   `-DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP` (`Makefile.inc1`, linia 2642). Upstreamowe CI używa tej
   samej flagi. Dodanie flagi spowodowało ponowny buildworld (814 s, inkrementalnie).
3. **`make.py` pyta interaktywnie**, gdy nie podano `--clean` ani `--no-clean`. Skrypt zawsze
   podaje jedną z tych opcji.
4. Drobne rzeczy bez wpływu na wynik. Ścieżki obj są długie (`$MAKEOBJDIRPREFIX` + pełna ścieżka
   źródeł). `mkimage.sh` wypisuje `bmake: warning: /etc: Permission denied` i tysiące linii
   `./bin missing (created)` (mtree przy `-DNO_ROOT`), to normalne. `uname` ma sufiks `-dirty`,
   bo drzewo jest spatchowane. Checkout na APFS bez rozróżniania wielkości liter nie miał kolizji
   nazw (`git status` czysty po klonie).

## Czasy buildu (Mac, 18 rdzeni, `-j18`)

| Przebieg | buildworld | buildkernel | obraz | Uwagi |
|---|---|---|---|---|
| od zera, nowy `MAKEOBJDIRPREFIX`, niespatchowane drzewo | 996 s | 128 s | 75 s | razem 1199 s; `time -l`: 14576 s user, 2095 s sys, max RSS 3,2 GB |
| inkrementalnie po nieudanym 1. przebiegu | 784 s | 117 s | 65 s | |
| inkrementalnie po dodaniu `WITH_DISK_IMAGE_TOOLS_BOOTSTRAP` | 814 s | — | — | |

Rozmiary: `kernel` 31,6 MB, `kernel.full` 139 MB, obraz raw 6,0 GiB (rzadki), QCOW2 2,6 GB,
katalog obj około 10 GB na jeden komplet.

## Boot w TCG

Polecenie (z `run.sh`):
`qemu-system-x86_64 -accel tcg -cpu EPYC-Rome -m 4G -smp 4 -machine q35 -nographic -no-reboot
-drive file=openprospero.qcow2,format=qcow2,if=virtio -snapshot -netdev user,id=net0
-device virtio-net-pci,netdev=net0`

| Przebieg | loader | `login:` | powłoka | panic |
|---|---|---|---|---|
| obraz z inkrementalnego buildu | 3,6 s | 13,2 s | 15,4 s | 18,4 s |
| obraz z czystego buildu, przebieg 1 | 3,4 s | 13,9 s | 16,0 s | 19,0 s |
| przebieg 2 | 3,3 s | 12,9 s | 15,0 s | 17,9 s |
| przebieg 3 | 3,3 s | 13,0 s | 15,1 s | 18,0 s |
| `-smp 1` | 3,3 s | 12,3 s | 14,4 s | 17,3 s |
| CPU przypięty bez ostrzeżeń (niżej) | 3,3 s | 13,0 s | 15,2 s | 18,1 s |

Czas liczony jest od startu procesu QEMU. „Powłoka” zawiera wpisywanie `root` po znaku co 10 ms.

Kernel widzi:

```
CPU: AMD EPYC-Rome Processor (1000.11-MHz K8-class CPU)
  Origin="AuthenticAMD"  Id=0x830f10  Family=0x17  Model=0x31  Stepping=0
  Features=0x1783fbfd<FPU,DE,PSE,TSC,MSR,PAE,MCE,CX8,APIC,SEP,MTRR,PGE,MCA,CMOV,PAT,PSE36,MMX,FXSR,SSE,SSE2,HTT>
  Features2=0xfed8320b<SSE3,PCLMULQDQ,MON,SSSE3,FMA,CX16,SSE4.1,SSE4.2,MOVBE,POPCNT,AESNI,XSAVE,OSXSAVE,AVX,F16C,RDRAND,HV>
  AMD Features=0x2c500800<SYSCALL,NX,MMX+,Page1GB,RDTSCP,LM>
  AMD Features2=0x177<LAHF,CMP,SVM,CR8,ABM,SSE4A,Prefetch>
  Structured Extended Features=0x219c01a9<FSGSBASE,BMI1,AVX2,SMEP,BMI2,RDSEED,ADX,SMAP,CLFLUSHOPT,CLWB,SHA>
  Structured Extended Features2=0x400004<UMIP,RDPID>
  XSAVE Features=0x5<XSAVEOPT,XINUSE>
Hypervisor: Origin = "TCGTCGTCGTCG"
```

Cechy potrzebne dla Jaguara (PS4) są widoczne: SSE4A, AVX, F16C, BMI1, MOVBE, ABM. Widoczne są też
AVX2, BMI2, SHA, ADX i CLWB z Zen 2. Nie sprawdzałem, czy TCG poprawnie wykonuje `extrq`, `insertq`,
`movntss` i `movntsd` (bit cechy jest, poprawność instrukcji nie jest zmierzona).

## Cechy CPU, których TCG nie obsługuje (QEMU 11.1.2, `-cpu EPYC-Rome`)

QEMU wypisuje tę samą listę 11 cech raz na każdy vCPU:

```
CPUID[eax=80000001h].EDX.fxsr-opt [bit 25]
CPUID[eax=80000001h].ECX.misalignsse [bit 7]
CPUID[eax=80000001h].ECX.osvw [bit 9]
CPUID[eax=80000001h].ECX.topoext [bit 22]
CPUID[eax=80000001h].ECX.perfctr-core [bit 23]
CPUID[eax=80000008h].EBX.clzero [bit 0]
CPUID[eax=80000008h].EBX.ibpb [bit 12]
CPUID[eax=80000008h].EBX.amd-stibp [bit 15]
CPUID[eax=8000000Ah].EDX.nrip-save [bit 3]
CPUID[eax=0Dh,ecx=01h].EAX.xsavec [bit 1]
CPUID[eax=0Dh,ecx=01h].EAX.xsaves [bit 3]
```

Dla użytkownika (kodu Sony) liczą się głównie `xsavec`, `misalignsse` i `clzero`. Reszta to cechy
nadzorcy, wirtualizacji albo mitygacji. Brak `xsavec` jest widoczny w `XSAVE Features=0x5`.

**Alias `EPYC-Rome` zależy od typu maszyny i wersji QEMU** (`-cpu help`: „alias configured by
machine type”). Listy dla wersji jawnych na `q35` (11.1):

- `EPYC-Rome-v1`: te same 11 cech co wyżej.
- `EPYC-Rome-v4` („no XSAVES”): 12 cech (bez `xsaves`, dochodzą `ibrs` i `amd-ssbd`).
- `EPYC-Rome-v5`: 20 cech (dochodzą m.in. `succor`, `overflow-recov`, `lbrv`, `tsc-scale` i inne
  bity SVM).

Model, który w TCG nie daje żadnych ostrzeżeń (zmierzone: 0 linii „TCG doesn't support”), a gość
widzi w nim dokładnie te same linie cech co przy `EPYC-Rome` (md5 linii Features identyczne):

```
EPYC-Rome-v1,-fxsr-opt,-misalignsse,-osvw,-topoext,-perfctr-core,-clzero,-ibpb,-amd-stibp,-nrip-save,-xsavec,-xsaves
```

Wniosek: w TCG QEMU po cichu usuwa te bity, więc gość pod TCG ich nie widzi. Pod KVM na Legionie
(Ryzen 7 7840HS, Zen 4, nadzbiór Zen 2) host je ma, więc gość z gołym `-cpu EPYC-Rome` je zobaczy
(to założenie, do zmierzenia na Legionie). **CPUID na Macu i na Legionie będzie się różnił**, jeśli
nie przypniemy wersji modelu i nie wyłączymy tych cech jawnie.

## Panic i backtrace (TCG)

```
root@openprospero:~ # sysctl debug.kdb.panic=1
debug.kdb.panic: 0panic: kdb_sysctl_panic
cpuid = 3
KDB: stack backtrace:
db_trace_self_wrapper() at db_trace_self_wrapper+0x36/frame 0xfffffe00694469f0
vpanic() at vpanic+0x149/frame 0xfffffe0069446b20
panic() at panic+0x43/frame 0xfffffe0069446b80
kdb_sysctl_panic() at kdb_sysctl_panic+0x7e/frame 0xfffffe0069446bc0
sysctl_root_handler_locked() at sysctl_root_handler_locked+0x9c/frame 0xfffffe0069446c10
sysctl_root() at sysctl_root+0x278/frame 0xfffffe0069446c90
userland_sysctl() at userland_sysctl+0x1b4/frame 0xfffffe0069446d40
sys___sysctl() at sys___sysctl+0x86/frame 0xfffffe0069446e00
amd64_syscall() at amd64_syscall+0x136/frame 0xfffffe0069446f30
fast_syscall_common() at fast_syscall_common+0xf8/frame 0xfffffe0069446f30
--- syscall (202, FreeBSD ELF64, __sysctl), rip = 0x24dfc653fd5a, ...
KDB: enter: panic
Stopped at      kdb_enter+0x33: movq    $0,0x11bc042(%rip)
db> bt
Tracing pid 1250 tid 100111 td 0xfffff800053f6780
kdb_enter() at kdb_enter+0x33/frame 0xfffffe0069446b20
...
```

`debug.kdb.available: ddb`. Wpisu `gdb` nie ma, bo backend GDB w kernelu nie ma skonfigurowanego
portu. Zdalnego backendu GDB z kernela przez drugi port szeregowy nie testowałem. gdbstub QEMU
pokrywa tę potrzebę bez dodatkowej konfiguracji gościa.

## gdbstub QEMU (`-s -S`)

```
$ tools/qemu/run.sh -s -S &
$ gdb -batch kernel.full -ex "target remote :1234" -ex "info registers rip cs" \
      -ex "hbreak mi_startup" -ex continue -ex bt -ex "hbreak vfs_mountroot" -ex continue -ex "bt 8"
rip 0xfff0  cs 0xf000
Thread 1 hit Breakpoint 1, mi_startup () at /usr/src/sys/kern/init_main.c:269
#1  btext () at /usr/src/sys/amd64/amd64/locore.S:86
Thread 3 hit Breakpoint 2, vfs_mountroot () at /usr/src/sys/kern/vfs_mountroot.c:1076
#1  start_init (dummy=<optimized out>) at /usr/src/sys/kern/init_main.c:746
#2  fork_exit (...) at /usr/src/sys/kern/kern_fork.c:1239
#3  fork_trampoline () at /usr/src/sys/amd64/amd64/exception.S:1065
```

Działa. Breakpointy sprzętowe (`hbreak`) trafiają w adresy kernela, zanim kernel zostanie
załadowany. gdb z Homebrew na macOS arm64 nie wymaga podpisu kodu do zdalnego debugowania (podpis
jest potrzebny tylko do debugowania natywnego). `lldb` nie był testowany.

## Mac a Linux

| | macOS (zmierzone) | Linux/Legion (do zrobienia) |
|---|---|---|
| Toolchain | `brew install llvm@21 lld@21` | `clang-21 lld-21` z apt.llvm.org |
| Flaga `make.py` | `--cross-toolchain=llvm@21` | `--cross-bindir=/usr/lib/llvm-21/bin` |
| Kompilator hosta | Apple clang | `cc` (gcc) albo clang |
| Patch `mktables` | potrzebny | prawdopodobnie zbędny (regex glibc obsługuje `\>`) |
| `makefs`/`mkimg` | z bootstrapu (`WITH_DISK_IMAGE_TOOLS_BOOTSTRAP`) | tak samo |
| System plików | APFS bez rozróżniania wielkości liter, bez problemów | ext4/zfs, bez znaczenia |
| Akcelerator | TCG | KVM |

## Kroki na Legionie

Debian/Ubuntu (host Proxmox albo VM-ka z Ubuntu 24.04; KVM wymaga dostępu do `/dev/kvm`):

```sh
sudo apt-get install -y git python3 build-essential bmake libarchive-dev libbz2-dev zlib1g-dev \
    qemu-system-x86 qemu-utils gdb wget lsb-release software-properties-common gnupg
wget -qO /tmp/llvm.sh https://apt.llvm.org/llvm.sh && sudo bash /tmp/llvm.sh 21   # clang-21, lld-21

mkdir -p ~/src/orbkit-dev && cd ~/src/orbkit-dev
git clone --depth 1 -b stable/15 https://git.freebsd.org/src.git freebsd-src
git -C freebsd-src fetch --depth 1 origin 03d26200a599dfab5dfe4a1b5f1d2356d6210ef7
git -C freebsd-src checkout 03d26200a599dfab5dfe4a1b5f1d2356d6210ef7
# repo openprospero z gałęzią spike/s08 (np. git bundle z Maca albo zdalne repo)
cd openprospero && git checkout spike/s08

# 1. build (zapisz czasy i obejścia)
./tools/build/build.sh all 2>&1 | tee ~/s08-linux-build.log
./tools/build/mkimage.sh 2>&1 | tee ~/s08-linux-image.log

# 2. boot w KVM z obrazem zbudowanym na Linuksie
ACCEL=kvm python3 tools/qemu/smoke.py --log ~/kvm-smoke.log
grep -E "^  (Features|AMD Feat|Structured|XSAVE)" ~/kvm-smoke.log   # porównać z TCG

# 3. ten sam obraz co na Macu („koniec, gdy”: ten sam obraz w obu środowiskach)
#    skopiować obj/image/openprospero.qcow2 z Maca, potem:
IMAGE=~/openprospero-mac.qcow2 ACCEL=kvm python3 tools/qemu/smoke.py --log ~/kvm-macimage.log

# 4. CPUID identyczny z TCG
CPU='EPYC-Rome-v1,-fxsr-opt,-misalignsse,-osvw,-topoext,-perfctr-core,-clzero,-ibpb,-amd-stibp,-nrip-save,-xsavec,-xsaves' \
  ACCEL=kvm python3 tools/qemu/smoke.py --log ~/kvm-pinned.log

# 5. wersja QEMU na Legionie (alias EPYC-Rome zależy od wersji)
qemu-system-x86_64 --version; qemu-system-x86_64 -machine help | grep q35
```

Jeśli Proxmox ma inną wersję QEMU niż Mac (11.1.2), punkt 4 jest jedynym sposobem na ten sam CPUID.
Lepiej przypinać też typ maszyny (`-machine pc-q35-X.Y`).

## Co jest zmierzone, a co założone

- Zmierzone: wszystko w sekcjach o buildzie, obrazie, TCG, panicu i gdbstubie (Mac).
- Założone: build na Linuksie bez patcha `mktables`; KVM z `EPYC-Rome` pokaże bity, które TCG
  usuwa; TCG poprawnie wykonuje instrukcje SSE4a.
