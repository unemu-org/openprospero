# T2 jailed `thr_new` EPERM for Sony explicit-scheduling threads (`op-mol.12`)

Research and implementation note, 2026-10-22, branch `t2/thr-new`. Evidence labels as in chapter 11:
**MEASURED** (a run printed it), **READ** (source or a Sony binary read, offsets only, no bytes
in the repository), **INFERRED** (follows from MEASURED + READ), **ASSUMED** (not checked).

## Summary

- SysCore's two failing `thr_new` calls are explicit-scheduling threads. libkernel turns a Sony
  `SCHED_FIFO` attribute into `rtp = {RTP_PRIO_FIFO, <Sony priority>}` and a `SCHED_RR` attribute
  into `{RTP_PRIO_REALTIME, <Sony priority>}`. The priority is passed **unchanged**, in Sony's
  domain 256–767.
- FreeBSD `thread_create` refuses FIFO/REALTIME without `PRIV_SCHED_SETPOLICY`, and
  `prison_priv_check` never grants it. stable/15 has no `allow.*` parameter for it, and
  `mac_priority` cannot grant it inside a jail. Even with the privilege, the call would fail with
  `EINVAL`, because the priority is above `RTP_PRIO_MAX` (31).
- Native `thr_new` also drops the thread name: libkernel passes it in `spare[0]`. Most SysCore
  threads therefore carry the process name (MEASURED in a core).
- Recommendation: option (b), an Orbis adapter for 455 and 466 in `sys/compat/sce`. It maps
  Sony FIFO/RR to the timeshare class (**faking**: no strict priority), keeps Sony's
  class/priority for read-back, and applies the name. No FreeBSD patch, scheduling privilege
  or starvation risk. Native scheduling readback limitations are explicit in §5.
  Real-time classes stay behind a later ADR-011 hook, to be added only if a
  measurement shows they are needed.

## 1. Which calls fail, and what they ask for

### 1.1 Trace (MEASURED)

S24 runs r20-metadbg, r21-umtx, r22-loader and r23-loader
(`obj/s24/runs/r2*/trace.txt`) show the same picture. For SceSysCore.elf: `count thr_new 27`,
`failcount thr_new errno 1: 2`, `count rtprio_thread 1` (no failure), `count orbis_thr_set_name 3`.
The two failures, in order (r20 lines 457/460):

```
1863 1337 SceSysCore.elf fail thr_new(0x7fffffffb720, 0x68, 0x0, 0x0) = -1 errno 1
1863 ...  path orbis_namedobj_create("SceSysCore:system", ...)
1863 ...  path orbis_namedobj_create("SceSysCore:button", ...)
1863 1337 SceSysCore.elf fail thr_new(0x7fffffffb700, 0x68, 0x0, 0x0) = -1 errno 1
```

The first failure follows the `/user/data/sce_logs/log.bin` open directly. The trace prints only
the `thr_param` pointer, so the `rtp` contents are not in the trace. They come from the READ
below. r24-evf and r25-evf have no `trace.txt`.

**MEASURED** (r20 `cores.txt`, lldb `thread list` of the SysCore core): 24 threads. 22 are
named `SceSysCore.elf` (the process name), and only `SceMdbg:IPMI` and `SceMdbg:Event` carry
their own names.

### 1.2 libkernel path (READ, `system/common/lib/libkernel.sprx` 11.00; SysCore loads it, S24 §2)

Addresses come from orbdata `measured/ps4/libkernel/core.json` (`functions.<NID>.address`) and
names from `external/ps4libdoc/.../libkernel.sprx.json`.

