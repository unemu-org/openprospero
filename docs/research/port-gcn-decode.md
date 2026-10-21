# Port from unemups4: GCN GFX7 instruction decoder (`graphics/gcn`)

The fifth piece of the GPU runtime port (`op-bmr.7`, ADR-008) and the first piece of the shader stack. Date:
2026-10-17. Branch `port/gcn-decode` from `9cafef5`. Crate `opgpu-gcn` in `graphics/gcn` (Rust,
BSD-2-Clause, no dependencies, no `unsafe`). Scope: decoding and the disassembler. The interpreter and
GCN→SPIR-V will come later.

Tags:

- **MEASURED**: run here (tests, LLVM, Mesa ACO);
- **READ**: read in the primary source;
- **ASSUMED**: conclusion.

## Summary

**The decoder was ported: 1812 lines of hand-written library code (without tests) plus 1272 lines of tables
generated from the AMD guide; 15 review findings (14 fixed, 1 removed).**

**LLVM corpus: 20 724 instructions, 20 721 match, 3 differ.** These 3 are cases where the LLVM text
is lossy, and ours stays.

**Real shaders: 2401 instructions decoded, 0 unknown.**

- **Typed decoder:**
  - `decode(&[u32]) -> Result<Instruction, DecodeError>` returns the format, opcode, fields typed per
    format and the length in dwords;
  - `decode_all` walks the whole program;
  - each of the 17 GFX7 formats: SOP2, SOPK, SOP1, SOPC, SOPP, SMRD, VOP2, VOP1, VOPC, VOP3 (a/b),
    VINTRP, DS, MUBUF, MTBUF, MIMG, EXP, FLAT;
  - inline constants, literals (also SMRD-literal CI, `s_setreg_imm32_b32`, K in
    `v_madmk/madak`) and all operand codes;
  - errors have names:
    - `Empty`, `ReservedEncoding`, `UnknownOpcode`, `Truncated`;
    - `ReservedOperand`, `LiteralNotAllowed`, `ReservedExportTarget`;
  - there is no "unknown instruction" value and no default zero for a missing dword.
- **Opcode tables** (1189 instructions) generated from the AMD guide *Sea Islands Series
  Instruction Set Architecture* (December 2013), chapter 13. Exception: 4 corrections confirmed
  by both LLVM and Mesa ACO (below).
- **Disassembler in LLVM syntax** (`_e32`/`_e64`, register ranges, modifiers, `s_waitcnt`,
  `sendmsg`, `hwreg`, buffer formats, `swizzle`).
- **LLVM oracle** (MEASURED): LLVM 21.1.8 from Homebrew (`llvm@21`), `llvm-mc -triple=amdgcn
  -mcpu=gfx701`.
  - LLVM cannot disassemble GFX6/7 (`LLVM ERROR: disassembly not yet supported for
    subtarget`, MEASURED also for `bonaire`). The corpus is therefore built in reverse: the generator writes assembly for each opcode in many
    shapes and operand widths, LLVM accepts or rejects each line and prints the canonical text with the encoding.
  - The test requires our decoder to give LLVM's length, and our disassembler to give LLVM's text exactly.
  - LLVM accepted 1185 of 1189 opcodes.
  - Liverpool in LLVM: LLVM does not know the name "Liverpool". In LLVM `gfx701` is "hawaii". The GFX7 encoding
    is shared by `gfx700`–`gfx705`, including `bonaire`, which the unemups4 corpus uses.
- **Mesa ACO** (`aco_opcodes.py`, `fbae286fd75`): 1052 GFX7 numbers match our tables.
  The differences are only name changes (`v_add_co_u32` instead of `v_add_i32`) and 3 entries explained below.
- **Real shaders:**
  - the unemups4 corpus (our own, no Sony data): 116 `.code.bin` programs and 87 `.sb` wrappers,
    2401 instructions, 142 distinct opcodes, 0 errors;
  - there are no game shaders locally: the Celeste and LN captures are command buffers and do not
    contain shader code.

## Origin and license

- **Source of the port:** unemups4 at commit `677473512722cbbd675858418a4ca0a111344197`:
  - `crates/gcn/src/decoder.rs` (1020 l.), `inst.rs` (332), `operand.rs` (251),
    `opcodes.rs` (2406), `disasm.rs` (974);
  - tests `crates/gcn/tests/decode.rs` and the tests in these files;
  - the corpus `crates/gcn/tests/corpus` read in place.
