# ADR-019 — GPU-resident, asynchronous rendering on unified memory

Status: accepted 2026-11-11. The policy is an owner decision ("we are aiming for 60 fps, not
full correctness", 2026-11-10); the owner accepted the text, including decision 4, on 2026-11-11.

## Context

- **The goal.** Celeste at 60 fps on the Mac, the reference host: an arm64 guest under HVF,
  x86jit-translated original Sony userspace (ADR-018), the GPU backend `graphics/runtime` and
  `graphics/vulkan` on MoltenVK. A frame has 16.7 ms.
- **Where a frame goes today.** On the arm64 Celeste title the last 60 frames of two runs take
  464 and 558 ms (MEASURED, private `m9a-pin-r13`, `m9a-rinv-r16` backend logs). The single
  backend worker spends 219-235 ms on Celeste's 22 draws: about 70 ms waiting on fences (every
  batch waits synchronously), 73-80 ms of CPU preparation, 31-33 ms of CPU depth tiling (D32 and
  S8 are not tiled on the GPU) and 24-27 ms of mirror refresh. GnmCompositor costs another
  118-160 ms (up to 350 ms in other runs) drawing into buffers that are not flipped while the
  title is foreground; about 120-150 ms is guest and transport time outside the backend.
- **The contract that costs it.** Chapter 09 publishes every attachment to guest RAM before each
  label, EOP and flip and re-validates inputs by byte comparison (READ,
  `docs/architecture/09-graphics.md`, publication rules; `graphics/protocol/SPEC.md`). S33 showed
  that removing publication alone does not reach 33 ms: preparation, freshness checks, serial
  waits and tiling are separate floors (`docs/research/s33-gpu-resident.md`, Floors, Verdict).
- **Unified memory is already used, but synchronously.** Guest RAM is imported into Vulkan without
  copies on Apple Silicon (`VK_EXT_external_memory_host` in 256 MiB windows, 4 KiB views for
  fragmented guest addresses; `docs/research/t5-host-import.md`), and most tiling runs on the GPU.
  The remaining cost is the synchronous model, CPU preparation and the work that still falls back
  to the CPU, not copying.
- **What platforms guarantee.** Vulkan and MoltenVK guarantee host visibility of device writes to
  imported coherent memory after a device-to-host dependency and observed completion. They do not
  document a GPU-written word as a safe completion signal for a CPU that polls it concurrently.
  Apple's shared storage requires changes to complete before the other processor accesses them.
- **The translator can see CPU writes.** x86jit tracks guest stores per page (code, watch and dirty
  bitmaps), and XI is already the kernel-translator interface. Complete writer coverage (kernel
  writes, aliases, other processes, DMA) is not established yet.
- **Reference only.** unemups4 renders Celeste at 35-40 fps with GPU-resident resources and
  asynchronous submission (owner fact, S33 note). This decision neither depends on its code nor
  adopts its per-title policies.

## Decision

1. **Execution is asynchronous and ordered, PS4-like.** The CPU command processor decodes, checks
   MAP authority, records work and submits it with a completion ticket; it does not wait for each
   batch. Draws, transfers, conversions and publication operations are encoded in submission order
   with explicit Vulkan memory dependencies. A completion service observes fences or timelines,
   checks fault status, delivers labels, interrupts and SUBMIT_COMPLETE, and retires resources.
2. **Labels stay faithful; two paths.** On the documented path the completion service release-
   stores each label after the GPU work and its eager outputs are complete. An Apple-only direct
   path, where the GPU writes the label itself after its payload, may be enabled only after a
   startup and test qualification of live visibility, payload-before-label ordering and aligned
   32/64-bit atomicity under concurrent CPU polling. Labels, EOP, interrupts, flips, WAIT
   semantics and fault prefixes keep their meaning on both paths; nothing is fabricated or skipped.
