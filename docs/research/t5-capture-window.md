# Consecutive capture and regression recovery

2026-10-28, op-xe1.17; work on top of WIP 2ee7b19. No kernel changes.

The r25 corpus has complete admission snapshots for submits 467, 730, 874,
979, 993, 998, 1005, 1039 and 1067. CPU inventory identifies 1039 and 1067 as
24-draw submits. They are not consecutive. Its largest captured submit has
24 draws; it cannot replace the lost 72-draw replay or establish continuity.
The selector rejects this sparse corpus with a capture instruction.

## Runtime capture contract

`opgpu vhost --draws ... --capture DIR --capture-window 1200:12` arms full
dependency snapshots independently of texture/class deduplication. The first
retained admission is the first successful submit at/after 1200 that actually
executes a draw. Admission bytes are taken before execution; the post-execution
draw count selects whether to retain them. All subsequent submits, including
ones without draws, are retained. A context/ID gap, fault, reset, snapshot refusal
or I/O failure stops the window rather than silently omitting a submit.

`--capture-window-bytes` bounds total encoded window files, default 4294967296
(4 GiB). COUNT is 1..64. Each snapshot also retains the existing 256 MiB/65536-MAP
bound. MAP-backed ranges and initial register/packet state are copied by the
existing complete snapshot encoder; physical aliases retain their translation.
The byte budget covers window files; the existing bounded IB/class diagnostics
have their separate budgets. The recommended command does not request additional
class snapshots.

`dependency-captures.jsonl` names each full snapshot and records context, ID,
executed draws and encoded bytes. `capture-window.jsonl` and the backend log
record progress, byte consumption, completion or the stop reason. Orderly
destruction records incomplete status for an unfinished window; after forced
termination, progress without a complete record also remains incomplete. These are diagnostics only: no
capture bytes feed execution or change label/fence/publication ordering.

The sequence runner requires a complete capture window when window status exists,
at least three consecutive admissions (one untimed prefix plus two measured),
unchanged MAPs and exact executor-state continuity without per-submit reseeding.
It requires a measured 24-draw submit, reports the largest available submit, and
explicitly reports when none is larger than 24. A full warm window precedes
measurements. Pipeline creation must remain zero in measured warm submits and
every executed draw must hit a warmed pipeline. Import role coverage must include
shader, attachment, texture and publication bytes in measured submits; empty
submits need not individually use every role. All per-submit fallback counters
remain printed. Phase comparison against live r24b remains in the report; no
live-fidelity or UI-fps claim follows from chronological IDs alone.

## Recovered public coverage and remaining private evidence

| Former private property | Public coverage now |
|---|---|
| r9/541 terminal ordinary NOP ends only the submitted root; a later independent root supplies completion | Existing CPU NOP/truncated-non-NOP/nested-root gates plus `terminal_nop_draw_fixture_compiles_and_completes_without_gpu` and the new Vulkan terminal-NOP/predecessor gate. The latter reads published pixels in the label callback. |
| r10/564 work exceeds the event bound without emitting that many events | `live_work_budget_is_independent_of_event_capacity`: an authored NOP exceeds the old work limit; the old limit faults and the real Session limit executes one EOP and completion. Existing label-budget/prefix checks remain. |
| r10/564 pipeline reuse counts | The public fixed/dynamic-state gate still requires three creations and five hits for eight draws. Its second submit retains the device and requires zero new pipelines/translations and eight hits. The ordered benchmark also checks warm per-submit counts. |
| r11 completed predecessors survive a damaged successor | New CPU completion/fault/recovery gate and Vulkan terminal-NOP/predecessor gate: two completed submits, then a malformed successor with no completion and unchanged predecessor pixels. Existing recovery/flip and refusal/fault/EOP gates remain strict. |
| r7 clear colour and render-target/registered-scanout layout agreement | `synthetic_black_clear_and_registered_scanout_share_exact_surface_addresses`: authored black PS; linear and Liverpool display layouts, odd visible width/height and 1920x1080, comparing every visible pixel address. Existing public GPU flip/scanout checks remain. |
| Setup fixed state, depth planes, sampling/conversion/blend/stencil | Existing public synthetic setup, format/bit-identity, depth, stencil, blend and scanout gates remain. Generic private layout/shader audits now enumerate current dependency snapshots. |

