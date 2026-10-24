# T2 — headless Sony HID focus

2026-10-24, branch `t2/hid`. Owner decision: provide a Sony `/dev/hid`
with no input source, retaining the initialization and application-focus
behaviour required by SysCore's Mbus application manager.

**READ** is derived from supplied 11.00 userspace or repository source.
**MEASURED-S24** is the existing OpenProspero capture, not retail evidence.
**ASSUMED** is the explicitly chosen headless compatibility policy.
**OPEN** identifies retail semantics not established by those sources.
No console probe was run, no retail kernel was read, and no Sony code,
decompilation listings or binary bytes are reproduced here.

## Inputs and method

Read [t2-app-spawn.md](t2-app-spawn.md) first. Firmware root **F** is
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/ps4fw-11.00/11.00`;
capture root **R** is
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24/runs/r57-view`.
Use `tests/orbis/dynlib_oracle.py`'s `Image` to resolve dynamic imports and
PLT relocations, then inspect callers with `llvm-objdump -d
--no-show-raw-insn`. Addresses below are image-relative. The local
orbdata `external/ps4libdoc/known-names.json` supplies names, checked against
11.00 NIDs; names alone are not layout evidence. Scan all supplied ELF
images for the exact device pathname and imports of HidControl exports.
Direct pathname holders are ShellCore, HidControl, Pad, Move, Keyboard,
Mouse, ShellUI (`NPXS20001/eboot.bin`), `mini-syscore.elf` and `safemode.elf`. Dynamic HidControl consumers are SysCore and orbis_audiod; ShellCore
has an embedded copy of the same wrapper family.

**MEASURED-S24:** `R/trace.txt:1501` SysCore, `1746` audiod, `3025/3029`
ShellCore, and `6402` SysCore all fail `open("/dev/hid", O_RDONLY)` with
ENOENT. `R/terminal.txt:167–180` reports the application-focus failure and
Mbus `0x809b00ff`. No successful HID descriptor or HID ioctl payload exists
in this capture. In particular, it cannot establish that every statically
available control below executes during boot. The application launch
continuation is READ, not a measured ioctl sequence.

## SysCore, Mbus and layouts, in our own words

**READ:** libSceMbus provides the application-management client interface;
SysCore's server resolves the application to its primary process and performs
the HID operation. SysCore's `+0x5b4c0` lazily calls HidControl `+0x100`.
That initializer opens the device read-only, caches the descriptor and marks
it initialized only on success; it issues no initialization ioctl. Failure
returns libc `-1`, which the Mbus start-application error path converts to
`0x809b00ff`. Opening the node permits the next, independently failing,
focus operation to execute.

**READ:** `+0x5b4f7…+0x5b53b` clears a 20-byte record, resolves the primary
PID, and supplies selector 3 to HidControl `+0x420`. A valid primary PID
produces count 1 and that PID, followed by three zero words. On the captured
launch the expected list is `{1, 1079, 0, 0, 0}`; it is inferred from the
caller, not captured from an ioctl. An unavailable primary process produces
count 0. SysCore also constructs process-focus lists at `+0x5b370/+0x5b410`
(selector 3), `+0x5c340/+0x5c3d0` (selector 1), and `+0x5c780` (selector 0).
The list form clamps supplied counts to four and copies that many PID words.
A single-process form writes count 1 plus the resolved PID, or count 0.

**READ:** both wrapper variants use **IN** command `0x80184808`, even though
the argument contains a pointer. Outer offsets: u32 selector +0, padding +4,
u64 userspace pointer +8, byte +16 distinguishing process (0, wrapper
`+0x3b0`) from application (1, wrapper `+0x420`), trailing padding through
+23. The nested record is signed count +0 and four signed PID words +4…+16.
Padding is uninitialized and cannot be validated as zero. SysCore's frame
allocations and list construction establish the 20-byte nested width.

**READ:** no focus getter is present in this family. The apparent getters
`0x80104801/0c/1c/4b` are physical-device queries, not ownership readback:
SysCore `+0x614a5` consumes device-info byte +36, `+0x8270a` consumes a battery
word plus byte +4, the spark paths consume connection data, and `+0x5b890`
uses a 0x202-byte device-name buffer. Returning focus lists through one of
these queries would invent an ABI. Stored focus is verified directly in host
execution of production handlers; the guest verifies accepted requests and
consistent absence replies. Exact full physical-query output widths remain
OPEN and are not copied out by this driver.

