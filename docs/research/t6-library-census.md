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