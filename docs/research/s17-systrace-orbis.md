# S17: DTrace systrace for the Orbis personality

Spike `op-5ry.21`. Date: 2026-10-16. Mac (M5 Pro), QEMU 11.1.2 TCG, FreeBSD `stable/15` @
`03d26200a599`, image and scripts from S08. Everything below was measured in the guest, unless it is
marked "assumption".

## Summary

- **The hypothesis holds for the mechanism part.** Tables generated from `syscalls.master`
  give *_systrace_args.c* with the argument types. The probes give arguments, the result and `errno`, and the personality
  has no tracing code line in the syscall path. The probe is fired by the shared `syscallenter()`
  (`sys/kern/subr_syscall.c`) for every ABI.
- **The hypothesis does not hold in the details, which matters for chapters 02 and 10:**
  1. **Name.** The provider is not called `systrace_orbis`. Each ABI registers the provider `syscall`,
     and the ABI is distinguished by the *module* field. The probes are `syscall:orbis:<name>:entry|return`, the same as
     `syscall:linux:read:entry` for Linux. `systrace_orbis` is the name of the kernel module.
     `dtrace -l -n 'systrace_orbis:::entry'` → `No probe matches description`.
  2. **A change outside `sys/compat`.** `sys/cddl/dev/systrace/systrace.c` knows only the ABIs hard-coded in it
     in `#ifdef` blocks (native, linux, linux32, freebsd32). A new ABI needs a generic hook, 20 lines in one file
     (`SYSTRACE_ABI_HEADER`, described below). The alternative without the hook is our own copy of about 150 lines of
     the provider in `sys/compat/orbis` (not done; it breaks the single-source principle).
  3. **Bug upstream (measured).** The systrace modules for ABIs other than native
     (`systrace_linux`, `systrace_freebsd32`) do not depend on the native `systrace` module, and only it
     sets `systrace_probe_func`. It is enough to `kldload linux64 systrace_linux`, then
     `dtrace -n 'syscall:linux::entry'` and any Linux syscall: a NULL pointer call and a panic.
     The hook from point 2 adds this dependency for Orbis.
  4. **`imgact_elf` will not accept Sony's `e_type`.** `imgact_elf.c:1142` rejects every `e_type` other than
     `ET_EXEC` and `ET_DYN` before it asks the brands. Both `execsw` and the ELF64 activator are
     `static`. The brand mechanism (`elf_brand_list`) is not enough; the personality needs its own
     activator (`EXEC_SET`). The prototype has a minimal activator in `sys/compat/orbis`, with no changes
     to the tree.
  5. **Tools based on libproc do not work with a Sony process.** `dtrace -c` gives
     `failed to control pid …`, `truss` gives `ABI Orbis ELF64 for pid … is not supported`.
     The probes work when dtrace is run separately and filters by `execname` or `pid`.
- **An unknown syscall** returns `ENOSYS` (not `SIGSYS`) and gives one line in the kernel log with the PID,
  name, number and `rip`, with a limit of 10 lines per second. It also gives the SDT probe `orbis:::nosys`.
- **Build without changes to the FreeBSD tree.** The modules `orbis.ko` and `systrace_orbis.ko` are built
  from the repository through the `LOCAL_MODULES` mechanism in `kern.post.mk`, together with `buildkernel`.

## How it is done for Linux and freebsd32 (stable/15)

