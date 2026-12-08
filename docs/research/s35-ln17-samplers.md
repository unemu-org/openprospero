# S35 ln17 descriptor admission and GS budget integration

2026-12-08. Base `36308f43`, worktree `s35-ln17fix`, branch `fix/s35-ln17`.
No title code, shader bytes, or disassembly is included in this note or its tests.

## GS budget failure

`git diff port/s35-esgs -- graphics/runtime/src/gs.rs` shows only the two unrelated
`ExecutionProfile` fields `lds` and `images`. Primitive arithmetic, u64 multiplication,
empty handling, and the ordering before shader/index reads and allocations match
`port/s35-esgs` (`6f0cef9e`). The divergence is in
`graphics/drawstate/src/state.rs`: main's `851f2367` normalizes packet
`NUM_INSTANCES` with `.max(1)`; the source branch preserves packet zero.

This normalization is correct. The public AMD [SI programming guide, section
2.5.14](https://www.x.org/docs/AMD/old/si_programming_guide_v2.pdf) and
[CIK register reference, VGT_NUM_INSTANCES, page 29](https://www.x.org/docs/AMD/old/CIK_3D_registers_v2.pdf)
define zero as one instance. The handoff's empty rule applies to an effective
instance count, not a raw zero packet. Consequently `(points=u32::MAX,
NUM_INSTANCES=0)` must exceed the primitive budget on main.

Production draw code is unchanged. The test now checks that packet zero yields
one triangle, expects the budget refusal for the huge zero-packet draw, and
separately supplies an effective zero count directly to the GS frontend with all
shader/index memory unmapped. That direct call still returns `skipped_empty_draw`.
The existing complete-plus-incomplete primitive, exact-budget and before-read
assertions remain.

## Evidence and count scope

Board access attempted with `ssh -o BatchMode=yes bc250`; the sandbox returned
`connect to host 192.168.2.2 port 22: Operation not permitted`. There were no board
writes. A local read-only copy was available at
`/Volumes/Dane/orbkit-dev/private/s35/ln17-work/gpu-requirements.json`; it and the
available `draw-frame.opgpdump` were copied to `/private/tmp/op-s37/ln17/`.
The complete backend log and IB directory were unavailable here.

The inventory explicitly counts static ingress occurrences, without simulated
memory writes. They are not live refused-draw counts. Its broad sampler count is
52, whereas the requested log count is 53; packed-format count is 390 rather than
24, and sRGB count is 6 rather than 4. These counts must not be interchanged.
The external `refusals.json` retains all matching inventory entries.

## The sampler refusals are spurious requirements

All 51 reserved-ratio occurrences and all 52 broad-control occurrences in the
available inventory have stage `Cs`. The complete Cs MIMG instruction catalogue
contains 104 `image_store` occurrences and one `image_load_mip`, with **no** sample,
gather or get-LOD operation. Every Ps S# profile is admitted already (14,194
occurrences). A separate Vs sampler refusal is also present in the inventory.

The collector tested only opcodes 0..5 as sampler-less. It therefore decoded
unused `SSAMP` bits of stores, atomics and `image_get_resinfo` as an S# reference,
reading unrelated SGPR words and inventing sampler requirements. The public
[CI ISA](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/sea-islands-instruction-set-architecture_0.pdf),
sections 8.2.2 and 8.2.6 and table 12.12, distinguish these operations: stores and
loads consume T# and no S#; resource-info queries also consume no sampler.

The inventory now resolves S# only for sample, gather and get-LOD opcodes.
A regression exercises every decoded MIMG opcode with invalid unused sampler
words, checking that only sampler-consuming instructions record an S# profile.
This fixes classification; it does not relax real sampler admission.

These are the exact *misinterpreted* ratio profiles saved in the old inventory;
none describes a consumed compute sampler. Filters are `[XY_MAG,XY_MIN,Z,MIP]`;
LOD ranges and biases are encoded integers, before fixed-point conversion.

| Ratio | Filters | Clamp XYZ | Compare | Unnormalized | LOD range | Bias | Border type/pointer | Count |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 6 | 0,0,0,0 | 0,0,6 | 6 | true | 64,2560 | 0 | 2,3886 | 1 |
| 7 | 0,0,0,0 | 0,0,0 | 6 | true | 64,2560 | 0 | 2,3886 | 1 |
| 7 | 3,3,0,0 | 0,0,0 | 0 | true | 64,3584 | 1023 | 2,4012 | 1 |
| 7 | 1,0,0,0 | 0,0,4 | 6 | false | 64,3072 | 127 | 3,4012 | 48 |

The five broad-control profiles have ratios 0,0,1,2,2 and counts 1,1,1,1,48.
The historical JSON omits raw words and the threshold, bias, truncation, degamma
and reduction fields, so their exact values cannot be reconstructed. In particular,
a broad refusal is not evidence that FILTER_MODE was nonzero. Future S# entries
now retain all four raw words and explicitly decode ANISO_THRESHOLD,
MC_COORD_TRUNC, FORCE_DEGAMMA, ANISO_BIAS, TRUNC_COORD, FILTER_MODE, PERF_MIP,
PERF_Z and LOD_BIAS_SEC; a test checks each value even when admission fails.

Genuine sampler controls keep named refusals. The former combined refusal is
split into MC_COORD_TRUNC, FORCE_DEGAMMA, TRUNC_COORD, min/max FILTER_MODE,
reserved FILTER_MODE, and reserved word-0 bit 31. The CI field positions come
from table 8.12 and Mesa gfx7 register fields. Values 5..7 of an active ratio are
not assigned a guessed 16x clamp. FILTER_MODE 1/2 denotes min/max; Vulkan's
[EXT_sampler_filter_minmax](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_sampler_filter_minmax.html)
provides a potential native implementation with device/format checks, but this
inventory supplies no consumed LN sampler requiring it. Reduction remains a named
refusal; no extension support is claimed or enabled by this change.

## BASE_LEVEL on a 1D tile slot

The 84 occurrences are 42 descriptors, each counted twice: DATA_FORMAT=12
(RGBA16), NUM_FORMAT=7 (FLOAT), TYPE=13 (2D array), 128x128, DEPTH+1=6,
PITCH+1=128, TILING_INDEX=13, POW2_PAD=1, MIN_LOD=0, identity DST_SEL, flags zero,
BASE_LEVEL=LAST_LEVEL=m for m=1..7 and BASE_ARRAY=LAST_ARRAY=k for k=0..5.

A blind deletion of `BaseLevelTiling` would be incorrect: Mesa's
`ac_tile_mode_index(first_level)` selects the view's base mip slot, while the
address calculation needs the original level-zero slot. A 2D origin can degrade
to the same 1D slot but have different preceding padding and offsets.

The resolver now admits the view only after checking every compatible supported
non-PRT 2D thin origin in the table. Origins with a different level-zero pitch or
a different BASE_LEVEL slot cannot describe this T#. Every remaining origin must
have exactly the all-1D chain's visible mip offsets, layouts, sizes and slice counts,
and its base alignment must be satisfied. Otherwise `BaseLevelTiling` remains.
Thus no unknown original slot is chosen. The authored 128x128 RGBA16F six-slice
case agrees for all 42 views; a short-height counterexample with different original
macro offsets remains refused. Tests also cover all 27 existing shaped views,
including the three formerly refused 1D base-level cases.

The sampled resource resolver is changed. The compute image unit's independent
`compute image nonzero BASE_LEVEL` refusal and its launch/address validity checks
are unchanged; clearing all LN cube mips still needs that separate work.

## Image formats actually present

Every matching packed-format entry is DATA_FORMAT=6, NUM_FORMAT=7: unsigned
packed 10_11_11 FLOAT (X=11 low bits, Y=11, Z=10 high bits). All are TYPE=9,
TILING_INDEX=14, BASE/LAST_LEVEL=0, one slice, MIN_LOD=0, flags zero,
POW2_PAD=0, DST_SEL=[4,5,6,1]. Unique width/height/pitch triples:

| Width | Height | Pitch |
| --- | --- | --- |
| 15 | 17 | 128 |
| 30 | 17 | 128 |
| 30 | 34 | 128 |
| 60 | 34 | 128 |
| 60 | 68 | 128 |
| 120 | 68 | 128 |
| 120 | 135 | 128 |
| 240 | 135 | 256 |
| 240 | 270 | 256 |
| 480 | 270 | 512 |
| 960 | 540 | 1024 |

The sRGB entries are DATA_FORMAT=10, NUM_FORMAT=9, TYPE=9, identity mip/slice
ranges 0..0, MIN_LOD=0, flags zero, POW2_PAD=0, DST_SEL=[6,5,4,7]:
129x129/pitch136/tile13 (four static occurrences), and
1920x1080/pitch1920/tile14 (two).

CI ISA table 8.13 defines these format codes. The native mappings are
`B10G11R11_UFLOAT_PACK32` and `R8G8B8A8_SRGB` respectively. The
[Khronos format definitions](https://docs.vulkan.org/spec/latest/chapters/formats.html)
place the 11-bit R and G channels in bits 0..10 and 11..21, and the 10-bit B in
22..31; sRGB conversion affects RGB while alpha remains linear UNORM.
The existing descriptor selectors apply after that decode, including LN's BGR
selection. No CPU gamma conversion or packed-float approximation is introduced.

Both pairs use the existing host-decoded route, with unchanged tiled bytes
uploaded to the native format. Device format/filter support is required before
planning/upload. There is no software fallback. R128 host formats, unsupported
operations (including host-format loads/comparison/queries), mixed filters,
unsupported borders and other existing route limits retain their named refusals.
Other packed data/number pairs are not newly admitted.

## Validation and practical limits

Commands run in crate directories with `RUSTC_WRAPPER=`,
`RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`CARGO_TARGET_DIR=/private/tmp/op-s37/ln17fix-target` and
`CC=CXX=CC_FOR_BUILD=CXX_FOR_BUILD=/usr/bin/false`. Detailed results and the
before/after Celeste SPIR-V/key comparison are in the external handoff
`/private/tmp/op-s37/S35-LN17-FIX-HANDOFF.md`.

No faithful LN replay, pixel result, or performance measurement is claimed.
The available single draw capture does not recover the complete descriptor
catalogue; its offline inventory produced no T#/S# entries. The old full-run JSON
and authored regressions supply the descriptor evidence above. No architecture
or ADR file was edited; this note proposes no architectural change.
