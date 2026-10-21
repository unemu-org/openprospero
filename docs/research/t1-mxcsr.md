# T1 MXCSR — op-5ry.35 (found by op-gf6.2)

2026-10-21. The initial floating-point control state of a PS4 11.00 title, and the Orbis
personality's matching start state.

## How it was found

`t1_sonylib` (op-gf6.2, `tests/experiments/t1_sonylib.c`) compares deterministic results of
libSceRtc and libSceLibcInternal between the console and the VM. 58 of 60 lines matched; the two
that did not are `strtod` of decimal subnormals:

| input | console | VM before the change |
|---|---|---|
| `2.2250738585072011e-308` | `0000000000000000` | `000fffffffffffff` |
| `4.9406564584124654e-324xyz` | `0000000000000000` | `0000000000000001` |

Hexadecimal input (`0x1p-1074`) and `snprintf` of subnormals matched: only the decimal conversion,
which computes with SSE, differed. That points at MXCSR.FTZ/DAZ.

## Measurement

**MEASURED (PS4 11.00 retail title, 2026-10-21):** `t1_mxcsr` (`tests/experiments/t1_mxcsr.c`,
host app stamp `e53bd78+opc7f4f6e`, eboot sha256 `9d3f6242…`, `ps4-abi record` run
`2026-10-21-t1_mxcsr`), result `tests/experiments/t1_mxcsr.app.expected`:

- MXCSR 0x9fc0 (FTZ bit 15 and DAZ bit 6 set, all exceptions masked, round to nearest) and x87 CW
  0x037f at experiment entry, in a `scePthreadCreate` thread and in a `pthread_create` thread;
- `strtod` of libSceLibcInternal leaves the control bits alone (afterwards 0x9ff0: only the
  sticky precision and underflow flags);
- with FTZ and DAZ cleared it returns the subnormals, with both set the zeros.

**MEASURED (VM, before the change):** the same app under FreeBSD's rules shows 0x1f80 everywhere,
and 0x9ff0 with zeros once the experiment sets FTZ and DAZ. libkernel and the crt are the same
binaries, so the console kernel sets the value, not user space.

## Implementation

`kernel/sys/compat/orbis/orbis_sysvec.c`: `orbis_fpu_init()` writes FreeBSD's initial FPU state with
MXCSR 0x9fc0 and CW 0x037f into the thread's user save area and marks it initialised (as
`fpusetregs()` does for a context). It runs from `sv_setregs` after `exec_setregs()` and from
`sv_sendsig` after `sendsig()`, the two places where FreeBSD drops the state so that the next use
loads `fpu_initialstate`. No change in the FreeBSD tree.

- New threads: `thr_new` → `copy_thread()` copies the creator's user save area and flags
  (stable/15 `sys/amd64/amd64/vm_machdep.c`), so threads inherit, as FreeBSD's do. The console
  showed 0x9fc0 in threads of a 0x9fc0 creator; whether a thread of a creator that changed MXCSR
  inherits or resets is not measured (ASSUMED: inherits).
- Fork children copy the parent's state (`cpu_fork`); Orbis has no fork syscall today.
- Signal handlers: ASSUMED 0x9fc0 (the console's initial state; not measured inside a handler).
- `setcontext`/`sigreturn` with `_MC_FPOWNED_NONE` still drop to FreeBSD's 0x1f80 (not reached by
  any measured path).

## Checks

- Title group: `t1_sonylib` and `t1_mxcsr` against their console records.
- Group `fpu`: `tests/orbis/images/fpu.c` (Orbis: entry, thread, handler) and `fpu_native.c`
  (FreeBSD process: 0x1f80 at entry, in a thread and in a handler).
- The Orbis handler check ends its thread with `thr_exit` inside the handler: the Orbis table maps
  no `sigreturn` (417 is ENOSYS today), so a handler that returns kills the process with SIGBUS
  (found here; whether the console has 417 is open).
