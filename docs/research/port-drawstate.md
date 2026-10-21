# Port from unemups4: draw state from registers (`graphics/drawstate`)

Third part of the GPU runtime port (`op-bmr.7`, ADR-008). Date: 2026-10-17. Branch `port/drawstate`
from `4756668`. Crate `opgpu-drawstate` in `graphics/drawstate` (Rust, BSD-2-Clause, no `unsafe`).
The only dependency is `opgpu-pm4`.

Tags:

- **MEASURED**: run here (tests, the Mesa oracle, captures);
- **READ**: read in the primary source;
- **ASSUMED**: inference.

## Result in brief

**Draw state ported: 1738 lines of hand-written library (without tests) plus 5272 lines generated from
gfx7.json; 22 review findings (14 fixed, 8 removed).**

**Captures: 71 329 draws, 0 complete, 71 329 incomplete** (MEASURED):

- 71 317 of them lack only registers that the recording never writes, i.e. clear-state values;
- most frequent gaps:
  - `PA_SC_WINDOW_OFFSET`: all draws;
  - `VGT_MULTI_PRIM_IB_RESET_EN`: 59 145 indexed draws;
  - `PA_SC_WINDOW_SCISSOR_*`, `PA_SC_GENERIC_SCISSOR_*`: 2456 Celeste draws.

What the crate does:

- **`DrawState` from `ShadowRegs` and the draw packet.** The snapshot contains:
  - shader stages as the VA of a program from `RSRC1/2` and the user SGPR words (LS, HS, ES, GS, VS, PS
    according to `VGT_SHADER_STAGES_EN`);
  - viewport 0, four scissors and the window offset, rasterization;
  - depth and stencil with the DB target, blend;
  - up to 8 colour targets;
  - the VS/PS interface (`SPI_*`).
  Values remain register words with typed accessors. There is no translation to the host API.
- **A missing register is explicit.** `DrawState::missing` lists the registers and packet values that a
  draw needs and whose shadow does not have. In the snapshot they read as 0. There are no hidden default
  values.
- **`DrawState::unknown`** lists fields with a value outside the gfx7.json enum. In the captures: 0.
- **Registers, fields and enums are generated from Mesa gfx7.json** (`gen/gen_regs.py`), not rewritten
  by hand:
  - a catalogue of 1330 SH, context and uconfig registers;
  - 80 register types, 60 enums.
- **V#, T#, S# descriptors** are decoded purely bitwise. Memory reads go only through `opgpu_pm4::Memory`.
- **The Mesa oracle** (`oracle/mesa_fields.c`, MEASURED) checks 1574 lines:
  - 136 register addresses;
  - every field mask and every enum value against the `R_`/`S_`/`V_` macros from `amdgfxregs.h`;
  - 28 words built with the macros, the way radeonsi/radv do it.

## Origin and licence

- **Port source:** unemups4 at commit `677473512722cbbd675858418a4ca0a111344197`. Files last changed in
  `a6371af`, with no uncommitted changes in `crates/gnm/src`.
  - `crates/gnm/src/pm4/opcodes.rs`: register catalogue (`sh_reg`, `context_reg`, `uconfig`,
    `vgt_stages`, `pgm_rsrc`, `di_pt`, helper `*_itemsize`; l. 63–480);
  - `crates/gnm/src/derive.rs` (2824 l.);
  - `crates/gnm/src/state.rs`: `derive_bound_shaders`, `gcn_ref_from_regs`, `geometry_pipeline`,
    `es_ref_from_regs`, `gs_ref_from_regs`, `pgm_high_dword` (l. 686–1135);
  - `crates/gnm/src/vbuf.rs`: `decode_v_sharp`, `decode_t_sharp`, `decode_s_sharp`, `UserData`
    (l. 195–1100);
  - `crates/gnm/src/shader/sb.rs`: `pgm_addr`.
