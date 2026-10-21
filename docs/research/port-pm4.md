# Port from unemups4: PM4 decoder and shadow registers (`graphics/pm4`)

Second fragment of the GPU runtime port (`op-bmr.7`, ADR-008). Date: 2026-10-17. Branch `port/pm4` from
`5bdac30`. Crate `opgpu-pm4` in `graphics/pm4` (Rust, BSD-2-Clause, no dependencies, no `unsafe`).
Scope: decoding and register state. There is no executor here.

Markers:

- **MEASURED**: run here (tests, the Mesa oracle, captures);
- **READ**: read in the original source;
- **ASSUMED**: a conclusion.

## Summary

**PM4 ported: 1879 lines of library (without tests, with comments) and 18 review findings
(15 fixed, 3 removed). Celeste from the console: 122 612 packets, 0 unknown.**

- **Celeste (600 DCBs from a real PS4) decodes in full** (MEASURED):
  - 122 612 Type-3 packets, 16 opcodes, all named and typed;
  - 0 unknown, 0 too short, 0 truncated, 0 Type-0/1/2;
  - 0 shadow register errors: each `SET_*_REG` fits in its window.
- **Little Nightmares and two other unemups4 capture sets too** (MEASURED):
  - LN: 2662 DCB/CCB files, 2 292 880 packets, 17 opcodes, 0 unknown;
  - `scrape2` + `yellow-sky-scrape`: 395 DCBs, 190 006 packets, 0 unknown.
- **Packets built by Mesa's emitters decode field by field** (MEASURED): 25 cases.
  - 19 cases call functions from `ac_cmdbuf_cp.c` (14) and macros from `ac_cmdbuf.h` (5), compiled from
    the mesa-ps4 checkout.
  - 6 cases (20 packets in total) repeat `radeon_emit` sequences from radeonsi/radv with the same
    `sid.h` macros.
- **Main changes from unemups4:**
  - there is no identity mapping (a guest pointer used as a host pointer). The walker gets
    bytes and a VA, and the caller resolves `INDIRECT_BUFFER` jumps through the `Memory` trait;
  - the `INDEX` field in `SET_*_REG` no longer enters the register offset;
  - `CLEAR_STATE` does not zero all banks;
  - `PKT3_NOP_PAD` does not stop decoding.

## Origin and licence

- **Port source:** unemups4 at commit `677473512722cbbd675858418a4ca0a111344197`. Files last
  changed in `a6371af`, with no uncommitted changes in `crates/gnm/src`.
  - `crates/gnm/src/pm4/decode.rs` (774 lines);
  - `crates/gnm/src/pm4/opcodes.rs` (1364);
  - `crates/gnm/src/pm4/mod.rs` (10);
  - `crates/gnm/src/state.rs` (1842; only `RegFile` and `GpuState::apply_set_reg`/`clear_regs` were carried over).
- **What came over from unemups4:**
  - the walker loop with bounds checking: Type-1 without recursion, a truncated packet ends the walk;
  - names and values of 26 opcodes;
  - the base addresses of the register windows;
  - the shadow register rule: absolute index, last write wins;
  - tests (`tests/from_unemups4.rs`: 20 tests, rewritten for the new API).
- **What is new, from Mesa and AMD:**
  - typed packets (`src/packet.rs`): body layouts and fields from `sid.h`, `amdgfxregs.h` (`S_371_*`,
    `S_3F3_*`, `S_501_*`, `S_415_*`), `ac_cmdbuf_cp.c`, radeonsi (`si_state_draw.cpp`,
    `si_cp_dma.c`, `si_state.c`), radv (`radv_cmd_buffer.c`, `radv_dgc.c`), and from the comments of
    `cikd.h`;
  - the full CIK opcode table (66 entries from `cikd.h`, names consistent with `sid.h`);
  - register windows from `sid.h`;
  - the `CLEAR_STATE` range from `cik_get_csb_buffer` in `cik.c`;
  - jump semantics from `cik_ring_ib_execute` and `ac_emit_cp_indirect_buffer`.