| What | Where | Fact |
|---|---|---|
| `scePthreadCreate` `6UgtwV+0zb4` | +0x138e0 → +0x6da0 | Builds a 0x68-byte `thr_param` on the stack and calls the 455 stub at +0x16b0. Fields: entry, arg, stack base/size, TLS base, TLS size 0x40, child/parent tid, `flags = attr & THR_SYSTEM_SCOPE`. `rtp = NULL` when the attribute's inheritsched is 4 (`PTHREAD_INHERIT_SCHED`), otherwise a pointer to a stack `struct rtprio`. **`spare[0]` (+0x50) = the name argument.** |
| policy/param → `rtprio` | +0x8d20 | policy 1 (`SCHED_FIFO`) → type 10 `RTP_PRIO_FIFO`; policy 3 (`SCHED_RR`) → type 2 `RTP_PRIO_REALTIME`; anything else → type 3 `RTP_PRIO_NORMAL`. `rtp.prio` = Sony `sched_priority`, truncated to 16 bits, **not rescaled**. |
| `rtprio` → policy/param | +0x8d50 (466 `RTP_LOOKUP`) | Inverse: 10 → 1, 2 → 3, else → 2; the priority is returned raw. This is the one `rtprio_thread` call in the trace (ASSUMED: the initial-thread lookup). |
| set path | +0x8de0 (used by `scePthreadSetprio` `W0Hpm2X0uPE` +0x14230 → +0xb560) | Same forward mapping, then 466 `RTP_SET`. |
| `scePthreadAttrSetschedpolicy` `4+h9EzwKF4I` | +0x143e0 → +0x3d10 | Accepts only policies 1 and 3. |
| `scePthreadAttrSetschedparam` `DzES9hQF4f4` | +0x143c0 → +0x3cc0 | Requires the attribute policy to be 1 or 3 and checks the priority against a table at +0x58280. |
| `scePthreadAttrSetinheritsched` `eXbUSpEaTsA` | +0x143a0 → +0x3c90 | Accepts 0 (explicit) or 4 (inherit). |
| priority table +0x58280 | data | FIFO 256–767, default 700; OTHER 768–959, default 900; RR 256–767, default 700. |
| default attribute +0x582a8 | data | policy 1 (FIFO), inheritsched 4, priority 700, `THR_SYSTEM_SCOPE`, stack 64 KiB. |

So every explicit-scheduling Sony thread reaches `thr_new` as FIFO or REALTIME with a priority
of 256 or more. Inherit-scheduling threads pass `rtp = NULL`, which is why 25 of 27 succeed.
`SCHED_OTHER` (type 3) is reachable only through `RTP_LOOKUP` read-back. A thread created with
`NORMAL` would be accepted natively, with its priority forced to 0.

### 1.3 SysCore call sites (READ, `system/sys/SceSysCore.elf` 11.00)

SysCore imports `scePthreadAttrSetinheritsched` and `...Setschedparam`, but not
`...Setschedpolicy`. Its explicit threads therefore use the default policy, FIFO. There are three
explicit sites (`scePthreadAttrSetinheritsched(attr, 0)`):

| Site | Thread name (create's 5th argument) | Sony priority | rtp sent | In S24 runs |
|---|---|---|---|---|
| +0x349a0…+0x34b5f | `SceDtl:Writer` (or `SceDtl:Disable` on its other branch) | 500 (`0x1f4`) | `{10, 500}` | failure 1 (after the `log.bin` open) — INFERRED |
| +0x337e0…+0x33846 | `SceSysCore:button` | 256 (highest FIFO) | `{10, 256}` | failure 2 (after the `SceSysCore:button` namedobj) — INFERRED |
| +0x7bc50 `setPthreadAttr`, called from +0x6f330 and +0x7f08c | `SceMbusKmodEventPolling`, `SceMbusIpcDispatcher` | 680 (`0x2a8`), stack 128 KiB | `{10, 680}` | not reached in r20–r23 (evf open fails earlier); expected to fail the same way once Mbus init runs (t2-boot-flags §4) — INFERRED |

The errno alone already narrows the type. `thread_create` returns EPERM only from the
FIFO/REALTIME privilege branch (other types give EINVAL or succeed), so `rtp.type ∈ {2, 10}`
is INFERRED from the MEASURED errno even without the READ.

### 1.4 Sony class → FreeBSD `rtprio` type (READ)

| Sony policy | Priority range | Type libkernel sends | Native result in the jail |
|---|---|---|---|
| `SCHED_FIFO` (1), default | 256–767 | `RTP_PRIO_FIFO` (10) | EPERM (priv); with priv: EINVAL (prio > 31) |
| `SCHED_RR` (3) | 256–767 | `RTP_PRIO_REALTIME` (2) | same |
| `SCHED_OTHER` (2) | 768–959 | `RTP_PRIO_NORMAL` (3) | accepted, priority ignored (forced 0; timeshare parent skips `rtp_to_pri`) |
| — | — | `RTP_PRIO_IDLE` (4) | never sent by libkernel; native `thr_new` gives EINVAL |
| inherit (4) | — | `rtp = NULL` | accepted; the new thread inherits the creator's class (timeshare) |

ASSUMED: on the console, Sony's kernel accepts 256–767 for FIFO/RR (the library would not pass
them otherwise). How that maps onto the console's run queues is not measured.

