# S35: W3 kills refused because a lane of an empty quad may reach an effect (LN25)

2026-12-09. Branch `port/s35-w3-quads` from main `893cacc8`, bead `op-1y2.22`. Follows
`docs/research/s35-scc-mask.md` and `docs/research/s35-scc-smem.md`. No architecture or
ADR files changed. No console run, VM or board job; the board was read only. No Sony
code or shader bytes are in the repository; the tests use hand-written programs.

## Problem

Little Nightmares run ln25 refused 1402 draws in the last summary window with
`SCC of a per-lane mask: a lane of an empty quad may be in EXEC at an export or memory
access after the branch (design note W3)`. It is the second-largest compile refusal of
the window, after `sampler anisotropy requires a supported native route` (2366). Seven
pixel shaders,
all `ctx=3`, all `s_cbranch_scc0` to an exit block at the end of the program:

| Program | Branch dword | Branch target | Instruction list |
|---|---:|---:|---|
| 0x8853ecc00 | 46 | 150 | known |
| 0x8853e6000 | 19 | 109 | known |
| 0x8853e8400 | 46 | 141 | not recorded |
| 0x884f5b000 | 51 | 359 | not recorded |
| 0x8a894e000 | 51 | 517 | not recorded |
| 0x8a894c000 | 51 | 564 | not recorded |
| 0x884f63000 | 21 | 387 | not recorded |

The summary counts refusals by reason only, so the split of the 1402 draws over the
seven programs is not known.

### Evidence

The backend log prints only the branch's word. The run's captures hold no shader
bytes (`draw-frame.opgpdump` and the IBs do not contain any of the seven branch words).

The skipped-draw records of `gpu-requirements.json` list each refused draw's decoded
instructions by dword offset, with name, encoding and modifier flags but no operands.
The record table overflows (4096 signatures), so only two of the seven programs are
there: 0x8853ecc00 (ln15, ln20, ln25) and 0x8853e6000 (ln19, ln20, ln25). The records of
ln15 to ln25 were searched; the other five programs never appear.

0x8853ecc00, after the kill (operands inferred from the sequence):

```
43 v_cmp_gt_f32 vcc ; 44 s_and_b64 ; 45 s_andn2_b64 s[L] ; 46 s_cbranch_scc0 -> 150
47 s_wqm_b64 exec, s[L]
48..57 v_interp_*, v_mul_f32 ; 58 image_sample ; 60 s_buffer_load_dwordx2
68 v_cmp_neq_f32 (e64) ; 74 s_cbranch_vccz ; 75 v_log_f32 (e64) ; 78 v_exp_f32
81 v_cmp_nlt_f32 (e64) ; 85 s_and_saveexec_b64 ; 86 s_cbranch_execz ; 87..94 v_log, v_exp, v_madak
96 s_mov_b64 (restore) ; ... two more such regions ...
144, 145 v_cvt_pkrtz_f16_f32 ; 146 s_mov_b64 exec, s[L] ; 147 exp mrt0 compr done vm
150 s_mov_b64 exec, 0 ; 151 exp null ; 153 s_endpgm
```

0x8853e6000:

```
3 s_mov_b64 s[L], exec ; 6 s_wqm_b64 exec, exec ; 8 s_cmp_lg_u32 ; 9 s_cbranch_scc0
10..13 v_cvt_i32_f32, image_load_mip ; 16 v_cmp_lt_f32 ; 17 s_and_b64 ; 18 s_andn2_b64
19 s_cbranch_scc0 -> 109
20 s_mov_b32 ; 21..25 v_interp_*, s_load_dwordx8 ; 27 image_sample ; 29.. s_load, s_buffer_load
33..44 v_cmp_neq_f32 (e64) x4, s_or_b64 x3, s_cbranch_vccz ; ... v_max_f32, v_log_f32 (e64) x3,
v_exp_f32 x3 ... ; 100, 101 v_cvt_pkrtz_f16_f32 ; 102 s_mov_b64 exec, s[L] ; 104, 106 exp
109 s_mov_b64 ; 110 exp null ; 112 s_endpgm
```

`docs/research/s35-scc-mask.md` and `nested_kill` in `tests/scc_mask.rs` assumed that
0x8853e6000 also has `s_wqm_b64 exec, s[L]` after the kill. The record shows
`s_mov_b32` (M0 for the interpolation) at dword 20: this program does not update EXEC
after the kill.

## Diagnosis

The proof (`scc_mask.rs`) tracks which 64-bit registers are 0 in every lane of an empty
quad. Its effect model is closed: an instruction outside it ends every fact, because it
might write any scalar register. The model held the vector ALU operations of the LLVM
corpus. It did not hold `v_log_f32`, `v_exp_f32` and `v_cvt_pkrtz_f16_f32`, which both
known LN programs run between the kill and `s_mov_b64 exec, s[L]`. So the fact on
`s[L]` was gone when it was copied to EXEC, and the export was refused.

