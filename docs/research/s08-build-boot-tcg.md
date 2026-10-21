# S08: building stable/15 and booting in TCG (measurements from the Mac)

Spike `op-5ry.12`. Date: 2026-10-16. Done on a MacBook Pro M5 Pro (18 cores, 64 GiB,
macOS 27.0.1, APFS without case sensitivity). Nothing was run on the Legion; the steps to repeat it
there are at the end.

The spike assumed a build from Linux on the Legion. Here the equivalent on macOS was done. Both hosts
use the same path: the upstream `tools/build/make.py` with an external LLVM. The differences between
the hosts are described in the section "Mac and Linux".

## Summary

- **Measured:** from a clean obj directory, on an unpatched tree, `build.sh all` and then
  `mkimage.sh` give a bootable image in **1199 s (20 min)**: buildworld 996 s, buildkernel 128 s,
  image 75 s.
- **Measured:** the image boots in QEMU 11.1.2 TCG with `-cpu EPYC-Rome`, `-smp 4`, `-m 4G`. The
  `login:` prompt appears after **12,9–13,9 s**, the root shell after 15,0–16,0 s (3 runs). This second
  figure includes about 2 s of slow typing by the script.
- **Measured:** `sysctl debug.kdb.panic=1` gives a full backtrace on the serial console
  (`KDB: stack backtrace:`) and the `db>` prompt, and `bt` in DDB works.
- **Measured:** the QEMU gdbstub (`-s -S`) works with gdb 18.1 from Homebrew: the CPU stops at the reset
  vector `0xfff0`, `hbreak mi_startup` and `hbreak vfs_mountroot` hit, and the backtrace has symbols and
  line numbers.
- **The hypothesis holds, with two corrections** (section "What to change in the architecture"):
  1. On macOS one patch in the FreeBSD tree was needed (`lib/libsysdecode/mktables`). Without it
     buildworld does not finish.
  2. The name `EPYC-Rome` alone does not give "the same CPUID on the Mac and the Legion".

## Sources and versions

| Item | Value | How checked |
|---|---|---|
| FreeBSD | `stable/15` @ `03d26200a599dfab5dfe4a1b5f1d2356d6210ef7` (2026-10-15), clone `--depth 1` | `git log -1` |
| Guest `uname` | `FreeBSD 15.1-STABLE #0 stable/15-03d26200a599-dirty`, `kern.osreldate: 1501503` | console |
| Base compiler of the tree | LLVM 21.1.8 | `lib/clang/include/llvm/Support/VCSRevision.h` |
| Cross toolchain | Homebrew `llvm@21` + `lld@21` 21.1.8 | `brew info` |
| Host compiler | Apple clang from Xcode (`/usr/bin/cc`), selected by `make.py` | build log |
| QEMU | 11.1.2 (Homebrew), machine `q35` = `pc-q35-11.1` | `qemu-system-x86_64 --version` |
| gdb | 18.1 (Homebrew) | `gdb --version` |

The default `llvm` in Homebrew is 23.1.2. I deliberately used `llvm@21`, so the version matches the
compiler in the tree. I did not check whether LLVM 23 also builds the world (this is only a hypothesis).

## Kernel configuration

The file `kernel/conf/OPENPROSPERO` contains `include GENERIC`, `ident OPENPROSPERO` and an explicit
list of options. The state of the options in `sys/amd64/conf/GENERIC` on `stable/15`:

| Option | In GENERIC stable/15? | Notes |
|---|---|---|
| `COMPAT_FREEBSD11` | yes (line 70) | |
| `KDTRACE_HOOKS` | yes (line 89) | |
| `KDB` | yes (line 97) | |
| `KDB_TRACE` | yes (line 98) | added explicitly, because it is the one that prints the backtrace on panic |
| `DDB` | **no** | only in `sys/conf/std.debug`, which GENERIC does not enable on stable |
| `GDB` | **no** | as above |

The `opt_*.h` files of the built kernel confirm that all six options are active
(`opt_ddb.h: #define DDB 1`, `opt_gdb.h: #define GDB 1`, `opt_global.h: COMPAT_FREEBSD11,
KDTRACE_HOOKS, KDB`, `opt_kdb.h: KDB_TRACE`).

The configuration does not have to be copied into the FreeBSD tree. `Makefile.inc1` (lines 1720 and 1801)
runs `config(8)` with `-I '${KERNCONFDIR}' -I '${KRNLCONFDIR}'`. So `KERNCONFDIR=<repo>/kernel/conf`
is enough, and `include GENERIC` finds the file in `sys/amd64/conf`.

