# S35 batch 7: compute storage images (IMAGE_LOAD/IMAGE_STORE)

2026-12-08. Target implementation on `port/s35-storage-images`, based on
`port/s35-compute-launch` (batch 6, HEAD `99be5187`). No architecture or ADR files
changed. No commits, merges, pushes, VMs, private captures, or Sony bytes.

Graphics-queue compute dispatches now execute the sampler-less MIMG forms
`image_load`, `image_load_mip`, `image_store` and `image_store_mip` on the batch 6
CPU wave interpreter. The interpreter already models MIMG per lane through its
`Images` trait; the runtime now supplies that texture unit for compute
(`graphics/runtime/src/compute_images.rs`). Every byte goes through the batch 6
dispatch transaction, so MAP translation, GPU_READ/GPU_WRITE checks, store
forwarding by physical backing byte, the I/O and dirty budgets and the
all-or-nothing commit/undo are the buffer path's. Graphics (PS) image stores stay
refused by the existing recompiler admission; they do not share this path.

Evidence: Little Nightmares ln12 (`LN-LN12-2026-12-08.md`, private notes) faults
three `ShaderClear` dispatches at `compute image_store at dword 26`: an RGBA8
UNORM 1x1 TYPE 9 view, an RGBA16 FLOAT 128x128 TYPE 13 view of six slices
(tiling 13), and the same kind of view restricted to slice 5. All three shapes
are now authored tests (below), not captured bytes.

## Independent derivation and provenance

The batch definition came from `/private/tmp/op-s37/S35-UNEMUPS4-COVERAGE.md`
("Images, descriptors and sampling"). No unemups4 source was opened for this
implementation and none is a build or test dependency; its pointer for partial
DMASK stores (`recompile.rs:13703`) was not used. Semantics come from:

- AMD Sea Islands ISA (2013), `oracles/amd/ci-isa.pdf`
  (SHA-256 `a62ed1c0c1fb3f3215ed6cf45218c70d4caf059398906f645d6a366a70abde98`):
  - 8.2.1 table 8.7: DMASK selects consecutive data VGPRs; for writes "missing
    components get 0"; DMASK 0 forces an invalid format. UNRM "must be set to 1
    for image stores". GLC/SLC are L1/L2 cache policy only. TFE/LWE.
  - 8.2.2 table 8.8: no-sampler address VGPRs are unsigned integers: 1D `x`,
    2D `x y`, 2D array `x y slice`, `_mip` appends the mip id.
  - 8.2.4 "Reads": the element expands to canonical RGBA, filling 0 or 1 for
    missing components, then DMASK selects. "Writes": a whole element is
    written; missing components are zero; extra components are ignored.
  - 8.2.5 table 8.11: T# fields; R128 describes only 1D/2D; with DA=0 a layered
    view receives index 0; indices sent for non-layered views are ignored.
  - 12.12: opcode numbers (load 0, load_mip 1, pck 2..5, store 8, store_mip 9,
    store_pck 10/11, get_resinfo 14, atomics 15+, sample 32+).
- Mesa `~/src/orbis-ports/mesa-ps4` at `fbae286fd75643f0ee99bfcd7d102f675cfd6996`,
  read only:
  - `src/amd/common/ac_descriptors.c` `ac_build_gfx6_texture_descriptor`: on
    GFX6-8, `DEPTH = depth - 1`, `BASE_ARRAY = first_layer`,
    `LAST_ARRAY = last_layer`. RADV (`radv_image_view.c`) gives storage views the
    view's first/last layer and minified mip-0 sizes, with view-relative shader
    layers: the hardware adds BASE_ARRAY.
  - `src/amd/vulkan/radv_formats.c` `radv_is_storage_image_format_supported`:
    storage formats include 8_8_8_8 views with a component swizzle (B8G8R8A8),
    10_11_11 and the unpacked 8/16/32-bit formats with UNORM/SNORM/UINT/SINT/FLOAT.
  - `src/amd/common/ac_formats.c:339`: PIPE_FORMAT_R11G11B10_FLOAT is
    IMG_DATA_FORMAT_10_11_11 (R in bits 0-10). `src/util/format_r11g11b10f.h`:
    the GL_EXT_packed_float conversion rules.
  - `radv_physical_device.c:1295` exposes `robustImageAccess` on all generations
    without shader-side image bounds code (`ac_nir_lower_image_tex`,
    `ac_nir_lower_tex_coords` only fix sampled coordinates).
- LLVM 23.1.2 `llvm-mc -arch=amdgcn -mcpu=gfx701 -show-encoding`: every authored
  MIMG/MUBUF/SOP encoding in the tests (`encodings_match_llvm_gfx701`).
- Texel addressing: the AddrLib-checked `opgpu-surface`/`opgpu-tiling` layouts
  (mip chains, 2D-array slices with bank rotation, tile splits).