Private-only evidence is the original corruption/provenance history (exact
admission/consumed/recycled bytes and writer submit), original r9/r10/r11 root
counts/addresses/labels, the real shader/resource mix and compile/performance
costs, and the original font/glyph/line positions and captured framebuffer
comparison. Healthy r25 cannot recreate that historical evidence. Original
historical assertions remain opt-in through their original environment variable;
an absent directory prints `SKIP historical evidence` instead of panicking.

Generic mirror, inventory, rectangle, texture, setup-layout and text probes use
`OPGPU_CAPTURE_DIR` (Dane r25 by default), with more specific overrides such as
`OPGPU_RECT_FRAME`, `OPGPU_TEXTURE_FRAME`, `OPGPU_SETUP_LAYOUTS_DIR` and
`OPGPU_SETUP_TEXT_FRAME`. Missing files print a clear skip. The r25 paired-text
probe defaults to `draw-textures-04.opgpdump` (12 lines), rather than the lost
run's filename. Its geometry, stencil and source RGB checks remain; alpha is
checked against [0,1], since a glyph's four probe locations do not guarantee the
old corpus's particular <0.1/>0.9 extrema. Public synthetic sampler differentials
retain exact boundary coverage. r25 has no no-output draw: the inventory reports
that corpus gap explicitly, while the public refusal gates cover that contract.

## Durable commands

Build and capture using the unchanged requested modules:

```sh
env RUSTC_WRAPPER= cargo build --offline --release \
  --manifest-path graphics/runtime/Cargo.toml --bin opgpu

env -u OPGPU_PIPELINE_CACHE_DIR \
  MAKEOBJDIRPREFIX=/Volumes/Dane/orbkit-dev/private/t5-capture-r26/obj \
  python3 tests/orbis/syscore_explore.py --private-lock \
  --out /Volumes/Dane/orbkit-dev/private/t5-capture-r26 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label capture-r26 --wait 1200 \
  --module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/orbis.ko \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws \
  --opgpu-frames /Volumes/Dane/orbkit-dev/private/t5-capture-r26/frames \
  --opgpu-capture-window 1200:12 --opgpu-capture-window-bytes 4294967296
```

Then run `sh graphics/tools/validate-host-import.sh`. It creates the private bench
directory, freezes sources, runs CPU suites, public renderer/compute gates,
the five import gates and shared-file RAM copy/import comparisons, with one GPU
timestamp pass. Output is under
`/Volumes/Dane/orbkit-dev/private/bench/t5-r26-host-import-*`.
Cargo exit status gates suites; summaries never require an exact pass count.
Vulkan CPU tests run from the worktree because their cache-path gate requires a
repository ancestor. The GPU suites and benchmarks use the frozen source.

Paths are configurable with `OPGPU_PRIVATE_DIR`, `OPGPU_BENCH_DIR`,
`OPGPU_CAPTURE_DIR`, `OPGPU_SEQUENCE_DIR`, `OPGPU_HOST_IMPORT_PREFIX`,
`OPGPU_HOST_IMPORT_SOURCE` and `OPGPU_SEQUENCE_PREFIX`; measured repetitions use
`OPGPU_SEQUENCE_WINDOWS` (default 5). The standalone two benchmark runners default
to r25; the validation entry point defaults to the new r26 consecutive capture.
The worker sandbox can read Dane but cannot create directories there. The entry
point creates `private/bench` when run outside that sandbox. No durable artifacts
are placed in `/private/tmp`.

## Worker validation

All normal CPU runtime, Vulkan, transport, PM4, tiling, drawstate, surface and GCN
suites pass, as do the recompiler library/page-walk/refusal tests, 18 S24 tests,
two metadata-selector tests and the release runtime build. The capture-window
tests include no-draw candidates, pre/post-admission memory differences, a byte
budget, forward gaps, backward IDs, context switches, faults and reset. Four
binary CLI rejection cases pass without opening capture files or a GPU.

On r25, the eight-snapshot bounded-refresh differential, mirror profile, generic
layout/native/spill validation and 12-line paired-text CPU probe pass. The
layout probe audits 16 modules and nine render-to-texture dependencies. Absent
r9/r11 historical probes demonstrate the explicit skip message. These skips are
not counted as recovered private evidence.

The new public Vulkan gate compiles, but cannot create an instance inside the
worker sandbox (`ERROR_INCOMPATIBLE_DRIVER`). Device gates, the r26 capture,
window selection/continuity verification and timing comparison remain to run on
Metal. No benchmark or live-fidelity improvement is claimed from CPU validation.