| Element | Linux (amd64) | freebsd32 | Generated? |
|---|---|---|---|
| Table | `sys/amd64/linux/syscalls.master` | `sys/kern/syscalls.master` (shared) | by hand |
| Generator configuration | `sys/amd64/linux/syscalls.conf` | `sys/compat/freebsd32/syscalls.conf` (`abi_flags`, `abi_func_prefix=freebsd32_`, …) | by hand |
| Rule | `sys/amd64/linux/Makefile`: `GENERATED_PREFIX=linux_`, `.include "../../conf/sysent.mk"` | `sys/compat/freebsd32/Makefile` | — |
| Generator | `sys/tools/syscalls/main.lua` (flua; `make sysent`) | the same | — |
| Output | `linux_{proto.h,syscall.h,syscalls.c,sysent.c,systrace_args.c}` | `freebsd32_*` | **yes, committed to the tree** |
| Provider | `sys/cddl/dev/systrace/systrace.c` with `-DLINUX_SYSTRACE` (`sys/modules/dtrace/systrace_linux`) | `-DFREEBSD32_SYSTRACE` | by hand, `#ifdef` block per ABI |
| Firing the probe | `syscallenter()`: `if (se->sy_entry != 0) (*systrace_probe_func)(sa, …)` | the same | shared |

What `systrace.c` does for an ABI other than native (measured by reading the code):

- `systrace_provide()` creates the probes `syscall:<MODNAME>:<SYSCALLNAMES[i]>:entry|return`
  (`PROVNAME` is always `"syscall"`).
- `systrace_enable()` writes the probe id into `SYSENT[n].sy_entry` / `sy_return` and sets
  `sy_systrace_args_func = systrace_args` (the generated ABI function).
- The function `systrace_probe()`, which converts the arguments and calls `dtrace_probe()`, is installed into
  `systrace_probe_func` **only** in the native variant (`#ifdef NATIVE_ABI` in `systrace_load()`).
  The ABI module therefore depends on the native module, although it does not declare this.
- The `return` probe gets `arg0 = arg1 = error ? -1 : td_retval[0]`, and `errno` in D reads
  `td_errno`.
- The `sysentvec` and `sysent` fields involved: `sv_table`, `sv_size`, `sv_syscallnames`
  and `sv_fetch_syscall_args` (sets `sa->callp`); in `struct sysent`: `sy_entry`, `sy_return`
  and `sy_systrace_args_func`.

Generator on the Mac: brew `lua@5.4` runs `main.lua` and reproduces all 5 Linux files
**byte for byte** (`cmp` on `linux_*`). Lua 5.5 does not work: `config.lua:159: attempt to assign to
const variable 'nextline'`. flua is Lua 5.4.

## Prototype (branch `spike/s17`)

Code in the repository, in the layout of the FreeBSD tree:

| File | Role | Generated? |
|---|---|---|
| `kernel/sys/compat/orbis/syscalls.master` | `_exit` (1), `write` (4), `orbis_test` (700), the rest 0–699 `UNIMPL` | by hand |
| `kernel/sys/compat/orbis/syscalls.conf` | prefixes `orbis_`, `ORBIS_SYS_` | by hand |
| `kernel/sys/compat/orbis/orbis_{proto.h,syscall.h,syscalls.c,sysent.c,systrace_args.c}` | tables and argument description for DTrace | **yes**, `tools/build/sysent.sh` |
| `kernel/sys/compat/orbis/orbis_sysvec.c` | `sysentvec`, activator, `orbis_nosys`, `sys_orbis_test`, SDT `orbis:::nosys` | by hand (269 lines) |
| `kernel/sys/compat/orbis/orbis_systrace.h` | 6 macros for the `SYSTRACE_ABI_HEADER` hook | by hand (25 lines) |
| `kernel/sys/modules/orbis/Makefile` | personality module | by hand |
| `kernel/sys/modules/systrace_orbis/Makefile` | upstream `systrace.c` with `-DSYSTRACE_ABI_HEADER=<compat/orbis/orbis_systrace.h>` | by hand |
| `tools/build/patches/systrace-abi-header.patch` | the only change in the FreeBSD tree | — |
| `tests/orbis/s17/` | test program (asm + linker script + `build.sh`), scenario `run_s17.py` | — |
| `tools/diagnostics/orbis-syscalls.d` | D script: entry, result, errno, unknown syscalls | — |

### `sysentvec`