- **What was carried over from unemups4:**
  - the scope of state (which registers make up a draw);
  - arithmetic:
    - pitch and height of CB/DB from `TILE_MAX`;
    - the layer range of `*_VIEW` with the inclusive `SLICE_MAX`;
    - viewport `offset ∓ scale` and the height sign as a Y reflection;
    - Z range;
    - VGPR and SGPR from `RSRC1`;
    - the pointer from a pair of user SGPRs, lower word first;
    - decoding of V#, T# and S#;
  - the consistency check of `DB_DEPTH_SLICE` against `DB_DEPTH_SIZE` (now reported, not rejecting);
  - the rule `CB_COLOR_CONTROL.MODE ≠ CB_NORMAL` ⇒ no colour write;
  - tests (`tests/from_unemups4.rs`, 26), with values measured on the console (Little Nightmares `DB_*`,
    Celeste pitches).
- **What is new, from Mesa:**
  - a generator of the catalogue, fields and enums from `src/amd/registers/gfx7.json`;
  - the oracle from `amdgfxregs.h`;
  - remaining stages (LS, HS), MRT1–7 targets, window, generic and viewport scissors;
  - the list of gaps and unknown values;
  - tracking of packet state (`INDEX_TYPE`, `INDEX_BASE`, `NUM_INSTANCES`, `SET_BASE`);
  - the rule "a target with a mask, but `INFO.FORMAT = COLOR_INVALID` does not exist" (radeonsi
    `si_emit_framebuffer_state` writes `COLOR_INVALID` for an empty slot, READ).
- **Licence:** the owner, the sole author of unemups4, licenses this code under BSD-2-Clause through this
  port; the coordinator records the decision.
- **Mesa:**
  - I did not copy the code;
  - `src/regs.rs` and `oracle/fields.inc` are facts (names, addresses, bit positions, enum values)
    generated from gfx7.json (MIT), with a header carrying the Mesa commit `fbae286fd75`;
  - the oracle compiles against `amdgfxregs.h` in the checkout (`oracle/build.sh`, `MESA=…`,
    `MESA_BUILD=build-orbis`).

## Sources of truth

| Fact | Source |
|---|---|
| GFX7 addresses, fields, enums | Mesa `src/amd/registers/gfx7.json` (generator) |
| The same, second path | `build-orbis/src/amd/common/amdgfxregs.h` (`R_`, `S_`, `V_`), oracle |
| CB/DB `TILE_MAX` encoding, `SLICE_TILE_MAX` | Mesa `ac_descriptors.c` (READ, via unemups4); Mesa tests in `tests/mesa.rs` |
| Viewport `offset ± scale`, `PA_CL_VTE_CNTL` enables | Mesa `ac_guardband.c`, gfx7.json `PA_CL_VTE_CNTL` |
| Program address = `(PGM_HI.MEM_BASE:PGM_LO) << 8` | gfx7.json (`SPI_SHADER_PGM_HI_*` → type with the `MEM_BASE` field [7:0]) |
| VGPR/SGPR size | radeonsi `S_00B128_VGPRS((n-1)/4)`, `SGPRS((n-1)/8)` (a case in the oracle) |
| Empty CB slot | radeonsi `si_emit_framebuffer_state` (`COLOR_INVALID`) |

## Review log