- **Not ported:**
  - `emit.rs` (1407 lines): the tests use `pkt3`/`pkt0` and the Mesa oracle;
  - `trace.rs` (238 lines): a debug view will return if needed, together with the executor.
- **Licence:** the owner, the sole author of unemups4, licenses this code under BSD-2-Clause through this
  port; the coordinator records the decision.
- **Mesa / AMD:**
  - I did not copy any code;
  - opcode values, bit positions and names are facts from MIT-licensed headers (Mesa `sid.h`, generated
    `amdgfxregs.h`, Linux radeon `cikd.h`).
- **The oracle** `graphics/pm4/oracle/mesa_pm4.c` is ours (BSD):
  - it compiles `ac_cmdbuf_cp.c` from the Mesa checkout by path (`oracle/build.sh`, `MESA=…`,
    `MESA_BUILD=build-orbis` for generated headers) and copies nothing from it;
  - the only stub is `mesa_log`;
  - the result `tests/data/mesa_pm4.txt` is numbers with a header naming the Mesa commit (`fbae286fd75`).

## Sources of truth

| Fact | Source |
|---|---|
| Header: type [31:30], count [29:16], opcode [15:8], predicate bit 0, shader type bit 1, reset filter CAM bit 2, `PKT3_NOP_PAD`, `PKT2_NOP_PAD` | Mesa `src/amd/common/sid.h` (`PKT_*`, `PKT3_*`); Linux radeon `cikd.h` (`CP_PACKET_GET_*`, `PACKET0`, `PACKET3`, `PACKET3_COMPUTE`) |
| List of GFX7 opcodes | `cikd.h` `PACKET3_*` (66); `sid.h` `PKT3_*` with the marks "GFX6 only" / "GFX7+" |
| `SET_*_REG` windows | `sid.h` `SI_CONFIG_REG_*`, `SI_SH_REG_*`, `SI_CONTEXT_REG_*`, `CIK_UCONFIG_REG_*`; `cikd.h` `PACKET3_SET_*_REG_START/END` |
| `INDEX` in [31:28] of the first word of `SET_*_REG` | `ac_cmdbuf.h` `__ac_cmdbuf_set_reg_seq` |
| `IB_CONTROL`, `IB_BASE_LO` [1:0] = swap | `amdgfxregs.h` `S_3F3_*`; `cik.c` `cik_ring_ib_execute` (`gpu_addr & 0xFFFFFFFC`, `upper & 0xFFFF`, `VALID`, `vm_id << 24`) |
| `WRITE_DATA`, `WAIT_REG_MEM`, `EVENT_WRITE*`, `DMA_DATA` | `cikd.h` (field comments), `amdgfxregs.h` (`S_371_*`, `S_501_*`, `S_415_*`), `ac_cmdbuf_cp.c` |
| `ACQUIRE_MEM`, `SURFACE_SYNC` (GFX7) | `ac_emit_cp_acquire_mem`; 256 B units: `gfx7.json` `COHER_SIZE_HI_256B`, `COHER_BASE_HI_256B` |
| `RELEASE_MEM` on GFX7 = compute ring | `ac_emit_cp_release_mem` (`is_mec`), `sid.h` |
| Draw and dispatch bodies | radeonsi `si_emit_draw_packets`, radv `radv_emit_dispatch_packets`, `radv_dgc.c` (`DRAW_INDEX_OFFSET_2`) |
| `CLEAR_STATE` restores only context registers | `cik.c` `cik_get_csb_buffer`: the clear-state buffer contains only `SECT_CONTEXT` sections |

## Review log

Places in unemups4 are given as file and line in the source commit.

