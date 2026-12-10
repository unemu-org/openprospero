# Port from unemups4: GCN → SPIR-V recompiler, fragment 8c (control flow)

Third piece of port 8 (`op-bmr.35`; design: `docs/research/port-gcn-spirv-design.md`, section 5;
decisions: chapter 09, "Shaders", including O-3: light uniformity analysis for `s_cbranch_vcc*`).
Date: 2026-10-18. Branch `port/gcn-spirv-8c` from `570fcb4`. Crate `opgpu-gcn-spirv`.

Markers:

- **MEASURED**: run here (tests, Apple M5 Pro, MoltenVK 1.4.2, SPIRV-Tools v2026.4);
- **READ**: read in the primary source (Sea Islands ISA guide, unemups4 `6774735`);
- **ASSUMED**: a conclusion or hypothesis without measurement.

## Summary

**Library: 7 587 lines (8c adds 2 050, including `flow.rs` 1 021). 21 findings of the port (6
fixed in the port, 12 discrepancies of unemups4 replaced by the model, 3 recorded as ASSUMED),
16 findings of the coordinator's first review and 1 found by it, 13 findings of the second review,
then the per-lane model v2 ("shrink-only", section on it: invariant INV with a proof instead of
successive patches). The numbers in the table are after the implementation of model v2.**

| Oracle | Result (MEASURED, both NaN modes) |
|---|---|
| `spirv-val --target-env vulkan1.1` | every module that was run: 225 cases, 60 LLVM programs, 131 unemups4, 300 random programs, 150 CFG shapes, calls |
| Differential test, `interp_cases.txt` (275) | **225/225** runs agree (8b: 221; +4 control-flow cases); 7 rejected by both sides; 43 named refusals (8d/8f 37, IEEE 2, W1 4) |
| LLVM corpus (159 PS) | **60 translated, 60 agree** (MODE 0xC0 and 0, two runs each; before review 96, after the first 62, after the second 58); first refusal: R-c 55, R-h 17, W3 16, O-3 9, EXEC write (R-a/R-b) 1, C6 1; runs within the step limit: `random_106` in MODE 0xC0 |
| unemups4 corpus (201, `#[ignore]`) | **131 translated, 131 agree** (unchanged); 8 runs: interpreter error = runtime error of the module; refusals: memory 28, images 20, O-3 14, LDS 4, W3 4; 0 runs over the step limit |
| Random structured programs (300, `flow_props.rs`) | **177 agree on the whole final state and exports** (after the second review 146), 0 divergences; refusals: O-3 58, reading a region's value outside it 43, R-c 14, R-h 6, C6 2; 217 skipped Diverged registers (most 10 in one program, limit 35). The generator was changed in the first review (T1, T2), so the numbers are not comparable with the 277 from before it |
| CFG shapes (20 000, generator `cfg_props.rs`) | 8 124 translated (before review 7 928, after the second 7 857), the rest are named errors (including R-h 141); 0 panics; 150 run: 137 agree, 13 over the step limit |
| EXEC ∧ U in a per-lane region | 10/10 agree: U ∈ {0, −1}, EXEC full, sparse, one lane (41 and 0), 0 |
| O-3 exactly (`vcc_branch_is_translated_only_when_proven_uniform`) | 24/24 VCC branches with proven uniformity agree (both directions; EXEC full, random, one lane, 0); 2 unproven refused |
| Calls (`calls.rs`) | return, bad return address (BadReturn), no subroutine (NoSubroutine), return from a selection arm, `s_getpc_b64` in a subroutine, fixed target and candidate limit: 6/6 |
| Review regressions (`flow_regress.rs`) | round 1: B1–B5, R3 named errors, R2 agrees from model v2; round 2: C1–C6 named errors, C2 agrees; variants of B1 (S3): 3 refused, `s_mov_b64 vcc` agrees from v2; runtime error in a loop and in a subroutine stops the call; model v2: w1–w5b named errors (w5, w5b only translated), V1–V3 (proof points) named errors, V2 allowed agrees, m1–m3 named errors, m4 agrees; unit test of disagreeing VCC half markers under shadow |

The design predicted 228 cases, LLVM 159/159 and unemups4 145/203. Differences:

- **Cases: 225.** The prediction of 224 + 4 from 8b was 3 too high; these are the named refusals
  from 8b (IEEE 2, LDS direct 1).
- **LLVM: 96.** The coordinator decided that per-lane SCC in `s_cbranch_scc*` is a named error
  (W3). All LLVM programs with `kill` have such a jump (`s_andn2_b64 s[..], s[..], vcc;
  s_cbranch_scc0`). Measurement of the alternative (MEASURED, code withdrawn): with per-lane SCC
  under the H-lane rule it is **115/159 agreeing**, and the new refusals are jumps on SCC written in a
  per-lane region (23). For the owner's decision (question O-1).
- **LLVM, O-3 refusals (16).** These are tests "some lane is active" on a mask from a comparison
  (`v_cmp` divergent, then `s_and_b64 vcc, exec, s[..]`): a reduction across the wave, which the
  single-invocation model does not count.