## 2. The FreeBSD check (READ, `freebsd-src` stable/15 `03d26200a599`)

- `sys/kern/kern_thr.c` `kern_thr_new` (l.183): copies in `param->rtp` and calls
  `thread_create(td, rtpp, …)`. `thread_create` (l.206–231):
  `case RTP_PRIO_REALTIME: case RTP_PRIO_FIFO: if (priv_check(td, PRIV_SCHED_SETPOLICY) != 0)
  return (EPERM); if (rtp->prio > RTP_PRIO_MAX) return (EINVAL);`. `RTP_PRIO_NORMAL` sets
  prio 0, and anything else returns EINVAL. At l.293 `rtp_to_pri` is skipped for
  timeshare→NORMAL. **The privilege is `PRIV_SCHED_SETPOLICY` (203), not
  `PRIV_SCHED_RTPRIO` (202).**
- `sys/kern/kern_resource.c` `sys_rtprio_thread` (466) `RTP_SET` (l.~370): a REALTIME/FIFO base
  needs `PRIV_SCHED_RTPRIO`. `rtp_to_pri` (l.490) rejects prio > 31 for REALTIME/IDLE and
  prio > 167 for NORMAL. `RTP_LOOKUP` returns the FreeBSD-domain value (`pri_to_rtp`), which
  libkernel then reads as a Sony value.
- `sys/kern/kern_priv.c` `priv_check_cred`: MAC `priv_check` deny → **`prison_priv_check`; an
  error ends the check** → … → superuser → MAC `priv_grant` last.
- `sys/kern/kern_jail.c` `prison_priv_check`: the jail allows only `PRIV_SCHED_DIFFCRED`,
  `PRIV_SCHED_CPUSET` and `PRIV_SCHED_DIFFJAIL` (l.4479–4481). `PRIV_SCHED_SETPOLICY`,
  `PRIV_SCHED_RTPRIO`, `_SET`, `_SETPARAM` and `_IDPRIO` fall to the `default: return (EPERM)`
  (l.4679). The uid does not matter: root in the jail is refused as well.
- `sys/sys/jail.h` `PR_ALLOW_*`: set_hostname, sysvipc, raw_sockets, chflags, mount, quotas,
  socket_af, mlock, read_msgbuf, unprivileged_proc_debug, suser, reserved_ports, nfsd, extattr,
  adjtime, settime, routing, unprivileged_parent_tamper, setaudit (plus runtime `allow.mount.*`).
  **No `allow.*` covers scheduling.**
- `sys/security/mac_priority/mac_priority.c`: grants `PRIV_SCHED_RTPRIO`/`SETPOLICY` to gid 47
  (`realtime`) through `mpo_priv_grant`. That hook runs only after `prison_priv_check` has
  passed, so it **cannot help a jailed process**.
- `sys/kern/sched_ule.c` `sched_priority` (l.1760): ULE recomputes a timeshare thread's user
  priority from its interactivity score and nice. A `NORMAL` priority set through `rtprio` is
  therefore overwritten at the next recomputation (READ; m3-freebsd-class row 327 uses a stopped
  target for this reason).

## 3. Options

