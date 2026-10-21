# Port from unemups4: GCN → SPIR-V recompiler, fragment 8a (`graphics/gcn-spirv`)

First piece of port 8 (`op-bmr.33`; design: `docs/research/port-gcn-spirv-design.md`;
decisions: chapter 09, "Shaders"). Date: 2026-10-18. Branch `port/gcn-spirv-8a` from `04b1293`.
Crate `opgpu-gcn-spirv` (Rust, BSD-2-Clause, no `unsafe` in the library). Dependencies: `opgpu-gcn`,
`rspirv` 0.13.0 (decision O-4); only in tests `ash` 0.38.0. Both versions are pinned, because
`Cargo.lock` is not kept (as in the other crates of `graphics/`).

Markers:

- **MEASURED**: run here (tests, Apple M5 Pro, MoltenVK 1.4.2, SPIRV-Tools v2026.4);
- **READ**: read in the original source;
- **ASSUMED**: a conclusion without measurement.

## Summary

**Library: 2 135 lines (`src/*.rs`, 1 723 without comments and blank lines); tests and harness: 1 778.
22 review findings (16 fixed, 2 changed, 2 removed, 2 confirmed).**

| Oracle | Result (MEASURED) |
|---|---|
| `spirv-val --target-env vulkan1.1` on every emitted module | 1 578/1 578 |
| Differential test against `gcn::interp` on `interp_cases.txt` (275 cases) | 69/69 run and consistent; 1 case from the 8a scope rejected by both sides (`s_getreg.other_register`); 6 more rejected by both sides outside the scope; 199 named refusals (VALU 159, memory and buffers 24, LDS 12, flow 4) |
| SALU properties: every SOP2/SOP1/SOPC/SOPK opcode from the decoder tables, random both sources (SGPR, inline int/float, literal; one literal per instruction) and random state, 6 tries; plus `s_bfe` edges (width 0, 1, 31–33, 63–65, 127; 6 offset classes) | 122 opcodes, 719 tries consistent, 14 tries rejected by both sides; exactly 6 control opcodes skipped (list in the test, 8c); 180 `s_bfe` edge tries and 456 `s_movrel` tries with SGPR allocation below 104 consistent |
| `exp`/`v_interp_*` properties: 200 random programs (1–4 instructions), random EXEC, M0, ATTR 0–63, LDS 64 B – 64 KiB (also too small) | 509 instructions; 118 programs consistent, 35 are an interpreter error = runtime error in the module (test ABI error bit), 47 rejected by both sides (ATTR > 32, VSRC = VDST) |
| Known answer from the guide's parameter layout (figure 10.3), computed by hand | interpreter and module consistent with the hand result for 64 lanes in three primitives |

The 68 cases expected in the assignment are now 70: `s_wqm_b64` and `s_quadmask_b32` are exact in 8a
(section "Model"). One of the 70 (`s_getreg.other_register`) expects an error and both sides give it.

The Vulkan runner works on MoltenVK without a window (MEASURED); `cargo test` takes about 15 s.

## Model

- **One SPIR-V invocation = one wave lane.**
  - Scalar state (SGPR, EXEC, VCC, SCC, M0, MODE) is computed identically by every invocation of the wave.
  - VGPRs are per invocation.
- **Registers:** each `StateReg` is a `Private` `u32` variable, created at first use.
  - One `u32` view, not two `u32`/`f32` slots as in unemups4.
  - A register read before it is written gets its start value from `HostAbi::initial`.
  - Block 0 of function `main` is filled at the end, when it is known which registers are read
    before they are written; the program is block 1.
  - Nothing starts from zero by default: an ABI that does not know a value gives
    `AbiError::Undefined`, and compilation a named error.
- **EXEC and VCC in 8a are 64-bit scalar values**, not lane predicates.
  - In this fragment only the scalar unit writes them, so they are the same across the whole wave.
  - Therefore every SALU operation on a mask is exact, including `s_bcnt1_i32_b64 exec`,
    `s_ff1`, `s_wqm`, `s_quadmask`, `saveexec` with any literal.
  - The lane bit of EXEC is `EXEC >> lane & 1`, with the lane from `HostAbi::lane`.
  - Per-lane masks from vector comparisons come in 8b.
  - Clarification of the design: class W1 concerns per-lane masks, not scalar values.
