# Port from unemups4: GCN control flow analysis (`graphics/gcn`, module `cfg`)

Sixth fragment of the GPU runtime port (`op-bmr.7`, ADR-008). It sits between the decoder (fragment 5) and the
interpreter and the GCN→SPIR-V recompiler. Date: 2026-10-17. Branch `port/gcn-cfg` from `7fdd8c6`.
The `cfg` module in the crate `opgpu-gcn` (Rust, BSD-2-Clause, no dependencies, no `unsafe`).

Markers:

- **MEASURED**: run here (tests, LLVM 21.1.8, unemups4 code compiled outside the repo);
- **READ**: read in the original source;
- **ASSUMED**: a conclusion, or knowledge not re-read in this session.

## Summary

**Module ported: 1852 lines (`src/cfg/*.rs`, including 50 lines of unit tests); 18
review findings (14 fixed, 4 removed or changed).**

**unemups4 corpus: 203 programs, 203 structured, 0 rejected** (MEASURED).

Other tests (MEASURED):

| Corpus | Programs | Result |
|---|---|---|
| unemups4 (`crates/gcn/tests/corpus`, `.code.bin` and `.sb`) | 203 | 203 structured |
| LLVM 21.1.8 `llc -mcpu=gfx701`: 9 hand-written IR and 150 random | 159 | 159 structured |
| hand-written `.s` programs (every form of jump and nesting) | 50 | 31 trees matching the expected, 19 named errors matching the expected |
| random code (property test) | 20 000 | 8594 structured, the rest named errors |

For comparison (MEASURED): the `cfg.rs` code from unemups4, compiled in the scratchpad unchanged,
structures 59 of 159 LLVM programs (65 after `fold_exec_rooted_scc`). It rejects 90 as
`IrreducibleLoop`, although they are reducible.

For each structured program from the LLVM, hand-written and random corpora, the region tree
passes the trace equivalence test (MEASURED): for 4 to 64 seeds of random jump results, the walk over the tree
visits exactly the same blocks in the same order as the walk over the CFG.

## What is in the module

- **`Program::build(code, Kind)`:**
  - program extent by recursive walk from offset 0 (only what control reaches is decoded);
  - basic blocks and terminators: `Fall`, `Jump`, `Branch{cond, taken, fall}`,
    `Call{ret, target, next}`, `End`, `Return{pair}`;
  - `Kind::Shader` or `Kind::Subroutine` (GNM shader fetch).
- **`Graph::of`:** predecessors, RPO, dominators (Cooper, Harvey, Kennedy 2001), back edges
  from DFS.
- **`structurize(&Program) -> Structure`:**
  - `Region` tree: `Block`, `Seq`, `If{header, cond, taken, fall, merge}`,
    `Loop{header, body, continue_block, merge}`, `Break`, `Continue`;
  - list of loops;
  - list of blocks emitted a second time (`duplicated`);
  - `Region::describe` gives a compact text form for tests.
- **`check_call(caller, block, callee)`:** whether a subroutine fits the call site.
- **`exec::scalar_writes(&Instruction)`:** which scalar registers and SCC an instruction may write.
- **`exec::scc_mask_tests(&Program)`:** which `s_cbranch_scc0/1` test the emptiness of the mask
  derived from EXEC (a fact, without rewriting the CFG).
- **`CfgError`:** every shape outside the model has a name and a place, and `reason()` is used for counting.
  - Building a program:
    - `Decode`, `TargetOutOfRange`, `Overlap`, `RunsOffEnd`;
    - `Unsupported{ForkJoin, DebugBranch, Trap, IndirectJump, NestedCall, EndInSubroutine,
      PcOperand}`.
  - Structure:
    - `Irreducible`, `LoopWithoutExit`, `LoopExits`;
    - `Unstructured{CrossEdge, Escape, Duplication}`.
  - Call: `Call{NotACall, NotASubroutine, ReturnPair, Clobbered}`.

## Origin and licence

