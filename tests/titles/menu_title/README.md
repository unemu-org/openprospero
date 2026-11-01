# OpenProspero Menu — home-screen title and service queries

Console packages are built with the kit outside this repository (ADR-016).

Service task `op-hdt.32`, branch `s28/title-services`, based on `main` at
`f0ea4ee7` (original title task `op-hdt.14`). An ordinary foreground title built with
the orbis-porting-kit, following `tests/experiments/s27_pad_probe`'s C-only
toolchain and CPU framebuffer approach. Service transport fixes and measured
answers are recorded in [`s28-title-services.md`](../../../docs/research/s28-title-services.md).

| Field | Value |
| --- | --- |
| TITLE_ID | `TMPS10070` |
| Content label | `OPMENUTITLE00000` (16 characters) |
| CONTENT_ID | `IV0000-TMPS10070_00-OPMENUTITLE00000` |
| TITLE | `OpenProspero Menu` |
| CATEGORY / APP_TYPE | `gd` / integer `1` |
| DISP_LOCATION_1 / DISP_LOCATION_2 | integer `0` / integer `0`, four bytes each |

## Build a directory install

Run from this worktree's root in **bash**. Keep all artifacts outside the
repository: the SDK's private `sce_module` files must never enter git.

```bash
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="${OO_PS4_TOOLCHAIN:-$HOME/.local/opt/openorbis}"
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"
export S28_MENU_OBJ=/private/tmp/menu-title-services3
# In the owner's shell, /Volumes/Dane/orbkit-dev/obj/menu-title also works.

python3 -B tests/titles/menu_title/test_runtime.py
cmake -S tests/titles/menu_title -B "$S28_MENU_OBJ" \
  -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
  -DORBIS_COMPAT_DIR="$ORBIS_COMPAT_DIR"
cmake --build "$S28_MENU_OBJ" -j4
python3 -B tests/titles/menu_title/verify.py "$S28_MENU_OBJ"
find "$S28_MENU_OBJ/pkg-stage" -type f -print
```

The default build produces the executable, `menu_title.oelf`, `eboot.bin`, a
generated 512x512 `icon0.png`, and this **`--title-app` input directory**:

```text
/private/tmp/menu-title-services3/pkg-stage/
  eboot.bin
  sce_sys/param.sfo
  sce_sys/icon0.png
  sce_sys/keystone
  sce_module/libc.prx
  sce_module/libSceFios2.prx
```

`PS4_BUILD_PKG` is forced OFF under ADR-016. The build runs only the kit's
staging/SFO recipe. `package_adapter.py` generates `sce_sys/keystone` from
the staged GP4's 32-character ASCII passcode. Using only `hashlib`, it joins a 32-byte
header (`keystone`, bytes `02 00 01 00`, then 20 zeros), a SHA-256 fingerprint
of `b'OpenProspero keystone fingerprint v1\0' + passcode`, and a SHA-256 digest
of `b'OpenProspero keystone digest v1\0' + header + fingerprint`. These 96 bytes
are deterministic across title versions with the same passcode. This is
OpenProspero's own keystone, with no Sony secrets; a console rejects it
(ADR-016 decisions 1 and 8). PkgTool never generates the staged keystone.

`verify.py` requires a regular, non-symlinked 96-byte keystone matching our
generator for the staged GP4 passcode and checks SFO identity, types and display fields,
the generated icon dimensions, staged eboot, module inventory, and an exact
NID/provider allowlist from the title's own OELF. Unknown imports fail the build.
The check permits only the five direct libkernel file calls used inside the
SaveData mount, rejects unknown imports (including network/libc file imports),
and rejects generic abort reporters and `/data/` paths.

## Settings Services: one-shot service queries

