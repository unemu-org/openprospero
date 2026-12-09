# S35: buffer-only EXEC reads and saveexec (Little Nightmares ln26)

2026-12-09; bead `op-1y2.22`. Worktree `s35-exec-reads`, branch `port/s35-exec-reads`,
base main `a3882a95`. No architecture or ADR files changed. No VM, console or board job;
the board was read only. No Sony code, shader bytes or disassembly are in the repository;
the tests use authored LLVM gfx701 words (`llvm-mc -mcpu=gfx701 -show-encoding`).

## Diagnosis

Run ln26 (main plus the anisotropic route), last log window, draw-level refusals:
`skipped_graphics_exec_read` 628, `skipped_image_exec_mask` 487,
`skipped_graphics_exec_saveexec` 406, `skipped_graphics_io` 227.

The buffer-only gate (`draw::buffer_exec_refusal`) refused every explicit EXEC operand,
saveexec, CMPX and WQM in a program without image instructions: "buffer-only graphics
requires lane-invariant EXEC". Image programs instead run the op-pm5 coverage allow-list
(`textures::validate_masks`, `docs/research/s35-exec-wqm.md`). The ln26 detail lines
(first occurrence per class; the 256-class catalogue was not full) name four buffer-only
programs, and `gpu-requirements.json` gives per-instruction counts:

| Program | Stage | First EXEC site | Draws | Other EXEC instructions in the refused draws |
| --- | --- | --- | ---: | --- |
| `0x8a8958000` | VS | dw 10 `s_cselect_b64` | 605 | `s_and_b64` EXEC read |
| `0x8a894a000` | VS | dw 269 `s_and_saveexec_b64` | 32 (from the `s_and_b64` count) | `s_andn2_b64` EXEC, `s_mov_b64` EXEC, `s_and_b64` |
| `0x884fe7000` | VS | dw 30 `s_and_saveexec_b64` | 374 | `s_andn2_b64` EXEC, `s_mov_b64` EXEC |
| `0x1087fbbe00` | PS | dw 21 `s_mov_b64` | 23 (+1 other PS) | restore of the saved EXEC (system compositor PS, `t5-textures.md`) |

GS programs add 32 saveexec draws (192 `s_and_saveexec_b64`, 160 `s_mov_b64` EXEC writes);
they print no detail line.

The ln26 captures do not hold these programs. Their shapes come from the title's own
shader binaries: a read-only scan on the board of the package files of the owner's dump
(`CUSA05952`, `atlas/content/paks/*.pak`) found 34,888 + 39,501 uncompressed PSSL
binaries, of which 15,413 distinct ones touch EXEC (`/private/tmp/op-s37/ln26/`,
outside git; the scan starts at the `s_mov_b32 vcc_hi, imm` prologue, so some entries are
fragments). Programs with the same first EXEC site as each refused VA:

- **Uniform select** (dw 10, 37 candidates): `s_cmp_lg_u32 sX, 0`;
  `s_cselect_b64 s[a:a+1], exec, 0`; `s_mov_b64 vcc, s[a:a+1]`; `s_cbranch_vccz`; ...;
  `s_and_b64 vcc, exec, s[a:a+1]`; `s_cbranch_vccz`. A uniform condition widened to a
  lane mask; EXEC itself is never written.
- **Per-lane if/else** (dw 269, 20 candidates): `v_cmp vcc`; `s_and_saveexec_b64 vcc, vcc`;
  then-arm; `s_andn2_b64 exec, vcc, exec`; else-arm; `s_mov_b64 exec, vcc`; later
  `v_cmp_lt_f32_e64 s[0:1], s0, vX`, `s_and_b64 vcc, exec, s[0:1]`, `s_cbranch_vccz`.
- **NOR predicate** (dw 30, 136 candidates): `v_cmp` into SGPR pairs, `s_and_b64`,
  `s_nor_b64 vcc, vcc, s[..]`, `s_and_saveexec_b64 s[6:7], vcc`, `s_cbranch_execz`, nested.
- **Save/restore** (PS `0x1087fbbe00`, from the r25 capture): `s_mov_b64 s[24:25], exec`;
  `v_cmp_ge_f32_e64 vcc, s22, 0`; `s_cbranch_vccz`; ...; restore.

The image refusals (`skipped_image_exec_mask` 487) are mostly the same uniform select in
image PSs: `s_cselect_b64 vcc, exec, 0` (dw 11, 20, 57) was not in the allow-list.

## Model and proof

The host starts every graphics stage with EXEC all ones; the guest EXEC holds the live
lanes and is never empty at launch. A buffer-only host invocation is exactly one live
guest lane: there are no host invocations for dead lanes, and buffer-only programs see
lane bit 0 (`GraphicsAbi::lane`), never a lane number. A value derived from EXEC
therefore agrees between host and guest on every live lane, and only whole-wave
observations (nonzero tests, numeric reads) can see the dead lanes.

That is the op-pm5 domain. `CoverageValue::Exec0` is the launch EXEC: nonzero on both
sides. Comparisons are per-lane predicates bounded by the EXEC they ran under. Constants
are equal. A branch, SCC or EXEC write is admitted only for values whose whole-wave tests
agree, numeric reads refuse, and the two-sided call contract covers fetch shaders. So:

