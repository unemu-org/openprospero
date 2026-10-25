# T2: av_control through DISPLAY (op-mol.65, steps 1–2)

Investigation and implementation, 2026-10-25. **READ** means userspace caller evidence;
**OBSERVED** means the S24 VM trace, not retail; **ASSUMED** means proposed policy.
No Sony kernel image was read. The initial investigation performed no retail
operation; the later root read-only measurement is recorded below.

## Sources and boundary

- [DISPLAY investigation](t2-display-flag.md), [earlier AV inventory](t2-av-devices.md),
  [device rules](../architecture/07-files-devices.md); existing `sce_icc.c`,
  `sce_devact.c`, headless `sce_hid.c`, `sce_npdrm.c` and `sce_av.c` patterns.
- FW = `~/src/orbkit-dev/obj/ps4fw-11.00/11.00`; addresses below are image VAs
  in decrypted `SceSysAvControl.elf`, SHA-256
  `dd1e02351792434628c537adc49219a2b921df9f7e40b493d5142ef4dfb98ef7`.
  Checked with local x86-64 disassembly and ELF data references.
- Also checked `system/common/lib/libSceAvSetting.sprx` (SHA-256 `97be2b6d…6309e8a38`)
  and `libSceVideoOut.sprx` (`33a6f163…5155e2c1`), with orbdata's
  `measured/ps4/images/libSceAvSetting.sprx/{identity,kernel}.json` and
  `measured/ps4/libSceVideoOut/{kernel,structures}.json`.
  AvSetting is an IPC/shared-memory client; VideoOut uses `/dev/dce`, group 0x82.
  Neither adds av_control requests. A literal-path scan of 544 userspace ELFs
  found `/dev/av_control` only in SysAvControl; constructed paths/passed fds
  are outside that scan's proof.
- Run = `/private/tmp/op-evftrace/s24/{trace,stdout}.txt`; line numbers below
  refer to those exact files. The trace logs failed ioctls, not their buffers.

## Request inventory (READ)

SysAvControl caches an `O_RDWR` fd at `0x48af2f`, global `0x4c77d8`, getter
`0x48af80`. No device read/write/mmap is used by its AV wrappers.
All requests below are **INOUT**, except `VOID/0` rows. The numeric size is
the outer buffer size in bytes: pointers are 64-bit userspace addresses.
Padding is often uninitialized; no padding/output meaning is inferred.
`C+B` abbreviates `u32 crtc=0 @+0, u8 control @+4`; `F+U` means two u32s,
formatter @+0 and value @+4. Setters' copied-back outer bytes are ignored.
Unless specified otherwise their caller consumes only success/failure.

The normal initial set-mode queue at `0x420bc0`, task table `0x4c4e90`, and
22-task sequence at `0x492190` reach the following 29 distinct commands,
including startup and conditional branches after the S24 stopping point.
`I` = initialization, `M` = mode task, `H` = initial HDMI-state notification.

