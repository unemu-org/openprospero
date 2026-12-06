# S39 (op-8ii.1): does the BC-250 GPU (gfx1013) expose a GFX7-compatible tiling mode?

Date 2026-12-06. Research only: no board access, no probe was run. Public sources only (list at the
end). Nothing here comes from PS4/PS5 system software, a retail kernel or KytyPS5.

## Answer

1. **No usable legacy tiling path is documented in public sources.** Mesa's AddrLib for GFX10, RADV,
   radeonsi and the Linux amdgpu driver address every gfx1013 surface with swizzle modes only. No
   public code programs a legacy tile mode on GFX10.
2. **No GFX10.1 swizzle mode is byte-identical to a tiled surface class Celeste uses.** Checked
   bit by bit against AddrLib (table below). The only matches are linear surfaces and one class
   Celeste does not use (16-bit elements, 1D thin, display order).
3. **There is a register-level trace, for colour targets only.** The public GFX10.1 register
   headers still define the complete GFX7 tile tables (`GB_TILE_MODE0..31`,
   `GB_MACROTILE_MODE0..15`) at their GFX7 addresses, the GFX7 colour-buffer fields
   (`CB_COLORn_ATTRIB.TILE_MODE_INDEX`, `CB_COLORn_PITCH`, `CB_COLORn_SLICE`), and one bit that
   exists in no other generation: `CB_COLORn_INFO.ALT_TILE_MODE` (bit 31). AMD's own PAL headers
   list that bit under the chip namespace `Gfx101` only. No public source says what it does and no
   public driver sets it.
4. **There is no such trace for textures or depth.** The GFX10 texture descriptor has only
   `SW_MODE` (5 bits, all 32 codes are swizzle modes), and `DB_Z_INFO` / `DB_STENCIL_INFO` have only
   `SW_MODE`; `DB_DEPTH_INFO` (the GFX7 depth tiling register) is gone.
5. **Recommendation: close the idea for the Vulkan path.** Even if the colour-buffer bit works, it
   covers only target writes (publication, about 1.2 ms), not texture loads (load/detile, about
   2 ms), and target read-back as a texture would still need a swizzle mode. It would also need our
   own RADV patch and writes to global GPU registers. A read-only probe is described below for the
   record; I do not recommend the write probe on a board that also hosts other workloads.

The spike's hypothesis held: public sources show no usable legacy path, and they do show a
register-level trace.

## What PS4 (GFX7) tiling needs

Sources: Mesa AddrLib `src/amd/addrlib/src/r800/{egbaddrlib,ciaddrlib}.cpp`,
`src/amd/addrlib/src/core/addrlib1.cpp`; Linux `drivers/gpu/drm/radeon/cik.c`
(`cik_tiling_mode_table_init`, 8-pipe branch); our port of both in `graphics/tiling/src/`
(`table.rs`, `micro.rs`, `layout.rs`) and `docs/research/port-tiling.md`.

- **Tile mode table.** A surface names a row of `GB_TILE_MODE0..31` by index. A row holds
  `ARRAY_MODE` [5:2], `PIPE_CONFIG` [10:6], `TILE_SPLIT` [13:11], `MICRO_TILE_MODE_NEW` [24:22],
  `SAMPLE_SPLIT` [26:25].
- **Array modes in the Liverpool table:** linear aligned (1), 1D tiled thin1 (2), 2D tiled thin1
  (4), PRT tiled thin1 (5), PRT 2D tiled thin1 (6).
- **Pipe configuration:** `P8_32x32_16x16` (value 12) for the normal rows, `P8_32x32_8x16` for the
  PRT thin rows. Eight pipes; the pipe number is an XOR hash of x and y bits of the micro-tile
  coordinate.
- **Macro tile table.** `GB_MACROTILE_MODE0..15`: `BANK_WIDTH` [1:0], `BANK_HEIGHT` [3:2],
  `MACRO_TILE_ASPECT` [5:4], `NUM_BANKS` [7:6]. Liverpool rows: 16 banks with bank height 4, 2 or 1
  and aspect 4 or 2; then 8, 4 and 2 banks. The row is picked from the element size and sample
  count.
- **Address of an element in a 2D tiled surface** (`EgBasedLib::ComputeSurfaceAddrFromCoordMacroTiled`):
  the offset inside the macro tile is split at the pipe interleave size (256 bytes), and the pipe
  number and the bank number are inserted into the address above the low 8 bits. Macro tiles are
  laid out row by row. Tile split and sample split move part of a multi-sample or deep tile to a
  second plane.