Select **2 Settings Services** and press X. The title handles the questions
in this order: both app-status calls, initial UserService ID, NpManager,
the remaining UserService calls, and SaveData. Results stay on
screen; selecting Settings again makes no additional service calls. Start,
About, input edges, retry limits, flip waits, the 16,667-microsecond loop sleep
and the existing framebuffer allocation limits are preserved. Results use
smaller glyphs, up to 18 rows of 95 characters (1,728 bytes of static row
storage), spaced 24 pixels apart from y=245 through y=653, leaving room for
the error line at y=680 in 720p. Stack buffers are bounded, with no heap,
libc initialization or additional threads. A failed query does not stop subsequent independent
queries. Dependent calls are skipped when their input or initialization failed.

The two missing kit declarations are now supplied by the title-local
[`services_1100.h`](services_1100.h), derived from decrypted **11.00 userspace**.
The kit and orbis-compat remain unchanged. Status values are shown as raw
little-endian words at byte offsets `RAW0`, `RAW4`, `RAW8`; no guessed flag or
app-state names are assigned. NpManager shows the state word and a bounded,
sanitized online-ID representation, or the actual error. Its normal PRX
startup supplies initialization; neither getter requires a signed NP title
ID, a secret, PSN access, or a callback. This is the client-side requirement,
not a promise that an offline local user has an online ID.

| Question | Calls and output storage |
| --- | --- |
| App status | `sceSystemServiceGetStatus`: 136 bytes; `sceSystemServiceGetAppStatus`: 12 bytes. All status storage remains reserved, with raw offsets shown. |
| NpManager | `sceNpGetState(initialUser, &state)`: 4 bytes; independently `sceNpGetOnlineId(initialUser, &id)`: 20 bytes. An unavailable initial user skips both; an NP error skips neither subsequent query nor SaveData. `0x80550002` is shown as `NOT INITIALIZED`. |
| UserService | Existing initialization, then `sceUserServiceGetInitialUser`, `sceUserServiceGetLoginUserIdList` and `sceUserServiceGetUserName`, using the header's list type and name limit. All four login slots are shown, including invalid `0xffffffff` slots. |
| SaveData | `sceSaveDataInitialize3(0)`, `sceSaveDataMount2` with zero-initialized `OrbisSaveDataMount2`/`OrbisSaveDataMountResult`, then `sceSaveDataUmount` with `OrbisSaveDataMountPoint`. Types, RDWR, CREATE2 and block constants come from `orbis/SaveData.h` and `_types/save_data.h`; the CREATE bit for the old-SDK retry comes from `services_1100.h`. |

SaveData mounts/creates **S28SERVICES** for the initial user using
`RDWR | CREATE2` and `ORBIS_SAVE_DATA_BLOCKS_MIN2` (96 blocks). It writes the
seven bytes `S28MENU` to `<returned mount point>/probe.txt`, closes, reopens,
reads back and compares, closes, and unmounts. The save remains for later
launches; CREATE2 reuses it and only `probe.txt` is overwritten. This
title's compiled SDK predates CREATE2: libSceSaveData adds CREATE to CREATE2
only from SDK `0x04500000`, so a missing save answers `0x809f0008`. On exactly
that result the title mounts once more with `RDWR | CREATE` and logs it as
`sceSaveDataMount2 CREATE` (offsets in `services_1100.h`). There is no
fallback directory. File calls are the typed `sceKernelOpen/Write/Read/Close/Unlink`
from `orbis/libkernel.h`, avoiding libc/errno/TLS. Direct open uses native
Orbis/FreeBSD flags (`0x601`: WRONLY/CREAT/TRUNC; `0`: RDONLY), since this SDK's
musl `<fcntl.h>` contains Linux flags. Every successful mount reaches an
unmount attempt, including file/close/readback failures or malformed mount
paths; unmount errors are displayed. Partial I/O or mismatched bytes are
reported without claiming a successful round trip.

