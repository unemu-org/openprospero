# Port from unemups4: shader start inputs from `PGM_RSRC1/2` (`graphics/drawstate`, module `launch`)

Fragment 8-0 of the GPU runtime port (`op-bmr.32`; design: `docs/research/port-gcn-spirv-design.md`, open question O-7 in chapter 09). Date: 2026-10-18. Branch `port/rsrc2` from `3853c5d`. Module `launch` in crate `opgpu-drawstate` (Rust, BSD-2-Clause, no new dependencies, no `unsafe`).

Labels:

- **MEASURED**: run here (tests, LLVM 21.1.8, captures from unemups4);
- **READ**: read in the primary source;
- **ASSUMED**: conclusion without measurement.

## Result in brief

**Module: 727 lines (`src/launch.rs`, 515 without comments and blank lines), 13 findings of the unemups4 review (9 fixed, 1 changed, 2 removed, 1 open) and 11 fixes after the coordinator's review (section "Coordinator review").**

**Oracles (MEASURED):**

| Oracle | Result |
|---|---|
| LLVM 21.1.8 `-mcpu=gfx701`: 224 compute kernels (`amdgcn-amd-amdhsa`), 72 pixel shaders and 16 pixel shaders with scratch (`amdgcn--amdpal`), `tests/data/launch_llvm.txt` | 312/312 programs. Kernels: the full list of SGPR/VGPR equals the list from the `.amdhsa_*` directives of LLVM, group dimensions from `reqd_work_group_size`, allocation from `SGPRBlocks`/`VGPRBlocks`. 1 060/1 060 values marked with the marker in the register from which LLVM reads them |
| Words built by the Mesa macros `S_xxx_` (`fbae286fd75`) as in radeonsi/radv, `tests/data/mesa_fields.txt` | 7/7 new words; positions of fields of the 6 new registers match `amdgfxregs.h` (142 registers in the `mesa` test). This checks the **encoding**, not the register map: the Mesa macros and our fields come from the same `gfx7.json` |
| Captures (`tests/captures.rs`, `#[ignore]`, `UNEMUPS4`) | Celeste: 4 912/4 912 VS and PS starts decoded. LN: every PS start decoded; VS decoded 30 476/33 134 (`ln`) and 35 283/35 739 (`ln-rings`), in total 65 759/68 873. The rest (2 658 and 456) are GS copy shaders (`CopyShader`). In 27 800 and 33 015 decoded starts of `v2` there is `PrimitiveIdOrInstanceStep1` in `Launch::ambiguous`, because LN never writes `VGT_PRIMITIVEID_EN` |

Mutations (MEASURED): moving the scratch offset before the group IDs in `compute` fails the LLVM test and the Mesa word test; moving scratch before the primitive mask in `pixel` fails the LLVM test (PSS).

## What is in the module

- **`launch::compute(rsrc1, rsrc2, num_thread)`**, **`launch::vertex(rsrc1, rsrc2, Option<primitiveid_en>)`**, **`launch::pixel(rsrc1, rsrc2, ena, addr)`** → `Launch` or `LaunchError`.
- **`DrawState::launch(stage)`**: the same from the draw registers. A register that the start needs and that is not in the shadow (`DrawState::missing`) gives `LaunchError::Missing`, not zero. Exception: lack of `VGT_PRIMITIVEID_EN` does not reject the start, it only makes `v2` of the input ambiguous (`Launch::ambiguous`). The recompiler rejects only a shader that reads `v2`.
- **`Launch`:**
  - `user_sgprs`: `s0..s{n-1}` are user data;
  - `sgprs`: system values in register order (`WorkgroupId(X/Y/Z)`, `TgSize`, `ScratchWaveOffset`, `PrimMask`, `StreamoutConfig`, `StreamoutWriteIndex`, `StreamoutOffset(n)`);
  - `vgprs`: from `v0` (`ThreadId(X/Y/Z)`, `VertexId`, `InstanceIdStepRate0`, `PrimitiveId`, `InstanceIdStepRate1`, `PrimitiveIdOrInstanceStep1`, `InstanceId`, `Ps{input, component}`, `PsUnwritten{…}`);
  - `rsrc1`: VGPR allocation (`(VGPRS+1)·4`) and SGPR allocation (`(SGPRS+1)·8`), `FLOAT_MODE`, `DX10_CLAMP`, `IEEE_MODE`;
  - `group`: group dimensions and LDS bytes (compute).
  - `sgprs_outside_allocation()`, `vgprs_outside_allocation()`: system values outside the allocation (below);
  - `ambiguous`: VGPRs whose meaning depends on an unwritten register (`vgpr`, `input`, `missing`).