- **1D tiled:** 8x8-element micro tiles, row by row, pitch and height aligned to 8.
- **Order inside an 8x8 micro tile** (`Lib::ComputePixelIndexWithinMicroTile`), lowest address bit
  first:

  | micro tile mode | 1 byte | 2 bytes | 4 bytes | 8 bytes | 16 bytes |
  |---|---|---|---|---|---|
  | thin (non-displayable), depth | x0 y0 x1 y1 x2 y2 | same | same | same | same |
  | display | x0 x1 x2 y1 y0 y2 | x0 x1 x2 y0 y1 y2 | x0 x1 y0 x2 y1 y2 | x0 y0 x1 x2 y1 y2 | y0 x0 x1 x2 y1 y2 |

- **Celeste's surface classes** (`docs/research/port-surface.md`, `port-tiling.md`): colour targets
  and the display buffer on tile index 10 (2D thin, display order) and 14 (2D thin, thin order),
  small targets and textures on 13 (1D thin, thin order), depth on 0 to 4 (2D thin, depth order)
  with HTILE, plus linear surfaces (8).

## What GFX10.1 offers

Sources: Mesa `src/amd/addrlib/src/gfx10/gfx10addrlib.{h,cpp}`, `gfx10SwizzlePattern.h`,
`src/amd/common/ac_surface.c`, `src/amd/registers/gfx10.json`, `gfx10-rsrc.json`.

- 2D resources: `SW_LINEAR`, `SW_256B_S`, `SW_256B_D`, the 4 KiB modes (`S`, `D`, `S_X`, `D_X`),
  the 64 KiB modes (`S`, `D`, `S_T`, `D_T`, `Z_X`, `S_X`, `D_X`, `R_X`) and `VAR_Z_X`, `VAR_R_X`
  (`Gfx10Rsrc2dSwModeMask`, `gfx10addrlib.h` lines 60 to 124).
- 256-byte modes: blocks of 256 bytes laid out row by row
  (`Gfx10Lib::ComputeSurfaceAddrFromCoordMicroTiled`: `blockIndex = yb * pb + xb`), order inside
  the block from `GFX10_SW_256_S_PATINFO` / `GFX10_SW_256_D_PATINFO` and
  `GFX10_SW_PATTERN_NIBBLE01`:

  | mode | 1 byte (16x16) | 2 bytes (16x8) | 4 bytes (8x8) | 8 bytes (8x4) | 16 bytes (4x4) |
  |---|---|---|---|---|---|
  | `SW_256B_S` | x0 x1 x2 x3 y0 y1 y2 y3 | x0 x1 x2 y0 y1 y2 x3 | x0 x1 y0 y1 y2 x2 | x0 y0 y1 x1 x2 | y0 y1 x0 x1 |
  | `SW_256B_D` | x0 x1 x2 y1 y0 y2 x3 y3 | x0 x1 x2 y0 y1 y2 x3 | x0 x1 y0 y1 y2 x2 | x0 y0 x1 x2 y1 | x0 y0 x1 y1 |

  Note: GFX9 (Vega) `SW_256B_D` at 4 bytes was x0 x1 y0 x2 y1 y2, the GFX7 display order
  (`Gfx9Lib::HwlComputeBlock256Equation`). GFX10 changed it; pattern 2 is shared by `S` and `D`.
- Larger modes: blocks of 4 KiB, 64 KiB or variable size, laid out row by row, one fixed bit
  pattern inside the block; the `_X` modes XOR pipe bits into the offset. There is no pipe/bank
  insertion and no table of per-surface parameters.
- `GB_ADDR_CONFIG` on Cyan Skillfish is fixed at 0x00100044 (`CYAN_SKILLFISH_GB_ADDR_CONFIG_GOLDEN`,
  `gfx_v10_0.c`): `NUM_PIPES` = 4, that is 16 pipes, against the PS4's 8.

## Byte-identity check

