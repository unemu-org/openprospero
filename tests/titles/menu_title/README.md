# OpenProspero Menu — first VM home-screen launch

Bead `op-hdt.14`, branch `s28/title`. An ordinary foreground title built with
the orbis-porting-kit, following `tests/experiments/s27_pad_probe`'s C-only
toolchain and CPU framebuffer approach. No kernel changes are needed.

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
export S28_MENU_OBJ=/private/tmp/menu-title
# In the owner's shell, /Volumes/Dane/orbkit-dev/obj/menu-title also works.

python3 -B tests/titles/menu_title/test_runtime.py
cmake -S tests/titles/menu_title -B "$S28_MENU_OBJ" \
  -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
  -DORBIS_COMPAT_DIR="$ORBIS_COMPAT_DIR" -DPS4_BUILD_PKG=OFF
cmake --build "$S28_MENU_OBJ" -j4
python3 -B tests/titles/menu_title/verify.py "$S28_MENU_OBJ"
find "$S28_MENU_OBJ/pkg-stage" -type f -print
```

The default build produces the executable, `menu_title.oelf`, `eboot.bin`, a
generated 512x512 `icon0.png`, and this **`--title-app` input directory**:

```text
/private/tmp/menu-title/pkg-stage/
  eboot.bin
  sce_sys/param.sfo
  sce_sys/icon0.png
  sce_module/libc.prx
  sce_module/libSceFios2.prx
```

`PS4_BUILD_PKG=OFF` skips signing, while still running the kit's complete
staging/SFO recipe. `verify.py` checks SFO identity, types and display fields,
the generated icon dimensions, staged eboot, module inventory, and an exact
NID/provider allowlist from the title's own OELF. Unknown imports fail the build.
The check rejects filesystem/network imports and generic abort reporters.

## SFO display fields and optional package

The installed kit's `ps4_create_pkg` / `make-pkg.sh` do not expose extra SFO
fields. Its PkgTool supports arbitrary integer entries via `sfo_setentry`
(see the local `LibOrbisPkg/PkgTool/Program.cs` implementation).
`package_adapter.py` copies the kit recipe into the **build directory**, adds
both `DISP_LOCATION` entries before GP4 creation/signing, and provides a
stage-only exit at that point. The original kit checkout is untouched. A
changed upstream insertion point fails configuration for review.

Both fields are explicitly zero to request the normal content row, for the
initial and triggered state. This is a metadata request; visibility and launch
from the original ShellUI still need a VM run. If the original home row does
not show the title after registration, use **Library** as the fallback and
retain the app database and Shell logs. Do not change category, forge database
rows, or claim that writing these keys proves home-row acceptance.

The CMake file calls both `ps4_create_eboot` and `ps4_create_pkg`. To also build
an installable package, use a separate outside-repository directory:

```bash
cmake -S tests/titles/menu_title -B /private/tmp/menu-title-pkg \
  -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
  -DORBIS_COMPAT_DIR="$ORBIS_COMPAT_DIR" -DPS4_BUILD_PKG=ON
cmake --build /private/tmp/menu-title-pkg -j4
```

The expected completed package is
`/private/tmp/menu-title-pkg/IV0000-TMPS10070_00-OPMENUTITLE00000.pkg`.
The sandbox verification run on 2026-10-31 reached signing but PkgTool failed
with `AppleCommonCryptoCryptographicException: The add-in load operation has
failed` from `AppleCrypto.ImportEphemeralKey`. Repeat the command in the
owner's normal shell if a signed package is needed. A partial package left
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
then a blue highlight over **Start**, **Settings**, or **About**. D-pad up/down
moves once per press, wrapping at the ends; simultaneous up/down leaves the
highlight unchanged. X displays `SELECTED N` (1-based) without launching a
second program. Holding a button does not auto-repeat. Close using Shell.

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
| `libkernel.prx` | debug text, sleep, direct-memory allocation/map/unmap/release |
| `libSceVideoOut.prx` | open/close, buffer registration, flip status and submit |
| `libScePad.prx` | init, open standard pad, read state |
| `libSceUserService.prx` | initialize and get the launching user's initial ID |
| `libSceSystemService.prx` | hide splash |

The kit stages only **`sce_module/libc.prx` and
`sce_module/libSceFios2.prx`** from the local SDK, following its normal package
recipe. The five directly imported modules above come from the VM's existing
system firmware; they are not copied into the package. No SDL, libSceSysmodule,
audio, networking, C++ runtime, optional kit runtime or forced compatibility
archive is linked. SDK `crt1.o` retains the normal process parameters.
`startup.c` replaces only its libc entry routine, avoiding the SDK musl
startup's standard-fd `open`/`poll` imports. This deliberately narrow entry
does not initialize executable libc/TLS/stdio/heap/environment/constructors:
the menu uses none of them, and system PRXs retain their loader initialization.
Revisit it before adding general libc or C++ code.

## Local validation record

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
