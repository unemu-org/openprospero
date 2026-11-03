# T6: library census, which Sony libraries need a VM library (2026-11-03, read-only)

**Bottom line:** libSceNpTrophy is still the only library that needs a VM replacement. No other library Celeste uses runs into a gate that a title cannot get past honestly. Everything else either works with the original Sony code, gets the same offline error a signed-out console would give, or needs kernel work.

I re-checked these claims in this pass:
- The trophy failure: method 0x90027 returns 0x805516f9, then `exit1 rval 1` (observer4 :9201-9202, :10902).
- The jailed process pid 5814 runs `/app0/eboot.bin`. Its Sysmodule cannot load `/app0/sce_module/libSceFios2.prx`, calls `mdbg_service` and dies with SIGILL (observer4 :8327-8797). `runtime/policies/authinfo.toml` has no NPXS22010 row.
- `sce_netif.c` accepts bandwidth policy 0x20000012 only for selectors 0, 1, 16 and 17, with exact byte shapes. Anything else gets EOPNOTSUPP.
- `sce_hid.c` accepts only the Pad registration `{-1,3,0}`. The Mouse form gets EINVAL.
- `ajm.c` always answers UNSUPPORTED to instance creation and accepts modules 0, 1, 7 and 10 only.

The census rows disagree in two places:
- **Dialog app NPXS22010.** The np and content rows say it was never launched. The trace shows a process crashing, and the dialogs-system row identifies it as NPXS22010 by comparison with the retail klog. The trace itself never names NPXS22010, so I did not confirm that identity. Because the crash is real, I classed the dialogs that run in NPXS22010 (Msg, SaveData, WebBrowser) as kernel-work rather than unknown.
- **NpDrm.** One row says "works-original" and another "unknown". Both are right for their own route: the loose launch works, and the package route is open.

## 1. Library table

"Yes" means Celeste or its own modules import symbols from the library. "Pulled in" means it is a needed module with 0 symbols.