- **Named errors:** `UserSgprs` (> 16), `TidigCompCnt` (= 3), `NoThreads`, `PartialThreads`, `Lds` (> 64 KiB), `StreamoutBase` (`SO_BASEn_EN` without `SO_EN`), `PsInputEna` (ENA outside ADDR), `PsInputReserved` (ENA/ADDR bits above 16 groups), `Stage` (LS/HS/ES/GS), `DomainShader` (`VS_EN = VS_STAGE_DS`), `CopyShader` (`VS_EN = VS_STAGE_COPY_SHADER`), `OffchipLds` (`OC_LDS_EN` on VS), `Inactive`, `Missing`; `reason()` for counting.
- **`Missing::UserData`** (in `state.rs`): `USER_SGPR` > 16 is an entry in `missing` instead of a silent truncation.
- **Registers added to the generator** (`gen/gen_regs.py`, Mesa `gfx7.json`): `COMPUTE_PGM_RSRC1/2`, `COMPUTE_NUM_THREAD_X/Y/Z`, `VGT_PRIMITIVEID_EN`. `ShaderIo` has a new field `primitive_id_en`, required only when VS loads `v2`.

## Register order and its sources

Field positions are in `gfx7.json`. **The order** of system values is given by no register description. The column "Sources" says what has an independent oracle (MEASURED) and what only Mesa (ASSUMED).

| Stage | SGPR after user data | VGPR from `v0` | Sources |
|---|---|---|---|
| CS | `TGID_X`, `TGID_Y`, `TGID_Z` (each only with `TGID_*_EN`), `TG_SIZE` (`TG_SIZE_EN`), scratch wave offset (`SCRATCH_EN`) | thread IDs x, y, z: `TIDIG_COMP_CNT + 1` of them, one VGPR each (GFX7 does not pack) | READ: radeonsi `si_shader_args.c` (`MESA_SHADER_COMPUTE`, branch `gfx_level < GFX12`), `si_compute.c` (the same predicates in `COMPUTE_PGM_RSRC2`). MEASURED: LLVM `amdhsa` (group IDs y/z, scratch, thread IDs). ASSUMED (radeonsi only): place of `TG_SIZE`, `TGID_X_EN` = 0 |
| VS | streamout config and write index (`SO_EN`), offset of buffer `n` for each `SO_BASEn_EN`, scratch offset | `VertexID`, `InstanceID / StepRate0`, `PrimID` or `InstanceID / StepRate1` (when `VGT_PRIMITIVEID_EN.PRIMITIVEID_EN` = 0), `InstanceID`: `VGPR_COMP_CNT + 1` of them | **ASSUMED** (no independent oracle; LLVM `amdpal` does neither streamout nor write `VGPR_COMP_CNT`). READ: radeonsi `declare_streamout_params`, `declare_vs_input_vgprs` (branch GFX6–9, not LS); radv `radv_shader.c` 2437–2449 (comment "VGPR0-3: (VertexID, InstanceID / StepRate0, PrimID, InstanceID). If PrimID is disabled. InstanceID / StepRate1 is loaded instead") |
| PS | primitive mask (always), scratch offset | groups from `SPI_PS_INPUT_ADDR` in bit order, 2/2/2/3/2/2/2 and 1 VGPR each; `SPI_PS_INPUT_ENA` says which of the allocated SPIs write | READ: radeonsi (`SI_PARAM_PRIM_MASK`, VGPR argument order), `ac_compact_ps_vgpr_args` (layout by ADDR); `PsUnwritten`: radv `nir/radv_nir_lower_opt_fs_frag_pos.c` ("SPI_PS_INPUT_ENA is used to disable VGPR initialization … while SPI_PS_INPUT_ADDR keeps them at the same VGPR locations"), radeonsi `si_shader.c` (assertion ENA ⊆ ADDR). MEASURED: LLVM `amdpal` (input positions; scratch offset right after the SGPR arguments, 16 programs). ASSUMED: primitive mask as the last of these arguments (radeonsi convention; LLVM does not know which argument is the mask) |

What the oracles do not cover (MEASURED on the LLVM corpus):

