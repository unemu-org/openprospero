# Port from unemups4: GCN → SPIR-V recompiler, fragment 8d (scalar memory and buffers)

Fourth piece of port 8 (`op-bmr.36`).
- Design: `docs/research/port-gcn-spirv-design.md`, principle 5 and the table of pieces.
- Decisions: chapter 09, "Shaders": buffers by address (O-1, owner decision 2026-10-18) and the per-wave
  model v2 "shrink-only" (`docs/research/port-gcn-spirv-8c.md`).
- Date: 2026-10-18. Branch `port/gcn-spirv-8d` from `c02c87a`.

Status: **design accepted by the coordinator and implemented.** Coordinator decisions:

- R-M5 stays a boundary ASSUMED. The ABI test reports it instead of conformance.
- R-M4: atomics are a named error (separate coordinator bead).
- Page table accepted with conditions (a)–(c).
- The LLVM set with buffers enters 8d.
- Interpreter fixes go in separate commits.

Results: section "Implementation and measurement" at the end.

Legend:
- **MEASURED**: run here (M5 Pro, MoltenVK 1.4.2, corpora from the repo and from unemups4);
- **READ**: read in the source (the Sea Islands ISA guide `ci-isa.pdf`, `gcn::interp`, the protocol
  `graphics/protocol/SPEC.md`);
- **ASSUMED**: inference or hypothesis without measurement.

## Scope

| Group | Instructions | 8d |
|---|---|---|
| SMRD | `s_load_dword{,x2,x4,x8,x16}`, `s_buffer_load_dword{,x2,x4,x8,x16}`, immediate offset (dword), SGPR offset (byte) and CI literal (dword) | yes |
| SMRD | `s_dcache_inv`, `s_dcache_inv_vol` | yes, no effect (below) |
| SMRD | `s_memtime` | named error |
| MUBUF | `buffer_load/store_{byte,ubyte,sbyte,short,ushort,sshort,dword,dwordx2,x3,x4}`, `buffer_load/store_format_{x,xy,xyz,xyzw}` | yes, as `gcn::interp` |
| MTBUF | `tbuffer_load/store_format_{x,xy,xyz,xyzw}` | yes, formats from the table below |
| MUBUF | `buffer_atomic_*` | named error in 8d (reason below) |
| MUBUF | `buffer_wbinvl1`, `buffer_wbinvl1_vol` | yes, no effect |
| Modes | `addr64`, `lds`, `tfe` | named error (as the interpreter) |
| Modes | `glc`, `slc` on load/store | no effect (cache policy) |

- READ: GFX7 has no scalar stores. The SMRD opcode list (guide 7.1, table 7.1) covers only reads,
  `s_dcache_inv*` and `s_memtime`; `s_buffer_store` appears only in GFX8.
- The only "once per wave" effect is therefore the scalar reads. They have no side effects, and their
  result already carries a region tag (8c, R-f).

## Memory invariant (first)

**INV-M.** Memory after the program (and every result that the program reads from it) is the same as after
the execution of the wave in hardware, under four conditions:

- each invocation performs the memory accesses of its lane in program order;
- no lane reads what another lane of the same wave wrote in the same program (R-M1);
- no lane writes a byte that another lane earlier in the program read with a vector read (R-M6,
  review A1; the detector reports both directions, round 2 T6);
- the scalar read completes in all invocations of the wave before any of them writes (R-M7, review A1).

These are enforced by the construction rules R-M1–R-M4 and R-M7. The boundaries accepted as an assumption,
named and reported by the ABI test, are R-M5 and R-M6.

- **R-M1: a read after a write is a named error.** A scalar read, a vector read and an atomic that may
  execute after a vector write or an atomic in the same program is a named error.
  - Mechanism: the fact `Flow::stored` (bool). Each write sets it, a merge combines it by OR, and `covers`
    compares it in the loop header (a write in a loop also reaches the read at the start of the next turn).
  - Reason: in hardware all lanes perform the write before the read, while the invocations in the model
    have no order between themselves. A read by another lane could see old data.
  - For a scalar read it is even worse: the invocations could read different SGPR values, which the model
    treats as common to the wave, and that breaks INV from 8c.
  - Cost (MEASURED, corpus scan): 0 programs. In 60 programs with memory (25 cases of `interp_cases`,
    35 unemups4 programs) no read follows a write.
- **R-M2: a vector write only under its own exact EXEC bit.** The same applies to every vector access,
  including a read, because a read may end in an error.
  - A lane outside EXEC does not touch memory, as in the interpreter, which skips lanes outside EXEC.
  - Inside a region the bit is exact per INV (8c). Outside a region the bit is common to the wave, or a
    `Lane` with an exact bit, and a foreign EXEC is a named error (rule C6).
- **R-M3: scalar read in a region.** The result gets a region tag (already works: `Ctx::done`).
  - The base address, V#, SOFFSET and M0 are read strictly. SMRD is not a scalar consumer (`Ctx::at`), so a
    foreign SGPR used as an address is a named error.
  - Intended over-refusal (8c): each invocation would compute the address from its own, stale copy and could
    get an error that the hardware does not have.
- **R-M4: atomics are a named error in 8d.**
  - An atomic with return (`glc`) gives each lane a value that depends on the order of the lanes, which the
    guide does not specify. The interpreter takes lanes one by one, 0..63.
  - Atomics without return with a single commutative operation could be proven, but the corpora do not have
    them (MEASURED: only two cases in `interp_cases`, both with `glc`).
  - In line with ADR-010 I postpone them to the first game that needs them.
- **R-M5 (ASSUMED, named boundary): lanes do not write the same byte.**
  - Two lanes that write the same byte in one or two instructions are, in the source language of the shader,
    a race without a barrier. Their order within one instruction is undefined in hardware (ASSUMED; a
    question for the console).
  - The translation preserves the order within a lane, not between lanes.
  - The strict version, for decision: a write that may execute after another write (also through a back edge)
    is a named error. Cost today (MEASURED): 0. The only programs with several writes (`ds_b64_cs`,
    `ds_lds_cs`, `divergent_lds_cs`, `wave_reduce_cs`) fail anyway on LDS (8f) or on operations between lanes.
    In games the cost would be high (many UAV outputs).
- **R-M6 (ASSUMED, named boundary; review A1 (a), round 2 T6): a lane does not write a byte that another lane
  reads earlier in the program with a vector read.** On the host the pair may execute in any order, so the
  detector reports both directions: a write of a byte that another lane has already read (WAR), and a vector
  read of a byte that another lane has already written (RAW on the host: the write executed first).
  - On the host, invocations from different SIMD groups (lanes 0–31 and 32–63) have no order, while in hardware
    each lane reads before any lane writes.
  - Without a barrier this is, in the source language, a race, so it is a boundary, not a rule.
  - The owner map in the ABI test also records the readers (a lane mask per byte). A write to a byte read by
    another lane, or a read of a byte written by another lane, is a "MODEL BOUNDARY". Both sides of the pair
    are checked, so the order on the host does not matter.
- **R-M7 (rule; review A1 (b)): scalar read in a program with a vector write.**
  - A scalar read must give the wave's value in every invocation (INV 4 from 8c). One wave reads `s_load`, and
    then one lane writes: in hardware that is a correct program, not a race.
  - In a program that has a vector write (`Ctx::stores_possible`, a review of the program and its
    subroutines), after each scalar read stands a control and memory barrier over the wave
    (`HostAbi::wave_barrier`).
  - Conditions, otherwise a named error:
    - level 0, i.e. outside the per-lane region;
    - no instruction that may stop only some lanes precedes the read (`Flow::lane_fault`: a vector memory
      access, `v_div_scale`, `v_div_fmas`, and since review round 3 (C1) also a scalar read under per-lane
      control flow);
    - a stage with a barrier over the wave: compute, where the work group is exactly one wave of 64
      invocations. VS and PS have no barrier, so there it is a named error.
  - **Proof:**
    - At level 0 each invocation takes the same path (wave decisions), so each performs the read and reaches
      the barrier.
    - An earlier runtime error could stop all of them at once (a scalar read at level 0, a subroutine
      invocation), because `lane_fault` excludes the rest. A scalar read stops all lanes at once only at
      level 0; inside a per-lane region only invocations of that region execute it (review round 3, C1:
      previously this sentence was missing, and `s_barrier` behind such a region was emitted).
    - A barrier with acquire-release semantics on buffer memory in the work-group scope therefore orders every
      read before every write after it.
    - A write before a read is rejected by R-M1.
    - I chose a barrier after each scalar read, not before the first write, because the write may stand in a
      per-lane region, where a barrier may not be placed.
- **Runtime error during an access.** An invocation reports an error through the error word and stops
  (`Ctx::fault_stop`, 8c). The interpreter then stops the whole wave.
  - Other invocations of this wave may already have written something, and the parked ones resume after the
    region.
  - Therefore memory and state after an error are undefined (policy S2 from 8c). The executor reports a
    dispatch error.
  - The differential test then compares only the error words: each lane separately, with a one-lane
    interpreter run, i.e. with the same per-lane model.
  - A lane parked in the region does not perform the scalar read there, so it does not report its error. The
    one-lane interpreter run does not perform it either (EXEC = 0 in the test), so both sides agree.

## How VA becomes a pointer