Before the probe, S29.6 (`op-hdt.43`) logs a create matrix to klog only:
flags `0x601`, `0x201`, `0x602`, `0x202`, each with modes `0600`, `0666`,
`0777`, using distinct files `m00` through `m11` in the mount. Each raw open
return and descriptor close is logged. The first successfully created file
is reopened with flags `0x0`, `0x1`, `0x2`, `0x401`, `0x402` and mode 0;
every created matrix file is then unlinked, with each return logged.
The original `probe.txt` open stays `0x601`, `0600`, labelled `SAVE WRITE`.
If it fails and a matrix create succeeded, the first successful flags/mode
pair is tried once on `probe.txt`, labelled `SAVE WRITE FALLBACK flags 0x... mode 0...`,
before the same write/close/open/read/close sequence. With no successful
matrix create, a failed probe goes straight to unmount. Normal success
still uses 16 screen rows, the CREATE mount retry uses 17, and the retry
plus a successful file fallback uses all 18.

Outside the klog-only matrix, every actual call produces one screen row and
the same klog row prefixed by
`S28MENU`: **`<call name> 0x<8 hex digits> <short answer>`**. File open returns
a descriptor; read/write return byte counts or the low 32 bits of an error
code. Unavailable/skipped calls instead say **`rc NA`**, which is a title
diagnostic, not a fabricated service return. External text is bounded;
nonprintable/non-ASCII bytes become `?`, and the screen font folds lowercase
to uppercase. For example, a host success fixture produces:

```text
S28MENU sceSystemServiceGetStatus 0x00000000 RAW0 0x00000003 RAW4 0x00000001 RAW8 0x00000001
S28MENU sceSystemServiceGetAppStatus 0x00000000 RAW0 0x00000001 RAW4 0x00000002 RAW8 0x00000003
S28MENU sceUserServiceGetInitialUser 0x00000000 0x00000001
S28MENU sceNpGetState 0x00000000 0x00000000
S28MENU sceNpGetOnlineId 0x00000000 OFFLINE%ID?
S28MENU sceUserServiceGetLoginUserIdList 0x00000000 0x00000001 0x00000002 0xffffffff 0xffffffff
S28MENU sceUserServiceGetUserName 0x00000000 0x00000001 USER%ONE
S28MENU sceSaveDataInitialize3 0x00000000 READY
S28MENU sceSaveDataMount2 0x00000000 /savedata0
S28MENU sceKernelOpen 0x0000000a SAVE WRITE
S28MENU sceKernelWrite 0x00000007 7 BYTES
S28MENU sceKernelClose 0x00000000 SAVE WRITE
S28MENU sceKernelOpen 0x0000000b SAVE READ
S28MENU sceKernelRead 0x00000007 BYTES 0x00000007 S28MENU MATCH
S28MENU sceKernelClose 0x00000000 SAVE READ
S28MENU sceSaveDataUmount 0x00000000 SAVE END
```

Failures retain the call's hex return and an answer such as `FAILED`,
`FAILED OR SHORT WRITE` or `MISMATCH`; file cleanup still runs where applicable.
**Real retail answers come later from an owner console run.** These host
fixtures and the directory build do not establish service answers or T3.

### API/NID evidence (2026-11-01)

The installed kit uses OpenOrbis headers/stubs at `$OO_PS4_TOOLCHAIN`, with
the orbis-compat include overlay first. Status/NP output declarations come
from the local header rather than the SDK placeholders. The nine imports
from the first service change remain unchanged. Their NIDs and the two new
SystemService imports are in **11.00** `functions` maps in
`orbdata@69c9082c4bf10111e34c7a49dd13c5b01fd28f71`, under
`measured/ps4/<provider>/core.json`.

That checkout has no NpManager core record. For this follow-up,
`orbatlas/target/debug/atlas-cli` at
`0432ae3c315e4de5641009689e11d75351f72be8` measured the decrypted 11.00
`libSceNpManager.sprx` into `/private/tmp/s28-np-atlas`, outside git:

```bash
"$HOME/src/orbkit-dev/orbatlas/target/debug/atlas-cli" measure \
  --image "$HOME/src/orbkit-dev/obj/ps4fw-11.00/11.00/system/common/lib/libSceNpManager.sprx" \
  --source-path system/common/lib/libSceNpManager.sprx \
  --library libSceNpManager --module libSceNpManager --firmware 11.00 \
  --platform ps4 --budget 1 --out /private/tmp/s28-np-atlas
"$HOME/src/orbkit-dev/orbatlas/target/debug/atlas-cli" validate --measured \
  /private/tmp/s28-np-atlas \
  "$HOME/src/orbkit-dev/orbdata/measured/ps4/libSceSystemService"
```

Both records passed validation. The deliberately short measurement establishes
export NIDs, library and image identity only; ABI details below were read by
following the userspace implementations, not inferred from that measurement's
truncated execution. Names were matched through OrbAtlas's ps4libdoc name
metadata and the normal name-to-NID oracle. Each new NID exports the named
library from its same-named provider in the 11.00 image. The exact OELF
allowlist adds **only four** imports: the two status calls and two NP getters.
All four also exist in the installed SDK's link stubs (confirmed by linking).
No retail kernel was read. No Sony bytes, string tables or disassembly are
stored in this worktree.

| Provider | API | NID |
| --- | --- | --- |
| libSceUserService | sceUserServiceGetLoginUserIdList | `fPhymKNvK-A` |
| libSceUserService | sceUserServiceGetUserName | `1xxcMiGu2fo` |
| libSceSaveData | sceSaveDataInitialize3 | `TywrFKCoLGY` |
| libSceSaveData | sceSaveDataMount2 | `0z45PIH+SNI` |
| libSceSaveData | sceSaveDataUmount | `BMR4F-Uek3E` |
| libkernel | sceKernelOpen | `1G3lF1Gg1k8` |
| libkernel | sceKernelWrite | `4wSze92BhLI` |
| libkernel | sceKernelRead | `Cg4srZ6TKbU` |
| libkernel | sceKernelClose | `UK2Tl2DWUns` |
| libkernel | sceKernelUnlink | `AUXVxWeJU-A` |
| libSceSystemService | sceSystemServiceGetStatus | `rPo6tV8D9bM` |
| libSceSystemService | sceSystemServiceGetAppStatus | `t5ShV0jWEFE` |
| libSceNpManager | sceNpGetState | `eQH7nWPcAgc` |
| libSceNpManager | sceNpGetOnlineId | `XDncXQIJUSk` |

Existing `sceUserServiceGetInitialUser` (`CdWp0oHWGr0`) remains in the
UserService record. Only NID/provider metadata and derived ABI facts appear
here; measurement artifacts remain in `/private/tmp`.

S29.6 adds `sceKernelUnlink` to the exact libkernel allowlist. Its name-to-NID
oracle result `AUXVxWeJU-A` matches the libkernel export in the same local
orbdata `core.json`; linking and OELF verification check the title import.

### SystemService READ evidence

All offsets below are module-relative virtual addresses in decrypted
`system/common/lib/libSceSystemService.sprx`, firmware 11.00. These are local
client return paths; downstream transport/service errors are forwarded,
not an exhaustive list of all service-side failures.

**`int32_t sceSystemServiceGetStatus(MenuSystemStatus *out)` at `+0xe40`.**
One nonnull output pointer, exactly **0x88 / 136 bytes**. There is no null
check: null is not an error-return probe. The implementation clears all 136
bytes, then writes the following. Unnamed bytes stay reserved in the header.

| Output bytes | Proven source |
| --- | --- |
| `0..3` | Result of helper `+0x950`. On its successful event-flag path this counts set bits 46 through 62 of an 8-byte pattern, plus a successful one-count semaphore poll when bit 62 is clear (`+0x5520` polls then signals that semaphore). On helper failure this word holds that helper's error, despite the API returning zero. |
| `4` | Initially zero. Set to one when the cached local identifier from `+0xe780` is valid, equals the low word of the first event-flag pattern (`+0xe7a0`), and differs from the second (`+0xe800`). |
| `5` | Initially zero. Set to one if that local identifier is `-1`, differs from the first pattern, or the preceding byte-4 path also finds cached byte `+0x44170` equal to one. |
| `6` | For compiled SDK >= `0x03000000`, the boolean result of `sceKernelGetCpumode() == 5`; otherwise zero. |
| `7` | Under the same SDK gate, whether a `sceKernelPollEventFlag` on handle at `+0x440c8`, mask `0x400000`, mode `2`, succeeds (`+0x12fc0`); otherwise zero. |
| `8` | Cached byte at `+0x44171`, copied when the local identifier is valid. |
| `9..135` | Cleared, with no later writes. |

