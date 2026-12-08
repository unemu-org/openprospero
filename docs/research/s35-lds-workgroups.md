# S35 batches 8a/8b: LDS and workgroup barriers for compute

2026-12-08. Target implementation on `port/s35-lds`, based on `main` with batch 6
(`docs/research/s35-compute-launch.md`). No architecture or ADR files changed. No commits,
merges, pushes, VMs, board runs, private captures or Sony bytes.

Graphics-queue compute dispatches (the batch 6 interpreter path) now admit an LDS
allocation (`COMPUTE_PGM_RSRC2.LDS_SIZE`), the DS read/write/atomic forms listed below and
`s_barrier`. The waves of one workgroup share one LDS allocation and run cooperatively up to
each barrier. Graphics draws are unchanged: the recompiler (`gcn-spirv`) still refuses DS
("LDS (port 8f)") and the graphics ABI still refuses barriers; GFX7 legacy GS does not use
on-chip LDS, so no graphics shader needs it.

## Provenance (ADR-008)

Discovery pointers came from `/private/tmp/op-s37/S35-UNEMUPS4-COVERAGE.md` (batches 8a and
8b: unemups4 `recompile.rs:13503` DS forms, `:13397` DS_ADD_RTN_U32, `:5551` barrier with
divergence refusals). No unemups4 source was opened for this work and none is a build or
test dependency. Retained from the audit: the requirement list (DS forms, M0 bounds, barrier,
divergent-barrier rejection, contended atomics with unique returns). Nothing else.

Primary sources, all read locally:

- AMD "Sea Islands Series Instruction Set Architecture" (2013), `oracles/amd/ci-isa.pdf`:
  3.6.1 (LDS out of range: "Writes out-of-range are discarded ... Reads return the value
  zero"; limit `MIN(lds_size, m0)`), 3.7 (M0 for indexed LDS: `{15'h0, size[16:0]}`),
  3.11 (an "LDS alignment error" is a memory violation), 4.3 (work-groups and S_BARRIER:
  "Any wavefront can terminate early using S_ENDPGM, and the barrier is considered satisfied
  when the remaining live waves reach their barrier instruction"), 9.4 (out-of-range policy),
  10.3 (DS addressing: `LDS_Addr = LDS_BASE + VGPR[ADDR] + {OFFSET1,OFFSET0}`; double-address
  forms use per-offset units; "the size sent to LDS is MIN(M0, LDS_SIZE)"; equal offsets:
  "only one read or write ... uses only the first DATA0"), table 12.7 (DS operations), 13.5
  (13-36, the DS opcode table with `DS_MSKOR_B32 = (DS[A] & ~D0) | D1`).
- AMD Southern Islands ISA (`si-isa.pdf`, the same barrier text in 4.3 and the same MSKOR
  correction in its chapter 13) and RDNA2 ISA (`rdna2-isa.pdf`: MSKOR pseudo-code
  `MEM[ADDR] = (MEM[ADDR] & ~DATA) | DATA2`; S_BARRIER "If some waves in the threadgroup have
  already terminated, this waits on only the surviving waves").
- Mesa `fbae286fd756` (`~/src/orbis-ports/mesa-ps4`): `ac_shader_util.h:370`
  (`lds_encode_granularity` 512 bytes on GFX7), `ac_gpu_info.c:332` (64 KiB per workgroup;
  both already in `graphics/drawstate/src/launch.rs`), ACO `aco_isel_helpers.cpp:357`
  (`load_lds_size_m0`: M0 = 0xffffffff before GFX9 DS instructions),
  `aco_select_nir_intrinsics.cpp:2945` (`visit_load_shared`: alignment requirements of the
  DS forms it selects).
- LLVM AMDGPU in `freebsd-src/contrib/llvm-project` (`03d26200a599`):
  `SIISelLowering.cpp:1808-1900` (DS alignment: 8 bytes for `ds_read/write_b64`, 16 bytes
  for B96/B128 on GFX8 and older), `GCNSubtarget.h:494` and `AMDGPUISelDAGToDAG.cpp:1182`
  (`hasUsableDSOffset`: on Sea Islands the offset folds into any base, so the address sum
  is taken modulo 2^32).
- LLVM 21 `llvm-mc -mcpu=gfx701` assembled every authored kernel; nothing was compiled or
  linked as C.

## Semantics

| Item | Rule | Basis |
|---|---|---|
| LDS size | `LDS_SIZE * 512` bytes per workgroup, at most 65536 (larger is the existing launch error) | Mesa `ac_shader_util.h:370`, `ac_gpu_info.c:332` |
| Address | `VGPR[ADDR] + {OFFSET1,OFFSET0}` modulo 2^32; READ2/WRITE2/WRXCHG2 use `OFFSETn * size` (`* 64` for ST64) | CI 10.3, table 12.7; LLVM `hasUsableDSOffset` |
| Bound | `min(LDS_SIZE, M0[16:0])`; an access that ends past it reads 0 or is dropped whole | CI 3.6.1, 3.7, 9.4, 10.3 (Q-lds-m0-bits for bits 31:17) |
| Alignment | address a multiple of 1/2/4/8 bytes (B8/B16/B32 and atomics/B64), 16 for B96/B128 | CI 3.11 lists the violation without data; LLVM alignment rules. Misalignment is a named `Unsupported` error (Q-lds-unaligned) |
| Equal offsets | WRITE2*: only DATA0 is written; READ2*/WRXCHG2* with equal offsets are a named error (destinations not defined) | CI 10.3 |
| MSKOR | `(old & ~D0) \| D1` | CI 13-36, SI chapter 13, RDNA2 (Q-ds-mskor) |
| Atomics | each lane's read-modify-write completes before the next lane's; lanes in lane order | one DS instruction is executed lane by lane (Q-ds-lane-order for the lane-to-value assignment) |
| Initial LDS | zero for every workgroup | hardware contents are undefined; zero is the deterministic choice, no launch input supplies LDS |

Admitted DS opcodes (names without `ds_`): `read_b32/u8/i8/u16/i16/b64/b96/b128`,
`read2_b32/b64`, `read2st64_b32/b64`, `write_b8/b16/b32/b64/b96/b128`, `write2_b32/b64`,
`write2st64_b32/b64`; 32-bit atomics with and without return: `add/sub/rsub/inc/dec_u32`,
`min/max_i32`, `min/max_u32`, `and/or/xor_b32`, `mskor_b32`, `cmpst_b32`; return-only
`wrxchg_rtn_b32`, `wrap_rtn_b32`, `wrxchg2_rtn_b32`, `wrxchg2st64_rtn_b32`; `nop`. Every LDS
access reads M0 for definite initialization (M0 is never a launch input), plus its address,
data and destination VGPRs. Still refused by name: GDS, `ds_swizzle_b32` (cross-lane), 64-bit
and float DS atomics, `*_src2_*`, GWS, append/consume/ordered count, `condxchg32`,
`wrxchg2_rtn_b64`, buffer-to-LDS loads, `lds_direct` operands, TG_SIZE reads.

## Review 2 bounds audit (2026-12-08)

Review 2 part B (`/private/tmp/op-s37/s35-queues-lds-rr.txt`) found that B96/B128
writes still committed their in-range dword prefix. The prior review had fixed the
corresponding reads separately. Both now use the same `Exec::lds_access` helper as every
other admitted DS memory instruction. There are no per-opcode bounds checks left in the
execution branches. `LdsAccess` exposes a memory range only for a complete in-range value;
its shared read/write methods return all-zero dwords or discard the value otherwise.

The audit covers all 140 entries of the GFX7 DS opcode table: 54 admitted memory forms,
two interpreter forms without LDS memory accesses (NOP and SWIZZLE), and 84 refused forms.
The bounds and access granularity come from CI ISA 3.6.1, 9.4, table 10.3 and table 12.7:

| Forms | Addressed value and alignment | In range | Partial or wholly out of range |
|---|---|---|---|
| READ_U8/I8/U16/I16/B32/B64/B96/B128 (8) | 1/2/4/8/12/16 bytes; alignment 1/2/4/8/16/16 | Read the entire value; narrow signed reads sign-extend | Zero every destination dword of the value |
| WRITE_B8/B16/B32/B64/B96/B128 (6) | Same value widths and alignment as reads | Write the entire value | Discard the entire value, including any in-range prefix |
| ADD/SUB/RSUB/INC/DEC_U32, MIN/MAX_I32/U32, AND/OR/XOR/MSKOR_B32, CMPST_B32, each with and without RTN; WRXCHG_RTN_B32, WRAP_RTN_B32 (30) | One 4-byte value, aligned to 4 | Read old, perform operation, write new; return old for RTN | Read/return zero and suppress the memory write, including a CMPST comparing equal to zero |
| READ2/READ2ST64_B32/B64 (4) | Two independent 4/8-byte values, each naturally aligned | Read each value independently | Zero only the invalid value; preserve a valid sibling, in either offset order |
| WRITE2/WRITE2ST64_B32/B64 (4) | Two independent 4/8-byte values, each naturally aligned | Write each value independently | Discard only the invalid value; preserve a valid sibling, in either offset order |
| WRXCHG2/WRXCHG2ST64_RTN_B32 (2) | Two independent 4-byte values, aligned to 4 | Read and replace each value, return its old contents | Return zero and suppress the write only for the invalid value |

For every value the helper first checks alignment, then classifies the half-open interval
against `limit = min(allocated LDS bytes, M0 & 0x1ffff)`: start at or beyond limit is out;
start below limit with fewer than the required bytes remaining is partial; otherwise it is
in range. Subtracting start from limit avoids overflow in the end calculation. A single
form concatenates OFFSET1:OFFSET0 as a byte offset. Paired forms scale each offset by the
value width (another factor of 64 for ST64); each effective address wraps modulo 2^32
before checking bounds. The two values are not one span covering the gap between addresses.
Equal WRITE2 offsets write only DATA0. Equal READ2/WRXCHG2 offsets retain the existing named
refusal because the destination behavior is undefined. Misalignment retains its named
refusal even when the value would also be out of range.

CI 3.6.1 explicitly leaves writes undefined when SIZE is not a multiple of write-data-size.
Whole-value discard at those limits is the interpreter's deterministic policy, including
the review's M0=8/B96/B128 reproduction; it is not a claim about a guaranteed hardware
result for that undefined case. The tests distinguish this policy from the ISA's ordinary
zero-read/discard-write behavior. Partial physical allocations in interpreter API tests
also exercise defensive handling; real workgroup allocations use 512-byte units.

The 84 refused forms are all remaining table entries: 64-bit and floating atomics (including
CMPST and WRXCHG2/ST64 B64), SRC2 operations, CONDXCHG32, GWS, append/consume/ordered-count.
They still fail by name before lane execution, including EXEC=0 and zero LDS/M0. GDS is
refused for every DS opcode. NOP and interpreter SWIZZLE do not use the bounds helper:
neither touches the LDS banks (table 12.7). Compute admission continues to refuse SWIZZLE.

`graphics/gcn/tests/lds_bounds.rs` independently specifies all 54 memory opcodes, their
widths/strides, and literal expected values (including every supported atomic operation).
Its seven tests cover each form against both M0 and the physical allocation: exact ends,
every partial-byte prefix, wholly out-of-range values, zero size, nonzero base and offsets,
the 512-byte and 64 KiB allocation edges, M0 high bits, and effective-address wrap. Paired
forms include separated addresses, reversed offsets, and a valid second value following
an invalid first. Additional cases cover CMPST hit/miss/zero comparison, equal offsets,
misalignment, inactive lanes, and all 84 refusals plus GDS and nonmemory forms. Memory
cases compare every LDS byte and VGPR/lane to catch prefix writes and stray destinations.
The review reproduction failed before the fix and passes afterward. The existing wide-read
regression and 296-program known-answer suite remain unchanged and pass.

## Scheduling model

`graphics/runtime/src/compute_lds.rs`. Waves of a workgroup are built as before (64 lanes,
X fastest, partial last wave) and run in rounds: each live wave, in wave order, runs with
`opgpu_gcn::interp::run_until_barrier` until `s_endpgm` or its next `s_barrier`, which stops
the wave and returns the position after it. The group's LDS buffer is moved into the running
wave and back (`mem::take`, no copy). After a round every live wave has ended or waits at a
barrier, so the barrier is satisfied (ended waves no longer count, CI 4.3) and the next round
resumes the waiting waves. The group ends when a round finishes with no wave at a barrier.

- One wave runs at a time, so every DS instruction is atomic within the workgroup and all
  LDS writes before a barrier are visible after it. Global memory keeps batch 6's serial
  transaction (writes forwarded, committed after the dispatch).
- Waves of one round that wait at different `s_barrier` instructions fault with
  `compute divergent s_barrier: wave i waits at dword a, wave j at dword b`. The hardware
  counts barrier arrivals without comparing PCs; this strict rule refuses programs that would
  pair different barrier instructions rather than guess that they mean it.
- No hang: every round executes at least one instruction of every live wave and the
  dispatch-wide budget (1,000,000 instructions, barriers included) bounds all rounds; an
  endless barrier loop ends in `StepLimit`. A barrier inside a subroutine is a named
  interpreter error (compute calls are refused anyway).
- LDS clearing is budgeted: `groups * LDS bytes <= 256 MiB` per dispatch, else
  `compute LDS budget exhausted` before any execution.

Interpreter hook (`graphics/gcn/src/interp/mod.rs`): `run_until_barrier(wave, program, env,
Resume)`, `Stop::{End, Barrier { offset, resume }}`, `Resume::ENTRY`, `InterpError::BadResume`.
`interp::run` is unchanged for every other caller (`s_barrier` stays a single-wave no-op).

## Tests

- `graphics/gcn`: 21 new known-answer cases in `oracle/interp_cases.py` (296 cases; MSKOR,
  B8/B16/U8/I16, B64, B96/B128, WRITE2/READ2ST64 B64, equal offsets, misalignment, M0 bits,
  partial out-of-range, WRXCHG/WRXCHG2ST64/WRAP/CMPST/MAX/MIN, same-address returns, an
  unimplemented opcode with EXEC 0); three `interp_api` tests for `run_until_barrier`
  (resume positions and instruction count equal an uninterrupted run, barrier in a
  subroutine, foreign resume).
- `graphics/runtime/tests/compute_lds.rs`, 15 tests with authored kernels
  (`tests/support/lds/*.s`, encodings `*.inc`): four-wave tree reduction over four
  workgroups (with reads past the allocation), Hillis-Steele prefix sum (negative neighbours
  read zero), 16x16 transpose across waves and its negative control without the barrier,
  WRITE2/READ_B64/READ2 pairs across waves, contended ADD_RTN/MAX/WRXCHG_RTN with unique
  returns for 100 (partial wave), 256 and 512 threads, divergent barrier fault, early-ending
  wave in either position, endless barrier loop, LDS_SIZE/M0 bounds including LDS_SIZE = 0,
  fresh allocation per group, misalignment fault, LDS budget and LDS_SIZE > 64 KiB, named
  refusals (GDS, 64-bit and float atomics, swizzle, undefined M0, undefined address VGPR,
  VGPR allocation), and one kernel running every admitted form once against table 12.7.
- `graphics/runtime/tests/compute.rs`: the three refusal rows that LDS/barrier made
  obsolete now test LDS_SIZE > 64 KiB, GDS and undefined M0.
- `graphics/gcn-spirv/tests/differential.rs`: case counts updated (LDS refused by the
  recompiler 12 -> 29, refused by both 6 -> 10). Needs Vulkan; not run on this host.

## Proposed architecture amendment for the supervisor

For chapter 09, with batch 6's amendment: compute workgroups execute on the interpreter with
one zero-initialized LDS allocation per group (`LDS_SIZE * 512` bytes) and cooperative wave
rounds at `s_barrier`; a barrier is satisfied when every live wave has arrived or ended;
waves at different barrier instructions are a named fault. DS bounds follow
`min(LDS_SIZE, M0[16:0])`; misaligned DS addresses, GDS and DS forms outside the admitted
set are named faults. The recompiler keeps refusing DS.
