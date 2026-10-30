# S27 home2 — media enablement precedes ExternalHddManager initialization

2026-10-30 · `op-hdt.11` · `s27/home2`, base `014d7106`.

**READ / MEASURED — result:** the new retail log establishes AppDb event
**3**, followed by media enablement and successful external-HDD
initialization with no connected drive. The corresponding VM terminal has
none of that sequence. Original userspace gates the request on ShellUI's
**health-warning completion boot event**, rather than the external-HDD
registry policy. The VM records that event's poll as unsatisfied. This
does not establish an incorrect kernel answer. For the same empty USB
inventory, enabling the media manager does not shorten the AutoMounter
reply or remove ShellUI's startup query. **No kernel or test code changed.**

Labels: **READ** means original 11.00 userspace or named project source;
**MEASURED (RETAIL/VM)** means an identified retained capture/fixture;
**ASSUMED** marks a hypothesis or extrapolation. No retail kernel was read.
No Sony code, bytes, disassembly, console identifiers, console experiment,
S24, Beads operation, commit or push is included in this work.

## Evidence and coverage

**MEASURED (RETAIL):** source R is the owner's private
`retail-boot-20261030-1607/after/ps4-klog-20261030-160935.log` (856 lines).
The receiver obtains replayed kernel-message-buffer contents. R starts
mid-message and already shows login-manager scenes; it does not contain
the complete early boot. Receiver timestamps are delivery times, not
per-message boot timestamps. References below are original file line
numbers, with personal data omitted.

**MEASURED (VM):** source V is private
`s27-user-r4/runs/user4/terminal.txt` (8,369 lines); T and O are `trace.txt`
and `observer.txt` in the same run. These include startup, the first
ShellUI fault and subsequent restarts. Absence below means absence from
these captures, not proof of an event's absence from every execution.
The trace's request-record budgets preclude treating it as an exhaustive
IPMI transcript; see [user4](s27-user4.md).

**READ:** private original modules were read from
`~/ps4-abi-store/ps4/firmware/11.00`. Image-relative virtual addresses use
**C** = `system/vsh/SceShellCore.elf`, **I** = native ShellUI
`system_ex/app/NPXS20001/eboot.bin`, **A** = its managed
`psm/Application/app.exe.sprx`. Their SHA-256 identities were rechecked
against [user](s27-user.md) and [user4](s27-user4.md):

| Image | SHA-256 |
| --- | --- |
| C | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| I | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |
| A | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |

## 1. Ordered log comparison

**MEASURED (RETAIL):** every relevant R sequence below is absent from V,
in this recorded order. SQL column names such as `externalHddAppStatus`
are schema text, not drive-state observations.

| R lines | Recorded sequence |
| --- | --- |
| 24, 33–38 | Boot sequence finishes; AppDb erases media-disc metadata; **Rcv Event 3**; `enableMediaEvent` enters and locks; `enableDiscEvent` locks. |
| 39–49 | Disc insertion/ejection/mount/unmount callback unregistrations report no previous registration; disc status is **no-disc**. |
| 50–56 | `enableUsbStorage` locks; USB mount/unmount callback unregistrations report no previous registration; `callbackUsbStorageMountInternal` reports **devNum=0**, then locks. |
| 57–60 | `PsmEventNotifier::enable`; `InitializeExternalHddManager` enters (source line 1248) and starts (1250). |
| 69–70 | Initializer reports **usbId=0, last_connect=0, now_connect=0**, then **ret=0, promote_result=0** (source lines 1288/1361). No attached drive is established. |
| 561–562, 581–584 | Later app-suspend handling ignores a failed suspension; app lookup is unregistered; `UsbMass::fakeEjection` reports lookup error **0x80f40002**. These are later lifecycle failures, not an observed physical USB removal. |

**MEASURED (VM):** the reverse inventory, in V order; none of these
messages is retained in R:

| V lines | Recorded sequence |
| --- | --- |
| 1255–1260 | External-HDD policy **enable_exthdd=0**; initial detection status **1**; current state **1000**. |
| 1261–1269 | BdEmu unavailable; `trc_notify=0`; optical query cannot open `/dev/cd0` (**2**), then `getEventDetail` returns **0x13**. |
| 1270–1272, 1290 | AutoMount initializer finishes (**13 ms**); MEL utility says already initialized; MediaEventListener initializer finishes (**0 ms**); AutoMounter IPMI server initializes (**2 ms**). These startup initializers are distinct from later `enableMediaEvent`. |
| 1587–1588 | AutoMounter IPMI client says already initialized. |
| 4742–4748 | After the first ShellUI fault: session killed, no directory lock, no valid app fd; `getFdAny` returns **0x80f40004**. |
| 5163, 5588–5598; 5874, 6307–6314; 6597, 7025–7032; 7307, 7475–7484; 7851, 7997–8007 | Repeated client-initialization warning followed by the same session-loss/lock/fd cleanup sequence on later restarts. |

