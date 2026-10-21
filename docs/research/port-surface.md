# Port from unemups4: surfaces (`graphics/surface`)

Fourth fragment of the GPU runtime port (`op-bmr.7`, ADR-008). Date: 2026-10-17. Branch `port/surface`
from `d3459f1`. Crate `opgpu-surface` in `graphics/surface` (Rust, BSD-2-Clause, no `unsafe`). It depends
on `opgpu-tiling`, `opgpu-drawstate` and `opgpu-pm4`.

Labels:

- **MEASURED**: run here (tests, AddrLib, captures);
- **READ**: read in the primary source;
- **ASSUMED**: a conclusion.

## Summary

**Surfaces ported: 920 lines of library and 16 review findings (12 fixed, 4 removed). Captures: 259
distinct surfaces, 259 resolved, 0 refused.**

- **What the crate does.** It turns the colour target (`CB_COLOR<n>_*`), the depth and stencil planes
  (`DB_*`) and the T# into `Resolved`:
  - the VA range;
  - the format in the form the hardware gives (without a host format);
  - `opgpu_tiling::Layout` for each mip level;
  - the metadata in use (CMASK fast clear, FMASK, HTILE).
  Everything else is a `Refusal` with a reason.
- **Mip chains match AddrLib byte for byte** (MEASURED):
  - 1191 chains, over 9000 levels;
  - on each level the following match: slot, pitch, height, layers, base alignment, size, offset;
  - including over 1000 levels degraded from 2D to 1D;
  - 92 chains (128-bit and BC3 on the rotated slots 27/28) are refused by `opgpu-tiling`, because it
    does not have this micro-tile order; AddrLib computes them.
  - This closes bead `op-bmr.12` (mip offsets and the 2D → 1D degradation). Closing it is left to the
    coordinator.
- **Descriptors built with the Mesa macros resolve to the AddrLib layouts** (MEASURED):
  - T# for each of the 1099 chains (without the 92 rotated 128-bit ones);
  - 250 colour targets and 84 depth targets.
  The words are built the way `ac_build_texture_descriptor` / `ac_set_mutable_tex_desc_fields` /
  `ac_init_cb_surface` / `ac_init_ds_surface` build them, from the header `amdgfxregs.h`.
- **Captures** (MEASURED, `tests/captures.rs`): all bound targets, depth, stencil and T# candidates from
  the user data of VS/PS.
  - Celeste: 9 distinct surfaces; LN `ln`: 133; LN `ln-rings`: 117.
  - All resolved, 0 refusals.
  - **0 bases with a non-zero pipe and bank swizzle** (bead `op-bmr.10` stays open, but it does not occur
    in these recordings).
  - 57 pairs of "render target, later sampled as a texture" under the same base agree on slot, pitch
    and element size. This is an independent test on real data.

## Origin and licence

- **Port source:** unemups4 at commit `677473512722cbbd675858418a4ca0a111344197`:
  - `crates/gnm/src/cache/tile.rs` (`TexelSize`, `Tiling`, `LayerLayout`, `SurfaceLayout`, tile sizes);
  - `crates/gnm/src/cache/format.rs`, `cache/mod.rs`;
  - `crates/gnm/src/vbuf.rs` (`TextureDesc::surface_layout`, `macro2d_params`, `layer_layout`);
  - `crates/gnm/src/exec.rs` (`render_target_key`, `texture_surface_layout`).
- **What was carried over:**
  - the set of element sizes (with fixes);
  - the BCn element as a 4x4 block addressed by blocks;
  - successive layers as an equal stride;
  - tests (`tests/from_unemups4.rs`, 6), where unemups4's numbers differ from AddrLib, with the AddrLib
    numbers and a comment.
- **What is new, from AddrLib and Mesa:**
  - the mip chain (`src/mip.rs`):
    - `Lib::ComputeMipLevel`, `SiLib::HwlComputeMipLevel`, `ElemLib::AdjustSurfaceInfo`,
      `Lib::PostComputeMipLevel`;
    - `EgBasedLib::ComputeSurfaceMipLevelTileMode`, `CiLib::HwlPostCheckTileIndex`,
      `CiLib::HwlSetupTileInfo` (128 bpp → non-displayable);
    - `EgBasedLib::ComputeSurfaceInfoLinear/MicroTiled/MacroTiled`,
      `SiLib::HwlGetPitchAlignmentLinear`, `HwlGetSizeAdjustmentLinear`,
      `HwlGetSizeAdjustmentMicroTiled`;
    - level offsets as in `ac_surface.c` `gfx6_compute_level`;
  - the element table (`src/format.rs`) checked against `ElemLib` through the oracle;
  - the DB configuration check against the slot;
  - the stencil plane;
  - refusals.
