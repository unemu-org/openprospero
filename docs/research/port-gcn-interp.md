# Port from unemups4: GCN interpreter (`graphics/gcn`, module `interp`)

Seventh fragment of the GPU runtime port (`op-bmr.7`, bead `op-bmr.22`). Rebuilt according to the decision
from chapter 09 ("Shaders: interpreter and recompiler"): the interpreter executes `cfg::Program` with a
program counter and whole-wave conditions, never `structurize`.

Date: 2026-10-17. Branch `port/gcn-interp` from `08a57eb`. Module `interp` in crate `opgpu-gcn` (Rust,
BSD-2-Clause, no dependencies, no `unsafe`).

Labels:

- **MEASURED**: run here;
- **READ**: read in the primary source;
- **ASSUMED**: a choice or a conclusion without a source, usually with a question for the console (Q-…).

## Summary

**Interpreter: 3593 lines (`src/interp/*.rs`, including 32 lines of unit tests); 22 review findings.**

**Opcodes: 159 of 159 used by the unemups4 corpus.** Counted are distinct pairs (format, name), and jumps
are handled by the CFG. Also 45 of 45 opcodes used by 159 programs compiled by LLVM (corpus `cfg`).

**Open semantic questions: 35.**

We do not have a hardware oracle yet. Therefore:

- expected values in the tests come from the text of the ISA guide and from IEEE 754, not from any interpreter;
- cases that depend on unclear text carry a question identifier (`open Q-…`);
- the case file has a format that the harness on PS4 will reproduce unchanged.

| What | Result (MEASURED) |
|---|---|
| Known-answer cases (`tests/data/interp_cases.txt`) | 275, all agree; 50 linked to an open question |
| Opcodes implemented (probe: each encoding of the LLVM corpus executed separately) | 591 names; SOP1 44/44, SOP2 42/42, SOPC 17/17, SOPK 19/19, SMRD 13/13, VINTRP 3/3, EXP 1/1, MTBUF 8/8, VOP2 49/50, VOP1 47/65, VOP3 262/362, VOPC 130/196, MUBUF 37/56, DS 54/139, MIMG 76/92 (through the trait), SOPP 10/13 (without jumps), FLAT 0/46 |
| Opcodes of the unemups4 corpus | 159/159 |
| Programs of the unemups4 corpus with zero inputs | 197 reach `s_endpgm`; 2 subroutines; 3 `v_interp` outside LDS (M0 = −1 with zero inputs); 1 `v_div_scale` in the scaling case (0/0) |
| Differential against the unemups4 interpreter (review aid) | 118 agree, 14 substantive differences, 2 harness artifacts, 121 errors on the unemups4 side (missing opcode or form), 5 errors on both sides, 15 skipped |

The missing opcodes are families that no corpus requires:

- all double and half precision (`_f64`, packed `_f16`);
- 64-bit and floating-point atomics;
- DS `src2`, GWS and append counters;
- FLAT: apertures are not part of the wave state.

Each of them is an `InterpError::Unimplemented` with its name.

## Design

- **`Wave`**:
  - 104 SGPR and 256 VGPR × 64 lanes;
  - EXEC, VCC, SCC, M0;
  - the MODE register;
  - `flat_scratch`, TBA/TMA/TTMP;
  - LDS allocation (`lds`, length = size).
- **`run(&mut Wave, &Program, &mut Env) -> Result<Outcome, InterpError>`**:
  - loop over the blocks of `cfg::Program`;
  - a conditional jump computes the whole-wave condition (`VCC == 0`, `EXEC == 0`, `SCC == 0`; guide ch. 12, 3.3);
  - `Call` runs a subroutine registered at the address from the SGPR pair (`Env::subroutines`), and its
    `s_setpc_b64` must return after the call; otherwise `BadReturn`.
- **`Outcome`**:
  - exports as raw dwords with EXEC, `en`, `compr`, `done`, `vm`;
  - `s_sendmsg` messages (with M0 and EXEC);
  - the instruction count.
