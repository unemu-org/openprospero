# T5 scanout — op-xe1.5

2026-10-26. Owner decision: the 2026-10-25 pixel-less milestone is replaced
by a display that reads pixels. This note proposes chapter 09 text; it does
not amend architecture or ADR files.

## Implementation and provenance

**READ:** `graphics/runtime/src/scanout.rs` reads the selected
`display::Registration` through its context's MAP table, detiles with the
existing `opgpu-tiling` library, and converts to RGBA8. Pitch is in pixels
and is retained verbatim; height is padded to the resolved layout's tile
height. Invalid geometry, unsupported formats/layouts, nonzero base swizzle,
missing/protected MAPs, and invalid backing extents are named presenter
errors. They never replace a successful guest flip with ERROR. Blank flips
require no surface read.

**READ:** the supported VideoOut format codes are `0x80000000` (BGRA8
sRGB in little-endian memory) and `0x80002200` (RGBA8 sRGB). Conversion
reorders channels and retains alpha and sRGB code values. PPM drops alpha;
the window presents an opaque image. There is no fabricated gamma, HDR,
10-bit or float conversion. The local public Mesa-PS4 WSI source also names
`0x80002200` as A8B8G8R8_SRGB.

**READ:** Registration.tiling is the **translated DCE ioctl field**, not
the public VideoOut tiling enum and not a GFX7 tile-mode index. The 11.00
VideoOut registration path at offsets `0x66d1..0x672b`,
`0x67c1..0x693a` and `0x6a4b..0x6a7a` selects/transmits it and checks
its allocation geometry. For 32bpp, mode 0 has linear rows (64-pixel pitch
allocation alignment, 256-byte base alignment), mode 1 has 128-pixel pitch,
64-row height and 32-KiB allocation/base alignment, and mode 2 uses
128-row height and 64-KiB alignment. Thus the runtime uses Liverpool slot
8 for 0 and slot 10 for 1. Mode 2 is an explicit unsupported-layout error;
it must not be mistaken for a Liverpool slot or guessed as linear. The
slot-10 addressing itself is the existing AddrLib-verified implementation.
Only derived facts/offsets are recorded here, never Sony bytes.

**READ:** the new code is written for OpenProspero. No new unemups4 code
was ported; the already reviewed tiling implementation is reused unchanged
(ADR-008). `graphics/surface` was read for its hardware/host-format boundary;
VideoOut attributes are not CB/T# descriptors, so this adapter does not
invent those descriptors. No game-specific policy, kernel PM4 decoder,
label suppression, or native Metal renderer was added.

## Completion, memory and output lifetime

**READ:** the live adapter observes only successful new FLIP_DONE events.
Deduplicated requests replay events without presenting twice. The handoff
contains registration metadata, an immutable per-context MAP snapshot and
an owned guest-RAM table clone. MAP vectors use Arc/copy-on-write and RAM
regions use Arc ownership, so accepting a frame does not copy pixels or
walk/copy thousands of MAP entries on the queue worker.

**READ:** one pixel job may be in flight; metadata has a bounded 256-entry
queue. A busy worker or full queue drops observations through `try_send`.
EOP/SUBMIT_COMPLETE and FLIP_DONE never wait for the presenter. The worker
performs RAM reads, detiling, conversion, PPM writes and window delivery.
Pixel jobs are sampled per `(context, videoout)`, default one per second
when files are requested and approximately 60/s for a window alone.
`--frame-interval-ms N` selects a positive minimum interval. When both
sinks are enabled they share the sampling interval (default one second).

**READ:** UNMAP, ATTR, context destruction, re-registration, reset, queue
stop and SET_MEM_TABLE replacement invalidate queued jobs. Revocation
drains an already running RAM read before acknowledging retirement;
it does **not** wait for conversion, disk I/O or Vulkan. An epoch check
before reads and after conversion drops invalidated jobs. A retained mmap
cannot become a dangling host pointer. Guest CPU writes are not frozen:
this is a best-effort scanout sample after flip completion, with possible
tearing, not an atomic copy at the flip timestamp. All access is read-only;
this observer neither writes labels nor changes guest completion timing
policy. Presentation failure cannot fault the guest submit or flip.

**READ:** `opgpu vhost ... --frames DIR` creates `frames.jsonl` with
registration PID/context/VA/geometry/format/tiling and frame/error records,
and numbered binary P6 `frame-000001.ppm` files. `create_new` refuses to
replace an existing manifest or numbered image. Diagnostic errors are
printed eight times, with total counts retained in the manifest. Drop
counts are printed at queue stop. Keep these private artifacts under
`obj/` or `/private/tmp`, outside git.

## macOS window and offline dependencies

**MEASURED:** an isolated `RUSTC_WRAPPER= cargo check --offline` dependency
probe succeeds with `ash = 0.38.0+1.3.281`, `ash-window = 0.13.0`,
`raw-window-handle = 0.6.2`, and `winit = 0.30.13`, including their macOS
transitive dependencies. These exact versions are used by the runtime's
macOS-only dependencies. No vendoring or download was necessary.

