# Port from unemups4: GFX7 tiling (`graphics/tiling`)

The first piece of the GPU runtime port (`op-bmr.7`, ADR-008). Date: 2026-10-17. Branch `port/tiling`
from `20ccd40`. Crate `opgpu-tiling` in `graphics/tiling` (Rust, BSD-2-Clause, no dependencies).

Labels:

- **MEASURED**: run here (tests, AddrLib);
- **READ**: read in the primary source;
- **ASSUMED**: a conclusion.

## Summary

**Tiling ported: 870 lines of library (with comments) and 22 review findings (11 fixed,
7 removed, 4 left as explicit assumptions or open points).**

- **Addresses match AMD AddrLib to the bit** (MEASURED). AddrLib from Mesa is compiled as CIK with
  the Liverpool tables and gives the known answers for 182 surfaces:
  - all linear, 1D and 2D slots: 0–5, 8, 9, 10, 13, 14, 27, 28;
  - element sizes 1–16 B, 2 slices each;
  - depth surfaces with tile split;
  - render target 1920×1080.
  The test compares the address hash of every element, a sample, the macro row, the bank fields, the
  split and the base alignment.
- **The unemups4 model was built for several games, not for the table.** Indices 1–7 were treated as
  "1D thin" (evidence: Celeste), but according to the driver table 0–4 are 2D depth, 5 is 1D depth,
  6–7 are PRT. Index 9 was "macro", but it is 1D display. The macro row was known only for slot 14 at
  2/4/8 B. The port resolves every slot from the table and computes the row the way AddrLib does.
- **The macro arithmetic itself in unemups4 was correct**: all values calculated by hand in its tests
  pass in the new code. The errors were in the classification, the pitch heuristics and the assumption
  "small 2D surface = 1D".

## Origin and licence

- **Source of the port:**
  - unemups4 `crates/core/src/tiling.rs` at commit
    `677473512722cbbd675858418a4ca0a111344197` (repo HEAD; file last changed in `5482be4`);
  - the working tree had uncommitted changes, but in other files (`crates/libs`), not in
    `tiling.rs`.
- **What came from unemups4:**
  - the non-displayable order in the micro tile (`micro_tile_index`);
  - the pipe and bank formulas for `P8_32x32_16x16`;
  - assembly of the macro address (splice pipe/bank);
  - tests with hand-calculated addresses and measured sizes.
  The rest I wrote anew according to AddrLib.
- **Licence:** the owner, the sole author of unemups4, licenses this code under BSD-2-Clause through
  this port (the coordinator records the decision; here I give only the source commit).
- **Mesa / AMD:**
  - I did not copy code from AddrLib (MIT); the algorithms are described in my own words with
    references to functions;
  - the register words of the table in `src/table.rs` are the values from `cik_tiling_mode_table_init()`
    (Linux radeon `cik.c`, AMD, licence MIT/X11); the file contains this notice;
  - the same values are in mesa-ps4 `src/amd/common/orbis_tile_tables.h` (MIT); I compared them with a
    script: identical, and the 4 KiB variant differs only in slots 4 and 7.
- **Generator of the known answers** `graphics/tiling/oracle/addrlib_dump.cpp` is ours (BSD):
  - it links AddrLib from a Mesa checkout by path (`oracle/build.sh`, `MESA=…`) and copies nothing from it;
  - its output `tests/data/addrlib_cik.txt` is numbers (addresses and sizes), with a header naming the
    Mesa commit (`fbae286fd75`).

## Sources of truth

| Fact | Source |
|---|---|
| Contents of `GB_TILE_MODE0..31` / `GB_MACROTILE_MODE0..15` | Linux `drivers/gpu/drm/radeon/cik.c`, `cik_tiling_mode_table_init()`, branch `num_pipe_configs == 8` (copy: unemups4 `oracles/amd/kernel-cik.c`) |
| Field positions | `cikd.h` (`GB_TILE_MODE0`, `GB_MACROTILE_MODE0`); Mesa `src/amd/registers/gfx7.json` |
| That it is the Liverpool table | `DB_DEPTH_INFO = 0x001d0c41` from the console (GoldHEN capture of `sceGnmSubmit*`, cited by unemups4 and mesa-ps4): PIPE_CONFIG 12 and the bank fields = slot 0 + macro row 0 (test `console_db_depth_info_is_slot_0_and_macro_row_0`); mesa-ps4 also notes "rung 2 passing on the console" with these tables |
| Decoding the words | AddrLib `CiLib::ReadGbTileMode`, `ReadGbMacroTileCfg` |
| Choice of macro row | AddrLib `CiLib::HwlComputeMacroModeIndex` |
| Addresses | AddrLib `EgBasedLib::ComputeSurfaceAddrFromCoordLinear/MicroTiled/MacroTiled`, `SiLib::ComputePipeFromCoord`, `EgBasedLib::ComputeBankFromCoord`, `Lib::ComputePixelIndexWithinMicroTile` |

I read all the AddrLib files in mesa-ps4 (`~/src/orbis-ports/mesa-ps4/src/amd/addrlib`,
`fbae286fd75`).

