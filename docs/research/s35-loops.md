# S35: counted uniform loops before the watchdog (ln30)

2026-12-10; bead `op-1y2.22`. Worktree `s35-loops`, branch `port/s35-loops`, base main `bdbe8d7e`.

This branch implements two chapter 09 amendments, both owner decisions:

- 2026-12-09, "counted uniform loops before the watchdog";
- 2026-12-10, which allows further exits besides the one counted exit. The counted exit may be a
  branch on the counter compare, or an EXEC test proven empty exactly when the compare fails.

No architecture or ADR files are changed. No Sony code, shader bytes or disassembly are in the
repository. The tests use hand-written programs, assembled with `llvm-mc -mcpu=gfx701`. No VM,
console or board job was run.

## Before the change

Graphics loops were refused in three places:

- `draw::validate_program`, on any back edge, as `skipped_graphics_loop`;
- `textures::validate_masks_from`, the EXEC coverage proof, as `skipped_graphics_loop`. It
  walks blocks in offset order and refused any back edge (`next <= index`);
- descriptor discovery (`textures::discover_with_calls`, reached from the draw path), as
  `skipped_image_descriptor_loop`. It also walks once in offset order and refused any back edge.

The GPU watchdog (op-3yj.4) does not exist. A shader that never ends would hang the host queue
until the 5 s fence wait gives up and the runtime exits. The amendments therefore admit a loop
only with a static termination proof.

The translator (`gcn-spirv` `flow.rs`) already emits structured loops: `OpLoopMerge`, a continue
target, a fault-mark check on every iteration and widened loop-header facts. Admitting a loop
needs no new emission. The region tree must suit the EXEC model, though (see "The region tree").

## The ln30 targets

| Program | Shape | Program gate | Descriptors (offline) | Translation (test ABI) |
|---|---|---|---|---|
| PS `0x8853dac00` (GGX prefilter) | top-tested, `s14` 0 to 1,024 step 1; a saveexec arm with `image_sample_l` that skips to the latch; the latch restores EXEC | passes | resolved | compiles, spirv-val clean |
| PS `0x88470e000` | bottom-tested, `vcc_hi` 0 to 64 step 1; uniform SCC branches and `image_load_mip`; no EXEC write | passes | resolved | compiles, spirv-val clean |
| PS `0x884764000`, `0x88476e000` (loop tails) | counter `s54` 0 to 16 step 4 through an EXEC test, plus a per-lane exit (`v_cmpx`, `s_cbranch_vccz`) | passes | resolved | refused by the translator, rules R-a/R-b (see "Open") |

## The change

### The termination proof (`runtime/src/draw_loops.rs`)

`counted_loops(program)` admits a program when every loop meets six conditions.

1. It is the natural loop of exactly one back edge. Its header dominates the latch, and it is in
   the shader, not in a subroutine.
2. It contains no other loop, no call and no program end.
3. One of its exits is counted. Further exits are allowed, because they can only end the loop
   earlier. A counted exit is one of two forms:
   - **SCC** (`scc_exit`): an `s_cbranch_scc0/scc1` whose SCC is the block's last SCC write. That
     write is an `s_cmp_{eq,lg,gt,ge,lt,le}_{i32,u32}` of one counter (an SGPR, `vcc_lo` or
     `vcc_hi`) with a constant, inline or literal, in either operand order. Both edges can be the
     exit, under either polarity.
   - **EXEC** (`exec_exit`): the chain compilers emit for a counted loop with per-lane exits. E
     is EXEC throughout the chain.

     ```text
     s_cmp_<op>_<i32|u32> counter, k     SCC  = test(counter)
     s_cselect_b64 Y, exec|-1, 0         Y    = SCC ? E (or ~0) : 0
     s_orn2_b64 X, Y, exec               X    = Y | ~E
     s_and_b64 exec, exec, X             EXEC = E & X = SCC ? E : 0
     s_cbranch_execz EXIT                (or s_cbranch_execnz with EXIT as the fall)
     ```

     Each step is the last write, before the next step, of the register the next step reads.
     There is no EXEC write from the select to the AND, and no SCC write between the compare and
     the select. When the compare fails, EXEC is 0 and the exit is taken. When it holds, EXEC
     keeps its value; an EXEC that was already empty only leaves earlier.
4. Inside the loop the counter has exactly one write: `s_add_{i32,u32}` or `s_sub_{i32,u32}` of
   the counter and a constant, or `s_addk_i32`. Every write that covers the counter counts, as
   `gcn::cfg::exec::scalar_writes` defines it: 64-bit moves, scalar loads, `v_readfirstlane`,
   and VCC compares for a `vcc_*` counter.
5. The test and the step both dominate the latch, so they run on every iteration. Their order
   comes from dominance. When they share a block, it comes from their offsets; the step must
   come first for an SCC exit, because the step writes SCC.
6. On every edge into the header from outside the loop, the counter holds the same constant. A
   forward constant propagation of the one register checks this. Only `s_mov_b32 counter,
   constant` gives a value. The launch value, calls, every other write, and a join of two
   different constants are unknown.

