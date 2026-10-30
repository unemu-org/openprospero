# S27 — user1 SelectUser boundary and AvSetting disconnect

2026-10-30 · `s27/user`, implementation base `7ac427d3` · `op-hdt.10` follow-up.

**READ:** this change fixes a transport defect: IPMI connect replies can
carry positive service values. It does not establish what ShellUI's first
stalled main thread was waiting for. That question remains **OPEN** because
the relevant stack and syscall trace were not exported. No worker S24,
console run, commit, policy addition or architecture/ADR edit was performed.
Labels below distinguish **MEASURED (VM/HOST)**, **READ**, **ASSUMED**, and
**OPEN**. VM observations are not retail measurements.

## Capture and first-boot boundary

**MEASURED (VM):** supervisor run
`/Volumes/Dane/orbkit-dev/private/s27-user-r1/runs/user1`, image `s27home4`,
module `/Volumes/Dane/orbkit-dev/obj/s27user1/orbis.ko`. Terminal line 12098
records successful creation of synthetic `User1`, ID `0x1d0f203e`. The
CreateInitialUser/GetLoginFlag `0x800d0203` failure is gone. The log records
`m_setLoginFlag:0` during creation, followed by `autoLoginUserExist:False`
and AutoLogin End(4). Creation is not a successful login observation.

**MEASURED (VM):** terminal 12978–13013 records LaunchNoDeviceScene,
NotifyLoadArgument with `launchMode:NoDevice`, no root scene yet,
START_EVENT_WATCH, startEventWatch mode 1, WATCH_THREAD_READY, and two
SelectUser posts for device 2. There is no corresponding later managed
OnLoginMgrDispatchEvent/UserSelectScene load in this interval. The first
post is preceded by the 1031-ms missing-heartbeat warning at line 12995:
the stall cannot simply be attributed to receipt of that post. The later
60/70-second watchdog messages do not identify the waiting primitive.