## HidControl inventory (READ)

All commands use group `'H'`. The widths below describe the outer transport,
not nested output. `id` is a physical-device key; `P` is a u64 user pointer.
Inputs and outputs behind pointers remain user addresses despite IOC_IN.
These are every wrapper in the supplied HidControl, including controls
statically available but not proven to execute at boot. SysCore imports
all rows marked **S**, audiod imports **A**, ShellCore embeds the family.

| Wrapper offset | Command | Outer layout and purpose | Caller / headless disposition |
|---|---|---|---|
| 100 | none | O_RDONLY open, cached initialized flag | S, A; supported |
| 150 | 80084805 | two u32, connect port | S; ENOTTY |
| 1b0 | 80084806 | two u32, disconnect port | S; ENOTTY |
| 210 | 800c480a | three u32, connect handle | S; ENOTTY |
| 270 | 800c480b | two u32 plus -1, disconnect handle | S; ENOTTY |
| 2e0 | 80044807 | u32 id, disconnect device | S; ENOTTY |
| 340 | 80104801 | id +0, P +8, device info query | S; ENODEV |
| 3b0 / 420 | 80184808 | selector +0, P +8, byte 0/1 +16, focus lists | S; stored |
| 490 | 8010480c | id +0, subtype 1 +4, P +8, battery query | S; ENODEV |
| 500 | 8010484b | id +0, P +8, device name query | S; ENODEV |
| 570 | 8010481f | id +0, P +8, Jedi state | not imported by S/A; ENOTTY |
| 5e0 | 8010483d | id +0, P +8, Jedi volume gain | A; ENOTTY |
| 650 | 8008483e | two u32, Jedi audio output path | A; ENOTTY |
| 6b0 | 80104842 | id +0, word 1 +4, P +8, Jedi extension info | not imported by S/A; ENOTTY |
| 720 | 8010481c | id +0, P +8, spark state | S; ENODEV |
| 790 | 800c480d | three u32, handle state | S; ENOTTY |
| 7f0 | 80084824 | two u32, user color | S; ENOTTY |
| 860 | 8020483f | u16 keys +4/+6, u32 count +8 (1..8), P +16, word 1 +24 | not imported by S/A; ENOTTY |
| 930 | 8010484c | key +0, P +8, device-id query | not imported by S/A; ENOTTY |
| 9a0 | 8010484a | caller word +0, P +8, revoke list | not imported by S/A; ENOTTY |

Audiod initializes at `+0x477`, selects audio path at `+0xa33a`, and supplies
volume bytes at `+0x10a40/+0x10a87`. Those are hardware operations, not
initialization requirements. SysCore's acquisition/port/handle/color paths
are also device operations; success would incorrectly claim a connected pad.

## Other direct HID libraries (READ inventory)

These libraries are loaded by boot services and applications (including
ShellUI), and can reach the same descriptor without HidControl. This table
records **all distinct literal HID command identities** in their executable
code, with the first callsite and nearest exported function as a navigation
aid. It deliberately over-approximates boot/launch reachability: the capture
stops at opens, and per-device APIs are conditional. Every command not in the
supported list above is refused with ENOTTY; there is no input-registration,
rumble, motion, keyboard or mouse producer. Encoded size and direction are
part of each command identity. For example `8008` means 8-byte IN, `8010`
16-byte IN, `c018` 24-byte INOUT; it does not give nested buffer sizes.