- **64-bit numbers through `Int64`** (`OpTypeInt 64`, declared at first use).
  - Requires `shaderInt64`: MoltenVK has it (MEASURED `vulkaninfo`), RADV has it (ASSUMED).
  - Question O-1 below.
- **32-bit bit operations.** Vulkan allows `OpBitCount`, `OpBitReverse`,
  `FindILsb`/`FindUMsb` and `BitFieldSExtract` only for 32 bits, so the 64-bit versions
  are built from halves.
- **`compile(&Program, &mut dyn HostAbi) -> Result<Vec<u32>, CompileError>`.**
  - The program must have one block ending in `s_endpgm`; flow is 8c.
  - The split into `analyze`/`emit` from the design will come with the resources (8d/8e), when there is
    something to analyze.
- **`HostAbi`** (`src/abi.rs`) has 11 methods: `begin`, `initial`, `lane`, `code_va`, `export`,
  `interpolate`, `message`, `barrier`, `fault`, `end`, `entry`.
  - The core knows no bindings, push constants, builtins or execution model.
  - `entry` declares the entry point, so the execution model and the interface belong to the ABI.
  - `State` in `end` gives read access to the registers and the information whether the program wrote them.
- **Runtime error** (`Fault`): a condition the recompiler does not translate and that is known only at
  run time goes to `HostAbi::fault`.
  - In 8a there is one: a vector instruction with MODE.VSKIP set. The hardware skips it, and we do not
    model skipping.
  - The test ABI stores the error bits; the executor is to report them (question O-3).
- **Export and interpolation only through the ABI:**
  - `exp` passes the instruction fields, four raw VGPR words (regardless of EN, as the
    interpreter does) and the lane bit of EXEC;
  - `v_interp_*` passes the opcode, ATTR, ATTRCHAN, M0, S, D and the lane bit of EXEC, and the core leaves
    the value of lanes outside EXEC alone;
  - the test ABI computes parameters from LDS exactly as the interpreter does (layout `Q-interp-layout`);
    the executor will take them from the rasterizer.
- **`s_sendmsg`** goes through `HostAbi::message`, and **`s_barrier`** through `HostAbi::barrier`.
  In the test ABI the group is one wave, so the barrier has no effect, as in the interpreter.

## Test ABI and runner

`tests/support/state_abi.rs`: compute, `LocalSize` 64×1×1, one group = one wave.

- **Binding 0:** start state, 368 words per lane.
- **Binding 1:** LDS.
- **Binding 2:** end state in the same layout, an error word, up to 8 exports (8 words each)
  and up to 4 messages per lane.
- **Comparison with the interpreter covers the whole state:** all SGPRs and 256 VGPRs of each lane,
  EXEC, VCC, SCC, M0, MODE, every export with its EXEC bit and data, every message and the error word.
- **Runner** (`tests/support/vk.rs`, 350 lines): `ash` with the system loader; on macOS additionally
  `/opt/homebrew/lib/libvulkan.1.dylib` or `OPGPU_VULKAN_LIB`.
  - Portability enumeration, `shaderInt64`, host-visible buffers, one group, readback.
  - Without a driver or `spirv-val` the tests end with an error naming what is missing.

## Facts about the host (MEASURED, Apple M5 Pro, MoltenVK 1.4.2)

1. **Internal error of the Metal compiler under high register pressure.**
   - The first version of the test ABI loaded all 368 registers at start and kept them live to the end.
     Some programs (`s_flbit_i32`, opcodes saveexec, `s_ashr_i64`) then ended with
     `VK_ERROR_INITIALIZATION_FAILED`: Metal "Internal compiler error." (`AGXMetalG17X` code 3).
   - An MSL dump (`MVK_CONFIG_DEBUG=1`) compiled by `MTLDevice.makeLibrary` gives the same error.
   - Removing a dozen of the 367 writes to the output buffer, or any small change of data flow, removes
     the error (bisection on MSL, script in the scratchpad). Pressure decides, not the opcode: three
     different formulations of `s_flbit_i32` failed, and after the ABI change each passes.
   - Workaround in the test ABI: a register the program did not write is copied from the input buffer,
     not loaded from a variable (`State::written`).
   - For real shaders with many live VGPRs this is a risk: spike S21 (`op-5ry.53`).