**READ:** original 11.00 image identities I (native ShellUI), A (managed
ShellUI), C (ShellCore), U (UserService) are pinned in
[s27-user.md](s27-user.md#read-sources-and-the-complete-loader-boundary).
I+`0x1ab055` builds event type 3; I+`0x1ab0bc` logs SelectUser. Its common
tail calls `sce::pss::orbis::framework::PsmEvent::Post` at I+`0x1abb3c`
with event discriminator `0xff`, then unlocks at `0x1abb68`. Thus the log
is a native UI event producer, not a UserService Login response or proof
that the managed consumer has run. The managed metadata supplies the next
boundaries: MethodDef 73845 `DeviceEventListener.OnLoginMgrDispatchEvent`
at A+`0xb42380`, 48605 `LoginMgr.EventQueue.Dispatch` at `0x71e4a0`, and
50454/50455 `UserSelectScene.OnLoading/OnLoaded` at `0x778b00/0x778b20`.
These are inspection/capture landmarks, not a measured executed call chain.

**READ:** first-user login is a separate original service operation,
[s27-setup.md](s27-setup.md#first-user-login-is-a-service-operation): native
ShellUI enumerates logged-in users at I+`0x174330`, calls Login with a
selected user and Mbus device at `0x17464b`, then GetUserColor at `0x17467e`.
U sends Login as method `0x30000`; C calls `sceMbusUserLogin` and binds the
device. The user-selection UI and that service/device transition are the
next acceptance boundaries. Writing a registry login bit or forcing
AutoLogin would bypass them. **ASSUMED:** after first-boot creation with
no auto-login candidate, the SelectUser event should lead to the original
selection/login flow for the registered synthetic user; this run does not
measure the resulting screen or a selected ID.

**MEASURED (VM), OPEN main wait:** final.txt 2778 and stacks.txt 524 describe
PID 44279, a later ShellUI generation, as running. Its scheduled-thread
sample at stacks.txt 553–571 has PC `0x80000276c` and loader/runtime frames,
not a pending LoginMgr invoke. **READ:** the loaded system libkernel's
`+0x2760..0x276c` wrapper issues syscall 594, dynlib_load_prx; its identity
is pinned in [s27-home.md](s27-home.md#home5-av-capture-main-allocation-and-incomplete-log-export).
The core failed with a short write; ShellCore's
core also exceeded the file limit. This snapshot cannot identify the first
generation's sleeper, mutex owner, pending IPMI method, or even prove it
was sleeping rather than spinning. Later compositor-init failures and Mono
SIGSEGV reports concern later generations. The screenshot exception
`0x80c30001` also occurs in the working initialization. No login, event-flag,
mutex, compositor or screenshot workaround follows from these observations.

## AvSetting: a successful connection was closed by our transport

**READ:** additional original userspace identities, relative VAs throughout:

| Image | SHA-256 |
| --- | --- |
| `SceSysAvControl.elf` (V; subtract ELF base `0x400000`) | `dd1e02351792434628c537adc49219a2b921df9f7e40b493d5142ef4dfb98ef7` |
| `system/common/lib/libSceAvSetting.sprx` (L) | `97be2b6d5e4c95edb4d4b6e560866e4558970370297d3a5196037866309e8a38` |
| `system/common/lib/libSceIpmi.sprx` | `e822682e289111cf87e903042cfb8b27cf94b0fa61cdd3867c6d4d3be4f9f743` |

**READ:** V+`0xf6e0..0xf808` publishes SceAvSettingIpc with an event-handler
vtable at V+`0xc45f8`. Its onNewClient entry V+`0x11040` calls
V+`0x110c0..0x11315`: find a free slot in a 16-entry table, create/store
the original session, return that slot's index **0..15**; failure is
negative. The dispatcher at V+`0x33877..0x33881` forwards that result to
the raw `0x212` wrapper V+`0x357b0`. This is a service value, not a
zero-only transport status. No replacement AV response is needed.

**READ:** L+`0x918..0x942` connects with NULL timeout and accepts the
transport and handshake when neither is negative. It retains the returned
index at L+`0x95c..0x969`. Our former `ipmi_handshake()` set `established`
only for answer == 0; `ipmi_connect()` then closed every nonzero answer.
Consequently an index 1..15 looked successful to the library while the
kernel had already removed its connection/session. Subsequent queue reads
and descriptor invokes returned ENOTCONN. This is a dropped accepted
connection, not evidence that the AV server failed to publish.

**READ / MEASURED (VM) attribution:** ShellCore's LnC callback thread is a
concrete affected client: C+`0x2e80e6/0x2e8132` initializes/adds AV callbacks,
then C+`0x2e816e` calls CheckCallback in a loop with 100000-us sleeps.
The first terminal `prx:631`/`prx:209` pair is at 1059–1060, between
`GameLiveStreaming` initialization and `LnC 18 msec`; final.txt retains
the `SceLncAvSettingEven` thread in nanosleep. L+`0x64d0..0x658c` aggregates
callback masks and invokes descriptor method zero via L+`0x69b0..0x6a00`;
its error is source line 631. L+`0x5f67..0x601e` tries queue-zero receive,
emitting source line 209. That matches a closed client repeatedly polling,
including the errors long before User1 creation. **OPEN:** the logs lack
per-line PID/KID and the lost trace's handshake value; they cannot assign
every unlabelled AV line to one client or supply the exact live slot index.
Other AV consumers receiving positive indices encounter the same defect.

**READ implementation:** `sce_ipmi.c` now treats all nonnegative `0x212`
answers as accepted, requires their real session, clears stale peer-loss
state on acceptance, and keeps the connection after connect. Negative
answers still reject; the signed service result is returned unchanged.
Existing copyout-fault rollback, endpoint ownership, bounded storage and
copies outside the mutex remain in use. No client name or service method
is special-cased. Live disappearance of the flood is still **OPEN**.

## Remaining registry errors

**READ:** C+`0x61b110..0x61b34c`, StorageStatsReport clearRegistriesNoLock,
logs failed SetBin/SetStr operations and continues. It clears 8-byte global
fields `0x02bc0100/0200/0300`, then 20 indexed records beginning at
`0x02bc4001` with stride `0x100`: device_name string capacity 16 and two
8-byte counters at +1/+2. C+`0x61bc40..0x61bebb` similarly clears eight
8-byte globals `0x02bc0400..0x02bc0b00`. Each failure rejoins the next
field/iteration; both functions return zero. These observed errors are
tolerated statistics-maintenance failures, not a demonstrated login gate.
READ identifies IDs/types/caller-written zeroes, not retail InitVals or
authorization to acknowledge all writes. No policy rows were added.

**READ:** I+`0x1acb30..0x1acd1f`, genuine_controller_checker readRegistry,
zeroes its local cache and iterates eight records. The serial_id IDs are
**`0xde404001 + index*0x100`**, size 8, for index 0..7; printed regId 1..8
is an ordinal, not the actual registry ID. Companion binary fields are
base+1 (6 bytes) and base+2 (8 bytes). Any getter failure logs and skips
the record; it does not copy a partial record. The reader unlocks and
returns zero. Its initializer I+`0x1acb10..0x1acb2a` marks initialization
complete. These misses therefore leave an empty cache. The separate
controller check still has its own errors; this does not establish every
controller-authentication path is harmless. Serial/address/cache contents
must not be invented or surveyed from personal console records. No policy
entries are needed to remove this demonstrated initialization failure,
because the caller already tolerates absence.

## Validation and next live checks

**MEASURED (HOST):** new production-handler tests reproduced the positive
handshake failure before the fix. With the fix, all **68 IPMI tests** pass,
including original negative rejection and teardown tests. New cases cover
0, 1, 15 and INT32_MAX returned unchanged, real descriptor-method-zero
replies, empty/FIFO queue reads, positive acceptance without a session,
and handshake result-copy faults followed by retry. **64 related tests**
(guest-output oracles, RegMgr/compiler, title and service syscall checks)
pass; `tools/contracts/contracts.py check` passes, 365 syscalls/43 structs.

**READ / MEASURED (HOST):** the existing two-process `ipmi_step8` guest
fixture now returns indices 0..7 and verifies each before its sync, async,
flag and queue isolation checks. Its output oracle requires
`ok   ipmi8 nonnegative handshake results`; it rejects the old output.
The guest image compiles; it was not executed. All 66 module sources
compile/link with CTF conversion/merge, and sce_ipmi also compiles with
INVARIANTS/INVARIANT_SUPPORT/WITNESS. Build and host logs are private under
`/private/tmp/s27-user1/`. The built module is
`/private/tmp/s27-user1/module/orbis.ko`, SHA-256
`8d7e599175f5c7bc4f0c481296c91b38880448739d264ea307a2d5bcca7c7d45`.

**READ, next supervisor S24:**

1. Preserve the stopped syscall trace before exporting growing terminal/DECI
   logs, as proposed in [s27-home.md](s27-home.md#guest-exit-timeout-is-in-live-log-export-before-teardown).
   This run's results.log again ends inside DECI, before klog/trace/cores;
   increasing a timeout or removing log lines does not recover those data.
   Keep full logs in finite snapshots. The exploration/export scripts
   remain untouched here.
2. Join SceAvSettingIpc client/server KIDs to `0x400`, real session `4` and
   `0x212`, retaining the **signed handshake value separately from syscall
   errno/result32**. Require positive-index clients to remain connected,
   callback-mask method zero to receive a real server reply, and queue-zero
   empty polls to return EAGAIN rather than ENOTCONN. Check both terminal
   and DECI volumes. Later cleanup disconnections are a separate phase.
3. On the **first** Ready-to-NoDevice/SelectUser transition, capture the
   current ShellUI PID, all thread IDs/wait channels, native/managed stacks,
   loaded-module bases and pending syscall/IPC entries **before** the
   60-second watchdog/restart. Arm entry/off-CPU stack tracing before the
   Ready dismissal so an indefinitely sleeping main thread is captured;
   a final scheduled-thread sample can miss it. If blocked in IPMI, retain
   endpoint, method, client/session KIDs, server dispatcher and whether
   receive/reply occurred; if in a mutex/event wait, retain its owner or
   expected producer. A large core that exceeds the limit is not a stack.
4. Follow the PsmEvent post through managed dispatch and the selection UI,
   then the actual selected synthetic ID, UserService GetLoginFlag/
   GetUserStatus results, Login `0x30000`, logged-in list/events and Mbus
   device binding. Require responsive visible ShellUI after login and
   continuing heartbeats. Do not treat AutoLogin End(4), a native SelectUser
   log, successful creation or absence of PRM_REGID as that acceptance.

## Proposed chapter 08 amendment (supervisor only)

> IPMI connect acceptance uses the sign of the original service's handshake
> result: nonnegative values, including AV client indices, retain their
> real session and connection; negative values reject. The transport returns
> the service value unchanged and preserves fault/teardown behavior. USER
> creation now progresses in the VM, but SelectUser event consumption,
> actual login/device binding and post-login ShellUI remain live acceptance
> boundaries. Statistics and optional controller-cache registry failures
> that their original callers tolerate are not grounds to invent policy
> contents.