3. **Attachments stay resident in GPU memory.** Colour, depth, stencil and HTILE live in versioned
   native images across draws and submits. They are converted to GCN layout in guest RAM on the
   GPU, and only when a consumer needs bytes: a CPU read that the design can intercept, a buffer or
   software-sampler consumer, a byte capture, or verify mode. Labels, query results, readback
   destinations and general buffer outputs remain eager.
4. **First stage accepts stale CPU reads of attachments.** Until access guards exist (decision 6),
   a guest CPU read of an attachment's guest RAM may see older bytes. This is the main thing given
   up; verify mode (decision 8) detects it generically. Access guards that materialize before a
   CPU read are a later step, taken when a title needs them or verify mode finds a reader.
5. **CPU writes are tracked, not compared.** Reusable GPU inputs (textures, heaps) are invalidated
   by dirty generations reported through XI from x86jit's store tracking and from kernel writers,
   instead of per-draw byte comparison. Where tracking coverage is incomplete, the faithful refresh
   remains.
6. **Scanout comes from GPU images.** A flip presents the completed native image of the registered
   buffer. CPU-drawn surfaces keep RAM scanout. Port selection, timing, blanking, label rotation
   and FLIP_DONE are unchanged.
7. **Contexts run concurrently.** Bounded context lanes with their own execution resources, one
   Vulkan queue first, one event publisher and a display scheduler, as in the op-1y2.5 design;
   the guest driver allows concurrent outstanding transfers.
8. **Generic modes only.** Three global modes: faithful (today's contract, the correctness
   reference), resident (this ADR) and verify (runs both paths from identical inputs, compares,
   publishes the faithful result). Title IDs, executable names and per-game policies are
   forbidden (S11 rules).
9. **Order of work by payoff.** (a) persistent context heaps, descriptor pooling and wider
   preparation caching; (b) D32/S8 and HTILE on the GPU; (c) concurrent transport, tickets,
   asynchronous submission and the completion service; (d) GPU-side CP writes and dependency-based
   WAITs; (e) resident attachments and direct scanout; (f) dirty generations instead of compares;
   then the full-screen shader cost and the compositor (op-1y2.14). Each step is measured on
   paired live Mac runs (at least six per arm, same image) with correctness checks.
10. **The protocol is versioned.** The GPU protocol gains a negotiated v2 for tickets, dirty
    epochs and materialization requests; v1 keeps the faithful behaviour. XI stays the only
    kernel-translator interface.

## Consequences

- The host worker stops blocking on fences; CPU preparation, tiling and refresh leave the common
  path step by step. Expected first combined result (ASSUMED, from the measurements): 185-264 ms
  per frame, 3.8-5.4 fps. 60 fps further needs title CPU preparation of a few milliseconds, GPU
  work well under 16.7 ms (S33 measured 64 ms of batch GPU work in an older replay, 37.6 ms of it
  one full-screen draw), much smaller guest and transport gaps and a fix for the compositor's
  hidden drawing. This ADR removes the architectural floor; it does not promise the number.
- Chapter 09's publication rules and SPEC.md change with each implemented step (dated
  amendments). The faithful path stays as the reference and the fallback.
- New machinery: tickets and ownership until completion, a completion service, image versions,
  dirty epochs, a materialization path and verify mode. Each needs race, fault and teardown tests.

### What is given up

- A continuously current, byte-exact image of attachments in guest RAM; until access guards
  exist, a guest CPU read of an attachment may see stale bytes.
- Per-draw discovery of racing CPU writes by byte comparison.
- Identical timing of unsynchronized observations before a release.
- On the direct-label path only: the documented Vulkan visibility guarantee, replaced by a
  qualified platform assumption.

## Re-evaluation

- Verify mode finds a stale CPU observation, a missed writer, a wrong resource version or a
  completion-order mismatch that matters to a title: add access guards or narrow residency
  generically; never a per-title exception.
- The direct-label qualification fails on a macOS or MoltenVK update: fall back to the documented
  path.
