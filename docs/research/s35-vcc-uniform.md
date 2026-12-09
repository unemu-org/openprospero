# S35: VCC branches after a kill, and launch-EXEC selects (Little Nightmares ln28)

2026-12-09; bead `op-1y2.22`. Worktree `s35-vcc-uniform`, branch `port/s35-vcc-uniform`,
base main `19522353`, rebased onto main `40d55cc7` (with `port/s35-exec-reads` and
`fix/s35-ln27-oom`) after review 1. No architecture or ADR files changed. No VM, console or board job; the
board was read only. No Sony code, shader bytes or disassembly are in the repository; the tests
use hand-written programs.

## Inputs

Run ln28 (main plus `port/s35-exec-reads` and `fix/s35-ln27-oom`, `int/s35-batch22`), logs
copied from the board to `/private/tmp/op-s37/ln28b/` (outside git). The backend log has one
summary window (`draws executed=9102`) and per-batch refusal lines after it. Totals:

| Refusal | Summary window | Batch lines | Total |
|---|---:|---:|---:|
| `s_cbranch_vcc* on a VCC not proven uniform (decision O-3)` (shader refusal) | 511 | part of 1477 `skipped_shader_compile` | at least 511 |
| `skipped_image_exec_coverage` | 588 | 809 | 1397 |
| `skipped_image_exec_mask` | 19 | 36 | 55 |

