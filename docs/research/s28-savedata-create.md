# S28: SaveData first creation, PS4 11.00

**READ:** Investigation date: 2026-11-01. All executable sites below are module-relative virtual offsets, not file offsets.
**READ:** `SC` means `SceShellCore.elf`; `SD` means `libSceSaveData.sprx`; `K` means userspace `libkernel.sprx`.
**READ:** Sources are the specified userspace modules, compatibility sources, contracts, and `s28-title-services.md` context.
**MEASURED:** Runtime evidence is the private svc5 `trace.txt`, milliseconds 761590–762610, and `console.log`.
**READ:** No retail kernel was read. This note contains no binary extracts, disassembly, or implementation proposal.

## Finding and qualification

**READ:** SC `0x6cd27` returns `0x809f8022` after both save-path stats fail, when internal CREATE is absent.
**READ:** SC `0x6cd22` supplies the same error to logging; SC `0x6cd06` tests CREATE, bit `0x4`.
**READ:** A set CREATE bit instead reaches SC `0x6cea7`, marking the save for creation.
**READ:** Consequently, missing save files alone do not explain failure with a correctly normalized CREATE2 request.

**READ:** SD normalizes mode `0x22` to `0x26` only when its compiled SDK value reaches `0x04500000`.
**READ:** Earlier SDK handling leaves `0x22` without CREATE, permitting the direct SC `0x6cd27` failure.
**INFERRED:** An old or unavailable compiled SDK value explains the observed error without executing image creation.
**MEASURED:** The supplied window contains neither that SDK value nor the normalized request payload.
**INFERRED:** The exact svc5 producer remains UNKNOWN; `0x6cd27` is the direct match for the two observed ENOENT results.

**READ:** The first creation-specific kernel dependency found is `/dev/sbl_srv`, including ioctl `0x40845303`.
**READ:** The inspected kernel sources and device contracts contain no implementation for this facility.
**READ:** Its failure in this creation helper becomes `0x809f8057`, not `0x809f8022`.
**INFERRED:** The VM lacks secure save-key services, but attributing svc5's particular error to them is unsupported.
**READ:** PFS image mounting is also unsupported by the inspected mount adapter.

## Measured sequence

**MEASURED:** ShellCore opens `/mnt/sandbox/TMPS10070_000/app0/sce_sys/keystone` at 761627 ms.
**MEASURED:** It creates `SceSaveDataSessionTMPS10070` at 761638 ms.
**MEASURED:** Title method `0x12340002` succeeds at 761643 ms; Initialize3 reports success at 761645 ms.
**MEASURED:** Title method `0x12340000`, carrying 1360 bytes, succeeds at 761653 ms.
**MEASURED:** ShellCore accesses `/system_data/savedata/1209c6c6/db/user/savedata.db` beginning at 761706 ms.
**MEASURED:** Both following paths return ENOENT at 761720 ms:

- **MEASURED:** `/user/home/1209c6c6/savedata/TMPS10070/sdimg_S28SERVICES`.
- **MEASURED:** `/user/home/1209c6c6/savedata/TMPS10070/S28SERVICES`.

**MEASURED:** Method `0x12340001`, carrying 180 bytes, starts at 762604 ms.
**MEASURED:** Its transport succeeds; its method result is `0x809f8022` at 762607 ms.
**MEASURED:** The title reports Mount2 result `0x809f0008` at 762609 ms.
**MEASURED:** No subsequent creation syscall is visible between the two stats and that result.
**INFERRED:** Dropped trace events prevent treating this absence as proof that creation never ran.
**MEASURED:** The console also reports syscall 627 and `mdbg_service` operation 14 failures nearby.
**INFERRED:** Their temporal proximity does not establish a SaveData dependency.

## ShellCore error-producing sites

**READ:** These are instruction starts containing the error constant, rather than offsets inside its encoded immediate.

