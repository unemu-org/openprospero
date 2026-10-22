# T2: AV devices with no HDMI sink (PS4 11.00)

Research and implementation date: 2026-10-22. Branch: `t2/av-devices`.
AV slice `0f5c63d`, scanin research `d9a594c`, and option A implementation /
unplugged-fixture updates `9d3d1da` were committed by the supervisor.
The review follow-up (lifecycle hold checks and open-mode coverage) was committed
by the supervisor; its socket-handshake correction is uncommitted.
No console contact, commits or Beads operations by this worker.
Initial research base: `9a70db40feb6327b01184d4d43be33e3642bd435`; option A
implementation base: `d9a594c`.

## Result and evidence limits

The owner selected **option A: inert headless scanin** after the committed
research. This implementation adds `/dev/scanin`, direct-range dmem protection
and retained buffer registration, alongside the three AV nodes. It implements
the identified open/protect/register/initialize gates and the existing initial
mbus snapshot. **Successful CoreInit, IPC publication and T2 boot still require
an S24 re-run**; no runtime success is claimed from static inspection or tests.
Scanin initialization #6 is explicitly ASSUMED, not a recovered retail engine
contract. Capture starts report ENODEV and no frames/events are produced.

The inventory below establishes 24 HDMI commands in SceSysAvControl (including
one computed command), two additional HDMI commands in ShellCore, and 38
av_control commands. A command being present does **not** mean it runs during
headless initialization or needs to succeed. Most configure the display path.
Do not implement all of them merely because they appear in this inventory.

Evidence labels:

- **MEASURED**: existing retail records or the r33 VM trace, explicitly identified.
- **READ**: decoded caller behavior in the local 11.00 ELF files. This establishes
  requests and caller interpretation, not the retail driver's response.
- **ASSUMED**: proposed emulator policy, inferred semantics or an unmeasured value.
- **UNRESOLVED**: a particular meaning/layout has not been established. It must
  remain unsupported; an unresolved name is not permission to invent an ABI.

Unplugged retail GET replies are now **MEASURED (2026-10-22)** and supersede
the initial zero-block EDID assumption. Sink off remains distinct from cable
unplugged: no off-but-connected capture is supplied.

## MEASURED connected retail answers (supervisor, 2026-10-22)

All four probes successfully opened `/dev/hdmi` O_RDONLY and returned ioctl
success, with output guards intact. The console was a retail PS4 11.00 with
an HDMI display **CONNECTED**. This says nothing about its unplugged state.
Captures remain outside this worktree, under
`~/src/orbkit-dev/logs/console-2026-10-22/2026-10-22-t2_hdmi_get_{state,config,dp_state,edid}.log`;
only `sce.av*` lines were used for these fixtures.

| Query | MEASURED connected result | Repository fixture |
|---|---|---|
| GET_HDMI_STATE | byte 2 | [state](../../tests/experiments/t2_hdmi_get_state.expected) |
| GET_HDMI_CONFIG | device output 1, transmitter type 2 | [config](../../tests/experiments/t2_hdmi_get_config.expected) |
| GET_DP_STATE | first byte ff, second byte 1b; enum/bit meanings unresolved | [DP state](../../tests/experiments/t2_hdmi_get_dp_state.expected) |
| Raw EDID GET | two 128-byte blocks; each checksum sums to zero modulo 256 | [sanitized EDID](../../tests/experiments/t2_hdmi_get_edid.expected) |

The EDID capture identifies the owner's display. No display identity, EDID
bytes, raw block content or hex dump is stored here. The EDID fixture contains
only block count and checksum validity. Guard/checksum/change summaries in the
capture establish write extents; they are not an invented EDID for the emulator.
The other fixtures retain syscall results and guard values; fd 7 is merely the
observed descriptor, not a device contract.

## MEASURED unplugged retail answers (2026-10-22)

Read-only captures supplied by the supervisor, with HDMI cable **UNPLUGGED**:
`~/src/orbkit-dev/logs/console-2026-10-22/2026-10-22-t2_hdmi_get_*-unplugged.log`.
No console contact was made by this worker. Their sanitized fixtures are:

| Query | MEASURED unplugged result | Fixture |
|---|---|---|
| GET_HDMI_STATE | byte 0, guard bytes intact | [state](../../tests/experiments/t2_hdmi_get_state.unplugged.expected) |
| GET_HDMI_CONFIG | device output 1, transmitter type 2, unchanged from connected | [config](../../tests/experiments/t2_hdmi_get_config.unplugged.expected) |
| GET_DP_STATE | ff/1b, unchanged from connected; enum meanings still unresolved | [DP state](../../tests/experiments/t2_hdmi_get_dp_state.unplugged.expected) |
| GET_EDID | carry set; RAX `0xffffffff80370009`, printed rc -2143879159; count and all four supplied blocks untouched | [EDID status](../../tests/experiments/t2_hdmi_get_edid.unplugged.expected) |

The count remained the probe's sentinel, so **there is no returned block count
or valid EDID checksum to report** for the failed request. The fixture records
unchanged outputs, not an EDID block, sentinel dump or display identity.
Connected EDID remains two checksum-valid 128-byte blocks, content excluded.
Config/transmitter invariance and state 0 are measured now; they are no longer
assumptions. DP's numeric reply is measured despite unresolved bit meanings.

## Reproducible sources and scope

Use these stores by reference; do not copy their generated records into this
repository or add Sony code, bytes or disassembly:

- `~/src/orbkit-dev/orbdata` at `194369bc600ab2c6a58f24529e456eb1ddbb828b`:
  - `measured/ps4/images/libSceAvSetting.sprx/{identity,kernel}.json`;
  - `measured/ps4/libSceVideoOut/{identity,kernel,structures}.json`;
  - `measured/ps4/images/libSceVideoOutSecondary.sprx/{identity,kernel}.json`;
  - `external/ps4libdoc/system/common/lib/libSceAvSetting.sprx.json` and
    `libSceVideoOut.sprx.json` for export identities.
- `~/src/orbkit-dev/obj/ps4fw-11.00/11.00` (read-only), abbreviated **FW**:

| Image | SHA-256 |
|---|---|
| `SceSysAvControl.elf` | `dd1e02351792434628c537adc49219a2b921df9f7e40b493d5142ef4dfb98ef7` |
| `system/common/lib/libSceAvSetting.sprx` | `97be2b6d5e4c95edb4d4b6e560866e4558970370297d3a5196037866309e8a38` |
| `system/common/lib/libSceVideoOut.sprx` | `33a6f16349f07637e168db0d6338f0b2ae8aea626b86bc3d28325ecb5155e2c1` |
| `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |

Addresses below are image virtual addresses, not file offsets. SceSysAvControl
is a static image starting at `0x400000`; the SPRX addresses are relative to
their image. Inspection used ELF program headers, x86-64 call/data references,
and local Capstone/LLVM tools. Scratch disassembly stayed outside the repository.

The supplied FW directory contains **544 plain ELF images**, including ELF
`eboot.bin` files. A whole-directory literal-path scan found these paths only
in SceSysAvControl and `/dev/hdmi` additionally in
`system/vsh/SceShellCore.elf`. An immediate-command sweep was cross-checked at
the actual ioctl callers; machine-code fragments and `0x80108dxx` error values
in NPXS20118/NPXS21021 are not additional HDMI requests. Computed requests in
the identified wrappers were followed separately. This is a bounded static
inventory of the supplied corpus, not proof against every possible indirect,
constructed-path or externally supplied-fd caller.

Orbdata's AvSetting kernel-call inventory mostly records shared-memory and
thread calls; absence of an ioctl there is not evidence of its absence from
SceSysAvControl. Its static core contains the device wrappers. The generated
orbdata records are authoritative for what they establish, not a substitute
for tracing their missing callers.

Runtime evidence is
`~/src/orbkit-dev/obj/s24/runs/r33-avcontrol/{pre,trace,terminal,deci}.txt`.
`deci.txt` is empty. In `trace.txt:49–54`, av_control/hdmi opens fail ENOENT,
then requests `0xc0108d10`, `0xc0048d16`, `0x20009a12` fail EBADF on fd -1.
At lines 72–92 further hdmi/mbus opens fail and ASP requests fail EBADF.
`pre.txt` records CoreInit's `0x809a00ff`; SysCore subsequently waits as an
AvSetting IPC client. EBADF establishes neither ioctl support nor its reply.

Retail node identity is **MEASURED** in
[`t2_dev_list.expected`](../../tests/experiments/t2_dev_list.expected):
`mbus_av` line 48, `hdmi` line 61, `av_control` line 62: character devices,
mode 0600, uid/gid 0/0. `/dev/scanin` also exists, line 88. Device numbers and
inode numbers are observations, not required emulator constants.

## Callers and non-ioctl operations

| Caller / node | Operations and references (READ) |
|---|---|
| SceSysAvControl → av_control | Cached `O_RDWR` open at `0x48af2f`; fd global `0x4c77d8`. Ioctls below use the getter at `0x48af80`. No device read, write, poll or mmap found on this fd. |
| SceSysAvControl → hdmi | Controller opens `O_RDWR` at `0x423736`, fd `0x516db4`; static AvSetting core separately caches `O_RDWR` at `0x412898` and lazy-open wrappers, fd `0x4c4644`. No direct device read/write, poll, kqueue attachment or mmap found on either hdmi fd. Multiple opens must work. |
| SceSysAvControl → mbus_av | Cached `O_RDONLY` at `0x41284e`, fd `0x4c4640`; getter `0x412820`; `read(fd, buffer, 0x30)` at `0x41275b`. No device ioctl, write or mmap found. |
| AvSetting core → mbus_av events | Kqueue creation `0x4032ee`, five registrations at `0x4033cd`; the final entry uses the mbus fd with `EVFILT_READ`, `EV_ADD` (`0x403395–0x4033c6`). Other entries are unrelated filters/descriptors; do not implement them on mbus. Polling thread consumes readiness and invokes the event reader. No `poll(2)`/`select(2)` use on these three fds was found. |
| `libSceAvSetting.sprx` | IPC client plus `/SceAvSetting` shared memory and `SceAvSettingEvf`; its mmaps are `shm_open` fds, not these cdevs (orbdata kernel records `0x8642`, `0x87a6`). No direct open of the three nodes found. |
| `libSceVideoOut.sprx` | Opens `/dev/dce`, uses group `0x82`, shared label mmap and VideoOut events; reads dipsw. No direct use of these three nodes found. See orbdata and [S01](s01-gpu-videoout.md); do not route DCE ioctls to hdmi. |
| `libSceVideoOutSecondary.sprx` | VideoOutAux event queue and MultiLocker event flag; no direct open of the three nodes found. |
| ShellCore → hdmi | Short `O_RDWR` open/ioctl/close sequences, CEC standby response and OneTouchPlay, at `0x586800–0x586cc9`. Separate MBUS system-event APIs are not `/dev/mbus_av` device reads. |

The mbus reader expects a 48-byte message. It examines `u32 system` at +0
(must be 9), `u32 event` at +4, `u64 payload` at +8, and for event 8 also a
`u32` at +0x18. It normalizes events 0 and 1 unchanged, event 8 through that
extra word, and other events to -1. The payload is ORed with a system tag in
the high bits before being passed onward. The consumer at `0x4067e0` and
`0x40a9f0` associates normalized 0 with disconnected, 1 with connected and
2 with a further link/state notification. A positive short read is logged
but still decoded: never intentionally supply partial records.

No initial-state message, broadcast-versus-competing-reader rule, EOF behavior,
short-buffer policy or queue capacity is established by this code. In particular,
**do not run a retail mbus read to find out**: it could consume a live service's
notification. Kqueue readiness and blocking-read behavior must agree.

### Open modes and flags

The following is the **ASSUMED emulator acceptance policy** for a Sony process
with permission to open the existing 0600 node. The evidence column separately
identifies the retail observations and decoded callers; caller use alone does
not establish all modes accepted by the retail driver.

| Node | Accepted access modes | Rejected access modes / errno | Evidence for retail use; policy implementation |
|---|---|---|---|
| `/dev/hdmi` | `O_RDONLY` (0), `O_WRONLY` (1), `O_RDWR` (2) | None of these three | **MEASURED** `O_RDONLY` in connected/unplugged GET probes; **READ** `O_RDWR` callers above; broader acceptance **ASSUMED**, implemented by `sce_av_open` ignoring access flags. |
| `/dev/av_control` | `O_RDONLY`, `O_WRONLY`, `O_RDWR` | None of these three | **READ** `O_RDWR` caller above; broader acceptance **ASSUMED**, same `sce_av_open` policy. |
| `/dev/mbus_av` | `O_RDONLY`, `O_WRONLY`, `O_RDWR` | None of these three | **READ** `O_RDONLY` caller above; broader acceptance **ASSUMED**, same `sce_av_open` policy. Opening writable does not provide a write stream. |
| `/dev/scanin` | `O_RDWR` | `O_RDONLY` and `O_WRONLY`: `EACCES` (13) | **READ** initializer's `O_RDWR` open described below; requiring both access bits is **ASSUMED**, implemented by `sce_scanin_open`. No retail open-mode sweep was performed. |

`O_NONBLOCK` (0x4), `O_CLOEXEC` (0x100000), or both may accompany every
accepted access mode. They do not bypass scanin's `EACCES` rejection.
**ASSUMED device policy / READ implementation:** only mbus reads use
`O_NONBLOCK` (empty queue gives `EAGAIN`); the other nodes gain no readiness
or stream from it. `O_CLOEXEC` has the normal FreeBSD descriptor-close behavior.
The guest images and production-handler host tests exercise all three access
modes with all four combinations of these modifiers on every node.

Other `O_*` modifiers have no device-specific whitelist: these handlers leave
their validation and meaning to the pinned FreeBSD open/devfs layer. **READ**
`sys/kern/vfs_syscalls.c:openflags` converts userspace modes to `FREAD`/`FWRITE`
(0/1/2 become 1/2/3); ordinary access bits 3 are invalid and give `EINVAL` (22).
**READ** `sys/kern/vfs_vnops.c:vn_open_vnode` rejects `O_DIRECTORY` (0x20000)
on each character node with `ENOTDIR` (20). Both rejections are covered by the
guest images for all four nodes. Path-only/execute opens and filesystem flags
retain FreeBSD semantics; they are not additional Sony device contracts.
The driver-level host tests pass kernel access bits, while guest tests use raw
userspace `O_*` values so they also cover the conversion and VFS rejection.

Native and future non-Orbis personalities reaching either open handler receive
`EPERM` (1), before scanin's access-mode check (**ASSUMED isolation policy,
READ implementation**). Native guest probes cover all three ordinary access
modes on all four nodes, both outside and inside the Sony jail; hidden nodes
instead give `ENOENT` (2). Ordinary devfs visibility and 0600 permission checks
can reject a request before the driver runs.

## Ioctl inventory

FreeBSD encoding: `N` = `IOC_VOID` (0x20000000), `IO` = `IOC_INOUT`
(0xc0000000). Size is `(cmd >> 16) & 0x1fff`; group/number are bits 8–15/0–7.
All non-VOID commands below encode **IO**, including semantic GETs and SETs.
Encoded direction is not a safe read-only classification. Sizes are outer
arguments, often containing **userspace pointers**, not the pointed-to bytes.
Match full command words; never dispatch only by group/number.

### `/dev/hdmi`, group 0x8d

All rows are READ. Unnamed operations retain their numeric identity.
The address column locates the command setup, not necessarily the call itself.

| Command | Direction / bytes | Meaning and payload established from caller | Address |
|---|---|---|---|
| `0x20008d01` | N / 0 | `IC_INIT`, no payload | `0x423bbf` |
| `0xc0148d02` | IO / 20 | `VIDEO_CONFIG`, inline 20-byte video configuration | `0x423d12` |
| `0xc01c8d03` | IO / 28 | `AUDIO_CONFIG`, inline audio configuration; also computed as VIDEO_CONFIG + 0x80001 | `0x423d7b`, `0x4240f3` |
| `0xc0048d05` | IO / 4 | `AUDIO_MUTE`, scalar control | `0x424833` |
| `0xc01c8d06` | IO / 28 | `AUDIO_COPY_CONTROL`, inline audio copy-control payload | `0x424203` |
| `0xc0108d07` | IO / 16 | `SET_GAMUTMETA_DATA`, pointer + byte length 0x20 at +8; remaining outer padding not initialized | `0x412f1f` |
| `0xc0048d08` | IO / 4 | `CONTROL_AVOUT`, enable/disable scalar | `0x424333`, `0x424473` |
| `0xc0068d09` | IO / 6 | `CSC_DIRECT`, six inline bytes | `0x424ad3` |
| `0xc0048d0a` | IO / 4 | Control with value 0x17; precise operation name **UNRESOLVED** (possibly event selection: **ASSUMED**, do not rely on it) | `0x412b67` |
| `0xc0088d0b` | IO / 8 | Pointer to parsed HDMI monitor information, consumed through a 0x144-byte caller buffer; EDID-related GET | `0x412c60`, consumers `0x416dd0`, `0x416eb0` |
| `0xc0088d0c` | IO / 8 | `GET_HDMI_STATE`, pointer to one byte; 0 follows the no-link/failure path, 2 the ready path, other states retry | `0x413045`, `0x424973` |
| `0xc0108d0e` | IO / 16 | Pointer to KSV-related data + byte capacity 0x4b at +8; computed from `0xc0088d0f + 0x7ffff`; exact official name **UNRESOLVED** | `0x412d97–0x412db6` |
| `0xc0088d0f` | IO / 8 | Pointer to byte count, clamped to 0x4b before publishing KSV-related data; error label says `GET_AKSV` | `0x412d7a` |
| `0xc0108d10` | IO / 16 | `GET_HDMI_CONFIG`: +0 pointer to **device-output byte**, +8 pointer to **transmitter-type byte**. Both initially 1; transmitter type 2 selects an alternate feature path | `0x4237a6`, `0x4134bc` |
| `0xc0048d11` | IO / 4 | `CONTROL_HMDVIEW_MODE`, scalar | `0x423f40` |
| `0xc0188d12` | IO / 24 | HDCP mode: first two bytes are enable/mode, rest zeroed; named by `hdmi_set_hdcp_mode()` caller diagnostics | `0x4132d3`, caller `0x41cfaa` |
| `0xc0048d14` | IO / 4 | HDCP on/off scalar, per caller logging | `0x41295b` |
| `0xc0048d16` | IO / 4 | Scalar initialized to 1; caller records whether ioctl itself succeeds. Exact operation name **UNRESOLVED**; **not established as a GET** | `0x423add` |
| `0xc0048d18` | IO / 4 | `AUDIO_ASP`, enable/disable scalar | `0x4245b3`, `0x4246f3` |
| `0xc0048d19` | IO / 4 | Scalar forwarded from core control (`0x4054c7`); precise meaning **UNRESOLVED** | `0x4131d0` |
| `0xc0108d1a` | IO / 16 | `GET_DP_STATE`: two pointers to one-byte outputs, initialized to 0 | `0x42397b` |
| `0xc0108d1b` | IO / 16 | Raw EDID GET: +0 pointer to up to 4 × 128-byte blocks, +8 pointer to one-byte block count; wrapper clamps count to 4 and accepts 0 | `0x4135d6` |
| `0xc0048d1e` | IO / 4 | CEC on/off scalar, per caller logging | `0x412a73` |
| `0x20008d1f` | N / 0 | CEC OneTouchPlay transmission; ShellCore only | ShellCore `0x586c7b` |
| `0xc0048d20` | IO / 4 | CEC standby acknowledgement/policy control; scalar derives from inverted acceptance flag, 1 on rejected standby. Exact enum meaning **UNRESOLVED** | ShellCore `0x58683e`, `0x5869f8` |
| `0xc0048d21` | IO / 4 | CEC-related scalar used next to CEC enable and delays; precise operation **UNRESOLVED** | `0x4133da`, callers `0x404bd7`, `0x404c00` |

`GET_HDMI_CONFIG` is **hardware topology**, not HPD. Its initial 1/1 values
survive the failed ioctl in r33; that log is not a retail measurement of 1/1.
The later connected measurement is 1/2. Returning 0/0 to mean “unplugged”
would conflate two different interfaces.
The parsed monitor buffer's complete field semantics are not established here;
zeroing it and claiming a valid monitor would manufacture capabilities.

### `/dev/av_control`, group 0x9a

Names come from the caller's diagnostics; they describe intent, not proof of
hardware completion. `crtc=0` is written by several wrappers even where the
wrapper accepts an apparent crtc argument. Padding is often untouched.

| Command | Direction / bytes | Meaning / outer payload notes | Address |
|---|---|---|---|
| `0xc0089a01` | IO / 8 | CRTC_ENABLE: u32 crtc=0, byte enable at +4 | `0x488aa8` |
| `0xc0089a02` | IO / 8 | CRTC_BLANK: u32 crtc=0, byte blank at +4 | `0x488b46` |
| `0xc0089a03` | IO / 8 | CRTC_ENABLE_DATA_REQ | `0x4890f8` |
| `0xc0089a04` | IO / 8 | CRTC_SET_DBUFF | `0x488e48` |
| `0xc0089a05` | IO / 8 | CRTC_SET_MASTER_UPDATE_LOCK | `0x488ee8` |
| `0xc0089a06` | IO / 8 | CRTC_ENABLE_DCFE_CLOCK; crtc + control | `0x489198` |
| `0xc0189a07` | IO / 24 | CRTC_SET_TIMING: u32 crtc, pointer +8, two u32 selectors +16/+20 | `0x488d47` |
| `0xc0089a08` | IO / 8 | CRTC_ENABLE_PREFETCH | `0x488f88` |
| `0xc0089a09` | IO / 8 | CRTC_SET_HBLANK_EARLY | `0x48905a` |
| `0x20009a0a` | N / 0 | CRTC_CANCEL_VGA | `0x48921e` |
| `0xc0049a0c` | IO / 4 | PLL_SET_APLL; scalar | `0x48a97d` |
| `0xc0109a0d` | IO / 16 | PLL_SET_PPLL | `0x48a8dd` |
| `0xc0109a0e` | IO / 16 | PLL_SET_DISPCLK; requested clock and pointer-bearing outer payload | `0x48aa82` |
| `0xc0189a0f` | IO / 24 | DP_ON | `0x489621` |
| `0xc0189a10` | IO / 24 | DP_OFF | `0x4896ec` |
| `0xc0109a11` | IO / 16 | DP_SET_MSA: crtc, two byte selectors at +4/+5, pointer +8 | `0x4897c7` |
| `0x20009a12` | N / 0 | MPCT_SETUP | `0x48ac8b` |
| `0xc0089a13` | IO / 8 | FMT_SET_PIXENC | `0x48a296` |
| `0xc0089a14` | IO / 8 | FMT_SET_SUB_MODE | `0x48a386` |
| `0xc0089a15` | IO / 8 | FMT_SET_TRUNC_DEPTH | `0x48a1a9` |
| `0xc0109a16` | IO / 16 | FMT_SET_SPA_DITHER | `0x489fbd` |
| `0xc00c9a17` | IO / 12 | FMT_ENABLE_CRC | `0x489d16` |
| `0xc0109a18` | IO / 16 | FMT_GET_CRC: u32 selector (<3), pointer +8; pointee size **UNRESOLVED** | `0x489c07` |
| `0xc0109a19` | IO / 16 | FMT_SET_CLAMP | `0x48a56d` |
| `0xc0089a1a` | IO / 8 | FMT_ENABLE_TRUNC | `0x489e09` |
| `0xc0049a1b` | IO / 4 | FMT_DISABLE_TRUNC | `0x489eeb` |
| `0xc0089a1c` | IO / 8 | FMT_SET_SRC | `0x48a4c4` |
| `0xc0089a1d` | IO / 8 | FMT_SET_TRUNC_MODE | `0x48a0b6` |
| `0xc0089a1e` | IO / 8 | BLND_ENABLE_PTI | `0x48ab50` |
| `0xc0089a21` | IO / 8 | DP_ENABLE_TSINK | `0x489a86` |
| `0xc0189a22` | IO / 24 | DP_GET_DPRX_CRC: crtc=0, two pointers +8/+16; pointee extents **UNRESOLVED** | `0x489b36` |
| `0xc0609a23` | IO / 96 | UPDATE_VMODE_PARAMS; mixed inline fields and user pointers | `0x4894e4` |
| `0xc0049a24` | IO / 4 | NOTIFY_HDMI_CONNECT_STATE; accepts only 0/1 in wrapper | `0x4892ca` |
| `0x20009a25` | N / 0 | UPDATE_HDMI_CONNECT_STATE_BY_SETMODE | `0x48934e` |
| `0x20009a26` | N / 0 | NOTIFY_SETMODE_SOC | `0x4893ae` |
| `0xc0049a27` | IO / 4 | BLND_DMIF_CLEAR_UF_INT | `0x48ac1e` |
| `0xc0089a28` | IO / 8 | CRTC_PRE_BLANK | `0x488be6` |
| `0xc0089a29` | IO / 8 | CRTC_CHECK_READY_FLAG; outer u64 pointer, output extent **UNRESOLVED** | `0x488c8c` |

No request for missing numbers is inferred. None of these requests is a generic
“succeed if no cable” operation established by the consumer. Even the semantic
GETs of CRC/ready status are excluded from retail experiments until their
pointed-to sizes and non-destructive behavior are known.

## Initialization gates and the smallest defensible answer set

The important static sequence is:

1. Controller `action_initialize` opens av_control, initializes the DCE client,
   opens hdmi, checks topology, attempts the unnamed `0xc0048d16`, and sets up
   MPCT. Failure logging does not prevent the later CoreInit call; r33 proves
   this for the absent-device case.
2. Once av_control opens, `0x48acd0` newly exposes CANCEL_VGA, repeated
   PLL_SET_DISPCLK(70000), DCFE-clock controls and APLL controls. A timeout is
   bounded to roughly eleven 1 ms waits. **Do not turn all of these into success
   stubs to silence their logs.** Whether failure is acceptable at the final T2
   service contract must be checked in a new VM trace.
3. `sceAvSettingCoreInit` at `0x402bc0` creates its shared memory/event flag,
   computes boot mode (`0x40b0a0`) and queries HDMI topology (`0x413470`).
   Normal mode is 0; safe mode is 1, another registry-selected mode is 2.
   The r33 missing safe-mode sysctl and registry value select normal mode.
4. It starts helper threads and opens mbus/hdmi at `0x4030bb → 0x412830`.
   **Subtlety:** this helper returns the hdmi fd, not a combined status for both
   opens. Thus mbus failure can be masked by a successful hdmi open; preserve
   a valid event fd rather than relying on that bug. A negative result at
   `0x4030c2` directly becomes `0x809a00ff`.
5. Normal mode takes `0x4030e5 → 0x40e370`: it opens `/dev/scanin`, allocates and
   maps direct memory, initializes scan-in state and has further ioctl work.
   The scanin open at `0x40e3dc` fails to the internal-error path. Its minimal
   faithful implementation is a separate dependency, not permission to report
   another boot mode. The option A implementation below now supplies those
   prerequisites with explicitly bounded headless semantics.
6. In the non-safe path, `0x4032d3 → 0x4067e0` performs the initial mbus read.
   A disconnected record selects the disconnect handler; connected selects
   EDID retrieval and mode-setting work. Exact retail empty-queue behavior is
   unmeasured. A block here precedes the IPC publication.
7. Normal mode publishes **`SceAvSettingIpc`** through `0x4032e1 → 0x40f6e0`
   (name at `0x40f74a`), then sets up kqueue and the polling thread. Shared-memory,
   event-flag, mutex, allocation and IPMI failures remain independent gates.
   Publication occurs before CoreInit's final return; check both separately.

The following is the implemented headless AV model. Unmeasured mbus and
scanin policy remains ASSUMED pending retail/VM validation; runtime publication
is a separate acceptance gate:

| Operation | Candidate answer / boundary |
|---|---|
| Open all three nodes | Success for authorized callers, correct modes; allow both controller/core hdmi opens. This removes the measured absent-node barrier. |
| HDMI GET_HDMI_CONFIG | Successful two-byte pointer copyouts of an explicitly chosen hardware profile. The implementation uses the **MEASURED connected and unplugged** 1/2 profile. Do not tie topology to cable presence. |
| HDMI GET_HDMI_STATE | Successful one-byte copyout of state 0, **MEASURED unplugged** and matching the consumer's READ no-link path. Never return ready state 2 to advance startup. |
| HDMI GET_DP_STATE | Copy bytes ff/1b to the two destinations: **MEASURED connected and unplugged**. Bit meanings remain unresolved. |
| HDMI raw EDID GET | Return signed Sony error `0x80370009` with carry set and all output untouched: **MEASURED unplugged**. No fabricated zero-block success. |
| HDMI parsed-monitor GET | Return ENOTTY plus diagnostic; no supported parsed-monitor reply is established. The caller has its own monitor-info error fallback; the kernel must not synthesize a valid monitor. |
| mbus initial state | Candidate **one disconnected state snapshot per open**, system=9, event=0, payload=0, remaining record zero (**ASSUMED** delivery policy and unused fields). This describes the headless state; it must not claim a connection or completed operation. It satisfies the identified initial-read gate, but is not proven retail behavior. |
| mbus after initial snapshot | Empty queue; blocking read sleeps interruptibly, nonblocking read EAGAIN; poll and EVFILT_READ report no readiness. Snapshot makes readiness report exactly one complete 48-byte record. No timers, periodic hotplug or invented link-complete events. |
| av_control requests | Initially ENOTTY plus diagnostic for the entire inventory, including MPCT; r33 shows MPCT failure is not the direct CoreInit gate. If a newly exposed request proves essential, add only its understood state transition, not unconditional success. No CRC, timing completion or clock-ready fabrication. |
| HDMI setters and unidentified requests | ENOTTY plus diagnostic initially, including `0xc0048d16`. Disabling ASP/AV output or setting mute can later be accepted only with explicit local state semantics and evidence that the headless path needs them. Enabling a nonexistent active link must not manufacture one. |

The candidate snapshot must be reviewed as an **explicit ASSUMED boot contract**.
If retail instead exposes an initial empty read/error, the emulator should match
that behavior and the caller's no-connection path. An empty queue borrowed
unchanged from metadbg is not a substitute for resolving this question.

## Read-only retail experiments and owner-only follow-up

Separate experiments follow `t2_dev_list.c`'s freestanding raw-syscall style:

| Source | Only ioctl | Output |
|---|---|---|
| `tests/experiments/t2_hdmi_get_config.c` | `0xc0108d10` | device-output and transmitter-type bytes, return/carry/errno, guard bytes |
| `tests/experiments/t2_hdmi_get_state.c` | `0xc0088d0c` | state byte and guards |
| `tests/experiments/t2_hdmi_get_dp_state.c` | `0xc0108d1a` | two link-status bytes and guards |
| `tests/experiments/t2_hdmi_get_edid.c` | `0xc0108d1b` | returned block count, per-block change/checksum summaries, guards; no EDID identity bytes logged |

Each opens **only `/dev/hdmi`, O_RDONLY**, sends one identified GET, and closes
only its own fd. No retry with O_RDWR, no SET, IC_INIT, unnamed 0x16, read,
MBUS subscription/drain, mmap, CEC or VideoOut operation. Failure/permission
denial is a useful result and must not trigger driver setup. The source-level
classification is READ from the getters above; the retail kernel internals
were not inspected. These probes cannot measure an unplugged answer while
the owner's active display stays plugged in. They can measure the live
hardware profile and live GET/error behavior without requesting display changes.
Sink-off/unplugged measurements require a separately authorized future session
in that pre-existing physical state; this task neither requests nor performs it.

The normal experiment host does not open VideoOut, and automatically discovers
new experiment sources after rebuilding; see
[`host/README.md`](../../tests/experiments/host/README.md). No deployment command
was run by this worker. The four `.expected` files above record the supervisor
captures, with EDID restricted to count/validity. Keep privileged-payload
results separate from `.app.expected` results;
a game-process permission failure is not a verdict on SysAvControl's access.

## Implementation design and evidence boundaries

Use **one `sce_av.c` lifecycle with three distinct nodes**, plus a
small `sce_av.h` containing only supported payloads/constants. This provides
setup/rollback and a shared hardware-profile/headless state without
pretending the three nodes have interchangeable protocols. Load/unload from
the existing SCE image-activator module lifecycle, as for metadbg. Destroy
partially created nodes on failure. The implementation extends `sce_inuse()`
to cover open-file AV references, so teardown never runs with live AV readers.

The state is: immutable hardware profile; sink absent; no EDID; no trained
link, authenticated HDCP or audio transport; a per-open mbus snapshot/queue
cursor. Requested configuration, if later supported, is separate from active
transport. No real GPU, display or console is accessed. Per-open queues prevent
one opener consuming another opener's initial snapshot; that policy is ASSUMED
and must remain replaceable. These AV queues retain no raw process or user
pointers; scanin uses the explicit owner-detach protocol documented below. Queue/sleep/select/knote synchronization must share one
predicate; never hold a mutex over copyout or teardown drain.

Enforce `sce_exec_sysvec != NULL && p_sysent == sce_exec_sysvec` at open and
every data/ioctl/event operation, including inherited/transferred descriptors.
Native FreeBSD and a future distinct Prospero personality get EPERM. Names,
root uid and jail membership do not substitute for the sysvec check.
Create all nodes root:wheel **0600**. Add `av_control`, `hdmi`, `mbus_av`,
`scanin` unhide rules to `config/devfs.orbis.rules` ruleset 100; retain the flattened
jail baseline. Scanin uses a separate cdev with the owner-scoped lifetime below.

Recognized pointer GETs must use bounded `copyout` to the pointed-to one-byte
outputs, return EFAULT on invalid pointers, preserve outer pointer values and
not expose padding. Validate the full outer request size/direction. A two-output
copyout may partially complete before EFAULT; do not claim atomicity without
retail evidence. Never zero an entire pointer-bearing outer buffer. Failed
headless EDID must not touch either destination or its outer request. Unsupported read/write and
mmap on control nodes stay unsupported (metadbg's documented FreeBSD defaults
are ENODEV and EINVAL respectively); do not expose synthetic MMIO or DCE memory.
The mbus short-buffer policy is ASSUMED: reject buffers smaller than 48 with
EINVAL and preserve the queued record, return only whole records for larger
buffers, zero-length read returns 0 without consuming a snapshot.

Unknown ioctls return ENOTTY with bounded, once-per-node/group/number diagnostics
including full command and size. Do not log user payloads. FIONBIO/FIOASYNC may
acknowledge file-layer flags after the caller check, as metadbg does; this does
not establish Sony notification behavior. The mbus kqueue read filter must be
implemented if this candidate ships: metadbg's ENODEV kqfilter default would
reject the caller's actual subscription. Control-node poll must not inherit a
misleading always-readable default. Unsupported filters fail explicitly.

Add three `[[device]]` records to `contracts/orbis/devices.toml`, marked
`status = "partial"`, with modes, isolation, unknown-ioctl policy, evidence
references and tests. Add `[[device.ioctl]]` entries **only for implemented
full words**, with encoded direction/outer size and READ locators above.
Record ASSUMED replies separately from the request facts. Use `types.toml`
layout assertions for supported outer structs; reference orbdata facts by path
and selector rather than retyping generated measurements. No contract entry
may label this research inventory as completed device support. The implementation
adds these contract and devfs records. Architecture and ADR files are unchanged.

Validation for implementation must cover caller denial after fd transfer,
0600 ownership and jail visibility; wrong size/direction; unknown ENOTTY/log
bounding; pointer EFAULT and canaries; profile independent of sink state;
EDID signed error and untouched outputs; no fabricated ready/link state; two mbus openers, initial snapshot,
short/nonblocking/interrupted reads, poll/EVFILT_READ agreement, no repeated
readiness after draining, exit/unload and failed-create cleanup. Exercise actual
driver handlers with host doubles and the guest ABI; do not test a separately
written model alone.

The acceptance run is a new **S24 --pre SceSysAvControl** run with the same r33
inputs. Inspect the newly exposed av_control and scanin operations, verify
CoreInit's final success, publication of `SceAvSettingIpc`, and SysCore's client
progress. A successful open, missing error log or merely live polling thread
does not satisfy this criterion. Full T2/ShellCore boot remains a broader gate.

## What T5 must replace or extend

Keep the syscall/cdev ABI fixed and replace the state provider behind it:

- Sink absence, raw/parsed EDID and HDMI/DP status become actual backend
  observations. Hardware topology remains a separate profile, possibly chosen
  for the backend; a cable event must not change transmitter identity.
- The mbus initial snapshot and subsequent transitions must use one coherent
  state generation, real event ordering, per-open subscription semantics and
  readiness wakeups. No permanently-empty queue shortcut may leak into the ABI.
- Requested CRTC/PLL/MPCT/FMT/BLND and HDMI video/audio/AVOUT/ASP settings need
  validation and backend completion before success; CRC and ready queries must
  report backend data. Do not give T2 callers permanent fictitious completions.
- Headless HDCP/CEC limitations must become explicit backend capability/policy;
  do not silently claim authentication, transmit CEC traffic or emulate secrets.
- `/dev/dce` port handles, buffers, flip labels/mappings, vblank and flip events
  belong to T5 (S01/orbdata), not these control nodes. T5 must coordinate DCE's
  output state with AV state; a connected HDMI answer alone is not VideoOut.
- `/dev/scanin` registration and direct-memory ownership must survive the T5
  transition. Replace ASSUMED initializer #6, idle stop and ENODEV start policy
  with backend state and quiescence. Retain allocation/object/domain holds; add
  hardware permissions, wiring/bus mappings only for an actual producer.

## Research-step validation (before implementation)

All four prepared probes compile **PASS** against the experiment host's
`ps4abi.h`, using `clang -target x86_64-unknown-freebsd -ffreestanding -std=c11
-Wall -Wextra -Werror -c`; objects are outside the repository. A source audit
confirms one identified ioctl per probe and no dynamic calls, device reads or
mmap. No console/VM execution or expected-output claim is made. Command table
checks **PASS** for 26 HDMI and 38 av_control full words, directions and outer
sizes; document-relative links resolve. `git diff --check` and an explicit
whitespace/newline check of all six untracked files **PASS** (git's diff alone
does not inspect untracked files). This was the research-step validation; implementation checks follow below.

## Owner-only unplugged follow-up

One unplugged **GET_HDMI_STATE** run would settle the state-0 assumption for
this machine. It would not settle MBUS initial-state delivery or scan-in. For
one unplugged session, rerun all four existing probes so the state, EDID count,
DP bytes/error and topology invariance are captured together. A powered-off
TV is not a substitute for physically unplugging the HDMI cable at the console.
The worker must not perform the session or contact the console.

Using the same installed experiment host as described in
[host/README.md](../../tests/experiments/host/README.md), the owner can select
one experiment with this function (commands below are instructions, unexecuted):

```sh
KIT="$HOME/src/orbis-ports/orbis-porting-kit"
OBJ="$HOME/src/orbkit-dev/obj/exp-host"
select_av_probe() {
    printf '%s\n' "$1" > "$OBJ/opexp.cfg"
    "$KIT/scripts/ps4/deploy.sh" --also "$OBJ/opexp.cfg:/data/opexp.cfg"
}
select_av_probe t2_hdmi_get_state
# With HDMI unplugged: launch the experiment title, wait for run.end,
# close the title, then collect its log before selecting the next probe.
PS4_LOG_DIR="$OBJ/logs-unplugged-state" "$KIT/scripts/ps4/logs.sh" opexp
select_av_probe t2_hdmi_get_config
# Launch, wait for run.end and close the title again.
PS4_LOG_DIR="$OBJ/logs-unplugged-config" "$KIT/scripts/ps4/logs.sh" opexp
select_av_probe t2_hdmi_get_dp_state
# Launch, wait for run.end and close the title again.
PS4_LOG_DIR="$OBJ/logs-unplugged-dp" "$KIT/scripts/ps4/logs.sh" opexp
select_av_probe t2_hdmi_get_edid
# Launch, wait for run.end and close the title again.
PS4_LOG_DIR="$OBJ/logs-unplugged-edid" "$KIT/scripts/ps4/logs.sh" opexp
```

Keep the cable unplugged for the four launches and retain the raw captures
outside the repository. Restore it afterward. No SET ioctl, MBUS read, mode
switch or EDID bytes are needed. If the earlier captures used the privileged
payload harness rather than the title host, rerun those same four source files
with that same harness; do not mix privilege contexts in one expected fixture.

## Implementation

`kernel/sys/compat/sce/sce_av.c` creates three 0600 root:wheel cdevs through one
shared cdevsw, dispatched by the node's unit. Module setup/rollback and unload
are wired in `imgact_sce.c`; the orbis module Makefile includes the new source.
The three names and the separate scanin node are explicitly unhidden in jail
devfs ruleset 100. Device records are partial, with generated request/event layout
assertions in `sce_av_layout.h` from `contracts/orbis/types.toml`.

The implemented answers are deliberately limited:

- HDMI GET_CONFIG copies device output 1 and transmitter type 2: **MEASURED
  connected and unplugged**. Topology is independent of sink presence.
- HDMI GET_STATE copies byte 0: **MEASURED unplugged**, matching the READ no-link
  branch; it never reports connected-ready state 2.
- HDMI GET_DP_STATE copies ff/1b: **MEASURED connected and unplugged**. Bit
  meanings remain unresolved and are not used to synthesize link transitions.
- HDMI GET_EDID returns `(int32_t)0x80370009U`: **MEASURED unplugged**. It writes
  neither nested destination. The nonzero signed error also prevents native
  sys_ioctl's outer IOC_OUT copyout. It stores no EDID or monitor identity.
- Every av_control ioctl, HDMI setter, unidentified request and mbus ioctl
  returns ENOTTY with a bounded diagnostic containing path, full word and size.
  FIONBIO/FIOASYNC acknowledge only the file-layer flags after authorization.
- Each mbus open gets one **ASSUMED** disconnected snapshot: 48 bytes, system 9,
  event 0, remaining fields zero. This is a state snapshot, not a fake connection
  or completion. After it is consumed the queue stays empty; there are no producers.
  Zero-length reads return 0; reads shorter than 48 fail EINVAL without consuming
  the snapshot; a larger read transfers exactly one record. EFAULT preserves it
  for retry. These detailed read policies remain ASSUMED pending retail evidence.
- Empty blocking reads sleep with PCATCH; nonblocking reads return EAGAIN without
  changing the buffer. Readers sharing an open file serialize around uiomove,
  so only one receives its snapshot. Different opens receive independent snapshots.
  Poll and EVFILT_READ use the same locked pending/copying predicate; kqueue reports
  48 available bytes before consumption and zero afterward. Copyout runs without
  the mutex, and failed copies wake readiness waiters for retry.

Open, ioctl, read, write, poll, mmap and kqueue registration check the current
Orbis sysvec, rather than process name, uid or jail. Native/prospective Prospero
callers are refused even with an inherited fd. Unauthorized poll reports POLLERR;
an already-attached read knote evaluated by a native caller reports EV_ERROR /
EPERM instead of AV data. No device mappings exist (Sony mmap returns EINVAL).
Open-file cdevpriv reference counts also prevent module unload after a native
exec retains a descriptor/knote. This is stronger than checking only live Orbis
processes. Last-file destruction drains select state and destroys its empty
knote list and mutex. Module unload is refused while references remain; it
cannot tear down a sleeping AV reader, so no fabricated teardown data/wakeup
path is required. Failure to create any of the three nodes rolls back earlier
nodes, and a failed cdevpriv attachment frees all of its per-open state.

### Scan-in READ evidence and implementation boundary

The research committed as `d9a594c` stopped before implementation. The owner
then selected option A and explicitly authorized the inert device and an
ASSUMED initializer answer. The inventory below remains READ evidence; the
implementation/policy section records what is now supplied. Physical DMA is
not required by this inert backend and is not claimed to reproduce retail.

The supervisor reported the pre-implementation `0x809a0002` result. Retail
0600 node identity is MEASURED; request layouts, call sites and caller error
interpretations below are READ, not retail scanin measurements. Register,
unregister and start/stop are inferred descriptive roles. No unplugged retail
registration or initializer result is available.

#### Sources and completeness boundary

The FW images and hashes above remain the sources. Additional orbdata references
at the same revision (reference these records; do not duplicate them):

- `measured/ps4/libkernel/kernel.json`, `kernel.calls.found`: protect command
  `0xc018800f` at relative `0x18930`, wrapper `0x188d0`; PID variant `0x18970`.
- `measured/ps4/libkernel/core.json`, `functions`, and
  `external/ps4libdoc/system/common/lib/libkernel.sprx.json`: export identities
  for `sceKernelProtectDirectMemory` (`k1jIkFHa9OU`) and its ForPID variant
  (`cBp0Ad-24LA`), allocation, size and named mapping. The static equivalents
  in SceSysAvControl are followed directly below.
- `measured/ps4/images/libSceAvSetting.sprx/{identity,kernel}.json` and its
  external ps4libdoc export identities. Old `OpenLoopbackBuffers`,
  `CloseLoopbackBuffers` and `GetLoopbackBuffer` names are catalogued only for
  firmware 1.05–2.57; they are absent from the actual 11.00 module exports.
  They cannot establish an 11.00 scanin buffer-consumer contract.
- [Direct-memory design](m3-dmem-design.md), particularly the deferred
  protect/PID request, and production `sce_dmem.{c,h}` / `sce_vm.c`.

A scan of all 544 plain ELF images for the literal node and group-9e immediate
requests found the node only in SceSysAvControl. Its cached scanin fd at
`0x4c45e0` is used by the initializer, termination, and four control wrappers.
Following **all direct references to that fd** finds only open O_RDWR=2, the
four ioctl numbers below and close. No scanin-fd read, write, poll, kqueue/event
registration or mmap is established. This bounded inventory does not exclude
constructed paths, arbitrary fd passing or future firmware.

The actual 11.00 libSceAvSetting exposes IPC mode-change clients (including
`ChangeOutputMode`, `ChangeOutputMode2`, `ChangeOutputMode3` and the diagnostic
variant), rather than directly opening scanin. Core's mode handler `0x402480`
uses the single-mode wrapper for port kind `0x7001` (`0x4024fa`) and the channel
wrapper for `0x7002` / `0x7003` (`0x40258a`, channel 0/1). Process cleanup at
`0x4026ea` / `0x40272e` stops the corresponding channel. Event handling
`0x406e2f` and mode-update sites `0x408813`, `0x408867`, `0x408895` invoke the
stop-all wrapper. libSceVideoOut's separate `/dev/dce` path is not evidence that
scanin can be acknowledged as a headless HDMI GET.

#### Exact CoreInit sequence (READ; pre-implementation failure predictions)

Normal CoreInit `0x4030e5` calls initializer `0x40e370` with first argument zero;
the other three arguments come from the selected mode/profile globals. There
is **no HDMI sink-presence test that skips this allocation/registration**.

| Order | READ operation | Result dependency |
|---|---|---|
| 1 | `open("/dev/scanin", 2)` at `0x40e3dc` | Current ENOENT becomes `0x809a0002` at `0x40e615`. |
| 2 | Direct-memory size; allocate at `0x40e495` through `0xc0288001` | Search [0, reported size), type 3, alignment 2 MiB. Allocation failure propagates. |
| 3 | Named direct mapping at `0x40e4cc`, name `SceAvSettingScanInCore` | CPU protection 1, caller flags 0, 2 MiB alignment; wrapper maps shared direct memory and names it with syscall 588. |
| 4 | `sceKernelProtectDirectMemory(token, length, 0x10)` at `0x40e4e6` | Success required **before any scanin ioctl**. |
| 5 | Register 168-byte buffer descriptor at `0x40e760` | Failure becomes `0x809a0002`. |
| 6 | Zero-initialized 32-byte command #6 at `0x40e78e` | Output ignored; success required before initialized flag is set at `0x40e79a`. |

Protect's static wrapper `0x43d900` issues **`0xc018800f`**, IOC_INOUT,
group `0x80`, number 15, size 24, at `0x43d944`: `u64 token@0`, `u64 length@8`,
`u32 pid=0@16`, `u32 protection=0x10@20`. The command operates on the direct
allocation token, not the CPU virtual address. Its permissions, device scope,
PID ownership and alias behavior are not established by the wrapper writes.
The `0x10` bit has a GPU-read interpretation in the separate mmap/mprotect ABI;
that does not prove equivalence of this physical-range ioctl to syscall 74.
Do not translate it to CPU `PROT_NONE`, or merely accept it as GPU metadata.

At research base `d9a594c`, dmem supported size/allocate/release/available only.
If only scanin open had been added, step 4 would have returned **ENOTTY (25)**,
converted by the static wrapper to **`0x80020019`** and propagated by the
initializer at `0x40e61d`. This is a **READ prediction**, not an S24 measurement.
It unmaps and releases the allocation. CoreInit's negative check at `0x4030ea`
then takes `0x403568`, preserving the error; the initial mbus read at `0x4032d3`
and IPC publication at `0x4032e1` would remain unreachable. Option A now
implements protection and registration rather than this open-only change. A successful open plus
successful register stubs would not fix the earlier protection failure.

#### Complete scanin request inventory in the identified callers

Direction describes the encoded ioctl transport, not whether it is safe to
probe on retail. In particular, IOC_INOUT does not mean a read-only GET.

| Command | Direction / outer size | READ payload and role | Call sites |
|---|---|---|---|
| `0x80a89e04` | IN / 168 | Buffer registration below; contains nested user virtual addresses and direct token. | `0x40e760` |
| `0x80049e05` | IN / 4 | One zero u32, termination/unregister role. | `0x40e858` |
| `0xc0209e06` | INOUT / 32 | Eight zero u32 words; returned words are not inspected. **Meaning and driver side effects UNRESOLVED.** Computed as #4 plus `0x3f780002`. | `0x40e78e` |
| `0xc0209e07` | INOUT / 32 | Eight inline u32 control words, formats below. No nested pointer established. Returned words are not consumed by these wrappers. | `0x40e9e7`, `0x40eac0`, `0x40eced`, `0x40f317` |

All four have group `0x9e`, request numbers 4–7 respectively. There is no basis
for adding broad group acceptance or treating unknown words as successful GETs.

For #7 the eight words are, in order:

| Role | Inline words, all omitted words zero |
|---|---|
| Single/global start, wrapper `0x40eb60` | `{0, width, height, refresh_or_mode_flags, aux0, aux1, 0, flags}` |
| Single/global stop, wrapper `0x40ea60` | `{1, 0, 0, 0, 0, 0, 0, 0}` |
| Channel start, wrapper `0x40f0d0` | `{4 or 7, width, height, refresh_or_mode_flags, aux0, aux1, channel, flags}` |
| Channel stop, wrapper `0x40e970` | `{5 or 8, channel, 0, 0, 0, 0, 0, 0}` |

Start op 7 and stop op 8 select the wrapper's paired/alternate flag. The exact
hardware meaning is unresolved. Channel is 0/1 in the identified Core callers.
The mode helper resolves geometry/refresh; supported geometry includes 720×480,
1280×720, 640×360, 864×480, 960×540 and 1920×1080. Bits carrying buffer count
(2/3/4 in bits 8 upward, including `0x200`/`0x300`/`0x400`) and input-derived
flags from input bits 6/7 are carried separately in the last word:
`((input_flags >> 7) & 1) | (((input_flags >> 6) & 1) << 1)`. Exact aux/flag
meanings remain unresolved. The channel wrapper restricts buffer counts further by profile.
A zero input format takes a stop branch; it does not request a zero-sized frame.

Start failures explicitly translate errno EBUSY=16 to `0x809a0083`,
EOPNOTSUPP=45 to `0x809a000c`, ENODEV=19 to `0x809a0082`, and other errors to
`0x809a0080`. These are usable caller error paths for a future no-engine
backend, **not measured headless driver replies**. They do not make initializer
#4/#6 failures optional. Channel stop failure maps to `0x809a0002`; single stop
failure maps to `0x809a0080`. Successful channel starts/stops maintain the
caller's active count and paired flag (the start update is conditional on a
non-null applied-result pointer); claiming completion changes that state.

#### Registration: shared user buffers, not mmap of scanin

The caller zeroes all 168 bytes and fills this LP64 layout. All address entries
are 64-bit values in the registering process; they must never become unchecked
kernel or bus addresses.

| Offset | Type | READ value / interpretation |
|---|---|---|
| `0x00` | `u64[8]` | Primary user virtual addresses; unused slots zero. |
| `0x40` | `u64[8]` | Secondary plane/alias user virtual addresses; unused slots zero. |
| `0x80` | `u64` | Direct allocation token (distinct from mapping VA). |
| `0x88` | `u32` | Total allocation byte length. |
| `0x8c` | `u32` | Alignment `0x200000`. |
| `0x90` | `u32` | Width. |
| `0x94` | `u32` | Height. |
| `0x98` | `u32` | Primary pitch, inferred from address stride. |
| `0x9c` | `u32` | Duplicate width; exact independent meaning unresolved, **not a buffer count**. |
| `0xa0` | `u32` | Zero. |
| `0xa4` | `u32` | Checksum. |

Checksum at `0x40e707`–`0x40e752`: 32-bit **FNV-1**, seed `0x811c9dc5`;
for every byte of the complete 168-byte record, including an initially zero
checksum field, multiply by `0x01000193` modulo 2^32, then XOR the byte.
Store the final accumulator at `0xa4`. This is multiply-then-XOR, not FNV-1a;
it is not evidence of driver-side checksum enforcement or cryptographic trust.

Let `a` and `b` be the first two initializer inputs; the actual CoreInit call
has `a=0`. Do not assign a hardware-model name to `b` without tracing its source.
The caller constructs these alternatives:

| Condition | Allocation | Width × height | Pitch | Populated slots per array |
|---|---|---|---|---|
| `b=0, a=0` | 6 MiB | 1280×720 | 1280 | 4 |
| `b=0, a≠0` | 32 MiB | 1920×1080 | 7680 | 4 |
| `b≠0` | 24 MiB | 1920×1080 | 1920 | 8 |

Primary slot `i` is `VA + i × height × pitch`. For `a=0`, the secondary region
starts after all populated primary slots, with secondary stride
`width × height / 2`. For `a≠0`, secondary slot `i` is primary slot `i` plus
`width × height`, an alias/offset rather than a separately allocated object.
No explicit per-slot length or buffer-count field is established in the ioctl.
The geometry suggests planar/packed capture formats, but pixel format and
producer/consumer protocol are **UNRESOLVED**; do not invent a black-frame
producer, frame-complete event, readback or secondary-plane length from it.

The mapping is shared direct memory created through the dmem wrapper, with
CPU read access. The scanin fd is **never passed to mmap** in this path. The
caller keeps the mapping/token/length at `0x4c9758` / `0x4c9750` / `0x4c9760`;
direct references to those globals show setup and teardown, not a userspace
frame writer or a dequeue API. Hardware sharing is strongly suggested by the
registration and protection sequence, but userspace alone does not prove the
retail driver's physical-contiguity, pinning, DMA or IOMMU implementation.

CoreTerm `0x40365f` calls `0x40e800`: #5 is issued **before** CPU munmap,
allocation release (`0x80108002`), fd close and clearing the initialized flag.
Even if #5 fails, the caller proceeds with unmap/release/close. A future driver
must quiesce any device access before that backing is reclaimed, including
close/crash/exec cleanup; storing bare user pointers until the next ioctl is
insufficient. Failure of #6 after #4 also goes directly to unmap/release without
#5, so failed initialization must not leave an engine or retained registration
using freed backing.

No scanin-fd event operation is established. The generic controller notification
function at `0x41f030` is named `av_control_notify_scanin_ready` and posts via an
already-installed callback; that is not a recovered scanin kernel event ABI.
Later mode-update code can wait for scanin stop (`0x40881d` onward), another
reason not to synthesize readiness/completion based on an ioctl's success.

### Option A implementation: protected, retained backing; no producer

**READ** fixes the request ABI and ordering. **ASSUMED, owner-selected** policy
permits an inert registered/initialized state with no capture producer. Nothing
here changes the measured headless HDMI reply to make initialization pass.

`kernel/sys/compat/sce/sce_dmem.c` implements protect `0xc018800f` with the exact
24-byte layout above. PID zero or self is accepted; foreign/negative PID gives
EPERM. Nonempty signed 16 KiB-aligned ranges require complete non-pooled
allocation coverage. Gaps give EACCES; invalid bounds/alignment give EINVAL.
The only observed mode is `0x10` (also in orbdata's VideoOutSecondary caller
`0x24c0`). Its **ASSUMED headless meaning** is device-readable access to that
direct range; mode zero revokes the grant. Other modes give EOPNOTSUPP plus a
diagnostic. This does not recover retail GPU/DCE page-table semantics. It is
not CPU mprotect: CPU permissions, VA GPU metadata, mapping names and type are
unchanged. Allocation records split at range boundaries and store the grant.
See [the dmem design update](m3-dmem-design.md#t2-scanin-follow-up-direct-range-protection-and-registrations-2026-10-22).

The new dmem registration interface validates allocation/type/grant coverage
and the **live VM object and offsets** across the complete supplied alias.
It retains an address-space reference, a VM-object reference and interval hold
counts. Release overlapping a held range returns EBUSY **before** any alias or
page removal; revoking/changing its grant also returns EBUSY. Same-grant
protection is idempotent. Multiple/overlapping registrations count independently,
and unheld subranges remain releasable. New allocations inherit no old grant.
CPU unmap/replacement does not release these holds or permit token reuse.
No user VA is used after validation. Tokens remain synthetic pool offsets,
never host physical/DMA addresses. A VM-object reference alone would be unsafe
because dmem release removes pages and reuses offsets independently of it.

`kernel/sys/compat/sce/sce_scanin.c` creates a separate Sony-only 0600
root:wheel cdev. Every operation checks sysvec and opening-image owner through
cdevpriv; another Sony process, including an RFMEM child, cannot adopt a passed
fd. `sce_proc_free` explicitly detaches that owner's registrations on **exit
and exec**, before dropping the owner. This clears borrowed owner pointers and
backing holds even if another process retains the file. Last close and #5 also
drop holds. Dropping a registration does not free the caller-owned allocation;
normal munmap/release remains the caller's responsibility. References keep both
the domain and backing alive while registered. Cdevpriv references prevent
module unload even after native exec retains an inert fd. Scanin load failure
unwinds AV/metadbg/dipsw/dmem and exec/fork registration in reverse order.

The file state is unregistered -> registered -> initialized, with no running
state. Register #4 accepts only the three complete caller layouts in the table:
matching allocation length, 2 MiB alignment, geometry, duplicated width, zero
field, all primary/secondary addresses and unused zero slots, and FNV-1 over
the 168-byte descriptor with its checksum field zeroed. It rejects malformed
layout/checksum with EINVAL, an already-registered file with EBUSY, and absent,
stale, wrong-type, offset-mismatched or unprotected backing with the dmem API's
error. Anonymous lookalikes cannot register. The entire live alias must match
the retained direct object, not merely be readable or have advisory metadata.

Initializer **#6** accepts **only eight zero words after registration**, leaves
all zero words unchanged and marks the inert registration initialized. This
is **ASSUMED**, based on the strongest available READ: the caller sends zeros,
checks success, ignores returned words, then marks itself initialized. No
retail measurement establishes its real side effects. Nonzero words or missing
registration give EINVAL; duplicate zero initialization is idempotent. It arms
no engine, writes no frame, creates no timer and posts no event. An outer ioctl
copyout fault can leave the inert registration held; unregister, last close,
owner exit and exec still release it. No failed initialization can leave a
producer accessing freed backing because no producer exists.

Unregister **#5** accepts the observed zero u32; nonzero gives EINVAL. It is
idempotent and clears both registration and initialized state. Known #7 idle
stop forms (ops 1, 5, 8, valid channel and zero remaining words) succeed without
completion events: **ASSUMED idle semantics**. Known start ops 0, 4, 7 return
ENODEV, using the READ caller's no-device path, never successful capture.
Unknown commands/control ops return ENOTTY with a bounded diagnostic containing
word and size; wrong size/direction is not accepted. Read/write give ENODEV,
poll reports no readiness, kqueue registration gives ENODEV, and scanin mmap
gives EINVAL. FIONBIO/FIOASYNC only acknowledge file-layer flags. Native/foreign
owner operations fail EPERM (poll POLLERR) before observing registration state.

Lock order is scanin sx -> aspace sx -> map -> object. No user copy occurs under
the scanin sx. Normal mutators honor the copying-fork gate; unregistration is
non-interruptible cleanup, changes no mapping and cannot strand a hold. Copying
fork remains rejected with live dmem; RFMEM shares backing but not device
ownership. T5 must supply actual permissions/producer/quiescence and #6's engine
contract before capture succeeds. No physical DMA or GPU execution is emulated.

### Sony ioctl error delivery: measured unplugged EDID

The existing Sony cdevs primarily return ordinary positive errno values; no
special Sony error translation hook exists. Orbis copies the native amd64
sysvec and retains `cpu_set_syscall_retval`. In the pinned FreeBSD source:

- `sys/kern/sys_generic.c:sys_ioctl` copies IOC_IN first, calls `kern_ioctl`,
  and copies IOC_OUT **only if error == 0**. `kern_ioctl`/devfs return the
  driver's signed int error; they do not restrict it to POSIX errno numbers.
- `sys/amd64/amd64/vm_machdep.c:cpu_set_syscall_retval` handles zero, ERESTART
  and EJUSTRETURN specially. Otherwise it assigns the signed int error to
  64-bit RAX (sign extension) and sets carry.
- `kernel/sys/compat/orbis/orbis_sysvec.c` inherits that return hook unchanged.

Thus `sce_av_ioctl` returns **`(int32_t)0x80370009U`** directly for no-sink EDID.
It does not return success with td_retval set, set errno out-of-band, return
EJUSTRETURN, modify a trap frame or change global sysvec error behavior. The
result is exactly carry=1, RAX=`0xffffffff80370009`, with outer/nested outputs
untouched. Ordinary EFAULT/ENOTTY and native callers retain their existing path.
This establishes that a signed Sony service code can traverse the errno-valued
return channel here; it does not claim all retail Sony drivers use this scheme.

### Option A tests and validation

Host tests execute production dmem/VM and scanin handlers with checked VM
objects, allocation records and refcounts under ASan/UBSan. They cover all
three observed layouts, malformed checksum/geometry/slots/alignment/token,
missing grants, wrong backing/offset/type/unit, partial protection, overlapping
holds, multiple opens, duplicate init/register, unmap while held, release and
revocation refusal, idle stop/no-engine start, no readiness/streams/mappings,
unknown diagnostics, native/foreign ownership, creation/cdevpriv failure,
unregister/close and owner detach with retained descriptors. Lifecycle tests
also exercise failed scanin load rollback and existing real sce_proc teardown.

The EDID error test executes the actual pinned FreeBSD **sys_ioctl and
cpu_set_syscall_retval functions** with a device-error double. It checks skipped
outer copyout, sign-extended RAX/carry, unchanged outer request and ordinary
errno/success behavior. The AV production-handler test independently checks
that the real driver returns that signed error and preserves nested outputs.

The new `scanin` guest group uses raw syscalls and real direct backing, including
registration/checksum faults, grant enforcement, reclaim/revocation refusal,
no frame readiness, unregister/re-register/close and RFMEM owner exit/native
exec while the parent retains its fd table and address space. The guest AV probe
checks full 64-bit EDID RAX and carry plus untouched pointers/guards, and measured
DP bytes. Native root probes cover all four nodes; AV devfs hide/restore and
0600 ownership checks include scanin. Guest images compile but **no guest/S24
execution has been performed**. Tests use synthetic records; no Sony bytes,
disassembly or EDID content enter the repository.

All five edited/new kernel objects (`sce_dmem`, `sce_scanin`, `sce_av`,
`sce_dynlib`, `imgact_sce`) compile using the actual configured LLVM 21 kernel
command and warning flags described below, including Werror and Wcast-qual.
Outputs are in `/private/tmp`; sources/includes redirect only this worktree.
Separate FreeBSD-header WITNESS/INVARIANTS checks cover the cdevs. No shared
FreeBSD source, pins or build patch state is modified; no full kernel link or
standard mutating build gate is claimed. Current test totals are recorded below.

Current option A results (2026-10-22):

- Full Orbis host discovery: **461 tests OK (4 skipped)**, including 22 dmem,
  3 scanin and 5 AV tests. ASan/UBSan production-handler checks PASS.
- Contracts `gen`/`check`: **365 syscalls / 34 structs PASS**; contract host
  discovery **98 tests OK**; experiment-host discovery **51 tests OK**.
- All five affected kernel objects under the actual configured kernel compiler
  and warning flags: **PASS**. AV/scanin WITNESS/INVARIANTS header checks PASS.
- Guest scanin and both AV images compile; `git diff --check`, new-file whitespace
  and research-note relative links PASS. Existing ResourceWarnings are non-fatal.
- **No guest execution, S24 re-run, full kernel link/build or console contact.**

### Review follow-up: holds released before retained-fd close

For **each** owner-exit and native-exec case, the extended guest test first
checks that the live registration rejects both protect #15 revocation and dmem
release with `EBUSY`. After detach, before closing the retained descriptor, it
checks `F_GETFD` success, successful explicit protect #15 mode-zero revocation,
and `EACCES` when a fresh scanin file tries to register the still-mapped backing.
It then unmaps the CPU alias, successfully releases dmem, reallocates the exact
released token range, maps it, and verifies that a fresh registration still
fails `EACCES` without a new grant. Another `F_GETFD` check confirms the detached
file survived release and reuse. Detach removes the registration's hold on the
grant; the grant itself belongs to the allocation and is explicitly revoked by
the test, rather than automatically removed from a shared address space.

The native helper writes a ready byte to an inherited local socket only after
successful exec, then waits for the parent's acknowledgement before exiting.
The parent requires that ready byte and a zero `wait4(WNOHANG)` result, performs
the hold checks with the child alive, then acknowledges and reaps it. Both
socket polls have five-second bounds; failure cleanup also acknowledges and
reaps rather than using an unavailable Sony signal syscall. Thus native exit
cannot mask missing exec cleanup. The exit case instead requires successful
reaping before checking the still-open file.

The supervisor's full VM gate at `obj/check/20261022-225411/orbis.log:181–193`
passed all exec hold/revocation/reuse checks but timed out resuming the original
stopped native helper. Its `orbis/console.log:634` reports scanin's **unknown
syscall 37**. This is a test-personality error: native `kill` is available,
whereas Sony slot 37 is `nosys` (`status = "missing"` in the contract).
The Sony parent's `SIGCONT` therefore failed with `ENOSYS`, followed by a
blocking reap of the still-stopped child. No exec-cleanup kernel change is
indicated or made. The socket handshake uses live Sony read/write/poll calls.
The new host regression checks every literal parent syscall against the live
contracts and executes the native helper against real local sockets under
ASan/UBSan, including correct, wrong and missing acknowledgements.

Object/domain reference counts are not exposed by the userspace ABI used here.
The host test executes production `sce_scanin_detach` and dmem unregister/
protect/release against the existing checked VM/refcount doubles: with one
registration and a live CPU alias, allocation `holds` changes 1→0, domain
holds 1→0, and object refs 3→2 (pool + alias). Revocation changes `device_prot`
from 0x10 to zero; release removes the allocation and alias, leaving the pool's
one object reference. All assertions precede destruction of the retained file;
repeated detach and final close leave those counts unchanged. The existing
lifecycle harness executes production `sce_proc_free` with a scanin-detach
double; the extended guest cases exercise the real exit and exec paths.
No kernel interface, sysctl, or debug counter was added. These host
assertions prove reference bookkeeping; real guest VM behavior still requires
the supervisor's execution of the extended guest group.

Review follow-up validation (2026-10-22):

- `python3 tools/contracts/contracts.py check`: **PASS**, 365 syscalls / 34 structs.
- `python3 -m unittest discover -s tests/orbis`: **461 tests OK (4 skipped)**,
  including production AV/scanin ASan/UBSan checks, FreeBSD-header checks and
  compilation of all three modified guest images.
- `python3 -m unittest discover -s tools/contracts`: **98 tests OK**.
- `python3 -m unittest discover -s tests/experiments/host`: **51 tests OK**.
- `git diff --check`: **PASS**. Existing ResourceWarnings are non-fatal.
- No guest execution, full kernel build/link, S24 run, Beads operation, commit,
  push, console contact, or kernel-interface change. The supervisor must run
  `python3 tests/orbis/run.py --only scanin --only av_devices` with a current
  kernel/image (subset success returns 5), the full build/test gate before merge,
  and the S24 acceptance case below.

Socket-handshake correction validation (2026-10-22): contracts check **PASS**
(365 syscalls / 34 structs); Orbis host discovery **462 tests OK (4 skipped)**;
contract host **98 tests OK**; experiment host **51 tests OK**;
`git diff --check` **PASS**. This includes the new ASan/UBSan socket regression
and rebuilding both corrected guest images. No kernel files changed and no new
VM run was performed by this worker. The supervisor must rebuild the test
images, rerun `scanin` / `av_devices` and the full VM gate; the supplied failing
gate remains the latest guest result until that rerun.

### Earlier AV-slice tests and local validation (historical)

The `av_devices` group in `tests/orbis/run.py` builds a freestanding Sony probe
and native probe. Its bounded harness observes an actual **S** process in the
`sce_av` wait channel before testing SIGUSR1 interruption and SIGKILL/reaping;
a stopped process or elapsed time does not count as a blocking-read result.
Before option A, the guest checked the initial GETs, guards, invalid pointers
and zero-block EDID assumption (now superseded), unsupported operations, MBUS
short/faulting/zero reads, independent snapshots, poll/kqueue before and after
drain, nonblocking flags, 0600 modes, native refusal in host/jail, and devfs hide /
restore isolation. The signal test uses the current native sendsig frame offsets
as the metadbg test does; this is not a claim of Sony sigreturn compatibility.

`tests/orbis/test_av.py` executes the **production driver handlers** with host
kernel/devfs doubles under ASan/UBSan and the module warning flags. It exercises
copyout faults (including a partially completed two-output query), pointers and
padding, per-node diagnostics and size/direction variants, all creation-failure
boundaries and cdevpriv failure, native/future-personality checks and retained
fds/knotes, real pthread sleeps, spurious wakes, EINTR/ERESTART, competing readers
of the same initial snapshot, and close/reload cleanup. Separate tests compile
the driver against FreeBSD headers with WITNESS/INVARIANTS, build both guest
images, and check contract/plan integration and the EDID fixture's redaction.

The driver and edited `imgact_sce.c` also compile with the **actual configured
kernel command** taken from `obj/check/20261022-195556/build.log`: LLVM 21,
FreeBSD 15.1 target, configured OPENPROSPERO/module headers, kernel code-generation
flags and full warnings, including `-Werror`, `-Wcast-qual`, `-Wstrict-prototypes`,
`-Wmissing-prototypes`, `-Wpointer-arith`, `-Wundef` and `-Wswitch`. The repository
include/source path is redirected to this worktree; object outputs go to
`/private/tmp` and dependency-file generation is disabled. No command builds or
patches the shared FreeBSD tree. This is compile validation, not a full kernel
link or guest execution.

Local results (2026-10-22):

- Contracts `gen` and `check`: **PASS**, 365 syscalls / 31 structs. The three
  new structures are the AV pointer, pair and 48-byte event layouts.
- Host unittest discovery: **454 Orbis tests OK (4 skipped)**; **98 contract
  tests OK**; **51 experiment-host tests OK**. The Orbis run includes the four
  new AV tests and the updated preload lifecycle/failed-AV-load rollback test.
- Driver and image-activator objects under the actual configured kernel
  compiler/warnings: **PASS**; FreeBSD-header WITNESS/INVARIANTS check: **PASS**.
- Both guest images build, `sh -n` of the guest harness, document-relative
  links, `git diff --check`, and explicit whitespace checks including new files:
  **PASS**. Existing test framework ResourceWarnings remain non-fatal.
- No guest execution, full kernel link/build or S24 re-run was performed.
  The standard build gate was not run because its build scripts can modify
  the shared FreeBSD tree/patch state, which the supervisor forbids here.

## S24 re-run (supervisor, 2026-10-22)

Runs r35–r39 (`~/src/orbkit-dev/obj/s24/runs/`) used this branch on an integration
branch with named event flags, the mbus `--pre` harness, IPMI step 2 and (from r36)
the measured system-service authinfo; SceSysAvControl was started first with
`--pre /SceSysAvControl.elf:3`.

- **MEASURED:** SceSysAvControl opens the AV nodes and dmem, applies protect #15 on its
  dmem range (ioctl `0xc018800f` on dmem0) and stays alive for the whole run with its
  dispatcher, splash, updater and polling threads; it publishes `SceAvSettingIpc`, and
  SysCore connects to it as a client (IPMI trace, r35 and r39).
- **MEASURED, still open:** av_control ioctls `0x20009a0a` (size 0) and `0xc0109a0e`
  (size 16, repeated) return the diagnostic ENOTTY; RegMgr reads of the `0x0a..0000`
  AV keys return ENOENT (op-mol.26). The r39 diagnosis (t2-diag-r39.md, rank 5) also
  notes an fd-3 ENOTSOCK on the UMD-to-AV notification endpoint. None of these stopped
  the process in these runs.
- No frames, display engine, fake HDMI connection or completion events were produced:
  the inert scanin backend and the unplugged HDMI state are what the services saw.

## Proposed chapter 07 text (supervisor to apply)

> Headless Orbis exposes Sony-only 0600 root:wheel hdmi, av_control, mbus_av
> and scanin devices through jail ruleset 100. HDMI state 0, topology 1/2, DP
> ff/1b and EDID failure `0x80370009` with carry set/sign-extended RAX and untouched
> output are measured unplugged retail 11.00. mbus provides one ASSUMED
> disconnected snapshot, then an empty interruptible queue with consistent
> poll/kqueue readiness. Direct-range protect #15 enforces an ASSUMED device-read
> grant on owned dmem. Scanin validates layout/checksum and retains allocation,
> object and domain holds, released on unregister, close, owner exit or exec.
> Initializer #6 accepts the observed zero request as an ASSUMED inert state;
> no frames or completion events exist. Idle stops succeed, capture starts give
> ENODEV, unknown commands give ENOTTY with diagnostics. T5 must provide real
> permissions, producer and quiescence before capture succeeds. CoreInit and
> SceAvSettingIpc publication still require S24 verification. Research, policy
> boundaries and tests: `docs/research/t2-av-devices.md`.