| PS4 class | closest GFX10.1 mode | identical? |
|---|---|---|
| linear aligned (8) | `SW_LINEAR` | yes, when the pitch matches (row-major in both) |
| 1D thin, thin order (13), any element size | `SW_256B_S`, `SW_256B_D` | no: GFX7 is a plain Morton order in an 8x8 tile; no 256-byte pattern is Morton over 8x8 |
| 1D thin, display order (9), 4 bytes | `SW_256B_S/D` | no: x2 and y1/y2 are swapped (x0 x1 y0 **x2 y1 y2** against x0 x1 y0 **y1 y2 x2**) |
| 1D thin, display order (9), 2 bytes | `SW_256B_S/D` | **yes**, when the pitch is a multiple of 16: a 16x8 block is two GFX7 micro tiles side by side in the same order. Celeste has no such surface |
| 1D thin, display order (9), 1 byte | `SW_256B_D` | no: the low 6 bits match, but a block is 2x2 micro tiles, GFX7 lays micro tiles out in rows |
| 1D thin, display order (9), 8 bytes | `SW_256B_D` | no: the low 5 bits match, but a block is half a micro tile (8x4) |
| 1D depth order (5) | `SW_64KB_Z_X` (Morton inside the block) | no: 64 KiB blocks with pipe XOR against 256-byte tiles in rows |
| 2D thin, display or thin order (10, 14) | 4 KiB / 64 KiB `S`, `D`, `_X` | no: GFX7 inserts the pipe (P8 hash) and bank numbers into the address per 256 bytes and takes bank geometry from a table; block modes have one fixed pattern and row-major blocks |
| 2D depth (0 to 4), HTILE | `SW_64KB_Z_X`, GFX10 HTILE | no, same reason; the HTILE layout differs too |

So for Celeste: linear surfaces can be shared as they are; every tiled class needs a conversion.

## The register-level trace

Linux v6.12, `drivers/gpu/drm/amd/include/asic_reg/gc/`:

- `gc_10_1_0_offset.h`: `mmGB_TILE_MODE0` 0x13e4 to `mmGB_TILE_MODE31`, `mmGB_MACROTILE_MODE0`
  0x1404 to `..15`, base index 0. Mesa's `gfx10.json` (generated from these headers) gives the byte
  addresses 0x9910 and 0x9990: the GFX7 addresses.
- `gc_10_1_0_sh_mask.h`: `GB_TILE_MODEn__ARRAY_MODE`, `__PIPE_CONFIG`, `__TILE_SPLIT`,
  `__MICRO_TILE_MODE_NEW`, `__SAMPLE_SPLIT` with the GFX7 bit positions;
  `CB_COLORn_INFO__ALT_TILE_MODE` shift 0x1f (lines 25751, 25770 and the same for n = 1..7);
  `CB_COLORn_ATTRIB__TILE_MODE_INDEX` [4:0], `__FMASK_TILE_MODE_INDEX` [9:5]; `mmCB_COLOR0_PITCH`,
  `mmCB_COLOR0_SLICE` with `TILE_MAX`.
- `gc_10_3_0_*.h` (Navi 2x): no `GB_TILE_MODE*`, no `ALT_TILE_MODE`; the `TILE_MODE_INDEX` and
  `PITCH`/`SLICE` names are still there.
- Mesa register databases, same comparison: `ALT_TILE_MODE` is in `gfx10.json` only (not in
  gfx7, gfx81, gfx9, gfx103, gfx11). `GB_TILE_MODE*` is in gfx7, gfx81, gfx9 and gfx10. GFX9 has
  the table names but not the colour-buffer fields (`CB_COLOR0_ATTRIB` there holds
  `COLOR_SW_MODE`); GFX10 moved the swizzle fields to a new `CB_COLOR0_ATTRIB3` and put the GFX7
  layout back at `CB_COLOR0_ATTRIB`, `CB_COLOR0_PITCH`, `CB_COLOR0_SLICE`.
- AMD PAL, `src/core/hw/gfxip/gfx9/chip/gfx9_plus_merged_mask.h` (dev branch, copyright 2025):
  `CB_COLORn_INFO__ALT_TILE_MODE_MASK = 0x80000000` inside `namespace Gfx101`;
  `CB_COLORn_ATTRIB__TILE_MODE_INDEX_MASK` inside `namespace Gfx10`.
- Use: Mesa (RADV, radeonsi, `ac_surface.c`) has no reference to `ALT_TILE_MODE` at all, and sets
  `TILE_MODE_INDEX` only in the legacy (GFX6 to GFX8) surface branches
  (`src/amd/common/ac_descriptors.c` lines 974 and 1550, the `u.legacy` paths). `gfx_v10_0.c` has no write to
  `GB_TILE_MODE*` or `GB_MACROTILE_MODE*`; the Cyan Skillfish golden settings
  (`golden_settings_gc_10_0_cyan_skillfish`) touch none of these. `nv_allowed_read_registers`
  (`nv.c`) lets userspace read `GB_ADDR_CONFIG` but not the tile tables.

What this is and is not:

- It is a fact that the GFX10.1 register database names a per-target "alternate tile mode" bit
  next to a full legacy tile table, and that this bit is specific to GFX10.1.