| Request | Size | Operation; layout and caller/task (wrapper VA) |
|---|---:|---|
| `0x20009a0a` | VOID/0 | CANCEL_VGA; I `av_control_init_dce_client` (`0x489210`). |
| `0xc0109a0e` | 16 | PLL_SET_DISPCLK; u32 requested clock @0, u32* result @8; I / clock wait (`0x48aa20`). Output zero retries, nonzero finishes wait; ioctl failure returns zero. I requests 70000. |
| `0xc0089a06` | 8 | ENABLE_DCFE_CLOCK; C+B; I / M task 0x10 (`0x489170`). Wrapper writes crtc=0 even when I passes crtc=1. |
| `0xc0049a0c` | 4 | PLL_SET_APLL; u32 selector 0/1; I (`0x48a950`), sequence 1 then 0 on success. |
| `0x20009a12` | VOID/0 | MPCT_SETUP; I (`0x48ac80`); logs error and continues. |
| `0xc0049a24` | 4 | NOTIFY_HDMI_CONNECT_STATE; u32 0/1; H task 0x36 (`0x489270`); error logged, next task still scheduled. |
| `0xc0609a23` | 96 | UPDATE_VMODE_PARAMS; M task 0x35 (`0x489400`); detailed input/output map below. Failure posts fatal notification and does **not** schedule the next task. |
| `0xc0089a28` | 8 | PRE_BLANK; C+B; M task 0x40 (`0x488bc0`). |
| `0xc0189a10` | 24 | DP_OFF; u64 zero @0, link-parameter pointer @8, byte 0 @16; conditional M task 2 (`0x4896c0`). No returned data read. |
| `0xc0089a02` | 8 | BLANK; C+B; M tasks 3/4 blank/unblank (`0x488b20`), also timed unblank. |
| `0xc0089a03` | 8 | ENABLE_DATA_REQ; C+B; M tasks 6/5 disable/enable (`0x4890d0`). |
| `0xc0089a01` | 8 | ENABLE_CRTC; C+B; M tasks 8/7 disable/enable (`0x488a80`). |
| `0xc0089a04` | 8 | SET_DBUFF; C+B; M task 0xb enable (`0x488e20`). |
| `0xc0089a05` | 8 | MASTER_UPDATE_LOCK; C+B; M tasks 0xd/0xe lock/unlock (`0x488ec0`). |
| `0xc0109a0d` | 16 | PLL_SET_PPLL; u32 crtc=0 @0, PLL selector @4, clock @8, byte flag @12; M task 0xf (`0x48a840`). Error posts fatal instead of advancing. |
| `0xc0189a07` | 24 | SET_TIMING; u32 crtc=0 @0, timing pointer @8, u32 colorimetry @16 (<13), byte-derived u32 selector @20 (<2); M task 0x12 (`0x488d00`). Timing is the caller's 0x58-byte mode-table row. Error posts fatal. |
| `0xc0089a1e` | 8 | BLND_ENABLE_PTI; C+B; M task 0x14 (`0x48aaf0`). |
| `0xc0089a29` | 8 | CHECK_READY_FLAG; u32* @0; M task 0x41 (`0x488c60`). Caller initializes output 0; exactly 1 sets boot bit **0x200000**, not DISPLAY. Error return ignored by this task; task advances regardless. |
| `0xc0089a08` | 8 | ENABLE_PREFETCH; C+B; M task 9 enable (`0x488f60`). |
| `0xc0089a1c` | 8 | FMT_SET_SRC; F+U; M task 0x1f (`0x48a440`). |
| `0xc0089a1a` | 8 | FMT_ENABLE_TRUNC; F+U (depth); conditional M task 0x20 (`0x489dd0`). |
| `0xc0049a1b` | 4 | FMT_DISABLE_TRUNC; u32 formatter; alternative M task 0x20 (`0x489ec0`). |
| `0xc0109a16` | 16 | FMT_SPATIAL_DITHER; byte enable @0, u32 formatter @4, config pointer @8; M task 0x22 (`0x489f80`). Caller constructs config starting at parameter block +0x178, u32 stores through +0x190; no output read. |
| `0xc0109a19` | 16 | FMT_CLAMP; byte enable @0, u32 formatter @4, config pointer @8; M task 0x21 (`0x48a530`). Caller constructs five u32 fields at parameter block +0x160..+0x170; no output read. |
| `0xc0089a13` | 8 | FMT_PIXEL_ENCODING; F+U; M task 0x23 (`0x48a260`). |
| `0xc0109a11` | 16 | DP_SET_MSA; u32 crtc=0 @0, byte selectors @4/@5, MSA pointer @8; M task 1 (`0x489790`, also task 0x13 in other sequences). Caller constructs packed MSA fields in parameter block +0x1ac..+0x1d8; no output read. |
| `0xc0189a0f` | 24 | DP_ON; u64 zero @0, link-parameter pointer @8, byte fast-training flag @16; conditional M task 1 (`0x4895f0`). Link-parameter builder `0x489940` writes through pointee +0x98; output ignored. |
| `0x20009a25` | VOID/0 | UPDATE_HDMI_CONNECT_STATE_BY_SETMODE; M task 0x37 (`0x489340`); error logged, advances. |
| `0xc0049a27` | 4 | BLND_DMIF_CLEAR_UF_INT; u32 selector=0; M task 0x3e (`0x48abc0`). |