2. **The host's f32 arithmetic flushes denormals and canonicalizes NaN.**
   - Checked on `v_interp_p1_f32`:
     - `P10 = 0x00400000`, `S = 1.0` gives 0 (interpreter `0x00400000`);
     - `P10 = 0x7fa00001` gives `0x7fc00000` (interpreter `0x7fe00001`).
   - The same with `MVK_CONFIG_FAST_MATH_ENABLED=0`.
   - `vulkaninfo`: `shaderDenormPreserveFloat32 = false`, `shaderSignedZeroInfNanPreserveFloat32
     = true`.
   - Properties of `exp`/`v_interp` therefore use only normal numbers (open questions
     `Q-denorm-ops`, `Q-nan-bits`).
   - Conclusion for 8b (note in `op-bmr.34`): MODE.FP_DENORM and the NaN bits must be implemented
     explicitly or give a named error; host arithmetic will not guarantee them.
3. **`NoContraction` is respected.** `v_interp_p1/p2` (`P10 * S + P0` with two roundings) agree bit for
   bit on every `v_interp` of the property tests.

## Origin and licence

- **Reviewed unemups4 code** (`677473512722`, READ):
  - `crates/gcn/src/recompile.rs`:
    - 1–92 (header, GLSL);
    - 4078–4546 (state);
    - 6306–6981 (registers, operands);
    - 6983–7372 (SOPK, SOP1, getpc, `s_mov_b64`, saveexec);
    - 9021–9368 (masks);
    - 9505–9884 (SOP2, SOPC);
    - 5526–5764 (instruction dispatch, SOPP);
    - 12370–12425 (VINTRP);
    - 14168–14422 (EXP);
  - the semantics of each opcode come from `opgpu_gcn::interp` (`interp/salu.rs`, `interp/mod.rs`),
    with the same answers to the Q-… questions.
- **What carried over from unemups4:**
  - the one-invocation model;
  - register variables created at first use;
  - reading all sources before writing (`s_mov_b64` on overlapping pairs);
  - masking of shifts to [4:0]/[5:0];
  - the overflow formulas of `s_add_i32`/`s_sub_i32`.
- **Licence:** port to BSD-2-Clause by the owner. `rspirv` is Apache-2.0, `ash` MIT or
  Apache-2.0 (tests only); no code from them was copied.

## Review log

