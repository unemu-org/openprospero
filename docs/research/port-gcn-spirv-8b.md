# Port from unemups4: GCN → SPIR-V recompiler, fragment 8b (VALU and masks)

Second piece of port 8 (`op-bmr.34`, together with `op-3yj.1`; design:
`docs/research/port-gcn-spirv-design.md`; decisions: chapter 09, "Host floating-point arithmetic…"
and "Compilation ladder"; host measurements: `docs/research/s21-metal-float.md`). Date:
2026-10-18. Branch `port/gcn-spirv-8b` from `98e1231`. Crate `opgpu-gcn-spirv` and the interpreter in
`opgpu-gcn` (changes on both sides, as in 8a).

Markers:

- **MEASURED**: run here (tests, Apple M5 Pro, MoltenVK 1.4.2, SPIRV-Tools v2026.4);
- **READ**: read in the original source (Sea Islands ISA guide, unemups4 `6774735`);
- **ASSUMED**: a conclusion or a choice without measurement.

## Summary

**Library: 5 451 lines (`src/**/*.rs`; 8b adds 3 316, including `valu/` 2 824). 32 findings
(8 fixed in code, 20 unemups4 divergences replaced by interpreter semantics, 4
recorded as ASSUMED or gaps).**

| Oracle | Result (MEASURED, both NaN modes) |
|---|---|
| `spirv-val --target-env vulkan1.1` on every emitted module | 221/221 cases, 39/39 LLVM programs, 100/100 unemups4 programs, every property-test module |
| Differential test against `gcn::interp` on `interp_cases.txt` (275) | **221/221** run and consistent; 7 rejected by both sides; 47 named refusals (8c/8d/8f 41, IEEE 2, W1 4) |
| VALU properties: every VOP1/VOP2/VOPC/VOP3 opcode from the decoder tables, random operands (denormals, ±0, NaN with payload, quiet and signalling, ∞, normals at the edges, random bits), random ABS/NEG/CLAMP/OMOD and destination SGPR, 8 MODE values, both NaN modes | **264 opcodes consistent in 1 993 tries**; 776 tries rejected by both sides; 154 refusals "MODE keeps f32 denormals, no exact lowering", 9 W1 refusals; apart from the consistent ones, only `_f64` opcodes, three cross-lane ones and six that the interpreter does not have |
| Mask programs (14 programs, 24 tries each, NaN modes alternating) | 315 consistent, 21 rejected (FMA and division with MODE with denormals) |
| Float cases from S21 as GCN instructions (40, both NaN modes) | 40/40, each with a value written in the test and checked first on the interpreter |
| LLVM corpus (159 PS) | 39 translated, 39 consistent in MODE 0xC0 and 0; 120 are flow (8c) |
| unemups4 corpus (201, `#[ignore]`, `UNEMUPS4`) | 100 translated, 100 consistent (9 runs: an interpreter error = a runtime error of the module); 101 refusals: flow 50, memory 28, images 20, LDS 3 |

The design expected 224 cases, 97 unemups4 programs and 39 LLVM. There are 221 cases: two from IEEE = 1 and
four cross-lane ones are named refusals according to the policy of chapter 09 and section 5 of the design,
and `s_setvskip.skips_valu` was added (VSKIP is now exact). unemups4 has 100 because VSKIP and masks from
start values pass.

## Model

### Per-lane masks

- **A 64-bit register (EXEC, VCC, SGPR pair) has a spread** (`abi::Spread`):
  - `Wave`: the value is the same in every invocation of the wave, as in 8a (scalar unit write,
    start value);
  - `Lane`: a per-lane mask. Invocation `L` holds the correct bit `L`, the other bits mean nothing.
    This is how a comparison, a carry and `v_div_scale_f32` write: the value `1 << lane` or 0, only
    for lanes in EXEC (VCC[n] = EXEC[n] & test, guide 3.9, as in the interpreter);
  - `Any`: SCC of a bit operation on a per-lane mask. Each invocation holds the bit of its own lane of
    the result, and the value is the OR across lanes ("result ≠ 0").