## Scripts (branch `spike/s08`)

- `tools/build/build.sh [world|kernel|all]` calls `make.py` with `TARGET=amd64`,
  `KERNCONF=OPENPROSPERO`, `KERNCONFDIR=kernel/conf` and `-DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP`. On macOS it
  uses `--cross-toolchain=llvm@21`, on Linux `--cross-bindir=/usr/lib/llvm-21/bin`. By default it passes
  `--no-clean`, because without `--clean` or `--no-clean` `make.py` stops and interactively asks whether
  to do a clean build. On macOS it first applies the patches from `tools/build/patches/macos-*.patch`, and
  when a patch is already applied, it does nothing.
- `tools/build/mkimage.sh` runs `installworld`, `installkernel` and `distribution` with `-DNO_ROOT`
  (this produces METALOG), appends `etc/fstab`, `etc/rc.conf` and `boot/loader.conf`
  (`console="comconsole"`), sorts METALOG, and then runs
  `makefs -t ffs -o label=rootfs -o version=2 -o softupdates=1 -s 6g` and `mkimg -s gpt`
  (pmbr, gptboot, `freebsd-ufs/rootfs`), and at the end `qemu-img convert` to QCOW2. This is the same method as
  `release/tools/vmimage.subr`, without root, without `mdconfig` and without pkgbase. It uses `makefs` and `mkimg`
  built in the bootstrap stage.
- `tools/qemu/run.sh` runs `qemu-system-x86_64 -accel $ACCEL -cpu ${CPU:-EPYC-Rome} -machine q35
  -nographic -no-reboot` with a virtio disk, by default with `-snapshot`. ACCEL on Linux with `/dev/kvm`
  is `kvm`, otherwise `tcg`. Extra arguments are passed to QEMU, e.g. `-s -S`.
- `tools/qemu/smoke.py` is a smoke test in pure Python (stdlib). It boots the image, logs in as
  root, prints `uname`, `hw.model` and the CPU features from `dmesg.boot`, triggers a panic, checks the backtrace
  and runs `bt` in DDB. It prints the times and saves the full console log. It returns 0 only when a
  backtrace was present.
- `tools/qemu/gdb.sh` runs gdb on `kernel.full` with `set substitute-path /usr/src <checkout>`
  and `target remote :1234`. The kernel is compiled with `-ffile-prefix-map=...=/usr/src`.

## Workarounds (all needed on macOS)

1. **`lib/libsysdecode/mktables` and `\>` in `sed -E`.** The first build (`s08-build-1.log`) failed
   in `lib/libsysdecode/flags.c`: `tables.h:20:36: error: '/*' within block comment` and
   `'POLLSTANDARD' macro redefined`. The generated `tables.h` contained raw `#define` lines
   instead of `TABLE_ENTRY(...)`. Cause: `mktables` uses the GNU `\>` (word boundary)
   in `sed -E`. The `sed` built in the bootstrap on macOS links a regex from the macOS libc, which accepts
   `\<` and `\>` only with `REG_ENHANCED`, so the substitution silently does nothing. Test:
   `echo 'foo bar' | sed -E 's/foo\>/X/'` gives `foo bar` both for `/usr/bin/sed` and for
   the bootstrap `sed`. The fix (`tools/build/patches/macos-libsysdecode-mktables.patch`, two
   lines) replaces `\>` with the classes `[[:alnum:]_]`. Verification: `tables.h` from the corrected script
   on macOS is byte for byte the same as from the original script run with GNU sed
   (`diff` empty, 1847 lines). `main` of FreeBSD has the same code (checked on cgit), so the problem
   is not specific to stable/15. The upstream CI (`.github/workflows/cross-bootstrap-tools.yml`)
   on macOS does only `kernel-toolchain` and `buildkernel`, not `buildworld`, so it does not catch this.
   On Linux the bootstrap `sed` links a regex from glibc, which supports `\>`, so the patch
   should not be needed (this is an assumption, not measured).
2. **`makefs` is not bootstrapped by default.** After a normal buildworld, `tmp/legacy` contained
   `mkimg`, `pwd_mkdb`, `cap_mkdb` and `install`, but not `makefs`. Solution without a patch:
   `-DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP` (`Makefile.inc1`, line 2642). The upstream CI uses the
   same flag. Adding the flag caused a new buildworld (814 s, incremental).
