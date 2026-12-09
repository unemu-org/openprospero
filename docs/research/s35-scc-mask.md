# S35: branches on the SCC of a per-lane mask (W3, LLVM kill)

2026-12-08. Branch `port/s35-scc-mask`, bead `op-3yj.3`. No architecture or ADR files
changed. No console run, VM or Sony code was used. The private LN17 inventory gave the
instruction sequence of the two refused pixel shaders, but no shader bytes; the tests use
hand-written equivalents.

## Problem

The Little Nightmares loading screen (LN17, all 12 quads) was refused because pixel shader
0x8853ecc00 hits `dword 46: s_cbranch_scc0: SCC of a per-lane mask (a whole-wave
reduction; design note W3)`. PS 0x8853e6000 hits the same refusal at dword 19. Both have
the instruction sequence of LLVM's `kill` lowering:

```
s_mov_b64   s[L], exec            ; live mask
s_wqm_b64   exec, exec
...
v_cmp_*     vcc, ...              ; lanes to kill
s_and_b64   vcc, exec, vcc
s_andn2_b64 s[L], s[L], vcc       ; SCC = (live != 0) over the wave
s_cbranch_scc0 EXIT
s_wqm_b64   exec, s[L]
...                               ; sampling, s_and_saveexec regions
s_mov_b64   exec, s[L]
exp         mrt0 ... done vm
s_endpgm
EXIT:
s_mov_b64   exec, 0
exp         mrt0 off, off, off, off done vm
s_endpgm
```

In 0x8853e6000 the kill sits inside the arm of a wave-uniform `s_cmp_lg_u32` branch.

The recompiler runs one invocation per lane. The tested mask `T` (here the live mask) is
held as each invocation's own bit (`Spread::Lane`), so "T != 0 over the wave" cannot be
computed.

## Why a subgroup reduction is not the answer