| Evidence | SC site | Condition or context |
|---|---|---|
| READ | `0x4e003` | Converts failed stat-helper result `0x80af5022` into `0x809f8022`. |
| READ | `0x4fa8b`, `0x4fb70` | Two conversions of the same missing-file result. |
| READ | `0x575a4`, `0x57640` | Two missing-file conversions. |
| READ | `0x5d6c1` | File-existence helper returns false. |
| READ | `0x6cd22`, `0x6cd27` | Missing save and internal CREATE absent; logging and returned value respectively. |
| READ | `0x70178`, `0x7017d` | Internal missing-save flag is set; logging and returned value respectively. |
| READ | `0x74209`, `0x74287` | Missing-file conversions after stat operations. |
| READ | `0xb2d3f` | LNC sandbox mount returns `0x80020002`, meaning ENOENT. |
| READ | `0xb3ee3` | Same LNC ENOENT conversion after the save-image mount sequence. |
| READ | `0x255af0` | Save deletion routine's missing-save branch. |
| READ | `0x257ea0` | Save export routine's missing-save branch. |
| READ | `0x25adb0` | Save import routine's missing-save branch. |

**READ:** Additional constant occurrences are data at SC `0xe26f90`, `0xeae8c8`, `0xeecfe8`, and `0x1091f10`.
**READ:** These data occurrences are not instructions producing a return value.
**READ:** SC `0xb3ee3` is reachable later through mounting; it requires progressing past the creation-specific dependencies below.
**INFERRED:** Neither the trace nor the result alone identifies a particular instruction as dynamically executed.

## SDK handling before the server checks

**READ:** SD Initialize3 calls `sceKernelGetCompiledSdkVersion` at `0x27807`, with an initially zero output.
**READ:** SD `0x2780c` forwards that output; SD `0x116b7` stores it in the client context.
**READ:** SD `0x11cf4` copies the context SDK into each command.
**READ:** SD `0x1a5ab` stores the request's effective mode; `0x1a5b1` preserves its original mode.
**READ:** SD `0x1a5b7` selects normalizers using the `0x04500000` SDK boundary.
**READ:** The older normalizer call is SD `0x1a5c1`, targeting `0x1f1e0`.
**READ:** The newer normalizer call is SD `0x1a5c8`, targeting `0x1f220`.
**READ:** SD `0x1f22b` adds CREATE for CREATE2; `0x1f28c` stores the effective mode.
**READ:** For input `0x22`, the older normalizer leaves `0x22`; the newer one stores `0x26`.

**READ:** K `0x1a951` obtains the executable ProcParam through syscall 598; its syscall instruction is K `0x1d7a`.
**READ:** K `0x1a963`, `0x1a969`, and `0x1a972` validate its extent, identity, and version.
**READ:** K `0x1a978` reads its compiled SDK; K `0x1a97e` writes the caller's output.
**READ:** Missing or invalid ProcParam returns `0x80020016`; SD Initialize3 does not check this call's return value.
**READ:** `sce_dynlib_sys.c` implements syscall 598 using the executable's stored ProcParam address and size.
**READ:** `contracts/orbis/syscalls.toml` marks syscall 598 implemented.
**READ:** Syscall 647 is marked missing, but this userspace compiled-SDK reader does not call it.
**INFERRED:** A missing syscall 647 cannot explain this normalization fork.
**INFERRED:** Whether svc5 supplied an old SDK, zero, or an invalid ProcParam is UNKNOWN from the permitted evidence.

## Ordered server and creation path

**READ:** The following table gives control-flow order, including conditional creation and later successful-mount work.
**READ:** It does not assert that svc5 executed every row.
**READ:** Kernel statuses below come only from `kernel/sys/compat/{sce,orbis}` and the two specified contracts.

