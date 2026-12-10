# S35: draw refusals of Little Nightmares ln30 (complemented predicates, 32 KiB programs)

2026-12-09; bead `op-1y2.22`. Worktree `s35-io-loops`, branch `port/s35-io-loops`, base main
`a48feda2`. No architecture or ADR files changed. No VM, console or board job; the board was read
only. No Sony code, shader bytes or disassembly are in the repository; the tests use hand-written
programs.

## Inputs

Run ln30 (main `a48feda2` plus `fix/s35-texture-thrash`), logs copied from the board to
`/private/tmp/op-s37/ln30b/` (outside git). The programs come from the read-only pak scan of the
owner's dump that `s35-exports.md` describes (71,556 programs). A program is matched to a logged VA
by the per-dword instruction names of its skipped-draw record in `gpu-requirements.json` (one exact
match each), or by the words of an earlier disassembly. Decoded with `opgpu_gcn::disasm` in a
scratch crate outside git.

The backend summary windows are cumulative. Summing them over the run counts each draw several
times: the 14-minute totals first reported for ln30 (`skipped_graphics_io` 3178 = 227 x 14,
`skipped_depth_target_slices` 448 = 32 x 14) are such sums. The `draw refusal batch` lines give
the real totals:

| Rank | Refusal | Draws | When |
|---:|---|---:|---|
| 1 | `skipped_image_exec_coverage` | 450 | every frame |
| 2 | `skipped_graphics_io` | 227 | one burst at level load (log lines 30019-30503) |
| 3 | `skipped_graphics_loop` | 91 | every frame |
| 4 | `skipped_shader_cfg` | 43 | every frame |
| 4 | `skipped_image_exec_mask` | 43 | every frame |
| 6 | `skipped_depth_target_slices` | 32 | the same burst as `graphics_io` |

(`skipped_shader_compile`, 1021, is not part of this note.)

## The six families

### 1. `skipped_image_exec_coverage` (450): complemented predicates

Four PS, each named once by an EXEC mask refusal line:

| PS | Refused at | Shape | Next gate after this change |
|---|---|---|---|
| `0x884764000` | dw 48 `s_nor_b64 vcc, vcc, s[12:13]` | screen-space trace, NOR into saveexec, then a loop | `s_orn2_b64 vcc, vcc, exec` of the loop test, then the back edge |
| `0x88476e000` | dw 48 `s_nor_b64` | the same shader, another permutation | same |
| `0x8846c2000` | dw 284 `s_not_b64 vcc, s[34:35]` | cube reflection, else arm | none: translates |
| `0x885bdc000` | dw 1162 `s_not_b64 vcc, s[2:3]` | 2370 dwords, three else arms | O-3 at dw 192 (below) |

The pattern is the PS4 compiler's else arm and its NOR/NAND conditions:

```
v_cmp_*     vcc, ...                    ; P, under EXEC E
v_cmp_*_e64 s[12:13], ...               ; Q, under E
s_nor_b64   vcc, vcc, s[12:13]          ; !(P | Q)   (or s_not_b64 vcc, s[34:35]: !S)
s_and_saveexec_b64 s[52:53], vcc        ; EXEC = !(P | Q) & E
s_cbranch_execz ...
...
s_mov_b64   exec, s[52:53]
```

`!(P | Q)` has ones on every lane outside E and on lanes the host has no counterpart for. The
coverage proof refused it at the NOR. The note `s35-exec-reads.md` asked for a predicate fact
"per-lane, not bounded" that refuses whole-wave tests and is bounded again by an AND with EXEC.

### 2. `skipped_graphics_io` (227): pixel shader depth export

PS `0x884bf6000` (50 of 59 records), `0x884bf5f00`, `0x884bf5e00`; 86 identical material PS in
the paks:

```
s_buffer_load_dwordx2 s[0:1], ...
v_interp_p1_f32 / v_interp_p2_f32 v0, attr0.x
v_mac_f32_e64 v2, s1, v0 clamp          ; depth = clamp(s0 + s1 * z)
exp mrtz v2, off, off, off vm
exp mrt0 v1, v1, v1, v1 compr done      ; zero colour, CB_TARGET_MASK = 0
```

Draw state: no colour target, `SPI_SHADER_Z_FORMAT` 1 (32_R), `DB_SHADER_CONTROL` 0x11
(`Z_EXPORT_ENABLE`, LATE_Z), `DB_Z_INFO` Z_16, `DB_DEPTH_CONTROL` 0x736 (LEQUAL, write),
`PA_SC_VPORT_ZMIN/ZMAX` 0/1, `DB_RENDER_OVERRIDE` 0. UE4's shadow depth pass with a pixel depth
output (`saturate(depth * InvMaxSubjectDepth + DepthBias)`). Two gates refuse it: the draw gate
(`z_format != 0`) and the translator (`exp mrtz`: "export target").

