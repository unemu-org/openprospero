# S35: null pixel shader draws and DB clear enables

2026-12-08, branch `port/s35-null-ps`, starting revision `075d20f2`.

## Problem

In S35 ln18, Little Nightmares' ctx3 stopped at a UE4 `ShaderClear` draw:
DRAW_INDEX_AUTO with 3 RECTLIST vertices, `SPI_SHADER_PGM_LO/HI_PS = 0`,
CB_TARGET_MASK 0, DB_SHADER_CONTROL 0, DB_RENDER_CONTROL 2
(STENCIL_CLEAR_ENABLE), DB_DEPTH_CONTROL 0x771 (stencil ALWAYS, Z off),
DB_STENCIL_CONTROL 0x333 (REPLACE on every outcome), full stencil masks,
Z-only HTILE (DB_STENCIL_INFO.TILE_STENCIL_DISABLE). The ordinary draw path
read the pixel shader program at VA 0 and failed the submit with
`BadAddress { va: 0, len: 4 }`. Discovery mode did not turn the fault into a
skip because it was an address fault.

## Null pixel shader

PS address 0 is GNM's null pixel shader (`docs/research/port-drawstate.md`,
`DrawState::null_ps`). The draw runs with its VS alone:

- `vertex_only` (`graphics/runtime/src/draw.rs`) removes the PS from the
  stage list and clears the PS interpolation/export registers (input enables,
  NUM_INTERP, BARYC_CNTL, Z and colour export formats, PS_INPUT_CNTL). They
  hold CLEAR_STATE or an earlier draw's values; with no PS wave nothing reads
  them (ASSUMED, as in port-drawstate). The static gate
  (`DrawEngine::state_refusal`) applies the same transform.
- Admission: the draw needs a DB output (an enabled test or a clear enable),
  otherwise the existing `skipped_no_output_contract`. A bound colour target
  is refused as `skipped_null_ps_colour_output`: what the CB writes without a
  PS export is not specified. DB_SHADER_CONTROL fields that need a running PS
  (Z/stencil/mask export, KILL, COVERAGE_TO_MASK, EXEC_ON_HIER_FAIL,
  EXEC_ON_NOOP) are refused as `skipped_null_ps_shader_control`.
- The fragment stage is a host-built module, `shader::null_fragment`: no
  inputs, no colour output, and with a depth clear a FragDepth write of
  DB_DEPTH_CLEAR (DepthReplacing), the same contract as the guest-PS path's
  `GraphicsAbi::with_depth_clear`. The Vulkan pipeline layer always builds a
  VS+FS pair (pipeline keys, spill fallback, batched creation); for a pass
  whose colour writes are masked, an FS without outputs or side effects is
  observably the same as no fragment stage (Vulkan specification, "Fragment
  Shaders": without a fragment shader, depth comes from rasterization and
  colour is undefined). The depth-only scratch attachment of existing
  depth-only draws is reused unchanged.
- The PS slots of the launch (program address, user data, parameter block)
  carry address 0, no user data and an alias of the VS parameter block,
  which the host FS never reads.

`spill::register_array` returns a module without a Private `u32` register
pointer unchanged, as it already did for a module without register variables.

## DB_RENDER_CONTROL clear enables

DEPTH_CLEAR_ENABLE and STENCIL_CLEAR_ENABLE were already implemented on main
for draws with a guest PS (`validate_db_render`, `stencil_state`,
`with_depth_clear`, and HTILE expansion in `draw_htile.rs`); the null-PS path
reuses them unchanged. Sources, already cited at `validate_db_render`:

- AMD CIK 3D register reference, DB_RENDER_CONTROL, DB_DEPTH_CLEAR,
  DB_STENCIL_CLEAR, DB_RENDER_OVERRIDE(2):
  https://docs.amd.com/v/u/en-US/CIK_3D_registers_v2
- Mesa radeonsi `si_clear.c` (`gfx6_clear`): it sets the clear enables and
  values around a `util_blitter` draw whose DSA state is ALWAYS with REPLACE
  and full write masks; `si_state.c` emits the two bits into
  DB_RENDER_CONTROL:
  https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/radeonsi/si_clear.c
- gfx7.json field definitions:
  https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/registers/gfx7.json

The clear is a covered-sample operation: clipping, scissor and culling still
apply. Stencil writes DB_STENCIL_CLEAR[7:0] by REPLACE; depth writes
DB_DEPTH_CLEAR. Only the form the public sources describe is admitted, and
these stay named refusals: a conditional test (`skipped_depth_clear_conditional_test`),
a clear without its writable test, a partial stencil write mask, a read-only
view, a missing or out-of-range clear value, KILL or DEPTH_BEFORE_SHADER with
a clear, other DB_RENDER_CONTROL bits and non-inert render overrides. HTILE
with combined Z/stencil metadata stays `skipped_htile_combined_z_stencil`; the
Z-only HTILE profile (ln18) is admitted. A draw that never touches Z (the
ln18 stencil clear) leaves a cleared HTILE tag and its plane bytes as they are.

## Discovery: unreadable shader programs

In discovery mode a failed host read of a shader program or fetch subroutine
whose cause is its address (`Fault::BadAddress`) is a skip of that packet
alone, `skipped_shader_program_unreadable`, with the stage and address in the
skip's detail. This covers VS/PS programs and fetch subroutines of the draw
path (`DrawEngine::program_read_fault`) and compute programs
(`compute::run`). Nothing is committed before these reads. Outside discovery
the submit still fails with the address fault, and guest memory accesses keep
failing the submit in both modes. ES/GS programs of the staged path
(`gs::prepare_stage`) are not converted yet.

## Validation

- `tests/draws.rs` (`draw_coverage`): admission of null-PS Z, stencil and
  combined clears on triangles and RECTLIST and of the ln18 register state,
  stale PS registers ignored, named refusals with pixels and EOP preserved,
  `spirv-val` of the host fragment module (native and spill), discovery skip
  of an unmapped VS or PS address.
- `gpu_null_ps_depth_stencil_clears` (ignored, Vulkan): passed on MoltenVK.
  Z, stencil and combined clears over Z-only HTILE, on triangles and RECTLIST,
  and the ln18 stencil clear with an expanded and a cleared HTILE; covered
  samples take the clear values, uncovered ones and colour are unchanged.
- `tests/compute.rs`: discovery skip of an unmapped compute program address.
- Celeste: draws without a null PS take the unchanged path (no SPIR-V, ABI or
  key input changed for them).
