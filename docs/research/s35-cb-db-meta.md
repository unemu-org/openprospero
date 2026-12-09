# S35: CB/DB metadata passes in Little Nightmares (2026-12-09)

Branch `port/s35-cb-db-meta`. Question from the ln19/ln20 diagnoses: Little Nightmares
(CUSA05952) issues about 40 `cb_eliminate_fast_clear` and 7 + 7 `db_decompress_in_place` /
`db_decompress_expanded` passes, which the diagnoses listed as whole-draw skips. This note
records what main did with them, the semantics used, and what this branch changes. The branch
was written on `f329cb9f` and rebased onto `593f454a` (ln19, `docs/research/s35-ln19-depth.md`),
which admitted Z_16 Z-only HTILE independently; the two are reconciled below.

## What main did before ln19 (`f329cb9f`)

The passes were not refused. `DrawEngine::execute` routes them before the shader path
(`graphics/runtime/src/draw.rs`, the `depth_block::operation` / `colour_block::operation`
branch):

- `draw_colour_block.rs`: `CB_COLOR_CONTROL.MODE = CB_ELIMINATE_FAST_CLEAR` with one bound
  single-sample target that has CMASK fast clear. The clear colour (`CB_COLOR0_CLEAR_WORD0/1`
  in the element's memory form) is written into every CMASK-CLEARED 8x8 tile, the tiles are
  marked EXPANDED, and the operation returns `cb_eliminate_fast_clear`, or
  `cb_eliminate_fast_clear_expanded` when no tile is cleared. Earlier draws and GPU residents
  are flushed first (`flush_for`), so a resident target is materialised before the write and
  the next draw reloads it. A CB_NORMAL draw into a FAST_CLEAR target expands it the same way
  first (`expand_before_draw`).
- `draw_depth_block.rs`: `DB_RENDER_CONTROL` DEPTH/STENCIL_COMPRESS_DISABLE with a null PS,
  no colour output and every DB test off. A uniformly cleared Z-only HTILE on a Z32_FLOAT
  plane is materialised (`db_decompress_in_place`); an expanded one, a surface without HTILE,
  and a stencil-only decompress of Z-only metadata are no-ops.

The names in the ln19/ln21 logs are these completed outcomes. In discovery mode the executor
recorded every outcome other than `draw_executed` as a discovery skip
(`opgpu: discovery skip faithful_output=false ... "reason":"cb_eliminate_fast_clear"`), so
completed operations read as refusals. Checked on `bc250:~/op-private/s35-ln21` and `s35-ln19`:
no `skipped_cb_mode_*`, `skipped_cmask_*` or `skipped_db_decompress_*` refusal appears.

The actual gap is `skipped_htile_layout`, 7 distinct surfaces in both runs, each refused
twice: once for the depth-only shadow draws (`DB_DEPTH_CONTROL 0x736`) and once for their
decompress (`DB_RENDER_CONTROL 0x60`). All are Z16 (`DB_Z_INFO 0xa0000001`, tile index 0,
`DB_STENCIL_INFO 0x20000000` Z-only metadata, `DB_HTILE_SURFACE 8`) at 2048, 1024, 512 and
256 pixels square. `draw_htile.rs` then admitted HTILE only for Z32_FLOAT. The IB captures of
ln9..ln21 do not reach the 3D frames, so `DB_DEPTH_CLEAR` of these surfaces is not known.

## Semantics and sources

Mesa line numbers are from the mesa-ps4 checkout (`fbae286fd75`).

- Colour elimination: radeonsi `gfx/si_blit.c:438-533` `si_blit_decompress_color` picks
  `custom_blend_eliminate_fastclear` for a texture without DCC and FMASK (`:485`) and draws
  the whole level per layer; `si_state.c:4772` builds it with `V_028808_CB_ELIMINATE_FAST_CLEAR`.
  FMASK uses `CB_FMASK_DECOMPRESS` (`:482`, `si_state.c:4770`), DCC uses `DCC_DECOMPRESS`
  (`:465`, GFX8 and later only).
- In-place depth decompress: `gfx/si_blit.c:191-250` `si_blit_decompress_zs_planes_in_place`
  sets `db_flush_depth_inplace` / `db_flush_stencil_inplace`, which `si_state.c:1725-1726`
  turns into `DB_RENDER_CONTROL.DEPTH_COMPRESS_DISABLE` / `STENCIL_COMPRESS_DISABLE`, and draws
  with `custom_dsa_flush` (every test off, `:231`).
- Cleared HTILE words: `src/amd/common/ac_descriptors.h:148-154`: a cleared Z-only word has
  ZMASK 0 and only HiZ bounds; "the DB register contain[s] the full clear values". radeonsi
  programs `DB_DEPTH_CLEAR` as a float for every Z format (`si_state.c:2930`), Z16 included,
  so the DB converts it to the plane format.
- HTILE layout: AddrLib1 `ADDR_COMPUTE_HTILE_INFO_INPUT` (`src/amd/addrlib/inc/addrinterface.h:947-964`)
  takes pitch, height, slices and tile info but no depth element size; `addrlib1.cpp:1837`
  sizes it from the HTILE bpp only. The Z32 layout of `draw_htile.rs` therefore holds for Z16.
- Float to Z16 UNORM: Vulkan spec, "Conversion From Floating-Point to Normalized
  Fixed-Point": `convertFloatToUint(f * 65535, 16)` returns one of the two nearest integers;
  rounding to nearest is only recommended. The result is fixed only when `f * 65535` is an
  integer. For an f32 in [0, 1] that holds only for 0.0 and 1.0 (an f32 in (0, 1) is a dyadic
  fraction and 65535 is odd). `DB_Z_INFO.ZRANGE_PRECISION` is 1 on all seven surfaces; radeonsi
  sets it exactly when the clear value is not 0 (`si_state.c:2862`), which is consistent with
  a 1.0 clear but does not prove it for GNM.

## Reconciliation with ln19 (`593f454a`)

Both changes admitted Z_16 Z-only HTILE with the same layout argument and the same rule for
the clear (only clears whose UNORM16 code does not depend on rounding). One implementation is
kept:

- Structure from ln19: `htile::Layout` carries `z16`, and `clear_bits` returns the 32-bit
  plane fill word (Z_32_FLOAT bits, or the UNORM16 code in both halves). The in-place
  decompress, the CPU depth frame (`DepthFrame::load` fills the tiled plane word by word), the
  GPU LOAD (`TransferPlan.depth_clear`, `cmd_fill_buffer`) and residency (`planned_reusable`
  compares fill words) all use that one word. This branch's `Layout::clear_element` and the
  `z_format` field of the decompress plan are dropped.
- Rule and sources from this branch: `htile::z16_code` states the exact-code rule with the
  Vulkan spec citation and the argument that only 0.0 and 1.0 (and -0.0) qualify; the HTILE
  format check uses the `zformat::Z_16` / `Z_32_FLOAT` constants and adds the AddrLib1 input
  structure as a second source for the layout.
- One refusal name: `skipped_htile_clear_value_z16_rounding` (ln19's, next to
  `skipped_htile_clear_value_range`). This branch's `skipped_htile_z16_clear_inexact` is gone.
- This branch's `skipped_htile_z16_draw` is gone: the draw path carries the UNORM16 fill word
  (above), so Z_16 HTILE draws are admitted under the same rule.
- Kept from this branch: discovery's completed-action classification (below).

## What the branch changes on main

1. `executor.rs` / `draw.rs::completed_action`: in discovery mode, completed CB/DB block
   outcomes (`colour_block::COMPLETED`, `depth_block::COMPLETED`) are no longer recorded as
   discovery skips.
2. `draw_htile.rs`: `z16_code` (exact UNORM16 codes only) behind `clear_bits`; named Z format
   constants. No behaviour change against `593f454a`.
3. Z_16 shadow draws (`DB_DEPTH_CONTROL 0x736` on `DB_Z_INFO 0xa0000001`) on a uniformly cleared
   or expanded Z-only HTILE execute on every path: deferred and per-draw HTILE, GPU and CPU
   depth tiling, faithful and resident. The tests below establish this end to end; no runtime
   code beyond `593f454a` was needed.

Still refused by name: Z_16 clears other than 0.0/1.0
(`skipped_htile_clear_value_z16_rounding`), compressed ZMASK (`skipped_htile_compressed_zmask`),
mixed cleared/expanded words, a missing or out-of-range clear register, combined Z/S HTILE, Z_24
and tile modes above 4 (`skipped_htile_layout`), slice views (`skipped_depth_target_slices`);
CB modes other than ELIMINATE_FAST_CLEAR (`skipped_cb_mode_3..7`), FMASK and MSAA targets,
linear or unknown CMASK layouts, CMASK compressed codes.

Effect on Little Nightmares: the seven shadow surfaces and their decompress passes run when the
game clears them to 0.0 or 1.0 (consistent with `ZRANGE_PRECISION` 1, not proven). Any other
clear value is logged as `skipped_htile_clear_value_z16_rounding`.

## Tests

- `draw_htile.rs`: `z16_clear_codes_are_exact_only` (0.0, -0.0, 1.0 exact; nearest and
  halfway values in (0, 1), out-of-range and non-finite values refused). ln19's
  `cleared_z16_htile_plans_gpu_load_and_cpu_control_with_unorm16_word` and
  `draw_host_tests::z16_htile_layout_and_clear_word` stay.
- `draw_depth_block.rs`: one Z_16 test, `z16_uniform_clear_is_materialised_as_unorm16_or_refused_by_name`
  (ln19's, now with the ln19 `DB_STENCIL_INFO 0x20000000`): 1.0 and 0.0 materialised, nothing
  written past the plane, the second pass a no-op; 0.75, 0.5, 0.25 and 1/65535 refused; compressed
  ZMASK, missing and out-of-range registers, combined Z/S and Z_24 refused with their names; -0.0
  materialised as code 0. `completed_outcomes_are_not_discovery_skips` and the colour-block
  check classify every completed outcome.
- `tests/draws.rs` (`draw_coverage`): `z16_shadow_htile_admits_and_compiles_and_refuses_inexact_clears`
  (the 256x256 ln21 surface with `0x736`, cleared, expanded and without HTILE, with and without
  colour; 0.5, 0.75 and 1/65535 clears and a compressed ZMASK refuse and preserve pixels and
  EOP).
- GPU, MoltenVK on the M5 Pro: ignored `gpu_z16_shadow_htile_matches_the_filled_plane_reference`.
  RAM holds 0.25 under a cleared HTILE. The CPU reference is the same draw on the same surface
  without HTILE, RAM filled with the clear's code, CPU depth tiling. The 0.0 and 1.0 clears,
  with and without colour, give byte-identical Z_16 planes and colour targets and fully expanded
  HTILE on all four paths (faithful deferred, faithful per-draw, faithful per-draw with CPU depth
  tiling, resident after a `byte_capture` flush). The reference itself holds the clear code
  everywhere except the covered pixels (0x8000 +-1, 1.0 clear only); passed.

## Validation (Mac, MoltenVK on the M5 Pro)

`RUSTFLAGS='-C link-arg=-fuse-ld=lld'`, `CC=/usr/bin/false`, `CXX=/usr/bin/false`, a dedicated
target directory (deleted afterwards), Cargo offline.

- `cargo test --no-fail-fast`: `graphics/runtime` library 551 passed, 1 failed (the known
  `vhost::tests::profile_sync_logs_rejections_once`); every integration suite passes (draws 147,
  197 ignored). `graphics/gcn-spirv`: only the known
  `images::point_sampling_emits_only_the_admitted_conversion_and_no_lerp` fails.
  `graphics/vulkan`: 242 passed.
- `--include-ignored` on the runtime library (`htile`, `depth_block`, `colour_block`: 58 passed)
  and on `draws` (`htile`, `z16`, `d16`, `depth_bounds`, `z_read_only`: 43 of 45 passed). The two
  failures, `htile_deferred::resident::gpu_resident_cross_submit_cpu_invalidation_and_flip` and
  `gpu_resident_review5_refused_admission_materializes_completed_versions`, are allocation
  accounting assertions; both pass when run alone, the same parallel-run behaviour the ln19 note
  records on main.
- Celeste r25/r26 captures (method of the ln14 handoff, external harness): r25 8 frames, r26 12
  frames, 26 distinct programs. All 26 SPIR-V modules and 26 specialisation key maps are
  byte-identical between `593f454a` sources and this branch. No capture draw has HTILE, a CB/DB
  block mode or a FAST_CLEAR target (identical classification before and after); the 40 Z_16
  draws have no HTILE, so no Celeste draw takes a changed path. No capture bytes entered the
  repository.
