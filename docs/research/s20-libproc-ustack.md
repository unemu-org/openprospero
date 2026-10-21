# S20: libproc, pid provider and ustack() for Sony processes

Spike `op-5ry.25`. Date: 2026-10-17. Mac (M5 Pro), QEMU 11.1.2 TCG, FreeBSD stable/15
`03d26200a`. Branch `spike/s20` from `ec937df`.

Labels:

- **MEASURED**: run in the VM (`tests/orbis/run_s20.py`, transcript in
  `~/src/orbkit-dev/obj/s20/s20.txt`);
- **READ**: read in the stable/15 sources, with references `file:line`;
- **ASSUMED**: a conclusion.

## Contradictions with the architecture

None. Two corrections of facts in chapter 10, "Limitations":

- **`dtrace -c` works with `-x evaltime=exec`** (MEASURED). Without this option it ends with "failed to
  control pid", because it waits for an rtld event that never arrives (section 1).
- **`dtrace -p` works** (MEASURED): it attaches to a Sony process, and `ustack()` and `profile` give
  stacks.

## Summary

**ustack() for Sony processes works after a change in our repo; the FreeBSD code is unchanged.**

- The kernel collects stacks anyway: `ustack()` walks `rbp`. Only the module map was missing.
- The change:
  - SDT probe `sce:::dynlib-map` and sysctl `kern.sce.dynlib_maps`, both in `sys/compat/sce`
    (`sce_dbg.c`);
  - a filter `tools/diagnostics/sce-ustack` (sh + awk + `nm`), which turns addresses into
    `module`symbol+offset`.
- Native symbolisation in dtrace itself (without the filter) and the `pid` provider would require a
  change in `lib/librtld_db` of FreeBSD. That would be an entry in ADR-011; the description and the cost
  are in section 3.
- `truss` would require a change in `usr.bin/truss` and `libsysdecode`. Not worth it: `syscall:orbis`
  gives the same.
- **gdb through gdbstub also works** (MEASURED): `bt` with function names in a Sony process after
  `add-symbol-file` with the base from `kern.sce.dynlib_maps`. It is a tool for interactive
  debugging; DTrace is for tracing.

| Tool | Today (unchanged) | After the change in the repo (this branch) | Requires a FreeBSD change |
|---|---|---|---|
| `ustack()` in `-n …` | bare addresses (MEASURED) | `module`symbol+off` via `sce-ustack` | natively: librtld_db |
| `dtrace -p PID` | attaches, `ustack()` and `profile` work, addresses bare | symbolised by `sce-ustack -p` | — |
| `dtrace -c` | "failed to control pid" | works with `-x evaltime=exec` (no change in code) | default `evaltime`: rtld_db events |
| `pid` provider | "does not match any probes", also by address | unchanged | librtld_db + mapping from the vnode |
| `truss` | "ABI Orbis ELF64 … is not supported" | unchanged | `usr.bin/truss` + `libsysdecode` |
| gdb (gdbstub) | works after a manual `add-symbol-file` | base from `kern.sce.dynlib_maps` | — |

## 1. Where the tools reject or misread a Sony process (READ, MEASURED)

### libproc

- `proc_init()` (`lib/libproc/proc_create.c:72-123`) checks only the ELF class of the file from
  `kern.proc.pathname`. The Sony executable is ELF64, so libproc accepts it.
  `proc_getmodel` returns `PR_MODEL_LP64`.
- `proc_attach()` (ibid., 126-171) is `PT_ATTACH` and `waitpid`. It works for a Sony process: `dtrace -p`
  attaches (MEASURED).
- libproc takes the process objects from librtld_db: `_proc_addr2map()` → `proc_rdagent()` → `rd_new()`
  (`lib/libproc/proc_sym.c:423-436`, `proc_rtld.c:110-127`). When `rd_new` returns NULL, libproc
  has no mappings at all. Then:
  - `Plookup_by_addr` and `Pobjname` fail, so dtrace prints bare addresses;
  - `Pname_to_map("a.out")` and `Pobject_iter` fail, so the `pid` provider creates no probes.

### librtld_db

This is the real blocker.

- `rd_new()` calls `rd_reset()` and returns NULL when it fails (`lib/librtld_db/rtld_db.c:230-246`).
- `rd_reset()` (ibid., 352-395) requires three things:
  1. `AT_BASE` in the auxv;
  2. a `kern.proc.vmmap` entry starting at `AT_BASE`, with a file;
  3. in that file, the global functions `r_debug_state` and `_r_debug_postinit` in `.dynsym`, i.e. the
     FreeBSD rtld (`rtld_syms`, 262-341).