The other nine commands in the earlier 38-command static inventory are not
in this normal boot queue: `0xc0089a09`, `0xc0089a14`, `0xc0089a15`,
`0xc00c9a17`, `0xc0109a18`, `0xc0089a1d`, `0xc0089a21`, `0xc0189a22`,
`0x20009a26` (early-control, extra formatter controls, CRC/test and SOC paths).
Presence of their wrappers is not a boot requirement or permission to stub them.

### UPDATE_VMODE_PARAMS, including every consumed output (READ)

`0x422bd0` passes timing pointer T=`0x516b5c` (0x58-byte copied table row),
five output pointers and by-value settings V (0x30 bytes, `0x516bb4`).
`0x489400` constructs this outer buffer; unknown semantic fields retain
their source offsets rather than invented names:

| Outer offset | Caller content / use |
|---|---|
| +0x00 | T pointer; caller supplies the selected timing row, no immediate output test. |
| +0x08/+0x0c | u32 zero-extensions of V byte +0x0e/+0x0d (colorimetry/range). |
| +0x10 | u32* `lt_req`; copied into controller state; DP_OFF/DP_ON run only if exactly 1. |
| +0x18/+0x1c/+0x20 | u32 from V byte +0x0c (encoding), V u32 +0x14 (depth), V u32 +0x18. |
| +0x28 | u32* HDMI-misc result; caller stores `(result != 1)` as `hdmi_misc_up_req`. |
| +0x30 | u32 V+0x28. |
| +0x38 | pointer to two u32s; low becomes `(low != 1)` = `vr_flg_up_req`; high becomes `vr_switch`. |
| +0x40 | u32* `csc_dir_req`; copied verbatim, distinguishes direct/skip/full HDMI config. |
| +0x48/+0x4c | u32 V+0x10 and V+8 (resolution enum). |
| +0x50 | u32* `hdr_dir_req`; copied verbatim, affects HDMI configuration. |
| +0x58 | u32 V+0x2c. Padding +0x24/+0x34/+0x5c has no caller-defined value. |

All five output destinations start zero (the VR pair is eight bytes).
Ioctl success returns wrapper status 0 and schedules onward at `0x422cf2`;
failure becomes `0x802a0001`, posting fatal event 0x12f at `0x422c8f`.
For HDMI config (`0x421f00`), misc/VR update flags force the full setup path;
CSC request 1 selects direct, 2 skips it; HDR request 1 also requests setup.
None of these outputs sets DISPLAY directly.

## Events and the observed stop

**READ:** AvSetting core's five-entry registration at `0x403322..0x4033cd`
uses 32-byte Sony kevents (ident u64, filter i16, flags u16, fflags u32,
data i64, udata u64). The batch is:

| ident | filter | flags | fflags / data / udata |
|---|---:|---:|---|
| 1 | -19 (Sony-specific; full meaning unresolved) | EV_ADD=1 | 0x10 / 123 / 0 |
| 1 | EVFILT_USER=-11 | EV_ADD\|EV_CLEAR=0x21 | 77 / 88 / 0 |
| 4 | EVFILT_READ=-1 | EV_ADD=1 | 0 / 0 / 0 |
| 3 | EVFILT_READ=-1 | EV_ADD=1 | 0 / 0 / 0 |
| mbus fd | EVFILT_READ=-1 | EV_ADD=1 | 0 / 0 / 0 |

The literal 4/3 come from UMD helpers `0x4385f0/0x438600`; these return
constants, not open results. The event consumer invokes UMD message retrieval
for either ident. In S24 fd 3 is the main kqueue and fd 4 is av_control:
do not infer an av_control read-message ABI from this descriptor collision.
The current adapter rejects unknown filter -19 (`sce_event.c`), explaining
the first registration failure; later entries' success is not established.
The -19 consumer compares high bits of fflags and calls `0x407550` on change.
**OBSERVED r67:** accepting an idle -19 causes an indefinite startup wait;
registration must keep failing EINVAL. Its event meaning and payload are **OPEN**.