**Translation in the shader through a page table, via `bufferDeviceAddress`.**

- At compile time the V# is not known (O-1), so the address is created at run time. The host does not know
  which ranges the dispatch will use.
- The executor builds a page table from the `MAP`/`UNMAP` messages and gives the shader its address, the BDA
  (`u64`). The table entries are BDA addresses of the guest's memory pages. The executor already holds this
  memory as a buffer (chapter 09: the runtime reads process memory only through `MAP`).
- **Granule: 16 KiB**, an Orbis page (S07, READ). `MAP` ranges from `gc` have this alignment (ASSUMED; S07
  measures the behaviour of `mmap` and `MAP_FIXED` at 16 KiB).
- **Two levels above the 40-bit GPU VA** (protocol: 40-bit GPU address space, READ):
  - L1: index `va[39:26]`, 16 384 `u64` entries (128 KiB); an entry is the BDA of an L2 table, or 0;
  - L2: index `va[25:14]`, 4 096 `u64` entries (32 KiB per 64 MiB of VA); an entry is the BDA of a 16 KiB page
    with bit 0 = GPU read and bit 1 = GPU write (`MAP` attribute: bits 4 and 5). 0 means none.
  - The BDA of a page is aligned at least to 4 B, so bits 0–1 are free (ASSUMED: the executor keeps pages in a
    buffer with offsets aligned to 16 KiB).
- **Access by words.** The shader translates each 32-bit word separately: `va & !3` to a
  `PhysicalStorageBuffer` pointer to `u32`.
  - A word aligned to 4 B never crosses a page.
  - A byte or 16-bit access takes one or two words (`short` at an odd address on a word boundary). Likewise
    `dwordx4` and SMRD up to 16 words: each word has its own translation.
  - The optimisation "one translation per instruction when all words lie on one page" will come later, with a
    measurement of the cost.
- **Missing from the table** (entry 0, VA ≥ 2^40, no write right on a write) is `Fault::Memory` and the end of
  the invocation, like `InterpError::Memory`, at which the interpreter ends the wave.
  - Reading the table never leaves it: the indices come from VA bits, and VA ≥ 2^40 is checked before the read.
  - The entries are written by the trusted host, so a pointer from an entry is valid.
- **Sub-word write** (`byte`, `short`, `tbuffer` 8/16 bit) is two 32-bit atomics on the word: `OpAtomicAnd`,
  which clears the bytes, and `OpAtomicOr`, which writes the new ones.
  - Two lanes writing different bytes of one word do not lose each other's writes. Such a write is not a race
    in the source language, so it must be exact.
  - Operations on disjoint bits are commutative, so the result does not depend on order.
  - ASSUMED: MoltenVK performs 32-bit atomics through a `PhysicalStorageBuffer` pointer. Step 1 of the
    implementation measures this with a small module before the rest is built.
- **Measurement of condition (a), MEASURED:** 32-bit atomics through a `PhysicalStorageBuffer` pointer work on
  MoltenVK 1.4.2 / M5 Pro.
  - GLSL module (`GL_EXT_buffer_reference`, `atomicAnd`/`atomicOr`): 64 invocations, 4 per word, each writes its
    own byte.
  - All 16 words have the bytes of all lanes, and an ordinary read and write through the pointer also work.
  - A sub-word write is therefore done, not refused.
- **Module:** `OpCapability PhysicalStorageBufferAddresses` and `Int64`, extension
  `SPV_KHR_physical_storage_buffer`, `OpMemoryModel PhysicalStorageBuffer64 GLSL450`. `vulkaninfo` (MEASURED in
  project 8): `bufferDeviceAddress = true`.
- **Coherence with the guest CPU** (S10) belongs to the executor: writes from the dispatch are visible after it
  ends.

### Additions to `HostAbi` (minimal)

1. `fn mem_word(&mut self, spv: &mut Spv, va: Word, write: bool) -> Result<Word, AbiError>`.
   - For a 64-bit VA of a word (aligned to 4 B) returns the `u64` BDA of this word, or 0 (none, range, right).
   - The pointer (`OpConvertUToPtr`), the access itself and the error are emitted by the recompiler.
   - The layout of the table belongs to the executor (ABI owner).
   - The recompiler provides a ready walk of the two-level table (`map_walk`) as a helper function. The test ABI
     uses it, and later the executor, so both sides test the same code.
2. Three new `Fault`s:
   - `Memory` (16): no translation or no right;
   - `Resource` (32): V# with `TYPE ≠ 0`; interpreter: "resource TYPE is not a buffer";
   - `Format` (64): a packed format in V#, or an invalid one in `buffer_*_format`, or an NFMT not readable or
     writable for this width. Interpreter: "packed or invalid data format", "number format not readable",
     "number format not writable".

   V# fields are known only at run time, so their interpreter errors are here run-time errors, not compile-time
   errors.

Nothing more: no V# fields in push constants, no buffer bindings. The address of table L1 is passed by the ABI.
In the test ABI it is a constant or an SSBO, and the executor chooses between a push constant and an SSBO.

## Semantics (like `gcn::interp`, case by case)

Everything below is READ from `graphics/gcn/src/interp/vmem.rs`. The interpreter's choices marked there as
ASSUMED (open questions from `port-gcn-interp.md`) apply to both sides.

- **V# fields** (table 8.5): base 48 bits, `stride` 14 bits, `swizzle`, `num_records`, `dst_sel`, `nfmt`, `dfmt`,
  `element_size = 2 << n`, `index_stride = 8 << n` (encoding ASSUMED), `add_tid`, `type`.
- **SMRD:**
  - `s_load`: `addr = (base + off) & !3`, without a range check.
  - `s_buffer_load`: the buffer size is `num_records` (when `stride == 0`) or `num_records × stride`; words beyond
    it are not loaded (7.4) and the SGPR keeps its old value. Guide 7.2.2 gives `offset > stride × num_records`
    for the whole, while the interpreter checks each word; this is an open question of the interpreter, common
    to both sides.
  - Writing 1–2 words to a special register (VCC, EXEC) as in the interpreter. A write to EXEC inside a region
    is not on the list of R-rules, so it is a named error (8c).
- **Buffer address** (8.1.1, 8.1.5): `index = vindex (idxen) + tid (add_tid)`, `off = voffset
  (offen) + ioffset`.
  - `buffer_offset` is linear, `index × stride + off` (mod 2^32), or with swizzle (8.1.5.1/2).
  - `va = base + soffset + buffer_offset`, in `u64`, without overflow: 48 + 33 bits.
- **Range check** (8.1.5.3):
  - `stride == 0`: the whole access must fit in `num_records − soffset` (ASSUMED in the interpreter);
  - `stride ≠ 0`: out of range when `index ≥ num_records`, or `(idxen ∨ add_tid) ∧ off ≥ stride`;
  - format: the whole element at once; dword: each component separately;
  - out of range, a read gives 0 (format: the whole element is 0 before `dst_sel`), and a write is dropped,
    **without memory access and without an error**.
- **Unbound V#** (all zeros, or `dfmt == 0`): a read writes 0 in the EXEC lanes, a write is dropped.
- **`dst_sel`** for `buffer_*_format`: 0 → 0, 1 → 1,0 (float and normalised) or 1 (uint/sint), 4–7 → R, G, B, A
  (ASSUMED in the interpreter).
- **`s_dcache_inv*`, `buffer_wbinvl1*`, `s_waitcnt`, `glc`/`slc`: no effect.** The invocation reads and writes
  memory without a cache. The SPIR-V read ends before the invocation proceeds, so the `vmcnt`/`lgkmcnt` counter
  has nothing to wait for. The interpreter is the same (`NO_EFFECT`).

### Fixes in `gcn::interp` (part of 8d, the oracle)

- `buffer_offset` with swizzle multiplies in `u32` without wrapping (`imsb * stride`). A hostile V# overflows, i.e.
  panics in debug. Fix: `wrapping_*`, as in the linear path, with a test.
- SMRD `base + off` in `u64` for a base from an SGPR pair close to 2^64: overflow. Fix: `wrapping_add` (VA ≥ 2^40
  gives a memory error anyway).
- Checking the allocation of SGPRs and VGPRs for memory operands: `sdst`, `sbase`, `srsrc`, `soffset`, `vaddr`,
  `vdata`. Today "Memory instructions are not checked yet (ports 8d to 8f)" (READ, `Wave::vgprs`). A named error on
  both sides, as for ALU in 8a.
- `Memory` in tests: `Regions` with a 16 KiB page granule (size and alignment), so that a memory error in the
  interpreter is the same event as a missing page-table entry.

## Formats and accuracy against host arithmetic

- Policy from S21 and 8b: host f32 flushes denormals, canonicalises NaN, and division need not be correctly
  rounded. Format conversions are therefore done **on integers**, or with operations that the host computes
  exactly (multiplication and addition RTE, `RoundEven`, int ↔ float conversions of small numbers).
- Where the interpreter computes by f32 division on the CPU (correctly rounded), the shader reproduces the same
  result.

