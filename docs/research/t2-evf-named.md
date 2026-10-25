# T2 named event flags and `SceBootStatusFlags` (`op-gf6.30`)

Research note, 2026-10-22, branch `t2/evf-named`. No kernel code changed. It answers four
questions: which event flags SysCore and ShellCore open by name and who creates them on retail; what
attr `0x100` means; how named open fits our domain model; and which console experiment settles the
open points. Evidence labels: **MEASURED** (a run), **READ** (static reading of the PS4 11.00
modules in `obj/ps4fw-11.00/11.00`, read-only), **ASSUMED** (inference, to be measured).

## Summary

- Every `evf_open` (540) in the S24 VM runs asks for one name, **`SceBootStatusFlags`**.
  `SYS_DAEMONS`, `VSH_READY` and `CPUSET` are not flags. They are the bits `0x4000`, `0x80` and
  `0x80000` that SysCore waits for on that one flag, through a handle that stayed 0 after the open
  failed.
- **No module in the 11.00 set creates `SceBootStatusFlags`.** It is opened at 44 sites in 19
  modules and created at none. On retail, PID 1 is `mini-syscore.elf`, and `SceSysAvControl.elf`
  (PID 36) starts before SysCore (PID 38). Neither of them, nor the kernel, is in our module set.
  The flag therefore exists before SysCore and has to come from our kernel.
- READ evidence settles part of the handle model. Openers set bits and then close their handle,
  and the object survives (SysCore does this at four sites). One process holds several
  handles to the flag at the same time. Nobody deletes the flag. Names are published by
  open-or-create.
- Design: carry the handle model of `sce_sema.c` over to event flags. On top of that, a boot
  table in `sce_evf.c` creates a domain-owned `SceBootStatusFlags` (attr `0x120`, bits 0) when a
  jail-tree domain is created. No new process and no protocol.
- The console experiment is `tests/experiments/t2_evf_named.c`.

## 1. Names in our runs and their producers

**MEASURED, VM** (S24 r20, `$MAKEOBJDIRPREFIX/s24/runs/r20-metadbg`, `trace.txt`, `terminal.txt`):
all 36 `orbis_evf_open` calls across runs r1–r20 have the name `SceBootStatusFlags` and get ESRCH.
In r20 SysCore opens it three times: from SysCore+0x945, from SysCore+0x31e92 and from
libSceAvSetting+0x494 inside the SysCore process. After that, `evf_set(0, 0x2)` and
`evf_wait(0, 0x4000 | 0x80 | 0x80000, AND)` fail ESRCH on handle 0. The terminal lines
`Boot evf opening failed`, `sceKernelOpenEventFlag() failed`, `AvSetting prx:89/165`,
`WaitEventFlag(SYS_DAEMONS|VSH_READY|CPUSET)` all come from this one missing flag. The only
flags SysCore creates are `SysCoreAppmgrAllAppKillEvent` (0x10), `SysCoreRequestResultWait` (0x10)
and `SceMdbgVrTriggerDump` (0x121). NpManager creates `SceNpMgrIpcC<pid>` (0x121).

**READ, census.** For every `sceKernelCreateEventFlag`/`OpenEventFlag` call site in the 81 modules
that import them, the name comes from the `rsi` string and the attr from the constant in `edx`.
PLT stubs are resolved through the Sony dynamic table to NIDs `BpFoboUJoZU`/`1vDaenmJtyA`. The
results:

| Name | Opened by | Created by |
|---|---|---|
| `SceBootStatusFlags` | SceSysCore (+0x94c, +0x2921, +0x360b, +0x31ea4, +0x37eeb), SceShellCore (11 sites), GnmCompositor, orbis_audiod, orbis_setip, SceVdecProxy, SceVencProxy, libSceAvSetting, libSceComposite(Ext), libScePsm, libmdbg_syscore, NPXS20001/21000/21001/21002/21003/21005/21006 | **none** |
| `SceSysCoreReboot` | SysCore +0x31f56 (reboot path: open, cancel, close), ShellCore | none |
| `SceSysCoreSuspend` | SysCore +0x3351b (suspend path: wait mode `0x21`) | none |
| `SceDecidIpcUnmountEventFlg` | ShellCore | none (decid is not in the set) |
| `SceShellCoreUtilUIStatus`, `SceRtcUtilTzdataUpdateFlag`, `SceCRSOptimizationEvent` | ShellCore, libSceSystemService, … | ShellCore, `0x120` |
| `SceCompositorCrashEventFlags` | ShellCore | GnmCompositor, `0x122` |
| `SceLoginMgrEventFlag` | ShellCore | ShellUI (NPXS20001), `0x112` |