- **Memory:** a narrow `Memory` trait (`read`/`write` of bytes under a VA), in the style of `opgpu-pm4`.
  The V# is decoded in the interpreter according to table 8.5 of the guide. `opgpu-surface` and
  `opgpu-drawstate` are not needed: a buffer is an address, a stride and a size.
- **Images:** an `Images` trait. The interpreter computes everything that belongs to the ISA:
  - lanes in EXEC;
  - VGPR addresses;
  - T# and S# from SGPR;
  - `dmask` and the packing of results into VDATA.

  Texel addressing, tiling, filtering and format conversion belong to the texture unit, which the guide
  does not describe (8.2). An implementation of the trait may use `opgpu-surface`/`opgpu-tiling`. Without
  the trait, an image instruction gives an `Image` error.
- **Errors** instead of silent no-ops:
  - `Unimplemented` (opcode);
  - `Unsupported` (form: a modifier on an integer operation, ADDR64, TFE, GDS, a packed data format, a write
    to trap registers);
  - `Mode` (a rounding mode other than round-to-nearest-even);
  - `Memory`, `Image`, `NoSubroutine`, `BadReturn`, `StepLimit`.

  Instructions with no effect for a single wave are listed explicitly in `interp::NO_EFFECT`: `s_waitcnt`,
  `s_nop`, cache invalidations, `s_barrier` for a single wave (4.3).
- **MODE** (table 3.3, 6.4):
  - single-precision FP_DENORM: flushing of inputs and outputs;
  - IEEE: min and max according to the pseudocode 12-60/12-63;
  - DX10_CLAMP: NaN under CLAMP;
  - VSKIP through `s_setvskip`.

  A rounding mode other than 0 on an operation that rounds gives a `Mode` error, not a silent RNE result.
  `s_getreg`/`s_setreg` handle MODE; other hardware registers give `Unsupported`.

## Sources of semantics

The description of each implemented opcode is in the AMD Sea Islands ISA guide (2013), chapter 12.
`oracle/interp_refs.py` generates the page and section of each opcode into `tests/data/interp_refs.txt`
(881 names; only names and page numbers). The test `interp_coverage` requires a page for each of the 591
implemented opcodes.

| Family | Guide pages | Notes |
|---|---|---|
| SOP2, SOPK, SOP1, SOPC, SOPP | 12-1 – 12-43; SCC also table 5.2 | `s_bfe_*32` by the layout from 12-4 (64-bit version), see Q-s-bfe-layout |
| SMRD | 12-44 – 12-48, ch. 7 | address `& ~3`; IMM and CI literal in dwords, SGPR in bytes (table 7.1) |
| VOP2, VOP1 | 12-49 – 12-108 | `v_movrels_b32` has no description in ch. 12: 6.2.4 (6-5) |
| VOPC | 12-109 – 12-111 (tables 12.1–12.3) | bit classes of `v_cmp_class` from the RDNA2 guide (Q-class-bits) |
| VOP3a/b | 12-112 – 12-139; modifiers 6.2.2 | `v_div_scale`/`v_div_fmas` only in the non-scaling case (Q-div-scale) |
| VINTRP | 12-140, 10.3.2 (table 10.1, fig. 10.3) | layout of the parameters in LDS ASSUMED (Q-interp-layout) |
| DS | 12-142 – 12-148, 3.6.1 | address limit `min(lds_size, M0)` |
| MUBUF, MTBUF | 12-149 – 12-153, 8.1.3 – 8.1.7, tables 8.5, 12.10, 12.11 | linear addressing and swizzle, range check, `dst_sel`, unbound resource |
| MIMG | 12-154 – 12-157, 8.2 | through the `Images` trait |
| EXP | 12-158, ch. 11 | raw write |
| Direct LDS read | 10.3.1 | data type from `M0[18:16]` |

The pseudocode of `V_DIV_SCALE_F32`, `V_DIV_FMAS_F32` and the bits of `V_CMP_CLASS` are only in the RDNA2
guide (`unemups4/oracles/amd/rdna2-isa.pdf`, READ). The Sea Islands guide does not give them. RDNA2 is a
different generation, so these are assumptions with questions.

## Case format (for the PS4 harness)