| # | Place in unemups4 | Finding | Action |
|---|---|---|---|
| 1 | `decode.rs` `guest_words` (l. 292), `decode_guest` (l. 338), `decode_submit_range` (l. 356); dependency on `ps4_core::kernel::arena_bounds` | Identity mapping: the guest VA is treated as a host pointer (`unsafe`), bounds come from a global arena. Breaks the S11 rule (chapter 09: guest address through the MAP table) | **fixed**: `Walker::new(bytes, base_va)`; the VA only labels items. Memory reads are behind the trait `resolve::Memory`, and the crate has no `unsafe` |
| 2 | `decode.rs` `Decoder::next` (l. 116–194) | `PKT3_NOP_PAD` (`0xFFFF1000`, `sid.h`: "header-only version") read as a NOP with a body of 16 384 words. In a buffer shorter than 64 KiB it gives `Truncated` and ends the walk, so the remaining packets are lost | **fixed**: `Item::NopPad`, one word |
| 3 | `decode.rs` `Pm4Packet::Type3` (l. 45–60) | Header bits 0–2 ignored: predicate, shader type (compute), reset filter CAM. In LN 16 647 packets have the compute bit: `SET_SH_REG` 10 466, `DISPATCH_DIRECT` 3918, `EVENT_WRITE_EOS` 2263 (MEASURED) | **fixed**: `Header::predicate`, `shader_type`, `reset_filter_cam`, `reserved_bits` |
| 4 | `decode.rs` l. 141–155 (Type-1) | Type-1 word skipped silently. The reason concerns one game (LN, a used-up ring) | **fixed**: `Item::Type1` is reported, and the walk goes on by one word. The policy belongs to the caller, with no per-game exceptions |
| 5 | `decode.rs` `Pm4Packet::{Type3,Type0}::count` | The `count` field holds the body length (`COUNT + 1`), and the name suggests the header's `COUNT` field. Easy to be off by one | **fixed**: `Header::count()` is the raw field, and `Header::body_len()` is the length |
| 6 | `decode.rs` `decode_bytes` (l. 203) | A buffer tail shorter than a word disappears without a trace | **fixed**: `Item::TrailingBytes` |
| 7 | `decode.rs` `GuestWords::{InPlace,Copied}` | Bodies as `&[u32]` need host alignment, so an unaligned buffer is copied. Byte order is implicit | **fixed**: `Words` over `&[u8]`, reads explicitly little-endian, no copy |
| 8 | `opcodes.rs` `mod op` (l. 23–61), `name` (l. 487) | Only 26 of the 66 GFX7 opcodes. Valid packets (`SET_BASE`, `DRAW_INDIRECT`, `COPY_DATA`, `SURFACE_SYNC`, `INDIRECT_BUFFER_CONST`, `ATOMIC_MEM`…) looked unknown. The values of those 26 are correct (READ, `cikd.h`) | **fixed**: full `cikd.h` table. GFX6-only opcodes (`CP_DMA`, `ONE_REG_WRITE`…) stay unknown, deliberately |
| 9 | `state.rs` `apply_set_reg` (l. 633) | Offset = whole `body[0]` (`wrapping_add`). The `INDEX` field [31:28] is not masked: Mesa `ac_cmdbuf_set_ctx_reg_idx(…, 2, …)` gives `0x200002a5` (MEASURED), and unemups4 would write register `0x2000_A2A5` instead of `0xA2A5` | **fixed**: `SetReg { offset: [15:0], index: [31:28], reserved: [27:16] }` |
| 10 | `state.rs` `apply_set_reg` | No check of the window end: a write past the end of the SH window (e.g. offset `0x3FF` with 2 values) lands in the SH bank under an index from another window | **fixed**: `RegError::PastWindow`, no write |
| 11 | `state.rs` `bank_mut` (l. 655) | An unknown base silently goes to CONFIG | **fixed**: type `Window`, no default branch |
| 12 | `state.rs` `clear_regs` (l. 644) | `CLEAR_STATE` zeroes four banks. CP restores the clear-state image, and that covers only context registers (READ: `cik_get_csb_buffer` stops at the first section that is not `SECT_CONTEXT`). The values are not zeros (e.g. `PA_SC_RASTER_CONFIG` per chip) | **fixed**: applies only to the context window. By default registers become unwritten (`None`), because we do not know the PS4 image; `ShadowRegs::set_clear_state` installs it |
| 13 | `state.rs` / `exec.rs` l. 431, 8596 | Type-0 packets are decoded but never reach the state (they only advance the counter) | **fixed**: `ShadowRegs::apply` applies Type-0 by absolute index. An index outside the windows gives `RegError::OutsideWindows` |
| 14 | `state.rs`: `RenderTargetRegistry`, `DepthTargetRegistry`, `CpDmaWrites`, `BoundShaders` (+ `bind_embedded_shader` for `sceGnmSetEmbedded*`), `GeometryPipeline`, snapshot recorder, `htile_cleared` | HLE and executor state, not registers. Some exists only for HLE paths | **removed** from this fragment. Comes back, if at all, with the executor and its own review |
| 15 | `opcodes.rs` `sh_reg`, `context_reg`, `uconfig`, `vgt_stages`, `di_pt`, `pgm_rsrc`, `reg::ALL_PIPELINE_REGS`, `reg_name`, helpers `gsvs_*` | Register catalogue for the HLE draw path. Not relevant to the decoder | **removed** from this fragment. It will come with the port of draw state derivation (bead proposal) |
| 16 | `emit.rs`, `trace.rs` | PM4 builder (1407 lines) and trace view | **removed**: tests build packets with `pkt3`/`pkt0` and the Mesa oracle |
| 17 | `exec.rs` `Walk::indirect_buffer` (l. 222), `MAX_IB_DEPTH = 8` | The jump reads the whole snapshot regardless of `IB_SIZE`. `CHAIN` always works like a call with return. Depth 8, while GFX7 has two IB levels. `INDIRECT_BUFFER_CONST` not distinguished | **fixed** in the new design: `Op::Jump` with `size_dw`, `chain`, `valid`, `swap`, `Engine::{Draw,Constant}`; `resolve()` distinguishes call and chain, `Limits::max_depth = 1` (IB1 → IB2) and a word budget against loops |
| 18 | `state.rs` `apply_set_reg` (empty `body`) | A `SET_*_REG` body without the offset word is a silent no-op | **fixed**: `Op::Short { need: 1 }` (every typed packet with a too-short body) |