- **Port source:** unemups4 at commit `677473512722cbbd675858418a4ca0a111344197`:
  - `crates/gcn/src/cfg.rs` (2343 lines) and `fetch_call.rs` (323 lines);
  - for context: the calls in `interp.rs` (`execute`, `run_region_tree`, `run_if_region`,
    `run_loop_region`) and `recompile.rs`.
- **Licence:** port to BSD-2-Clause by the owner (recorded with the coordinator).
- **What came over from unemups4:**
  - the split into blocks;
  - the region tree type (`Block/Seq/If/Loop/Break/Continue`);
  - merging of a choice through the post-dominator;
  - natural loops through dominance;
  - the definition of "mask derived from EXEC" (port without changing the rules);
  - the shape of the shader fetch call (`s_swappc_b64` / `s_setpc_b64` through a pair of SGPRs).
- **unemups4 tests ported:** 31 tests from `cfg.rs`. Three `branch_target_*` tests are unit tests
  in `src/cfg/mod.rs`. The other 28 are programs `tests/data/cfg/*.s` assembled by
  llvm-mc; each file gives the unemups4 test name in its header. The `fetch_call.rs` tests are
  in `call.s`, `fetch*.s` and in the corpus test.
- **Oracles and data:**
  - LLVM 21.1.8 (Homebrew `llvm@21`): `llc` compiles IR to GFX7 (`-mcpu=gfx701`), `llvm-mc`
    assembles, `llvm-objcopy` extracts `.text`;
  - `tests/data/cfg_corpus.txt` is the output of these tools from our sources (`.s`, `.ll`, random
    IR from `oracle/cfg_corpus.py`, seed 20261017);
  - regeneration gives identical bytes (MEASURED: `cmp`).
- **Mesa ACO** (`fbae286fd75`) only read (READ); ACO was not run.

## Machine model (READ: AMD Sea Islands ISA guide, 2013)

- **3.2:** "Branches jump to (PC_of_the_instruction_after_the_branch + offset)". Chapter 12:
  `PC = PC + signext(SIMM16 * 4) + 4`. SOPP has one dword, so in dwords the target is
  `offset + 1 + simm16` (`branch_target`).
- **3.3:** EXEC "does not affect scalar execution or branches". A jump is a decision for the whole wave.
  Divergence of threads is expressed only by writes to EXEC. The CFG in the module is therefore the CFG of
  the wave, and each `Cond` is a property of the wave.
- **Chapter 12, conditions:**
  - `s_cbranch_vccz`: "if(VCC == 0)";
  - `s_cbranch_execz`: "if(EXEC == 0)";
  - `s_cbranch_scc0`: "if(SCC == 0)";
  - table 3.1: VCCZ is "VCC is zero".

  The VCCZ condition is the whole 64-bit VCC, not `VCC & EXEC`. After `V_CMP` this makes no difference, because
  section 3.9 says `VCC[n] = EXEC[n] & test`. The difference appears after a scalar write to VCC.
