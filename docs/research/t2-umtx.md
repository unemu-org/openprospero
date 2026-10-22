# T2 — umtx census and SysCore's SIGILL (op-mol.15, step 1)

2026-10-22, **Step 1 historical baseline** (superseded by Step 2 below).
Findings and measurement preparation only. **454 remains UNIMPL**;
no contract, generated syscall table, architecture chapter or ADR is changed.
The earlier operation-at-a-time proposal in [M3](m3-start-syscalls.md#undecided-calls-and-the-smallest-supervisor-decision-for-454)
is not the design proposed here. The owner requests the whole library operation ABI.
No console contact, Beads operation, commit or push was performed.

## Evidence labels and reproducible references

**READ** means static source/data/image inspection, not Sony kernel behaviour.
**ASSUMED** identifies an interpretation, proposed implementation or unverified
compatibility. **MEASURED** below refers only to existing OpenProspero run r18
or explicitly named local checks. No new PS4 result is claimed.

**READ — orbdata**, read with `git show` at the lock in
[contracts/orbdata.lock](../../contracts/orbdata.lock),
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f` (abbreviated `O` below):

| Reference under `O:` | Evidence supplied; limits |
|---|---|
| `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1690]` and `[address=0x2ba0]` | Public and internal 454 stubs. |
| `measured/ps4/libkernel/core.json#functions.04AjkP0jO9U` | Public export, forwarding and 454 reachability. Its five-argument kernel arity comes from the FreeBSD table; it does not establish Sony's use of r9. |
| `measured/ps4/libkernel/core.json#image` and `#other_images.libkernel_sys.sprx` | Identity of the ordinary and system images. The system variant shares the library dataset; there is no separate `measured/ps4/libkernel_sys/` at this lock. |
| `measured/ps4/libkernel_devtoollog/kernel.json#kernel.stubs.found` and its `core.json#other_images` | Another dataset of the system variant, not a fourth local library. 454 stubs are at +0x1d00/+0x3710. |
| `measured/ps4/images/libkernel_web.sprx/kernel.json#kernel.stubs.found` | Web variant's internal/public stubs +0x2b460/+0x2cbe0. |
| `measured/ps4/libkernel/kernel.json#kernel.stub_calls.functions[function=0x32e0]` | A recorded internal call to 454; no operation constant or object contract is recorded. |
| `measured/ps4/libkernel/core.json#functions.OX9wtyjVAJY` | System-only GetBudget wrapper, internal +0x2940 stub, 609 at +0x294a, output forwarding and errno conversion. |
| `external/ps4libdoc/known-names.json#names` and `external/ps4libdoc/system/sys/SceSysCore.elf.json` | Import/export identities, including GetBudget, open, read and puts. Not SysCore control flow. |

**READ — coverage limit:** inspecting every pinned PS4 `kernel.json` found
fixed 454 stubs only in those three library datasets. `core`, `values`,
`structures` and `kernel` do **not** contain a complete operation/flag/timeout
census or SysCore's trap control flow. Those facts cannot honestly be claimed
as established by orbdata alone. The supplemental image reads below use
chapter 11's `read:<image>@11.00#<VA>` convention; they require console
confirmation and, before implementation, durable OrbAtlas evidence. No
orbdata records, Sony bytes, disassembly or decompiled code are copied here.

