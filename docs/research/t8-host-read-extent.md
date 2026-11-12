# T8: host-read cuts from the shader code window (op-1y2.15.10)

Date: 2026-11-12. ADR: [ADR-019](../adr/ADR-019-gpu-resident-async-rendering.md). Chapter:
[09 amendment 2026-11-12](../architecture/09-graphics.md). Related: op-1y2.14 (compositor cost).

## Question

Before each draw the backend checked a fixed 16 KiB window at every shader address against the
dirty attachment aliases. A hit flushed the batch: fence wait, publication of the attachment to
guest RAM and a reload. How many of the Celeste title's and the compositor's fence waits come
from this check, and are they needed?

## Method

- Mac (M5 Pro, MoltenVK), S32 arm64 guest under HVF, 16 GiB, Celeste (CUSA11302) title screen,
  image m9a-dev-16, x86jit `979ba53` with the membarrier patch, `OPGPU_PROFILE_SYNC=1`.
- Run r101 used a backend with per-wait attribution (branch `port/adr019-d`, slice 0): every
  fence wait in a `draw_batch` line names its call site, sync reason and host-read category.

## Attribution (run r101, MEASURED)

- Every `host_read_alias` cut had category `shader_code_window`: the window at the shader address
  overlapped a dirty attachment, but the program ends before it.
- Title (ctx 3): every other steady 22-draw submit had 5 such cuts (18 instead of 12 fence
  waits).
- Compositor (ctx 2): a steady submit of 4 draws took 13.3 ms with typically 5 fence waits; 4 of
  them were these cuts, plus the EOP. 4 target loads and 4 readbacks per submit.
- This is the compositor's long-known bimodal cost (about 6.7 ms with 1 fence or about 12.9 ms
  with 4–5 fences per submit, op-1y2.14): the slow mode is the mode in which the cut fires.

## Change

- The check discovers the program extent only from bytes outside every pending GPU write
  (dirty resident colour, depth, stencil and HTILE, and held depth, by physical identity). A cut
  remains where a CPU read that decides program discovery, translation or image admission could
  touch pending bytes.
- All CPU reads of guest memory during draw preparation and recording go through one physical
  read barrier (`graphics/runtime/src/draw_backing.rs`). A read that overlaps pending output
  cancels the unfinished preparation, publishes, and retries. Comparisons that only ask whether
  the guest CPU changed a retained attachment's baseline do not publish. Optional buffer-range
  hints still skip pending words; the GPU feedback guard covers those reads, as before.
- Four review rounds: removing the 16 KiB window first exposed stale held-depth texture and
  colour LOAD reads that the window had covered by accident. The central barrier replaced the
  per-consumer checks.

## Result (MEASURED)

First implementation (run r103, before the review fixes, otherwise the same build as main):

| | main (r87–r91, r101) | r103 |
|---|---|---|
| Compositor submit | 6.7 ms / 1 fence (fast mode) or 13.3 ms / 5 fences (slow mode) | 6.0 ms / 1 fence, 1 target load and readback |
| Title submit fence waits | 12 or 18, alternating | always 12 |
| Frame rate | 3.0–3.8 fps, depending on the compositor's mode | 3.76 fps |

The change removes the compositor's slow mode instead of raising the best runs. GPU qualification
of the final version: all public draws GPU tests (101) pass, including the new regressions, and
the full Mac gate passed.
