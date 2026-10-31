# S28: launch reservation and app-state notifications

2026-10-31, branch `s28/title`. Scope: SysCore createApp / App setup and
processSpawn for app kind 0, after created budgets. No firmware launch, S24,
retail kernel inspection, architecture/ADR edit, commit or push was performed.
Only userspace evidence was read. Sony bytes and disassembly remain outside
the repository.

**READ** denotes userspace control flow, **MEASURED** an identified run,
**INFERENCE** a conclusion from callers, **ASSUMED** local compatibility policy.
Input: private `/Volumes/Dane/orbkit-dev/private/wf-title2/research.json`,
especially its spawn topic and later verifier corrections (later wins), and
the userspace extracts alongside it. Addresses below are module virtual
offsets, not file offsets. The syscall-number anchors remain pinned orbdata
facts in `contracts/orbis/syscalls.toml`; both new contracts are **partial**.

## 675: what the caller establishes

| Source (PS4 11.00) | READ behavior |
| --- | --- |
| ShellCore +0x2e43e4..+0x2e4454, +0x2e5826..+0x2e584b | Reads `SELF_2MIB_PAGE_AMOUNT`, default 0, into a 32-bit app-info field. |
| ShellCore +0x324640..+0x324647, +0x324d5a..+0x324d84 | Copies a 32-bit quantity to the 64-bit spawn field, without scaling there; its diagnostic names it `app_param.self_2mib_page_amount`. |
| SysCore +0x1f4f6, +0x1f5bb..+0x1f5ef | App kind 0 reads the 64-bit amount at appParam+0x538; unsigned values above 0x1be00000 fail with 0x80aa0025 before 675. |
| SysCore +0x1f6dc..+0x1f720 | Mode = bits 15..16 of appParam+0x4c4. Mode 0/1 and nonzero amount fail with 0x80aa0024 without a syscall. Otherwise calls 675(amount, mode), including zero in every mode. |
| SysCore +0x1f725..+0x1f763 | Any nonzero result logs and returns 0x80aa0024. Success continues App setup, before rfork and the child's budget join. |
| libkernel_sys +0x15990..+0x159b2, stub +0x3140 | Passes the arguments to syscall 0x2a3, with no zero shortcut, output pointer, handle or retry. Errno becomes `0x80020000 | errno`. |
| SysCore +0x21068..+0x210f7 | The development-mode LoadExec warning explicitly identifies the newly launched process as not using 2 MiB pages when the stored amount at App+0x618 (appParam+0x538) is zero; this also requires kind 0 and SDK >= 0x05500000. |

The quantity is a requested amount of memory for SELF 2 MiB pages, rather than
an allocation address or returned page count. **INFERENCE:** the amount is in
bytes: the caller ceiling is 446 MiB (223 large pages), and it passes the
quantity unchanged. No rounding, alignment contract or named meanings for
the four modes were recovered. The READ distinction is only that modes 2/3
allow a nonzero request to reach the kernel, whereas modes 0/1 do not.

**INFERENCE:** the intended beneficiary is the subsequently exec'd game
image, not a mapping in SysCore. The SELF parameter, call-before-spawn and
LoadExec warning support that conclusion. SysCore has one direct reservation
call site, ShellCore imports neither this API nor 648, and ShellCore's text
has no syscall instructions. No later caller consumes a reservation token:
there is none in the interface. The child joins its target budget only at
+0x17bed, after 675 has run in SysCore's system budget. Charging physical
pages to the caller's system budget would therefore require an additional,
as-yet-unsourced transfer/association rule.

The userspace evidence does **not** establish which kernel loader/mapping
operation consumes the pages, physical contiguity guarantees, whether the
pool is shared across apps, or its release/transfer rules. In particular it
does not connect 675 to `/dev/dmem`, flexible mmap, or the blockpool API.
These are unresolved semantics, not READ facts about a retail kernel. A
successful nonzero implementation would need real backing available to the
later game mappings, correct charging and release, and sourced mode behavior;
an accounting counter alone would not supply that contract.

### Implemented subset and lifetime

**ASSUMED supported bound: zero bytes per process and per budget.** 675 accepts
mode 0..3 and amount 0, returns 0 and records only the last zero mode and a
seen bit in the caller's `sce_proc`. No pages, mappings, allocation handle,
budget reference, quota or global reservation object are created. The empty
reservation cannot leak across process exit, exec, fork, budget deletion/id
reuse or jail teardown. Repeated calls replace the diagnostic record rather
than accumulating anything. There is no claim that 675(0) releases a nonzero
retail reservation: this implementation can never create one.

Nonzero amounts, including 1, 2 MiB, the caller ceiling, values above it and
UINT64_MAX, return **EOPNOTSUPP (45)** without changing the record. The wrapper
returns 0x8002002d, which SysCore's checked-result branch handles by failing
createApp with 0x80aa0024. This is a supported refusal, not fictitious
reservation success. Unknown modes return EINVAL before the permission check.
Only a non-title process with effective type 2 may use the supported subset;
other callers get EPERM. Permissions, errors and validation precedence are
ASSUMED. The supplied title has amount 0 (user-provided fact), so it uses the
supported path.

## 648: wrapper and complete SysCore/ShellCore caller inventory

**READ:** libkernel_sys +0x1ee90..+0x1eeb8 validates the unsigned range 1..8
(rejects every other value with 0x80020016), calls stub +0x2de0 / syscall
0x288 with the state, returns 0 on raw success, and converts errno on failure.
There is no PID, budget argument, output pointer, getter or retry.