| # | Place in unemups4 | Finding | Action |
|---|---|---|---|
| 1 | `recompile.rs` 6983–7047 `emit_sopk` | Only `s_movk_i32`; the other 18 SOPK opcodes are `UnsupportedInst` | **fixed**: 19 (without `s_cbranch_i_fork`, which goes to 8c; 12 `s_cmpk_*`, `s_cmovk`, `s_addk`, `s_mulk`, `s_getreg`/`s_setreg`/`s_setreg_imm32` for MODE) |
| 2 | 7049–7148 `emit_sop1` | Only `s_mov_b32`, `s_getpc`, `s_mov`/`s_wqm_b64`, `s_not_b64`, saveexec | **fixed**: 44 (without the 4 control opcodes `s_setpc`/`s_swappc`/`s_rfe`/`s_cbranch_join`, which go to 8c) |
| 3 | 9505–9837 `emit_sop2` | About 20 of 42 opcodes (no `s_bfe*`, `s_bfm*`, `s_absdiff`, `s_nand/nor/xnor/orn2_b32`, 64-bit shifts and others) | **fixed**: 42 (without `s_cbranch_g_fork`) |
| 4 | 9839–9884 `emit_sopc` | Only `s_cmp_*`; no `s_bitcmp*`, `s_setvskip` | **fixed**: 17/17 |
| 5 | 7134–7136 | `s_mov_b32 vcc_*` checked and dropped outside `vcc_value_mode` (silent no-op) | **fixed**: VCC is an ordinary scalar state |
| 6 | 7205–7346, 9300–9368 | Masks in SALU as a lane `bool`: a literal other than 0/-1 is `InvalidOperand`, reading a mask as a value rejected, `s_bcnt`/`s_ff1` on EXEC impossible | **fixed**: EXEC/VCC as a 64-bit scalar value (8a); lane bit from the ABI |
| 7 | 7207–7240 | `s_wqm_b64 exec, exec` as identity ("fully covered quad") | **fixed**: exact quad algebra |
| 8 | 9553–9580 | `s_andn2_b64 X, exec` with static EXEC is a constant `false` (witness: LN PS) | **removed**: general algebra, without the rule |
| 9 | 9640–9689 (`s_cselect`, `s_addc`) | Unwritten SCC read as `false` | **fixed**: SCC read before it is written is the start value from the ABI |
| 10 | 6382–6418 | All slots initialized to zero (task-134) | **fixed**: start values from `HostAbi::initial`, `Undefined` as an error |
| 11 | 6402–6474 | Two `u32`/`f32` slots per register, write to both | **changed**: one `u32` slot, bitcast at use |
| 12 | 7150–7203 `emit_getpc` | Requires an embedded image and a constant from compilation; writes to a constant lattice | **changed**: `HostAbi::code_va` + offset at run time, without a lattice |
| 13 | 9505–9540, `scalar_const`, `scalar_scc_const` | Constant lattice (getpc → add → mov) for MTBUF folding | **removed** (MTBUF folding is not in, design section 4) |
| 14 | whole file, `.expect(...)` at each builder call | Panic on a builder error, against "never a panic" | **fixed**: `Result` everywhere (`CompileError::Spirv`) |
| 15 | 12370–12425 `emit_vintrp` | Reads the `Location` input; M0, barycentrics and accumulation of `p2` ignored (`DIVERGENCE(interp)`) | **fixed**: `HostAbi::interpolate` with S, D, M0, ATTR, ATTRCHAN and the EXEC bit; test ABI = interpreter semantics |
| 16 | 14168–14300 `emit_exp` | Split by stage (`pos0` → `Position` etc.), unpacking `compr` to f32 in the recompiler, disabled channel as 0.0, `done`/`vm` ignored, target `null` dropped, `exp` in CS/ES/GS rejected by the recompiler | **fixed**: everything to `HostAbi::export` (raw words, fields, lane bit) |
| 17 | 14376–14422 `store_output` | "Predicated-off" policy in the recompiler | **fixed**: the ABI gets the EXEC lane bit and decides |
| 18 | 5526–5764 | `s_barrier` only in CS and rejected in divergent flow; `s_sendmsg` only emit/cut GS | **fixed**: `HostAbi::barrier`, `HostAbi::message` (each message with M0 and EXEC) |
| 19 | 7652–7955, 9505–9837 (shifts) | Shift masked to [4:0] | **confirmed** (also [5:0] for 64 bits) |
| 20 | 7212–7273 `emit_smov_b64` | Both halves of the source read before the write | **confirmed**: general rule, sources before writes |
| 21 | whole | No MODE register (`s_getreg`/`s_setreg` unsupported) | **fixed**: MODE as state, `s_getreg`/`s_setreg`/`s_setvskip` |
| 22 | whole | No `s_movrels`/`s_movreld` | **fixed**: index from M0 at run time (choice among 104 SGPRs), out of range as in the interpreter |

Count: 22. Fixed: 1–7, 9, 10, 14–18, 21, 22 (16). Changed: 11, 12. Removed: 8, 13.
Confirmed: 19, 20.

**Own bugs caught by tests before the commit (MEASURED):**

- `s_movreld_b64`: the second word was written in a separate pass over the registers and undid the
  first. Caught by the SALU property test; fixed to a single pass.
- The `s_movrel` index computed in `u32` wrapped at a large M0. Fixed to `u64`, like the interpreter's
  `usize`.

Games appear in the reviewed code only in comments (LN, Celeste). No rule from a game passed through.