The file `tests/data/interp_cases.txt` is generated by `oracle/interp_cases.py`. The assembler is llvm-mc
21.1.8 `-mcpu=gfx701`, and `s_endpgm` is appended at the end. Each case contains:

- `code`: the program bytes;
- `init`: EXEC, VCC, SCC, M0, MODE, SGPR, VGPR (all lanes or one), LDS, memory regions and their contents;
- `expect`: registers, LDS, memory, or a named error;
- `ref`: the guide page;
- `open`: a question, if the result depends on it.

The values `nan` (any NaN), `lane`, `lane*N`, `pc+N` are described in the generator's docstring. An `expect`
of `vN` covers the lanes of the initial EXEC; the other lanes must keep their initial value.

Harness on the console:

- sets the state with a prologue (`s_mov`, `v_mov`, `s_setreg`) or through SPI registers;
- runs `code` without the final `s_endpgm`;
- dumps the registers with an epilogue (`buffer_store_dword` to a dump buffer);
- compares the result with `expect`.

Cases with `open` settle the questions listed below.

## Review log (unemups4 `crates/gcn/src/interp.rs`, commit `677473512722`)

| # | Place | Finding | Action |
|---|---|---|---|
| 1 | `execute`, `run_region_tree`, `run_if_region` | Executes the region tree from `structurize`, not the CFG; splits lanes at `s_cbranch_vcc*` | **fixed** (decision ch. 09): PC over `cfg::Program`, whole-wave conditions |
| 2 | `run_if_region` | VCCZ computed as `(vcc & exec) == 0`; guide: `VCC == 0`. MEASURED: `s_cbranch_vccz.vcc_outside_exec` differs | **fixed** |
| 3 | `exec_vintrp`, `PsInputs` | `v_interp_*` ignores M0 and LDS and takes the planes `P0,P1,P2` from the input (comment: a deliberate simplification) | **changed**: reads the parameters from LDS according to 10.3.2 (layout: Q-interp-layout) |
| 4 | whole | MODE is not modelled: no flushing of denormals, no IEEE and DX10_CLAMP bits, no rounding mode; `s_setreg`/`s_getreg` unsupported. MEASURED: 10 cases fail at the `s_setreg` prologue | **fixed** (a rounding mode ≠ RNE is a `Mode` error) |
| 5 | `exec_sop1` (`S_WQM_B64`) | `s_wqm_b64` as a copy ("We model a wave that is fully covered"). MEASURED: `s_wqm_b64` differs | **fixed** |
| 6 | `exec_vop1` (sin/cos) | No domain rule `[-256, 256]` (12-106). MEASURED: `v_sin_f32.out_of_domain` | **fixed** |
| 7 | `div_fixup_f32` | NaN of the result always `0x7fc00000`; guide: `quiet(S1/S2)` and `0xffc00000` for 0/0. MEASURED: 2 cases | **fixed** |
| 8 | VOP3 CLAMP | NaN under CLAMP always 0, regardless of DX10_CLAMP (table 3.3). MEASURED: `vop3.clamp_nan_no_dx10` | **fixed** |
| 9 | `exec_smrd` | Address with an SGPR offset without `& ~3` (12-47). MEASURED: `s_load_dword.sgpr_byte_offset` | **fixed** |
| 10 | `exec_smrd` (`s_buffer_load`) | No range check (7.4). MEASURED: `s_buffer_load_dwordx4.out_of_range` | **fixed** (rule: Q-sbuffer-range) |
| 11 | `exec_buffer_store` | A write out of range is not dropped (8.1.5.3). MEASURED: `buffer_store_dword.out_of_range_dropped` | **fixed** |
| 12 | `exec_mubuf` | `buffer_load_format_*` ignores the resource's `dst_sel` (8.1.4, table 8.4). MEASURED | **fixed** |
| 13 | `convert_packed_int` / `exec_mtbuf` | Integer formats (`sint`) returned as float; 8.1.3: "integer formats are returned as integers". MEASURED: `tbuffer_load_format_xy.sint16` | **fixed** |
| 14 | `lds_dword` | An LDS address not aligned to a dword is treated as out of range (returns 0); the guide does not say that | **changed**: byte access (Q-lds-unaligned); since S35 batch 8a a named error |
| 15 | whole | Many opcodes missing. MEASURED: 121 of 275 cases end in unemups4 with "unsupported instruction" (among others `v_bfi`, `v_alignbit`, `v_mul_hi_u32`, `v_med3`, `v_sad`, cube, `s_movrel*`, VOPC f32/i64/class) | **fixed**: 591 names, the rest is a named error |
| 16 | `LaunchAbi`, `init_launch` | Seeding of VS/PS/CS registers (SPI ABI) inside the interpreter | **moved**: belongs to the GNM/SPI layer; the interpreter receives a `Wave` |
| 17 | `exec_mimg`, `sample_texture`, `texel`, `UnsupportedTiling` | Sampling, filtering and detiling in the interpreter | **moved** behind the `Images` trait (texture unit, not ISA) |
| 18 | `run_workgroup_logged`, `WorkgroupSched` | Multi-wave groups with a barrier | **removed** from this fragment (one wave; `s_barrier` for one wave has no effect); S35 batch 8a adds `run_until_barrier` and a runtime scheduler (`docs/research/s35-lds-workgroups.md`) |
| 19 | `ExportRecord` | Export as `[f32; 4]` per lane, without EXEC, `en`, `compr`, `done` | **changed**: raw dwords and the instruction fields |
| 20 | `MemWrite`, `RunLog::writes` | A log of writes next to memory | **removed**: writes go through the `Memory` trait |
| 21 | `cfg_error_to_interp` | CFG errors turned into "unsupported s_branch" | **removed**: CFG errors stay CFG errors |
| 22 | `LOOP_ITER_CAP` | Limit of 2^16 iterations per loop | **changed**: instruction limit `Env::max_instructions` |