Helper `+0x5680` lazily obtains its event-flag handle, then calls
`sceKernelPollEventFlag(handle, UINT64_MAX, 2, &pattern)` with an **8-byte**
output. `0x80020010` is normalized to zero with a zero pattern; other setup
or poll failures propagate to helper `+0x950`. The first and second identifier
patterns likewise have **8-byte** local buffers and use mode `2`, with their
low 32 bits compared. The SDK value comes from
`sceKernelGetCompiledSdkVersion` via `+0x3b30`. The function finishes with
`sceKernelSetCallRecord(2)` and **always returns 0** on its normal return path;
it does not promote an embedded helper error to its return value. Lazy setup
may itself query the app-status IPC below. These are userspace calls to
libkernel exports; no kernel implementation was inspected.

The corresponding syscall numbers were read only from decrypted **userspace
`libkernel.sprx`**: event-flag poll at `+0x232b0` reaches stub `+0x1930`,
syscall **543** (8-byte pattern output); semaphore poll at `+0x234f0`
reaches `+0x1a90`, syscall **554**, and semaphore signal at `+0x23520`
reaches `+0x1ab0`, syscall **555** (neither has an output buffer).
CPU mode at `+0x15690` uses a **4-byte** sysctl reply; the sysctl wrapper
at `+0x111f0` reaches stub `+0x1010`, syscall **202**.
Compiled SDK lookup at `+0x1a920` uses the process-parameter pointers from
stub `+0x1d70`, syscall **598**, and copies a **4-byte** SDK word from the
validated process parameters. Call recording at `+0x22280` uses syscall
**202** with MIB `[1, 14, 42]` and a 4-byte input value of 2, no output.

**`int32_t sceSystemServiceGetAppStatus(MenuAppStatus *out)` at `+0x46d0`.**
One output pointer, exactly **12 bytes**. Through `+0x5a10`, `+0x6560` and
`+0xcaa0`, the client calls IPMI method **`0x30013`**, with no input buffers,
a separate 4-byte method result, and one **12-byte** output buffer. Its reply
payload is three consecutive 4-byte words, copied to caller offsets `0`, `4`,
`8` only when the client returns nonnegative. The local reply starts zeroed.
No semantic names for these words are assigned. Return paths: null output
`0x80940005`; missing client initialization `0x80940001`; transport failure
unchanged, or method result when transport succeeds. The client normalizes
nonnegative results to **0**. A negative return leaves the caller's output
untouched. The probe checks the return before reading any output.

### NpManager READ evidence and minimal offline sequence

Offsets in this subsection refer to decrypted
`system/common/lib/libSceNpManager.sprx`, firmware 11.00.

The loader entry at `+0x0` reaches normal PRX startup `+0x27060`; the normal
mode calls `+0x1b4d0`, which initializes the local service client, ASM client
and other NP internals, then sets the initialization count at `+0x5a9c8` to
one. `+0x1cab0` checks its mutex and positive count. A loader mode of one
skips that normal initialization; the probe does not force a system/VSH start.
**All five public APIs below first test this gate and return `0x80550002`
without writing outputs when it is missing.**