- **What came over from unemups4:**
  - the split of formats by encoding bits;
  - fields and sizes per format;
  - SMRD-literal CI;
  - the constant K in `madmk`/`madak`;
  - the VOP3b list (matches ours);
  - 248 named opcode constants (all numbers match the guide, MEASURED);
  - tests (`tests/from_unemups4.rs`, 14; expected text in LLVM syntax).
- **What is new:**
  - the tables from the guide;
  - all typed fields;
  - named errors;
  - the LLVM disassembler;
  - the LLVM and ACO oracles.
- **License:**
  - unemups4: the owner licenses it under BSD-2-Clause through this port (recorded with the coordinator);
  - the AMD guide is read in place (`oracles/amd/ci-isa.pdf` in unemups4) through poppler
    `pdftotext`; only instruction numbers and names (facts) go into the repository, with a source note
    in `src/opcodes.rs`;
  - `tests/data/aco_gfx7.txt` (data from `aco_opcodes.py`, MIT, Valve Corporation) carries an MIT notice;
  - `tests/data/llvm_corpus.txt` and `llvm_names.txt` are output of the LLVM tool (encodings and text),
    not LLVM code.

## Sources of truth

| Fact | Source |
|---|---|
| Formats, `ENCODE` bits, field positions, operand codes | AMD Sea Islands ISA, ch. 13 (READ) |
| Opcode numbers and names | ditto, ch. 13; VOPC families from the base table and offsets; corrections below |
| Lengths, fields and text of each form | LLVM 21.1.8 `llvm-mc -mcpu=gfx701 -show-encoding` (MEASURED, corpus) |
| GFX7 numbers | Mesa ACO `aco_opcodes.py` (MEASURED, `tests/tables.rs`) |
| `flat_scratch_lo/hi` = codes 104/105 | LLVM (guide: "reserved") |

## Review log