- A Sony process has no FreeBSD rtld. `AT_BASE` = 0 (MEASURED, `procstat -x`; `imgact_sce.c` does not
  set it), so `rd_reset` always fails.
- On the console, `AT_BASE` would be libkernel, which does not have these symbols anyway (ASSUMED).
- `rd_loadobj_iter()` (ibid., 156-219) does not read `r_debug`: it takes the objects from
  `kern.proc.vmmap` and the paths from the `kve_path` entries of type `KVME_TYPE_VNODE`. Our loader (S04)
  maps modules in anonymous memory (`sce_dynlib.c`: `vm_map_find` with a NULL object and `vn_rdwr`).
  So `procstat -v` shows `sw` entries without a path (MEASURED). Even with a working `rd_reset`, libproc
  would not find the files for symbols.

### dtrace

- `dtrace -c`: the default `evaltime` is `preinit` (`dt_open.c:1180`).
  - The control thread waits for the `RD_PREINIT` event from rtld_db (`dt_proc.c:298-302`), which never
    comes when there is no agent.
  - The process runs to the end, and dtrace writes "failed to control pid N: process exited with status 0"
    (`dt_proc.c:715-723`; MEASURED).
  - `-x evaltime=exec` stops the process at exec (`DT_PROC_STOP_CREATE`, `dt_options.c:398`) and works:
    47 calls of `syscall:orbis` in `dynlib_test` (MEASURED).
- `pid` provider: `pid$target:a.out:spin_inner:entry` and `pid$target::-:400170` (address) give "does
  not match any probes" (MEASURED). The form with an address also requires the mapping of `a.out` in
  libproc (`dt_pid.c:515-528`).
- `ustack()`: the kernel collects it (`dtrace_getupcstack`, `sys/cddl/dev/dtrace/amd64/dtrace_isa.c:168-221`,
  walks `rbp`), without checking the ABI. It works when the code has frame pointers:
  - Sony code has them (S16: `push rbp; mov rbp, rsp` in libkernel);
  - we now build tests with `-fno-omit-frame-pointer`;
  - for `spin` we get 5 frames down to `_start` (MEASURED).
- The messages "dtrace: sysctl(kern.proc): No such process" for short processes are an attempt to
  symbolise after the process has ended. They are harmless.

### truss

`usr.bin/truss/setup.c:240-258`: the ABI from `kern.proc.sv_name` is compared with a table (`FreeBSD`,
`FreeBSD32`, `Linux`, `Linux32`); "Orbis ELF64" gives "not supported" (MEASURED). Adding an ABI is a
new entry in truss and a table of syscall names in libsysdecode, i.e. a change outside the repo.

## 2. Change in the repo and prototype (MEASURED)

`kernel/sys/compat/sce/sce_dbg.c` (part of `orbis.ko`):

- `sce:::dynlib-map(pid, handle, path, base, text_start, text_end)`: fires in
  `sce_dynlib_load()` for the executable at exec and for every module;
- `sysctl kern.sce.dynlib_maps`: text, one row per object of every Sony process that the caller may
  debug (`p_candebug`); columns pid, handle, base, text_start, text_end, size, path.

`tools/diagnostics/sce-ustack` (sh + awk + `nm` from the base system; it gets into the image through
`tests/orbis/build.py`):

- reads `SCEMAP` rows (from the probe) or, with `-p PID`, the map from the sysctl;
- turns the address from `ustack()` into `module`symbol+0xoff`, and without a symbol table into `module`+0xoff`.

Result, `dtrace -n 'sce:::dynlib-map {…}' -n 'syscall:orbis::entry /execname == "dynlib_test"/ {
ustack(); }' | sce-ustack`:

```
SCEMAP 1253 0 /root/orbis/dynlib/dynlib_test 0x400000 0x400000 0x404000
SCEMAP 1253 1 /root/orbis/dynlib/testmod.prx 0x800000000 0x800000000 0x800004000
dynlib_get_info_ex                     (dtrace, raw)
              0x40045f
              0x40000b
dynlib_get_info_ex                     (after sce-ustack)
              dynlib_test`s04_rtld+0x2df
              dynlib_test`_start+0xb
dynlib_dlsym                           (after sce-ustack, a later call from main)
              dynlib_test`main+0x64c
              dynlib_test`_start+0x10
```