Separately, the main event loop registers USER events with ADD|CLEAR.
`av_control_schedule_self` posts ident **0xc9**, USER, NOTE_TRIGGER=0x01000000;
its handler advances one queued task. Final task 0x18 at `0x421e80` posts
USER ident **0x12d** via `0x41ef40`; handler `0x401900` sets completion word
`0x4c81e0=1`. `avsetting_set_mode` (`0x400740`) waits for that word after
`0x41f460` succeeds, then sets **SceBootStatusFlags 0x8** at `0x40083e`.
There is no connected-sink predicate at this setter. Fatal ident 0x12f's
handler is empty; it does not release that wait. Do not fabricate a driver
DISPLAY/completion interrupt: these two USER events are generated by userspace.
Conditional timed unblank uses TIMER=-7, ident 0x133, ADD|ONESHOT=0x11,
fflags=0/data=3000 (milliseconds); cancellation uses EV_DELETE=2.
Its timeout handler unblanks (`0x4216d0`); final done does not wait for it.

**OBSERVED call order**, interleaved across threads:

1. `trace:54–56`: open av_control fd 4; CANCEL_VGA fails ENOTTY, then DISPCLK.
   DISPCLK is attempted **12 times** through line 150, all ENOTTY; startup
   logs timeout count=11. Core initialization runs concurrently.
2. `trace:80–135`: mbus fd 6 and scanin open, initial disconnected snapshot,
   `/dev/dce` open ENOENT (117); AvSetting's five-entry kevent on kq 12
   returns EINVAL (135). `stdout:40–41` logs `coreSetupKqueueEvent` failure;
   control flow still creates its polling thread and continues.
3. `trace:151–158`: DCFE enable twice, APLL(1), HDMI open/configuration,
   MPCT_SETUP, NOTIFY_HDMI_CONNECT_STATE(0); the av_control calls all ENOTTY.
   APLL failure skips its later selector-0 and extra DCFE calls.
4. `stdout:79–87`: selected **1080P_5994, RGB444 full CERGB, 24bpp, 16:9**;
   at `trace:200` UPDATE_VMODE_PARAMS fails ENOTTY. Its fatal branch stops
   the task chain before PRE_BLANK, pixel PLL, timing and final done event.
5. No DISPLAY setter occurs during the roughly 300-second observation.
   GnmCompositor waits for GPU|DISPLAY=0xa; ShellUI waits for compositor=0x4.
   The later 0x100000/0x400000 AV bits are not mode completion.

**READ order beyond the stop:** update → preblank → clear internal flag →
conditional HDMI init → DP off → blank → DCE flip-start → data off → CRTC off
→ dbuff/lock → pixel PLL → DCFE → timing → PTI → CRTC on → ready query
→ prefetch/unlock → formatter source/trunc/dither/clamp/encoding → DP on
→ update connection → HDMI config → data on → DCE flip-finish → unblank
→ clear underflow → internal flag → USER done. DP tasks depend on `lt_req`.
DCE flip-start/finish failures log and advance; they are not permission to
claim functional VideoOut. Pixel PLL, timing and update failures stop advancement.

## Proposed minimum headless contract

Prefer **explicitly disconnected with a configured virtual 1080p timing**.
**READ:** the existing disconnect path already selects the 1080P_5994 default
and queues all the way to the same unconditional done task. **ASSUMED:**
virtual configuration can complete without a physical transmitter/scanout.
This is a proposed boot model; S24 has not demonstrated its completion.

- **ASSUMED:** supported state changes return transport 0, validate full command
  and caller-touched fields, and record requested/committed virtual mode.
  Keep blank, enable, lock, prefetch, clocks and formatter state coherent;
  apply the 0x58-byte caller timing at unlock, without mapping hardware.
- **READ:** clock output must be nonzero to terminate retries; **ASSUMED:**
  return u32 1 after accepting a supported virtual clock (startup 70000).
  **READ:** ready query reads u32; **ASSUMED:** return 1 once supported timing
  is staged and CRTC enabled, 0 beforehand (the query precedes unlock/commit).
  No CRC is synthesized.