| Library | Command | First site / exported entry context |
|---|---|---|
| Pad | `80204829` | `+0x489` / scePadInit |
| Pad | `80084803` | `+0x81c` / scePadOpen |
| Pad | `8030482e` | `+0xfae` / scePadGetHandle |
| Pad | `80104823` | `+0x1a09` / scePadGetHandle |
| Pad | `8010482f` | `+0x2bb1` / scePadSetTiltCorrectionState |
| Pad | `80184822` | `+0x2f90` / scePadSetVibration |
| Pad | `80104821` | `+0x30d4` / scePadSetLightBar |
| Pad | `80104839` | `+0x322b` / scePadSetLightBarForTracker |
| Pad | `80044825` | `+0x3351` / scePadResetLightBar |
| Pad | `80184826` | `+0x35e4` / scePadIsMoveConnected |
| Pad | `8010480e` | `+0x3725` / scePadGetControllerInformation |
| Pad | `80184845` | `+0x4538` / scePadGetFeatureReport |
| Pad | `80104841` | `+0x4b85` / scePadSetExtensionReport |
| Pad | `80104842` | `+0x4ca9` / scePadGetExtensionUnitInfo |
| Pad | `80044846` | `+0x4d9e` / scePadSetVrTrackingMode |
| Pad | `80084804` | `+0x557d` / scePadSetConnection |
| Pad | `80084805` | `+0x55dd` / scePadConnectPort |
| Pad | `80084806` | `+0x563d` / scePadDisconnectPort |
| Pad | `80044807` | `+0x5697` / scePadDisconnectDevice |
| Pad | `80104801` | `+0x5703` / scePadGetDeviceInfo |
| Pad | `80084824` | `+0x5790` / scePadSetUserColor |
| Pad | `80084827` | `+0x5857` / scePadDisableVibration |
| Pad | `8008483c` | `+0x58fd` / scePadSetLightBarBaseBrightness |
| Pad | `80104840` | `+0x59a8` / scePadSetLightBarBlinking |
| Pad | `c018482a` | `+0x5b19` / scePadVertualDeviceAddDevice |
| Pad | `8004482b` | `+0x5c56` / scePadVirtualDeviceDeleteDevice |
| Pad | `8010482c` | `+0x5da8` / scePadVirtualDeviceInsertData |
| Pad | `80384830` | `+0x5e87` / scePadVirtualDeviceGetRemoteSetting |
| Pad | `80084809` | `+0x5f6a` / scePadSetProcessPrivilege |
| Pad | `80044851` | `+0x5fca` / scePadVirtualDeviceDisableButtonRemapping |
| Pad | `80184808` | `+0x602d` / scePadSetProcessFocus |
| Pad | `8010480f` | `+0x60a3` / scePadGetIdleCount |
| Pad | `80044828` | `+0x6107` / scePadSetAutoPowerOffCount |
| Pad | `80044811` | `+0x6167` / scePadSetLoginUserNumber |
| Pad | `8004481e` | `+0x61ca` / scePadEnableUsbConnection |
| Pad | `8004481b` | `+0x622a` / scePadEnableAutoDetect |
| Pad | `80084818` | `+0x631d` / scePadShareOutputData |
| Pad | `8010482d` | `+0x647f` / scePadGetInfo |
| Pad | `80104817` | `+0x6af9` / scePadGetVersionInfo |
| Pad | `80104812` | `+0x6bc4` / scePadSetButtonRemappingInfo |
| Pad | `80084813` | `+0x6c51` / scePadSetProcessPrivilegeOfButtonRemapping |
| Pad | `80044816` | `+0x6cf1` / scePadSetForceIntercepted |
| Pad | `80044847` | `+0x6d6d` / scePadIsLightBarBaseBrightnessControllable |
| Pad | `80084849` | `+0x6de7` / scePadSwitchConnection |
| Pad | `8010480c` | `+0x73d2` / UeUUvNOgXKU |
| Pad | `8004484e` | `+0x7745` / scePadStartRecording |
| Pad | `80044850` | `+0x780a` / scePadSetShareButtonMaskForRemotePlay |
| Pad | `80044852` | `+0x786a` / KY0hSB+Uyfo |
| Pad | `80184855` | `+0x78ce` / EvnKphv6uA0 |
| Move | `80104837` | `+0x546` / sceMoveInit |
| Move | `80084803` | `+0x16d1` / sceMoveClose |
| Move | `800c4802` | `+0x180c` / sceMoveOpen |
| Move | `c0204834` | `+0x1e9c` / sceMoveReadStateLatest |
| Move | `80104839` | `+0x2dea` / sceMoveSetLightSphere |
| Move | `80044825` | `+0x2f4f` / sceMoveResetLightSphere |
| Move | `8018483a` | `+0x3881` / sceMoveSetExtensionPortOutput |
| Move | `8010480e` | `+0x3cbb` / sceMoveGetBluetoothAddress |
| Move | `80104817` | `+0x3e09` / sceMoveIsReproductionModel |
| Keyboard | `80084803` | `+0x457` / sceKeyboardOpen |
| Keyboard | `80104801` | `+0xacb` / vob3PZretTg |
| Keyboard | `8010480e` | `+0x10bf` / sceKeyboardGetConnection |
| Keyboard | `80084848` | `+0x1207` / l76jptHfizM |
| Keyboard | `80084809` | `+0x157a` / sceKeyboardSetProcessPrivilege |
| Keyboard | `80084805` | `+0x160d` / sceKeyboardConnectPort |
| Keyboard | `80084806` | `+0x166d` / sceKeyboardDisconnectPort |
| Keyboard | `80044807` | `+0x16c7` / sceKeyboardDisconnectDevice |
| Keyboard | `80184808` | `+0x179d` / sceKeyboardSetProcessFocus |
| Keyboard | `80044853` | `+0x1805` / RRkstQffADU |
| Keyboard | `c018482a` | `+0x18e0` / RV-uFDJUkFQ |
| Keyboard | `8004482b` | `+0x1946` / KoGcympb138 |
| Keyboard | `80104854` | `+0x1afb` / vNgwsjbEeug |
| Mouse | `80084803` | `+0x3ec` / sceMouseOpen |
| Mouse | `80104801` | `+0x12bc` / sceMouseRead |
| Mouse | `80084809` | `+0x195a` / sceMouseSetProcessPrivilege |
| Mouse | `800c4843` | `+0x19e6` / sceMouseSetHandType |
| Mouse | `800c4844` | `+0x1a8d` / sceMouseSetPointerSpeed |
| Mouse | `80084805` | `+0x1b3d` / sceMouseConnectPort |
| Mouse | `80084806` | `+0x1b9d` / sceMouseDisconnectPort |
| Mouse | `80044807` | `+0x1bf7` / sceMouseDisconnectDevice |