- **4.2 and chapter 12:**
  - `S_SETPC_B64`: "PC = S0.u";
  - `S_SWAPPC_B64`: "D.u = PC + 4; PC = S0.u";
  - `S_GETPC_B64` is not a jump;
  - `S_CBRANCH_G_FORK/I_FORK/JOIN` use a stack in SGPRs (chapter 4, "Arbitrary Divergent
    Control Flow": "intended for more complex, irreducible control flow graphs");
  - `S_CBRANCH_CDBG*` depend on debugger bits;
  - `S_TRAP` and `S_RFE_B64` are entry to and return from a trap procedure.
- **SCC writes:** based on the descriptions of SALU instructions in chapter 12. The list of instructions that
  do not write SCC is in `exec.rs`; it was extracted with a script from the guide text (READ).

## Program extent and calls

- **Extent:** GNM gives an address, not a length, and data may follow the code (`s_getpc_b64` allows
  reading one's own code). That is why the extent is determined by recursive walk.
  - It stops at `s_endpgm`, at `s_branch` (after adding the target) and at `s_setpc_b64` in a subroutine.
  - Bytes that no path leads to are not decoded.
  - `data_after_end.s` (MEASURED): a dead word `0xffffffff` between the arms and a word
    `0xbf9b0000` after the end are not decoded, and the program builds; `extent` 6, 1 dead dword.
- **Call (READ: `fetch_call.rs`):** GNM calls the shader fetch with
  `s_swappc_b64 s[0:1], s[0:1]`, and the fetch returns with `s_setpc_b64 s[0:1]`.
  - The module models this as `Terminator::Call` with the successor in the next instruction. The called code
    is not part of the program: its address is data.
  - A subroutine (`Kind::Subroutine`) ends with `Return` and may neither call (`NestedCall`)
    nor end the wave (`EndInSubroutine`).
  - `check_call` checks that every return reads the pair into which the call wrote the address, and that
    the subroutine does not overwrite this pair.
  - MEASURED: `inline_fetch_vs` and `inline_multi_fetch_vs` from the unemups4 corpus match
    `fetch_pos_vs`.

## Structurization: rules and sources

The target is structured SPIR-V flow (specification 2.11, "Structured Control Flow"; ASSUMED, not read in this session):

- a selection has a header and a merge block;
- a loop has a header, a continue block and a merge block;
- a construct can be left by `break`, `continue` or the end of the program.

Rules in the code:

1. **Loops.**
   - Loops are natural in a reducible CFG: every back edge in the DFS must go to a block
     that dominates its source. Otherwise the error `Irreducible`.
   - Back edges to one header form one loop.
   - A loop may start at the program entry.
2. **Loop merge.**
   - The merge is the only exit target that does not end the program.
   - Exits to blocks that end the program are terminal arms in the loop body.
   - When all exits end the program, the merge is the block to which the latch leads.
   - When there are several continuing exits, the merge is the one to which all the others lead,
     without entering the loop. These other paths are exit tails, executed before the `break`.
   - In other cases the error `LoopExits`.
3. **Continue block.** It is the only latch (different from the header) that leads only to the header or the
   merge. With several latches, each back edge is a `Continue` straight to the header.
4. **Selection merge:** three attempts in turn (`Pass`), on the graph trimmed to the current
   construct. Edges to the header, the continue block and the loop merge go to a virtual exit.
   - **(a)** The nearest post-dominator, when edges to blocks that end the program and
     `break`/`continue` are omitted. It gives the place where the paths that go further meet.
   - **(b)** The nearest post-dominator, when only early exits are omitted (a block that ends the
     program whose header does not dominate it) and blocks from which the end of the
     region cannot be reached.
   - **(c)** The first block in RPO reachable from both arms.
   - No result: both arms end with `break`, `continue` or the end of the program, and the choice has no merge.
5. **Every block belongs to one region.** The exception is a tail: a block reached from a second region, from which every path
   reaches the end of the current region, the end of the program or a `break`/`continue`, without the loop header. Such a tail is
   emitted a second time.
   - This is node splitting in the acyclic part of the graph, so it is exact.
   - A loop is never duplicated (`CrossEdge`).
   - Duplication limit: 4× the number of instructions of the program (`Duplication`).
   - MEASURED: 35 of 159 LLVM programs have a duplicated tail; in total 179 of 7001 instructions, in
     one program at most 0.26×.

Why these shapes occur (MEASURED on the output of `llc` 21.1.8; READ in ACO):

- **LLVM lays out loop blocks "rotated":** entry by `s_branch` to the test at the bottom, body above.
  If/else blocks lie in memory in reverse order (`llc_early_return`).
- **LLVM `kill`:** every place jumps with `s_cbranch_scc0` to one shared block
  `s_mov_b64 exec, 0; exp null; s_endpgm` (`llc_kill`, `kill_shared.s`).
- **LLVM `s_cbranch_execz`:** from one arm it can jump to the other arm or to a shared tail
  (random programs; example `random_001`).
- **ACO** (`aco_isel_cfg.cpp`):
  - divergent selection: `begin_divergent_if_then` → "invert" block → `end_divergent_if`;
  - a loop has one exit `loop_exit` (`begin_loop`, `end_loop`);
  - a uniform `break` jumps straight to the exit, a divergent one through a `break` block
    (`emit_loop_break`).
- **ACO** (`aco_lower_branches.cpp`):
  - `try_rotate_latch_block` rotates the loop and adds `s_branch` from the block before the loop;
  - `try_merge_break_with_continue` gives the test `s_andn2_b64 ...; s_cbranch_scc0` inside the loop
    (`scc_loop.s`);
  - `can_remove_branch` removes `execz` jumps over short blocks.

  ACO code was not run; the step on Legion is below.
- **Names of LLVM passes** (`StructurizeCFG`, `SILowerControlFlow`) as the source of the shapes:
  ASSUMED. The output was checked, not the sources.

## EXEC model (`exec.rs`)

unemups4 put the decision of a single call (per-invocation) into the CFG. `fold_exec_rooted_scc`
turns an `s_cbranch_scc*` whose SCC is "mask derived from EXEC ≠ 0" into an unconditional jump
to the edge "mask non-empty", and does it before structurization.

The justification in the unemups4 comment is a conclusion about the recompiler, not a fact about the hardware
(ASSUMED): the general path of the compiler is correct for every lane, so the choice of edge is
unobservable.

Only the fact remains here: `scc_mask_tests` with the same definition of "derivation". The recompiler may
use it, the interpreter need not. Structurization does not need it: `kill_shared.s` and
`discard_overlap.s`, which unemups4 structured only after rewriting, here structure without
changes.

## Review log

| # | Place in unemups4 | Finding | Action |
|---|---|---|---|
| 1 | `cfg.rs` `build_cfg` (`end_index`) and `decode_all` with `Inst::Unknown` | Code decoded linearly from 0, the end guessed ("first `s_endpgm` after the furthest forward target"). Unknown words and data go into blocks. MEASURED: `decode_error.s` passes | **fixed**: recursive walk, `Decode` in reachable code |
| 2 | `cfg.rs` `Terminator::Return` ("`s_endpgm` or end of stream"), `fall: usize::MAX` | End of stream treated as `s_endpgm`, and an `s_cbranch` at the end has an "unreachable" fall. MEASURED: `runs_off_end.s` passes | **fixed**: `RunsOffEnd` |
| 3 | `cfg.rs` `classify_terminator` | `s_cbranch_g_fork/i_fork/join`, `s_cbranch_cdbg*`, `s_trap`, `s_rfe_b64`, `s_setpc_b64` in a shader, `s_swappc_b64` (without a pair) and a bad PC operand are treated as ordinary instructions. MEASURED: 10 such `.s` programs pass as linear code | **fixed**: `Unsupported{…}` |
| 4 | `cfg.rs` `validate_target` | A target inside an instruction reported as `TargetOutOfRange`; a negative target reported as `target: 0`. MEASURED: `overlap.s`, `negative_target.s` | **fixed**: `Overlap{offset}`, exact target |
| 5 | `cfg.rs` `analyze_loops` (`off(v) <= off(u)`) | A "backward in memory" edge whose target does not dominate the source rejected as irreducible. Rotated loops and the reversed if/else layout are reducible. MEASURED: 90 of 159 LLVM programs rejected (`IrreducibleLoop`), including `llc_early_return` with no loop at all; `rotated_loop.s` | **fixed**: DFS and dominance |
| 6 | `cfg.rs` `analyze_loops` (`header == 0`) | A loop header at the program entry rejected ("no pre-header"). This is a limit of SPIR-V emission, not of the CFG | **removed** (`loop_at_entry.s`) |
| 7 | `cfg.rs` `analyze_loops` (`seen_headers`) | Two latches of one header rejected. A tree with `Continue` leaves expresses them directly | **fixed** (`two_latches.s`) |
| 8 | `cfg.rs` `Region::Loop` | No continue block: a latch reached by two paths is `NonStructured`. MEASURED: `scc_loop.s` (ACO shape); LLVM loops | **fixed**: `continue_block` |
| 9 | `cfg.rs` `analyze_loops` (exits) | An exit to a block that ends the program counted as a second merge. MEASURED: `loop_exit_to_end.s`, `llc_kill_in_loop` | **fixed**: terminal arms and exit tails |
| 10 | `cfg.rs` `build_region` | An early end in an arm and a shared `kill` block give `NonStructured`, unless the SCC jump is rewritten. MEASURED: `kill_shared.s`, `discard_overlap.s`, `cross_edge_dup.s` rejected | **fixed**: three merge attempts and exact tail duplication |
| 11 | `cfg.rs` `fold_exec_rooted_scc` | Rewrites the shared CFG with the recompiler's decision (ASSUMED argument) before structurization; the interpreter gets a different program from the recompiler | **changed**: the fact `exec::scc_mask_tests`, without rewriting |
| 12 | `cfg.rs` `fold_exec_rooted_scc` | Every program with a back edge in memory is skipped (returns 0). MEASURED: `scc_loop.s` invisible | **fixed**: fixed point over the whole CFG |
| 13 | `cfg.rs` `mask_transfer` | The write set omits the SGPR destination of `v_readfirstlane_b32`/`v_readlane_b32` (the unemups4 decoder reads them as VGPR, finding 9 of the decoder review); `s_movreld` treated as a write to `sdst`, not to any SGPR | **fixed**: `scalar_writes` from the typed decoder, checked on `writes.s` (31 instructions) |
| 14 | `fetch_call.rs` `resolve_fetch_call` | Splicing inserts fetch code and renumbers offsets. Jumps of the main program across the call site have `simm16` counted from the old layout, so their target shifts by the length of the fetch code minus 1 (READ, arithmetic) | **fixed**: no splicing; `Terminator::Call` |
| 15 | `fetch_call.rs` `is_fetch_return` | `s_swappc_b64` in fetch code accepted as a return (a nested call taken for a return) | **fixed**: `NestedCall` |
| 16 | `fetch_call.rs` `resolve_fetch_call` | Does not check that the return reads the pair written by the call, or that the fetch does not overwrite it; code after the first return disappears without a trace | **fixed**: `check_call` (`ReturnPair`, `Clobbered`), `Kind::Subroutine` |
| 17 | `fetch_call.rs` (`MultipleCalls`, "RE'd from the 5 real Celeste VS") | The rule "exactly one `s_swappc_b64`" from five shaders of one game sits in the shared layer | **removed** from the CFG (any number of calls; the number is the decision of the GNM layer) |
| 18 | `cfg.rs` `CfgError::UnsupportedCondBranch`, `TermKind::Cond{cond: None}` | Dead code: nothing produces it | **removed** |

Count: 18 findings. Fixed: 1–5, 7–10, 12–16 (14). Removed or changed: 6, 11, 17, 18 (4).

Game-specific shapes and names (MEASURED, `grep` for `LN`, `Celeste`, `task-`):

- in `cfg.rs` the games appear only in comments and tests ("LN 0x91658ba00 shape", "LN's
  composite shader");
- the code has no branches that depend on the game;
- the only rule taken from one game is number 17.

## Notes on the interpreter / recompiler split (scope 4)

1. **The unemups4 interpreter does not execute the CFG, only the region tree** (READ: `interp.rs`
   `execute` calls `build_cfg` and `structurize`, then `run_region_tree`).
   - In `run_if_region` the jump `s_cbranch_vcc*` splits the lanes: the "taken" arm gets
     `exec & !vcc`, "fall" the rest.
   - The hardware does something else: the jump is a decision of the wave (3.3: EXEC "does not affect ... branches"),
     so one arm runs with the full EXEC.
   - In addition VCCZ is computed as `(vcc & exec) == 0`, while the guide says `VCC == 0`.
   - The unemups4 comment itself describes the resulting asymmetry of VCC ("KNOWN ASYMMETRY").
   - Because the interpreter and the recompiler share `structurize`, a differential test cannot detect
     a structurization error.

   **Proposal:** the interpreter executes the wave over `cfg::Program` (PC, blocks, `Terminator`, conditions of
   the whole wave) and does not use `structurize`. The recompiler uses `structurize` and lowers EXEC itself to the
   single-call model. Then the differential test checks structurization and lowering independently. In this
   port the structural equivalent is the trace equivalence test (`tests/cfg_support`).
2. **Decisions of a single call belong to the recompiler.** This concerns the SCC `fold` and "static
   EXEC" (`s_cbranch_execz` never taken), not the shared CFG. The CFG gives facts
   (`scc_mask_tests`, `scalar_writes`).
3. **Calls:**
   - the interpreter executes a separate `Program` of the subroutine at the `Call`;
   - the recompiler inserts it into a region or emits it as a SPIR-V function;
   - splicing of instruction streams (unemups4) moves jump targets (finding 14).
4. **Duplicated tails** (`Structure::duplicated`) are emitted only by the recompiler. The interpreter does not
   see them in the CFG.

## Tests (MEASURED)

`cargo test`: 28 tests and 2 ignored. `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check` and `cargo doc` (with `-D warnings`) are clean.

- `tests/cfg.rs`:
  - 50 hand-written programs with the expected tree or error, including duplicates and `scc_mask_tests`;
  - error locations;
  - the fetch call;
  - scalar writes (`writes.s`);
  - 159 LLVM programs: structure, trace equivalence (32 seeds), number of loops not larger than
    in the source. LLVM removes loops that it proves dead (`kill` of all arms before them):
    247 of 251; checked `print<loops>` on IR and by hand on `random_058`/`random_117`.
- `tests/cfg_props.rs`: 20 000 random programs.
  - Always either `Ok` with all graph and tree properties and trace equivalence, or a named error.
  - Result: 8594 structured; `target out of range` 3180; `irreducible` 2616;
    `loop without exit` 2403; `overlap` 1652; `loop exits` 911; `decode` 587; `cross edge` 48;
    `fork/join` 6; `runs off end` 3.
  - Graph properties:
    - every block reachable;
    - every edge hits an instruction boundary that starts a block;
    - instructions do not overlap.
  - Tree properties:
    - every block in the tree;
    - every duplication is on the `duplicated` list;
    - blocks with a conditional jump only as `If` headers.
- `tests/shaders.rs` (`#[ignore]`, requires `UNEMUPS4`): unemups4 corpus.
  - 203 programs;
  - 50 with more than one block, 2 subroutines;
  - 59 selections, 10 loops;
  - 2 with a duplicated tail;
  - 6 SCC jumps testing the EXEC mask.

Reproduction:

- corpus: `LLVM=/opt/homebrew/opt/llvm@21/bin python3 -I oracle/cfg_corpus.py` (about 9 s);
- unemups4 corpus:
  `UNEMUPS4=~/src/unemu-org/unemups4 cargo test --test shaders -- --ignored --nocapture`.

## Open

- **Shaders from games:** none locally. Step on Legion: dump VS/PS/CS from a running game
  (addresses `SPI_SHADER_PGM_*`, opgpu-drawstate), pass them through `Program::build` and `structurize`,
  and count the rejections by `reason()`.
- **ACO binaries for GFX7:** step on Legion (or any machine with Mesa):
  - build the ACO tests (`src/amd/compiler/tests`) or RADV with `ACO_DEBUG`/`RADV_DEBUG=shaders`
    for GFX7;
  - dump the code;
  - pass it through the same test as the LLVM corpus.
- **Loops with several continuing exits** (`LoopExits`): they need a guard variable.
  No LLVM or corpus program needed it.
- **`s_setvskip`:** disables vector instructions, but is not a jump. The module treats it as an
  ordinary instruction; its semantics belong to the interpreter and the recompiler.
- **`s_sethalt`:** the same.