Two cases follow.

**A. 0x8853ecc00.** EXEC is `WQM(s[L])` after the kill, so every image sample, scalar
load (proven by the draw, `s35-scc-smem.md`) and region has EXEC 0 in empty quads. The
only gap is the effect model. With the operations above modelled, the program is
admitted. 0x8853e8400 has the same branch dword, a nearby address and an exit block at
the end; it is probably the same shape, but that is not proven.

**B. 0x8853e6000.** EXEC is not changed by the kill. It stays `WQM(initial EXEC)` until
dword 102, so lanes of empty quads are in EXEC at the `image_sample` at dword 27. This is
a read, and its value can only reach exports with EXEC = `s[L]`, which is 0 for those
lanes. But the read runs on the host for a wave whose lanes are all killed, which the
hardware sends to the exit block. A host fault in that read (`ImageQuad`,
`ImageDescriptor`, `ImageLod`; `Memory`, `Resource`, `Format` for buffer reads) would
fail a draw the hardware completes. The first round kept this shape refused and
proposed an accepted gap; the owner accepted it (main `c862b179`, below), and round 2
admits it.

## Change

`graphics/gcn-spirv/src/scc_mask.rs`:

- `VGPR_ONLY`: a closed list of GCN2 VOP1, VOP2 and VOP3-only operations whose only
  destination is a VGPR. Not in the list: the VOP2 carry operations, VOP3b
  (`v_div_scale_*`, `v_mad_u64_u32`, `v_mad_i64_i32`), `v_readlane`, `v_readfirstlane`,
  `v_writelane` (already modelled through `scalar_writes`), `v_div_fmas_*` (they can fault
  in the module), `v_movrel*` (M0-indexed registers), the compares (modelled by
  `compare`) and every F64 operation (refused by the translator). A unit test checks the
  list against the opcode tables and these exclusions.
- `SALU32`: a closed list of 32-bit SOP1, SOP2 and SOPK operations whose only effects are
  the SGPR destination and SCC (`scalar_writes`). SCC after the branch is not a fact of
  the proof. This list is for the five LN programs whose instructions are unknown; the
  two known programs need only `VGPR_ONLY`.
- `modelled` holds the closed effect model, which was inline in `clobbers`. Everything
  outside it still ends every fact.
- `observed_access`, exported as `scc_observed_access` with `SCC_OBSERVED`: for this
  refusal, the access at which a lane of an empty quad may be in EXEC and the
  instructions after the SCC producer outside the model (at most eight).

`graphics/runtime/src/draw.rs`: the compile refusal line for this reason ends with
`observed_dw=<dword> <name> unmodelled=N [<dword> <name>]...`. It is printed once per
refusal class, as before. The next LN run names, for each of the seven programs, whether
it is case A, case B or another missing operation.

Round 1 left admission otherwise unchanged: memory accesses, exports, LDS and FLAT
accesses still needed EXEC 0 in every lane of an empty quad.

### Round 2: reads of killed quads (accepted gap)

Owner decision 2026-12-09, recorded in ADR-019 ("Amendment 2026-12-09 (accepted gap, owner
decision, op-1y2.22): reads of killed quads (W3)") and in chapter 09, main `c862b179`.
The branch was rebased on that commit.

- `killed_quad_read` (closed set): image `image_load*` (6 opcodes), `image_sample*` (40)
  and `image_gather4*` (24); MUBUF `buffer_load_format_*` and `buffer_load_*` (12) when
  the LDS bit is clear; MTBUF `tbuffer_load_format_*` (4). `Dead::step` admits these with
  a lane of an empty quad in EXEC. Every other access keeps the refusal: MUBUF/MTBUF
  stores, every atomic, a buffer load with LDS set, `image_store*`, `image_get_resinfo`,
  `image_get_lod`, every DS instruction (reads too), every FLAT instruction and the
  export. A unit test checks the set against every MIMG, MUBUF, MTBUF, DS, FLAT and EXP
  opcode.
- `v_div_scale_f32` was already in the model; the ADR names it in the gap. `v_div_fmas_*`
  stays outside the model.
- A host fault in such a lane (`ImageQuad`, `ImageDescriptor`, `ImageLod`, `Memory`,
  `Resource`, `Format`, `DivScale`) is the module's existing fault report: the
  invocation stops with the fault bit, and the runtime fails the draw by name
  (`draw_failed`). No new runtime path.
