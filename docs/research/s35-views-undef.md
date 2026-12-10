# S35: shaped views without a hardware route, undefined VGPRs kept in lanes that never return (Little Nightmares ln31)

2026-12-10; bead `op-1y2.22`. Worktree `s35-views-undef`, branch `port/s35-views-undef`, base
main `bdbe8d7e`. No architecture or ADR files changed. No VM, console or board job ran. The board
was only read. The repository holds no Sony code, shader bytes or disassembly. The tests use
hand-written programs.

## Inputs

Run ln31. The logs were read on the board (`~/op-private/s35-ln31`). The last summary window of
the backend log has these two shader refusals as the largest:

| Refusal | Count |
|---|---:|
| `array, cube, volume or BASE_LEVEL view has no native hardware route; no software sampling` | 546 |
| `undefined initial register` | 646 |

The backend logs at most 256 refusal classes, so only seven compile refusals have a program
address. The shapes were found with a read-only, low-priority scan of the title's own paks on the
board, with the scratch scanner from ln28 (outside git; it left no files on the board). The
programs were disassembled with `opgpu_gcn::disasm` and translated offline on the Mac: shaped
views with the runtime planner and `GraphicsAbi`, undefined registers with the `StateAbi`
harness. These probes were not committed.

## Family 1: shaped views, 546 refusals

### Programs and patterns

All refused instructions are in pixel shaders with DA clear. The `gpu-requirements.json`
inventory over the whole run gives this ranking by instruction:

| Instruction | Draws |
|---|---:|
| `image_sample_l`, 4 channels | 321 |
| `image_sample_l`, 3 channels | 129 |
| `image_sample`, 4 channels | 98 |
| `image_sample_lz`, 1 channel | 72 |
| `image_sample_c_lz`, 1 channel | 37 |

The logged sites are UE4's reflection environment (a cube sampled with explicit LOD after
`v_cubeid`/`v_cubesc`/`v_cubetc`/`v_cubema`), a 30-dword cube fetch at a fixed face and LOD, the
point-light shadow PCF (five `image_sample_c_lz` taps on a 16-bit UNORM depth cube) and the
translucency volume injection.

The planner's fallback histogram (backend log, `phase=textures`, final) has no `shape_feature`,
`address_mode`, `descriptor_limit`, budget or tiling reason. The shaped route's own checks
(`shaped.rs`: cube wrap, volume Z filter, border colour) therefore did not cause any ln31
refusal. Offline planning of each T#/S# profile from the inventory gives two causes:

| Planner reason | Profile | ln31 draws |
|---|---|---:|
| `native_anisotropy_instruction_or_lod` | Cube with a mip chain (512, 10 levels) and an 8x anisotropic S# (clamp to last texel), sampled with explicit LOD or LOD zero | ~509 |
| `native_comparison` | 16-bit UNORM depth cube (256 and 512), compare S# LESS, `image_sample_c_lz` with DA clear | 37 |

### Hardware semantics

- Anisotropy with an explicit LOD. Mesa (radeonsi, RADV, ACO) never programs an anisotropic
  sampler for `textureLod`. The only related rule is `sici_fix_sampler_aniso`
  (`ac_nir_to_llvm.c`, `radv_nir_lower_descriptors.c`): anisotropy is turned off when
  BASE_LEVEL equals LAST_LEVEL. No public source (Mesa, GCN3 ISA guide, CIK register
  reference) says how the texture unit combines MAX_ANISO_RATIO with a LOD given by the
  instruction. The host's anisotropic filter with an explicit LOD is therefore not a proven
  match. ADR-019 accepts the host's anisotropic level selection only for implicit LOD on
  plain 2D views (owner decision 2026-12-09).
- Comparison on a cube. `ac_build_sampler_descriptor` programs the compare function, the clamp
  modes and `DISABLE_CUBE_WRAP`. radeonsi's `si_nir_clamp_shadow_comparison_value.c` states that
  on GFX8 and GFX9 TC-compatible HTILE promotes Z16 and Z24 to Z32_FLOAT, so the driver clamps
  the reference value itself. This implies that the hardware clamps the reference to [0, 1]
  for a fixed-point depth format. The existing software compare does not clamp it. Host D16
  compare precision and PCF at cube edges and corners have no evidence either.

### Change