Not implemented, because it needs an owner decision. The DB converts the exported float to
UNORM16 with a rounding no public source documents; `s35-ln19-depth.md` refuses non-exact
`DB_DEPTH_CLEAR` values on Z_16 for the same reason. Vulkan only requires one of the two nearest
codes (and the exact code for integers), so host and guest may differ by one code per pixel. Options:

- A. An accepted numeric gap: Z export into Z_16 admitted, at most one UNORM16 code per pixel
  for finite values. The plumbing is small: `FragDepth` with `DepthReplacing` in
  `GraphicsAbi::export` for `mrtz`, the DB viewport clamp to [ZMIN, ZMAX] done in the shader,
  `Z_EXPORT_ENABLE` with 32_R only, LATE_Z only, no stencil or mask export, a single mrtz export
  on every path (otherwise `MissingExport`).
- B. Measure the DB rounding on a console (a Z export of chosen values into Z_16, read back),
  then emulate it exactly in the shader. The host's own UNORM conversion of an exact code is
  still only "should round to nearest" in Vulkan.
- C. Admit Z export into Z_32_FLOAT only (exact). That brings no ln30 draw.

### 3. `skipped_graphics_loop` (91): counted uniform loops

| PS | Records | Loop |
|---|---:|---|
| `0x8853dac00` | 48 | GGX prefilter of a cube map: `s_mov_b32 s14, 0` ... `s_cmp_lt_i32 s14, 0x400; s_cbranch_scc0 EXIT` ... `s_add_i32 s14, s14, 1; s_branch HEAD`; inside, `v_cmp; s_and_saveexec_b64; s_cbranch_execz; image_sample_l (cube); s_mov_b64 exec, vcc` |
| `0x88470e000` | 6 | `vcc_hi` from 0 to 64: `image_load_mip` and a sum, `s_cmp_lt_u32 vcc_hi, 64; s_cbranch_scc1 HEAD`; no EXEC write in the loop |

Both are uniform loops with a constant trip count (1024 and 64). Back edges are refused in
`draw::validate_program` and in `textures::validate_masks` until the dispatch watchdog
(`op-3yj.4`); its notes say the watchdog is the gate for looping graphics shaders. Not
implemented. Options for the owner: A, the watchdog as planned; B, a static termination proof
for counted uniform loops (an SGPR counter set to a constant, changed only by a constant add,
compared with a constant, the only loop exit) as a second gate before the watchdog. Either way
`validate_masks` needs a fixpoint over back edges, and `0x8853dac00` needs a saveexec inside the
loop. The two NOR programs of family 1 have a loop as well (4 steps of a uniform counter with a
per-lane exit via `v_cmpx` and `s_cbranch_vccz`).

### 4. `skipped_shader_cfg` (43): programs above 16 KiB

PS `0x886d8ba00` and `0x886d86c00` in a GS copy draw, "shader CFG exceeds 16 KiB". The only pak
programs longer than 4096 dwords are five global PS of 4674 to 4920 dwords (images, NAND, NOT and
NOR predicates, no back edge). The ln30 programs are among them.

### 5. `skipped_image_exec_mask` (43): an undefined VCC annihilated later

PS `0x8843fd600` (the same as ln28):

```
s_mov_b64 s[14:15], exec
s_wqm_b64 exec, exec
s_andn2_b64 s[16:17], vcc, exec         ; vcc_lo was never written
v_cmp_gt_f32 vcc, 1.0, v2
s_or_b64 vcc, vcc, s[16:17]
loop: s_cmp_lt_u32 s21, s18 ... image_sample ... s_add_i32 s21, s21, 1; s_branch loop
s_and_b64 vcc, vcc, exec                ; the undefined bits are outside EXEC: annihilated
s_and_saveexec_b64 vcc, vcc
```

The undefined bits never survive the final AND, but the program also has a loop whose bound is
a constant-buffer value (s18). Not changed.

### 6. `skipped_depth_target_slices` (32): six-slice depth view

`DB_DEPTH_CONTROL` 0x736, Z_16, `slices=(0, 6)`: a cube shadow map, in the same load-time burst
as family 2. The log carries no shader address and the skipped-draw table was already full, so
the route (layered GS or one face at a time) is unknown. Not changed.