- The spread is tracked statically (`Ctx::spread`), because the program is linear.
- **A consumer of a lane's own bit reads exactly both forms:** `v_cndmask_b32`, the carry of
  `v_addc_u32`/`v_subb*`, VCC of `v_div_fmas_f32`, the EXEC test on a VGPR write, `exp`, `v_interp`.
  A `Wave` value also has the correct bit of its own lane, so masks from start values (e.g. VCC from
  `init`) work without a separate path.
- **64-bit SALU bit operations keep the mask** (`mask.rs`): `s_and/or/xor/andn2/orn2/
  nand/nor/xnor/mov/not/cmov/cselect_b64` and eight `s_*_saveexec_b64`. Bit `L` of the result depends only
  on bits `L` of the sources. Their SCC becomes `Any`.
- **Every other read of such a mask is a named error** in `Ctx::get`:
  - a value (`s_mov_b32 s0, vcc_lo`, `s_bcnt1`, `s_cmp`, `v_mbcnt` with a per-lane mask,
    `s_sendmsg` with a per-lane EXEC): W2;
  - SCC of type `Any` (`s_cselect`, `s_addc`, SCC branches): W3.
- **The test ABI dumps the words of each lane, and the test assembles the value** (`support::gather`): for
  `Lane` the OR of the lane's own bits in the half, for `Any` the OR of the words. The dump is compared with
  the interpreter like other registers.

### MODE and float policy

- **MODE at wave start is a fact of the launch:** `HostAbi::initial_mode`, that is
  FLOAT_MODE, DX10_CLAMP and IEEE from `PGM_RSRC1`.
  - The MODE register starts from this value; the recompiler no longer asks `initial(Mode)`.
  - The float fields (9:0) are known statically. `s_setreg_imm32_b32` changes them, and
    `s_setreg_b32` from a register makes them unknown. A float instruction with unknown fields is a
    named error; writing VSKIP alone (bit 28) does not touch them.
- **Split according to chapter 09** (`valu/mod.rs::env`):
  - FP_DENORM f32 = 0 (flushing in both directions, including 0xC0 of games and 0x00) is the native path.
    Inputs are flushed on the bits before the operation, and the result goes through the NaN rule and the
    output flush (`fp::out`). The sign of a zero and of a flushed result of multiplication and addition is
    set from the operands (`mul_flushed`, `add_flushed`): this is the correction of the zero sign from S21
    and at the same time the exact `±0` after flushing;
  - FP_DENORM f32 = 1, 2, 3: addition, subtraction, multiplication, `mad`/`mac` (including legacy) and
    OMOD go through a guard and soft float (`fp::soft_mul`, `fp::soft_add`, `fp::pack`, a port of
    `soft.glsl` from S21). The guard is a denormal operand or a zero or denormal result; the slow path is
    in a separate block (`Spv::guarded`, `OpSelectionMerge` + `OpPhi`). Opcodes exact regardless of the
    mode also pass: comparisons, min/max, `ldexp`, `frexp`, conversions, cube, `v_div_fixup`. The rest
    (`v_fma_f32`, transcendental, rounding, `v_div_scale/fmas`) is a named error;
  - rounding ≠ RTE and IEEE = 1 is a named error for every float instruction;
  - `_f64` opcodes are a named error ("double precision: the host has no f64"). The interpreter does not have
    them either, so both sides refuse.
- **Exact by construction, on integers** (`valu/fp.rs`): IEEE comparisons (ordering key, `-0 = +0`,
  unordered NaN), min/max according to the interpreter's rule, CLAMP with DX10_CLAMP, f32↔f16 (port of
  `interp::fp::f32_to_f16`/`f16_to_f32`), `ldexp` (one rounding through `pack`), `frexp`, `v_cmp_class`.