**MEASURED — comparison limit:** neither capture records a successful
USB-storage attachment or external-HDD mount in this inventory. R's missing
early initialization messages cannot establish that retail omits those
initializers or uses a different `enable_exthdd` value. V's entire terminal
contains no `InitializeExternalHddManager`, `enableMediaEvent`, or AppDb
`Rcv Event 3`; it does record other AppDb events, including **12** at 4659.

## 2. Caller, prerequisite and actual VM answer

**READ:** C+0x345de0 is `InitializeExternalHddManager`. The observed
retail caller is C+0x34bf70, `enableMediaEvent`, which performs these calls
in order: disc enablement (+0x34b750), USB-storage enablement (+0x34b960),
PSM notification enablement (+0x19add0), external-HDD event enablement
(+0x346d90), then **C+0x345de0 at +0x34bfe7**. No external-HDD policy,
device-presence, sysctl or ioctl test guards that last call in this worker.
An additional helper at C+0x34bc10 also calls the initializer; no invocation
of that helper is established by these logs.

**READ / MEASURED (RETAIL):** the AppDb event receiver C+0xe7c10 dispatches
event **3** to C+0xe7e22. It bounds the outstanding enable-worker count,
increments it, then creates **SceAppDbEnableMediaEvent** with entry
C+0x34bf70 at +0xe7e6e. R:35–38 records exactly event 3 followed by that
worker's logs. This is a userspace AppDb command, not a devctl notification.

**READ:** the upstream producer is A's
`BootManager.EvalMediaEventListener` at **+0xbbfa10**. It returns without
posting if the media-started bit **0x400000000** is already set, or if
boot bit **0x80000000** is still clear. Otherwise it sets the started bit
and posts callback MethodDef **78128**,
`<EvalMediaEventListener>b__66_0` at **A+0xbc0d80**. The callback calls
`Sce.Vsh.Accessor.Db.AppBrowseAccessorWrapper.EnableMediaEventListener`
(MethodDef **169**) irrespective of its optional IDU-specific action.
MethodDef/AOT/PLT/GOT joins identify these calls and the callback.

**READ:** `Sce.Vsh.Accessor.Db.dll.sprx` SHA-256
`d543d464a9db798d98a2e902ae82ee400b1860e27bed58d37cc58cb1635da406`
contains that wrapper at +0x1850. Its native declaration (MethodDef 136)
is registered to **I+0x1bf160**. The native route checks AppDb availability,
calls I+0x2201b0, and submits AppDb event **3** at I+0x220240..0x22024f.

**READ:** bit **0x80000000** is health-warning completion: the completion
callback `<EvalHealthWarning>b__62_0` (MethodDef 78126,
**A+0xbc0d50**) sets it; `EvalHealthWarning` also sets it when the warning
is not required. The executing-warning bit is **0x40000000**. Consequently
ordinary Farsight startup can post the external-HDD query while media
enablement still awaits this independent UI prerequisite.

**READ:** the native implementation of `GetBootEvent` is **I+0xb570**.
It polls ShellUI's own event flag with the requested mask, mode **1**,
and no output snapshot, returning true only on success. This is
`sceKernelPollEventFlag` / raw **orbis_evf_trywait**, not a sysctl, RegMgr
key, device/ioctl, or storage-service IPMI answer.

**MEASURED (VM):** T:74605 creates **SceShellUIBootManager**, attr **0x20**,
handle **207 / 0xcf**, for the first ShellUI process. T:**3457569–3457570**,
trace time **879338 ms**, records polls on this handle for
**0x80000000** and **0x40000000**, mode 1, both returning **-1, errno 16
(EBUSY)**. Thus both masks are unsatisfied at that sample. In particular,
health-warning completion is false, so the media-enable evaluator cannot
post its callback in that state. O:116–129 later records the external-HDD
query and invoke return at trace **881287..881293 ms**, then the fault at
**881296 ms**. V contains no completed boot-sequence/health-warning logs.

**READ / evidence limit:** this identifies a concrete missing prerequisite,
not why the UI never completes it. Successful bit setters and the live
BootManager evaluation/health-warning callback history are not retained
here. A single unsatisfied sample does not prove the bit stayed clear at
all later times, nor distinguish a delayed UI callback from a lost set.
There is no proven wrong kernel answer behind the missing initialization.

**READ / MEASURED (VM):** the tempting alternate input, RegMgr
**0x78408400 / DEVENV_QA_enable_exthdd**, is read during AutoMount startup
at C+0x176ce7..0x176d5c; V:1255–1256 prints **0**. As the
[devctl analysis](t2-devctl.md) documents, that zero does not skip AutoMount
startup. It is absent from the media-enable worker's gate. T:43404 even
records successful creation of the named synchronization object
**SceExternalHddManager** earlier in startup; its name alone does not prove
execution of the later media initializer.

## 3. Effect on ShellUI's getUsbDeviceList3