The log names each refused program once (code VA, offending dword and words). The captures hold
no shader bytes. The programs were found in the title's own shader binaries, from the read-only
pak scan of the owner's dump made for `s35-exec-reads.md` (`/private/tmp/op-s37/ln26/
pak-exec-shaders.txt`): by matching the per-dword instruction names of the skipped-draw records
in `gpu-requirements.json` (one exact match each), or, for programs without a record, by the
logged instruction words at their dwords (one match, or a few variants of one shape). They were
disassembled with `opgpu_gcn::disasm` in a scratch crate outside git.

## Family 1: O-3, 511 draws, 2 programs

| Program | Kill branch | VCC branch | Compare |
|---|---|---|---|
| PS 0x8853ecc00 | dw 46 `s_cbranch_scc0` | dw 74 `s_cbranch_vccz` | dw 68 `v_cmp_neq_f32_e64 vcc, s1, 1.0` |
| PS 0x8853e8400 | dw 46 `s_cbranch_scc0` | dw 58 `s_cbranch_vccz` | dw 53 `v_cmp_neq_f32_e64 vcc, s13, 1.0` |

Both are the same UE4 material shape. After the W3 kill (`v_cmp_gt_f32 vcc, 0, vX;
s_and_b64 vcc, vcc, exec; s_andn2_b64 s[16:17], s[16:17], vcc; s_cbranch_scc0 EXIT;
s_wqm_b64 exec, s[16:17]`), a constant-buffer value (`s_buffer_load_dwordx2`) is compared with
1.0 and the branch skips three `pow` blocks when it equals 1.0 (a gamma exponent). The sources are
an SGPR loaded from memory and an inline constant: the compare is uniform under the existing O-3
analysis. The refusal comes from EXEC: after `s_wqm_b64 exec, s[16:17]` EXEC is a per-lane mask,
and O-3 admits a uniform compare as a wave-wide VCC only under a wave-wide EXEC.

Classification of the VCC producers in ln28: 2/2 are compares of proven-uniform sources under a
per-lane EXEC on the live side of a kill. No loop counter, no `s_and_b64 vcc, exec, x` and no
per-lane compare reaches an O-3 refusal in this run.

### Proof

Under a per-lane EXEC `E`, a compare with uniform sources writes `VCC = E AND U`, with
`U = test ? -1 : 0` the same in every invocation (guide 3.9: lanes outside EXEC write 0). So
`VCC != 0` is `test AND E != 0`. This is the `s_and_b64 vcc, exec, U` case that 8c already
translates through the VCC shadow, where the answer "U is all ones" is exact once `E != 0` is
known. The existing source of that fact (`Flow::exec_kept`) holds only in an arm that lanes in
EXEC take. Here it comes from the kill:

- On the `T != 0` side of a W3 branch (`scc_mask.rs`), a wave the hardware runs there has
  `T != 0`. EXEC is then `wqm(T)` or `T`, which is not 0.
- Every invocation runs that side in the module, also those of a wave whose `T` is 0. All lanes
  of such a wave are dead, and `scc_mask.rs` proves that a dead lane is out of EXEC at every
  export, store, atomic, LDS or FLAT access on every path from the branch, both sides of every
  later branch included. Whichever way such a wave takes the VCC branch, it has no effect.

New fact `Flow::wave_nonzero` (64-bit registers that are not 0 in every wave that may still have
an effect): `scc_mask::tested_at_branch` names `T` when nothing after its writer in the block
writes it; `flow::cond` returns `Way::Kill` and the selection adds `T` on the `T != 0` arm only;
`s_mov_b64`/`s_wqm_b64` outside per-lane control flow copy it; any other write of either half
ends it (`Ctx::set`); paths meet by intersection. A non-`cmpx` compare with uniform sources under a
non-diverged per-lane EXEC in `wave_nonzero` keeps its per-lane mask write and also stores `test`
in the VCC shadow of its destination (`Flow::exec_and`). `s_cbranch_vcc*` reads the shadow as
before. The fact says nothing about the invocation's own EXEC bit, so it is separate from
`exec_kept` and does not feed `Ctx::proven_active`.

Still refused by name (`O-3`): a compare of a per-lane value, `v_cmpx`, a compare after any EXEC
write other than a copy or WQM of the tested mask, a compare in a per-lane region, a branch on a
VCC written in another region instance, and everything without a W3 kill before it.

## Family 2: EXEC coverage, 1397 draws, 9 programs

| Program | Offending | Shape | Recorded draws |
|---|---|---|---:|
| PS 0x884ff4000 | dw 27 `v_cndmask_b32_e64 v6, v2, -v2, s[24:25]` | uniform select | 126 |
| PS 0x8843f6a00 | dw 24 `v_cndmask_b32_e64 ..., s[18:19]` | uniform select | 42 |
| PS 0x8853e1800 | dw 24 `v_cndmask_b32_e64 ..., s[18:19]` | uniform select | 31 |
| PS 0x8853dac00 | dw 24 `v_cndmask_b32_e64 ..., s[18:19]` | uniform select | not recorded |
| VS 0x8853de400 | dw 58 `v_cndmask_b32_e32 v11, -1, v11, vcc` | uniform select | not recorded |
| PS 0x884764000, 0x88476e000 | dw 48 `s_nor_b64 vcc, vcc, s[..]` | NOR predicate | 1 |
| PS 0x8846c2000, 0x885bdc000 | `s_not_b64 vcc, s[..]` | NOT predicate | not recorded |

"Recorded draws" is the skipped-draw record table (it overflowed at 4096 signatures, so these
are a sample: 199 of its 200 `skipped_image_exec_coverage` records are uniform selects).

The uniform select is a `switch` on a constant-buffer value (cube-face selection in the PS,
an index wrap in the VS): `s_cmp_eq_i32 sN, k; s_cselect_b64 s[a:a+1], exec, 0;
v_cndmask_b32 ..., s[a:a+1]`, then `s_or_b64 vcc, vcc, s[a:a+1]; s_cbranch_vccnz`. None of the
five programs widens EXEC: no `s_wqm_b64`, explicit-LOD samples (`image_sample_l`,
`image_sample_lz`) only. `s35-exec-reads.md` admitted the `s_cselect_b64` under an
EXEC-independent SCC (the mask is `{Exec0, 0}`) and left the per-lane read refused because of
helper lanes.

### Proof

`v_cndmask_b32` (and the carry-in operands) read the mask's bit of the own lane. The host starts
EXEC at all ones in every invocation (`GraphicsAbi::initial`), so its `Exec0` bit is 1 everywhere.
In the guest, a lane the instruction writes is in the current EXEC. If EXEC is within the launch
EXEC (`Exec0`, 0, or a predicate bounded by them: no WQM and no all-ones write since launch), that
lane is a launch lane and its `Exec0` bit is 1 as on the host. Lanes outside the launch EXEC
(PS helper lanes, VS lanes without a vertex) are not written by the guest; on the host the helper
invocations run the select as live lanes, exactly as they run every other vector instruction
(the existing host-helper model, `s35-exec-wqm.md`, "Where the host EXEC differs"). Under a
WQM-widened EXEC a helper lane is written in the guest with bit 0 and on the host with bit 1, and
derivatives can see it: still refused. The constants 0 and all ones are exact in every lane.

Change in `MaskPatterns::independent_reads`: a predicate operand may also have members
`Const(0)`, `Const(u64::MAX)`, and `Exec0` when every member of the current EXEC fact is
within the launch EXEC. This overturns the Review 4 test case "saved EXEC is not a cndmask
predicate" for the un-widened case; the case now runs after `s_wqm_b64 exec, exec` and is still
refused there.

The `s_cselect_b64` of these programs is admitted by `port/s35-exec-reads` (main `40d55cc7`).
Its test `coverage_cselect_joins_whole_masks_under_independent_scc` listed the per-lane read of
`{EXEC, 0}` as refused; after the rebase that case is in its admitted list.

### Not changed

- NOR/NOT predicates (4 programs, 1 recorded draw): `!(P | Q)` and `!S` have bits on lanes
  outside EXEC, and their own SCC or a branch before the following AND with EXEC sees them. They
  need the bounded/unbounded predicate split described in `s35-exec-reads.md`; not done here.
- `skipped_image_exec_mask` (55 draws, one PS 0x8843fd600): `s_andn2_b64 s[16:17], vcc, exec`
  at dw 18 reads VCC, whose low half nothing in the program wrote before (the prologue only
  sets `vcc_hi`); the program also has a scalar loop (dw 22 to 35). Unrelated to both families.

## Tests

Hand-written programs only.

- `gcn-spirv/tests/scc_mask.rs`, `uniform_vcc_branch_after_a_kill_agrees_with_the_interpreter`:
  the kill of `top_kill` with `v_cmp_neq_f32_e64 vcc, s0, 1.0; s_cbranch_vccz` over the move
  that feeds the export, for both kill polarities (`s_cbranch_scc0` and `scc1`), s0 = 1.0, 0.0
  and 2.0, and six lane patterns (all live, dead quads, one live lane, a sparse launch EXEC,
  all dead): 36 runs on the GPU (MoltenVK) against `gcn::interp`, whole final state and
  exports. In the all-dead wave the hardware took the exit; the module's compare wrote
  VCC = 0 there, which the test sets in the interpreter's state before comparing (no output
  reads it); everything else agrees.
- `vcc_branches_after_a_kill_outside_the_proof_are_named`: a compare of `v0`, a `v_cmpx`, and a
  compare after `s_and_b64 exec, exec, s[4:5]` keep the O-3 refusal; the plain compare compiles.
- Without the shadow store both tests fail (checked by disabling it).
- Review 1 additions, each failing under the matching mutation of the rule:
  `the_kill_fact_follows_s_mov_b64_copies` (tested mask copied to `s[6:7]`, then to EXEC;
  16 GPU runs against the interpreter; fails without the copy rule),
  `a_merge_with_a_path_without_the_kill_drops_the_fact` (the kill inside a wave-uniform arm,
  the VCC branch after the merge refuses with O-3; fails with a union join),
  `a_write_of_exec_hi_alone_ends_the_kill_fact` (`s_mov_b32 exec_hi, 0` then the compare
  refuses with O-3, the write itself is admitted; fails when only a low-half write ends the
  fact), and `a_uniform_compare_into_an_sgpr_pair_after_a_kill` (`v_cmp_neq_f32_e64 s[6:7]`
  agrees with the interpreter in 8 runs; a branch on `s_mov_b64 vcc, s[6:7]` refuses with
  O-3, since the shadow is not carried by the copy).
- `runtime/src/textures.rs`, `coverage_launch_exec_selects_while_exec_stays_within_the_launch`:
  a saved EXEC read by `v_cndmask_b32_e64` and `_e32` (VCC), also under a saveexec-narrowed
  EXEC, is admitted; after `s_wqm_b64 exec, exec` or `s_mov_b64 exec, -1` it is refused at the
  read. The Review 4 case in `coverage_allowlist_rejects_dead_arithmetic_memory_and_special_
  destinations` now runs after WQM.

Suites (`CARGO_TARGET_DIR=/private/tmp/op-s37/vcc-target`, `cargo test --lib --tests`, Rust
only, logs in `/private/tmp/op-s37/ln28b/`):

- `graphics/gcn-spirv`: every suite passes except `tests/images.rs::point_sampling_emits_only_
  the_admitted_conversion_and_no_lerp`, which fails the same way on untouched main `19522353`.
- `graphics/runtime`: every integration suite passes (draws 161 passed, 203 ignored); library
  605 passed, 1 failed: `vhost::tests::profile_sync_logs_rejections_once`, the known failure on
  main.

Evidence outside git (temporary test modules, removed):

- The two LN O-3 programs from the pak scan, translated with the test ABI (one T#/S#, every
  scalar load declared draw-validated): main `19522353` refuses them at dw 74 and dw 58 with the
  O-3 error, as in ln28; this branch translates both.
- The coverage gate over the 14,357 image programs of the pak scan, on `int/s35-batch22` (what
  ln28 ran) with and without this hunk (it applies there without conflict): 10 programs change,
  all from `v_cndmask_b32` refusals: 7 are admitted, 2 stop at `v_readfirstlane_b32` and 1 at a
  loop. No other program changes. The one `v_cndmask_b32` refusal left reads `{Exec0, 0}` after
  `s_wqm_b64 exec, exec`. Of the ln28 programs, PS 0x884ff4000, 0x8843f6a00, 0x8853e1800 and
  VS 0x8853de400 pass the gate; PS 0x8853dac00 now stops at `skipped_graphics_loop`; the NOR,
  NOT and `exec_mask` programs are unchanged.

## Celeste

Method of `S35-LN14-SMALL-HANDOFF.md`: the capture-replay audit (temporary test module, removed)
over Celeste captures r25 and r26 translates every captured program (straight and branch paths,
native-texture route included) and dumps the SPIR-V, compilation keys, texture plans and the
admission dump of every draw. Run on main `19522353` and on this branch: 150 artifacts each,
`diff -r` identical (r25: 8 frames, 14 programs; r26: 12 frames, 12 programs).

No per-frame cost: both changes run where a program is translated or its EXEC masks are checked,
which the runtime caches per program; no draw-time or submit-time path changed.