**READ:** `--window` runs winit on the main thread and vhost on another
thread. A bounded one-frame channel feeds a Vulkan/MoltenVK swapchain.
RGBA8 is scaled to the window by nearest-neighbor CPU sampling, uploaded
through coherent Vulkan staging memory and copied into the acquired image.
Acquisition uses timeout zero; unavailable images drop frames. GPU waits
and present run only on the UI thread. Present semaphores belong to each
swapchain image. Resize recreates the swapchain/upload resources; closing
or disabling the window leaves the vhost backend running. Vulkan loader
search follows the existing runner: system loader, `OPGPU_VULKAN_LIB`,
then Homebrew's standard locations. The default headless path creates no
window/event loop or Vulkan instance. The backend thread starts before native
UI initialization, so even a stuck window service does not hold up the transport.

**MEASURED, limitation:** the binary builds and passes clippy offline.
`opgpu window-test` supplies synthetic red/green/blue/gray bars for three
seconds, independent of firmware. In this sandbox it emitted macOS
LaunchServices/HIServices "Connection invalid" errors during window
initialization and did not reach presentation; it was interrupted. This
is not a measured successful window or color/display validation. Run
`graphics/runtime/target/debug/opgpu window-test` in a normal macOS GUI
session to finish that validation. A future-incompatibility warning comes
from cached dependency `block 0.1.6`; it is not a runtime compile failure.

## S24 reproduction and measurement boundaries

**MEASURED:** the requested `python3 tests/orbis/syscore_explore.py image
--kernel` failed while restaging shared `obj/s24/extra`: sandbox permission
denied the hard link and fallback copy reported SameFileError. It never
reached kernel building. The first private run with the specified staged
modules passed PING but stopped during installation identity setup, before
Sony startup; the staged `orbis.ko` lacks `kern.sce.openpsid_seed` required
by the current setup script. No registration/image evidence comes from
that failed boot.

**MEASURED:** current modules were built into `/private/tmp` using
`tests/vhost/build_nodraw.py` and the existing pinned compiler flags and
kernel headers. This helper reads FreeBSD source and shared build output
without writing either. Subsequent runs reuse the existing S24 base image
with a private qcow2 overlay, current modules and the original firmware;
they are not a claim of a fresh full kernel/image build.

```sh
cd graphics/runtime
RUSTC_WRAPPER= cargo build --offline -q --bin opgpu
cd ../..
python3 tests/vhost/build_nodraw.py --out /private/tmp/t5-scanout-modules
MAKEOBJDIRPREFIX=/private/tmp/t5-scanout-obj \
python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-scanout-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label r104-frames-final --wait 300 \
  --module /private/tmp/t5-scanout-modules/orbis/orbis.ko \
  --opgpu-no-draw \
  --opgpu-module /private/tmp/t5-scanout-modules/opgpu/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/debug/opgpu" \
  --opgpu-frames /private/tmp/t5-scanout-s24/r104-frames-final
```

**MEASURED, preliminary run `r104-frames-current`:** the original
GnmCompositor registers 1920x1080, pitch 1920, format `0x80000000`, tiling
1, on context 2/output 1, buffer indices 0,1,8,9 (two VA aliases).
SysAvControl registers the same geometry/format with tiling 0 on context
1/output 0, indices 0..3. No ShellUI registration was observed in
this run. The initial implementation's tiling-1 interpretation was
corrected after checking the allocation rules above; this run establishes
registration metadata and constant samples, not the corrected detiling.
Sampled compositor images have every RGB byte equal to 17, hence uniform
dark gray `#111111`, with no UI content. Missing MAPs produce presenter
errors rather than guessed pixels. Draws/dispatches remain skipped.

## Corrected S24 `r104-frames-final`

**MEASURED:** the host harness reports `run r104-frames-final: ok` and
`status.txt` is `ok`. The requested 300-second observation finishes with guest exit
0, `teardown-left=0`, `teardown-status=0`, and a complete end marker.
Observer stderr contains only the buffer/aggregation-size notices, with
no drop, fault or error diagnostic. The existing base image and freshly
compiled modules are the reproduction boundary described above.

| Process | PID/context | Registered format | DCE tiling | Visible size/pitch | Buffers |
| --- | --- | --- | --- | --- | --- |
| GnmCompositor | 1430 / 2 | `0x80000000`, BGRA8 sRGB | 1, Liverpool slot 10 | 1920x1080 / 1920 | 0,1,8,9; two VA aliases |
| SysAvControl | 1395 / 1 | `0x80000000`, BGRA8 sRGB | 0, linear slot 8 | 1920x1080 / 1920 | 0..3 |
| ShellUI (`eboot.bin`) | 1436 in the thread inventory | none observed | none observed | none observed | none observed |

**MEASURED:** eight registration records, 302 successfully saved PPM files
(all context 2/output 1), and 43 presenter-error records. Every one of the
302 files is a valid 1920x1080 P6 image with **every RGB byte equal to 17**:
uniform dark gray `#111111`, no recognizable UI or rendered geometry.
All have SHA-256
`1b23d84ab72efac872609d9e94ea199edffda7b35b4d04a5281f8ea7ea1ccbc4`.
This is consistent with unchanged/cleared memory while draws are skipped;
it does not prove execution of a clear or a draw. The two distinct
compositor surface addresses are 8,355,840 bytes apart, exactly
`1920 * 1088 * 4`, agreeing with the macro layout's padded height.

