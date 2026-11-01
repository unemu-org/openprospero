# S27 — UserService registry templates and volatile slot state

2026-10-30 · `op-hdt.10`, steps 2/3 · `s27/user`, implementation base `74c13d6`.

Current host builds follow [host/README.md](../../tests/experiments/host/README.md)
and produce only a directory stage. Console packages are built with the kit
outside this repository (ADR-016).

**READ (step 3 scope):** the measured USER InitVals and a bounded typed
current overlay are now implemented. Original UserService still owns user
creation and login. Persistence remains `op-hdt.9`; no S24, console run,
commit or architecture/ADR edit is performed by this worker. The step-2
proposal sections below record the earlier design; the step-3 implementation
section supersedes their representation choices and evidence gaps.

Evidence labels throughout: **MEASURED (RETAIL)** means the supervisor's
console capture; **MEASURED (HOST)** means a local check, never a console
observation; **READ** means repository or original 11.00 userspace inspection;
**ASSUMED** means a proposed compatibility policy or an unverified conclusion.
No retail kernel was read. Addresses are module-relative virtual addresses.

**MEASURED (VM), follow-up:** the supervisor's user1 run passes original
CreateUser and the former GetLoginFlag registry failure. SelectUser is
posted, but actual login and the main-thread stall remain unresolved.
[s27-user1.md](s27-user1.md) records the surviving evidence, the independently
sourced/fixed AvSetting positive-handshake transport defect, tolerated
statistics/controller-cache misses, and next-live capture requirements.

**MEASURED (VM), user2 follow-up:** full trace export confirms the old
AvSetting disconnect flood is gone. The first UI process dies in a worker's
AutoMounter stack-canary check; no main-thread syscall entry is left
unmatched at its exit. [s27-user2.md](s27-user2.md) records the client/server
output-size discrepancy, the unproven live copy extent, remaining AV
registry writeback failures, and a bounded observer for the next capture.

## Evidence that step 1 establishes

**MEASURED (RETAIL):** the supervisor reports two identical retail runs,
committed in `a15b3f6` as
[`s27_regmgr_user_initval.expected`](../../tests/experiments/s27_regmgr_user_initval.expected).
Every library call returns rc/errno 0; every raw syscall 532/op 7 returns
rax/carry/result 0; both sentinels change and every guard remains intact.
The committed file is one normalized record, not two independently stored
captures. The repeat-run statement comes from the supervisor's handoff.

| MEASURED (RETAIL) template | Slot 1 ID | InitVal word | Slot 16 |
| --- | --- | --- | --- |
| user_id | `0x07800100` | `0xffffffff` | Same |
| login_flag | `0x07800800` | `0x00000000` | Same |
| user_status | `0x07800f00` | `0x00000002` | Same |
| auto_login | `0x07800400` | `0x01100001` | Same |
| last_login_orde (metadata spelling) | `0x07800900` | `0x00000000` | Same |
| created_version | `0x07800e00` | `0xffffffff` | Same |
| SYSTEM_initialize control | `0x02040000` | `0x00000000` | Not probed |

**MEASURED (RETAIL):** library/raw agreement establishes that the kernel
InitVal path itself supplies these answers in this caller context. No
current user key, allocated-slot contents, string, binary, setter or reset
semantics were measured by step 1. In particular, `user_status=2` is an
observed word, not a newly established enum meaning.

**READ:** [the existing RegMgr research](t2-regmgr.md) documents recurring
`0x01100001` integer InitVals, one-byte string markers and padded binary
markers across unrelated keys. The [policy](../../runtime/policies/regmgr.toml)
represents initial marker bytes separately from current baselines.
**ASSUMED:** classify the auto-login answer as that existing marker for
policy purposes; its recurrence does not establish auto-login enabled,
disabled or a valid user ID. Do not turn it into a fresh current zero
without a separately labelled baseline decision.

## READ sources and the complete loader boundary

**READ:** local userspace files under
`~/ps4-abi-store/ps4/firmware/11.00/` have these identities:

| Image | SHA-256 |
| --- | --- |
| `system/vsh/SceShellCore.elf` (C) | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| `system/common/lib/Sce.Vsh.Registry.dll.sprx` (R) | `36a4528fdec0649a7be20d6c96187fc31296b716e58f52b75c1e29bb49654e0e` |
| `system/common/lib/libSceRegMgr.sprx` (G) | `ef1b035c17eb031df91f96d4b84ccf95ac8bb8acde6b44d96885e2fcc3f6d298` |
| `system/common/lib/libSceUserService.sprx` (U) | `b1d01f207b402ec5fb5fbff5a69be51385f7e5136a1b6499281760da52432143` |
| `system_ex/app/NPXS20001/eboot.bin` (I) | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |
| `system_ex/app/NPXS20001/psm/Application/app.exe.sprx` (A) | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |

**READ:** `host/regmgr_keys.py` joins R's managed metadata to its bounded
indexed AOT accessors. USER and its subcategories have 16 slots, stride
`0x10000`; slot indices in C are 0..15. Thus a field's slot ID is its
slot-1 ID plus `index * 0x10000`. This is not an account-ID, UID or PID
index. The direct metadata family `USER_01_16` alone contains only 18
fields; it does not contain all nested USER categories.

**READ:** C+`0x5ef280` is the template loader entry (the older research
points inside its prologue at `0x5ef290`). Its main body has **215 unique
USER InitVal calls**, C+`0x5ef2ca` through `0x5f1d7c`: **181 int, 26 string,
8 binary**. Their ID/type/capacity triples all match R's indexed metadata.
The original import stubs are C+`0xe20d00/0xe20d10/0xe20d20` for
GetInt/GetStr/GetBinInitVal. Maximum capacity is **841**, and the main
body's capacities sum to **3966 bytes**. The authored semantic input list
is in the new [probe](../../tests/experiments/s27_regmgr_user_template.c);
no firmware bytes or disassembly are checked in.

**READ (count correction):** C+`0x5f1d90` onward is additional control
flow, not the end of this function. Its bulk (`selector=-1`) tail can read
ordinary **non-user** parental keys `0x03800100`, `0x03800300`,
`0x03800400`, `0x03800500`, `0x03800600`, then C+`0x5f1fc6` reads
**USER parental `0x07805c07`**, integer size 4. This is a 216th user field,
`USER_01_16_PARENTAL_game_age_limit`. The new probe includes that explicit
tail field, and excludes the ordinary non-user reads. Consequently the
216 USER fields comprise **182 int, 26 string, 8 binary**, **3970 bytes**
per slot. It does not broaden into category IDs or the entire numeric range.

**READ:** C+`0x5ef2b2..0x5ef2d8` selects user_id for selector 0 or -1 and
initializes its destination to -1. Other selector checks choose individual
fields; -1 requests bulk loading. Selected-field failures return errors,
while bulk mode can continue. The user_id initializer is caller behavior;
the step-1 capture, independently, measures the returned -1 word.

## READ UserService operations and order

**READ:** the wrapper forms in [t2-regmgr.md](t2-regmgr.md)
and G+`0x210/0x280/0x2f0/0x350/0x3b0/0x410/0x470/0x4e0/0x540`
pass syscall 532's five arguments: operation, key, four-byte result pointer,
value pointer, length. The source map is:

| READ operation | RegMgr API | Role |
| --- | --- | --- |
| 7 / 8 / 9 | GetInt/Str/BinInitVal | Immutable template defaults |
| 2 / 4 / 6 | GetInt/Str/Bin | Per-slot current state |
| 1 / 3 / 5 | SetInt/Str/Bin | Per-slot state supplied by original userspace |
| `0x0b` | ResetVal | Category reset path, separate semantics |

**READ:** C+`0x5e61b0` loads a current slot. At
`0x5e61f5..0x5e621a` it constructs `0x07800100 + (index << 16)` and calls
GetInt, returning a failed read. At `0x5e6242..0x5e6265` it stores the
word in the service cache and returns without further fields when the
**signed** user_id is <=0. Only a positive user_id reaches the subsequent
field loads: user_name via GetStr with capacity 17 at `0x5e6296`, passcode
via GetStr with capacity 16 at `0x5e6300`, and other selected typed fields.
The retail probe never calls this current-value path.

