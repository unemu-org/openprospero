# S35: PS ANCILLARY layer, VCC after a saved EXEC, undefined VGPRs kept in dead quads (Little Nightmares ln30)

2026-12-09; bead `op-1y2.22`. Worktree `s35-ps-ancillary`, branch `port/s35-ps-ancillary`, base
main `a48feda2`. No architecture or ADR files changed. No VM, console or board job ran. The board
was only read. The repository holds no Sony code, shader bytes or disassembly. The tests use
hand-written programs.

## Inputs

Run ln30 (main plus `fix/s35-texture-thrash`). The logs were read on the board
(`~/op-private/s35-ln30`). The last summary window of the backend log has these shader
refusals:

| Refusal | Count | Programs named in the log |
|---|---:|---|
| `PS system input (ANCILLARY)` | 364 | PS 0x8853e4c00, PS 0x884f5b000 |
| `s_cbranch_vcc* on a VCC not proven uniform (decision O-3)` | 441 | PS 0x8a814c000 and 0x8a814e000 (dword 296), VS 0x8a814a000 (dword 284) |
| `undefined initial register` (`Vgpr(13) is read before it is written`) | 33 | PS 0x884f63000 (VS 0x88538bc00) |

The captures hold no shader bytes. The shapes were found with a read-only, low-priority scan of
the title's own paks (`global.bin`, `mats.bin`, `pmats.bin`) on the board. The scanner was the
scratch crate from ln28, outside git, and it left no files on the board. The programs were
disassembled with `opgpu_gcn::disasm` and translated offline with the `StateAbi` test harness
(the "probe" below; it ran on the Mac and was not committed).

## Family 1: ANCILLARY, 364 refusals

### Pattern

The refused draws are UE4's translucency lighting volume injection. Each draw is GS-layered
(`VGT_SHADER_STAGES_EN` 0xb0, copy-shader route of `s35-gs-layer.md`) and writes two RGBA16F
targets of a 64-slice volume. `SPI_PS_INPUT_ENA` = `SPI_PS_INPUT_ADDR` = 0x2020: LINEAR_CENTER
(I, J in v0 and v1) and ANCILLARY (v2).

The pak scan found 128 distinct PS programs that read ANCILLARY. Every one of them reads it only
as `v_bfe_u32 vX, v2, 16, 11`: the render target array index. Some of them extract into v2
itself. Others extract into another VGPR and later overwrite v2 completely. Some run
`s_wqm_b64 exec, exec` first. None of them reads the sample number or the primitive type bits.

### Semantics

- CIK 3D register reference, `SPI_PS_INPUT_ENA.ANCILLARY_ENA` (bit 13): "Render target array
  index[26:16], Iterated sample number[11:8], Primitive type[1:0]".
- Mesa `ac_nir_lower_intrinsics_to_args.c` and `radv_nir_lower_abi.c` lower `load_layer_id` to a
  bitfield extract of the ancillary argument from bit 16 (13 bits before GFX12), and
  `load_sample_id` to bits 8..11.
- With `PA_CL_VS_OUT_CNTL.USE_VTX_RENDER_TARGET_INDX` the copy shader's layer selects the slice
  (`s35-gs-layer.md`). On the host that layered route writes `BuiltIn Layer` from the VS. In the
  fragment stage, `BuiltIn Layer` is then the same index, and the layer admission keeps it below
  the view's slice count. So the host has bits 26:16 exactly, but only in a layered draw.

### Change

- New `graphics/runtime/src/shader_ancillary.rs`, `ancillary_layer_only(program, v)`: a proof
  over the program's entry block. The ANCILLARY VGPR must be read only by a
  `v_bfe_u32 d, v, 16, w` (w from 1 to 11, no modifiers) before the program writes it, or before
  it reaches the end of the block. The proof allows `s_wqm_b64 exec, exec`. Any other EXEC write,
  any `v_cmpx`, any other reader (VALU, VINTRP, memory, export, LDS, FLAT; a lane operation or
  `v_mac` that reads its destination) ends it as "not proven". So does any `v_movrel*`, which
  reads or writes the VGPR at its named register plus M0 (review 1).