- **NaN bits** (owner's decision): `NanMode::Gcn` by default, that is the first NaN operand, quieted,
  otherwise the interpreter's `DEFAULT_NAN`. `Options { nan: NanMode::Host }` turns off the correction and
  gives a named deviation with the host's NaN bits. It is one switch of `compile_with`, without a variant per
  game. Tests take it from `OPGPU_NAN=host` and every binary test prints the mode ("NaN mode: …"). In the
  `Host` mode the comparison accepts any NaN where the interpreter has a NaN, and nothing else.
- **f16** according to S21: conversions are on integers, so the host has no effect. The interpreter ignores
  FP_DENORM[7:6] and so does the recompiler (ASSUMED, question 4 below).

### Other decisions

- **VSKIP is exact on both sides.** A vector instruction is emitted in a block under the MODE.VSKIP test,
  when VSKIP may be set, that is when MODE was written earlier or bit 28 of the start MODE is set. In 8a this
  was a runtime error. `Fault::VectorSkip` is gone; `DivScale` and `DivFmas` remain.
- **Values held between instructions** (lane, code VA) are emitted in the entry block (`Ctx::in_entry`), so
  that they dominate the conditional blocks of VSKIP and guards.
- **`v_movrel*`:** the index from M0 within the VGPR allocation (`HostAbi::vgpr_allocation`). A source outside
  it reads VGPR0, and a destination outside it is not written (3.6.1), as in the interpreter. Registers are
  selected one at a time, sequentially, and not from a vector of all values, because the ICE threshold from S21
  is about 135 live values.
- **Static index check (`op-3yj.1`), on both sides:**
  - recompiler: every access to `Sgpr(n)`/`Vgpr(n)` (direct and the second word of a pair) outside the
    allocation is a named error (`Ctx::check`);
  - interpreter: `sgpr_ok`/`vgpr_ok` in `sread`/`sread64`/`swrite`/`swrite64`, VALU sources and writes,
    64-bit pairs, `exp`, VINTRP and the direct operand of `s_movrel*`/`v_movrel*`; new field `Wave::vgprs`
    (default 256);
  - the memory instructions of the interpreter are not checked yet (gap, 8d–8f).
- **VINTRP on both sides applies the `v_mad_f32` rule under MODE** (ASSUMED, question 1 below):
  - the interpreter flushes the inputs and the product, applies the NaN rule after `P, S, D` and flushes the result;
  - the test ABI computes it with the same function as VALU (`opgpu_gcn_spirv::float::mad`, a new public module
    for ABIs that compute the float result themselves);
  - `Interp` carries a `FloatEnv` (MODE fields and NaN mode).
- **Transcendental functions, `1/x` and `sqrt` are native** with explicit results for inputs where host
  functions are undefined: zero, negatives, ∞. `sin`/`cos` have rotation reduction `t − round(t)` (exact)
  before `Sin(u·2π)` and the domain ±256 from the guide.

## Host facts (MEASURED, Apple M5 Pro, MoltenVK 1.4.2)

1. **`OpFDiv` and `Sqrt` are not correctly rounded:** 1 ULP from the correctly rounded value on random data
   (property tests). This corrects the S21 sentence "1/3, rcp and sqrt correctly rounded in the tested cases":
   those cases were three.
2. `Exp2`, `Log2` and `1/Sqrt`: at most 1 ULP. `sin`/`cos` after reduction: absolute error
   ≤ 2⁻²⁰ (near the zeros of the function the ULP says nothing).
3. Fused `Fma`, int→float conversions and roundings (`Floor`, `Trunc`, `RoundEven`, `Ceil`) give
   the interpreter's results on all tries with flushed inputs.
4. Budget in the tests (`Q-transcendental-precision`): `rcp*`, `sqrt` 1 ULP; `exp`, `log*`,
   `rsq*` 2 ULP; `sin`, `cos` 2⁻²⁰ absolute. The interpreter computes correctly rounded values, and the
   hardware precision is a question for the console (question 2).

## Origin and licence

- **Reviewed unemups4 code** (`677473512722`, READ):
  - `crates/gcn/src/recompile.rs`:
    - 7376–7652 (`emit_vop1`);
    - 7654–7987 (`emit_vop2`, cube);
    - 7989–8750 (`emit_vop3`);
    - 8824–9019 (modifiers, `fract`, pkrtz, conversions to int);
    - 9021–9375 (predicates and masks);
    - 9377–9512 (VOPC);
  - `crates/gcn/src/uop.rs` in full (349).
- **The semantics of each opcode come from `opgpu_gcn::interp`** (`interp/valu.rs`, `interp/fp.rs`),
  with the same answers to the Q-… questions.
- **What carried over from unemups4:**
  - the mask as the bit of its own lane and gating of carries by EXEC;
  - a two-step carry equivalent to `u64`;
  - `OpSelect` for VGPR writes;
  - the formulas of `bfe`, `mad_u64` on halves.
- **Licence:** BSD-2-Clause, as in 8a. The soft float code is a port of the owner's own `soft.glsl` from spike S21.

## Review log

| # | Place in unemups4 | Finding | Action |
|---|---|---|---|
| U1 | `uop.rs` `eval_vop2`/`eval_vop3` | f32 arithmetic is the native `FAdd`/`FMul`/`Fma` without MODE: denormals and NaN as the host gives them | **fixed**: flushing, NaN rule and zero sign on bits; soft float under MODE with denormals |
| U2 | `uop.rs` `f_min`/`f_max` | `FMin`/`FMax` GLSL.std.450: result undefined for NaN, ±0 depends on the host | **fixed**: min/max on integers according to the interpreter |
| U3 | `uop.rs` `apply_clamp` | CLAMP through `FMax`/`FMin`: NaN undefined, no DX10_CLAMP | **fixed**: exact CLAMP with DX10_CLAMP |
| U4 | `uop.rs` `apply_omod` | OMOD also on NaN and without flushing | **fixed**: as the interpreter (skips NaN, `output`) |
| U5 | `uop.rs` `median3` | `v_med3_f32` through min/max: different result for NaN | **fixed**: the interpreter's NaN path |
| U6 | 8839–8868 `emit_fract` | Result clamped to 0x3f7fffff ("Metal Fract can return 1.0") | **changed**: `x − floor(x)` as the interpreter (1.0 for small negatives; ASSUMED, question 3) |
| U7 | 7550–7640 (`v_rcp`, `v_rsq`, `v_sqrt`) | "Exact OpFDiv … correctly rounded, matching the oracle": false on M5 Pro (fact 1). Negative input of `sqrt`/`rsq` left to the driver | **changed**: native with explicit results for 0, negatives, ∞; budget 1 ULP in the tests |
| U8 | 7620–7640 (`v_sin`, `v_cos`) | `Sin(x·τ)` in f32 without reduction: for \|x\| up to 256 an error of the order 10⁻⁴; no domain ±256 | **fixed**: exact rotation reduction, domain from the guide |
| U9 | 7520–7545 (`v_exp`, `v_log`) | `Log2(0)`, `Log2(<0)` undefined in GLSL, no `log_clamp`/legacy | **fixed**: explicit −∞/NaN/+∞, all variants |
| U10 | 8950–9007 `emit_cvt_f_to_int` | Negative saturation to `i32::MIN`, interpreter to `−0x7fffffff` | **changed**: as the interpreter (question Q from port 7 stays) |
| U11 | 8870–8948 `emit_pack_half_2x16_rtz` | The host's `packHalf2x16` and the RTZ correction checked by comparing modules: rounding and NaN depend on the host | **fixed**: conversion on integers |
| U12 | 9407–9465 `emit_f32_compare` | The host's `FOrd*`/`FUnord*`: under MODE with denormals the host flushes them; no `lg`, `o`, `u`, `f`, `tru`, `class` | **fixed**: IEEE comparisons on bits, 16 operations + `class`, `cmps`/`cmpsx` |
| U13 | 9467–9503 `emit_int_compare` | No `f`/`t` | **fixed** |
| U14 | 9305–9333 `read_mask_bool` | A mask never written in the shader (e.g. start VCC) → error; constants only 0/−1 | **fixed**: the `Wave` value has the bit of its own lane; any constant |
| U15 | 9030–9038 `mask_pred_key` | `exec_hi`/`vcc_hi` treated as the whole mask | **fixed**: a 32-bit read of a per-lane mask is W2 |
| U16 | 9232–9250 `set_lane_predicate` | Carry gated by EXEC (lanes outside EXEC give 0) | **confirmed**: as the interpreter |
| U17 | 7654–7955 `emit_vop2` | No `v_subrev_i32`, `v_subb*`, `v_bfm`, `v_bcnt`, `v_mbcnt`, `v_ldexp`, `v_cvt_pk*` and others | **fixed**: 264 opcodes consistent with the interpreter |
| U18 | 8752–8822 `emit_div_idiom`, 7957–7987 cube | Idioms (division → `OpFDiv`, cube → direction) | **removed** (design, section 4): each instruction separately; the `v_div_scale` scaling case and VCC in `v_div_fmas` are a runtime error |
| U19 | 7384–7422 `v_readfirstlane` | Uniformity analysis in the work group | **removed**: W1 is a named error (design) |
| U20 | whole | No MODE and VSKIP, `_f64` as `UnsupportedInst` without reason | **fixed**: chapter 09 policy, named refusals |

**Findings in the port (including interpreter bugs):**

| # | Finding | Action |
|---|---|---|
| P1 | Interpreter: `v_cmpsx_*` did not write EXEC (`starts_with("v_cmpx")` does not catch `v_cmpsx`) | **fixed** on both sides; `cmpsx` program in the tests |
| P2 | Interpreter: `v_sad_u16` overflowed (panic in debug) with a large accumulator | **fixed** (`wrapping_add`), caught by a property test |
| P3 | Interpreter: VINTRP ignored MODE; the test ABI computed natively, so host flushing leaked (mismatch on unemups4's `vcube_ps`) | **fixed**: the `v_mad_f32` rule on both sides, `float::mad` in the test ABI (ASSUMED, question 1) |
| P4 | Interpreter: a VGPR pair outside the file read VGPR0, a write of the second word outside the file disappeared | **fixed**: named allocation error |
| P5 | Both sides: a direct operand of `s_movrel*` outside the allocation silently skipped | **fixed**: named error (`op-3yj.1`) |
| P6 | 8a: VSKIP as a runtime error, the interpreter skips the instruction (`s_setvskip.skips_valu` diverged when VALU came in) | **fixed**: exact skip through a conditional block |
| P7 | Lane values and code VA from first use could land in a conditional block and not dominate later uses | **fixed**: emission in the entry block |
| P8 | `support::compare` compared exports without the tolerance of the `Host` mode | **fixed** |
| P9 | Interpreter ignores the rounding mode in operations without `rne()` (e.g. `v_rcp`, `v_min`) and FP_DENORM[7:6] | **recorded**: the recompiler refuses every float instruction with RTZ (stricter than the interpreter); f16 as the interpreter (ASSUMED, questions 4 and 10) |
| P10 | The interpreter's `min`/`max` depend on order for ±0 (`min(−0, +0) = +0`, `min(+0, −0) = −0`) | **recorded** (ASSUMED, question 5); the recompiler does the same bitwise |
| P11 | An EXEC copy from `s_and_saveexec_b64` after reading a per-lane mask is marked as a per-lane mask, although it would be correct as a value | **recorded**: conservative; a later read as a value gives a W2 error instead of a result |
| P12 | Design: `v_mbcnt` as W1 | **changed**: with a `Wave` source (EXEC from the launch) it is exact per lane; with a per-lane mask W2 |

Count: 32. Fixed in code: P1–P8 (8). unemups4 divergences replaced by interpreter semantics:
U1–U20 (20; of these U16 confirmed, U18, U19 removed). Recorded as ASSUMED or gaps: P9–P12 (4).

## Gaps (each is a named error)

- **Instruction families:**
  - flow and subroutines (8c);
  - SMRD, MUBUF, MTBUF (8d);
  - MIMG (8e);
  - DS and the LDS direct operand (8f);
  - FLAT.
- **Opcodes:**
  - `_f64` (no f64 on the host);
  - `v_readlane_b32`, `v_writelane_b32`, `v_readfirstlane_b32` (W1);
  - under MODE with f32 denormals: FMA, transcendental functions, roundings,
    `v_div_scale/fmas`;
  - six opcodes the interpreter does not have (`v_cvt_pkaccum_u8_f32`, `v_mqsad_*`,
    `v_msad_u8`, `v_mullit_f32`, `v_qsad_pk_u16_u8`).
- **MODE:** IEEE = 1, rounding ≠ RTE, float fields unknown after `s_setreg_b32` from a register.
- **Per-lane masks** read as a value (W2) or through SCC (W3).
- **Recompiler option for the compilation ladder** (registers in an array with a dynamic index,
  chapter 09) is not in 8b; it belongs to `op-3yj.2` (executor), when it gets
  `VK_ERROR_INITIALIZATION_FAILED`.
- **Static allocation check** does not yet cover the memory instructions of the interpreter
  (8d–8f).

## Tests (MEASURED)

`cargo test` (`graphics/gcn-spirv`): 14 tests and 1 `#[ignore]` (`unemups4_programs_agree`,
`UNEMUPS4=…`); about 1 min on the M5 Pro (debug), of which the VALU property tests about 30 s. Both NaN
modes pass (`OPGPU_NAN=host`). `graphics/gcn`: tests pass with no change to the numbers.
`cargo fmt` and `cargo clippy --all-targets -- -D warnings` run at the end, clean in both
crates.

- `tests/differential.rs`: 275 cases, list of refusals by reason in the test.
- `tests/valu_props.rs`: `every_vector_opcode_agrees` (opcodes from the tables, both NaN modes, budget of
  transcendental functions) and `mask_programs` (14 llvm-mc programs).
- `tests/float_cases.rs`: 40 S21 cases with GCN values and in `Host` mode.
- `tests/corpora.rs`: LLVM (ordinary test) and unemups4 (`#[ignore]`).
- `tests/errors.rs`: named refusals of 8b (f64, W1, W2, W3, allocation, IEEE, RTZ, denormals without
  lowering, MODE from a register).
- `tests/salu_props.rs`, `tests/io_props.rs`: no change in the numbers (719 and 118 consistent).

## Questions for the console (added to F1, `op-5ry.40`)

1. VINTRP and MODE: do `v_interp_p1/p2_f32` flush denormals and apply the NaN rule like
   `v_mad_f32`?
2. Hardware precision of `v_rcp`, `v_rsq`, `v_sqrt`, `v_exp`, `v_log`, `v_sin`, `v_cos` (ULP from the
   correctly rounded value).
3. `v_fract_f32` of a small negative number: 1.0 or 0x3f7fffff?
4. f16 conversions with FP_DENORM[7:6] = 0 (MODE 0x00, 64 CS writes in LN).
5. `v_min/max_f32` with ±0 and with two NaN: which operand and which payload?
6. `v_cvt_i32_f32` with negative overflow: 0x80000000 or 0x80000001?
7. VSKIP: does a skipped instruction also not write VCC or EXEC?
8. Direct SGPR/VGPR index outside the allocation: a read of SGPR0/VGPR0 or something else? Both ports
   give a named error.
9. `v_cmpsx_*`: write to EXEC (expected: yes).
10. Rounding mode in operations where the interpreter ignores it (`v_rcp`, `v_sqrt`,
    conversions).

## Open questions

1. **O-1: NaN switch in the executor.** `Options::nan` is a compilation parameter. The executor
   (port 9) must have it as one global runtime setting and report the mode in its reports.
2. **O-2: cost of the slow path.** The S21 measurement (×1.86 and ×10.6) concerned a benchmark, not emitted
   code. A measurement on a game shader is possible only with flow and memory.

## Coordinator review (2026-10-18)

Two reviewers; some bugs were common to the recompiler and the interpreter, so the differential test did not
see them. Quotes from the Sea Islands guide (`oracles/amd/ci-isa.pdf`, READ).

| # | Remark | Action | Commit |
|---|---|---|---|
| 1 | `vccz`/`execz` as a 64-bit source of a bit instruction read the per-lane mask and gave the result of one lane | **fixed**: W2, unless both halves are `Wave` (VCCZ is "VCC mask is all zeros", table 3.1, p. 3-1); test in `errors.rs` and program `execz_vccz_sources` | `453c5d6` |
| 2 | `s_not_b64` on a per-lane mask: SCC from the value of its own invocation, wrong with all lanes set | **fixed**: `mask::scc_of` ("SCC = 1 if result non-zero", p. 12-27); program `not_all_ones` fails without the fix (MEASURED) | `453c5d6` |
| 3 | `v_cmpx`: only EXEC or also VCC? | **confirmed**: both. "All V_CMPX instructions write the result of their comparison … to both an SGPR (or VCC) and the EXEC mask" (6.2.2, p. 6-3); `V_CMPSX`: "Signal on any NaN. Also write EXEC." (table 12.1, p. 12-111). The change of `v_cmpsx` in the interpreter stays | `453c5d6` |
| 4 | `types()`: `v_cvt_flr_i32_f32` as a float result, CLAMP/OMOD on integer bits | **fixed on both sides**: explicit table of conversion types (pp. 12-77 to 12-87) in `gcn::interp`, used by the recompiler | `6912294` |
| 5 | `v_cvt_f16_f32` with OMOD/CLAMP on a half as on f32 | **fixed on both sides**: named error; the guide sets OMOD/CLAMP for a float result only in f32 (6.2.2, p. 6-3) | `6912294` |
| 6 | `v_fma_f32`, `v_div_fmas_f32`: no zero-sign rule | **fixed**: exactly zero product → `sign(a^b) & sign(c)`; cancellation → +0; underflow → sign of the exact result (recognized fma scaled by 2^128); cases from S21 and new ones in `float_cases.rs`. The host already gave these signs in tries (MEASURED); the rule does not depend on it | `0d39067` |
| 7 | `sin(-0)` and `sin` of negative integer rotations → +0 | **fixed on both sides**: exact rotation reduction (`t - round(t)`) and sign of `t` at an integer number of rotations (p. 12-107; ASSUMED, the guide gives no precision); the property test no longer accepts zero in the absolute budget | `0d39067` |
| 8 | `fract/trunc/ceil/floor/rndne` without a zero-sign rule | **measured**: the host gives `ceil(-0.5) = trunc(-0.5) = rndne(-0.4) = floor(-0) = -0` and `fract(-0) = fract(-1) = +0` (MEASURED); **fixed** anyway on bits (pp. 12-75, 12-91, 12-103, 12-107) | `0d39067` |
| 9 | `v_div_fmas` with an error at every denormal, also in flush mode | **fixed on both sides**: inputs by MODE as `v_fma_f32` (p. 12-121 is silent about denormals; ASSUMED, a sentence from the RDNA2 guide does not apply to GFX7); runtime error only with VCC | `0d39067` |
| 10 | ABS/NEG on an f16 source (`v_cvt_f32_f16`) with f32 masks, NEG ignored | **fixed on both sides**: named error; the guide places ABS/NEG for float inputs without specifying the sign bit of f16 (6.2.1, p. 6-3) | `6912294` |
| 11 | `v_lerp_u8`, rounding bit | **confirmed**: S2.u[24], [16], [8], [0], that is bit 0 of each byte (p. 12-123) | `0d39067` |
| 12 | `mask_programs` without a consistency assertion | **fixed**: each program must have at least one consistent try, each refusal must be in `NAMED` | `453c5d6` |
| 13 | `same()` read `OPGPU_NAN` instead of the compilation mode | **fixed**: `compare(.., nan)`; test `strict_mode_rejects_a_nan_payload_difference` builds both modes in one binary | `a7c3863` |
| 14 | interpreter error + error in any lane = consistency | **fixed**: each lane in EXEC is run separately on the interpreter; the module must have an error exactly in these lanes and with the bit of the error class (`support::check_faults`) | `a7c3863` |
| 15 | coverage: src2 of VOP3 as a per-lane mask, `vccz`/`execz`, masks of all ones | **added**: programs `src2_lane_masks`, `all_ones_src2`, `execz_vccz_sources`, `not_all_ones`; full EXEC in every third try | `453c5d6` |
| 16 | the VSKIP range and the RTZ refusal in the interpreter | **quoted**: VSKIP skips "valu, vmem, export, lds, gds" (table 3.3, p. 3-5; S_SETVSKIP p. 12-37); VINTRP is not listed and is skipped as a vector instruction (ASSUMED). FP_ROUND is defined (table 3.3, p. 3-5), but there is no way to round each opcode, so refusing with RTZ is a model choice, not guide behaviour (ASSUMED). Both points added to F1 | this commit |

Numbers after the fixes (MEASURED, both NaN modes): differential test 221/221; VALU properties 264
opcodes in 1 993 tries; mask programs 18, each consistent; float cases 58/58; LLVM 39/39;
unemups4 100/100; I/O properties 118 consistent and 35 errors checked lane by lane.

## Coordinator review, round 3 (2026-10-18)

| # | Remark | Action | Commit |
|---|---|---|---|
| 1 | `fma_flushed`: the scaled remainder could be subnormal and flushed by the host | **fixed**: the sign of a small result on integers. For non-zero normal `a, b, c` with opposite product and `c` signs, we compare exactly `\|a*b\| = ma*mb * 2^(ea+eb-300)` (48 bits) with `\|c\| = mc * 2^(ec-150)`; equal ones cancel to +0, otherwise the larger one's sign wins. The review example has `c = (1+2^-22)·2^-252`, which cannot be written in f32 (below the subnormal range); possible cases with a remainder around 2^-172 are in the tests on both sides. The interpreter computes them exactly (`f32::mul_add` on the CPU and MODE flushing), unchanged. Tests: 5 cases (fma, div_fmas); 2 048 lanes of near cancellation on the GPU (995 × −0, 1 053 × +0; the host's own fused result already has these signs, MEASURED); the CPU rule against the exact sign on 1 153 830 small results, including 10 967 exact cancellations | `9908409` |
| 2 | Lane error check accepted a partial coverage (`got & want`) | **fixed**: the lane's error word must equal the class bit exactly | `1c7cc1d` |
| 3 | SCC of type `Any` after `s_not_b64`: does every consumer refuse? | **checked**: every SCC read goes through `Ctx::get`, which refuses with W3. A test for `s_cselect_b32/b64`, `s_cmov_b32/b64`, `s_cmovk_i32`, `s_addc_u32`, `s_subb_u32` and `src_scc` as a scalar and as a vector operand. `s_cbranch_scc0/1` is flow (8c must refuse `Any`). `s_cmp` restores SCC of `Wave`. No consumer accepted `Any` silently | `2ed468a` |
| 4 | `sin` for \|x\| > 256 gives +0 | **confirmed by the guide**: "Out of range input results in float 0" (V_SIN_F32, p. 12-107), "float 1" (V_COS_F32, p. 12-77). The guide does not give the sign of "float 0", so +0 stays (ASSUMED). The comment about the signed zero narrowed to the domain. 4 cases outside the domain | `130d08f` |
| 5 | Default integer type in `vop_types` for an unknown name | **fixed**: the table names explicitly 171 names other than comparisons, and comparisons are parsed according to the grammar of tables 12.1–12.3. An unknown name gives `None` and a named error on both sides. Test `graphics/gcn/tests/vop_types.rs` checks all 676 entries of the VOP1/VOP2/VOPC/VOP3 decoder tables | `12c7386` |