| State(s) | SysCore call sites and meaning established by context |
| --- | --- |
| 1 | App setup +0x1f786, immediately after 650(app budget) returns type 0. Result ignored. Ordinary game launch notification. |
| 2 | Spawn failure +0x1f9e9, failed state-7 rollback +0x1fa23, last-process termination +0x20a7e. Result ignored. Ordinary game launch ends or is cancelled. |
| 7 | +0x1f7b1 after a second type-0 check, appParam+0x4c5 bit 0x40 and the Neo-mode local flag. Negative result rolls back with 2 and fails createApp. This is a separate Neo-associated condition; a more specific hardware meaning is unknown. |
| 3 / 5 | Debugger spawn +0x2e49d, selected by appType 0 / 1 respectively. The result is asserted. |
| 4 then 8 / 6 | Debugger budget teardown +0x2ef05 then +0x2ef43 for budget type 0 / just +0x2ef43 for type 1. Results asserted. DeleteBudget itself is at +0x2eeae, **before** these notifications. |
| 4 then 8 | Debugger failure paths: +0x2ebd8 then +0x2ed07; +0x2ec3f then +0x2ec6e; +0x2ecae then +0x2ecdd. Results asserted. |
| 6 | Corresponding type-1 debugger failures +0x2ed07, +0x2ed6a, +0x2ed84. Results asserted. |
| 3, 4 then 8, 5, 6 | Shared helper +0x13cb0..+0x13d05, reached through +0xab71. Dispatch table +0x95db0 maps inputs 0,1,2,3 to those four sequences. Direct call/tail sites +0x13cd7/+0x13cef/+0x13cfa/+0x13d05; state 3 uses the default edi then the common tail. A failed 4 skips 8. |

The import at SysCore PLT +0x910b0 is the endpoint for all these direct calls
and tails. ShellCore's import table contains neither NID `2z1Tkrqh8jE` nor
`VjWR6g9qL2k`; there are no direct ShellCore calls to either notification API.
LNC supplies the budget/app parameters over its existing SysCore path.

**Correction:** 650 returns a process type, not a status. Its zero means game.
The Neo flag derives from process_monitor.m_currentMode 1/2; the existing
home2e run measured mode 0, so it did not exercise 648(7). That measurement
does not justify rejecting 7 in this implementation.

### Recorded state, readers and policy limits

**ASSUMED:** 648 uses the same non-title/type-2 permission rule as 675.
Observed callers are system managers; their precise retail authorization is
not exposed by the wrapper. Every raw unknown state returns EINVAL, including
zero, negatives and values above 8. A refused call changes no record.

Each caller image has a fixed `sce_launch_record`, protected by `sp->lock`:
last accepted state and four active bits, for pairs (1,2), (3,4), (5,6), (7,8).
Odd states set their bit, even states clear it; repeats and unmatched clears
succeed. Independent pairs avoid losing state 1 when state 7 arrives.
Pair interpretation and storage are ASSUMED, consistent with the READ call
sequences; no undocumented transition graph or app-count limit is imposed.
There are no unbounded event lists, counters or allocations. A fresh fork,
including RFMEM, and exec start empty; image release frees the record. These
lifecycle choices are ASSUMED and tested through production fork/exec code.

Neither userspace module reads a kernel copy of these notification states
back through this interface. Their own App/LNC state machines are not proof
of kernel storage. No retail getter, record layout, scheduler/power consumer
or hardware effect was established by this READ. Consequently this change
provides an internal record only; it invents no getter, sysctl, AppInfo field,
global power-mode transition or title-control operation. The internal fields
are inspected by host tests, not exposed as a claimed Sony ABI. Notifications
belong to the caller (SysCore), not the budget it describes: budget deletion
does not erase them, which also permits the READ delete-then-notify sequence.

Both syscalls validate/mutate under the process sx, with permission rechecked
there. No user copies or memory allocation occur. Refusals produce at most
one diagnostic per image for each of five classes (unknown state, denied
state, unknown mode, denied reserve, unsupported nonzero reserve), outside
the sx. Native FreeBSD syscall tables remain unchanged.

## Remaining launch calls, in caller order

The spine examined is createApp +0x19a00 onward -> App setup +0x1f3b0 ->
process wrapper +0x14730 -> processSpawn +0x16af0 / child +0x17a30.
After 675 and 648, the following gaps remain. Parent and child run concurrently
after rfork, so their rows are ordered within each branch, not a fabricated
total execution order.

| Phase | READ call, module + offset | Current missing behavior / handling |
| --- | --- | --- |
| Spawn parent, before rfork | SysCore +0x16c54, 647 GetCompiledSdkVersionByPath | Syscall remains nosys. Failure prints and continues (+0x16c68..+0x16c83); successful answers would enable the SDK compatibility check. |
| Spawn child, after sandbox work / 571 and before semaphore+exec | SysCore +0x17ba2, 101 ptrace(PT_TRACE_ME), conditional child debug flag +0x20 | Syscall remains nosys. Return ignored. This is conditional debugging, not a mandatory plain gd launch call. |
| Spawn parent, after SetAppInfo | SysCore +0x172ea, alternate process-add path +0x175e4; libkernel_sys +0x1ed80..+0x1edff | 202 sysctl write `{1,14,45,pid}`, 72-byte coredump AppInfo. The adapter has no Sony coredump-info handler (its supported AppInfo and compiled-SDK handlers are different MIBs). Failure only prints. Existing home2e evidence reports EPERM. Syscall 202 itself is implemented; this MIB's behavior is the gap. |

**No additional missing ioctl was established on this plain kind-0 spawn
path.** In particular, the conditional child `/dev` ioctl at +0x17d9a and
the same-command sites +0x17e5a/+0x17f1e/+0x17fad/+0x18035/+0x180bd/
+0x18145/+0x181ec/+0x182c8/+0x18367/+0x18406/+0x184bc/+0x18584 are
0x80ec4402, native FreeBSD DEVFSIO_RAPPLY with its 236-byte devfs_rule, not
a missing Sony driver request. Child +0x17b68..+0x17b84 skips them for
sandbox types 0,1,4 (including app kind 0 here); if reached, permission or
rule-application failures remain possible and are not an absent interface.
Reference: pinned FreeBSD `sys/fs/devfs/devfs.h` and `devfs_vnops.c`.

GetCompiledSdkVersionByPid after exec at +0x177e2 is a supported 202 query,
not another 647 call. 607 auth-info, 600/602 sandbox identity, chroot/chdir,
deci opens, 603 rdup, 585, 571, 610/570, cpuset/affinity, osem and execve
already have implementations. 570/cpuset failures skip affinity silently;
488 failure logs; 571 failure aborts. The ExpandCpuSetMode per-PID sequence
+0x2f5bd/+0x2f5cc/+0x2f60b/+0x2f636/+0x2f64c uses existing 486/484/485/
488/485, though the previous home2e run did not exercise a nonempty PID list.
Neo AvSetting IPC and upstream ShellCore hardware-clock ioctls are separate
conditional/service paths; their success is not established by this fixture.

