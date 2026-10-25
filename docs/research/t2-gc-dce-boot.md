# T2: GC, gbase and DCE boot devices (op-mol.68)

2026-10-25. TARGET implementation, no executor. Reference only:
[the S26 prototype and supervisor results](t2-compositor-gpu.md).
No spike merge or wholesale driver copy.

## Evidence and scope

**MEASURED (supervisor, original userspace):** S24 r71-s26 and r72-s26,
`obj/s24/runs/{r71-s26,r72-s26}/trace.txt`. GnmCompositor publishes `0x4`
before its first submit. With gbase memory-pstate replies, r72 SysCore lives
through the 300-second run and ShellUI completes PSM graphics initialization.
This task does not rerun or claim to reproduce those original-process results.

**READ:** 11.00 userspace caller layouts and offsets are recorded in the S26
note. No kernel image is used. An additional read-only inventory of the two
traces found the following requests from the four requested boot participants:

| Device | Admitted identity | Contract |
|---|---|---|
| gc | `c0088101` | Preserve 8-byte prepare input; no completion |
| gc | `c0108102` | 16-byte envelope, queue **3**, bounded outer IB validation/recording |
| gc | `c0048113` | Four-byte virtual client 1 |
| gc | `c0048118` | Preserve four-byte exception admission; no event producer |
| gbase | `c0304510` | 48 bytes, u32 +16 = 27,000,000, all other bytes zero |
| gbase | `40084516` | Exactly `{current_u32, reserved_zero_u32}`, including O_RDONLY fd 0 |
| gbase | `c0044511` | Preserve u32 input in 0..255; persist virtual state across closes |
| dce | `c0308203` | Port/label/configuration multiplexer below |
| dce | `c0308207` | Attribute-slot admission (byte +8, high bits are caller data) |
| dce | `c0308206` | One buffer per request; index +8, attribute +12, VA +16 |
| dce | `c0488204` | Ordinary flip becomes pending; nested `{0x58,0}`, no completion |

SysCore's GET was observed in r71; SET is required by its read wrapper/control
flow even though r72's unchanged initial zero avoids that IPC transition.
ShellUI makes no direct GPU ioctl in these trace inventories: its PSM progress
is downstream of the compositor's original CPU-owned boot flag.

**ASSUMED:** virtual client 1; initial module-lifetime pstate 0 and its reserved
zero word; 27 MHz clock scale and zero remaining words; per-file handles 1..4;
1080p geometry with refresh float 59.94 and no sink dimensions; virtual flip
rate/pipe/blank settings; pending flip response. Each is marked at its source.
None claims to reproduce GPU hardware, display presence, or real power control.

DCE op 0 writes a nested u64 handle only after validating the port. Op 9 writes
two nested u64 label offset/length outputs. Op 6 records rate -1..2. Op `1f`
admits only selectors 2 (blank-after-resume = 1), 9 (matching port, mode 1..3),
and 12 (12 aligned GPU-RW labels; the VA is never retained or written).
Op `c` writes exactly 64 zero bytes (no pending configuration). VideoOut's
44-byte resolution query (`13`) is shared with the existing SysAvControl boot
consumer. Close (`1`) clears an idle port; status (`a`) reports current buffer
-1, zero completions/timestamps and the real pending count. These lifecycle/
configuration queries make the inert state inspectable without an executor.

The explicitly requested doorbell/event mapping contract includes conditional
external-provider `c0588212`: op 0 allocates admission for port 1..3 and returns
its offset/16 KiB length, op 1 releases admission, other operations are ENOTTY.
**READ:** this conditional branch is in VideoOut; **MEASURED:** the built-in
provider used by r71/r72 skips it. No unconditional need for this page is claimed.

**MEASURED inventory, intentionally still refused:** GC `c0088111`; gbase
`c0044507..c004450e` and `c0044514` (clock controls); DCE recovery op `15` and
ShellCore global op `1e`. All return ENOTTY. Previously unsupported requests do
not acquire invented meanings. INFO16, SubmitDone/flush/status, clock-mode
`c0044512`, foreign-PID/compute submits, EOP tokens, optional DCE selector 13,
and every other full command/suboperation remain ENOTTY. Generic FreeBSD
file/devfs metadata and flag ioctls keep their native pre-dispatch behavior.

## Layout, ownership and validation

Chapter 09 locations are followed: `kernel/sys/compat/orbis/dev/gc/gc.c`, `gbase.c`, `graphics.c`,
`graphics.h` and `dev/dce/dce.c`. Gbase and
shared cdev plumbing live beside gc because they are one boot graphics module;
there is no generic Sony GPU executor in `sys/compat/sce`.

