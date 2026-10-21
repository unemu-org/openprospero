# 10 — Diagnostics and tracing

## Goal

Every Sony process call can be seen, and every unhandled call is visible without enabling anything.
Diagnostics use FreeBSD mechanisms (DTrace, ktrace, kdb, crash dump), not a subsystem of our own.

## Decisions

- **DTrace is the only tracing mechanism.** The module `systrace_orbis` (and later `systrace_prospero`)
  registers the probes `syscall:orbis:<syscall>:entry|return`: provider `syscall`, module `orbis`,
  just like `syscall:linux:…`. Arguments have types from `syscalls.master`, and the `return` probe
  gives the result and errno. The code generates `orbis_systrace_args.c`; there is no personality
  code in the syscall path. It requires the hook `SYSTRACE_ABI_HEADER` (ADR-011) and a dependency on
  the native `systrace` module, without which the first syscall after enabling the probes panics
  (the same bug is in stock `systrace_linux`; S17 (`op-5ry.21`)).
- **Our own SDT probes** in places a syscall does not show: module loading (dynlib,
  `sce:::dynlib-map`; `dynlib-unmap` is still missing at 595), Sony device ioctl,
  use of fake SBL, unknown syscall number, unknown ioctl.
- **"Unhandled" is always enabled.** An unknown syscall, ioctl or device produces one line in the
  kernel log with the PID, process name, number and call address, rate-limited to 10/s.
- **Sony klog (syscall 601, op 7)** goes to `msgbuf` and to the console as `[pid comm] <text>`, where
  the text is byte for byte the text of the process; additionally the probe `sce:::mdbg-out-text`.
  Lines from the PS4 console have no prefix, so the comparison takes each line from the first `<118>`
  (`tests/orbis/klog.py`, the same cut as `ingest-klog`). Other op 601 calls return `ENOSYS` and a log
  entry (F3).
- **Names of probes for new calls.** The `syscalls.master` generator adds a prefix to handlers of calls
  that are not the FreeBSD implementation, so their probes are e.g. `syscall:orbis:orbis_mmap:entry`
  and `syscall:orbis:orbis_mdbg_service:entry`. Calls that use the FreeBSD implementation have FreeBSD
  names (`syscall:orbis:write:entry`). Nicer names would require a hook in the generator
  (candidate for ADR-011, low priority).
- **Export to OrbAtlas is an offline script.** The DTrace script writes a trace, and a converter turns
  it into a format that OrbAtlas will accept after the decision on a new kind of evidence (chapter 11).
  The trace shows what the Sony libraries **require** from the kernel, not how the Sony kernel behaves.
- **Debugging:** QEMU gdbstub (`-s -S`), serial console, kgdb, crash dumps, symbols in the image.

## Elements

| Element | Location |
|---|---|
| Module `systrace_orbis` | `kernel/sys/modules/systrace_orbis`, arguments generated from `syscalls.master` |
| Probe `orbis:::nosys` and the log of unknown numbers (limit 10/s) | `sys/compat/orbis` |
| SDT probes `sce` | `sys/compat/sce` |
| Module map for symbolization (`kern.sce.dynlib_maps`) and the `sce-ustack` filter | `sys/compat/sce/sce_dbg.c`, `tools/diagnostics/sce-ustack` |
| D scripts | `tools/diagnostics/*.d` |
| Trace converter | `tools/diagnostics/trace2atlas` |

## Limitations

- `ustack()`, `profile` and `dtrace -p` work for Sony processes; the kernel walks frames through `rbp`,
  and Sony code has frame pointers. Symbols are added by the filter `tools/diagnostics/sce-ustack`, based on
  the probe `sce:::dynlib-map` or the sysctl `kern.sce.dynlib_maps` (module, base, text range, path):
  the result is `module`symbol+offset`, and for Sony modules without `.symtab` `module`+offset` (S20 (`op-5ry.25`)).
- `dtrace -c` requires `-x evaltime=exec`: the default mode waits for a FreeBSD rtld event, which does
  not occur in a Sony process.
- The `pid` provider and `truss` do not work. librtld_db requires `AT_BASE` and FreeBSD rtld symbols,
  and truss has a fixed ABI list. A fix would require a change in `lib/` of the FreeBSD tree (entry in
  ADR-011) and mapping the module text from the file; we do not do this until M3+ needs `pid` probes in modules.
- Interactive debugging of userspace: gdb through the QEMU gdbstub, with module bases from
  `kern.sce.dynlib_maps` (`add-symbol-file`). gdb stops the whole VM and sees the process only when
  a vCPU runs it; DTrace remains for tracing.

## What we do not do

- We do not write our own trace buffer in the kernel or our own binary format.
- We do not put tracing into the syscall path beyond what systrace provides.

## Unknowns

- The systrace provider for the personality on `stable/15`: S17 (`op-5ry.21`).

## Sources

- FreeBSD `sys/compat/linux/linux_systrace_args.c`, `sys/cddl/dev/systrace`.
- ps4-abi-console-run `docs/console-experiments.md` (klog over TCP, port 3232).