**READ:** C+`0x5eb1b0` is the corresponding current writer, selecting a
slot and field or bulk selector -1. Examples include:

| READ call site in C | Field / API |
| --- | --- |
| `0x5eb1fc` | user_name, SetStr, capacity 17 |
| `0x5eb245` | passcode, SetStr, capacity 16 |
| `0x5eb289` | auto_login, SetInt |
| `0x5eb3a5` | last_login_orde, SetInt |
| `0x5eb3e9` | login_flag, SetInt |
| `0x5eb430` | user_status, SetInt |
| `0x5eb8df` | created_version, SetInt |
| `0x5ef1f2..0x5ef21f` | user_id, final SetInt tail for selector 0/-1 |

**READ:** this writer also calls SetBin; int/string support alone does
not cover its complete bulk path. Its bulk ordering writes the user_id
tail after the other fields. That is useful for publishing a prepared
slot, but it is not proof of atomicity across all of its syscalls.

**READ:** C+`0x5dbd7a` bulk-loads a template during one user reconstruction
path, then C+`0x5dbe02` stores a user ID and C+`0x5dbe19` copies a name
into the service's slot cache. C+`0x5f2210` walks 16 cached slots and either
flushes them through the writer (`0x5f2274`) or calls ResetVal for negative
user IDs (`0x5f2248`, category `0x07800000 + index*0x10000`, argument
`0x10`). It writes global counters `0x07020000`, `0x07050000`,
`0x07060000` at `0x5f22cf/0x5f22e0/0x5f22f1`. The separate helper
C+`0x5ef240` also forwards that category/argument to ResetVal.

**ASSUMED (limits):** these are static reachable paths, not a new live
trace proving which run executes them next. Category-reset behavior,
counter semantics, complete setter error ordering and durability are
not measured by any read-only InitVal capture. Do not return fake reset
success or silently discard binary writes to make a flush look complete.

## Step-2 proposed policy representation

**READ:** the current compiler in
[`tools/contracts/regmgr.py`](../../tools/contracts/regmgr.py) accepts
at most 4096 explicit keys and capacity 1024. There are 676 current policy
entries. Expanding 216 fields to all 16 slots would produce **4132**
entries, exceeding that bound; the older 215-field count would still
produce 4116. All USER capacities in this loader fit the existing byte cap.

**ASSUMED (proposed representation):** keep one canonical template row per
field in `runtime/policies/regmgr.toml`, with an explicit USER family
descriptor of 16 slots and stride `0x10000`. Extend the existing compiler
and generated policy metadata to understand that bounded family, without
making a second default catalog or another runtime service. Kernel lookup
first validates the family range, normalizes the slot bits, then requires
an exact known field row and type/capacity match. A numeric category or a
gap never becomes a key just because it lies within the range. Non-USER
lookup and its seven existing writable settings retain their behavior.

**ASSUMED:** the policy records immutable InitVal bytes and a separately
specified fresh current baseline/availability. Extend provenance to record
`initial_source` and `current_source` separately; existing rows can retain
their current schema during migration. Represent unknown current baselines
as unavailable, not implicit zero. A marker initial never automatically
becomes a meaningful current value. Returned InitVal data remain immutable
across writes, exec, process exit and any future current-slot reset.

**MEASURED (RETAIL):** the six step-1 integer words above can supply their
canonical initial bytes now, with a reference to the exact capture and
original probe. **ASSUMED:** reuse across every intermediate slot is a
16-slot template policy; only slots 1 and 16 were measured. Even additional
spot checks cannot establish every field in every slot.

**ASSUMED (admission after the new capture):** ingest only complete,
successful, guard-preserving, two-sentinel answers with library/raw
agreement. For integer templates, retain the exact word, including -1
and marker words; do not substitute a preferred default. For string/binary
templates, the new probe deliberately records shapes and equality rather
than contents. Full-zero and exact padded-marker shapes can establish
those byte sequences; logical empty/marker strings alone establish only
the bytes through NUL. Any choice to zero their unobserved padding is
explicitly ASSUMED. Unclassified output stays unknown and excluded pending
an owner-approved bounded follow-up; equality is not a substitute for
knowing the bytes. No real name, passcode, NP ID or token enters policy.