- LLVM always enables `TGID_X` (the attribute `amdgpu-no-workgroup-id-x` does not work for `amdhsa`), so `TGID_X_EN = 0` is checked only by the Mesa words.
- LLVM does not produce `TG_SIZE_EN`. Its place (after group IDs, before scratch) is given by radeonsi and by the Tempest program with the bit set, described in unemups4 (`recompile.rs` 236–252, READ; I did not run the program).
- VS: LLVM `amdpal` does not write `VGPR_COMP_CNT`, so the VS layout has only radeonsi and radv. On LN captures (MEASURED) `VGPR_COMP_CNT = 3` applies to 84% (`ln`) and 92% (`ln-rings`) of VS starts, in Celeste to none.
- `TIDIG_COMP_CNT` 0, 1, 2 is covered by LLVM through `reqd_work_group_size` 64×1×1, 8×8×1 and 4×4×4 (32, 64 and 128 kernels). Each kernel now has a group size, and the test compares it with `group.threads`.
- For PS the full list of VGPRs is the ADDR groups with Mesa sizes, that is the rule of the decoder alone; only the positions of marked components are independent.

### System values outside the allocation (MEASURED)

LLVM counts into `PGM_RSRC1.SGPRS` only the registers the program uses (`TotalNumSgprs`, which LLVM prints itself, fits in the allocation). In 8 of 224 kernels an enabled but unread system value lies beyond the allocation: 8 user SGPRs and `TGID_X` in `s8` with an allocation of 8. Rejecting such a start would reject correct programs. Therefore `Launch` gives these values (`sgprs_outside_allocation`), and the decision is taken by the consumer: the recompiler rejects a program that reads such a register.

## Origin and licence

- **Code of unemups4 reviewed** (`677473512722`, READ):
  - `crates/gcn/src/recompile.rs` 146–306 (`ComputeLaunch`, `LDS_GRANULARITY_BYTES`), 308–413 (`GfxLaunch`), 3739–3808 (`check_compute_launch`, context);
  - `crates/gnm/src/state.rs` 940–1000 (`cs_ref_from_regs`), 800–830 (ancillary PS);
  - `crates/gnm/src/exec.rs` 5066–5110 (`ps_ancillary_vgpr`);
  - `crates/gnm/src/pm4/opcodes.rs` 457–470 (`pgm_rsrc`);
  - `crates/gcn/src/interp.rs` 131–200, 727–800 (`LaunchAbi`, `init_launch`, context: port 7 moved this to the SPI layer).
- **What carried over:**
  - the order of CS (user data, group IDs, `TG_SIZE`);
  - the LDS unit of 512 B;
  - allocation `(VGPRS+1)·4`, `(SGPRS+1)·8`;
  - the order of PS input groups for ancillary, generalized to all 16.
- **Licence:** port to BSD-2-Clause by the owner. Field positions come from Mesa `gfx7.json` (MIT, AMD notice in `src/regs.rs`, as in port 3). From Mesa and LLVM there is no code, only facts (order, sizes).
- **Oracles and data:**
  - `oracle/launch_corpus.py` compiles IR through `llc`, assembles with `llvm-mc` and reads the kernel descriptor (bytes 48 and 52) or the PAL metadata;
  - the register of each value is indicated by a marker: multiplication by a constant, unique in the program; only forms with this marker are searched and each must occur exactly once;
  - the scratch offset is a register added to the base of the private buffer, traced backwards through `s_mov_b32` copies;
  - the `.amdhsa_*` directives (what LLVM enabled) and the comments `SGPRBlocks`/`VGPRBlocks`/`NumSgprs`/`NumVgprs` (what it allocated) go into the corpus together with the words;
  - regeneration gives identical bytes (MEASURED, `cmp`).

## Review log