| | What | Cost | Scheduling semantics | Isolation |
|---|---|---|---|---|
| (a) existing jail parameter | none exists in stable/15 (§2) | — | — | — |
| (a′) new `allow.sched_rt` (`PR_ALLOW_*` + 3 cases in `prison_priv_check`) | ADR-011 hook, ~20 lines, upstreamable | real FIFO/RR | Sony processes can starve the guest |
| (b) Orbis adapter for 455/466, FIFO/RR → timeshare | `sys/compat/sce`, ~150–250 lines plus tests; two `syscalls.master` rows | **faking**: Sony's FIFO/RR class and its priority order are not enforced (ULE decides) | none: no privilege granted |
| (b′) adapter mapping to real FIFO/RR (256–767 → 0–31) | (b) plus (a′) | faithful class; priorities compressed 16:1 (ASSUMED acceptable) | as (a′) |
| (c) grant via MAC | `mac_priority` cannot work in a jail (§2); a custom MAC policy is ruled out by the ADR-010 2026-10-21 amendment (privileges come from the jail) and would still need the prison hook | — | — |
| (d) let libkernel fall back / patch Sony | not allowed (unmodified Sony userspace) | — | — |

Points that decide it:

1. **Privilege alone is not enough.** With (a′) or (c), FIFO/RR at priority 256–767 still fails
   with `EINVAL` (`RTP_PRIO_MAX` = 31). Some translation of the priority domain is needed in
   every option, so a 455/466 adapter is unavoidable.
2. **The adapter is needed anyway, for the name.** libkernel puts the thread name in
   `spare[0]`, and native `thr_new` ignores it. That costs us all thread names in cores,
   `procstat -t` and DTrace (MEASURED §1.1), and later Sony code that reads names back
   (`scePthreadGetname`, ASSUMED). An Orbis `thr_new` applies the name the same way
   `sys_orbis_thr_set_name` already does (`orbis_misc.c`).
3. **Starvation in a VM is real for (a′)/(b′).** `SceMbusKmodEventPolling` is a poll loop over
   kmod events whose device does not exist yet. If its wait returns at once, a FIFO thread at
   the top Sony priority spins above every timeshare thread in the guest (supervisor, sshd,
   gate). ULE has no real-time throttling. Under the project policy a jail gap is a P4 note,
   but a guest livelock is a test-infrastructure failure, not an isolation gap.
4. **(b) does not change anything the jail protects** and adds no FreeBSD hook (ADR-010,
   ADR-011). Its only cost is a semantic gap: Sony code that relies on strict FIFO preemption
   (priority-ordered handoff without locks, audio/video deadlines) may behave differently. That
   gap is the same as `t2-umtx.md`'s unresolved priority-ceiling domain, and both should share
   one Sony↔FreeBSD priority helper.

### Recommended: (b), labelled FAKING

An Orbis adapter for 455 and 466 in `sys/compat/sce` (for example in a new `sce_thr.c`; the
`syscalls.master` rows for 455 and 466 point at it instead of the native calls):

- **455**: copy in `thr_param`; validate `flags` as native does. If `rtp` is non-NULL, copy it in
  and translate:
  - type 10/2 with prio 256–767 → create with `rtp = NULL` (inherit timeshare);
  - type 3 → native NORMAL;
  - anything else → EINVAL, a one-shot diagnostic (`ppsratecheck`, as in `sce_event.c`) and an
    SDT probe `sce:thr:prio-faked` carrying the Sony class and priority.
  Create through the exported `kern_thr_new` with a kernel copy whose `rtp` is 0 (`kern_thr_new`
  copies `rtp` in from user space, so either the adapter passes `rtp = 0`, or it calls
  `thread_create` with a kernel `rtprio` together with its own init callback; ASSUMED:
  `thr_new_initthr` is static, so the first form avoids a hook). After success, copy in the name
  from `spare[0]` (bounded `copyinstr`, `MAXCOMLEN`) and set `td_name` on the new thread, found
  through `child_tid`/`tdfind`. A bad name pointer: ASSUMED ignored, as an unnamed thread; to be
  measured on the console.
