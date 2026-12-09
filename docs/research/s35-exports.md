# S35: kill exits on the last MRT and VS parameters after a selection (op-1y2.22)

Little Nightmares run ln28 had two export refusal families that earlier refusals had hidden:

- 293 draws refused at shader compile with "partial export" (5 distinct pixel shaders);
- 930 draws refused with `skipped_conditional_parameter_exports` over 14 minutes (one VS logged,
  0x8a8958000, in the 6-target GBuffer pass).

This note gives the GCN pattern behind each family, the hardware semantics, the translation that
admits it, and what still refuses.

## Evidence

The ln28 logs carry no shader bytes: the IB captures hold PM4 only, and every `draw-frame.opgpdump`
on the board is a compositor (ctx 2) frame. The shaders were taken instead from the title's own
data on the board: the UE4 paks of the owner's CUSA05952 dump (version 3, uncompressed and not
encrypted). The global shader cache and all material packages (`M_`, `MAT_`, `Mat_`, `MF_`,
`MI_`) of both paks were scanned for PS4 shader binaries. Each binary starts with
`s_mov_b32 vcc_hi, N`, and its `OrbShdr` info block sits at code + (N + 1) * 2 dwords. This is the
same rule as shadPS4's `SearchBinaryInfo`. The scan found 71,556 programs: 40,056 PS, 24,821 VS
and 6,081 ES. They were decoded with `opgpu-gcn` (`cfg::Program`, `disasm`). The scan tool and its
output are private and stay outside the repository. No shader bytes are in tracked files.

The five refusals match by dword offset, by number of colour slots, and by target:

| ln28 PS | draw state | refused at | matching pak programs |
|---|---|---|---|
| 0x8853e6000 | 1 target, `COL_FORMAT` 0x44 | dword 110 | global PS, 113 dwords: `110: exp mrt1 off x4 compr done vm` |
| 0x884f5b000 | GS copy, 2 targets, 0x44 | dword 360 | 19 material PS, 363 dwords: `360: exp mrt1 … en=0` |
| 0x8a894e000 | GS copy, 2 targets, 0x44 | dword 518 | 19 material PS, 521 dwords: `518: exp mrt1 … en=0` |
| 0x8a894c000 | GS copy, 2 targets, 0x44 | dword 565 | 2 material PS, 568 dwords: `565: exp mrt1 … en=0` |
| 0x884f63000 | GBuffer, 6 targets, 0x444444 | dword 388 | 3 material PS, 391 dwords: `388: exp mrt5 … en=0` |

## Family 1: "partial export", the PS kill exit

**Pattern.** Every PS with a kill that the PS4 compiler produced (3,985 in the paks) ends with
this block:

```
    s_mov_b64 s[20:21], exec                 ; live mask
    ...
    v_cmp_lt_f32 vcc, v4, v2                 ; clip/alpha test
    s_and_b64 vcc, vcc, exec
    s_andn2_b64 s[20:21], s[20:21], vcc      ; drop killed lanes
    s_cbranch_scc0 KILL                      ; no lane left
    ...
    s_mov_b64 exec, s[20:21]
    exp mrt1 v2, v2, v2, v2 compr vm         ; data exports in reverse slot order
    exp mrt0 v1, v1, v0, v0 compr done
    s_endpgm
KILL:
    s_mov_b64 exec, 0
    exp mrtK off, off, off, off compr done vm
    s_endpgm
```

K is the highest formatted slot. That is the first export of the live path: mrt0 in
single-slot shaders (already admitted), mrt1, mrt2 or mrt3 in two- to four-slot shaders, and mrt5
in the UE4 GBuffer. All 3,985 zero-enable MRT exports in the paks have exactly this block, with a
literal `exec, 0`. Compressed exports in the paks have EN 0 or 15 only, apart from three global
shaders with `compr en=3` (not seen in ln28).

**Hardware.** GCN3 ISA, Table 11.1 (EXP fields) and §11.2.1:

- `EN` with `COMPR=1` is a half-dword enable (valid 0x0, 0x3, 0xC, 0xF). "EN can be zero (used
  when exporting only valid mask to NULL target)." EN=0 exports no VSRC.
- "The EXEC mask is applied to all exports… Results from multiple exports are accumulated in the
  output buffer."
- With VM set, the EXEC mask is the pixel valid mask, and the final VM export's mask is used.
- DONE marks the last export.

So `s_mov_b64 exec, 0; exp mrtK off… done vm` sends no data and sets the valid mask to zero: the
wave's pixels are discarded. LLVM emits the same exit for a PS early termination
(`SILateBranchLowering.cpp`, `generateEndPgm`): EXEC is cleared, then `EXP_DONE` with vm=1,
compr=0, en=0 is sent to NULL or, without a NULL target, to MRT0 or MRTZ, then `s_endpgm`. Which
MRT carries the zero-enable completion makes no difference to the data, because no component is
enabled.

**Change.** `GraphicsAbi::export` (`graphics/runtime/src/shader.rs`) already lowered NULL and
zero-enable mrt0 exports as completions: no colour store, and VM narrows the final valid mask.
The new `completion_target` extends this to a zero-enable export to any MRT that names a formatted
compacted slot of an MRT shader (`mrt_slot`). A zero-enable export past the formatted slots, or to
mrtK>0 of a single-slot shader, keeps the "export target" refusal. Static admission and the
run-time export counters already ignore EN=0 exports (`draw_programs.rs`, `ExportChecks`). A live
lane that reaches `s_endpgm` without its data exports still faults with `MissingExport`. The
gcn-spirv I/O already reads no VGPRs for EN=0 (`io.rs`).

