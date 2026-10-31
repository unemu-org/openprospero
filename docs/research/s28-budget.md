# S28: title staging and created budgets (op-hdt.15)

2026-10-31. **READ** means PS4 11.00 userspace control flow; **MEASURED** means
an existing experiment/run; **INFERENCE** means a conclusion from callers;
**ASSUMED** means local compatibility policy. Input: private
`wf-title2/research.json`, budget/spawn entries and two independent verifier
corrections. Later corrections take precedence. No Sony bytes or disassembly
are included here; no retail kernel was consulted.

## Title staging and baseline registration

ADR-015's correction supersedes `/user/app`. **READ:** ShellCore
`LncAppInfo::query` +0x2e10f0 tries `/system/vsh/app` and `/system_ex/app`
before app.db (+0x2e175b..+0x2e1961, table +0x139a070), without an NPXS prefix
restriction. The app.db branch rejects unsigned `_contents_location >= 2`
with 0x80940033 (+0x2e26ae..+0x2e26fc). Both directory-install roots promote
with location 2; system_ex works because query finds its eboot first.

Prison0 mounts UFS `da0x5.crypt` read-write only to copy the selected package
payload into `/app/<TITLE_ID>/`, rejects existing paths (including dangling
links), and unmounts before mini mounts it read-only as `/system_ex` through
`exfatfs`. Firmware apps cannot be overwritten. QEMU snapshots this provider
on every run. Saved baselines exclude it, and manifests/provider maps including
it are refused. Supply the title again on each resumed run. Defaults are
unchanged. Full `system-ex-app.txt` listings join the existing DB exports.

**Registration answer:** staging a new title on a post-setup baseline does not
itself register it. The sourced scan belongs to DbRecovery/AppDb update requests,
not an unconditional boot rescan. Seed its original registration before saving
the baseline, or run that original recovery/update flow. The harness neither
requests recovery nor fabricates app.db/appmeta. Valid metadata remains required;
new gd promotion and home-row visibility are not MEASURED here.

**READ:** `AppInstallAllTitle` +0xf7eb0..+0xf7f96 visits the install roots during
full recovery. The system_ex special branch +0xf8c59..+0xf8c93 calls +0xf6550,
not the generic lister. That routine enumerates `/system_ex/app`
(+0xf65e8..+0xf65f7), checks appmeta and APP_VER (+0xf670c..+0xf69aa), and
selects entries needing installation. AppDb event handler +0xe7c10 handles
estimate/update requests: event 20 reaches +0xf8f90 through +0xe7d51;
event 21, option type 2, flag 1 reaches `AppUpdateSystemApp2` at +0xe8115 ->
+0xf93f0. It calls the same lister (+0xf9442), excludes its supplied title list,
then calls `AppInstallTitleDirMain` (+0xf95c8). Registering that handler during
initialization (+0xe7be0..+0xe7c06) does not execute the scan.
`RecoveryAppDbEagerCheck` +0x92d120..+0x92d24a checks recovery status, not directory
contents. Thus a callable system-app update is not evidence of registration
on every ordinary boot. No baseline firmware boot was performed to claim more.

## READ caller contract and verifier corrections

| Caller, module + offset | Behavior |
| --- | --- |
| ShellCore +0x2e8490..+0x2e8b54; table +0xf01610 | gd selects type 0, queries 570(-2) nine times, selects kinds 1,2,3,4,10,5,6,11,7 and requests `{kind, attr 0, limit, 0}`. 568 has `granted == request`, count 9. Copyout must not exceed nine entries. |
| ShellCore +0x2fc6c9..+0x2fc6da | Create failure terminates launchApp. Its request is a subset of table -2, not all eleven entries. |
| ShellCore +0x2e83c0..+0x2e8448; +0x31acd2 | Destructor deletes only created budgets (nonempty resources). Success clears id/resources; failure leaves them set. Normal LNC deletion is ShellCore's, not SysCore's mdbg path. |
| libkernel_sys +0x364c0..+0x3657d | Raw 568 takes `(name, type, entries, count, granted)` and returns int32 id in rax. Wrapper sign-extends into int64 output. EPERM causes ten calls with 100 ms sleeps; other errors return directly as `0x80020000 | errno`. |
| mini-syscore +0x40183a..+0x4018a6 | GetResourceLimit(2) supplies create's count, eleven with our -4 table. Count is not hard-coded. Failed limit query skips create; failed create logs and continues. |
| mini-syscore +0x403f01, +0x404132, +0x405033; child +0x4069d6 | Three spawn sites pass the system budget, including the conditional orbis-itf image. Children join when id != -1 and exit on failure. Create/join must work together. |
| SysCore +0x925, +0x229a | Caches own id; daemon/Umd child joins it, including when it is created. |
| SysCore +0x16e5b..+0x16f2e, +0x17b8a..+0x17c9f | Copies appParam+8 to child parameter+0x38. rfork 0x1030 child joins or aborts. Before exec it checks 610(getpid), then (unless type 2) kind-4 570, cpuset and affinity. 570/cpuset failure skips silently; affinity failure logs. Only join is fatal. |
| SysCore +0x1f771, +0x1f9d0, +0x20a69 | 650 returns type in rax, including after the last process exits; objects must outlive their members until deletion. |
| SysCore +0x2e6ca..+0x2e837, +0x2ee90..+0x2ef5e | mdbg creates seven kinds 1,2,4,10,5,6,7. Teardown queries 650, notifies states for types 0/1, then deletes; some errors assert. |