3. **`make.py` asks interactively** when neither `--clean` nor `--no-clean` is given. The script always
   passes one of these options.
4. Minor things with no effect on the result. The obj paths are long (`$MAKEOBJDIRPREFIX` + the full
   source path). `mkimage.sh` prints `bmake: warning: /etc: Permission denied` and thousands of lines
   `./bin missing (created)` (mtree with `-DNO_ROOT`); this is normal. `uname` has the suffix `-dirty`,
   because the tree is patched. The checkout on APFS without case sensitivity had no name collisions
   (`git status` clean after the clone).

## Build times (Mac, 18 cores, `-j18`)

| Run | buildworld | buildkernel | image | Notes |
|---|---|---|---|---|
| from zero, new `MAKEOBJDIRPREFIX`, unpatched tree | 996 s | 128 s | 75 s | total 1199 s; `time -l`: 14576 s user, 2095 s sys, max RSS 3.2 GB |
| incremental after the failed 1st run | 784 s | 117 s | 65 s | |
| incremental after adding `WITH_DISK_IMAGE_TOOLS_BOOTSTRAP` | 814 s | — | — | |

Sizes: `kernel` 31.6 MB, `kernel.full` 139 MB, raw image 6.0 GiB (sparse), QCOW2 2.6 GB,
obj directory about 10 GB per full set.

## Boot in TCG

Command (from `run.sh`):
`qemu-system-x86_64 -accel tcg -cpu EPYC-Rome -m 4G -smp 4 -machine q35 -nographic -no-reboot
-drive file=openprospero.qcow2,format=qcow2,if=virtio -snapshot -netdev user,id=net0
-device virtio-net-pci,netdev=net0`

| Run | loader | `login:` | shell | panic |
|---|---|---|---|---|
| image from the incremental build | 3.6 s | 13.2 s | 15.4 s | 18.4 s |
| image from the clean build, run 1 | 3.4 s | 13.9 s | 16.0 s | 19.0 s |
| run 2 | 3.3 s | 12.9 s | 15.0 s | 17.9 s |
| run 3 | 3.3 s | 13.0 s | 15.1 s | 18.0 s |
| `-smp 1` | 3.3 s | 12.3 s | 14.4 s | 17.3 s |
| CPU pinned without warnings (below) | 3.3 s | 13.0 s | 15.2 s | 18.1 s |

The time is counted from the start of the QEMU process. "Shell" includes typing `root` with one character every 10 ms.

The kernel sees:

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

The features needed for Jaguar (PS4) are visible: SSE4A, AVX, F16C, BMI1, MOVBE, ABM. AVX2, BMI2, SHA, ADX
and CLWB from Zen 2 are also visible. I did not check whether TCG correctly executes `extrq`, `insertq`,
`movntss` and `movntsd` (the feature bit is there, the correctness of the instructions is not measured).

## CPU features that TCG does not support (QEMU 11.1.2, `-cpu EPYC-Rome`)

QEMU prints the same list of 11 features once per vCPU:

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

For the user (Sony code) the main ones are `xsavec`, `misalignsse` and `clzero`. The rest are features
of the supervisor, virtualization or mitigation. The lack of `xsavec` is visible in `XSAVE Features=0x5`.

**The alias `EPYC-Rome` depends on the machine type and the QEMU version** (`-cpu help`:
"alias configured by machine type"). Lists for explicit versions on `q35` (11.1):

- `EPYC-Rome-v1`: the same 11 features as above.
- `EPYC-Rome-v4` ("no XSAVES"): 12 features (without `xsaves`, plus `ibrs` and `amd-ssbd`).
- `EPYC-Rome-v5`: 20 features (plus, among others, `succor`, `overflow-recov`, `lbrv`, `tsc-scale` and other
  SVM bits).

A model that gives no warnings in TCG (measured: 0 lines "TCG doesn't support"), and in which the guest
sees exactly the same feature lines as with `EPYC-Rome` (md5 of the Features lines identical):

```
EPYC-Rome-v1,-fxsr-opt,-misalignsse,-osvw,-topoext,-perfctr-core,-clzero,-ibpb,-amd-stibp,-nrip-save,-xsavec,-xsaves
```

Conclusion: in TCG QEMU silently removes these bits, so the guest under TCG does not see them. Under KVM on the Legion
(Ryzen 7 7840HS, Zen 4, a superset of Zen 2) the host has them, so the guest with a bare `-cpu EPYC-Rome`
will see them (an assumption, to be measured on the Legion). **The CPUID on the Mac and on the Legion will differ**
unless we pin the model version and disable these features explicitly.

