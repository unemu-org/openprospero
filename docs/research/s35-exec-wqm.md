# S35: image-program EXEC coverage refusals

2026-12-09; bead `op-pm5`. Worktree `s35-exec-wqm`, branch
`fix/s35-exec-wqm`, baseline/main-at-fork `f329cb9f`.

## Problem and scope

The image-program host ABI starts EXEC at all ones. It cannot infer the
hardware's original raster coverage from that value. Main admitted the authored
reviewer sequence:

```text
s_wqm_b64 s[16:17], exec
s_andn2_b64 exec, s[16:17], exec
s_cbranch_execz EXIT
s_mov_b64 exec, s[16:17]
exp ...
EXIT: s_endpgm
```

For hardware EXEC=1, WQM produces 0xf and ANDN2 produces 0xe; the branch continues
to the export. For the host's initial all-ones value, ANDN2 produces zero and
the export is skipped. The second reviewer sequence replaces the first two
instructions with `s_andn2_saveexec_b64 s[16:17], -1`. Its new EXEC is
`-1 & ~old_EXEC`, with the same nonzero-versus-zero branch discrepancy.
Main already refused that saveexec opcode; this fix retains refusal and gives
the all-ones form an explicit coverage reason.

References: parked `port/s35-exec-gate` at `b5398ae6`, and external reviews
`/private/tmp/op-s37/s35-exec-rr3.txt` and `s35-exec-scc-rr2.txt`.

## Change

`graphics/runtime/src/textures.rs` retains main's existing predicate-mask
validation and adds bounded provenance for constants, saved EXEC, and WQM of
EXEC. Copies and mask algebra propagate WQM provenance; overwrites clear it;
CFG joins union provenance while retaining the original intersection of valid
predicate-mask tags. The added refusal is `skipped_image_exec_coverage`:

- EXEC computed from a separately produced WQM-of-EXEC mask, including copies
  and derived masks.
- The named `s_and_b64`, `s_andn2_b64`, `s_or_b64`, and `s_xor_b64` forms using
  EXEC with constants or WQM-derived masks that require unmodelled coverage.
- Saveexec with constant -1, including a copied all-ones constant.

Exact identity/clear operations remain supported: in particular
`s_and_b64 exec,exec,-1`, required by the existing SCC-guarded export test.
The in-place `s_wqm_b64 exec,exec` image prologue, saved EXEC restores,
comparison predicates, W3's predicate-derived WQM, and explicit kills retain
admission. Merely producing an unused WQM mask is not a new refusal.
The buffer-only gate and original mask/observation/loop restrictions retain
their admission behavior. No branch-body proof or SCC value inference was
added. Lowering, export checks, shader keys, and pipeline keys are unchanged.

`draw_programs.rs` caches structured image-mask refusal details and the exact
offending words from the byte-checked program snapshot. `draw.rs` reports:

```text
shader EXEC mask refusal ctx=... stage=... code_va=... reason=... offending_dw=... offending_opcode=... rule=... insn_words=[...]
```

This ports the parked branch's diagnostic behavior to main's equivalent silent
image-mask refusals. It reports the first occurrence per code VA, sharing the
existing 256-class diagnostic bound. A changed program snapshot cannot change
the words retained by an earlier analyzed program.

## Verification

The new draw test contains both reviewer programs after an authored sampled
image prologue with initialized color. Its initial WQM expansion is replaced
with NOP so the reviewer's partial launch coverage remains intact; explicit-LOD
sampling does not require that expansion. Both programs refuse by name,
preserve destination pixels, and complete the trailing EOP. Existing tests were
not edited. Unit tests cover constant identities, WQM copies and derived masks,
overwrites, CFG joins, and immutable/deduplicated refusal diagnostics, including
a two-dword offending instruction.

A temporary external copy of main's validator checked 6,336 authored cases:
4,540 retained admissions, 404 newly named coverage refusals, and no broadened
admission. It also confirms that main admits the WQM reviewer sequence and
already refuses the ANDN2-saveexec sequence. The temporary hook was removed.
Evidence: `/private/tmp/op-s37/execwqm-legacy.log` and
`execwqm-legacy-validator.rs`.

Celeste r25/r26 were read from external captures on `/Volumes/Dane`, using the
method in `S35-LN14-SMALL-HANDOFF.md` and adapting
`ln16b-captures-main.rs`. The baseline was compiled before production edits.
The final successful audit checks main/subroutine admission, actual compilation
keys before/after compilation, specialization fields, and SPIR-V bytes:

| Capture | Frames | Distinct main programs | Result |
| --- | ---: | ---: | --- |
| r25 | 8 | 14 | All admitted; SPIR-V and key/admission records identical |
| r26 | 12 | 12 | All admitted; SPIR-V and key/admission records identical |

All 52 artifacts match by SHA-256. Evidence is external under
`/private/tmp/op-s37/`: `execwqm-before.log`, `execwqm-final-captures.log`,
`execwqm-compare.log`, `execwqm-captures.rs`, and directories `execwqm-before`
and `execwqm-final`. No captured shader bytes or disassembly entered the repository.

Rust commands ran in `graphics/runtime` with:

```sh
RUSTFLAGS='-C link-arg=-fuse-ld=lld' \
CARGO_TARGET_DIR=/private/tmp/op-s37/execwqm-target \
RUSTC_WRAPPER= CC=/usr/bin/false CXX=/usr/bin/false \
cargo test --offline --no-fail-fast
```

The final run passes every integration suite, including draws **146 passed,
193 ignored**. This includes unchanged SCC kill W3, alpha-test, LN if/else, and
SCC-guarded export tests. Library result: **540 passed, 8 failed, 33 ignored**.
All eight failures reproduce on untouched `f329cb9f` extracted outside the
worktree: seven color-block tests fail Vulkan instance creation with
`ERROR_INCOMPATIBLE_DRIVER`, and `vhost::tests::profile_sync_logs_rejections_once`
fails its existing log assertion. Baseline result: 537 passed, the same eight
failures, 33 ignored. Logs: `execwqm-runtime-final.log` and
`execwqm-baseline-lib.log`.

Rustfmt checks pass for `textures.rs`, `draw_programs.rs`, and `tests/draws.rs`;
`git diff --check` passes. Existing formatting elsewhere in `draw.rs` was left
unchanged. No VMs, C compilation/linking, commits, pushes, or remote sync ran.
The Rust target directory and temporary baseline checkout were deleted.

Beads is unavailable: `bd prime` reports the shared Dolt store's
`openat LOCK: operation not permitted`. The provided bead description was used;
no bead was closed or updated. No architecture/ADR files were changed.

## Review 1 fix

2026-12-09; worktree `s35-exec-wqm`, branch `fix/s35-exec-wqm`, unchanged
HEAD `f072a90a`. Review: `/private/tmp/op-s37/s35-wqm-review1.txt`.

Replaced the spelling checks and unioned provenance flags in `textures.rs` with
forward dataflow over scalar register pairs, mutable EXEC, and the mask tested by
SCC. The coverage domain is `Exec0`, `WqmExec0`, `Const(u64)`, and `Unknown`.
Transfers handle MOV, AND, OR, ANDN2, ORN2, XOR, NOT, WQM, and every saveexec form.
Saveexec writes the old EXEC to its destination and computes new EXEC using the
ISA's source/old-EXEC operand order. Constants and identities fold before refusal;
WQM is idempotent and initial EXEC is a subset of its WQM expansion. Overlapping
or partial register writes invalidate saved pairs. Different incoming values join
to Unknown rather than unioning origin flags.