| # | Place in unemups4 | Finding | Action |
|---|---|---|---|
| 1 | `derive.rs` module doc and field comments | Bit layouts cited from **gfx6.json**, but Liverpool is GFX7 | **fixed**: everything from gfx7.json. The oracle confirms every mask. 11 fields have a wider macro in `amdgfxregs.h` (shared across generations). gfx6/7/8.json there have the GFX7 width; the wider ones are gfx9/10 (MEASURED): window, generic and viewport scissors `*_X`/`BR_Y`, `CB_COLOR0_VIEW.SLICE_START`, `SQ_IMG_RSRC_WORD4.PITCH` |
| 2 | `opcodes.rs` `sh_reg`, `context_reg`, `uconfig` (l. 63–420) | About 60 constants rewritten by hand, each pinned by a separate test | **fixed**: catalogue generated (1330 registers) with fields and enums; families (`CB_COLORn_*`, `CB_BLENDn`, `SPI_PS_INPUT_CNTL_n`, `USER_DATA_*_n`) checked against the catalogue names |
| 3 | `derive_viewport` | Ignores the X/Y enables in `PA_CL_VTE_CNTL` (considers only Z) | **fixed**: `Viewport::rect` applies all four |
| 4 | `derive_depth_range` | For GL clip space (`DX_CLIP_SPACE_DEF = 0`) returns the identity, and clamps the result to [0, 1] for Vulkan validation: host API policy in the register decode | **fixed**: `depth_range()` returns the hardware transform for both spaces; clamping belongs to the backend |
| 5 | `derive_scissor` | Only the screen scissor, coordinates sign-extended from 16 bits (unsigned in gfx7.json). No window, generic or viewport scissors, nor `PA_SC_WINDOW_OFFSET` | **fixed**: four unsigned rectangles per gfx7.json + window offset (signed, ASSUMED) + `Rect::intersect` |
| 6 | `derive_target` | Only MRT0 (`CB_COLOR0_*`, `CB_BLEND0`) | **fixed**: 8 targets from `CB_TARGET_MASK` and `INFO.FORMAT` |
| 7 | `derive_target`, `offscreen_content_extent`, `lookup_display_buffer`, `render_targets.array_total` | Choice of videoout/offscreen, content size from the viewport, layer count from the consumer's T# register: HLE and backend policy | **removed** |
| 8 | `color_format`, `color_fmt`/`color_num`/`color_swap` | Mapping to host formats from an allow-list of "triples the core programs"; 8888 ignores `NUMBER_TYPE` (SRGB as UNORM) | **removed**: raw `FORMAT`/`NUMBER_TYPE`/`COMP_SWAP` with enum names; the mapping belongs to the backend |
| 9 | `derive_blend`, `derive_depth` | Unwritten `CB_TARGET_MASK` = everything enabled, unwritten `CB_COLOR_CONTROL` = normal mode, other unwritten = 0, silently | **fixed**: the gap goes to `missing` |
| 10 | `derive_depth_surface` | `DB_Z_READ_BASE` replaces a missing or zero `WRITE_BASE` (an observation from games). Content size taken from the screen scissor. A mismatched `DB_DEPTH_SLICE` drops the surface. `Z_24` rejected, because there is no host format | **fixed**: `DepthTarget` keeps both addresses and the raw registers; `size_consistent()` reports a mismatch; raw format |
| 11 | `derive_topology` | Distinguishes only `RECTLIST`/`TRISTRIP`, the rest → triangle list (an approximation for the backend) | **removed**: raw `PRIM_TYPE` |
| 12 | `shader_hash`, `derive_pipeline`, `ShaderRef`, `PsInputMap`, `VsMiscMap`, `VolumeBindings` | Pipeline and recompiler keys | **removed** (backend and shader layer) |
| 13 | `shader/sb.rs` `pgm_addr` | The whole `PGM_HI` shifted by 40 bits; the address is only `MEM_BASE` [7:0] | **fixed**: `program_addr` masks (test) |
| 14 | `state.rs` `derive_bound_shaders` (+ `es_/gs_ref_from_regs`) | Only VS/PS (ES/GS separately, no HS/LS); embedded HLE shaders take precedence over registers | **fixed**: active stages from `VGT_SHADER_STAGES_EN`, all six. HLE path removed |
| 15 | `gcn_ref_from_regs` | Missing `RSRC1/2` = 0; unwritten `SPI_PS_INPUT_CNTL_n` = identity; unwritten `SPI_VS_OUT_CONFIG` = 32 exports | **fixed**: gaps in `missing`; only the `NUM_INTERP` inputs are required |
| 16 | `gcn_ref_from_regs` (`fetch_addr`) | The user SGPR pair `s[0:1]` of VS/ES treated as a fetch-shader pointer (GNM convention) already in the register decode | **removed** from here: user data raw + `Shader::user_pointer(slot)`; the ABI convention belongs to the shader layer |
| 17 | `vbuf.rs` `UserData::from_regs` | Always reads 16 slots, missing = 0 | **fixed**: `RSRC2.USER_SGPR` words, gaps in `missing` |
| 18 | `vbuf.rs` `decode_t_sharp` | Raw `PITCH` 0 treated as "unknown" (`0`), so that the `align(width, 64)` heuristic would work | **fixed**: `pitch() = PITCH + 1` always (test on the Celeste word `0xf3e000` → 1952) |
| 19 | `vbuf.rs` `GpuVaAperture`, `NON_CACHED_APERTURE` | Address bit 46 (the non-cached view) folded in the V#/T# decode; this is address translation (S11: MAP table) | **removed**: `base()` returns the 48-bit VA from the descriptor |
| 20 | `vbuf.rs` `decode_s_sharp`, `clamp_mode` | Addressing modes mapped to Vulkan with loss (border → edge) | **removed**: raw fields and enums |
| 21 | `vbuf.rs` `BufferDesc::is_null`, `byte_span`, `is_esgs/gsvs_ring_view`, `unmodelled_address_term` | Executor policy | **removed** |
| 22 | `state.rs` `geometry_pipeline`, `gs_ref_from_regs` | GS registers (`VGT_GS_*`, rings) missing = 0 | **fixed**: required when `GS_EN`; gaps in `missing` |