| DFMT | Components | Read (NFMT → register) | Write (register → memory) |
|---|---|---|---|
| 1 `8`, 3 `8_8`, 10 `8_8_8_8` | 8 bit | unorm `x/255`, snorm `max(sx/127, −1)`, uscaled, sscaled, uint, sint, snorm_ogl `(2sx+1)/255`; float 8 bit: `Format` error | unorm, snorm, uint, sint; uscaled, sscaled, snorm_ogl, float: `Format` error |
| 2 `16`, 5 `16_16`, 12 `16_16_16_16` | 16 bit | as above with 65535/32767, float = f16 → f32 | as above, plus float (f32 → f16, RNE) |
| 4 `32`, 11 `32_32`, 13 `32_32_32`, 14 `32_32_32_32` | 32 bit | no conversion (bits), each NFMT | no conversion |
| 6–9 (10_11_11, 11_11_10, 10_10_10_2, 2_10_10_10), 15 | packed | error: MTBUF at compile time, `buffer_*_format` as `Fault::Format` | as read |
| 0 | INVALID | unbound V#: zeros / no write; MTBUF with `dfmt = 0`: as the interpreter | |

Accuracy notes:

- **unorm, snorm, snorm_ogl on read.** The interpreter computes `raw as f32 / max` with correct rounding.
  - The shader computes this quotient of small integers on `u64`: the mantissa by division with remainder, RNE
    rounding from the remainder, then assembling the bits of f32. The result is bitwise equal (to be checked
    exhaustively: 256 and 65 536 codes on both sides of the test).
  - The result is never denormal (the smallest non-zero is 1/65535), so flushing has no effect.
  - `max(…, −1)` for snorm: an integer comparison (the code −2^(n−1) gives −1).
- **uscaled, sscaled:** `int → f32` for |x| < 2^16 is exact on the host.
- **f16 → f32:** the integer function `valu::fp::f16_to_f32` from 8b, bitwise as the interpreter's
  `fp::f16_to_f32`. f16 denormals give normal f32, and NaN keeps its bits (`man << 13`, without quieting, as in
  the interpreter).
- **Write unorm/snorm:** `NaN → 0`, `clamp`, multiplication by `max` (RTE, correct on the host), `RoundEven`,
  conversion to int.
  - A denormal input is flushed by the host to 0, and the interpreter gives `tiny × max < 0,5 → 0`, i.e. the same
    result.
  - `clamp` on NaN does not occur, because NaN was handled earlier.
- **f32 → f16 on write:** the integer `valu::fp::f32_to_f16(x, rtz = false)` from 8b, bitwise as the interpreter.
- **32 bit:** the same bits, no floating-point operations, so NaN and denormals pass untouched.

## Interaction with INV (8c)

- Vector memory instructions are VALU for the 8c rules: they read EXEC through `live` (exception C6 only in the
  instance that wrote EXEC). VSKIP skips them (`lib.rs::step`), as the interpreter does.
- SMRD is a scalar instruction for VSKIP and for tags (the write has a region tag), but it reads strictly (R-M3).
- `s_buffer_load` and `s_load` in the per-lane arm perform exactly the invocations from `X_A` (INV 1). Hardware
  performs the read only if it enters the arm, so the invocations read only what hardware reads (INV 3: parked
  ones do nothing).
- A write to EXEC from memory (`s_load_dwordx2 exec`) inside a region is a named error R-a, because it is not on
  the list of restrictions.
- The constant pool through `s_getpc` (unemups4 `getpc_fold*`) reads the shader's code memory. The executor must
  have the code pages in the table (they are in `MAP`, readable by the GPU). The test ABI maps the program words
  under `code_va`.

## Named errors 8d

At compile time:
- `addr64`, `lds = 1`, `tfe = 1` (as the interpreter);
- `buffer_atomic_*` (R-M4);
- `s_memtime` (the ABI has no clock);
- MTBUF with a packed or invalid `dfmt`, or with an NFMT not readable or writable for this width;
- MUBUF opcodes that the interpreter does not have (`Unimplemented`);
- SMRD wider than 2 words to a special register;
- registers outside the allocation;
- a read after a write (R-M1);
- (strict variant R-M5) a write after a write.

At run time (error word, end of invocation):
- `Fault::Memory`, `Fault::Resource`, `Fault::Format`, as above.

## Oracles

- `spirv-val` for each module.
- **Differential test with stateful memory.**
  - The test ABI builds a heap (one BDA buffer) and a page table from `Regions`.
  - After a run it compares the heap byte by byte with the interpreter's `Regions`; after an error it compares only
    the error words.
  - The `ash` runner gets `bufferDeviceAddress`.
- **Random V#** in the `flow_props` generator and in the new `buffer_props`: `stride`, `num_records`, `swizzle`,
  `add_tid`, `dfmt`/`nfmt` (also unbound and packed), bases in the regions, on their edges and outside them.
  - The write addresses of lanes are disjoint (R-M5); read addresses are arbitrary.
  - I never run on the GPU a program suspected of hanging.
- **Exhaustive conversion test:** every 8- and 16-bit code in every NFMT for reading, and selected f32 values for
  writing (NaN, ±0, denormals, bounds, halves).
- **Corpora before and after** (below).
- The LLVM corpus `cfg_corpus` has no memory today. I propose to add to `oracle/cfg_corpus.py` a set of `llc`
  shaders with buffers (CS with `buffer_load/store`, PS with a cbuffer). That is a separate, small step, subject
  to acceptance.

## Coverage estimate (MEASURED by a temporary scan `zz_memscan`, outside the commit)

- **unemups4:** 35 programs have memory instructions.
  - Today 28 of them drop out for "scalar memory and buffers (port 8d)"; 2 of these 28 also have images (8e).
  - So there are 26 candidates: cbuffers and fetch, including `getpc_fold*`, `mtbuf_pull_ps`, `nonstd_stride_vs`,
    `reg_vsharp_vs`, `sbuffer_soffset_ps`.
  - **Estimate: 131 → 150–157 of 201.** An upper bound if all pass; fewer if they still hit O-3/W3, or
    `buffer_*_format` with a packed `dfmt` in the data.
- **`interp_cases`:** 25 cases with memory, today 24 refusals of 8d.
  - After 8d, `s_memtime` and two atomics (named errors) drop out.
  - **Estimate: 225 → about 246 compatible.**
- **LLVM `cfg_corpus`:** 0 programs with memory, so no change (60). LLVM coverage comes only with the new set (above).
- **Cost of rules R-M1 and R-M5 (strict version):** 0 programs in both corpora (MEASURED).
- Memory instructions in the corpora (MEASURED):
  - SMRD: `s_load_dwordx4` 15, `s_buffer_load_*` 12, `s_load_dwordx8` 2, `s_load_dword` 3;
  - `buffer_load_format_xyzw` 10 (mostly `idxen`), `tbuffer_load_format_*` 11 (mostly `d4n7`);
  - `buffer_store_dword` 7; atomics 2.

## For the coordinator's decision

Settled (2026-10-18):
1. R-M5 as an ASSUMED boundary. The ABI test reports two lanes in one byte as a boundary, and the question goes
   to F1.
2. Atomics as a named error.
3. The page table as proposed, with conditions (a)–(c).
4. The new LLVM set with buffers: yes.
5. Interpreter fixes: yes, in separate commits.

Questions, as worded in the design:

1. **R-M5:** an ASSUMED boundary (today at no cost), or the strict version "write after write is an error" (today
   at no cost, expensive in games)?
2. **R-M4:** atomics as a named error in 8d (cost 0), or straight away the variant "without return, one
   commutative operation"?
3. **Page table in the shader** (BDA, 16 KiB, two levels) as the `mem_word` contract, with the walk in a helper
   function of the recompiler shared by the test ABI and the executor.
4. **New LLVM set with buffers** in `cfg_corpus.py`: yes or no in 8d.
5. **Interpreter fixes** (wrapping, allocation, page granule in tests) in this piece.

## Questions for the console (for F1, `op-5ry.40`)

After review round 1 they were added to `op-5ry.40`: R-M6 (a vector read of another lane before a write), Q2
(raw, stride 0: the start or the whole element), Q5 (`tbuffer` with V# of DFMT = 0), Q1 (`>` or `>=` for
`s_buffer_load` with stride ≠ 0), and stride 1 (raw or indexed).

1. The order of writes of several lanes of one MUBUF instruction to the same address (R-M5).
2. `s_buffer_load` with a partial out-of-range: per word (interpreter), or the whole (7.2.2)?
3. The encoding of `element_size` / `index_stride` (table 8.5 gives only values).

## Page-table contract for the executor (condition (c); to chapter 09 at merge)

- `HostAbi::mem_word(spv, va, access) -> u64`: the device address of the word at guest VA `va` (u64, aligned to
  4 B), or 0.
  - The recompiler calls it only for an access that the instruction performs: within a resource range, in an EXEC
    lane (a vector access).
  - It converts the result to a `PhysicalStorageBuffer` pointer, and reports 0 as `Fault::Memory`.
  - `Access::Read`/`Access::Write` selects the right.
- `HostAbi::mem_witness(spv, va, bytes, write)`, after translating both words of the access and before it: the
  executor does nothing here (default), and the test ABI checks the R-M5 and R-M6 boundaries.
- `HostAbi::wave_barrier(spv)`: a control and memory barrier over the wave, only in compute, where **the work group
  is exactly one wave of 64 invocations** (the executor contract for R-M7). VS and PS return `Unsupported`.