**MEASURED:** `tests/experiments/t2_budget.expected` supplies all five tables,
every word, 570 truncation and -1 ESRCH. `runtime/policies/budgets.toml` and its
generated header are unchanged. No probe establishes created-object layout,
permissions, numbering, lifetime or error precedence.

## Implemented contract (ASSUMED unless identified above)

568 accepts type 0..3, count 1..11, unique kinds 1..11 and a NUL-terminated name
of at most 31 bytes. It stores requested kinds sorted by kind, flags from the
MEASURED type table, requested limits and used=0. Granted retains request order
and exact count; NULL omits that copy. Limits are reported without reservation,
clamping or enforcement. Missing kinds (8/9 in a gd budget) stay missing.
Duplicate names are allowed: names are diagnostic, not ownership keys.

The existing jail-tree domain retains four defaults, ids 0..3, and gains sixteen
created slots, ids 4..19, lowest free first. Deleted objects occupy their slot
until the final reference disappears, so existing members cannot alias a new
budget. Reuse after that is intentional; there is no generation-number ABI.
Other top-level jail trees cannot see the objects; descendant sandboxes share
the domain. Cross-tree membership migration stays EBUSY.

The table owns a created budget, not its creator. Creator exit leaves it LIVE,
even with no members, until 569 or jail teardown. A crashed launcher can consume
up to sixteen slots; per-creator cleanup is not established. Process exit drops
membership through the existing sce_proc release path. Temporary external
sce_proc holds may delay reclamation, but cannot restore deleted-id lookup.

569 immediately unlinks the id and succeeds with members still present. Their
609 identity and 610 type remain; 570/650/571/569 by the deleted id give ESRCH.
Final drop frees the object and slot. This supersedes the **unimplemented T2
plan** in `t2-budgets.md` section 5.2 proposing an error for deletion with members:
EBUSY could leave the launcher's budget state stuck. Defaults cannot be deleted.

Non-title type-2 callers may create/delete and join a LIVE created budget. Own
LIVE membership can always be made explicit. Other joins fail EPERM. Join
updates `sp->ptype` immediately under its sx. That 610 follows membership before
exec is **INFERENCE** from SysCore's affinity branch, not a READ observation of
retail kernel behavior. Explicit membership survives fork, shared-VM rfork and
exec through existing hold/drop hooks. Failed join changes no process state.

ptype also controls EVF creation, process control and dmem. Joining type 0 demotes
those policies before exec; no authinfo/native privilege is granted. Corrected
spawn analysis places only 610/570/cpuset/osem/exec on the remaining child path;
osem has no ptype check. Tests cover pre-exec type and title exec, including a
title joined to a type-2 budget retaining the title permission restriction.