After launch, **652 terminate_process and 37 kill remain missing**, outside
the createApp/processSpawn sequence. Examples: SysCore 652 calls +0x3563a,
+0x359c9, +0x35b6f, +0x36ac2, +0x37159, +0x38b57; ShellCore imports 37
at PLT +0xe1f8e0. Existing home2e evidence shows failed termination leaving
an instance alive. SysCore's duplicate-title assert at +0x19b84..+0x19bdc
therefore remains a relaunch hazard. This change implements none of those
gaps, nor nonzero 675 reservations or unknown kernel consumers of 648.

## Validation and handoff

56 targeted host tests passed: launch/budget production code under ASan/UBSan,
real FreeBSD headers with module warnings and WITNESS/INVARIANTS, budget policy,
fork, exec/emuldata, named objects, authinfo and libkernel selection. Launch
checks include all states/modes, repeats and independent pairs, permissions,
large/overflow-sized refusal inputs, bounded diagnostics, pthread races,
per-process isolation, created-budget deletion/reuse, and no allocation or
budget-reference growth. Production fork/exec harnesses seed nonempty launch
records and verify fresh records, including shared-VM fork.

The authored 8-vCPU guest ran the new module with no Sony runtime. Its 18
`ok` lines cover the create/Neo/rollback/teardown sequence, zero modes,
nonzero errors, unknown states/modes, created game/system budget members,
manager survival after budget deletion, title refusal and native isolation
inside/outside the jail. All four exit statuses were zero; `launch_guest.ok`
accepted the complete result. The oracle rejects missing checks/statuses,
failures and timeouts, and syscall/image selectors choose the launch group.
This is not evidence that original createApp now completes.

`contracts.py check` passed (365 syscalls, 43 structs). Generated master,
prototypes, dispatch, names and systrace arguments are synchronized; shell
syntax for the guest command and `git diff --check` passed.

All 67 module sources compiled and linked to
`/private/tmp/s28-launch-build/module/orbis.ko` (6,570,152 bytes), SHA-256
`4fc508a46091946e43c9313bc3314f0b0ac1dbede26c8d3512e14cfc812ff662`.
Commands, `module-build.log`, `host-tests.log`, `guest-test.log`,
`guest-console.log`, and `guest-results.log` are in
`/private/tmp/s28-launch-build/`.

Beads create failed: shared database outside writable roots,
`openat LOCK: operation not permitted`; no bead was closed or synced.

Proposed supervisor amendment: chapter 03/05 may record the partial zero-only
675 contract, explicit nonzero refusal, and bounded system-caller 648 records.
Retail reservation backing/association and notification consumers remain
unknown. This is proposal text only; no architecture or ADR file was edited.

## Development launch requester

2026-10-31, `op-hdt.26`, ADR-014 amendment of the same date. Implementation:
`tests/titles/lnc_kick/`; integration: `tests/orbis/syscore_explore.py` and
`syscore_guest.sh`. This is a development request to original LNC, not a
replacement launcher. Only the requester is directly executed in `sony`,
using the T1 `title_guest.py` jexec mechanism. The target's LNC/SysCore
budgets, sandbox and exec remain the firmware path. Home-tile launch by pad
still owns T3 acceptance. No S24/firmware run was performed for this change.

### READ API and parameters

Only these PS4 11.00 userspace files under
`~/ps4-abi-store/ps4/firmware/11.00` were used; no retail kernel was read.
The offsets are module virtual offsets. Private analysis artifacts remain
outside the repository in `/private/tmp/s28-lnc-kick/research/`.

| READ source | Established behavior |
| --- | --- |
| `system/common/lib/libSceSystemService.sprx` export `+nRJUD-7qCk#m#A`, +0x58b0..+0x58c0 | `libSceLncUtil` is an export library in this module, not another module file. Launch takes three arguments: title string, NULL-terminated argument vector or NULL, parameter pointer. The wrapper supplies the client object. |
| Same module +0x6810..+0x6888, +0x69df..+0x6a4e | Validates a nine-character title, requires a non-NULL parameter block and initialized client; allows NULL argv. Makes the existing IPC call and waits for its result. |
| Same module +0xc130..+0xc1b9 | Serializes launch method 0x30000; the parameter buffer length is exactly 0x18 bytes. |
| `system_ex/app/NPXS20001/eboot.bin` +0x33f0..+0x3409, constant at +0x7ff150 | ShellUI's `LncProxy::LaunchAppParamInit` writes size 24, userId -1, appAttr 0, enableCrashReport 1, then zeroes the eight-byte tail. The native binding table at +0xaf0670 names this initializer; +0xaf06c0 binds `sceLncUtilLaunchApp`. |
| `system_ex/app/NPXS20001/psm/Application/platform.dll.sprx`, embedded managed metadata TypeDef 378 `LaunchAppParam`, fields 1756..1760 | Names/types are `size` (u32), `userId` (i32), `appAttr` (i32), `enableCrashReport` (i32), `checkFlag` (enum). TypeDef 375 `Flag` has u64 `value__`, with `None` and the launch/resume/update/VR check flags. |
| `system/vsh/SceShellCore.elf` +0x2fc2b9..+0x2fc2d6, constant +0xf05910; +0x31d36c and +0x31d6be..+0x31d6e3 | LNC's own default matches ShellUI's initializer. App init consumes userId at +4, checkFlag at +0x10 and appAttr at +8. |

The helper's local declaration is a checked 24-byte ABI layout; the
installed SDK's `LncAppParam` instead aligns its u64 `crash_report` field to
+0x10 and has size 32. That SDK declaration is not used. The runtime resolver
(corrected after kick1, below) loads original SystemService through Sysmodule and obtains
`int32_t sceLncUtilLaunchApp(const char *title, const char *const *argv,
const struct launch_param *param)` by name. A nonnegative result is retained
as success, including a nonzero app ID; a negative result is logged intact
and returns helper status 5. It calls once and exits via libkernel `_exit`.

Parameters for TMPS10070 (or the configured title):

| Offset | Field | Value |
| --- | --- | --- |
| +0x00 | size | 24 |
| +0x04 | userId | `sceUserServiceGetForegroundUser`, falling back to `sceUserServiceGetInitialUser`; fail if neither supplies a nonnegative user |
| +0x08 | appAttr | 0 |
| +0x0c | enableCrashReport | 1 |
| +0x10 | checkFlag | 0 (`None`) |