| # | Place in unemups4 | Finding | Action |
|---|---|---|---|
| 1 | `recompile.rs` `ComputeLaunch::from_rsrc2` | Field positions written by hand (`>> 1 & 0x1F`, `1 << 7`, `>> 11 & 3`, `>> 15 & 0x1FF`). Consistent with `gfx7.json`, but a second copy of the fact | **fixed**: fields from the generated `regs` (`compute_pgm_rsrc2`) |
| 2 | `state.rs` `cs_ref_from_regs` | To `from_rsrc2` the raw `COMPUTE_NUM_THREAD_*` goes, together with `NUM_THREAD_PARTIAL` [31:16]. An unwritten register is `unwrap_or(0)`, and a dimension 0 is not checked | **fixed**: `NUM_THREAD_FULL`; `PartialThreads`, `NoThreads` |
| 3 | `recompile.rs` `user_sgpr_count`, `tgid_sgprs` (`saturating_add`) | `USER_SGPR` up to 31 (a 5-bit field), though GFX7 has 16 user data registers; saturation instead of an error | **fixed**: `UserSgprs` for > 16 |
| 4 | `recompile.rs` `tidig_vgprs` | `TIDIG_COMP_CNT = 3` gives `v3` as component 3, which does not exist | **fixed**: `TidigCompCnt` |
| 5 | `recompile.rs` `ComputeLaunch` | `scratch_en` is decoded, but there is no place for the scratch offset SGPR | **fixed**: `ScratchWaveOffset` after `TG_SIZE` (MEASURED LLVM) |
| 6 | `recompile.rs` `MAX_LDS_BYTES` = 16 384, `check_compute_launch` | The Vulkan limit (minimum of `maxComputeSharedMemorySize`) checked while decoding the start | **changed**: decoding rejects only > 64 KiB (the GFX7 limit, Mesa `ac_gpu_info.c`); the host limit belongs to the executor |
| 7 | `recompile.rs` `GfxLaunch::from_rsrc2` | VS and PS have only `USER_SGPR`. Primitive mask, streamout, scratch and VGPR layout missing; the recompiler and the interpreter assume VS `v0` = vertex index, PS `v0`/`v1` = barycentrics | **fixed**: full layout of VS and PS |
| 8 | `recompile.rs` `GfxLaunch::from_rsrc2`, `GfxLaunch::es` | No calls in the whole of unemups4 (dead code) | **removed** |
| 9 | `interp.rs` `LaunchAbi::Vertex` | `v1` = 0 instead of the instance ID ("would silently see instance 0") | **fixed**: `v1`–`v3` named according to `VGPR_COMP_CNT` and `VGT_PRIMITIVEID_EN` |
| 10 | `state.rs` 820–826 (`SPI_PS_INPUT_ADDR` `unwrap_or(0)`) | An unwritten PS input register read as "no ancillary" | **fixed**: `DrawState::launch` gives `Missing` for a missing ENA, ADDR, `VGT_PRIMITIVEID_EN` and `PGM_RSRC1/2` |
| 11 | `exec.rs` `ps_ancillary_vgpr` | The layout computed only from ADDR. ENA, which says what SPI writes, is omitted; ENA outside ADDR is not detected | **fixed**: `PsUnwritten` for allocated groups without a write, `PsInputEna` |
| 12 | `interp.rs` `PixelLaunch` (`bary_i` → `v0`, `bary_j` → `v1`) | Barycentrics always in `v0`/`v1`, regardless of ADDR. MEASURED on LN: 11 different VGPR layouts in the PS of the `ln` capture, including `LinearCenter` + `Ancillary` and `PerspCenter` + `Pos*` + `FrontFace` | **removed** (the interpreter gets `Wave`; `Launch` gives the layout) |
| 13 | `recompile.rs` `tg_size_sgpr` (comment) | Content of the `TG_SIZE` word: Mesa unpacks [5:0] and [11:6] only when `ORDERED_APPEND` = 0 in `DISPATCH_INITIATOR` | **open**: `Launch` names only the place (`TgSize`) |

Count: 13. Fixed: 1–5, 7, 9–11 (9). Changed: 6. Removed: 8, 12. Open: 13.

There are no games in the reviewed code apart from comments: LN witnesses in `ComputeLaunch` (the histogram kernel) and Tempest. There is no game-dependent rule.

## Coordinator review (2026-10-18)