The graphics ABI does not map a GCN wave to a host subgroup. `HostAbi::lane` is a
per-invocation predicate slot or a constant 0 (`graphics/runtime/src/shader.rs`), and the
only cross-invocation operation the ABI offers is `quad_broadcast` (GCN quad order; "never
a wave64 subgroup-size assumption"). The design note measured MoltenVK subgroups of 32
that ignore `requiredSubgroupSize = 64` (section 5). A pixel shader wave also has no
defined membership: which quads share a wave is decided by the rasterizer. An
`OpGroupNonUniformBallot` over the host subgroup would test a different set of pixels
from the GCN wave.

## Rule

Let `T` be the result whose emptiness the branch's SCC tests: the destination of a 64-bit
bitwise SALU operation, or EXEC after `s_*_saveexec_b64`. Call a lane *dead* if all four
lanes of its quad have bit 0 in `T`. Every other lane is *live*.

- A live lane's quad has a set bit in `T`. A quad never spans two waves, so the wave's
  `T` is not 0 and the hardware takes the `T != 0` side.
- A dead lane gets either side from the hardware, depending on the other quads in its
  wave. Suppose that after the branch, on every path, a dead lane's EXEC bit is 0 at every
  export, vector memory, LDS and flat access. Then the lane does nothing on either side:
  no data, and no valid-mask bit at the done export, so the pixel is killed on both. Its
  outcome does not depend on the side.

When the proof holds, every invocation takes the `T != 0` side (`flow::cond` returns a
constant condition with `Way::Wave`). The branch needs no reduction and no quad operation.
Invocations that continue keep the same scalar state, so the `Spread::Wave` facts stay
valid. The `T == 0` side is still translated (it is never taken). The live lanes run
exactly the hardware's path, and the dead lanes run a path the hardware may also run.

For the shape above:
- Fall-through side: `s_wqm_b64 exec, s[L]` clears every dead lane, because the WQM of a
  dead quad is 0.
- `s_and_saveexec` regions only shrink EXEC, and the saved EXEC they restore is already
  free of dead lanes.
- `s_mov_b64 exec, s[L]` before the export copies the fact.
- Exit side: `s_mov_b64 exec, 0` clears every lane before the null export.

### The proof (`graphics/gcn-spirv/src/scc_mask.rs`)

The proof is a forward dataflow over the GCN CFG reachable from the branch. Paths that
meet are combined by intersection. The fact is the set of 64-bit registers whose bit is 0
in every dead lane:

- It starts as {`T`}, right after the instruction that wrote SCC. Instructions between
  that one and the branch are applied too.
- `s_and_b64`: kept if either source has it. `s_andn2_b64`: kept if the first source has
  it. `s_or_b64`, `s_xor_b64`, `s_cselect_b64`: kept if both sources have it.
- `s_mov_b64` and `s_wqm_b64` copy the fact. The WQM of a dead quad is 0, because the
  quad is all-or-nothing. A literal or inline 0 has the fact.
- `s_and_saveexec_b64`: the saved value copies EXEC's fact. The new EXEC has it if either
  source has it. `andn2_saveexec` follows its source. `or/xor_saveexec` needs both.
- A vector compare writes 0 for lanes outside EXEC (guide 3.9; `gcn::interp` and the
  recompiler do the same). Its mask, and EXEC for `v_cmpx`, have the fact when EXEC has
  it.
- Any other write to either half of a pair ends the fact for that pair. This includes
  carry-outs, whose inactive-lane bits are an open question in the interpreter.

LLVM's kill outside WQM needs one relational fact. It updates EXEC with the kill mask,
not from the live mask:

```
s_mov_b64   s[L], exec
v_cmp_*     vcc, ...
s_andn2_b64 s[L], s[L], vcc       ; T = A & ~B
s_cbranch_scc0 EXIT
s_andn2_b64 exec, exec, vcc
```

A dead lane has `T` = 0, so `A` = 0 or `B` = 1 in it. A pre-pass from the program's
entry gives subset facts between 64-bit registers (`s_mov_b64` both ways, `s_and_b64`,
`s_andn2_b64`, `s_or_b64`, `s_wqm_b64`, `s_and_saveexec_b64`, and compare masks within
EXEC). Every register known to be a subset of the old `A` at the test is "killed": in a
dead lane, its bit is set only where `B`'s is. The fact lasts while `B` is unchanged and
follows the same per-lane algebra; `s_wqm_b64` ends it. `s_andn2_b64 x, y, B` of a
killed `y` is 0 in every dead lane. Here EXEC is a subset of `s[L]` from the
`s_mov_b64`, so `exec & ~vcc` has no dead lane.

Named refusals, each with its own reason text:

| Case | Why |
|---|---|
| SCC not written in the branch's block by a 64-bit bitwise operation | the tested mask is unknown (old W3 text) |
| the branch reachable from itself | dead lanes would be redefined on the next visit |
| a call, a subroutine return, `s_sendmsg*` or `s_ttracedata` reachable after the branch | the proof would have to follow the caller, or an effect that EXEC does not mask |
| an export before the branch | the valid mask could already hold the lane |
| EXEC not proven free of dead lanes at an export or memory access | the side the hardware takes is observable |
| under per-lane control flow | on the hardware, the exit would also end the lanes waiting outside the region |

Other readers of a per-lane SCC (`s_cselect`, `s_addc`, `src_scc` and so on) are unchanged:
they remain the W3 refusal in `Ctx::get`.

### What is ASSUMED

- A GCN pixel quad is never split across waves. The ABI's quad contract relies on this
  already. The `s_wqm_b64` lowering and the image quads depend on it.
- A dead lane's pixel is killed when the done export runs with its EXEC bit 0 and vm set,
  as on the exit side. The emulation does not depend on this: the runtime's fragment entry
  kills an invocation that made no live export. The equivalence of the two hardware sides
  does depend on it.
- A wave in which every lane is dead takes the exit on the hardware. In the emulation it
  runs the fall-through side. No effects follow, but its scalar work (loads, loops on
  wave-uniform values) runs. A scalar loop that terminates for live waves terminates
  here too. The only difference is cost.

## Validation

- `graphics/gcn-spirv/tests/scc_mask.rs`:
  - The two hand-written shapes, at the top level and inside a wave-uniform arm. Each
    passes `spirv-val`. Each runs on the GPU against `gcn::interp` for: every quad live;
    a dead quad next to a half-dead one; every other quad dead; one live lane; every lane
    dead (the interpreter takes the exit, the module falls through, and the final state
    and exports agree); and a sparse EXEC. The nested shape runs with `s0` 0 and 1.
  - The non-WQM form (`llc_kill` shape). A variant that rewrites the kill mask before the
    EXEC update is refused.
  - Each named refusal of the table.
  - An encoding check through `opgpu_gcn::disasm`.
- `tests/errors.rs`: the old "branch on a per-lane SCC" case now has an export after the
  branch with EXEC not cleared, and is refused with the new reason.
- LLVM corpus (`tests/corpora.rs`, MEASURED on this Mac, MoltenVK): 69 of 159 programs
  translated and agreeing with the interpreter in both MODEs, up from 60. The W3 refusals
  left are `llc_kill_in_loop` (kill under per-lane control flow) and `random_099` (branch
  in a loop). `llc_kill`, `random_001` and `random_125` now pass W3 and stop at the R-c
  or R-h rules of a later per-lane region. `random_003` is newly translated; its MODE 0
  run reaches the interpreter's step limit and is listed with `random_106`.
- `flow_props::every_module_returned_is_valid_spirv`: the translated count is 3326, up
  from 3322 with the rule disabled. That test already failed on `main`, which expects
  3320. Every module passes `spirv-val`.
- `graphics/runtime/tests/draws.rs`: the LN17 shape after the textured fixture's sample,
  with none or all pixels killed. It passes the program gate and translates, and both the
  native and the spill module pass `spirv-val`. The ignored Vulkan test passed on MoltenVK:
  with no pixel killed, the pixels equal a plain export; with every pixel killed, they
  equal an export with EXEC 0. Buffer-only draws refuse EXEC reads, so the shape needs
  an image draw, as the LN17 shaders are.
- Celeste r25/r26 captures (Dane, read-only), compiled with the rule disabled and enabled:
  26 of 26 SPIR-V modules and their specialization keys are byte-identical. Celeste has
  no branch on a per-lane SCC.

## Open questions

- Kill inside a per-lane region (LLVM `kill` under divergent control flow). It stays
  refused. An exact rule would need the waiting lanes to be dead as well.
- `s_cbranch_scc*` on a per-lane SCC in loops (ACO's `try_merge_break_with_continue`). It
  stays refused.

## Review 1 fix

2026-12-08. Review part A identified two P1s in the all-dead-wave continuation. A scalar
loop downstream of the SCC branch need not return to that branch, and need not terminate
when the hardware would have exited. A scalar load runs with EXEC zero and can fault on
an unmapped address that the hardware would never access. The last bullet of **What is
ASSUMED** above is superseded: scalar-loop termination and scalar-load safety are not
accepted assumptions.

Admission now refuses any reachable downstream cycle with the named reason "a loop after
the branch has unproven termination". It uses the CFG's DFS retreating edges, so this
includes self-loops and cycles spanning multiple blocks. The existing refusal for a loop
containing the SCC branch is retained. Reachable SMRD instructions after the branch are
refused with "a scalar memory access after the branch may fault with EXEC zero". Both
checks cover both successors, preserving the proof's requirement that either hardware
side be harmless. In particular, they cover every path of the forced `T != 0` side.
There is no new proof of bounds or address safety: even a constant-trip-count downstream
loop remains refused. Work completed before the branch is outside these new checks,
including scalar loads between the SCC producer and the branch.

Validation for this fix:

- The new regressions fail against HEAD `ff31f871`: the old compiler returns modules for
  both the downstream scalar loop and scalar load. With the fix, the five CPU-runnable
  SCC-mask tests pass. They cover SCC0 and SCC1; self-loops, multi-block cycles and a
  bounded loop; all ten scalar pointer/buffer load widths; later blocks, explicit EXEC
  zero and conditional paths to loads; and allowed scalar work before the branch.
  Interpreter checks demonstrate the all-dead hardware exit, and the hang/fault on a
  live continuation even after EXEC is explicitly cleared. Allowed modules pass
  `spirv-val`.
- A CPU-only LLVM inventory still admits and validates 69 of 159 programs in both MODEs.
  The 12,000-shape property test now translates 3324 valid modules (3326 before this
  review fix); its stale expected count of 3320 is updated to 3324.
- The runtime's live-mask-kill admission test passes, validating native and spill
  modules. GPU execution cannot be checked in this sandbox: the compute runner and
  runtime render test report `create instance: ERROR_INCOMPATIBLE_DRIVER`, including a
  retry selecting the installed MoltenVK ICD explicitly.
- Fresh read-only Celeste r25/r26 compilation against HEAD `ff31f871` and the fix gives
  26 byte-identical SPIR-V modules and 26 identical specialization keys. The temporary
  capture harness and inventory test were removed from the worktree.

The final full recompiler run has 97 passes, 50 failures and 16 ignored tests: 49
failures are unavailable Vulkan, and the remaining failure is the pre-existing
`images::point_sampling_emits_only_the_admitted_conversion_and_no_lerp` assertion
(0 versus 1). The updated module-validity property passes. Changed Rust files pass
`rustfmt --check`; crate-wide `cargo fmt --check` reports pre-existing differences only
in untouched `src/image/` files. `git diff --check` passes.

Only Rust was built, with the requested lld flags and a private target directory under
`/private/tmp/op-s37/`; C/C++ compiler commands were disabled. No VM, commit, push,
architecture/ADR edit or bead closure was performed. Beads updates are blocked by the
sandbox's denial of the shared database lock (`openat LOCK: operation not permitted`).

## Review 2 fix

2026-12-08, worker `sccmask`, review part B of `s35-exec-scc-rr.txt`.
The P1 was a stale subset relation across a signalling CMPX. Both `v_cmpx_*`
and `v_cmpsx_*` implicitly write EXEC, in VOPC and VOP3 encodings. The shared
`cfg::exec::scalar_writes` summary now includes signalling CMPX's EXEC write.
The SCC proof additionally accounts for this write itself: shrinking EXEC invalidates
relations with EXEC at either endpoint, including a saved mask formerly contained in
EXEC. A saved mask cannot justify resurrecting lanes after the SCC branch.

Both dataflows now use a common conservative clobber calculation. Known scalar ALU,
loads, compares and vector operations have an explicit effect model; the memory,
export and interpolation bodies have no scalar destination or implicit scalar write.
An instruction outside the model invalidates every subset, zero and killed fact and
the kill-mask identity, even when its shared scalar-write summary is empty. Partial
writes invalidate the containing pair; indirect scalar writes invalidate all possible
SGPR destinations; changing the kill mask ends every fact derived from its identity.
Only recognized save-EXEC and compare families can generate facts. Supporting an
additional scalar-bearing opcode requires explicitly describing its effects; until
then it can only lose proofs and cause refusals.

The regression initializes the exported color, saves EXEC, executes a signalling
CMPX with varying but all-false inputs, tests `exec & ~vcc`, and then attempts to
restore `saved_exec & ~vcc` on the continuation. The interpreter clears EXEC and
exits; compilation now refuses the observable continuation. Tests cover both compare
encodings, quiet CMPX controls, SCC0/SCC1, writes to either half of EXEC/SGPR/VCC
pairs, non-VCC carry destinations, indirect SGPR writes, and unknown opcode effects
in both dataflows. A positive control retains CMPX's exact inactive-lane zeroing
when EXEC was already proven safe. The shared-summary test covers every decoded
quiet and signalling CMPX family member in both encodings.

The reproducer fails against HEAD `4a72775b` and passes with this fix. Fresh private
Celeste r25/r26 capture compilations produce 26 SPIR-V modules and 26 specialization
keys, all byte-identical to that HEAD. Capture data and comparison artifacts stay
outside git. No P2 was listed in review part B.

Validation: the full `gcn` suite passes (76 tests, 3 ignored); the focused SCC CPU
suite passes all 9 tests. The full `gcn-spirv` run has 102 passes, 50 failures and
16 ignored: 49 failures are Vulkan instance creation (`ERROR_INCOMPATIBLE_DRIVER`),
and one is the previously recorded untouched image assertion (0 versus 1).
The 12,000-shape validity property still admits 3324 valid modules. A temporary
CPU-only LLVM inventory still admits and validates 69/159 programs in each MODE;
its source was removed. Runtime SCC admission/validation passes for native and spill
modules; the render test fails at Vulkan instance creation. Changed Rust files pass
`rustfmt --check` and the patch passes `git diff --check`. Tests also interpret the
forced continuation directly and confirm that it restores all lanes and exports
initialized color; no incorrectly admitted translated module was executed.