- Review 1 notes: the wildcard arm of `modelled` is gone, so a new `Body` variant is a
  compile error (N1). `SCC_ONLY`: `s_cmpk_*` (12) and `s_bitcmp0/1_b32/b64` write only
  SCC and are now in the model (N3); `s_setvskip` is not.

## Validation (MEASURED on this Mac, MoltenVK)

Rust only, with lld, `CC`/`CXX` set to `/usr/bin/false`, `RUSTC_WRAPPER=` and the private
target directory `/private/tmp/op-s37/w3q-target` (deleted afterwards).

- `scc_mask.rs` unit tests: the two new tests pass (lists against the opcode tables; the
  decoded `v_log_f32`, `v_exp_f32`, `v_cvt_pkrtz_f16_f32`, `v_log_f32_e64` and
  `v_min3_f32` keep every fact, and `v_div_fmas_f32` still ends every fact).
- Round 1: `tests/scc_mask.rs`, 20 tests, all pass. New:
  - `vgpr_only_alu_after_the_branch_keeps_the_kill_proof`: each new operation after the
    kill, for SCC0 and SCC1, is admitted and passes `spirv-val`. `v_div_fmas_f32` in the
    same place keeps the refusal, and the diagnostic names the export and the
    `v_div_fmas_f32`. The 0x8853ecc00 shape (`ln_kill_alu`: kill, WQM of the live mask,
    an `s_and_saveexec_b64` region with `v_log`/`v_mul`/`v_exp`, its restore, `v_min3`,
    `v_cvt_pkrtz`, `s_mov_b64 exec, s[2:3]`, export, exit) is admitted, and the
    interpreter's all-dead wave takes the exit.
  - `a_read_with_empty_quad_lanes_in_exec_stays_refused`: the 0x8853e6000 shape (no EXEC
    update after the kill, then a `buffer_load_dword`) keeps the refusal for SCC0 and
    SCC1, and the diagnostic names the load with `unmodelled=0`.
  - `ln_kill_alu_agrees_with_the_interpreter` (MoltenVK GPU): the 0x8853ecc00 shape
    agrees with `gcn::interp` for all quads live, a dead quad and a half-dead quad, odd
    quads dead, one live lane, and all lanes dead (the interpreter takes the exit block;
    the module takes the forced side with EXEC 0 in every lane).
- Full `graphics/gcn-spirv` `--lib --tests`: 174 passed, 1 failed:
  `point_sampling_emits_only_the_admitted_conversion_and_no_lerp`, which also fails on
  main (`s35-scc-smem.md`). The `flow_props` translated-module count is unchanged.
- Full `graphics/runtime` `--lib --tests`: library 596 passed, 1 failed, 36 ignored;
  every integration suite passes (draws 161 passed, 202 ignored). The failure is the
  known `vhost::tests::profile_sync_logs_rejections_once`.

Celeste r25/r26 (read-only captures on Dane), by the method of
`/private/tmp/op-s37/S35-LN14-SMALL-HANDOFF.md`: the harness of `s35-scc-smem.md`
(`/private/tmp/op-s37/w3q-captures.rs`, adapted to the current discovery signature) was
built once with `scc_mask.rs`, `lib.rs` and `draw.rs` of `893cacc8` and once with this
branch. r25: 8 frames, 14 distinct programs; r26: 12 frames, 12. All **26 SPIR-V
modules, 26 specialization-key files and 26 admission records are byte-identical**. No
Celeste program has an `s_cbranch_scc*`, so the rule is never consulted. The temporary
hook was removed. Evidence: `/private/tmp/op-s37/w3q-celeste-{main,after}` and their
logs.

### Round 2 validation (MEASURED on this Mac, MoltenVK)

Same build rules and target directory; rebased on main `c862b179`.

- `scc_mask.rs` unit tests (5): new `killed_quad_reads_are_exactly_the_accepted_reads`
  decodes every MIMG, MUBUF, MTBUF, DS, FLAT and EXP opcode and checks that exactly 86
  are admitted reads (6 image loads, 40 samples, 24 gathers, 12 buffer loads, 4 typed
  loads), and that a buffer load with LDS set is not. The list test also checks
  `SCC_ONLY` against the SOPK and SOPC tables.