1. **Buffer-only main programs use the same proof.** `draw::validate_program` keeps the
   per-instruction scan. At the first `skipped_graphics_exec_{read,write,read_write,
   saveexec}` of a main program it runs `draw::buffer_exec_proof` once; if the proof holds,
   those four reasons are discharged and the scan continues. CMPX and WQM keep their
   categorical refusals (no quad or helper model in the buffer-only ABI). A subroutine
   keeps the categorical refusal: its entry EXEC is the caller's, not `Exec0`.
2. **EXEC stays within the launch EXEC** in buffer-only programs
   (`textures::validate_live_lane_masks`). An EXEC write must be `Exec0`, zero, or a
   predicate bounded by them. `s_mov_b64 exec, -1`, `s_or_b64 exec, exec, -1` and
   `s_or_saveexec_b64 s, -1` refuse: the enabled dead lanes have no host invocation, and a
   later whole-wave test could see their values. (Image programs are unchanged; see
   "Open points".)
3. **`s_cselect_b64 d, a, b` under an EXEC-independent SCC** (both layers of
   `validate_masks`, image and buffer-only): host and guest select the same operand, so
   the result is one of two whole masks, exactly the join of an SCC branch over two copies,
   which the proof already admits. The result is the `CoverageSet` join of the operands;
   SCC is not written. SCC derived from EXEC still refuses.
4. **Call contract.** A buffer-only main program the proof admitted carries
   `Analyzed::buffer_exec_proved`; its callees then need
   `textures::coverage_callee_refusal`, as callees of image programs do. A violation keeps
   the caller's buffer-only reason. Programs without EXEC use are unchanged.

Every refusal keeps its old name: when the proof fails, the counted reason is the first
buffer-only EXEC reason, as before.

Uniform select: `s[a:a+1]` is {`Exec0`, 0}; both VCCZ branches compare `L != 0` (guest)
with `-1 != 0` (host) or 0 with 0. Per-lane if/else: `EXEC = P & Exec0`, the else
`Exec0 & !(P & Exec0)` and the restore `Exec0` are all bounded predicates or the launch
EXEC. Save/restore: the saved copy is `Exec0`.

## Diagnostic

When the proof refuses a buffer-only program, `Analyzed::exec_mask_refusal` now holds the
offending instruction under the counted reason, and the existing line reports it once per
code VA:

```text
shader EXEC mask refusal ctx=... stage=... code_va=... reason=skipped_graphics_exec_saveexec offending_dw=29 offending_opcode=s_nor_b64 rule="instruction is not an admitted use of EXEC-derived state" insn_words=[...]
```

The first-site line remains and points to it. A callee-contract refusal of a buffer-only
caller is reported the same way, at the callee.

## Not proven, stays refused

- **NOR/NAND/NOT of predicates** (`0x884fe7000`, 374 draws, if the pak candidate is the
  program). `!(P | Q)` has ones on dead and inactive lanes. It becomes exact again once
  ANDed with EXEC (the following `s_and_saveexec_b64`), but its own SCC, or a branch on it
  before the AND, sees the dead lanes. Admitting it needs a predicate fact "per-lane, not
  bounded" that refuses whole-wave tests and becomes bounded by an AND with `Exec0` or a
  bounded mask. op-pm5's `predicate_coverage = Const(u64::MAX)` is close, but the branch
  rule admits every predicate regardless of its bound. That needs its own review; not
  implemented here.
- **Per-lane reads of the selected mask in image programs**
  (`v_cndmask_b32 ..., s[a:a+1]` with {`Exec0`, 0}): the image predicate rule refuses
  them (helper lanes), so most ln26 `skipped_image_exec_mask` PSs now stop at
  `skipped_image_exec_coverage` instead. For buffer-only and VS programs the read is
  exact (no helpers), but the proof is byte-only and stage-independent. Also refused:
  `s_orn2_b64 vcc, vcc, exec` of the select (`!Exec0` is the dead-lane set) before an AND
  with EXEC.
- MBCNT, cross-lane reads, CMPX, WQM and loops keep their gates.

No new accepted gap is proposed.

## Open points

- Image programs still admit EXEC writes outside the launch EXEC (`s_or_b64 exec, exec,
  -1`, `s_mov_b64 exec, -1`: `Const(u64::MAX)`), and predicates computed under them reach
  whole-wave tests. For an image VS the enabled lanes have no host invocation, as here.
  Whether the image ABI's helper model makes this exact for image PSs was not examined.
  Candidate review item for op-pm5; not changed here.
- The NOR family needs the bounded/unbounded predicate split described above.

## Expected effect on LN

The pak audit (temporary test, removed) runs both main and this branch over the 15,360
programs that decode. No program admitted on main is refused here.