- **Read-back**: remember the Sony class and priority per thread so that 466 `RTP_LOOKUP` and
  `scePthreadGetprio`/`Getschedparam` return what Sony set (for example 1/700), not the
  timeshare value. Where it lives is an implementation decision: `td_emuldata` is unused by the
  Orbis ABI (no reference in `sys/compat/orbis|sce`), but it needs a thread-exit free hook. A
  smaller alternative is an encoding that keeps only `{type, prio}` (4 bytes). Native LOOKUP
  would hand libkernel a timeshare value (0–167, `NORMAL`), which it reads as `SCHED_OTHER` with
  an out-of-range priority (INFERRED from +0x8d50).
- **466 `RTP_SET`**: the same translation; it records the Sony value and does not change the
  class. Other functions go to the native call.
- Chapter 06 (dated amendment): "Sony FIFO/RR classes run as timeshare. Priority is recorded,
  not enforced (FAKING) until a measurement requires real-time classes; then (b′) with an
  ADR-011 `allow.*` hook." Risk map row 64 gets a sibling row. A P4 note under `op-c1b` records
  the semantic gap, not an isolation gap.

Not recommended now: (a′)/(b′). They are a FreeBSD patch plus a starvation risk, which is only
justified by a measured Sony dependency on strict FIFO behaviour.

Related, out of scope: `cpuset_setaffinity` EPERM (S24 §10.2 row 3, `failcount … errno 1` in
r23). It is a separate jail cpuset-root question, not this privilege.

## 4. Tests that would prove the fix

Guest test `tests/orbis/images/thr_prio.c` (Orbis image, run in jail `sony` by
`tests/orbis/run.py`; host test `tests/orbis/test_thr_prio.py`). It calls the real
`libkernel.sprx` exports, not raw syscalls, so libkernel's mapping (§1.2) is exercised:

1. **Each class creates in the jail.** Explicit inheritsched with FIFO at 256, 500, 680, 700 and
   767, and RR at 256 and 767. Each `scePthreadCreate` returns 0, and the thread runs, writes a
   marker and joins.
2. **Inherit and default attribute.** A NULL attribute (FIFO 700, inherit) and an explicit
   inherit both succeed (regression guard for the 25 calls that work today).
3. **Boundaries (libkernel-side).** FIFO 255 and 768 → `scePthreadAttrSetschedparam` returns
   `0x80020016` (EINVAL) before any syscall. Policy 2 through `scePthreadAttrSetschedpolicy` →
   EINVAL (READ +0x3d10; confirms the table).
4. **Read-back.** `scePthreadGetprio` and `scePthreadGetschedparam` inside each thread return
   the class and priority it was created with. `scePthreadSetprio(self, 300)` followed by
   `Getprio` returns 300.
5. **Name.** A thread created with name `OpThrPrio:FIFO256` shows that name in `procstat -t`
   (host test reads it) and through `scePthreadGetname`.
6. **Raw ABI negatives** (raw 455/466 from the same image): `rtp.type = 4` (IDLE) → EINVAL;
   FIFO with prio 1000 → EINVAL; a bad `rtp` pointer → EFAULT; a bad name pointer → the
   behaviour fixed after the console run.
7. **Native unchanged.** A native jailed process calling `thr_new` with `RTP_PRIO_FIFO` still
   gets EPERM (the adapter is Orbis-only, and the jail is not widened).
8. **Console oracle (PS5 or PS4, `console-experiments`).** The same image run on hardware
   records the real return values and read-back for steps 3, 4 and 6. Any difference from the
   VM is a finding, not a test to relax.
9. **S24 re-run (integration).** `failcount SceSysCore.elf thr_new` is absent. `SceDtl:Writer`,
   `SceSysCore:button` and, on `t2/evf-named`, `SceMbusKmodEventPolling` and
   `SceMbusIpcDispatcher` appear by name in the core or in `procstat -t`. The `ipmi` wait from
   t2-boot-flags §4 is re-checked.

Gate scope: kernel code, so the full gate (chapters 12 and 13).

## 5. Implementation (owner decision 2026-10-22, option B)