## Contract

Admission (static, `compute.rs::admit`), per reachable MIMG instruction:

- Admitted: `image_load`, `image_load_mip`, `image_store`, `image_store_mip`.
- Refused by name: sampling/gather/get_lod ("compute image sampling is
  unsupported"), atomics, and every other form (get_resinfo, `_pck`).
- TFE/LWE and DMASK 0 refuse. T# SGPRs (4 with R128, else 8), the minimum 1D address span and
  the DMASK data span are allocation-checked and feed the batch 6
  must-initialization gate (stores read their data VGPRs, loads define them).
  The gate also records whether the extra register of table 8.8's 2D span is
  definitely initialized before the instruction. On every image request, the
  image unit requires that proof for an executed TYPE 9/13 T#, before bounds
  handling or memory access. TYPE 8 consumes one fewer register, including with
  DA or `_mip`, so it does not require the extra register. The interpreter checks
  the descriptor-dependent allocation. This handles shader-written descriptors
  and changing T# values at the same instruction without guessing launch values.

Descriptor admission (run time, cached per T# value and R128 for the dispatch, at
most 64 distinct values):

- TYPE 8 (1D), 9 (2D), 13 (2D array). TYPE 12 (1D array: the interpreter's
  address span does not match table 8.8 for it), 10 (3D), 11 (cube), 14/15 (MSAA)
  refuse by name (batch 5).
- R128: 1D/2D only, WIDTH must already be the AddrLib pitch (the sampled path's
  rule); the upper words then mean one slice.
- Same field refusals as the sampled path: INTERLACED/ATC, LOD_HDW_CNT_EN,
  nonzero BASE_LEVEL, LAST_LEVEL beyond the chain, reserved DST_SEL, WIDTH >
  PITCH, 40-bit range. Additionally BASE_ARRAY <= LAST_ARRAY < DEPTH.
- Formats: unpacked 8/16/32-bit 1, 2 and 4 component data formats with the
  sampled path's NUM_FORMAT table, plus 10_11_11 FLOAT. 96-bit, packed
  (10_11_11 non-float, 11_11_10, 10_10_10_2, 2_10_10_10, 5_6_5, ...),
  compressed and sRGB formats refuse by name. Stores additionally need a writable
  NUM_FORMAT (UNORM, SNORM, UINT, SINT, FLOAT); USCALED/SSCALED/SNORM_OGL refuse.
- Unlike the recompiler's sampled path, split micro tiles are admitted: the CPU
  codec uses the tiling crate's per-element offset, whose split arm is checked
  against AddrLib (`tiling/tests/addrlib.rs`); the refusal there is a GPU address
  plan limitation.

Execution per active lane:

- Coordinates are unsigned. x/y beyond the mip's `(size >> mip).max(1)`, a mip
  beyond LAST_LEVEL, or `BASE_ARRAY + slice > LAST_ARRAY` is out of range. With
  DA=0 a TYPE 13 view uses relative slice 0; DA=1 on a 1D/2D view ignores the slice.
- Loads read one element through the transaction (seeing earlier stores of the
  same dispatch), convert with the interpreter's `to_reg` (the sampled path's
  conversion), fill missing components with 0 / alpha 1 (integer 1 or 1.0f),
  apply DST_SEL (0, 1, X..W). Out of range returns zero in every component,
  matching the existing software `image_load`.
- Stores expand DMASK into RGBA with zero for unselected components, route each
  stored component through DST_SEL (memory component j takes the one shader
  component whose selector is 4+j), convert with the interpreter's typed-buffer
  `from_reg` (nearest even, saturating UNORM/SNORM, masking UINT/SINT, f16 RTNE)
  or the packed-float rule, and stage the element bytes in the transaction. Out of
  range stores are dropped. A DST_SEL that is not a permutation of the stored
  components refuses ("store DST_SEL is not a permutation").
- GLC/SLC have no effect: waves are serialized and every later access already
  observes earlier stores, which is at least as coherent as either policy.
- UNRM is not checked: no-sampler addresses are integers regardless (8.2.2).

ASSUMED (no console measurement; each is named in code comments):

1. Out-of-range image stores are dropped and loads read zero. Basis: D3D/Vulkan
   robustness as RADV exposes it for GFX7 with no shader bounds code; the
   load side matches the existing reviewed software `image_load`.
2. BASE_ARRAY is added to the shader's slice; LAST_ARRAY bounds it. Basis: Mesa
   descriptor fields and view-relative Vulkan layers.
3. Stores route components through the inverse of a permutation DST_SEL. Basis:
   RADV advertises storage for swizzled 8_8_8_8 views without shader fixups.
   Identity DST_SEL (the ln12 case) does not depend on this.
