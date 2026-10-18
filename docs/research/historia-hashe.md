# Mapa hashy po porządkowaniu historii (2026-10-18)

Decyzja właściciela: każde zadanie to jeden commit na `main`. 119 commitów `main` zgnieciono do 36,
po jednym na zadanie (spike, port, utwardzenie, zmiana dokumentów). Pliki na końcu historii są
identyczne; sprawdzone porównaniem drzew starego i nowego `HEAD`.

- Stara historia zostaje lokalnie pod tagiem `archive/pre-squash`, a pełna kopia wszystkich refów jest
  w pakiecie `git bundle` u właściciela.
- Gałęzie `spike/s02`, `spike/s05` i `spike/s12` przepięto na nowe commity o identycznych drzewach.
- Odwołania w `docs/` do commitów, których drzewo ma dokładny odpowiednik, podmieniono na nowe hashe.
  Odwołania do commitów pośrednich (np. „numery linii z gałęzi @ X” w logach review) zostały ze
  starym hashem, bo nowy commit grupy ma już późniejszy stan plików; rozwiązuje je tag
  `archive/pre-squash`.
- Notatki w beads zostały ze starymi hashami; ta tabela je tłumaczy.

„Dokładny” = drzewo plików starego commitu jest takie samo jak nowego.

| Stary | Nowy | Dokładny | Temat starego commitu |
|---|---|---|---|
| `788b6c6` | `ea9335a` | nie | bd init: initialize beads issue tracking |
| `8735772` | `ea9335a` | nie | docs: add architecture chapters and risk map; move spikes to beads |
| `2a7853c` | `377af27` | nie | S08: cross-build stable/15 OPENPROSPERO from macOS and boot in QEMU TCG |
| `4a45ed4` | `377af27` | nie | docs: record S08 results in kernel and build chapters |
| `f10a374` | `558a6b9` | nie | S17: Orbis personality prototype with a generated systrace provider |
| `595a02e` | `558a6b9` | nie | docs: record S17 results; register hooks outside sys/compat |
| `106fa85` | `eb6502a` | nie | F3: kernel lab with an Orbis skeleton, imgact_sce stub, mdbg 601 and test runner |
| `142be2d` | `eb6502a` | nie | docs: record F3 results in kernel, diagnostics, contracts and test chapters |
| `866b5aa` | `2f5036d` | nie | S04: in-kernel dynlib prototype, libkernel split from disassembly, console experiments |
| `c3b4f3b` | `2f5036d` | nie | docs: record S04 results; in-kernel dynlib confirmed |
| `cc496bd` | `f58ebdc` | nie | S07: 16 KiB page semantics in the personality, no vm change |
| `201a265` | `f58ebdc` | nie | docs: record S07 results; 16 KiB pages need no vm hook |
| `5e8bf7d` | `9f2e980` | nie | S11: GPU protocol draft 0, dump format, opgpu-replay converter and decode replay |
| `8ee604e` | `9f2e980` | nie | S11/F4: opgpu-replay drives unemups4's PM4 executor and Vulkan backend on MoltenVK |
| `b362c85` | `9f2e980` | nie | docs: record S11 results in the graphics chapter |
| `313dad9` | `ce309a0` | nie | S09: vhost-user on macOS with a minimal own backend |
| `811cde5` | `ce309a0` | nie | docs: record S09 results; vhost-user works on macOS with own QEMU build |
| `eff9d48` | `cc1d5ec` | nie | S19: SSE4a, XSAVEC and misalignsse in TCG against Sony code |
| `7d3b319` | `cc1d5ec` | nie | docs: record S19 results; TCG is trustworthy except MXCSR.MM |
| `9e93b90` | `a6d7852` | nie | S16: authinfo in the dumps and where Sony code reads it |
| `447f4c7` | `a6d7852` | nie | docs: record S16 results on process identity |
| `ac0d21c` | `5d0bc39` | nie | chore: stop tracking Python bytecode |
| `beb008f` | `ec937df` | nie | tools/qemu: macOS vhost-user QEMU build recipe and upstream kick fix |
| `c82f0a5` | `ec937df` | nie | opgpu: virtio ID 6, opgpu(4) ping driver and the back end's --opgpu mode |
| `e57ab6e` | `ec937df` | nie | docs: record opgpu ping results; virtio type 6 for the GPU device |
| `f78d2f2` | `417210a` | nie | S20: module map for ustack() of Sony processes |
| `499c479` | `417210a` | nie | docs: record S20 results on userspace tracing of Sony processes |
| `eee0930` | `2c7f45d` | nie | opgpu-vhost: robustness, SEG_MAX and BAR 4 shared memory (op-5ry.34) |
| `2e8227b` | `2c7f45d` | nie | docs: record opgpu-vhost robustness results in the graphics chapter |
| `20ccd40` | `fa6f91a` | nie | docs: accept ADR-008 with review on port and the macOS QEMU build |
| `34fb05d` | `fa6f91a` | nie | docs: CLAUDE.md git rules match the branch-per-task workflow |
| `b66c8cf` | `5bdac30` | nie | graphics/tiling: GFX7 surface tiling ported from unemups4 (op-bmr.7) |
| `f918a89` | `5bdac30` | nie | graphics/tiling: refuse a missing macro row; no silent pipe fallback |
| `5dfa963` | `5bdac30` | nie | docs: note the ported tiling crate in the graphics chapter |
| `4791f2f` | `4756668` | nie | graphics/pm4: port the PM4 decoder and shadow registers from unemups4 |
| `111506d` | `4756668` | nie | graphics/pm4: ignore capture tests without data; no silent window fallback |
| `afc5fb5` | `4756668` | nie | docs: note the ported PM4 decoder and GNM ring differences |
| `81bb471` | `d3459f1` | nie | graphics/drawstate: derive GFX7 draw state from the PM4 shadow registers |
| `efa2efb` | `d3459f1` | nie | graphics/drawstate: carry the Mesa gfx7.json MIT notice in generated files |
| `ae91852` | `d3459f1` | nie | docs: note the ported draw-state crate in the graphics chapter |
| `b2a1396` | `9cafef5` | nie | graphics/surface: resolve CB/DB/T# to VA ranges and per-level layouts |
| `2bad2b5` | `9cafef5` | nie | graphics/surface: factor the capture report's alias map into a struct |
| `3c541b4` | `9cafef5` | nie | docs: note the ported surface crate in the graphics chapter |
| `494cbd6` | `7fdd8c6` | nie | graphics/gcn: port the GCN (GFX7) instruction decoder and disassembler |
| `005ae5c` | `7fdd8c6` | nie | docs: note the ported GCN decoder in the graphics chapter |
| `3708d3d` | `08a57eb` | nie | graphics/gcn: port GCN control-flow analysis (cfg module) |
| `5360cdc` | `08a57eb` | nie | docs: GCN control flow in the graphics chapter; interpreter walks the CFG |
| `004904f` | `df10921` | nie | docs: the PS4 is the source of truth for GCN instruction semantics |
| `a87b993` | `df10921` | nie | docs: mark code quality states; spike prototypes are hardened in place |
| `5baa58e` | `020b36a` | nie | graphics/gcn: GCN wave interpreter on the CFG (interp module) |
| `b734ac0` | `020b36a` | nie | docs: note the ported GCN interpreter in the graphics chapter |
| `8183042` | `6c4bf29` | nie | spike(s01): GPU device and VideoOut ioctls on PS4 11.00 |
| `826178a` | `6c4bf29` | nie | docs: record S01 results; gc decodes only IB packets, add the dce driver |
| `2cf838b` | `b2c1425` | nie | spike(s03): equeue on kqueue, Sony filters from sys/compat |
| `b53e202` | `b2c1425` | nie | docs: record S03 results; equeue is kqueue plus named objects |
| `ef1ab3f` | `b2c1425` | nie | docs: fix a typo in chapter 06 |
| `3bbdd48` | `4ba72af` | nie | docs: correct ioctl direction bits in the S01 research note |
| `c138618` | `4ba72af` | nie | docs: record S02 results; spike code stays on its branch from now on |
| `abb0f6a` | `27d2eb0` | nie | spike(s06): classify every Orbis syscall number against FreeBSD |
| `75b615c` | `27d2eb0` | nie | docs: record S06 syscall classification in chapters 03 and 06 |
| `eca145e` | `4bbcec4` | nie | docs: record S05 libkernel start-up results in chapters 03, 04 and 15 |
| `5647f99` | `3bbc86f` | nie | docs: record S12 PS5 module format results in chapters 04, 14 and 15 |
| `9500cab` | `7c24715` | nie | sce: reference-count the per-process table; fix a use-after-free in dynlib_maps |
| `c136862` | `7c24715` | nie | sce_event: reject idents the filter folding cannot keep apart; bound HR timers |
| `eb53510` | `7c24715` | nie | imgact_sce: refuse unload while Sony processes exist; free the table on exec errors |
| `bc96b2f` | `7c24715` | nie | sce_vm: hw.pagesize with a buffer and no length fails ENOMEM, as userland_sysctl |
| `671e0fa` | `7c24715` | nie | orbis: point syscalls.conf at tools/build/sysent.sh |
| `7df2f51` | `7c24715` | nie | tests/orbis: checks for the personality hardening |
| `29941d4` | `7c24715` | nie | docs: findings log of the personality hardening (op-5xv.6) |
| `a78cf34` | `7c24715` | nie | docs: record the personality hardening and the sce_event ADR-011 decision |
| `a11dcab` | `73da18d` | nie | opgpu-vhost: refuse guest ranges that wrap around 2^64 |
| `53c047d` | `73da18d` | nie | opgpu-vhost: validate the queue size; refuse indirect descriptors |
| `6949f44` | `73da18d` | nie | opgpu-vhost: bounds-check front-end messages; no silent ring aliasing |
| `1794a74` | `73da18d` | nie | opgpu-vhost: virtio-blk offsets and byte counts cannot overflow |
| `c9ad51d` | `73da18d` | nie | graphics/protocol: SPEC v1 |
| `25ac531` | `73da18d` | nie | opgpu-vhost: SPEC v1 parsing, validation and deduplication; stub handlers |
| `daa46a4` | `73da18d` | nie | opgpu(4): safe detach, bounded timeout, SPEC v1 dead transport and header |
| `465c2cc` | `73da18d` | nie | tests/vhost: harden scenario with PASS/FAIL checks (op-bmr.25) |
| `14fd7c6` | `73da18d` | nie | tests/vhost: run_ping parses the timeouts and stale fields |
| `e1a1bce` | `73da18d` | nie | docs/research: opgpu transport hardening findings (op-bmr.25) |
| `a6ff155` | `73da18d` | nie | opgpu-vhost: close received fds when a message breaks off |
| `0dcdd20` | `73da18d` | nie | opgpu-vhost: virtio-blk checks the direction of every buffer |
| `bcb6627` | `73da18d` | nie | opgpu-vhost: refuse unaligned ring addresses |
| `9ce079b` | `73da18d` | nie | opgpu-vhost: SUM reads any alignment; bad transport checks get ERROR |
| `866f10c` | `73da18d` | nie | opgpu-vhost: a seq far ahead cannot poison the dedup window |
| `1ceb023` | `73da18d` | nie | opgpu-vhost: SUBMIT names queue 0; SPEC states the QUEUE_MAP ring_log2 range |
| `47e9c4d` | `73da18d` | nie | opgpu(4): detach stops a run; a timed-out ram_bench buffer is never freed |
| `e2f0826` | `73da18d` | nie | opgpu-vhost: deterministic fd test; is_multiple_of for the ring checks |
| `43bc8e1` | `73da18d` | nie | docs/research: second review of the opgpu hardening (S1-S13) |
| `e985beb` | `73da18d` | nie | docs: record the opgpu transport hardening and protocol v1 in chapter 09 |
| `f1b60ba` | `cedeef8` | nie | sce: one lock order for the dynlib table; dynlib_maps never sleeps on it |
| `a6e3caf` | `cedeef8` | nie | sce_dynlib: drop sce_libref's is_module argument |
| `1b1cec1` | `cedeef8` | nie | sce_dynlib: check every program header of a Sony image |
| `64b3565` | `cedeef8` | nie | sce_dynlib: relocations only into writable segments; a failed 594 leaves nothing |
| `62b1502` | `cedeef8` | nie | sce_dynlib: the last 595 retires the handle |
| `46d1a8b` | `cedeef8` | nie | sce_dynlib: 594 maps only regular files from exec-allowed mounts |
| `6237df5` | `cedeef8` | nie | docs/research: findings log of the sce_dynlib hardening (op-s98.7) |
| `6c80d7c` | `cedeef8` | nie | sce_dynlib: second review fixes for hostile images and failed loads |
| `7d12d23` | `cedeef8` | nie | docs/research: second review of the sce_dynlib hardening |
| `e634978` | `cedeef8` | nie | docs: record the sce_dynlib hardening in chapter 04 and the quality table |
| `f50daee` | `3853c5d` | nie | docs/research: design of the GCN to SPIR-V recompiler port and wave64 on MoltenVK |
| `ff9123c` | `3853c5d` | nie | docs: record the wave64 limit of the M5 GPU host in chapters 09 and 15 |
| `bdaef78` | `3853c5d` | nie | docs: buffers are addressed by VA in recompiled shaders (owner decision) |
| `be1a837` | `04b1293` | nie | drawstate: decode COMPUTE_PGM_RSRC1/2, COMPUTE_NUM_THREAD_* and VGT_PRIMITIVEID_EN |
| `f7b82f9` | `04b1293` | nie | drawstate: decode the registers a wave starts with (launch) |
| `e5ba2f1` | `04b1293` | nie | drawstate: list USER_SGPR above 16 as Missing::UserData instead of clamping |
| `98aae3b` | `04b1293` | nie | drawstate: refuse the GS copy shader in DrawState::launch (CopyShader) |
| `95ddece` | `04b1293` | nie | drawstate: refuse OC_LDS_EN on the VS stage (OffchipLds) |
| `0b27f4e` | `04b1293` | nie | drawstate: refuse SPI_PS_INPUT_ENA/ADDR bits above the 16 groups (PsInputReserved) |
| `0fee4b3` | `04b1293` | nie | drawstate: report VS v2 as ambiguous when VGT_PRIMITIVEID_EN was never written |
| `41ebb41` | `04b1293` | nie | drawstate oracle: tag-keyed register search, LLVM's stated enables and allocation, PS scratch |
| `91d7f47` | `04b1293` | nie | drawstate tests: check the whole LLVM launch, threads, allocation and outside count |
| `44d7abe` | `04b1293` | nie | drawstate: cite the source of PsUnwritten and mark the unverified launch orders ASSUMED |
| `323681f` | `04b1293` | nie | docs/research: log the coordinator's review of port 8-0 and the new counts |
| `01a3f64` | `04b1293` | nie | docs: record the launch-register decoder (port 8-0) in chapter 09 |
| `bc04192` | `7e2c597` | nie | CLAUDE.md: the GPU port has its own epic outside the milestone gates |
| `ec355dc` | `7e2c597` | nie | CLAUDE.md: task branches land on main as one squashed commit |
| `74d7763` | `428363e` | nie | graphics/gcn-spirv: port piece 8a, SALU, exports and interpolation (op-bmr.33) |
| `2e6f766` | `428363e` | nie | docs: record the host float behaviour and the Metal compiler limit from port 8a |
| `d99c9bb` | `ca4d8c1` | nie | spike(s02): direct and flexible memory from sys/compat |
| `2e50871` | `78e4ee7` | nie | spike(s05): exec the real libkernel in the VM (prototype) |
| `78cf331` | `e2a85df` | nie | spike(s05): wire the start-up syscalls libkernel reaches first (prototype) |
| `8cc2b4b` | `f16ccdb` | nie | spike(s05): stubs for 557/558/588, MAP_SYSTEM dropped, FAT-drive iteration (prototype) |
| `bb38176` | `2826c17` | nie | spike(s05): real libkernel 11.00 reaches main in the VM; research note |
| `da1c990` | `953a0db` | nie | spike(s12): PS5 7.00 module format against PS4 11.00 |
| `64ebe91` | `d78aa0e` | nie | spike(s12): survey and NID-check tooling (branch only) |