`kernel/sys/compat/sce/sce_thread.c` implements Orbis 455 and 466. Both contracts are
`class = "adapter"`, `status = "partial"`, with `overrides_freebsd` and the reason stated.
**Approximation: Sony priorities are recorded, not enforced.** Exactly `RTP_PRIO_FIFO` (10)
and `RTP_PRIO_REALTIME` (2), with unsigned 16-bit priority 256–767 inclusive, are represented
by `RTP_PRIO_NORMAL` threads. ULE decides execution order; there is no FIFO/RR preemption,
priority ordering or deadline guarantee. No FreeBSD patch, scheduling privilege or jail
parameter is added. Real realtime through a future `allow.sched_rt` hook (option A′) is
separate later work and is not implemented here.

### Creation, state and lifecycle

- 455 copies and zero-extends `thr_param` using native size/flag checks. It calls the existing
  exported `thread_create` with a kernel `rtprio`, using the same amd64 TID copyout, upcall and
  TLS helpers as native `thr_new_initthr`. Orbis is LP64, so TIDs use `suword`. A Sony realtime
  request explicitly selects NORMAL, including when a privileged native observer has changed
  the creator's actual class. Non-Sony requests retain native `thread_create` checks.
- FreeBSD OSD (`OSD_THREAD`) stores a separate allocation per thread, protected by `PROC_LOCK`
  after publication. This existing mechanism provides destruction on failed creation and
  deferred reaping; deregistering the slot also drains unreaped state on module unload.
  `td_emuldata` is left available to other ABIs. State is installed by the initialization
  callback before the child becomes runnable. There is no post-creation TID lookup or reliance
  on optional user TID pointers. Inherit-scheduling threads copy the creator's recorded values;
  a thread with no recorded Sony request retains native LOOKUP results.
- The existing Sony process-fork handler copies the calling thread's scheduling record into
  independent child state, including RFMEM forks. `sv_onexec_old` deletes the surviving
  thread's OSD slot on exec; other threads are reclaimed normally. OSD is not copied by native
  thread allocation, so reused TIDs cannot recover a previous thread's record.
- 466 preserves `p_cansee`/`p_cansched`, target lookup and copy errors. Sony SET selects NORMAL
  and publishes the Sony values under the same process lock. LOOKUP returns the Sony record
  while the actual class is NORMAL. Observing another class, at LOOKUP or inheritance, clears
  the record permanently. A successful NORMAL SET **through the Orbis adapter** replaces the
  record; a failed SET leaves it intact. Native targets always use the native syscall, even
  for an Orbis caller. Native callers retain jailed FIFO/RR `EPERM`. Native callers changing
  an Orbis target bypass the record: see the limitation below.
- The name in `spare[0]` is copied before creation, truncated as native `thr_set_name` does
  (`MAXCOMLEN`, 19 characters). An invalid optional name is ignored (**ASSUMED**, not measured
  on Sony hardware). `sv_schedtail` applies the copied name once before the child's first
  userspace instruction: native `thread_create` assigns the process name after its initializer,
  so setting it inside the initializer would lose it. `sce:thr::prio-faked` observes accepted
  approximations with their requested type and priority.

**Guest regression correction and native-change limitation (option B, no FreeBSD patch):**
the full VM run `obj/check/20261022-164209/orbis/results.log` fails inherited readback and
the exit check. `sched_priority` calls `sched_user_prio` during ordinary ULE execution,
changing the same `td_base_user_pri` that `pri_to_rtp` reports. The old equality check thus
mistakes ULE recalculation for an explicit native SET and discards the parent's Sony request.
The guest's `create(10, ...) && create(11, ...)` then skips `OpNoTID` after the first child's
readback fails; the log contains `OpInherit` but no `OpNoTID`. The exit check subsequently
fails for that absent child. This is not an OSD leak or a destructor retaining a thread.