Count: 18 findings; fixed 1–13, 17, 18 (15); removed 14–16 (3).

Checked and consistent (no findings):

- header field masks;
- Type-2 as one word;
- Type-0 with the dword index in [15:0];
- values of the 26 opcodes;
- window bases (`0x2000`, `0x2C00`, `0xA000`, `0xC000`);
- the bounded loop for runs of Type-1.

### Review of new fields against Mesa and the kernel

| Packet | Finding | Decision |
|---|---|---|
| Register windows | The kernel checks context up to `0x29000` and uconfig up to `0x31000`, Mesa up to `0x30000` / `0x40000`. `gfx7.json` has uconfig registers up to `0x31084` | ends from Mesa |
| `EVENT_WRITE_EOP` | Word 3 combines `ADDR_HI` [15:0] with `DST_SEL`, `INT_SEL` [25:24] and `DATA_SEL` [31:29]. The address must be masked. `INT_SEL`: the kernel describes 2 as "after write confirmation", Mesa emits 3 for the same. Celeste uses 2 (MEASURED) | raw fields, description of both |
| `RELEASE_MEM` (GFX7) | Compute ring only. Layout: event, sel, address lo/hi, data lo/hi (6 words, MEASURED from `ac_emit_cp_release_mem`) | `Op::EndOfPipe { release_mem: true }` |
| `EVENT_WRITE_EOS` | Word 3: `ADDR_HI` [15:0] + `DATA_SEL` [31:29]. The GFX7 graphics ring turns `PS_DONE`/`CS_DONE` into `BOTTOM_OF_PIPE_TS`, so the oracle takes this case from GFX8 (same layout GFX6–8). LN emits EOS with `CS_DONE` (2263×, MEASURED) | type `EndOfShader` |
| `INDIRECT_BUFFER` | `IB_CONTROL` [31:24]: the kernel writes `vm_id << 24`, and `cikd.h` also defines `CACHE_POLICY << 28`. These definitions contradict each other | only `IB_SIZE`, `CHAIN`, `PRE_ENA`, `VALID` have meaning; the rest stays raw in `control` |
| `DMA_DATA` | The `cikd.h` comment gives `DST_ADDR_HI [7:0]`, Mesa writes the full 32 bits | full word, no masking |
| `DISPATCH_INDIRECT` | Two layouts: graphics ring (2 words, offset from `SET_BASE`) and MEC (3 words, address) | `DispatchArgs::{Offset,Addr}` by length |
| `ACQUIRE_MEM` vs `SURFACE_SYNC` | On GFX7 in the graphics ring Mesa emits `SURFACE_SYNC`, and GNM emits `ACQUIRE_MEM` without the compute bit (Celeste 600/600, LN 43 531; MEASURED). Size and base in 256 B units. The LN bases (`0x221ca00` → `0x2_21CA_0000`) lie in the VA range of buffers from the same dumps (MEASURED) | both typed |
| `EVENT_WRITE` | LN uses `EVENT_INDEX = 7` for `FLUSH_AND_INV_CB_META` (46) and `FLUSH_AND_INV_DB_META` (44) (5260×, MEASURED). The kernel describes indices 0–6, and Mesa emits these events with index 0 | reported raw; **open** |
| `DMA_DATA` in Celeste | All 2516: `SRC_SEL = 3` (L2), `DAS = 1`, `DAIC = 1`, target `0x3022C` = `CP_DMA_READ_TAGS` (`gfx7.json`), 92–196 B (MEASURED). This is a write to a sink register, so probably a prefetch into L2 (ASSUMED) | shadow does not apply it (it is not `SET_*_REG`); a note for the executor |