| Evidence | Order and module-relative call site | Operation | Kernel support |
|---|---|---|---|
| READ | SD `0x1a988` | Sends the mount command through its IPMI transport helper. | Syscall 622 is partial; svc5 transport succeeds. |
| READ | SC `0x5c93b`, then `0x6a55f` | Enters mount processing and obtains save database state. | Named objects and ordinary filesystem calls are partial or implemented. |
| READ | SC `0x6a38f`, through `0x6eb71` | Runs missing-save preflight at `0x6caf0`. | Userspace control flow. |
| READ | SC `0x6ccf9`, then `0x2991b` | Stats the `sdimg_` path through the PAF helper. | Syscall 188 is partial, backed by COMPAT11 stat. |
| READ | SC `0x29988` | After the image is absent, stats the directory fallback. | Same stat implementation; ENOENT is expected here. |
| READ | SC `0x6cd06` | Tests internal CREATE. | No kernel operation. |
| READ | SC `0x6cd27` | Returns `0x809f8022` if CREATE is absent. | No missing kernel facility is needed for this return. |
| READ | SC `0x6cea7` | Otherwise marks this as a new save. | No kernel operation. |
| READ | SC `0x6a8f3`, then `0x6f206` | Calls image-creation helper `0xb32d0`; converts requested blocks to bytes. | Userspace orchestration. |
| READ | SC `0xb3338`, then `0x8bacf7` | Requests a save-key record using `/dev/sbl_srv`, ioctl `0x40845303`. | **FIRST definite missing creation facility:** no matching driver or contract. |
| READ | SC `0xb3464` | Recursively creates the parent save directory, mode `0700`. | Syscall 136 is partial. |
| READ | SC `0xb3493`, then `0xb2df4` | Calls statfs on the parent; computes required space plus a 32-MiB allowance. | Syscall 396 is partial, backed by COMPAT11 statfs. |
| READ | SC `0xb3528`, then `0x8bac7a` | Converts the key record using `/dev/sbl_srv`, ioctl `0xc0845302`. | Missing, like the earlier SBL request. |
| READ | SC `0xb3565` | Calls `sceFsInitCreatePfsSaveDataOpt`. | Userspace library initialization; internal dependencies UNKNOWN. |
| READ | SC `0xb3590`, then `0xc83cf` | Reads registry integer `0xc0808000` using `sceRegMgrGetInt`. | Syscall 532 is partial; the key exists in `sce_regmgr_policy.h`. |
| READ | SC `0xb368d`, then `0xb2882` | Opens the selected image path with flags `0x601`, mode `0600`. | Syscall 5 is partial. |
| READ | SC `0xb28ad` | Calls an imported filesystem allocation operation with the requested size. | Exact operation and kernel transport UNKNOWN. |
| READ | SC `0xb28b8` | Closes the allocated image. | Syscall 6 is implemented. |
| READ | SC `0xb36be` | Calls `sceFsCreatePfsSaveDataImage` with image path, options, size, and converted key. | Exact leaf syscalls and ioctls UNKNOWN; PFS support is absent from the inspected adapter. |
| READ | SC `0xb3745`, then `0xc478c`, `0xc4799`, `0xc47d0` | Reopens, fsyncs, and closes the image after successful formatting. | Open and fsync are partial; close is implemented. |
| READ | SC `0xb3756`, then `0xc481f`, `0xc482c`, `0xc4863` | Synchronizes the parent directory. | Same ordinary filesystem support. |
| READ | SC `0xb38d8`, then `0xb2be9` | Creates the image's `.bin` companion, mode `0600`. | Open is partial. |
| READ | SC `0xb2c04`, `0xb2c15`, `0xb2c29` | Writes the 96-byte record, flushes, and closes the companion through PAF. | Write and close are implemented; fsync is partial. |
| READ | SC `0x6f2c4`, then `0xb90ae` | Begins mounting the image through helper `0xb3c90`. | Userspace orchestration. |
| READ | SC `0xb3df5`, through `0xb2a77`, `0xb2a94` | Opens and reads the `.bin` companion. | Read and open are partial. |
| READ | SC `0xb3e15`, then `0xb2ee4`, `0x8bac7a` | Converts its key record using SBL ioctl `0xc0845302`. | Missing SBL facility. |
| READ | SC `0xb2ef4` | Calls `sceFsInitMountSaveDataOpt`. | Userspace library initialization; internals UNKNOWN. |
| READ | SC `0xb2f8f` | Creates `/mnt/pfs/savedata_1209c6c6_TMPS10070_S28SERVICES`, mode `0700`. | Mkdir is partial. |
| READ | SC `0xb3157` | Calls `sceFsMountSaveData` for the image and PFS mountpoint. | No PFS mount support in `sce_mount.c`; exact library transport UNKNOWN. |
| READ | SC `0xb3ea6`, through `0x32ec87`, `0x308924`, `0x3178c7` | Calls LNC to expose that mount inside the title sandbox. | Nullfs support is partial. |
| READ | SC `0x316d3d`, then `0x317245` | Creates the sandbox mountpoint, then calls nmount for the nullfs alias. | Syscall 378 supports confined sandbox nullfs mounts. |
| READ | SC `0x6ab2b`, through `0x6c27f`, `0x6d2d5` | Initializes metadata and creates the mounted save's `sce_sys` directory. | Ordinary mkdir support is partial. |
| READ | SC `0x6d353` | Writes `sce_sys/param.sfo` through the PAF-backed SFO writer. | Ordinary open/write support; complete runtime result UNKNOWN. |
| READ | SC `0x6c292` | Handles `sce_paramsfo1`, `sce_icon0png0`, and `sce_icon0png1` metadata paths conditionally. | Exact selected operations in svc5 UNKNOWN. |
| READ | SC `0x6c421` | Processes `sce_sys/keystone` through the save metadata object. | Exact selected filesystem operations UNKNOWN. |

