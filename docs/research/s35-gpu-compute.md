# S35 GPU compute, phase 1: buffer-only dispatches on Vulkan

2026-12-08. Target implementation on `port/s35-gpu-compute`. No architecture or ADR
files changed. No commits, merges, pushes, VMs, private captures or Sony bytes.

Batch 6 (`docs/research/s35-compute-launch.md`) runs graphics-queue `DISPATCH_DIRECT`
and `DISPATCH_INDIRECT` on the bounded CPU wave interpreter. This phase adds a
second route: the GCN recompiler (`graphics/gcn-spirv`) translates an admitted
compute program to a GLCompute SPIR-V module, and the Vulkan backend runs the
dispatch to completion. The launch contract, the MAP translation, the store
commit and the ordering with draws and labels are the ones batch 6 defined. Only
the place where the invocations run changes. Programs the GPU route refuses, and
GPU runs that report any fault, run on the interpreter; nothing is skipped.

Phase 1 covers buffer-only programs: MUBUF and MTBUF loads and stores and
`s_buffer_load`/`s_load` that the recompiler lowers. LDS, workgroup barriers and
image access stay on the interpreter (or its refusals) until phase 2.

## Route selection

`DrawEngine::compute_route` (`graphics/runtime/src/compute_gpu.rs`):

| Route | Who selects it | Behaviour |
| --- | --- | --- |
| `Interpreter` | library default (`DrawEngine::default()`) | batch 6 unchanged; never creates a Vulkan device |
| `Gpu` | `opgpu vhost --draws` and `opgpu replay --draws`; `OPGPU_COMPUTE=interpreter` selects `Interpreter` | GPU when admitted, interpreter otherwise |
| `Compare` | tests only | both routes; the dispatch faults unless the staged bytes are identical |

The frontend prints `opgpu: compute route=...` at start. A transport reset keeps
the route. The library default stays `Interpreter`, so every existing CPU test
and tool that builds `DrawEngine::default()` runs exactly as before.

A dispatch passes, in order:

1. The batch 6 launch decoding and refusals (RSRC checks, launch decoder, 1024-thread
   groups, program read through the MAPs, static admission, `compute_inputs::validate`).
   These are shared by both routes, so a program the interpreter refuses by name is
   refused by name on the GPU route too.
2. GPU admission (`compute_gpu::admit`): every reachable CFG cycle is refused with
   "GPU compute loop without a proven bound". This route proves no loop bounds;
   even a conditional loop with a syntactic exit stays on the bounded interpreter.
   Any MIMG instruction is refused with "compute images on the GPU route are phase 2".
   A nonzero LDS allocation, any DS instruction or `s_barrier` is refused with
   "compute LDS on the GPU route is phase 2": since batch 8 the shared admission
   accepts LDS and workgroup barriers for the interpreter's cooperative workgroups
   (`compute_lds.rs`), and those programs stay there.