## Second review (coordinator, `4791f2f`)

| # | Place | Finding | Action |
|---|---|---|---|
| S-1 | `tests/captures.rs` | Capture tests passed silently when data was missing, which gives false confidence in CI | **fixed**: the three tests have `#[ignore = "needs UNEMUPS4 (local captures)"]`, so `cargo test` shows them as ignored. Run: `UNEMUPS4=… cargo test --test captures -- --ignored` (described in `src/lib.rs` and in the test file). Missing `UNEMUPS4`, a path that is not a directory, or a directory without capture files make the test fail (MEASURED: `UNEMUPS4=/nonexistent` gives 3 failures) |
| S-2 | `src/packet.rs`, `decode_type3` | `Window::of_set_opcode(opcode).unwrap_or(Window::Config)`: a silent fallback, although unreachable (the same rule as S-2 in tiling) | **fixed**: `expect("of_set_opcode covers the four SET_*_REG opcodes")` |

## API

- `Walker::new(bytes, base_va)` / `Walker::at(bytes, base_va, start_dw)`: iterator of `Item`:
  - `Type3 { va, header, op }`, where `op: Op` is typed;
  - `Type0`, `Type2`, `NopPad`, `Type1`;
  - `Truncated` and `TrailingBytes` end the walk.
- `decode_type3(header, body)` gives one packet. `Op` has 28 variants, including:
  - `Other` for known opcodes without a layout;
  - `Unknown` for opcodes outside GFX7;
  - `Short` for a too-short body;
  - `Jump` for `INDIRECT_BUFFER`/`_CONST`.
- `ShadowRegs` is four windows with a "written" flag per register:
  - `apply(&Item)` takes `SET_*_REG`, Type-0 and `CLEAR_STATE`;
  - `get(index)`, `get_in(window, off)`, `iter(window)`, `set_clear_state(&[(off, val)])`.
- `resolve(mem, va, size_dw, &Limits, visit)` follows jumps through `Memory::read(va, &mut [u8])`.
  - A call returns to the packet after the jump. A chain replaces the current buffer at the same depth.
  - `INDIRECT_BUFFER_CONST` is reported but skipped, unless `follow_constant`.
  - Errors: `Memory`, `TooDeep`, `Budget`.
- `Window`: windows from `sid.h`, `locate(index)`, `of_set_opcode(op)`.

## Tests (MEASURED)