- **Licence:** the owner, the sole author of unemups4, licenses this code under BSD-2-Clause through this
  port; the coordinator records the decision.
- **AddrLib and Mesa:**
  - the code was not copied; the rules are described in our own words with the function names;
  - the oracle `oracle/mip_dump.cpp` is ours (BSD); it links AddrLib from a checkout by path and shares
    the objects with the tiling oracle (`~/src/orbkit-dev/obj/addrlib`);
  - the tile table words are the same as in `graphics/tiling` (with an AMD note in `src/table.rs` of that
    crate);
  - the result `tests/data/addrlib_mips.txt` holds numbers with a header naming the Mesa commit
    (`fbae286fd75`). It does not contain data from the register database: the T#/CB/DB words are values
    built with macros, not fragments of gfx7.json, so there is no MIT notice (ASSUMED; to be confirmed by
    the coordinator).

## Sources of truth

| Fact | Source |
|---|---|
| Size and block of the element for each `IMG_DATA_FORMAT` and `ColorFormat` | AddrLib `ElemLib` through `AddrComputeSurfaceInfo` with `format` (oracle, `F` lines) |
| Level: width `basePitch >> l`, height `>> l`, BCn level 0 to 4 px, then blocks; `pow2Pad` (Mesa: `levels > 1`) or level > 0 → powers of two | `Lib::ComputeMipLevel`, `SiLib::HwlComputeMipLevel`, `ElemLib::AdjustSurfaceInfo`, `Lib::PostComputeMipLevel`; `ac_surface.c:1782` |
| 2D → 1D degradation | `EgBasedLib::ComputeSurfaceMipLevelTileMode`; new slot: `CiLib::HwlPostCheckTileIndex`; 128 bpp is not display: `CiLib::HwlSetupTileInfo` |
| Alignments and padding | `EgBasedLib::ComputeSurfaceAlignments*`, `SiLib::HwlGet*` |
| Level offsets, all layers of a level together | Mesa `ac_surface.c` `gfx6_compute_level` |
| T# base = level 0; `TILING_INDEX` = slot of `BASE_LEVEL`; `PITCH` in pixels; `DEPTH` = `last_layer` (arrays, cube) or `depth - 1` (3D) | Mesa `ac_descriptors.c` (`ac_set_mutable_tex_desc_fields`, l. 656, 794; `ac_tile_mode_index`), radeonsi `si_state.c:3705`, radv `radv_image_view.c:162` |
| DB on GFX7 addresses by `DB_DEPTH_INFO` + `TILE_SPLIT`; Mesa leaves `DB_Z_INFO.TILE_MODE_INDEX` at 0 | `ac_descriptors.c` `ac_init_ds_surface`, the `gfx_level >= GFX7` branch |

## Review log