**READ — supplemental local images:** the external dump and identities from
[S23 section 1](s23-syscore-boot.md#1-evidence-and-limits-of-the-result).
All offsets here are module-relative VAs. ELF load/dynamic/symbol/relocation
inspection and Capstone 5.0.7 were used outside the repository. A bounded
fixed-number syscall-stub scan covered 541 local ELFs in `system` and
`system_ex`; only ordinary/system/web libkernel contained fixed 454 stubs.
Following their direct call/tail-call sites found 33 sites per image. The
operation set below includes conditional selections and the nonlocal branch
selecting 18. This is a census of the libraries' statically assigned selectors,
not proof about arbitrary values supplied to their public `_umtx_op` export,
indirect syscall dispatch, dynamically generated code or an unseen firmware.

**READ — native comparison:** `tools/pins` FreeBSD
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`,
`sys/sys/{umtx.h,_umtx.h}`, `sys/kern/kern_umtx.c`, particularly
`op_table`, `umtx_copyin_umtx_time`, `__umtx_op_cv_wait`,
`do_wake2_umutex`, `do_lock_pp` and `do_set_ceiling`.

## Complete internal selector census and native comparison

**READ:** all three library variants internally issue exactly
**2–23 inclusive**. No internal use of 0, 1, 24–28, 40 or 100 was found.
The operation names below are our descriptions of caller behaviour, not a
new machine-readable Sony ABI schema. Native names come from the pinned header.
For ordinary libkernel the internal helper block is +0x2d00–+0x3620;
for system libkernel it is +0x3870–+0x4190. Web's corresponding helpers are
reordered. Its extra numbered sites are included in the same set.

`T` below means **READ**: NULL for indefinite wait, otherwise a two-long
`timespec` in uaddr2 and **uaddr1=0**, not a size-tagged `_umtx_time`.
Native interprets this as its legacy timespec form, with relative realtime
semantics. Same representation does not prove identical interruption,
restart, timeout rounding or priority behaviour (**ASSUMED** until measured).

| Sony selector(s) | Object / arguments, READ source in ordinary libkernel | stable/15 comparison; evidence label |
|---|---|---|
| 2 | Plain 64-bit word, expected value in val, T; +0x3230/+0x3270 | WAIT: same number and word width, legacy timeout form accepted (**READ**); behavioural parity **ASSUMED**. |
| 3, 16 | Plain word address, wake count val, no timeout; +0x33b0 chooses shared/private | WAKE / WAKE_PRIVATE: same numbers (**READ**); queue/error parity **ASSUMED**. |
| 4, 5, 6 | umutex prefix, trylock/lock/unlock; +0x31f0, +0x2d00/+0x2e60, +0x3160; lock uses T | Same numbers and accessed owner/flags/ceiling prefix (**READ**), but Sony flag extensions and priority scale differ; full native semantics **not established**. |
| 7 | umutex, ceiling in val, old-ceiling pointer uaddr1; +0x3210 | SET_CEILING number same (**READ**); priority domain differs, requires translation rather than direct delegation. |
| 8 | ucond, associated umutex in uaddr1, timespec uaddr2; +0x33f0 and +0x514b–+0x518a | CV_WAIT number same (**READ**); uaddr1 is a mutex, never a timeout size. val 0 or 6: relative, or absolute plus c_clockid. Sony does not set native CVWAIT_UMTX_TIME. Kernel-field semantics **ASSUMED**. |
| 9, 10 | ucond signal/broadcast, no timeout; +0x3410/+0x3450 | CV_SIGNAL / CV_BROADCAST same numbers and accessed prefix (**READ**); wake/error parity **ASSUMED**. |
| 11, 15 | Plain uint32 word, val expected, T; +0x32a0/+0x32e0 chooses shared/private | WAIT_UINT / WAIT_UINT_PRIVATE same numbers/widths and legacy timeout input (**READ**); behavioural parity **ASSUMED**. |
| 12, 13, 14 | urwlock prefix, read flags in val, T for lock; +0x3470/+0x3490/+0x34b0 and internal locks +0x34d0–+0x3620 | RW_RDLOCK / RW_WRLOCK / RW_UNLOCK same numbers/accessed fields (**READ**); full lock/priority behaviour **ASSUMED**. |
| 17, 18 | umutex wait / legacy wake; +0x2d43 and +0x31c9–+0x31df; wait uses T | MUTEX_WAIT / MUTEX_WAKE same numbers (**READ**). 18 is deprecated but present, not a COMPAT10-only semaphore slot. Sony extension bits still need treatment. |
| 19, 20 | Old _usem, not _usem2; wait T; +0x105b8/+0x1071e/+0x108e9 and +0x10a38 | SEM_WAIT / SEM_WAKE same numbers and accessed three-word prefix (**READ**). Native bodies require COMPAT_FREEBSD9 **or** COMPAT_FREEBSD10; both are in effective OPENPROSPERO. Do not remap these to SEM2. |
| 21 | Stack/TCB array of word addresses, val is its length; +0x91dc/+0x9255 | NWAKE_PRIVATE same number and pointer width (**READ**); all entries refer to words, not mutex structures. Wake semantics **ASSUMED**. |
| 22 | ucond signal helper taking a count in val; +0x3430, callers +0x6609/+0x69a5 | **Different object:** native 22 is MUTEX_WAKE2. Counted-CV wake semantics are **ASSUMED** from caller use; require console contention test, not a blind number remap. |
| 23 | umutex post-release wake helper; val retains mutex flags; +0x31af–+0x31bb | **Different object:** native 23 is SEM2_WAIT. Candidate translation to native 22 / `do_wake2_umutex` (**ASSUMED**, supported by caller's release-and-wake sequence). Never delegate native 23. |

**READ — not used internally:** 0/1 are old umtx lock/unlock (native COMPAT10);
24 is native SEM2_WAKE, 25 SHM, 26 robust lists, 27 GET_MIN_TIMEOUT,
28 SET_MIN_TIMEOUT. Native 40 and 100 are absent. Sony's answers for 27/40/100
remain unknown: S06's E2 produced no result, not an EINVAL measurement.

## Objects, flags and timeout obligations

**READ, matching accessed prefixes, not proof of complete Sony structure sizes:**

- Mutex constructor: `read:libkernel.sprx@11.00#0x30770` (public init +0x2fdf0),
  system public init +0x30960. The kernel-facing prefix has 32-bit owner at +0,
  flags at +4, ceiling at +8. Native's robust linkage reuses later space;
  equal 32-byte prefix storage alone does not authorize native robust handling.
  Normal/PI/PP flags originate as 0/4/8. The constructor additionally sets
  **0x80, 0x100, 0x200, 0x400** under SDK/runtime conditions
  (+0x30903–+0x3095d). These are Sony extensions, not native ROBUST=0x10
  or NONCONSISTENT=0x20. Their complete kernel meanings are **ASSUMED/unknown**;
  silently stripping them is not established correct behaviour.
- Cond init +0x4ca0 (system +0x5810), signal +0x58fc and wait +0x514b:
  syscall obj is the pthread cond allocation **plus 4**, pointing at its
  ucond prefix. Relative to obj, waiter indicator/flags/clockid are +0/+4/+8,
  matching native accesses. The trailing word is library metadata; it must
  not be overwritten just because the native structure calls it spare.
- Rwlock init +0xa320 (system +0xae90): 32-bit state/flags and blocked-reader/
  writer prefix correspond to native urwlock. PREFER_READER=2 is constructed;
  read-lock val can also select reader preference. The full pthread allocation
  includes metadata outside the kernel prefix and is not native `sizeof` proof.
- Sem init +0xfc70 (system +0x107e0), wait +0x105a9 and post +0x10a20:
  obj is `sem_t + 4`; waiter/count/flags are three successive 32-bit words.
  `sem_init(pshared != 0)` sets USYNC_PROCESS_SHARED=1 at prefix +8.
  No _usem2 producer or 23/24 semaphore pair was found.
- Public mutex/cond pshared setters +0x94e0/+0x6d70 reject nonzero;
  rwlock setter +0xb4d0 likewise. Thus public pthread constructors do not
  establish support for process-shared mutex/cond/rwlock operation. Cond init
  nevertheless has a branch constructing shared flag 1 from an attribute;
  forged/internal attributes cannot be silently conflated with the public setter.
  Word WAIT/WAKE vs PRIVATE and the semaphore path exercise sharing separately.
- No internal robust-list op 26 or robust flag producer was found. This does
  **not** prove raw Sony robust support is absent. Reject native robust modes
  until their Sony meaning is established; do not reinterpret metadata as lists.
- Ceiling setter +0x9570 accepts the domain selected by +0x58280;
  **READ** its bounds are 256–767, forwarded unchanged to mutex storage/op 7.
  Native validates 0–RTP_PRIO_MAX (31) and uses an inverted realtime scale.
  A matching flag bit or field width does not resolve that mismatch. Mapping
  PI/PP priorities, scheduling classes and old-ceiling copyout is **ASSUMED**
  until measurement; clamping to 31 is not a faithful implementation.
- Condattr clock setter +0x6d20 accepts IDs 0, 1, 2, 4. CV wait val 6 uses
  the object's clock ID. Other timed helpers may compute a relative timespec
  in userspace, including using Sony clock 15. Their outgoing syscall input
  still has T, not a clock-15 `_umtx_time`.

**READ — r9 is not random:** internal helper calls deliberately put -1 or
object-associated metadata in r9 (e.g. +0x2d25, +0x33f3, +0x105a4).
The internal stub returns raw syscall errno rather than the public stub's
-1/`__error` convention. **ASSUMED:** r9 participates in Sony named-object
bookkeeping; the exact kernel use and its necessity are unestablished.
The adapter prototype must not lose this register until that is resolved.
The new trace records it, and E2 supplies a deliberate -1 sentinel.

**READ — timeout comparison:** native `umtx_copyin_umtx_time` accepts size
0 or 16 as a timespec, and size >16 as its 24-byte `_umtx_time`.
No internal producer of that extended form was found in these Sony images.
That is not evidence that Sony's raw 454 accepts it. The E2 size-0/16/24
probes distinguish this, while the adapter should accept only established
Sony forms. In CV_WAIT, uaddr1 retains its mutex meaning regardless of timeout.

## 609 and the actual fatal condition

**READ:** 609 is the Sony budget lookup, contract name `budget_getid`,
wrapped by `sceKernelGetBudget` (NID `OX9wtyjVAJY`). See the pinned core
record above and [the missing contract](../../contracts/orbis/syscalls.toml).
At `read:libkernel_sys.sprx@11.00#0x36720`, success sign-extends the returned
32-bit budget ID into the caller's 64-bit output slot and returns 0; failure
returns the converted Sony errno. This is not evidence that the kernel takes
that output pointer as an argument. The new trace prints six raw registers
without claiming all are kernel parameters.

**MEASURED — r18 correction:** in `r18-console-pairs/trace.txt`, pid 1336
has 18 `nosys 454` calls in total and **five**, not one, `nosys 609` calls
(lines 437, 693, 695, 777, 801). The narrower 700–811 slice has two 609s.
No operation/argument values can be recovered from its zero argN values:
these UNIMPL slots lack decoders. Several budget failures log failed service
launches; repairing 454 cannot make those launches succeed.

**MEASURED — decisive evidence:** r18 `cores.txt` identifies the faulting
thread as `SceMdbg:Event`, tid 100175, PC `0x438be8`, with SysCore mapped at
`0x400000`. It is **SysCore+0x38be8**, not a libkernel synchronization trap.

**READ — exact predicate:**
`read:SceSysCore.elf@11.00#0x38bc0` tests the metadbg descriptor global at
+0xd81d0. When it is -1, +0x38be3 calls the imported **puts** at +0x906d0,
then +0x38be8 deliberately traps. This is not a call to libc abort, nor a
branch testing 454 or 609's return. The initializer +0x38ce0 attempts
`open("/dev/metadbg", 0x100002)` at +0x38d12 and stores its result at
+0x38d1a, but still proceeds to thread creation on failure.

**MEASURED + READ inference:** r18 trace shows that open failing ENOENT;
terminal output reports metaDebugger initialization failure followed by the
pre-init message. These and the precise core PC identify the missing
metadbg descriptor as the r18 fatal condition. `proc:::signal-send` observing
4 is not evidence that userspace explicitly called kill/raise: the deliberate
illegal instruction explains SIGILL. Missing 454/609 remain real independent
gaps; neither error controls this particular trap. A new run must confirm
which synchronization operations execute, not infer causation from adjacency.

## Measurement changes and supervisor handoff

[syscore_guest.sh](../../tests/orbis/syscore_guest.sh) now traces 454 from
RDI/RSI/RDX/R10/R8 (obj/op/val/uaddr1/uaddr2), plus r9, RIP and TID. It
handles the current `#454` and future native/adapter names, and prints a
paired result/errno with the same TID and selector. 609 receives all six
registers, RIP/TID and a paired result. These probes do not dereference the
untrusted pointers. The ordinary argN failure line remains separate.
**ASSUMED:** the proposed adapter name will be `orbis_umtx_op`.
A FreeBSD DTrace compile and next S24 run are still required; this Mac cannot
validate probe availability or replace a guest measurement.

[s06_umtx_ctx.c](../../tests/experiments/s06_umtx_ctx.c) repairs E2:

- The previous first operation was LOCK(0) on owner=1 with no deadline.
  **READ:** the native lineage can block there. **ASSUMED:** that explains
  the 2026-10-19 silence; no console backtrace proves it. The former missing
  BEFORE record also made a crash, errno-resolution failure and wait ambiguous.
- Probes use per-call BEFORE/AFTER records (also around `__error`), a checked errno pointer, an
  explicitly initialized r9 sentinel and correct declaration tags. Word
  waits use unequal values, or a zero expiry with size 0/16/24. Wake operations
  have no waiters. Mutex TRYLOCK uses fresh zeroed stack storage and unlocks
  only after success. Old 0/1, Sony 22/23 and unknown 27/40/100 use NULL plus
  an invalid timespec, rather than possibly locking a live object.
- **Expected safe behaviour (ASSUMED):** known operations return immediately;
  NULL/invalid input is rejected before any queue wait. An unknown selector's
  safety cannot be inferred from its number. The declared five-second exp-host
  process enforcer bounds an unexpected hang and suppresses `run.end` if it
  kills the process. The supervisor must run the bounded **exp-host title**,
  through ps4-abi, with `s06_umtx_ctx` selected; a bare loader without the
  enforcer is not equivalent. No success/errno expectations are fabricated.
- Raw payload-side WAKE(3) remains a provenance control; U2 getcontext runs
  last with its own records. The expected file remains empty until a complete
  run. A partial capture with a BEFORE and no AFTER diagnoses a stop, never
  validates the following operations. This E2 does not establish contention,
  PI/PP, the counted-CV meaning of 22, or r9/named-object behaviour.

## Adapter proposal, tests and real choices (ASSUMED design)

Implement **one Orbis 454 ABI**, covering all 22 selectors above in the same
review. Dispatch by ABI operation, never caller identity or the next observed
SysCore operation. Keep native processes on native sys__umtx_op.

Use the existing FreeBSD umtx queues, keys, VM sharing, thread cancellation
and PI machinery. Straightforward word operations and verified matching
prefixes can use that machinery; translate Sony 23 to the established mutex
wake operation, implement 22's measured counted-CV behaviour, preserve old
19/20, and translate Sony ceiling/flag/timeout domains. No native SEM2, SHM,
robust-list, minimum-timeout or 32-bit operation flags may become reachable
merely because stable/15 implements them.

The difficult part is **object access**, not just renumbering. Native handlers
read flags/ceilings directly from userspace. Do not temporarily rewrite shared
user objects or pass a kernel-stack copy as a user pointer: either races or
changes the queue key/address identity. Factor a small ABI profile/access
boundary into existing kern_umtx helpers, preserving the original user address
for atomics and keying while translating fields and copyouts. The current
`umtx_copyops` translates timeout formats; it does **not** already translate
mutex flags, ceilings or condition wake counts. Most useful helpers are static,
so a base-tree patch/interface is required, not an imaginary callable API.

Until measured, refuse unknown selectors with **ENOSYS** and a bounded
DTrace/SDT diagnostic including selector; refuse unsupported established
modes with **EOPNOTSUPP**, malformed flags/timeouts with **EINVAL**, bad memory
with **EFAULT**. These are explicit proposed errors, **not Sony measurements**.
Measure error precedence before making the contract live. A full adapter may
have documented unsupported raw modes; it must not call itself complete while
rejecting a flag or priority mode the library actually produces.

Contract work after the supervisor's decision: remove 454 from `undecided`,
add class `adapter`, the pinned public-stub fact above, a prototype retaining
r9 if confirmed, and `overrides_freebsd=true` with the reason. Keep `missing`
until the whole required operation family passes; then use `partial` for any
explicit unverified semantics. Add anchored guest tests and generated layout
assertions backed by proper facts, regenerate through `tools/contracts`.
609 keeps its separate missing budget contract; no synthetic success here.

Proposed record, **not installed**; the sixth argument is provisional until
r9's kernel role is confirmed, and the test anchor names a future test:

```toml
[[syscall]]
nr = 454
name = "_umtx_op"
fact = "orbdata@f35563c2bf5f:measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1690]"
class = "adapter"
status = "missing"
proto = "int orbis_umtx_op(void *obj, int op, unsigned long val, void *uaddr1, void *uaddr2, int metadata);"
overrides_freebsd = true
override_reason = "Sony operation numbers, flags, priority and object semantics differ from native umtx."
test = "tests/orbis/images/umtx.c#Orbis umtx operation family"
```

Required tests: every selector, zero/mismatch/expired/infinite waits, count-1
and count-N wakes, timeout and clock flags, invalid pointers/sizes/flags and
precedence; real two-thread lost-wakeup/contended mutex, CV, rwlock and semaphore
cases; cross-process shared mappings and private isolation; PI/PP ceiling and
old-ceiling conversion; object metadata/canaries; r9 sentinel and named-object
cases; cancellation/interruption/restart, fork/exec/exit lifetime; all rejected
native-only selectors and high-bit variants; unchanged native behaviour; and
an S24 rerun with raw arguments. Console measurements must cover 22/23 and
all produced Sony flag modes before delegating them.

| Choice | Cost estimate, excluding supervisor console availability | Assessment |
|---|---|---|
| Small ABI access/profile hooks in existing FreeBSD umtx core, complete Orbis dispatch | Roughly 4–7 engineering days plus console/guest validation; priority mapping could extend it | Recommended: one queue/PI engine, explicit Sony interpretation; fits ADR-010. |
| Separate FreeBSD-9-derived Orbis umtx engine plus Sony extensions | Roughly 8–12 days plus validation/security review and continuing upstream maintenance | Real fallback if the necessary native access hooks are too invasive; doubles subtle synchronization machinery. Still needs Sony 22/23/flags evidence. |

Neither choice resolves `/dev/metadbg` or budgets. Before adapter coding, the
supervisor should obtain the new S24 argument trace and bounded E2 result,
then settle the remaining counted-CV, extension-flag, r9 and priority evidence.
No operation-at-a-time enablement is proposed.

## Local validation

- `contracts.py check`: passes, 364 syscalls and 28 structs; 454 stays off.
- Contract host suite: 98 tests pass (Python 3.14 emits existing subprocess
  cleanup ResourceWarnings during the run).
- Experiment host suite: 51 tests pass, including enforcer/teardown cases.
- Orbis host suite: 356 tests run, OK with three skipped; Python 3.14 emits
  existing unclosed-file ResourceWarnings. No guest or console tests were run.
- Rebuilt E2 with the pinned ps4-abi LLVM/runtime and `build_payload`:
  no relocation sections, no allocated writable bytes, entry at zero.
- `sh -n tests/orbis/syscore_guest.sh`: passes. Guest DTrace compilation and
  PS4 behaviour remain unmeasured here.
- `git diff --check`, including the new research note: passes.

## Step 2 — design A implementation (op-mol.21)

2026-10-22, revised after supervisor review. The owner's ADR-011 amendment
accepts the existing freebsd32 copyops mechanism as an entry hook. This section
supersedes Step 1's implementation status and the earlier implementation's
field callbacks, engine-level counted CV, and provisional ceiling mapping.
**454 is a partial family adapter; PP, SET_CEILING and ROBUST are refused.**
No architecture or ADR file is changed by this worker.

**MEASURED, supervisor-supplied:** S24 r19 (`r19-umtx-args`) contains 22 SysCore
454 calls, all selector 17, RIP `0x80000371c`, r9 `0x1010001` or `0x101000d`.
This matches the internal system-libkernel stub identified by the READ census;
it does not measure other selectors or establish r9 semantics. The five-argument
adapter ignores r9. The existing raw S24 trace continues to record it.
`/dev/metadbg` belongs to op-mol.20 and does not justify special synchronization
results.

### Minimal FreeBSD patch

`tools/build/patches/umtx-copyops.patch` has **21 added / 14 removed lines,
three hunks, two files**. In `sys/kern/kern_umtx.c` it removes the private
`struct umtx_copyops` definition and changes `kern__umtx_op` from static to
exported. In `sys/sys/umtx.h`, under `_KERNEL`, it places the **unchanged**
definition and declares the dispatcher. The original seven members are the
four timeout/robust-list copy callbacks, two sizes, and compat32 boolean.
There are no new callbacks, profile flags, helper signatures or operation-body
changes. The patch header explains the upstream case: external syscall ABIs
can use the existing timeout-copy dispatch mechanism while keeping translations
in their compatibility layer. `FREEBSD_PATCHES` already names this patch.
The README now describes that mechanism without claiming field conversion or
PI policy in the hook.

The native and freebsd32 dispatchers, locking, queue operations, robust exit
cleanup, priority handling, and CV signal remain unchanged. The static Orbis
copyops supplies the legacy timeout readers and explicit **EINVAL stubs** for
`copyout_timeout` and `copyin_robust_lists`; neither is NULL. Native-only
selectors that could need those paths cannot enter through this adapter.

**Proposed ADR-011 register row — supervisor to apply:**

| Hook | File | Reason | Status |
|---|---|---|---|
| Export `kern__umtx_op` and existing `struct umtx_copyops` | `sys/kern/kern_umtx.c`, `sys/sys/umtx.h`; `tools/build/patches/umtx-copyops.patch` | Reuse the existing freebsd32 timeout-copy dispatch mechanism; keep foreign selector/flag/clock policy in compat, with no operation-body changes | accepted by 2026-10-22 amendment; implemented in op-mol.21; upstream submission and guest validation pending |

Proposed internal-interface checklist addition: `kern__umtx_op` and
`struct umtx_copyops`, used by `sce_umtx.c`; recheck the moved definition and
entry prototype when updating FreeBSD.

**Proposed architecture corrections — supervisor to apply:**

- `docs/architecture/03-personality.md:42`, replace the outdated 454/UNIMPL
  sentence with: “454 (`_umtx_op`) has a partial Orbis adapter for libkernel's
  2–23 family, with PP/SET_CEILING and ROBUST refused; 417 and 421–423 remain
  `UNIMPL` (op-mol.21, `docs/research/t2-umtx.md`, Step 2).”
- `docs/architecture/06-processes-threads.md:13`, replace the umtx bullet with:
  “**umtx:** syscall 454 adapts libkernel's 2–23 family through FreeBSD's umtx
  dispatcher; PP/SET_CEILING and ROBUST remain unsupported, and counted CV and
  extension semantics remain ASSUMED pending console measurements
  (op-mol.21, `docs/research/t2-umtx.md`).”

### Operation table and compatibility boundary

**READ:** the operation census, layouts, Sony extension bits and clock domain
are referenced in Step 1; the native comparison is the pinned stable/15
`kern_umtx.c` and `sys/umtx.h`. All adapter policy below lives in
`kernel/sys/compat/sce/sce_umtx.c`.

| Sony selector | Compat action / native selector |
|---|---|
| 2, 3 | WAIT / WAKE on the original word; bound wake count to INT_MAX. |
| 4, 5, 6 | Precheck mutex flags, then TRYLOCK / LOCK / UNLOCK unchanged. Ordinary and PI mutexes retain native handling; PP is refused. |
| 7 | Logged **EOPNOTSUPP: PP refused** for all SET_CEILING requests; no native call or ceiling mutation. |
| 8 | Precheck CV flags, wait flags, the **uaddr1 mutex flags**, and clock id when CLOCKID is set; native CV_WAIT with original mutex and legacy timespec pointers. |
| 9, 10 | Native CV_SIGNAL / CV_BROADCAST unchanged; native 9 ignores val and wakes one. |
| 11, 15, 16 | WAIT_UINT / WAIT_UINT_PRIVATE / WAKE_PRIVATE; native shared/private queue selection. |
| 12, 13, 14 | RW_RDLOCK / RW_WRLOCK / RW_UNLOCK; shared and reader-preference prefix validation. |
| 17 | Precheck mutex flags, then native MUTEX_WAIT; wait for availability without acquiring ownership. |
| 18 | Precheck and snapshot mutex flags, then native **22 MUTEX_WAKE2** with those flags; never enter native legacy MUTEX_WAKE (op-ddb.1). |
| 19, 20 | Legacy SEM_WAIT / SEM_WAKE on `_usem`, using existing COMPAT9/10 handlers, enabled by OPENPROSPERO. Never SEM2. |
| 21 | NWAKE_PRIVATE, original array/address identity, count bounded by INT_MAX. |
| 22 | Compat counted loop of native **9**, with count 0–INT_MAX; stop when `c_has_waiters` is zero. Count zero performs no wake. |
| 23 | Native **22 MUTEX_WAKE2**, after checking both object flags and scalar val flags. Never native 23 SEM2_WAIT. |
| All others | One-shot logged **ENOSYS** before native dispatch, including native-decorated selectors and robust-list registration 26. |

Mutex prechecks use **fueword32** on the original object (also on op 8's
uaddr1 mutex). ROBUST/NONCONSISTENT produce a one-shot **EOPNOTSUPP: ROBUST
refused** diagnostic. PP (flag 8), including PI|PP, produces a separate
**EOPNOTSUPP: PP refused** diagnostic. Unknown bits outside the known Sony mask
produce EINVAL. Shared=1 and PI=4 retain their native meanings. The READ Sony
extension mask 0x780 does not overlap native ROBUST bits 0x10/0x20. These bits
are left intact because native handlers ignore them. This is **ASSUMED**
advisory behavior, recorded with a one-shot diagnostic; no shadow object or
writeback changes owner address, queue identity or the guest's flags.

PP has **no priority conversion** in this revision. The former 32-of-512
mapping was ASSUMED and untested. **READ, native `do_lock_pp`:** a process with
`PRIV_SCHED_RTPRIO`, including SysCore, can receive real-time priority even
from the lowest mapped ceiling, risking VM starvation. A separate ceiling
hook requires Sony scheduler evidence before implementation. All op 7 requests
are refused regardless of argument or object accessibility.

**TOCTOU window:** native handlers reread flags and clocks after compat's
boundary checks. These snapshots do not freeze guest memory. A guest racing
its own flags can damage its own mutex/synchronization, as with native umtx;
the adapter does not promise that native consumes the validated snapshot.
Native robust lists cannot be registered through Orbis because op 26 returns
ENOSYS. The same boundary/reread window applies to non-mutex prefix checks and
clock ids. No callback is added to the native field-access sites. Future native
interpretations of Sony extension bits require reassessing this adapter on
rebase.

**ASSUMED counted CV fidelity:** while the signalling caller holds the
associated mutex, no new CV waiters can arrive mid-loop. Native CV_SIGNAL
removes one queued waiter and clears `c_has_waiters` when the queue drains;
the loop therefore wakes exactly min(count, queued waiters), retaining native
queue selection. Without the customary mutex discipline the calls are not
one atomic counted operation: concurrent arrivals, timeouts or signals may
interleave. The loop is bounded by the validated count and yields every 64
iterations if a guest keeps rewriting its waiter flag. Every native error is
propagated, including after earlier wakes; a successful empty-queue/count-zero
result represents no work to do, not a fabricated successful wake.

**Timeouts and clocks:** NULL remains infinite. Copyops reads 16-byte legacy
timespecs with interval validation. For word/mutex/rwlock/semaphore waits,
uaddr1 sizes 0 and 16 are accepted; size-16 equivalence is **ASSUMED**. Native
extended `_umtx_time` forms are rejected with EINVAL. CV wait preserves
uaddr1's mutex role, permits CHECK_UNPARKING/ABSTIME/CLOCKID, and refuses native
UMTX_TIME. Its boundary clock check accepts Sony/native ids **0/1/2/4** only;
15/18 are refused in normal use. Faultable reads return EFAULT. Native wait,
timeout and interruption errors propagate; exact Sony error precedence remains
ASSUMED. PI remains delegated by supervisor decision: native inconsistent-object handling
depends on the upstream **op-ddb.1** fix. It is a documented P4 dependency,
not a claim of isolation for malformed guest synchronization objects.

Native EOPNOTSUPP has its own **native implementation** diagnostic,
distinct from PP and ROBUST refusals. Selector and reason diagnostics use
bounded atomic bits in existing `sce_proc` state, without a new lock.

### Contract, locking and tests

The contract record for 454 remains `class="adapter"`, `status="partial"`,
with its pinned public-stub fact, `overrides_freebsd=true`, and a revised reason
covering Sony 18/22/23, legacy timeouts, boundary checks, refused priority
ceilings and the retained PI dependency on upstream op-ddb.1. Generated dispatch remains `sys_orbis_umtx_op`. It stays outside
`undecided`. The test anchor remains
`tests/orbis/images/umtx.c#Orbis umtx operation family`.

**READ safety review:** compat has no locks or allocations, never dereferences
user pointers directly, and uses faultable atomic reads for boundary fields.
Bulk timeout copies occur only in the original copyops callbacks. Counted
signalling enters/exits the unchanged native dispatcher separately for each
wake; it retains no queue/scheduler lock across copies or iterations. No
sleeping code is introduced under a non-sleepable lock. Native locking and
WITNESS coverage remain the kernel's own mechanisms; WITNESS execution is
still a required VM check, not a cross-compile result.

`tests/orbis/test_umtx.py` is explicitly a **unit suite with a mocked
kern__umtx_op**, not a queue or scheduling oracle. It compiles the production
adapter and the patch's actual copyops definition, checks all selector mappings
and pointer identity, and models draining a CV queue to check counted-loop
bounds, zero/empty behavior and native errors. Other checks cover object and
scalar mutex flags, op 8's mutex, reason-specific diagnostics, PP/ceiling
refusal without mutation, all allowed/refused clocks, EINVAL stubs, legacy and
extended timeout validation, invalid pointers/counts, and native error
propagation. Both guest programs also compile in this suite.

`tests/orbis/images/umtx.c` and its native twin `umtx_native.c` exercise real
FreeBSD syscall/queue behavior in the VM. `run.py --only umtx` (also record
454) runs both, bounds each process group to 45 seconds, and requires normal
exit, no FAIL output and the completion markers. The existing **real two-thread
op 17 contention** test remains: observe the kernel-set contested owner bit,
release and wake, then require child acquisition, exit and TID disappearance.
Coverage includes uncontended operations, CV wait/signal, rwlock contention,
legacy semaphore wait/wake, infinite waits, shared/private cross-process keys,
invalid inputs and rejected native-only Orbis selectors. New/revised checks:

- **Count N > 1 with several waiters:** count 2 with four waiters, and count 7
  with three waiters. Each worker increments ready while holding the mutex;
  after all are ready, the parent acquires that mutex, proving the final native
  CV_WAIT enqueued and released it. The parent keeps it locked during counting
  and verifies exactly min(N, waiters) raw waits returned, plus the drained/
  non-drained waiter flag, before broadcasting any remainder and joining all
  threads. Each worker has its own stack, TID and exit word.
- **Future timeout:** with the mutex held, read clock 4, create an absolute
  deadline 50 ms ahead, wait on CV with ABSTIME|CLOCKID, require ETIMEDOUT and
  mutex release, and verify clock 4 is at or beyond that deadline afterwards.
  Existing zero/past expirations and NULL infinite waits remain.
- **PP rejection:** op 5 with flag 8, op 7, and CV_WAIT with a PP mutex return
  EOPNOTSUPP without owner, ceiling or old-value output mutation.
- The **native twin** still calls FreeBSD's own 454 and tests native numbering,
  ceiling domain, robust flags, extended timeouts and native-only selectors.
  Native val-zero CV_SIGNAL must still wake one.

Local revision validation:

- `contracts.py gen` and `contracts.py check` pass: 365 syscalls, 28 structures.
  Contract host suite: 98 tests pass.
- Adapter unit suite: 14 tests pass, including both freestanding guest builds.
  Full Orbis host suite: 375 tests, OK with three skips. Experiment-host suite:
  51 tests pass. Existing Python resource-cleanup warnings remain.
- All 28 module C translation units cross-compile with the captured real
  module flags, including `-Werror`, `-Wcast-qual`, `-Wmissing-prototypes`,
  `-Wpointer-arith` and `-Wstrict-prototypes`; the relocatable module link
  passes. The privately patched umtx core compiles with the same warning/
  target flags in kernel context. Symbol inspection confirms the core exports
  `kern__umtx_op` and the module imports it. This does not replace a complete
  kernel rebuild, boot and WITNESS run.
- The replacement patch applies and reverses exactly against private pristine
  copies: three hunks, 21 additions / 14 deletions. The existing patch-artifact
  whitespace attributes remain in effect; added C lines have no trailing
  whitespace. `git diff --check` passes.
- Captured compiler commands, objects and logs are under
  `/tmp/opmol21-revision/compile` and `/tmp/opmol21-revision/*.log`.

During reshape validation, the shared FreeBSD tree still contained the old
patch. Only private copies under `/tmp/opmol21-revision` were reversed and
repatched; shared sources and build outputs were not modified by this worker.
For the Sony-18 follow-up below, the supervisor has applied the reduced patch;
compilation reads those sources and writes only private outputs.

### Remaining ASSUMED items and console questions

1. Does Sony 22 wake exactly val waiters, including zero, and preserve the
   observed waiter flag/queue behavior? Measure multiple waiters and concurrent
   arrivals/timeouts, including signalling without the associated mutex.
2. Do 0x80/0x100/0x200/0x400 alter kernel handoff, waiting, timeout or priority
   semantics? The adapter currently assumes advisory bits native code ignores.
3. What does r9 mean for admission or queue keys? Compare the r19 values,
   the sentinel and stale metadata. The adapter ignores it; S24 records it.
4. What are Sony PP priority/ceiling, scheduler class and inherited-restoration
   semantics across the complete READ ceiling domain? **PP and op 7 are refused
   pending this evidence**; no subset or RT mapping remains enabled. A separate
   ceiling hook is a future decision, not part of this patch.
5. Are size-0 and size-16 legacy timeouts equivalent? Measure error precedence,
   interruption/restart and allowed CV clocks. The repaired E2 from Step 1 has
   no new console result here.
6. Confirm PI and process-shared/private behavior, including thread exit, and
   Sony's raw errors for robust/native-only operations. Host mocks cannot
   establish these semantics.

With the reduced patch now applied by the supervisor, rebuild the
kernel/modules/image and run `tools/check.sh orbis --only umtx` (or `--only 454`)
with WITNESS, then the full gate. Run E2 via ps4-abi to collect Sony evidence.
After the queue tests, repeat S24 with raw argument/r9 tracing and inspect op 17
results, service progress and independent later barriers. No guest, S24 or
console run was performed by this worker.

### Guest-gate follow-up — Sony 18 and retry audit

2026-10-22, following supervisor isolation of the guest-gate failure at Sony
18. The upstream issue is tracked privately as **op-ddb.1**; details belong
there. No upstream patch or hook expansion is made in this revision.

**READ, caller:** `read:libkernel.sprx@11.00#0x3166` checks PI/PP first and
routes those protocols through op 6. The normal-mutex branch selects the
legacy release helper at **+0x31c9–+0x31df** for extension 0x100, prepares the
contested/unowned representation and supplies Sony 18. The paired acquisition
path **+0x2d57–+0x2d73** treats both unowned representations as available and
preserves the contested hint while acquiring. No Sony bytes or disassembly
are reproduced here.

**READ, native comparison:** stable/15 `do_wake2_umutex` uses the original
object and sharing flags for its queue key, wakes one when available, and
repairs the contested hint for queued waiters. Its retry follows observed
owner state. **READ, supervisor-supplied FreeBSD 9 comparison:** the ancestor's
`do_wake_umutex` used a single attempt. The locally read pinned FreeBSD 9
`lib/libthr/thread/thr_umtx.c#__thr_umutex_unlock` confirms the matching
release preparation and selection of MUTEX_WAKE for normal mutexes.

Sony 18 now delegates to **MUTEX_WAKE2** with one validated, faultable flags
snapshot as val. There is no owner precheck and no path to native legacy
MUTEX_WAKE, even under owner races. The wake key, availability test and
one-waiter wake match the normal libkernel caller. **Intentional conservative
difference / ASSUMED Sony fidelity:** WAKE2 can leave a contested hint set
when the legacy helper would clear it. The paired libkernel acquisition
accepts and preserves that representation, so this can cause an extra slow
path rather than lose a wake or grant ownership. We do not clear it in
compat: an independent store/CAS after delegation could erase another
waiter's hint. Exact Sony hint maintenance remains a console question.
Native flags are obtained from the object, not Sony 18's ignored val.

**READ retry audit, pinned stable/15:** the review covers the native handlers
reachable through the dispatcher, including CV_WAIT's nested mutex unlock.
This is a static audit, not an adversarial concurrency proof.

| Handler family | Result / adapter action |
|---|---|
| `do_wake_umutex` | op-ddb.1; Sony 18 bypasses it permanently via native WAKE2. |
| `do_wake2_umutex` | Retries follow observed owner state; no additional stationary zero/inconsistent-object issue of this kind found. Used by Sony 18 and 23. |
| `do_lock_normal`, `do_unlock_normal` | Acquisition retries reload/consume owner state; unlock validates ownership and reloads or returns an error. No additional stationary-object issue of this kind found. |
| `do_lock_pi`, `do_unlock_pi` | PI unlock retains an **op-ddb.1 dependency for inconsistent objects**. PI remains enabled by explicit supervisor decision because legitimate libkernel callers may use it; P4 policy makes this a tracked upstream dependency. Boundary checks cannot eliminate the already documented flags TOCTOU window. |
| `do_lock_pp`, `do_unlock_pp`, `do_set_ceiling` | PP and op 7 are already refused at the boundary; that policy and its documented TOCTOU limit are unchanged. No additional stationary-object retry issue identified in these helpers. |
| `do_rw_rdlock`, `do_rw_wrlock`, `do_rw_unlock` | CAS retries consume observed state; zero/invalid states acquire, error or wait as appropriate. No additional stationary-object issue of this kind found. |
| `do_sem_wait`, `do_sem_wake` | Legacy semaphore retry distinguishes the observed waiter flag, rereads count and handles interruption. Zero-count waits block normally. No additional stationary-object issue of this kind found. |
| `do_sem2_wait`, `do_sem2_wake` | Not reached by Orbis: Sony 23 maps to native 22 and native SEM2 selectors are refused. Their retries also consume observed values. |
| Plain waits/wakes, CV handlers, NWAKE_PRIVATE | No additional owner-CAS retry issue of this kind found; counted CV remains count-bounded in compat. |

The **Orbis guest** now explicitly requires Sony 18 to return on an unowned
mutex, on a contested mutex without waiters and while still owned. A real
op-17 waiter is queued, the parent performs the library's release preparation,
and op 18 must wake it. The child accepts either available owner representation,
preserves the contested hint when acquiring, unlocks and exits. This path uses
Sony extension 0x100, matching the READ caller. Existing op-17 contention via
Sony 23 remains separate.

The **native twin never invokes native 18 on an unowned mutex**; its source
comment refers to op-ddb.1. It tests the contested no-waiter/owned cases and
contested release with a real waiter. No dangerous upstream regression payload
is added. Host unit tests verify that every tested owner state and accepted
flag combination for Sony 18 delegates exactly once to native 22, ignores the
incoming val, preserves object identity/storage and propagates native errors.
They remain mocked dispatcher unit tests, not runtime queue evidence.

Follow-up validation:

- Contract generation/check passes: 365 syscalls, 28 structures. Contract host
  suite: 98 tests pass.
- Adapter unit suite: 15 tests, including both freestanding guest builds.
  Full Orbis host suite: 376 tests, OK with three skips. Experiment-host suite:
  51 tests pass. Existing Python resource-cleanup warnings remain.
- All 28 module C files and the umtx core compile with the captured real
  warning/target flags, including `-Werror` and `-Wcast-qual`; the module's
  relocatable link passes. Compiler commands, objects and logs are under
  `/tmp/opmol21-wake`. The already-applied reduced patch is unchanged, and
  shared FreeBSD sources/build outputs are not modified by this worker.
- `git diff --check` passes.

The supervisor must rerun both guests with WITNESS and repeat the full gate
before claiming a measured runtime fix; this worker does not run the VM or
console.

### Guest-gate follow-up — bounded absolute-timeout tests

2026-10-22. **MEASURED, supervisor-supplied:** gate c6e4d59,
`obj/check/20261022-132037`, confirms the Sony-18 wedge is gone. Both guests
reach the legacy-timeout check but time out later. Further upstream analysis
is a candidate addition to private **op-ddb.1**; details are in the worker's
report, not this repository. Native clock/layout handling was checked against
the pinned source; no adapter or upstream patch is changed here.

The absolute CV expiration test now uses a **positive expired deadline** and
checks clock 4 first to establish that it is already past. The excluded case
is referenced only as op-ddb.1. `future_timeout()` still constructs a normalized,
positive clock-4 deadline 50 ms ahead, requires ETIMEDOUT and mutex release,
and checks that the clock reached the deadline. Existing zero **relative**
timeouts remain, as do NULL waits released by other threads.

A five-second watchdog protects the absolute tests and every later check in
both guests. It uses the existing raw thread/nanosleep interfaces and exits
the process with FAIL/status 1 if the tail does not finish. It starts only
after prior workers/fork children have joined and reuses their idle stack;
normal process exit cancels the sleeping watchdog. There are no later forks
or thread joins. The external 45-second process-group guard remains the final
runner bound, not the timeout oracle for these checks.

**READ, remaining-call audit:** the later invalid timespec, owner and pointer
cases have immediate error paths; Orbis PP/ceiling, unknown/native-only selectors,
ROBUST and clock 18 are refused before native execution. The native twin's
ceiling test uses the contested PP representation without locking/lending
priority. Its extended word timeout is relative, and its robust trylock/unlock
uses a consistent uncontended object. No further unsupported timeout forms or inconsistent PI objects are
introduced. Guest runtime results remain for the
supervisor to measure.

Local validation:

- Contracts check passes: 365 syscalls, 28 structures; 98 contract-host tests.
- Adapter host suite: 15 tests including builds of both revised guest programs.
  Full Orbis host suite: 376 tests, OK with three skips. Experiment-host suite:
  51 tests pass; existing Python resource-cleanup warnings remain.
- `git diff --check` passes. Logs are under `/tmp/opmol21-cv-timeout`.
- Only guest test code and this note change; kernel code, patch, contracts and
  shared FreeBSD sources/build outputs remain unchanged. No VM or console run
  was performed by this worker; the supervisor must rerun the umtx guest group.

### S24 re-run r21 (supervisor, 2026-10-22)

Image from commit `25d5236`, label `r21-umtx`. The raw outputs are in `$MAKEOBJDIRPREFIX/s24/runs/r21-umtx`. The gate passed 226/226 before the run, including both umtx guests. The gate kernel has no WITNESS (op-c1b.5).

- **MEASURED:** SysCore's op 17 now returns 0. In r19 it returned ENOSYS 22 times; in r21 it is called once and succeeds.
- **MEASURED:** the next barrier did not change: `cpuset_setaffinity` returns EPERM, then libc `abort` (SIGBUS). That is op-mol.15, researched on branch t2/cpuset.
- Two native FreeBSD bugs were found while testing and filed for upstream: op-ddb.1 and op-ddb.2. The guest tests avoid both.