Error policy: create permission EACCES (avoids libkernel's EPERM retries);
delete/foreign join/default deletion EPERM; validation EINVAL; user pointer
EFAULT; name length ENAMETOOLONG; capacity ENOMEM; missing/deleted ESRCH. Every
one of these choices is ASSUMED. Copyout faults publish nothing. Granted may
already have been written before a later capacity/closing-domain failure;
outputs on error are unspecified. No partial budget is leaked.

## Locking and lifetime

OSD owns a domain reference; default holds reference that domain. Each created
object owns one domain reference and has separate link/member/temporary refs.
Published entries, type, name, id and count are immutable. Domain mutex protects
slots, LIVE and closing state. Lock order is process sx then domain mutex,
never nested with prison mutex. Allocation, user copies, logs and final frees
occur outside the domain mutex. Queries hold the object over copyout.

Join rechecks LIVE under both locks: deletion between lookup and join returns
ESRCH. A join linearized before deletion may retain that identity like any old
member. Final drop clears the dead slot before freeing. OSD teardown marks the
domain closing, unlinks remaining live objects, drops links outside the mutex,
then releases its domain reference. Members/exec holds can outlive OSD teardown.

## Visible divergences and adjacent launch gaps

The 648/675 gaps below describe the budget-only change. The subsequent
[S28 launch note](s28-launch.md) supersedes their missing status with a
zero-only 675 contract and bounded 648 records, including sources, limits,
tests and the remaining call-order inventory.

Defaults keep their measured snapshot. However, mini-syscore's successful create
gets id 4: its descendants now report 609=4 and used=0, diverging from retail's
system-process 609=0 and nonzero used snapshot. A first gd budget on that boot
normally gets 5, while isolated fixtures get 4. Retail numbering from zero is
consistent with the evidence, not proven. Adopting id 0 would conflict with the
existing default snapshot. Created used=0, including the system tree, is ASSUMED;
there is no live accounting.

The later spawn verifier corrections identify separate gaps. These budgets alone
do not establish a gd launch:

- READ SysCore +0x1f5bb..+0x1f763: appType 0 calls missing 675 if amount==0 or
  mode>=2. Mode<=1 with nonzero amount fails without a syscall. Even zero reserve
  therefore needs 675, otherwise createApp returns 0x80aa0024. That gd becomes
  big-app type 0 is an inference supported by +0x2e67c0/table +0xeffeb0.
- 650 type 0 enables missing 648 notifications. State 1/2 results are ignored;
  state 7 can fail launch, and mdbg state 4/8/6 can assert. The last verifier
  establishes that state 7 and the AvSetting assert need Neo mode. MEASURED
  home2e m_currentMode=0, so those branches are deferred in that VM mode.
- MEASURED home2e had already narrowed the system cpuset to 0xc0 after ShellUI
  set CPUSET. The earlier claim that it still awaited game launch was refuted.
  The per-pid ExpandCpuSetMode sequence was not exercised by that run.
- Missing 652 and kill(2) can leave an old instance alive; relaunch can reach
  SysCore's already-existing-app assert. Full launch/teardown remains untested.

Beads tracking is unavailable: the shared Dolt DB is outside the writable sandbox
(`openat LOCK: operation not permitted`). op-hdt.15 is not closed. No S24, commit,
push, architecture edit or ADR edit was performed.

## Proposed supervisor amendment

ADR-013 / chapter 03: reporting budgets gain bounded jail-tree-owned created
objects. System callers create/delete/join; explicit membership survives
fork/exec and changes effective budget type at join. Delete immediately unlinks
and defers reclamation while held; creator exit does not delete. Unmeasured
numbering, permissions, visibility, errors and reporting remain ASSUMED. This
replaces the earlier proposed EBUSY deletion policy and adds no enforcement or
live usage accounting. This is amendment text for review, not an ADR edit.

## Validation

Complete production-code host tests run with module warnings and ASan/UBSan:
ShellCore/mini/mdbg shapes, alias bounds, validation faults, permissions,
capacity/reuse, creator exit, deleted members, jail isolation, exec/fork holds,
OSD teardown, pthread races, and deterministic deletion between lookup and join.
Primitive doubles assert no allocation/copy/log under locks. Real FreeBSD headers
compile with WITNESS/INVARIANTS. The module is built separately outside the repo.

The authored guest tests cover game/system RFCFDG RFMEM joins, pre-exec type and
kind-4 queries, title exec, post-exit 650, deletion, invalid arguments, capacity,
reuse, and native syscall isolation. Its required-check oracle rejects partial,
failed and timed-out runs. Storage tests execute the prison0 copy block with
simulated mounts and use qemu-img/qemu-io for immutable baseline lifecycle tests.
No Sony firmware is executed by these authored fixtures.

Recorded results: 50 syscore host tests (including 13 title/baseline tests),
five budget tests and 25 fork/authinfo regression tests passed. The authored
8-vCPU guest produced 37 `ok` lines; system, title, native-jail and native-host
statuses were all zero, and `budget_guest.ok` accepted the complete output.
`contracts.py check` passed (365 syscalls, 43 structs); shell syntax and
`git diff --check` passed. These are targeted checks, not a full merge gate.

All 66 module sources compiled and linked to
`/private/tmp/s28-budget-build/module/orbis.ko` (6,506,512 bytes), SHA-256
`75fe425c13521cd01770079969c8bffadedf11472b67bae74106057b86185b53`.
Build commands and logs are alongside it in `/private/tmp/s28-budget-build/`;
`guest-test.log` and `guest-results.log` record the accepted guest run.