| # | Place in unemups4 | Finding | Action |
|---|---|---|---|
| 1 | `cache/tile.rs` `TexelSize::from_dfmt` | Cites gfx6.json. No `4_4`, `6_5_5`, `GB_GR`/`BG_RG` (then "no format") | **fixed**: full table, each entry checked against `ElemLib` (52 formats). `32_32_32`, 1-bit and `32_AS_*` are explicit refusals |
| 2 | `vbuf.rs` `surface_layout`: `TexelSize::from_dfmt(..).unwrap_or(Bpp32)` | An unknown format silently becomes 32-bit | **fixed**: `Refusal::Format` |
| 3 | `vbuf.rs` l. 966 ("the subset does not use mips"), `LayerLayout::Volume` | No mips: `BASE_LEVEL`/`LAST_LEVEL` skipped, volume depth fixed. A texture with mips had a wrong range and no levels | **fixed**: full AddrLib chain (volume halved per level, layers padded) |
| 4 | `cache/tile.rs` `thin1d_tiled_size` | Size of a 1D layer = whole micro-tiles. AddrLib pads the pitch until the layer is a multiple of 256 B (`HwlGetSizeAdjustmentMicroTiled`): 8x8 8-bit is 256 B, not 64 | **fixed** (test `a_volume_strides_its_slices_exactly_as_an_array_does`) |
| 5 | `ps4_core::tiling::linear_aligned_pitch*`, tests `linear_aligned_*` | Linear aligned pitch heuristics (`align(width, 64)`, "the descriptor's pitch wins", pitch 0 → heuristic) | **fixed**: AddrLib rules (alignment `max(8, 64/bytes)`, layer a multiple of `max(64, 256/bytes)` texels). A T#/CB pitch that differs from the rules is `Refusal::Pitch` |
| 6 | `vbuf.rs` `macro2d_params(..).map_or(Tiling::Thin1d, ..)`, `macro2d_pitch_or` | No macro parameters → silently 1D; no pitch → `align(width, macro width)` | **fixed**: refusal from `opgpu-tiling` or `Refusal::Pitch` |
| 7 | `ps4_core::tiling::macro2d_surface_params` (`base`), `Tiling::Macro2d` | The pipe/bank swizzle in the bits of the base was taken as zero | **fixed**: a base not aligned to `baseAlign` of level 0 is `Refusal::BaseSwizzle`. In the captures: 0 |
| 8 | `cache/tile.rs` `Compression::Off` (the only variant) | CMASK, FMASK and HTILE skipped | **fixed**: `Metadata` (fast clear, FMASK, HTILE) on each surface. No refusal: the layout is defined, but the bytes may not be the full content |
| 9 | `derive.rs` `derive_depth_surface` | DB tiling from `DB_Z_INFO.TILE_MODE_INDEX`, while `DB_DEPTH_INFO` and `TILE_SPLIT` were skipped. Mesa on GFX7 programs only these two (READ) | **fixed**: the slot from `TILE_MODE_INDEX` is used only when `ARRAY_MODE`, `PIPE_CONFIG`, `BANK_WIDTH/HEIGHT`, `MACRO_TILE_ASPECT`, `NUM_BANKS` and `TILE_SPLIT` agree; otherwise `Refusal::TileConfig(field)` |
| 10 | — (not in unemups4) | The stencil plane did not exist | **fixed**: `stencil_plane` (`DB_STENCIL_INFO`, `DB_STENCIL_WRITE_BASE`, the same check) |
| 11 | `cache/tile.rs`, `derive.rs` | MSAA not detected (`CB_COLOR_ATTRIB.NUM_SAMPLES`, `DB_Z_INFO.NUM_SAMPLES`, T# types `2D_MSAA*`) | **fixed**: `Refusal::Multisample` / `ImageType` |
| 12 | `vbuf.rs` `layer_layout().unwrap_or(LayerLayout::Single)` | An error in the layer shape silently gave one layer | **fixed**: the shape from `TYPE` and `DEPTH` (array, cube, volume) |
| 13 | `exec.rs` `render_target_key` (`Tiling::LinearGeneral`, `pitch: 0`) | A render target treated as linear in guest memory (host policy: the target lives on the host) | **removed** from the surface layer; the guest layout of the target is now resolved, and the decision belongs to the backend |
| 14 | `cache/tile.rs` `LayerLayout::Cube` (`host_layers = 8 * n`) | Host layer layout for `face_id = slice * 8 + face` | **removed** (host). The guest stores 6 faces per cube; from level 1 AddrLib pads the layers to 8 |
| 15 | `cache/format.rs` `sampled_texture_format`, `component_swizzle` | Mapping to host formats and swizzles | **removed** (backend); the format stays as gfx7 enum values with their names |
| 16 | `cache/mod.rs` (resource cache, dirty ranges, zero-copy import) | Backend policy | **removed** |

Count: 16 findings; fixed 1–12 (12); removed 13–16 (4).

### Findings from AddrLib and Mesa (new rules in the code)

- **Degradation at 128 bpp:** a level degraded from the display slot (10) with a 128-bit element goes to
  the 1D *thin* slot (13), not display (9). AddrLib forces non-displayable for 128 bpp (MEASURED: oracle;
  the first version gave 278 mismatches, all of this kind).
- **`pow2Pad` covers level 0:** Mesa sets it for every surface with mips, and the T# carries the
  `POW2_PAD` bit. Level 0 of such a surface is padded to powers of two (1920 → 2048).
- **`TILING_INDEX` belongs to `BASE_LEVEL`** (Mesa `ac_tile_mode_index(first_level)`). With
  `BASE_LEVEL > 0` and a 1D slot, level 0 could have been 2D, and its slot is not given: refusal
  `BaseLevelTiling` (ASSUMED: GNM behaves as Mesa does).
- **Number of layers from `DEPTH`:** it is `last_layer` for arrays and cube, and `depth - 1` for 3D
  (radeonsi, radv). The chain counts all layers from 0. The view (`BASE_ARRAY..LAST_ARRAY`) is given
  separately.
- **DB:** GNM programs `DB_DEPTH_INFO = 0x1d0c41`, Mesa for the same surface (2048×1152, slot 0) programs
  `0x1d0c40` (MEASURED). The difference is `ADDR5_SWIZZLE_MASK`, which the check does not compare.

## Second review (coordinator, `b2a1396`)

| # | Place | Finding | Action |
|---|---|---|---|
| S-1 | `tests/captures.rs` l. 95, `Report::by_base` | `cargo clippy --all-targets -- -D warnings` did not pass (`clippy::type_complexity`: `BTreeMap<u64, BTreeSet<(&str, u8, u32, u32, u32)>>`). The report said "clean", because clippy was run before the target/texture alias comparison was added and was not repeated after that change | **fixed**: a `LevelZero` struct (kind, slot, pitch, height, element bytes) with an `addressing()` method, no `allow`. After the fix, exactly `cargo clippy --all-targets -- -D warnings`: 0 warnings; tests and both capture tests with unchanged results (MEASURED) |

## API

- `resolve::{color_target, depth_plane, stencil_plane, image}(&Tables, …) -> Result<Resolved,
  Refusal>`.
- `Resolved`:
  - `source`, `base`, `bytes`, `range()`;
  - `format`: `kind`, `data_format`, `num_format`, `element`, names from gfx7.json;
  - `levels`: `Level { tile_index, pitch, height, slices, base_align, size, offset, layout }`;
  - `view_levels`, `view_slices`, `metadata`.
- `Refusal`: `Format`, `Multisample`, `BaseSwizzle`, `NoBase`, `Mip(Tiling | NoDegradeSlot |
  UnsupportedBlock)`, `TileConfig(field)`, `Pitch`, `BaseLevelTiling`, `ImageType`; `reason()` for the
  counts.
- `mip::chain(&Tables, &ChainInput) -> Vec<Level>`, `format::{image_element, color_element,
  depth_element, stencil_element}`.

## Tests (MEASURED)

`cargo test`: 11 tests and 2 ignored. `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`
and `cargo doc` are clean.

- `tests/addrlib_mips.rs`:
  - every level of the 1191 AddrLib chains, i.e. 9 slots (linear aligned, 1D/2D display, thin, rotated,
    2 depth slots) × 8–128 bpp and BC1/BC3 × 7 sizes × array 1/3, cube, volume;
  - element sizes of 52 formats.
- `tests/mesa_descriptors.rs`:
  - the T# of each chain (1099) resolved level by level;
  - 250 colour targets and 84 depth targets (`DB_DEPTH_INFO` as in Mesa);
  - a broken `BANK_WIDTH` in `DB_DEPTH_INFO` gives `TileConfig("BANK_WIDTH")`.
- `tests/from_unemups4.rs` (6): target size 1920×1088 (8 355 840 B and 16 711 680 B), element sizes,
  BCn by blocks, volume like an array, linear aligned pitch, the Celeste atlas T#.
- `tests/captures.rs` (2, `#[ignore]`):
  - run: `UNEMUPS4=… cargo test --release --test captures -- --ignored --nocapture`;
  - a missing variable or a wrong path makes the test fail;
  - `SURFACE_SHAPES=1` prints the distribution of slots, formats and levels.

Regenerating the AddrLib data: `MESA=~/src/orbis-ports/mesa-ps4 MESA_BUILD=build-orbis
graphics/surface/oracle/build.sh`.

### Captures (MEASURED)

| Recording | Draws | Colour (distinct) | Depth | Stencil | Textures (distinct candidates) | Resolved | Refusals |
|---|---|---|---|---|---|---|---|
| Celeste | 2456 | 2 | 2 | 2 | 3 | 9 | 0 |
| LN `ln` | 33 134 | 56 | 1 | 1 | 75 | 133 | 0 |
| LN `ln-rings` | 35 739 | 65 | 3 | 1 | 48 | 117 | 0 |
| **Total** | | | | | | **259** | **0** |

What the captures show:

- **Slots:**
  - targets: 14 (2D thin), 10 (2D display, Celeste), 13 (1D);
  - depth and stencil: slot 0 with HTILE;
  - textures: 13, 14, 8 (linear), 0 (depth sampled as `16`/`32`).
- **Formats:** BC1/BC3/BC5 SRGB/UNORM, `10_11_11`, `16_16_16_16` FLOAT, 64- and 32-layer arrays.
- **Mips:** chains up to 12 levels; in the `16` FLOAT chains on slot 14 the smallest levels degrade to 1D
  (up to 5 levels in a 9-level chain).
- **Metadata:** 14 colour targets with fast clear (CMASK), counted separately in each recording.
- **T# in user data:** recognition is heuristic (8 words, `TYPE` 8–15, base ≠ 0), because without shader
  metadata it is not known which slots carry a T#. T# read through a pointer from memory are not visible
  here.

## Open

- **Pipe and bank swizzle** (`op-bmr.10`): the refusal is ready, but it did not occur in the recordings.
- **`BASE_LEVEL > 0` on a 1D slot:** refusal (ASSUMED: GNM compatibility with Mesa).
- **128-bit rotated order** (slots 27/28): `opgpu-tiling` does not have it, AddrLib does.
- **T# from memory and the mapping of user data slots to T#:** a shader layer is needed (resource
  metadata).
- **Thick and 3D-tiled tiling:** the Liverpool table does not program them. If they appear, they will
  get a refusal from `opgpu-tiling`.