## Change 1: complemented predicates (family 1)

`textures.rs`, `CoverageFact::outside`: a complement of a per-lane predicate.

- `s_not_b64` of a predicate `P` with bound S, and `s_nor_b64`, `s_nand_b64`, `s_xnor_b64` of
  predicates, give the complement `!P`, marked `outside`. It keeps S; its own coverage is all
  ones. Before, they were `Unknown`. NOT of a complement is `P` again.
- Every operation with a complement is rewritten with De Morgan's laws into the existing
  algebra on predicates: `b & !P` is `andn2(b, P)`, `!P & !Q` is `!(P | Q)`, `!P & !b` is
  `!(P | b)`, `b & !!Q` is `b & Q`, `!P | b` is `!(P & !b)`, `!P ^ b` is `!(P ^ b)`. So
  `s_and_b64` and `s_and_saveexec_b64` of a complement and a mask with bound B give a bounded
  predicate only under the existing `andn2` rule: B equal to S, or B the exact EXEC (or 0) and S
  the WQM EXEC. Otherwise the result is unknown. The AND with -1 stays a complement.
- A complement may be copied (`s_mov_b64`, `s_cselect_b64`). Refused at the use: a branch on its
  SCC or VCC (`EXEC-derived branch has unrepresentable coverage`), an EXEC write of it
  (`EXEC write of a complemented predicate not bounded by an AND`, including
  `s_or_saveexec_b64`), a per-lane read (`v_cndmask_b32`, carry-in), `s_wqm_b64`, and numeric
  reads (as before, through `exec_derived`).
- NOT of EXEC itself stays unknown (the dead-lane set).
- The outer mask-tag pass accepts `s_nand_b64`, `s_nor_b64` and `s_xnor_b64` of masks, as it
  did for AND/OR/XOR.

### Proof

The recompiler keeps a per-lane mask as each invocation's own bit (`gcn-spirv/src/mask.rs`), and
a compare writes 0 on lanes outside EXEC (guide 3.9, `valu/mod.rs`). NOT, NOR, NAND and XNOR are
bitwise: bit L of the result depends only on bit L of the sources, so each invocation computes
the guest's bit for its own lane, also for lanes outside E (sources 0 on both sides). The only
observations that need other lanes are whole-wave tests (SCC, VCCZ, EXECZ) and the bits of lanes
without a host counterpart. The proof refuses every whole-wave test of a complement, and lets it
reach EXEC only through an AND with a mask, where its outside lanes are cleared. That AND is
`andn2(mask, P)`, and the existing `andn2` rule decides its bound. That rule is needed for
helper lanes: if `P` ran under the exact EXEC and the mask is the WQM EXEC, `P` is 0 on the
guest's helper lanes, so `!P & WQM(exec)` enables every guest helper. A host helper computes
the real `P` and runs the arm only where it is false (review 1; refused, tested). After the AND
the value is an ordinary bounded predicate, whose uses the existing proof already covers. A
per-lane read of a complement is refused, because a host helper invocation may run where the
guest lane was outside E (the host helper model of `s35-exec-wqm.md`); no ln30 program needs it.

The previous rule `not(None with bound all ones) = None` (a predicate computed under
`s_mov_b64 exec, -1`) is now `outside` too for `s_not_b64`, NAND, NOR and XNOR, so it is
stricter there. `s_xor_b64 P, -1`, `s_andn2_b64 -1, P` and `s_orn2_b64 0, P` give the same
complement. The corpus check below shows that no program admitted on main is refused by it.

## Change 2: 32 KiB programs (family 4)

`draw.rs`, `MAX_PROGRAM_WORDS = 8192`: the decoding bound of a shader or subroutine is 32 KiB
instead of 16 KiB, in `read_program_prefix_words` and in all its callers (`read_program_words`,
`read_program_kind`, `shader_read_words`). The refusal text is "shader CFG exceeds 32 KiB". The
bound limits the decoding cost of a hostile or unterminated program; the geometric prefix growth
is unchanged, and the program cache's byte check costs one comparison of the program's own
bytes per draw, as before.

## What still refuses

- Family 1: `0x884764000` and `0x88476e000` now stop at `s_orn2_b64 vcc, vcc, exec` (the loop
  test `s_cselect_b64 vcc, exec, 0; s_orn2_b64 vcc, vcc, exec`, `!Exec0` is the dead-lane set)
  and the back edge after it: family 3. `0x885bdc000` passes the coverage gate and stops in the
  translator at dw 192: `v_cmp_gt_f32_e64 s[58:59], s57, 0; s_mov_b64 vcc, s[58:59];
  s_cbranch_vccz` under a per-lane EXEC (after `s_and_saveexec_b64` and `v_cmpx` arms). A compare
  of uniform sources, but O-3 admits it only after a W3 kill and only in VCC itself, not through
  a copy (`s35-vcc-uniform.md`).