The refusal now names the planner's reason, as the host-decoded and anisotropy refusals already
do (`NativeReason::shaped_refusal`):

    array, cube, volume or BASE_LEVEL view has no native hardware route (native_anisotropy_instruction_or_lod); no software sampling

The runtime's refusal counters are keyed by the message, so the next run splits the 546 by
cause. The bare message stays only where the ABI gives no reason. The runtime test
`shaped_routes_refuse_unadmitted_features_and_never_fall_back_to_software` now also checks that
the message names the label.

### Owner decisions and the implementation (2026-12-10)

The owner chose option A for both profiles. ADR-019 and chapter 09 carry the amendments (main
`f6ed3166`). Round 2 of this branch implements them on the shaped route:

- Anisotropy with an explicit level. `shaped.rs route_reason` admits an anisotropic S# for
  `image_sample_l`, `_lz` and their compare forms. The planner binds the host sampler with the
  guest's ratio cap (`max_anisotropy`, 2 to 16). The shader still selects the level and blends
  levels exactly; the host's filtering of that level is the accepted gap. With an implicit
  level the shaped route computes the isotropic GCN LOD itself, which is not the host level
  selection the original gap admits, so `image_sample` with an anisotropic S# on a shaped view
  keeps `native_anisotropy_instruction_or_lod`. The same holds for the plain 2D explicit-level
  forms (`native.rs`, `host.rs`), which this round does not change.
- Compare on a 16-bit depth cube (`shaped.rs depth16_cube_compare`). Admitted: one cube (no cube
  array), `IMG_DATA_FORMAT_16` UNORM, DMASK 1 read through DST_SEL X, normalized coordinates,
  no offset, bias, gradient or gather, and one level per sample (point or no mip filter, LOD
  zero, or a single-level view). The planner binds a `D16_UNORM` cube with the guest's compare
  function (`SampleType::NativeDepth`; the host declares a depth `DimCube` image). The shader
  clamps the reference to [0, 1] with `FClamp`, then samples with
  `OpImageSampleDrefExplicitLod` at the GCN coordinates of the shaped route. A compare on any
  other view or format keeps `native_comparison`.
- `opgpu_vulkan::texture` accepts `D16_UNORM` wherever it accepted `D32_SFLOAT` as depth
  storage for a comparison sampler (layout, aspect, upload barrier, format list).

Tests (`graphics/runtime/src/shader_shaped_tests.rs`):