- `shader.rs`: the PS initial value of an ANCILLARY VGPR is `Layer << 16` (an `Input` `i32`
  `BuiltIn Layer`, Flat, capability `ShaderViewportIndexLayerEXT`). This happens only when the
  proof holds and the draw is GS-layered (`with_layer`). Bits 11:8 and 1:0 are then 0. The proof
  guarantees that the program never reads them. The compilation key already carries
  `LayerOutput`.
- Still refused by name: `PS system input (ANCILLARY)` for every other reader (sample id,
  primitive type, the whole word), and `PS system input (ANCILLARY) outside a layered draw`.

### Tests

- `shader_ancillary.rs` unit tests: the extract shapes (into v2 or into another VGPR followed by
  a full overwrite, after `s_wqm_b64 exec, exec`) are proven. Other observations are not proven:
  a plain move, the sample number bits, more than the 11 index bits, the word left in v2 to the
  end of the block, writes that also read v2 (`v_mac`, `v_add`, `v_interp_p2`), a narrowed EXEC,
  and M0-relative access (`v_movrels`, `v_movrelsd` reading v2, `v_movreld` based at v2).
- `shader_shape_tests.rs`, `ancillary_render_target_index_reads_the_host_layer`: refused outside
  a layered draw, different compilation keys for layered and non-layered draws, spirv-val passes
  with `BuiltIn Layer` and without the Geometry capability, and a `v_mov_b32 v4, v2` is still
  refused.
- `tests/gs_draws.rs`, `layered_pixel_shader_reads_its_layer_from_ancillary` (ignored, needs
  host Vulkan; passed on MoltenVK): a layered draw whose PS writes `0.2 * layer` from the
  extract. Each slice gets its own value, in faithful and resident mode.

Offline, the proof holds for all 128 pak programs.

## Family 2: O-3 after a saved and restored EXEC, 441 refusals

### Pattern

- PS (0x8a814c000, 0x8a814e000; same volume draws). After the W3 kill (EXEC = WQM of the live
  mask `T`), a per-lane `if`, or an `if`/`else`, saves EXEC with
  `s_and_saveexec_b64 s[..], vcc` (or `vcc, vcc`), runs its arms, and restores EXEC with
  `s_mov_b64 exec, s[..]` at the join. Then `v_cmp_lt_f32_e64 vcc, sN, 1.0; s_cbranch_vccz`
  (dword 296) runs on a constant-buffer value.
- VS (0x8a814a000), without a kill: a straight-line
  `s_and_saveexec_b64 vcc, vcc; ...; s_andn2_b64 exec, vcc, exec; ...; s_mov_b64 exec, vcc`, then
  `v_cmp_lt_f32_e64 vcc, s0, 0.5; s_cbranch_vccz` (dword 284), and later
  `s_and_b64 vcc, exec, s[..]` on a uniform compare result.

The 441 refusals do not need a new proof. Two copies of EXEC were not tracked:

1. The kill fact (`Flow::wave_nonzero`, `s35-vcc-uniform.md`) followed `s_mov_b64` and
   `s_wqm_b64` copies of `T`, but not the old-EXEC copy that `*_saveexec_b64` writes. After the
   restore, EXEC therefore lost the fact.
2. `mask::salu_end` marks every register that an SALU instruction writes as per-lane when the
   instruction reads a per-lane mask. `s_and_saveexec_b64 vcc, vcc` reads VCC (per-lane), so the
   saved word was marked per-lane. But the saved word is EXEC from before the instruction, which
   is a wave value when EXEC was one outside per-lane control flow. After the restore, EXEC was
   therefore per-lane, and decision O-3 refused the uniform compare under it.

### Semantics

