# S35: scalar loads after a branch on the SCC of a per-lane mask (W3)

2026-12-09. Branch `port/s35-scc-smem`, follows `docs/research/s35-scc-mask.md` (bead
`op-3yj.3`, main `f329cb9f`). No architecture or ADR files changed. No console run, VM or
board job. No Sony code or shader bytes are in the repository; the tests use
hand-written programs.

## Problem

Little Nightmares run ln21 has 674 shader compile refusals with the reason "SCC of a
per-lane mask: a scalar memory access after the branch may fault with EXEC zero (design
note W3)". It is the largest compile refusal of the run. It covers three pixel shaders:

| Program | Branch |
|---|---|
| 0x8853e6000 | dword 19, `s_cbranch_scc0` |
| 0x8853e8400 | dword 46, `s_cbranch_scc0` |
| 0x8853ecc00 | dword 46, `s_cbranch_scc0` |

The log prints only the branch's words. It does not print the scalar load, and the run's
captures do not hold these programs: `draw-frame.opgpdump` is another draw. So the
program shapes are not known yet. This branch adds the diagnostic (below), and the next
run will name each load.

Review 1 of the SCC rule refused every SMRD after the branch. Here is why. The host
forces every invocation onto the `T != 0` side. A wave whose lanes are all dead runs that
side on the host. The hardware sends the same wave to the `T == 0` side. A scalar load is
not masked by EXEC, so the host runs a load that the hardware skipped. If that load
faults on the host (`Fault::Memory`, the invocation stops), the outcome differs from the
hardware's.

## When such a load is harmless

Take an all-dead wave on the host's forced side. Its scalar state at the branch is the
same as on the hardware. Every later effect has EXEC 0 in its lanes (the existing
dataflow proves this). The scalar control flow after the branch has no cycles, and every
path is checked. So the value a load gives can only feed:

- work that has no effect,
- branches between paths that are all proven,
- the address of another load, which needs its own proof.

The load is therefore harmless exactly when it cannot fault. One of two facts proves
that.

### 1. Covered by a load the invocation already made (static)

This is a forward must-dataflow from the program's entry, joined by intersection. The
facts are the loads this invocation has run, as tuples (form, first base SGPR, offset,
dwords), whose address registers still hold the same values:

- `s_load_*` and `s_buffer_load_*` are different forms.
- The offset is an immediate or literal dword offset, or an SGPR byte offset.
- Any possible write to a base pair or quad, or to the offset SGPR, ends the fact. The
  writes are `clobbers`, the closed effect model of the SCC rule, so an unknown opcode
  ends every fact. A load that overwrites its own base makes no fact. A call clears all
  facts.

A later load is covered when an earlier fact has the same form, base and offset kind,
and its words include all of the later load's words:

- Immediate offsets: `x <= y` and `y + n <= x + n'`.
- SGPR offsets: the same register and `n <= n'`.

Why the covered load cannot fault:

- The earlier load did not fault, because a fault stops the invocation.
- Its words are `align4(base + 4k) + 4j`, from the same register values. The MAP does
  not change during a draw.
- `s_buffer_load` uses the same V#, so it has the same range check. A word of the later
  load that is in range was in range for the earlier load, and was read then. A word
  out of range reads nothing.
- An `s_load` start cannot overflow where the earlier one did not. The earlier load's
  first word was mapped, so it is below 2^40.

Per-lane regions:

- An invocation outside EXEC takes the CFG edge that skips the arm (rule R-c). So a
  cover inside a per-lane arm before the kill does not count, because the must-join
  removes it.
- A load after the branch that is itself proven is a cover for later loads.

### 2. Validated by the draw (runtime)

A new `HostAbi::scalar_load_mapped(offset)` defaults to false. The graphics ABI answers
from the draw's descriptor discovery (`textures::discover_with_read`). For every scalar
load whose address that walk resolved, it records the load's offset
(`discover_resident_plan_loads`). The walk resolves values from the user SGPRs,
constants, simple SALU, and words read by earlier resolved loads. Values on joined paths
are kept only when they are equal, and loops, calls and relative addressing are refused.

The walk read every word the load makes, through MAP with `GPU_READ`. That is the
permission the module's `mem_word` checks. Any failed read ends the draw first:

- `Memory` in a block reached on every path,
- `skipped_image_descriptor_conditional_memory` in any other block.

A resolved address uses only inputs that are the same for the whole draw, so it is the
address every wave computes, including an all-dead one. The proof is recorded only when
the load's destination is an SGPR. The draw keeps only the proofs a per-lane SCC branch may consult: the scalar loads
reachable after an `s_cbranch_scc*` whose SCC a 64-bit bitwise operation wrote
(`opgpu_gcn_spirv::scc_scalar_load_sites`, cached in `draw_programs::Analyzed`). That
set is part of `AbiKey`, so a cached module is not reused for a draw without the proof.
An empty set hashes nothing (`ScalarLoadProofs`), so programs without such a branch, all
of Celeste among them, keep their key fingerprints, `structural_abi` included.