- It is not evidence that the bit selects GFX7 addressing, that the tables are implemented on
  gfx1013, or that the result would be byte-compatible with 8-pipe Liverpool surfaces on a 16-pipe
  chip. Register headers are generated from a merged database and carry dead names (GFX9 lists
  `GB_TILE_MODE*` too).
- Nothing comparable exists for the texture unit or the depth block, so a full "render and sample
  in guest layout" path cannot follow from this trace alone.

## Proposed probes (not run; each needs the owner's approval)

**Probe A, read-only.** Read `GB_ADDR_CONFIG`, `GB_TILE_MODE0..31` and `GB_MACROTILE_MODE0..15`
(MMIO 0x98f8, 0x9910 to 0x998c, 0x9990 to 0x99cc) once, with the GPU idle, through the amdgpu
debugfs register file or `umr -r`. It needs root and is a plain register read; it changes no
state. Result reading:

- all zero or all ones: no information (unimplemented, or implemented and not programmed);
- stable non-zero values that decode as tile modes: the table exists and the firmware or reset
  state fills it, which would justify discussing probe B.

Value: low. It can make the trace stronger but cannot show function.

**Probe B, writes, not recommended on the service board.** A standalone amdgpu client that programs
one `GB_TILE_MODE` row with `SET_CONFIG_REG`, renders a known pattern to an offscreen target with
`ALT_TILE_MODE` = 1, `TILE_MODE_INDEX`, `CB_COLOR0_PITCH` and `CB_COLOR0_SLICE` set, reads the
memory back and compares it with `graphics/tiling`. Risks: the tile tables are global registers
that survive the process; an unsupported combination can hang the GPU and take the desktop and the
other workloads on that host with it. If it is ever run, use the second BC-250 board with nothing else on it,
start with 1D thin at 4 bytes, and treat a mismatch as final.

## Why the gain would be small even if probe B passed

- Only colour-target writes would land in guest layout. Texture loads (the largest of the three
  costs) and depth are not covered.
- A target that the title later samples would still be read by the texture unit through a swizzle
  mode, so the Vulkan image would need a second copy anyway.
- Vulkan cannot express it. It needs a patch in our RADV and writes to global registers that the
  kernel driver does not own: new moving parts against ADR-010.
- 8 pipes against 16: nothing public says that a 16-pipe GFX10.1 part can address
  `P8_32x32_16x16` surfaces.

The conversion cost is better attacked where it is: fewer target round trips and cheaper detile
passes (findings G2 and G3 of the 60 fps diagnosis).

## Sources

- Mesa, local tree at version 26.3.0-devel (upstream files, unchanged by the fork):
  `src/amd/addrlib/src/gfx10/gfx10addrlib.h`, `gfx10addrlib.cpp`, `gfx10SwizzlePattern.h`;
  `src/amd/addrlib/src/gfx9/gfx9addrlib.cpp`; `src/amd/addrlib/src/core/addrlib1.cpp`;
  `src/amd/addrlib/src/r800/egbaddrlib.cpp`, `ciaddrlib.cpp`; `src/amd/addrlib/src/amdgpu_asic_addr.h`
  (`AMDGPU_GFX1013_RANGE`); `src/amd/common/ac_surface.c`, `ac_gpu_info.c`, `amd_family.h`;
  `src/amd/registers/gfx7.json`, `gfx81.json`, `gfx9.json`, `gfx10.json`, `gfx103.json`,
  `gfx11.json`, `gfx10-rsrc.json`.
- Linux v6.12: `drivers/gpu/drm/amd/include/asic_reg/gc/gc_10_1_0_offset.h`,
  `gc_10_1_0_sh_mask.h`, `gc_10_3_0_offset.h`, `gc_10_3_0_sh_mask.h`, `gc_9_0_sh_mask.h`;
  `drivers/gpu/drm/amd/amdgpu/gfx_v10_0.c`, `nv.c`; `drivers/gpu/drm/radeon/cik.c` (through our
  `graphics/tiling/src/table.rs`).
- AMD PAL (GPUOpen-Drivers/pal, dev branch): `src/core/hw/gfxip/gfx9/chip/gfx9_plus_merged_mask.h`.
- Not checked: the umr register database (it is generated from the same kernel headers), AMD
  mailing-list archives (two web searches for `ALT_TILE_MODE` returned nothing relevant), whether
  PAL sets the bit anywhere in its code (only its register headers were read).

Time used: about 1 hour of the 2-hour box.