- **ASSUMED:** UPDATE outputs for this disconnected profile: `lt_req=0`,
  HDMI-misc result=1, VR pair={1,0}, CSC=2, HDR=0. **READ:** these suppress
  physical link retraining and unnecessary HDMI updates. They are not retail
  replies; test first-mode as well as repeated-mode behavior before adopting.
- **READ:** retain disconnected HDMI state 0, no EDID, topology 1/2, DP ff/1b
  (existing retail fixtures); EDID must still fail **0x80370009**, untouched
  outputs. **ASSUMED:** retain one mbus disconnected record per open, then
  silence; READ layout is system=9/event=0/payload=0, 48-byte whole records.
- **ASSUMED:** permit the actual idle subscriptions, including av_control
  EVFILT_READ if that literal fd collision persists, with no read readiness.
  **OBSERVED r67 correction:** filter -19 registration must fail EINVAL;
  admitting a never-firing subscription stalls AvSetting. Its meaning remains
  **OPEN**. Deliver mbus readiness exactly while a record is queued; never
  generate periodic hotplug/completion events. **READ:** preserve USER triggers
  0xc9 and 0x12d and their ADD|CLEAR behavior; queued triggers must survive
  before the waiter sleeps.
- Connected alternative: **ASSUMED** mbus event=1 and HDMI state=2 would need
  mutually consistent synthetic EDID and parsed monitor capabilities, then
  virtual link state and appropriate `lt_req` transitions. **READ:** connection
  enters monitor/EDID handling (`0x4067e0`, `0x40a9f0`, `0x416dd0`);
  it adds dependencies without bypassing update/timing/done. The parsed 0x144
  monitor buffer is not fully decoded; do not call a zero-filled block valid.

Follow chapter 07: Sony sysvec checks at every operation (including inherited
fds), 0600 nodes, cdevpriv holds across exec/close, bounded diagnostics,
exact command matching, bounded copyin/copyout and no retained user pointers.
**ASSUMED policy:** malformed supported requests fail EINVAL/EFAULT; unknown
or unsupported commands fail ENOTTY, stream/mmap remain unsupported. These
are implementation policies, not measured retail errno claims. In particular,
preserve the measured unplugged EDID failure; never blanket-succeed all 0x9a.

## Retail measurement and test plan

No av_control ioctl is currently established as an eligible read-only **title**
probe. Retail inventory gives uid/gid 0/0, mode 0600; an ordinary unprivileged
title cannot open it. No title-open success/capability evidence was supplied;
a privileged payload is a different access context. Do not bypass access or
borrow SysAvControl's fd. CHECK_READY_FLAG is a u32-output candidate only
after independent open and non-destructive semantics are established; names
and INOUT encoding do not establish that. CRC commands are not boot probes.

1. Before implementation, inspect/trace all five registration entries and
   USER delivery separately; resolve -19 admission and literal fd 4 handling.
   Re-run with logged request identities and sanitized field summaries.
2. Future handler tests: state sequence through commit, 70000 clock result,
   ready-before/after, exact five output extents, invalid pointers/padding,
   malformed command sizes, Sony isolation, inherited fd/exec/unload lifetime.
3. Exercise both disconnected first boot and repeated 1080p requests; inject
   failure at update, PPLL and timing and assert no done/DISPLAY. Check idle
   mbus has no wake storm and that USER triggers are not lost/coalesced wrongly.
4. S24 acceptance: actual original SysAvControl reaches final task → USER 0x12d
   → its own 0x8 setter; GnmCompositor's 0xa wait returns. Preserve unplugged
   EDID/unsupported-operation failures. Record the next DCE/GC failure separately;
   DISPLAY completion alone does not establish compositor or ShellUI readiness.


## Implementation

Step 2 implements the disconnected virtual profile in `sce_av.c`; the 29
boot-queue command identities are named in `sce_av.h` and recorded in
`contracts/orbis/devices.toml`. All virtual state and output policies below
remain **ASSUMED**, not measured retail behavior.

- Each open control file owns active and staged state under its cdevpriv mutex.
  Lock copies active state into staging; unlock commits it. Blank, CRTC/data,
  dbuff, DCFE, prefetch, PTI, PLLs, timing, DP and three formatters are recorded.
  Formatter operations after unlock update active state. No user address or
  caller padding is retained. Last close releases state; inherited files and
  knotes retain the module hold across Sony/native exec.