UserService is initialized at normal priority first. The foreground-first
selection is the development requester's policy for an independently
executed process; no user ID is hard-coded. App attributes and check flags
retain ShellUI's normal defaults: no special boot option or skipped checks.
There is no additional boot-mode argument in this three-argument API. argv
is NULL. The nine-character title comes from `/lnc_kick/title_id` next to
the image, with `TMPS10070` as the compile-time fallback only when the file
does not exist. No title argv is required for configuration.

Source SHA-256 values (provenance only; no firmware bytes/disassembly added):

| File above | SHA-256 |
| --- | --- |
| libSceSystemService.sprx | `54fac564c42cc1aba3b2ff581f95bd6edd40be8e7f7eb9dac9c920674a37e6eb` |
| NPXS20001/eboot.bin | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |
| platform.dll.sprx | `188628d0dacd52f670ccb30b4465e940382f9ae75a5187d7e131e87ff3b83b5f` |
| SceShellCore.elf | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |

### Caller authorization and development profile contract

**READ:** ShellCore `begin_launchApp` +0x334fe0 onward gets the session PID.
For the ordinary title branch, +0x335292..+0x3352f0 requires
`isSystemProcess(session)` and refuses with 0x8094000f otherwise. The
alternate branch +0x3352f5..+0x33532c accepts system, nongame or SPwebcore;
the helper need not rely on those alternatives. The system predicate at
+0x681360..+0x6813dd calls `get_authinfo(pid, info)` (import NID
`igMefp4SAv0`, PLT +0xe21430), then checks bit 62 of the first capability
word at authinfo+8. Callers require predicate result exactly 1, so an error
from get_authinfo cannot grant permission. This predicate does not require
a particular authid or ptype. The unlisted title profile has bit 61, not 62,
and would be refused.

**ASSUMED development contract, not a retail identity:**
`runtime/policies/authinfo.toml` adds only exact backing image path
`/lnc_kick/eboot.bin`: authid 0, caps `[1<<62, 0, 0, 0]`, attrs all zero,
ptype 2, proc_type_flags 0. The one nonzero capability is justified by the
READ predicate above; ptype 2 is our development system classification, not
a measured retail requirement. No retail identity is copied. Listing the
image also selects the existing system libkernel policy. The generated
`sce_authinfo_policy.h` includes this entry. The firmware image itself and
all other unlisted paths, including TMPS10070, retain the title default.

`tools/contracts/test_authinfo.py` pins those words, the ASSUMED provenance
and path scope. `tests/orbis/test_sce_authinfo.py` executes production authinfo
code with this policy through a jail/nullfs backing vnode, verifies 587,
610 and 612, then executes the target and lookalike paths and checks that
the development profile is cleared. This contract does not assert that the
firmware's complete launch succeeds with the profile; that requires a run.

### Harness and validation

`--launch-title TITLE_ID --launch-at SECONDS` is opt-in, mini-only, at
absolute monotonic guest uptime (0..86400). The helper comes from
`--lnc-kick PATH` or `OP_LNC_KICK`. Its snapshot and title config are copied
to the private guest ISO. At activation the guest requires an installed
eboot under `/system_ex/app/<ID>` (including `--title-app`) or
`/user/app/<ID>`; original registration is still required. The worker runs
`jexec -d /lnc_kick sony /lnc_kick/eboot.bin`, bounds it at 60 seconds plus
a 2-second kill grace, and cancels/reaps it when observation ends. An
already-passed deadline requests immediately with the sampled clock logged.
The existing `--wait` window is unchanged and must include the request.
Defaults execute no requester and stage none of its inputs.

Every helper milestone goes to `sceKernelDebugOutText` with prefix
`LNCKICK` and to redirected stdout, including module load, symbol resolution,
config reads, user lookup, each parameter, call, full hexadecimal return
and exit. `runs/<label>/lnc_kick.txt` contains those lines and the worker's
exit/completion status, exported before final snapshots and bulk trace.
`lnc-kick-plan.json` retains title, uptime, source path and hash;
`lnc-kick-status.json` retains numeric exit status or null when no completed
call exists. Nonzero exit, missing result, interrupted worker or timeout is
a run failure. File output is limited to 4 MiB per stream. See
[the requester README](../../tests/titles/lnc_kick/README.md) for build and
invocation commands. No module or firmware is loaded by host tests.

Validation on 2026-10-31: 61 syscore harness tests, 35 authinfo generator
checks and 19 production authinfo tests passed. Eighteen ASan/UBSan requester
scenarios cover valid config/short reads/compile-time fallback, malformed,
truncated, oversized, inaccessible and read/close-failing config, module and
resolver errors (including NULL success), UserService failures, foreground
fallback/invalid users, nonzero app IDs, negative launch results, mirrored
logging and the actual startup adapter's exit status. Shell worker doubles
cover monotonic scheduling, late activation, installed-title checks, helper
errors/timeouts, cancellation/reaping and preserved output. These are host
checks, not measurements of a running firmware launch.

The kit build passed `-Wall -Wextra -Werror` and its exact-import/fake-SELF
verification. `contracts.py check` passed (365 syscalls, 43 structs), as did
`sh -n` and `git diff --check`. All 68 module sources compiled and linked
with the existing FreeBSD kernel build flags and headers, without changing
the FreeBSD tree. Artifacts are outside the repository:

| Output | Bytes | SHA-256 |
| --- | --- | --- |
| `/private/tmp/s28-lnc-kick/build/eboot.bin` | 53,056 | `c0ddfb103e9539d21fe54f2f9b4411d9fadea6ecc50d55cfaf624aad9bb735e2` |
| `/private/tmp/s28-lnc-kick/build/lnc_kick.oelf` | 71,040 | `bcceaf504855b0cd1931fa95112dcfcedeed264466495e423496e932763199f1` |
| `/private/tmp/s28-lnc-kick/module/orbis.ko` | 6,715,096 | `5821206a29e4d42897ad8328591f57c92a750ad87185a65ae7ceb0fe90b1c8cc` |

Build commands, `build_module.py`, build logs and test logs are under
`/private/tmp/s28-lnc-kick/`. No S24 or other Sony VM was started, no
architecture/ADR file changed and no commit/push was made. `bd show` and
`bd update op-hdt.26 --claim` failed on the shared database outside writable
roots (`openat LOCK: operation not permitted`); the bead remains unmodified.