Count: 22. Fixed: 1, 2, 4–13, 15 (13). Changed: 3, 14, 19, 22 (4). Moved: 16, 17 (2). Removed: 18, 20, 21 (3).

### Differential (review aid, MEASURED)

The unemups4 interpreter was compiled in the scratchpad from a copy of `crates/{core,gcn}`. The copy is not in
the repo; on macOS two build fixes in `guestwatch.rs` were needed.

Harness:

- sets the state with a prologue;
- reads the result with an epilogue with the exports;
- skips cases with LDS, a code address, or per-lane state in VGPR ≥ 2.

Differences (the guide text decides in our favour; 3 cases are open questions):

- `s_wqm_b64`, `s_cbranch_vccz.vcc_outside_exec`, `v_sin_f32.out_of_domain`;
- `v_div_fixup_f32.zero_over_zero`, `.nan_numerator`, `vop3.clamp_nan_no_dx10`;
- `s_load_dword.sgpr_byte_offset`, `s_buffer_load_dwordx4.out_of_range` (Q-sbuffer-range);
- `buffer_store_dword.out_of_range_dropped`, `buffer_load_format_xy.dst_sel`,
  `tbuffer_load_format_xy.sint16`;
- open questions:
  - `v_min_f32.signed_zeros` and `v_max_f32.signed_zeros_not_ieee`: unemups4 takes the host zero, we take the pseudocode literally (Q-minmax-zero);
  - `v_cvt_i32_f32.minus_inf`: unemups4 `0x80000000`, we take "-max_int" literally = `0x80000001` (Q-cvt-min-int).

Harness artifacts (not findings):

- `v_cndmask_b32.partial_exec`: the prologue writes VGPRs only in the EXEC lanes;
- `s_load_dword.unmapped`: the harness memory has no regions.

## Open semantic questions (ranking for a console session)

Order by the number of shaders they affect. The identifier in brackets links the question with the cases in
`interp_cases.txt`.

1. **Q-mode-default:** what MODE does a wave have at start? FLOAT_MODE/IEEE/DX10_CLAMP from
   `SPI_SHADER_PGM_RSRC1_*`, which GNM sets; dump `s_getreg_b32 hwreg(HW_REG_MODE)` in a shader from a game.