## Gaps (each is a named error)

- **Instruction families:**
  - VALU and VOPC (8b);
  - flow and subroutines (8c);
  - SMRD, MUBUF, MTBUF (8d);
  - MIMG (8e);
  - DS and the LDS direct operand (8f);
  - FLAT (without an aperture model, as in the interpreter).
- **Operands `flat_scratch`, TBA, TMA, TTMP:** the interpreter reads them, here they are rejected. No case
  or corpus uses them.
- **MODE.VSKIP:** a vector instruction with the bit set is a runtime error; the interpreter skips it.
  Skipping requires flow (8c).
- **`s_sendmsghalt`, `s_sethalt`, `s_setkill`:** rejected, as in the interpreter.
- **Limits of the test ABI:** 8 exports and 4 messages per program. Excess is `AbiError`.

## Tests (MEASURED)

`cargo test`: 7 tests; about 60 s on the M5 Pro. `cargo clippy --all-targets -- -D warnings`
run at the end, `cargo fmt --check` and `cargo doc` (`-D warnings`) are clean.

- `tests/differential.rs`: 275 cases.
- `tests/salu_props.rs`: 122 SALU opcodes, 713 tries; `s_bfe` edges, 180 tries; fixed seed.
- `tests/io_props.rs`: 200 `exp`/`v_interp` programs, fixed seed; known answer from fig. 10.3.
- `tests/errors.rs`: named refusals of shape, families and ABI (`Unsupported`, `Undefined`).

Needed: a Vulkan driver (MoltenVK) and `spirv-val` in `PATH` or in `SPIRV_VAL`. GPU tests are not `#[ignore]`d:
without a driver or `spirv-val` they end with one message saying what is missing (`support::gpu`).

## Open questions

1. **O-1: `Int64` in modules.**
   - The executor must enable `shaderInt64` (MoltenVK and RADV have it).
   - Alternative: 64-bit SALU on 32-bit halves, about 150 lines, no requirement.
2. **O-2: register pressure vs. the Metal compiler** (S21, `op-5ry.53`): the threshold and the shape of
   emission that avoids it, before 8b.
3. **O-3: runtime error in production:** how the executor reports `Fault` (a word in the error buffer and
   a `ERROR` event of the protocol?). This is a decision of port 9.
4. **O-4: host denormals and NaN** (fact 2): decision in 8b. Input: `Q-mode-default`,
   `Q-denorm-ops`, `Q-nan-bits`.
5. **O-5: layout of `v_interp` parameters in LDS** (`Q-interp-layout`, ASSUMED): the test ABI shares the
   assumption with the interpreter, so the differential test does not check it. Details: question K10 below.

## Coordinator review (2026-10-18)

| # | Place | Finding | Action |
|---|---|---|---|
| K1 | `salu.rs` `bfe` (signed) | With width 0 the shift `w - 1` = 0xffffffff on `u64` (UB in SPIR-V, although the result is later rejected) | **fixed**: first `keep = full ∨ w == 0`, then `wm1_safe = select(keep, 0, w - 1)`; edge test of `s_bfe_i32/u32/i64/u64` with width 0 (`91cf0e1`) |
| K2 | `salu.rs` 64-bit SOP1 path | `write_scc(c, 0, scc, false)`: id 0 and a wrong width flag | **fixed**: the real result and `wide` consistent with the result (`50e6615`) |
| K3 | `regs.rs` `src` | `unreachable!` | **fixed**: named `CompileError::Unsupported` (`50e6615`) |
| K4 | `regs.rs` `live` | Shift by an unmasked lane | **fixed**: `lane & 63`; the contract described at `HostAbi::lane` (`50e6615`) |
| K5 | `lib.rs` `compile` | `insts.len() - 1` overflows for an empty block; the last instruction dropped without a check | **fixed**: `split_last`, named errors `empty program` and `the program does not end with s_endpgm` (`50e6615`) |
| K6 | `tests/support/vk.rs` | The result of `wait_for_fences` checked after readback and release | **fixed**: fence first, then `device_wait_idle`, readback and release; on error the objects are abandoned, not released under a running dispatch (`07317fa`) |
| K7 | `salu_props.rs` | `_ => continue` silently skipped opcodes | **fixed**: skipped names collected and compared with an explicit `EXCLUDED` list; every remaining opcode must agree (`91cf0e1`) |
| K8 | `salu_props.rs` | `ssrc0` always `s0` | **fixed**: both sources from `source()` (inline, float, literal, also a 64-bit signed literal) (`91cf0e1`) |
| K9 | `io_props.rs` | ATTR only 0–3 | **fixed**: 0–63, LDS up to 64 KiB (`9782395`) |
| GPU | differential and property tests | — | Not `#[ignore]`d; `support::gpu` checks the Vulkan driver and `spirv-val` at the start and ends the test with one message (`ee9bcb1`) |