## kick1: initializer prerequisites and the shared OPLT signature

2026-10-31 follow-up. **MEASURED** inputs are the existing private
`s28-kick-r1/runs/kick1`, `s27-home2-r4/runs/home2d` and
`s27-home2-r5/runs/home2e` logs under `/Volumes/Dane/orbkit-dev/private/`.
No new S24 or firmware run was made. **READ** sources are original 11.00
userspace modules only. Readers and userspace ELF/disassembly artifacts
remain outside git under `/private/tmp/s28-lnc-kick/research/`.

### Exact path, import and trap target

`kick1/trace.txt:2451569..2451599` records PID 24092 loading SystemService
at 583705 ms and faulting at 583708, before `sceKernelLoadStartModule`
returns. The old requester's load-completion milestone never appears;
the worker records exit 138. It has not resolved or called LaunchApp.

**READ / MEASURED:** SystemService base is **0x800204000**. Image
**+0x30ae0** contains **`/dev/sbl_srv`**, making the pointer 0x800234ae0.
The path trace independently prints it at `trace.txt:2451578`. Helper
+0x282c0..+0x282e9 opens O_RDWR and caches the result at +0x44114.
Failure returns to initialization; later device operations check the cached
descriptor. The missing device is a separate unsupported operation, not
the jump target or evidence that a dummy device repairs LNC.

The failed 591 string at libkernel_sys **+0x3d04d** is `BaOKcng8g88`
(module_start). SystemService has **no export with that NID**, so ESRCH is
expected regardless of the separate question of accepted 591 name forms.
Libkernel_sys +0x2cbbd..+0x2cc89 passes NULL as DT_INIT's third argument
after that failure and still invokes DT_INIT. This is not a wrong
successful dlsym result.

SystemService initializer **+0x40af** calls LNC initialization
+0x5890 -> +0x60f0. At **+0x6199** it calls PLT **+0x3b8**, GOT
**+0x3c510**, JMPREL ordinal **0x30** (48). Its import
`O1lQ2+do5r4#A#B` names module/library **libSceIpmi**, the client Config
constructor (`_ZN4IPMI6Client6ConfigC1Ev`; name cross-check in orbdata's
ps4libdoc). Original Ipmi exports it at **+0x11b0**. The expected address
is Ipmi's load base plus 0x11b0, but this requester has not loaded Ipmi.
`kick1/console.log:5813` names precisely that missing import. The Sony
frame 0x8002080b4 is SystemService initializer return site +0x40b4.

**0x100000015 is OpenProspero code.** `sce_dynlib_plt_setup` allocates our
shared RX dispatcher, normally at 0x100000000. For a compact PLT, an owned
thunk at `obj->plt_thunks + ordinal * 32` carries the object handle and
ordinal, then transfers to the dispatcher. Here those are **handle 3,
ordinal 0x30**, matching fault RSI/RDX. The dispatcher puts our private
**OPLT / 0x4f504c54** operation in EDI and invokes **601** (RAX 0x259).
`sce_dynlib_lazy_miss` deliberately sends SIGBUS/BUS_OBJERR with address
dispatcher+19 and saved syscall-return RIP dispatcher+21. Thus address
0x100000013 and RIP 0x100000015 identify an unresolved-import diagnostic,
not a Sony code pointer, relocation value or TLS address.

### Correct original loading API

**READ:** Sysmodule **+0x5d0** implements
`sceSysmoduleLoadModuleInternal(uint32_t)`. SystemService's row is index
26 at **+0x10e50**, internal ID **0x80000010**. Its dependency array at
**+0x100b4** contains `(26, 8, 6)`; the reverse walk
+0x1130..+0x119a starts **Ipmi -> RegMgr -> SystemService** through +0x1530.
This is original userspace policy. A raw 594 does not perform that
function-only dependency walk merely because DT_NEEDED names the modules.
Making all dynamic loads eager would contradict the existing lazy policy.

The requester now calls this internal loader and checks its result.
Sysmodule **+0x800**, helper **+0x1460**, establishes
`int sceSysmoduleGetModuleHandleInternal(uint32_t, int *)`: zero success,
with the live row's handle copied to the optional output. We use a local
checked declaration because the SDK declares the getter void. A handle
initialized to -1 must become nonnegative before dlsym. There is no second
raw load/start. Original `sceLncUtilLaunchApp`, its 24-byte parameters,
foreground-user policy and single call remain intact.

UserService's row **+0x10e90** has ID **0x80000011**. It is explicitly
loaded through Sysmodule before initialization as well: system-process
startup can suppress ordinary preloading, and linked function imports alone
do not ensure arrival. Entry/return milestones surround both loads. Every
nonzero load/getter status, invalid/untouched handle and failed/NULL symbol
result fails before launch.

No app-only rejection was found on the reached LNC initialization path;
the absent constructor explains this fault. These READ facts justify the
standard Sysmodule route, but do not prove all later initializers or LNC
requests will succeed in the next VM run. An alternative IPC client is not
required for the observed failure. `libSceLncUtil` is an export library of
SystemService, not a separate file to load.

### home2e/home2d: NPXS21000 cleanup, a different import

**MEASURED / READ:** home2e PID **7636**, home2d PID **7722**, is
**NPXS21000 (GLS streaming daemon)**, backing image
`system/vsh/app/NPXS21000/eboot.bin`. Its import metadata and fixed base
0x400000 match the fault; `home2e/terminal.txt:2239..2254` records its
launch. The image contains GLS broadcaster/spectator code and assets.
This is separate from NPXS21006 and ShellUI's older VideoRecording fault.

Its OPLT arguments are **handle 0, ordinal 0x42** (66). Executable
JMPREL[66] targets **+0x214ee0** (live slot 0x614ee0), PLT **+0x178c50**,
and imports `Z5i0--Vqfwg#N#N`: **IPMI Server::EventHandler's base
destructor**, `_ZN4IPMI6Server12EventHandlerD2Ev`. Original Ipmi exports
it at **+0x1370**. `home2e/console.log:2176` and
`home2d/console.log:2170` name this destructor, not kick1's constructor.