| # | Place in unemups4 | Finding | Action |
|---|---|---|---|
| 1 | `decoder.rs` `decode_one`/`unknown()`, `Inst::Unknown`; `lib.rs` ("unrecognized encoding becomes Inst::Unknown … the walk continues") | An unknown encoding or opcode is a value, and the walk moves on by 1 or 2 dwords | **fixed**: `DecodeError::{ReservedEncoding, UnknownOpcode}`; `decode_all` stops at the first error and reports its offset |
| 2 | `decoder.rs` `0b110111 => unknown_two_dwords` | FLAT (GFX7, `[31:26] = 110111`) treated as unknown | **fixed**: FLAT format, 46 opcodes, all fields |
| 3 | `operand.rs` `decode_src` | 104/105, 108–123 (TBA/TMA/TTMP), 251/252 (VCCZ/EXECZ), 254 (LDS direct) as `Raw` | **fixed**: named operands (104/105 as in LLVM: `flat_scratch_lo/hi`) |
| 4 | `operand.rs` (`other => Operand::Raw`) | Reserved codes (125, 209–239, 248–250, 254 in the scalar field) without an error | **fixed**: `ReservedOperand` |
| 5 | `decoder.rs` `decode_vop3` | Code 255 in VOP3 gave `Literal(0)` without reading a dword. GFX7 has no literal in VOP3 (LLVM: "literal operands are not supported") | **fixed**: `LiteralNotAllowed` |
| 6 | `decoder.rs` SOPK | `s_setreg_imm32_b32` has a 32-bit literal; unemups4 counted 1 dword, so the next instruction was wrong | **fixed** |
| 7 | `decoder.rs` (`words.get(..).unwrap_or(0)` in literals, VOP3 w1, DS, MUBUF, MIMG, EXP, K) and `decode_all` (trimming `size_dwords`) | A missing dword read as 0, and the size silently trimmed | **fixed**: `Truncated { format, need, have }` |
| 8 | `decoder.rs` `decode_smrd` | SMRD literal only when `words.len() >= 2`, otherwise offset 0xFF as a plain immediate | **fixed**: `Truncated` |
| 9 | `decoder.rs` `decode_vop2` | `v_readlane_b32`/`v_writelane_b32`: VDST/VSRC1 fields with an SGPR code decoded as VGPR | **fixed**: scalar codes for these fields |
| 10 | `inst.rs` `Mubuf`/`Mtbuf`/`Mimg` | No GLC, SLC, TFE, LDS fields (buffers) or GLC, SLC, R128, TFE, LWE (MIMG) | **fixed**: all fields from the guide |
| 11 | `decoder.rs` `decode_mubuf` | SOFFSET = 255 stayed as `Raw(255)` | **fixed**: `LiteralNotAllowed` |
| 12 | `inst.rs` `ExportTarget::Raw` | Targets 10, 11, 16–31 are a value | **fixed**: `ReservedExportTarget` |
| 13 | `opcodes.rs` | 248 named constants out of 1189 GFX7 opcodes (21%). Numbers match, names in LLVM style (`v_cmp_ne_i32`) | **fixed**: full tables from the guide |
| 14 | `disasm.rs` | Own syntax: no `_e32`/`_e64`, 64-bit as a single register (`s_mov_b64 s0, exec_lo`), `s_buffer_load` base as a pair (`s[0:1]`; this is a V#, four SGPRs) | **fixed**: LLVM syntax, checked by the corpus |
| 15 | `decoder.rs` `TRACE_ENV`, `trace_enabled`, `tracing::info!` | Tracing controlled by an environment variable in the decoder | **removed** (the decoder is clean; tracing belongs to the caller) |

Count: 15 findings; fixed 1–14 (14); removed 15 (1).

### Differences between the AMD guide and LLVM and ACO

Each correction has confirmation from both compilers. Both run on GFX7 hardware.

| Place in the guide | Guide | LLVM 21 and ACO | Decision |
|---|---|---|---|
| MIMG, ch. 12 and 13 | `IMAGE_GATHER4_L/B/B_CL/LZ/C/C_CL` = 66–71 | 68–73. ACO also has the comment "following instructions have different opcodes according to ISA sheet" | LLVM/ACO numbers (MEASURED: corpus, `tests/tables.rs`) |
| DS, ch. 12 and 13 | `DS_WRITE_SRC2_B32/B64` = 140/204 | 141/205 | LLVM/ACO numbers |
| VOP3, ch. 13 | No VOP3 forms for the CI additions in VOP1 (`V_TRUNC/CEIL/RNDNE/FLOOR_F64`, `V_LOG/EXP_LEGACY_F32`) | VOP1 + 384 | added |
| VOP3b, ch. 13 | `V_MAD_U64_U32`/`V_MAD_I64_I32` not on the VOP3b list, although the description says `{vcc_out,D.u64}` | VOP3b layout | VOP3b |
| VOPC, ch. 12 and 13 | Integer comparisons `LG`, `TRU` | LLVM: `ne`, `t` (unemups4 also `ne`) | guide name in the table, LLVM spelling in the disassembler |
| Codes 104/105 | "reserved" | LLVM: `flat_scratch_lo/hi` | as LLVM |
| MUBUF, ch. 13 | `OP` field described as `[15:8]` | `[24:18]` (LLVM, ACO, unemups4) | `[24:18]` (typo in the guide) |
| DS 24 in the PDF text | `DS_GWS_SEMA_RELEASE_ALLGDS` | `ds_gws_sema_release_all` | extraction artifact, fixed in the generator |

Left unchanged (MEASURED):

- LLVM does not accept 4 opcodes from the guide:
  - VOP3 `v_readlane_b32` (257), `v_writelane_b32` (258), `v_readfirstlane_b32` (386): LLVM has
    these instructions only as VOP1/VOP2 ("e64 variant of this instruction is not supported");
  - `ds_condxchg32_rtn_b128` (253).
- ACO has 3 entries we do not have:
  - `s_mov_fed_b32` (SOP1 53; neither the guide nor LLVM has it for GFX7);
  - VOP3 288/289 (`v_madmk/madak_f32`): ACO numbers every VOP2 mechanically, and these have no
    VOP3 form.

### Coverage

| Format | Opcodes (guide + corrections) | Accepted by LLVM | In ACO GFX7 | Instructions in the LLVM corpus |
|---|---|---|---|---|
| SOP2 | 43 | 43 | 43 | 1535 |
| SOPK | 20 | 20 | 20 | 66 |
| SOP1 | 48 | 48 | 49 | 965 |
| SOPC | 17 | 17 | 17 | 521 |
| SOPP | 26 | 26 | 26 | 144 |
| SMRD | 13 | 13 | 13 | 85 |
| VOP2 | 50 | 50 | 41 | 534 |
| VOP1 | 65 | 65 | 65 | 650 |
| VOPC | 196 | 196 | 132 | 1862 |
| VOP3 | 365 | 362 | 303 | 7785 |
| VINTRP | 3 | 3 | 3 | 15 |
| DS | 140 | 139 | 140 | 2639 |
| MUBUF | 56 | 56 | 56 | 974 |
| MTBUF | 8 | 8 | 8 | 144 |
| MIMG | 92 | 92 | 92 | 2448 |
| EXP | 1 | 1 | 1 | 104 |
| FLAT | 46 | 46 | 46 | 253 |
| **Total** | **1189** | **1185** | 1055 | **20 724** |

Every corpus instruction decodes with LLVM's length. 20 721 disassemble exactly to
LLVM's text. The remaining 3 are `ds_swizzle_b32` with offset 0x7fff: the AND, OR and XOR masks are all
set and no `swizzle(BITMASK_PERM, ...)` string can express this. LLVM writes `"00000"`, which when
reassembled gives offset 0 (MEASURED). We print the raw offset.

ACO knows fewer VOPC and VOP2 opcodes, because it does not define the `v_cmps*` families or some VOP2
operations, and it counts only the instructions it generates. VOP3 in ACO counts mechanical forms.

### Disassembler conventions (MEASURED on the corpus)

- **Register widths are not encoded.** They follow from the instruction name (`widths::alu`,
  `widths::mem_data`) and are checked on every corpus instruction.
- **MIMG address.** The number of address dwords is not encoded: the hardware takes it from the instruction and
  state. We print it according to the `mimg_addr_dwords` convention: two coordinates, +1 for `da`, `mip`,
  `o`, `b`, `c`, `l`, `cl`, +4 for `d`/`cd`. LLVM accepts 1–12. The corpus generator uses the
  same convention, so this one detail is not verified by LLVM.
- **Where the LLVM text comes from.** LLVM prints some immediates as written: the SOPP jump offsets
  and `s_endpgm`. The generator writes them in our spelling: signed jumps, the rest as LLVM prints them
  (decimal up to 64, hexadecimal above).
- **`s_waitcnt`.** Bits outside the three counters are skipped, as in LLVM and in the hardware.

## API

- `decode(&[u32]) -> Result<Instruction, DecodeError>`.
- `decode_all(&[u32]) -> Result<Vec<(usize, Instruction)>, (usize, DecodeError)>`.
- `Instruction { format, op, body, dwords }` with `name()`; `Body` per format with the guide's fields.
- `Operand` (SGPR, VGPR, named registers, `Int`, `Float`, `Literal`, `Vccz`/`Execz`/`Scc`,
  `LdsDirect`).
- `opcodes::{SOP2, …, FLAT, VOP3B}` and `Format::name(op)`.
- `disasm(&Instruction) -> String`, `disasm::llvm_name`, `disasm::mimg_addr_dwords`.

## Tests (MEASURED)

`cargo test`: 20 tests and 1 ignored. `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check` and `cargo doc` are clean. The generators produce identical bytes on a rerun (`cmp`).

- `tests/llvm_corpus.rs`: 20 724 LLVM encodings; result per format.
- `tests/tables.rs`:
  - LLVM rejects exactly 4 opcodes;
  - 1052 ACO numbers match, with an explicit list of aliases and 3 exceptions.
- `tests/errors.rs`:
  - every named error;
  - 400 000 pseudo-random streams without a panic, with the length within bounds and non-empty text.
- `tests/from_unemups4.rs` (14).
- `src/operand.rs` (1).
- `tests/shaders.rs` (`#[ignore]`):
  - run: `UNEMUPS4=… cargo test --test shaders -- --ignored`;
  - a wrong path or a missing variable makes the test fail.

Reproduction:

- tables: `CI_ISA_PDF=… python3 -I gen/isa_tables.py` (requires poppler `pdftotext` from Homebrew and
  `rustfmt`);
- corpus: `LLVM_MC=/opt/homebrew/opt/llvm@21/bin/llvm-mc python3 -I oracle/llvm_corpus.py`
  (about 1 s);
- ACO: `MESA=~/src/orbis-ports/mesa-ps4 python3 -I oracle/aco_check.py`.

## Open

- **Game shaders:** none locally. Step on the Legion: dump the VS/PS code from the addresses in
  `SPI_SHADER_PGM_*` (opgpu-drawstate) from a running game and pass it through `decode_all`.
- **A second disassembler oracle** (CLRX, GPL, used only as a tool outside the repository) would confirm the
  MIMG addresses and SOPP conventions that LLVM does not check.
- **`s_mov_fed_b32`** (ACO: GFX7 0x35): absent from the guide and from LLVM. To be checked on the console.
- **VOP3 forms of `v_readlane`/`v_writelane`/`v_readfirstlane`:** the guide lists them, LLVM does not.
  To be checked whether the hardware accepts them.