| API / entry | Parameters and outputs | Other client return paths |
| --- | --- | --- |
| `sceNpGetState`, `+0x17550` | `int32_t user`, `int32_t *state`; **4-byte** output. | Null state `0x80550003`; user `-1` also yields that code when SDK lookup fails or SDK >= `0x09000000`. Older successful SDK lookup allows that user to reach the backend. Negative backend errors are forwarded without writing caller output; nonnegative backend result is returned after writing state. |
| `sceNpGetOnlineId`, `+0x18720` | `int32_t user`, pointer to **20-byte** output. | Null output `0x80550003`; user `-1` yields `0x80550003` on failed SDK lookup or SDK >= `0x09000000`, otherwise `0x80550007`. Negative backend errors preserve output; nonnegative backend result is returned after copying the first 20 reply bytes. |
| `sceNpSetNpTitleId`, `+0x171a0` | Pointer to **16-byte** title-ID representation and pointer to **128-byte** secret; input only, no output buffer. Sizes follow copies at `+0x33920` and the 16-byte service input at `+0x1030`. | Either pointer null `0x80550003`. The ASM path (`+0x27140`, `+0x27aa0`) requires its initialization (`0x8055a282` otherwise); SDK >= `0x04500000` checks string length 12 and an underscore at byte 9. ASM format error `0x8055a292` is translated to `0x8055001e`. Other negative errors propagate. After ASM success the title ID is sent to service method `0x60003`; its result is returned. No signed ID/secret is fabricated or submitted by this title. |
| `sceNpCheckCallback`, `+0x174e0` | No parameters, no output buffer. | Runs the existing callback dispatchers. First negative dispatcher error is returned; otherwise 0. Not an initializer. |
| `sceNpRegisterStateCallback`, `+0x17cc0` | Callback pointer and opaque argument pointer; no caller output buffer. Dispatcher `+0x17df0` calls it with user ID, state word, identity pointer (or null), and opaque argument. | Null callback `0x80550003`; existing registration `0x80550008`; registration/dispatch errors propagate, otherwise 0. Not an initializer. |

`sceNpServiceClientInit` at `+0x24f30` takes **no parameters** and no output
buffer. It is called internally by PRX startup. It initializes and connects
an IPMI client; allocation failure is `0x80550005`, other negative dependency
errors propagate, success is 0. Calling it alone does **not** establish the
public gate at `+0x5a9c8`, so it is not a usable public-init substitute and
is neither called nor imported here.

The normal state path (`+0xdd20` to `+0x89a0`) sends **method `0x0e`** one
4-byte user-ID input and receives a separate 4-byte result plus a **4-byte**
state payload. Raw backend states 1 and 2 map to public state 1, state 3 maps
to 2, all others to 0 (mapping used at `+0x175d1`). The normal online-ID path
(`+0xeb20` to `+0x8e70`) sends **method `0x17`** one **8-byte** input containing
user ID at `+0` and byte value 1 at `+4` (other bytes reserved), and receives a
separate 4-byte result plus a **36-byte** payload. The public getter copies
only bytes **0..19** to its caller. No terminator or unused-field meaning is
assumed; the title renders at most those 20 bytes. These client paths also
support internal function-table overrides; this probe installs none.

The minimal title sequence is therefore: let the loader start the normal
PRX; use the already initialized UserService to obtain the initial user;
call `sceNpGetState(user, &state)` and independently
`sceNpGetOnlineId(user, &id)`. Neither path consults a set-title flag or a
callback registration, and both use the local IPMI service. There is no
client requirement for a signed NP title ID or an online PSN session for
these getters. Callback pumping is needed for callback delivery, not these
synchronous replies. A missing PRX initialization is reported as
`0x80550002 NOT INITIALIZED` for each call. Local service failures and a
user without a cached online identity may still prevent a usable answer;
the client forwards those backend errors, so no particular offline error
or online identity is invented. Retail answers, including the service's
offline behavior, remain unmeasured without the later owner run.

## SFO display fields and directory staging

The installed kit's staging recipe does not expose extra SFO
fields. Its PkgTool supports arbitrary integer entries via `sfo_setentry`
(see the local `LibOrbisPkg/PkgTool/Program.cs` implementation).
`package_adapter.py` copies the kit recipe into the **build directory**, adds
both `DISP_LOCATION` entries before GP4 creation, and discards the entire
signing tail. The resulting recipe can only stage a directory. The original
kit checkout is untouched. A changed upstream insertion point fails
configuration for review.