**READ:** the media initializer registers external-HDD callbacks through
C+0x1756c0/+0x1757e0, loads remembered connection information, and queries
the existing USB inventory through **C+0x175910** at +0x345f40. That adapter
selects **flags 4**, then calls **C+0x193740 → +0x1a2ef0 → +0x1a2f10**.
It reads the inventory manager at **C+0x14072e8**. The later media/UI
connection state and this inventory manager are distinct state objects.
When both remembered and current connections are absent, the initializer
reaches its exit without drive promotion. The new retail log records
exactly that connection-state combination and successful exit.

**READ:** ShellUI's **getUsbDeviceList3 / method 0x30022** handler
**C+0xd41ae0** validates size **16**, then calls that same
**C+0x193740** with the request's flags. For ShellUI `checkExternalHdd`
those flags are also **4**. The enumerator tests inventory readiness,
locks, and filters existing records. It does not test media-manager
initialization, the health-warning bit, or `enable_exthdd`. Empty/fully
filtered completion writes **count 0**, leaves the list payload untouched,
and returns **result 0**. The callback-registration operations do not
initialize those untouched payload bytes.

**READ:** both reply paths, **C+0xd42e60..0xd42eba** and
**C+0xd4343c..0xd43482**, set actual0 to **4 × requested slots**, actual1
to **4**, independently of device count or media initialization. With
size 16 that remains **64/4 bytes**. An attached drive can change the
inventory/status; the scoped claim is the successful no-drive case, not
that media management can never affect storage state.