`orbis_sysvec` is a copy of the native `elf64_freebsd_sysvec_la48` (or `_la57`) made
when the module is loaded. This gives the stack layout, the signal trampoline and the shared page. The copy changes:
`sv_table`/`sv_size`/`sv_syscallnames` (orbis tables), `sv_fetch_syscall_args` (the native
`cpu_fetch_syscall_args` with the `nosys_sysent` redirect to `orbis_nosys`), `sv_name =
"Orbis ELF64"`, `sv_flags &= ~SV_SIGSYS` and `sv_coredump = NULL`.

Two traps found along the way:

- **Generated `UNIMPL` entries have `sy_thrcnt = SY_THR_ABSENT`.** `syscall_thread_enter()`
  then replaces them with the native `nosys_sysent` (`kern_syscalls.c:100`). Setting `sy_call`
  alone is not enough; `SY_THR_STATIC` must also be set.
- **`elf64_coredump()` requires `p_elf_brandinfo`.** Without an ELF brand, a core dump caused a panic
  in `elf64_puthdr` (`fault virtual address = 0x4`). The prototype disables dumps; the target `imgact_sce`
  must solve this.

### Image activator

It takes an ELF64 x86-64 with `e_type == 0xFE10` and a `PT_SCE_PROCPARAM` header. It maps the page-aligned
`PT_LOAD` segments at their `p_vaddr` (`vm_map_insert` COW from the vnode object, as in
`imgact_aout.c`), does `exec_map_stack` and jumps to `e_entry`. No relocations, dynlib or auxv. This is the
seed of `imgact_sce` from chapter 04. Without the module the same file gives `Exec format error`
(measured).

### Test program

`tests/orbis/s17/build.sh` assembles and links a static ELF through `llvm@21`/`lld@21`. The linker script
has `PHDRS { … procparam 0x61000001; }`, and at the end Python sets `e_type = 0xFE10`.
`llvm-readelf`: `Type: OS Specific: (fe10)`, `LOAD 0x000000 0x400000 … R E 0x1000`,
`<unknown>: 0x61000001 … 0x40`.

I did not use orbsdk `tools/orbis-elf.py`. It expects a linked PIE with dynlib metadata, which the
prototype loader does not support. The program calls in turn: `write`, `orbis_test(7,"hello",35)`,
`orbis_test(-1,…)`, unknown 650, unknown 5000 and `_exit`, and the exit code is a mask of the failed
checks. Measured: `rc=0`.

## Evidence (serial console, `s17-console-4.log` and `-5.log`)

```
root@openprospero:~/s17 # ./systrace_test            (without module)
-sh: ./systrace_test: Exec format error
root@openprospero:~/s17 # kldload orbis && ./systrace_test; echo rc=$?
orbis: hello from an ET_SCE_EXEC_ASLR image
rc=0
orbis: pid 1250 (systrace_test): unknown syscall 650, rip 0x400121
orbis: pid 1250 (systrace_test): unknown syscall 5000, rip 0x400134

root@openprospero:~/s17 # kldload systrace_orbis && kldstat | grep -E 'systrace|dtrace'
 5    1 0xffffffff82a2a000     2224 systrace_orbis.ko
 6    1 0xffffffff82a2d000     91cc systrace.ko          <- dependency from the hook
 7    2 0xffffffff82a37000    3fbe0 dtrace.ko

root@openprospero:~/s17 # dtrace -l -n 'syscall:orbis::' | head -5
   ID   PROVIDER            MODULE                          FUNCTION NAME
    4    syscall             orbis                                #0 entry
    5    syscall             orbis                                #0 return
    6    syscall             orbis                             _exit entry
    7    syscall             orbis                             _exit return
(1402 probes = 701 numbers × entry/return)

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

root@openprospero:~/s17 # dtrace -q -s ./orbis-syscalls.d ...   (with kldload sdt)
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

syscall:freebsd:write:entry /execname == "systrace_test"/  -> no output
syscall:orbis:write:entry   /execname == "systrace_test"/  -> orbis write fd=1 len=44

dmesg -c; 40 × ./systrace_test (80 unknown calls); dmesg | grep -c 'unknown syscall'
10

dtrace -c ./systrace_test ...  -> dtrace: failed to control pid 1282: process exited with status 0
truss ./systrace_test          -> truss: ABI Orbis ELF64 for pid 1285 is not supported
```