- `HostAbi::barrier(spv, offset)` (`s_barrier`, review round 2, B2): the recompiler emits it only where every
  invocation of the wave arrives (the R-M7 conditions: level 0, no earlier instruction that may stop some lanes);
  elsewhere `s_barrier` is a named error. An implementation with `OpControlBarrier` may rely on this. A stage without
  a barrier (VS, PS) returns `Unsupported`, a named error of the instruction.
- `HostAbi::wave_faulted(spv)` and the wave flag in `HostAbi::fault` (review round 3, C2): each error sets the wave
  flag; the recompiler reads it at the start of each loop iteration and after each inserted subroutine, and stops
  the invocation with `Fault::Wave`. The flag must become visible to the other invocations of the wave (an atomic in
  device scope; ASSUMED from the Vulkan memory model). Test ABI: the word `WAVE_FAULT` (the word `REC + 1` of the
  output record of lane 0), atomic OR.
- `HostAbi::begin` runs once per translation attempt, each time with a new module, so the ABI must not carry
  identifiers between attempts (review A2).
- `opgpu_gcn_spirv::mem::map_walk(spv, root, va, write)`: the walk of the table in this layout, shared by the test
  ABI and the executor.
- **Layout** (constants in `mem.rs`):
  - page 16 KiB (`PAGE_BITS = 14`), VA 40 bits (`VA_BITS`);
  - L1: `L1_ENTRIES = 16384` `u64` entries at the address `root`, index `va[39:26]`; an entry is the device address of
    an L2 table, or 0, **without tag bits: the lowest 3 bits zero** (the walk masks them anyway, review A5);
  - L2: `L2_ENTRIES = 4096` `u64` entries, index `va[25:14]`; an entry is the device address of a page (aligned at
    least to 4 B) with the bits `PAGE_READ = 1` and `PAGE_WRITE = 2`, or 0;
  - L2 entry: bits 0–1 are the rights, bits 2–13 must be zero and are ignored (the page frame aligned to 16 KiB;
    review round 3, C3: previously the mask `!3` and `PAGE | 4` at offset 0x3ffc reached the next page);
  - an entry whose address bits are zero is no entry, regardless of the low bits (review round 2, B3): a broken table
    leads to no walk and no access to device address 0. An entry with a non-zero but wrong address cannot be checked by
    the walk; that is an executor contract;
  - VA ≥ 2^40 is not mapped.
- **Walk without branches:** when L1 has no entry, the read of L2 goes under `root`. This is an important address,
  because L1 has more entries than L2, and the result is rejected anyway. The executor must therefore have L1 at full
  size.
- `MAP` attributes (bits 4 and 5: GPU-R, GPU-W) give the rights bits. The entries are written by the trusted host.
- Coherence with the guest CPU (S10) belongs to the executor.
- **Later optimisation (condition (b), not done):** one walk per instruction when all its words lie on one page. Today
  there is one walk per word, i.e. two extra `u64` reads per word (a comment in the header of `mem.rs`).

## Implementation and measurement (MEASURED, M5 Pro, MoltenVK 1.4.2)

**Code.**

- `src/mem.rs` (997 lines):
  - `smrd` and `buffer` (MUBUF, MTBUF), step by step as in `interp/vmem.rs`;
  - `map_walk`;
  - integer conversions: `exact_quotient` (the RNE quotient of two integers on `u64`), `to_reg`, `from_reg`,
    `dfmt_runtime`.
- `HostAbi::mem_word` and `Access`; `Fault::Memory`, `Fault::Resource`, `Fault::Format`.
- `Spv::physical`, read and write by address, byte writes with atomics.
- `Flow::stored` (R-M1): in `join` by OR, compared in `covers`.
- The library has 8 736 lines in total.

**Interpreter fixes** (separate commits, for separate review as an oracle):

- Wrapping in the swizzle path and in the SMRD address.
- Allocation check of memory operands. SBASE `s[126:127]` and SRSRC `s[124:127]` indexed beyond the SGPR array.
- 16 KiB pages in test memory.
- A buffer instruction without a lane in EXEC does nothing. V# errors then belong to the lanes that execute it, i.e.
  where the recompiler reports them.
- `tests/interp_memory.rs`: three tests ended in a panic before the fix (`vmem.rs:188, 189,
  435`), and the EXEC = 0
  test did not pass.

**Oracles** (both NaN modes; before → after). Gates: 46 tests + 1 `#[ignore]` in `gcn-spirv` in both modes,
`cargo fmt --check`, `cargo clippy --all-targets -D warnings` at the end; `graphics/gcn`: tests and clippy.