`dtrace -p` on a running `spin` (a Sony process without end; `kern.sce.dynlib_maps`:
`1264 0 0 0x400000 0x400220 0x8000 /root/orbis/spin`):

```
syscall:orbis::entry, ustack()    sce-ustack -p
  0x400190                        spin`spin_inner+0x20
  0x400169                        spin`spin_middle+0x9
  0x400159                        spin`spin_outer+0x9
  0x400145                        spin`main+0x35
  0x4000fc                        spin`_start+0xc

profile-997, @[ustack()] for 3 s: 2880 samples spin_inner+0x30 ← spin_middle ← spin_outer ← main
← _start, 71 samples in spin_inner+0x20 (after the syscall)
```

Limitations of the prototype:

- Symbols exist only where the file has `.symtab`: our tests and the orbsdk builds. Sony modules have
  only exports by NID, so they get `module`+off`. Export names could be added from the export table in
  the kernel and the NID base (proposal for a bead).
- The filter runs in the guest, so the module files must be there under the path from the map.
- A process that has already ended is symbolised only from the `SCEMAP` rows in the same dtrace output.

## 3. Minimal FreeBSD change for native symbolisation and the pid provider (ADR-011, not done)

If native `ustack()`, the `pid` provider and `dtrace -c` without options were needed, the minimum is
(ASSUMED, from reading):

1. **`lib/librtld_db/rtld_db.c`, `rd_new()`**: do not return NULL when `rd_reset()` fails (no FreeBSD
   rtld). The agent works without events; `rd_loadobj_iter` works anyway with `kern.proc.vmmap`. About 5
   lines, an entry in ADR-011.
2. **In the repo: mapping module text from a vnode** (a vnode object, COW, like `imgact_elf`), so that
   `kern.proc.vmmap` has paths. This changes loader S04: relocations write through COW. Then libproc
   takes symbols from `.symtab` (our builds), and `a.out` is the mapping from `execpath`.
   - Alternative without changing the loader: in librtld_db take the objects from
     `kern.sce.dynlib_maps`. That is about 40 lines in `lib/` and a bigger entry in ADR-011.
3. `dtrace -c` with the default `evaltime` would still wait for `RD_PREINIT`. What remains is
   `-x evaltime=exec` or emulation of events in rtld_db (a bigger change).

My recommendation (ASSUMED): do not do this now. The prototype in the repo covers `ustack()` and `-p`;
the lack of a `pid` provider for Sony code blocks no milestone. Return to this if M3+ needs probes on
functions in modules.

## 4. gdb through gdbstub (MEASURED)

`tests/orbis/run_s20.py` starts QEMU with `-s`. When `spin` runs, gdb from the host
(`/opt/homebrew/bin/gdb`):

1. `thread apply all p/x $rip`: vCPU 2 has `rip = 0x4001a0`, which is the text of `spin`; the others are in
   the kernel's `hlt`.
2. `thread 3`, `add-symbol-file spin.gdb.elf -o 0`. The base is taken from `kern.sce.dynlib_maps`;
   the copy of the file has `e_type` changed to `ET_EXEC`, because BFD in gdb does not know 0xFE10.
3. `bt`: `spin_inner ← spin_middle ← spin_outer ← main ← _start`.

Conclusions:

- gdb does not load the module list by itself. The bases are given by `kern.sce.dynlib_maps`, and a gdb
  script (Python) could load them automatically (proposal).
- gdbstub stops the whole VM and sees a process only when some vCPU executes it. Breakpoints on user
  addresses hit every process with that VA.
- It is enough for interactive debugging of one process, not for tracing.

## Steps on the Legion

1. `tools/build/build.sh kernel`, `python3 tests/orbis/run.py` (32 checks, image with `spin` and
   `sce-ustack`).
2. `ACCEL=kvm python3 tests/orbis/run_s20.py`. On KVM gdbstub works the same way
   (`-s`); the host gdb must know `i386:x86-64`.
3. Compare `s20.txt`, especially the stack depth from `profile-997` (on KVM more samples).

## Files

- `kernel/sys/compat/sce/sce_dbg.c`, `sce_dynlib.c` (probe call), `sce_dynlib.h`,
  `kernel/sys/modules/orbis/Makefile`.
- `tools/diagnostics/sce-ustack`.
- `tests/orbis/images/spin.c`, `tests/orbis/build.py` (`spin`, `-fno-omit-frame-pointer`,
  copy of `sce-ustack`).
- `tests/orbis/run_s20.py`.