- **LLVM after review: 62.** The drop from 96 comes from rules B3 and R2: 39 programs jump on EXEC or
  VCC written in a per-lane region, outside it (READ in the output of `CORPORA_TRACE`: the LLVM
  if-else pattern `s_xor_b64 exec, …` and the counters of divergent loops), 9 read such a value
  through VALU. Before the review these programs agreed (MEASURED), but only because random waves did
  not hit cases B1–B4 (ASSUMED). The proof of their correctness is the H-lane work (question O-1 and
  the coordinator's bead), not this fragment.
- **unemups4: 131.** 14 O-3 refusals are hand-written `v_cmp` + `s_cbranch_vccz` on per-lane data
  ("KNOWN ASYMMETRY" of unemups4); 4 are W3.

## Model

### Emission from the region tree

- The input is `opgpu_gcn::cfg::structurize` (no second structurizer). Each `Region` gives a SPIR-V
  construction:
  - `Block`: instructions without a jump; `s_branch` is simply the next region;
  - `If`: `OpSelectionMerge` + `OpBranchConditional`; an arm that ends in `break`, `continue` or the
    end of the program does not jump to the merge; a selection without a merge gets an unreachable
    merge block;
  - `Loop`: header block with only `OpLoopMerge`, body from the GCN header, `continue` target
    executing the GCN continue block (or just the backward jump), merge block;
  - duplicated tails are simply translated a second time.
- **`s_endpgm` anywhere** is the `OpReturn` of the program function. The program is a separate
  function; `main` loads the start values, calls the program and runs `HostAbi::end`. Registers are
  module variables, so the state is visible after the return.
- **Static facts** (`regs::Flow`) are joined at merges. They cover the register distribution,
  divergence, uniform VGPRs, MODE, registers written on every path, the origin of EXEC∧U and the 0/−1
  masks.
  - The loop header assumes the facts from the entry.
  - If the back edge brings less precise facts, the program is translated again with the widened
    assumption (`flow::Hints`, at most 8 attempts). This is a fixed point through repeated
    translation, without a second implementation of the analysis.
- **Registers read before written** are computed against writes that are certain on every path, not
  against the emission order (a register written in one arm gets the start value).

### Jump conditions (`flow::cond`)

| Jump | Register | Translation |
|---|---|---|
| `s_cbranch_scc0/1` | SCC shared by the wave, not divergent | wave condition, exactly |
| | per-lane mask SCC (`Spread::Any`) | **named error W3** (coordinator's decision) |
| | divergent SCC, inside a per-lane region | per lane (H-lane) |
| | divergent SCC, outside such a region | named error |
| `s_cbranch_execz/execnz` | EXEC shared by the wave, not divergent | `EXEC == 0` of the whole wave, exactly |
| | EXEC per lane or divergent | **the EXEC bit of its own lane (H-lane)**; arms and loops with such an exit are a per-lane region |
| `s_cbranch_vccz/vccnz` | VCC shared by the wave, not divergent | `VCC == 0` of the whole wave, exactly |
| | VCC = EXEC ∧ U, U ∈ {0, −1} shared by the wave | "U = −1", only in an arm of an EXEC test that lanes in EXEC take, with EXEC unchanged since the entry (review C4): every invocation there is a lane in EXEC, so the answer is exact (with H-lane); also on the live side of a W3 kill with EXEC a copy or WQM of the tested mask (`Flow::wave_nonzero`, `s35-vcc-uniform.md`), including a copy saved by `*_saveexec_b64` and restored (`s35-ps-ancillary.md`) |
| | any other per-lane VCC | **named error O-3** |

- **Uniformity analysis (O-3):**
  - a VGPR is uniform when it was written by a VALU instruction whose sources are all uniform:
    constants, SGPRs shared by the wave and not divergent, other uniform VGPRs.
  - The fact applies to an EXEC "epoch" (every EXEC write changes it) and carries the SPIR-V word of
    the value. Every invocation computes it the same way, so it also stands for lanes outside EXEC.
  - Lane-dependent opcodes are not included (`v_mbcnt`, `v_cndmask`, moves, `v_div_fmas`).
  - A comparison with uniform sources under EXEC shared by the wave writes the mask as a wave value:
    `test ? EXEC : 0`. The VCC jump is then exact, and the mask is valid for every read.
  - Facts do not pass through the loop header or through a block under the VSKIP test.
- **EXEC ∧ U** is the LLVM pattern for a uniform jump inside divergent code (`s_mov_b64 s[..],
  -1`; `s_and_b64 vcc, exec, s[..]`; `s_cbranch_vccnz`).
  - The answer "U ≠ 0" is written to a shadow variable at `s_and_b64`/`s_andn2_b64`.
  - Every invocation takes this answer, including a lane outside EXEC. The version "own VCC bit"
    gave lanes outside EXEC always 0 and looped them in a loop that the wave leaves (MEASURED on
    `random_027`: a hung dispatch).

### H-lane and divergence

- **A per-lane region** is the selection arms with a per-lane condition and the whole loop whose block
  has `s_cbranch_execz/execnz`.
- A scalar value written in such a region, or computed from a divergent one, is **divergent**
  (`Spread::Diverged`): every invocation holds the value of the path of its own lane.
- Divergence carries the marker of the region instance that wrote it (`Flow::diverged`; every entry
  into an arm or a loop body is a new instance, and the loop header turns the markers from the
  previous turns into "foreign").
- **Allowed:**
  - a read by SALU that writes only scalar registers (divergence passes on; the kind of read follows
    from the instruction in `Ctx::at`, review C1);
  - a read in the same region instance that wrote the value, also of the EXEC bit as the mask of a
    vector instruction's write.
- **Named error:** VALU, jump, message, lane mask (`Lane::mask`), call target or return address
  reading a divergent value anywhere else, at any depth (review B2, B3, C1); a vector instruction
  under EXEC written in the region, outside it (review C6); a call target or return address that is
  divergent at all (C1).
- **Loops:** a lane outside EXEC takes its own EXEC test arm; if this arm can return to the loop
  (`continue` at any depth, or a further part of the body when the second arm may leave the loop),
  and the continue block does not move lanes outside EXEC out of the loop, it is a named error
  (review B4, C3).
- **The comparison of the final state** skips divergent registers. Exports are compared per lane: the
  test ABI writes only the exports in which the lane is in EXEC, with a counter at runtime (an export
  in a loop or in a duplicated tail is several records). An export of a lane outside EXEC has no
  effect.
- Hypothesis H-lane (ASSUMED in the design) passed on 58 LLVM programs, 131 unemups4, 146 random and
  138 CFG shapes without divergence (MEASURED). Before the review it also passed on 96 LLVM and 277
  random programs, but both reviews showed programs on which it is false (B1–B4, C1–C6). It is not
  proven. Programs that break its conditions statically get a named error.

### Fetch shader call

- `s_swappc_b64 s[r], s[t]`: writes the return address (`code_va + 4·start of the next block`), and
  then a chain `if (target == VA)` over the registered subroutines (`compile_full`). No match is
  `Fault::NoSubroutine`, like the `NoSubroutine` of the interpreter.
- **The subroutine is pasted into a loop executed once; its `s_setpc_b64` is a `break`.** Justification
  against a separate SPIR-V function:
  - analysis (distribution, divergence, uniformity, MODE) flows through the call without an interface;
  - a return from any selection in the subroutine is a structural `break`;
  - the subroutine is called once per VS (Celeste, unemups4), so the copy costs nothing;
  - no second function with parameters is created (ADR-010).
  A return from a loop of the subroutine is a named error (no fetch shader has one, ASSUMED).
- The return address is checked at runtime (`Fault::BadReturn`, like the `BadReturn` of the
  interpreter). `cfg::check_call` does not filter candidates, because the interpreter does not either.
- `s_getpc_b64` in a subroutine gives its own VA.
- A call in a per-lane region or from a subroutine is a named error.

### Other

- **VSKIP:** when some instruction of the program or of a subroutine may write MODE (`s_setreg*`,
  `s_setvskip`), every vector instruction is under the test. In 8b the emission order decided, which
  would be wrong with loops.
- **Test ABI:**
  - counters of exports and messages at runtime (`Private` variables with an initializer);
  - a record overflow is the `FAULT_RECORDS` error bit;
  - `ExportSite::index` is now the number of the place in the code, not the number of executions.
- **Test runs** skip a wave that the interpreter does not finish within the step limit (a loop with a
  random bound). On the GPU nothing would stop it, and a hung dispatch breaks the next ones.

## Provenance and licence

- Reviewed unemups4 code (`677473512722`, READ):
  - `recompile.rs`: 5766–6194 (emission of regions, conditions, loops), 9021–9135 (divergence of
    predicates, `operand_uniform`, `require_uniform_scc`), 3205–3230 and 5150–5280
    (`s_setpc`/`s_swappc`);
  - `fetch_call.rs` entirely (323).
- The semantics of jumps, calls and returns come from `opgpu_gcn::interp` and `opgpu_gcn::cfg`.
- Licence BSD-2-Clause.

## Review log

| # | Place in unemups4 | Finding | Action |
|---|---|---|---|
| U1 | 5766–5781 `emit_cfg` | Own `cfg::structurize` (a second structurizer) | **replaced**: the tree from `opgpu_gcn::cfg` |
| U2 | 5784–5830 `cond_predicate` | `s_cbranch_execz/execnz` on an EXEC that is never written, folded statically to "never/always" | **fixed**: runtime test of the full EXEC (a wave may start with EXEC = 0) |
| U3 | 5784–5800 | `s_cbranch_vccz/vccnz` on the bool of its own lane without a uniformity check ("KNOWN ASYMMETRY") | **fixed**: O-3 analysis or a named error |
| U4 | 5800–5830 | `execz` per lane without tracking the scalar effects in the skipped arm | **fixed**: divergence of scalar values, named error when read after the region |
| U5 | 9121–9131 `require_uniform_scc` | SCC from a divergent mask at a jump is a refusal | **confirmed** (W3) |
| U6 | 6185–6194 `cond_bool_for_branch` | A jump on a predicate "never written in this shader" (VCC from the launch) is an error | **fixed**: the start value is shared by the wave and exact |
| U7 | 9109–9114 `operand_uniform` | An SGPR is always uniform, also when computed in divergent code; a VGPR is uniform regardless of EXEC changes | **fixed**: SGPR shared and not divergent; VGPR in an EXEC epoch, with the value computed by every invocation |
| U8 | 5960–5977 | `s_endpgm` as `OpReturn` from `main` (end ABI everywhere or nowhere) | **changed**: the program is a function, `HostAbi::end` once in `main` |
| U9 | 6100–6145 `emit_loop_region` | The continue block is always just the backward jump; the exit condition is in the body | **changed**: the GCN continue block is the `continue` target (do-while loop without duplication) |
| U10 | 5875–5890, 6118 | Group barriers with LDS in many waves | **moved** to 8f |
| U11 | `fetch_call.rs` 122–170 | Pasting at the stream level: the return address is not written to `sdst`, the return is not checked, one call, a recognized shape, renumbered offsets (`s_getpc_b64` in a subroutine gives a wrong address) | **fixed**: `Call` from `cfg`, writing the return pair, return check, the VA of the subroutine |
| U12 | 5280–5300 | `s_setpc`/`s_swappc` outside a fetch shader close a region without a name | **fixed**: `cfg` rejects the indirect jump with a named error |

**Findings in the port:**

| # | Finding | Action |
|---|---|---|
| P1 | VCC = EXEC ∧ U evaluated with the bit of its own lane looped lanes outside EXEC in a loop that the wave leaves (`random_027`, a hung dispatch) | **fixed**: a shadow variable with the wave's answer; ASSUMED: some lane in EXEC |
| P2 | Uniformity of VGPRs only "in EXEC lanes": lanes outside EXEC kept old values, and the comparison mask stopped being a wave value | **fixed**: the fact carries the value word, computed the same way in every invocation |
| P3 | `mask::salu_end` took the list of writes before divergence saw it | **fixed**: a copy |
| P4 | `cfg::check_call` filtered candidates, while the interpreter calls and reports BadReturn | **fixed**: the return check at runtime |
| P5 | A register read before written was computed in emission order: a write in one arm hid the lack of a value on the other | **fixed**: a set of certain writes in `Flow` |
| P6 | Random inputs as loop bounds hung the GPU; a hung dispatch broke all the next ones | **fixed** in tests: skipping waves that exceed the interpreter's step limit, registers small more often |
| P7 | VSKIP exchange: a test dependent on the emission order | **fixed**: static review of the program and subroutines |
| P8 | H-lane: scalar values in a per-lane region | **recorded** (ASSUMED, measured without divergence) |
| P9 | EXEC ∧ U: the assumption "some lane in EXEC" | **recorded** (ASSUMED, question for the console) |

Count: 21. Fixed in the port: P1–P7 (6 in code, 1 in tests); unemups4 discrepancies: U1–U12;
ASSUMED: P8, P9 and the measurement W3 (question O-1).

## Coordinator review, round 1

Each fix has a regression test that did not pass before the fix. The "before" values were measured on
the code `5eb722c` (MEASURED, M5 Pro), the "after" on this branch. Programs B1–B5, R2 and R3 are in
`tests/flow_regress.rs`; the wave has all lanes in EXEC, and `v0 < v1` exactly in lanes 40–63.
Jump semantics: `s_cbranch_*` tests the whole register of the wave (`S_CBRANCH_EXECZ: if (EXEC == 0)`,
`S_CBRANCH_VCCZ: if (VCC == 0)`; the Sea Islands guide, 4.2 and the SOPP descriptions, READ). The whole
wave goes one way, also the lanes outside EXEC. Each rule below makes sure that the model "one
invocation per lane" gives the same path or a named error.

| # | Finding | Before (MEASURED) | Fix | After (MEASURED) |
|---|---|---|---|---|
| B1 | Facts `full`/`exec_and` held on a half: a write of `s5` after `s_mov_b64 s[4:5], -1` left the "full" pair; the VCC shadow did not check divergence of the upper half | lane 40: `v3 = 0x0`, interpreter `0x3f800000` | facts keyed by the pair, cleared by a write of either half; the shadow requires `!diverged(hi)` | O-3 refusal |
| B2 | `Lane::mask` (e.g. `v_cndmask` with VCC) read a divergent mask without a check | lane 0: `v3 = 0x40000000`, interpreter `0x3f800000` | the mask read checks divergence; the exception only for the bit of its own lane in EXEC | "…read by a vector instruction outside that region" |
| B3 | A read of a divergent SGPR in another per-lane region (a sibling) passed, because only depth counted | lane 0: `v3 = 0x0`, interpreter `0x5` | region instance markers (`Ctx::frames`); read only in the instance that wrote it | "…outside that region" |
| B4 | `s_cbranch_execz` per lane on the back edge: lanes outside EXEC (bit 0) always return to the loop that the wave leaves | translated (lanes outside EXEC circle forever; not run, to avoid hanging the GPU) | a named error for a per-lane jump on the back edge and in the continue block that lanes outside EXEC go through, unless the loop has an exit for them (`inactive_leaves`) | "a per-lane EXEC test sends lanes outside EXEC round a loop again…" |
| B5 | U from EXEC ∧ U written in a per-lane region taken as a wave value | translated | `!diverged(U)` always | O-3 refusal |
| R1 | The shadow answer "U ≠ 0" is not exact: GCN asks `EXEC ∧ U ≠ 0`, which is an OR across the wave | — | exactness per invocation is impossible with EXEC per lane (it needs a wave reduction, W1). The shadow is allowed only in a per-lane region that the wave entered with a non-empty EXEC; the assumption "some lane in EXEC" stays ASSUMED (P9, question for the console) | shadow test: 10/10 with EXEC full, sparse, one lane and 0; O-3 test: 24/24 with EXEC = 0 |
| R2 | `s_cbranch_execz` on a divergent EXEC at depth 0 (after a divergent loop) taken per lane | translated | EXEC/VCC unreadable outside the region is a named error (the same rule as B3) | "a branch on EXEC or VCC written under per-lane control flow, outside that region" |
| R3 | No proof that `s_sendmsg` in a per-lane region is rejected | rejected by rule W2 (per-lane EXEC) | its own reason and test in `errors.rs` and `flow_regress.rs` | "s_sendmsg under per-lane control flow" |
| R4 | Why divergent SGPRs in the final state are not visible | — | `s_endpgm` ends the wave (guide, 4.1, READ); nothing reads registers afterwards. The output is the exports, memory and messages. A production `HostAbi` does not exist yet (READ: the only implementations are test ABIs); the contract is written in the comment of `HostAbi::end`. The test ABI skips Diverged registers and counts them (T3) | documentation |
| R5 | `expect` in `flow.rs` and a selection without a merge with an open arm | no panic on 20 000 CFG shapes (MEASURED on `5eb722c`; the test did not catch the error before the fix) | `CompileError::Shape` instead of a panic; a selection without a merge with an open arm is `Shape` | 0 panics on 20 000 shapes, assertion of the numbers |
| R6 | A fixed call target pasted all registered subroutines | a module with 6 subroutines: 20 038 words, with 1: 19 253 | the fixed target (`consts`) pastes only its own subroutine; an unknown target: at most 4 candidates (`MAX_CANDIDATES`), more is a named error | 19 253 = 19 253; 4 candidates agree (s5 = 0x2000 and 0x5000), 5 is an error |
| T1 | Generator without SALU in the regions | — | SALU in arms and loops | 0 divergences; new refusals in random: 45 reads outside the region, 12 B4 |
| T2 | No case of EXEC ∧ U in the generator | — | case 6 and a separate test with EXEC sparse, one lane and 0 | 10/10 |
| T3 | Number of skipped Diverged registers not visible | — | counted; limit 39 halves (registers written in regions by the generator) | 204 total, most 10 |
| T4 | Assertions of `flow_props` numbers not exact | — | `EXPECTED_COUNTS` (agreeing, step limit, refusals by reason, Diverged) and the CFG shape numbers in the assertion | as in the results table |
| T5 | Numbers of corpus runs within the step limit not checked | — | counted separately for MODE 0xC0 and 0, asserted; the limit tested by `CORPORA_STEPS` | LLVM [4, 2] at 10⁵, 10⁶ and 10⁷ steps (`llc_loop_break` 2+2, `llc_uniform_loop` 1, `random_136` 1: a loop bound from a random input); unemups4 [0, 0]. Raising the limit gives nothing, 10⁵ stays |

**Found during review:**

| # | Finding | Action |
|---|---|---|
| P10 | A runtime error (`NoSubroutine`, `BadReturn`, `v_div_*`) set only the error bit, and the call went on. The interpreter stops, so the module circled in a loop that the interpreter had interrupted (CFG shape no. 29: a hung dispatch, MEASURED) | **fixed**: `Ctx::fault_stop`, an error ends the call (`OpReturn` of the program) |

Coordinator's decision O-1: per-lane SCC of W3 stays a named error in 8c; H-lane for SCC is not
implemented (separate bead).

## Coordinator review, round 2

Coordinator: each round found another hole in tracking the per-lane facts, so where a fact is hard
to keep correct I choose the more cautious rule. Fewer translated programs is acceptable, a silently
wrong program is not.

Each regression test was run on `8690b59` (a copy of the branch in a separate worktree with the new
tests; MEASURED, M5 Pro). The programs are in `tests/flow_regress.rs` (`review_round_2_regressions`);
the wave is as in round 1: all lanes in EXEC, `v0 < v1` exactly in lanes 40–63. Programs that hang the
GPU (C3) are not run: the test only translates them.

| # | Finding | Before, on `8690b59` (MEASURED) | Fix | After (MEASURED) |
|---|---|---|---|---|
| C1 | Reading the call target and the return address (`c.get64`) used a stale `scalar_consumer` flag (set by the previous instruction), so a foreign divergent SGPR passed | call: the EXEC arm writes `s0 = 0x2000`; lane 0: `v3 = 0x40000000` (subroutine 0x3000), interpreter `0x3f800000`. Return: the subroutine shifts `s2` in the EXEC arm; interpreter BadReturn, lane 0: error word `0x0` | the flag now follows from the instruction in `Ctx::at` (SALU that writes only scalar registers; not `s_setpc`/`s_swappc`), not from the previous one; the target and return address are read by `Ctx::control64`, which rejects a divergent half in every region. Review of reads: VSKIP (MODE), `s_sendmsg` (M0), `v_interp` (M0), export and vector write (EXEC) are strict, because they are not SALU | both: "a call target or return address written under per-lane control flow" |
| C2 | `Flow::covers` skipped `consts`: the loop header kept a constant from the entry, and a call target changed at the end of the body pasted the old subroutine in the second turn | loop calling 0x2000, then 0x3000: lane 0: error mask `0x4` (NoSubroutine), interpreter without error | the loop header clears `consts` (as `uniform`), and `covers` compares `consts` and the new `exec_kept` | agrees (both candidates pasted) |
| C3 | The B4 check looked only at `continue` at the start of an arm; `Seq[Block(x), Continue]`, a nested selection and a loop without a continue block passed (GPU hang) | three shapes translated (`C3_SEQ`, `C3_NESTED`, `C3_LATCH`; not run) | `flow::exits` counts the region's exits (fall-through, `continue`, `break`, end) over all paths, `flow::rounds` the further part of the loop body (stack `Emitter::kont`). The arm of lanes outside EXEC is an error when it can reach `continue` or fall into the further part of the body that returns to the loop, while the second arm may leave it, unless the continue block moves lanes outside EXEC out (`inactive_leaves`) | three named errors "…round a loop again…" |
| C4 | The shadow answer R1 ("some lane in EXEC") did not follow from a guard on entry: EXEC may become 0 in the region (`v_cmpx` with no lane) | `v_cmpx_lt_f32 vcc, v1, v1` in an arm, then `s_and_b64 vcc, exec, s[4:5]; s_cbranch_vccz`: lane 40: `v3 = 0x3f800000`, interpreter `0x0` | the fact `Flow::exec_kept`: a marker of the EXEC-test arm that lanes in EXEC take, set on entry and cleared by every EXEC write (`Ctx::set`); the shadow only when `Ctx::exec_nonzero` | O-3 refusal |
| C5 | A masked update (`s_andn2_b64 d, d, exec` and similar) left the old marker, also "none": `d` shared by the wave before the region stayed so, although the copies in the region had `d & ~EXEC` | an arm with `exec = s[40:41]` (the wave's EXEC) and a nested EXEC arm with `s_andn2_b64 s[20:21], s[20:21], exec`, then `s_cmp_eq_u32 s20, 0; s_cbranch_scc1`: lane 0: `s20 = 0xffffffff`, interpreter `0x0` | **removed entirely**: `masked_update`, `Flow::shrunk`, `saved`, `sub_exec`, `ones`, `keep_tags` and the re-translation `nonshrink` (a fact hard to keep; in round 1 it gave one LLVM program). A write in a region carries the region's marker | "a branch on SCC written under per-lane control flow, outside that region" |
| C6 | The exception "EXEC bit for a vector write" returned before it set `read_diverged`; a VALU result in an SGPR/VCC pair outside the region with divergent EXEC was shared by the wave. More broadly, the same exception trusted the EXEC bit of a lane that skipped an EXEC write in the region (`s_mov_b64 exec, -1`) | VCC: `v_cmp_lt_f32_e64 s[20:21]` after such a region: `s[20:21]` (Lane) `0x0`, interpreter `0xffffffff`. VGPR: `v_mov_b32 v3, 1.0` after it: lane 0: `v3 = 0x0`, interpreter `0x3f800000` | the exception only in the instance of the region that wrote EXEC; outside it a named error (more cautious than the coordinator's proposal, which does not catch the VGPR variant); `read_diverged` set before the exception | both: "a vector instruction under an EXEC written under per-lane control flow, outside that region" |

**Smaller:**

| # | Finding | Action |
|---|---|---|
| S1 | `self.p.blocks[next]`, `[b]`, `[cb]` without a check | `Emitter::term` and `.get()` with `CompileError::Shape`; `divergent_loop` for a block outside the program takes the loop as per lane (the safe side) |
| S2 | `abi.end` runs after an error that stops the call, with the facts of normal ends | **documented** in `HostAbi::end` and `Ctx::fault_stop`: the final state after an error does not matter; the interpreter then does not end, and the test ABI compares only the error words (`check_faults`). I do not join facts from the error place: the production ABI does not read the final state (R4) |
| S3 | Variants of B1 without a test; an error in a loop and in a subroutine | `exec_and_ends_with_any_write_of_the_pair`: `v_cmp` to VCC, a write of VCC_HI only, `s_mov_b64 vcc, s[8:9]`, `s_and_saveexec_b64 vcc, s[8:9]` after `s_and_b64 vcc, exec, s[4:5]`: all O-3 refusal (MEASURED also on `8690b59`). `faults_stop_inside_loops_and_subroutines`: an endless loop calling a subroutine with `v_div_fmas_f32` at VCC = −1 (DivFmas) and calling 0x4000 (NoSubroutine): agrees with the interpreter |
| S4 | The T3 limit in the comment summed to 37, not 39 | derived from `Gen`: s0–s11, s20–s37, VCC, EXEC, SCC = 35; the test also checks that every Diverged register is in this set |
| S5 | A refusal for a later wave in the corpus returned without counting | `Tally::refused_later`, assertion of an empty list (both corpora: 0) |
| S6 | LLVM 96 → 62: are the "outside that region" refusals real reads between regions? | manually (list below) |
| Q | The VCC shadow jump checked only `exec_and(lo)` | an explicit check: both divergence markers of VCC equal (both halves from one `s_and_b64`); a comment in `flow::cond` on why not `!diverged(hi)`: a VCC written in a per-lane region is always divergent there |

**C2: fields of `Flow` in the loop header.** Each field is cleared or compared by `covers`:

- compared: `spread`, `diverged`, `mode`, `exec_and`, `full`, `within`, `consts`, `exec_kept`;
- cleared: `uniform` (and `epoch` incremented), `consts`;
- `definite`: not needed; paths from the header only add writes, so the back edge always has a
  superset of the set from the entry, and the join gives the set from the entry (READ in `Flow::join`).

**S6: manual review of the "outside that region" refusals in the LLVM corpus** (after this round;
`CORPORA_TRACE=1` and the disassembly `opgpu_gcn::disasm`, READ). 11 programs:

| Program | Refusal | What it reads | Assessment |
|---|---|---|---|
| `llc_continue` | `s_cbranch_execz` @10, continue block | `s[4:5]` from `s_orn2_b64 s[4:5], vcc, exec` in the arm @24 | a real read between regions (the masked-update idiom from C5) |
| `llc_loop_break` | `s_cbranch_execz` @9 | `s[2:3]` from `s_andn2_b64 s[2:3], s[2:3], exec` in the arm @15 | real (as above) |
| `random_047` | `s_cbranch_execz` @11 | `s[2:3]` from `s_andn2_b64` in block @4 in the arm | real (as above) |
| `random_076` | `s_cbranch_execz` @11 | `s[2:3]` from `s_andn2_b64` in block @4 in the arm | real (as above) |
| `random_105` | `s_cbranch_execz` @9 | `s[6:7]` from `s_andn2_b64` in the arm @15 | real (as above) |
| `random_123` | `s_cbranch_execz` @15 | `s[6:7]` from `s_andn2_b64` in block @8 in the arm | real (as above) |
| `random_130` | `s_cbranch_execz` @8 | `s[2:3]` from `s_andn2_b64` in the arm @14 | real (as above) |
| `random_060` | `s_cbranch_execz` @14 | EXEC written in the "then" arm (`s_and_saveexec_b64` @6, `s_or_b64 exec` @12), read by `s_andn2_saveexec_b64` in "else" | real (EXEC from the arm) |
| `random_004` | `s_cbranch_vccz` @21 | `s[2:3]` written in both arms of the selection `s_cbranch_scc1` on SCC from `s8` of the region | **over-refusal** |
| `random_012` | `s_cbranch_vccz` @10 | `s[4:5]` from both arms of the SCC selection on `s1` of the region | **over-refusal** |
| `random_118` | `s_cbranch_vccz` @9 | `s[6:7]` from both arms of the SCC selection on `s1` of the region | **over-refusal** |

Result: 8 of 11 are real reads between regions. 3 are over-refusal from joining the markers: the
selection `Way::Path` (a divergent condition, but from an active instance) also gets separate arm
instances, and their markers join at the merge into a foreign one. All invocations in the instance
computed the same condition from the same values, so they take the same arm (ASSUMED, not measured
separately). The `Path` arms could therefore share the enclosing instance. I am not changing this:
the refusal is on the safe side. This is question O-4 below.

**Coverage after round 2 (MEASURED):**

- LLVM 62 → 58. New refusals: `llc_early_return`, `random_035`, `random_114` (C6: an export or VALU
  under EXEC from an arm whose restoration is not recognized) and `llc_loop_break` (C5: the masked
  update idiom). Some refusals changed reason or place, because the rules act earlier.
- unemups4 unchanged (131).
- Random 154 → 146.
- CFG shapes 7 866 → 7 857.
- Runs within the step limit: LLVM [4, 2] → [0, 0]. `llc_loop_break` is rejected. `llc_uniform_loop`
  and `random_136` get other waves: one generator goes through the corpus, and fewer programs run
  before them.

**Remaining risk:** lanes outside EXEC execute an arm that the hardware did not execute. A loop in
such an arm with a `Path` exit ends only if its code ends with those lanes' values. The model does not
prove this (H-lane, ASSUMED).

## Per-lane model v2 (shrink-only)

Status: accepted by the coordinator (round 4, with (a) `in_visit`, (b) R-h, (c) R-f1/R-f2, (d) removal
of `continues_early`) and implemented; implementation and measurement at the end of the section.
Reason: the adversarial review of `db131ba` (harness `/private/tmp/claude-501/rev3a`, cases w1–w5b,
MEASURED by the reviewer). Model v1 allowed two events that do not exist in the hardware: a lane outside
EXEC regains its bit when its invocation has already skipped something (w1, w1b, w1c, w2, w4), and an
invocation executes code that the hardware did not execute (w3, w5, w5b). Model v2 forbids both events
by construction, not by detecting their effects.

### Concepts

- **Per-lane instance** `J`: an EXEC test arm that the lanes with EXEC bit 1 take (*active arm*), or a
  per-lane loop (definition in R-e). Instances nest; `Ctx::frames` is the stack of instances.
- **Visit** of an instance: one entry into an arm, or one turn of a per-lane loop.
- `X_J`: the set of invocations that execute the current visit of `J`.
  - Active arm: the invocations with bit 1 at the test, that is the lanes in `EXEC_hw` at the test.
  - Loop: in the first turn, all invocations of the enclosing instance. In turn `k+1`, the invocations
    that in turn `k` passed the back edge. During a turn, `X_L` also loses the lanes that leave at the
    exit test (from that point to the end of the turn).
- `EXEC_hw(p)`: the EXEC of the wave in the hardware at point `p` of the same visit.
- **Parked** invocation of instance `J`: it belongs to a visit of the enclosing instance, but not to
  `X_J`. In the translation such an invocation jumps at once to the exit of `J`, that is to the merge
  of the selection or to the block after the loop. Invocations do not communicate with each other, so
  the order between them does not matter. Only whether the state of a parked invocation at the exit of
  `J` is the state of its lane in the hardware at the moment the wave arrives there counts.

### INV (central thesis)

I make the coordinator's version precise: after a plain narrowing without a jump (`s_and_b64 exec, exec, x`
in the middle of an arm), the invocations of the lanes removed from EXEC still execute the arm as
masked. The equality "executing = EXEC" is therefore true at the entry of the arm, and afterwards only
as inclusion.

> **INV.** At every point `p` of a visit of instance `J`:
>
> 1. The invocations executing `p` are exactly `X_J`. At the entry of an active arm, `X_J = EXEC_hw`.
> 2. `EXEC_hw(p) ⊆ X_J`.
> 3. A parked invocation in `J` has executed nothing since it was parked. Until the end of the visit of
>    `J`, its lane is not in `EXEC_hw`. It resumes at the exit of `J`, when the wave arrives there.
> 4. Every invocation in `X_J` has at `p` the values that the hardware has for its lane:
>    - every SGPR, M0, VCC, SCC, MODE that is not foreign (no marker, or a marker of an active instance);
>    - the bit of its own lane in EXEC and every mask `Spread::Lane`;
>    - all VGPRs of its lane.
>
> Outside all instances (level 0), all invocations execute, each in a step with the hardware, with the
> exact bit of its own lane (the mask model from 8b).

### Rules (refined R-a…R-g)

**R-a + R-b: EXEC does not leave `X_J`.** I combine R-a and R-b into one rule.

- In instance `J`, including in sub-instances, an EXEC write is allowed only when the result can be
  proven to be a subset of `X_J` of the current visit. Anything else is a named error.
- The proof is carried by a new fact `Flow::in_visit`: a register-pair mask (by its lower half) → the
  marker of the instance in whose visit the mask is a subset of `X_J`.
- Sources of the fact:
  - `D` of the instructions `s_*_saveexec_b64` and `s_mov_b64 d, exec` (old EXEC ⊆ `X_J`);
  - `s_mov_b64 d, s`: a copy of a mask with the fact gets the same marker;
  - `s_and_b64`/`s_andn2_b64` with one argument `in_visit(J)` or EXEC (the first one for `andn2`).
    When both arguments of `s_and_b64` have the fact, the result takes the marker of the first (one is
    enough, because AND gives a subset of each argument);
  - `s_or_b64`/`s_xor_b64` with both arguments `in_visit(J)` or EXEC.
- The fact is computed from the arguments before the instruction, and written after it (the instruction
  may overwrite its own argument, `s_xor_b64 s[2:3], exec, s[2:3]`).
- A write of either half clears the fact (as `exec_and`).
- Allowed EXEC writes in `J`:
  - `s_and_b64`/`s_andn2_b64 exec, exec, x`, `s_and_saveexec_b64`, `v_cmpx_*`: always, because they
    give a subset, EXEC ⊆ `X_J`;
  - `s_or_b64 exec, exec, s`, `s_or_saveexec_b64`, `s_xor_b64 exec, exec, s`, `s_andn2_saveexec_b64`,
    `s_xor_saveexec_b64`, `s_mov_b64 exec, s`: only when `in_visit[s] == J`.
- Every other EXEC write in an instance is a named error, also `s_orn2/s_nand/s_nor/s_xnor_saveexec_b64`,
  `s_not_b64`, and 32-bit writes of the halves (the rule works in fail-closed mode: a list of allowed
  writes, not of forbidden ones).
- The mask argument must be readable in `J`, that is, not foreign. Otherwise the copy of the invocation
  is not a hardware value and the result has no exact bit.
- At level 0 nothing changes: every bit operation is exact on the lane bit.
- Rejected cases: w1 and w1c (`exec = -1`), w1b (mask written outside the arm), w2 (mask written before
  the loop: `in_visit` of that instance, not of the loop), w4 (EXEC write in an inactive arm, see R-c).

**R-b, restoration at the exit.** A restoration at the merge, e.g. `s_or_b64 exec, exec, s0` after an
arm, stands in the enclosing instance or at level 0. It is therefore subject to the rule above (in an
instance) or to none (level 0). It needs no separate rule "only at the exit". Restoring inside `J` a mask
written in `J` is allowed: it adds only lanes of `X_J`, that is, the executing ones.

**R-c: the inactive arm is empty.**

- The arm of an EXEC test that lanes with bit 0 take must be empty (`Seq[]`, a fall-through to the merge).
- Exception: the exit test of a per-lane loop, that is a selection at the top level of the body of a
  per-lane loop, in which the inactive arm is the same `Break` (R-e).
- Everything else is a named error: `s_endpgm` (w3), a loop (w5, w5b), an EXEC write (w4), scalar
  writes, `continue`, a tail duplicated by the structurizer. I do not prove duplicated tails, I only
  reject them.
- Coverage note (MEASURED, review v2): the structurizer makes a selection without a merge
  (`merge: None`) from the first exit test and nests the rest of the body in its active arm. A second
  exit test in the same turn (reviewer cases c03, c04), nor an exit test after a `continue` of the wave,
  therefore do not stand at the top level of the body. Their `Break` arm is a non-empty inactive arm,
  and R-c rejects it.

**R-h (new): an active arm ends at the merge.**

- The exits of the active arm (`flow::exits`) may only be a fall-through to the merge. `break`,
  `continue`, `s_endpgm` and a return from a subroutine that leaves the arm are named errors.
- Reason: a wave that leaves the arm other than through the merge does not reach the exit of `J`, and
  the parked invocations wait there (INV 3).
- The strongest case is `s_endpgm`. The hardware ends the whole wave together with the parked lanes,
  while in the model those invocations would go on.
- Therefore `s_endpgm` and a return from a subroutine anywhere in a per-lane instance, also in a wave
  selection inside it, is a named error.

**R-d: if/else from LLVM is two consecutive regions.**

- Idiom: `s_and_saveexec_b64 s0, vcc; s_xor_b64 s0, exec, s0; s_cbranch_execz ELSE; then…;
  ELSE: s_or_saveexec_b64 s0, s0; s_xor_b64 exec, exec, s0; s_cbranch_execz END; else…; END:
  s_or_b64 exec, exec, s0`.
- The "then" arm is an instance with an empty inactive arm, because `execz` jumps to the merge `ELSE`.
  The block `ELSE` stands after this instance: at level 0 it is simply exact. In an enclosing instance
  `J` it is allowed by R-a+R-b:
  - `s0` from `s_xor_b64 s0, exec, s0`, where `s0` is `D` of the saveexec, that is the xor of two masks
    `in_visit(J)`, so `in_visit(J)`;
  - `s_or_saveexec_b64 s0, s0` has `in_visit[s0] == J`;
  - its `D` (the old EXEC) is `in_visit(J)`, so `s_xor_b64 exec, exec, s0` too.
- The "else" arm is a second instance.
- Cost: zero refusals for this reason. In the measurement below, only `random_035` and `random_114` have
  restorations inside an instance; both are this idiom in an arm.

**R-e: per-lane loops.**

- A loop is a per-lane instance when its continue block ends with an EXEC test, or when at the top level
  of its body it has an exit test (R-c).
- A continue block with an EXEC test must send lanes with bit 0 to the merge of the loop
  (`inactive_leaves`; otherwise a named error, like B4).
- Other EXEC tests in the loop are ordinary arm instances (R-c, R-h).
- Invocations with bit 0 at the exit test or the continue block park after the loop.
- The `in_visit` facts from the current loop are lost:
  - at the header (these are facts from the previous turn). The mechanism is the join with the entry:
    the header assumes `entry.join(hint)`, and the state at the entry has no fact of an instance that
    arises later (a fresh marker). A `debug_assert` in `Emitter::lp` checks it, and test g03 shows the
    case (review v2, F3);
  - after the exit test, because part of `X_L` has just left, and a mask written earlier in this turn
    could restore it.
- Re-widening EXEC in the body is excluded by R-a+R-b. A separate condition "EXEC on the back edge ⊆
  EXEC at the entry" follows from INV 2 and is not needed.

**R-f: scalar values of a region.** Unchanged: a write in an instance carries its marker; outside the
visit that wrote it, the value is foreign. Two relaxations, each with a proof below:

- **R-f1:** a selection on a divergent value, but from an active instance (`Way::Path`), or on EXEC
  shared by the wave (`Spread::Wave`) with the marker of an active instance, is a wave decision. EXEC
  `Lane` stays a per-lane test (`flow::cond`). It creates no new instances for arms. This removes the
  over-refusals from S6 (question O-4).
- **R-f2:** EXEC at the exit of an instance (in every exit state, before the join) loses the marker of
  this instance and gets `Spread::Lane`: the bit of the lane is exact for everyone, the 64-bit value is
  not. Reading the whole value is then a named error W2. A restoration recognized by `Flow::within`
  (`EXEC ⊆ s`) gives, further on, `exec = s` as the wave value.

**R-g: what I remove.** The list is in "Facts and mechanisms" below.

### Sketch of the INV proof

Induction over the translation of the region tree, in the order of execution of one visit.

1. **Level 0.** Every instruction executes in all invocations, in a step with the hardware. Scalar
   values are shared and exact, masks are exact on the lane bit, VALU is masked by the lane bit (8b).
   There are no instances, so INV does not apply.
2. **Entry into the active arm `A` of an EXEC test** (EXEC `Lane`, or a divergent foreign value).
   - An invocation takes the active arm when its EXEC bit is 1. This bit is exact (INV 4, or level 0).
   - Hence `X_A = EXEC_hw` at the test (INV 1, 2). The hardware enters this arm when `EXEC_hw ≠ 0`. When
     `EXEC_hw = 0`, `X_A` is empty and nobody executes the arm; the hardware goes through the inactive arm.
   - Invocations with bit 0 go through the inactive arm, which is empty (R-c), so they park at the merge,
     having executed nothing.
   - Their lane is not in `EXEC_hw` at the test. Every EXEC write in `A` gives a subset of `X_A` (R-a+R-b,
     induction on `in_visit`), so it is also not there until the end of the visit (INV 3).
3. **Instruction in `J`.**
   - SALU: the arguments are not foreign, so they are hardware values (INV 4). Every invocation of `X_J`
     computes what the hardware does, and the write gets the marker `J`.
   - VALU: every invocation of `X_J` executes it under its own exact EXEC bit, that is, as the hardware
     does for its lane. Parked lanes are outside `EXEC_hw`, so the hardware does not change them.
   - EXEC write: R-a+R-b keeps INV 2.
   - An export and a message work only under the lane bit; a message in a region is already rejected (R3).
4. **Wave selection or `Path` in `J`.** The condition is not foreign, so for every invocation of `X_J` it
   equals the hardware value. All go through the hardware arm, and `X_J` does not change (R-f1).
   - For `Path` this is the proof of R-f1. The value with the marker of the active instance `K ⊇ J` was
     computed by all invocations `X_K ⊇ X_J` from the hardware values.
   - The same holds for EXEC shared by the wave (`Spread::Wave`) with the marker of an active instance:
     its 64-bit value is, in `X_J`, the hardware value, so the test `EXEC == 0` is exact. EXEC `Lane` has
     only the exact lane bit, so a test on it is per lane (step 2).
5. **Exit from `A` (merge).**
   - The active arm ends with a fall-through to the merge (R-h), so the hardware gets there. Parked
     invocations resume in the same visit of the enclosing instance.
   - Their VGPRs are hardware values (INV 3: the hardware did not touch them). Their EXEC bit is 0, and
     also 0 in the hardware (INV 3), so R-f2 is exact.
   - Scalars written in `A` have, for them, the value from before `A`. They also have the marker `A`, which
     after the exit is foreign, so reading them outside SALU is a named error, and SALU carries the
     foreignness further (R-f).
   - All facts that are not markers join at the merge as before (`Flow::join`).
   - The set of executing invocations returns to `X` of the enclosing instance (INV 1 there).
6. **Per-lane loop `L`.**
   - Turn `k+1` is taken by the invocations that passed the back edge.
   - Continue block with an EXEC test: an invocation returns when its bit is 1, and then `EXEC_hw ≠ 0`
     and the hardware returns too. An invocation with bit 0 goes to the merge of the loop
     (`inactive_leaves`) and parks.
   - The back edge of the wave (non-foreign condition): all invocations of `X_L` do what the hardware does.
   - Exit test: invocations with bit 0 do `Break` and park after the loop. The facts `in_visit(L)` are
     lost, so no later EXEC write in this turn restores their lanes. In the next turns, `X_L` no longer
     has them.
   - INV 2 therefore covers the whole `L` up to the exit. At the exit the wave has `EXEC_hw = 0` (the
     continue block's test or the exit test), or it leaves by a wave decision, and the parked invocations
     have been there for a long time (step 5, with R-f2 for EXEC).
   - A marker of the loop may pass the back edge without the condition `!continues_early`. The value
     written in turn `k` was written by all invocations of `X_L(k)`, and `X_L(k+1) ⊆ X_L(k)`. Only all of
     them at once could skip the write: a write in an arm of the wave (step 4), or after the exit test
     (then these invocations are no longer in `L`).
7. **Termination.**
   - The sequence of points executed by an invocation is the sequence of hardware points with the parking
     sections cut out (steps 2–6). A program that ends in the hardware therefore ends in every invocation.
   - An invocation does not end earlier than the hardware, because `s_endpgm` in an instance is rejected
     (R-h). At level 0 they all end together.

**Shadow VCC (stays, proof from INV).**

- The answer "U ≠ 0" for `VCC = EXEC ∧ U` is exact when `EXEC_hw ≠ 0`.
- The fact `exec_kept(A)` says that since the entry into the active arm `A` there was no EXEC write.
  From INV 1 this gives `EXEC_hw = X_A` at this point.
- Every invocation that executes `s_and_b64` belongs to `X_A`, so `EXEC_hw ∋` its lane and `EXEC_hw ≠ 0`.
- In a nested wave selection or `Path`, the set of executing invocations does not change (step 4), so the
  fact still holds.
- `exec_kept` must be compared in `covers` and cleared by every EXEC write (as now).

### Facts and mechanisms

| What | Decision |
|---|---|
| `Flow::diverged`, `Ctx::frames`, `foreignize`, the region instance markers (R-f) | **stay**; `Path` arms and selections on an active EXEC without new instances (R-f1) |
| `Ctx::scalar_consumer` from the instruction, `control64`, the VCC shadow + `exec_and` + `exec_kept`, `Flow::within` and the recognized restoration, `consts` cleared in the header, `full`, `uniform`/O-3, `mode`, `definite`, `fault_stop`, `MAX_CANDIDATES` | **stay** |
| `Flow::in_visit` (R-a+R-b, R-e) | **new**; compared in `covers`; in the header of a per-lane loop the entries with its marker are lost |
| Conversion of EXEC to `Lane` at the exit of an instance (R-f2) | **new** |
| Checks R-c, R-h, `s_endpgm`/return in an instance, the exit test of a loop (R-e) | **new**, in `Emitter::selection`/`block` |
| `flow::exits` | **stays** in simple form (for R-h), one pass |
| `flow::rounds`, `Emitter::kont`, the check C3 in `selection` | **removed**: R-c (inactive arm empty, or `Break` of the exit test) and R-h exclude every path on which a lane outside EXEC returns to the loop without the wave; the O(n²) cost also disappears |
| Check B4 in the continue block | **stays** as the condition `inactive_leaves` (R-e) |
| `continues_early` | **removed** (step 6 of the proof) |
| Exception C6 (EXEC bit for a vector write, only in the instance that wrote EXEC) | **stays** as a defence. After R-f2, EXEC is not divergent outside an instance, unless it was written at level 0 from foreign arguments |
| `Way::Path` as a per-lane region | **changed**: a wave decision in an instance (R-f1) |

### Coverage estimate (MEASURED with a structural prototype)

- A temporary test (`tests/zz_scan.rs`, outside the commit) walks the region tree of every program of
  both corpora and checks the structural parts of the rules: R-c, R-h, `s_endpgm`/return in an instance,
  EXEC writes in instances (split into narrowings and forms requiring `in_visit`), B4 of the continue
  block, and the exit test of the loop.
- The prototype assumes that every EXEC test is per lane. It does not count `in_visit` facts (it only
  counts restorations inside an instance), and it does not change the refusals R-f, W3, O-3. I compared
  the result with today's translation result (`CORPORA_TRACE`).
- **LLVM:** of the 58 translated today, 2 break the structural rules:
  - `random_084`: the inactive arm of a nested EXEC test is a tail duplicated by the structurizer;
  - `random_117`: the active arm goes to `exp; s_endpgm`.
- **LLVM, candidates for recovery:** 4 programs rejected today are structurally compliant, and their
  refusals come from markers: `llc_nested_loops`, `random_034`, `random_035`, `random_114`. `random_035`
  and `random_114` are C6 that R-f2 and R-d should recover.
- **LLVM estimate: 56–60 of 159** (58 today).
- **unemups4:** 0 of 131 breaks the rules (`loop_execz_ps` passes thanks to the exception for the exit
  test), 0 candidates. **Estimate: 131** (unchanged).
- The refusals W3 (34) and O-3 (15) I do not touch. Structurally compliant but rejected by W3 or O-3 are
  14 LLVM programs and 18 unemups4.
- Most frequent violations among all programs (393 with manual cases, of them 99 breaking):
  - active arm exits (194);
  - inactive arm non-empty (164; mainly `continue` in LLVM loops, which are already rejected today by R-f);
  - `s_endpgm` in an instance (74);
  - `s_mov_b64 exec` in an instance (52).

### Possible relaxation (not proposed now)

- An inactive arm `continue`, when the active arm also ends only with `continue`. Both paths meet at the
  continue target, so it is a selection with a merge in the continue block.
- Programs with this shape (`llc_continue`, `llc_loop_break`, `random_047`, `random_105`, `random_130`)
  anyway read in the continue block masks written in the arm (R-f, S6). The gain would be zero.

### Implementation and measurement (round 4, MEASURED)

- The code is as described above:
  - `Flow::in_visit`, `Ctx::in_visit`, `Ctx::exec_out` (R-f2);
  - `salu::exec_write_ok` checked in `lib.rs::step` before the instruction, with an error after it when
    the instruction wrote EXEC;
  - `Emitter::selection`: R-c, R-h, the exit test; `Emitter::loop_body`, `is_exit_test`;
  - R-h for `s_endpgm` and return in `Emitter::block`;
  - `Way::Path` removed (R-f1).
- Removed: `rounds`, `kont`, `continues_early`, `divergent_loop`, `LoopCtx::inactive_leaves` (B4 in the
  continue block stays).
- **Error found during implementation.** The fact `in_visit` computed after the instruction lost an
  argument that the same instruction overwrote (`s_xor_b64 s[2:3], exec, s[2:3]`). `random_035` was
  rejected because of this. Now the fact is computed before the instruction, and written after it.
- **Tests of the proof points** (`shrink_only_proof_points`), all named errors of R-a/R-b:
  - V1: a mask of arm `J` used in a loop in `J` (the current instance is the innermost one);
  - V2: a mask written in the loop body before the exit test, used after it. The same mask used before
    the test is allowed and agrees on the GPU;
  - V3: a counter of a per-lane loop read after the loop by VALU ("outside that region") and by a jump (SCC).
- **Adversarial cases:** w1, w1b, w1c, w2 give R-a/R-b; w3, w4 give R-c; w5, w5b give R-c (only
  translated). m1 and m3 give "outside that region", m2 gives W3 (SCC from the region joined with the SCC
  of a mask from saveexec), m4 (a nested restoration) agrees on the GPU.
- **Changes in the results of the old tests:**
  - R2 (`s_cbranch_execz` after a per-lane loop) is now agreeing: EXEC after the loop has the exact bit
    (R-f2);
  - variant B1 `s_mov_b64 vcc, s[8:9]` in the arm agrees (R-f1);
  - B4 and three C3 shapes give R-c;
  - C5, C6 and C6 VGPR give R-a/R-b;
  - the rule C6 itself has a new test (`C6 foreign`: EXEC computed beyond the region from the region's mask).
- **VCC shadow:** stays (proof from INV). The unit test
  `flow::tests::shadow_branch_refuses_halves_of_different_instances` builds the state by hand, because no
  program reaches it. Without the marker check the test does not pass (MEASURED).
- **LLVM corpus 58 → 60:**
  - lost `random_084` (R-c, predicted);
  - recovered `random_035`, `random_114` (losses of C6) and `random_122`;
  - `random_117` did not drop against the estimate: its EXEC test is a wave decision (EXEC shared by the
    wave, R-f1), while the prototype took every EXEC test as per lane.
- **O-4 closed (MEASURED):** `random_004`, `random_012`, `random_118` pass the place of the over-refusal
  (the same words) and stop only at O-3 (VCC in the continue block is not a proven wave value).
- **Other refusals from the new rules in LLVM:**
  - `random_073`: `s_andn2_b64` writing EXEC in a region without the proof R-a/R-b (word 50; forms not
    analysed);
  - `llc_nested_loops`: C6, EXEC from a foreign mask.
- **Change of the `cfg_shapes` numbers in `7f49048`** (7 857 → 8 124 translated, agreeing 138 → 137, step
  limit 12 → 13; MEASURED by comparing the numbers of the programs run):
  - no program went from agreeing to the step limit; the limit depends only on the program and the wave
    in the interpreter;
  - the sample changed: the test runs the first 150 translated ones;
  - from the sample dropped 17, 61 and 205 (now rejected; 205 was over the step limit) and 347, 349, 350
    (more were translated before);
  - added 53, 67, 133, 195, 262, 328 (now translated); 67 and 262 are over the step limit;
  - total: limit −1 +2, agreeing −1.
- **Corpora, step from round 3:** the waves of a program come from a generator seeded by the name (FNV-1a),
  so they do not depend on the programs before it. The step limit is checked by name: LLVM `random_106`
  in MODE 0xC0, unemups4 nothing.

### Last review of model v2 (F1–F6)

The adversarial reviewer (harness `/private/tmp/claude-501/rev5`): 16 300 fuzz programs on the GPU,
5 513 translated, 0 divergences; about 70 thousand hostile word streams, 0 panics. The code reviewer, on
the proof: no red comments.

- **F1, not done literally.** The proposal: in the branch of the exit test of R-e, check `exits()` of the
  active arm as in R-h.
  - Measurement (MEASURED, change reverted): it rejects every loop with an exit test, because its active
    arm always ends with `continue`. unemups4 drops 131 → 129 (`loop_execz_ps`), and tests R2, V2 allowed
    and V3 stop translating.
  - Proof that `break` and `continue` are correct there: the active arm of the exit test is not an instance
    with lanes waiting for the merge, but a further part of loop `L`. `continue` and `break` on a
    non-foreign value are wave decisions for all invocations of `X_L` (step 4). Lanes that left wait after
    the loop, and every `break` leads there.
  - The check of the exit of the program itself (`exits().end`) stays in the code as a defence, because
    `Emitter::block` rejects it anyway.
  - Test: `exit_test_arms_back_edge_and_earlier_visits`. The exit tests with `break` on `s8 == 1` and with
    `continue` on it translate and agree on the GPU.
- **F2:** the B4 check of the continue block is reachable. A latch block, which the body reaches by two
  paths, becomes the continue block, and its `s_cbranch_execz L` sends lanes outside EXEC to the header.
  The test checks the exact message (translation only, not run).
- **F3:** removed two `in_visit.retain` calls without effect (in `Ctx::enter` and in the loop header; the
  marker is fresh). The join with the entry works (above, R-e). A `debug_assert` in `Emitter::lp` checks
  that every fact of the header assumption is a fact of the entry. Test g03: a mask written in `J` and used
  in the next visit of `J` through a wave loop gives a named error R-a/R-b. The `retain` after the exit test
  has an effect (V2) and stays.
- **F4:** corrected wording: R-f1 and step 4 (EXEC `Wave` with the marker of an active instance), `X_L`
  (lanes leaving at the exit test), R-e (the join with the entry), R-c (coverage note: c03, c04 and the exit
  test after a wave `continue` rejected, MEASURED), R-a (fail-closed; sources of the fact `s_mov_b64 d, s`
  and the first argument of `s_and_b64`).
- **F5:** change of the `cfg_shapes` numbers: above, in "Implementation and measurement".
- **F6:** MoltenVK rejects a valid module. `spirv-val` passes, and `vkCreateComputePipelines` returns
  `VK_ERROR_INITIALIZATION_FAILED`.
  - Words: `befe0400 be942100 7e068704 befe0400 87fe6a7e bf810000` (a call without a subroutine, and
    `v_movrels`), initial EXEC `0x0f0f00ffff00fff0`.
  - The error is explicit, not silent; it is a matter of the driver, not of the recompiler. I do not work
    around it.
- **Termination:** a program that loops forever in the hardware translates to a module that also loops
  forever (reviewer's case e07). This is a faithful translation, so the recompiler does not change it. The
  dispatch watchdog goes to the implementer (coordinator's bead).

## Gaps (each is a named error)

- **W3 jumps:** per-lane SCC of `s_cbranch_scc*` (LLVM: 16 as the first refusal, unemups4 4).
- **O-3 jumps:** per-lane VCC that is neither uniform nor EXEC ∧ (0/−1) in an arm with unchanged EXEC
  (LLVM: 9 as the first refusal, unemups4 14).
- **Model v2:**
  - non-empty arm of lanes outside EXEC (R-c; LLVM 55, including duplicated tails);
  - arm of lanes in EXEC that exits other than through the merge (R-h; LLVM 17);
  - `s_endpgm` or a return in a per-lane region (R-h);
  - an EXEC write that may add lanes outside the current visit (R-a, R-b; LLVM 1).
- **Scalar value of a per-lane region** read by VALU, a jump, a message, a lane mask, a call target or a
  return address outside the instance of the region that wrote it (R-f).
- **Vector instruction under EXEC computed from a foreign mask** (C6; LLVM 1).
- **Calls:** a call in a per-lane region; a call from a subroutine; a return from a loop of a subroutine;
  an unknown target with more than 4 registered subroutines.
- **`s_sendmsg`** in a per-lane region (reads the per-lane EXEC: W2).
- **Memory, images, LDS** (8d–8f).

## Tests (MEASURED)

`cargo test`: 39 tests + 1 `#[ignore]` (including 1 unit test), about 4 min on M5 Pro (debug,
`--test-threads 1`), both NaN modes. `cargo fmt` and `cargo clippy --all-targets -- -D warnings` were
run at the end.

- `tests/flow_props.rs`: 300 random structured programs, 20 000 CFG shapes, EXEC ∧ U in a region, the
  O-3 test; exact numbers in the assertions.
- `tests/flow_regress.rs`: regressions of review B1–B5, R2, R3 (round 1), C1–C6 and S3 (round 2),
  w1–w5b, m1–m4, V1–V3 (model v2), and F1–F3, g03 (last review).
- `tests/calls.rs`: 6 call tests (including R6).
- `tests/errors.rs`: named errors W3 at a jump, H-lane after a region, `s_sendmsg` in a region.
- `tests/corpora.rs`: LLVM 60/60 (assertion: 60 translated; step limit by name: `random_106`, MODE 0xC0),
  unemups4 (`#[ignore]`, assertion 131/201, step limit: nothing); waves seeded by the program name;
  refusals for a later wave: 0.
- `tests/differential.rs`: 225, list of refusals by reason.
- `tests/salu_props.rs`: `s_swappc_b64` now runs as a call without a subroutine (a runtime error on both
  sides).

## Questions for the console (added to F1, `op-5ry.40`)

1. `s_cbranch_vccz/vccnz` with VCC = EXEC ∧ U when no lane is in EXEC. After C4 the shadow works only where
   EXEC ≠ 0, so question P9 now concerns only H-lane itself.
2. H-lane on real game shaders: SGPR values written in divergent regions. Since model v2, H-lane is no
   longer an assumption of the translation (INV has a proof); the question stays as a check of the proof on
   the hardware.

## Open questions

1. **O-1: W3 per lane?** The H-lane rule for the mask SCC (as for EXEC) gives LLVM 115/159 instead of 96
   (MEASURED). Today a named error, per the coordinator's decision.
2. **O-4: `Path` arms in a shared instance?** Closed: R-f1 with proof (INV 4); three programs from S6 pass
   the over-refusal (MEASURED, "Implementation and measurement").
3. **O-2: cost of re-translating loops.** At most 8 attempts. Measured on corpora and random programs: they
   always sufficed (no program exhausted the limit); time not measured separately.
