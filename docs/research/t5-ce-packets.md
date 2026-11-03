# GFX7 constant-engine packets and DMA (op-xe1.23)

2026-11-03. Branch `t5/ce-packets`. Runtime execution is synchronization-only
(`draws=None`) in the new packet integration tests. No console or QEMU run.

## Submission routing

`kernel/sys/compat/orbis/dev/gc/gc_exec.c` converts the submitted wrapper header
`0xc0023300` (`INDIRECT_BUFFER_CONST`) to protocol IB `kind=1`; DCBs retain
`kind=0`. Protocol v1 preserves the ordered descriptor list. The runtime's
`dump::execute_message` reads each descriptor's kind into `executor::Ib`.
`pm4::Jump::engine` also distinguishes nested CONST/ordinary indirect buffers.
The original executor retained the kind for validation/logging but completed
each root serially. An unsatisfied CE wait could not advance the following DE.

The supplied fault lines omit kind. `ib=0` denotes the descriptor index, not an
engine. Those lines alone cannot establish whether the measured LOAD root was
tagged incorrectly. Fault diagnostics now print kind explicitly.

## Public sources

- [AMD SI Programming Guide v2](https://www.x.org/docs/AMD/old/si_programming_guide_v2.pdf),
  sections 2.3 and 2.5: CE RAM transfers and the CE credit/comparison/DE counters.
- [AMD PAL CIK PM4 definitions](https://github.com/GPUOpen-Drivers/pal/blob/releases/amd-18.40/src/core/hw/gfxip/gfx6/chip/si_ci_vi_merged_pm4defs.h)
  (MIT), `PM4CMDCONSTRAMLOAD`, `PM4CMDCONSTRAMWRITE`, `PM4CMDCONSTRAMDUMP`,
  `PM4CMDDRAWPREAMBLE`, `PM4CMDINCCECOUNTER`, `PM4CMDINCDECOUNTER`,
  `PM4CMDWAITONCECOUNTER`, `PM4CMDWAITONDECOUNTERDIFF`, `PM4DMADATA`.
- [AMD PAL packet builders](https://github.com/GPUOpen-Drivers/pal/blob/releases/amd-18.40/src/core/hw/gfxip/gfx6/gfx6CmdUtil.cpp)
  (MIT), `BuildLoadConstRam`, `BuildWriteConstRam`, `BuildDumpConstRam`,
  `BuildIncrementCeCounter`, `BuildIncrementDeCounter`, `BuildWaitOnCeCounter`,
  `BuildWaitOnDeCounterDiff`, `BuildDmaData`.
- [AMD GFX7 driver](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/amd/amdgpu/gfx_v7_0.c):
  generic PC CIK `ce_ram_size` is 32 KiB. This is not Liverpool's capacity.
- [Public Liverpool CE capacity](https://github.com/shadps4-emu/shadPS4/blob/main/src/video_core/amdgpu/liverpool.h):
  `ConstantEngine::constants_heap` specifies 48 KiB. Only this factual device
  capacity was used; no implementation was ported from that GPL project.
- Mesa `src/amd/common/ac_cmdbuf_cp.c::ac_emit_cp_set_predication`,
  `PREDICATION_OP_CLEAR` / `V_201_CLEAR_PREDICATE` in sid.h, and
  `src/gallium/drivers/radeonsi/si_barrier.c::si_handle_common_barrier_events`,
  `V_028A90_PIPELINESTAT_START` / `V_028A90_PIPELINESTAT_STOP` in gfx7.json:
  public sources for the additional state forms found by the private audit.
- Mesa (MIT): [sid.h](https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/common/sid.h),
  `PKT3_LOAD_CONST_RAM`, `PKT3_WRITE_CONST_RAM`, `PKT3_DUMP_CONST_RAM`,
  `PKT3_INCREMENT_CE_COUNTER`, `PKT3_INCREMENT_DE_COUNTER`,
  `PKT3_WAIT_ON_CE_COUNTER`, `PKT3_DMA_DATA`;
  [pkt3.json](https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/registers/pkt3.json),
  generating `S_501_SRC_SEL`, `S_501_DST_SEL`, `S_501_CP_SYNC`,
  `S_415_BYTE_COUNT`, `S_415_SAS`, `S_415_DAS`, `S_415_SAIC`, `S_415_DAIC`;
  [gfx7.json](https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/registers/gfx7.json),
  register addresses.
- Mesa usage: `src/gallium/drivers/radeonsi/si_cp_dma.c::si_emit_cp_dma` and
  `src/amd/vulkan/radv_cp_dma.c::radv_cs_emit_cp_dma` emit memory copies, inline
  fills and synchronization. `S_415_BYTE_COUNT` applies before GFX9;
  `V_501_DATA` and `V_501_SRC_ADDR_USING_L2` distinguish fill and L2 source.
  The modern Mesa paths inspected do not exercise CE counters; AMD's builders
  supply that ordering contract.

## Packet behavior

All CE RAM transfers use byte offsets and dword counts. LOAD requires 32-byte
source/offset alignment and a multiple of eight dwords. WRITE and DUMP require
four-byte offset alignment; DUMP also needs a four-byte aligned destination.
The executor checks the entire Liverpool 48 KiB range, tracks initialized words,
and keeps RAM per context across submits. The initial generic PC CIK 32 KiB
limit was incorrect for this device; the private LOAD audit exposed that error,
and the public Liverpool capacity above supplies the corrected limit. It faults on dumping unwritten RAM.

The measured LOAD `[0xe0000c00, 15, 256, 0]` reads 1024 bytes from
`0xfe0000c00` into CE offset zero through MAP.

DRAW_PREAMBLE `[1, 255, 0]` updates register dword indexes `0xc242`, `0xa2aa`,
`0xa2d6`: VGT_PRIMITIVE_TYPE, IA_MULTI_VGT_PARAM, VGT_LS_HS_CONFIG. It is state
setup and does not increment either executed or skipped draw counts.

CE increment creates a credit and advances CE_COMPARE_COUNT. DE's CE wait
requires a credit, then consumes it. DE increment follows completed preceding
draws. CE's difference wait requires `CE_COMPARE_COUNT - DE_COUNT < DIFF`.
The scheduler preserves FIFO order in each engine, suspends blocked IB stacks
without advancing the packet cursor, and advances the other engine. No progress
on either engine produces a packet fault. Waits do not consume the dword budget
again. Cache synchronization controls use the existing publication barrier.

## Corrected measured DMA fixtures

The owner corrected the initially supplied truncated command on 2026-11-03.
The measured packet header is `0xc0055000`; control is `0x60000000`, source high
word is `0x8`, destination is the CP_DMA_READ_TAGS register, and commands have
DAS=1, DAIC=1 and DIS_WC=1. Source selection is L2; destination selection is the
register address space with no address increment. These are reads into the
hardware sink, with no memory destination and no LABEL event from DMA itself.

| Owner-supplied source low | Command | Byte count |
|---|---|---:|
| `0x03400000` | `0x2820005c` | 92 |
| `0x03400100` | `0x28200064` | 100 |
| `0x0366f700` | `0x282000ac` | 172 |
| `0x0366f800` | `0x282000c4` | 196 |
| `0x04c47f00` | `0x28200064` | 100 |
| `0x31ae5900` | `0x282000b4` | 180 |

The register sink requires DST_SEL=0, DAS=1, DAIC=1 and register address
`0x3022c`. It consumes the complete source range through MAP and faults if any
source fragment is missing or unreadable. No destination memory MAP is needed.
The corrected fixtures agree with `docs/research/port-pm4.md:139`.

The old `0x0403333c` command remains exclusively as a **synthetic** memory-copy
regression: SRC_SEL=3, DST_SEL=0, DAS=0, DAIC=0, 209724 bytes. It still needs a
fully mapped writable destination; it is not a measured Celeste packet.
Memory copies and inline fills also use MAP. Full destination validation occurs
before any DMA store. Unknown registers, GDS, swaps, reserved forms and all
other unimplemented packets remain faults. DMA completion is synchronous, also
satisfying CP_SYNC and RAW_WAIT ordering.

## Private static audit (2026-11-03)

Input files remain outside the repository under the owner-supplied
`c31ibs/opgpu-ibs/` directory. No private files were copied into the repository;
private packet bodies were neither copied nor printed. The audit used the rebuilt `opgpu_pm4::Walker`/typed decoder and
checked header flags, exact body lengths, engine restrictions, register-window
writes/indexing, CE ranges/alignment, DMA controls/selectors/alignment,
WRITE_DATA and EOP selectors, and wait-control forms against the executor.
Only packet counts, headers/opcodes, offsets, and rejection categories were
reported. Fault-00 was checked as CE, the others as DE, per the supplied context.
No indirect GPU addresses were dereferenced, and no IB was executed.

| File | Packets | Rejected before this follow-up | Rejected after |
|---|---:|---|---:|
| fault-00 | 48 | 16 LOAD_CONST_RAM (`0x80`, header `0xc0038000`), byte offsets 640 through 940 in steps of 20: previous RAM bound | 0 |
| fault-01 | 290 | None | 0 |
| fault-02 | 70 | SET_PREDICATION (`0x20`, header `0xc0012000`) at byte 768: clear predicate; EVENT_WRITE (`0x46`, header `0xc0004600`) at byte 780: pipeline-statistics stop | 0 |
| fault-03 | 236 | None | 0 |
| fault-04 | 70 | Same two forms/headers/offsets as fault-02 | 0 |
| fault-05 | 202 | None | 0 |

All 916 packets now pass dispatch-form checks. The predicate-clear packet records
predication disabled. Pipeline-statistics start/stop changes collection state
following preceding draws; samples/queries still fault, without invented counter
values. Active predicate forms still fault. Reserved event controls are retained
by the decoder and rejected rather than discarded.

The audit does not prove mapping validity, source contents, wait satisfaction,
IB descriptor kinds on the wire, shader execution or successful title progress.
The new regression fixtures for predicate/statistics controls and RAM bounds are
synthetic and derived from the public sources above, not extracted private bodies.

## Validation

Commands used `RUSTC_WRAPPER=` because the configured sccache wrapper cannot run
inside this sandbox. All cargo commands used `--offline`.

`cargo test --manifest-path graphics/<crate>/Cargo.toml`:

| Crate | Passed | Ignored | Result |
|---|---:|---:|---|
| pm4 | 76 | 3 | Pass |
| runtime | 196 | 107 | Pass |
| drawstate | 46 | 2 | Pass |
| tiling | 23 | 1 | Pass |
| surface | 11 | 2 | Pass |
| gcn | 59 | 3 | Pass |
| vulkan | 21 | 4 | Pass |
| transport/vhost | 30 | 1 | Pass |
| gcn-spirv | 7 | 0 | Two buffer_formats GPU tests fail at prerequisite creation: ERROR_INCOMPATIBLE_DRIVER; subsequent binaries not run |

`cargo test --manifest-path graphics/gcn-spirv/Cargo.toml --no-run` passes for
all its test binaries, including on this follow-up rerun. The earlier retry of
buffer_formats with
`OPGPU_VULKAN_LIB=/opt/homebrew/lib/libMoltenVK.dylib` produces the same prerequisite
error. GPU differential results are therefore unavailable here. The deprecated
`graphics/tools/replay` crate, which depends on the unemups4 checkout, was not
built. No external capture tests were enabled.

New tests cover each requested packet, all six corrected measured DMA fixtures
(including fragmented readable sources and missing/read-protected tails), the
synthetic memory DMA, predicate clear, statistics controls and strict sampling /
active-predicate rejection, Liverpool upper-RAM bounds, and both directions
of CE/DE waits with a reused constant slot, nested wait resumption and exact work
budget, deadlock with no following EOP, context isolation/persistence, RAM bounds,
alignment, MAP permissions and fragmentation, DMA copies/fills/fixed addresses,
explicit register sinks, and strict unsupported forms. Both modified crates
pass `cargo fmt --check`; `git diff --check` passes.