**572 is necessary, and belongs to memory.** VideoOut checks direct backing
before it issues buffer registration; r71/r72 have successful queries for the
same direct surfaces registered in attribute sets 0/1, indices 0/1 and 8/9.
`sys/compat/sce/sce_vm_query.{c,h}` implements only flags 0, exact size 72,
and a containing live direct-memory mapping. A separate memory translation
unit keeps this query independent of device state and test doubles for unrelated
VM adapters; this is the only refinement of chapter 05's `sce_vm.c` grouping.
The query intersects native VM and Sony metadata boundaries, matches an owned
dmem backing object, and returns actual object offset, CPU/GPU protections,
type, direct flag 2 and existing range name. Fields through +32 are READ;
trailing name/padding and unsupported-mode errors are ASSUMED. Holes/guards/
submaps/stale aliases fail; flexible/pool/image queries and next-range flags are
unsupported. There is no fabricated physical address. Generated syscall files
come from the contract and upstream generator. The contract checker and its
fixture now skip driver directories while scanning generated sysent files.

Every device open checks Sony sysvec. Every driver ioctl/mmap rechecks both
sysvec and held opening-aspace identity. cdevpriv keeps RAM, owner and module
text alive through the last inherited/duplicated descriptor close, including
native exec. Copying fork inherits files but cannot use the parent's identity;
RFMEM shares it until exec; both exec kinds invalidate inherited admission.
A held owner prevents identity-pointer reuse. Load failure unwinds all nodes;
open allocation/cdevpriv failure unwinds references. Node modes are 0600
root:wheel and ruleset 100 exposes exactly gc, gbase and dce.

**ASSUMED RAM layout:** shared OBJT_PHYS demand-zero storage, not MMIO, per
opening file. Exactly 16 KiB, SHARED, non-executable mappings through Sony 477.
GC doorbell/gbase: offset 0. DCE: eight page offsets, label pages 0..3 and
event pages `4 + port`; page 4 stays inert. Aliases share bytes; new opens have
separate objects. Mappings retain native VM references after last close, with
no module-owned pager callbacks. Offset arithmetic and mapping extents are
bounded. Native mappings/ioctls on inherited files fail EPERM.
Sony 477 supplies `PROT_MAX(READ | WRITE)` for graphics files, which devfs
intersects with descriptor/capability rights at insertion. This caps the VM
entry itself: Sony 74 cannot subsequently add execute. A held-file preflight
identifies graphics by cdevsw; kern_mmap's held-file check refuses a graphics
file with an executable ceiling if concurrent fd reuse changed that decision.
Other files retain their native maximum protections. No upstream devfs change
or post-insertion protection window is required.

Submit snapshots at most 256 descriptors once. Only exact `c0023f00`/
`c0023300` headers are admitted. Undefined high bits are masked (MEASURED S01);
the resulting 40-bit address must be four-byte aligned, the 20-bit word count
nonzero, and the whole byte extent must have GPU-read metadata and contiguous,
live, non-guard, non-submap VM coverage. Reservations and uncommitted pools fail.
CPU PROT_NONE with GPU-read remains valid. Full-width DCE registration VAs are
not truncated to the IB's 40-bit encoding. Validation is a snapshot, not page
pinning/export or future execution permission.

A successful submit replaces the file's **latest** sanitized descriptor snapshot
and increments saturating totals. SDT `sce:::gpu-op` records every accepted
submit and sanitized IB with the S26 submit/IB word layout. The latest snapshot
is deliberately bounded, not an archival record ring. Failed batches change
neither snapshot nor totals. The kernel never dereferences DCB/CCB content,
writes labels, posts completion events, executes PM4/shaders, or sets boot flags.
DCE accepts only ordinary pending flips; no token allocation/consumption exists.

Diagnostics remember at most 16 full unknown ioctl identities per node per
module load, with a saturating excess-call counter and one saturation message,
through the shared rate-limited logger. Unknown suboperations share their outer
identity's diagnostic; SDT still records each bounded 32-byte input summary.
Diagnostic saturation does not change ENOTTY or prevent known requests.
Graphics sx serializes device/platform state; both its acquisition and the
subsequent aspace acquisition/gate wait are interruptible, returning EINTR or
ERESTART unchanged. This lets fork1's SINGLE_BOUNDARY suspend a graphics-lock
waiter even when an RFMEM peer holds that lock waiting for fork_copies to clear.
Validation takes aspace sx then VM map. mmap reads immutable file members
under 477's aspace lock, avoiding reverse lock order. There is no delayed
user-pointer access.

## Differences from the prototype

The target is rewritten as separate GC, gbase, DCE and shared-lifetime units
at the planned graphics paths. VirtualQuery is a memory adapter, not a GPU
query handler. It accepts the observed queue 3 (the prototype accepted only
queue 0 and therefore refused the real compositor submit). This deliberately
changes post-publication behavior: envelopes can now be recorded; waiting for
execution still cannot complete. No original-compositor stream is claimed to
have been captured by this task.

Unobserved general GNM commands, EOP flip tokens and optional feature controls
are removed. Unknown full identities/suboperations return ENOTTY even with an
invalid handle, rather than being misclassified by preliminary handle checks.
Prototype file/call/submit/flip inventory budgets are removed: resource use is
bounded by descriptor/file state, latest snapshot and saturating counters;
ordinary repeated valid calls do not fail merely because a spike trace budget
was exhausted. Native fd/VM resource limits still apply. Pending count overflow
returns EAGAIN without changing state. Multi-output copy failure can leave an
earlier user output delivered, but no failed open/flip publishes virtual state.

## Validation

