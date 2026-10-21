# Port from unemups4: GCN to SPIR-V recompiler design (`graphics/gcn-spirv`)

Eighth fragment of the GPU runtime port (`op-bmr.7`, ADR-008; lowering of the region tree: `op-bmr.23`). This is a design note, the port code is not here yet. It contains the map of `recompile.rs`, the split into modules and subfragments, and one measurement: what MoltenVK gives on this Mac for a 64-lane wave. Date: 2026-10-18. Branch `port/gcn-spirv-design` from `cedeef8`.

Labels:

- **MEASURED**: run here (Vulkan probe, counting over corpora, `vulkaninfo`);
- **READ**: read in the primary source;
- **ASSUMED**: conclusion or hypothesis without measurement.

## Summary

- **`recompile.rs` (unemups4 `6774735`, 16 982 lines) has 15 responsibilities and tests.** One third of the lines (5 486) are comments, often with task numbers and witnesses from games. It also pulls in another 4 717 lines from other files (`desc_array`, `cube_idiom`, `div_idiom`, `esgs_ring`, `gsvs_ring`, `uop`, `sendmsg`) and 16 127 lines of tests (`tests/recompile.rs`, `differential.rs`, `spirv_eval`).
- **Proposed crate `opgpu-gcn-spirv`: 20 modules of 200–1 300 lines each, about 12 thousand in total.** Dependencies: `opgpu-gcn`, `opgpu-drawstate`, `rspirv`.
  - Input: `cfg::Program` and `cfg::Structure`. No second CFG and no second structurization is built.
  - The host ABI (bindings, push constants, stage inputs, export) sits behind one trait `HostAbi`. The production implementation is written by the executor (fragment 9), the test one by the harness.
- **Six subfragments (8a–8f).** Each has its own oracle: `spirv-val` on every module and a differential test against `gcn::interp` on cases from `tests/data/interp_cases.txt`. Coverage after 8f (MEASURED, count by instruction family):
  - 200 of 203 unemups4 programs;
  - 159 of 159 LLVM programs;
  - 264 of 275 cases. The remaining 11 are wave-wide operations that give a named error.
- **Wave 64 on M5 Pro with MoltenVK 1.4.2 (MEASURED):**
  - subgroupSize = 32, min 4, max 32;
  - `requiredSubgroupSizeStages` is empty;
  - subgroups work only in fragment, compute and tess control, **there are none in vertex at all**;
  - **64 cannot be required.** Worse: a pipeline with `requiredSubgroupSize = 64` is created with `VK_SUCCESS` and silently runs with subgroup 32.
- **Recommendation for wave 64:**
  - the one-invocation model (as in unemups4);
  - named errors for cross-lane operations;
  - operations on quads of lanes through quad operations in SPIR-V;
  - emulation of 64 lanes (a pair of subgroups of 32 plus workgroup memory) only in compute, and only when a game shader needs it. Both corpora contain no cross-lane operation except `s_wqm_b64 exec, exec` in 3 PS.
- **Differential harness:** a small compute runner on `ash` (no window), not a port of the SPIR-V evaluator to the CPU.

## 1. Map of `recompile.rs`

Source: `~/src/unemu-org/unemups4/crates/gcn/src/recompile.rs` @ `677473512722` (READ). Line ranges are approximate to function boundaries.

### Model the file rests on

- **One invocation = one lane.**
  - Each touched register is two `Function` variables, `u32` and `f32`. A write stores both through `OpBitcast` (6382–6474).
  - No SSA and no `OpPhi`; values flow through load and store.
  - All variables are initialized to zero (task-134: RADV crashed on uninitialized reads).
- **EXEC, VCC and SGPR pairs used as masks are one `bool` per lane** (`PredKey`, 4558).
  - EXEC is statically `true` until someone writes it.
  - A VGPR write with dynamic EXEC is `OpSelect(exec, new, old)` (6483).
  - Reading a mask as a 32/64-bit value is rejected (`reject_mask_value_read`, 6810).
- **No subgroup operations.** Only `Capability::Shader` is declared (4947), because unemups4's "decision-3" forbade them. `v_readlane`, `v_writelane`, `v_mbcnt`, `ds_swizzle` do not even exist as names in the unemups4 decoder.
- **Control flow:** `cfg::build_cfg` → `cfg::fold_exec_rooted_scc` → `cfg::structurize` from unemups4 (5428–5434, 5791).
  - Branches `s_cbranch_vcc*` and `s_cbranch_exec*` are per lane, without a uniformity check (5830–5838).
  - SCC branches pass only when SCC is uniform (`require_uniform_scc`, 9121).

### Responsibilities