The proof then runs the counter with the ISA's 32-bit wrapping arithmetic and signed or unsigned
compares until the exit is taken. A loop that does not exit within `MAX_LOOP_TRIPS` = 4,096
iterations is refused. This cap is stricter than the amendments: it bounds the host work of one
loop (the longest ln30 loop runs 1,024 times). It is a policy, not a hardware limit.

The counter is an SGPR, so the test and the trip count are the same in every lane and every host
invocation. Every rule failure keeps `skipped_graphics_loop`. `Err` carries the rule name, for
logs and tests.

`draw::validate_program` runs the proof only when the program has a back edge. The result is part
of the per-program analysis cache (`Analyzed`), so the proof adds no per-frame cost.

### The EXEC coverage fixpoint (`runtime/src/textures.rs`)

- `validate_masks_from` walks the program in passes, at most `MASK_FIXPOINT_PASSES` = 16.
- A back edge is allowed only when `counted_loops` admits the program. Otherwise the old refusal
  stays: "back edge".
- Each back-edge state accumulates per header: mask registers are ANDed and coverage facts
  joined. The next pass starts the header from that state, joined with the forward edges.
- The walk ends when no header state changes. If the states have not converged after 16 passes,
  the program is refused as `skipped_graphics_loop`, with the rule "EXEC mask facts of a loop do
  not converge".
- The counted EXEC exit needs one new fact, `MaskPatterns::exec_select`. It names the register
  pair that holds `s_cselect_b64 Y, exec|-1, 0` of the current EXEC under an EXEC-independent
  SCC. A write of that pair, an EXEC write or a call clears it. Joins keep it only when both
  sides agree.
- `s_orn2_b64 X, Y, exec` on that pair is then exactly "all ones, or the complement of EXEC". A
  known EXEC value is taken as the predicate it bounds, so the complement is a bounded one (the
  `s35-io-loops` representation). `s_and_b64 exec, exec, X` keeps EXEC or empties it. With EXEC
  written between the select and the `s_orn2_b64`, the old refusal stays.

### Descriptor discovery over counted loops (review 1, N1)

`shader_analysis::Plan` now carries `counted_loops`, computed once per program. Each entry is a
loop the proof admits, with the scalar registers its body writes. Discovery still makes one walk
in offset order:

- At a counted loop's header, every forward edge is already joined. Every SGPR the loop writes is
  set to unknown.
- An SGPR the loop never writes has the same value on the back edge. So the header state holds on
  every iteration, and so does every fact derived from it inside the body. A descriptor loaded
  inside the loop from a loop-invariant pointer is therefore still known.
- The back edge of a proven loop adds nothing and is skipped.
- Any other backward edge keeps `skipped_image_descriptor_loop`. That covers a subroutine, an
  unproven loop, and a backward jump that is not a loop back edge.

### The region tree (`gcn/src/cfg/structure.rs`)

The GGX loop compiled to a named translator refusal: "the arm lanes outside EXEC take is not
empty (model v2, rule R-c)". Its arm's `s_cbranch_execz` skips to the latch, which is the loop's
continue block. The structurizer treated that edge as `continue`, so the selection had no merge
and both arms ended in `continue`.

`Builder::continue_merge` changes this. When a selection has no merge, and every path from its
header reaches the innermost loop's continue block inside the loop body, the continue block
becomes the selection's merge. A path that breaks, reaches another loop or passes the region's
stop does not count.

- The shape becomes the one R-c already proves.
- For uniform branches the emitted control flow is unchanged in meaning.
- Only loops are affected. On main every graphics and compute loop is refused before translation.
- `loop_inner_if.s` now expects `[@0 loop@2([if@2.vccz([] | @3)->@4 continue]; cont @4)->@5 @5]`.
- In the random differential test `flow_props`, 11 of 300 programs were refused by R-c before.
  Now 4 of them agree with the interpreter on the GPU, 5 are refused later by H-pas and 2 by
  O-3. There is no mismatch, and the exact counts are updated.

## Tests

- `draw::loops::tests` (runtime unit tests):
  - top- and bottom-tested loops are admitted; the program gate admits only counted loops;
  - one refusal per rule;
  - exit polarity on the taken and the fall edge;
  - signed against unsigned compares (from -1, step -1, while > 16);
  - swapped operands (`s_cmp_lt_u32 0, s14`);
  - nested loops, two back edges, an irreducible cycle;
  - two different entry constants at a join (and the same constant on both paths);
  - counter writes through aliases: `s_mov_b64`, `s_load_dword`, `v_readfirstlane_b32`, a VCC
    compare over a `vcc_hi` counter;
  - a further `s_cbranch_vccz` exit, which is admitted;
  - `counted_exec_exit_admits_only_the_exact_chain`. The NOR chain is admitted as compiled and
    in the `-1` / `s_and exec, vcc, exec` variant. A swapped select, a reversed `s_orn2`, an EXEC
    write in the chain and an SCC write before the select are refused. The trip cap still
    applies.