## Review log

| # | Place in unemups4 (`tiling.rs`) | Finding | Action |
|---|---|---|---|
| 1 | `tile_kind`, l. 197–238; module doc l. 28–38 | Indices 1..=7 → `Thin1d` (evidence from one game). Table: 0–4 `ARRAY_2D_TILED_THIN1` with the depth order, 5 `ARRAY_1D_TILED_THIN1`, 6–7 PRT 2D. A texture with such an index (e.g. reading a depth buffer) would be read with the wrong pattern. | **fixed**: family from the slot's `ARRAY_MODE` |
| 2 | `tile_kind`: `_ => Macro2d` | Index 9 is 1D thin in display order, not macro; 27 is 1D rotated | **fixed** |
| 3 | `tile_kind`: `_ => Macro2d` | PRT slots (6, 7, 11, 12, 16, 17, 29, 30) and unprogrammed ones (15, 18–26, 31) fell into "macro, defer" without a name | **fixed**: `UnsupportedArrayMode` / `UnprogrammedSlot` |
| 4 | `micro_tile_index`, l. 47–63 | One order (non-displayable) for everything. AddrLib has separate display and rotated orders depending on element size (`ComputePixelIndexWithinMicroTile`) | **fixed**: `micro.rs`, all four |
| 5 | `macro2d_params`, l. 604–716 | Macro rows written by hand only for `(14, 2/4/8 B)`, derived from measurements of one game; the rest "defer" | **fixed**: row from `HwlComputeMacroModeIndex` for every 2D slot and 1–16 B |
| 6 | `depth_macro2d_params`, l. 864–893 | Surface with tile split (e.g. Z32 on slot 1) rejected | **fixed**: AddrLib split branch (`slicesPerTile`, `tileSplitSlice`, bank rotation), consistent with AddrLib |
| 7 | `effective_tile_kind`, l. 240–264 | "Macro surface ≤ 8×8 = 1D thin" regardless of element size. True only up to 256 B per micro tile; at 8/16 B the address goes through pipe/bank. A hook for a 1×1 dummy from UE4 | **removed**; the 2D path addresses these surfaces exactly (test `a_one_micro_tile_2d_surface_is_not_always_1d`) |
| 8 | `linear_aligned_pitch*`, l. 113–163 | Pitch alignment of 256 B / element and "the descriptor pitch wins if ≥ width" are heuristics for one game. AddrLib (SI/CI, without `interleaved`) gives `max(8, 64 / bytes)`, and the allocator adds its own rounding (e.g. 17 → 64 at 32 bpp, MEASURED). Pitch is the allocator's decision (GNM library), not the hardware's | **removed**: pitch comes from the descriptor; `Layout::new` checks only the alignment the address needs |
| 9 | `macro2d_pitch_or`, l. 446–458 | The same heuristic for macro | **removed** (as 8; a wrong pitch is `PitchNotAligned`) |
| 10 | `thin1d_texel_offset`, l. 65–75 | Tiles per row from `width.div_ceil(8)` instead of the descriptor pitch. AddrLib uses `pitch / 8`. It matched only when pitch = `align(width, 8)` | **fixed** |
| 11 | `thin1d_texel_offset` | No slices: AddrLib adds `slice * pitch * height * bpp` | **fixed** |
| 12 | `macro2d_element_offset`, l. 492–602 | The constant slice component was left to the caller (documented), and the rotation was computed inside | **fixed**: the full AddrLib `sliceOffset` in the function |
| 13 | `PipeConfig`, l. 281–333 | Only `P8_32x32_16x16`; PRT slots use `P8_32x32_8x16` | **fixed**: both formulas (`SiLib::ComputePipeFromCoord`); PRT still rejected |
| 14 | `LINEAR_ALIGNED_PITCH_TEXELS = 64`, `LINEAR_ALIGNED_PITCH_BYTES = 256` | Justified by channel interleaving, but AddrLib does not use this value for linear aligned (see 8) | **removed** |
| 15 | `MACRO_TILE_MIN_WIDTH_TEXELS`, `THIN1D_PITCH_ALIGN_TEXELS`, tests `ln_index_13…` | The constants existed only to justify classifying indices 13/14 by the pitches of one game | **removed** as logic; the measured (width, pitch) pairs stay in the tests as confirmation of the table |
| 16 | `macro2d_surface_params`, l. 460–483 | Address computed only for a base aligned to `base_align` (zero pipe/bank swizzle). The swizzle is in the base bits; its handling is unchecked | **left**: `Layout::base_align()`, the caller rejects an unaligned base; **open** |
| 17 | `MACRO2D_ROW_SIZE_BYTES = 2048` | Row size 2 KiB derived from a driver branch. mesa-ps4 also keeps a 4 KiB variant behind a switch. It affects only slots 4 and 7 | **left** as `RowSize::Kib2` (default) with `RowSize::Kib4`; **open**: confirm on the console |
| 18 | Module and function docs (Celeste, Little Nightmares, UE4, TASK-…) | Justifications per game in the code | **removed** from the code; the numbers from captures are in `tests/from_unemups4.rs` as evidence |
| 19 | `bank_from_coord`: `_ => 0` | Silent zero for an unknown bank count | **fixed**: banks always come from the table decode (2/4/8/16) |
| 20 | — (new) | Display at 128 bpp: the AddrLib allocator changes the type to thin ("128 bpp tiling must be non-displayable"), but the address function, given the slot, uses the 128-bit display row order. This conflict affects only slots 9/10 at 16 B | **left**: as the address function (consistent with AddrLib); ASSUMED that GNM does not use display at 128 bpp |
| 21 | — (new) | When calculating a surface, AddrLib corrects `bankHeight`/`macroAspect` and may reduce the banks (`ComputeSurfaceAlignmentsMacroTiled`, `HwlReduceBankWidthHeight`). For the Liverpool table this changes nothing: AddrLib info = raw rows in all 182 cases (MEASURED) | **left**: not implemented; test `addrlib.rs` guards it |
| 22 | `macro2d_micro_tile_is_contiguous`, l. 718–737 | Optimisation predicate in the public API | **removed** from the API; the property ("micro tile = one address + element offset up to 256 B") is a test |