## Embedded application and fallback callers (READ)

A complete pathname scan also finds static copies in the launched ShellUI
and the two supplied fallback executables. These are not additional S24
successful opens. ShellUI contains the same complete HidControl family at
`+0x533970` (connect-port command `+0x5339f5`), plus an embedded
Keyboard implementation. Its distinct Keyboard commands are
`80084803, 80104801, 8010480e, 80084848, 80084809, 80084805,
80084806, 80044807, 80184808, 80044853, c018482a, 8004482b,
80104854`, matching the standalone library inventory above. First sites
include `+0x16a287` (open registration), `+0x16b3aa` (process privilege),
`+0x16b5cd` (selector-1 process focus), `+0x16b635` (inline word 1),
and `+0x16b92b` (key +0, nested pointer +8). They are conditional APIs;
ShellUI never execed in r57. In particular, the Pad/Keyboard low-level
focus wrappers leave byte +16 uninitialized, unlike HidControl: this
implementation accepts only the two explicitly initialized HidControl
modes, rather than attributing meaning to arbitrary stack padding from
those separate entry points.

| Supplied fallback | Command / site relative to 0x400000 base | READ outer layout and disposition |
|---|---|---|
| mini-syscore | `8004484f` / `+0x4552` | O_RDWR open with retries, 4-byte caller word, ioctl then close; ENOTTY; control semantics OPEN |
| safemode | `80204829` / `+0x1687f6` | 32-byte IN: selector +0, buffer pointer +8, count 1 +16, second pointer +24; input query, ENOTTY |
| safemode | `8010481d` / `+0x1688f4` and three following sites | 16-byte IN: port 0..3 +0, pointer +8 to a 4-byte control word initialized to 0x1d170c; ENOTTY |

For comparison, Pad's `80204829` at `+0x489` has the same selector / two
pointers / count form and consumes the returned positive ioctl result as
a sample count. No samples can exist in the headless model; this unadmitted
input-query API is refused rather than populated with a fictitious pad.
The fallback control words are recorded as caller inputs, never replayed
as output. Candidate constants in shader/data regions (for example
ShellUI `c0034800`) were excluded after checking that they build graphics
words rather than reach ioctl. No fallback boot or application execution
is inferred from these static callsites.

## Implemented compatibility policy