One fix was needed for the proof to hold. Before, a scalar buffer word that was out of
range kept the register's old value in the non-audit walk. The recompiler and
`gcn::interp` write 0 there. The walk now writes 0. Before the fix, a later load based on
that register could have been resolved to an address the module never computes.

The ABI proof is used only when the main program is translated, because its offsets
name main-program dwords. Inside an inlined subroutine only covers count, and discovery
refuses programs with calls anyway.

### What stays refused

Everything else keeps the named refusal:

- a base the walk cannot resolve,
- a draw without images, because discovery runs only for programs that sample,
- loads that are not `s_load_dword*` or `s_buffer_load_dword*` (`s_memtime`,
  `s_dcache_inv*`),
- the loop and other refusals of `s35-scc-mask.md`.

Loads before the branch, including those between the SCC producer and the branch, need no
proof, as before.

## Diagnostic

When the compile refusal is this reason, its line now ends with
`smem_unproven=N` and, for each unproven load (at most eight):

```
[smem_dw=<dword> <name> base=s[a:b] base_src=<src> off=imm:K|literal:K|sN off_src=<src> insn_words=[...]]
```

`<src>` is the writer of the register on every path:

- `entry`: the value at wave start, a user or system SGPR,
- `<name>@<dword>`: the instruction that wrote it,
- `mixed`.

The list comes from `opgpu_gcn_spirv::unproven_scalar_loads`, which takes the draw's
proofs into account. It is printed once per refusal class, as before.

## Validation (MEASURED on this Mac, MoltenVK)

Only Rust was built, with lld, C/C++ compilers disabled, and a private target directory.

`graphics/gcn-spirv/tests/scc_mask.rs` (16 tests, all pass):

- Covered loads are admitted and pass `spirv-val`, for both forms, every width, SCC0 and
  SCC1. The cases are: the same load, its last dword, a sub-range, behind an EXEC clear,
  on one arm of a scalar branch, a cover between the SCC producer and the branch, an
  SGPR offset, and a chain of covered loads.
- Each of these keeps `SCALAR_MEMORY`: a dword past or before the cover, a wider load,
  another base, the other form, the base or offset register written after the cover, a
  cover that overwrote its own base, a cover on one scalar arm only (before or after the
  kill), an immediate cover for an SGPR-offset load, and a cover inside a per-lane EXEC
  arm before the kill.
- ABI-validated loads are admitted only at the validated offset, and they cover later
  loads.
- The diagnostic text and the site set are checked.
- The covered-load GPU differential runs against `gcn::interp` for all live lanes, odd
  dead quads, one live lane and all lanes dead, for both forms and SCC0/SCC1. With all
  lanes dead, the interpreter exits, while the module runs the covered reload and agrees.

`graphics/runtime/tests/draws.rs`: a textured kill fixture that keeps its user pointer
and loads after the kill.

- A table word nothing read before the kill is admitted only with discovery's proof.
- The S# word read before the kill is admitted without the proof.
- A base that discovery cannot resolve is refused.
- The live draw path skips that draw with the new diagnostic.
- The ignored Vulkan test: both admitted shapes render exactly as the plain kill
  fixture, for no pixel and for every pixel killed.
- The `AbiKey` test covers the new field and the empty fingerprint.

Full suites:

- `gcn-spirv` with `--include-ignored`: 181 passed, 2 failed.
  - `point_sampling_emits_only_the_admitted_conversion_and_no_lerp` also fails on main.
  - `corpora::unemups4_programs_agree` needs `UNEMUPS4`.
  - The LLVM corpus, `flow_props` and every other suite pass.
- `runtime` default run, after the final change: 913 passed, 1 failed
  (`vhost::tests::profile_sync_logs_rejections_once`, known), 266 ignored.
- `runtime` with `--include-ignored`, before the site filter was added: 1163 passed,
  17 failed. The targeted tests were rerun after the filter.
  - 14 of the 17 also fail on main when the same tests run there. They are the private
    benchmarks and captures, `pooling::*`, part of `interval_differential`, `synthetic_shape_gpu_costs`
    (needs `OPGPU_GPU_TIMESTAMPS`) and `vhost::tests::profile_sync_logs_rejections_once`.
  - The other 3 (`gpu_resident_review5_*`, two `resident_fault_prefix_*`) pass when run
    alone on this branch. They fail only under the parallel `--include-ignored` load.

Celeste r25/r26 captures (Dane, read-only), compiled with main `f329cb9f` and with this
branch:

- The harness is temporary and not committed.
- The branch side uses `discover_with_loads`, the site filter and `with_scalar_loads`,
  as the live path does.
- All 26 SPIR-V modules and all 26 `specialization_fields` key files are byte-identical.

## Open

- The LN programs' loads are still unknown. The next LN run's diagnostic names them.
  If their bases come from somewhere discovery cannot resolve (for example
  `v_readfirstlane`), a third proof would be needed.
