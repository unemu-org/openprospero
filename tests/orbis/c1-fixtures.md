# S32 M2t-2 packet F: own fixture contract v1

Source-only implementation, 2026-11-06. These are authored BSD-2-Clause fixtures,
reference arithmetic and build recipes, not C1 measurements. No binary was built
or executed for this packet. No Sony bytes, addresses or decoded material are used.

`c1_fixtures.py` defines the machine-readable contract and reference arithmetic.
`build.py --c1-only` emits `<out>/c1-fixtures.json` and stages an identical copy
beside the images under `<out>/extra/root/orbis/`. R/H consume that manifest,
including source and image hashes, rather than guessing work from filenames.
Built manifests say `BUILT_NOT_RUN`; the private source-review manifest says
`SOURCE_ONLY_NOT_BUILT` and has null binary hashes. Neither is measurement data.
Use a fresh output directory for each invocation; filenames omit iterations and
a previous directory/manifest must never be used after a failed build.

## Shared payload and work

Every CPU image links `xlate_c1_kernels.S` with the same explicit definitions.
`xlate_c1_static.S` supplies the static `_start`; `xlate_c1_cpu.c` supplies the
orbsdk `main`. Both call `xlate_c1_run`, including its marker/checksum logic.
The dynamic variant retains the existing helper's CRT and imports of
`libSceLibcInternal` and `libkernel`. The static ELF uses the existing `sce.ld`
layout and SCE executable type. It is the common ELF for R's c1run, with its own
read/execute and read/write segments; c1run must use guest-address translation.
There is no Sony loader or HLE in this fixture packet.

The build selects exactly one leaf `xlate_c1_payload` per image. Inputs are
compile-time constants: N in [1, 2147483647] and warmup in {0,1}. No arguments,
environment variables, native PPID, allocation or clock choose the work. The
payload has no calls, syscalls, CPUID or rdtsc. All returns use the SysV ABI.
Binary64 SSE2 work is finite and exact at every allowed N, independently of
rounding mode. Distinct lane increments and a weighted integer fold on every
iteration retain shuffle effects even when N is even. The lane values stay
below 2+2N (and therefore below 2^53); the accumulated checksum fits in u64.

Let S = 0x12345678 and c[k] = floor(N/256) + (k < N mod 256).
For SSE2 let M = floor(N/2) and O = N mod 2.
Counts below are **source-derived guest instructions**, from payload entry
through its `ret`, for one invocation. They are not backend instruction counters.

| ID / workload | Exact work and expected checksum | Payload instructions | Default N |
|---|---|---|---|
| 1 integer | N dependency/branch iterations; S + 8 floor(N/2) + 5 (N mod 2) | 3 + 5N + ceil(N/2) | 1048576 |
| 2 memory | Reseed 256 qwords to k, then N load/add-3/store/accumulate operations, index i mod 256; sum over k of c[k]k + 3c[k](c[k]+1)/2 | 1031 + 8N | 1048576 |
| 3 sse2 | Seed [1,2]; N packed add-[1,2] and lane swaps; accumulate lane0 + 3 lane1 every iteration; 12M² + 17M + O(12M+10) | 6 + 11N | 1048576 |
| 4 chain_tiny | N passes over 16 distinct add/jump pairs; S + 16N | 3 + 34N | 1048576 |
| 5 chain_large | N passes over 1024 distinct add/jump pairs; S + 1024N | 3 + 2050N | 4096 |
| 6 empty | Return S, independent of N; zero work items | 2 | 1048576 |

`work_items` counts integer iterations, memory load/store pairs, SSE lane
additions (2N), chain add/jump pairs (16N/1024N), or zero. Chain pair counts
are not a claim about successful JIT blocks/regions. Alignment padding is
jumped over, not executed. Memory reseeding is inside the payload and its
instruction count; it is included consistently on every leg and invocation.
Warm runs invoke the payload once untimed after READY, then once inside the
bracket. Cold runs omit the untimed invocation and require a fresh process/cache.
Warm/cold are different cells. A chain's first pass is cold only in the cold cell;
repeat passes at N > 1 execute already visited code. There is no two-thread
contention claim here; the lock experiment still needs two disjoint chains and
the approved thread/VM sharing interface in R/H.