**MEASURED:** the first eight printed presenter errors identify missing
SysAvControl MAPs. GPU exports currently happen on the GC submit path;
CPU-only display registrations can therefore exist without readable MAPs.
The runtime reports unavailable memory and keeps completion independent,
rather than using the guest VA as a host address or emitting fake black
pixels. Later errors in this run have numeric manifest counts only, so
their complete per-context distribution is not established. The final
source additionally records context/output/index and an escaped reason
for each presenter error, and records blank actions; these diagnostic-only
additions were unit checked after the measured binary started.
The last periodic protocol summary has zero guest execution errors.

**MEASURED:** the first-to-last saved-file timestamp span is 341.412 s.
Flips continue during final snapshots/core collection after the main wait;
302/300 is **not** a measured presentation rate. The capture directory is
`/private/tmp/t5-scanout-s24/r104-frames-final`; run evidence and
`scanout-summary.json` are under
`/private/tmp/t5-scanout-s24/runs/r104-frames-final`. No image is checked in.
The window was not enabled in this measurement.

Artifact fingerprints (SHA-256):

- `orbis.ko`: `aadccce89ba12c2e43a298c0b65e358dfc6a6b0566b3cad814e597b40eb768c1`
- `opgpu.ko`: `17eab28c7b371589f05621e13c3fbea52e22809abdf4152ab64a86a81191ec62`
- `opgpu-launch.json`: `036ba404557d5d87290b16ada00de791e5fdb048c6777649adb381fe9aa5f755`
- `opgpu-backend.log`: `9ad3ccfe9afad6907182b40f9038e7d88bd2449d771ca60cbdc8f2c78a1f05a0`
- `trace.txt`: `6c1547d98c58226b034c8408e07c6af8d46170ae1c13d4715df183de198f1590`

## Validation

**MEASURED:** host tests exercise both format channel orders/alpha/sRGB
code preservation, registered linear and macro layouts against existing
independent AddrLib mid/end offsets, padded heights, adjacent MAPs with
unrelated backing offsets, permissions, bad geometry, overflow/size limits,
swizzle refusal, cancellation, and revocation waiting only for RAM reads.
A live-adapter test verifies exact PPM bytes and metadata, correct
FLIP_DONE, duplicate-event replay without another image, and successful
flip completion despite unmapped scanout. A transport test checks that
an owned table snapshot keeps the mmap alive after table replacement.

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/transport/vhost/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/tiling/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/surface/Cargo.toml
RUSTC_WRAPPER= cargo clippy --offline --all-targets --manifest-path graphics/runtime/Cargo.toml -- -D warnings
RUSTC_WRAPPER= cargo clippy --offline --all-targets --manifest-path graphics/transport/vhost/Cargo.toml -- -D warnings
python3 -m unittest discover -s tests/orbis -p 'test_*.py'
git diff --check
```

**MEASURED:** runtime cargo tests pass 43 cases (one private capture test
ignored); transport passes 24; tiling passes 21 plus its doc test; surface
passes 11 (two private-capture tests ignored). Both touched runtime/transport
clippy checks pass with warnings denied. The Orbis host suite passes 732
tests with eight environment/optional-input skips. The S24 option test
checks frame directory/rate/window forwarding and launch metadata.

**MEASURED:** staging for the requested commit is blocked by the sandbox:
`git add ...` reports `Unable to create .../.git/worktrees/openprospero-scanout/index.lock:
Operation not permitted`. Changes remain uncommitted on `t5/scanout`.
No Beads command, remote sync, architecture/ADR edit, pin/build-patch edit,
FreeBSD-source write, or physical-console experiment was performed.

## Proposed chapter 09 amendment text (owner review)

> Amendment 2026-10-26 (op-xe1.5): the runtime's first scanout reads the
> registered VideoOut surface through the per-process MAP table, detiles
> with `opgpu-tiling`, and converts the registered format into RGBA8.
> Optional sinks are numbered headless image files and a macOS window
> through Vulkan/MoltenVK. A bounded asynchronous handoff drops frames
> when busy; memory reads, conversion, file I/O and presentation never run
> on the EOP/flip completion worker. Mapping retirement cancels observations
> and drains outstanding reads before pages can be reused. Flip timing
> remains the explicit synthetic 60000/1001-Hz policy, with independent
> guest vblank. Draw/dispatch skipping remains an explicit global runtime
> mode; sampled cleared/unchanged surfaces do not establish rendering.
> Unsupported format/layout or unavailable memory is a named presenter
> error, without suppressing faithful labels or inventing pixels.

## Window validation (2026-10-26, owner)

**MEASURED:** `opgpu window-test` built from main `ad73453` on the owner's
Mac (normal GUI session): the window opens through Vulkan/MoltenVK
(`B8G8R8A8_UNORM` swapchain, 73 frames presented in the 3-second test) and
the owner confirmed the red, green, blue and gray test bars on screen.
