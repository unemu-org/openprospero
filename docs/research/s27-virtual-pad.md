# S27 — virtual wired DualShock 4

2026-10-28 · `op-hdt.2` · `spike/s27-virtual-pad` · base `1d600e8`.

## Result

The smallest plausible implementation is a **jail-scoped controller in the
Orbis personality, exposed through the existing `/dev/hid` ABI and the missing
SysCore `/dev/mbus` event boundary**. Keep the original Mbus, UserService,
ShellCore and ShellUI responsible for handles, user association and setup
navigation. A raw USB host/controller emulator is not justified by the observed
path: r37 opens HID, fails to open Mbus, and never opens USB enumeration nodes.
USB connection must nevertheless be represented consistently in the controller
metadata that those services consume.

This is an implementation design with explicit measurement gates, **not a
demonstration that a particular report already advances setup**. The permitted
evidence does not establish the Mbus event record, the HID report's button
fields, or ShellUI's exact first-boot PS-button predicate. Returning success for
the observed failed ioctls alone cannot supply discovery or input. The next
implementation should first establish those three contracts, then demonstrate
the original page transition with one attach and one PS press/release.

## Scope, provenance and evidence labels

The question is what the original 11.00 services need to pass “Connect the
DUALSHOCK 4 using the USB cable”, after S24 reaches `controller_setup`. The
owner's baseline is about 14 fps; this spike does not remeasure rendering.

Only this note is added. No kernel implementation, firmware patch, architecture
or ADR edit, console connection, commit, push or bead closure was performed.
`bd prime` and `bd show op-hdt.2` were attempted. The database failed with
`openat LOCK: operation not permitted`, and the workspace gate was also outside
the permitted write area. The question/method/done-when in the task instruction
therefore supplies the spike scope. Bead claim, notes and proposed child tasks
remain for the supervisor; no issue state is claimed here.

Labels used below:

* **ATLAS**: existing orbdata evidence at the repository's lock, not a new
  console measurement. Path-sensitive extraction can miss calls and constants.
* **META**: imports, exports, hashes or strings inspected in supplied decrypted
  11.00 **userspace** images. An import or string proves availability, not
  execution or an acceptance condition.
* **PRIOR-READ**: a cited earlier research note's userspace finding. Its scope
  and uncertainty are retained; this spike did not repeat code analysis.
* **VM-r37**: an observation in the supplied OpenProspero run, not retail
  behavior.
* **DESIGN / OPEN**: proposed policy / evidence still required.

No retail Sony kernel was opened, read or analyzed. New image inspection was
limited to dynamic symbols and printable strings; no disassembler was used.
No Sony bytes, instruction listings, raw reports, logs or captures are included
in this deliverable. Numeric commands, offsets, symbols, hashes and aggregate
observations below are metadata. This note indexes evidence; it is not another
ABI schema or source of generated definitions.

### Source ledger

**A** = `orbdata@f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, as pinned by
[`contracts/orbdata.lock`](../../contracts/orbdata.lock). Files were read with
`git show <commit>:<path>`, not from the working copy. Relevant selectors:

| Key | Path within A; evidence selector |
|---|---|
| A-P | `measured/ps4/libScePad/kernel.json#kernel.{calls,strings,imports}.found` |
| A-U | `measured/ps4/libSceUsbd/kernel.json#kernel.{calls,strings,imports}.found` |
| A-H | `measured/ps4/images/libSceHidControl.sprx/kernel.json#kernel.{calls,strings}.found` |
| A-M | `measured/ps4/images/libSceMbus.sprx/kernel.json#kernel.imports.found` |
| A-S | `measured/ps4/libSceUserService/kernel.json`, `measured/ps4/libSceSystemService/kernel.json` |
| A-R | `measured/ps4/hardware/libScePad.json#structures.libScePad:YndgXqQVV7c:arg1` |
| A-L | `measured/ps4/hardware/libSceUserService.json#structures.libSceUserService:fPhymKNvK-A:arg0` |
| A-N | `external/ps4libdoc/known-names.json#names`; names joined to actual image NIDs |

`structures.json` and `core.json` for Pad/UserService were also checked. The
locked Pad structures do not provide a complete named button layout.
The locally generated orbabi Pad header declares only two measured prototypes;
it is not a complete report definition. No layout was inferred from an export
name or from a caller's buffer initialization. See [chapter 11](../architecture/11-contracts.md).

**F** = `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/ps4fw-11.00/11.00`.
Image symbols were parsed using [`dynlib_oracle.Image`](../../tests/orbis/dynlib_oracle.py).
Offsets in ioctl tables are image-relative callsites from A; explicitly marked
string offsets are file offsets, not virtual addresses.