**READ:** Recursive mkdir's actual syscall sites are SC `0x8c37f0` and `0x8c382e`.
**READ:** The SBL descriptor initializer opens `/dev/sbl_srv` read/write at SC `0x8bab5d`.
**READ:** The later ioctl helpers reuse that descriptor; they do not open the device per operation.
**READ:** Exact SBL key-record semantics beyond these callers are UNKNOWN.
**READ:** The registry wrapper's call site is `libSceRegMgr.sprx` `0x2b2`, operation 2, with a four-byte output.
**READ:** SC `0xc83a0` defaults its registry-derived boolean to false and tolerates registry-call failure.
**READ:** That boolean selects the image-path variant before SC `0xb368d`.
**INFERRED:** Exact image-path variant selection in svc5 is UNKNOWN; the initial image stat does establish the ordinary `sdimg_` candidate.

**READ:** SC imports the PFS routines from `libSceFsInternalForVsh`.
**READ:** No corresponding module is present under the permitted `system/common/lib` directory.
**INFERRED:** Its image-formatting syscalls, allocation transport, PFS-device requests, and internal IPMI services remain UNKNOWN.
**INFERRED:** A `/dev/pfs*` request number or PFS nmount option list cannot be established from these inputs.
**READ:** The traced ShellCore creation wrappers contain no direct sysctl call.
**INFERRED:** Sysctls inside the unavailable filesystem library remain UNKNOWN.
**READ:** The later nmount site above is a nullfs alias, not the unexamined PFS library's mount implementation.

## Why the missing SBL facility does not prove this error

**READ:** SC `0x8bad2c` returns `0x800f0013` when its cached SBL descriptor is negative.
**READ:** SC `0xb333f` takes the creation-helper failure branch for that result.
**READ:** SC `0xb33c7` then selects `0x809f8057`.
**READ:** This happens before directory creation, statfs, image allocation, and PFS formatting.
**INFERRED:** The two observed stats plus `0x809f8022` fit missing internal CREATE better than this SBL failure.
**INFERRED:** Complete causal attribution still requires the title's compiled SDK and effective mode; both remain UNKNOWN.