## Step-2 proposed bounded current overlay

**READ:** [sce_regmgr.c](../../kernel/sys/compat/sce/sce_regmgr.c) currently
has seven present flags and seven current integers in a jail OSD domain.
Nested Sony sandboxes share their top-level jail's instance; other jail
trees and prison0 are separate. Refcounts protect in-flight calls across
OSD destruction; user copies occur outside the mutex. This is volatile.

**ASSUMED:** extend that same domain with a generated, fixed field layout,
16 slot payloads and a presence bitmap per field/slot. Integers and strings
use their declared capacities, rather than a 1024-byte union per key.
For the 208 int/string fields (including the parental tail), the data
bound is **3610 bytes per slot, 57,760 across 16**, with **416 bitmap bytes**.
If the reviewed bulk path admits its eight binary fields too, the full
data bound becomes **63,520**, with **432 bitmap bytes**. Existing settings,
the mutex and references are additional. Generate offsets and exact
allocation sizes from policy, and assert the bound; arbitrary IDs, lengths
and writes cannot grow it. Metadata and defaults remain shared read-only.

**ASSUMED:** allocate the domain lazily outside locks and reuse its fixed
storage. Ordinary getters snapshot a present overlay value under its
mutex, otherwise select an explicitly available policy baseline. InitVal
getters always use immutable template data. Snapshot byte buffers into
bounded kernel-owned storage before unlocked copyout; never retain a user
pointer. Preserve lifetime protection and top-level jail sharing.

**ASSUMED:** admit SetInt/op 1 and SetStr/op 3 only for reviewed, known
per-slot fields, independently of whether an immutable InitVal row exists.
A readable template is not blanket write authorization. SetInt copies
exactly four bytes. SetStr accepts a bounded length no larger than the
declared capacity, snapshots it once, requires NUL within that input,
and zero-pads the stored capacity. Both the terminator requirement and
short-input handling are provisional setter policy, not retail findings;
the sourced bulk name/passcode callers pass their full capacities. Do not
apply measured integer *getter* short-length behavior to setters.

**ASSUMED:** prepare inputs and validate result-channel accessibility
outside locks, then retain the existing transaction rule: an input or
final result-copy fault cannot publish a new current value. Publish an
entire field under the mutex after successful result delivery. Concurrent
setters linearize there; getters see complete old/new snapshots. No
cross-syscall transaction or early publication of all sibling fields is
invented. Internal presence means "written", not "user exists".

**ASSUMED:** binary mutation is a separate reviewed extension of the same
fixed layout if the live creation/flush reaches SetBin/op 5. Likewise,
supporting the observed ResetVal category form would require explicit
category membership, argument and rollback rules, then an atomic clearing
of that slot's current presence bits to approved baselines. This probe
cannot measure those mutation semantics. Until that design is reviewed,
retain an explicit error, and describe any affected user-flush acceptance
as incomplete. Global counter writes require their own sourced allowlist
entries and policy baselines; a USER range allowlist must not absorb them.

## Not-yet-created slots

**ASSUMED, supported by READ caller behavior and the measured initial:**
an untouched known slot returns current user_id `0xffffffff` (signed -1)
as an explicit fresh-slot baseline. It does not return PRM_REGID merely
because no overlay value exists. This lets the original current loader's
signed <=0 branch skip all personal fields and lets UserService choose a
slot itself. It does not allocate a positive user ID, create a user or
publish a login. The correspondence between this InitVal and an actual
retail uncreated *current* slot remains unmeasured.

**ASSUMED:** initial fallback for untouched login_flag=0, last-login
order=0, user_status=2 and created_version=-1 may be adopted as explicitly
labelled fresh current baselines. It is not a claim that step 1 measured
currents. For name/passcode/account fields and marker-valued auto-login,
do not invent empty/zero current data; make it available only after an
approved baseline or an original userspace write. Writes can prepare
fields before the writer's final positive user_id publication. An unknown
field, invalid slot/category, type mismatch or unavailable baseline keeps
an explicit documented error; no fallback searches another user's slot.