### Answers to the questions

**K10: layout of the `interpolate()` parameters (ASSUMED against the hardware).**

- The guide (READ, Sea Islands 10.3.2, table 10.1, figure 10.3) gives:
  - M0 = `{ 1'b0, new_prim_mask[15:1], lds_param_offset[15:0] }`;
  - `new_prim_mask` has one bit per quad, and the first quad of a wave always starts a primitive;
  - the record is `P0`, `P10`, `P20` with four channels each (+0, +16, +32 bytes);
  - records go per primitive within an attribute: "Prim 0, Attribute 0", "Prim 1, Attribute 0",
    "Prim 2, Attribute 0", then "Prim 0, Attribute 1".
- The formula of the interpreter and of the test ABI, `base + (attr · prims + prim) · 48 + chan · 4`, is a
  reading of this figure. The guide gives no numerical example.
- I added a known answer derived by hand from the figure (`interp_layout_from_figure_10_3`,
  `763e69a`): three primitives, ATTR 2, channel W, `v_interp_mov` P0 and `v_interp_p1`. The interpreter and
  the module give the hand-computed result for all 64 lanes.
- The figure is, however, a diagram, not a specification of size. The truth will be settled by the console
  (question added to F1, `op-5ry.40`).
- Incidentally (READ): the guide gives ATTR "0 to 32" in a 6-bit field. The interpreter and 8a compute the
  formula also for 33–63 (ASSUMED; question for F1).
- The guide also requires `VSRC ≠ VDST` for `v_interp_p1`; neither the interpreter nor 8a rejects it (open).

**K11: `S_CMP_EQ_U64`/`S_CMP_LG_U64` on GFX7.** They do not exist (READ):

- the SOPC opcode table of the Sea Islands guide (chapter 13) has opcodes 0–16: `S_CMP_{EQ,LG,GT,GE,
  LT,LE}_{I32,U32}`, `S_BITCMP0/1_B32/B64`, `S_SETVSKIP`;
- the SALU summary (chapter 4) lists only `S_CMP_{EQ,NE,GT,GE,LE,LT}_{I32,U32}`;
- the decoder table (`opcodes.rs`, SOPC: 17 names) does not have them either.

64-bit scalar comparisons appear later (GFX8, from the coordinator's memory; I did not check the GFX8
guide). A word with such an opcode is rejected by the decoder as an undefined opcode.

**K12: `s_movrel` out of range.**

- The guide (READ, 3.6.1 "Out-of-Range Behavior", SGPR): "Source or destination out-of-range
  = (sgpr < 0 || (sgpr >= sgpr_size))", "Source out-of-range: returns the value of SGPR0 (not the
  value 0)", "Destination out-of-range: instruction writes no SGPR result".
- The read as SGPR0 and the skipped write therefore agree with the guide.
- Difference: the guide counts the range against `sgpr_size`, that is the wave's allocation
  (`PGM_RSRC1.SGPRS`), while the interpreter and 8a count against the 104 architectural registers. For a
  program that allocates fewer than 104 SGPRs, an index between the allocation and 104 gives us a read/write
  of an ordinary register, while on hardware it is SGPR0 / no write (READ, not checked).
- The 64-bit `s_movrel` partly out of range is skipped by the guide (ASSUMED: each word separately).
- Question added to F1 (`op-5ry.40`). The fix requires SGPR allocation in the ABI (`Launch::rsrc1`
  from port 8-0); I leave it for a decision.