**ASSUMED:** `/dev/hid` is 0600 root:wheel, available through the Sony devfs
ruleset, with an Orbis-sysvec gate on open and every operation. Other native
and future personality images receive EPERM, even with an inherited fd.
An fd records and holds its originating prison; using it from another exact
jail returns EXDEV (poll reports POLLERR). The current credential keeps the
OSD state alive throughout each operation. No parent-jail inheritance or
numeric jail-id cache is used, so teardown/recreation cannot recover old
lists. Different opens in one jail share the same lists.

**ASSUMED:** process and application focus each retain independent lists for
READ selectors 0, 1 and 3. Updates are atomic last-writer replacements under
a jail-domain mutex. Count 0 clears; 1..4 retains exactly the requested positive
PID integers, zeroing unused slots. Invalid count/PID/selector/mode is EINVAL;
bad nested memory is EFAULT and cannot partially update state. PIDs are opaque
ownership identifiers, not references to processes; no cross-process lookup,
authority grant or input delivery follows. Close, fork and exec do not clear
jail state. Explicit replacement, jail destruction and module unload do.
Retail selector relationships, arbitration, privilege checks, PID-exit cleanup,
and initial ownership are OPEN. Choosing independent lists and empty defaults
is compatibility policy, not a claim about a Sony kernel.

**ASSUMED:** the physical-device set is empty. The four admitted device-id
getters consistently return ENODEV without changing outer or nested output.
No invented device record, battery level, name or successful hardware control
is returned. All other ioctls return ENOTTY; the diagnostics retain 16 full
command identities plus one saturation message for the module lifetime,
using the existing shared rate limiter. Full size/direction identity matters.
FIONBIO/FIOASYNC are file-flag operations. Native generic metadata ioctls can
be handled before the driver, as with the existing headless nodes.

**ASSUMED:** nonempty nonblocking reads return EAGAIN; blocking reads sleep
interruptibly with no producer, retry spurious wakes and transfer no bytes.
Zero-length reads succeed. Poll never reports read/write readiness. Writes
and mmap refuse, and the default kqueue filter refuses rather than inventing
an input-ready event. Focus updates never wake readers as if they were pad
events. Live cdevpriv references prevent module unload, including descriptors
retained after native exec; load failure unwinds the OSD slot and mutex.

`tests/experiments/t2_hid_readonly.c` is a **not-run** read-only console
probe for the unmeasured absence/status/default-output boundary. It opens
O_RDONLY and issues only battery query 0x8010480c with id 0/subtype 1,
recording carry/status, untouched bytes and guards; its generously sized
output buffer is not a claim of a 64-byte retail ABI. No setter is safe to
mislabel as a query just because it contains a pointer. A read-only probe
cannot determine focus arbitration or PID-exit semantics: no focus getter
was established. Those remain explicit assumptions rather than evidence.

## Proposed chapter 07 text

> Sony `/dev/hid` is a headless control device. HidControl initialization
> opens it read-only; the supported focus request retains process and
> application PID lists within the exact jail. Focus ownership is control
> state only: the physical-device set and input stream are empty, polls
> report no readiness, and reads wait or return EAGAIN. Physical-device
> queries report absence and unsupported hardware controls return ENOTTY
> with bounded diagnostics. The Orbis personality and originating-jail
> checks also apply to inherited descriptors. Layouts are READ from 11.00
> userspace; default ownership, list arbitration and absent-device errno
> are documented compatibility assumptions, not retail measurements.

This is proposed wording only; `docs/architecture` and `docs/adr` were not
edited. The module/source integration, devfs rule and device contract are
part of this implementation; no pins, build patches or FreeBSD sources
were modified.

## S24 re-run — supervisor to fill

No S24 re-run is claimed by this focused synthetic VM test. Record the new
run directory, SysCore/audiod/ShellCore opens, exact focus outer and nested
payloads and results, and any newly reached HID controls/refusals. Confirm
the previous Mbus focus assertion independently of ShellUI exec: the earlier
capture's child syscall 600 failure is a separate boundary. Do not infer a
running ShellUI from a new PID or a successful focus ioctl. Compare any
headless absent-device errors with new service diagnostics. Keep retail
observations separate from this implementation's assumptions.

## Input fingerprints (READ)

SHA-256 of supplied files relative to F:

| File | SHA-256 |
|---|---|
| `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| `system/sys/orbis_audiod.elf` | `ffc1ac42df788b2a4ad7f92a7853af0334112d3ee7a375769978fc18d27f95ec` |
| `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| `system/common/lib/libSceHidControl.sprx` | `9a2b08ce90b9869f6fcac6eff5f44ea08f7fc8ba5e343085815f8affb8b8e761` |
| `system/common/lib/libSceMbus.sprx` | `eaf76f448f5475f9babffc197da72b9b8ac0558c6bc6ed4014cd7bc58c1bb61b` |
| `system/common/lib/libScePad.sprx` | `5e6ec9d7d3748d442dda6a1afed8fcce2f1c8fc55c90a767e954da03de2e1915` |
| `system/common/lib/libSceMove.sprx` | `a893ccf7d7667daee07d6e23925c3dfa16b89e3782772ac62d36d2d64836e683` |
| `system/common/lib/libSceKeyboard.sprx` | `a9cea7d71d2f2f43fb4dfa136fef9fec4372d010f8eccd2169986045469dd0bf` |
| `system/common/lib/libSceMouse.sprx` | `03e5d1c9672924d36eb42a420aebc10c43eca936162e4ca496b793252ec85ec0` |
| `mini-syscore.elf` | `2e30b6f08391448d6f18a4a251856e1b46bf144cabb081f63d5f135b71acea39` |
| `safemode.elf` | `51684ac0697042eb3cc3ca8200d155f9a878ffc10536f1206f7852d8425bb621` |
| `system_ex/app/NPXS20001/eboot.bin` | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |

## Validation (MEASURED host / synthetic OpenProspero VM)

Scratch and logs: `/private/tmp/op-hid`. The system `python3` is Apple's
3.9 without tomllib; these checks use Homebrew Python 3.14 (`python3` with
`/opt/homebrew/opt/python@3.14/libexec/bin` first in PATH).

- `TMPDIR=/private/tmp python3 -m unittest discover -s tests/orbis -p 'test_*.py'`:
  **589 tests, OK, 5 skipped** (`host-tests.log`). Production HID handlers
  execute under ASan/UBSan with the production diagnostic limiter/logger;
  real FreeBSD kernel headers and both guest images compile. After adding
  further same-command-identity/rate-limit retry and jail-lifetime checks,
  the focused `test_hid.py` suite again passes **6 tests** (`hid-tests.log`).
- Contract unit suite: **112 tests, OK** (`contract-tests.log`).
  `python3 tools/contracts/contracts.py check`: **PASS**, 365 syscalls,
  34 structs (`contracts-final.log`). `git diff --check`: **PASS**.
- Compiled every module source and linked `orbis.ko` using the existing
  generated kernel headers and real build flags, with all outputs under
  scratch (`module-build.log`, `module/compile.json`). No build script
  that applies FreeBSD patches was run.
- Focused VM command: `IMAGE=/private/tmp/op-hid/openprospero.raw
  QEMU=/private/tmp/op-hid/qemu-offline.py TMPDIR=/private/tmp
  python3 tests/orbis/run.py --out /private/tmp/op-hid/run --no-build
  --no-image --only hid`: **10/10 PASS**, exit **5** (intentional PARTIAL,
  not a merge gate), `vm-run.log`, `run/results.log`, `run/console.log`.
  Read-only reuse of the existing base staging tree, private copy with
  restored hardlinks, fresh module/probes/devfs policy/dispatch plan,
  makefs/mkimg outputs only in scratch. QEMU's wrapper removes network
  devices for this device-only run. Clean VM shutdown completed.
  Both host-native and jail-native opens return EPERM. Guest checks
  SysCore-shaped focus, process/application set/clear, bad pointers/counts,
  altered/unknown controls, absent device queries, EAGAIN, empty poll,
  actual sleeping read followed by EINTR with unchanged bytes, and killing
  and reaping another sleeping reader. Host tests inspect retained lists,
  exact-jail separation, descriptor transfer refusal, last-close retention,
  teardown reset, allocation failure unwind and diagnostic saturation.

The raw disk and any intermediate UFS image were deleted after shutdown;
the private staging copy was removed. Logs and compiled test artifacts
remain in scratch. Changes are uncommitted; `bd`, commits, pushes and Dolt
sync were not run. The separate S24 integration run remains for the supervisor.