| # | Place | Finding | Action |
|---|---|---|---|
| K1 | `launch.rs` `DrawState::launch` | `VS_EN = VS_STAGE_COPY_SHADER` accepted as an ordinary VS | **fixed**: `CopyShader` (`98aae3b`) |
| K2 | `launch.rs` `vertex` | `OC_LDS_EN` on VS ignored | **fixed**: `OffchipLds` (`95ddece`) |
| K3 | `launch.rs` `pixel` | ENA/ADDR bits above 16 groups ignored | **fixed**: `PsInputReserved` (`0b27f4e`) |
| K4 | `launch.rs` `DrawState::launch` | Missing `VGT_PRIMITIVEID_EN` rejected the whole VS start with `v2` | **fixed**: `v2` = `PrimitiveIdOrInstanceStep1` in `Launch::ambiguous`, without guessing the value after `CLEAR_STATE`; note in `op-bmr.13` (`0fee4b3`) |
| K5 | `state.rs` (port 3) | `user_data` silently truncated to 16 words | **fixed**: `Missing::UserData`, test `user_sgpr_beyond_the_user_data_registers` (`e5ba2f1`) |
| K6 | `tests/launch.rs` `llvm_programs` | Only marked values checked; `outside` only printed | **fixed**: full list of `user_sgprs`/`sgprs`/`vgprs` from the LLVM directives, allocation from the LLVM blocks, assertion of 8 outside the allocation (`91d7f47`) |
| K7 | `tests/launch.rs` | Group dimensions fixed (64, 1, 1), not checked | **fixed**: from `reqd_work_group_size` of the corpus, assertion `group.threads` (`41ebb41`, `91d7f47`) |
| K8 | `launch_corpus.py` | The expression for thread IDs had a variant without a marker | **fixed**: only forms with the marker, exactly one hit (`41ebb41`) |
| K9 | order of PS and VS | No independent oracle | **fixed**: 16 PS with scratch (offset right after SGPR arguments, MEASURED); the place of the primitive mask and the whole VS layout marked ASSUMED here, in the test header and in the module documentation (`41ebb41`, `91d7f47`, `44d7abe`) |
| K10 | header of `tests/launch.rs` | Did not say that the Mesa words check encoding, not the map | **fixed** (`91d7f47`) |
| K11 | `PsUnwritten` | No source | **fixed**: radv `radv_nir_lower_opt_fs_frag_pos.c`, radeonsi `si_shader.c` (`44d7abe`) |

## Tests (MEASURED)

`cargo test`: 45 tests and 2 ignored. `cargo clippy --all-targets -- -D warnings`, `cargo fmt
--check` and `cargo doc` (`-D warnings`) are clean. `opgpu-surface` (depends on `opgpu-drawstate`): tests and clippy clean.

- `tests/launch.rs`:
  - Mesa words for CS, VS and PS;
  - named errors;
  - 312 LLVM programs (CS, PS, PSS).
- `tests/from_unemups4.rs`:
  - `draw_state_launch`: `DrawState::launch` on the fixture, ambiguous `v2` without `VGT_PRIMITIVEID_EN`, `Missing` for an unwritten `SPI_PS_INPUT_ENA`, `DomainShader`, `CopyShader`, `Inactive`;
  - `user_sgpr_beyond_the_user_data_registers`: `Missing::UserData`.
- `tests/mesa.rs`: 142 registers, 35 `CASE` words.
- `tests/captures.rs` (`#[ignore]`): inventory of start layouts for each draw.
  - Celeste: 5 layouts, no errors.
  - LN: 28 layouts per capture; the only error is `CopyShader` for VS.

Reproduction:

- `LLVM=/opt/homebrew/opt/llvm@21/bin python3 -I oracle/launch_corpus.py` (about 10 s);
- `MESA=~/src/orbis-ports/mesa-ps4 MESA_BUILD=build-orbis oracle/build.sh`;
- `UNEMUPS4=~/src/unemu-org/unemups4 cargo test --release --test captures -- --ignored --nocapture`.

## Open

1. **Value of `VGT_PRIMITIVEID_EN` after `CLEAR_STATE`.** LN does not write it, so `v2` of its VS is unknown: `PrimID` or `InstanceID / StepRate1` (now `Launch::ambiguous`). The Mesa shadow table for GFX9 has 0 (READ, `ac_shadowed_regs.c`), but for GFX7 this is not proof. Settled by the state image after `CLEAR_STATE` from PS4 (`op-bmr.13`, note added).
2. **`VGT_INSTANCE_STEP_RATE_0/1`:** `v1` and `v2` of VS are the instance ID divided by the step. Step registers are not decoded here. Behaviour at step 0 (Mesa value in the GFX9 shadow table) to be checked on the console.
3. **Content of `TG_SIZE`** (finding 13) and its place without LLVM: a dump on the console of a kernel with `TG_SIZE_EN`.
4. **LS, HS, ES, GS, VS as domain shader or GS copy shader, `OC_LDS_EN`:** a named error, until port 8 needs these stages (ES/GS postponed in the project).
5. **`SPI_PS_INPUT_ENA` without any PERSP/LINEAR group:** the hardware requires at least one (ASSUMED, knowledge of Mesa, not read in this session). It is not checked here.