GCN3 ISA guide, `S_AND_SAVEEXEC_B64`: `D = EXEC; EXEC = S0 & EXEC; SCC = (EXEC != 0)`. The
destination is the old EXEC, bit for bit. A save followed by `s_mov_b64 exec, saved`, with no
write of the saved pair between them, gives back that EXEC. Mesa ACO uses the same
`s_and_saveexec_b64` and `s_mov_b64 exec` pair for divergent if/else.

### Change

In `graphics/gcn-spirv/src/salu.rs`, outside per-lane control flow (`c.divergent() == 0`):

- When EXEC is in `wave_nonzero`, the saveexec destination joins the set (unless it is EXEC
  itself). When EXEC is in `live_quads` (family 3), the destination joins that set too.
- When both halves of EXEC are `Spread::Wave` and not diverged, the destination keeps
  `Spread::Wave` after `salu_end`.

Every other write of either half still ends both facts (`Ctx::set`). All other O-3 limits stay as
they were.

### Tests

- `tests/flow_props.rs`, `vcc_branch_after_an_exec_save_and_restore_is_wave_wide`: two shapes,
  a straight-line save/if/else/restore into VCC and a branched save into `s[6:7]` with
  `s_cbranch_execz`. Each is followed by a uniform compare, `s_cbranch_vccz`, a compare into
  `s[4:5]` and `s_and_b64 vcc, exec, s[4:5]`. There are 24 GPU runs against the interpreter, EXEC
  = 0 included. Still refused: the saved pair written in between, and a save/restore nested in a
  per-lane arm.
- `tests/scc_mask.rs`, `the_kill_fact_follows_a_saveexec_save_and_restore` (if, and if/else after
  a kill, against the interpreter for each live-wave pattern) and
  `a_saveexec_copy_written_before_the_restore_drops_the_fact`.
- Each test fails when its rule is removed.
- Pinned counts changed. Random structured programs: 8 more agree (O-3 refusals 58 to 50, agree
  177 to 185, 9 more diverged registers skipped; all agree with the interpreter). LLVM corpus:
  70 translate instead of 69 (O-3 refusals 9 to 7; the second program now stops at a later W3
  refusal).

Offline: on main the probe refuses 15 PS and 43 VS of the 72 pak programs with these shapes.
With the change, all 15 PS and 42 VS translate. The last VS fails only on the probe ABI's 64-VGPR
allocation.

## Family 3: undefined VGPR kept in dead quads, 33 refusals

### Pattern

PS 0x884f63000 (6 MRTs, depth, 4 interpolated inputs). The log names `Vgpr(13)` but has no
offset: the register is read in the module's prologue, as a value at wave start. The draw's
`SPI_PS_INPUT_ENA` is not in the capture.

The offline probe used all 15747 pak PS programs that export `mrt5`, with every VGPR from v10 up
undefined at launch (as `PsUnwritten` inputs are). On main, 746 of them refuse with "read before
it is written", 60 of those on v13. Each first read is a predicated write's old value, not a
read by the program. After a kill, under `s_wqm_b64 exec, live`, the first
`v_interp_p1_f32 vN, ...` (or `v_mov`, `v_mul`, `image_sample`) to an input-less VGPR keeps the
old value in the lanes outside EXEC. The translation reads that old value for the
`select(live, new, old)`, so the register counts as read at wave start.

### Semantics

GCN3 guide 3.9 (and 10.3 for VINTRP): a lane outside EXEC does not write its destination. On the
live side of a W3 branch, EXEC = WQM(`T`) leaves out exactly the lanes of quads where `T` is 0 in
all four lanes. These are the "dead" lanes of `scc_mask.rs`. Its proof shows that a dead lane is
out of EXEC at every export, store, atomic, LDS and FLAT access on every path from the branch.
Derivatives stay inside a quad, and cross-lane operations are refused (W1). So no value a dead
lane holds is ever observed, and whatever the old value is, the result is the same.