The existing comparison/predicate-mask proof remains alongside this domain.
Per-lane predicates retain their coverage bound, so mixing a comparison into a
WQM mask cannot erase its distinction from initial EXEC. Existing comparison,
kill, W3, restore, observation, and loop behavior remains covered by the unchanged
draw tests. The new coverage refusal is issued at an unrepresentable EXEC write
or EXEC-derived SCC/VCC/EXEC branch condition; an unused or overwritten temporary
alone does not cause it. Refusals still name `skipped_image_exec_coverage` and
retain the offending instruction and immutable diagnostic words. The diagnostic
unit test now expects the new rule text and changes its snapshot-mutation example
to another unsafe expression: ANDN2 with -1 is an exact clear and is now safe.

Regressions cover all four Review 1 programs and both original op-pm5 programs:

- AND-produced EXEC alias followed by WQM and ANDN2: refused.
- In-place WQM followed by XOR with saved initial EXEC: refused.
- ANDN2 of -1 and an EXEC alias: refused.
- AND-saveexec with -1 and the existing SCC/export tail: admitted, compiled in
  native and spill form, and validated with `spirv-val`.
- Original WQM/ANDN2 and ANDN2-saveexec examples: still refused.

Additional unit cases cover exact aliases, constant folding, idempotent WQM,
restores, partial overwrites, equal/different CFG joins, SCC replacement and
preservation, VCC branches, and predicate/WQM coverage propagation. A concrete
mask oracle checks known transfer results for all binary/saveexec operations,
including high-half constants and partial launch masks. All existing
`tests/draws.rs` tests are unchanged; one new test was appended.

Celeste r25/r26 was audited read-only from external captures on `/Volumes/Dane`
using the method in `S35-LN14-SMALL-HANDOFF.md` and the external
`execwqm-captures.rs` adaptation of `ln16b-captures-main.rs`. Before edits, a fresh
HEAD audit saved SPIR-V, actual compilation keys, specialization fields, and
admission. After the fix, **r25's 14 and r26's 12 distinct programs all retain
admission**. All **52 SPIR-V/key/admission artifacts are byte-identical** to both
HEAD and the saved main-at-fork baseline. The temporary capture hook was removed;
no captured bytes or disassembly entered the repository. Evidence under
`/private/tmp/op-s37/`: `execwqm-review1-before.log`,
`execwqm-review1-captures.log`, `execwqm-review1-compare.log`, and directories
`execwqm-review1-before` and `execwqm-review1-after`.

Validation ran in `graphics/runtime` with:

```sh
RUSTFLAGS='-C link-arg=-fuse-ld=lld' \
CARGO_TARGET_DIR=/private/tmp/op-s37/execwqm-review1-target \
RUSTC_WRAPPER= CC=/usr/bin/false CXX=/usr/bin/false \
rtk cargo test --offline --no-fail-fast
```

The final full runtime run passes every integration suite: draws **147 passed,
193 ignored**. Library: **543 passed, 8 failed, 33 ignored**. The eight failures
are the previously documented seven Vulkan instance-creation failures
(`ERROR_INCOMPATIBLE_DRIVER`) and
`vhost::tests::profile_sync_logs_rejections_once` (the existing 36 versus 16 log
assertion). No new failure remains. Focused texture tests pass **17/17**.
Logs: `execwqm-review1-runtime-final.log`, `execwqm-review1-draws.log`, and
`execwqm-review1-unit.log`. Touched Rust files pass rustfmt; `git diff --check`
passes. No GPU rendering was claimed from the CPU admission/translation tests.

`bd prime`, `bd show op-pm5`, and `bd update op-pm5 --claim` could not access the
shared Dolt store (`openat LOCK: operation not permitted`; the workspace gate is
also outside this writable worktree). No bead was closed or synchronized.
No commits, pushes, VMs, or C compilation/linking were performed. The temporary
Rust target directory was deleted after validation. The four changed source,
test, and research-note files remain uncommitted for supervisor review.

## Review 2 fix

2026-12-09; worktree `s35-exec-wqm`, branch `fix/s35-exec-wqm`, unchanged
HEAD `c8606077`. Review: `/private/tmp/op-s37/s35-wqm-review2.txt`.

`textures.rs` now tracks EXEC provenance separately for each 32-bit scalar
register half, alongside the exact pair coverage facts. Register aliases include
VCC_HI and EXEC_HI. A partial overwrite invalidates overlapping exact pairs,
clears provenance only for the overwritten half, and retains the untouched half's
provenance. Subsequent numeric reads of a derived half refuse with
`skipped_image_exec_coverage`, rule `partial read of EXEC-derived pair`, at the
reading instruction. Whole-pair consumption of an invalidated saved mask still
refuses. Independent reuse of an overwritten half is permitted: Celeste reuses
VCC_LO after a comparison, so immediate refusal of every partial write would
break its admission. Read-modify-write and conditional scalar destinations count
as reads; MOV/MOVK overwrites do not read their old destinations. VOP3 lane-mask
operands (cndmask/carry) remain whole masks rather than numeric 32-bit reads.

CFG joins retain a deduplicated set of up to four possible coverage facts per
pair and SCC. Unary operations map every member; binary operations examine every
operand combination. EXEC writes and branch conditions pass only when every
relevant alternative is admissible. Exceeding the bound yields Unknown while
retaining EXEC provenance. The per-half provenance union does not overwrite the
individual alternatives' provenance: a uniform unknown on one incoming arm does
not inherit an unrelated arm's exact EXEC value. The review's joined zero/all-ones
mask therefore yields the safe alternatives zero and launch EXEC after AND.

Regressions cover both reviewer programs. The high-half NOT/MOV/CMP/SCC1 draw
retains launch EXEC in the image prologue, refuses by name, preserves destination
pixels, and completes the trailing EOP. The uniform conditional mask draw is
admitted with either SCC choice, compiles in native and spill form, and passes
`spirv-val`. Its SGPR allocation includes the review's s[16:17]. Unit cases cover
SGPR and VCC aliases, surviving halves after partial overwrites, reuse of overwritten
halves, scalar read-modify-write operands, numeric vector half reads, whole lane-mask
consumers, safe and unsafe set members, deduplication, and bound overflow. Both
new reviewer unit tests failed before the production fix (0 passed, 2 failed;
`execwqm-review2-regressions-before.log`). Existing draw tests were not edited;
the new draw regression is appended to the file.

Celeste r25/r26 was audited read-only from `/Volumes/Dane`, following
`S35-LN14-SMALL-HANDOFF.md` with an external adaptation of
`ln16b-captures-main.rs`. A fresh pre-edit HEAD audit saved SPIR-V, actual
compilation keys, specialization fields, and main/subroutine admission. Final
results: **r25's 14 and r26's 12 distinct main programs all remain admitted**;
all **52 SPIR-V/key/admission artifacts are byte-identical** to both fresh HEAD
and the saved `f329cb9f` main-at-fork baseline. The temporary capture hook was
removed. No captured bytes or disassembly entered the repository. Evidence under
`/private/tmp/op-s37/`: `execwqm-review2-before.log`,
`execwqm-review2-captures.log`, `execwqm-review2-compare.log`,
`execwqm-review2-captures.rs`, and directories `execwqm-review2-before` and
`execwqm-review2-after`.

Validation ran in `graphics/runtime` with:

```sh
RUSTFLAGS='-C link-arg=-fuse-ld=lld' \
CARGO_TARGET_DIR=/private/tmp/op-s37/execwqm-review2-target \
RUSTC_WRAPPER= CC=/usr/bin/false CXX=/usr/bin/false \
rtk cargo test --offline --no-fail-fast
```