| Library | Used by Celeste? | Verdict | Why | Evidence |
|---|---|---|---|---|
| libkernel, libScePosix, LibcInternal(+Ext), title libc.prx and libSceFios2.prx | yes | works-original | They run on the kernel's syscalls; the only identity import is IsNeoMode, which the kernel answers | observer4 :10-16, :289-291, :399-401, :438 |
| libSceSysmodule | yes | works-original | Preloads (handles 5-29) and on-demand loads (31-35) succeed | observer4 :336-2029, :9026-9034 |
| Net, Ipmi, Mbus, RegMgr, Rtc, RazorCpu, AvSetting, SysUtil, Http, Ssl2, NpCommon, NpWebApi | yes or pulled in | works-original | All load. Socket type 12 gets EPROTOTYPE and the title carries on | observer4 :512-519, :607-2018 |
| libSceVideoOut | yes | works-original (one open item) | /dev/dce opens and the title reaches Clear. One kevent filter -13 EV_ADD returns EINVAL | observer4 :8088, :8201, :8891 |
| libSceGnmDriver (+ static Gnm in scePlayStation4 and libfmod) | yes | kernel-work (T5) | /dev/gc ioctls return ENOTTY ("Get CU Mask Fails"); drawing is T5 work | observer4 :797-836; op-xe1, op-3yj |
| AudioOut, Ngs2, Pad, NetCtl, SystemService, UserService | yes | works-original | IPMI and device paths return 0 | observer4 :3878-5500 |
| libSceAudioIn | yes | tolerated-error | Not exercised; with no input device it gives an honest no-device error | DT_NEEDED only |
| libSceAjm, libSceAudiodec | yes | kernel-work | Register works, but every codec instance is UNSUPPORTED, so AAC and AT9 decoding fails | ajm.c:18-47; observer4 :3895-3913 |
| libfmod / libfmodstudio (shipped with the title) | yes (eboot imports 320 + 169 symbols) | kernel-work (through AJM) | Not loaded yet. Any bank that uses AT9 would fail to create an AJM instance. The codec of Celeste's banks is unknown | bylib: libfmod imports 11 Ajm symbols |
| libSceAudio3d (needed by fmod) | yes, through fmod | works-original (ASSUMED) | A3d talks to the original audiod. Its dipsw devmode check takes the CEX branch | sce_dipsw.c:61-64; not measured |
| libSceMouse | yes | kernel-work (minor) | sceMouseOpen registers `{-1,0,0}` and gets EINVAL, so it returns -1; Celeste carries on | sce_hid.c:832-834; observer4 :5269-5288 |
| libSceIme | yes | tolerated-error (cause unknown) | The first method returns 0x80bc00ff, then "Couldn't open keyboard"; the title carries on | observer4 :5226-5257 |
| libSceCamera | yes | tolerated-error | No /dev/camera, so IsAttached is false, the same answer as a console with no camera | observer4 :1029; libSceCamera +0x7f80 |
| libSceNpManager | yes | works-original | IPC returns 0. The PSN-only calls give the errors a signed-out console gives. No GenuineCEX check on its path | observer4 :1311, :1583-1699 |
| **libSceNpTrophy** | yes | **vm-library-candidate (ADR-017)** | Needs the genuine-CEX communication signature, which comes only from npbind on an installed or package launch (or a Sony-signed PKG), plus SBL trophy storage | observer4 :9201-9202, :10902; Blocker 7 |
| libSceSaveData | yes | works-original | Mount, create, SetTitle and Unmount succeed. Keys come from VM SBL (ADR-016). The backup functions have not been exercised | observer.txt :2882-7150; observer4 :6188 |
| libSceCommonDialog | yes | works-original | Initialize passes since op-q8o.10. The dialogs themselves need NPXS22010 | observer4 :1974 |
| MsgDialog, SaveDataDialog, WebBrowserDialog | yes | kernel-work | The dialog app (NPXS22010 per the census) dies with SIGILL: with no authinfo row it gets the title profile and needs /app0 Fios2 | observer4 :8737-8797; authinfo.toml |
| libSceErrorDialog | yes | works-original | The SceErrorDlgServ server in ShellUI is up | s29-matrix-r1 :343704 |
| libSceImeDialog | yes | unknown | Same SceImeService that rejects libSceIme | observer4 :5236 |
| NpScore, NpTus, NpCommerce, NpProfileDialog | yes (12/9/9/6) | tolerated-error | PSN only, so offline they return NP errors. Celeste.exe names none of their wrapper classes, so probably unused | census; Celeste.exe metadata names |
| libSceAppContent | yes (AppParamGetInt, TemporaryData*) | works-original for GetInt; kernel-work for TemporaryData | GetInt reads param.sfo and the SKU flag. TemporaryData needs /dev/da0x8.crypt plus format support. Celeste.exe names neither | ShellCore +0xddd50, +0x3e5c50 |
| libScePlayGo | yes (14) | tolerated-error | A loose launch registers no BGFT entry, so Open returns 0x80b20008. Celeste and MonoGame show no PlayGo names | ShellCore +0xa39656 |
| libSceRemoteplay | yes (5) | kernel-work | The NPXS21006 daemon crash-loops (its bandwidth policy gets EOPNOTSUPP), so Initialize would fail after its 5 s timeout | observer4 :13303-13314, :16878; sce_netif.c:574-597 |
| libSceVideoRecording | yes (7) | kernel-work (low) | SetInfo is probably fine. Open2 and Start need VCE, gsched_is.ctl and av_contents | client +0x5c90; t2-uvd-vce-boot.md |
| libSceScreenShot | yes (4) | works-original | The ShellCore server is up and has no identity gate | celeste2-terminal :765 |
| libSceAvPlayer | yes (12) | kernel-work | UVD and AJM are inert, so nothing decodes. Whether Celeste uses it is unknown | codec.c:21 |
| libScePngDec | yes | works-original | Pure CPU code | import table |
| libSceDiscMap (needed by Fios2) | yes, through Fios2 | works-original | Never requested: the SDK is above 2.00 and nothing calls sceFiosInitialize | Sysmodule +0x3106 |
| scePlayStation4.prx (shipped with the title) | yes | works-original | No identity or licence imports of its own | observer4 :3798-3800 |
| NpDrm / RIF (no title library) | loose launch | works-original (loose); open (package) | A class 2/3 launch checks no title licence. The class 0/1 route needs a retail RIF | ShellCore +0x3d8928, +0x6e3820 |
| libSceJson2 | pulled in | irrelevant | 0 symbols | imports.json |
| NpMatching2, NpAuth, NpUtility, NpSns/Facebook, Invitation, PlayerInvitation, FriendList, GameCustomData, Signin and NpEula dialogs | pulled in or not imported | irrelevant | PSN only, and nothing is bound | census |
| NpSignaling/SessionSignaling, NpParty, NpGameIntent/UDS, NpEntitlementAccess, ShareUtility/ContentExport, SharePlay, GameLiveStreaming, VR (Hmd etc.), PlayGoDialog, GameUpdate, Voice/VoiceQoS, NpToolkit2 | no | irrelevant | Not in Celeste's import or needed tables | census |