Count: 22 findings; fixed 1–6, 9, 10, 13–15, 17, 18, 22 (14); removed 7, 8, 11, 12, 16, 19–21 (8).

### New rules (not from unemups4)

- **Empty CB slot:**
  - a slot with bits in `CB_TARGET_MASK`, but `INFO.FORMAT = COLOR_INVALID`, is not a target;
  - Celeste: `CB_TARGET_MASK` enables targets 1–3, but their `INFO` is `COLOR_INVALID`, and
    `BASE/PITCH/…` are never written (MEASURED);
  - consistent with radeonsi (READ).
- **Empty PS (ASSUMED):**
  - a PS at address 0 is an empty GNM pixel shader. Its input and output registers are not required
    (field `null_ps`);
  - LN: 4188 depth-only draws, `CB_COLOR_CONTROL.MODE = CB_DISABLE`, `PGM_LO_PS = 0`, `SPI_PS_*` unwritten
    after `CLEAR_STATE` (MEASURED);
  - open: whether SPI launches PS waves at all in that case.
- **Blend constants** (`CB_BLEND_RED…ALPHA`) are required only when some enabled blend uses a
  `*CONSTANT*` factor.
- **Enum masks:** gfx7.json also uses enums for bit masks (`EXCP_EN`, `FLOAT_MODE`). A field whose entries
  are disjoint masks is checked as a mask.

## Second review (coordinator, `81bb471`)

| # | Place | Finding | Action |
|---|---|---|---|
| S-1 | `gen/gen_regs.py` → `src/regs.rs`, `oracle/fields.inc`, `tests/data/mesa_fields.txt` | The files come from Mesa's register database `gfx7.json`. Mesa's own generator for this database (`src/amd/registers/makeregheader.py`, `COPYRIGHT`) stamps every derived header: "Copyright 2015-2019 Advanced Micro Devices, Inc. / SPDX-License-Identifier: MIT". Our derived files did not have this notice | **fixed**: the generator writes, under our BSD header, a block saying that the register data comes from Mesa gfx7.json, with the AMD notice, SPDX MIT and the full MIT permission text, as in the tiling table. The block goes into `src/regs.rs` (`//`) and `oracle/fields.inc` (`/* */`), and via `gen_regs.py --notice` into `tests/data/mesa_fields.txt` (`#`). Regenerating gives identical bytes (MEASURED, `cmp` after a second `oracle/build.sh`) |

## API

- `Tracker::step(&Item) -> Result<Option<DrawState>, RegError>`: applies the registers and packet state,
  and for a draw packet returns `DrawState`.
- `derive(&ShadowRegs, &PacketState, DrawPacket) -> DrawState` gives a snapshot:
  - `draw`: kind, count, instances, index type, addresses;
  - `stages_en`, `shaders`;
  - `primitive_type`, `index_offset`, `restart_index`, `geometry`;
  - `viewport` (`rect()`, `depth_range()`), `scissors`, `raster`;
  - `depth` (with `target: Option<DepthTarget>`), `blend`, `targets`, `io`, `null_ps`;
  - `missing`, `unknown`, `is_complete()`.
- `regs` (generated):
  - `reg::*` (dword index), `CATALOG`, `fields::<type>::<FIELD>`, `enums::<enum>::*`;
  - `FIELDS_BY_INDEX`, `DECODED_TYPES`.