Ipmi successfully arrived at **168792 ms** (`home2e/trace.txt:638658`).
The final stack at **196188 ms** (`trace.txt:835098..835118`) is libc
base 0x800090000 plus **+0x8a4b8**, **+0x8a5cc**, then executable
**+0x1346**: `__cxa_finalize` invoking a callback from libc exit after
main returned. The original executable's main at +0xb30 has failure
cleanup through +0x580 before returning (+0xc2d..+0xc43); entry
+0x133f..+0x1346 passes main's result to exit. The uncapped aggregates
record **24 successful 594 calls and 23 successful 595 calls** for this
PID. Repeated stop-name lookups precede the fault, including handle 4 at
194804 ms. **INFERENCE:** this is provider retirement during cleanup:
Ipmi follows the executable/runtime/LibcInternal/Sysmodule/Xml startup
objects, and the repeated load is Sysmodule. The fault is not evidence of
failure to bind Ipmi on its initial arrival. The exact earlier error that
selected main's cleanup branch is not captured by this stack/aggregate.

**Unresolved lifetime contract:** userspace READ does not establish whether
retail retains executable dependency references across these explicit
unloads. Our current 595 restores function slots to diagnostic thunks on
last unload, retains mappings, and refuses unload for live DATA references.
That explains this teardown trap, but the daemon's lifetime problem is
**not repaired** by the requester change. Inventing an Ipmi pin, skipping
finalizers or dispatching into retired providers would hide this unknown.
There is no demonstrated TLS or repeated-relocation defect to patch.

The kernel diagnostic now preserves `dynlib lazy-miss` and adds bounded
`dynlib lazy-context` information in the same once-per-slot log operation:
importer module, handle, ordinal, PID and provider state (`absent`, `active`,
`retired`, `unrelocated`). Matching requires both module and export-library
identity, with a live replacement taking precedence over a retired image.
This repairs diagnostic ambiguity without changing load/unload semantics or
suppressing SIGBUS. A future observation can check the inferred retirement
directly instead of reconstructing it from aggregates.

### Follow-up validation and build outputs

**24 ASan/UBSan requester scenarios passed.** They verify load/get-handle/
dlsym/UserService order, positive and negative nonzero load errors, failed,
negative and untouched handle outputs, and the previous user/config/launch/
exit checks. The double provides no raw LoadStartModule implementation.
The build verifier checks exact libkernel, Sysmodule and UserService imports.

`python3 -B -m unittest discover -s tests/orbis -p 'test_sce_*.py'` ran
**131 tests: 124 passed, seven optional fixture tests skipped**. The extended
production binding harness runs under ASan/UBSan and checks absent,
wrong-library, active, retired, replacement and unrelocated diagnostics,
bounded logging, continued SIGBUS and unchanged slots. Existing cases
still cover late publication, pinning failure rollback, unload reset, DATA
refusal and packed pointers. Production resolver/relocator and PLT-layout
checks also pass. Host tests use authored synthetic objects, no Sony code.

The kit build passed `-Wall -Wextra -Werror`, exact-import and fake-SELF
verification. All **68 module sources** compiled and linked against the
existing FreeBSD flags/headers. `git diff --check` passed. These outputs
replace the earlier files at the same paths:

| Output | Bytes | SHA-256 |
| --- | --- | --- |
| `/private/tmp/s28-lnc-kick/build/eboot.bin` | 53,232 | `61275188fc2448fd4f389ffd2905ad5b6599b42aafcb679361464ef50a524e8b` |
| `/private/tmp/s28-lnc-kick/build/lnc_kick.oelf` | 71,280 | `3b698ab4ad991b1b264bc88259c6dade0b2753c7f1e698ea921b99936e2ab4a3` |
| `/private/tmp/s28-lnc-kick/module/orbis.ko` | 6,716,992 | `256718e3a27fc46f33c6bfee71911b7e2c4b5899da0793e793c2634bef7997d9` |

Logs and commands: `requester-fix-tests.log`, `requester-fix-build.log`,
`dynlib-fix-tests.log`, `module-fix-build.log`, `build_module.py` and
`fix-artifacts.json`, all under `/private/tmp/s28-lnc-kick/`.
Additional READ provenance SHA-256 values:

| 11.00 userspace source | SHA-256 |
| --- | --- |
| libSceSysmodule.sprx | `43c456e00b59b2bd1303023cbcb463f50c0647854b4837468f8fc6c290b55c23` |
| libSceIpmi.sprx | `e822682e289111cf87e903042cfb8b27cf94b0fa61cdd3867c6d4d3be4f9f743` |
| system/vsh/app/NPXS21000/eboot.bin | `395e880611faab255df1111430f343204078a3173def65ee16aad8e63e35058d` |
| libSceLibcInternal.sprx | `f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1` |
| libkernel_sys.sprx | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |

Beads is still unavailable: `bd search S28` and attempted child bug creation
under `op-hdt` failed with shared DB `openat LOCK: operation not permitted`;
no issue was created or closed. Follow-up tracking should cover NPXS21000's
cleanup trigger and dependency lifetime across 595. No architecture/ADR
files, pins, build patches or FreeBSD sources changed. No commit, push or
S24 was performed.

## kick2: case-lost title PRX and ShellUI's null metadata

2026-10-31 follow-up on `s28/title`. Input **MEASURED** evidence is the
existing private `/Volumes/Dane/orbkit-dev/private/s28-kick-r2/runs/kick2/`.
No new S24, firmware launch, or guest run was performed. **READ** below is
original 11.00 userspace, our source, and pinned FreeBSD source only. Private
readers, generated userspace listings, test logs and the rebuilt module are
under `/private/tmp/s28-kick2/`; no Sony bytes or disassembly were added to git.
Numbers such as 585805 are the trace's millisecond column, not physical line
numbers: that event is at `trace.txt:2462577`.

### The original launch reached exec; app0's missing file has the wrong case

**MEASURED:** the original requester reached LNC, BGFT and SysCore's
`createApp` / `processSpawn`, app type 0, root
`/mnt/sandbox/TMPS10070_000`. `terminal.txt:6260..6282` reports source
`/system_ex/app/TMPS10070/eboot.bin` and child **24051 / 0x5df3**.
At **585574..585578 ms**, `trace.txt:2462134..2462160` records exec of
`/app0/eboot.bin`, its mapping, the title libkernel and exec success.
This is an original-firmware launch, rather than a direct helper exec of
the target. The helper itself is PID 23970.