## Family 2: `skipped_conditional_parameter_exports`, VS parameters after a selection

**Pattern.** The draw gate refused any VS with a conditional branch when the PS reads parameters.
UE4 vertex shaders on the PS4 compiler branch often. 6,054 VS in the paks have both branches and
parameter exports. In every one of them:

- all `exp pos/param` instructions are in a single block;
- that block is the program's only `s_endpgm` block;
- the block is not on a cycle.

The branches are whole-wave `s_cbranch_vccz/scc0` selections, or `s_and_saveexec` /
`s_cbranch_execz` skips with EXEC restored before the exports:

| VS shape (paks) | count | reaches this gate |
|---|---|---|
| uniform `vccz`/`scc0` only, image-free, no EXEC write | 2,433 | yes: EXEC is the launch mask at the exports |
| image VS with `s_and_saveexec`/`v_cmpx` and `execz` skips | about 2,000 | if `textures::validate_masks` admits the EXEC writes |
| image-free with `s_and_saveexec` | about 1,400 | no: `skipped_graphics_exec_saveexec` first |
| back edges | 41 | no: `skipped_graphics_loop` first |

**Hardware.** A VS parameter export writes the parameter cache for the lanes with EXEC set.
A lane whose parameter is never written leaves the PS reading undefined data. An export that runs
once on every path, with its lane in EXEC, is exactly one write per vertex.

**Change.**

- `shader_exports::parameter_exports_once` admits a VS with branches when the block of every
  parameter export runs once on every entry-to-`s_endpgm` path: it dominates every exit and lies on
  no cycle. This is the same proof as the existing single-export fast path, now factored into
  `once_on_every_path`. `draw_programs::Analyzed` caches the result per program
  (`parameters_once`), and `draw.rs` refuses only when it is false. A parameter export inside a
  selection arm, after an alternative exit, or on a cycle keeps
  `skipped_conditional_parameter_exports`. The static count must still be exactly one
  (`skipped_parameter_export_sequence`), and partial parameter exports still refuse.
- `ExportChecks` records whether the program or a callee writes EXEC. If so, a VS sets
  `parameter_lanes`, and each parameter export records `MissingExport` with target `param<n>`
  (fault value 32 + n, `shader_fault::fault_message`) for a lane that is out of EXEC at the
  export. The draw then fails by name instead of the PS reading a parameter that was never written.
  Programs that never write EXEC, including all image-free ones and all of Celeste's VS, emit no
  new code.

## Tests

`graphics/runtime/src/shader_exports_tests.rs`, CPU SPIR-V evaluator. Instruction words are from
LLVM `llvm-mc -mcpu=gfx701 -show-encoding`.

- `mrt_kill_exit_completes_on_the_last_formatted_slot`:
  - the kill exit to mrt1 of a two-slot shader runs. The taken path kills the pixel and the live
    path keeps it, with no fault;
  - the compressed two-slot (0x44) and six-slot (0x444444, mrt5) forms compile;
  - a zero-enable mrt2 in a two-slot shader still refuses "export target" at its own dword.
- `vs_parameter_exports_out_of_exec_fault_by_name`: a VS that clears EXEC before `exp param0`
  faults `MissingExport … target=param0`. Restoring EXEC before the export clears the fault.
- `parameter_exports_once_admits_only_a_common_tail`:
  - admitted: a common tail after a whole-wave selection, and after an `s_and_saveexec` / `execz`
    skip;
  - not admitted: an export in an arm, on a cycle, or before one of two exits.

`graphics/runtime/tests/draws.rs`, on the rectangle fixture:

- `parameter_exports_after_a_selection_compile_and_an_arm_export_refuses` (CPU): the
  common-tail VS passes the program gate and compiles. The arm-export VS is refused by name, and
  pixels and EOP are preserved.
- `parameter_exports_after_a_selection_render_like_the_straight_line_vs` (ignored, Vulkan;
  passed on MoltenVK): the common-tail draw renders the same pixels as the straight-line VS. With
  the old rule it is refused, and the test fails.

## Celeste

The r25 (8 captures) and r26 (12 captures) replays were compiled on main 19522353 and on this
branch with the private capture hook used by the exec-reads work, which was removed afterwards. The
26 SPIR-V modules, 26 native modules, their compilation keys and the 20 admission records are
byte-identical: 150 files, SHA-256 manifests identical. All Celeste VS are branch-free and
EXEC-free, so neither new rule applies to them. The new analysis runs once per cached program
(`Analyzed`, `Prepared`), not per frame.

## Still refused

- A parameter export that does not run once on every path (`skipped_conditional_parameter_exports`).
- Image-free VS that write EXEC (`skipped_graphics_exec_saveexec`, about 1,400 in the paks) and
  VS with loops (`skipped_graphics_loop`).
- A zero-enable export to an unformatted slot, or to mrtK>0 of a single-slot shader ("export
  target").
- Partial data exports: compressed `en=3/0xC`, or a 32-bit export that misses a component its
  format carries ("partial export"). Three global shaders use `compr en=3` on mrt0. ln28 has none.
- Newly admitted VS may still meet the compile-time VCC uniformity refusal (decision O-3, 511
  shader refusals in ln28) or other later gates. The next run will show the next blocker.