- A load inside a per-lane EXEC arm entered with EXEC proven free of dead lanes is
  harmless too: only live invocations enter the arm. It is not admitted yet, because the
  proof needs the region tree.
- The inventory (`inventory.rs`) compiles without discovery's proofs, so it still counts
  these programs as refused.

## Review 1 fix

2026-12-09. Review `/private/tmp/op-s37/s35-sccsmem-review1.txt`, branch
`port/s35-scc-smem`, unchanged HEAD `07c7eb96`. Both P1 findings are addressed;
the review contains no additional findings.

- `draw_programs.rs` caches the scalar loads that lack a static cover after a
  candidate per-lane SCC branch. `scc_scalar_load_sites` uses the existing proof
  analysis with no draw facts, excluding covered loads and SMRD operations that
  cannot use a draw proof. This classification runs when immutable program
  analysis is created.
- `draw.rs` consults that cached classification before descriptor discovery.
  `Analyzed::scalar_load_proofs` returns `None` when no proof is needed, and
  discovery receives `None`: no proof-set insertions or allocations, filtering,
  or scalar-proof ABI setup. This applies on translation hits as well as misses.
  Programs needing proofs retain discovery, filtering to candidate sites, and
  the existing proof-bearing ABI key.
- `scc_mask.rs` validates the complete base pair or quad against the 104 SGPRs
  before creating a load fact. Register range arithmetic uses widened indices
  and a checked end; the clobber walk visits only validated ranges. Invalid
  downstream loads produce the named refusal `scalar load base register span
  out of range`, including when the ABI claims the load is mapped. SBASE 126
  therefore never shifts by register 128 or 129. Diagnostic register arithmetic
  also uses widened indices.

Regressions cover all 256 possible stored base indices for both load forms,
invalid decoded bases through SBASE 126 for every load width and SCC0/SCC1,
refusal with and without a draw proof, and admission/spirv-val of the final
complete SGPR pair/quad. Candidate-site tests exclude covered loads, branch-free
and uniform-branch programs, branches without loads, and `s_memtime`. The runtime
cache test checks disabled collection on initial reads and cache hits, with
unproven continuation loads as the positive control.

Celeste r25/r26 was checked using the external harness
`/private/tmp/op-s37/ln16b-captures-main.rs` and the method in
`/private/tmp/op-s37/S35-LN14-SMALL-HANDOFF.md`. A fresh source snapshot of main
at this task's fork (`f329cb9f`) supplied the baseline. The adapted branch harness
uses the production cached analysis and discovery entry point, asserting `None`
for collection on both first analysis and cache reuse for every captured shader.
All **26 SPIR-V modules, 26 specialization-key files, and 26 static program
admission results match** (r25: 14 programs; r26: 12). Compilation succeeds for
every program and preserves each ABI key. Captures on Dane were read only; no
captured bytes/disassembly entered the repository. The temporary capture hook
was removed. Evidence under `/private/tmp/op-s37/`:
`sccsmem-review1-celeste-{main,after}.log`, the corresponding output directories,
and `sccsmem-review1-celeste-comparison.json`.

All Cargo checks used `rtk cargo test --offline`,
`RUSTFLAGS='-C link-arg=-fuse-ld=lld'`, `RUSTC_WRAPPER=`,
`CC=/usr/bin/false`, `CXX=/usr/bin/false`, and the private target directory
`/private/tmp/op-s37/sccsmem-review1-target`.

- Final focused GCN checks: **33 passed** (18 library tests and 15 SCC tests),
  excluding the two GPU differentials that cannot create a Vulkan instance here.
  Log: `sccsmem-review1-focused-final.log`. The runtime cache regression also
  passes: `sccsmem-review1-cache.log`.
- Full runtime default suite: **538 library passes, 8 failures, 33 ignored**;
  every integration suite passes, including draws **147 passed, 194 ignored**.
  Seven failures cannot create a Vulkan instance
  (`ERROR_INCOMPATIBLE_DRIVER`); the eighth is the previously documented
  `vhost::tests::profile_sync_logs_rejections_once` assertion. Log:
  `sccsmem-review1-runtime.log`.
- Full GCN-to-SPIR-V default suite: **117 passed, 51 failed, 18 ignored**.
  Fifty failures report missing Vulkan-driver prerequisites. The remaining
  point-sampling assertion also fails on the fresh main baseline in this
  session (`left: 0`, `right: 1`). Logs: `sccsmem-review1-gcn-spirv.log` and
  `sccsmem-review1-main-known-failure.log`. No GPU execution is claimed.
- `git diff --check` passes. Rustfmt checks pass for `scc_mask.rs`, its test,
  and `draw_programs.rs`; unrelated existing formatting in `draw.rs` is preserved.

The private Cargo target directory was deleted after validation. No commits,
pushes, VMs, or C/C++ compilation/linking were performed. Beads lookup and issue
creation remain blocked by the shared database's `openat LOCK: operation not
permitted`; no bead was closed or synchronized. The supervisor can review the
five-file diff and these logs before committing.