**READ / MEASURED (VM):** ShellUI's query producer remains the
unconditional constructor post from `ExternalHddFreeSpaceChecker` during
`BasePlugin.StartFarsightUI`, through native **I+0x57a230**. No new
media-ready predicate guards it; see [the complete user4 caller
audit](s27-user4.md#original-userspace-caller-chain-and-startup-gates).
O:116–129 confirms flags **4**, requested slots **16**, count/result **0**,
actuals **64/4**, and the successful 64-byte payload copy before the trap.
Enabling the later media manager supplies no READ mechanism to shorten
that reply or suppress this initial query.

## 4. Step-4 decision and missing measurement

**READ / MEASURED — decision: no code change and no new host test.** The
retail log measures successful userspace media initialization; it does not
measure a different storage-policy or kernel return value at a comparable
VM boundary. Changing `enable_exthdd`, inventing a drive, forcing the UI
completion bit, or changing reply lengths would have no demonstrated
retail-backed kernel contract behind it.

**MEASURED (RETAIL) / READ:** existing
[`t2_evf_named.expected`](../../tests/experiments/t2_evf_named.expected):133/139
records **errno 16** for unsatisfied event-flag polls. The VM kernel's
[`sce_evf.c`](../../kernel/sys/compat/sce/sce_evf.c):735–741 returns EBUSY
when a valid poll cannot satisfy its mask. These facts support the error
class, but do not measure ShellUI's retail boot bits or prove that every
VM bit set was preserved.

**Missing measurement:** a comparable boot-progress record of the
health-warning completion producer, its event-flag set and the subsequent
poll/flag snapshot, joined to the AppDb event-3 send/receive. The current
VM record shows a clear bit; retail shows the later successful path.
Neither supplies a matched kernel call/input/state with a contradictory
answer. The exact `enable_exthdd` value on this retail boot is also absent,
and userspace READ does not make it the gate.

**ASSUMED:** delayed or incomplete health-warning/UI progress may explain
the absent enablement; attributing that to any specific kernel defect is
not established. For the separate stack-overwrite problem, the committed
[`s27_ipmi_output_extent.expected`](../../tests/experiments/s27_ipmi_output_extent.expected)
already measures full 64-byte copying. The remaining missing evidence is
the real untouched server reply-area contents and preservation of the
client's guard/live saved R14, as described in user4's final follow-up.
The new log supplies none of those bytes or register values.

**Validation:** documentation-only scope; module identities, log line
references, caller/metadata joins and whitespace checked. Only this note
was added. Private navigation material remains outside the repository at
`/private/tmp/s27-home2-analysis/`.

## Follow-up — completion setter, object identity and capture limits

2026-10-30 · `op-hdt.11`. Append-only READ of original userspace and the
same user4 files. No additional execution of firmware, console experiment,
S24, kernel/test change, Beads operation or commit.

**READ / MEASURED — correction to the causal interpretation:** T:3457569
is a **ShellUI** poll, not a ShellCore poll. The consecutive completion /
executing-mask failures at T:3457569–3457570 match the entry checks of
`EvalHealthWarning`, **before** its setter branches. They do not establish
that a completion setter subsequently failed to run, or that the bit
remained clear until the process died. The earlier section's missing
prerequisite is a sampled state, not a proven explanation of the entire
absent media-enable sequence. This follow-up cannot turn it into such a
proof from the retained data.

### 1. Exact flag and the two setter paths

**MEASURED (VM):** T:74605, time **30994 ms**, records the first ShellUI
process (**PID 2557**) creating **SceShellUIBootManager**, attr **0x20**,
handle **207 / 0xcf**, successfully. T:3457569–3457570, **879338 ms**,
uses that process and handle, masks **0x80000000 / 0x40000000**, mode **1**,
return **-1 / EBUSY (16)**. Later ShellUI processes create fresh handles
at T:3780301, 4313060, 4855908, 5378038, 5921273 and 6449215; those are
not interchangeable with the first process's handle.

**READ:** I's native registration table associates `SetBootEvent` with
**I+0xa920** and `GetBootEvent` with **I+0xb570**. Both load the **same
global handle slot, I+0xb5a448**. Lazy initialization creates the flag
with initial bits **0**, attr **0x20**, name **SceShellUIBootManager**.
Set calls imported **sceKernelSetEventFlag**, raw **544 / orbis_evf_set**;
get calls **sceKernelPollEventFlag**, raw **543 / orbis_evf_trywait**.
Neither operation sends an IPMI command to ShellCore. Mode 1 polls do not
consume the bit.

**READ:** `platform.dll.sprx`'s
`Sce.Vsh.ShellUI.AppMain.NativeCall.SetBootEvent` (MethodDef 2679,
**+0x33c50**) is the managed bridge to that native setter. There are two
relevant producers in A:

| Producer | Route to the flag |
| --- | --- |
| No health warning required | `EvalHealthWarning` **+0xbbf7d0** checks completion and executing bits; after `IsEnableHealthWarning` returns false, **+0xbbf89f..+0xbbf8a4** sets **0x80000000** directly through `NativeCall.SetBootEvent`. It does not wait for an animation. |
| Health warning completed | `EvalHealthWarning` sets executing bit **0x40000000**, supplies callback MethodDef **78126**, `<EvalHealthWarning>b__62_0` at **+0xbc0d50**, and calls `HealthWarningController.Start` at **+0xbbf898**. The completion callback passes **0x80000000** to `BootManager.SetEventFlag` (**+0xbbd890**). Its native-set closure, MethodDef **78131**, `<SetEventFlag>b__0` at **+0xbc0df0**, calls `NativeCall.SetBootEvent`, then reevaluates boot progress. |

**READ:** `BootManager.SetEventFlag` serializes access through its managed
lock. Before `s_isStarted` it retains requested masks in `s_readyEventList`;
`BootManager.Start` (**+0x12045a0**) marks started and drains that list
through `SetFlag` (**+0xbbda90**), which also calls `NativeCall.SetBootEvent`.
After startup it dispatches the native-set closure and accounts for pending
set work. Thus entry into `SetEventFlag` alone would not prove the raw
set had already completed. No alternative ShellCore flag object appears in
this READ path.

**READ (VM ownership):** `sce_evf.c:198–224` gets the EVF owner from
`sce_proc_get(td->td_proc)->evf`; `evf_find` at 271–280 requires both
matching handle ID and matching owner. Threads of the same process use
that owner. Attr **0x100** publishes a name; **0x20** does not. The
original callback/native setter and poll therefore target the same
process-local flag by construction. A measured successful set still needs
its actual process, handle and mask to prove the runtime join.

### What completion waits for first

**READ:** `HealthWarningController.Start` (**A+0xb337d0**) stores the
completion delegate, then calls `Eval` (**+0x11a3200**). Eval starts the
optional beta check, builds the health-warning scene and calls
`showHealthWarning` (**+0xb338b0**). That path has these prerequisites:

1. **Managed lock counter released:** after adding the warning widget,
   `showHealthWarning` tests the controller's counter at
   **+0xb33a43..+0xb33a4d**. If positive, it starts a repeating UI timer;
   `<showHealthWarning>b__0` (**+0xb33eb0**) keeps returning false while
   the counter is positive, then calls `startHealthWarningAnim` when it
   becomes **<= 0**. `Lock` / `Unlock` at **+0xb337f0 / +0xb33800**
   increment/decrement this userspace counter. It is not a kernel EVF wait.
2. **Animation completion:** `startHealthWarningAnim` (**+0xb33b10**)
   schedules a PUI `AnimationBlock`. Its finish callback,
   `<startHealthWarningAnim>b__1` (**+0xb34010**), clears the animation
   reference and either calls `allFinish` or displays the pending beta
   warning. Completion therefore depends on UI animation/callback progress.
3. **Optional beta warning completion:** when selected, the beta-warning
   callbacks must finish before reaching the same `allFinish`.
   `allFinish` (**+0xb33d50**) logs finish-animation progress, cleans up,
   then invokes the stored BootManager completion delegate at **+0xb33da7**.

**READ:** the alternate no-warning decision depends on `IsColdBoot`
(**+0xbbfef0** checks the command-line option `--cold-boot`), the
`--restart-due-to-crash` option, and IDU state. These are additional branch
inputs; a clear completion bit does not identify which branch was selected.
No capture value for those option checks or the controller counter is
established here.

### 2. Did the setter run, and what first blocked it?

**MEASURED (VM):** the capture establishes **neither yes nor no** for this
particular setter. V and T contain no health-warning start/finish message
or sampled stack identifying the completion callback. T records exactly
one failed **0xcf / 0x80000000** poll for PID 2557; there is no failed
**0xcf / 0x400000000** media-started poll for that process. The two failures
at 879338 ms are consistent with the first health-warning evaluation;
there is no retained caller PC on those syscall records to make the
attribution unique or show the subsequent branch.

**MEASURED (VM), positive evidence and its limit:** T:**6572307** records
**2,002 successful orbis_evf_set returns** for PID 2557's main thread
**100215**. Other threads also successfully set flags. There is no failed
`orbis_evf_set` record for PID 2557. These are whole-process-lifetime
aggregates without handles, masks or individual times. They cannot say
whether one set was **0xcf / 0x80000000**, or whether such a set preceded
the 879338-ms poll. They neither prove a lost set nor prove this callback
never ran.

**MEASURED / READ — why the exact join is unavailable:** user4's
`setup.txt:9` selected only **SceBootStatusFlags,SceAvSettingEvf** for the
detailed EVF observer. There are **zero** `SceShellUIBootManager` locked
state records in T. `tests/orbis/evf_trace.py:12–35` implements that name
filter. `syscore_guest.sh:503–506` prints ordinary per-call records only
on failure; successful returns are aggregated at 384–412. Therefore a
successful completion-bit set would be invisible as an individual record.
The existing observer also contains no health-warning lock-counter,
animation-state or beta-callback observation.

**MEASURED (RETAIL):** R:22 logs health-warning **finish animation**, then
R:35 records AppDb **event 3**. This measures retail progress through the
completion path. It does not retain retail's flag handle, raw set/poll
arguments or return values.

**READ / missing fact:** the first possible internal wait on the enabled
warning path is the positive managed lock counter, followed by animation
and optional beta completion. **Which of these, if any, actually blocked
this VM setter is unknown.** The first demonstrably unmet predicate in
the retained record remains the completion bit at the sampled poll. No
trace line measures an earlier unmet controller condition; naming one as
the VM cause would be ASSUMED. No runtime evidence establishes a setter
using another flag name, handle or process view.

### 3. Disposition

**READ / MEASURED — no kernel or host-test change.** The missing fact is
the completion/skip branch and its actual native set, joined by
PID/handle/mask/time to the next poll, with the health-warning lock and
animation/beta state if no set occurs. Existing user4 evidence cannot
distinguish an unexecuted callback, a userspace dispatch delay, or a set
after the sampled poll. Retail's later progress supplies no contradictory
kernel answer for an identical input/state. In particular, this follow-up
does not justify forcing the completion flag or changing EBUSY semantics.

**Validation:** original note prefix preserved byte-for-byte; append
references, evidence labels, links and `git diff --check` verified. Only
this research note changed. No executable test was warranted.

## Home2c — the sampled interval is still initial setup

2026-10-30 · `op-hdt.11`. **READ / MEASURED — result:** between observer
uptime approximately **800–880 s**, ShellUI's UI loop is running initial
setup. The health-warning startup evaluator is gated by **initial-setup
completion**, before the controller's managed lock, health animation or
beta-warning path. There is no demonstrated wrong kernel answer at this
boundary, so no kernel change or new kernel host test is justified.

### Capture identity, clocks and limits

**MEASURED (VM):** private source H2C is
`s27-home2-r3/runs/home2c/{observer.txt,trace.txt,terminal.txt,pad-script.txt}`;
frames are in its `../../frames`. O2, T2, V2 and P2 below refer to those four
text files, respectively. Selected process **2596**, initial main thread
**100266**, is the first ShellUI generation. These are VM process identifiers.
No personal-console identifiers are included here.

**READ / MEASURED — clock correction:** O2 and its S/F samples use absolute
DTrace monotonic uptime. The main trace uses `(timestamp-t0)/1000000`
(`tests/orbis/syscore_guest.sh`, main trace BEGIN and printf expressions).
**T2:1** records **S24-PAD-CLOCK uptime_ms 42565**, so add **42,565 ms** to
T2 times when comparing them with O2. In particular:

| Event | Main trace time | Observer/absolute uptime |
| --- | --- | --- |
| Executing-mask poll, T2:3274969 / O2:21290–21292 | 758814 ms | 801379–801380 ms |
| Completion/executing polls, T2:3766144–3766145 | 879493–879494 ms | 922058–922059 ms |
| First ShellUI exit, T2:3775516 | 881055 ms | 923620 ms |

The second pair is **outside this observer window**, despite its main
trace time looking like 879 s. It cannot be joined to an 879-s O2 stack.
This distinction also applies to earlier notes that quote main trace times.

**MEASURED (VM):** O2:8 starts at **718641 ms**. O2:42034 stops at **880873
ms**, selected-call limit **20,001**, with **INVALID**; O2:42048–42049 records
**143** stack samples, **58,237** entries, **58,233** matched returns and
last BootManager handle **0xcd**. There are **70** S samples from 800954
through 880172 ms. No DTrace drop diagnostic is present in its stderr;
the reported buffer/aggregation reductions are capacity messages. This
is an incomplete capture: the positive records and bounded prefix are
usable, but it supplies no later callback or completion history.

### READ joins for the sampled main thread

**READ / MEASURED:** T2 maps the original modules in this process:

| Module | Load base | Map line in T2 |
| --- | --- | --- |
| Native ShellUI, I | `0x400000` | 65717 |
| Managed app, A | `0x803470000` | 91700 |
| `Sce.PlayStation.PUI.dll.sprx`, P | `0x80e284000` | 155312 |

A retains the SHA-256 identity recorded above. Original P's SHA-256 is
`d4f1efcac1fce63c1cf6e04e9d734a5b087cd7c8fd7b0f3c9a3d704a50d2c5f1`.
Mappings plus embedded MethodDef ownership and Mono AOT method addresses
identify these functions. Relevant native bodies were READ to verify the
joins; stripped placeholder IL is not treated as executable logic. Shared
runtime/PLT addresses beyond named method bodies are not assigned the
nearest preceding MethodDef merely because its address is lower.

| O2 sample/lines | Mapped function and implication |
| --- | --- |
| 800954 ms, 21181–21192 | `P+0x40ca22`, `AssetLoader.RequestLoadImageAsync`; `JobQueue.Check`, `UISystem.Update`, `Application.Run`; bottom app return `0x804024d97 = A+0xbb4d97`, `AppMain.Main`. The UI job loop is active. |
| 813538 ms, 24416–24427 | `P+0x253683`, `UI2.Scene.Update`, through `SceneManager.UpdateScene`, `Application.onUpdateAnimations` and `UISystem.Update`. This is general scene updating, not a health-warning completion observation. |
| 825825 ms, 27711–27712 | PC `0x80e366dd8 = P+0xe2dd8`, `AnimationBlock.End`; caller `P+0x2e7247`, `UI2.ListPanelBase.SetScrollPosition`. This animation operation belongs to list scrolling; it does not identify the health-warning animation. |
| 858400 ms, 36005 onward | `A+0xd77a41`, `PadInfo.ReadData`, `PadManager.Update` and `AppMain.MainTask`, through PUI frame tasks. Pad processing continues. |
| **860736 ms, 36552–36564** | **Return `0x8037f0af2 = A+0x380af2`, `Settings.InitialSetup.PageAccountDummy.FinishRegisterNewUser`, MethodDef 25695**, under `UIManager.PushWizard`, settings-page/list construction and settings-definition parsing. Its caller is `RegisterNewUserFinished`. This is direct evidence of ongoing initial-setup progress. |
| 879103 ms, 41532 onward | `A+0xbb54a7`, `AppMain.MainTask`, via `FrameTaskManager.Update`, `UISystem.Update`, `Application.Run`. The main loop remains active near the window's end. |

**MEASURED (VM):** none of the 143 bounded samples identifies
`HealthWarningController.Start/Eval`, its positive-lock timer callback,
its animation completion, beta-warning callback or `allFinish`. Sampling
alone cannot exclude short callbacks. The positive setup stack and the
boot-state/source join below establish the earlier gate; absence of a
sampled health frame is not the sole argument.

### First unmet condition and its supplier

**MEASURED (VM):** O2:21290 identifies **SceShellUIBootManager / 0xcd**.
O2:21291–21292 polls **0x40000000**, mode **1**, returns **EBUSY / 16**,
and supplies a valid locked before/after value **0x1fbc26ff**. It has:

- **0x80 set:** initial setup has started.
- **0x100 clear:** initial setup has not completed.
- **0x40000000 clear:** health-warning execution has not started.
- **0x80000000 clear:** health-warning completion has not occurred.

No further BootManager B/R operation is retained before the limit. In
particular, the observer records no intervening BootManager state write
in that interval. The native caller **I+0xb599** is `GetBootEvent`.
A single executing-mask query is consistent with
`IsHealthWarningExecuting`'s closure **A+0xbc0ed0**: it short-circuits when
0x40000000 is clear, without asking for completion. It is not evidence that
`EvalHealthWarning` has reached its two entry polls.

**READ:** `BootManager`'s evaluator list, constructed at **A+0xbc0050**,
places **EvalInitialSetup** before the later **EvalHealthWarning** and
media evaluators. Delegate/GOT metadata joins identify that order.
`Evaluate` at **A+0x1204720** stops the list on the first false result.
`EvalInitialSetup` at **A+0xbbe9b0** returns true when **0x100** is set;
when **0x100** is clear and **0x80** is already set, it returns false at
**+0xbbe9df..+0xbbea0c**, without relaunching setup. This is exactly the
state in the locked snapshot. Thus the first demonstrated unsatisfied
prerequisite for reaching health-warning startup is **setup completion**,
not the controller's internal lock/animation/beta state.

**READ:** the ordinary setup route launches
`pssettings:play?mode=initialsetup`, installs a SettingsPlugin **unloaded**
handler at **A+0xbbebb3..+0xbbebc6**, and sets running bit **0x80** at
**+0xbbec6a..+0xbbec6f**. The handler, MethodDef **78118**,
`<EvalInitialSetup>b__46_0` at **A+0xbc0c80**, requests **0x100** through
`BootManager.SetEventFlag` (**A+0xbbd890**). The virtual callback slot is
also identified by named `SetUnloadedHandler` (**A+0xbbe420**), distinguishing
it from the separate loaded-handler slot. The immediate supplier is
therefore the **SettingsPlugin unloaded callback after wizard completion**,
then managed dispatch and the native EVF set, not an IPMI reply that
supplies health-warning bit 31.

**READ / MEASURED (VM):** the 860736-ms return is inside the success branch
of `FinishRegisterNewUser`: **A+0x380aed** calls `UIManager.PushWizard` for
`InitialSetup/data/initial_setup.xml`, page **complete**. The original
InitialSetup resource names the completion page and Start Now control.
V2:4469–4482 subsequently records focus/load of **complete**, V2:4494
records leaving it, and V2:4631 onward records SettingsPlugin unloading.
Private **frame-000250.ppm** shows the user-agreement page;
**frame-000270.ppm** shows **Your PS4 is Ready / Start Now**. Frame ordinals
are not assumed to be exact guest-uptime timestamps.

**MEASURED / ASSUMED — input timing:** P2:117 records a cross press at
**850313 ms** preceding the successful registration sample; P2:151 records
another at **910343 ms** after the sampled interval. Page progression,
registration, the Ready screen and plugin unloading are observed. The
specific cross that dismissed Ready is **not uniquely joined** by these
samples, so attributing it to the nominal 980-second press would be
ASSUMED. That nominal press is actually **P2:187, uptime 1014257 ms**, after
the first ShellUI already exited. Pad input drives the interactive wizard;
the evidence identifies no pending GPU/compositor, timer or IPMI answer
as the first unmet predicate in this interval. Transient registration
work is observed completing, rather than a demonstrated stuck reply.

### Kernel disposition and observer revision

**READ / MEASURED — no kernel change:** mask **0x40000000** is unsatisfied
by **0x1fbc26ff**. EBUSY is consistent with this state and with retail's
unsatisfied-poll fixture
[`t2_evf_named.expected`](../../tests/experiments/t2_evf_named.expected):133/139.
The trace and READ instead explain why the health-warning controller has
not started yet: initial setup still owns boot progress. They do not show
an incorrect EVF operation, missing syscall/ioctl, wrong registry value or
wrong IPMI return at this gate.

**Missing fact for the later phase:** the observer stops before the
**922058-ms** health-warning entry-poll pair. It does not measure the
subsequent warning-required/skip branch, controller state, completion
callback or successful native set. Full T2 retains failures and aggregate
successful syscall counts, not a replacement for that handle/mask/PC
history. Retail's later successful media sequence supplies no matched
contradictory kernel return. No kernel host test or speculative fix was
added.

**READ / validation:** the observer now retains raw bit-31 operations on
arbitrary handles only until BootManager discovery. Thereafter unrelated
handles aggregate, while BootManager-name operations, all masks on its
known handle, lifecycle rows and previously admitted B/R pairs remain
complete. A host replay of H2C's **20,000** printed B calls retains
**10,118**, including its one BootManager call, and moves **9,882** later
unrelated calls to aggregates. This is a replay of retained records, not a
new runtime measurement. The existing 20,000-selected-call bound, stack
sampling, END/error/drop and target-exit handling remain intact.

All **41** existing observer/harness/trace host tests pass, along with
exact-source staging, pointer-type lint, local DTrace syntax compilation
using private macOS type stand-ins, and `git diff --check`. Local syntax
checks do not validate FreeBSD FBT/CTF binding. Research material and all
original-userspace listings remain under `/private/tmp/s27-home2c-analysis/`.
No console experiment, S24 run, commit, Beads or protected-file change was
performed for this follow-up.

## Implementation: submit-time IPMI output prefill

2026-10-30 · `op-hdt.11` · branch `s27/home2`.

**MEASURED (retail):**
[`s27_ipmi_output_extent.expected`](../../tests/experiments/s27_ipmi_output_extent.expected),
sequences **9/10** and their **server_input** records, establishes that a
16-byte input and output capacities **64/4** produce control size **120**.
The packed message occupies **52** bytes. Output 0 starts at payload+52;
output 1 starts at payload+116. The server observes all 64/4 bytes matching
the client's current output buffers, with no bytes matching its receive
fill. Sequence 9 replies directly from these areas without writing them:
the client's output bytes, marker and saved-register image remain unchanged.
Sequence 10 leaves output 0 unwritten and explicitly writes count zero.
This is evidence for request prefill, in addition to the earlier full-length
reply-copy measurement; it supersedes the unresolved receive-area contents
discussed in [s27-user4.md](s27-user4.md).

**Implementation:** `sce_ipmi.c` now copies each output buffer's full
capacity at initial `0x320` submission, after copying the input data and
before publishing the request. The already charged reply allocation holds
the concatenated snapshot. Receive copies the packed wire message, then
this snapshot, then the control and operation result. Thus a successful
receive initializes every byte announced by `control.size`, preserving
bytes beyond that extent. There is no extra allocation or quota increase:
the existing 64-descriptor, aggregate `IPMI_PAYLOAD`, client sync-output,
server receive-envelope and owner/domain credit checks still precede
allocation and buffer copying.

**Forms covered / READ of our code and existing userspace evidence:**

- `0x320`, descriptor mode **1**, kind **0x8041**, including zero or multiple
  output descriptors.
- `0x320`, simple mode **0**, kind **0x8051**, which requires exactly one
  input and one output descriptor, including capacity zero.
- `0x241` was checked in both modes (**0x43/0x53**). Its
  `sce_ipmi_async` block has input descriptors, event fields and a context
  output, but no output-buffer descriptors or per-call output capacities.
  See [t2-ipmi-step57.md](t2-ipmi-step57.md), READ anchors
  `libSceIpmi` +0xcd0/+0x4850 and +0x2b10/+0x3220, and
  `sce_ipmi.h`/`ipmi_async_submit`. The configured async-output budget limits
  later `0x242` responses; client output descriptors arrive at `0x243`
  retrieval. No implemented async submit form carries the sync prefill
  shape, so no async wire change was made.

**Lifetime and errors:** the output snapshot uses `ipmi_in` and its exact
copy-in error, following the existing input-fault `cleanup` path. A fault
publishes no request, writes no client actual/result fields and releases
the allocation, credits and connection reference. Capacity zero does not
access its pointer. Receive remains `DELIVERING` during both copies, so a
server reply cannot replace the snapshot concurrently. A receive fault
returns the request to `QUEUED` and retains the original snapshot for retry.
Only a reply to a `DELIVERED` request replaces this storage. A matching
resumable invoke still compares the original wire identity and retains the
original request or completed reply; it does not capture a new output
prefill, add a reply budget or enqueue a second call.

**Host regressions:** four new tests in `tests/orbis/test_ipmi.py` cover the
measured +52/+116 offsets and 120-byte extent, distinct client/server fills,
client mutation after enqueue, unwritten receive-area replies, both sync
modes, empty and multiple outputs, interspersed zero capacities, inaccessible
zero-capacity pointers, faults in the first/second output at submit, credit
rollback and subsequent progress, and receive-tail copyout rollback. The
snapshot test fails against the previous kernel's stale `0xa5` receive tail.
Older host packing assertions now expect their actual client prefill; the
S22 comparison supplies the same `0xa5` client prefill as its recorded peer.
No measured `.expected` file was changed.

**Guest fixtures:** the raw status exchanges in `ipmi_client.c`/
`ipmi_server.c` and `ipmi_step3.c` previously expected stale receive `0xa5`
where their client status arrays were uninitialized. Those arrays now have
an explicit `0x6d` prefill and the servers expect it inside the announced
extent. Other guest expectations remain unchanged.

**Validation:** all **88** IPMI host/runner tests pass (`python3 -m unittest
discover -s tests/orbis -p 'test_ipmi*.py' -v`), as do all **15** extent-probe
host-double tests. All **66** module sources compile and link with the
existing pinned cross-build flags; CTF conversion/merge passes. IPMI also
compiles with `INVARIANTS`, `INVARIANT_SUPPORT` and `WITNESS`. The three
modified guest images build/link, and the step3 public-wrapper fixture
compiles. These guest images were not executed. Build scripts, exact
commands and logs are under `/private/tmp/s27-ipmi-prefill/`; module:
`/private/tmp/s27-ipmi-prefill/module/orbis.ko`, SHA-256
`a8cf69ff2c7dc90189e51a6d5a70b11e131ed497173a0665946e4614f9eb9bee`.
Contracts check (365 syscalls, 43 structs) and `git diff --check` pass.
No S24, commit, Beads,
architecture/ADR or protected build-input change was performed. Runtime
confirmation of ShellUI progress remains a supervisor step.

### Proposed chapter 08 amendment (not applied)

> **2026-10-30 — MEASURED request output prefill.** The retail
> `s27_ipmi_output_extent.expected` sequences 9/10 and `server_input`
> records establish that synchronous IPMI receive includes the client's
> submit-time output-buffer contents in the reserved output area. For a
> 16-byte input and capacities 64/4, the packed message is 52 bytes, the
> output buffers begin at +52/+116 and the delivered control extent is 120
> bytes. An unwritten reply referencing that area returns the client's own
> bytes. The implementation snapshots each capacity-bounded output at
> initial `0x320` submission and delivers it after the packed message,
> using the existing charged reply storage and input-copy fault rollback.
> Both descriptor (`0x8041`) and simple (`0x8051`) sync forms share this
> handling. The implemented async submit (`0x241`, `0x43/0x53`) has no
> output-buffer descriptors; its output buffers belong to later result
> retrieval. Receive faults retain the original snapshot, and matching
> resumable invokes retain the original request/reply without redispatch.
> Host regressions and module/guest builds pass; VM ShellUI acceptance is
> still unmeasured. Source and implementation details: `s27-home2.md`,
> “Implementation: submit-time IPMI output prefill.”
