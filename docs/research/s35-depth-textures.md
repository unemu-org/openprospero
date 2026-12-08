# S35: depth surfaces sampled as textures (split micro tiles)

2026-12-08. Target implementation on `port/s35-depth-textures`, based on `main`
(`8fed434c`). No architecture or ADR files changed. No commits, merges, pushes, VMs,
private captures or Sony bytes in the repository.

## Gap

Little Nightmares (LN15 discovery run, private notes) refuses two `DRAW_INDEX_2` with
`image tiling: split micro tiles`. The pixel shader reads a depth target as a texture.
Its T# (from `SPI_SHADER_USER_DATA_PS_0..7`) is 1920x1080, `FMT_32` / `FLOAT`,
`TILING_INDEX` 0, `PITCH` 2048, `DST_SEL` X001, base aligned to 32 KiB. Slot 0 is
Liverpool's 2D depth slot with `TILE_SPLIT` 64 bytes. An 8x8 micro tile of Z32 is
256 bytes, so AddrLib stores it as four 64-byte split planes. That is the layout the DB
writes (AddrLib `DB` known answers, `graphics/surface/tests/data/addrlib_mips.txt`:
`DB 0 32 1920 1080 ... | 2048 1152 32768 9437184`).

The tiling crate, the mip/resolve code and the GPU transfer shader already address
split layouts. They are checked against AddrLib by `graphics/tiling/tests/addrlib.rs`
and the ignored GPU tests in `graphics/vulkan/src/tiling.rs`. Only the recompiler's
compact address plan (`graphics/gcn-spirv/src/image/address.rs`, port 8e) could not
express the split term, so `Resource::new` refused every split layout
(`port-8e-images.md`, "Split depth microtiles break the compact address plan").

## Route

The repository has one texture route for every T#: the guest layout. Faithful mode
reads guest bytes. Resident mode tiles a dirty native depth image back into the guest
layout (`DrawEngine::snapshot_texture_sources`, `snapshot_depth_tiled`). The texture
is then detiled either by the GPU transfer shader (native/hybrid views,
`native_textures::gpu_texture_data`) or by the software unit (address plan). This
change keeps that route. It does not add depth-aspect views of native D32 images.
That would be a second mechanism (ADR-010), and it would also need the D32-to-guest
equivalence proofs that the tiled snapshot already has. Because both modes go through
the same layout, an expanded surface gives identical values in both.

HTILE: GFX7 has no TC-compatible HTILE (Mesa enables `tc_compatible_htile` only on
GFX8 and later), and a GFX7 T# has no metadata field. The texture unit reads the depth
plane bytes as they are. The runtime's DB publishes expanded planes. Compressed ZMASK
states are already refused at DB load (`skipped_htile_compressed_zmask`,
`graphics/runtime/src/draw_htile.rs`), so no runtime state exists in which a sampled
plane is a compressed one. A game's decompress pass on real hardware is a DB draw,
which goes through the DB admission and its named refusals.

## Split-plane address plan

`EgBasedLib::ComputeSurfaceAddrFromCoordMacroTiled` (Mesa AddrLib, MIT): with
`microTileBytes > tileSplitBytes`, the element byte offset `e` gives the plane
`k = e / split` and the in-plane offset `e % split`. The plane is placed at
`k * sliceBytes` (one surface slice of split-sized tiles) and the bank is XORed with
`(banks / 2 + 1) * k`. On Liverpool's micro orders `e` is a permutation of the six
micro-tile coordinate bits, so `k` is a selection of coordinate bits. For example, Z32
on slot 0 gives `k = (x2, y2)`. The plan now computes:

    offset = ((y / H) * pitchTiles + x / W) * planeBytes + k(x, y) * planeStride
             XOR basis(x, y)

The basis is still derived from `Layout::offset`. Both additive terms are multiples of
the per-plane macro footprint, which is a power of two (32 KiB for slot 0), and the
basis stays below it. This is exact when the plane bank rotation is linear in `k`.
`(B/2 + 1) * k mod B = k + (B/2) * (k & 1) mod B`, and its only carry leaves the bank
field, so it is linear for every power-of-two bank count. `Plan::new` still checks the
decomposition against `Layout` on the first micro tile (every plane occurs there with
zero bank and pipe bits) and at points in later macro tiles and rows. It refuses by
name (`image tiling: split micro tiles whose plane bank rotation is not linear`)
instead of relying on that argument for an untested table. No Liverpool layout reaches
this refusal.

The plane masks are structural: word 0 of the plan key gets bit 8, and six mask words
follow. The plane stride is data: two words per level appended after all level
blocks, only when a level splits. Non-split resources keep the same parameter record,
structural key and instructions. 176 previously admitted T#/op combinations (tiles 2,
8, 9, 10, 13, 14, 27 and 28, six formats, 1 or 3 levels, R128/R256, 11 MIMG ops) give
bit-identical SPIR-V, keys and parameters before and after the change. The check was
a temporary hashing test, not kept.

## Evidence

- `address.rs` unit tests: the plan equals `Layout::offset` at every texel of all 32
  slots x 1/2/4/8/16-byte elements x 2 KiB/4 KiB rows, at 1/3/5 macro tiles per row,
  plus high coordinates. This includes 30+ split layouts (Z16 on slot 0, Z32 on slots 0
  and 1, wider elements on slots 0 to 3) and the 16-plane 128-bit case. The plan also
  equals AddrLib's sample addresses in `graphics/tiling/tests/data/addrlib_cik.txt`
  for every surface there, including split depth slots 0 and 1. The LN shape gives
  key `[.., 0,0,1, 0,0,2]` and a stride of 2048 x 1152 x 4 / 4.
- `tests/depth_textures.rs`:
  - Every AddrLib DB target (slots 0 to 5, Z16/Z32, seven sizes, 21 split) is read
    back through a T# with the same slot, pitch and base. The T# resolves to the DB's
    layout, size and alignment.
  - The LN T# words are admitted.
  - S8 views (`FMT_8` UINT, slots 0 to 5) are admitted.
  - 18 split cases validate with `spirv-val` and have known answers in a scalar oracle
    that addresses with `Layout`: Z32 on slots 0 and 1, Z16 on slot 0; load, point
    and bilinear sample, point/bilinear PCF with LESSEQUAL/GREATEREQUAL.
  - The emitted split arithmetic for `image_load` runs on the CPU SPIR-V evaluator and
    matches the oracle on all 64 lanes of the three surfaces. Removing the plane term
    makes it fail at lane 2.
  - Ignored: the same 18 cases on Vulkan (MoltenVK) against the oracle.
- `graphics/vulkan/src/tiling.rs` (ignored GPU test): the native expansion test now
  also covers slot 1. Slot 0 was already covered at 16/32 bpp and number formats 0/7,
  which are the Z16 UNORM / Z32 FLOAT texture conversions.

## Remaining refusals and limits

- `gather4` is still a named MIMG opcode refusal, for colour and depth alike.
- MSAA depth (T# TYPE 14/15) is refused by the TYPE admission.
- Stencil views are admitted as `FMT_8` UINT through the same route (S8 never splits).
  Point loads and samples work. Integer filtering and comparison stay refused.
- Array/cube/3D views of depth and nonzero `BASE_LEVEL` keep their existing refusals.
- Resident-mode sampling of a dirty native depth image uses the existing tiled
  snapshot. It falls back to publication when the planes overlap or a float-special
  admission needs CPU bytes, as before.