**MEASURED-HOST:** the full Orbis host suite passes **632 tests, 8 skips**;
contracts suite **117 tests** passes. Production graphics and direct-query
handlers run under ASan/UBSan with existing checked VM/dmem doubles. Coverage
includes load/open unwind, exact reply widths, persistent pstate bounds,
altered encodings, native/aspace isolation, object references after close,
whole-IB validation/masking, atomic failed batches, no spike call budget,
nested copyout rollback and unsupported request behavior. All **49** module
translation units compile/link with real FreeBSD kernel flags/headers in
`/private/tmp/op-gcboot/module`; no shared build tree is written.

The initial focused VM found a fixture error: its RFMEM child reused the clock
reply's denominator as the next DCE request's port. The fixture now initializes
an independent request for each node. This was not a driver admission failure.
**MEASURED-VM (final):** focused 8-CPU TCG run passes **11/11 runner checks**,
**122 graphics assertion lines**, plus the existing S03 event tests. Command:

```sh
IMAGE=/private/tmp/op-gcboot/openprospero.qcow2 \
QEMU=/private/tmp/op-gcboot/qemu-offline.py \
python3 tests/orbis/run.py --no-build --no-image --out /private/tmp/op-gcboot \
  --only gc_boot --only events
```

Exit 5 is the runner's successful partial-run status, not a full merge gate.
The own Sony/native fixtures check each supported command's altered size and
direction, bounded nested output extents/faults, fd-0 pstate/persistence/bounds,
zero RAM/aliases/isolation/last-close lifetime, copying-fork and RFMEM behavior,
Sony/native exec admission, live direct-query boundaries/protections/offsets,
DCE configuration/attribute/buffer admission and ordinary pending flips. Valid
DCB/CCB envelopes with garbage high bits are accepted without changing caller
input. Invalid descriptors, whole-range permission failures and CPU-PROT_NONE
GPU-readable submissions are checked. A WRITE_DATA fixture targets a label:
labels/event RAM remain zero and all four original graphics/display event
subscriptions stay empty after accepted submits/flips. Native opens fail EPERM
both outside and inside Sony. The VM powers down cleanly without panic.

Artifacts: `/private/tmp/op-gcboot/{vm-final.log,results.log,console.log}`,
`/private/tmp/gcboot-{all-host,host-final,contract-final,check-final,build-final}.log`.
Final contracts check and `git diff --check` pass. Only two scratch images
(payload UFS and qcow2 overlay) were created, reused for the correction, then
**deleted after shutdown**. The existing shared backing image stayed read-only;
the QEMU wrapper disables host networking. No firmware or binary is added to git.
No bd, commit, push, S24 run, pins/patches, FreeBSD-source, architecture or ADR
writes occurred.

### Review hardening — 2026-10-25

P1 replaces the global uninterruptible graphics acquisition with
`sx_xlock_sig`, preserving EINTR/ERESTART before dispatch. Deterministic host
lock doubles model a held graphics lock and inject both errors for every
node, checking no dispatch/tracing/diagnostics, unchanged input and no unlock
of the peer's lock. Both errors from subsequent submit aspace validation also
leave the snapshot unchanged and release graphics sx. The complete three-party
fork scheduling interleaving is not forced in the guest; this is the
deterministic interruptibility/cleanup regression test.

P2 adds the 477 protection ceiling and held-file check described above.
The host regression checks the ceiling, unchanged executable mappings for
ordinary files, reference release, and a preflight-to-kern_mmap fd substitution
rejected before replacing a FIXED mapping. **MEASURED-VM:** RX and RWX
`mprotect(74)` fail with EACCES for gc, gbase, DCE labels and the DCE event
page; R-to-RW transitions still succeed. Initial executable mappings remain
EINVAL. These assertions execute the real FreeBSD max-protection path.

**MEASURED-HOST:** full suite **632 tests, 8 skips**; contracts suite **117
tests**; contracts check; focused ASan/UBSan host regressions; all **49** real
kernel translation units compile/link. **MEASURED-VM:** the focused command
above passes **11/11 runner checks**, **134 `ok gc_boot` assertion lines** and
S03 events, exiting 5 for a successful partial run. Shutdown is clean, without
panic. `git diff --check` passes.

Review artifacts: `/private/tmp/gcboot-review-{all-host,focused-host,contract-host,contract-check,build,prepare,vm,results,console}.log`.
Only the two `/private/tmp/op-gcboot/{payload.ufs,openprospero.qcow2}` scratch
images were created, then deleted after shutdown; the shared backing image
remained read-only. Changes remain uncommitted. No bd, S24, protected-path
writes, commit, push or sync was performed.

## S24 re-run (r73, r74, 2026-10-25)

r73 (target drivers on main 630ebd5+) reproduces the spike's r72: GnmCompositor sets
SceBootStatusFlags 0x4, SysCore survives the 300 s run, ShellUI passes PSM initialisation.
r74 (after the lock and protection fixes, rebased on main with the COMPANION RegMgr keys): same
compositor and SysCore result; ShellUI passes `initializeSystem` and stops at
`initializeSystemAfterPsm: LX_ISOK2::0x80940004` (next task).
