# T2 semaphores 549–556 (`op-gf6.18`)

Implementation on `t2/sema`, 2026-10-21. All eight records are **partial**.
The immediate blocker is `libSceHttp2` module start in the first SceSysCore run: it creates,
posts, waits on and deletes `SceHttp2PrxUnloadable` and gets ENOSYS
([S24 §4, runs 5–7](s24-syscore-blockers.md)). This
change implements the raw Orbis ABI in `sce_sema.c`; it does not establish that SysCore now gets
past `libSceHttp2` (blocker 3, the network syscalls, is next in S24's order).

The domain, ID, lock and lifetime model is the one from event flags
([m3-evf.md](m3-evf.md)); this note records only where semaphores differ.

## Evidence

**MEASURED, PS4 11.00** (`s22_sema_max`, [S22 console results §6](s22-console-results.md)): create
of `OpS22Sema`, attr `0x1`, initial 2, max 3 succeeds (handle `0x7d`); `sceKernelOpenSema` of that
name in the same process returns `0x80020003` (ESRCH) with intact guards; delete returns 0. The run
aborts there: no count, wait, timeout, cancel, overflow or delete-with-waiter result exists. The
constants in `s22_evf_sema_impl.h` (EOVERFLOW for a post above max, for instance) are experiment
hypotheses, not measurements.

**MEASURED, VM** (S24 run 7, spike workaround W2): `libSceHttp2` calls `549("SceHttp2PrxUnloadable",
attr 1)`, `555(id, 1)`, `553(id, 1, NULL)`, `550(id)` in that order.

**READ, PS4 11.00 libkernel** (`common/lib/libkernel.sprx`, read-only). The orbdata facts on the
records (`kernel.stubs.found`, lock `f35563c2bf5f`) name the stubs; `kernel.stub_calls` and
`core.json#functions.<NID>` name the wrappers:

| Raw call | Arguments in register order | Public wrapper / NID |
|---|---|---|
| 549 create | name pointer, uint32 attr, int init, int max | `0x23410` / `188x57JYp0g` |
| 550 delete | ID | `0x23460` / `R1Jvn8bSCW8` |
| 551 open | name pointer | `0x23580` / `MwhHNKdBXq8` |
| 552 close | ID | `0x235c0` / `HBkUky2PZPA` |
| 553 wait | ID, int need, uint32 µs timeout pointer | `0x23490` / `Zxa0VhQVTsk` |
| 554 trywait (poll) | ID, int need | `0x234f0` / `12wOHk8ywb0` |
| 555 post (signal) | ID, int count | `0x23520` / `4czppHBiriw` |
| 556 cancel | ID, int count, int waiters pointer | `0x23550` / `4DM06U2BNEY` |

Create checks the public option pointer (r9) and returns `0x80020016` without a syscall when it is
not NULL (`0x2341b`), then moves public arguments 2–5 to raw 1–4 (`0x23420`–`0x2342a`); attr is
forwarded unchanged. Create/open sign-extend the raw result and store eight bytes into the public
handle (`0x23437`, `0x23596`); the kernel never sees that pointer. The wait wrapper retries errno 4
with the same three registers (`0x234b0`–`0x234ca`), so the remaining time written back on EINTR is
the budget of the retry. Errors become `0x80020000 | errno` (`0x23447`). `__sys_osem_open`/`close`
(`kPGXeSQeoWc`, `raO+bB7q2cY`) export the bare stubs. No packed argument block or user-resident
object exists; nothing goes to `types.toml`.

### Create attributes (census)

A census of the constant `edx` at every PLT call of `sceKernelCreateSema` in the 11.00 module set
(`obj/ps4fw-11.00/11.00`, `system/` and `system_ex/`) found **147 call sites in 32 modules** with only
these values: `0` (6), `1` (61), `2` (1), `0x100` (3), `0x101` (73), `0x102` (1). Two pass a register:
the `libSceHttp2` helper `0x4770` (a tail call; its caller passes 1 per the S24 trace) and the
`libSceNpCommon` wrapper `0x750a`. The orbdata call facts (`measured/ps4/images/*/kernel.json`,
`calls`) agree for the modules they cover. Examples: SceSysCore `0x1d5b`
`SceSysCoreProcSpawnSema` `0x101` (init 0, max 1), `0x27ee9` `SceSysCoreEventSemaphore` `0x101`
(max `0x2d2`), `0x989` `SceTraceMemorySem` `0x100`; SceShellCore `0x2f5f01`
`SceLncUtilKeepAliveShellUI` `0x100`; libSceSystemService `0x64ac` `SceLncAsyncCallSema` `0x2`,
`0x643c` `SceLncSuspendBlockCount` `0` (max `0x7fffffff`); libswreset `0x1a5` `/SW_RESET_SEM`
`0x101`.

Meaning of `0x100`: every name passed as a constant to `sceKernelOpenSema` whose creator was found
is created with `0x100`: `SceSysCoreProcSpawnSema` (opened by SceSysCore itself at `0x2230`, then
waited on and closed), `SceSysCoreProcSema` (`0x17b05`, `0x17bb2`), `SceSysCoreEventSemaphore`
(opened by libSceSysCore `0x41b`, another process), `SceLncUtilKeepAliveShellUI` (created by
ShellCore, opened by libSceSystemService `0x871c`), `/SW_RESET_SEM` (libswreset create, swreset open
`0x1a6`). The measured open of an attr `0x1` semaphore fails with ESRCH. As for event flags, this
is an inference from reads, not a measurement — but unlike event flags, SysCore's own start path
opens a semaphore by name, so open must succeed for `0x100` objects to make progress.

## Semantics implemented

**ASSUMED / provisional** unless marked:

| Operation / condition | Behaviour |
|---|---|
| Create | attr ⊆ `0x103`, low bits ≠ 3 (0/1 FIFO, 2 priority, `0x100` publishes the name); init ≥ 0, max ≥ 1, init ≤ max; otherwise EINVAL. NULL name EINVAL; bad pointer EFAULT; no NUL in 256 bytes ENAMETOOLONG. Returns a positive ID (handle). |
| Open | Live object with attr `0x100` and that name in the caller's jail-tree domain: a **new handle** of the caller. Otherwise ESRCH (MEASURED for attr 1, same process). Duplicate published names are allowed; open finds the oldest live one. |
| ID lookup | Handles belong to the image that got them; missing, foreign, closed IDs: ESRCH. |
| Close | Releases the handle. The last handle of an object ends it. A private object has one handle, so close equals delete. |
| Delete | Ends the object through any of its handles: unpublishes the name, wakes waiters, releases that handle. Other handles become stale (ESRCH; close releases them, delete releases them and returns ESRCH). |
| Wait / poll | need ≤ 0 or > max: EINVAL. Taken immediately only when no waiter is queued (no barging) and count ≥ need; poll otherwise EBUSY. |
| Queue | Grants run in queue order; the first waiter whose need exceeds the count blocks those behind it. A waiter that leaves (timeout, EINTR) lets the next one try. FIFO by arrival; attr 2 by a `td_priority` snapshot, FIFO ties (as EVF). |
| Post | count < 0 EINVAL; 0 accepted. count + post > max: **EINVAL** with no change (the S22 experiment guessed EOVERFLOW; open-source reimplementations use EINVAL; neither is measured). |
| Cancel | count −1 restores the initial count; < −1 or > max EINVAL. Wakes every pending waiter with ECANCELED, sets the count, writes the number woken (NULL allowed); the state is committed before that copy. |
| Waiter of a deleted / last-closed object | **EACCES** (follows open-source reimplementations; EVF uses EIDRM; unmeasured). |
| Timeout | uint32 µs, NULL infinite, 0 checks once; ETIMEDOUT with 0 written. Remaining time is written on every outcome after copyin, EINTR included; `ustosbt`/`sbttous` as EVF. ERESTART becomes EINTR. |
| Exit / exec | Every handle of the image is released as by close, before the final `sce_proc` reference. A shared object survives its creator while another image holds a handle. |
| Limits | ENOSPC: 1024 handles per image, 8192 handles + objects per domain, 1024 sleepers per object, ID space exhausted (IDs are not reused). |

Named objects live in the jail-tree domain (jail OSD at the highest jail below `prison0`), as
EVF and IPMI: a sibling top-level jail cannot open them, a child jail can, and an image cannot move
to another tree once it has semaphore state (EBUSY at attach). Objects pin the domain, handles pin
the image owner, sleepers pin the object; final frees run outside the mutex and only then return
credits. Copies (`copyinstr`, `copyin`, `copyout`) never run under the domain mutex.

## Validation

Host: `tests/orbis/test_sema.py` compiles production `sce_sema.c` against the checked KPI doubles of
the IPMI/EVF harness and covers attrs, counts and max, the Http2 sequence, timeouts with frozen-clock
deadlines and remaining time, EINTR/ERESTART, FIFO/priority, no barging, head-of-line blocking and a
departing head, cancel, delete/close/detach with sleepers, shared handles across images, creator exit,
duplicate names, jail domains and attach, native rejection, bounds, ID exhaustion, copy faults and
jail OSD release with an active waiter. `test_namedobj.py` checks the detach hook order.

Guest: runner group `sema` (`tests/orbis/sema_guest.py`, image `tests/orbis/images/sema.c`):
scalar operations in one image; two Sony processes in the jail, where the peer gets ESRCH for the
private name and opens and posts the owner's `0x101` semaphore; blocked-waiter scenarios for
post/cancel/delete/close/EINTR synchronised on the `scesem` wchan; `vmstat -m` accounting showing
only the persistent jail domain after all processes exit.

## Console questions (next round)

1. Does `0x100` publish the name (create `0x101`, open from the same and a second process)? Which ID
   does open return, does close of the opened handle keep the object, does delete through it end
   it, and what happens to the name when the creator exits?
2. Duplicate shared names on create (EEXIST or allowed), name length limit (longest constant seen is
   31 characters, `AppmgrCoredumpHandlingEventSema`), NULL name.
3. Post above max (EINVAL or EOVERFLOW), post 0, negative values, need 0 / > max, init > max, max 0.
4. Errno of a waiter when the semaphore is deleted or its last handle closed (EACCES, EIDRM, other).
5. Cancel: meaning of −1 and other negatives, the value written to the waiter count, its errno for
   waiters.
6. Grant order: barging, head-of-line blocking with mixed needs, priority mapping.
7. Timeout write-back on success, timeout and EINTR; the quota errno.