The one accepted exception, reads of killed quads (ADR-019 amendment 2026-12-09), is unchanged.
A dead lane in EXEC at a vector memory read may use such a value as an address. The read reaches
no output, and a host fault fails the draw by name, as before. No new gap is needed.

This is not true under the exact live mask (`s_mov_b64 exec, live`). A lane outside `T` may be a
helper of a live quad, whose values reach derivatives once WQM is entered again. It is also not
true before any kill.

### Change

- `regs.rs`: new flow fact `Flow::live_quads`, the 64-bit registers that hold WQM of a mask in
  `wave_nonzero`, or a copy of it. `s_wqm_b64` of a `wave_nonzero` mask creates it. `s_mov_b64`
  and `s_wqm_b64` of a member, and the saveexec copy, propagate it. Any write of either half ends
  it, and paths meet by intersection.
- `Ctx::kept(r)`: the old-value read of a predicated VGPR write. When EXEC is in `live_quads`,
  VSKIP is impossible, and the point is outside per-lane control flow with EXEC not diverged,
  that read does not count as an observation of the value at wave start
  (`RegFile::observed_first`). VALU writes, MIMG results, and `v_interp_p1`/`v_interp_mov` use
  it. `v_interp_p2` reads its destination as an operand and keeps the ordinary rule.
- `lib.rs`: in the prologue, an `AbiError::Undefined` register that was only read through
  `kept` starts at 0. Every other undefined register is refused as before. A register the ABI
  defines still gets its real value, so modules that never hit the new case are unchanged.

### Tests

- `tests/scc_mask.rs`, `an_undefined_vgpr_kept_only_in_dead_quads_is_not_observed`: a kill, then
  `s_wqm_b64 exec, live`, first writes of `v9` and `v2` (undefined at launch), then the exact
  live mask and an export of `v2`. The program translates and passes spirv-val. It agrees on the
  GPU with an interpreter run from 0 in three wave patterns with dead quads. The interpreter's
  exports do not change when the old values are garbage instead of 0. The test ABI's final
  register dump leaves out `v2` and `v9`: the dump reads them on the exit path too, which a pixel
  shader cannot do.
- `an_undefined_vgpr_kept_where_lanes_outside_exec_may_matter_is_refused`: the same writes under
  the exact live mask, and at launch without a kill, are refused as undefined. With the
  registers defined, both translate.
- Mutation checks: with `wave_nonzero` in place of `live_quads`, the exact-mask case is admitted
  and the second test fails. With the rule disabled, the first test fails.

Offline: of the 746 refusals, 719 now translate, and 59 of the 60 v13 programs translate. The
27 that are still refused all write under an exact live mask (`s_andn2_b64 live, exec, vcc;
s_mov_b64 exec, live`, no WQM).

## Celeste

The capture hook over r25 and r26 (`vcc_celeste_capture`, as in `s35-vcc-uniform.md`) was run
from main `a48feda2` and from this branch. All 150 artifacts (shader modules and frames) are
byte-identical. None of the rules adds per-frame work: they act while a shader is translated, and
the ANCILLARY layer input is declared only in modules that read it.

## What still refuses

- ANCILLARY: any read other than the render target index extract, any PS that reads it outside
  a GS-layered draw, and a sample-id read (`SampleId` would need sample-rate shading, which the
  host route does not request).
- O-3: compares of per-lane values, `v_cmpx`, compares after EXEC writes other than copies,
  WQM, or a restored save of the tested mask, compares in a per-lane region, and saved pairs
  written before the restore.
- Undefined VGPRs: a predicated write under the exact live mask (27 pak programs), any write
  before a kill under a sparse EXEC, `v_interp_p2` with an undefined destination, and every real
  read of an undefined input. Whether PS 0x884f63000 is one of the 59 can only be confirmed by the
  next run: the capture has no shader bytes and no `SPI_PS_INPUT_ENA` for that draw.