The final full runtime run passes every integration suite, including draws
**148 passed, 193 ignored**. Library: **547 passed, 8 failed, 33 ignored**.
The failure-name set exactly matches the eight failures in the saved untouched
main-at-fork run: seven Vulkan instance-creation failures
(`ERROR_INCOMPATIBLE_DRIVER`) and
`vhost::tests::profile_sync_logs_rejections_once` (the existing 36 versus 16 log
assertion). No new failure remains. Focused texture tests pass **21/21**.
Logs: `execwqm-review2-runtime-final.log` and `execwqm-review2-unit.log`.
Touched Rust files pass rustfmt; `git diff --check` passes. These are CPU
admission/translation and SPIR-V checks; no GPU rendering result is claimed.

`bd prime`, `bd search EXEC`, and `bd update op-pm5 --claim` could not access the
shared Dolt store (`openat LOCK: operation not permitted`; the workspace gate is
also outside this writable worktree). No bead was closed or synchronized.
No commits, pushes, VMs, or C compilation/linking were performed. The temporary
Rust target directory was deleted after validation. The three changed source,
test, and research-note files remain uncommitted for supervisor review.

## Review 3 fix

2026-12-09; worktree `s35-exec-wqm`, branch `fix/s35-exec-wqm`, unchanged
HEAD `6721bd86`. Review: `/private/tmp/op-s37/s35-wqm-w3-review.txt`, part A.

P1 is fixed by treating a numeric SCC read as Unknown with SCC's EXEC
provenance, rather than as an independent unknown. SCC's mask-test fact remains
separate for supported whole-mask branches. Numeric VCCZ/EXECZ reads inherit
provenance from both halves of their underlying registers. Conditional moves,
conditional selects, ADDC/SUBB, and CMOVK include their implicit SCC input;
BITSET/CMOV/CMOVK include their old destination. Relative moves include M0 and
all potentially selected or retained SGPR halves. Scalar loads retain address
provenance in every loaded half. The transfer uses the existing scalar-write
catalogue, with two preservation corrections: `s_mulk_i32` and `s_setvskip`
keep SCC in both the interpreter and SPIR-V lowering, despite the catalogue's
conservative may-write flag. Clearing SCC there would lose an earlier tainted
condition. Tainted MODE writes refuse at the operation, preventing laundering
through a later GETREG; message payload consumers are also checked.

P2 is fixed by deferring scalar half-read refusal to the consuming operation.
A half read becomes numeric Unknown with that half's provenance; scalar transfers
retain that provenance until an observable consumer (EXEC write, branch, MODE
write, numeric vector/memory use). Bitwise operations fold before refusal;
`high_half & 0`, for example, proves an independent zero and clears its result
and SCC provenance. Dead copies and overwritten temporaries are permitted.
Existing non-SALU half-read checks and whole lane-mask handling remain in place.
32-bit folding sign-extends bit patterns into the existing 64-bit bitwise algebra
and truncates its result. Inline floats use f32 bits for a 32-bit read and f64
bits for a 64-bit read; truncating f64 bits would incorrectly turn each supported
inline float into zero. Exact pair invalidation, untouched-half provenance,
bounded CFG alternatives and overflow provenance remain intact.

The inventory below covers every entry in the local GFX7 opcode tables, including
entries rejected by the CFG or lowering, so the accepted set has no omitted opcode.
It contains **154 SALU opcodes** (SOP2 43, SOP1 48, SOPK 20, SOPC 17, SOPP 26)
and the **13 SMRD opcodes** that share scalar register state. Sources are
`graphics/gcn/src/{opcodes.rs,disasm.rs,cfg/exec.rs,cfg/mod.rs,interp/salu.rs}`,
`graphics/gcn-spirv/src/{salu.rs,lib.rs}`, and the final coverage transfers in
`graphics/runtime/src/textures.rs`. This is a source audit, not a claim that every
decoded instruction is admitted by the entire graphics pipeline.

In the table, `a`/`b` are explicit operands, `D` is the old destination, and
suffixes denote bits. Every operand uses the same alias mapping: SGPRs,
FLAT_SCRATCH, VCC_LO/HI, TBA/TMA/TTMP, M0, and EXEC_LO/HI each retain per-half
provenance. A 64-bit read uses an exact pair fact; a 32-bit read uses only the
selected half's provenance. SCC is a numeric Unknown carrying SCC provenance;
VCCZ and EXECZ are numeric Unknowns carrying their whole pair's provenance.
Integer/literal/inline-float operands are independent constants at the specified
width. `U(inputs)` means Unknown with the union of the inputs' provenance;
`U(0)` is an independent Unknown. `B32`/`B64` use the bitwise coverage algebra,
including constant annihilation and identities; NOT and WQM retain provenance
when they cannot prove an exact constant. Only a proved independent constant
may discharge input provenance. “keep” preserves SCC verbatim, including taint;
“result test” stores the result's coverage fact for SCC branches, while numeric
SCC reads still use tainted Unknown. “none” means no scalar data output, never
resetting state to an independent unknown. Generic transfers conservatively
include encoded operands even for CFG-only opcodes; existing CFG and lowering
refusals still apply.