| Oracle | Before (8c, `c02c87a`) | After |
|---|---|---|
| Differential test, `interp_cases` (275) | 225 compatible, 7 refused by both sides | **246 compatible + 1 interpreter error = module error** (247 modules); 6 refused by both; 8d refusals: atomics 2, `s_memtime` 1; memory compared byte by byte |
| unemups4 corpus (201) | 131 | **157 translated, 157 compatible** (39 runs with a memory error on both sides). The estimate was 150–157 |
| LLVM corpus `cfg_corpus` (159) | 60 | 60 (no memory) |
| **New LLVM corpus with buffers** (60, `oracle/cfg_corpus.py`, `buffer_corpus.txt`) | 0 (all: "port 8d") | **59 compatible** in 472 runs (8 waves per program; random V#: step, records, swizzle, ADD_TID, formats, unbound, packed, short; 14 runs with an error on both sides); 1 refusal: a scalar read under a divergent condition, read later by VALU (R-f from 8c) |
| Conversions on read (`buffer_formats.rs`) | — | every 8-bit code in 7 NFMTs and every 16-bit code in 8 NFMTs, bitwise as the interpreter (47 runs) |
| Conversions on write | — | 3 101 f32 values (each exponent × sign × 6 mantissas, ±0, ±inf, NaN, denormals, format bounds) in all 9 writable 8/16-bit formats, bitwise as the interpreter |
| Rules and hostile input (`buffer_rules.rs`) | — | 12 named errors; compatibility or a compatible error: VA ≥ 2^40, unmapped page, `short` across a word and across pages, `s_buffer_load` partly out of range, `s_load` unmapped (each invocation), TYPE ≠ 0, a packed and unreadable format at run time, unbound V#; a write to a read-only page: `Fault::Memory` in EXEC lanes |
| R-M5 | — | two lanes in one word: a reported boundary, not compatibility; two lanes in halves of a word: no boundary and compatibility (writes by atomics) |
| `flow_props` | 177/300; CFG shapes 8 124 | 177/300; CFG shapes 8 126 (two shapes with SMRD translate) |

**Notes.**

- **R-M1 costs 0 today, but game compute shaders will hit it** (a read after a write in the same program, even to
  another buffer). Lifting it requires a proof of order within a lane and disjointness between lanes; that is a
  separate task, not for now.
- Differential test with memory: `support::MemImage` (heap with page table), `run_mem`, `run_interp_mem`,
  `compare_memory`.
- `check_faults` knows the memory error of a scalar read. Every invocation that performs the read reports it,
  including a lane outside EXEC. A lane that the interpreter runs alone and that hits the read must have it; every
  other lane may have it or not.
- The corpora get random pages 0–3 and the program under `CODE_VA` (the `s_getpc` constant pool), from a separate
  generator, so the waves do not change.
- **Host NaN mode.** In 11 of 472 runs of the LLVM buffer corpus, memory differs only in NaN bits. This is a named
  mode deviation (S21). NaN bits written as bytes (`trunc` to `i8`) cannot be told apart from data, so in this mode
  the test translates the same wave again in GCN mode and requires exact agreement (MEASURED: all 11 compatible). In
  GCN mode there are 0 such runs.
- The `buffer_formats` tests take about 4 min (modules of 250 memory instructions).

## Coordinator review, round 1

The "before" values are MEASURED on `c6ac581`: the same tests on the unfixed code. The interpreter tests are in
`graphics/gcn/tests/interp_memory.rs`, the recompiler tests in `tests/buffer_rules.rs`.

| # | Finding | Before (MEASURED) | Fix | After (MEASURED) |
|---|---|---|---|---|
| A1 (a) | A write after a read of another lane (WAR): lanes 0–31 and 32–63 are separate groups on the host | `war_vector`: lane 0 `v3 = 0x120`, interpreter `0x5a5b0080` | R-M6 boundary (ASSUMED), owner map of readers in the test ABI | reported boundary (`store_after_load_across_lanes`) |
| A1 (b) | A scalar read before a write of another lane breaks INV 4 | `war_scalar`: lane 0 `s12 = 0x128`, interpreter `0x5a5b00a0` | rule R-M7: a wave barrier after the scalar read (compute, one wave per group), otherwise a named error | compatible; VS/PS, after `lane_fault` and inside a region: named errors (`scalar_load_before_a_store_rules`) |
| A2 | `StateAbi::begin` did not reset `mem`: the second translation attempt (a write in a loop) used an id from the first | `spirv-val`: "ID '371[%371]' has not been defined" | `begin` resets; the contract in `HostAbi::begin` | writes in a wave loop and in a per-lane loop: compatible (`stores_in_loops_run`) |
| A3 | UB in computed and refused operations | no symptom on MoltenVK (I cannot measure UB) | width of narrow conversions forced to 8 or 16; `exact_quotient`: `1 ≤ a < 2^17`, `1 ≤ den ≤ 2^16` (a guard in the shader), comment corrected; NaN → 0 before `FClamp` and conversion; the input of `f16_to_f32` masked to 16 bits | conversions still bitwise as the interpreter (47 + 9 runs) |
| A4 | A 16-bit write across a page boundary wrote the first word before checking the second | `a_store_across_pages_is_all_or_nothing`: a byte of the first page changed | both words translated and checked before the first write (also the read); the witness (owner map) also after the check | no byte changed, `Fault::Memory` (unmapped and read-only page) |
| A5 | L1 entry used as the base of L2 without a mask | `level_1_entries_are_masked` with bits 0b101 in L1: divergence | `& !7` in `map_walk`; contract: low 3 bits zero | compatible |
| A6 | SMRD: `0xffffffff_ffff0000 + 0x20000` wraps to 0x10000 | interpreter without error, module reads 0x10000 | a sum above 2^64 is a memory error on both sides (ASSUMED: guide 7.2.1 "BASE + OFFSET, truncated to a Dword address" does not mention wrapping) | memory error on both (`smrd_address_overflow_faults`) |
| I1 | MIMG: SRSRC/SSAMP outside the SGPR array | panic `vmem.rs:891` | `sgpr_ok`/`vgpr_ok` for resource, sampler, address, data | named error |
| I2 | DS without an allocation check | `ds_read_b32 v5` with 4 VGPR: `Ok` | `ds_widths` and `vgpr_ok` for address, data0, data1, destination | named error |
| I3 | `off + byte`, `at + 4k` in `u32` | panic `vmem.rs:392` (`dwordx2` at `0xfffffffc`) | `wrapping_add` | no panic |
| I4 | SOFFSET checked only after `EXEC == 0` | `Ok` | check before the gate | named error |
| I5 | Swizzle and SMRD tests checked only for absence of panic | — | value at an address computed by hand (swizzle: `0xfff01340`) | compatible |
| I6 | `cfg_corpus.py` without a version check of `llc` | — | assertion "LLVM 21.1.8" before writing | `llc` 23.1.2: `AssertionError`; with 21.1.8 both files byte for byte unchanged |
| nit | Explicit `assert!(t.boundary.is_empty())` in both corpus tests | — | added | — |

**A3, review of undefined operations in `mem.rs`:**

- removed:
  - a shift by 32 in `to_reg`/`from_reg` for 32 bits;
  - a shift by −1 for an invalid format (bits = 0);
  - division by 0 in `exact_quotient` (`max = 0` for bits = 0);
  - `FindUMsb(0) = −1` and shifts ≥ 64 with `q = 0`;
  - `ConvertFToS` outside the `i32` range for 32 bits (`smax = 2^31 − 1`);
  - NaN in `FClamp` and in conversion;
  - garbage in the upper bits of the input of `f16_to_f32`;
- checked, unchanged:
  - `read_bits` (shift 32 − sh, chosen as 0 at sh = 0);
  - `width_mask` (no shift by 32);
  - `buffer_offset` (divisors ≥ 2);
  - `span` (shifts < 64);
  - `map_walk` (constant shifts).

**Cost of R-M7 (MEASURED; for each corpus: programs with a scalar read and a vector write, then refusals in compute and
in VS/PS):**

| Corpus | Scalar read + write | Compute: R-M7 refusals | Compute: translated with barrier | VS/PS: refusals |
|---|---|---|---|---|
| `interp_cases` (275) | 0 | 0 | 0 | 0 |
| LLVM `cfg_corpus` (192, with the manual ones) | 0 | 0 | 0 | 0 |
| unemups4 (201) | 0 | 0 | 0 | 0 |
| LLVM with buffers (60) | 33 | **27** (16 after an instruction that may stop some lanes, 11 inside a per-lane region) | 6 | **33** |

- The LLVM corpus with buffers falls from 59 to **33 compatible**. The generator puts `s_buffer_load` after vector
  reads and under a divergent condition.
- **The cost is high, so as instructed I stop before looking for a cleverer rule.** Directions for decision, not
  implemented:
  - a per-lane error before the barrier would not end the invocation (a flag, and skipping of effects up to the
    barrier);
  - a scalar read moved before the first instruction that may stop a lane (order of scalar instructions in the
    program without dependencies on them);
  - a barrier before the first write, when all writes are at level 0;
  - a proof of disjointness of the scalar read range and the writes (the origin of V#), i.e. what O-1 avoids.

**Q1–Q5 (semantics common to the interpreter and the recompiler):**

- **Q1, `s_buffer_load` with stride ≠ 0.** Guide 7.2.2: "Stride is zero: clamp if (offset >= num_records)" and
  "Stride is non-zero: clamp if (offset > (stride * num_records))". Guide 7.4: "If the memory address is out-of-range
  (clamped), the operation is not performed for any Dwords that are out-of-range." (READ)
  - The size `num_records × stride` and the per-word check are READ.
  - The bound "end of the word ≤ size" instead of "start > size" is ASSUMED. The question is in F1.
- **Q2, raw (stride 0), element partly out of range.** Guide 8.1.5.3: "If ((const_stride == 0) && (buffer_offset >=
  (const_num_records – sgpr_offset))" and "Load/store-format-* instructions and atomics are either completely in-range
  or completely discarded. Load/store-dword_x2 and x4 are range-checked per component." (READ)
  - According to the text only the start counts. The interpreter requires that the whole element (format) or the
    whole word (dword) fits: a stricter reading, ASSUMED, a question in F1.
  - The comment in the code quotes the condition at the start; the reading stays with F1, without a change of
    semantics.
- **Q3, stride ≠ 0.** Guide text (8.1.5.3, above): `index >= num_records` or `(idxen | add_tid) && offset >= stride`.
  (READ)
  - `offset` is `vgpr_offset + inst_offset` before swizzle (8.1.5). Length and swizzle do not appear, and with
    `idxen = add_tid = 0` there is no check of `offset`. The code does exactly that.
  - Separately: 8.1.5 says "num_records … (if stride<=1, this is bytes)" and "raw = (const_stride <= 1)", while the
    range check speaks of `const_stride == 0`. Stride 1 is therefore ambiguous. The code (as the interpreter) treats it
    as indexed. ASSUMED, a question in F1.
- **Q4, `dfmt == 0` with `buffer_load/store_dword`.** Guide 8.1.4, NOTE: "The resource's data format must not be
  INVALID; that format has special meaning (unbound resource), and for that case the data format is not replaced by the
  instruction's implied data format." (READ) This concerns exactly the formats derived from the opcode.
- **Q5, `tbuffer_*` with V# of DFMT = 0.** Table 8.4 and 8.1.4: the instruction's format replaces the resource's format.
  Whether DFMT = 0 in the resource still means "unbound", the guide does not say. ASSUMED (as in the interpreter: yes), a
  question in F1.

**Oracles after round 1** (both NaN modes):

- differential test: 246 compatible + 1 interpreter error, to which a module error corresponds (247 modules);
- unemups4: 157/157;
- LLVM `cfg_corpus`: 60;
- LLVM with buffers: **33** (R-M7: 27 refusals);
- conversions: unchanged, bitwise compatible;
- `flow_props`: 177/300, CFG shapes 8 126.

## Coordinator review, round 2

The "before" values are MEASURED on `11c428e` (the same tests on the unfixed code; for B5 on the recompiler side: with the
fixed interpreter and the unfixed `mem.rs`). The interpreter tests are in `graphics/gcn/tests/interp_memory.rs`, the
recompiler tests in `tests/buffer_rules.rs`, `tests/flow_props.rs`, `tests/page_walk.rs` and `tests/buffer_formats.rs`.

| # | Finding | Before (MEASURED) | Fix | After (MEASURED) |
|---|---|---|---|---|
| B1 | An instruction that may end the invocation (`fault_stop`: `OpReturn`) in the latch block of a GCN loop was translated into the SPIR-V continue construct, and `compile_full` returned `Ok` for an invalid module | `fault_capable_instructions_in_a_latch`: 6 of 6 cases (`s_buffer_load`, `s_load`, `buffer_load`, `buffer_store`, `v_div_scale`, `v_div_fmas`) rejected by `spirv-val` ("continue construct … not structurally post dominated by the back-edge block"); property test: 111 of 3627 modules invalid | the latch in the loop body, behind a single-pass loop (below) | 6 of 6 compatible with the interpreter, both `s21`; single-block loop compatible; property test: 0 of 3321 invalid |
| B2 | `s_barrier` emitted everywhere; `OpControlBarrier` under per-lane control, or after a per-lane error, hangs | `s_barrier_rules`: translated in the EXEC arm, after `v_div_scale`/`v_div_fmas`, and in a stage without a barrier | R-M7 conditions for `s_barrier` (level 0, no `lane_fault`, stage with a barrier), otherwise a named error; contract in `HostAbi::barrier` | three named errors; at level 0 compatible |
| B3 | `map_walk`: `has1` read from the entry before the mask `& !7`; an L2 entry with rights bits and frame 0 gave a page at address 0 | `page_walk::a_broken_table_maps_nothing`: "level-1 flags only: load at device address 0x8"; "frame 0: access at device address 0x124" | `has1` read from the entry after the mask; `page != 0` in `ok` | reads only in L1 and L2, result 0 |
| B4 | Atomics of the owner map in the test ABI relaxed (store-buffering pattern) | `owner_map_atomics_are_acquire_release`: semantics 0 | `AcquireRelease | UniformMemory`, device scope, on both sides | semantics 0x48 in all atomics on `StorageBuffer` |
| B5 | `s_buffer_load` into VCC/M0/EXEC without a `num_records` check, on both sides | interpreter: `scalar_buffer_loads_to_special_registers_are_range_checked` fails; recompiler: "lane 0: Vcc(Lo) = 0x5a5b0000, interpreter 0xdddddddd" | a check per word on both sides; a word outside the range stays | compatible for `num_records` 0, 4 and 8 |
| I1 | `v_interp_mov_f32` read `vgpr[vsrc]` before the check of the selector; `v_movrel*` read VGPR0 with an empty file | panic `mod.rs:744` (words `c8060d62`, 8 VGPR, file truncated), panic `valu.rs:563` | the selector before the lane loop; VSRC never read as a VGPR; `vgpr_ok(0)` in `v_movrel*` | named errors; the reviewer's fuzzer with `ZZ_TRUNC` (and `ZZ_MULTI`): 0 different panics (before: 1) |
| I2 | `ds_widths` without the `f64` names | `ds_max_rtn_f64 v[7:8]` with 8 VGPR: counted as 1 VGPR, reaches the opcode | `f64` counts 2 VGPR | named error |
| T1 | `dword_offsets_wrap` checked only the absence of a panic | the test with the value passes before too (the behaviour was good) | word 0 (offset 0xfffffffc) outside `num_records`, word 1 (offset 0 after wrapping) is the word from under the base | `(0, 0x0badcafe)` in each lane |
| T2 | The rule "DFMT = 0 is an unbound resource" (Q4, Q5) without a deciding test | — (test, not a fix) | base, records and other fields non-zero, DFMT = 0: `buffer_load_dword`, `tbuffer_load_format_x`, `buffer_store_dword`, `tbuffer_store_format_x` | zeros, no write, on both sides |
| T3 | No test of the R-M7 refusal after `v_div_scale` and `v_div_fmas` | — | a test with the exact message | both refused |
| T4 | `a_store_across_pages_is_all_or_nothing` without the interpreter's page side | — | the interpreter with memory whose read-only pages refuse the write as a whole | a memory error on both sides, memory byte for byte equal |
| T5 | A3 without a test | at `c6ac581` (before A3) the test fails: divisor `OpUDiv` in `exact_quotient` without a proof ≥ 1 | a structural test of the module | 11 divisions in the 32-bit read module and in the run-time format module, each divisor ≥ 1 |
| T6 | The text of R-M6 spoke only of WAR | — | text in `mem.rs` and above in the note: both directions | — |
| T7 | Q1–Q5 without exact quotations | — | quotations below, with pages | — |

### B1: why the block in the body alone was not enough

- The instruction: translate the latch instructions into the body block to which every `continue` jumps; the SPIR-V
  continue target holds only the back branch.
- After this fix, the property test (below) still found 17 of 3627 invalid modules (MEASURED): "block … exits the
  selection headed by …, but not via a structured exit".
  - A `continue` from inside a selection may jump only to the merge, or to the continue target of the nearest loop. An
    ordinary block in the body is neither.
- Final form (`flow.rs`, `Emitter::lp`), when the GCN loop has a continue block:
  - the body runs in a single-pass SPIR-V loop (like a subroutine invocation), whose merge is the block `latch`; a GCN
    `continue` is a jump to `latch` (a structured exit from every depth of selection);
  - a GCN `break` cannot leave the single-pass loop to the merge of the outer loop. It therefore sets a `Private` `bool`
    variable (`flag`) and jumps to `latch`. The first instruction of `latch` is a test of the flag, which sends such an
    invocation to the merge of the loop. The flag is cleared at the start of each iteration. The variable is created only
    when the body has a `break` (`exits(body).brk`);
  - in `latch` (already in the body of the outer loop) go the instructions of the continue block and its jump;
  - the GCN `header` is now the target of the SPIR-V continue, which contains only an `OpBranch` to the header;
  - the continue target of the single-pass loop is unreachable and jumps to its header.
- A loop without a continue block, and the subroutine loop, are unchanged: their continue target was already the back jump
  itself.

**Proof that B4 and the rules for inactive lanes still hold (READ from the code):**

1. The latch instructions perform exactly the invocations that did before: those that reached a GCN `continue`, or fell off
   the end of the body. An invocation after `break` passes through `latch`, but the flag test is there first, before any
   latch instruction. The flag is true only after a `break` in this iteration.
2. The static facts in `latch` are, as before, the merge of `cont_states`. The states at `break` are written at the moment
   of `break`, as before. The translation of the latch stands, as before, before `c.leave()`, so the per-lane loop
   translates the latch in its own instance.
3. B4 is the same code on the same terminator, with the same `way`. The dynamic successor of the back jump does not change:
   the continue target jumps only to the header.
4. R-c, R-h and R-e are decisions of `selection()` from the region tree and of `exits()`; the tree does not change. A
   single-pass loop is not a GCN loop: it does not add a `LoopCtx`, so the depth of `self.loops` (the check of a return from
   a subroutine) and `lp_tag` (R-e) are the same. A lane that leaves through an exit test (R-e) performs `break`, i.e. the
   flag, `latch` and the merge, without any instruction on the way.

**Audit of early exits (READ from the code):**

- The continue target of every SPIR-V loop is now only an `OpBranch` to the header: a GCN loop with a continue block, a
  GCN loop without one, a subroutine loop (`inline`) and a single-pass loop. The continue construct therefore contains
  neither `OpReturn` nor a selection.
- `fault_stop` (`regs.rs`): a selection with `OpReturn` in an arm and a merge right after it; it stands in the loop body or
  outside the loop, which is allowed.
- `s_endpgm` (`Emitter::block`): `OpReturn`; a continue block ending with `s_endpgm` is a shape error ("a continue block
  that does not branch").
- Return from a subroutine: a jump to the merge of the subroutine loop, only when it is the nearest loop
  (`self.loops.len() == depth`); a return from a subroutine loop is a named error.
- `break`: to the merge of the nearest loop, or (with the flag) to `latch`, the merge of the single-pass loop. `continue`: to
  `latch`, or to the continue target. Both are structured exits from every depth of selection.
- A selection without a GCN merge gets an unreachable merge (`OpUnreachable`).
- A call (`call`): a chain of selections over the candidates, merges closed in reverse order, `fault_stop` (NoSubroutine) in
  the last "else" arm.

**Property test** (`flow_props::every_module_returned_is_valid_spirv`): a generator of graphs `cfg_program`, with instructions
from `FAULTING` in random blocks (7 kinds: both scalar reads, a vector read and write, `v_div_scale`, `v_div_fmas`,
`s_barrier`), without a write in every second program (otherwise R-M7 refuses the scalar reads), and a subroutine with
`v_div_scale`, a selection, a vector read and a return in each arm for invocations. `spirv-val` for each module that
`compile_full` returns. MEASURED: 12 000 programs, 3321 translated, 0 invalid (before B2: 3627 translated; at `11c428e`: 111
invalid, with the block in the body alone: 17). The reviewer's test `latch_fault`: 7 of 7 compatible; `rm7_fuzz`, `rm6_*`: no
divergences.

### B2–B5 and the interpreter: details

- **B2.** Messages:
  - "s_barrier under per-lane control flow (the host barrier would not be met by every invocation; port 8d, rule R-M7)";
  - "s_barrier after an instruction that may stop some lanes (the host barrier would not be met by every invocation; port 8d,
    rule R-M7)";
  - from the test ABI with `wave_barrier = false`: "s_barrier in a stage without a barrier (vertex, pixel)".
  - The corpora are unchanged in numbers (none has an `s_barrier` in such a place). Guide 4.3, page 4-2: "When multiple
    wavefronts are in a work-group, the S_BARRIER instruction can be used to force each wavefront to wait until all other
    wavefronts reach the same instruction". The barrier concerns waves; in the interpreter's model (one wave per group) it
    does nothing, and an executor with `OpControlBarrier` waits for invocations, hence the R-M7 conditions.
- **B3.** Limit: a walk cannot check an entry with a non-zero but wrong address; that is an executor contract (see the contract
  section above). A test on the GPU would be UB, so `tests/page_walk.rs` computes the walk on the CPU: a small evaluator of the
  one block `map_walk` records each address read.
- **B4.** Each access to the map is a read-modify-write. An RMW reads the last value before it in the modification order of the
  location, and with acquire-release it orders itself after that value. For the pair "lane A: swap of the writing word, then a
  read of the mask of readers; lane B: setting a bit in the mask, then a read of the writing word", one side sees the other.
  Relaxed RMWs do not give this. I did not observe a symptom on MoltenVK, so the test checks the module.
- **B5.** Guide 7.4, page 7-3: "Memory Address – If the memory address is out-of-range (clamped), the operation is not performed
  for any Dwords that are out-of-range." I did not find text in chapter 7 that would exclude VCC, M0 or EXEC (READ: 7.1–7.4).
  The word outside the range stays on both sides. The old value is read like any scalar source, so the per-lane mask as an
  old value remains a named error W2 (MEASURED: `v_cmp_lt_u32_e64 s[10:11]`, then `s_buffer_load_dwordx2 s[10:11]`: "a per-lane
  mask read as a value").
- **I1, audit of register indices in `gcn::interp` (READ):** every `vgpr[...]` and `sgpr[...]` in `interp/*.rs` stands behind
  `vgpr_ok`/`sgpr_ok` (these use `min(allocation, length)`), or is read through `get`. Exceptions before the fix: `vintrp`
  (VSRC of the selector) and `vmovrel` (VGPR0 with an empty file). SGPR is an array of 104 words, and `cfg` accepts call pairs
  only even and < 103, so `pair`/`set_pair` fit in the array. Call and return do not check the SGPR allocation (length): state
  unchanged, outside the scope of this point.

### T7: Q1–Q5 with exact quotations

Source (READ): AMD "Sea Islands Series Instruction Set Architecture" (December 2013, 316 pages), local file
`~/src/unemu-org/oracles/amd/ci-isa.pdf` (outside the repository; SHA-256
`a62ed1c0c1fb3f3215ed6cf45218c70d4caf059398906f645d6a366a70abde98`), text from `pdftotext
-layout`. Pages are given as the guide's number and the PDF page number.

- **Q1, `s_buffer_load` with stride ≠ 0.**
  - 7.2.2, page 7-2 (PDF 58): "The address is clamped if: • Stride is zero: clamp if (offset >= num_records) • Stride is
    non-zero: clamp if (offset > (stride * num_records))".
  - 7.4, page 7-3 (PDF 59): "Memory Address – If the memory address is out-of-range (clamped), the operation is not performed
    for any Dwords that are out-of-range."
  - Table 8.5, footnote 1, page 8-9 (PDF 69): "Buffer Size (in bytes) = (stride==0) ? num_elements : stride * num_elements."
  - READ: the size `num_records × stride` (with stride ≠ 0) and the per-word decision. ASSUMED: a word is in range when its end
    is ≤ the size (the text compares only `offset`). A question in F1.
- **Q2, raw (stride 0), element partly out of range.**
  - 8.1.5.3, page 8-8 (PDF 68): "If ((const_stride == 0) && (buffer_offset >= (const_num_records – sgpr_offset)) – If op is a write
    or atomic, drop the write. – If op is a read or atomic, return 0."
  - The same page: "Load/store-format-* instructions and atomics are either completely in-range or completely discarded.
    Load/store-dword_x2 and x4 are range-checked per component."
  - READ: the start is checked. ASSUMED (as in the interpreter): the whole element (format) or the whole word (dword) must fit.
    A question in F1.
- **Q3, stride ≠ 0.**
  - 8.1.5.3, page 8-8 (PDF 68): "If (const_stride != 0 && ((index >= const_num_records) || ((inst_idxen | const_add_tid_enable)
    && (offset >= const_stride)))".
  - 8.1.5, page 8-7 (PDF 67): "offset = (inst_offen ? vgpr_offset : 0) + inst_offset" and "raw = (const_stride <= 1)".
  - 8.1.5, page 8-6 (PDF 66): "const_num_records[31:0] – Number of records in the buffer of size stride (if stride<=1, this is
    bytes)."
  - READ: the condition as in the code. ASSUMED (as in the interpreter): stride 1 is indexed (the range check says
    `const_stride == 0`, the addressing `<= 1`). A question in F1.