`cargo test`: 67 tests and 3 ignored (captures, see S-1); with
`UNEMUPS4=… -- --ignored` all 70 pass. `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` and
`cargo doc` are clean.

- `src/*` (32): header fields, windows, `Words` on unaligned bytes, typed packets, walker with
  VA, shadow (`INDEX`, end of window, Type-0, `CLEAR_STATE`), resolver:
  - a call returns;
  - a chain does not return;
  - depth limit;
  - a chain loop ends on the budget;
  - an unreadable target gives an error;
  - constant IBs are skipped.
- `tests/from_unemups4.rs` (20): ported tests of the decoder, opcodes and `apply_set_reg`. Tests of
  identity mapping are omitted, with the justification in the file. Tests of changed behaviour
  (Type-1, empty SET, `CLEAR_STATE`) check the new behaviour.
- `tests/mesa.rs` (15): 25 buffers from the Mesa oracle; each field compared with the parameter that
  went into the emitter. The test also checks that every case in the file has a check.
- `tests/captures.rs` (3): Celeste from the console (exact numbers above), LN, `scrape2` +
  `yellow-sky-scrape`. The files are read in place from the unemups4 checkout (`UNEMUPS4=…`). The tests are
  `#[ignore]` and fail without data rather than skip (S-1). The dumps do not contain VAs, so labels are counted from 0.

Opcode list of Celeste (MEASURED, 600 DCBs):

| Opcode | Count |
|---|---|
| `SET_CONTEXT_REG` 0x69 | 73 086 |
| `SET_SH_REG` 0x76 | 20 196 |
| `NOP` 0x10 | 15 902 |
| `SET_UCONFIG_REG` 0x79 | 3 056 |
| `DMA_DATA` 0x50 | 2 516 |
| `DRAW_INDEX_OFFSET_2` 0x35 | 1 798 |
| `DRAW_INDEX_AUTO` 0x2D | 658 |
| `CLEAR_STATE`, `INDEX_BUFFER_SIZE`, `INDEX_BASE`, `CONTEXT_CONTROL`, `INDEX_TYPE`, `NUM_INSTANCES`, `WAIT_REG_MEM`, `EVENT_WRITE_EOP`, `ACQUIRE_MEM` | 600 each |

LN adds `DRAW_INDEX_2`, `DISPATCH_DIRECT` (all with the compute bit), `EVENT_WRITE` and
`EVENT_WRITE_EOS`. No set contains `INDIRECT_BUFFER`, Type-0 or `PKT3_NOP_PAD` (MEASURED). The resolver
is therefore checked only on synthetic buffers and on Mesa's encoding.

DCB dumps from mesa-ps4 alone: I found none on this Mac (I searched `mesa-ps4`, `ps4-mesa-docs`,
`ps4-abi-console-run`, `orbis-compat`). Mesa's encoding is covered by the oracle.

Regenerating the Mesa data: `MESA=~/src/orbis-ports/mesa-ps4 graphics/pm4/oracle/build.sh` (clang,
a few seconds; objects in `~/src/orbkit-dev/obj/pm4-oracle`).

## Open

- **PS4 clear-state image** (finding 12): `CLEAR_STATE` leaves the context "unwritten" until we know
  the values that the Orbis kernel loads into CP.
- **Jumps on real data:** no capture contains `INDIRECT_BUFFER`. GNM has
  `callCommandBuffer`/`chainCommandBuffer`; a dump with the buffer's VA is needed.
- **Number of IB levels on Liverpool** (`Limits::max_depth = 1`): ASSUMED from GFX7 (IB1 from the ring,
  IB2 from IB1); to be confirmed.
- **`EVENT_INDEX = 7`** in LN: meaning unknown.
- **Markers in NOP bodies** (`0x6875000d`, `0x68752000`, `0x68750777`, `0x04380780`, bodies with embedded
  Type-3 headers) are kept raw; meaning unknown.
- **`DMA_DATA` to `CP_DMA_READ_TAGS`:** how to treat it in the executor (prefetch, ASSUMED).