## Panic and backtrace (TCG)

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

`debug.kdb.available: ddb`. There is no `gdb` command, because the GDB backend in the kernel has no port
configured. I did not test a remote GDB backend from the kernel over a second serial port. The QEMU gdbstub
covers this need without any additional configuration of the guest.

## QEMU gdbstub (`-s -S`)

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

It works. Hardware breakpoints (`hbreak`) hit kernel addresses before the kernel is
loaded. gdb from Homebrew on macOS arm64 does not require a code signature for remote debugging (the signature
is needed only for native debugging). `lldb` was not tested.

## Mac and Linux

| | macOS (measured) | Linux/Legion (to do) |
|---|---|---|
| Toolchain | `brew install llvm@21 lld@21` | `clang-21 lld-21` from apt.llvm.org |
| `make.py` flag | `--cross-toolchain=llvm@21` | `--cross-bindir=/usr/lib/llvm-21/bin` |
| Host compiler | Apple clang | `cc` (gcc) or clang |
| `mktables` patch | needed | probably unnecessary (glibc regex supports `\>`) |
| `makefs`/`mkimg` | from the bootstrap (`WITH_DISK_IMAGE_TOOLS_BOOTSTRAP`) | the same |
| File system | APFS without case sensitivity, no problems | ext4/zfs, does not matter |
| Accelerator | TCG | KVM |

## Steps on the Legion

Debian/Ubuntu (Proxmox host or a VM with Ubuntu 24.04; KVM requires access to `/dev/kvm`):

```sh
sudo apt-get install -y git python3 build-essential bmake libarchive-dev libbz2-dev zlib1g-dev \
    qemu-system-x86 qemu-utils gdb wget lsb-release software-properties-common gnupg
wget -qO /tmp/llvm.sh https://apt.llvm.org/llvm.sh && sudo bash /tmp/llvm.sh 21   # clang-21, lld-21

mkdir -p ~/src/orbkit-dev && cd ~/src/orbkit-dev
git clone --depth 1 -b stable/15 https://git.freebsd.org/src.git freebsd-src
git -C freebsd-src fetch --depth 1 origin 03d26200a599dfab5dfe4a1b5f1d2356d6210ef7
git -C freebsd-src checkout 03d26200a599dfab5dfe4a1b5f1d2356d6210ef7
# openprospero repo on branch spike/s08 (e.g. git bundle from the Mac or a remote repo)
cd openprospero && git checkout spike/s08

# 1. build (record times and workarounds)
./tools/build/build.sh all 2>&1 | tee ~/s08-linux-build.log
./tools/build/mkimage.sh 2>&1 | tee ~/s08-linux-image.log

# 2. boot on KVM with the image built on Linux
ACCEL=kvm python3 tools/qemu/smoke.py --log ~/kvm-smoke.log
grep -E "^  (Features|AMD Feat|Structured|XSAVE)" ~/kvm-smoke.log   # compare with TCG

# 3. same image as on the Mac (“done when”: same image in both environments)
#    copy obj/image/openprospero.qcow2 from the Mac, then:
IMAGE=~/openprospero-mac.qcow2 ACCEL=kvm python3 tools/qemu/smoke.py --log ~/kvm-macimage.log

# 4. CPUID identical to TCG
CPU='EPYC-Rome-v1,-fxsr-opt,-misalignsse,-osvw,-topoext,-perfctr-core,-clzero,-ibpb,-amd-stibp,-nrip-save,-xsavec,-xsaves' \
  ACCEL=kvm python3 tools/qemu/smoke.py --log ~/kvm-pinned.log

# 5. QEMU version on the Legion (the EPYC-Rome alias depends on the version)
qemu-system-x86_64 --version; qemu-system-x86_64 -machine help | grep q35
```

If Proxmox has a different QEMU version than the Mac (11.1.2), point 4 is the only way to get the same CPUID.
It is better to also pin the machine type (`-machine pc-q35-X.Y`).

## What is measured and what is assumed

- Measured: everything in the sections on the build, the image, TCG, the panic and the gdbstub (Mac).
- Assumed: the build on Linux without the `mktables` patch; KVM with `EPYC-Rome` will show the bits that TCG
  removes; TCG correctly executes the SSE4a instructions.