- The minimum timing policy accepts progressive 1920×1080 extents and PLL
  14836/14850 (10 kHz units); DISPCLK accepts startup 70000 and writes one u32
  equal to 1. **READ extension:** table `0x49df00` has 0x58-byte rows, clock at
  +0, active extents calculated as u32(+8) minus u32(+12), and u32(+28) minus
  u32(+32). The 1080P_5994 row starts with 14836/2199/2112/192 and
  1124/1121/41 at +24. Geometry, clock, CRTC and documented selector bounds
  are checked; unexplained fields remain opaque. SET_TIMING requires a lock
  and matching PPLL. Ready examines staging while locked, active otherwise;
  timing + enabled CRTC + accepted clocks are required, independent of blank.
- UPDATE copies the input timing and caller-defined settings, returning exactly
  lt=0, misc=1, VR={1,0}, CSC=2, HDR=0 to their nested destinations. Copy faults
  return EFAULT before state mutation; earlier successful nested outputs can
  remain written when a later destination faults (ordinary copyout semantics).
  Nested transfer bounds: timing 88, link 156, MSA 48, dither 28, clamp 20 bytes.
  Native ioctl owns the bounded outer transfer; setters preserve its bytes.
- Unimplemented/CRC commands remain ENOTTY. A known operation with altered
  direction/size reaching the cdev returns EINVAL; inaccessible buffers give
  EFAULT. Native `sys_ioctl` still rejects structurally invalid zero-size
  IN/OUT encodings with ENOTTY before device dispatch. The tests distinguish
  this transport rule from device validation. Diagnostics are capped at 16
  operation identities plus one saturation line per node per load.
- HDMI no-sink EDID still fails 0x80370009 without output writes; state/topology/
  DP and the single whole disconnected mbus record are unchanged. av_control
  now admits an idle READ knote. mbus readiness remains tied to its queued
  snapshot. No hotplug, CRC, scanout or completion event is synthesized.
- The initial implementation admitted Sony filter -19 as a never-ready
  subscription. **OBSERVED r67 regression:** this makes AvSetting wait forever
  before its IPMI server is available. That admission is reverted: -19 again
  fails EINVAL through the original unknown-filter path. Its meaning remains
  **OPEN**. USER still passes unchanged to native kqueue; AV READ support stays.
- Self-only `debug.sce_av_fail` accepts one u32 command (UPDATE, PPLL or TIMING),
  returning EIO once on the next matching validated request; 0 cancels it.
  It is test-only, process-image local, fresh after fork/exec, and cannot affect
  another process. Injected failure precedes outputs and state mutation.

Guest coverage in `av_control_test.h` (called by `av_devices.c`) exercises first
and repeated mode programming, before/after readiness, all 29 command shapes,
output guards, padding, faults, unsupported CRC, rejection of the five-entry
batch containing -19 and separate registration of its four supported entries,
queued/repeated USER 0xc9/0x12d, idle subscriptions and Sony/native inherited
exec. Injection tests model the caller abort and observe no USER done event;
they do **not** independently prove the original SysAvControl DISPLAY setter.
Host execution of the production handlers also compares active/staged state,
verifies no commit before unlock, copied timing ownership and mutation-free
failures. Existing AV/scanin tests cover signal/exit cleanup and unload holds.

Initial implementation validation (before r67): all 44 module translation
units compiled with real FreeBSD kernel flags and linked in private scratch; 626 Orbis host tests (8 environment skips),
117 contract host tests and 71 experiment host tests passed. The final AV host
rerun includes sanitizer execution and diagnostic-saturation assertions.
`contracts.py check` and `git diff --check` passed. The focused 8-CPU VM ran
setup, events, AV and scanin: **11/11 checks passed**, including both signal and
killed-reader cleanup. The supervisor subsequently committed that implementation
as `1f985fc`; the r67 correction below is left uncommitted. No bd or remote
sync runs as part of the correction.

## Retail ready-flag measurement