## 2. VM-library candidates other than libSceNpTrophy

**None for Celeste.** Three items are worth watching for other titles, and none is justified yet:

- **libSceNpEntitlementAccess**
  - **Gate:** a retail RIF or entitlement, plus PSN, for add-on, unified and service entitlement queries. GetSkuFlag works without either.
  - **Why it is not a candidate yet:** "not entitled" is the honest answer a console gives for content the user does not own. It only becomes a candidate if a title treats its own entitlement key as fatal.
  - **Celeste:** does not import it.
- **libScePlayGo**
  - **Gate:** a BGFT PlayGo entry. It comes from a Sony-signed PKG install (ShellCore's genuine-CEX PKG check at +0xa1d6c4) or from a debugger launch with playgo-chunks.xml and a pgefs mount.
  - **Why it is not a candidate yet:** the debugger and pgefs route already exists in the original ShellCore. We first have to show that route needs something retail-only.
  - **Celeste:** not needed now. It imports 14 symbols, but nothing in Celeste or MonoGame names PlayGo.
- **NpDrm / RIF**
  - **Gate:** a retail RIF at an installed (class 0/1) launch.
  - **Why it is not a candidate:** there is no title library to replace; the check sits in ShellCore's launch path. So it is an owner policy decision for op-q8o.3: either keep the loose launch, or have the VM's npdrm answer for the owner's own content (similar to the keystone policy).
  - **Celeste:** not needed while it launches from loose files.

These are explicitly **not** candidates:
- **The PSN libraries** (NpManager, Score, Tus, Commerce, Profile): offline they give the errors of a signed-out console, which is a normal retail state.
- **SaveData:** the VM's SBL answers its key requests.
- **AppContent TemporaryData, Remoteplay, VideoRecording, AvPlayer, Mouse, the dialogs:** each of these only needs kernel work.

## 3. Likely next Celeste blockers, in order (from static evidence)

1. **Trophy setup.** Method 0x90027 returns 0x805516f9 and the title exits with code 1 (measured). ADR-017's VM library fixes this.
2. **Mono's native "libc" probe.** Right after CreateContext, Mono looks for a native "libc" on 10 paths and gets ENOENT on all of them (observer4 :9427-9592). It may belong only to the trophy error path; if it also happens on the success path, it becomes a loader or Mono-config question.
3. **FMOD audio.** libfmod and libfmodstudio are loaded on first audio use and have not been loaded yet. FMOD's own init probably works (AudioOut, plus AJM register). Loading a bank fails if it holds AT9 samples, because AJM refuses instance creation. Whether that is fatal depends on the codec and on how Celeste handles FMOD errors.
4. **First real frame.** /dev/gc submission does not work yet (T5). The VideoOut kevent filter -13 (EINVAL) may stall a game loop that waits for flip or vblank events.
5. **System services scePlayStation4 may call on first use.** Remoteplay Initialize fails after its 5 s timeout because NPXS21006 crash-loops; VideoRecording Open2 and Start would also fail. Neither was called before the exit.
6. **Dialogs.** Every CommonDialog app dialog fails until NPXS22010 stops crashing. Celeste probably opens SaveDataDialog only on save errors (ASSUMED).
7. **PSN calls.** NpManager CheckNpAvailability and similar calls, plus Score and Tus, return offline errors. They should be tolerated, but this is not measured.

## 4. Kernel work worth doing before it bites

1. **An NPXS22010 row in `runtime/policies/authinfo.toml`.** Take it from the retail klog retail-boot-20261030-1607 :517-574. It is small and unblocks the whole CommonDialog family (Msg, SaveData, WebBrowser, PlayGo, Eula dialogs).
2. **Accept NPXS21006's bandwidth policy in `sce_netif.c:574-597`.** Use the measured 160-byte buffer from the trace. This stops the Remoteplay and SharePlay daemon crash-loop.
3. **AJM codec instances** (`ajm.c`), at least AT9 and AAC. This is the largest item and affects fmod banks, Ngs2 AT9 voices, Audiodec and AvPlayer. Size it after the bank codec is known.
4. **VideoOut kevent filter -13.** Identify the event and accept it. It overlaps with T5.
5. **The Mouse registration form `{-1,0,0}` in `sce_hid.c`.** Return the retail answer (probably a handle with no device), but measure that answer first.
6. **The root cause of Ime 0x80bc00ff** (SceImeService in ShellUI). It also affects ImeDialog.
7. **Lower priority:**
   - TemporaryData (da0x8.crypt plus format)
   - a detached /dev/camera node
   - gsched_is.ctl and VCE for VideoRecording
   - the NPXS21000 (GLS) daemon exiting early
   - UVD decoding for AvPlayer (T5 or H)

## 5. Unknowns that need a run or a console measurement

- **After trophy (run with ADR-017).** What Celeste calls next. The new dlsym list will show whether it touches Remoteplay, VideoRecording, AvPlayer, PlayGo, AppContent or the NP wrappers.
- **The Mono "libc" probe.** Whether it is on the success path, and how retail resolves it (run plus console).
- **FMOD bank codecs.** Measure from the AJM instance-create module numbers in a run. Reading the FSB headers needs the owner's OK, because the dump rule allows only names and sizes.
- **Retail answers (console).** sceMouseOpen with no mouse, the camera open error on a console without a camera, and the meaning of VideoOut filter -13.
- **NPXS22010 after the authinfo fix (run).** Whether a dialog really opens and closes. Also confirm from the trace that pid 5814 is NPXS22010.
- **Offline NP behaviour (run).** The actual NpManager, Score and Tus error values, and whether Celeste tolerates them.
- **Paths not exercised yet (run).** The SaveData backup functions (CheckBackupData, RestoreBackupData, UmountWithBackup, icons) and Audio3d's A3d path through audiod.
- **PlayGo's pgefs debugger route.** Whether it needs anything retail-only. This matters for future titles.
- **NpDrm for the package route.** The owner needs to decide before op-q8o.3.

Files checked:
- `/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/runtime/policies/authinfo.toml`
- `/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/kernel/sys/compat/sce/sce_netif.c`
- `/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/kernel/sys/compat/sce/sce_hid.c`
- `/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/kernel/sys/compat/orbis/dev/ajm/ajm.c`
- `/Volumes/Dane/orbkit-dev/private/celeste9/observer4.txt`
- `/Users/mikolajmikolajczyk/src/orbkit-dev/.worktrees/openprospero-trophy/docs/adr/ADR-017-vm-trophy-library.md`
## NPXS21006 (op-q8o.21)

2026-11-03. Only decrypted PS4 11.00 **userspace** was read for the analysis
below; one read-only console GET was run afterwards (MEASURED paragraph at
the end of this section). No retail kernel. Addresses below are module-relative virtual addresses;
no Sony bytes or disassembly are included.

**READ sources:** under `~/ps4-abi-store/ps4/firmware/11.00/`:

| Key | Path | SHA-256 |
|---|---|---|
| R | `system/vsh/app/NPXS21006/eboot.bin` | `789513bba1c271b31eda0f84c582270670d0d9bef09b48b40319abed36caa807` |
| N | `system/common/lib/libSceNet.sprx` | `43f8e3411acdcf5fe21f51aa770586a05e76471c9fc8200dd4422017e110a8ae` |
| P | `system/common/lib/libSceRemoteplay.sprx` | `c9362dd36dc443ee7b3c322d07725fda232811147975fcd0dc795ef2767cbc31` |
| K | `system/common/lib/libkernel.sprx` | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |

Imports/exports were joined using `tests/orbis/dynlib_oracle.py:Image` and
its NID helper, with names checked against OrbAtlas's
`external/ps4libdoc/known-names.json`.

**MEASURED (existing OpenProspero trace, not retail):** private
`/Volumes/Dane/orbkit-dev/private/celeste9/observer4.txt:13303-13314`
records PID 5818 at 4212 ms calling
`netcontrol(-1, 0x20000012, buffer, 0xa0)`, returning errno 45
(`EOPNOTSUPP`), then logging `[RPD] main() exit code=0x8041012d`.
The second instance, PID 5855 at 9292 ms, repeats this at lines
16867-16878. These rows contain no payload dump; the fields below are READ,
not measured buffer contents. This is an orderly startup failure and
relaunch, not evidence of a CPU fault.

**READ request:** R+0xb993..0xb9da zeroes all 160 bytes, fills the fields
below, and calls `sceNetBandwidthControlSetPolicy(buffer, 0)` through
R+0x3f1720 (GOT +0x532de8). N+0x31a0 is that export; N+0x4f20..0x4f3b
validates a non-null buffer and zero second argument, then forwards
`(-1, 0x20000012, buffer, 160)` through N+0x9160. K+0xb90
(`__sys_netcontrol`) uses syscall **99**. This is a setter syscall, not an
ioctl, sysctl, socket option, or a no-link query. The first argument is a
global index sentinel, not an opened device descriptor.

| Offset | Width | Daemon input | Established meaning |
|---|---|---|---|
| +0 | 4 | 0 | Opaque header word |
| +4 | 4 | `0x100` | Header shared with ShellCore's policy inputs; version/flags meaning unknown |
| +8 | 4 | 1 | Policy selector (same slot as ShellCore policy 1) |
| +12..+35 | 24 | zero | No further semantics established |
| +36 | 4 | `0x00c00000` | Policy parameter; units and RX/TX direction unestablished |
| +40..+159 | 120 | zero | Includes +100, the corresponding word used by ShellCore's other policy half |

ShellCore's READ shapes are documented in [S27 netcheck](s27-netcheck.md).
Its selector-1 input has **both** +36/+100 = `0x40000000`; the old strict
comparison rejected R's different input. R+0x23d5c8..0x23d616 contains a
second, conditional setter with the same complete shape and negative-result
failure check. Neither site consumes a returned buffer. Calling the
parameter “12 Mbit/s” or assigning a direction would be **ASSUMED**, not READ.

**READ answer handling:** there is no special tolerated-error path.

| Answer | Library/daemon behavior |
|---|---|
| Raw success 0 | N returns 0. R+0xb9df..0xb9e7 proceeds to later initialization. This removes this specific startup-exit trigger. |
| Other nonnegative raw result | N preserves it; R's sign check also proceeds. No such retail result is established or implemented. |
| `EINTR` (4) | N+0x91c7..0x91ca retries the syscall; the daemon receives no answer until the retry completes. |
| `EOPNOTSUPP` (45) | N maps to `0x8041012d`; R branches to +0xbb87, returns that error at +0xbb97, and main logs/exits via +0x129..0x15f. Matches the trace. |
| Other ordinary errno | Same fatal sign check after N's mapping. N maps errno 38 to 9 and 167 to 4; ordinary errors become `0x80410100 OR mapped_errno`. No error is accepted as a fallback policy. |
| Already encoded negative error | N preserves the encoded result; R takes the same failure path. |

**READ:** P+0x13a0 delegates `sceRemoteplayInitialize` to +0x2480.
P+0x2553 presets a **5,000,000 microsecond** timeout before the call at
+0x2582; negative transport results other than `0x80020010` take cleanup
at +0x25d8. This supports the reported five-second title symptom; the two
daemon trace excerpts themselves do not measure title initialization.

**ASSUMED (op-q8o.21):** a working console most likely returns **0** to
the daemon's well-formed setter: both callers demand a nonnegative result
before continuing. READ proves that expectation, not what retail returned.
The implementation admits only R's exact additional shape, stores it in the
existing VNET policy-1 slot and returns zero without copying out. This is
provisional for the existing cable-less backend, which transmits no packets;
it does not establish bandwidth scheduling or retail authorization rules.
Unknown bytes/selectors remain errors. The guest test replays the syscall
boundary; daemon survival and title initialization remain unverified.

**Console measurement needed for retail fidelity:**
[t6_netif_bwpolicy.c](../../tests/experiments/t6_netif_bwpolicy.c) is a
read-only, single-call GET probe, using N+0x4f50..0x4f6b's
`netcontrol(-1, 0x10000012, own-buffer, 160)` contract. It records status,
guards and successful output words, with an **ASSUMED** getter header and
selector borrowed from the setter; its retail record is in `.expected`
(the runner's klog reader missed `run.begin`, so the commit/package/title stamp
was lost; the record came from the raw capture of a GoldHEN-host run).
A title-context GET denial says nothing about the privileged daemon's SET.
GET cannot prove SET's return or rate units. Settling those needs a passive
observation of the already running daemon's normal setter and result in
its real context; do not issue a SET or restart services in this probe.

**Proposed op-q8o.21 bead note (not written; task forbids Beads operations):**
READ request and exact additional policy-1 input are recorded at
`docs/research/t6-library-census.md`, section `NPXS21006 (op-q8o.21)`.
Zero-success admission is ASSUMED for the cable-less VNET. Retail SET
status/authorization and parameter units/direction remain open; the
read-only probe at `tests/experiments/t6_netif_bwpolicy.c` measured a GET
(rc 0) and cannot settle SET status. Keep this limitation attached to op-q8o.21.

Validation: `python3 -m unittest discover -s tests/orbis -p 'test_net*.py' -v`
passes all 25 tests, including exact policy admission, input-only access,
replacement, every-byte mutation rejection, invalid index/size and copyin
fault preservation. The existing `build_image` / `build_payload` builders
compile/link the guest `netcheck` regression and the GET probe with pinned
LLVM 22.1.8; the payload passes the no-relocations/no-writable-data checks.
`python3 tools/test_no_sony_keys.py` passes (6 tests, 942 code files clean).
No guest execution was performed for this analysis.

`tools/check.sh kernel` was attempted: exit 3, unable to create the shared
`~/src/orbkit-dev/obj/image.lock` under the session's write restrictions.
Retrying as `MAKEOBJDIRPREFIX=/tmp/op-q8o21-check-obj tools/check.sh kernel`
exits 1 at `pins`: Git cannot create backing objects in the read-only
FreeBSD checkout (`unable to create temporary file: Operation not permitted`).
The ensuing “does not apply” diagnostics do not establish a pin mismatch.
Keys/contracts/build are skipped by that gate after the pin failure;
the kernel build remains unverified. Diagnostic log:
`/tmp/op-q8o21-check-obj/check/20261103-152325/pins.log`.

**MEASURED retail GET (2026-11-03, `tests/experiments/t6_netif_bwpolicy.expected`):** from the
GoldHEN host process, `netcontrol(-1, 0x10000012, buffer, 160)` with selector 1 returns 0; the
buffer comes back zero except +8 = 1 and +144 = 0x2d. The policy facility exists and answers a
read; the daemon's SET returning 0 on retail stays ASSUMED (not measured from that context).


## NPXS22010 (op-q8o.20)

`t6_authinfo_cdlg.c` reads SceCdlgApp and SceShellUI with S27's 587/610/appinfo records;
the retail record and the active policy row are described at the end of this section.
Private `retail-boot-20261030-1607/after/ps4-klog-20261030-160935.log:517-578` confirms
NPXS22010, appType `0x7`, root `/mnt/sandbox/NPXS22010_000`, backing image
`/system/vsh/app/NPXS22010/eboot.bin`, pid `0x42` (66), then suspension;
`t2_syscore_threads.expected` names pid 66 SceCdlgApp. These identify the retail target,
not its authinfo, 610 ptype or 612 flags. Private `celeste9/observer4.txt` never names
NPXS22010 or SceCdlgApp: pid 5814's identity remains unconfirmed without its backing
exec path or same-PID appinfo. It executes `/app0/eboot.bin` with `libkernel.sprx`
(:8327-8334), while 610 returns 2 (:8373). Lines 8737-8797 establish the fatal path:
`/app0/sce_module/libSceFios2.prx` fails with ENOENT (2), Sysmodule reports fatal load
error `0x80020002`, diagnostic `mdbg_service` op 3 returns ENOSYS (78), then SIGILL (4)
terminates the process inside the mapped libSceSysmodule. Besides measuring the profile,
check `/app0` sandbox/module staging and Fios2 selection; the trace does not prove a
profile row alone fixes dialogs or that diagnostic ENOSYS caused the signal. Dialog
open/close still needs a later run; no VM or console run was performed here.

**MEASURED (2026-11-03, `tests/experiments/t6_authinfo_cdlg.expected`):** right after a reboot,
SceCdlgApp runs as pid 66 with authid `0x380000000000001c`, caps `0x40001c0000000000` /
`0x850000000000ff00`, attrs `0x4000400080000000`, `0x8000000000000000`,
`0x800000000000001`, `0xf0000000ffff4000` (attrs[2] differs from ShellUI's
`0x400000000000001`; the words match NPXS21020) and 610 ptype 2; appinfo names NPXS22010 (appType 7).
It was not running in an earlier run after title launches. `runtime/policies/authinfo.toml` now has
its row (612 proc type flags unmeasured, default 0).
