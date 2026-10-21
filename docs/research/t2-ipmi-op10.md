# T2 — IPMI op 0x10, the diagnostic event (op-mol.10)

2026-10-21, PS4 11.00 firmware in the VM, target T2. Labels as in
[S24](s24-syscore-blockers.md): **MEASURED** (seen in a VM run), **READ** (an earlier static
reading already recorded in the repository), **ASSUMED**. This note contains no Sony binaries,
bytes, disassembly or decompiled code (ADR-000). No firmware file was read for this task except
by the S24 driver, which builds the image. No console was contacted.

## 1. Question

In S24 r11-f20 ([S24 §9](s24-syscore-blockers.md)), SysCore creates its first IPMI server, and
then 622 op `0x10` returns `ENOSYS`. libSceIpmi asserts (`0x8002004e`), and SysCore executes
`ud2`. What does op 0x10 carry, and what is the least the kernel must do for it?

Known before this task:

- **READ** ([S22 §2](s22-ipmi.md)): op 0x10 is a diagnostic operation. It carries the event
  identifier in `kid` and an optional record; its block is 0 or 64 bytes (wrapper Ipmi+0x5070).
- **READ** ([M3 design §7](m3-ipmi-design.md)): the diagnostic operations
  10/12d/12e/271/372/473 must not be silent no-ops.
- **MEASURED** (r11-f20 trace): the server create shows as `op 0x0 kid 0x0`. Two threads then
  call `op 0x10 kid 0x1f00`. So `0x1f00` is op 0x10's own `kid` argument, not the KID that create
  returned. S24 §9.1 said the opposite and has been corrected.

## 2. Method

The S24 driver's DTrace (`tests/orbis/syscore_guest.sh`) now prints, for every 622 call:

- op, kid, argument pointer and size, cookie and thread;
- for op 0x10, the 64-byte block as eight raw u64 words;
- on return, the errno and the `result32` word;
- the new kernel probe `sce:::ipmi-diag`.

`dtrace -Z` lets the script run on kernels without that probe.

There was one run, **r14-op10-decode** (`--wait 40`, no workaround, otherwise the setup of S24 §8).
Its image was built from `c6f1092`. The driver waited on the gate's image lock, so it built the
kernel only after the op 0x10 change had been committed. The run therefore shows both the
decoded arguments and SysCore's path after a successful op 0x10. The run with the plain `ENOSYS`
kernel is r11-f20. Results are in `$MAKEOBJDIRPREFIX/s24/runs/r14-op10-decode`.

## 3. Decoded layout

All facts below are MEASURED in r14: 16 calls, one per dispatcher thread.

| Field | Value seen |
|---|---|
| `kid` | `0x1f00` in every call (the event identifier of S22) |
| `args_size` | 64 |
| `cookie` | `0xdeadbadecafebeaf` (the library's usual value) |
| block +0x00 u64 | KID of the server this dispatcher serves: 1 (`SceSysCoreApp`), 2 (`SceSysCoreApp2`) |
| block +0x08 u64 | process-local address, a different one per thread, 0x7120 apart (ASSUMED: the library's per-dispatcher object) |
| block +0x10 u64 | `0x7100` in every call (ASSUMED: a size; its meaning is not known) |
| block +0x18..+0x3f | zero |
| `result32` after success | 0 is accepted: each thread goes on to its first `201` |

The calling pattern is also MEASURED:

- After each server create (op 0), eight dispatcher threads start.
- Each thread calls op 0x10 once with its server's KID in the record.
- Each thread then blocks in `201` on that server.
- This happens for `SceSysCoreApp` (KID 1, 8 threads) and then `SceSysCoreApp2` (KID 2, 8 threads).

The server names are ASSUMED from the named objects `SceIpmi00_SceSysCoreApp(2)` that are
created just before each op 0.

## 4. Implementation (architect decision 2026-10-21)

`sce_ipmi.c` `ipmi_diag()` is called before any KID lookup or owner creation:

- size 0 or 64; any other size returns `EINVAL`;
- the record is copied in, and a fault returns `EFAULT`;
- `result32` is set to 0;
- the probe `sce:::ipmi-diag(pid, kid, size, w0, w1, record*)` fires; `record*` is a kernel copy
  that is valid only while the probe fires;
- no object, owner, domain or state is created.

It applies to Orbis processes only; native processes get `ENOSYS`, as for every 622 op. The
kernel does not interpret the record: +0x00 looks like a KID, but nothing checks it. A probe
firing counts as **traced**, not as a silent no-op. The other diagnostic operations still return
`ENOSYS`. Chapter 08 and the M3 design §7 record this decision.

Tests:

- **Host** (`test_ipmi.py`, `test_diag_event_0x10_is_traced_without_state`):
  - the measured record shape and size 0 fire the probe with pid, kid, size and the words;
  - sizes 8/24/63/65/128 return `EINVAL`, and a bad block or `result32` pointer returns `EFAULT`;
    none of these fires the probe or changes `result32`;
  - no IPMI owner is created;
  - a server whose KID equals `kid` is not touched;
  - a native process gets `ENOSYS`.
- **Guest**: in `normal` mode, `ipmi_server` sends the event right after its create: 64-byte
  record → 0, size 24 → `EINVAL`, size 0 → 0. The gate requires the marker
  `ipmi 0x10 diagnostic event`.

## 5. Result and next fatal error

MEASURED (r14):

1. All 16 op 0x10 calls succeed, and the IPMI assert and `ud2` are gone. SysCore's two servers
   each have eight dispatchers blocked in `201`.
2. SysCore's main thread goes on:
   - `regmgr_call` `ENOENT`, as before;
   - `nosys` 122 (`settimeofday`) and 609 (`budget_getid`) several times;
   - `SceBootStatusFlags`-related `evf_set`/`evf_wait` fail `ESRCH`;
   - `/eap_user/data/sce_coredumps` is missing;
   - `nosys` 251 (`rfork`) twice, 22 (`unmount`), 454 and 7 (`wait4`);
   - `/dev/dipsw` ioctls fail `EPERM`/`ENXIO`.
3. Sony output:
   - `launching Audiod/GnmCompositor/VdecProxy/VencProxy failed ret=0x8002004e`
     (`sceKernelGetBudget`);
   - **`Couldn't start Shell Core.`**;
   - `spawn /system/sys/fs_cleaner.elf failed 78`;
   - `cpuset_setaffinity : errno = 1`.
4. ~2370 ms: SysCore creates the `SceMdbg:*` objects and the named object
   `SceIpmi00_SceMDBG0SRV`, and then **dies with SIGBUS** (core dumped):
   - the main thread is in libSceLibcInternal at +0x35954, called from SceSysCore +0x1175 and
     +0x34f8f;
   - every other thread, including all 16 dispatchers, is interrupted (`201` `EINTR`).

The cause of the SIGBUS is not known (ASSUMED: a consequence of an earlier failure, possibly
the failed spawns or the missing budgets). Finding it needs a trace, not a reading of the
binaries.

The next blockers are listed in [S24 §10](s24-syscore-blockers.md).