- Tracking, materialization or version retention consume the savings.
- Title and compositor GPU work stays above the frame budget after the host floors are gone: the
  next decision concerns shader translation or a native Metal backend (the M5.6 question).

## Amendments

**Amendment 2026-11-12 (guest early return, op-1y2.15.12):** decision 1 now also applies in the
guest kernel. A GC submit or an ordinary flip returns to the title once the kernel's
per-context FIFO owns it. A guest worker then executes it in order over the unchanged v1 wire
transport (C0, synchronous per request). The title's next frame no longer waits for the backend.
That was the largest single gain measured: 4.43 to 8.51 fps on the same backend.

This does not replace the host-side completion service or the v2 tickets of decision 10. Those
remain the path to overlapping GPU execution with host preparation. Details: chapter 09
amendment 2026-11-12 and `docs/research/t8-early-return.md`.

**Amendment 2026-11-14 (GPU-owned surfaces with trap-driven materialization, owner decision):**
the faithful model is too expensive as the default ("model faithful jest zbyt kosztowny, może za
20 lat jak jeszcze sprzęt przyspieszy", owner, 2026-11-14). On the Mac it costs ~12-15 ms of GPU
time per Celeste frame for detile, tile, HTILE expand, publication, readbacks and re-uploads that
no CPU consumer needs (MEASURED with per-operation GPU timestamps, chapter 09 amendments
2026-11-14). The target default becomes resident mode (decision 2) with guards instead of
eager publication:

- Decision 5 is implemented through ADR-020: CPU writes are trapped by the carried QEMU HVF
  tracker and recorded in the backend's per-granule version ledger, not reported through XI.
- Decision 4's access guards are taken now, not later: pages whose current content is held only
  by a GPU image are read-protected through the same tracker. A guest CPU read (or a non-GPU
  consumer) traps and the backend materializes the GCN bytes on demand before the read
  continues. The accepted stale-read risk of decision 4 then closes.
- Decision 6 stays: a flip presents the native image.
- Faithful mode remains as the verify and fallback path (decision 8). Resident with guards becomes
  the default only after a check mode that compares it with faithful passes on Celeste and on
  the first 3D title (S35, Little Nightmares).

- **Amendment 2026-12-04 (op-49p.4):** Linux udmabuf/dma-buf imports of guest RAM are permitted on
  integrated AMD GPUs under RADV, only under chapter 09's cached-coherent memory rule and its mandatory
  alias probe. This changes the backing mechanism, not publication, observed completion or the CPU
  release-store policy. The Apple-only direct GPU-label path stays Apple-only. A pass on one APU admits
  neither discrete GPUs nor other drivers. `OPGPU_HOST_IMPORT=off` remains the global copy-path control.
- **Amendment 2026-12-08 (accepted numeric gap, owner decision, op-1y2.22):** blending into a
  narrow float colour target (16-bit or 11/10-bit float formats) runs in the host's fixed-function
  blend unit, whose final float conversion Vulkan leaves undefined, while GCN truncates per
  `CB_COLORn_INFO.ROUND_MODE`. Such draws are admitted with a stored-value difference of at most one
  unit in the last place per channel; this is an accepted gap, not a faithful result. Unblended exports keep the exact shader-side truncation (chapter 09
  amendment 2026-12-08). Programmable blending would close the gap and is not planned.
  Widened the same day (owner decision 2026-12-08, review debt op-8g1): the one-ulp bound holds
  only when blend inputs, intermediates and the result are finite and normal. With
  `CB_COLORn_INFO.SIMPLE_FLOAT=0` GCN applies full IEEE rules to NaN, infinities and -0.0
  (AMD CIK 3D register reference); with `SIMPLE_FLOAT=1` a zero blend factor yields a zero term even
  for an infinite or NaN colour. The host blend unit defines neither, so for NaN, infinity, signed
  zero, subnormal values and overflow the stored value is unspecified within the accepted gap for
  both `SIMPLE_FLOAT` values.
- **Amendment 2026-12-09 (accepted sampling gap, owner decision, op-1y2.22):** a GCN sampler with
  anisotropic filtering (`MAX_ANISO_RATIO` > 0) also programs `ANISO_THRESHOLD` and `ANISO_BIAS`,
  which choose how many anisotropic taps the texture unit takes. Vulkan exposes only
  `maxAnisotropy`; host drivers derive their own threshold and bias (Mesa RADV: threshold =
  ratio/2, bias = ratio). Samplers whose threshold and bias differ from the host's derivation are
  admitted with `maxAnisotropy` equal to the guest ratio; the anisotropic tap selection, and so the
  filtered value on surfaces viewed at an angle, may differ from GCN. This is an accepted gap, not a
  faithful result. Ratios the host cannot express keep their named refusal. Extended the same
  day (owner decision, op-1y2.22): for an anisotropic sampler over a mip chain (BCn and plain
  formats alike) the host sampler chooses the mip level with its own LOD precision and rounding,
  not GCN's 4.8 fixed-point LOD with `floor(lod + 0.5)`. Near a level boundary the host may
  sample the neighbouring level, so whole texels can differ in bands at level boundaries. Level
  selection under anisotropic samplers is part of this accepted gap; the texel values of every
  level stay exact.
  Extended 2026-12-10 (owner decision, op-1y2.22): an anisotropic sampler used with an explicit
  level (`image_sample_l`, `_lz` and their compare forms) and on shaped views (cube, array and
  volume views, a nonzero `BASE_LEVEL`) is admitted on the host sampler with the same
  `maxAnisotropy`. No public source defines what the GCN texture unit does with anisotropy when
  the level is explicit; the host's filtering of the explicit level is part of this accepted gap.
  The level itself and the texel values stay exact.

- **Amendment 2026-12-10 (accepted sampling gap, owner decision, op-1y2.22): depth-compare samples
  of 16-bit depth cubes.** A compare sample (`image_sample_c*`) of a `Z_16` cube clamps the
  reference value to [0, 1] as GCN does for fixed-point depth (per Mesa radeonsi) and compares on
  the host. Filtered compares (PCF) near cube face edges, where GCN's face selection and filter
  footprint are undocumented, may differ from GCN. This is an accepted gap, not a faithful result;
  point compares away from face edges and the depth texels stay exact.

- **Amendment 2026-12-09 (accepted numeric gap, owner decision, op-1y2.22):** a GCN colour block
  encodes a linear export into an sRGB `COLOR_8_8_8_8` target (`CB_COLORn_INFO.NUMBER_TYPE` =
  `NUMBER_SRGB`) with an encoder whose rounding no public source documents, and Vulkan specifies the
  sRGB transfer function without a rounding or precision rule. Unblended draws into such targets are
  admitted with the host's sRGB encode; the stored R, G and B codes may differ from GCN by at most
  one code per channel for finite inputs in [0, 1], and alpha (linear) stays exact. This is an
  accepted gap, not a faithful result; the one-code bound follows the D3D 0.6 ULP tolerance and is not
  yet measured on a console. Blending into sRGB targets is not admitted by this amendment and keeps
  its named refusal.

- **Amendment 2026-12-09 (accepted gap, owner decision, op-1y2.22): reads of killed quads (W3).**
  After a pixel-shader kill branch (`s_cbranch_scc*` on the SCC of a per-lane mask), the host runs
  the surviving side in every invocation, while GCN skips a wave whose lanes are all killed. A lane
  of a quad whose four lanes are all killed may therefore run vector memory reads (image
  sample/load/gather, buffer and typed-buffer loads) and fault-checked ALU operations
  (`v_div_scale_f32`) that the hardware would not run. Stores, atomics, LDS, FLAT and exports stay
  fail-closed: the proof still requires EXEC 0 for such a lane at each of them, so a value read in
  that lane cannot reach memory or the colour/depth output. Accepted: if such a read or operation
  raises a host fault (`ImageQuad`, `ImageDescriptor`, `ImageLod`, `Memory`, `Resource`, `Format`,
  `DivScale`), the draw is reported as failed by name although the hardware would have completed
  it; a fault in a lane the host runs as a helper invocation is not reported, and its result stays
  correct. Executor checks may also see such a lane: a read of a dirty resident page costs a
  publish and retry, and a refused descriptor form is a named skip. The result is never silently
  wrong.
  Clarified 2026-12-10 (review of the S35 undefined-register rule): in such a lane, a VGPR the
  launch leaves undefined may hold 0 on the host where GCN holds leftover data; the same proof
  shows the value never reaches a live lane, memory or an output.

- **Amendment 2026-12-09 (accepted numeric gap, owner decision, op-1y2.22): pixel-shader position
  Z and W.** `POS_Z_FLOAT` is read from the host's `FragCoord.z` and `POS_W_FLOAT` (the
  perspective-interpolated clip W, per Mesa radeonsi/RADV) from `1 / FragCoord.w`. The quantity,
  the location (pixel centre), the viewport depth transform and the absence of depth bias are
  exact; draws where any of them could differ (polygon offset, GL clip space, an inexact host depth
  scale, a possible ZMIN/ZMAX clamp, POS_W without a perspective group) are refused by name. The
  last-bit precision of the interpolation, and of the reciprocal for W, is implementation-defined
  in Vulkan and undocumented for GCN, as for the host-interpolated attributes. Measured on
  MoltenVK: at most 4.5e-8 absolute in Z and 2.6e-7 relative in W (1 to 2 ulp) on a perspective
  triangle. This is an accepted gap, not a faithful result.