The host staging tree has `sce_module/libSceFios2.prx`. However,
**the guest UFS directory has `sce_module/libscefios2.prx`**:
`results.log:27510..27517` lists the installed title, including the
52,816-byte lower-case FIOS file and 52,800-byte `libc.prx`.
`system-ex-app.txt` independently contains that inventory. It is insufficient
to inspect the host `iso/title-apps/TMPS10070` directory: that precedes ISO
encoding and guest copying.

**Cause in our harness:** `syscore_explore.py` used
`hdiutil makehybrid -iso`, with no case-preserving extension. The guest
mounts it with ordinary `mount -t cd9660 -o ro`; its directory traversal
exports lower-case ISO9660 names, which `retail-storage-guest.sh` copies
onto case-sensitive UFS. Lower-case `libc.prx` survives this boundary, while
mixed-case `libSceFios2.prx` does not. T1's `title_guest.stage` instead
copies the same SDK module directory into `extra/app0/sce_module` and
`mkimage.sh` builds UFS with makefs. It does not traverse this ISO9660
namespace. That explains the different result without a game-process loader
exception.

The app0 mount is the successful **585001 ms** `orbis_nmount`,
`trace.txt:2460138..2460139`, immediately after creation of
`/mnt/sandbox/TMPS10070_000/app0`; subsequent mounts populate dev and the
random-word views. **READ:** ShellCore's non-package mount path
`+0x3278e2..+0x32790e` supplies its source-directory string, `nullfs`,
and `/app0` to helper `+0x327e50`; the helper appends the suffix to the
sandbox root and calls the mount builder at `+0x327f91`. Combined with the
reported full source path and matching staged eboot, the backing directory
is **inferred** to be `/system_ex/app/TMPS10070`. The old trace records
only the iovec address/count, and neither console nor results retains the
successful mount's source string. It cannot independently prove those
iovec contents. The module now logs every successful mount's validated
type, source, destination, flags and caller PID, so a later observation can
check that inference directly. Existing failure diagnostics remain intact.

**READ:** explicit 594 paths go through `sce_load_candidate` and native
namei in the current chroot. There is no rewriting of `/app0` through 602,
no title/fake-SELF refusal translated into ENOENT there, and no provider-name
preview for explicit loads. Nonregular/noexec files return EACCES; malformed
images return image-validation errors. The actual missing-case path already
explains this ENOENT before any PRX parsing. The successful randomized-root
loads at **585577, 585582, 585771 ms** show that `/zFw2Pj4wCg` resolves
libkernel, LibcInternal, Sysmodule and DiscMap in this sandbox.

**The kit's libc.prx did not load.** PID 24051 has only the executable,
libkernel, LibcInternal, Sysmodule and DiscMap mappings, and three 594 calls:
Sysmodule success, DiscMap success, FIOS ENOENT. Listing libc first in the
staged directory is not execution order. Original Sysmodule chooses its own
preload order and aborts on this FIOS failure before another application
PRX is requested. At **585808 ms** the trap is **Sysmodule+0x100b**, not
libc: base `0x8001e8000`, RIP `0x8001e900b`, caller `+0x2fdd`.
The failure arm `+0x2faa..+0x2fd8` reports fatal reason **0xa0020102**
through helper `+0x1000` and then traps. The intervening mdbg ENOSYS is
the fatal-report attempt, not the cause of the missing PRX.

**Fix:** the S24 harness ISO builder now requests **`-iso -joliet`**.
Pinned FreeBSD `cd9660_vfsops.c:480` selects a valid Joliet supplementary
descriptor by default when Rock Ridge is absent. No case-insensitive kernel
lookup, alias file, eager-load exception, or change to title identity is
needed. This fixes the transport defect; successful title startup after it
has not been measured.

### The other ENOENTs

| PID 24051 time | Resolved path | Relevance |
| --- | --- | --- |
| 585745 ms | `/dev/deci_tty6` (LibcInternal+0xd3df6, pointer `0x800163df6`) | Optional libc debug channel. `/dev/console` already opened as fd 3; initialization continues. |
| 585796 and 585802 ms | `/app0/sce_discmap.plt` (DiscMap+0x290e) | Disc-layout metadata absent from this directory install. |
| 585802 ms | `/app0/sce_discmap_patch.plt` (DiscMap+0x2924) | Corresponding optional patch-layout metadata. |
| 585803 ms | READ-constructed `/zFw2Pj4wCg/common_temp/sceDiscMapBitmapInfo` | DiscMap's Unix stream bitmap-info endpoint; raw sockaddr was not captured. |

The first three strings are printed directly in
`trace.txt:2462489..2462490,2462553..2462554,2462570..2462573`.
For the socket, DiscMap `+0x2320` obtains the randomized-path word;
`+0x2367..+0x23b3` formats `/%s/common_temp/%s`, with literal
`sceDiscMapBitmapInfo`, and calls connect with a 106-byte sockaddr.
The failure arm closes the socket and returns failure. The measured title
continues to the FIOS load. None of these failures selects the observed
fatal branch. This does not establish that DiscMap support is sufficient
for disc-backed games; it establishes that fabricating those files or a
socket service is unnecessary for the failure being repaired here.

### ShellUI: AppInfo.Update dereferences null before the title exec

**MEASURED:** the first native fault is ShellUI **PID 2607 / 0xa2f**,
TID **100914**, at **585523 ms**, `trace.txt:2461799`. It is SIGSEGV,
address **0**, RIP **0x80466eee8**, RAX/RDI **0**. Its mapped original
`app.exe.sprx` base is **0x803470000**, so the fault is **+0x11feee8**.
The next SIGILL at **585525 ms**, RIP `0x800ab1283`, follows Mono's
signal-report path and mdbg(0x11) ENOSYS. It is secondary. This occurs
before title exec at 585574 ms and before FIOS ENOENT at 585805 ms.

Embedded MethodDef ownership plus the Mono AOT method-address table identify:

| Address in app.exe.sprx | READ function |
| --- | --- |
| `+0x11fee50`, fault `+0x11feee8` | `ApplicationMonitor.Util.AppInfo.Update`, MethodDef 77368 |
| return `+0xba99e6` | `ApplicationMonitor.Util.AppInfo(int appId)`, MethodDef 77366 |
| return `+0xaf7373` | `ApplicationContainerScene.<>c__DisplayClass61_0.<UpdateAppInfo>b__0`, MethodDef 71507 |

