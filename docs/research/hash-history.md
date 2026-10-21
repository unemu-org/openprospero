# Hash map after the history cleanup (2026-10-18)

Owner decision: each task is one commit on `main`. 119 `main` commits were squashed into 36, one per
task (spike, port, hardening, document change). The files at the end of the history are identical;
checked by comparing the trees of the old and the new `HEAD`.

- The old history stays locally under the tag `archive/pre-squash`, and a full copy of all refs is in
  a `git bundle` package held by the owner.
- Branches `spike/s02`, `spike/s05` and `spike/s12` were moved to new commits with identical trees.
- References in `docs/` to commits whose tree has an exact equivalent were replaced with the new
  hashes. References to intermediate commits (e.g. "line numbers from branch @ X" in review logs) were
  kept with the old hash, because the new commit of the group already has a later state of the files;
  the tag `archive/pre-squash` resolves them.
- Notes in beads kept the old hashes; this table translates them.

"Exact" = the file tree of the old commit is the same as the new one.

| Old | New | Exact | Subject of the old commit |
|---|---|---|---|
| `788b6c6` | `ea9335a` | no | bd init: initialize beads issue tracking |
| `8735772` | `ea9335a` | no | docs: add architecture chapters and risk map; move spikes to beads |
| `2a7853c` | `377af27` | no | S08: cross-build stable/15 OPENPROSPERO from macOS and boot in QEMU TCG |
| `4a45ed4` | `377af27` | no | docs: record S08 results in kernel and build chapters |
| `f10a374` | `558a6b9` | no | S17: Orbis personality prototype with a generated systrace provider |
| `595a02e` | `558a6b9` | no | docs: record S17 results; register hooks outside sys/compat |
| `106fa85` | `eb6502a` | no | F3: kernel lab with an Orbis skeleton, imgact_sce stub, mdbg 601 and test runner |
| `142be2d` | `eb6502a` | no | docs: record F3 results in kernel, diagnostics, contracts and test chapters |
| `866b5aa` | `2f5036d` | no | S04: in-kernel dynlib prototype, libkernel split from disassembly, console experiments |
| `c3b4f3b` | `2f5036d` | no | docs: record S04 results; in-kernel dynlib confirmed |
| `cc496bd` | `f58ebdc` | no | S07: 16 KiB page semantics in the personality, no vm change |
| `201a265` | `f58ebdc` | no | docs: record S07 results; 16 KiB pages need no vm hook |
| `5e8bf7d` | `9f2e980` | no | S11: GPU protocol draft 0, dump format, opgpu-replay converter and decode replay |
| `8ee604e` | `9f2e980` | no | S11/F4: opgpu-replay drives unemups4's PM4 executor and Vulkan backend on MoltenVK |
| `b362c85` | `9f2e980` | no | docs: record S11 results in the graphics chapter |
| `313dad9` | `ce309a0` | no | S09: vhost-user on macOS with a minimal own backend |
| `811cde5` | `ce309a0` | no | docs: record S09 results; vhost-user works on macOS with own QEMU build |
| `eff9d48` | `cc1d5ec` | no | S19: SSE4a, XSAVEC and misalignsse in TCG against Sony code |
| `7d3b319` | `cc1d5ec` | no | docs: record S19 results; TCG is trustworthy except MXCSR.MM |
| `9e93b90` | `a6d7852` | no | S16: authinfo in the dumps and where Sony code reads it |
| `447f4c7` | `a6d7852` | no | docs: record S16 results on process identity |
| `ac0d21c` | `5d0bc39` | no | chore: stop tracking Python bytecode |
| `beb008f` | `ec937df` | no | tools/qemu: macOS vhost-user QEMU build recipe and upstream kick fix |
| `c82f0a5` | `ec937df` | no | opgpu: virtio ID 6, opgpu(4) ping driver and the back end's --opgpu mode |
| `e57ab6e` | `ec937df` | no | docs: record opgpu ping results; virtio type 6 for the GPU device |
| `f78d2f2` | `417210a` | no | S20: module map for ustack() of Sony processes |
| `499c479` | `417210a` | no | docs: record S20 results on userspace tracing of Sony processes |
| `eee0930` | `2c7f45d` | no | opgpu-vhost: robustness, SEG_MAX and BAR 4 shared memory (op-5ry.34) |
| `2e8227b` | `2c7f45d` | no | docs: record opgpu-vhost robustness results in the graphics chapter |
| `20ccd40` | `fa6f91a` | no | docs: accept ADR-008 with review on port and the macOS QEMU build |
| `34fb05d` | `fa6f91a` | no | docs: CLAUDE.md git rules match the branch-per-task workflow |
| `b66c8cf` | `5bdac30` | no | graphics/tiling: GFX7 surface tiling ported from unemups4 (op-bmr.7) |
| `f918a89` | `5bdac30` | no | graphics/tiling: refuse a missing macro row; no silent pipe fallback |
| `5dfa963` | `5bdac30` | no | docs: note the ported tiling crate in the graphics chapter |
| `4791f2f` | `4756668` | no | graphics/pm4: port the PM4 decoder and shadow registers from unemups4 |
| `111506d` | `4756668` | no | graphics/pm4: ignore capture tests without data; no silent window fallback |
| `afc5fb5` | `4756668` | no | docs: note the ported PM4 decoder and GNM ring differences |
| `81bb471` | `d3459f1` | no | graphics/drawstate: derive GFX7 draw state from the PM4 shadow registers |
| `efa2efb` | `d3459f1` | no | graphics/drawstate: carry the Mesa gfx7.json MIT notice in generated files |
| `ae91852` | `d3459f1` | no | docs: note the ported draw-state crate in the graphics chapter |
| `b2a1396` | `9cafef5` | no | graphics/surface: resolve CB/DB/T# to VA ranges and per-level layouts |
| `2bad2b5` | `9cafef5` | no | graphics/surface: factor the capture report's alias map into a struct |
| `3c541b4` | `9cafef5` | no | docs: note the ported surface crate in the graphics chapter |
| `494cbd6` | `7fdd8c6` | no | graphics/gcn: port the GCN (GFX7) instruction decoder and disassembler |
| `005ae5c` | `7fdd8c6` | no | docs: note the ported GCN decoder in the graphics chapter |
| `3708d3d` | `08a57eb` | no | graphics/gcn: port GCN control-flow analysis (cfg module) |
| `5360cdc` | `08a57eb` | no | docs: GCN control flow in the graphics chapter; interpreter walks the CFG |
| `004904f` | `df10921` | no | docs: the PS4 is the source of truth for GCN instruction semantics |
| `a87b993` | `df10921` | no | docs: mark code quality states; spike prototypes are hardened in place |
| `5baa58e` | `020b36a` | no | graphics/gcn: GCN wave interpreter on the CFG (interp module) |
| `b734ac0` | `020b36a` | no | docs: note the ported GCN interpreter in the graphics chapter |
| `8183042` | `6c4bf29` | no | spike(s01): GPU device and VideoOut ioctls on PS4 11.00 |
| `826178a` | `6c4bf29` | no | docs: record S01 results; gc decodes only IB packets, add the dce driver |
| `2cf838b` | `b2c1425` | no | spike(s03): equeue on kqueue, Sony filters from sys/compat |
| `b53e202` | `b2c1425` | no | docs: record S03 results; equeue is kqueue plus named objects |
| `ef1ab3f` | `b2c1425` | no | docs: fix a typo in chapter 06 |
| `3bbdd48` | `4ba72af` | no | docs: correct ioctl direction bits in the S01 research note |
| `c138618` | `4ba72af` | no | docs: record S02 results; spike code stays on its branch from now on |
| `abb0f6a` | `27d2eb0` | no | spike(s06): classify every Orbis syscall number against FreeBSD |
| `75b615c` | `27d2eb0` | no | docs: record S06 syscall classification in chapters 03 and 06 |
| `eca145e` | `4bbcec4` | no | docs: record S05 libkernel start-up results in chapters 03, 04 and 15 |
| `5647f99` | `3bbc86f` | no | docs: record S12 PS5 module format results in chapters 04, 14 and 15 |
| `9500cab` | `7c24715` | no | sce: reference-count the per-process table; fix a use-after-free in dynlib_maps |
| `c136862` | `7c24715` | no | sce_event: reject idents the filter folding cannot keep apart; bound HR timers |
| `eb53510` | `7c24715` | no | imgact_sce: refuse unload while Sony processes exist; free the table on exec errors |
| `bc96b2f` | `7c24715` | no | sce_vm: hw.pagesize with a buffer and no length fails ENOMEM, as userland_sysctl |
| `671e0fa` | `7c24715` | no | orbis: point syscalls.conf at tools/build/sysent.sh |
| `7df2f51` | `7c24715` | no | tests/orbis: checks for the personality hardening |
| `29941d4` | `7c24715` | no | docs: findings log of the personality hardening (op-5xv.6) |
| `a78cf34` | `7c24715` | no | docs: record the personality hardening and the sce_event ADR-011 decision |
| `a11dcab` | `73da18d` | no | opgpu-vhost: refuse guest ranges that wrap around 2^64 |
| `53c047d` | `73da18d` | no | opgpu-vhost: validate the queue size; refuse indirect descriptors |
| `6949f44` | `73da18d` | no | opgpu-vhost: bounds-check front-end messages; no silent ring aliasing |
| `1794a74` | `73da18d` | no | opgpu-vhost: virtio-blk offsets and byte counts cannot overflow |
| `c9ad51d` | `73da18d` | no | graphics/protocol: SPEC v1 |
| `25ac531` | `73da18d` | no | opgpu-vhost: SPEC v1 parsing, validation and deduplication; stub handlers |
| `daa46a4` | `73da18d` | no | opgpu(4): safe detach, bounded timeout, SPEC v1 dead transport and header |
| `465c2cc` | `73da18d` | no | tests/vhost: harden scenario with PASS/FAIL checks (op-bmr.25) |
| `14fd7c6` | `73da18d` | no | tests/vhost: run_ping parses the timeouts and stale fields |
| `e1a1bce` | `73da18d` | no | docs/research: opgpu transport hardening findings (op-bmr.25) |
| `a6ff155` | `73da18d` | no | opgpu-vhost: close received fds when a message breaks off |
| `0dcdd20` | `73da18d` | no | opgpu-vhost: virtio-blk checks the direction of every buffer |
| `bcb6627` | `73da18d` | no | opgpu-vhost: refuse unaligned ring addresses |
| `9ce079b` | `73da18d` | no | opgpu-vhost: SUM reads any alignment; bad transport checks get ERROR |
| `866f10c` | `73da18d` | no | opgpu-vhost: a seq far ahead cannot poison the dedup window |
| `1ceb023` | `73da18d` | no | opgpu-vhost: SUBMIT names queue 0; SPEC states the QUEUE_MAP ring_log2 range |
| `47e9c4d` | `73da18d` | no | opgpu(4): detach stops a run; a timed-out ram_bench buffer is never freed |
| `e2f0826` | `73da18d` | no | opgpu-vhost: deterministic fd test; is_multiple_of for the ring checks |
| `43bc8e1` | `73da18d` | no | docs/research: second review of the opgpu hardening (S1-S13) |
| `e985beb` | `73da18d` | no | docs: record the opgpu transport hardening and protocol v1 in chapter 09 |
| `f1b60ba` | `cedeef8` | no | sce: one lock order for the dynlib table; dynlib_maps never sleeps on it |
| `a6e3caf` | `cedeef8` | no | sce_dynlib: drop sce_libref's is_module argument |
| `1b1cec1` | `cedeef8` | no | sce_dynlib: check every program header of a Sony image |
| `64b3565` | `cedeef8` | no | sce_dynlib: relocations only into writable segments; a failed 594 leaves nothing |
| `62b1502` | `cedeef8` | no | sce_dynlib: the last 595 retires the handle |
| `46d1a8b` | `cedeef8` | no | sce_dynlib: 594 maps only regular files from exec-allowed mounts |
| `6237df5` | `cedeef8` | no | docs/research: findings log of the sce_dynlib hardening (op-s98.7) |
| `6c80d7c` | `cedeef8` | no | sce_dynlib: second review fixes for hostile images and failed loads |
| `7d12d23` | `cedeef8` | no | docs/research: second review of the sce_dynlib hardening |
| `e634978` | `cedeef8` | no | docs: record the sce_dynlib hardening in chapter 04 and the quality table |
| `f50daee` | `3853c5d` | no | docs/research: design of the GCN to SPIR-V recompiler port and wave64 on MoltenVK |
| `ff9123c` | `3853c5d` | no | docs: record the wave64 limit of the M5 GPU host in chapters 09 and 15 |
| `bdaef78` | `3853c5d` | no | docs: buffers are addressed by VA in recompiled shaders (owner decision) |
| `be1a837` | `04b1293` | no | drawstate: decode COMPUTE_PGM_RSRC1/2, COMPUTE_NUM_THREAD_* and VGT_PRIMITIVEID_EN |
| `f7b82f9` | `04b1293` | no | drawstate: decode the registers a wave starts with (launch) |
| `e5ba2f1` | `04b1293` | no | drawstate: list USER_SGPR above 16 as Missing::UserData instead of clamping |
| `98aae3b` | `04b1293` | no | drawstate: refuse the GS copy shader in DrawState::launch (CopyShader) |
| `95ddece` | `04b1293` | no | drawstate: refuse OC_LDS_EN on the VS stage (OffchipLds) |
| `0b27f4e` | `04b1293` | no | drawstate: refuse SPI_PS_INPUT_ENA/ADDR bits above the 16 groups (PsInputReserved) |
| `0fee4b3` | `04b1293` | no | drawstate: report VS v2 as ambiguous when VGT_PRIMITIVEID_EN was never written |
| `41ebb41` | `04b1293` | no | drawstate oracle: tag-keyed register search, LLVM's stated enables and allocation, PS scratch |
| `91d7f47` | `04b1293` | no | drawstate tests: check the whole LLVM launch, threads, allocation and outside count |
| `44d7abe` | `04b1293` | no | drawstate: cite the source of PsUnwritten and mark the unverified launch orders ASSUMED |
| `323681f` | `04b1293` | no | docs/research: log the coordinator's review of port 8-0 and the new counts |
| `01a3f64` | `04b1293` | no | docs: record the launch-register decoder (port 8-0) in chapter 09 |
| `bc04192` | `7e2c597` | no | CLAUDE.md: the GPU port has its own epic outside the milestone gates |
| `ec355dc` | `7e2c597` | no | CLAUDE.md: task branches land on main as one squashed commit |
| `74d7763` | `428363e` | no | graphics/gcn-spirv: port piece 8a, SALU, exports and interpolation (op-bmr.33) |
| `2e6f766` | `428363e` | no | docs: record the host float behaviour and the Metal compiler limit from port 8a |
| `d99c9bb` | `ca4d8c1` | no | spike(s02): direct and flexible memory from sys/compat |
| `2e50871` | `78e4ee7` | no | spike(s05): exec the real libkernel in the VM (prototype) |
| `78cf331` | `e2a85df` | no | spike(s05): wire the start-up syscalls libkernel reaches first (prototype) |
| `8cc2b4b` | `f16ccdb` | no | spike(s05): stubs for 557/558/588, MAP_SYSTEM dropped, FAT-drive iteration (prototype) |
| `bb38176` | `2826c17` | no | spike(s05): real libkernel 11.00 reaches main in the VM; research note |
| `da1c990` | `953a0db` | no | spike(s12): PS5 7.00 module format against PS4 11.00 |
| `64ebe91` | `d78aa0e` | no | spike(s12): survey and NID-check tooling (branch only) |