- **Amendment 2026-12-09 (accepted numeric gap, owner decision, op-1y2.22): pixel-shader depth
  export into 16-bit depth.** A pixel shader that exports depth (`exp mrtz`, Z export enabled in
  `DB_SHADER_CONTROL`) into a `Z_16` depth target has its float depth converted to UNORM16 by the
  GCN depth block, whose rounding no public source documents. Such draws are admitted with the
  host's `FragDepth` and depth-replacing write, the `ZMIN`/`ZMAX` clamp applied as the hardware
  does, and the host's float-to-UNORM16 conversion; the stored depth code may differ from GCN by at
  most one UNORM16 code per pixel for finite depths in [0, 1]. The depth comparison against such
  values inherits the same bound. The admitted subset is a single depth export on every path, the
  `32_R` export format and late Z (`Z_ORDER` `LATE_Z`, or `EARLY_Z_THEN_LATE_Z`, which the depth block
  runs late when the shader exports depth, as Mesa radeonsi programs it); other export formats, early-Z with a shader depth, stencil or
  sample-mask exports and partial depth exports stay refused by name. This is an accepted gap, not
  a faithful result; exports into `Z_32_FLOAT` targets are exact and outside this gap.

## Sources

- `docs/architecture/09-graphics.md` (publication rules, host import, S33 decision).
- `graphics/protocol/SPEC.md`.
- `docs/research/s33-gpu-resident.md`, `docs/research/t5-frame-cost.md`,
  `docs/research/t5-host-import.md`, `docs/research/s32-translator-memory.md`,
  `docs/research/s32-m9a-celeste-arm64.md`.
- ADR-010, ADR-011, ADR-018; beads op-1y2.5, op-1y2.14, op-xe1.28.
- Private designs (2026-11-10): `s32/op-1y2.5-concurrency-design-2026-11-10.md`,
  `s32/adr019-gpu-resident-design-2026-11-10.md`, `s32/adr019-unified-memory-design-2026-11-10.md`
  under `/Volumes/Dane/orbkit-dev/private`.