- **Q4, `dfmt == 0` with `buffer_load/store_dword`.**
  - 8.1.4, page 8-6 (PDF 66): "Data format derived – The data format is derived from the opcode and ignores the resource
    definition." and "NOTE: The resource's data format must not be INVALID; that format has special meaning (unbound
    resource), and for that case the data format is not replaced by the instruction's implied data format."
  - Table 8.5, footnote 1, page 8-9 (PDF 69): "A resource set to all zeros acts as an unbound texture or buffer (return
    0,0,0,0)."
  - READ: DFMT = 0 in the resource means an unbound resource also for the format derived from the opcode. Test T2 settles this
    on both sides.
- **Q5, `tbuffer_*` with V# of DFMT = 0.**
  - Table 8.4, page 8-5 (PDF 65): `TBUFFER_LOAD_FORMAT_*` and `TBUFFER_STORE_FORMAT_*`: Data Format "instruction", Num Format
    "instruction". On the same page: "Instruction – The instruction's dfmt and nfmt fields are used instead of the resource's
    fields."
  - The NOTE from 8.1.4 (quoted in Q4) speaks of the "instruction's implied data format", i.e. the derived format, not of the
    `tbuffer` fields. ASSUMED (as in the interpreter): DFMT = 0 in the resource here means unbound. T2 checks that both sides do
    the same; whether the hardware does too, F1 will settle.