| Image relative to F | SHA-256 (META) |
|---|---|
| `system/common/lib/libScePad.sprx` | `5e6ec9d7d3748d442dda6a1afed8fcce2f1c8fc55c90a767e954da03de2e1915` |
| `system/common/lib/libSceUsbd.sprx` | `9cc9d4b4021b66dab5c09ada373cdd042d68e23b5de1ca515d50b82abec28bff` |
| `system/common/lib/libSceHidControl.sprx` | `9a2b08ce90b9869f6fcac6eff5f44ea08f7fc8ba5e343085815f8affb8b8e761` |
| `system/common/lib/libSceUserService.sprx` | `b1d01f207b402ec5fb5fbff5a69be51385f7e5136a1b6499281760da52432143` |
| `system/common/lib/libSceSystemService.sprx` | `54fac564c42cc1aba3b2ff581f95bd6edd40be8e7f7eb9dac9c920674a37e6eb` |
| `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| `system_ex/app/NPXS20001/eboot.bin` | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |

The Pad/Usbd/HidControl/UserService hashes match their A `kernel.sha256` values.
SysCore symbol/string inspection uses the image fingerprint already recorded in
[t2-hid](t2-hid.md#input-fingerprints). Existing findings also come from
[S23](s23-syscore-boot.md), [S22](s22-ipmi.md),
[the IPMI plan](t2-ipmi-plan.md), and [T2 HID](t2-hid.md).
Architecture chapters [05](../architecture/05-memory.md),
[06](../architecture/06-processes-threads.md),
[07](../architecture/07-files-devices.md), [08](../architecture/08-services-ipc.md),
[ADR-010](../adr/ADR-010-minimum-moving-parts.md), and
[`contracts/orbis/devices.toml`](../../contracts/orbis/devices.toml) describe the
current implementation and constraints.

## Discovery, events and input boundaries

### Devices and services

| Boundary | Evidence and role | What it does not establish |
|---|---|---|
| `/dev/hid` | A-P `strings[address=0x95ef]`, opens at `+0x291/+0x54f8`; A-H pathname at `+0xa92`. Pad/HidControl open read-only. SysCore imports HidControl connect/disconnect, device/battery/name/spark queries and focus controls. | No distinct `/dev/pad` was found in these sources. O_RDONLY does not make its ioctls read-only. |
| `/dev/mbus` | PRIOR-READ S23: SysCore opens O_RDWR at `+0x6f3d9`, registers EVFILT_READ and EVFILT_REG_EV at `+0x6f451/+0x6f4b5`; failed open ends the polling thread. META pathname at SysCore file offset `0xb6026`. | Event framing, record size, initial snapshot, consumption semantics and the numeric REG_EV filter remain OPEN. Do not derive these from `/dev/mbus_av`. |
| `SceMbusIpc` | A-M imports IPMI client creation and kqueue/kevent; META endpoint string at Mbus file offset `0xa5e0`. Chapter 08 and S22 identify SysCore as server. Pad imports `sceMbusInit`, `sceMbusAddHandleByDeviceId`, `sceMbusAddHandleByUserId`, `sceMbusRemoveHandle`. | No direct Pad IPMI imports; the dependency supplies IPC. Server publication alone does not prove hardware events work. |
| `SceUserService` | A-S IPMI dependency; META endpoint string at UserService file offset `0xe3bb`. ShellCore imports `sceUserServiceInitializeForShellCore`; ShellUI imports login-user-list and event callback registration. | User creation/login is service policy, not a HID device-id or PS-button substitute. |
| `SceShellCoreUtil` and its utility endpoints | META SystemService strings (`SceShellCoreUtil`, `...CtrlFocus`, `...AppFocus`, `...UIStatus`); chapter 08 names ShellCore as server. | Not evidence for a separate pad service or a known PS-notification method number. |
| `/dev/usbctl`, `/dev/ugen%u.%u` | A-U strings at `+0xafa1`, `+0x9e9e/+0xafad`; usbctl open `+0x8201`, ugen backend opens `+0x83ec/+0x8bef/+0x8c10`. META same path strings embedded in ShellCore. | Presence in ShellCore does not prove this first-boot path enumerates USB in userspace. |
| `/dev/usb` | META Usbd file offset `0x18048`; additional string beyond A-U's extracted prefix paths. | Not a proven open; directory/enumeration role remains OPEN. |
| `/dev/ctrlp_sync` | A-P string `+0x9858`, private helper open O_RDWR `+0x9331`, ioctl `0x80104314` at `+0x936e`. | Not observed in r37, and no evidence it gates a wired pad. Keep outside the first slice pending reachability. |
| `/dev/icc_device_power` | Existing device contract: USB power query `0x40019c04`, control `0x80019c03` refused. | Power being on does not mean a controller exists. |
| `/dev/devctl`, `/dev/mbus_av` | Native host notifications and separate Sony AV event device, already exposed (chapter 07). | Neither is established as the controller event ABI. Do not synthesize a disk/USB-storage event to imitate a pad. |

**META, ShellUI:** imports include `scePadReadState`, `scePadGetDeviceInfo`,
`scePadGetCapability`, `scePadGetIdleCount`, `scePadSetProcessPrivilege`,
`scePadEnableAutoDetect`, `scePadEnableUsbConnection`, `scePadSwitchConnection`,
and Mbus event/create/receive, device-info, add-handle and bind-device-with-user
functions. ShellCore imports Mbus event/receive/device-info/binding/login/logout
and Pad init/idle/version/login-user-number. SysCore imports `scePadMbusInit`
and HidControl. No `sceUsbd*` import was resolved in either inspected ShellUI
or ShellCore; embedded USB code/strings mean this is not proof of its absence.

This supports two complementary paths: **device topology and routing through
SysCore/Mbus**, and **controller state through Pad/HID**. The exact order in
which the setup page needs them is OPEN. A PS button may be consumed by system
input handling before a title's Pad API sees it; a negative title observation
does not establish that the system never receives PS.

### HID ioctl inventory relevant to the first slice

All command values below are full identities including direction and outer
size. A-P `calls.found[at=...]` supplies new inventory entries; A-H and T2 HID
supply the control family. A pointer within IOC_IN still points to separately
copied userspace output. The outer size never establishes the nested size.

| Command(s) | Evidence callsite / context | Implementation relevance |
|---|---|---|
| `0x80204829` | A-P `+0x4ca`, private function `+0x3f0`; PRIOR-READ T2 HID: selector, two pointers and count, positive ioctl result consumed as sample count | Discovery/input-query candidate; selector meanings and outputs OPEN. Do not label it a proven boot initialization handshake. |
| `0x800c4802`, `0x80084803` | A-P `+0x843/+0x959`, exported `scePadOpen` at `+0x580`; close context `+0xa55/+0xa90` | Open/registration and close lifecycle; need real per-client handles and measured errors. |
| `0x80104801` | A-P `+0x1ae3`, common private function `+0x19e0`; `scePadGetDeviceInfo` call `+0x570a`; A-H wrapper `+0x340` | Device metadata, including a consistently wired connection. Full nested record OPEN. |
| `0x80104823` | A-P `+0x1b54/+0x1c28`, same private function | State-path candidate. Metadata does not prove the full `scePadReadState` call chain or payload. |
| `0x8030482e` | A-P `+0xfdd`, `+0x21e1` (`scePadReadForTracker`), `+0x7698` (`scePadReadHistory`) | Additional input/lookup family. A nearest-export label of “GetHandle” is not proof of its semantics; measure reached forms. |
| `0x8010480e` | A-P `+0x374c`, `scePadGetControllerInformation` | Controller capabilities/information, potential setup condition. |
| `0x8010480f` | A-P `+0x60b1`, `scePadGetIdleCount` | Actually failing repeatedly in r37; model idle state with the same pad, not unconditional zero success. |
| `0x8010480c`, `0x8010484b`, `0x8010481c` | A-H battery/name/spark wrappers `+0x490/+0x500/+0x720` | Current absent-device getters; only supported device forms gain meaningful replies. |
| `0x80084805/06`, `0x80044807`, `0x800c480a/0b`, `0x800c480d` | A-H connect/disconnect port/device/handle and handle state | Original SysCore's routing lifecycle may reach these once discovery works. Record the reached subset before admitting them. |
| `0x80084804`, `0x80084849` | A-P `+0x5584/+0x6df8`, connection/switch APIs | Keep one wired transport; unsupported alternatives must remain explicit errors. |
| `0x80084809`, `0x80184808` | A-P `+0x5f7b/+0x603f`, process privilege/focus; A-H focus variants | Privilege already fails in ShellUI; preserve jail and identity checks. Existing focus-list storage alone delivers no input. |
| `0x80044811`, `0x8004481b`, `0x8004481e` | A-P `+0x6171/+0x6234/+0x61d4`, login-user count, auto-detect, USB enable | Likely setup controls, not read-only console probes. Implement only reached semantics. |
| `0x80104817`, `0x8010482d` | A-P `+0x6b08/+0x6498`, version/info | Consistent device/transport answers if reached; no invented revision values. |
| `0x80084824`, `0x80104821`, `0x80184822`, `0x80044825` | A-P user color/light bar/vibration/reset family | Outside requested output features. If the original service requires a control, implement its bounded state or a measured refusal; never claim physical output. |
| `0x8004484f` | PRIOR-READ T2 HID, mini-syscore `+0x4552` | Boot control of unknown meaning; r37 tolerates refusal up to the setup page. |

Motion/tilt (`0x8010482f`), tracking, touch, feature/extension reports,
recording, audio and virtual-device creation/injection APIs exist, but are not
justified as requirements of this slice. The broader inventory is in T2 HID
and A-P. In particular `scePadVirtualDeviceInsertData` (`0x8010482c`) is not a
reason to add an injector Sony process or to assume a Sony “virtual” device
passes a page that requests a physically wired controller.

**ATLAS, output extent only:** A-R records six successful two-fill
`scePadReadState(handle, buf)` observations writing `[0,120)` with return 0.
It explicitly does not establish field types or corroborate button values.
That public-library output is not automatically the nested kernel ioctl
record or a USB interrupt report. A-L analogously records 16 written bytes for
the login-user list, without supplying a first-boot synthetic user identity.

### USB backend inventory, conditional rather than a boot requirement

A-U's ioctl callsites identify the following commands. They are a discovery
index for later probes, not permission to issue every command: OUT direction
does not prove an operation has no side effects, and many entries are controls.
The locked extraction does not establish the command argument at `+0x970d`;
this inventory is therefore not claimed complete for all paths.

| Group | A-U callsites and command identities |
|---|---|
| usbctl/ugen enumeration backend | `+0x828d: 0x8010557f`; `+0x840a: 0x4004557e`; `+0x8439: 0x40125569`; `+0x8492/+0x85f1: 0x41705570`; `+0x8652: 0xc0205579` |
| usbctl private controls | `+0x86d6: 0xc0405100`; `+0x87e6: 0xc0405101`; `+0x890d: 0x80405102`; `+0x8a1d: 0x80405103` |
| usbctl additional state/control pairs | `+0x8ae2/+0x8b5d: 0x80045593/0x40045594`; `+0x8e0d/+0x8e92: 0x4004559a/0x8004559b`; `+0x8f0d/+0x8f92: 0x4004559c/0x8004559d` |
| ugen descriptor/transfer/configuration backend | `+0x8ccc: 0x801055c3`; `+0x8d85: 0x800155c4`; `+0x9008: 0x80045580`; `+0x9058: 0x8004557d`; `+0x90dc: 0xc018556f`; `+0x9184: 0xc020556d`; `+0x926a: 0x40045564`; `+0x92c8: 0x8004557c`; `+0x9498: 0x80045506`; `+0x968a: 0x40045592`; `+0x976d: 0x80045599`; `+0x9808: 0xc0025567`; `+0x9924: 0x80045565`; `+0x9a0e: 0x800155c1`; `+0x9a5e: 0x800155c7`; `+0x9abe: 0x800155c6`; `+0x9b4d: 0xc01055c5`; `+0x9c4d: 0x800155c0` |

The backend exports such as `sceUsbdGetDeviceList`, `sceUsbdCheckConnected`,
descriptor getters, interface claim, and interrupt/event handling show a usable
raw USB API exists. They do not prove DS4 support lives in libSceUsbd. Native
FreeBSD USB numbers/layouts must not be substituted solely because an ioctl
looks familiar. If a later controlled VM run reaches this path and requires a
USB device descriptor, add the smallest consistent enumeration contract then;
do not pre-implement a USB bus or replay a retail capture.

### Syscalls and synchronization

There is no demonstrated special “pad connected” syscall. Existing contracts
own the following transports (numbers from `contracts/orbis/syscalls.toml`
and chapters 06–08):

* `5 open`, `6 close`, `54 ioctl`: Pad/HidControl and USB backend devices.
  A-P/A-H have no extracted direct syscall stubs; these are libkernel imports.
* `3 read`, `4 write`, `42 pipe`, `92 fcntl`, `209 poll`: A-U imports these
  mechanisms for event/transfer handling. Their use is not evidence that HID
  state uses `read` or `mmap`. Pad's extracted imports contain neither.
* `362 kqueue`, `363 kevent`, plus the existing `557/558` named-object contract:
  Mbus dependency and SysCore event readiness. Do not add a new pad event filter
  based on its name. S23's REG_EV registration needs its own measured contract.
* `622 ipmimgr_call`: `SceMbusIpc`, `SceUserService`, `SceShellCoreUtil`.
  Client connection, invocation, queues and notification are existing transport
  operations, not newly invented service protocols. Method ids for the setup
  transition remain OPEN.
* `538–546` event-flag lifecycle/wait/set/clear, ordinary thread/umtx paths
  (`454`) and named objects are UserService synchronization dependencies.
  `587/607` identity calls occur in the service imports; they are not input
  producers. Existing application identity/focus policy must survive the change.

No HID shared-memory mapping is established by these sources. Start with the
actual ioctl path; chapters 05/06 remain authoritative for any mapping/event
mechanism reached later.

## What r37 actually does

**R** = `/Volumes/Dane/orbkit-dev/private/t5-live-r37/runs/live-r37`.
Line references below are one-based in the named files. Files were scanned
completely, with repeated failures aggregated rather than copied into git.

| File | Bytes | SHA-256 |
|---|---:|---|
| `console.log` | 400136 | `908a7d1e2a201eb7cf893453bf1d41406df4221f7cdb1d903172c07fb24a8489` |
| `klog.txt` | 41034 | `c98fd66292954dea5ac0f74e41611d4f230acc9870453357d2b5c58b52e19710` |
| `trace.txt` | 133617751 | `a469b0c08fc47057f48c2dd08920189cb4d2e0633f8d7dcbabe014db3db5f0b4` |
| `deci.txt` | 2146 | `1a409bf37c21672a2229676c0b6d70a6b0d4021f1174e1799544ed29f6874ff6` |

### Device outcomes (VM-r37)

| Process | Operation and result | `trace.txt` evidence |
|---|---|---|
| mini-syscore 1392 | HID O_RDWR succeeds, fd 5; `0x8004484f` fails errno 25 (`ENOTTY`), once | :20365–20366; 12722 ms; diagnostic `console.log:371` |
| SysCore 1427 | `/dev/mbus` O_RDWR fails errno 2 (`ENOENT`) | :23866; 14111 ms |
| SysCore 1427 | HID O_RDONLY succeeds, fds 18 and 21 | :24574, :41096 |
| audiod 1429 | HID O_RDONLY succeeds, fd 9 | :26263 |
| ShellCore 1431 | HID O_RDONLY succeeds, fds 11 and 12 | :33524, :33528 |
| ShellCore 1431 | `0x8010480f` fails `ENOTTY` **2879 times** | first :43069, 18280 ms; last :1447561, 343449 ms; diagnostic `console.log:528` |
| ShellUI 1436 | HID O_RDONLY succeeds, fds 15, 17, 18 and 28 | :55619, :67328, :67330, :124860 |
| ShellUI 1436 | `0x80084809` fails `ENOTTY` **twice** | :69765, 22973 ms; :124861, 36301 ms; diagnostic `console.log:722` |
| ShellUI 1436 | `0x8010480f` fails `ENOTTY` **4351 times** | first :159964, 41491 ms; last :1427871, 338233 ms |
| ShellCore 1431 | ICC power fd 17 and native devctl fd 29 open successfully | :33881, :41566 |
| SysAvControl 1395 | `/dev/mbus_av` opens, fd 9 | :222; distinct AV endpoint |

These are **all failed group-H ioctl identities** found by decoding the
command group in this trace. None returned errno 19 (`ENODEV`). The current
device-info/battery/name/spark contract returns ENODEV for an empty physical
set, but no such failed query was recorded here. There are no pathname opens
for `/dev/usbctl`, `/dev/ugen*`, `/dev/usb`, `/dev/ctrlp_sync` or `/dev/pad*`
in this trace, and no corresponding unsupported-device diagnostic in the
four supplied logs. This is a result about this run, not all future paths.

The console reports unsupported HID commands as numeric errno 25. Its other
literal ENOTTY messages include display/HMD/GBASE operations; those are not
controller evidence. `klog.txt` contains a later tail dominated by repeated
diagnostics and adds no HID/USB failure. Searching only that tail would miss
the early HID errors preserved by `console.log` and `trace.txt`.

Bluetooth is missing too: mini-syscore opens `/dev/bt` unsuccessfully 1000 times
(:206–20337); audiod does so five times. `deci.txt:30–37` records the PAD audio
input `0x80260110` failures for slots 0–3. These do not prove a wired HID
report failure and are excluded from the requested no-audio/no-Bluetooth slice.

### IPMI outcomes and limits (VM-r37)

`trace.txt:23834–23840` identifies SysCore's `SceMbusIpc` named object, server
KID 2 and successful `0x10` start diagnostic. ShellCore publishes
`SceShellCoreUtil` (:34108). Its `SceUserService` named object, server KID 62
and successful start appear at :41415–41431. ShellUI creates its
`SceUserServiceGetEvent_0000059c` flag at :60163. The existence of these objects
does not repair the missing Mbus device or prove that an attach event reaches
an interested client.

| Observed IPMI transport failure | Aggregate evidence | Interpretation |
|---|---|---|
| ShellCore `0x252`, errno 35 (`EAGAIN`), 21276; ShellUI same, 35648 | first :33775 / :55868 | Empty try-receive is an expected queue condition (measured in T2 IPMI step 4/6); not itself a broken controller service. |
| ShellCore `0x320`, errno 57 (`ENOTCONN`), once; `0x252` same errno, 3200 | first :33806 / :33810 | Real disconnected-client paths. Endpoint/method is not identified by these return records. |
| ShellUI `0x400`, errno 3 (`ESRCH`), 2689; errno 35, 59; errno 54, once | first :65439 / :166704 / :124212 | Failed connects/timeouts/reset exist; do not assign all to Mbus/UserService. |
| ShellCore `0x463`, errno 78 (`ENOSYS`), twice; ShellUI `0x46b`, same errno, once | first :41476 / :129184 | Remaining transport controls, not established PS-button requirements. |
| ShellUI `0x490`, errno 35, 9103; `0x491`, errno 16 (`EBUSY`), 84 | first :69441 / :122671 | Notification wait/poll without a ready bit can be ordinary idle behavior. |

Additional queue/async/disconnect failures occur, including teardown EINTR;
this table selects the discovery-relevant families, not all IPMI failures.
The observer logs syscall status and `result32`, but does not decode every
service name, method, payload or callback result. Correlation by adjacent lines
is unsafe because threads interleave. Add PID/TID, KID/session-to-endpoint and
method/result correlation in the next **VM** observation before naming an IPMI
failure as the cause of the setup wait. Never replace all empty polls or
negative service results with success.

For corroboration outside the four requested logs, `R/terminal.txt:1884–1890`
records the original scene entering `controller_setup`. It also reports lost
pad data (:1473–1474) and the existing HidConfig envelope failure (:1018–1030).
Those are symptoms/independent candidates, not proof of the exact PS predicate.
[The readiness investigation](t3-system-error-dialog.md) established the earlier
registry barrier and its correction; S27 does not hide these other failures.

### Observability gap

The r37 observer's generic ioctl reporting is on **failure**
([`syscore_guest.sh`](../../tests/orbis/syscore_guest.sh), errno predicate).
GPU ioctls have additional dedicated instrumentation; HID does not. Therefore
“no failed `0x80204829` / `0x80104823` / `0x8030482e`” is not evidence of
successful samples, or of those commands never executing. The headless contract
and available driver source establish that there is currently no input
producer. A bounded VM HID/Mbus observer must log successful returns, caller
PCs, selector/counts and nested buffer extents as well as errno. Keep all raw
output private.

## Smallest virtual pad design (DESIGN)

### State and ownership

Extend the existing exact-jail HID domain in
[`sce_hid.c`](../../kernel/sys/compat/sce/sce_hid.c), with a small shared internal
controller object used by the HID and Mbus device adapters. Device-family code
may live beside it under `kernel/sys/compat/sce/`; keep any Orbis-only
interpretation explicit. This recreates the boundary where userspace expects
it, using FreeBSD cdev, jail OSD, mutex/CV, selinfo and knlist mechanisms.
There is no new service process, userspace bus or replacement Sony library.

One authoritative state object contains:

* One stable synthetic physical-device key and generation, one wired DS4
  identity, presence, USB connection type, and the capabilities actually needed
  by reached queries. Exact numeric identity/type/version fields are gated on
  measurement; do not copy a real serial/address or invent a product-id check.
* A neutral button snapshot, monotonic guest timestamp, sample sequence and
  connection generation. Admit only PS, cross, circle and D-pad changes in the
  first host interface. Unimplemented analog controls stay at measured neutral
  values; optional motion/touch/audio/Bluetooth features are absent or refused
  according to their contract. Do not assert every capability because it is DS4.
* Per-open/per-client registration, handles, cursors and privileges sufficient
  for reached HID operations. Preserve existing process/application focus and
  exact-jail checks, including inherited descriptors. User ids, device ids,
  Mbus handles and PIDs remain separate namespaces.
* A bounded history of state transitions and discovery events, with a measured
  initial-enumeration policy. Multiple consumers must not steal one another's
  press/release. Queue overflow has an explicit resynchronization policy; it
  must not leave a key held or silently discard PS while acknowledging it.

Use a single state lock for short state changes; stage user copies outside it
and publish complete records atomically. Validate full commands, selector,
counts and nested lengths. Preserve separate errno, ioctl return/sample count,
and service method-result channels. Unknown commands retain diagnostic errors;
an empty pad set and an unsupported ioctl are distinct outcomes.

### Required sequence, to be tested rather than fabricated

1. Start the Sony stack with no input held. Make a single wired pad available
   through enumeration and a recoverable connection snapshot/event. A client
   opening after attach must still discover it. On r37, the `/dev/mbus` adapter
   is a likely prerequisite because SysCore's original polling thread currently
   exits at open; it needs the measured readiness/filter and record contract.
2. The original SysCore/Mbus and ShellCore query that device and perform their
   normal port/handle/user routing. HID answers and Mbus notifications describe
   the **same** key, transport and generation. Let the services execute their
   own IPMI methods; the kernel never manufactures a UserService login reply.
3. Publish neutral state followed by PS down and PS up as separate ordered
   samples/events. Keep both observable even when the display is slow. The
   receiving system path must see PS before any logged-in game user exists;
   do not require a user binding to bootstrap the very button that requests it.
4. Confirm that the original ShellUI leaves `controller_setup`. Then confirm
   cross/circle and D-pad press/release reach the subsequent original page.
   Locale/button assignment remains the firmware's policy.
5. Disconnect releases held buttons, invalidates stale-generation handles and
   publishes the measured disconnect state. Reconnect must be rediscoverable;
   closing one consumer must not remove the pad from all others.

The exact PS notification route, initial assignment and focus arbitration are
OPEN. If HID samples alone advance the page in a controlled comparison, trim
the initial Mbus work to the observed necessity; do not implement unused Mbus
operations. If original services issue light-bar/vibration controls and abort
on refusal, record that evidence and add bounded virtual output state or the
measured unsupported behavior. Broad success stubs are not a smaller design.

### Host input and ADR-010

**Preferred later route:** the existing scanout window captures keyboard input
and, later, one host gamepad inside `opgpu`; it sends a small input event family
over the existing opgpu transport. The guest transport dispatches that family
to the jail's pad domain, independent of graphics contexts. On bare metal the
same internal producer entry can accept native FreeBSD input without a Sony
USB bus emulator.

There is concrete work behind this proposal. Today
[`window.rs`](../../graphics/runtime/src/window.rs) handles window close and
frames, with no keyboard/gamepad event forwarding. In
[`opgpu_receive`](../../kernel/sys/dev/virtio/opgpu/opgpu.c), accepted events are
GPU types `0x50/51/52/5f`, and an active matching graphics transfer is required.
Adding only a message id would drop input during idle periods. The first
transport implementation must:

* Define a versioned, explicitly enabled/negotiated addition to
  [`SPEC.md`](../../graphics/protocol/SPEC.md). Current v1 has no implemented
  HELLO negotiation; capability support is work, not an existing facility to
  assume. Allocate no wire ids in this spike.
* Carry session generation, one pad slot, attachment state, input sequence and
  an allowed button mask/state. Derive Sony records and timestamps in the
  personality; never let the host write arbitrary guest addresses, PIDs,
  user ids, ioctl payloads or retail reports.
* Route input before active-GPU-context validation, bind it to the configured
  Sony session rather than a host-provided jail id, and reject stale/duplicate
  epochs. Arm/consume the existing receive buffers while no submit is active.
* Give input bounded queue space and progress independent of Vulkan compilation,
  guest submissions and frame production. The present worker can wait on GPU
  work; an idle receive/pump path and wakeup from the window are necessary.
  Reuse threads/event-loop wakeups in the existing process as needed.
* Preserve press/release ordering, suppress keyboard repeat, release buttons on
  focus loss/window close, and neutralize/disconnect on transport loss. A later
  full snapshot can repair dropped state, but cannot erase an unconsumed PS
  edge. Tests must cover idle transport and a blocked renderer.

Suggested keyboard mapping is Enter = PS, arrows = D-pad, X = cross, C = circle,
with a configurable host-gamepad mapping later. These are host UI choices, not
Sony ABI constants. Input and display should be independently enabled, so
headless execution and deterministic guest tests remain possible.

This extends one existing process/protocol boundary and keeps Sony ABI logic
in the kernel, matching ADR-010's minimum moving parts and one-protocol rule.
A separate pad daemon/socket/serial format would add a process or protocol,
session mapping, permissions and failure recovery solely to transport a few
buttons. A standard virtio-input/native evdev channel is the credible fallback
if the opgpu idle/progress work proves larger or input must operate without
opgpu at all: it reuses a FreeBSD mechanism but adds a second VM device and a
host-to-session route. Measure that tradeoff before choosing it. Do not tunnel
input through fake GPU submissions, labels, devctl storage messages or IPMI.

## Console probes to settle unknowns

These are **proposed, not run**. Use `ps4-abi run` with its firmware/build stamp,
source table, raw carry/errno and library status, guarded buffers, two distinct
fills, deadlines and `run.end`. Keep captures and hardware records outside git;
send measured facts to OrbAtlas and reference them from future contracts.

All process inspection is of the probe and its own children only. No tracing,
ptrace, hooks, memory reads, descriptor borrowing or injection into ShellUI,
ShellCore, SysCore or the kernel. No process-focus/privilege setters, login or
registry writes, USB reset/configuration/interface claim/driver detach, virtual
device insertion, rumble or LEDs. Initializing a library and opening/closing
the probe's own handle are the minimum local setup for queries, not authority
to change global input ownership. If that setup requires such a change, record
the failure and stop that subcase.

| Proposed experiment | Read-only method | Question settled / limit |
|---|---|---|
| `s27_pad_queries` | Initialize UserService/Pad locally, record failures, obtain the current user's id through getters, open only the probe's pad handle. Query connection/device/controller/capability/version/idle state; compare controller unplugged, wired neutral and reconnect, with physical changes made by the owner. Keep identifiers private. | Which getters are available to this process, their output extents, connection-type/capability differences and handle lifecycle. An id-0 absence query is not evidence for all device ids. Payload-loader privilege may differ from a normal title. |
| `s27_pad_buttons` | On the owned handle, bounded `scePadReadState`/`scePadRead` sampling: neutral, each D-pad direction, cross/circle, PS down/up with phase timestamps. Compare two fills, changed offsets, public return/count and connection generation. Repeat idle and late-reader cases. | Public report button meanings, timing and PS visibility. PS may switch system focus or end observation; missing PS in the title cannot exclude a system-only route. A 120-byte public extent is only the starting observation, not a guessed raw structure. |
| `s27_hid_queries` | Start with existing [`t2_hid_readonly.c`](../../tests/experiments/t2_hid_readonly.c), then only individually established getters on the probe's fd and an observed device key. Record nested write extents and untouched guards. Compare valid/absent key and wired/disconnected status. | Raw ioctl vs public-report marshaling, actual errno and nested widths. Do not fuzz command numbers or treat controls as getters because they contain pointers. The private input query needs its selector/layout established before direct use. |
| `s27_mbus_queries` | Local `sceMbusInit`, documented/established device-info and description getters; create only the probe's own event object/subscription if its registration is non-invasive. Observe that subscription across the owner's physical connect/disconnect and button phases, with bounded receive. | Whether original Mbus reports connection/user-binding/PS changes and public event extents. No global `/dev/mbus` reads: they could drain SysCore's queue. Per-open subscription/consumption semantics must be established first. |
| `s27_user_events` | UserService initial/login-user getters and the probe's own event queue/callback; SystemService status/event APIs only after signatures and local subscription behavior are established. Observe without login/logout/user mutation. | Separates user-login/focus events from pad connection events. Read-only observations cannot measure arbitrary focus arbitration or recreate first boot on a used console. |
| `s27_usb_queries` | First list only permitted USB device paths and metadata, O_RDONLY where possible. Use individually proven enumeration/descriptor getters without claiming or detaching the console's controller interface; abort unsupported/permission-denied setup. | Whether a DS4 is visible to userspace USB enumeration, and which metadata a wired connection exposes. Generic Usbd init may open ugen O_RDWR; “getter” naming alone does not authorize its whole backend path. No transfers or HID report requests in this probe. |
| `s27_owned_calls` | If available, the harness's existing syscall observation limited strictly to its own process/children, or OrbAtlas's userspace measurement of those query wrappers, to relate public reads/events to raw operations. | Selectors, outer/nested sizes, counts, method ids and status channels. No global console trace is needed or authorized. If unavailable, keep the raw mapping OPEN. |

Each experiment needs its own source/table review before execution; the names
above are proposed files, not existing runnable probes. After those sources
are registered under the console runner's `hardware/experiments/`, the command
pattern is:

```sh
# From the separately prepared ps4-abi-console-run root; build only first.
ps4-abi run s27_pad_queries --no-send
# Owner starts the reviewed console observation when ready.
ps4-abi run s27_pad_queries --hardware /private/tmp/s27-console/hardware \
    --captures /private/tmp/s27-console/captures --timeout 60