Both fields are explicitly zero to request the normal content row, for the
initial and triggered state. This is a metadata request; visibility and launch
from the original ShellUI still need a VM run. If the original home row does
not show the title after registration, use **Library** as the fallback and
retain the app database and Shell logs. Do not change category, forge database
rows, or claim that writing these keys proves home-row acceptance.

The CMake file calls `ps4_create_eboot` and always builds the directory stage.
No repository build produces an installable package.

The sandbox verification run on 2026-10-31 reached signing but PkgTool failed
with `AppleCommonCryptoCryptographicException: The add-in load operation has
failed` from `AppleCrypto.ImportEphemeralKey`. A partial package left
inside `pkg-stage` by failed signing is not installable. The separately built
`/private/tmp/menu-title/pkg-stage` requires no PKG signing.

## Launch from the original home screen

Use the existing original-home VM image and the established graphics/pad
arguments for that image. Add these arguments to its normal
`tests/orbis/syscore_explore.py ... run` invocation:

```bash
--launch mini --title-app /private/tmp/menu-title/pkg-stage
```

Use a fresh run label. `--title-app` also works with `--baseline` when the
baseline excludes `system_ex` (`da0x5.crypt`); other baseline provider sets are
refused. Supply `--title-app` on every run: `system_ex` is a disposable snapshot
and is never saved by `--save-baseline`. Prison0 mounts its UFS image read-write,
copies the tree to `/app/<TITLE_ID>/`, refuses every existing ID (including
firmware apps), and unmounts before mini mounts it read-only as `/system_ex`
through the `exfatfs` alias. Staging a new title on a post-setup baseline does
**not** auto-register it. ShellCore scans through the original DbRecovery/AppDb
update flow, rather than unconditionally on every boot. Seed the title's
registration before saving the baseline, or run that original flow; supply
the tree again on each resumed run. APP_VER/appmeta validation still applies. See
[`s28-budget.md`](../../../docs/research/s28-budget.md) for READ offsets.
The runner reads TITLE_ID from the SFO. This is a directory install;
there is no app installer, network service or direct payload launcher in the
title. It is not enough to exec the eboot directly: this exercise is the
original ShellUI launch path. Refer to `tests/orbis/syscore_explore.py --help`
for the existing image, graphics presentation and pad script options.

With a logged-in user and connected pad, select **OpenProspero Menu** on the
home row (or Library fallback), and press X. Expect the splash to disappear,
then a blue highlight over **Start**, **Settings Services**, or **About**. D-pad up/down
moves once per press, wrapping at the ends; simultaneous up/down leaves the
highlight unchanged. X displays `SELECTED N` (1-based) without launching a
second program; Settings also runs the service queries described above.
Holding a button does not auto-repeat. Close using Shell.

Search the run's existing `klog.txt` / `trace.txt` captures for `S28MENU`:

```bash
rg S28MENU "$S28_RUN_DIR/klog.txt" "$S28_RUN_DIR/trace.txt"
```

Milestones include `main entered`, `hide splash`, `VideoOut opened`,
`VideoOut setup`, `first frame submitted`, **`first frame flipped`**,
`pad opened`, connection changes, pressed/released button masks, highlight,
and selection. Numeric values are eight-digit hexadecimal; selected 1 is
`0x00000001`. The completed-flip milestone requires a matching `flipArg` with
no pending flips, so submission alone is not treated as scanout success.
Pad and video setup logs may interleave before the first completed frame.

## Failure behavior and dependencies

Video setup and pad setup each get at most five attempts, spaced by 60 menu
iterations (nominally a second). Successful subsystem initialization is kept
across retries. The title never returns on setup/read/flip errors. Pad read
failure or disconnection leaves an error line and continues polling; recovery
is logged. Flip status gets at most 100 one-millisecond waits per iteration;
a failed or stalled flip leaves the title alive and input polling continues.
Every main iteration sleeps 16,667 microseconds. These limits bound our loops,
not a system API that blocks inside the original PRX.