- `catalog::{name, index, fields}`, families `cb_color`, `cb_blend_control`, `spi_ps_input_cntl`.
- `descriptor::{BufferRsrc, ImageRsrc, Sampler, fetch}`.

## Tests (MEASURED)

`cargo test`: 38 tests and 2 ignored. `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check` and `cargo doc` are clean.

- `src/*` (9):
  - fields and enum masks;
  - catalogue and families with gfx7.json names;
  - V#/T#/S# (a T# word from Celeste);
  - `fetch` through `Memory`;
  - `Tracker` with PM4 packets.
- `tests/mesa.rs` (3):
  - 136 addresses, every field mask and every enum value against `amdgfxregs.h`;
  - 28 Mesa words decoded into their inputs;
  - derived accessors (1920 × 1088, 6 layers, 24 VGPR / 16 SGPR / 4 user SGPR) on Mesa words.
- `tests/from_unemups4.rs` (26): tests from `derive.rs`, `state.rs` and `opcodes.rs`. Tests with changed
  behaviour (Z range outside DX, mismatched `DB_DEPTH_SLICE`, program address) check the new behaviour,
  with a comment.
- `tests/captures.rs` (2, `#[ignore]`):
  - run: `UNEMUPS4=… cargo test --release --test captures -- --ignored --nocapture`;
  - a wrong path or a missing variable fails the test (MEASURED: `UNEMUPS4=/nonexistent` → 2 failures);
  - one `Tracker` per recording, files in natural order (`sub2` before `sub10`). Lexicographic order gave
    20 false GS gaps in `ln-rings`.

### Captures (MEASURED)

| Recording | DCB files | Draws | Complete | Only clear-state gaps | Other gaps |
|---|---|---|---|---|---|
| Celeste, real PS4 (`data/celeste-real-dcb`) | 600 | 2456 | 0 | 2456 | 0 |
| Little Nightmares `dumps/ln` | 1520 | 33 134 | 0 | 33 122 | 12 |
| Little Nightmares `dumps/ln-rings` | 1142 | 35 739 | 0 | 35 739 | 0 |
| **Total** | 3262 | **71 329** | **0** | **71 317** | **12** |

Missing registers (number of draws without the given register):

- **Celeste:**
  - `PA_SC_WINDOW_OFFSET`, `PA_SC_WINDOW_SCISSOR_TL/BR`, `PA_SC_GENERIC_SCISSOR_TL/BR`: 2456 each;
  - `VGT_MULTI_PRIM_IB_RESET_EN`: 1798 (every indexed draw);
  - the game never writes any of them.
- **LN `ln`:**
  - `PA_SC_WINDOW_OFFSET`: 33 134; `VGT_MULTI_PRIM_IB_RESET_EN`: 25 740 (never written);
  - 12 draws with `GS_EN` and without `VGT_GS_*` and rings, including 1 without ES/GS programs. These
    registers are written elsewhere in the recording. ASSUMED: `dumps/ln` is not a continuous stream.
- **LN `ln-rings`:** `PA_SC_WINDOW_OFFSET`: 35 739; `VGT_MULTI_PRIM_IB_RESET_EN`: 31 607.
- **Unknown enum values:** 0 in all three.

Conclusion (ASSUMED): with a PS4 clear-state image (bead from PM4), almost all draws would be complete.
Games rely on the CP default values for:

- the window offset and scissors;
- the generic scissor;
- disabled primitive restart.

## Open

- **PS4 clear-state image:** without it no draw is complete. It is the same bead as in PM4.
- **Empty PS:** whether GNM with `PGM_LO_PS = 0` really does not run a PS. To be checked on the console or
  in the SPI documentation.
- **Sign of `PA_SC_WINDOW_OFFSET`** (i16, ASSUMED).
- **Viewports 1–15 and viewport scissors 1–15:** not read. GNM in the captures uses only viewport 0
  (ASSUMED, not counted).
- **Translation of `ATTRIB.TILE_MODE_INDEX` / `DB_Z_INFO.TILE_MODE_INDEX` to the `opgpu-tiling` layout:**
  belongs to the next step (surfaces). This crate gives only the index.
- **Where GNM keeps descriptor tables:** the user SGPR convention (e.g. `s[0:1]` = fetch shader) belongs to
  the port of the shader layer.