**MEASURED, console** (`tests/experiments/t2_syscore_threads.expected`, PS4 11.00): `proc 1
mini-syscore.elf`, `proc 36 SceSysAvControl.elf`, `proc 38 SceSysCore.elf`, `proc 41 SceShellCore`.
`SceBootStatusFlags` therefore exists before SysCore, and its creator is one of the kernel,
mini-syscore or SceSysAvControl (**ASSUMED**; none of them is in our set). The reboot and suspend
flags have the same origin, but they are not on the boot path.

### Bits of `SceBootStatusFlags` (READ)

The table pairs Set/Wait/Poll sites with the handle variable of a `SceBootStatusFlags` open in the
same module. The pairing was done by hand from a heuristic match.

| Bit | Set by | Waited on / polled by |
|---|---|---|
| `0x2` | SysCore +0xbca, +0x292f, +0x3619; orbis_setip | GnmCompositor (`0xa`, AND) |
| `0x4` | GnmCompositor +0x8021 | ShellCore (4 polls), libSceComposite(Ext) |
| `0x10` | orbis_audiod | NPXS21003 (`0x410`) |
| `0x40` | SysCore +0x31eca (after `sceMbusCoreInit`) | ShellCore +0x581a65, +0x582008 |
| `0x80` VSH_READY | ShellCore +0x6122e9 (after ShellUI launch), +0x30bc8c (reboot); SysCore +0xce9/+0xd1e (ShellCore did not start); ShellUI | SysCore +0xe74 (10 s timeout) |
| `0x100` | ShellUI +0x1a9fd6 | ShellCore +0x31d9b8 |
| `0x200` | SysCore +0x37ef9 | libmdbg_syscore |
| `0x800` GLS | NPXS21000 | ShellCore +0x612c3f (10 s), NPXS2100x polls |
| `0x1000`, `0x8000`, `0x10000`, `0x40000` | NPXS21003, SceVencProxy, SceVdecProxy, NPXS21006 | NPXS20001 (`0x1000`) |
| `0x4000` SYS_DAEMONS | ShellCore +0x612c10, +0x30bc74 | SysCore +0xe36 (40 s timeout) |
| `0x20000` | SysCore +0xd55, ShellUI | — |
| `0x80000` CPUSET | ShellCore +0x58b0ca, ShellUI | SysCore +0xeaa (**no timeout**) |
| `0x400` | **no setter in the set** | libSceAvSetting (10 × 1 s, then the `prx:165` error) |
| `0x8`, `0x2000` | **no setter in the set** | GnmCompositor (`0xa`), SysCore +0xd86 (1 s, only when ShellCore did not start) |