When VideoOut cannot open, allocate, map or register buffers, **no usable
framebuffer exists to display an error**: klog reports the attempt and error,
and the process remains alive after retries are exhausted. Flip errors draw
an error line as soon as output accepts a frame again. Cleanup on failed
registration closes VideoOut before unmapping/releasing memory; failed cleanup
retains memory rather than reusing a possibly registered buffer. Five attempts
cap framebuffer allocations at 40 MiB. There is no forced exit or private
device/service-routing workaround.

The exact direct system imports are:

| System module | Purpose |
| --- | --- |
| `libkernel.prx` | debug text, sleep, direct memory, SaveData-only open/write/read/close/unlink |
| `libSceVideoOut.prx` | open/close, buffer registration, flip status and submit |
| `libScePad.prx` | init, open standard pad, read state |
| `libSceUserService.prx` | initialize, initial ID, login ID list and user name |
| `libSceSaveData.prx` | initialize3, mount2/create, unmount |
| `libSceSystemService.prx` | hide splash, 136-byte status, 12-byte app status |
| `libSceNpManager.prx` | initial user NP state and online ID |

The kit stages only **`sce_module/libc.prx` and
`sce_module/libSceFios2.prx`** from the local SDK, following its normal package
recipe. The seven directly imported modules above come from the existing
system firmware; they are not copied into the package. No SDL, libSceSysmodule,
audio, networking, C++ runtime, optional kit runtime or forced compatibility
archive is linked. SDK `crt1.o` retains the normal process parameters.
`startup.c` replaces only its libc entry routine, avoiding the SDK musl
startup's standard-fd `open`/`poll` imports. This deliberately narrow entry
does not initialize executable libc/TLS/stdio/heap/environment/constructors:
the menu uses none of them, and system PRXs retain their loader initialization.
Revisit it before adding general libc or C++ code.

## Local validation record

On 2026-11-01, the service directory build at
`/private/tmp/menu-title-services2` passed with `-Wall -Wextra -Werror`.
The exact NID/provider verification accepted the original nine service imports
plus exactly four additional imports (both SystemService status calls and
both NpManager getters), with unchanged SFO/stage rules. All **38** ASan/UBSan
host scenarios passed: the original
eight menu/video/pad scenarios, plus the Settings success/one-shot path,
initial-user errors and invalid ID, login-list/name failures, unterminated
names and `%` text, initialization/mount/file failures, partial I/O, corrupt
readback, close/unmount failures, malformed mount points, and multiple query
failures in one request. Nine added scenarios cover status errors, missing
app-status initialization, invalid app-status pointer return, missing NP
initialization independently for each getter, NP argument/backend errors,
an unterminated 20-byte online ID and concurrent failures of all four new
queries. The success fixture also covers non-ASCII and percent text in the
online ID. Error stubs poison their outputs, and assertions ensure that no
error output is shown. The invalid-pointer return is injected with a valid
buffer; no production null output is passed. Tests assert call order,
parameter fields, continued
independent queries, cleanup, result text/klog equality, and rendered pixels.
No VM, S24 or console execution was performed for this task.

On 2026-10-31, the directory-install build passed with
`-Wall -Wextra -Werror`; `verify.py` accepted both display fields and the exact
imports; the existing runner's `title_apps()` validator accepted the stage.
Eight host fault-injection scenarios passed with ASan/UBSan: normal input
edges/wrapping/selection, permanent VideoOut failure, permanent pad-open
failure, transient open failures, a permanently pending flip, failed buffer
registration cleanup, failed mapping cleanup, and pad read/disconnect recovery.
Host mocks do not establish console ABI correctness or VM scanout behavior.
No VM execution, home-row visibility, or original-home launch success is
claimed by this build-only verification.