Count: 22 findings; fixed 1–6, 10–13, 19 (11); removed 7–9, 14, 15, 18, 22 (7); left as
assumption or open 16, 17, 20, 21 (4).

Checked and consistent (no findings):

- X/Y order of the non-displayable layout;
- the pipe formula `P8_32x32_16x16`;
- the bank formula for 16/8/4/2 banks;
- bank rotation per slice `(banks/2 − 1) · slice`;
- `macroTileBytes`;
- the address splice;
- the row formula for depth.

## Second review (coordinator, `63deaf7`)

| # | Place | Finding | Action |
|---|---|---|---|
| S-1 | `layout.rs`, `macro_geometry` | A missing macro row was replaced by invented geometry (`banks: 2`, the rest 1). Unreachable with today's table (index ≤ 4), but contrary to the rule "refusal by name" | **fixed**: `Error::NoMacroRow(index)` from `Layout::new`; test `a_missing_macro_row_is_an_error` on a table with only rows 0–1 (constructor for tests only, `Tables::with_macro_rows`) |
| S-2 | `layout.rs`, `pipe_from_coord` | `PipeConfig::Other(_) => 0`: a silent zero, unreachable, because `Layout::new` rejects configurations without a pipe count | **fixed**: `unreachable!` with the justification in the code (I chose this over a separate P8 enum, to avoid multiplying types for two variants) |

## API

- `Tables::liverpool(RowSize)`: tables; `tile_mode(i)`, `macro_tile_mode(i)` decoded.
- `Surface { tile_index, element_bytes, pitch, height }`: pitch and height filled in, in
  elements (4×4 blocks for BCn).
- `Layout::new(&tables, surface) -> Result<Layout, Error>`, then:
  - `offset(x, y, slice)`;
  - `detile(…)` / `tile(…)`;
  - `pitch_align()`, `height_align()`, `base_align()`, `slice_bytes()`.
- `element_index(order, bytes, x, y)`: order within the micro tile.
- Refusals by name (`Error`), never a guess:
  - PRT, unprogrammed slots;
  - rotated 128-bit;
  - unaligned pitch or height;
  - buffer too short.

## Tests (MEASURED)

`cargo test`: 22 tests (after the second review), `cargo clippy --all-targets -D warnings` and `cargo fmt --check` clean.

- `tests/addrlib.rs`: 182 surfaces from AddrLib, every address (by hash) plus samples, row,
  banks, split, `base_align`, slice size.
- `tests/independent.rs` (from primary sources):
  - decode of every slot against the driver fields, and the 4 KiB variant only in slots 4 and 7;
  - `DB_DEPTH_INFO` from the console = slot 0 + row 0;
  - every supported slot × size: bijection over the whole surface and round trip tile → detile;
  - known 1D answers;
  - refusals.
- `tests/from_unemups4.rs`: unemups4 tests carried over (addresses calculated by hand, dimensions from
  captures, slot 5 on the `ps4/depth` surface, slice rotation, micro tile continuity).
- `src/micro.rs`: bijection of every order, known answers.

Regenerating the AddrLib data: `MESA=~/src/orbis-ports/mesa-ps4 graphics/tiling/oracle/build.sh`
(clang++ on the Mac, about 1 minute on the first build; objects in `~/src/orbkit-dev/obj/addrlib`).

## Open

- Pipe/bank swizzle encoded in the base (finding 16): check how GNM writes the base in the T# of a
  2D surface. Mesa encodes `tile_swizzle` in the address bits.
- Console row size (finding 17): slots 4 and 7.
- PRT (slots 6, 7, 11, 12, 16, 17, 29, 30): rejected; AddrLib has separate rows here (+8) and coordinate
  reduction.
- Mipmaps: the crate addresses one level. Level offsets and the 2D → 1D degradation for small mips
  (AddrLib `checkLast2DLevel`/`degrade`) will come with the port of T# reading.