## Coordinator review, round 3 (2026-10-18)

Three side findings from round 2 fixed according to the guide, on both sides: the interpreter
(`graphics/gcn`) and 8a. The differential test still compares the same thing.

| # | Place | Finding | Action |
|---|---|---|---|
| R1 | `interp/salu.rs` `movrel`, `salu.rs` `movrel` | Range counted against 104 SGPRs; guide 3.6.1: `sgpr >= sgpr_size`, that is the wave's allocation | **fixed**: the interpreter gets the allocation as start state (`Wave::sgprs`, default 104), 8a through `HostAbi::sgpr_allocation` (one number, `Launch::rsrc1.sgprs` from port 8-0). A 64-bit move partly out of range is handled word by word (ASSUMED, question in F1). Properties: half of the random waves have 8–96 SGPRs, a separate test of 456 tries on six allocations with M0 at the end of the allocation (`ac9a29e`, `3e7e4b5`, `4d278cc`) |
| R1a | `interp/salu.rs` `movrel` | The property test caught a mismatch: the interpreter in 64-bit `s_movrels` read the second source word after writing the first (`s_movrels_b64 s[4:5], s[2:3]` with M0 = 1 reads s3, s4 and writes s4), while 8a read both before the write | **fixed** in the interpreter: both source words before the write, as in every 64-bit scalar move (`s_mov_b64`, saveexec). Test in `interp_api.rs` (`3179bfa`) |
| R2 | `interp/mod.rs` `vintrp`, `io.rs` `vintrp` | ATTR above the guide's range computed by the formula | **fixed**: ATTR > 32 is a named error (`v_interp attribute above 32`) in the interpreter and in 8a (at compilation) (`ac9a29e`, `3e7e4b5`) |
| R3 | as R2 | `VSRC = VDST` not rejected | **fixed**: named error (`v_interp with VSRC = VDST`) on both sides for `v_interp_p1_f32` and `v_interp_p2_f32`; `v_interp_mov_f32` excluded, because its VSRC is a selector, not a register (`ac9a29e`, `3e7e4b5`) |
| R4 | `tests/support/mod.rs` `spirv_val` | Tests run in parallel and validated programs with the same name in one file (false error "Id is defined more than once") | **fixed**: a unique file per call (`4d278cc`) |

**ATTR boundary: ≤ 32 or < 32** (READ, Sea Islands guide):

- "0 to 32" in 10.3.2 (text and table 10.1) and "The ATTR field indicates which attribute (0-32)
  to interpolate" at each of the three VINTRP opcodes (chapter 12) and in the format description.
- Five places, all inclusive, so ≤ 32 (33 values).
- Against this, `SPI_PS_INPUT_CNTL` has 32 slots (0–31). "32" may be an error in the guide (ASSUMED);
  the question stays in F1 (`op-5ry.40`). Until it is settled, both sides accept ATTR 32.

**`VSRC = VDST`:** the guide gives the rule in the description of the VSRC field ("VSRC must not be the same register
as VDST because 16-bank LDS chips implement v_interp_p1 as a macro of two instructions").

- The rationale concerns `p1`, but the rule stands at the field which for `p1` and `p2` is the I/J register.
  Therefore it applies to both (ASSUMED for the `p2` part).

**Outside the scope of this round** (READ, 3.6.1):

- The same range rule applies to every SGPR outside the allocation ("Out-of-range can occur through
  GPR-indexing or bad programming") and to VGPRs (`vgpr_size`, `v_movrel*`, 8b).
- 8a and the interpreter apply it today only to `s_movrel`. An ordinary operand `s50` with 16
  allocated SGPRs reads s50 for us, while according to the guide it reads SGPR0. To be decided at 8b.

Numbers after round 3:

- library 2 153 lines (1 732 without comments and blank lines), tests and harness 1 899;
- `cargo test` in `gcn-spirv`: 9 tests; in `gcn`: all green, `interp_api` 7;
- clippy `-D warnings` run at the end in both crates.