- `explicit_level_anisotropy_and_d16_cube_compares_plan_and_refuse_by_name` (host):
  `image_sample_l`/`_lz` on a mip-mapped cube with an 8x S# plan one binding with
  `max_anisotropy` 8 and translate; `image_sample` keeps the anisotropy refusal. A D16 cube
  `image_sample_c_lz`, linear and 2D-thin tiled, plans a `NativeDepth` D16 binding whose
  bytes are the guest texels face by face, and the module holds one `FClamp` of the
  reference to the constants 0 and 1 (removing the clamp fails this test). An RGBA8 cube
  compare, a linear mip blend of a D16 cube, DMASK 2, DST_SEL Y, a D16 cube array, an
  offset and a bias keep `native_comparison`. Tile index 0 (the depth micro order of the
  title's shadow cubes) is covered with linear and 2D thin.
- `integer_shaped_views_with_an_anisotropic_sampler_refuse_by_name` (host): UINT and SINT
  cubes with an 8x ANISO_POINT sampler refuse `image_sample_l`/`_lz` as anisotropy; the
  same sampler without the ratio cap plans (removing the check fails this test).
- `shaped_gpu_d16_cube_compare_clamps_the_reference` (MoltenVK): references -0.5 and 1.5
  against 0 and 0xffff texels (LESS fails, LEQUAL passes, the clamped results), interior
  references against 0x4000/0x8000 texels, DA set and clear, linear, 2D thin and tile index 0. MoltenVK clamps
  as well, so this test alone does not detect a missing clamp; the host test does.
- `shaped_gpu_explicit_level_anisotropy_matches_isotropic_at_the_level` (MoltenVK): explicit
  levels 0, 1 and 2 of a mip-mapped cube with the 8x S# match the isotropic S# within 2/255
  per channel on interior texels, and the level sentinel is exact.

Corpus effect: offline planning of the four logged programs with the ln31 profiles (RGBA16F
cube 512 with ten levels and the 8x S#; D16 cubes 256 and 512 at tile index 0, 2D thin and
linear with the LESS S#) plans every `image_sample_l`/`_lz` and `image_sample_c_lz` site
(before: `native_anisotropy_instruction_or_lod` and `native_comparison`). The offline harness
has no draw state (interpolation, exports, the other sites' bindings), so full translation of
these programs is left to the next run.

## Family 2: undefined initial registers, 646 refusals

### Programs and patterns

| Stage | Program | Register | Draws |
|---|---|---|---:|
| VS | 0x884fe7000 | `Vgpr(8)` | 407 (inventory, `shader_translation`, stage Vs) |
| PS | 0x884f5b000 | `Vgpr(13)` | the rest of the 646 (only PS logged) |

PS 0x884f5b000 is the translucency volume injection PS of `s35-ps-ancillary.md` (LINEAR_CENTER
in v0 and v1, ANCILLARY in v2). The pak scan has 236 distinct PS programs that read ANCILLARY.
They use LLVM's kill outside WQM:

    s_and_b64     vcc, vcc, exec
    s_andn2_b64   live, exec, vcc
    s_cbranch_scc0 <exit>
    s_mov_b64     exec, live

After it, the first writes of many VGPRs are predicated writes under the exact live mask,
without WQM. They keep the old value in the lanes outside EXEC: the killed lanes and the lanes
outside the launch EXEC. In some programs the first write is in a block after a per-lane `if` or
`if`/`else` (`s_and_saveexec_b64`, `s_andn2_b64 exec, vcc, exec`, `s_mov_b64 exec, saved`), or
after the join of a uniform branch. None of these programs has `s_wqm_b64`. Every later EXEC
write narrows EXEC or restores a saved copy of an EXEC that held no more lanes.

The existing rule of `s35-ps-ancillary.md` admits such a kept value only under the WQM of a
tested kill mask (`Flow::live_quads`). Under the exact live mask, a lane outside EXEC may be a
helper lane of a live quad, which may enter EXEC again with WQM.

### Semantics and proof

A VALU instruction writes only the lanes in EXEC. A vector compare writes 0 for a lane outside
EXEC (GCN3 guide, section 3.9). What a VOP3b carry-out writes for such a lane is an open
question of the interpreter, but it is not computed from that lane's VGPRs either. Exports, vector memory and LDS act only for lanes in EXEC. The
translator refuses `v_readlane_b32`, `v_writelane_b32` and `v_readfirstlane_b32`. A derivative
over a quad with a member outside EXEC fails the draw by name (`Fault::ImageQuad`). Therefore a
lane's VGPRs are observed only while the lane is in EXEC. If a lane is outside EXEC at a
predicated write and stays outside EXEC to the end of the program on every path, the value it
keeps is never observed. Any value is then exact, including the 0 the module starts it with.

`scc_mask::outside_exec_stays_out` proves this. It is the forward dataflow of the W3 proof
(`Dead`, `scc_mask.rs`), with two differences:

- The dead lanes are the lanes outside EXEC at the write. They are single lanes, not whole
  quads, so `s_wqm_b64` ends the fact.
- EXEC must be 0 in them before every reachable instruction, not only at accesses. A call,
  return, message or cross-lane instruction on the way makes the proof fail.

The fact starts with EXEC and with every register that holds the same value as EXEC at the write
on every path from the entry. A small must-analysis finds these registers (`copies`): classes of
registers with equal values, which `s_mov_b64` and the saved copy of `*_saveexec_b64` join and
any other write leaves. With it, `s_mov_b64 exec, live` at the end of the program and
`s_mov_b64 exec, s[...]` after a nested `if` keep the fact. Loops need no special case: the
facts only shrink until they are stable.

`Ctx::kept` uses the proof for a VGPR that is not yet written on every path and not yet
observed. The result is cached per instruction. The proof is about the hardware's lanes, so it
also holds under per-lane control flow: the write selects by the invocation's own EXEC bit there
too. It is not used under VSKIP or in a subroutine.

### Tests

`graphics/gcn-spirv/tests/scc_mask.rs`:

- `an_undefined_vgpr_kept_in_lanes_that_never_return_to_exec_is_not_observed`: writes under the
  exact live mask after a kill; writes after a per-lane `if` whose join restores EXEC from the
  saved copy, with the live mask restored once more before the export (copies across blocks);
  and writes under the launch EXEC with no EXEC write. For each, three waves with dead lanes:
  the module agrees with the interpreter run from 0, and the interpreter's exports do not
  change with garbage in the registers.
- `an_undefined_vgpr_kept_where_lanes_outside_exec_may_matter_is_refused`: WQM entered again
  after the writes, an `else` arm that reads what the `if` arm kept (the interpreter's exports
  change with garbage there, so the value is observed), and `s_mov_b64 exec, -1` after writes
  under the launch EXEC. All three stay refused as undefined reads, and all translate when the
  registers are defined.

`graphics/runtime/tests/draws.rs`, `full_entry_exec_never_supplies_undefined_sources_or_survives_narrowing`:
with `GraphicsAbi`, a predicated first write after `s_mov_b64 exec, 1` now translates when
EXEC is never widened again, and stays refused when `s_mov_b64 exec, -1` and a read of the
register follow.

`graphics/gcn-spirv/src/scc_mask.rs`,
`lanes_outside_exec_stay_out_only_without_widening_cross_lane_reads_or_calls` (round 2,
review nit 2): the write in a loop (admitted; refused when the loop body sets
`exec = -1`), `v_readlane_b32`, `ds_swizzle_b32` or a call after the write (refused), a join
where only one path keeps the copy of EXEC that is restored later (refused; admitted when
both keep it), and `v_cmpx` narrowing before and after the write (admitted). The CFG and
the EXEC copies are computed once per translation (`scc_mask::Whole`, review nit 1).

Mutations that each make a test fail: `s_wqm_b64` keeping the fact for single lanes (WQM case
admitted), no copy classes (the join case refused), EXEC checked only at accesses (WQM case
admitted).

### Corpus effect

The 236 ANCILLARY PS programs, translated offline with the launch layout of the injection draws
(v0 to v2 defined, v3 and up undefined), the launch EXEC active (as `GraphicsAbi`) and no
register dump at the end:

| Rule | Translate | First refusal |
|---|---:|---|
| main (`live_quads` only) | 74 | `Vgpr(10)` 54, `Vgpr(8)` 27, `Vgpr(4)`, `Vgpr(13)`, `Vgpr(11)` 19 each, `Vgpr(12)` 16, `Vgpr(9)` 8 |
| this change, copies of EXEC in the write's own block only | 74 | (later registers) |
| this change, copies on every path from the entry | 107 | `Vgpr(21)` 54 and others |
| this change, with copy classes | 236 | none |

The probe binds a plain 2D T#. A draw can still refuse later on a planner reason of its real
textures.

### Celeste

The change cannot alter a module that translated before: `observed_first` only decides whether
an undefined register is an error or starts at 0, and the new message is only an error string.
Capture replay over r25 and r26 (`/private/tmp/op-s37/ln30b/io-celeste.rs`, external, read-only
captures): 26 distinct programs. The SPIR-V, the native-route modules and the specialization
keys are byte-identical to main `bdbe8d7e` (176 files, `diff -r` empty). Round 2 repeated the
replay against main `f6ed3166`: again 26 programs and 176 identical files (Celeste has no
anisotropic shaped view and no depth cube). The pak corpus gate (`validate_program` over the
71 556 scanned programs) gives identical output on `f6ed3166` and on this branch.

## What still refuses

- Anisotropic samplers with an implicit level on shaped views (`image_sample`, 98 draws in the
  ln31 inventory if all of them are anisotropic), and explicit-level anisotropy on plain 2D
  views: `native_anisotropy_instruction_or_lod`.
- Compares outside the D16 cube profile (cube arrays, other formats, offsets, bias, a linear
  mip blend): `native_comparison`.
- VS 0x884fe7000, `Vgpr(8)`, 407 draws. Its fetch subroutine is not in the paks, so the
  program could not be checked offline. If the vertex shader reads an attribute VGPR that the
  fetch subroutine does not write, the value is observed and the refusal is correct.
- Predicated first writes in an `if` arm followed by an `else` arm or a restore (lanes return
  to EXEC). None of the 236 programs needs it.
- The other planner fallbacks of ln31 are unchanged: `native_float_special`,
  `native_multilevel_lod`, `native_load_query_compare`.