**READ immediate cause:** Update obtains the AppInfo object's **Metadata
backing field at +0x28**, passes it as `this` for `Metadata.ToJsonObject`,
and performs its null check/dereference at `+0x11feee8`. The value is zero.
This is a metadata-object failure in the original managed application's
AOT code, not a VideoOut/compositor function, unresolved OPLT import, or
FIOS callback.

The constructor first synchronously calls the main thread to obtain
`ApplicationMonitor.GetTitleId(appId)` (`+0xba9a40..+0xba9a51`). If that
returns null, it skips metadata retrieval and still calls Update. Otherwise
it calls `Sce.Vsh.AppDb.AppDbWrapper.GetAppInfoWithErrorCode(titleId, out
Metadata)`, ignores the returned error, and still calls Update. The wrapper
`+0xbe0` initializes the output to null and can return with it null after
a retrieval/conversion failure. `GetTitleId` itself returns null when
`GetAppEvent(appId)` has no entry (`+0xba8b9e..+0xba8bc0`). These are two
concrete routes to the measured null. The captured registers/stack do not
retain the appId, title lookup result or AppDb result, so **which route
occurred remains unresolved**. A launch/event ordering race is a hypothesis,
not a demonstrated kernel defect.

The exported app database contains TMPS10070's original registration:
`_org_path=/system_ex/app/TMPS10070`,
`_metadata_path=/system_ex/app/TMPS10070/sce_sys`, contents location 2,
and the matching browse row. It was not absent from the final database.
That snapshot cannot establish when ApplicationMonitor's in-memory event
list became populated. No database rows or original module bytes were changed.

**What the kernel answered around launch:**

- SysCore's coredump-info write at **585205 ms**, MIB
  `1.14.45.24051`, returned EPERM; SysCore explicitly logged and continued.
- ShellUI's worker last resumed from umtx wait/unlock successfully at
  **585523 ms** immediately before the fault. The trace has no failing
  VideoOut syscall in that native stack. Its display thread's DCE requests
  `0xc0308203` continued returning 0 through **585503 ms**. The compositor
  also continued successful GC submissions/completions through this window.
- Compositor `ioctl(-1, 0xc0148e1e)` at **585340 ms** is the already-READ
  **camera attachment poll**, not process ordering (see
  [the camera identification](t2-compositor-gpu.md#the-repeating-ioctl-1-0xc0148e1e-is-camera-polling)).
  Its `/dev/camera` open failed at 21680 ms. SysCore's separate
  `ioctl(-1, 0xc0108e1f)` is at **585564 ms**, after ShellUI's first fault;
  neither is evidence that a VideoOut process-order request caused it.
- IPMI failures near the fault are nonblocking EAGAIN/EBUSY on other
  workers; for example `0x252/0x79` at 585491 ms and repeated
  `0x491/0x83` at 585448..585454 ms. The bounded detailed observer no
  longer supplies complete successful admissions, endpoint names or
  process-order payloads here. Its `other` requests cannot establish a
  particular focus notification or a corrupt reply. After the crash,
  SysCore sends methods `0x1234000c`, `0x1234001f` and `0xd` at
  585553..585570 ms; temporal proximity does not move them before the fault.

No kernel focus, DCE or IPMI behavior change is justified by this capture.
The remaining discriminator is a bounded userspace observation of
GetTitleId's appId/result, AppDb's returned error/output, and the app-list /
focus notification sequence before Update. Those measurements must precede
any change to event ordering or reply contents. This follow-up does **not**
claim ShellUI's crash is repaired.

Method joins reuse the authored reader in
`tests/experiments/host/regmgr_keys.py`. AOT PLT blob method references and
image indices were cross-checked against the original modules and the
[upstream Mono decoder](https://github.com/mono/mono/blob/mono-5.20.1.34/mono/mini/aot-runtime.c);
the inspected image's file-info version is 140, so the newer upstream header
was not substituted for its layout. Additional userspace provenance:

| File | SHA-256 |
| --- | --- |
| `app.exe.sprx` | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |
| `libSceDiscMap.sprx` | `17f987abe1c4898a3b071d5981b52fbfe5a2ac816178259ea4e85b9b57f61911` |
| `Sce.Vsh.AppDbWrapper.dll.sprx` | `5d65db1b3add70edf9ee8407a5ccbe664e0f17181ed2266618737c21b4e47a57` |
| `Sce.Vsh.Orbis.AbstractStorage.dll.sprx` | `0546eda0902879f4f7bcd174d55349e512db7da65e9baa0b2afd9c64adc014b1` |

### Host validation and module

**62 syscore host tests passed**, including the new test that stages only
authored title/module fixtures, invokes the actual ISO builder, independently
walks its Joliet directory records, and compares every path and byte with the
staging tree. This catches the original case-loss boundary without relying
on the host filesystem's case sensitivity. It includes nested modules,
`libSceFios2.prx`, `libc.prx`, TITLE_ID and SFO/icon/eboot files.

**Seven nmount host tests passed**, including production path/option
validation and real FreeBSD-header compilation. The existing production
dynlib/image/binding host group ran **131 tests: 124 passed, seven optional
fixtures skipped**, including authored ELF/fake-SELF and randomized-root
tests. `contracts.py check` passed (365 syscalls, 43 structs).

All **68 module sources** compiled and linked with the existing FreeBSD
kernel flags/headers to **`/private/tmp/s28-kick2/module/orbis.ko`**,
**6,717,336 bytes**, SHA-256
`a62544213e4cb7941e80f7b3065ffe47fffdc33e83b3c738e9e92befe1c9c400`.
Logs: `syscore-tests.log`, `storage-tests.log`, `nmount-tests.log`,
`dynlib-tests.log`, `module-build.log`; build recipe: `build_module.py`,
all under `/private/tmp/s28-kick2/`. `git diff --check` passed.

`bd prime`, `bd search S28`, and attempted bug creation under `op-hdt`
failed with shared database `openat LOCK: operation not permitted`; no bead
was created, closed or synced. The unresolved ShellUI lookup/retrieval
discriminator still needs durable tracking when that database is accessible.
No architecture/ADR, pins, build patches or FreeBSD source was edited. No
commit, push or S24 was performed.