| Main reason (buffer-only) | Admitted now | Still refused |
| --- | ---: | --- |
| `skipped_graphics_exec_read` | 177 / 246 | 54 by name (mostly MBCNT), 15 now name a later gate (stores, CMPX) |
| `skipped_graphics_exec_saveexec` | 127 / 418 | 257 by name (NOR family), 34 later gate |
| `skipped_graphics_exec_write` | 0 / 339 | fragments of the scan: a restore without its save |
| image programs | 22 newly admitted | 106 move from `exec_mask` to `exec_coverage`, 8 to `graphics_loop` |

For ln26: the uniform-select VS (605 draws) and the per-lane if/else VS (32) match
candidates of which 30/37 and 14/20 are admitted; the others reach
`skipped_graphics_lane_or_write_slice`. The compositor PS (23) is a save/restore around a
uniform VCC branch. The NOR VS (374) stays refused by name with the new detail line. So
roughly 600 to 660 of the 1,034 buffer-only EXEC draws should pass the program gate;
translation and the remaining draw gates then decide execution. Image EXEC-mask refusals
mostly change name only. The next run's detail lines settle the per-VA picture.

## Tests

Authored words only; the gfx701 encodings were checked with Homebrew LLVM 23
`llvm-mc -mcpu=gfx701 -show-encoding` (its gfx7 disassembler is unavailable, so the
scan used the repository's `opgpu_gcn::disasm` in a scratch crate outside git).

- `draw.rs` unit tests: `buffer_exec_proof_admits_the_exact_vertex_shapes` (uniform
  select, per-lane if/else, EXECZ skip, save/restore);
  `buffer_exec_proof_keeps_unproved_shapes_refused_by_name` (`!EXEC` branch, SCC from EXEC
  selecting, user-data mask, ANDN2-saveexec of -1, `s_or_b64 exec, exec, -1`,
  `s_mov_b64 exec, -1`, CMPX, WQM, a subroutine). In
  `buffer_exec_refusals_distinguish_each_predicate_operation` the read is now
  `s_bcnt1_i32_b64 s10, exec`: the old `s_mov_b64 s[0:1], exec` is an admitted save.
- `draw_programs.rs`: `buffer_exec_refusal_names_the_unproved_instruction_and_proof_records_its_reason`
  (detail words, counted reason, once per VA; an admitted copy records
  `buffer_exec_proved`).
- `textures.rs`: `coverage_cselect_joins_whole_masks_under_independent_scc`,
  `live_lane_masks_keep_exec_within_the_launch_exec`.
- `tests/draws.rs`: `buffer_exec_vertex_shapes_are_admitted_and_validate` (program gate,
  native and spill SPIR-V through `spirv-val`, and gcn::interp results with the partial
  wave EXEC = 0b111 for seven cases); `buffer_exec_unproved_vertex_shapes_keep_their_names`
  (pixels and EOP preserved); `buffer_exec_vertex_callee_contract` (a fetch shader writing
  `v_cmp` into VCC refuses a VS that saves/restores EXEC, by `skipped_graphics_exec_read`;
  the clean fetch shader, and the same fetch shader under a VS without EXEC use, compile).
- GPU differential (ignored, MoltenVK on this Mac, passed):
  `buffer_exec_vertex_shapes_match_the_interpreter_on_the_gpu`. Each of the seven cases
  renders byte-identical pixels to the plain fixture whose vertex buffer holds the
  positions gcn::interp computed for the partial wave (uniform select taken and not,
  per-lane if/else, EXECZ skip with some and with no lanes, save/restore both ways).
  The ignored EXEC-related GPU tests (kill, SCC guard, alpha test and LN if/else, branch
  exports, image offset fetch, scalar loads after a kill) also pass.

Suites, `RUSTFLAGS='-C link-arg=-fuse-ld=lld' RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld'
CC=/usr/bin/false CXX=/usr/bin/false CARGO_TARGET_DIR=/private/tmp/op-s37/execr-target
cargo test --lib --tests`:

- `graphics/runtime`: 1,000 passed, 288 ignored, 1 failed:
  `vhost::tests::profile_sync_logs_rejections_once`, which also fails on untouched main
  `a3882a95` (and in the op-pm5 note). `tests/draws.rs`: 164 passed, 204 ignored.
- `graphics/gcn-spirv` (unchanged code): every suite passes except
  `tests/images.rs::point_sampling_emits_only_the_admitted_conversion_and_no_lerp`,
  which fails the same way on untouched main.

Celeste: the r25 (8 frames, 14 programs) and r26 (12 frames, 12 programs) captures on
`/Volumes/Dane`, with the method of `S35-LN14-SMALL-HANDOFF.md` (the anisotropic-route
audit adapted to also record `validate_program` for every main program and callee). A
detached main worktree produced the baseline. All 150 artifacts (production and native
SPIR-V, specialization keys, planner routes, admission records, state admission) are
byte-identical before and after; every program stays admitted. The temporary test
modules were removed; evidence is outside git under `/private/tmp/op-s37/`
(`execr-celeste-main`, `execr-celeste-after`, `ln26/pak-audit*.txt`).

rustfmt reports nothing in the changed code (the remaining reports in `draw.rs`,
`shader.rs` and `tests/draws.rs` exist on main); `git diff --check` passes.