## What ShellUI and LoginMgr consume next

**READ:** [s27-after-eula.md](s27-after-eula.md) sources CreateUser method
`0x30002` and A MethodDef 52768, `LoginMgr.CreateUserJob::Run`, at
A+`0x7d14b0`. It stores the actual service result and output user ID at
`0x7d1694/0x7d169f`; its Finish method forwards those fields. MethodDef
52880, `EULAScene::OnCreateUserFinished`, at A+`0x7d5f70`, tests the signed
service result and stores the returned user ID at `0x7d5fb6` only on its
success branch. Registry reads succeeding alone do not satisfy that test.

**READ:** native ShellUI I+`0x18b166` calls
`sceUserServiceGetRegisteredUserIdList`, I+`0x18b355` calls GetUserName,
and I+`0x18ac0e/0x18afed` call GetUserStatus. These are concrete list/name/
status consumers for the original service's current state, not evidence
of which one executes immediately after a particular first-boot frame.
U's corresponding exports include GetRegisteredUserIdList at `0x2ce0`
and GetUserName at `0x44f0`. The slot current loader described above is
the registry side of reconstructing the service's cached field data.

**READ:** [s27-setup.md](s27-setup.md#first-user-login-is-a-service-operation)
sources a separate ShellUI path: GetLoginUserIdList at I+`0x174330`,
Login with the selected user and enumerated Mbus device at `0x17464b`,
then GetUserColor at `0x17467e`. Login uses UserService method `0x30000`;
U+`0x2c00` reads synchronized login lists and fills unused entries with
the invalid sentinel. C+`0x5e0fb7` calls `sceMbusUserLogin` and C+`0x5e11b6`
binds a device. These service lists/events remain owned by original
userspace; writing a registry login_flag is not permission for the kernel
to fabricate those lists, responses, bindings or notifications.

**ASSUMED (acceptance):** after a reviewed implementation, check an empty
domain first, then actual original CreateUser, its positive output ID,
the writer's current name/state and immutable InitVals, service registered
lists/status/name, and the original login/device/event flow. Exercise all
16 slots, other/nested jail trees, copy faults and concurrent snapshots,
plus restart within the same domain and loss on domain recreation. Use
synthetic VM users only; no current-value console survey is authorized.
The next live screen and first failing call remain observations to obtain,
not outcomes supplied by this design.

## Prepared experiment and handoff

**READ:** [`s27_regmgr_user_template.c`](../../tests/experiments/s27_regmgr_user_template.c)
uses the 215-field main list, explicit parental tail, measured control and
five slot-16 checks: **222 keys**, **888 possible calls**, **225 numbered
records**. The [runbook](../../tests/experiments/s27_regmgr_user_template.md)
defines every column, guard bit, redaction and completeness check. Missing
middle records remain detectable even when the final count survives.

**MEASURED (RETAIL, supervisor follow-up):** the template probe subsequently
ran twice with identical output, sequences 1..225 complete, 888 calls and
zero skips, committed as `s27_regmgr_user_template.expected` in `74c13d6`.
No setter behavior is measured. The old [home note](s27-home.md#missing-user-template-fact)
predates step 1; its unavailable user_id initial fact is superseded only
for the measured InitVal path, not for retail current-slot semantics.
The copy of that note at this branch base has no home6 section.

**MEASURED (HOST, step 2):** the new probe compiles with the host's
`-Wall -Wextra -Werror`; the full host links and creates `eboot.bin` with
`PS4_BUILD_PKG=OFF`. The freestanding runtime/payload also compiles and
links, entry point 0, no relocations, zero writable data. Only
`ps4abi_main` is externally defined by the experiment object. Artifacts
and host build logs are under `/private/tmp/s27-user/`; no PKG signing or
console execution was attempted in step 2.

**MEASURED (HOST, step 2):**
`python3 tests/experiments/host/test_s27_regmgr_user_template.py` passes
9 local tests. A temporary copy substitutes only the raw syscall helper;
the actual probe logic and ps4abi formatter run with local doubles. The
checks cover sequence/count/size bounds, byte-data redaction, damaged
value/result guards, string padding and missing terminators, unresolved
getters, library errors, raw errno with unchanged result sentinels, an
absent errno accessor and exact zero/marker classification. They never
execute PS4 syscalls or firmware. All 215 main triples and the tail/spot
types and sizes were independently checked against R's metadata, and all
six source SHA-256 identities above verified locally. All three committed
step-1 files remain byte-for-byte unchanged.

**READ (step-2 tracking):** `bd prime`, `bd show op-hdt.10` and
`bd update op-hdt.10 --claim` cannot access the shared Dolt database/gate
locks (`openat LOCK: operation not permitted`). No bead status, closure,
commit or remote sync is performed. Listings and generated metadata stay
outside the repository under `/private/tmp/s27-user/`.

## Step 3 — implemented volatile USER registry

**MEASURED (RETAIL):** the committed full-template fixture admits all
216 slot-1 fields: 182 integers, 26 strings and 8 binaries. All four calls
per key succeed, have intact guards and agree across paths/sentinels,
including full capacities. Among byte templates, 24 strings and all eight
binaries are **entirely zero**; two strings are **exact padded markers**.
**OPEN unclassified byte templates: none in this capture.** No nonzero
unclassified contents were guessed or reconstructed from equality alone.

**READ (implemented policy):**
[`regmgr.toml`](../../runtime/policies/regmgr.toml) adds 216 canonical rows,
each with `slots = 16`, explicit `current`, separate `current_source` and
`fixture = "tests/experiments/s27_regmgr_user_template.expected#seq=N"`.
The existing [compiler](../../tools/contracts/regmgr.py) expands these to
3456 exact USER IDs, retaining the original 676 policies: **4132 entries**.
This supersedes the step-2 suggestion to normalize IDs inside the kernel.
The kernel retains its binary search over an explicit generated table;
gaps, category IDs and slot 17 never become keys through range matching.

**READ:** compiler bounds are now **8192 expanded keys**, **1024 bytes per
value**, and **65,536 USER overlay bytes**. Expansion accepts only 16 slots
from a canonical non-category `0x0780xxxx` field and rejects overlapping
expanded IDs, missing current provenance/fixture, unsupported slot counts
and storage overflow. The generated header includes each fixture anchor,
the current assumption, and a bounded USER byte offset. Identical immutable
byte arrays remain deduplicated. It was generated using
`python3 tools/contracts/regmgr.py gen`, the same compiler used by
`contracts.py gen/check`; no other default catalog was introduced.

**ASSUMED (approved fresh-current policy):** non-marker templates supply
fresh current baselines, including user_id=-1, login_flag=0, user_status=2,
last-login order=0, created_version=-1 and the measured empty name. This
is explicitly separate from the retail InitVal measurement. Untouched
slot IDs therefore read as -1 successfully and trigger the original
current loader's signed <=0 early return. No positive user ID, user,
service response, login event or controller binding is synthesized.

**READ:** five canonical marker-valued fields (80 expanded entries) have
`current = "unavailable"`, emitted as a NULL baseline pointer:

| Field | Canonical ID | MEASURED fixture sequence |
| --- | --- | --- |
| auto_login | `0x07800400` | 7 |
| account_remarks | `0x07804000` | 15 |
| NP_fake_plus | `0x0780b001` | 37 |
| NP_is_quick_signup | `0x0780b002` | 42 |
| NP_psnpw_for_debug | `0x0780b005` | 43 |

**ASSUMED (approved behavior):** their ordinary getter returns
`SCE_REGMGR_PRM_REGID` without touching its value buffer until original
userspace writes that key. Their InitVal getter always returns the exact
measured marker. Availability of a current is never inferred from the
initial marker, and it is never silently substituted with zero. The
original non-USER marker policies keep their previous behavior.

**READ (implemented overlay):**
[`sce_regmgr.c`](../../kernel/sys/compat/sce/sce_regmgr.c) retains the
existing jail-tree OSD/refcount ownership and the seven original writable
settings, and additionally admits typed USER ops **1/3/5** over the exact
generated membership. The single domain contains **63,548 data bytes**
(63,520 USER plus 28 legacy), a **517-byte presence bitmap** indexed by
policy entry, mutex and references. A real pinned FreeBSD compile reports
**64,104 bytes per domain**; a compile-time assertion caps it at 68 KiB.
No allocation depends on caller IDs, supplied lengths, record values or
the number of rewrites. Existing-domain lookup takes a reference before
unlocking and avoids speculative allocation on every read/write.

**READ:** ordinary ops 2/4/6 snapshot a present current under the domain
mutex, otherwise use an available baseline; ops 7/8/9 always select the
immutable bytes. Whole-field snapshots are copied to userspace outside
the mutex. Writes snapshot all input outside locks and publish an entire
field/presence bit only after successful final result copyout, under the
same mutex. Input and final-result faults preserve prior state, including
partial copy faults. Input/result aliasing cannot replace the captured
input with the success word. No user pointer is retained. Snapshots and
setter scratch buffers are bounded to 1024 bytes; the syscall reference
pins a domain during an unlocked setter result copy, even after OSD detach.

**ASSUMED (setter details, not console measurements):** integers and
binaries require exact declared length. Strings accept 1..capacity input
bytes, require a NUL within that input, and store bytes through NUL with
the remaining declared capacity zeroed. No NUL returns PARAM, bad size
returns PRM_SIZE, and faults return COPYIN/COPYOUT or native EFAULT on the
result channel. Unknown keys return PRM_REGID, wrong types PRM_TYPE, and
known non-allowlisted setters NOTSUPPORTED. Getter integer length behavior
remains the earlier measured rule and is not reused for setter admission.
The current-field write admission/error policy is not a measured retail ACL.

**READ (remaining boundaries):** ResetVal/op `0x0b` remains explicitly
unsupported, as do setters of the global counters `0x07020000`,
`0x07050000`, `0x07060000`; their previous errors are retained. The sourced
bulk writer's binary keys are admitted. Neither successful typed registry
tests nor the read-only measurement establishes that a particular native
flush tolerates every remaining error. Marker-current admission above,
category reset semantics, global counter writes and persistence remain
separate live/evidence boundaries; no reset success is fabricated here.

## Step-3 host, build and guest validation

**MEASURED (HOST):**
`PYTHONPATH=tests/orbis python3 -m unittest tests.orbis.test_sce_regmgr
tools.contracts.test_regmgr tests.orbis.test_title
tests.orbis.test_service_syscalls -v` passes **50 tests**. New cases cover
synthetic creation/readback in two slots, untouched slots, all 16 slots,
shared/nested versus independent jail trees, bounded replacement, immutable
InitVals, unavailable marker currents, string/binary sizes and rollback,
partial input/result faults, aliased result/input, 841-byte concurrent
whole-string snapshots and domain teardown during a pending string write.
Checked doubles forbid allocations and user copies under mutexes and
require all domain/reservation allocations to be released. Two USER
regressions fail on the committed pre-change handler with SetStr
NOTSUPPORTED and pass with the implementation.

**MEASURED (HOST):** compiler regressions compare every expanded USER
initial and fixture anchor with the numbered committed retail record and
reject expansion overlaps, excessive keys/storage and bad provenance.
The production handler plus the shared two-slot guest acceptance cases
also pass a standalone **ASan/UBSan** replay. These simulate registry
state transitions; they do not call original UserService or establish a
successful real CreateUser/login operation.

**READ (updated VM fixtures):** the raw `regmgr` image and original-library
`regmgr_library` title now snapshot all available mutable currents before
checking policy, account for unavailable baselines without overwriting
output guards, and exercise int/string/binary state in two synthetic slots.
They restore each touched current (user_id last), including on check
failure. Only fields with available prior currents are mutated, so the
fixture does not turn an unavailable marker current into an available one.
Restoration preserves observable current bytes; it does not clear the
internal written bit of a formerly baseline-backed field. Unknown USER
fields remain errors. The title gate requires the expanded policy count
and the new `users 2` field, rejecting the former summary and incomplete or
duplicated success records:

```text
<118>sce.regpolicy_summary completed 8264 edges 8 overlay 7 users 2 failures 0 ok 1
```

**MEASURED (HOST/BUILD):** all 66 module sources compile/link; RegMgr also
compiles with INVARIANTS, INVARIANT_SUPPORT and WITNESS. CTF conversion and
merge pass. `contracts.py check` passes (365 syscalls, 43 structs), as does
`git diff --check`. The raw guest image builds/links and the complete title
host with `REGMGR_POLICY_GUEST=ON` creates `eboot.bin` (`PS4_BUILD_PKG=OFF`).
No guest fixture, S24 or console experiment was executed by this worker.

**READ (artifacts):** reproduction scripts, compile/CTF commands, record
layouts, before/after host results, sanitizer replay, module, guest image
and host outputs are under `/private/tmp/s27-user-impl/`. Module:
`module/orbis.ko`, SHA-256
`86b6183b983c84995b6f8394ca538fabd450a7a207f1a6c1e1b7275ba4cea887`.
Only existing build headers/tools were read; protected inputs and the
FreeBSD checkout were not edited. No beads command, commit, merge or push
is part of step 3.

## Supervisor's next live S24 checks

**READ:** U+`0x4890` (`sceUserServiceGetLoginFlag`) selects field **6**;
U+`0x4900` (`GetUserStatus`) selects field **0x82b**. These match the
registry loader's login_flag/user_status selectors. A's MethodDefs
1070/1072, `LoginMgrUtilInternal.GetLoginFlag/GetUserStatus`, resolve through
the AOT table to A+`0x1fff0/0x200b0`; both initialize local outputs to zero
before forwarding the call. A zero output alone therefore proves neither
query success nor a valid user.

**ASSUMED (acceptance procedure, supervisor only):**

1. Start with fresh run storage and this module; retain the trace and
   method-result channels. For each uncreated slot, require ordinary
   user_id reads succeed with -1, then observe original CreateUser choose
   a slot and publish its own positive user ID. Join that ID to its slot
   rather than using the host UID or assuming slot 1.
2. Follow that user's name, login_flag and user_status writes/reads through
   the original service. Require GetLoginFlag and GetUserStatus return
   successful service results with valid outputs for the selected positive
   ID; distinguish library return, IPMI transport and method status. Their
   outputs must match the original service's current state, not a forced
   template 0/2 or an invented success bit. Check for any remaining
   `0x800d0203` and identify its exact key/operation and whether it was an
   intentionally unavailable marker current queried before being written.
3. Record the actual `LoginMgr SelectUser` entry, selected ID, completion
   and first error. Require it selects the same original created user,
   receives the real flag/status answers and proceeds to the original
   login flow. A CreateUserJob completion Boolean alone is insufficient.
4. Check original UserService login/list callbacks and Mbus user/device
   routing, then observe ShellUI after login: visible home/TopMenu, input
   response and continued survival. Record the resulting frame and first
   subsequent native failure if it remains on the background. A successful
   registry write is not visual or login acceptance. If the next boundary
   is ResetVal, global counters, a marker current or a service domain error,
   preserve that failure rather than returning fabricated success.

## Proposed chapter 08 amendment (supervisor only)

> RegMgr now supplies the console-measured 11.00 USER template InitVals
> for 216 typed fields across 16 bounded slots. The policy compiler expands
> fixture-anchored canonical rows into exact IDs and rejects category/gap
> aliases and excessive key/storage counts. Intermediate-slot reuse and
> fresh current baselines remain explicit compatibility assumptions.
> One volatile OSD domain per Sony jail tree holds bounded integer, string
> and binary current values, shared with nested sandboxes and isolated
> from other trees. Reads snapshot current fields; InitVals remain immutable.
> Setter input/result faults cannot publish state and copies occur outside
> mutexes. Untouched user_id is -1; marker-valued currents remain unavailable
> until written. Original UserService creates users, chooses IDs and manages
> login, lists, callbacks and device routing. Persistence is separate work;
> native reset/counter/error boundaries and actual post-login ShellUI
> acceptance remain subject to live evidence.