**MEASURED, root read-only probe, 2026-10-25:** CHECK_READY_FLAG returned rc 0
and u32 word 0 on a fresh O_RDONLY av_control fd in three states: monitor
powered off, monitor powered on, and HDMI unplugged. Guards stayed unchanged.
Source: `tests/experiments/t2_avctl_readonly.expected` on branch
`t2/avctl-probe`. The per-open virtual model's fresh-fd result 0 is consistent
with this measurement. Ready=1 after virtual timing/enable remains **ASSUMED**;
this probe does not establish a global display-ready interpretation.

## S24 r67 regression and correction (OBSERVED)

The supervisor's real-harness logs are authoritative:
`~/src/orbkit-dev/obj/s24/runs/r66/{stdout,terminal,klog,trace}.txt` and the
corresponding `r67` directory. r67 ran implementation commit `1f985fc`.

- **r66 (main):** after `[AvSetting core:1547] wait for hdmi event` and
  `GET_HDMI_STATE failed`, stdout line 42 reports
  `coreSetupKqueueEvent() error: 0x809a00ff`. SysAvControl continues to mode
  selection (`1080P_5994`, lines 81/83) and UPDATE_VMODE_PARAMS (line 85).
- **r67:** stdout lines 26–28 stop after the HDMI wait/failed state query;
  mode selection is never reached. AvSetting's IPMI server never comes up.
  SysCore's terminal line 13 reports
  `initInstance IPMI client connection failed: 0x80020036` and stalls early.
- **Conclusion:** accepting a never-firing -19 subscription makes AvSetting
  wait forever. The EINVAL registration path is what allowed startup to
  continue in r66. Filter -19's full meaning remains **OPEN**; no idle
  subscription or fabricated change event is justified.

The correction restores the pre-implementation event adapter behavior for
-19 and preserves the av_control device, READ subscriptions and native USER
handling. Guest tests assert EINVAL for the five-entry batch and EV_ERROR
EINVAL with the original Sony filter/ident, then separately test the four
supported subscriptions and USER 0xc9/0x12d delivery.

Correction validation: all 44 module translation units compiled and linked
with real kernel flags. Host suites passed: 626 Orbis tests (8 environment
skips), 117 contract tests and 71 experiment tests. `contracts.py check` and
`git diff --check` passed. The focused 8-CPU VM setup/AV/events run passed
**10/10 checks**, including the new -19 rejection assertions, supported READ
subscriptions and USER triggers. Scratch logs are in `/private/tmp/op-avctl-r67`;
both scratch disk images were deleted after shutdown. The AV device code is
unchanged by this correction.

Earlier worker UFS/offline S24 adapter runs under
`/private/tmp/op-avctl-step2` differed from the real harness. They are not
acceptance evidence and must not be used to diagnose the real startup path.

## S24 re-run (r68, 2026-10-25)

Run `obj/s24/runs/r68`, branch t2/av-control with the -19 admission reverted. MEASURED in the VM:
SysAvControl selects `1080P_5994 RGB444 CERGB 24bpp`, logs the UPDATE outputs
`lt_req=0 hdmi_misc_up_req=0 vr_flg_up_req=0 vr_switch=0 csc_dir_req=2 hdr_dir_req=0`, and runs
the mode queue to the end. Its own setter publishes SceBootStatusFlags **0x8** (and 0x200000 from
the ready query); the driver never sets DISPLAY itself. Failures that the queue logs and passes:
`/dev/dce` open (flip_set_mode_start), HDMI video/audio config and ASP ioctls `ENOTTY`.
GnmCompositor's wait for 0xa returns. It then opens `/dev/dmem0-2` and fails
`mmap(0xffc000000, 0x1000000, prot 0x30, flags 0x15800011)` with `EINVAL`, reports through
mdbg_service and dies with SIGILL. ShellUI still waits for 0x4. Next: op-mol.66.

**Update 2026-10-25 (op-mol.74):** the r67 conclusion that filter -19 must stay EINVAL was drawn from a
direct launch without mini-syscore's UMD socket. With mini-syscore, -19 is admitted as an idle
subscription and the whole batch registers (`t2-kq-filter19.md`, S24 r80).