4. 10_11_11 FLOAT conversion follows GL_EXT_packed_float with ties-to-even (Mesa
   util). Unsupported elsewhere in the runtime; only compute admits it.
5. Image UINT/SINT stores mask like typed buffer stores (shared `from_reg`).

## Coherence

Batch 6 already drains preceding draws (including deferred faults) and
materializes resident attachments before a dispatch reads anything, and commits
through ordinary `Backing::write`, which bumps backing generations. Image access
adds no new channel: a following draw observes the committed bytes through the
same generation-checked texture snapshot path that observes WRITE_DATA and DMA.
The host Vulkan test `compute_image_store_is_sampled_by_the_following_draw`
(draws.rs) checks draw -> compute IMAGE_STORE -> same draw again in Faithful and
Resident modes: the second draw samples the compute bytes. Resident colour stays
GPU-owned until a host-read boundary, so the test reads it after an explicit
`host_read_alias` flush (without it the RAM shows the first draw's pixels in
Resident mode; the same holds for a WRITE_DATA between the draws, i.e. this is
residency by design, not a compute path).

## Validation

Authored CPU tests, `graphics/runtime/tests/compute_images.rs` (20), plus a unit
test of the packed-float codec and one host Vulkan test in `tests/draws.rs`:

- Round trips (store dispatch, then load dispatch into a buffer) for RGBA8
  UNORM/SNORM/UINT, RGBA16 FLOAT/SINT, RG16F, R32F, R32UI, R16 UNORM, RGBA32F,
  R11G11B10F and RG8 UNORM, each on linear-aligned (8) and two tiled slots (13, 14),
  including missing-component defaults.
- Exact element bytes (hand-derived: RGBA8 rounding/saturation/NaN, f16 incl.
  -2 and +inf, packed 10_11_11, UINT32), placed through the tiling crate's bulk
  detiler, not the per-element offset the implementation uses.
- Partial DMASK (store 1001 zeroes G/B; load 0110 fills two VGPRs and leaves the
  rest), same-dispatch store/load forwarding, BGRA permutation stores/loads.
- Out-of-range x/y and mip for stores and loads (all four components zero), the
  guard page after the surface untouched.
- ln12 shapes: six-slice 128x128 RGBA16F TYPE 13 tiling 13 clear over 16x16
  groups with a scalar slice loop; slice-5-only view (relative slice 0 lands in
  slice 5, relative slice 1 dropped); 1x1 RGBA8 TYPE 9 with DA set.
- Layered load/store round trip through a BASE_ARRAY 1..3 view; store_mip/load_mip
  at level 1; R128 descriptor with implicit pitch.
- 1D load/store spans with DA, `_mip` and R128, including the last allocated
  VGPR. Undefined extra 2D coordinates still refuse with rollback; the proof
  precedes load-result writes and joins every CFG predecessor. Shader-written
  TYPE changes are observed on every iteration of the same image instruction.
- Named refusals with rollback: sampling, atomics, get_resinfo, `_pck`, DMASK 0,
  undefined T# SGPRs and data VGPRs, 1D array, cube, 3D, MSAA, packed, 96-bit,
  sRGB, USCALED store, non-permutation DST_SEL, BASE/LAST_ARRAY outside DEPTH,
  BASE_LEVEL, 40-bit range, read-only mapping, partially unmapped surface. Each
  checks that an earlier buffer store of the same dispatch, the image and the EOP
  label are unchanged and that the submit does not complete.
- Mutation controls run during development: ignoring BASE_ARRAY, keeping old
  bytes for unselected DMASK components, an identity store swizzle, a shifted G11
  field, swizzled out-of-range loads and ignoring the mip id each fail at least
  one test.

## Performance

CPU per lane and per texel: one MAP translation and one byte-map insertion per
stored byte. The ln12 six-slice clear (98,304 texel stores, 786,432 dirty bytes)
runs in well under 0.1 s in a release test build on the Mac (whole test including
verification 0.07 s; 1.95 s in a debug build). The batch 6 limits still apply:
1 MiB distinct dirty bytes bounds a dispatch to e.g. a 128x128x8 RGBA16F array
or a 512x512 RGBA8 image; larger clears fault with the named dirty-budget error.
No draw path code changed; draws without dispatches pay nothing.

## Proposed chapter 09 amendment (for the supervisor)

"Compute (S35 batch 7): sampler-less IMAGE_LOAD/STORE(_MIP) run in the CPU
dispatch interpreter for 1D, 2D and 2D-array T# views, through the dispatch
transaction. Out-of-range accesses drop stores and read zero; slices are
view-relative to BASE_ARRAY. Sampling, atomics, get_resinfo, packed/compressed
formats other than 10_11_11 FLOAT, 1D arrays, cubes and 3D remain named refusals."