### Notes for later sections (note only)

- `Ctx::stores_possible` (`lib.rs`) counts only MUBUF/MTBUF names with "store". 8e must add `image_store*` and image atomics
  (R-M1 and R-M7 rely on this flag).
- The H-pas message for a diverged value read by SMRD (address or offset) said "vector instruction". Now SMRD has its own text:
  "a scalar value written under per-lane control flow is read by a scalar memory instruction outside that region (H-pas, not
  proven)" (`smrd_reading_a_diverged_value_names_itself`). The other messages are unchanged.

**Oracles after round 2** (MEASURED, both NaN modes, unchanged from round 1):

- differential test: 246 compatible + 1 interpreter error, to which a module error corresponds; 6 refused on both sides;
- unemups4: 157/157;
- LLVM `cfg_corpus`: 60;
- LLVM with buffers: 33 (R-M7 unchanged);
- conversions: bitwise compatible;
- `flow_props`: 177/300, CFG shapes 8 126; new property test: 3321 modules, 0 invalid.

## Coordinator review, round 3

The "before" values are MEASURED on `acd3df4` (the same tests on the unfixed code), except C2, where the code before the fix
hangs the GPU (the reviewer's measurement: time exceeded), and following the rule about hangs I did not run it again. Tests:
`tests/buffer_rules.rs` (round 3 section), `tests/page_walk.rs`, `tests/flow_props.rs`, `tests/support/mod.rs` (`check_faults_with`,
`lanes_end`).

| # | Finding | Before (MEASURED) | Fix | After (MEASURED) |
|---|---|---|---|---|
| C1 | A scalar read in a per-lane arm did not set `Flow::lane_fault`; `s_barrier` behind the arm was emitted | `scalar_load_in_an_arm_may_stop_some_lanes` (the reviewer's case b01 and its `s_buffer_load` variant): `Ok`, module translated | `smrd` sets `lane_fault` when `c.divergent() > 0` (EXEC arm and per-lane loop); the sentence of the R-M7 proof corrected | named error "s_barrier after an instruction that may stop some lanes …"; property test: 3320 modules (one fewer), 0 invalid |
| C2 | A per-lane error stops only its invocations; the others run on until a hang, or an error that the interpreter (which stops the whole wave) does not see | reviewer: 51 divergences "ORACLE-GAP" in about 4200 runs, 1 GPU time exceeded | a wave flag (below) | `a_fault_stops_the_wave_within_one_iteration`: lanes 0–31 `DivScale`, lanes 32–63 `Wave`, end in time; the reviewer's runs: 0 divergences (below) |
| C3 | `map_walk` masked the frame only with `!3` | `page_entry_low_bits_are_ignored`: "bit 2 set: access at device address 0x30000004000" | mask `!(2^14 − 1)`; contract: bits 2–13 of an L2 entry zero and ignored | access in the page; the test ABI lays out pages at device addresses aligned to 16 KiB (offset in `MemImage::fix`) |
| C4 | A scalar read into VCC read the old value even without a range check | `scalar_load_into_vcc_after_a_compare` (the reviewer's b. c01, c02): "a per-lane mask read as a value" | the old value only when `limit.is_some()` (`s_buffer_load`) | compatible with the interpreter |
| C5 | The arm of inactive lanes as a `continue` to the latch (a03) | refusal R-c | no change (below) | refusal R-c, candidate |

### C2: wave error model

- **Flag.** `HostAbi::fault`, after reporting an error, sets the wave flag; `HostAbi::wave_faulted` reads it. In the test ABI
  this is a separate word `WAVE_FAULT` (the word `REC + 1` of the output record of lane 0, previously unused), atomic OR in device
  scope and an atomic read (relaxed). A separate word, because the error words are per lane and reading them would have to go
  through 64 words.
- **Checks.** At the start of each iteration of each GCN loop (block `first`, right after the `OpLoopMerge` header, i.e. after each
  back jump and on entry), and after each inserted subroutine (in the call arm, before the merge). When the flag is set:
  `fault_stop` with the new `Fault::Wave` (bit 128, "stopped because another invocation of the wave reported an error").
  `s_endpgm` ends the invocation anyway.
- **Proof of termination (READ from the code).**
  1. Every cycle in the flow graph of the module passes through a back jump of the SPIR-V loop, and this leads to the header,
     which unconditionally jumps to `first`. Single-pass loops (the B1 latch, the subroutine) have an unreachable continue
     target, so they form no cycles.
  2. Between two checks an invocation therefore passes a path without a back jump, bounded by the size of the module
     (subroutines are inserted, no recursion).
  3. When the flag is visible to an invocation (ASSUMED: an atomic write in device scope becomes visible in finite time), the
     invocation ends at the nearest check, an error, or `s_endpgm`, i.e. at the latest after the rest of the current iteration:
     after the flag is set, no invocation executes more than one loop iteration.
  4. An invocation outside a loop ends in a finite number of steps (no cycles).
  - The executor guard (`op-3yj.4`) stays for programs that hang on hardware too.
- **R-M7 and barriers.** A stop with `Fault::Wave` does not set `lane_fault`. The flag is set only by an error. A per-lane error
  already sets `lane_fault`, so behind it barriers and scalar reads with a barrier are refused to the end of the program
  (propagated through merges and the assumption of the loop header). What remains is a level-0 error without `lane_fault`: the
  same condition in every invocation, so every invocation that reaches this instruction in this iteration ends on it. An
  invocation that sets the flag in iteration k has passed all barriers before this instruction in iteration k, so all others
  have passed them too. No invocation therefore waits at a barrier for an invocation stopped by the flag.
- **Harness.**
  - `check_faults_with`: a lane in EXEC reports the class of its run alone, or `Wave`; a lane whose run alone does not end (step
    limit) reports only `Wave`. A lane outside EXEC runs only the scalar path of the wave, up to the point where the interpreter
    stopped the wave. It reports nothing, `Wave`, or a scalar path error (NoSubroutine, BadReturn, scalar Memory), never a vector
    one. At least one invocation reports its own error (the dispatch result is an error).
  - **A run with EXEC = 0 is not a model of a lane outside EXEC** (MEASURED: 6 divergences in 40 000 programs of the reviewer's
    generator, with the first version of this run). It changes the decisions of the wave on EXEC: `s_cbranch_execnz` on the wave's
    EXEC (the wave's value at the start of the program) with EXEC = 0 goes a different way than all invocations of the module,
    including those outside EXEC (example: program 6060, `s_cbranch_execnz +1; s_swappc_b64`). Therefore I check a lane outside
    EXEC by its error class, not by its run.
  - `lanes_end`: when the run of the whole wave ends with an error, the run with EXEC = 0 and each lane of EXEC alone must end
    within the step limit, otherwise the program does not go to the GPU. The CFG shapes of `flow_props`: one run fewer (136
    compatible, 14 skipped instead of 137 and 13).
- **Reviewer's runs** (`zz_b1.rs` from round 3 in a local copy, without the classification "ORACLE-GAP", with the new
  `check_faults_with`; MEASURED):
  - `b1_cfg_run`, 20 000 programs (the range with the reviewer's 51 divergences): 2928 compatible, 830 compatible errors, 502 errors
    with lanes stopped by the flag, 26 errors in which a lane outside EXEC met a scalar path error after the first (per-lane) wave
    error, 3405 skipped (the lane alone does not end); **0 divergences**. The reviewer's criterion for "ORACLE-GAP" (READ from his
    `zz_b1.rs`) is a lane outside EXEC with an error word 0x4, 0x8 or 0x10 at class 0. I do not reproduce the list of 51 cases one
    by one. In the same range every run with an error now belongs to one of the three classes above: a compatible error, lanes
    stopped by the flag, or a lane outside EXEC with a scalar path error (26).
  - `b1_cfg_run`, 2000 programs: 319 compatible, 76 + 49 + 6 errors (as above), 302 skipped, 0 divergences. 40 000 programs:
    0 divergences.
  - `b1_fuzz`, 2000 programs: 296 compatible, 95 compatible errors, 0 divergences.
- **Cost** (MEASURED, M5 Pro):
  - corpora (`corpora` from unemups4, `differential`, release, 3 runs): 17.1/16.6/16.6 s before and 17.1/16.1/16.2 s after, i.e.
    no visible difference;
  - a uniform loop of 10^6 iterations (`v_add_f32`, `s_add_u32`, `s_cmp`, jump): about 40 ms before and about 180–215 ms after.
    One atomic read per iteration is visible in a tight loop (about 0.16 µs per iteration); the rule stays, as decided.

### C5: `continue` as the arm of inactive lanes (a03)

I keep the refusal R-c. The proof is not short. The arm of active lanes is an instance of the region (`c.enter()`), and a
`continue` from inside it leaves the instance without `c.leave()` and without `Ctx::exec_out`, so the facts in the latch would
need the same handling as the merge of a selection. One would also have to show that the latch (here `s_or_b64 exec`) works like
the merge for both arms. A candidate for later: a per-lane selection whose GCN merge is the continue block of a loop, translated
as a selection with the merge in `latch`.

**Oracles after round 3** (MEASURED, both NaN modes): differential test 246 + 1, unemups4 157, LLVM 60, LLVM with buffers 33,
conversions bitwise compatible, `flow_props` 177/300, CFG shapes 8126 (136 compatible of 150 runs, 14 skipped), property test
3320 modules, 0 invalid.

## Coordinator review, round 4

The "before" values are MEASURED on `ffe9ab4` (the same tests on the unfixed code, in a copy of the tree). Tests:
`tests/buffer_rules.rs` (round 4 section), moved from the reviewer's `zz_r4.rs`.

| # | Finding | Before (MEASURED) | Fix | After (MEASURED) |
|---|---|---|---|---|
| M1 | An interpolation error of the test ABI (`FAULT_INTERP_LDS`) only set a bit in the lane's word: no stop and no wave flag | `an_interpolation_fault_stops_the_invocation` (h2): lane 0 ran 200 000 iterations of a loop that the interpreter does not reach | `HostAbi::interpolate` returns the error condition, and the recompiler reports it as `Fault::Interp` (bit 256, the same value as `FAULT_INTERP_LDS`) via `fault_stop`, and sets `lane_fault`; contract: every program error goes through `HostAbi::fault` | every lane: `Fault::Interp`, v6 = 0, `check_faults` accepts 64 lanes |
| M2 | `check_faults_with` accepted a vector error of a lane outside EXEC (`Fault::Memory` is one bit for both kinds) | `a_vector_fault_outside_exec_is_rejected` (h1): "every lane Memory: Ok(64)"; reviewer: also lane 0 `Wave` with lane 1 (outside EXEC) `Memory` | outside EXEC, `Memory` only in a program with a scalar read (SMRD apart from `s_memtime`/`s_dcache_*`, also in subroutines), `NoSubroutine`/`BadReturn` only with `s_swappc`/`s_setpc`; "at least one own error" counted over EXEC lanes, unless the error of the whole wave stands at SMRD | both cases rejected, correct report accepted |
| m1 | `fault()` in the test ABI did the atomic OR of the flag unconditionally | loop of 10^5 with `buffer_load_dword`: 130–145 ms | atomic under `if when` | 127–138 ms |

**M1, review of error places in the test ABI (READ):**

- `interpolate` (`FAULT_INTERP_LDS`): this was a program error outside the C2 mechanism. Now the recompiler reports it
  (`Fault::Interp`).
- `record` (`FAULT_RECORDS`, overflow of the space for exports and messages): not a program error, only a capacity boundary of
  the harness. The interpreter has no counterpart. The comparison rejects every run with this bit (`compare`: non-zero error
  mask; `check_faults`: the bit belongs to no accepted class), so such a run is never "compatible".
- `mem_witness` (`FAULT_BOUNDARY`, R-M5 and R-M6): a model boundary; the run is not compared.
- The page table walk, resource, format, `v_div_*`, calls and returns: all go through the recompiler's `fault_stop`, so they carry
  the flag.

**M2: why not classification by offset.** A lane's error word does not carry the instruction offset, so the module does not say
whether a lane's `Memory` outside EXEC comes from SMRD. The program rule ("has a scalar read", "has a call") is the strictest
without a change of the test ABI. The offset of the whole wave's error (from the interpreter) serves only to decide whether a lane
outside EXEC may be the sole reporter.

**Runs after M2** (MEASURED): CFG shapes of `flow_props` unchanged (8126, 150, 136, 14); property test 3320 modules, 0 invalid.
The reviewer's error runs (`b1_cfg_run` 20 000: 2928 / 830 / 502 / 26 / 3405 skipped; 2000: 319 / 76 / 49 / 6 / 302; `b1_fuzz`
2000: 296 / 95) are unchanged in numbers and **without divergences**: the 26 and 6 cases of a lane outside EXEC with a scalar path
error are programs with SMRD or a call.

**Cost after m1** (MEASURED, M5 Pro, 6 runs, first one a warm-up):

- uniform loop 10^6: `acd3df4` about 40 ms; `ffe9ab4` and after m1 182–215 ms (the loop has no error place, m1 does not affect it);
- loop 10^5 with `buffer_load_dword`: `acd3df4` 112–118 ms; before m1 130–145 ms; after m1 127–138 ms.

**Candidate (unchanged):** `s_buffer_load_dword vcc_lo` after a `v_cmp` is still refused (W2): with a range check the recompiler
reads the old value of VCC_LO, which is a per-lane mask. A coverage gap, conservative.

**Oracles after round 4** (MEASURED, both NaN modes): differential test 246 + 1, unemups4 157, LLVM 60, LLVM with buffers 33,
conversions bitwise compatible, `flow_props` 177/300, CFG shapes 8126.