The bits SysCore waits for at boot (`0x4000`, `0x80`, `0x80000`) are set by ShellCore. Presetting
them would fake service readiness and contradict S23 §4 ("do not set the bit without the
service"). The bits `0x400`, `0x8` and `0x2000` have no producer in userspace. They come from
outside our set (**ASSUMED**: SceSysAvControl or the kernel). The console snapshot in part E shows
whether retail ever sets them.

Two consequences once the open succeeds:
- SysCore+0x31ea9 currently skips `sceMbusCoreInit` (+0x465d0) when the open fails. With the
  flag present, Mbus initialization runs, and new Mbus blockers are expected.
- SysCore's main thread waits for `CPUSET` without a timeout until ShellCore reaches +0x58b0ca. A
  stalled run then shows SysCore asleep on the `sceevf` wait channel instead of an ESRCH line.
  That wait is correct behaviour, not a regression.

## 2. Attr bits and handle semantics

**Wrappers (READ, libkernel 11.00).** Create (+0x231c0), open (+0x23370), close (+0x233b0) and
delete (+0x23210) are thin. Create rejects a non-NULL option pointer. Create and open store the
sign-extended raw result into an 8-byte handle. Errors are `0x80020000 | errno`. All the
semantics live in the kernel ([m3-evf.md](m3-evf.md), ABI table).

**Attr.** The census in [m3-evf.md](m3-evf.md#create-attributes-op-gf628) applies: bits ⊆ `0x133`.
`1`/`2` select the queue order, `0x10`/`0x20` single or multiple waiters, and `0x100` is set on
every flag that another module opens by name. This census adds:
- **READ:** ShellCore creates `SceAutoMounterHddEventFlag` with `0x21` and the
  `SceShellCoreUtil*` flags with `0x120`. Part E opens both kinds from a game process, which tests
  `0x100` as the publication bit against flags from the same creator.
- **READ:** `SceBootStatusFlags` needs multiple waiters. SysCore's main thread waits for
  `0x80000`, ShellCore waits for `0x100` and `0x800`, and libmdbg_syscore and libSceComposite
  wait at the same time. So its attr includes `0x20` and, being opened, `0x100`; `0x120` is the
  smallest consistent value. Its queue order is unknown (**ASSUMED** FIFO).

**Handle semantics (READ unless marked):**

| Question | Evidence | Rule for the design |
|---|---|---|
| ID returned by open | SysCore keeps the flag open in a global (+0x945 → `0xd8400`) and opens and closes local handles to the same flag (+0x2921/+0x2938, +0x360b/+0x3622, +0x31ea4/+0x31ed7, +0x37eeb/+0x37f02) while the global stays in use (+0xd41 … +0xeaa). | Every open returns a **new handle**. Closing one handle leaves the others valid. Numbering: **MEASURED** S22, the first EVF handle of the host process was `0x7d`, as was the first semaphore handle in its own run. A per-process kernel-object table is likely (**ASSUMED**). Software compares handles only with -1 (NPXS21000) or 0 (SysCore globals), so positive IDs from 1 are safe. |
| Close by an opener | Open, set, close at boot by SysCore, orbis_setip, GnmCompositor, the proxies and ShellCore, after which other processes still open the flag. | Close releases only that handle; the object survives. |
| Delete by an opener | Never seen on a shared name. | **ASSUMED** as for semaphores: delete through any handle ends the object. Part A measures it on our own flag. |
| Creator closes its own handle | Not seen. | **ASSUMED**: a handle like any other; the object lives while other handles exist. Part B measures it. |
| Duplicate shared names | NPXS21000 (+0x7d65 … +0x7f3e) uses open-or-create on five `SceGameLiveStreaming*` names that ShellCore also creates with `0x120`. Callers therefore avoid duplicates; the rule itself is not shown. | **ASSUMED** as for semaphores: allowed, and open finds the oldest live object. Part A measures it. |
| Creator exit | `SceBootStatusFlags`: the creator is PID 1 or the kernel and never exits. ShellCore's flags: ShellCore exiting means a system restart. | **ASSUMED** as for semaphores: exit releases the image's handles; the object lives while other handles exist. |
| Jail-tree scope | Game-side libraries (libSceAvSetting, libScePsm, libSceComposite, libSceSystemService) open system flags. | One namespace per jail tree (existing domain). Part E checks visibility from a game process. |
| authinfo | No check is visible in userspace. The wrappers pass only the name. | None implemented. If part E gets EPERM/EACCES for a system flag from a game process, that gives the evidence for a check. |

## 3. Design (target code for the implementation bead)

All inside `sce_evf.c`, following `sce_sema.c` ([t2-sema.md](t2-sema.md)), so both object kinds
share one model:

1. **Handles.** Split `evf_object` from a new `evf_handle {owner, object, id}`. Create publishes
   the object and returns its first handle. Open looks up a live object with `attr & 0x100` and
   that name in the caller's jail-tree domain and adds a new handle for the caller. Otherwise it
   returns ESRCH. This keeps the measured ESRCH for `0x21`. On duplicate names the oldest live
   object wins. All ID-based calls (539, 541–546) resolve through the caller's handles. Another
   image's handle is ESRCH.
2. **Close** releases the handle. The last handle of a non-system object ends it: unpublish, then
   wake waiters with EIDRM, which is still provisional (m3-evf.md). A private flag has one handle,
   so its close still equals delete, as today.
3. **Delete** through any handle ends a non-system object: the name is unpublished, waiters are
   woken, that handle is released, and other handles become stale (ESRCH; close releases them).
   This is the semaphore rule.
4. **Exit and exec** release every handle of the image, as close does, before the final
   `sce_proc` reference is dropped. Today all objects the image *owns* are removed. That changes:
   a shared object now survives its creator while other handles exist.
5. **Fork:** ADR-013 point 3 is unchanged; a child starts with an empty handle table.
6. **Boot objects.** `static const` table `{name, attr, bits}` with the single entry
   `{"SceBootStatusFlags", 0x120, 0}`. `evf_domain()` allocates the object together with a fresh
   domain, before taking `pr_mtx`, and publishes it with the domain. It is owned by the domain (no
   image owner), charged to the domain count, and freed by `evf_domain_drop`. Delete through a
   handle to it returns **EPERM** and leaves it alive (**ASSUMED**; nobody in the census deletes
   it, and the console experiment must not try). Close behaves normally. Its bits start at 0.
   No bit is preset (§1).
7. **Limits** as for semaphores: 1024 handles per image, and 8192 handles plus objects per domain,
   charged before `M_WAITOK`. Names stay 255 bytes plus NUL until part D measures the limit.

Who creates the flag. Rejected options:
- The supervisor cannot do it: it is a FreeBSD process, and 538 rejects a non-Orbis sysentvec.
- An Orbis helper process standing in for mini-syscore would be a new moving part that has to
  stay alive (ADR-010).
- Running the real mini-syscore needs a binary we do not have.
- A sysctl or jail parameter to declare boot objects would be a new protocol for a list of one
  name.

The boot table in the kernel recreates the contract where retail has it (PID 1 or the kernel,
before any process in the system). It is one data row. Extend it only with evidence: the reboot
and suspend flags join when those paths are worked on.

Tests that come with the implementation:
- **Host (`test_evf.py`):** open of a `0x100` name, creating a new handle; ESRCH for `0x21` and
  for a sibling jail tree; open, set, close keeping the object; delete through an opener; creator
  exit with a live opener; duplicate names; boot object present in a fresh domain, its delete
  EPERM, freed with the domain; per-image handle limits.
- **Guest group `evf`:** the two-process named-open regression changes from "expect ESRCH" to
  "open and set from the peer". Add SysCore's open, set, close pattern on `SceBootStatusFlags`.
- **Documentation:** chapter 08 (event flags paragraph), m3-evf.md (named-open limit, the
  provisional table), S24 blocker 4, and a risk-map row for the unknown producers of `0x400`,
  `0x8` and `0x2000`.

## 4. Console experiment `tests/experiments/t2_evf_named.c`

The experiment runs in the experiment host (TMPS10054, a game process) and uses raw syscalls 538–544.
Every raw result is recorded under the tag `evfn`. Parts A–D create flags whose names contain the
pid and delete them. Part E opens system flags read-only. For each flag it records the open, a
zero-mask poll, a snapshot poll (all bits, OR, no clear mode), and a second open. It closes both
handles. It never sets, clears, cancels, waits on or deletes a flag it did not create.

| Part | Steps | Question it settles |
|---|---|---|
| A | create `0x121` bits 5; open ×2; poll through the opener; set through an opener, then poll through the creator; wait (immediate, then a 1 ms timeout); duplicate create, open, poll; close opener 1 and use it again; delete through opener 2; delete the creator handle | Is `0x100` published within one process? Is each open a new ID, and how are IDs numbered? Is the state shared? Wait timeout and remaining-time write-back. Duplicate name: EEXIST, or which object open finds. Is a closed handle stale? Can an opener delete, and is the name gone afterwards? |
| B | create `0x121`; open; creator closes its handle; poll both; open again; cleanup | Does the creator's close end the object? |
| C | create with 0, 1, 2, 0x10, 0x20, 0x21, 0x100, 0x120, 0x121, 3, 0x30, 0x200, 0x400, 0x1000; open each | Which attrs are valid; publication only with `0x100`. |
| D | open `""` and NULL; create and open names of 31, 32, 33 and 64 bytes, also by a 31-byte prefix | Name length limit, and truncation versus rejection. |
| E | `SceBootStatusFlags`, `SceShellCoreUtilUIStatus`, `SceSystemStateMgrInfo`, `SceLncUtilSystemStatus`, `SceAutoMounterHddEventFlag` (`0x21`), `SceSysCoreReboot`, `SceSysCoreSuspend`, `SceShellCoreUtilRunLevel`, `SceDecidIpcUnmountEventFlg` | Cross-process visibility from a game process (jail and authinfo). `0x21` versus `0x120` from the same creator. Existence of the flags with no creator in the set. Bit snapshot of `SceBootStatusFlags`: are `0x400`, `0x8` and `0x2000` set on retail? Zero-mask poll errno. Do two opens give distinct IDs? |

Safety. Part E closes handles to system flags, which is what SysCore and the other daemons do at
every boot (§2). The snapshot poll uses OR without `0x10`/`0x20`, so it consumes nothing. The
budget marker caps the run at 20 s. The only blocking call is a 1 ms wait on our own flag.

Questions for the supervisor's console run (answers go to this note, then to m3-evf.md):
1. Do part A's opens succeed, and are the handles distinct and in which range? Does part C open
   only the `0x1xx` attrs?
2. The errno of an opener delete, a creator close, a stale handle and a duplicate create.
3. Is the name limit 31 or 32 bytes, and is a longer name rejected (which errno) or truncated?
4. Can the game process open `SceBootStatusFlags` and the ShellCore `0x120` flags? Is
   `SceAutoMounterHddEventFlag` ESRCH? Do the reboot and suspend flags exist?
5. The `SceBootStatusFlags` snapshot value, and whether `0x400`, `0x8` and `0x2000` appear in it.

Not covered here: creator exit across processes. The experiment host has no second Sony process.
The guest group and a later two-process host experiment cover it.

## Sources

- `$MAKEOBJDIRPREFIX/s24/runs/r20-metadbg/{trace,terminal}.txt`, all `s24/runs/*/trace.txt`.
- `tests/experiments/t2_syscore_threads.expected` (retail process list),
  `tests/experiments/s22_sync_all.app.expected` ([S22 console results §1](s22-console-results.md)).
- 11.00 modules in `obj/ps4fw-11.00/11.00`: SceSysCore.elf, SceShellCore.elf, libkernel.sprx,
  NPXS21000 eboot and the census set above (anchors are module offsets; no bytes copied).
- [m3-evf.md](m3-evf.md), [t2-sema.md](t2-sema.md), [s23-syscore-boot.md](s23-syscore-boot.md) §4,
  [s24-syscore-blockers.md](s24-syscore-blockers.md), ADR-010, ADR-013.

## Console measurement (supervisor, 2026-10-22)

The experiment is `tests/experiments/t2_evf_named.c` and its output is `t2_evf_named.expected` (150 lines). It ran on a PS4 11.00 retail console through `ps4-abi run`, in GoldHEN's host process. Parts A–D touched only the experiment's own flags and deleted them. Part E opened system flags read-only.

**Opening and handles**
- **MEASURED: attr 0x100 is what makes a flag openable by name.**
  - Flags created with 0x100, 0x120 or 0x121 open.
  - With 0x0, 0x1, 0x2, 0x10, 0x20 or 0x21, open returns ESRCH.
  - Attr 0x3, 0x30, 0x200, 0x400 and 0x1000 are rejected at create with EINVAL.
- **MEASURED: each open returns a new handle, distinct from the creator's.** Example: the creator holds 0xa03f, the opens return 0x40 and 0x41.
- **MEASURED: bits are shared.** A set through an opener handle is visible through the creator handle. A wait times out with ETIMEDOUT (60) and `left` 0.

**Lifetime**
- **MEASURED:**
  - Closing an opener's handle invalidates only that handle (ESRCH), and the object lives on.
  - Delete through an opener handle returns EPERM.
  - Close through the creator handle returns EPERM; the creator must delete.
  - After the creator deletes, open returns ESRCH.
- **MEASURED: a duplicate shared create of an existing shared name returns EPERM (1).**
  Private-name combinations are measured separately below.

**Validation**
- **MEASURED: names of up to 31 bytes are accepted; 32 or more give ENAMETOOLONG (63).** Open of an empty name gives ESRCH.
- **MEASURED: a poll with a zero mask gives EINVAL and leaves the result untouched.**
- **MEASURED: unsatisfied waits (ETIMEDOUT) and polls (EBUSY) write the current
  bits to the result pointer.** Part A's timeout returns `0x15` with `left` 0;
  part E's unsatisfied snapshot polls return result 0. These failures do not
  preserve the incoming result value.

**System flags on retail**
- **MEASURED:** they open from this process by name: `SceBootStatusFlags` (pattern 0x7fffde), `SceShellCoreUtilUIStatus` (0x20010), `SceShellCoreUtilRunLevel` (0x64), `SceSystemStateMgrInfo` and `SceSysCoreSuspend`.
- `SceDecidIpcUnmountEventFlg` returns ESRCH. It is absent on a retail console, which fits a devkit-only flag.

These settle the open, close and delete semantics this note marked ASSUMED. Still open: the creator's process exit with live openers, because one process cannot test it, and the creator of `SceBootStatusFlags` (the design creates it from the kernel boot table).

### Private-flag follow-up measurement (supervisor, 2026-10-22)

`tests/experiments/t2_evf_private.c` and `t2_evf_private.expected` record retail
11.00 results on flags created and deleted by the experiment itself:

- **MEASURED, P1:** two private flags (`0x21`) with the same name both create.
- **MEASURED, P2–P3:** private (`0x21`) and shared (`0x121`) flags with the same
  name both create, in either order. Only shared/shared names collide (EPERM,
  from the earlier named run). Private labels never reserve a published name.
- **MEASURED, P4:** closing a private flag through its creator handle returns
  EPERM; subsequent creator delete succeeds.
- **MEASURED, P5:** private create with an empty name succeeds and can be deleted.
  This is distinct from the earlier measured ESRCH on open of an empty name.

These results supersede the original implementation's private-name uniqueness
assumption and its empty-create rejection. Cross-process identity/jail policy
and creator exit remain unmeasured.

## Implementation (`op-gf6.30`, 2026-10-22)

This section supersedes the pre-measurement policies in §2–3 and the historical
named-open limit in [m3-evf.md](m3-evf.md). The console measurement above is the
oracle; the original research proposal is retained as history.

`sce_evf.c` now separates objects from per-image handles, following `sce_sema.c`.
Every create/open gets a fresh positive ID, never reused within the domain.
Handles belong to the calling image; guessing another image's ID returns ESRCH.
Objects and their bits are shared only within the existing jail-tree EVF domain:
children of a top-level jail share it, sibling trees and prison0 are isolated.
No authinfo exception is added. ADR-013 still gives a forked child empty tables.

**MEASURED rules implemented:** attr `0x100` publishes a name; without it open
returns ESRCH. Opens have distinct handles with shared bits. An opener can close
only its handle and cannot delete (EPERM); the creator cannot close (EPERM) and
must delete, including for private flags. Only shared/shared names collide
(EPERM); private labels may repeat or match a shared name in either creation
order. Names hold at most 31 bytes plus NUL, with ENAMETOOLONG on longer input.
Private empty-name create succeeds; empty-name open returns ESRCH. Polling zero
bits returns EINVAL without writing the result. Failed polls (EBUSY) and waits
(ETIMEDOUT) write the current bits captured under the domain mutex, without
consuming bits. Create rejects `3`, `0x30`, `0x200`, `0x400`, `0x1000`, all other
unknown bits and conflicting selectors. Duplication is checked under the domain
mutex after allocation, so concurrent shared creates have one winner. Name
lookup searches only shared objects, allowing private and shared labels to coexist.
Shared empty-name create remains unmeasured; this implementation accepts it too.

**ASSUMED lifetime choices:** exit or successful exec drops every handle. Creator
exit unpublishes the object, invalidates surviving openers' operations (ESRCH),
and aborts pending waits (EIDRM). This conservatively avoids leaving an orphaned
name with no creator authorized to delete it. Openers may close their stale
handles; the object is reclaimed after those references and sleepers drain.
Opener exit leaves the creator and other openers intact. Closing an opener with
an active wait aborts only that handle's uncommitted waits (EIDRM). Completed
results remain committed. Creator delete invalidates existing openers the same
way. A stale opener's delete returns ESRCH before checking opener permission;
that error precedence is unmeasured. These are explicit implementation choices,
not retail measurements.

The `static const` boot table has one row:
`{"SceBootStatusFlags", 0x120, 0}`. A fresh domain allocates its boot object before
acquiring `pr_mtx`, and publishes it together with the domain. It has no process
creator, cannot be deleted through any process handle (**ASSUMED**, EPERM), and
survives all process exits until domain destruction. Its bits start at **zero**.
No readiness bit is supplied by the kernel. The retail snapshot is not an initial
value: ShellCore and the other services must set their own readiness bits.

One domain mutex protects handles, objects, quotas and waiter transitions. It is
never nested with `sp->lock`, `pr_mtx` or a thread spin lock. `M_WAITOK`, user
copies, final frees and owner/domain destruction occur outside it. Handles and
sleepers pin objects; each handle and active syscall pins its owner/domain.
Boot registry references borrow the domain lifetime rather than forming a
reference cycle. The domain destructor frees boot objects after all owner and
syscall references disappear. Losing domain-allocation races also free their
unpublished boot objects. Limits are 1024 handles/image, 8192 handles plus
objects/domain (including the boot object), and 1024 waits/object. Reservations
and garbage remain charged until reclamation. Resource-limit errno and the
jail/authinfo scope still need retail confirmation.

All nine contracts (538–546) remain `partial`, which is a live table entry: named
rules are measured, but queue policy, wake errors, copy-fault behavior, resource
limits and identity boundaries are not fully measured. Their test anchors and
per-record evidence notes now identify the implemented behavior. No raw ABI or
native FreeBSD table entry changes.

Tests in `tests/orbis`:

- Production-code host tests cover measured attributes and names, distinct
  handles and shared bits, creator/opener permissions, stale handles, concurrent
  duplicate shared creation, private/private and private/shared coexistence in
  both orders, empty private create, handle quota/ID exhaustion, child/sibling
  jail isolation, native rejection, boot zero bits/protection/persistence, and
  exit with live openers. Timeout/poll regressions assert current-bit snapshots
  (including changes after enqueue), no consumption on failure, untouched EINVAL,
  copy faults and deletion racing copyout. Existing cancel/race tests remain.
- The guest `owner` and `peer` are two independent Orbis processes launched by
  a native shell in the jail. The peer opens twice, reads the creator's bits,
  sets shared bits, checks delete EPERM and closes independently. It leaves an
  additional opener for process-exit cleanup. The creator
  observes the peer's bits after peer exit, checks close EPERM, and deletes.
  Scalar guest cases cover all measured validation rules and the boot object's
  zero bits and open/set/clear/close sequence. Waiter scenarios keep kernel-wchan
  synchronization; the close case now closes an opener handle.
- `evf_native` checks native chflagsat (540), accept4 (541), and pipe2 (542),
  both in prison0 and inside the jail. The host production-code harness rejects
  every EVF entry point for a native sysvec.
- Guest malloc accounting requires exactly two persistent allocations after
  cleanup: the jail domain and its boot object. Host teardown requires zero.

Validation: the complete Orbis module was cross-compiled and linked against the
existing stable/15 kernel headers using recorded buildkernel compile commands,
including `-Werror` and `-Wcast-qual`. Build outputs are confined to
`/tmp/op-evf-named-build/`; generated kernel configuration and module headers
were borrowed read-only from the existing object tree. Both guest binaries were
cross-compiled and linked. All 28 module translation units passed the real warning
flags. Review-follow-up validation: contracts `gen` and `check` passed. Host
suite: **412 tests, 4 skipped, no failures** (including 30 production EVF tests).
Contract unit suite: **98 tests, no failures**. `git diff --check` passed. Logs are
`/tmp/op-evf-review-{all-host,contract-tests,contracts-gen,contracts-check,build}.log`;
the exact module compile/link commands are in
`/tmp/op-evf-named-build/commands.json`. The supervisor reports the preceding
implementation passed the VM gate **230/230** after rebase onto main `7909df7`.
The review corrections and updated guest binaries require a new supervisor VM
run; compilation is not a WITNESS runtime check.

### Remaining console questions

1. When a creator exits or execs with live openers, does the name disappear, do
   their handles remain usable, and who can ultimately delete the object?
2. After creator delete, what do existing opener operations and close return?
   What errno wakes queued waits on creator delete/exit or opener close?
3. Do jail/authinfo equivalents restrict named visibility or change the measured
   private-name coexistence rules across processes?
4. Does a spawned child start with an empty handle table, as ADR-013 assumes?
5. Confirm boot-object ownership/deletion policy when a safe method exists.
   Do not delete retail system flags merely to settle this assumption.
6. The earlier wait/queue/priority/cancel/copy-fault/limit questions in m3-evf.md
   remain open, except the measured zero-mask poll and finite timeout results.

### EVF state tracing

`sce:::evf-state` supplies kernel snapshots to S24's existing DTrace stream.
`evf change 544/545` records the caller's set/KEEP mask and the bits immediately
before/after that operation under the domain mutex. A set is recorded before
queued waiters consume its bits. `evf enter 542/543` records the requested
pattern, mode, timeout-pointer presence and initial bits. `evf return` includes
the final errno (including copyout faults), result snapshot and bit transition.
For a satisfied wait that transition is captured at satisfaction, possibly in
the setter, rather than when the waiter next runs. Other terminal outcomes
capture current bits at dequeue. `state_valid=0` means no object snapshot was
available; `result_valid=1` means the result was copied successfully. A null
result pointer or an error can leave this zero despite a computed snapshot.
Names are copied before releasing the mutex, so deletion during copyout is safe.
PID, TID and handle distinguish callers; handles are scoped to the jail domain.

The explorer defaults to exact names `SceBootStatusFlags` and `SceAvSettingEvf`,
and omits unchanged sets/clears. This preserves boot transitions without the
thousands of repeated ShellCore no-ops; all selected wait entries/completions
remain visible. Existing syscall count aggregates still include every call.
Use repeatable `--evf-name NAME` to replace the allowlist, `--evf-name '*'` for
all names, and `--evf-all-ops` to include unchanged sets/clears. These are observer
filters, recorded in setup.txt; there is no kernel policy or readiness change,
and no rate cap silently dropping transitions. Example:

```sh
tests/orbis/syscore_explore.py run --label evf --evf-name SceBootStatusFlags --evf-name SceAvSettingEvf
```

The `evf` guest group checks these same formatted lines for 64-bit set, KEEP
clear, consuming waits, failed poll, timeout and a genuinely blocked wait.

### S24 re-run — supervisor to fill

Pending. Record VM build, run directory, trace and terminal evidence here.
Expected next behavior: `SceBootStatusFlags` opens succeed; SysCore's path then
enters `sceMbusCoreInit`. With the other service blockers resolved, SysCore waits
on `CPUSET` (`0x80000`, wait channel `sceevf`) until ShellCore sets it. Report new
Mbus or ShellCore blockers from the trace; do not preset readiness bits.

### Proposed chapter 03 or 06 amendment text (supervisor applies)

> Event flags use per-image handles to objects scoped to a jail-tree domain.
> Attr `0x100` publishes a name. Each open returns a distinct handle sharing the
> object's bits; opener close releases that handle, opener delete returns EPERM,
> and creator close returns EPERM, including for private flags (the creator must
> delete). Only shared/shared names collide (EPERM); private labels can repeat or
> coexist with shared names. Private empty-name create succeeds; empty-name open
> returns ESRCH. The measured name limit is 31 bytes. EBUSY polls and ETIMEDOUT
> waits write the current bits; zero-mask EINVAL leaves the result untouched.
> A forked child starts with
> empty tables (ADR-013). Exit/exec releases all image handles; invalidation of
> surviving openers when their creator exits remains ASSUMED pending a console
> measurement. A kernel boot table creates the domain-owned `SceBootStatusFlags`
> with attr `0x120` and bits **0** before its first userspace open. It survives
> process exit, and process delete returns EPERM (ASSUMED). ShellCore supplies
> readiness bits, including `CPUSET`; the kernel never invents service readiness.
> Contracts 538–546 are live but partial. See t2-evf-named.md for measured rules,
> lifetime assumptions and validation.