## Marker and result ABI for R/H

CPU runs issue exactly three **Orbis syscall 39 getppid** markers, in order:
READY=1, START=2, END=3. At each syscall instruction:

| Register | Value |
|---|---|
| rax | 39 |
| rdi | 0x31463143 (v1 magic) |
| rsi | sequence 1, 2, 3 |
| rdx | workload ID |
| r10 | N |
| r8 | warmup 0 or 1 |
| r9 | protocol version 1 |

The assembly sets these directly; the C init-marker helper uses fixed register
variables for r10/r8/r9. The syscall's return value is ignored. **getppid has no
decoded arguments.** H must capture raw registers at entry (and verify their
preservation through translated dispatch); decoded systrace arguments cannot
establish this ABI. PID/TID come from the trace/harness, never from the checksum.

Entry-to-entry START/END timing includes the START return path, payload call/ret,
the result store and END argument preparation, and excludes END's return path.
It excludes checksum checking and record output. Build and pair the empty cell
with the same mode, N, leg and configuration; retain both raw totals and signed
empty-corrected intervals. The empty payload's two instructions remain in that
control; full payload instruction counts cannot be divided into corrected time
without stating that convention. Marker/bracket, warmup and startup instructions
must be counted separately from the table when comparing engine counts.

After END, CPU fixtures write exactly 80 bytes to fd 1 using Orbis syscall 4.
This is ten little-endian u64 values, in order:

1. magic 0x31463143
2. version 1
3. workload ID
4. N
5. warmup
6. actual checksum
7. expected checksum
8. checksum status (0 equal, 1 unequal)
9. work_items
10. reserved zero

Exit syscall 1 uses status 0 for success, 1 for checksum mismatch, 2 for a failed
or short record write. No record-write retry is hidden in timing. R's static
runner needs only bounded marker-39, record-write-4 and exit-1 handling, rejecting
every other syscall. The dynamic images also execute libkernel/CRT startup and
exit syscalls and must run through the real embedder, not that bounded runner.
H validates all three markers, raw tags, single main PID/TID, record size/fields,
checksum/work, exit status and pinned configuration/hash before accepting timing.

## Libkernel timing twins and compatibility

`XLATE_C1_TIMING=1` builds `xlate_lk_empty_timing` (ID 7) and
`xlate_lk_thr_timing` (ID 8), with the same existing sources and verdicts. Both
emit READY at main entry, START immediately after READY and END at the old
write-marker site. Their marker N and warmup are zero. The empty twin still
returns 7; the thread twin still checks creation/join/TLS and returns 0 on
success or the original 1..5 error. Early failures omit END and invalidate timing.
There is no 80-byte CPU checksum record for init twins: check the exit verdict.
Exec-to-READY measures initialization; START-to-END for the thread twin adds the
original TLS/create/join work. The empty twin supplies the empty marker bracket.
These are cold startup images; they do not warm the original libkernel first.

Without the define, both existing fixtures retain their original write(-1)
marker and differential signature. The normal builder still selects only the
42 M2t-1 standalone assembly images via `xlate_static_sources()`; it does not
attempt to link the new C1 assembly templates alone. No default gate selection,
XI ABI, sysctl, production translator policy or x86jit pin changes in F.

## Supervisor build and validation

The worker ran only Python source/reference/manifest tests. `c1_source.py`
interprets the supported payload assembly subset directly, including header
constants, immediates, register widths, memory, conditional branches, `.rept`
and SSE2 lane selection. Tests compare executed checksums and instruction
counts with the manifest formulas at odd/even and array boundaries. Mutation
checks include integer add-3 to add-4, reversed seed/increment lanes and every
incorrect SHUFPD selector at default N=1048576. With two lanes the reversed
swap selectors are the identity; all three other selector encodings are tested.
Unknown instructions and nonterminating loops fail. This is source arithmetic
validation; assembly encoding and translator correctness still need the later
supervisor checks. Supervisor steps:

1. Freeze the integrated source/toolchain/SDK/kernel/x86jit hashes and validate
   that main's EPYC-Rome-v1 oracle change has landed. Run oracle calibration at
   that profile before retaining timings. Review/freeze this v1 raw-register and
   record contract with R/H; no numeric XI report assignments are made here.
2. Build into a fresh private directory, for example:
   `python3 tests/orbis/build.py --c1-only --out /private/tmp/m2t2/F/build-001`.
   `--orbsdk` and `LLVM_BIN` select the existing helper's toolchain. Defaults
   produce 24 CPU images (six workloads, two modes, two variants), two init
   twins, and the hashed manifest. `--c1-workload` is repeatable;
   `--c1-iterations N --c1-mode warm|cold` fixes a pilot-selected cell. Rebuild
   its paired empty cell with the identical N/mode. These options require
   `--c1-only`, which bypasses the kernel/translator/full-image build paths.
3. Inspect the built own ELFs: static segment bounds/type/entry and no imports;
   dynamic dependencies exactly libSceLibcInternal.prx and libkernel.prx; TLS
   only where expected for the thread twin. Compare the payload disassemblies
   between static/dynamic variants modulo relocations, verify the leaf has no
   call/syscall/clock, count executed instructions for odd/even/boundary N and
   verify all six raw tags at native and translated entry. Check stack alignment,
   record length, error/short-write handling and unchanged old fixture output.
4. With R/H integrated, stage the manifest/images and serially run native and
   translated Mac TCG oracle cells, and static c1run macOS/HVF cells. Require
   exact checksum/work agreement. Full differential/count/compile/lock runs
   remain separate from sparse primary timing. The supervisor runs the full
   gate and existing libkernel correctness images; no worker build result is
   implied. Pilot counts/timeouts first, then the design's three sessions and
   ten valid repetitions per cell with invalid attempts retained.

Owner decisions carried forward: budgets 33.3 ms then 16.7 ms; no new early-stop
threshold; arm64 gate work is the publication/native-svc proxy; about two
supervisor days; translator memory <=25% of guest RAM and AOT cache <=2 GiB;
boot criterion (c) is translated arm64 ShellUI boot no slower than today's
amd64 TCG boot. None of these fixtures establishes a frame/boot projection,
real arm64 XI result or C1 pass. Build/ELF inspection, raw-register capture,
cross-leg checksum checks, two-thread lock cells and all measurements remain
supervisor/integration work. Beads access was blocked by the sandbox's Dolt
LOCK error; no issue was claimed, updated or closed by this worker.

## Opt-in contention extension (workload 9)

`--c1-workload contention` builds warm/cold static and dynamic CPU twins. This
selection is additional to the ordinary six workloads, which remain the default.
Each fixture describes two disjoint 1,024-block leaf chains. Checksum, work and
source instruction count are per thread: `0x12345678 + 1024*N`, `1024*N`, and
`3 + 2050*N`, respectively. The manifest records IDs [0,1], shared VM, per-thread
work, and a barrier after READY/optional warmup and before START.

F2 uses r9 `2|(thread_id<<32)` for markers, version 2 in results, and the final
result word for thread ID. Static images are for c1run only: rdi seeds the thread
ID, and getppid marker sequence 4 requests its host rendezvous. The CPU twin
creates two libkernel pthreads and uses `scePthreadBarrierWait` outside timing.
Each thread owns its stack result record. The two leaves share a source template
but have different guest PCs. Warmup invokes only that thread's leaf.

Only a `c1-f2` workload-9 manifest admits two c1run host threads sharing a single
VM/cache/JIT; primary timing is refused. The existing sparse XI collector does
not accept this extension. Collect TCG contention using the native amd64 c1run,
then HVF and macOS with their native c1run binaries, serially. These are compute
runner diagnostics, not real XI or init measurements. Validate native CPU twins
separately before making native/translated claims.