| # | Responsibility | Lines (main ranges) | ≈ lines |
|---|---|---|---|
| 1 | Public API and orchestration: `recompile*` (seven entry points, of which `recompile_full` has 9 parameters), `emit` (order of passes), `emit_inst` (split by encoding), `finish` (shape refusals, lifting variables to the entry block, assembly) | 1–92, 1382–1483, 2748–3031, 5362–5764, 6196–6304 | 1 100 |
| 2 | Launch ABI (SPI/VGT): `ComputeLaunch` with `COMPUTE_PGM_RSRC2` (where TGID, TG_SIZE, TIDIG land), `GfxLaunch` (ES/GS ring sizes, topology), feasibility checks | 94–433, 2864–2943, 3739–4076 | 800 |
| 3 | Host ABI: constants of binding numbers (set 0, bindings 0–144, disjointness checked by `SET0_LAYOUT`), push constant layout (128 B: VS 0–79, PS 80–127, CS 64 B of stream groups + 64 B user data, GS byte 124), `IoLayout`/`IoVar`/`*Binding`, SSBO/image/sampler declarations, user data window | 684–1380, 1704–2459, 10076–10142, 13852–14166, 15149–15616 | 2 700 |
| 4 | Preliminary analyses: kind of SGPR definition (mask or value, `sgpr_def_of`), VCC as a constant (`shader_reads_vcc_value`), origin of descriptors (`index_program_defs`, `descriptor_source_at`), VGPR uniformity in the workgroup for `v_readfirstlane` (705 lines, builds its own CFG a second time), user SGPR reads | 3033–3737, 3810–4070, 4580–4742, 5132–5360 | 1 500 |
| 5 | Idiom recognition: division (`div_scale`/`fmas`/`fixup` → `OpFDiv`), cube (`v_cube*` → direction), descriptor arrays (bindless, `OpSwitch` on the element), constant pool through `s_getpc` (V# assembled at compile time from image bytes through `ps4_core::BoundedRead`) | 7150–7203, 7957–7984, 8712–8818, 10179–10594, 11503–11921 (+2 022 in `div_idiom`, `cube_idiom`, `desc_array`) | 1 150 |
| 6 | Register and operand model: `Recompiler` state (about 80 fields), slots, loading and storing, materialization of start values (vertex index, group ID) on read and their "spill" before the first write, operand evaluation | 4078–4546, 6306–6981, 7348–7372 | 1 150 |
| 7 | Lane masks and predicates: 64-bit SALU operation algebra on `bool`, saveexec, CMPX, tracking of divergence (used only for SCC) | 7205–7346, 9021–9368 | 500 |
| 8 | Control-flow emission from the region tree: `If` with a synthetic merge block, `Loop` with a synthetic header, the "static EXEC" path, a separate linear path for one block (kept "byte-stable for goldens") | 1485–1702, 5766–6194 | 650 |
| 9 | SALU lowering: SOPK (only `s_movk_i32`), SOP1, SOP2, SOPC, `s_getpc` | 6983–7148, 9505–9884 | 550 |
| 10 | VALU lowering: VOP1, VOP2, VOP3, VOPC, shared f32 algebra (`uop::AluBuilder`) | 7374–9019, 9370–9503, 9886–9925, 15619–15694 | 1 900 |
| 11 | Scalar memory and buffers: `s_load` (emits nothing: the executor reads the descriptor), `s_buffer_load`, MUBUF/MTBUF (pull with V# fields from push constants, fold from the pool), format conversion, stores | 9927–10074, 10144–10177, 10596–11501, 11923–12368 | 1 900 |
| 12 | Images: sample/gather/`_C`/`_O`/`_L`/`_LZ`, `image_load`, `image_store` | 12427–13177, 13653–13850 | 950 |
| 13 | LDS and barriers: `Workgroup` array `uint[]`, bound `min(M0, LDS_SIZE)`, 10 DS opcodes, barriers moved to the region boundary when there are several waves | 13179–13651 | 470 |
| 14 | Interpolation, export and VS/PS stage I/O: `SPI_PS_INPUT_CNTL` map, `PA_CL_VS_OUT_CNTL`, `exp pos/param/mrt/mrtz`, `v_interp_*` as a plain read of a `Location` (no M0 and no plane equations), a layer passed VS→PS through `Location 15` | 435–682, 12370–12425, 14168–14422, 14787–15147 | 1 050 |
| 15 | ES/GS stages as compute: ESGS/GSVS rings, GS start arguments, `s_sendmsg` emit/cut, counting GS outputs through the region tree | 1542–1624, 10917–11207 (part), 14457–14785 (+2 346 in `esgs_ring`, `gsvs_ring`, `sendmsg`) | 650 |
| — | Tests in the file | 2461–2746, 15696–16982 | 1 580 |

**Observations from the map:**

- **Responsibility boundaries cross in one type.**
  - `Recompiler` holds at once the SPIR-V state, registers, masks, idioms, host ABI and stage state.
  - Almost every lowering function knows the binding numbers or the push constant fields: for example `emit_mubuf` reads `stride`, `dst_sel` and the format from push constants.
  - That is why the host ABI cannot be swapped today without touching the lowering. This is the main reason for the split.
- **HS and LS do not exist** (`ShaderStage` has VS/PS/CS/ES/GS).
- **Outdated documentation:**
  - the module header (1–20) and the comment at 9021–9026 say "straight-line only", while CFG, loops and GS exist;
  - the comments on binding numbers (1708, 2017, 2295) describe the old layout.

## 2. Structure of `graphics/gcn-spirv`

### Rules

1. **Input is `cfg::Program`, `cfg::Structure` and the called subprograms.**
   - There is no second CFG, structurization or `fold_exec_rooted_scc`.
   - The recompiler uses facts from the CFG (`exec::scc_mask_tests`, `exec::scalar_writes`).
   - `Call` pastes the `Program` of the subprogram at the call site; `check_call` must pass.
   - Duplicated tails (`Structure::duplicated`) are emitted simply a second time.
2. **`opgpu-gcn` stays without dependencies** (ADR-010).
   - `rspirv` enters only `opgpu-gcn-spirv`.
   - Descriptors (V#/T#/S#) are decoded by `opgpu-drawstate::descriptor`. The recompiler receives their fields as part of the specialization key, never as the caller's assumptions (unemups4: `VolumeBindings`, `StorageFormats`, default values when absent).
3. **Host ABI behind one trait.**
   - The core never names a binding number, a set or a push constant offset.
   - `HostAbi` has two implementations:
     - the executor (fragment 9): Vulkan, graphics VS/PS and compute;
     - the test harness: compute, where 64 invocations = 1 wave, start state from SSBO and a dump of the final state to SSBO.
4. **Instruction semantics as in `gcn::interp`, case by case.**
   - What the interpreter calls an error (`Unimplemented`, `Unsupported`, `Mode`), the recompiler also calls an error at compile time.
   - Open questions Q-… from `port-gcn-interp.md` apply to both sides.
5. **Buffer memory through an address, as on hardware** (proposal for decision, question O-1).
   - `s_load` of a V# from memory is a plain read.
   - MUBUF/MTBUF compute the address, stride, swizzle and range check from the V# fields at run time, as the interpreter does (8.1.x of the guide).
   - The ABI translates the VA into an access: through the `MAP` table and `bufferDeviceAddress` (MoltenVK has it, MEASURED `vulkaninfo`) or through a buffer that the executor binds for the range of use.
   - As a result, tracking the origin of V# and the V# fields in push constants is not needed. Descriptors computed in the shader also work, which unemups4 rejects or silently takes for `InlineVSharp`.
   - Static origin remains needed only for T# and S#, because sampling requires a real `VkImage` and sampler.

### Public interface (sketch)

```rust
/// Pass 1: facts the executor needs before it can build the key.
pub fn analyze(p: &Program, s: &Structure, subs: &Subroutines, stage: Stage)
    -> Result<Analysis, CompileError>;
// Analysis: inputs (which launch registers are read), image/sampler uses with their source
// (UserSgpr(n) | Pointer { pair, offset } | CodeRelative { offset }), LDS size, exports.

/// Pass 2: SPIR-V for one key (image dims and formats, buffer formats when known statically,
/// MODE from RSRC1, launch layout).
pub fn emit(a: &Analysis, key: &Key, abi: &mut dyn HostAbi) -> Result<Module, CompileError>;

pub trait HostAbi {
    fn begin(&mut self, m: &mut Spv, stage: Stage) -> Result<(), AbiError>;      // entry, execution model
    fn input(&mut self, m: &mut Spv, i: Input) -> Result<Word, AbiError>;       // user/system SGPR, lane VGPR
    fn memory(&mut self, m: &mut Spv, access: &MemAccess) -> Result<Word, AbiError>; // VA -> load/store
    fn image(&mut self, m: &mut Spv, u: &ImageUse) -> Result<ImageHandle, AbiError>;
    fn lds(&mut self, m: &mut Spv, bytes: u32) -> Result<Word, AbiError>;
    fn export(&mut self, m: &mut Spv, e: &Export, live: Word) -> Result<(), AbiError>;
    fn interpolant(&mut self, m: &mut Spv, i: &Interp) -> Result<Word, AbiError>;
    fn end(&mut self, m: &mut Spv, state: &FinalState) -> Result<(), AbiError>; // test ABI dumps registers
}
```

The description of the start input layout (`Input`: which SGPRs are user data, TGID, TG_SIZE, which VGPRs are TIDIG, vertex index, barycentrics) is received by the recompiler ready-made. The SPI layer computes it from `opgpu-drawstate::Shader::rsrc2`, not the recompiler. This is the counterpart of moving `LaunchAbi` out of the interpreter (finding 16 of port 7).

### Modules

Sizes are an estimate (ASSUMED). The port is based on: the size of the corresponding fragments of unemups4 without the comments on task history; the interpreter (3 593 lines for 591 opcodes), because SPIR-V emission is about 2× longer than CPU execution; and removals from section 4.

| Module | Responsibility | Interface | ≈ lines | Source in `recompile.rs` |
|---|---|---|---|---|
| `lib.rs` | `analyze`, `emit`, `Module`, `Stage`, `Key` | public | 250 | 2748–3031, 5362–5513 (order of passes) |
| `error.rs` | `CompileError` with offset and `reason()` for counting, as `CfgError` | public | 200 | 1398–1483 |
| `abi.rs` | trait `HostAbi`, `Input`, `MemAccess`, `ImageUse`, `Export`, `Interp`, `FinalState` | public; the only boundary with the executor | 350 | replaces 684–1380, 1704–2459, 15149–15616 |
| `spv.rs` | thin layer over `rspirv`: types, constants, GLSL.std.450, `Function` variables lifted to the entry block, capabilities on request | `Spv` (internal) | 450 | 61–92, 4078–4089, 6241–6271, 6306–6333, 14424–14455 |
| `analysis.rs` | facts about the program: kind of SGPR definition (mask/value) from `scalar_writes`, reads of start inputs, mask registers read as a value | `Facts` (internal) | 700 | 3810–4070, 4580–4742, 5132–5308 (without V# tracking) |
| `resources.rs` | origin of T#/S# (user SGPR pair + offset, user SGPR, relative to code after `s_getpc`), list of uses for the executor; a descriptor computed in the shader → error | `ImageUse` | 600 | 809–869, 5310–5360, 11209–11244 |
| `regs.rs` | register file: canonical `u32` slot, typed views, M0, start values from `HostAbi::input`, operand evaluation (inline, literal) | `Regs` (internal) | 700 | 6335–6981, 7348–7372 |
| `mask.rs` | EXEC/VCC/SGPR pairs/SCC as a `bool` per lane, b64 algebra, saveexec, CMPX, per-lane branch conditions, list of wave-wide refusals (section 5) | `Masks` (internal) | 600 | 7205–7346, 9021–9368, 6766–6846 |
| `flow.rs` | `Region` → `OpSelectionMerge`/`OpLoopMerge`, `Break`/`Continue`, duplicated tails, pasting `Call`, `s_endpgm` | `emit_region` (internal) | 700 | 1485–1702, 5766–6194 |
| `salu.rs` | SOP1, SOP2, SOPK, SOPC, SOPP (without branches), `s_getpc`, `s_setreg` MODE | internal | 900 | 6983–7203, 9505–9884 |
| `valu/fp.rs` | MODE (denormals, IEEE, DX10_CLAMP), CLAMP, OMOD, modifiers, conversions, NaN, f16 | internal | 600 | 8820–9019 |
| `valu/vop.rs` | VOP1 and VOP2 (including their VOP3 encodings) | internal | 1 300 | 7374–7955, 15619–15694 |
| `valu/vop3.rs` | VOP3-only opcodes: `mad`/`fma`/`bfe`/`bfi`/`alignbit`/`med3`/`sad`/`cube*`/`div_*`/`mul_hi`/`mad_u64` | internal | 1 200 | 7986–8818 |
| `valu/cmp.rs` | VOPC and VOP3 comparisons, `v_cmp_class`, CMPX | internal | 450 | 9370–9503, 9886–9925 |
| `smem.rs` | SMRD: `s_load_*` (memory read through the ABI), `s_buffer_load` with range check | internal | 350 | 9927–10074 |
| `buffer.rs` | MUBUF/MTBUF: address (8.1.5, idxen/offen/swizzle), range check, read and write, `glc`/`slc` | internal | 1 000 | 10596–11501 |
| `format.rs` | dfmt/nfmt/`dst_sel` (tables 8.4, 12.10, 12.11), statically from the key or `OpSwitch` from the V# | internal | 500 | 11947–12368 |
| `image.rs` | MIMG: sample/gather/`_C`/`_O`/`_L`/`_LZ`/load/store, `dmask`, reconstruction of the cube direction in sampling | internal | 1 200 | 12427–13177, 13653–13850 |
| `lds.rs` | DS (bound `min(M0, LDS)`), LDS atomics, `s_barrier`, quad operations (section 5) | internal | 600 | 13179–13651 |
| `io.rs` | EXP and VINTRP through `HostAbi::export`/`interpolant` | internal | 400 | 12370–12425, 14168–14422 |

Total about 12 100 lines. The largest module (`valu/vop.rs`) has 1 300 lines, so each can be read in one sitting. Tests are separate (sections 3 and 6):

- Vulkan harness, about 600 lines;
- test ABI, about 500 lines;
- cases and corpora, about 500 lines.

Where the rest of unemups4 goes:

- **To the executor (fragment 9):**
  - binding numbers and push constants (item 3);
  - declarations of VS/PS inputs and outputs (part of item 14);
  - passing the layer through `Location 15`.
- **To the SPI layer in `opgpu-drawstate`:** decoding `RSRC2` (item 2).
- **Not now:**
  - ES/GS (item 15);
  - idioms (item 5);
  - uniformity analysis (part of item 4).

Reasons are in section 4.

## 3. Subfragments

Coverage (MEASURED): the program is covered after subfragment k when every instruction family of it is handled in subfragments ≤ k. Counting goes over the code reachable from `Program::build` (tool in the scratchpad, section 7). We have 203 unemups4 programs (177 PS, 20 VS, 6 CS), 159 LLVM programs (all `amdgpu_ps`) and 275 cases.

| | Scope | Modules | ≈ lines | unemups4 | LLVM | cases |
|---|---|---|---|---|---|---|
| **8a** | Skeleton: `HostAbi`, `spv`, `regs`, SALU, EXP/VINTRP through the ABI, linear code; Vulkan harness and test ABI | lib, error, abi, spv, regs, salu, io, analysis (part) | 3 300 + 1 100 tests | 0 | 0 | 68 |
| **8b** | VALU and masks | valu/*, mask | 3 150 | 97 | 39 | 224 |
| **8c** | Flow: regions, loops, tails, `Call`, wave-wide branches per lane | flow | 700 | 145 | 159 | 228 |
| **8d** | Memory: SMRD, MUBUF/MTBUF, formats | smem, buffer, format | 1 850 | 173 | 159 | 253 |
| **8e** | Images: origin of T#/S#, MIMG | resources, image | 1 800 | 196 | 159 | 253 |
| **8f** | LDS, DS, barriers, several waves in a workgroup | lds | 600 | 200 | 159 | 264 |

The corpus columns are cumulative. Three unemups4 programs and 11 cases outside the table contain wave-wide operations (section 5) and end with a named error in 8a–8f. `s_wqm_b64 exec, exec` in 3 PS is covered by 8f through `gl_HelperInvocation` (section 5), and then unemups4 is at 203/203.

**Oracles of each subfragment:**

1. **`spirv-val --target-env vulkan1.1`** (SPIRV-Tools v2026.4) on every emitted module: from the corpora and from the cases, including modules rejected by the differential test.
2. **Differential test against `gcn::interp`.**
   - For each case from `interp_cases.txt` within the scope of the subfragment: the interpreter runs the wave, and the module with the test ABI runs as compute (64 invocations = 1 wave).
   - The test ABI loads `init` (SGPR, VGPR, EXEC, VCC, M0, MODE, LDS, memory regions) and dumps the registers listed in `expect`.
   - Bit-for-bit comparison. Cases with `open Q-…` compare the same way, because both sides have the same answer.
   - A case that the recompiler rejects with a named error must be on the list of expected refusals (section 5); any other refusal is a failure.
3. **Corpora (from 8b):**
   - every unemups4 and LLVM program within scope passes `spirv-val`;
   - an LLVM program run with random inputs (fixed seed) gives the same exports and writes as the interpreter;
   - in 8c this is the test of hypothesis H-lane (section 5).
4. **Hand-written programs `tests/data/cfg/*.s`** (from 8c): every form of the region tree, including `two_latches`, `cross_edge_dup` and `kill_shared`.

The executor (fragment 9) adds a second implementation of `HostAbi` (graphics VS/PS). Its test is rendering the VS/PS corpus to a file and comparing it with the interpreter's exports.

## 4. What not to carry over

| What | Location | Reason |
|---|---|---|
| Exception "legacy LN modules" in counting GS outputs | 1542–1624 | A rule from one game in the shared layer (as finding 17 of port 6). GS is not included now anyway |
| Anchor of the constant pool `base == image_container_end` ("header_addr+28") | 11691, 11503–11820 | Exact equality measured on LN shaders. The pool through `s_getpc` becomes a plain `CodeRelative` use: the executor binds code pages like a buffer, there is no compile-time V# assembly or `ps4_core::BoundedRead` |
| Stream limits 6/4, push constant split 20/12, `MAX_*` of textures and images "measured on LN/UE4" | 1720–1840, 2044–2109, 2257 | These are limits of the executor's binding layout, not facts about GCN. With access through `HostAbi::memory` they do not exist at all |
| Separate emission path for one block ("byte-stable for goldens", Celeste) | 5452–5462 | A second path for the same semantics. One block is `Region::Block` |
| `cfg::fold_exec_rooted_scc` | 5428–5434 | Rewrites the CFG by the recompiler's decision. Our CFG gives the fact `scc_mask_tests` (port 6, finding 11), and the decision stays in `mask.rs` |
| `InlineVSharp` as the default source of a descriptor | 5359 | A silent choice when the origin is unknown. In this project a V# does not need an origin, and a T#/S# without an origin is an error |
| MTBUF fold error swallowed, then the pull path | 11284–11298 | A silent change of path |
| Unknown dfmt read as a raw dword, unknown nfmt as unorm, `dst_sel` 2/3 → component 0 (the comment says otherwise) | 12049, 12078, 12280 | Silent wrong values. Table 8.4 of the guide matters for every selector, and a format outside the model is a named error (as in the interpreter) |
| Zero push constant fields degenerate the read (index 0, stride 0, channels 0.0) | 15383–15388 | Missing data gives a result instead of an error |
| `STORAGE_IMAGE_FORMAT` Rgba16f when no format is given, `stride_bytes` 16 as a "placeholder" | 1055, 1186, 13885 | Default values instead of data. The format is taken from the T# through the key |
| Excess streams folded onto the last stream (only `finish` rejects it) | 15491–15579 | An intermediate state is wrong, and correctness depends on a later check |
| PS attribute ≥ 32 → identity, "dangling" attribute → 0 ("our choice for hardware-undefined data") | 580–621 | A choice without a source. `SPI_PS_INPUT_CNTL.DEFAULT_VAL` and `OFFSET` belong to the executor's SPI layer. An undescribed case is a question for the console |
| `s_mov_b32 vcc_*` rejected outside "value mode", `scalar_scc_const.unwrap_or(false)`, unknown SCC = 0 | 7134, 9531, 9640 | Silent no-ops and default values. An unwritten register has the zero-initialized value explicitly, in one place (`regs.rs`) |
| "Waterfall" comparison of a descriptor = constant `true` | 8063–8068 | An approximation valid only in the recognized bindless idiom. Bindless is not included now |
| `s_andn2_b64 X, exec` = `false` with static EXEC (witness: LN PS) | 9553–9580 | Follows from the general `bool` algebra (`x & !true`), no separate rule needed |
| `s_wqm_b64` as identity | 7207–7240 | Outside PS it is false. In PS, `exec := true` with `exec₀ = !gl_HelperInvocation` is exact (section 5) |
| VINTRP without M0 and barycentrics (`DIVERGENCE(interp)`) | 12370–12425 | Different semantics from the interpreter, so the differential test will not check it. The interpolation is computed by `HostAbi::interpolant`: the executor takes the hardware one (`Location`), the test ABI computes `P0 + i·P10 + j·P20` from LDS as the interpreter does |
| `image_load`/`store`: the DA layer value checked and discarded; `InvocationId` = 0 | 13019–13177, 14526 | A silent loss of a coordinate. Either handle it or name an error |
| Division idiom (`v_div_*` → `OpFDiv`) | 8712–8818, `div_idiom.rs` (599) | Replaces three instructions with another result (ULP, denormals, VCC). Each of the three is lowered as the guide and the interpreter say (Q-div-scale shared) |
| Cube idiom (matching the `v_cube*` sequence → direction, the guest gets 0.5 instead of the addend) | 7957–7984, `cube_idiom.rs` (506) | The register gets a value different from the hardware. The direction is reconstructed locally at sampling from `(face, s, t)` of table 8.9, without searching for the sequence |
| Uniformity analysis for `v_readfirstlane` | 3033–3737 | Builds a second CFG (`build_cfg` + `structurize`); 0 uses of `v_readfirstlane` in both corpora (MEASURED). For now a named error; returns together with wave 64 emulation (section 5) |
| Descriptor arrays (bindless, `OpSwitch` on the element) | 10179–10594, `desc_array.rs` (917) | 0 `addr64` instructions in the corpora (MEASURED). Needs a decision by the executor about descriptor arrays. Postponed to a game shader |
| ES/GS as compute, rings | item 15, `esgs_ring.rs`, `gsvs_ring.rs`, `sendmsg.rs` (2 346) | 0 ES/GS programs in the corpora. The way of emulating geometry is the executor's decision. Returns as a separate fragment |
| Dead code | `predicates` (4429, written 9209, never read); `GfxLaunch::from_rsrc2`/`es` without calls (355, 364); unused parameter `_block` and `offset: 0` in `cond_bool_for_branch` (6176); `let _ = (stage, tgt)` (14292); double `#[allow]` (10935) | Nothing uses it |
| Outdated comments | 1–20, 1708, 2017, 2295, 5425, 9021, 13494 | They describe the state before CFG and the old binding layout |

**What carries over:**

- the one-invocation model;
- two views of a register;
- `OpSelect` for VGPR writes with dynamic EXEC;
- a `bool` per lane for masks;
- prediction of a mask write as a value (`sgpr_def_of`, in `analysis.rs` from the typed `scalar_writes`);
- predicated export writes;
- lowering of single opcodes where it agrees with the interpreter;
- zero initialization of variables.

## 5. Wave 64 on MoltenVK (measurement)

### What the device gives (MEASURED)

Hardware: Apple M5 Pro, MoltenVK 1.4.2, loader 1.4.363, `apiVersion` 1.4.357. Sources: `vulkaninfo` and the probe (code in section 7).

| Property | Value |
|---|---|
| `subgroupSize` | 32 |
| `minSubgroupSize` / `maxSubgroupSize` | 4 / 32 |
| `requiredSubgroupSizeStages` | none (0) |
| `subgroupSizeControl`, `computeFullSubgroups` | yes, yes |
| `subgroupSupportedStages` | `TESSELLATION_CONTROL`, `FRAGMENT`, `COMPUTE` (**without VERTEX**) |
| `subgroupSupportedOperations` | BASIC, VOTE, ARITHMETIC, BALLOT, SHUFFLE, SHUFFLE_RELATIVE, CLUSTERED, QUAD, ROTATE, ROTATE_CLUSTERED |
| `quadOperationsInAllStages` | yes |
| `maxComputeSharedMemorySize` | 32 768 |
| `shaderSharedInt64Atomics` | no |
| `bufferDeviceAddress`, `vulkanMemoryModel`, `shaderDemoteToHelperInvocation` | yes, yes, yes |

Probe: compute `local_size_x = 64`, 9 pipeline creation variants, each run on 4 groups:

- **Every variant gives `VK_SUCCESS`**, including `requiredSubgroupSize = 64` and `= 16`. Each runs with `gl_SubgroupSize` = 32 and 2 subgroups per group.
  - MoltenVK does not reject the required size, but it does not apply it either.
  - According to the specification (ASSUMED, not read in this session) this is an incorrect use of the API: the stage is not in `requiredSubgroupSizeStages`, and 64 > `maxSubgroupSize`.
  - Conclusion: **requiring 64 is not possible, and the attempt reports no error.** The recompiler cannot rely on this path or on the mere success of pipeline creation.
- **Layout:** `gl_LocalInvocationIndex = gl_SubgroupID · 32 + gl_SubgroupInvocationID` in all 256 invocations of each variant, and `subgroupBallot` agrees with the lanes of the subgroup. Half of a GCN wave is therefore one subgroup. The specification does not guarantee this (ASSUMED), so the emulation must check it at startup.

### Which instructions need the whole wave (MEASURED)

Counting over reachable code. Mask registers are tracked linearly in address order (an approximation). Classes:

- **W1:** cross-lane operations on data: `v_readlane`, `v_writelane`, `v_readfirstlane`, `v_mbcnt_*`, `ds_swizzle`, `s_quadmask`, `s_wqm`.
- **W2:** a mask (EXEC, VCC or a SGPR pair written by a comparison) read as a value, for example `s_bcnt1_i32_b64 exec`, `v_mov_b32 v0, vcc_lo`, `s_cmp` on a half of the mask.
- **W3:** SCC = "mask ≠ 0" (a reduction "some lane") used by a branch or `s_cselect`.
- **W4:** a branch on the condition of the whole wave: `s_cbranch_vccz/vccnz/execz/execnz`.

| Corpus | Programs | W1 | W2 | W3 | W4 |
|---|---|---|---|---|---|
| unemups4 | 203 | 3 programs: `s_wqm_b64 exec, exec` ×3 (PS) | 0 (apart from the same `s_wqm`) | 6 branches in 6 programs | 47 branches in 35 programs: `vccz` 28, `vccnz` 12, `execz` 7 |
| LLVM gfx701 (PS) | 159 | 0 | 0 | 99 branches in 65 programs | 622 branches in 100 programs: `execz` 430, `execnz` 9, `vccz` 78, `vccnz` 105 |
| `interp_cases.txt` | 275 | 10 cases: `ds_swizzle` 2, `v_mbcnt_lo` 2, `v_mbcnt_hi` 1, `v_readlane` 1, `v_writelane` 1, `v_readfirstlane` 2, `s_quadmask` 1, `s_wqm_b64` 1 | 0 | 0 | 3 cases |

The W3 count equals the sum of `exec::scc_mask_tests` over programs (6 + 99), so the count agrees with the CFG.

Where VCC comes from in VCC branches:

- **LLVM:** all 183 branches take VCC from `s_and_b64 vcc, exec, s[…]` (104), `s_andn2_b64 vcc,
  exec, s[…]` (78) or `s_mov_b64 vcc, s[…]` (1). This is the test "some active lane", and the arms are masked by EXEC.
- **unemups4:** all 40 branches take VCC directly from `v_cmp_*` (a hand-written corpus).

### Hypothesis H-lane and its limits

**H-lane (ASSUMED):** in code from structured compilers (LLVM, ACO, Sony SC) replacing the condition of W3/W4 with the bit of the own lane gives every lane the same observable results. Reasons:

1. arms that a lane "should not" execute are masked for it by EXEC;
2. SGPR values changed in a skipped arm are not read later by that lane.

Section 8c tests the hypothesis with a differential test on 159 LLVM programs. It is known where it is false:

- **VCC from `v_cmp` with a divergent result.**
  - Hardware (VCCZ = whole VCC == 0): when some lane has 1, all lanes go into the fall-through arm with full EXEC.
  - The per-lane version sends the lanes with 0 into the taken arm.
  - This concerns the 40 unemups4 branches and the case `s_cbranch_vccz.vcc_outside_exec`; unemups4 describes this as "KNOWN ASYMMETRY".
  - A correct lowering requires proof that VCC is uniform, or a reduction over 64 lanes. Otherwise it is a named error (question O-3).
- **SALU in an arm skipped per lane**, whose result is read after the merge. The hardware executes SALU in an arm with every EXEC ≠ 0. In the LLVM output this is ASSUMED absent: divergence analysis keeps such values in VGPRs. For Sony SC it is unknown.

### Emulation options

Measured cost: 16 384 groups of 64 invocations, a loop of 1 024 iterations, the best of 5 runs, GPU timestamps (MEASURED).

| Variant | Time | Overhead over ALU | Ballot 64 result |
|---|---|---|---|
| ALU only (floor) | 2.156 ms | — | — |
| `subgroupBallot` (32 lanes, wrong for wave 64) | 2.084 ms | ≈ 0 | 1 048 576/1 048 576 wrong |
| ballot 64: `atomicOr` in workgroup memory + 3 barriers | 10.960 ms | +8.8 ms (×5.1) | 0 wrong |
| ballot 64: pair of subgroups of 32 + exchange in workgroup memory + 2 barriers | 5.571 ms | +3.4 ms (×2.6) | 0 wrong |
| `v_readlane` 64: array in workgroup memory + 2 barriers | 5.295 ms | +3.1 ms (×2.5) | — |
| `v_readlane` within a subgroup (`subgroupBroadcast`) | 2.308 ms | +0.15 ms | — |

Assessment of the options:

1. **Workgroup memory for masks and values.**
   - Works only in compute: VS and PS have no workgroup memory. It requires a group whose size is a multiple of 64; a GCN wave in CS is 64 consecutive `LocalInvocationIndex` (ASSUMED, consistent with the SPI ABI).
   - The barrier must stand in uniform flow. In the one-invocation model a lane with EXEC off is already elsewhere, so a region with a wave-wide operation has to be emitted without per-lane branches: all invocations take the wave path, and EXEC is a predicate. This means a second emission mode in `flow.rs` and `mask.rs`.
   - Cost: ×5 per operation with atomics.
   - Correct for W1/W2/W3/W4 in CS.
2. **Pair of subgroups of 32.**
   - The same restriction to compute and uniform flow.
   - Cost ×2.6: half as expensive as atomics, because ballot within a subgroup is almost free and only two words go to memory.
   - Requires subgroup = half a wave: measured this way, but without a guarantee from the specification, so checked at startup, with a named error for a different layout. Plus `REQUIRE_FULL_SUBGROUPS`, which passes.
   - Operations within a half (`v_readlane` with a constant lane from the same half, `ds_swizzle` in the bit-mask mode which the guide defines in groups of 32 lanes) are exact here and almost free (+0.15 ms).
3. **SPIR-V quad operations** (FS, CS; `quadOperationsInAllStages`).
   - `s_wqm`, `s_quadmask` and `ds_swizzle` in the `quad_perm` mode work on quads of consecutive lanes. A quad never crosses the 32-lane subgroup boundary, so these operations map exactly to `OpGroupNonUniformQuad*`.
   - In PS, `s_wqm_b64 exec, exec` (3 unemups4 programs) is exact even without quad operations: Vulkan runs helper invocations in each quad with a live pixel, so with `exec₀ = !gl_HelperInvocation` the WQM result is `true` (ASSUMED from the helper semantics; to be checked by the test in 8f).
4. **Named errors.**
   - Zero cost, correctness through refusal.
   - Coverage loss (MEASURED): 0 programs in both corpora, because W1/W2 do not occur outside `s_wqm`; 10 `interp_cases` cases.
   - In VS the only option for W1/W2: no subgroups and no workgroup memory.

**Recommendation:**

- 8a–8f: the one-invocation model. W3/W4 per lane (H-lane, checked in 8c). W1/W2 are a named error with a list of refusals, with two exceptions: `s_wqm_b64 exec, exec` in PS and quad operations in FS/CS.
- **Emulation of wave 64** (a pair of subgroups of 32 + workgroup memory, an emission mode without per-lane branches) is a separate, later fragment, only for CS. It is built only when a game shader needs it (step on the Legion: dump of game shaders and counting with the same tool).
- **Never** `requiredSubgroupSize = 64` on MoltenVK.

## 6. Differential harness: Vulkan runner or CPU evaluator

| | Compute runner on `ash` (no window) | Port of the SPIR-V evaluator to the CPU |
|---|---|---|
| Size | ≈ 600 lines (instance with portability enumeration, device, host-visible buffers, compute pipeline, dispatch, readback) plus test ABI ≈ 500. The C probe has 226 lines and does the same without error handling | `spirv_eval/mod.rs` in unemups4 has 1 877 lines and 80 SPIR-V opcodes, but only one linear block. To add: `OpBranch*`/`OpLoopMerge`/`OpSwitch` (≈ 300), several invocations with barriers and workgroup memory (≈ 400), images, quad and subgroup operations (≈ 500). Total ≈ 3–3.5 thousand lines, which themselves need review (ADR-008) |
| What it checks | The real target driver: MoltenVK → SPIRV-Cross → Metal. It also catches differences in precision, NaN and host denormals, which is what the game will see | The structure of the module against the interpreter. The evaluator's arithmetic is by design "mirrors the interp oracle's exact f32 semantics" (header of `spirv_eval`), so the oracle is partly circular: it will not detect that `FMin` or `Exp2` behaves differently on the GPU than in the specification |
| Environment | Mac: MoltenVK (MEASURED: compute without a surface works). Linux CI: lavapipe or RADV without a screen. A `#[ignore]` test without a driver, like the corpus tests | Everywhere, in `cargo test` |
| Dependency | `ash` (MIT/Apache-2.0) only in dev-dependencies | none new (`rspirv` is already there) |
| Risk | Non-determinism of transcendentals on different GPUs: comparison with an ULP budget for `v_sin`/`v_exp` etc. (Q-transcendental-precision) | A divergence of the evaluator and the driver hidden until fragment 9 |

**Recommendation: the runner on `ash`.**

- The same code with a second `HostAbi` implementation becomes the skeleton of the executor (fragment 9), and the CPU evaluator would become test-only code.
- `spirv-val` stays the static oracle that CI must not skip.
- Question O-2: does CI have a driver (lavapipe)?

## 7. Reproducing the measurements

The measurement code is one-off and outside the repository (not for merge):

- wave 64 probe: `probe.c`, `info.comp`, `bench.comp`. Compilation `glslangValidator -V --target-env
  vulkan1.3 -DMODE=n bench.comp` and `cc probe.c -lvulkan`. Output in `probe.out`;
- counting: crate `wavecount` with a path dependency on `graphics/gcn` from this branch; run `UNEMUPS4=~/src/unemu-org/unemups4 GCN=…/graphics/gcn wavecount`.

The paths are in the report for the coordinator. If this is to stay, the probe fits `tests/experiments/`, and the counting fits a `#[ignore]` test in `graphics/gcn-spirv` (8a).

## Open questions

1. **O-1: buffers through an address or through bindings?**
   - Rule 5 proposes VA addressing in the shader (V# fields at run time, VA translation through the ABI), instead of tracking the origin of V# and the fields in push constants as in unemups4.
   - This changes the contract with the executor and touches S10 (memory coherence) and the `MAP` table (BDA vs range binding). Decision by the coordinator or the owner; possibly a change of chapter 09.
2. **O-2: Vulkan driver in CI** (lavapipe) for the differential test.
3. **O-3: `s_cbranch_vccz/vccnz` on VCC from a divergent `v_cmp`.** Light uniformity analysis (VGPRs derived only from SGPRs and constants) or a named error? It concerns the 40 branches of the unemups4 corpus; in LLVM, 0.
4. **O-4: `rspirv` (Apache-2.0, three transitive dependencies: `spirv`, `rustc-hash`, `bitflags`) or an own SPIR-V word emitter** (estimate ≈ 700 lines)? ADR-010 requires justification for a new dependency. For `rspirv`: typed opcodes, used by unemups4. Against: a second external dependency in `graphics/` after `libc`.
5. **O-5: SALU in arms skipped per lane in Sony SC code** (H-lane, point 2). Step on the Legion: dump of game shaders, counting W1–W4 and SGPR writes in divergent regions.
6. **O-6: order of `LocalInvocationIndex` → subgroup.** Measured as linear, but the guarantee in the specification is not known (ASSUMED). Wave 64 emulation must check it at startup.
7. **O-7: start inputs (`Input`)** are computed by the SPI layer. The module in `opgpu-drawstate` (decoding `RSRC2` for CS/VS/PS) is needed before 8a as a small fragment or as part of 8a on the test side.

## Sources

- unemups4 `crates/gcn/src/recompile.rs`, `uop.rs`, `div_idiom.rs`, `cube_idiom.rs`, `desc_array.rs`, `esgs_ring.rs`, `gsvs_ring.rs`, `sendmsg.rs`, `tests/spirv_eval/mod.rs` @ `677473512722` (READ).
- `docs/research/port-gcn-cfg.md`, `port-gcn-interp.md`, chapter 09.
- AMD Sea Islands ISA (2013): 3.3 (EXEC and branches), 8.1 (buffers), 8.9 (cube), chapter 12 (`DS_SWIZZLE`, `S_WQM`), cited through the notes of ports 6 and 7.
- `vulkaninfo` (Vulkan-Tools 1.4.363) and the probe on Apple M5 Pro, MoltenVK 1.4.2 (MEASURED, 2026-10-18).