```

No automatic console send was performed. See the runner's
`docs/console-experiments.md` for the source-table/stamp protocol. Repeat an
ordinary-title observation if a privileged payload gets different results;
record the execution profile rather than promoting one to the other's ABI.

**What these probes cannot settle alone:** SysCore's privileged Mbus device
consumer and ShellUI's system-only PS predicate may not be visible to a title.
Use userspace facts added to OrbAtlas, plus a controlled OpenProspero observer
of the already-running original services, to close that gap. Within the VM,
record successful HID operations, Mbus readiness/records and IPMI endpoint,
method, notification and result channels before/after each authored input.
Compare attach-only, PS-without-attach, and attach-then-PS. This tests causality
without inspecting another process on a retail console. An unresolved
system-only condition stays a named research dependency, not a guessed report.

## Proposed implementation tasks and acceptance gates

These are proposed bead descriptions for the supervisor, all discovered from
`op-hdt.2` under T3 unless noted. They are not new tracked issues or a claim
that implementation is ready to merge.

| Order / proposed task | Dependency and work | Done when |
|---|---|---|
| 1. Establish wired-pad contracts and VM observability | Review/run the safe probes; add missing userspace facts to OrbAtlas; extend the bounded S24 observer for successful HID/Mbus operations and IPMI endpoint/method/result correlation. | Raw report/selector/count, device-info transport fields, Mbus initial/change record and readiness filter are sourced; PS route/predicate is known or isolated as an explicit blocking unknown. No bytes/captures in git. |
| 2. One-pad state and HID lifecycle | Depends on 1. Extend exact-jail state and reached ioctl forms, query/state history, per-client handles, focus/privilege checks, neutral/detach and error behavior. Update device/layout contracts from facts, retaining unsupported operations. | Production-handler and guest tests cover no-pad/one-pad, multiple clients, PS down/up, bad nested pointers, stale handles, close/exec/jail isolation and bounded queues; original libScePad consumes authored state. |
| 3. SysCore discovery and Mbus routing | Depends on 1 and shared state in 2; implement only the original `/dev/mbus` consumer's measured subset and consistent HID controls. Reuse the original `SceMbusIpc` server and existing 622 transport. | SysCore's poll thread survives; late clients enumerate the same pad; attach/detach and required PS notification reach original ShellCore/ShellUI; no fabricated user/login replies. If task 1 proves Mbus unnecessary for this transition, narrow this task accordingly. |
| 4. Original setup acceptance | Depends on 2/3. Controlled clean-partition S24 runs with deterministic guest-side authored input; compare no pad, attached neutral, PS only, then attached PS down/up. | The unchanged original page advances only for the required sequence, cross/circle/D-pad operate the next page, release/reconnect work, and independent registry/HidConfig/IPMI failures are reported separately. Repeated boot is stable. |
| 5. Host input through opgpu (T3 with T5 transport work) | Depends on 2 and the transport design review; version/enable the input extension, idle RX/pump, session binding, keyboard mapping and loss recovery. Gamepad support can follow keyboard acceptance. | Real window input advances original setup; idle/no-submit and stalled-renderer tests preserve PS edges; old/malformed/stale events are refused; headless graphics and transport-reset behavior remain correct. |

Console measurements must precede hard-coding field offsets, USB type values,
PS masks or Mbus records. Driver tests should exercise the production handlers;
an end-to-end original-userspace run is needed in addition to synthetic tests.
Run contract checks and the affected guest/host gates as implementation tasks
land. This documentation-only spike needs no kernel build.

### Proposed architecture amendment for supervisor review

Proposed chapter 07 wording, contingent on implementation and measurements:

> The Orbis HID domain may expose one virtual wired controller. Its device
> queries, sample history and SysCore Mbus discovery events share one jail-local
> state. The original services retain handle, focus and user-routing policy.
> Host input enters a bounded internal producer through the existing session
> transport; it supplies button state, never Sony payloads or guest addresses.
> An unsupported operation remains an error. Exact records and initial-state
> semantics are backed by userspace/console facts referenced from contracts.

The opgpu protocol addition and its idle-progress requirements also need a
reviewed protocol/chapter-09 amendment; this note proposes the rationale under
ADR-010 and does not change that decision or the current protocol.

## Validation and handoff

The branch already existed at the requested base and was clean before work.
The four specified logs were scanned in full; image hashes, pinned Atlas
selectors, syscall numbers and failure counts were checked locally. Local
Markdown file links, fenced-block balance and whitespace checks passed. No
console probe or new S24 run is claimed. The sole intended tracked change is
this research note.
The supervisor can review it, file the proposed implementation work, and update
`op-hdt.2` when beads is writable; the spike remains open and uncommitted.