**Accepted limitation:** without a native scheduling hook, a successful native NORMAL SET
cannot be distinguished reliably from ULE's ordinary timeshare priority adjustments. Native
NORMAL changes (including changes to a different priority) therefore do **not** clear the
Sony record: raw Orbis LOOKUP can return stale Sony values, and inherited threads or forks
can copy them. Leaving NORMAL and returning before LOOKUP or inheritance observes the other
class is also undetectable and can retain stale values. If the other class is observed, its
native values are returned and the record is permanently cleared, preventing later revival.
The adapter's own successful NORMAL SET and exec still clear the record. OSD ownership and
destruction are unchanged.

This deliberately narrows the readback claim rather than comparing ULE's mutable priority
or introducing a hook. The generation patch proposed in `82c340c` was rejected and removed,
including its build-pin and README entries; no `struct thread` extension or native scheduling
change is part of option B. The shared `freebsd-src` checkout must never be modified by this
worker, including for validation.

The guest probe now sleeps before readback and inheritance to exercise ULE adjustment,
and always attempts both inherited creations so a readback failure cannot skip an exit
subject. Guest assertions remain; host edge-case expectations explicitly describe the
accepted limitation instead of claiming native NORMAL changes are detected.

### Boundary analysis and libkernel readback

The raw negative example in §4 item 6 was a proposed oracle, not a Sony measurement. In
particular, raw FIFO priority 1000 is **EPERM in the jail**, not EINVAL: preserving native
privilege-before-range checks is part of option B. No out-of-domain realtime value receives
the approximation.

| Request | Result |
|---|---|
| libkernel FIFO/RR attribute priority 255 or 768 | library rejects with `0x80020016` (EINVAL), before 455 (READ §1.2) |
| raw 455/466 exact FIFO/RR, priority 256–767 | timeshare, Sony type/priority recorded and returned |
| raw 455/466 FIFO/RR, priority 0, 31, 255, 768, 1000 or 65535 | native EPERM in a jail; no record change |
| raw 455 IDLE or unknown type | native EINVAL |
| raw 455 NORMAL | accepted; native ignores requested priority |
| raw 466 NORMAL priority above 167 | native EINVAL; earlier Sony record retained |
| bad `rtp` pointer | EFAULT for a visible existing target; native target/permission error precedence retained |
| unknown 466 function | native EINVAL for an existing target |

**READ, additional local inspection of the same 11.00 libkernel, offsets only:**
`scePthreadGetprio` (`1tKyG7RlMJo`, +0x141b0) and `scePthreadGetschedparam`
(`P41kTWUS3EI`, +0x14210) both call +0x80e0. That routine locks the pthread object and
returns its cached policy at +0x90 and priority at +0x98, for self and another pthread;
it does **not** call 466. `scePthreadSetprio` reaches +0xb560, which calls +0x8de0/466 when
an effective priority change is needed and writes +0x98 after success (the OTHER-policy
path changes only the cache). Thus successful library creation/set paths retain their Sony
cache and no additional getter syscall needs adapting. Raw 466 updates do not rewrite
libkernel's userspace cache; direct syscall callers must use RTP_LOOKUP. The original +0x8d50
466 LOOKUP path still needs the recorded kernel values. No Sony bytes are added to the tree.

### Tests and validation

`tests/orbis/images/thr_prio.c` is an independently written raw-ABI guest probe. It creates
FIFO and RR at **each** of 256/500/680/700/767, verifies readback inside each child after brief
sleep/wakeup cycles, sets each live child's class/priority and reads it back, checks inheritance
without TID pointers, NORMAL reset, raw boundary errors and completion/TID removal. The runner's new
`thr_prio` group keeps all twelve threads alive while jailed `procstat -t` reads their names,
then releases them through stdin. `thr_prio_native.c` executes in the **same jail** and requires
EPERM from native 455 and 466 for FIFO at priorities 1 and 700. No raw pipe2/542 is used
(Orbis 542 is evf_wait). Select this group with `tools/check.sh orbis --only thr_prio`, or by
record 455/466. The full gate is still required before merge.