| Format | Opcode | Inputs and widths | Coverage transfer and boundary |
|---|---|---|---|
| SOP2 | `s_add_u32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_sub_u32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_add_i32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_sub_i32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_addc_u32` | a32, b32, SCC | D = U(a,b,SCC); SCC: U(inputs) |
| SOP2 | `s_subb_u32` | a32, b32, SCC | D = U(a,b,SCC); SCC: U(inputs) |
| SOP2 | `s_min_i32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_min_u32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_max_i32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_max_u32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_cselect_b32` | a32, b32, SCC | D = U(a,b,SCC); SCC: keep |
| SOP2 | `s_cselect_b64` | a64, b64, SCC | D = U(a,b,SCC); SCC: keep |
| SOP2 | `s_and_b32` | a32, b32 | D = B32(op,a,b); SCC: result test |
| SOP2 | `s_and_b64` | a64, b64 | D = B64(op,a,b); SCC: result test |
| SOP2 | `s_or_b32` | a32, b32 | D = B32(op,a,b); SCC: result test |
| SOP2 | `s_or_b64` | a64, b64 | D = B64(op,a,b); SCC: result test |
| SOP2 | `s_xor_b32` | a32, b32 | D = B32(op,a,b); SCC: result test |
| SOP2 | `s_xor_b64` | a64, b64 | D = B64(op,a,b); SCC: result test |
| SOP2 | `s_andn2_b32` | a32, b32 | D = B32(op,a,b); SCC: result test |
| SOP2 | `s_andn2_b64` | a64, b64 | D = B64(op,a,b); SCC: result test |
| SOP2 | `s_orn2_b32` | a32, b32 | D = B32(op,a,b); SCC: result test |
| SOP2 | `s_orn2_b64` | a64, b64 | D = B64(op,a,b); SCC: result test |
| SOP2 | `s_nand_b32` | a32, b32 | D = B32(op,a,b); SCC: result test |
| SOP2 | `s_nand_b64` | a64, b64 | D = B64(op,a,b); SCC: result test |
| SOP2 | `s_nor_b32` | a32, b32 | D = B32(op,a,b); SCC: result test |
| SOP2 | `s_nor_b64` | a64, b64 | D = B64(op,a,b); SCC: result test |
| SOP2 | `s_xnor_b32` | a32, b32 | D = B32(op,a,b); SCC: result test |
| SOP2 | `s_xnor_b64` | a64, b64 | D = B64(op,a,b); SCC: result test |
| SOP2 | `s_lshl_b32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_lshl_b64` | a64, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_lshr_b32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_lshr_b64` | a64, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_ashr_i32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_ashr_i64` | a64, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_bfm_b32` | a32, b32 | D = U(a,b); SCC: keep |
| SOP2 | `s_bfm_b64` | a32, b32 | D = U(a,b); SCC: keep |
| SOP2 | `s_mul_i32` | a32, b32 | D = U(a,b); SCC: keep |
| SOP2 | `s_bfe_u32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_bfe_i32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_bfe_u64` | a64, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_bfe_i64` | a64, b32 | D = U(a,b); SCC: U(inputs) |
| SOP2 | `s_cbranch_g_fork` | a64, b64 | none; SCC: keep; CFG refuses fork/join |
| SOP2 | `s_absdiff_i32` | a32, b32 | D = U(a,b); SCC: U(inputs) |
| SOP1 | `s_mov_b32` | a32 | D = numeric(a); SCC: keep |
| SOP1 | `s_mov_b64` | a64 | D = a; SCC: keep |
| SOP1 | `s_cmov_b32` | a32, D32, SCC | D = U(a,old D,SCC); SCC: keep |
| SOP1 | `s_cmov_b64` | a64, D64, SCC | D = U(a,old D,SCC); SCC: keep |
| SOP1 | `s_not_b32` | a32 | D = U(a); SCC: U(inputs) |
| SOP1 | `s_not_b64` | a64 | D = NOT(a); SCC: result test |
| SOP1 | `s_wqm_b32` | a32 | D = U(a); SCC: U(inputs) |
| SOP1 | `s_wqm_b64` | a64 | D = WQM(a); SCC: result test |
| SOP1 | `s_brev_b32` | a32 | D = U(a); SCC: keep |
| SOP1 | `s_brev_b64` | a64 | D = U(a); SCC: keep |
| SOP1 | `s_bcnt0_i32_b32` | a32 | D = U(a); SCC: U(inputs) |
| SOP1 | `s_bcnt0_i32_b64` | a64 | D = U(a); SCC: U(inputs) |
| SOP1 | `s_bcnt1_i32_b32` | a32 | D = U(a); SCC: U(inputs) |
| SOP1 | `s_bcnt1_i32_b64` | a64 | D = U(a); SCC: U(inputs) |
| SOP1 | `s_ff0_i32_b32` | a32 | D = U(a); SCC: keep |
| SOP1 | `s_ff0_i32_b64` | a64 | D = U(a); SCC: keep |
| SOP1 | `s_ff1_i32_b32` | a32 | D = U(a); SCC: keep |
| SOP1 | `s_ff1_i32_b64` | a64 | D = U(a); SCC: keep |
| SOP1 | `s_flbit_i32_b32` | a32 | D = U(a); SCC: keep |
| SOP1 | `s_flbit_i32_b64` | a64 | D = U(a); SCC: keep |
| SOP1 | `s_flbit_i32` | a32 | D = U(a); SCC: keep |
| SOP1 | `s_flbit_i32_i64` | a64 | D = U(a); SCC: keep |
| SOP1 | `s_sext_i32_i8` | a32 | D = U(a); SCC: keep |
| SOP1 | `s_sext_i32_i16` | a32 | D = U(a); SCC: keep |
| SOP1 | `s_bitset0_b32` | a32, D32 | D = U(a,old D); SCC: keep |
| SOP1 | `s_bitset0_b64` | a32, D64 | D = U(a,old D); SCC: keep |
| SOP1 | `s_bitset1_b32` | a32, D32 | D = U(a,old D); SCC: keep |
| SOP1 | `s_bitset1_b64` | a32, D64 | D = U(a,old D); SCC: keep |
| SOP1 | `s_getpc_b64` | PC (encoded a conservatively included) | D = U(encoded a); SCC: keep |
| SOP1 | `s_setpc_b64` | a64 | none; SCC: keep; CFG refuses main indirect jump; subroutine return only |
| SOP1 | `s_swappc_b64` | a64 | D = U(a); SCC: keep; CFG resolves call target; D conservatively U(a) |
| SOP1 | `s_rfe_b64` | a64 | none; SCC: keep; CFG refuses trap return |
| SOP1 | `s_and_saveexec_b64` | a64, old EXEC64 | D = old EXEC; EXEC = B64(op,a,old EXEC); SCC: new EXEC test |
| SOP1 | `s_or_saveexec_b64` | a64, old EXEC64 | D = old EXEC; EXEC = B64(op,a,old EXEC); SCC: new EXEC test |
| SOP1 | `s_xor_saveexec_b64` | a64, old EXEC64 | D = old EXEC; EXEC = B64(op,a,old EXEC); SCC: new EXEC test |
| SOP1 | `s_andn2_saveexec_b64` | a64, old EXEC64 | D = old EXEC; EXEC = B64(op,a,old EXEC); SCC: new EXEC test |
| SOP1 | `s_orn2_saveexec_b64` | a64, old EXEC64 | D = old EXEC; EXEC = B64(op,a,old EXEC); SCC: new EXEC test |
| SOP1 | `s_nand_saveexec_b64` | a64, old EXEC64 | D = old EXEC; EXEC = B64(op,a,old EXEC); SCC: new EXEC test |
| SOP1 | `s_nor_saveexec_b64` | a64, old EXEC64 | D = old EXEC; EXEC = B64(op,a,old EXEC); SCC: new EXEC test |
| SOP1 | `s_xnor_saveexec_b64` | a64, old EXEC64 | D = old EXEC; EXEC = B64(op,a,old EXEC); SCC: new EXEC test |
| SOP1 | `s_quadmask_b32` | a32 | D = U(a); SCC: U(inputs) |
| SOP1 | `s_quadmask_b64` | a64 | D = U(a); SCC: U(inputs) |
| SOP1 | `s_movrels_b32` | a32, M0, all SGPR halves (possible sources/retained destinations) | D = U(a,M0,all SGPRs); SCC: keep |
| SOP1 | `s_movrels_b64` | a64, M0, all SGPR halves (possible sources/retained destinations) | D = U(a,M0,all SGPRs); SCC: keep |
| SOP1 | `s_movreld_b32` | a32, M0, all SGPR halves (possible sources/retained destinations) | all SGPR halves = U(a,M0,all SGPRs); SCC: keep |
| SOP1 | `s_movreld_b64` | a64, M0, all SGPR halves (possible sources/retained destinations) | all SGPR halves = U(a,M0,all SGPRs); SCC: keep |
| SOP1 | `s_cbranch_join` | a32 | none; SCC: keep; CFG refuses fork/join |
| SOP1 | `s_abs_i32` | a32 | D = U(a); SCC: U(inputs) |
| SOPK | `s_movk_i32` | immediate | D = U(0); SCC: keep |
| SOPK | `s_cmovk_i32` | old D32, immediate, SCC | D = U(old D,SCC); SCC: keep |
| SOPK | `s_cmpk_eq_i32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_lg_i32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_gt_i32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_ge_i32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_lt_i32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_le_i32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_eq_u32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_lg_u32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_gt_u32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_ge_u32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_lt_u32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_cmpk_le_u32` | old D32, immediate | none; SCC: U(old D) |
| SOPK | `s_addk_i32` | old D32, immediate | D = U(old D); SCC: U(inputs) |
| SOPK | `s_mulk_i32` | old D32, immediate | D = U(old D); SCC: keep |
| SOPK | `s_cbranch_i_fork` | old D32, immediate | none; SCC: keep; CFG refuses fork/join |
| SOPK | `s_getreg_b32` | MODE field | D = U(0); SCC: keep; tainted MODE writes already refused |
| SOPK | `s_setreg_b32` | old D32, immediate | none; SCC: keep; refuse tainted D at MODE write |
| SOPK | `s_setreg_imm32_b32` | immediate | none; SCC: keep; constant MODE update |
| SOPC | `s_cmp_eq_i32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_lg_i32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_gt_i32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_ge_i32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_lt_i32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_le_i32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_eq_u32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_lg_u32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_gt_u32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_ge_u32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_lt_u32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_cmp_le_u32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_bitcmp0_b32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_bitcmp1_b32` | a32, b32 | none; SCC: U(a,b) |
| SOPC | `s_bitcmp0_b64` | a64, b32 | none; SCC: U(a,b) |
| SOPC | `s_bitcmp1_b64` | a64, b32 | none; SCC: U(a,b) |
| SOPC | `s_setvskip` | a32, b32 | none; SCC: keep; refuse tainted input at MODE write |
| SOPP | `s_nop` | none | none; SCC: keep; no scalar data result; existing scheduling/barrier rules |
| SOPP | `s_endpgm` | none | none; SCC: keep; CFG jump/end |
| SOPP | `s_branch` | none | none; SCC: keep; CFG jump/end |
| SOPP | `s_cbranch_scc0` | SCC | none; SCC: keep; branch refuses any tainted Unknown alternative |
| SOPP | `s_cbranch_scc1` | SCC | none; SCC: keep; branch refuses any tainted Unknown alternative |
| SOPP | `s_cbranch_vccz` | VCC64 | none; SCC: keep; branch refuses any tainted Unknown alternative |
| SOPP | `s_cbranch_vccnz` | VCC64 | none; SCC: keep; branch refuses any tainted Unknown alternative |
| SOPP | `s_cbranch_execz` | EXEC64 | none; SCC: keep; branch requires representable coverage |
| SOPP | `s_cbranch_execnz` | EXEC64 | none; SCC: keep; branch requires representable coverage |
| SOPP | `s_barrier` | none | none; SCC: keep; no scalar data result; existing scheduling/barrier rules |
| SOPP | `s_setkill` | none | none; SCC: keep; lowering refuses unsupported effect |
| SOPP | `s_waitcnt` | none | none; SCC: keep; no scalar data result; existing scheduling/barrier rules |
| SOPP | `s_sethalt` | none | none; SCC: keep; lowering refuses unsupported effect |
| SOPP | `s_sleep` | none | none; SCC: keep; no scalar data result; existing scheduling/barrier rules |
| SOPP | `s_setprio` | none | none; SCC: keep; no scalar data result; existing scheduling/barrier rules |
| SOPP | `s_sendmsg` | M0, EXEC64 | none; SCC: keep; tainted M0 consumer refuses; graphics gate rejects messages |
| SOPP | `s_sendmsghalt` | M0, EXEC64 | none; SCC: keep; tainted M0 consumer refuses; graphics gate rejects messages |
| SOPP | `s_trap` | none | none; SCC: keep; CFG refuses trap |
| SOPP | `s_icache_inv` | none | none; SCC: keep; no scalar data result; existing scheduling/barrier rules |
| SOPP | `s_incperflevel` | none | none; SCC: keep; no scalar data result; existing scheduling/barrier rules |
| SOPP | `s_decperflevel` | none | none; SCC: keep; no scalar data result; existing scheduling/barrier rules |
| SOPP | `s_ttracedata` | none | none; SCC: keep; no scalar data result; existing scheduling/barrier rules |
| SOPP | `s_cbranch_cdbgsys` | none | none; SCC: keep; CFG refuses debugger branch |
| SOPP | `s_cbranch_cdbguser` | none | none; SCC: keep; CFG refuses debugger branch |
| SOPP | `s_cbranch_cdbgsys_or_user` | none | none; SCC: keep; CFG refuses debugger branch |
| SOPP | `s_cbranch_cdbgsys_and_user` | none | none; SCC: keep; CFG refuses debugger branch |
| SMRD | `s_load_dword` | base64, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_load_dwordx2` | base64, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_load_dwordx4` | base64, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_load_dwordx8` | base64, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_load_dwordx16` | base64, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_buffer_load_dword` | resource128, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_buffer_load_dwordx2` | resource128, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_buffer_load_dwordx4` | resource128, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_buffer_load_dwordx8` | resource128, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_buffer_load_dwordx16` | resource128, register offset32 (if present) | all loaded halves = U(address inputs); SCC: keep; numeric offset consumers also checked |
| SMRD | `s_dcache_inv_vol` | none | none; SCC: keep; cache operation, preserves scalar facts |
| SMRD | `s_memtime` | clock | D64 = U(0); SCC: keep |
| SMRD | `s_dcache_inv` | none | none; SCC: keep; cache operation, preserves scalar facts |

The systematic transfer tests visit every SOP1/SOP2/SOPK/SOPC opcode with each
explicit operand tainted independently, including SCC, VCC_LO/HI, M0,
EXEC_LO/HI and numeric VCCZ/EXECZ aliases. Separate cases isolate implicit SCC,
M0, dynamically selected SGPRs and old-destination reads. They also cover the
two SCC-preserving may-write cases, all supported inline-float encodings,
constant-producing 32-bit bitwise operations, dead/overwritten copies, and MODE
consumers. No accepted transfer produces independent Unknown from a relevant
tainted input. Generic results keep the union of input provenance; a proved
constant result can remove the dependence.

Both reviewer programs have unit regressions and an appended draw regression.
Against untouched HEAD production code, both unit regressions fail (**0 passed,
2 failed**; `execwqm-review3-regressions-before.log`). With the fix, the SCC-copy
program refuses by name at SCC1, preserves pixels and completes EOP. The saved
high-half AND-zero program is admitted, compiles in native and spill form, and
passes `spirv-val`. Existing `tests/draws.rs` bytes are an unchanged prefix of the
final file; none of its existing tests or expectations were edited. Review 2's
unit tests now inspect refusal at the actual branch consumer, rather than at an
otherwise harmless scalar half read. Its unsafe numeric vector consumer still
refuses immediately.

Celeste r25/r26 was audited read-only from the external `/Volumes/Dane` captures
with the existing external `execwqm-review2-captures.rs` hook. A fresh audit of
unchanged HEAD production code saved SPIR-V, actual compilation keys,
specialization fields and main/subroutine admission. The final audit retains
**all 14 r25 and 12 r26 distinct programs**. All **52 SPIR-V/key/admission
artifacts are byte-identical** to the fresh HEAD baseline and the saved earlier
baselines. The temporary source hook was removed; captured bytes and disassembly
remain outside the repository. Evidence in `/private/tmp/op-s37/`:
`execwqm-review3-before.log`, `execwqm-review3-captures.log`,
`execwqm-review3-compare.log`, and directories `execwqm-review3-before` and
`execwqm-review3-after`.

Validation ran in `graphics/runtime`:

```sh
RUSTFLAGS='-C link-arg=-fuse-ld=lld' \
CARGO_TARGET_DIR=/private/tmp/op-s37/execwqm-target \
RUSTC_WRAPPER= CC=/usr/bin/false CXX=/usr/bin/false \
cargo test --offline --no-fail-fast
```

All integration suites pass; draws **149 passed, 193 ignored**. Library:
**552 passed, 8 failed, 33 ignored**. The eight failure names exactly match the
saved Review 2 baseline: seven Vulkan instance-creation failures
(`ERROR_INCOMPATIBLE_DRIVER`) and
`vhost::tests::profile_sync_logs_rejections_once` (the existing 36 versus 16 log
assertion). The focused texture filter passes **26/26**; the four EXEC-coverage
draw tests pass **4/4**. Logs: `execwqm-review3-runtime-final.log`,
`execwqm-review3-unit.log`, `execwqm-review3-draws.log`, and
`execwqm-review3-failures-compare.log`. Touched Rust files pass rustfmt;
`git diff --check` passes. These are CPU admission/translation and SPIR-V checks;
GPU rendering was not run.

`bd prime` and `bd update op-pm5 --claim` could not access the shared Dolt store:
`openat LOCK: operation not permitted`; the workspace gate is also outside this
writable worktree. The project/global Beads skill file was absent, so the CLI's
`bd prime` guidance was used. No bead was closed or synchronized. No commits,
pushes, VMs, or C compilation/linking were performed. The Rust target directory
was deleted after validation. The three changed files remain uncommitted for
supervisor review.

## Review 4: fail-closed redesign

2026-12-09; worktree `s35-exec-wqm`, branch `fix/s35-exec-wqm`, unchanged
HEAD `7a9fddfa`. Review: `/private/tmp/op-s37/s35-wqm-review4.txt`.

Replaced the generic SALU provenance transfer with an instruction allow-list in
`MaskPatterns::admit`. An EXEC-dependent instruction must match a proved pattern
at that instruction. Otherwise it refuses immediately, including dead results
and results overwritten later. There is no arbitrary arithmetic/copy transfer
that postpones the decision until a branch, vector instruction, or callee.
The existing mask algebra remains a proof library for the listed patterns;
`Unknown` cannot authorize a dependent read. At joins, bounded alternatives must
all satisfy the pattern, and overflow loses permission. Partial writes retain
the other half's dependence but destroy overlapping whole-pair proofs.

Admitted patterns (also subject to the existing predicate-mask/lowering gates):

- Whole `s_mov_b64` saves, copies and restores of proved masks between ordinary
  SGPR pairs, VCC and EXEC; explicit zero/all-ones masks retain the existing
  clear/full-mask policy. Raster-derived masks cannot configure M0, scratch,
  aperture or trap registers.
- `s_wqm_b64` of EXEC, an approved saved mask, or a comparison mask. This includes
  the radeonsi save-launch-EXEC / in-place-WQM prologue and saved-EXEC epilogue,
  copied WQM masks, and idempotent WQM. Predicate masks keep their coverage bound.
- `s_and_saveexec_b64` and `s_or_saveexec_b64`: save old EXEC and apply the proved
  mask operation, followed by ordinary saved-mask restores when needed. Zero
  and all-ones identities are included. Other saveexec opcodes have no contract.
- Whole-mask `s_and_b64`, `s_or_b64`, `s_andn2_b64`, `s_orn2_b64` and
  `s_xor_b64` when the semantic result is representable: constant identities,
  equal known masks, launch EXEC's inclusion in its WQM expansion, and supported
  combinations of per-lane predicates with compatible coverage bounds. This
  retains W3's compare / AND / ANDN2 kill / WQM / restore sequence and Celeste's
  nested saveexec / complementary-arm / restore sequences. WQM-minus-launch
  and complements of launch coverage fail at their producing operation.
- Constant-producing scalar bitwise identities in the same instruction,
  including 32-bit AND-zero, OR-all-ones, complemented annihilators, and
  same-operand XOR/ANDN2/XNOR/ORN2. Operand identity is checked before discarding
  a half's numeric value. Thus `s_xor_b32 s18,s17,s17` proves both zero and false
  SCC; two different unknown halves do not prove equality. These are explicit
  annihilation patterns, not permission for numeric mask copies or arithmetic.
- Vector comparisons (including cmpx) and carry/flag outputs construct per-lane
  masks under current EXEC, with independent numeric inputs. The whole predicate
  operand of `v_cndmask_b32`, `v_addc_u32`, `v_subb_u32` and `v_subbrev_u32` may
  consume a proved per-lane predicate. A saved raw EXEC pair is not such a
  predicate. Ordinary vector/image/export instructions retain their existing
  implicit per-invocation EXEC gating; their numeric scalar inputs must be
  independent of EXEC.
- Plain EXEC-zero/nonzero branches and SCC/VCC zero tests of proved masks.
  Numeric SCC/VCCZ/EXECZ copies are outside the allow-list. Only listed definite
  independent SCC definitions discharge a live mask-test fact; a generic
  may-write set cannot clear it.
- Independent scalar work and the listed NOP, wait, branch and completion
  instructions. The compiler trace marker has no shader-visible result under
  the shared interpreter/lowering `NO_EFFECT` contract and requires independent
  M0/VCC payloads.

Numeric scalar reads are checked at their actual widths across every decoded
body, including vector pairs, all used VOP3 source positions, descriptor/address
spans, old destinations, implicit SCC, and per-lane predicate operands. Unlisted
arithmetic, numeric copies, vector reads, memory uses, relative scalar accesses,
FLAT, and other side effects refuse rather than acquire a new derived value.
Calls and indirect returns have no image-program coverage contract, so all are
conservatively refused, including calls with live launch EXEC, a saved pair,
VCC, or SCC. An image-free callee cannot erase caller provenance; an image
callee is also refused at its indirect return. The refusal remains
`skipped_image_exec_coverage`, with an offending instruction and a named rule;
existing mask/observation diagnostics remain intact. Compilation, SPIR-V
lowering, shader keys and pipeline keys are unchanged.

All original integration regressions from Reviews 1–3 remain an unchanged byte
prefix of `tests/draws.rs`. The earlier unit regression programs remain; their
assertions now require earlier refusal for unlisted operations, including dead
NOTs and numeric half copies. The scalar opcode/alias audit now checks immediate
refusal instead of requiring arbitrary taint propagation. The concrete mask
algebra oracle remains. Review 4 adds the exact wide-read/call/XOR examples,
allowed-save variants isolating the vector and call checks, each surviving
half of a partially overwritten pair, numeric VOP3 source positions, SCC-only
and VCC-only call state, dead arithmetic, memory consumers, and special-register
mask destinations. The three appended draw tests preserve pixels/EOP on refusal
and validate same-half XOR in native and spill SPIR-V. Against untouched HEAD
production code they fail **0 passed / 3 failed**; the call fixture reaches
HEAD's separate descriptor-call refusal, while the wide-read fixture passes
admission and reaches unavailable Vulkan creation. No GPU result is claimed.

Celeste r25/r26 was read only from the external `/Volumes/Dane` captures using
`S35-LN14-SMALL-HANDOFF.md` and the existing capture audit method. All **14 r25
and 12 r26 distinct programs** retain admission. All **52 SPIR-V/key/admission
artifacts** are byte-identical to both a fresh `7a9fddfa` baseline and the saved
main-at-fork `f329cb9f` baseline. The audit checks main/subroutine admission,
actual compilation keys before/after compilation, and specialization fields.
The temporary source hook was removed; captured bytes/disassembly remain
external. Evidence: `/private/tmp/op-s37/wqm5-before.log`, `wqm5-captures.log`,
`wqm5-compare.log`, `wqm5-before/` and `wqm5-after/`.

Validation ran in `graphics/runtime` with Rust only:

```sh
RUSTFLAGS='-C link-arg=-fuse-ld=lld' \
RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld' \
CARGO_TARGET_DIR=/private/tmp/op-s37/wqm5-target \
RUSTC_WRAPPER= CC=/usr/bin/false CXX=/usr/bin/false \
cargo test --offline --lib --tests --no-fail-fast
```

Every integration suite passes, including draws **152 passed / 193 ignored**.
Library: **556 passed / 8 failed / 33 ignored**. Failure names exactly match the
saved HEAD validation: seven color-block tests cannot create a Vulkan instance
(`ERROR_INCOMPATIBLE_DRIVER`), and
`vhost::tests::profile_sync_logs_rejections_once` has the existing 36 versus 16
assertion. Logs: `wqm5-runtime.log`, `wqm5-failures-compare.log`,
`wqm5-review4-before.log` and `wqm5-review4-draws.log` in `/private/tmp/op-s37/`.
Touched Rust files pass rustfmt, and `git diff --check` passes. These are CPU
admission/translation and SPIR-V checks; ignored GPU tests were not run.

`bd prime`, `bd show op-pm5` and `bd update op-pm5 --claim` could not access the
shared Dolt store (`openat LOCK: operation not permitted`); its workspace gate is
also outside this writable worktree. No bead was closed or synchronized. No
commits, pushes, VMs, or C compilation/linking were performed. The Rust target
directory was deleted after validation. Four changed files remain uncommitted
for supervisor review; no architecture/ADR files were edited.

## Rebase on main and VS scope

2026-12-09; worktree `s35-exec-wqm-v2`, branch `fix/s35-exec-wqm-v2`, from `main`
`43b46487`. The first commit is `port/s35-instancing` (`8da6b07a`) applied as
`git diff main...port/s35-instancing`, to be merged separately. The second is the
`fix/s35-exec-wqm` delta (`74bbcd38`) with the conflicts resolved: `Analyzed`
keeps main's `scc_loads` (W3) and this branch's `exec_mask_refusal`; the
interleaved `tests/draws.rs` additions keep both sides byte for byte. The third
is the change below.

Combined with instancing, `vertex_image_modules_validate` failed with
`skipped_image_exec_coverage`: instancing admits VS image reads after the fetch
shader call, and Review 4 refused every call in an image program.

### Where the host EXEC differs

`GraphicsAbi::initial` (`runtime/src/shader.rs`) starts EXEC at all ones in every
graphics stage, and gcn-spirv uses that as a wave-wide value. Per-lane masks are
exact in that lowering (`gcn-spirv/src/mask.rs`: one invocation per lane holds
its own bit; comparisons, carries and bitwise SALU keep `Spread::Lane`; any other
read of them is a named error). What the host gets wrong is a numeric or
wave-wide use of the *launch* EXEC value, which is the class this rule
polices. The guest's launch EXEC is not all ones in either stage:

- PS: helper lanes and WQM expansion (Review 1).
- VS: no helper lanes and no derivatives, but partial waves. The hardware packs
  vertices into waves; EXEC has a bit only for lanes that hold a vertex. A draw
  of 3 vertices is one wave with EXEC 0x7, and so is the last wave of any draw
  whose vertex count is not a multiple of 64; vertex reuse can end other waves
  early too. The host runs one invocation per vertex with no wave packing and
  starts EXEC at all ones. The Review 1 program shows the difference without
  any helper lane: WQM of 0x7 is 0xf, `s_andn2_b64 exec, wqm, exec` gives 0x8
  and the guest exports; the host gets 0 and skips the export. A VS also has
  no other source of agreement: the export prepass runs the same VS as a
  compute dispatch with the same graphics ABI and the same all-ones EXEC.

So the rule cannot be limited to the PS: it applies to every program the draw
path validates (`validate_program` for any program with an image instruction:
VS, its export-prepass form, the GS copy VS, PS). The admitted patterns stay
exact in a VS. The extra lanes a guest VS WQM enables hold no vertex, and
nothing they compute is visible: cross-lane reads (`readlane`, `mbcnt`, LDS)
are refused, implicit-LOD sampling in the VS is refused by translation, and
exports of lanes without a vertex are never assembled into a primitive. Compute dispatches are not
affected: they do not go through this gate, and their ABI gives the real wave
EXEC (`compute_abi.rs`, `builtins.exec`). ES/GS run on the CPU interpreter with
its own wave model.

### The call contract

The rule stays stage-independent. The call is admitted under an exact contract
in place of the blanket refusal. A call is `s_swappc_b64` to a cfg
`Kind::Subroutine`: it neither calls nor ends the wave, and gcn-spirv
translates it in place. It returns through the saved pair to the instruction
after the call. `cfg::check_call` is not run in the draw path, so the callee
may write that pair and restore it; gcn-spirv checks the address at the return
(`Fault::BadReturn`). This has no coverage effect, because the caller forgets
every scalar fact after the call (Review 6 correction).

Caller side, in `MaskPatterns::admit` (byte-only, part of the cached
validation):

- No EXEC-derived scalar state is live at the call except EXEC itself: no
  derived half in any SGPR, VCC, M0 or special register, and SCC is not
  derived. This refuses every Review 4 call example (NOT of EXEC, a saved pair,
  SCC only, VCC only) at the call.
- EXEC is an admitted coverage fact (not `Unknown`), so the callee's implicit
  EXEC gating and EXECZ tests see what the caller could test at the call site.
- The target pair is independent (the existing numeric-read check).
- After the call, every scalar fact except EXEC is `Unknown` and independent,
  SCC included, and the original predicate-mask tags are cleared: a proved
  constant mask the callee may have overwritten is no longer a mask.

Callee side, `coverage_callee_refusal` (byte-only, cached per subroutine in
`Analyzed::callee_coverage_refusal`, checked per draw for every subroutine of
a main program with images):

- no image instruction;
- no explicit EXEC operand, saveexec, WQM or `v_cmpx`. The buffer-only gate
  already refuses these in a subroutine, but the Review 6 hardening below
  makes the contract stand on its own for EXEC;
- no vector instruction that writes scalar state: comparisons, VOP2/VOP3 carry
  outs and VOP3 SGPR-pair destinations are per-lane masks under the current
  EXEC, so they are EXEC-derived and are refused.

Why that is exact: every scalar value the callee can read is EXEC-independent
(caller side). It cannot read EXEC numerically, and everything it leaves in
scalar state is computed from independent scalars, memory loads and constants.
Its vector work is per-invocation under the same EXEC as the caller's. The call
is then the same as a block of independent instructions, which the allow-list
already admits. A violation on either side is `skipped_image_exec_coverage`
with a named rule. A callee refusal is reported once per callee VA, with its
offending words, like the main-program refusals. Image-free callers keep the
buffer-only gate alone, so their admission does not change. Celeste's fetch
shader satisfies the callee contract anyway.

Indirect transfers (`s_setpc_b64`, `s_rfe_b64`) in an image program stay
refused. An image callee is still refused both ways: by this contract and by
its own validation at its return.

### Tests

- `textures::tests::coverage_calls_refuse_with_live_exec_derived_scalar_state`
  (replaces `coverage_review4_calls_refuse_even_with_only_allowlisted_caller_state`):
  the Review 4 examples still refuse at the same instruction. The rule is now
  "call with EXEC-derived scalar state live". The image-free reviewer callee
  passes the callee contract, because its SCC read is safe only through the
  caller side.
- `coverage_call_with_only_launch_exec_live_admits_and_forgets_scalar_facts`:
  a bare call and the instancing VS shape are admitted. A copied all-ones
  constant proves `s_and_b64 exec,exec,s[16:17]` without a call and refuses
  after one. A constant VCC is no mask after a call. `s_setpc_b64` is still
  refused.
- `coverage_callee_contract_admits_fetch_shaders_and_refuses_exec_and_lane_masks`:
  a fetch shader with scalar loads and a numeric SCC read passes; VOPC, VOP2
  carry, VOP3 compare to an SGPR pair, an EXEC save, saveexec and an image
  instruction refuse with their rules.
- `draw::program_cache::tests::callee_coverage_refusal_is_a_subroutine_snapshot_and_reports_once_per_callee_va`.
- `tests/draws.rs`: `vertex_image_modules_validate` passes again;
  `vertex_image_callee_lane_masks_are_refused` (new): the instancing VS image
  fixture whose fetch shader ends with a VOPC or a VOP2 carry is refused with
  pixels and EOP preserved. With the draw-time callee check disabled, the
  draw executes instead (checked, then restored).
- `image_exec_coverage_review4_calls_with_live_caller_masks_refuse` is unchanged
  and passes.

### Validation

Rust only, in `graphics/runtime` and `graphics/vulkan`:

```sh
RUSTFLAGS='-C link-arg=-fuse-ld=lld' RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld' \
CC=/usr/bin/false CXX=/usr/bin/false RUSTC_WRAPPER= \
CARGO_TARGET_DIR=/private/tmp/op-s37/wqm2-target \
cargo test --offline --lib --tests --no-fail-fast
```

- Runtime library: **589 passed, 1 failed, 34 ignored**; the failure is the
  known `vhost::tests::profile_sync_logs_rejections_once`. Every integration
  suite passes, draws **160 passed / 201 ignored**.
- Vulkan: **264 passed / 17 ignored**.
- Ignored MoltenVK GPU tests in `tests/draws.rs`, `--include-ignored
  --test-threads=1`, filtered to instancing, stored corners, VS images and the
  image EXEC coverage tests: **16 passed**, including
  `instanced_draws_run_every_instance_with_step_rates`,
  `instanced_stored_corners_read_their_own_instance_records` and
  `vertex_stage_image_load_matches_vertex_colours`.

Logs under `/private/tmp/op-s37/`: `wqm2-runtime.log`, `wqm2-vulkan.log`,
`wqm2-gpu.log`.

Celeste r25/r26, read only from the external captures on `/Volumes/Dane` with
the `S35-LN14-SMALL-HANDOFF.md` method (Review 4 harness, external, adapted to
discovery across calls). The baseline is the first commit of this branch (main
plus instancing), built in a temporary detached worktree. r25: 8 frames, 14
distinct programs; r26: 12 frames, 12 distinct programs, one fetch subroutine
each. **26/26 programs admitted, and all 52 SPIR-V and key/specialization/admission
artifacts are byte-identical (SHA-256).** No Celeste image program calls a
subroutine, and both fetch shaders satisfy the callee contract. Evidence:
`wqm2-captures-before.log`, `wqm2-captures-after.log`, `wqm2-compare.log`,
directories `wqm2-before/` and `wqm2-after/`, harnesses `wqm2-captures-*.rs`.
The temporary hook was removed; no captured bytes entered the repository.

No VMs, board runs, pushes or C compilation/linking. The target directory and
the baseline worktree were deleted. No architecture/ADR files changed.

## Review 6 fix: fetch-shader carries

2026-12-09; branch `fix/s35-exec-wqm-v2`, HEAD `1e9472ea`. Review:
`/private/tmp/op-s37/s35-wqm-review6.txt`. It had no P1. Its P2: the callee
contract refused every vector write to scalar state. On GCN2, `v_add_i32` always
writes a VCC carry, so a fetch shader that adds a vertex or instance base offset
(`v_add_i32 v0, vcc, sN, v0`, the shape shadPS4's fetch parser recognises) was
refused, although main plus instancing admits it. The caller's own
`v_add_i32` is admitted as a derived VCC predicate.

The callee contract now admits these carries and still refuses everything else:

- A vector instruction may write scalar state only as an add/sub carry into
  VCC: `v_add_i32`, `v_sub_i32`, `v_subrev_i32`, `v_addc_u32`, `v_subb_u32` and
  `v_subbrev_u32`, VOP2 or VOP3b with `sdst` = VCC, where the instruction
  writes exactly VCC. Comparisons, other VOP3b destinations and lane reads
  still refuse.
- While a carry may be live in VCC (forward dataflow over the callee's blocks;
  a back edge refuses), every read of it refuses: any numeric read, any
  per-lane predicate read (`v_cndmask_b32`, `v_addc_u32` carry-in), and a
  VCCZ/VCCNZ branch. The check reuses the allow-list's exhaustive
  `independent_reads`, with VCC as the only derived state. A write of
  independent data to VCC ends the carry.
- Hardening (Review 6): the callee refuses register ranges that reach EXEC
  without naming it: an SMRD `sbase` or destination range that includes
  126/127 (e.g. `s[126:127]` as base, a 4-dword load into M0), a buffer
  `srsrc` of `s[124:127]`, and every `s_movrel*`. gcn-spirv also refuses these
  (allocation bounds), but the contract no longer depends on it.

Caller side, after every call VCC is the join of two alternatives: the old
independent value, or the callee's carry, which is `read(EXEC).predicate()` at
the call, the same fact the caller's own `v_add_i32` produces. Its halves are
derived. A second call with that VCC still live therefore refuses, and so does
a numeric copy. A per-lane read (`v_cndmask_b32`) also refuses, because the
independent alternative is not a per-lane mask. A VCCZ branch is admitted,
since neither alternative is an unsupported derived value. An overwrite of VCC
before the next call clears it.

Evidence from LN: the only LN fetch shader in the board's dumps
(`bc250:~/op-private/s35-ln*/opgpu-ibs/*.opgpdump`, scanned read-only for
`s_setpc_b64` bodies with buffer loads; one distinct body over all captures)
is scalar load, wait, buffer load, wait, return, with no `v_add_i32`. The
ln21/ln24 instanced VS image draws' fetch shaders are not in those dumps, so
the offset shape is covered by authored tests only.

Tests:

- `coverage_callee_contract_admits_fetch_shaders_and_refuses_exec_and_lane_masks`
  (updated): VOP2 and VOP3b carries, two carries, and a carry overwritten by
  `s_mov_b64 vcc,0` and then copied are admitted. A VOP3b carry into
  `s[16:17]`, a `v_cndmask_b32` or `s_mov_b64` reading the carry, and a VCCZ
  branch on it refuse. So do the EXEC aliases (`sbase` 126, M0 x4 load,
  `srsrc` 124, `s_movrels_b32`) and the earlier cases.
- `coverage_vcc_after_a_call_is_a_possible_carry` (new): two calls in a row,
  or a call followed by a VCC copy or a `v_cndmask_b32` on VCC, refuse at the
  second instruction. A VCC overwrite between two calls, and a VCCZ branch after
  a call, are admitted.
- `tests/draws.rs`: `vertex_image_callee_lane_masks_are_refused` now uses a
  VOPC and a carry read. `vertex_image_vcc_live_after_the_call_is_refused`
  (new) inserts a dead `s_mov_b64 s[16:17], vcc` after the fetch call.
  `vertex_image_with_offset_fetch_matches_vertex_colours` (new, ignored GPU
  test) runs the VOP2 and VOP3b offset fetch shaders, direct and through the
  prepass, and gets the reference pixels.

Validation, same commands with `CARGO_TARGET_DIR=/private/tmp/op-s37/wqm3-target`
(deleted afterwards):

- Runtime library **590 passed, 1 failed, 34 ignored**. The failure is the
  known `vhost::tests::profile_sync_logs_rejections_once`. Every integration
  suite passes; draws **161 passed / 202 ignored**.
- Vulkan **264 passed / 17 ignored**.
- Ignored MoltenVK GPU tests (instancing, stored corners, VS images, image EXEC
  coverage; `--include-ignored --test-threads=1`): **18 passed**, including
  `vertex_image_with_offset_fetch_matches_vertex_colours`.
- Celeste r25/r26 with the same harness against the same base `5b4809f7`
  baseline: **26/26 admitted, 52/52 artifacts byte-identical**. Both fetch
  shaders still satisfy the callee contract.
- Rustfmt is clean for the changed code. `git diff --check` passes.

Logs and artifacts are under `/private/tmp/op-s37/`: `wqm3-runtime.log`,
`wqm3-vulkan.log`, `wqm3-gpu.log`, `wqm3-captures-after.log`,
`wqm3-compare.log`, `wqm3-after/`, and the LN scan scripts `wqm3-*.sh`.

## Review 7 fix: scalar-load offsets

Review 7 (`/private/tmp/op-s37/s35-wqm-review7.txt`) found that `exec_access` ignored the SGPR
offset operand of SMRD instructions, so `s_buffer_load_dword s0, s[4:7], exec_lo` and
`s_load_dword s0, s[2:3], exec_lo` read EXEC numerically without being refused. The gap was also in
main's buffer-only gate. `exec_access` now reports an SMRD whose offset is an EXEC operand as an
EXEC read, which closes both the callee contract and the buffer-only gate; the callee test covers
both encodings.