**READ:** The device contract contains neither `/dev/sbl_srv` nor a matching ioctl.
**READ:** Searches across both specified compatibility trees find no SBL save-key implementation.
**READ:** `sce_mount.c` admits selected exfatfs, UFS, tmpfs, devfs, and nullfs forms; other filesystem types are rejected.
**INFERRED:** SBL save-key services and PFS image mounting are separate missing facilities on the successful creation path.
**MEASURED:** `/dev/gsched_is.ctl` also returns ENOENT at 761704 ms, before database access.
**INFERRED:** That scheduler-device failure is not established as the producer of the SaveData result.

## Client error translation

**READ:** Yes: SD's Mount2 error table maps `0x809f8022` to `0x809f0008` at `0x35430`.
**READ:** SD `0x1ab80` selects that table; SD `0x1ab87` supplies its 21-entry extent.
**READ:** SD `0x2dc10` compares internal results; SD `0x2dc1f` loads the corresponding public result.
**READ:** SD `0x13927` dispatches the API-specific translator.
**READ:** Mount2's public wrapper calls translation through SD `0x27f97`; its command also invokes translation at `0x1aacb`.
**MEASURED:** The server and title values in svc5 agree with this mapping.

## Missing facility, evidence, and console confirmation

- **READ — Missing facility:** `/dev/sbl_srv` save-key requests `0x40845303` and `0xc0845302`; subsequent PFS mounting is also absent.
- **READ — Evidence:** SC `0xb3338` requires the first request; SC `0x8bacf7` issues it. No matching compatibility driver exists.
- **INFERRED — Causality limit:** The first missing creation dependency predicts `0x809f8057`; svc5's `0x809f8022` instead suggests missing internal CREATE.
- **INFERRED — Exact black-box console check:** Use an own title and own local user. Choose unused save names `S28C2CHECK` and `S28CCHECK`.
  **INFERRED:** Record `sceKernelGetCompiledSdkVersion`'s return value and output before calling `sceSaveDataInitialize3`.
  **INFERRED:** Call Mount2 for `S28C2CHECK`, blocks 1024, mode `0x22`, with other optional fields zero.
  **INFERRED:** Record the result; if successful, write an own marker file, close it, and unmount normally.
  **INFERRED:** Repeat for `S28CCHECK` with identical arguments except mode `0x06`.
  **INFERRED:** Remount successful saves using mode `0x02`, verify their markers, and unmount.
  **INFERRED:** Repeat with own title builds declaring SDK `0x04400000` and `0x04500000`, using fresh save names.
  **INFERRED:** Older-SDK `0x22` returning `0x809f0008`, with successful `0x06`, supports the normalization explanation.
  **INFERRED:** Successful newer-SDK creation confirms the retail save backend works; it does not identify individual internal ioctls.
  **INFERRED:** Definitive ioctl confirmation requires a lossless userspace syscall trace of ShellCore during the same own-save experiment.
  **INFERRED:** Capture open paths, ioctl requests and results, statfs, allocation calls, nmount arguments, and the final IPMI result.
  **MEASURED:** None of these console checks was executed during this investigation.

## S24 svc6: explicit CREATE (2026-11-01)

**MEASURED:** svc6 (private `/Volumes/Dane/orbkit-dev/private/s28-svc-r6`, kernel
of svc5, title `menu-title-services4` with the CREATE retry) confirms the
normalization explanation and the first missing creation facility:

| Title call | Server method 0x12340001 result | Title result |
|---|---|---|
| Mount2 `RDWR \| CREATE2` | `0x809f8022` | `0x809f0008` |
| Mount2 `RDWR \| CREATE` | `0x809f8057` | `0x809f000f` |

**MEASURED:** ShellCore's `/dev/sbl_srv` open fails with ENOENT at its start-up
(trace line 44314), so the cached SBL descriptor is negative when CREATE
arrives. The CREATE result is the one predicted above for that case.
**MEASURED:** a third 0x12340001 reply, after a 236-byte 0x12340000 request,
returns `0x809f8070`. **UNKNOWN:** which title-side call issued that request;
the title's own rows show only the two Mount2 calls.