- Family 4: all five long PS pass the coverage gate and stop at O-3 in the translator
  (dw 601 to 611: `v_cmp_gt_f32 vcc, s20, v0` with `v0` a moved literal, under an EXEC restored
  from a saveexec, then `s_cbranch_vccz`). These draws move to `skipped_shader_compile`.
- Families 2, 3, 5 and 6: unchanged, see above.

## Tests

Hand-written programs only.

- `runtime/src/textures.rs`, `coverage_complemented_predicates_are_bounded_only_by_an_and`:
  NOR, NAND and XNOR of two compares into `s_and_saveexec_b64`, NOT into saveexec, NOT copied to
  an SGPR pair then saveexec, and `s_and_b64 vcc, exec, !P` before a VCCZ branch are admitted.
  Refused at the named instruction: SCC0 on the NOR, VCCZ and VCCNZ on a NOT, `s_mov_b64 exec`
  and `s_or_saveexec_b64` of a NOT, an AND with -1 then an EXEC write, `v_cndmask_b32`,
  `s_wqm_b64` and `s_mov_b32` of a NOT, and `s_not_b64 vcc, exec`. A copy of a NOT keeps the
  mark (EXEC write refused); `s_andn2_b64 vcc, !P, exec` stays a complement (VCCZ and EXEC
  write refused) and `s_andn2_b64 vcc, exec, !P` is admitted. Review 1 cases A, C and D, a NOT
  of a compare under the exact EXEC ANDed with the WQM EXEC into saveexec, `v_cndmask_b32` or
  `s_mov_b64 exec`, are refused; the same shape with the compare under the WQM EXEC is admitted.
  Fails without the branch
  rule, without the EXEC write rule, and with per-lane reads admitted (checked by mutation).
- `gcn-spirv/tests/valu_props.rs`, `mask_programs`: `nor_saveexec`, `nand_saveexec`,
  `not_saveexec` (compare(s), the complement, saveexec, a move under the narrowed EXEC, restore):
  24 random waves each on the GPU (MoltenVK) against `gcn::interp`, all agree.

Suites (`CARGO_TARGET_DIR=/private/tmp/op-s37/io-target`, `cargo test --lib --tests`, Rust
only; logs in `/private/tmp/op-s37/ln30b/`): runtime 1,012 passed, 290 ignored; gcn-spirv 186
passed, 18 ignored. The only failures are the two that fail the same way on main: runtime `vhost::tests::profile_sync_logs_rejections_once`,
gcn-spirv `images.rs::point_sampling_emits_only_the_admitted_conversion_and_no_lerp`.

Evidence outside git (temporary test modules, removed):

- Corpus gate: `draw::validate_program` (with `textures::validate_masks_detail`) over all 71,556
  pak programs, on main (`85263f0a`) and on this branch. 1,539 programs change: 1,532 from
  `skipped_image_exec_coverage` and 5 from `skipped_graphics_exec_saveexec` /
  `skipped_graphics_exec_read` (buffer-only programs, the same proof) to admitted, and 2 to a
  later gate (`skipped_graphics_lane_or_write_slice`, `skipped_lds_8f`). No program admitted on
  main is refused. Remaining coverage refusals: `v_mbcnt_hi_u32_b32` 7,797, `s_orn2_b64` 144,
  `s_barrier` 41, `image_load_mip` 10, a few others. The review 1 fix changes no program's
  result (none of the paks has the refused exact-then-WQM shape).
- Translation with the test ABI (one T#/S#, every scalar load declared draw-validated) of the ln30
  programs: `0x8846c2000` translates; the others stop as listed under "What still refuses".

## Celeste

Method of `S35-LN14-SMALL-HANDOFF.md`: the capture-replay audit (temporary test module, removed)
over Celeste captures r25 and r26 translates every captured program and dumps the SPIR-V (generic
and native routes), compilation keys, texture plans, the admission of every draw and the program
and EXEC-mask admission of every program. Run on main `85263f0a` and on this branch (before and after the review 1 fix): 176
artifacts each, `diff -r` identical (r25: 8 frames, 14 programs; r26: 12 frames, 12 programs).

No per-frame cost: the coverage proof runs where a program is analysed, which the program cache
does once per program; the decoding bound changes only how far a program read may grow.