- `tests/scc_mask.rs`, 23 tests, all pass. `a_read_with_empty_quad_lanes_in_exec_stays_refused`
  is replaced by:
  - `reads_of_killed_quads_are_admitted`: the 0x8853e6000 shape (no EXEC narrowing after
    the kill) with `buffer_load_dword`, `buffer_load_format_x`, `tbuffer_load_format_x`,
    both loads, or `v_div_scale_f32` is admitted for SCC0 and SCC1 and passes
    `spirv-val`; the diagnostic reports no observed access.
  - `effects_of_killed_quads_stay_refused`: after an admitted load, `buffer_store_dword`,
    `buffer_atomic_add`, `buffer_load_dword` with LDS, `tbuffer_store_format_x`,
    `ds_write_b32`, `ds_read_b32` and `flat_load_dword` keep the refusal, and the
    diagnostic names each; so does the export when EXEC is never narrowed.
  - `killed_quad_reads_agree_with_the_interpreter` (MoltenVK GPU): a buffer and a
    typed-buffer load with a valid 64-byte V#, OR'ed and exported from live lanes. For
    all live, a dead and a half-dead quad, odd quads dead, one live lane and all lanes
    dead, the module equals `gcn::interp` on the forced side in every register and
    export, and the interpreter's own run (exit block for the all-dead wave) exports the
    same data for every lane.
  - `a_faulting_killed_quad_read_reports_its_fault` (MoltenVK GPU): the same program with
    the V# range unmapped and every lane killed. The interpreter takes the exit without a
    fault; the module reports `Fault::Memory` in all 64 lanes, which fails the draw by
    name.
  - `vgpr_only_alu_after_the_branch_keeps_the_kill_proof` also covers `s_cmpk_eq_u32`
    and `s_bitcmp1_b32`.
- Full `graphics/gcn-spirv` `--lib --tests`: 177 passed, 1 failed (the known
  `point_sampling_emits_only_the_admitted_conversion_and_no_lerp`). `flow_props`'
  translated count rises from 3324 to 3325; all modules pass `spirv-val`. The extra
  program is admitted by the killed-quad reads: with them disabled the count is 3324.
  The expected count is updated.
- Full `graphics/runtime` `--lib --tests`: library 596 passed, 1 failed (the known
  `vhost::tests::profile_sync_logs_rejections_once`), 36 ignored; every integration
  suite passes (draws 161 passed, 202 ignored).
- Celeste r25/r26, same harness, built with `scc_mask.rs`, `lib.rs` and `draw.rs` of
  `c862b179` and with this branch: all 26 SPIR-V modules, 26 key files and 26 admission
  records are byte-identical (`/private/tmp/op-s37/w3q2-celeste-{main,after}`).

Not tested with an image read on the GPU: the test ABI's image path needs a texture
setup this suite does not have. Image reads go through the same `Dead::step` check,
and the classification test covers every MIMG opcode.

## Expected LN effect

- 0x8853ecc00 passes this rule. If no other refusal follows, its draws run.
- 0x8853e8400 probably passes too (same shape, not proven).
- 0x8853e6000 passes this rule after round 2 (its reads after the kill are an image
  sample and scalar loads; its exports follow `s_mov_b64 exec, s[L]`).
- The other four are unknown. If one still hits this refusal, the diagnostic names the
  store, LDS, FLAT or export access, or the instruction outside the model.

The refused-draw count for this reason drops by the draws of the admitted programs. The
split of the 1402 draws over the programs is not in the log, so the drop cannot be
predicted.

## Accepted gap (ADR-019 amendment 2026-12-09, main `c862b179`)

Case B needed either a proof that a read cannot fault on the host for any input of a
lane of an empty quad, or an accepted gap. A proof would need two new facts: the read's
descriptors are draw-uniform and in the draw's catalogue (an ABI proof like
`scalar_load_mapped`), and the host EXEC is complete in every quad at implicit-derivative
image operations. Even then a catalogue that is stale at execution time would fault only
in that lane. The round-1 proposal below was accepted, with `v_div_scale_f32` added to its
scope; the binding text is the ADR-019 amendment.

> **W3 reads of killed quads.** After a per-lane SCC kill branch, the host runs the
> `T != 0` side in every invocation. A lane of a quad whose four lanes are all killed may
> run vector memory reads (image sample/load/gather, buffer and typed-buffer loads; no
> stores, atomics, LDS or FLAT) that the hardware skips when its whole wave is killed. The
> proof still requires EXEC 0 for that lane at every export, store, atomic and LDS access,
> so the read's value cannot reach memory or the colour/depth output. Accepted: if such a
> read raises a host fault (`ImageQuad`, `ImageDescriptor`, `ImageLod`, `Memory`,
> `Resource`, `Format`), the draw is reported as failed although the hardware would have
> completed it. The failure is fail-closed and named, never silent output. The same lane
> faults on the host whenever its wave has a live quad.

Evidence: 0x8853e6000's instruction record above (EXEC unchanged from dword 19 to dword
102, reads at dwords 13 (before the branch) and 27).

`v_div_scale_f32` was already in the model before this change, and its `DivScale` fault
can occur in a lane of an empty quad in the same way. The accepted gap covers it.