2. **Q-denorm-ops:**
   - which opcodes are subject to FP_DENORM (min, max, comparisons, `v_cmp_class`, conversions,
     `v_mad`/`v_mac`, `v_interp`)?
   - does a flushed denormal keep its sign?
3. **Q-mad-rounding:** `v_mad_f32`/`v_mac_f32`/`v_madmk`/`v_madak` with two roundings ("same result as ADD
   after MUL_IEEE") or with one?
4. **Q-transcendental-precision:** ULP error of `v_rcp`, `v_rsq`, `v_sqrt`, `v_exp`, `v_log`, `v_sin`, `v_cos`
   (guide: "< 1 ulp" for rcp, `Approximate2ToX` for exp). Here: correctly rounded values.
5. **Q-interp-layout:** layout of `P0`/`P10`/`P20` in LDS (fig. 10.3), the primitive number from
   `new_prim_mask`, the attribute offset.
6. **Q-interp-rounding:** `v_interp_p1/p2` (`P10 * S + P0`) with two roundings or as an FMA?
7. **Q-clamp-range:** CLAMP to `[0, 1]` (LLVM, DX) or `[-1, 1]` (text 6.2.2)?
8. **Q-nan-bits:**
   - NaN bits of the result: is the first NaN operand quieted, or is the result canonical?
   - what NaN for `inf - inf`, `0 * inf`?
9. **Q-minmax-zero:** `v_min_f32`/`v_max_f32` for `-0`/`+0`: literally by the pseudocode (min(−0, +0) = +0,
   max without IEEE (−0, +0) = −0)?
10. **Q-carry-inactive:** VCC/SGPR carry-out bits and `vcc_out` of `v_mad_u64` for lanes outside EXEC (here 0,
    as with comparisons).
11. **Q-div-scale:** algorithm of `V_DIV_SCALE_F32`/`V_DIV_FMAS_F32` (scaling, direction 2^±64, numerator 0).
    Here only the non-scaling case; otherwise an error.
12. **Q-pack-rounding:** rounding of `v_cvt_pknorm_*`, `v_cvt_pk_u8_f32` and of unorm/snorm writes to the
    buffer (here RNE with saturation).
13. **Q-unorm-convert:** precision of the unorm read (`x / (2^n - 1)` in f32?).
14. **Q-snorm-min:** snorm: does the most negative code give −1, or `x / (2^(n-1)-1)` < −1?
15. **Q-buffer-range:** range check at stride 0 (`buffer_offset >= num_records -
    sgpr_offset`): must the access fit entirely? Is stride 1 also "raw"?
16. **Q-sbuffer-range:** size for `s_buffer_load` (12-44 gives `m_size = (stride == 0) ? 1
    : num_records`) and what the dwords beyond it give.
17. **Q-swizzle-fields:** encoding of `element_size` (2 << n?) and `index_stride` (8 << n?) in the V#.
18. **Q-dst-sel-one:** does `dst_sel = 1` give 1.0 for float formats and 1 for integer ones?
19. **Q-smrd-literal-units:** is the SMRD literal offset (CI) in dwords?
20. **Q-cvt-min-int:** `v_cvt_i32_f32(-inf)`, `(-2^31)`: `0x80000000` or the literal "-max_int"?
21. **Q-s-bfe-layout:** `s_bfe_u32/i32`: offset `S1[4:0]`, width `S1[22:16]` (text 12-4/12-5 is copied from V_BFE).
22. **Q-class-bits:** mask bits of `v_cmp_class_f32` (taken from RDNA2).
23. **Q-cmp-u:** `U` in the VOPC table: "!isNaN || !isNaN" (erratum?) read as "unordered".
24. **Q-legacy-zero-sign:** sign of zero from `v_mul_legacy`/`v_mad_legacy` for `0 * x`.
25. **Q-fract-inf:** `v_fract_f32(inf)`: NaN?
26. **Q-sub-i32-scc:** SCC of `s_sub_i32`: overflow (table 5.2) or borrow (12-11)?
27. **Q-mulk-scc:** does `s_mulk_i32` set SCC (12-17 yes, table 5.2 no)?
28. **Q-s-minmax-scc:** SCC of `s_min/s_max` with equal arguments.
29. **Q-literal-64:** literal for a 64-bit SALU operand: zero extension (6.2.1)?
30. **Q-inline-float-64:** inline float constant in a 64-bit SALU operand as double bits?
31. **Q-shift64-bits:** `v_lshl_b64`/`v_lshr_b64`/`v_ashr_i64`: `S1[5:0]` (text: `[4:0]`).
32. **Q-alignbyte:** `v_alignbyte_b32`: `S2[1:0]` or `S2[4:0]` (the text gives both).
33. **Q-ds-mskor:** `DS_MSKOR_B32` "(DS ^ ~D0) | D1": XOR or AND? S35 batch 8b implements AND-NOT, `(DS & ~D0) | D1`, from the guide's own chapter 13 table (13-36), the SI guide and the RDNA2 pseudo-code (`docs/research/s35-lds-workgroups.md`); a console case still confirms it.
34. **Q-ds-minmax-f32:** `DS_MIN_F32`: "(DS[A] < D1) ? D0" (D1 in the comparison: a typo?); not implemented here.
35. **Q-lds-unaligned:** unaligned DS addresses, and an access partly beyond the limit `min(lds_size, M0)`. Since S35 batch 8a an address that is not a multiple of the natural alignment (1/2/4/8 bytes; 16 for B96/B128, after LLVM) is a named `Unsupported` error ("LDS alignment error" is a memory violation, 3.11), no longer a byte access; an access partly past the limit reads zero / is dropped whole.
36. **Q-lds-m0-bits:** M0 for indexed LDS is `{15'h0, size[16:0]}` (3.7); the interpreter uses `M0[16:0]` and ignores bits 31:17 (LLVM and ACO write M0 = -1).
37. **Q-ds-lane-order:** lanes of one DS read-modify-write at one address are applied in lane order (unique returns; which lane gets which old value is the interpreter's choice).

## Tests (MEASURED)

`cargo test`: 38 tests and 3 ignored. `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` and
`cargo doc` (`-D warnings`) are clean.

- `tests/interp_cases.rs`: 275 known-answer cases.
- `tests/interp_coverage.rs`: opcode probe, guide pages, LLVM corpus opcodes.
- `tests/interp_api.rs`:
  - call and return;
  - missing subroutine and bad return;
  - export and `s_sendmsg`;
  - the images trait (`dmask`);
  - the step limit.
- `src/interp/fp.rs`: half-precision conversion in both directions for all 65,536 values, and rounding.
- `tests/interp_shaders.rs` (`#[ignore]`, `UNEMUPS4`; a missing or wrong path fails the test): the unemups4 corpus.

Reproduction:

- cases: `LLVM_MC=/opt/homebrew/opt/llvm@21/bin/llvm-mc python3 -I oracle/interp_cases.py`;
- guide pages: `CI_ISA_PDF=… python3 -I oracle/interp_refs.py`;
- regeneration gives identical bytes.

## Notes

- **The interpreter/recompiler split** is confirmed in practice: the interpreter does not need `structurize`
  or the facts of `exec::scc_mask_tests`.
- **Input for the recompiler:** decisions about a single call (EXEC, VSKIP, NaN and denormals in SPIR-V)
  should have the same list of questions. The `interp_cases.txt` cases are directly usable as a differential
  test for the recompiler.
- **Texture unit:** the `Images` trait is where the images described by `opgpu-surface` meet the interpreter.
  Filtering has its own list of questions, outside this fragment.

## Steps on Legion / console

1. Harness on PS4:
   - for each case from `tests/data/interp_cases.txt`, assemble the prologue (state), `code` without
     `s_endpgm`, and an epilogue dumping the registers listed in `expect` to a buffer;
   - run it as a compute dispatch of one wave;
   - compare, and save the actual values to a file in the same format.
2. Settle questions 1–35, starting with 1–8; fix the interpreter and the cases.
3. Dump MODE and `SPI_SHADER_PGM_RSRC1` from a running game (question 1).