3. Translation with `compile_full_shape` and the compute host ABI
   (`graphics/runtime/src/compute_abi.rs`), NaN mode GCN, the engine's float mode.
   Every recompiler refusal (R-M1 load after vector store, `s_barrier` "on the GPU
   compute route (phase 2)", unsupported instructions) is a GPU refusal. Translation
   happens before the device is touched: a refused program never creates one.
4. Device creation (shared with draws, created on first use; a failure is remembered
   and the interpreter keeps every later dispatch), device limits (local size,
   invocations, group counts), mirror refresh, upload, dispatch, readback, store
   commit checks.

Any refusal or failure in 2 to 4 is counted in `ComputeStats::refusals` by a bounded
reason class and the dispatch runs on the interpreter, which keeps its own budgets
(`MAX_THREADS`, the cleared-LDS budget, steps, I/O) and its exact faults. The
interpreter's thread and LDS budgets are therefore checked only on the interpreter
path: a 1920x1080 clear that the interpreter refuses runs on the GPU.
Both routes return an uncommitted result (the interpreter's transaction or the
GPU's checked runs) that one commit step publishes with `commit_runs`. In discovery
mode (`OPGPU_DISCOVERY=1`) a dispatch refusal found before that commit is skipped
as before, including the `Compare` route's GPU refusal; a GPU refusal on the `Gpu`
route is not a refusal, because the interpreter decides the dispatch. A GPU refusal never becomes a fault on the
`Gpu` route; on the `Compare` route it is a fault ("compute compare: GPU route
refused: ...").

Log actions: `executed_compute` (interpreter), `executed_compute_gpu`,
`executed_compute_compared`, `compute_no_work` (unchanged).

## Launch model

`graphics/gcn-spirv/src/compute.rs` holds the execution model; the ABI supplies only
where launch values come from.

- One Vulkan workgroup is one GCN workgroup. `LocalSize` is COMPUTE_NUM_THREAD_X/Y/Z
  (at most 1024 invocations, checked against the device limits).
- Waves are 64 invocations in `LocalInvocationIndex` order (X fastest), as in batch 6.
  The lane is `LocalInvocationIndex & 63`. The initial EXEC is all 64 lanes for full
  waves; the last wave of a partial group gets exactly its real lanes, computed at
  compile time from the group size.
- Thread-ID VGPRs are `LocalInvocationId.{x,y,z}` and keep their group-relative
  values in every wave, as in batch 6.
- Workgroup-ID SGPRs are `WorkgroupId[axis] + COMPUTE_START[axis]`. The host
  dispatches `end - start` groups per axis and passes START in push constants, so
  START and FORCE_START_AT_000 behave as on the interpreter.
- User SGPRs come from the 16 COMPUTE_USER_DATA words written to the heap for every
  dispatch. TG_SIZE, scratch and other system SGPRs have no launch contract and are
  undefined to the recompiler (the shared admission already refuses TG_SIZE).
- RSRC1 supplies the SGPR/VGPR allocation and the initial MODE, as for draws.

Push constants (128 bytes, compute stage only; addresses are little-endian u64
pairs): mirror root, status word, user data, store-pool keys, masks and data, code
VA, START x/y/z, store-pool slot mask. No descriptor set is bound.

## Memory

### Reads

Loads use the same MAP mirror and byte-coverage walk as graphics
(`shader::mirror_word`, factored out of `GraphicsAbi::mem_read_body` without
changing the graphics SPIR-V: a fingerprint of a graphics read body was identical
before and after). The compute route keeps its own `mirror::Cache` and device heap,
so the draw path's mirror and its upload certificates are untouched. The selection
is wide (buffer addresses are known only while the program runs) and host import is
used exactly when draws use it. Unmapped bytes, non-readable MAPs and VAs outside 40
bits translate to zero, which the recompiler reports as a memory fault.

### Stores

GPU stores never reach guest memory, the mirror or the heap. Every stored word goes
to a store pool in a separate scratch buffer:

- an open-addressed table of 16384 slots keyed by guest page (`(va >> 12) + 1`,
  32-bit `OpAtomicCompareExchange`, Fibonacci hash, at most 64 linear probes);
- per slot, a 4 KiB data page and a 512-byte byte mask (one bit per guest byte).

`mem_word(Write)` returns the address of the word inside the staged page;
`mem_witness` ORs the bytes the lane writes into the page's mask before the store.
Every compute store uses a whole-word compare/exchange loop that merges its byte
mask with the observed word, including full-word stores. Competing stores to one
byte choose a writer's byte without combining their bits; disjoint byte writers
preserve each other's bytes. The ABI opts into this lowering; graphics keeps its
existing store lowering. CAS retries require contention from another successful
write; admitted guest programs are acyclic and make only finitely many stores.
The pool keys and masks are cleared on the device before each dispatch. A full pool
sets a status bit outside the recompiler's fault bits (`STORE_POOL_FULL`, bit 28).
The pool holds 64 MiB of distinct written pages per dispatch; a larger footprint
runs on the interpreter (which refuses more than 1 MiB of stores anyway).

After completion the executor reads the status word. Any set bit (program fault,
pool full) discards the run. Otherwise it reads the keys, then the mask and data of
each used slot, turns each contiguous marked run into a guest VA range and passes it
through `Mappings::check_write` and `write_segments`, the same translation and
permission check as an interpreter store. The physical runs are sorted; two runs
that reach one physical byte through two VAs are refused (no defined order between
invocations), as is any run outside writable MAPs. The interpreter then decides the
dispatch, and reports its exact fault where there is one.

The checked runs are published by `compute::commit_runs`, now shared by both routes:
preflight of every destination, undo image, `Backing::write`, rollback on failure.
GPU dispatches are therefore all-or-nothing exactly like interpreter dispatches, and
publication follows the existing rules: bytes are in guest memory before the next
CP packet, before following draws refresh their mirrors and before any label.

### R-M7 and the wave barrier

The recompiler asks the ABI for a wave barrier after scalar loads in store programs
(R-M7), so that no store can change what another invocation's scalar load observes.
In this ABI no load reads the store pool, so every load observes pre-dispatch memory
and the barrier has nothing to order; `wave_barrier` is empty. `s_barrier` is
refused (phase 2).

## Ordering with graphics and labels

The executor's call site is batch 6's: `flush_draws("compute_dispatch")` drains and
materializes prior draws before the dispatch reads memory, so draw results are in
guest memory (and reach the compute mirror through its refresh). The GPU dispatch
is submitted under the lane's submission lock as an immediate command buffer and
waited for with the same 5 s completion contract as other immediate work. A
transfer/host-to-compute barrier precedes it and a compute-to-host barrier follows
it. The executor commits the stores before it returns, so a following
`RELEASE_MEM`/`EVENT_WRITE_EOP`, `WRITE_DATA`, `DMA_DATA`, indirect-argument read or
draw sees them. No label is written for a dispatch that has not completed and
committed. Compute queues (batches 9 to 11) reach the same executor path: a ring
dispatch serviced by `service_queue` takes the same route selection with the lane's
engine.

## Determinism and its boundary

For an admitted program whose invocations do not race (no byte is written by one
invocation and read or written by another within one dispatch), both routes stage
the same bytes: loads see pre-dispatch memory on both routes, every lane's stores
are in program order, and the commit is shared. `ComputeRoute::Compare` checks this
in tests: it runs the GPU route, then the interpreter transaction, compares the GPU's
checked physical bytes with the interpreter's dirty map byte for byte (including
which bytes were written) and commits the interpreter's result only when they are
equal. Determinism is tested under `FloatMode::Exact`; `Fast` is the same process
policy deviation as for draws.

Racing programs are the named boundary. The interpreter runs waves serially with
store-to-load forwarding, so a later wave observes an earlier wave's stores and the
last writer of a byte is the last wave in linear order. On the GPU every load sees
pre-dispatch memory and the last writer among concurrent invocations is undefined.
Each published byte still comes from one invocation's store: colliding values
must never be combined into a byte no invocation wrote. The two routes can choose
different legal winners for an unsynchronized dispatch.
Detecting cross-invocation read-after-write exactly needs per-byte reader identity
and is left for phase 2 with LDS and barriers (proposed: per-byte read masks plus a
writer lane id per staged word; a conflict discards the GPU run).

## Costs

- Draw-only submissions: unchanged. Nothing in the draw path runs compute code, and
  the graphics SPIR-V and shader keys are unchanged (Celeste has no compute).
- Per GPU dispatch: one wide refresh of the compute mirror (copies of readable pages
  unless they are host-imported), upload of changed ranges, a fill of 2.1 MiB of
  pool keys and masks, one synchronous submission, and readback of 64 KiB of keys
  plus 4.5 KiB per written page. A second mirror is the price of not touching the
  draw path's certificates; sharing it is a later optimization.
- Device memory, allocated on the first GPU dispatch: the heap (mirror size) and the
  ~66 MiB store pool, both host-visible and coherent.
- Translation is cached per (program, RSRC1/RSRC2, NUM_THREAD, float mode), 64
  entries, including negative results; pipelines are cached per module on the lane.

## Tests

`graphics/runtime/tests/compute_gpu.rs` (Vulkan tests are `#[ignore]` like the other
backend tests; run with `--include-ignored`) and unit tests in `compute_gpu.rs`. The kernels
are authored for gfx701 and assembled with LLVM 21 `llvm-mc -mcpu=gfx701`
(`tests/support/compute_gpu_kernels.rs`, plus batch 6's `compute_ids.inc`):

- fill with partial waves and multiple groups (1, 31, 48x3, 64x7, 65, 1024 threads),
  compared with the interpreter;
- copy with xor, and a second dispatch that reads the first one's GPU stores, on
  `Gpu` and `Compare`;
- local and workgroup IDs with nonzero COMPUTE_START, strided records with dword,
  byte and unaligned short stores, and a scalar constant load in a store program,
  compared with the interpreter;
- `tests/compute_draws.rs`: draw then compute (the dispatch reads the draw's render
  target) and compute then draw (the dispatch fills the vertex buffer), in Faithful
  and Resident modes, now also on `Compare`;
- a 1920x1080 clear (2,073,600 threads) on the GPU, which the interpreter refuses by
  its thread budget;
- fallbacks: aliased stores through two VAs, a store outside the MAPs and a load from
  an unmapped VA run on the interpreter (with its exact fault), and the next
  dispatch starts with a clear status;
- CPU only: a recompiler refusal (R-M1) stays on the interpreter without creating a
  device and is a fault on `Compare`; `Interpreter` is the library default; `s_barrier`
  and MIMG are refused by name; an LDS workgroup reduction on the `Gpu` route runs on
  the interpreter's workgroups with its LDS refusal counted; modules are cached; staged pages become sorted,
  checked, disjoint runs; every admitted kernel validates with `spirv-val
  --target-env vulkan1.1` under both float modes.
- Review 1: unconditional and input-dependent loops fall back before device creation;
  a nonterminating input returns `StepLimit` without stores or EOP publication, and
  a terminating input commits through the interpreter. Backward acyclic edges remain
  admitted. GPU regressions exercise racing byte writers (only either written byte
  is accepted), adjacent byte writers compared to the interpreter, and untouched
  neighboring bytes. Module checks forbid split AND/OR and plain physical stores
  on the compute route, including for full-word stores. `gcn-spirv/tests/atomic_stores.rs`
  executes the emitted helper on the CPU with a competing write injected between
  load and CAS, checking retry and preservation of the competing writer's other bytes.

## Proposed architecture amendment for the supervisor

For chapter 09, after review: Graphics-queue CS dispatches have two routes behind one
launch contract. Buffer-only programs the recompiler admits run as GLCompute
pipelines (one Vulkan workgroup per GCN workgroup, 64-lane waves in linear order,
START added to WorkgroupId) that read guest memory through the MAP mirror and stage
their stores in a device store pool; the executor checks the staged bytes through
the MAPs and commits them with the interpreter's all-or-nothing commit before any
following packet or label. Everything else, and every GPU run that faults or cannot
be committed, runs on the bounded interpreter. Racing invocations within one dispatch
may observe a different legal order than the interpreter. LDS, workgroup barriers and
images on the GPU are phase 2.