`tests/orbis/test_thr_prio.py` executes the production C against faultable kernel-service
doubles: both classes/all five priorities, out-of-domain native errors, target/visibility
checks, failed initialization ownership, names/truncation/bad pointers, inheritance, fork,
exec, record reset and module drain. It covers failed native SET preservation, the documented
native NORMAL/identical-SET/unobserved-round-trip limitations, permanent invalidation of an
observed non-NORMAL class, and ULE priority changes across thread/fork inheritance. All fifteen
host test cases remain, with the rejected kernel-counter test replaced by a check that option B
requires no native scheduling patch. The host tests also compile both freestanding guest
probes and verify the jailed command plan; they do not execute libkernel's public APIs.

No-hook revision validation: **15 adapter host tests, OK** with ASan/UBSan; full Orbis host
suite **427 tests, OK, four fixture-dependent skips**; contract-tool suite **98 tests, OK**.
The contracts check (365 syscalls, 28 structs) and `git diff --check` pass. `sce_thread.c`
compiles against the approved shared headers with the actual buildkernel flags, including
`-Werror` and `-Wcast-qual`. The shared checkout was only read; `git -C freebsd-src status
--short` lists exactly `lib/libsysdecode/mktables`, `sys/cddl/dev/systrace/systrace.c`,
`sys/kern/kern_umtx.c` and `sys/sys/umtx.h`, the four approved patched files.

The earlier 12/12 partial guest result used the rejected patched kernel and does not validate
this revision. The full guest gate must be rerun with the approved FreeBSD patch set.

### S24 re-run r27 (supervisor, 2026-10-22)

r27 ran on a temporary integration of this branch with t2/evf-named (label `r27-thr-evf`). The raw outputs are in `$MAKEOBJDIRPREFIX/s24/runs/r27-thr-evf`.

- **MEASURED:** no `thr_new` fails. SysCore's threads carry their own names, for example `SceDtl:Writer` and `SceMbusIpcDispatcher`.
- With named event flags, SysCore reaches Mbus init. Its next barrier is the AvSetting IPMI service (op-mol.25, `docs/research/t2-mbus.md`), which has nothing to do with scheduling.
- The VM gate passed 233/233 on the final branch, without any FreeBSD patch.

### Proposed chapter 06 text (owner edits the chapter)

> **2026-10-22, op-mol.12, option B:** Orbis syscall adapters 455 (`thr_new`) and 466
> (`rtprio_thread`) accept Sony FIFO/RR priorities 256–767 and run those threads as normal
> FreeBSD timeshare threads. This is an approximation: Sony class and priority are recorded
> per thread for RTP_LOOKUP, not enforced by ULE. Libkernel's Getprio/Getschedparam read its
> own pthread cache, maintained by successful library creation/set paths. Inherited threads
> and forks copy the recorded request; exec clears it. `thr_param.spare[0]` supplies the thread
> name before userspace starts. Native scheduling privileges and jail denials are unchanged.
> Real FIFO/RR, including an `allow.sched_rt` hook, is separate later work requiring evidence
> that strict scheduling semantics are necessary. See `docs/research/t2-thr-new.md`.

## Sources

- S24 runs `obj/s24/runs/r20-metadbg`, `r21-umtx`, `r22-loader`, `r23-loader` (`trace.txt`,
  `results.log`, `cores.txt`); [s24-syscore-blockers.md](s24-syscore-blockers.md) §9.2 row 2,
  §10.2 row 3.
- `t2-boot-flags.md` §4 (branch `t2/evf-named`), [t2-umtx.md](t2-umtx.md) (ceiling domain
  256–767, same table +0x58280).
- orbdata: `measured/ps4/libkernel/core.json`, `external/ps4libdoc/system/common/lib/libkernel.sprx.json`.
- FreeBSD stable/15: `sys/kern/kern_thr.c`, `kern_resource.c`, `kern_priv.c`, `kern_jail.c`,
  `sched_ule.c`, `sys/sys/thr.h`, `rtprio.h`, `priority.h`, `jail.h`,
  `sys/security/mac_priority/mac_priority.c`.
- [ADR-010](../adr/ADR-010-minimum-moving-parts.md) (2026-10-21 amendment: privileges from the
  jail), [ADR-011](../adr/ADR-011-hooks-and-patches.md),
  [06 Processes, threads](../architecture/06-processes-threads.md).