Notes on the evidence:

- Number 5000 is outside the table (`sv_size = 701`), so there is no systrace probe for it. It is visible only
  through the SDT `orbis:::nosys` probe and the log. Number 650 in the table has a `#650` probe without arguments, because
  `UNIMPL` has `narg = 0`.
- `errno 78` is `ENOSYS`, and `errno 22` is `EINVAL`.
- `kern.lognosys: 0`. The line comes from `orbis_nosys()` (`log(LOG_WARNING)` + `ppsratecheck`), not from the
  native `nosys`.
- `orbis:::nosys` requires `sdt.ko`. `dtraceall` loads it, but not the `systrace_orbis` dependency.
  The first run without `sdt` gave `probe description orbis:::nosys does not match any probes`.

## Bug upstream: ABI systrace module without native `systrace`

The first run with the provider (`s17-console-3.log`, still without the dependency in the hook) ended in a
panic at the first `orbis_test`:

```
fault virtual address = 0x0 ... instruction pointer = 0x20:0
??() at 0/frame 0xfffffe0069405f30
fast_syscall_common() at fast_syscall_common+0xf8
--- syscall (700, Orbis ELF64, orbis_test), rip = 0x4000ed ...
```

The same error was reproduced on the **unchanged** Linux compat (`s17-linux-repro-2.log`). The test program
is a static ELF without an ABI note with `EI_OSABI = 3`:

```
root@openprospero:~/s17 # kldload linux64 systrace_linux; kldstat | grep -E 'systrace|dtrace'
 7    1 0xffffffff82a65000     9024 systrace_linux.ko
 8    1 0xffffffff82a6f000    3fbe0 dtrace.ko
root@openprospero:~/s17 # dtrace -q -n 'syscall:linux::entry { @[probefunc] = count(); }' ... ; ./linux_test
Fatal trap 12: page fault while in kernel mode ... instruction pointer = 0x20:0
--- syscall (1, Linux ELF64, linux_write), rip = 0x401018 ...
```

Cause: `kldload systrace_linux` loads `dtrace.ko` as a dependency. Then `/dev/dtrace/dtrace`
already exists, so libdtrace does not load `dtraceall` (`dt_open.c:1123`: only on `ENOENT`).
The native `systrace.ko` is therefore not loaded and `systrace_probe_func == NULL`, while `sy_entry` is
already set. The fix for Orbis (in the hook): `MODULE_DEPEND(mod, systrace, 1, 1, 1)`. The same line
would fix `systrace_linux`, `systrace_linux32` and `systrace_freebsd32`. It is suitable for a report
to FreeBSD.

## What touched the FreeBSD tree

Exactly one file: `sys/cddl/dev/systrace/systrace.c`, +20 lines
(`tools/build/patches/systrace-abi-header.patch`):

1. A new branch `#elif defined(SYSTRACE_ABI_HEADER)` with `#include SYSTRACE_ABI_HEADER`. The ABI header
   supplies `MODNAME`, `MAXSYSCALL`, `SYSCALLNAMES` and `SYSENT` and includes the generated
   `*_systrace_args.c`.
2. A module declaration `SYSTRACE_ABI_MODULE` with dependencies from `SYSTRACE_ABI_DEPEND`, the native
   `systrace`, `dtrace` and `opensolaris`. Two levels of macros are needed, because `MODULE_DEPEND`
   stringifies its arguments (`#mdepend`) without expanding them.

The hook contains no OpenProspero names; the same hook will serve `prospero`. The rest does not change the tree:

- The modules are built through `LOCAL_MODULES` in `kern.post.mk` (`-DWITH_LOCAL_MODULES
  LOCAL_MODULES_DIR=<repo>/kernel/sys/modules LOCAL_MODULES="orbis systrace_orbis"`). In a cross-build
  `Makefile.inc1:740` clears `LOCAL_MODULES` unless `WITH_LOCAL_MODULES` is given.
  The modules install together with the kernel into `/boot/kernel`, and `.debug` into `/usr/lib/debug`.
- The syscall generator is used without changes. The only inconvenience: the names of functions with the `sys_` prefix
  are chosen by the fixed patterns `^linux` and `^freebsd` in `init_sysent.lua` and `sysproto_h.lua`.
  For Orbis the handler is therefore called `sys_orbis_test`, not `orbis_test`. This is cosmetic, but to
  change it, the generator would have to be modified.
- The activator, `sysentvec` and nosys are entirely in `sys/compat/orbis`.

## What to change in the architecture

1. **Chapter 10, Decisions, first point.** Replace the sentence "The personality provides the provider `systrace_orbis`"
   with: "The personality provides the module `systrace_orbis`, which registers the probes
   `syscall:orbis:<syscall>:entry|return` (provider `syscall`, module `orbis`, as in
   `syscall:linux:…`); it requires the generic hook `SYSTRACE_ABI_HEADER` in `sys/cddl/dev/systrace/systrace.c`
   (ADR) and a dependency on the native `systrace`." Correct the table "Elements" in the same way.
2. **Chapter 10.** Add that `dtrace -c`/`-p` (libproc) and `truss` do not support the Sony process.
   Tracing of the personality works with `dtrace` run separately (filter by `pid`/`execname`). The impact on
   `ustack()` and the `pid` provider is unknown (this is an assumption; a new spike).
3. **Chapter 02, "Hooks outside sys/compat only through an ADR".** The known candidate number one is the hook
   `SYSTRACE_ABI_HEADER` in `systrace.c` (20 lines, suitable for upstream). In the table "Elements" the row
   "`imgact` / ELF brand: `imgact_elf.c`, `elf_brand_list`" is not feasible in this form:
   `imgact_elf` rejects Sony's `e_type` before the brands. The personality needs its own activator
   (`EXEC_SET`, in chapter 04 it is `imgact_sce`), not an entry in `elf_brand_list`.
4. **Chapter 02, build.** A personality built as `LOCAL_MODULES` from `kernel/sys/modules` does not
   require changes to the FreeBSD tree beyond the hooks.
5. **Chapter 03, "ABI recognition at exec".** The prototype confirms that recognition by `e_type`
   and `PT_SCE_PROCPARAM` works as a separate activator. The own activator must also provide the core
   (`sv_coredump`), because `elf64_coredump` requires `p_elf_brandinfo`.

## Instruction: adding a syscall and its probe

1. Add an entry to `kernel/sys/compat/orbis/syscalls.master` (STD with the signature, or NOPROTO for calls
   identical to FreeBSD).
2. `tools/build/sysent.sh` (Lua 5.4) generates the tables and `orbis_systrace_args.c`. The result must be
   committed.
3. Write the handler `sys_<name>()` in `sys/compat/orbis`.
4. Rebuild the kernel (`tools/build/build.sh kernel`). The probes `syscall:orbis:<name>:entry|return`
   with argument types are created automatically; no tracing code needs to be written.
5. For places not visible from the syscall (ioctl, dynlib, unknown device), add
   `SDT_PROBE_DEFINEn(orbis, …)` in the personality code. This requires `sdt.ko` (loaded by `dtraceall`).

## What is measured and what is assumed

- Measured: everything in the sections "Evidence", "Bug upstream" and "What touched the FreeBSD tree", except:
  regeneration of the Linux tables through `lua@5.4` gave identical files.
- Assumed: the alternative "a copy of the provider in `sys/compat/orbis`" is about 150 lines (an estimate
  from `systrace.c`, not written); KVM will behave the same way (not tested); the impact of the missing libproc on
  `ustack()` and the `pid` provider.

## Time

About 1.5 hours, against a limit of 2 days.