- `textures` unit tests:
  - `counted_loops_reach_a_mask_fixpoint_and_other_loops_refuse`. It now also covers the named
    non-convergence refusal, using a bound of 1 pass (every loop needs 2).
  - `counted_exec_exit_chain_is_an_admitted_mask_pattern`: the NOR loop shape is admitted, and
    with EXEC written between the select and the `s_orn2_b64` it is refused at the `s_orn2_b64`.
- `tests/draws.rs`, the whole draw path:
  - `counted_loop_image_programs_pass_the_program_gate_and_discovery` runs on the CPU. It covers
    the GGX shape (`image_sample_l` in a per-lane arm that skips to the latch) and the
    `0x88470e000` shape (`image_load_mip` behind a uniform SCC branch in a bottom-tested
    `vcc_hi` loop). Both are wrapped around the textured fixture. Each passes the program gate,
    and discovery binds the image inside the loop.
  - `counted_loop_image_programs_draw_like_the_straight_sample` (ignored, Vulkan; passes on
    MoltenVK) replays both through `hybrid_run_pixels`, which asserts no skipped draw and no
    fault. The pixels equal the unchanged fixture's.
  - With the discovery change reverted, both fail with `skipped_image_descriptor_loop`.
- `gcn-spirv` `flow_regress::counted_loops_with_a_per_lane_skip_to_the_latch_agree`, on MoltenVK
  against `gcn::interp`.
- `gcn` `--lib --tests`: all pass.
- `gcn-spirv` `--lib --tests`: all pass except the known failure on main
  `images.rs::point_sampling_emits_only_the_admitted_conversion_and_no_lerp`.
- runtime `--lib --tests` (debug): 1,030 passed, 292 ignored. The only failure is the known
  `vhost::tests::profile_sync_logs_rejections_once`.

## Evidence (temporary modules, not committed)

Each line below says which gate was measured.

- **Program gate** (`DrawEngine::program_refusal`, which includes the EXEC coverage proof) over
  the ln30 pak corpus, main `bdbe8d7e` against the branch:
  - 147 programs newly pass: 55 that were `skipped_graphics_loop`, and 92 that were
    `skipped_image_exec_coverage` (the NOR loops' `s_orn2_b64` chain).
  - 11 move to `skipped_graphics_lane_or_write_slice`, 48 to `skipped_lds_8f` and 1 to
    `skipped_image_exec_coverage`. 5 move from `skipped_image_exec_coverage` to
    `skipped_graphics_loop`.
  - `skipped_graphics_loop` falls from 109 to 41 programs.
- **Descriptor discovery** (audit walk, offline, user data and memory synthetic, so only whether
  each image site's T#/S# SGPRs are known): every loop program that passes the program gate was
  checked. 107 image programs resolve every image site through their loops, and 2 have no image.
  38 have calls, whose subroutines are not in the offline corpus; they are refused offline as
  `skipped_image_descriptor_call`. On main all of them stop at `skipped_image_descriptor_loop`.
- **Translation** with the test ABI, over the 147 newly passing programs:
  - 55 compile. Among them are the two targets, whose modules pass
    `spirv-val --target-env vulkan1.1`.
  - 86 are refused by O-3 at `s_cbranch_vccz` on uniform-looking compares inside per-lane
    regions. These are not loop sites.
  - 6 are refused by rules R-a/R-b. These include both NOR targets (see "Open").
- **Draw path**: the two fixture tests above. A real ln30 draw replay was not run, because it
  needs a VM or board run.
- **Still refused as loops**, by proof rule, out of 41:
  - 15 nested loops;
  - 13 "loop exit EXEC test is not a counter test";
  - 11 "loop exit is not a counter test";
  - 2 "loop exit not on SCC".
- **Celeste**: the capture-replay audit over r25/r26 is byte-identical to main.

## Open: translating the NOR loop tails

The NOR targets pass the program gate and descriptor discovery. The translator refuses them by
name at `s_mov_b64 exec, s[58:59]`: "an EXEC write under per-lane control flow that may add lanes
outside the region's current visit (model v2, rules R-a and R-b)".

- Each iteration restores EXEC from the mask saved before the loop (`s[58:59]`). It then runs
  `v_cmpx_ge_u32 vcc, 2, v3` again.
- A lane that failed the compare in an earlier iteration rejoins EXEC. It drops out again only
  because its `v3` was not written while it was outside EXEC.
- The EXEC model has no such value argument. Lanes that leave a per-lane loop never return, so
  admitting this needs a translator design change, not a proof rule.

A related gap: the further per-lane exit is `s_cbranch_vccz` after `v_cmpx` (VCC equals EXEC
there). It sits in the active arm of the counted EXEC exit, not at the top of the loop body,
where model v2's exit tests (rule R-e) must be.

- A tried mapping of that branch to `s_cbranch_execz` produced the R-c refusal.
- Nested exit tests are therefore also outside model v2.
- The mapping is not on the branch, because no corpus program benefits from it while R-a/R-b
  refuses first.
