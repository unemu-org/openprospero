# 09 — Graphics

## Goal

The original libSceGnmDriver (later AGC) runs unchanged. The kernel passes its submits through one
protocol to one process, the GPU runtime (`opgpu`), which translates PM4 and GCN shaders to Vulkan.
In QEMU the protocol goes through virtio and vhost-user; on bare metal it goes through a local
channel. The runtime is the same in both modes; only the transport and the GPU underneath change.

```
Orbis process: libSceGnmDriver builds PM4 (DCB) and GCN shaders in direct memory
   │ ioctl submitu / flipu
   ▼
sys/compat/orbis/gc: validation, queues, export of VA → page mappings, fence interrupts
   │ GPU device protocol (one specification)
   ├── QEMU (M5): virtqueue + vhost-user, shared memory of guest and host
   └── bare metal (M8): local channel in the system
   ▼
opgpu: PM4 decoder, shadow registers, GCN → SPIR-V, detiling, resource model, fence, flip
   ▼
Vulkan: MoltenVK on Mac · Linux without a display in CI · RADV + drm-kmod amdgpu on bare metal
```

## Decisions

- **GNM before AGC.** M5 is GNM for Orbis processes (it requires only M3). AGC and the PS5 GUI are M7.
- **The kernel does not interpret PM4 content** (S01, `op-5ry.5`). A submit is an ioctl on `/dev/gc`
  with a list of 16-byte `INDIRECT_BUFFER` packets (0x3F, DCB) and `INDIRECT_BUFFER_CONST` packets
  (0x33, CCB), built by libSceGnmDriver. The `gc` driver decodes only these packets: the header, a
  40-bit address aligned to 4 B, a size of 1..2^20−1 words; it **masks** undefined bits (libSceGnmDriver
  leaves stack garbage in them) and checks whether the range lies within the process mappings readable
  by the GPU. It never reads the DCB content: the EOP, the flip label and the flip packets are written by
  userspace. Decoding happens in `opgpu`.
- **One protocol, independent of the transport.** Version 1 is in `graphics/protocol/SPEC.md`, and it is
  the source of the message layout (S11, S01, hardening `op-bmr.25`). Kernel → runtime: `MAP`/`UNMAP`/
  `ATTR`/`DIRTY` (the MAP attribute also marks the label area of `/dev/dce` and the doorbell page),
  `SUBMIT` with an ordered list of CCB/DCB packets and a u64 `flip_token`, `FLIP` with `flip_mode` and
  index −1 (blank), `QUEUE_MAP` 0x32 and `QUEUE_UNMAP` 0x34 (0x33 reserved for the doorbell). Runtime →
  kernel: `LABEL` with `int_sel`, `SUBMIT_COMPLETE` 0x51, `ERROR` with codes 1–6. The header carries
  version 1. `HELLO` and the GPU exception event for a dead transport come in M5. The same definition
  serves virtio, the local channel and the F4 dump format (a dump is the same messages plus page images,
  expected responses and reference images).
- **The runtime reads process memory only through the `MAP` table** (process VA → offset in the shared
  region). It never assumes that the process VA is its own VA: on macOS arm64 the whole range below 4 GiB
  is reserved, and Sony executables load at 0x400000; host libraries land at random addresses that
  collide with the guest ranges (S11, measurement).
- **GNM differs from Mesa on the graphics queue:** it uses `ACQUIRE_MEM` where the GFX7 path in Mesa uses
  `SURFACE_SYNC`, and Celeste copies through `DMA_DATA` to `CP_DMA_READ_TAGS` without incrementing the
  address (probably a prefetch; to be explained when porting the executor).
- **Fences are written faithfully.** The runtime writes the EOP/EOS label to process memory when the GPU
  work completes, and it sends `LABEL`. There are no per-game policies and no label suppression.
- **GPU runtime from unemups4.** The PM4 decoder and shadow registers (`crates/gnm`), tiling
  (`core/tiling.rs`), the GCN interpreter and the GCN → SPIR-V recompiler (`crates/gcn`), the Vulkan
  backend (`crates/gpu`, `ash`). The code is **ported** to `graphics/` under BSD, piece by piece, and each
  piece goes through review before it merges, because unemups4 was written with an older model (ADR-007,
  ADR-008, accepted 2026-10-17). The refactor from S11 happens during the porting, not in the unemups4
  repo. The entry point changes from HLE `sceGnmSubmit*` to protocol messages. S11 (`op-5ry.15`) showed
  that the GPU crates depend on the emulator only through about 8 global touch points in `ps4-core`, and
  the `Vec<BackendCmd>` boundary between the decoder and Vulkan already exists. About 70 thousand lines of
  runtime code (plus ~50 thousand lines of tests) will come in; the condition is a refactor in unemups4 of
  the order of 2–3 thousand lines: address translation instead of identity, a narrow memory trait,
  faithful labels (removing `fence_policy` and the game rescue paths), rendering without a window,
  splitting `ps4-core`, and the macOS build fix. The side channel of embedded HLE shaders has no place in
  the protocol.
- **One renderer: Vulkan.** On Mac through MoltenVK. Native Metal only if measurements show that MoltenVK
  is the bottleneck.
- **The Mac is the M5 host.** GNM needs only an Orbis process, so TCG is enough for functional tests, and
  the image goes to a window. The headless variant (rendering to a file and image comparison) was
  planned for KVM on the Legion; with the BC-250 as the test machine its GPU role is open (S08b
  `op-5ry.23`). Since 2026-10-26 the scanout presenter writes headless image files on any host and
  the Legion is back as a KVM bridge host (ADR-003 amendment).
- **Native does not mean without translation.** On bare metal the CPU runs natively, but PS4 is gfx7
  (Liverpool), and current AMD cards are RDNA. Passthrough with a matching GPU generation (a gfx7 card for
  GNM, RDNA2 for AGC) is an option after M8, outside the plan.

## Submit path

1. libSceGnm (the game library) writes PM4 and GCN shaders to direct memory; the CPU and GPU see the same
   addresses. libSceGnmDriver builds IB packets from the buffers and patches the flip place.
2. The submit goes through ioctl. mesa-ps4 calls `sceGnmSubmitCommandBuffers` without CCB; it flattens
   `IT_INDIRECT_BUFFER` chains, because gfx7 has no IB3.
3. The kernel exports mappings of GPU-visible pages with attributes (garlic/onion, WB/WC).
4. `opgpu` walks the PM4, maintains the Liverpool registers, and on draw builds the Vulkan pipeline,
   translates shaders from the cache by hash, turns T#/V# descriptors into resources, and performs
   detiling.
5. `EVENT_WRITE_EOP` becomes a Vulkan fence. After the signal, `opgpu` writes the label to process memory
   and sends "fence completed"; the kernel triggers the process's kqueue event (chapter 06).
6. Flip combined with submit (S01): libSceGnmDriver finds a `prepareFlip` reservation in the DCB (NOP
   0xC03E1000 with magic 0x68750777–81, 64 words before the end; it is present in 600/600 Celeste dumps).
   `sceVideoOutSubmitEopFlip` reports the flip to `/dev/dce` and returns a token; the first 5 words of the
   reservation become `WRITE_DATA` 1 to the flip label in the shared area of `/dev/dce`, and the submit
   goes with the token. The flip label lives in the memory of `/dev/dce`, so that area must be in the
   `MAP` table. `opgpu` presents the image: a window, a file, or KMS.
7. **Compute bypasses the kernel:** `sceGnmMapComputeQueue` registers the queue with an ioctl, and
   `sceGnmDingDong` writes the write pointer directly to the 16 KiB doorbell page mapped from `/dev/gc`,
   with no syscall. The doorbell page must be shared with the runtime; how the runtime notices the write
   (polling or write protection of the page) is decided by the experiment with the compute queue.

**Host CPU clock (S37, 2026-12-07).** The submit path is bursty: the ring worker prepares and records a
frame in a few milliseconds and then waits. On a Linux host with the `schedutil` governor that load
looks like about 50% utilisation, so the thread often runs at a low clock, and a random third of the
frames on the BC-250 had every CPU span about 1.4 times longer. `opgpu` therefore sets a utilisation
clamp minimum (`sched_setattr` with `SCHED_FLAG_UTIL_CLAMP_MIN`, no privilege needed) on its own
latency-critical threads: the ring worker, the display completion thread and the blocking pipeline
compile workers, not on scanout or background threads. It changes nothing outside our process and no
system setting. `OPGPU_UCLAMP_MIN` overrides the value (`0`..`1024`, or `off`); on other hosts the
call is a no-op. Measured on the board: frame path 22.65 -> 21.60 ms, p90 24.36 -> 22.31 ms.

The same clamp is applied to QEMU's vCPU threads (`CPU n/KVM`) on the Linux KVM host. The dev, play and gate launchers run a best-effort watcher in their existing supervisor that finds the QEMU process in the job's own systemd cgroup and calls util-linux `uclampset -m` once per vCPU thread, revalidating the thread just before the call. Failures are logged, never fatal; `OP_QEMU_UCLAMP_MIN=0` in `~/op-gate/env.sh` turns it off (default 1024). macOS and TCG are untouched.


**Idle-aware submission (S37, 2026-12-07).** Under the bounded policy the ring worker used to record
a whole pending group before it submitted any of it, so the GPU sat idle while the CPU recorded work
that was already sealed. After each sealed interval's command buffer is recorded, the worker now asks
the newest earlier submission's fence once, without waiting (`vkGetFenceStatus`). If it has signalled,
the queue is empty and the recorded prefix goes to the GPU at once; if not, recordings keep coalescing
under the existing two-submission bound. Queue order covers every earlier submission, so one fence is
enough. No new waits, threads or per-draw calls; submission order, semaphores, publication and fence
labels keep their paths. The `phase=draw_batch` profile line counts these flushes as `idle_submits`.
On the BC-250 this closed the GPU idle gaps inside the frame: the frame path fell from 21.4 ms to
20.6 ms.
## Transport: facts from S09

- vhost-user on macOS works: the backend maps the regions from `SET_MEM_TABLE` through `mmap(MAP_SHARED)`,
  reads all guest memory at 11.8–13.6 GB/s, and a 512 B request through the queue takes at most 72 µs in
  TCG (with the guest syscall and GEOM; an empty message was not measured).
- The backend must cope with two things QEMU does during operation: a repeated `SET_MEM_TABLE` without
  `GET_VRING_BASE` (stop the queues, remap, resume) and replacement of the `call` descriptor of a running
  queue (masking, MSI-X).
- The test device has BAR 4 with shared memory; it is a candidate for the GPU heap channel (unverified).
- An empty message through the opgpu queue (PING/PONG from `SPEC.md`) in TCG on the Mac: median 45 µs, p99
  81 µs with the interrupt; 3–4 µs when the guest actively waits on the used queue. About 40 µs is the
  delivery of the interrupt; `EVENT_IDX` alone does not help with one request in flight. A backend that
  polls the queue (one host core per queue) often answers before the guest sleeps (opgpu-ping).
- A driver using `EVENT_IDX` must re-arm the interrupts (`virtqueue_enable_intr`) before each sleep,
  otherwise the backend stops sending them.
- **The message channel = a virtio queue + direct reads of guest memory through the `MAP` table.** BAR 4 of
  the test device works on macOS (guest pages are written at ~2 GB/s, like ordinary memory), but it needs
  two workarounds for QEMU bugs and a file on the host, and the bottleneck in TCG is the guest's writes,
  not the backend's reads (13–19 GB/s cold, ~70 GB/s warm). BAR stays an option for later
  (opgpu-vhost-robust).
- **At-least-once delivery, deduplication in the protocol contract.** Without `INFLIGHT_SHMFD` (vhost-user-base
  does not use it), QEMU rolls `last_avail` back to `used` after a queue stop failure, so requests may come
  back. Each request has a `seq`, and the runtime remembers the replies to the last 64: an older `seq` gets
  a `STALE` reply, and a `seq` more than 64 ahead is `BAD_MESSAGE` with no change of state. The kernel
  starts `seq` at 1 at each device initialization, and the runtime clears the window when the ring starts
  from index 0. The runtime treats the guest as hostile: every address, length and descriptor is checked
  (`docs/research/harden-opgpu.md`).
- **No backend restart on macOS.** QEMU does not notice the death of a vhost-user backend, and a device
  reset in the guest after its death ends QEMU with an assertion. `opgpu(4)` has a time limit per request
  and 8 slots; when all of them hang, it reports "transport dead" (`ENXIO`) and **does not reset the
  device**. The kernel reports the error to GPU processes through equeue. Recovery in the development
  environment = a VM restart. We do not add an intermediate process in front of the GPU runtime (ADR-010);
  we come back to this if Linux/KVM behaves the same way and a runtime restart becomes necessary. On bare
  metal the transport is local and the problem disappears.
- **Host input on queue 1 (2026-11-23, owner decision D3, ADR-010 amendment, `op-hdt.7`).**
  The opgpu protocol carries optional input revision 1 (`graphics/protocol/input.h`, `SPEC.md`):
  feature bit 0 negotiates paired PAD_POLL/PAD_STATE messages on queue 1, and queue 0 keeps
  graphics. Queue 1 has its own worker and endpoint lock, so input is served while a draw holds the
  executor. The runtime's window is the first host source (`--window --pad-input keyboard`:
  arrows D-pad, Enter/X cross, Backspace/C circle, Escape/P PS, F8 attach, F9 detach; focus loss
  releases buttons). The guest producer leaves an authored pad (dev `--pad-login`) untouched until
  the first host sample that attaches. MEASURED 2026-11-23: the owner played Celeste on arm64 under
  HVF with the window keyboard. A physical controller (DualSense through IOHID/GameController) is
  slice 2.

## Shaders: interpreter and recompiler

- **The interpreter does not use structure recovery.** It executes `cfg::Program` with a program counter and
  whole-wave conditions, as the hardware does. The region tree (`structurize`) and the EXEC lowering per
  call belong only to the GCN → SPIR-V recompiler. Thanks to this, the differential test interpreter /
  recompiler also catches structurization errors (port 6: the unemups4 interpreter walked the region tree
  and counted VCCZ as VCC & EXEC, which contradicts the ISA guide).
- **Calls stay a `Call` terminator:** the interpreter runs a separate called program, and the recompiler
  either pastes it in or emits a SPIR-V function.
- **Recompiler: one SPIR-V call per wave line, whole-wave operations as a named error (port 8,
  `docs/research/port-gcn-spirv-design.md`).** GCN counts in waves of 64 lines, and the M5 host GPU (Apple
  M5 Pro, MoltenVK 1.4.2) has subgroups of 32 and **64 cannot be forced** (MEASURED):
  `requiredSubgroupSize = 64` is accepted and silently ignored, and the vertex stage has no subgroups at
  all. Therefore:
  - EXEC and VCC are per-line predicates; whole-wave branches are lowered through the region tree;
  - operations that read the wave mask as a value or move data between lines (`v_readlane`, a ballot to an
    SGPR pair, permutations) are a named error. There are almost none in the corpora: unemups4 has only
    `s_wqm_b64` in 3 pixel shaders (lowered exactly through helper invocations), LLVM has 0;
  - quad operations map to SPIR-V quad operations (they work in all stages);
  - emulation of 64 lines (two subgroups of 32 + workgroup memory, ×2.6 cost in measurement) is added only
    in compute, and only when a game shader needs it;
  - we never rely on `requiredSubgroupSize = 64`.
  Pieces of port 8a–8f, each one reviewed separately, with the oracle `spirv-val` and a differential test
  against the interpreter through a small compute runner in `ash` without a window.
- **The host float arithmetic differs from GCN (port 8a, S21 (`op-5ry.53`), `docs/research/s21-metal-float.md`;
  MEASURED on M5 Pro / MoltenVK 1.4.2).** The host f32 always flushes denormals on input and output,
  canonicalizes NaN, computes in RTE and gives `0 * −1 = +0`, although it declares the sign-of-zero
  behaviour. Float-control and fast-math settings change nothing. f16 keeps denormals. **f64 is absent**
  (`shaderFloat64 = false`). VALU policy (8b):
  - game MODEs from the corpora (FLOAT_MODE 0xC0, DX10_CLAMP = 1, IEEE = 0, that is every write in the dumps
    except 64 CS writes in LN) compute natively, with the sign-of-zero fix (×1.07 cost);
  - modes in which GCN keeps f32 denormals go through a guard and integer-based soft float (bit-exact with
    the CPU; ×1.86 on ordinary data, ×10.6 on data full of denormals);
  - RTZ, IEEE = 1 and f64 operations are a named error; soft f64 on `Int64` is possible later;
  - NaN bits (owner decision 2026-10-18): kept by default as on GCN, through a fix in the shader (×1.27); one
    global runtime switch selects a named deviation (NaN with host bits) for performance measurements. The
    switch is not a per-game setting (S11 rule), and each test report states which mode it ran in.
  Never silently accept the host behaviour.
  **Global float mode (S37, `op-1y2.47`, owner decision 2026-12-07).** One global runtime switch
  `OPGPU_FLOAT=fast|exact` (not a per-game setting) selects the VALU lowering; `fast` is the default.
  `fast` computes ADD/SUB/MUL natively and MAD/MAC/MADMK/MADAK/FMA as a native fused multiply-add, admits
  IEEE = 1 for those classes, and accepts the host's FTZ, rounding and NaN-payload deviations as named
  deviations. `exact` is word-for-word the lowering above. The legacy operations (`*_legacy_f32`) keep
  their exact lowering in both modes, including the MAD/MAC intermediate-product repair. Every gate and
  test path runs `exact`; `opgpu` prints the active mode at startup, and the translation cache key
  separates the two modes. Measured on the BC-250 at a fixed 1500 MHz: execute 16.57 -> 16.18 ms.
- **The shader compilation ladder (S21).** The Metal compiler (the Apple AGX backend, not MoltenVK) crashes
  above ~135 simultaneously live 32-bit values in 5.7–9.4% of modules, deterministically but not
  monotonically. Real shaders need up to 216 (LN: 128 VGPR + 88 SGPR). The failure shows up as
  `VK_ERROR_INITIALIZATION_FAILED`. The executor builds the shader natively; when the pipeline does not
  create, it builds it once more with the registers in an array with a dynamic index (saves 128/128 cases,
  cost ×3.3–6.0); when that also fails, a named error. The interpreter (~3,500× slower) serves only
  diagnostics. The workaround relies on the compiler's behaviour, not on the specification, so a regression
  test checks it on each MoltenVK and macOS version.
- **Buffers by address, as in hardware (owner decision 2026-10-18, O-1 from the port 8 project).** The
  shader reads V# fields at run time and computes the address, stride, swizzle and range check itself, as
  the interpreter and the hardware do. The host layer translates guest VA to memory through the `MAP` table
  and `bufferDeviceAddress`. There is no tracking of V# origin and no V# fields in push constants. Static
  origin remains only for T# and S#, because sampling requires a real `VkImage` and sampler. The host ABI is
  one and narrow, and it belongs to the executor (port 9).
- **Per-lane control: the "narrowing only" model (port 8c, owner decision 2026-10-18,
  `docs/research/port-gcn-spirv-8c.md`, "Per-lane model v2").** A call bypasses the EXEC test arm with its
  own EXEC bit. This agrees with the hardware only if EXEC does not give lines to it during the bypass and
  if the call does not execute code that the hardware did not execute. The first model (v1, tracking the
  effects) broke in every review round (including 6 wrong results on GPU and programs hanging the GPU), so
  the rules enforce this by construction:
  - in a per-lane region the EXEC write must give a subset of the lines that execute the current visit of
    the region (`in_visit`); narrowings (`s_and`/`s_andn2` with EXEC, `s_and_saveexec`, `v_cmpx`) are always
    allowed, restoration only with the mask saved in the same visit of the deepest region; anything else is a
    named error;
  - the arm for lines outside EXEC is empty (exception: a loop exit test with just `break`); an active arm ends
    in a merge; `s_endpgm` and a return from a subroutine inside a per-lane region are a named error;
  - a scalar value written in a region is unreadable for VALU, branches and messages after it;
  - if/else from LLVM are two consecutive regions and pass at no cost.
  Coverage after the change (MEASURED): LLVM 60/159, unemups4 131/201, every translated program agrees with the
  interpreter; the rest are named errors (most often the per-lane SCC mask at `kill`, op-3yj.3). A program that
  does not finish on the hardware does not finish in the translation either; the limit on dispatch time
  belongs to the executor (op-3yj.4).
- **Memory in the recompiler (port 8d, `docs/research/port-gcn-spirv-8d.md`).** The shader itself walks the
  executor's page table (`mem::map_walk`): a 16 KiB page, a 40-bit VA, L1 with 16,384 `u64` entries
  (`va[39:26]`, lowest 3 bits zero), L2 with 4,096 entries (`va[25:14]`, bits 0–1 are `PAGE_READ`/`PAGE_WRITE`,
  bits 2–13 zero), VA ≥ 2^40 unmapped, L1 always at full size. The executor contract is in the "Page table
  contract" section of the note. The invariant INV-M is enforced by construction rules:
  - R-M1: a read that may happen after a write in the same program is a named error;
  - R-M2: each vector access only under its own exact EXEC bit;
  - R-M3: a scalar read in a per-lane region gets a region marker, and the address is read strictly;
  - R-M4: atomics are a named error (until the first game that needs them);
  - R-M7: in a program with a vector write, every scalar read is followed by a wave barrier; outside level 0,
    after an instruction that may stop some lines, or in VS/PS, it is a named error.
  Hence **the executor contract: in compute, a workgroup is exactly one wave of 64 invocations.**
  Boundaries adopted as assumptions (ASSUMED), reported by the test ABI as "MODEL BOUNDARY": R-M5 (lines do
  not write the same byte) and R-M6 (a line does not write a byte that another line has read, and vice versa).
  Writes shorter than a word are atomic AND and OR; format conversions are exact integer paths.
  **Error model (review rounds 3–4):** each program error goes through `HostAbi::fault`, which sets the wave
  flag. The recompiler reads it at the start of each loop iteration and after each inserted subroutine, so
  after an error each call ends after at most one turn (`Fault::Wave`); visibility of an atomic at device
  scope is ASSUMED from the Vulkan memory model. The state after an error is undefined (S2), and the executor
  reports a dispatch error. Cost (MEASURED, MoltenVK): about 0.16 µs per loop turn without memory access,
  invisible on the corpora.
  Coverage (MEASURED): unemups4 157/201, `interp_cases` 246 agree, LLVM 60, LLVM buffers 33 (R-M7 costs 26
  programs here; relaxing it: op-3yj.6).
- **Other findings of port 8:** a `s_cbranch_vcc*` jump after a divergent `v_cmp` gets a light uniformity
  analysis, and what is not proven is a named error; the SPIR-V emitter is `rspirv` (Apache-2.0); the entry
  inputs of the shader from `RSRC2` are decoded by `opgpu-drawstate`; the differential test runs on MoltenVK,
  and lavapipe comes to CI (machine to be decided with the BC-250 runner, `op-bmr.2`).

- **Submit on PS4 does not check IB addresses (S01, PS4 11.00 measurement of 2026-10-19 through the host
  application, `tests/experiments/s01_gc_submit.app.expected`):** `/dev/gc` opens in the game process, ordinary
  submits run on the GPU, and an IB outside the process space passes through the ioctl without error; the GPU
  reports an asynchronous page fault (`GPU_FAULT_PAGE_FAULT_ASYNC`, 0xa0d0c005), and the system kills only
  that title. The `opgpu` executor must therefore likewise rely on address translation (the `MAP` table) and
  end with an error only in the process that called it, never in the host.

## Memory coherence

PS4 has shared CPU and GPU memory: the game writes CPU data and reads GPU results without copying. `opgpu`
must detect CPU writes (a hash or write protection of pages) and return GPU results to process memory at the
fence. Copies can be avoided through `VK_EXT_external_memory_host`: RADV has it, and MoltenVK on the M5 Pro
Mac too, with `minImportedHostPointerAlignment` 16384, which is exactly the Sony page (S11, measurement).
Strategy: S10 (`op-5ry.14`).

- **Amendment 2026-10-25 (S26 `op-mol.67`, `docs/research/t2-compositor-gpu.md`): boot needs the
  devices, not execution.** With prototype `gc`, `gbase` and `dce` devices that open, answer their
  configuration requests (including gbase's memory power-state get/set, which SysCore uses) and
  record submits without executing them, the original GnmCompositor publishes
  `SCE_BOOT_STAT_GNM_COMPOSITOR` (0x4), SysCore stays alive and ShellUI passes PSM and graphics
  initialisation (S24 r72, MEASURED). T2 therefore takes target-code `gc`/`gbase`/`dce` drivers
  with this boot contract and no executor; the executor (labels, EOP, flips through `opgpu`) stays
  in T5. The prototype stays on `spike/s26-gc-dce` as reference.
  Implemented in op-mol.68 (`docs/research/t2-gc-dce-boot.md`) at `kernel/sys/compat/orbis/dev/`;
  graphics mappings carry a non-executable maximum protection.
  The same boot contract covers the codec devices `uvd` and `vce` (op-mol.30,
  `docs/research/t2-uvd-vce-boot.md`): they open and answer VdecProxy's and VencProxy's start-up
  requests; decode and encode submissions are rejected. S24 gives QEMU the retail CPUID leaf 1
  (family 22, model 19, stepping 1), which libSceVencCore's SoC check reads.

- **Amendment 2026-10-25 (op-xe1.1, owner decisions, `docs/research/t5-nodraw-executor.md`): the first
  executor is no-draw, inside the runtime.** The kernel `gc`/`dce` drivers forward SUBMIT/FLIP over the
  existing vhost-user transport (custom QEMU, virtio type 6) to a new host runtime binary `opgpu`. It decodes
  PM4 with `graphics/pm4` and executes only synchronisation (EOP/`RELEASE_MEM`, `WRITE_DATA`, label writes,
  flip completion); draws and dispatches are skipped and logged. The kernel still never interprets PM4 or
  writes labels. The full renderer later replaces the skip path inside the same runtime. Initial bindings
  (ASSUMED until measured): ioctl queue 3 → protocol queue 0, EOP as Sony kevent -14/0x41, one active
  graphics submit per context, a synthetic 27 MHz timestamp clock, a pixel-less 59.94 Hz display.
  `dce` answers the current video-out mode query (selector 0x1e) with the same virtual 1080p 59.94 Hz
  mode (op-mol.79, `docs/research/t2-dce-vomode.md`).
- **Amendment 2026-10-26 (op-xe1.5, owner decision: graphics now, `docs/research/t5-scanout.md`): the
  display shows pixels.** This replaces the pixel-less display of 2026-10-25. On each completed flip the
  runtime reads the registered VideoOut surface through the per-process `MAP` table, detiles it with
  `opgpu-tiling` (DCE tiling 0 linear, 1 the display layout; 2 is a named error) and converts BGRA8/RGBA8
  sRGB to RGBA8. Sinks are optional: numbered headless image files (`--opgpu-frames`) and a macOS window
  through Vulkan/MoltenVK. A bounded asynchronous hand-off drops frames when busy; memory reads,
  conversion, file I/O and presentation never run on the EOP/flip completion worker, so the guest's
  59.94 Hz flip timing is unchanged. An unsupported format or layout, or memory without a mapping, is a
  named presenter error, never invented pixels. With draws still skipped, GnmCompositor's 1920x1080
  buffers show only its uniform clear (MEASURED, S24).
- **Amendment 2026-10-26 (op-xe1.6, op-bmr.13, `docs/research/t5-draws.md`): the first draws execute.**
  `opgpu --draws` runs admitted draws through Vulkan (`graphics/vulkan`, the only unsafe Vulkan code):
  GCN VS/PS compiled by `gcn-spirv` with the graphics ABI, every guest access through a per-draw
  mirror of the context's readable MAPs (16 KiB pages, fragmented entries copied exactly, 128 MiB
  budget, permissions never widened), rendering into a Vulkan image and retiled write-back through the
  writable MAPs before the submit's EOP labels. Unsupported state is a named refusal that never skips
  labels; a real GPU or memory fault aborts the packet walk and withholds later labels; a stuck fence
  quarantines resources and ends the runtime with `_exit(70)`. The CLEAR_STATE image is the Linux
  amdgpu GFX7 table (MIT; ASSUMED for PS4) with the mesa-ps4 measured `PA_CL_NANINF_CNTL = 0x8b47008d`;
  console verification is op-xe1.7. The guest transport gives SUBMIT a 60 s completion budget (control
  requests keep 1 s; budgets and their renewal are amended 2026-12-04 below). Rasterisation precision and UNORM rounding follow the host Vulkan driver
  (accepted deviation, chapter 15). S24: the compositor's clear executes on the GPU and the scanout is
  GPU-written; UI rectangles still need fetch calls, strips, interpolation and blend, and images (8e).
- **Amendment 2026-10-26 (port 8e, op-bmr.37, `docs/research/port-8e-images.md`): images are a
  software texture unit.** MIMG instructions read T#/S# from SGPRs as the hardware does and sample
  from guest memory through the same 40-bit VA page walk as buffers (8d), with tiling from
  `opgpu-tiling`; no host VkImage or VkSampler stands in for a guest texture, so addressing, formats,
  clamps and borders stay exact. Bilinear/trilinear filtering and implicit LOD follow published
  GFX7 rules; their sub-texel precision is ASSUMED (accepted deviation of at most one LSB, chapter 15,
  console measurement in its own bead). Anisotropic filtering and other undefined modes are named
  errors. Derivatives come from quad broadcasts outside divergent control flow. Interpreter and GPU
  agree exactly in the differential tests (MEASURED on MoltenVK). Binding real compositor textures
  in the runtime is op-xe1.9.
- **Amendment 2026-10-27 (op-xe1.8, op-xe1.9, `docs/research/t5-rects.md`, `t5-textures.md`): the
  compositor's UI draws execute.** The DrawEngine admits fetch-shader calls, triangle strips and
  `DRAW_INDEX_OFFSET_2`, VINTRP interpolation (P1/P2, flat/linear as set by `SPI_PS_INPUT_*`),
  blending (with `BLEND_BYPASS`) and textures through the 8e software texture unit, with descriptors
  discovered from SGPRs and guest memory. Render targets stay resident in a Vulkan image across the
  draws of a submit and are written back through the MAPs before any label, EOP, flip or other point
  the guest can observe; the MAP mirror is incremental (256 MiB bound) and keeps launch storage
  separate from mirrored guest pages; root IBs are taken before visible labels let the guest recycle
  them. Selectable dependency captures (`--opgpu-capture-draw-class`) feed headless replay tests that
  keep only hashes and statistics in git. S24 with `--opgpu-draws` renders the original ShellUI: the
  boot SONY logo and dialogs with correct text (MEASURED, frames kept outside the repository).
- **Amendment 2026-10-27 (op-xe1.12, `docs/research/t5-setup-page.md`): the first-boot controller
  setup page renders.** Labels and timestamps are release stores made after the fenced work and its
  target writeback, in submit order; timestamps are sampled after completion. A V# base address is
  40 bits in every decoder (descriptor accessor, interpreter, recompiler, texture discovery); the
  padding bits above it never reach an address. The DrawEngine adds `DRAW_INDEX_2`, D16 and
  depth-only passes with `DEPTH_BEFORE_SHADER` as early fragment tests, 1D RGBA16F images and
  render-target feedback. A draw with no colour or depth output is a named refusal until its
  no-effect contract is established. A PM4 execution fault is reported without failing the submit
  ioctl and keeps the context, exports and pins; its labels and interrupt are withheld, never
  synthesised. GC ioctl `0xc0048115` (`sceGnmSysIsGameClosed`) answers "open" until the address
  space is quarantined (ASSUMED; without it the compositor read an unwritten word and reset in a
  loop). S24 renders the "Connect DUALSHOCK 4" page (MEASURED). OPEN: ShellUI submits an IB whose
  last dword is an ordinary NOP header with its body past the IB end; rejecting it withholds the
  interrupt, the compositor's 2 s wait times out and it resets to black clears. Interleaved lines in
  the scrolling multilingual text are not yet explained.
- **Amendment 2026-10-27 (op-xe1.12, op-xe1.13, owner decisions; `docs/research/t5-setup-page.md`,
  `t5-hybrid-textures.md`, `t5-bounded-mirror.md`, `t5-bulk-publication.md`): a stable, faster
  setup page; native guest textures.** Four rules change:
  - **IB end.** An ordinary type-3 NOP whose header lies inside an IB and whose body runs past its
    end exhausts that IB; the submitted extent is never read past or grown, and every other
    truncated packet stays a BadPacket (ASSUMED, owner decision "accept now, console later"; the
    probe is `tests/experiments/t5_ib_nop_tail.md`). The IB work budget is separate from the event
    bound.
  - **Submit latency is treated as a correctness issue.** ShellUI builds command buffers that the
    compositor submits later. While submits took seconds, a submit arrived whose descriptor named a
    longer generation than the bytes already in the buffer (MEASURED at ioctl entry); the writer and
    the ownership signal it relied on are OPEN (`t5-setup-page.md`). With submits in milliseconds
    the damage has not recurred. Pipelines, shader modules and translations are cached in the
    process by structural key; descriptors, addresses, sizes and LOD values are runtime data, not
    specialisation, so generated MSL is stable and the Metal system cache serves later runs. The
    persistent Vulkan pipeline cache is disabled on MoltenVK, which recompiles everything it loads.
    Draws of a submit are batched, with a fence only where the guest or a later draw can observe a
    result (labels, EOP, flips, feedback, aliasing, target resize). The mirror refreshes only ranges
    a submit can read (counted full refresh otherwise); tiling is block-wise.
  - **Images (replaces the 8e decision for a bounded profile, owner decision 2026-10-27).** 1D and
    2D guest images in the native profile (single level, admitted formats and address modes; see
    `t5-hybrid-textures.md`) are detiled into a host `VkImage`, cached by VA, descriptor and memory
    generation, and invalidated by guest writes and by our own writeback. The shader reads their
    texels with integer fetches and applies the software unit's own conversion, addressing, GFX7
    weights and interpolation, so point and linear sampling are bit-identical to the software unit.
    Everything outside the profile (mip chains, other formats, non-finite float data) stays on the
    8e software unit, chosen per T#/S#, with the same named refusals.
  - **Shader size.** Statically indexed registers are scalars, buffer accesses use host-resolved
    spans with one page-walk helper as fallback, faults are published once per invocation, and the
    translator adds no loops of its own (loops come only from guest loops). The S21 ladder stays:
    a pipeline that the compiler refuses with `VK_ERROR_INITIALIZATION_FAILED` is retried once with
    registers in an array, cached under its own key.

  S24 run `setup-r23` (revision 389fa51, before the exact-weight fetch change; MoltenVK, warm Metal
  cache): no BadPacket and no compositor reset in 600 s; 1410 UI-frame submits between guest
  400.9 s and 644.5 s, about 5.8 UI frames per second; the multilingual text renders cleanly
  (MEASURED, logs outside the repository). The throughput of the final revision is not yet
  measured.
- **Amendment 2026-10-28 (op-xe1.17, owner decisions; `docs/research/t5-gpu-tiling.md`,
  `t5-host-import.md`, `t5-vertex-prepass-render-pass.md`, `t5-perf-wait.md`,
  `t5-perf-wait-round2.md`, `t5-capture-window.md`): the guest-memory round trip leaves the CPU.**
  Five mechanisms are added, each because a measured cost made the setup page slow:
  - **Tiling on the GPU.** GFX7 tile/detile runs as Vulkan compute in the draw command buffers,
    bit-exact against `opgpu-tiling` (378-surface differential); CPU tiling remains the reference.
  - **Host-memory import (Apple Silicon only).** Guest RAM pages are imported into Vulkan with
    `VK_EXT_external_memory_host` as 4 KiB-fragment views, so shaders, compute tiling and
    publication read and write guest memory without a mirror copy. The import is admitted only
    under a documented platform contract (MoltenVK on Apple Silicon unified memory, coherent
    shared storage over the same pages) after a required startup alias probe; every other host,
    and any region the import cannot express, uses the mirror path. GPU writes through imported
    memory can become visible to the guest before the releasing label; a guest that waits for
    the label cannot observe the difference, and whether retail keeps those bytes invisible
    until the label is ASSUMED (console probe in `t5-host-import.md`). Nothing is written after
    the release.
  - **Vertex pre-pass.** Exact VINTRP needs the three corner values of a triangle; large draws run
    the guest VS once per vertex in a compute pre-pass instead of three times per raster vertex,
    with bit-identical results.
  - **Render-pass merging.** Consecutive compatible draws share one render pass and one
    command buffer per sync point; heap, attachment and publication changes split groups, and
    fault-prefix recovery is preserved.
  - **Per-draw state caching.** Import views and the imported-heap set are reused while their
    addresses are stable.

  Two candidates were measured and dropped: a write-view cache (no gain) and CPU/GPU overlap
  inside a submit (every batch boundary of the setup page is a sync point). Performance work
  now iterates on a short live S24 per step; full gates run before merging. S24 run `live-r37`
  (MoltenVK, warm Metal cache): no BadPacket and no compositor reset, about 14.3 UI frames per
  second (2.1 on the previous main), steady 24-draw submit about 56 ms (MEASURED). The next step
  is asynchronous submit admission (op-xe1.19).
- **Amendment 2026-10-31 (op-hdt.16, `docs/research/s28-scanout.md`): CPU-drawn VideoOut
  buffers reach the presenter, and one port is presented at a time.** VideoOut registration
  exports supported CPU-readable direct and flexible surfaces through the existing GC page,
  object and revocation machinery, bounded to the surface instead of its heap; Sony mmap metadata
  and CPU protections are unchanged. Buffer unregister (DCE op 4, READ from `libSceVideoOut`),
  attribute retirement (op 5), VM changes and process-image retirement revoke runtime access
  before pages are released; an uncertain revocation keeps the pages quarantined. Before each
  flip the kernel forwards a presentation policy: the first focused primary PID in SysCore's
  exact-jail HID application list (selector 3) that owns a registered title-profile port, else
  the system composition output (output 1 preferred). The selection rule, the authinfo profile as
  a proxy for game category and the output-1 preference are ASSUMED (proper path op-xe1.21), not
  measured retail display policy. Selection affects observation only: background flips keep
  their FLIP_DONE, labels and timing. S24 scan2 shows the authored title's menu in its own
  CPU-written buffer (MEASURED, outside the repository); focus then returns to a restarted
  ShellUI because ShellUI crashes at title launch (op-hdt.30).
- **Amendment 2026-11-03 (op-q8o.11, `docs/research/t6-gnm-title-init.md`): titles submit
  through the same path as the compositor.** A title's Gnm uses submit queue 0 and SubmitDone
  `0xc0048116`; the compositor uses queue 3. Both queues map to protocol graphics queue 0 in
  opgpu, with the same bounded IB validation. Only the end-of-pipe event differs: queue 0
  posts filter -14 ident 0x40 (the title's EOP), queue 3 keeps 0x41 (READ S03 G2). Gnm's
  init getters follow a retail record (`tests/experiments/t6_gc_title_init.expected`):
  `0xc004811f` answers ENODEV, `0xc008811b` returns the read-only status area at
  `0xfe0100000` (one native mapping per process, first u32 zero, inherited on fork, fresh on
  exec), and the `0xc010810b` CU masks are unchanged. The status area's 16 KiB extent and the
  error for an occupied slot are ASSUMED.
- **Amendment 2026-11-03 (op-xe1.23, `docs/research/t5-ce-packets.md`): the executor runs the
  constant engine.** Titles' Gnm uses CE IBs (`INDIRECT_BUFFER_CONST`, protocol IB kind 1): CE RAM
  (48 KiB, Liverpool) with LOAD/WRITE/DUMP_CONST_RAM and the CE/DE counters, executed in an order
  that satisfies the counter contract. DRAW_PREAMBLE updates register state, DMA_DATA covers
  copies, fills and the CP_DMA_READ_TAGS prefetch sink, and SET_PREDICATION clear and pipeline
  statistics EVENT_WRITE are accepted. Every other unknown form still faults the IB.
- **Amendment 2026-11-04 (op-q8o.28): the runtime releases VideoOut buffer labels.** Gnm's
  `sceGnmInsertWaitFlipDone` waits for a buffer's label (DCE label page + 0xa0 + 8 × index, 16
  slots, READ libSceVideoOut +0xbbd4) to read 0; submit-and-flip writes 1. FLIP may now carry the
  port's label base and slot count (48-byte body; the 32-byte body stays valid,
  `graphics/protocol/SPEC.md`). When a flip completes, the runtime stores 64-bit zero, through
  the checked MAPs, to the labels of the port's other buffers it has flipped before: a buffer is
  released when another buffer replaces it on screen. That timing is ASSUMED; the retail rule
  comes from a console record (proper path op-q8o.29).
- **Amendment 2026-11-04 (op-xe1.22): the draw mirror is resident only where a draw can read.**
  The context-wide rule that every GPU-readable MAP page must fit a 256 MiB copied mirror is
  replaced. Translation metadata (root and L2 tables, permissions, byte coverage) still covers every
  GPU-readable page and is keyed by context, MAPs and shared layout. Payload is resident where the
  draw's proven read set reaches; a draw whose read set is unknown or wide keeps full residency.
  Pages the host can import from guest RAM get their imported frame address before any copy slot
  is assigned and stay resident whatever a draw selects (imports stay limited to the measured
  Apple/MoltenVK contract). Copies use stable, VA-ordered slots: a page that leaves the selection
  keeps its bytes and generation until budget pressure evicts the least recently used unpinned copy,
  so re-entering pages are revalidated, not reloaded, and only entering or changed pages are
  uploaded. MAP changes keep the slots and payload of unchanged pages. The budget applies to copies (256 MiB); the deferred heap is fixed at
  336 MiB (copies, 64 MiB metadata, 16 MiB launch storage) and the page catalogue at 1,048,576 pages;
  above either the draw is refused with a named reason. Draw-mirror translation pages are 4 KiB
  (`graphics/runtime/src/mirror.rs`); the 16 KiB page above is the recompiler's executor page table.
  Celeste maps about 3 GiB GPU-visible memory, which the old rule refused outright.
- **Amendment 2026-11-04 (op-xe1.25): draw coverage for a commercial title.** Celeste's draws
  needed more than the ShellUI subset, and each form was added from public GFX7 sources with named
  refusals for the rest: general `CB_BLEND0_CONTROL` blending (forced `BLEND_OPT` modes, dual-source
  and weighted MIN/MAX refuse); `Z_32_FLOAT` with `STENCIL_8` and front/back stencil state; absent
  depth or stencil buffers disable their tests; `DB_RENDER_CONTROL` depth/stencil clear draws;
  `PA_SU_VTX_CNTL` `PIX_CENTER=0`; `DI_PT_RECTLIST` expanded to two triangles (never face-culled,
  incomplete triples draw nothing); no fixed vertex-count cap (a 64 MiB geometry budget instead);
  anisotropic samplers for the canonical ratio/threshold profile and GFX7 filter selection; and
  Z-only HTILE in a uniform cleared or expanded state, after which the runtime publishes expanded
  HTILE words so guest readers see consistent planes and metadata (compressed ZMASK states refuse;
  the substitution is ASSUMED). Refusals log their context and the decisive register/descriptor
  words. Draw mode on Linux uses RADV on the Legion's AMD iGPU (lavapipe crashes, op-xe1.24); the
  first Celeste title screen was rendered there on 2026-11-04.
- **Amendment 2026-11-04 (op-xe1.27): runtime buffers prefer snooped coherent memory.**
  Host-visible runtime buffers take a `HOST_VISIBLE | HOST_COHERENT | HOST_CACHED` memory type
  when the device offers one, else `HOST_VISIBLE | HOST_COHERENT` as before. On RADV APUs the
  first coherent type is write-combined GTT that the GPU accesses without snooping; with other GPU
  processes running, 64- and 128-byte runs of it read back as zeros, and CPU reads of it are slow.
  Celeste title frame on the Legion: execute 2391 -> 1669 ms, readback 568 -> 69 ms (MEASURED, 30
  frames). MoltenVK already chose a cached coherent type. Threaded RADV test runs still see the
  zeros through RADV's own write-combined buffers (op-xe1.29), so RADV GPU tests run with one
  thread.
- **Amendment 2026-11-03 (op-q8o.25): the GPU export bound follows the memory profile.** A
  submit still pins every GPU-visible mapping of its context, but the cumulative bound is the
  address space's profile capacity (direct units plus flexible total: title 5056 MiB,
  service/compositor 1536 MiB) instead of a fixed 1 GiB, and never more than half of the guest's
  managed physical pages (ASSUMED VM policy). Above it the submit fails with E2BIG. Celeste
  exceeded 1 GiB after loading. Pinning only what a submit can reach is not feasible yet: the
  kernel does not decode descriptors and nested buffers. The draw runtime's 256 MiB mirror
  budget is a separate limit (op-xe1 bead) and only affects draw mode.
- **Amendment 2026-11-04 (S33, op-1y2.1, `docs/research/s33-gpu-resident.md`): publication is not
  the floor of a title frame, and the publication rules stay.** S33 replayed a Celeste title window
  with an arm that publishes only at the flip and continues the batch at GPU-internal sync points
  (C-async). The ctx 3 frame fell from 806 to 459 ms on the Legion and from 213 to 149 ms on the
  Mac, and its CPU part alone stays at 316 and 78 ms (MEASURED). Publishing only where the guest can
  observe is ASSUMED to do no better than that arm, so it is ASSUMED that it cannot reach 33 ms or
  halve the current frame. The caveat: C-async as built lacks A2, the exact host-read extent, which
  a retaining design includes, and what A2 saves was not measured. No retained-target table is
  adopted. Two rules stay until a measured design replaces them: write-back before any label, EOP,
  flip or other observable point (op-xe1.8/op-xe1.9 amendment), and per-piece freshness without an
  inferred clean epoch (`graphics/protocol/SPEC.md`). `DIRTY` 0x23 stays defined but unsent;
  SPEC.md's open point (S10) passes to S34 (op-1y2.3). The next work targets the measured floors:
  per-draw CPU preparation (op-1y2.4), the per-draw byte compare of mirror and texture pages (S34),
  serial fence waits and the flip's vsync wait on the single worker (op-1y2.5), one translated
  full-screen draw at 37-47 ms of GPU per frame (op-1y2.2), the compositor's per-label sync points
  (op-xe1.28.11), and the op-xe1.28 steps. The Mac is the reference host (chapter 01), so steps are measured on its replay as well as
  on the Legion. Its TCG guest, at about one flip per second without draws, is a floor of its own
  that S32 owns.
- **Amendment 2026-11-05 (op-1y2.2): each sampling site takes one of three texture routes.** The
  route is chosen per admitted T#/S#/instruction, and draw profiling logs the counts per compiled
  stage (`phase=pipeline_shape`: SPIR-V size, sites by route with the reason, register-array spill,
  instruction counts by category; no shader logic).
  - **Native.** A host `VkImage` and `VkSampler` with hardware addressing and filtering, within the
    one-LSB gate of `t5-hybrid-textures.md`.
  - **Hybrid (new).** Integer texel fetches from a host image, with addressing, filter selection,
    weights and conversion from the software unit, so results are exact. It covers what the
    native profile refuses where the semantics stay exact: address modes 3/4/5/7, mixed min/mag
    filters, numeric formats 2/3/6, comparisons with per-tap PCF, base-level loads and mip-disabled
    sampling of multilevel descriptors.
  - **Software.** The 8e unit over the mirror; everything else, with the named reason.
  - **Budget.** `MAX_NATIVE_TEXTURE_BYTES` (64 MiB) bounds actual host images and base-level
    snapshots. Hybrid images keep the guest texel width. A native site keeps its exact expanded
    image when it fits. Above the budget it uses compact storage in the device format, filtered by
    the hardware at storage precision (at most one LSB per channel against the GCN model; counted
    as `compact_native_sites`). Anisotropic R/RG clamp-to-border sites never take a compact view,
    because Vulkan border replacement covers only the components present in the format. A site
    that fits no route under the budget reports `TextureBudget`.

  A 4096x4096 RGBA8 atlas had sent Celeste's full-screen draw to software sampling (256 MiB
  expanded). On the Mac replay of the S33 window that draw went from 37.6 to 2.2 ms of GPU, and
  GPU time per frame (C-async arm) from 52 to 14.5 ms (MEASURED).
- **Amendment 2026-11-05 (op-xe1.28.5): the host draw mirror is kept per drawing context.** The
  runtime keeps host mirrors for the two most recent drawing contexts; a third context that draws
  evicts the least recently used one, and only after its own mirror was admitted, so a budget
  refusal leaves both retained mirrors intact. A switch back to a retained context revalidates
  the selected pieces under the per-piece freshness rules of `graphics/protocol/SPEC.md` (no clean
  epoch is inferred) instead of rebuilding the mirror and entering every page again. MAP changes
  inherit unchanged residents while the shared import layout matches; a layout change rebuilds
  without inheritance, as before. Destroying a context, or a confirmed UNMAP or ATTR that removes
  readable authority from it, discards its entry. The op-xe1.22 bounds (256 MiB copy budget,
  64 MiB metadata, 1,048,576 catalogue pages) apply per retained mirror, so the copy capacity is
  512 MiB in total. The device keeps one shared 336 MiB deferred heap, and a switch still uploads
  the selected mirror into it; a heap per retained context is step 3b (owner decision).
- **Amendment 2026-11-11 (ADR-019 steps (a) and (b), op-1y2.15.1, op-1y2.15.2,
  `docs/research/t8-adr019-ab.md`): the backend pools scratch objects and keeps depth, stencil
  and HTILE work on the GPU.** Transport and submission stay synchronous.
  - (a) Scratch buffers and descriptor pools go back to bounded pools once the batch that used
    them has completed, or after valid-prefix recovery, and later batches reuse them. A reused
    object never brings earlier bytes into a draw. Draw preparation is profiled in `prep_*`
    buckets of the `draw_batch` line.
  - (b1) D32 depth and S8 stencil planes are tiled and detiled by compute on the GPU, for
    batched and immediate draws. The CPU tiler stays as oracle and fallback
    (`OPGPU_CPU_DEPTH_STENCIL_TILING=1`).
  - (b2) HTILE draws in the states the runtime accepts (Z-only HTILE, uniformly cleared or
    expanded) join the batch instead of running alone. Clears and expansions are GPU fills in
    the command stream. The CPU tracks the cleared or expanded state and the clear value in
    order, so planning of later draws stays exact.
  - (b2) Depth, stencil and expanded HTILE metadata reach guest RAM, byte-identical to the
    per-draw path, before every consumer. The consumers are: a label write, EOP, interrupt or
    flip; a CP read, copy, DMA or READ_TAGS over those ranges or a physical alias of them; a
    later draw that reads them as a texture or buffer; a surface, layout or clear-value switch
    that needs a flush; and submit end.
  - (b2) Between two such points, a CPU read without synchronization can see older bytes. ADR-019
    accepts this under "What is given up".
  - (b2) Valid-prefix recovery publishes exactly what the per-draw path would have published up
    to the faulting draw. A speculative suffix publishes nothing.
  - (b2) A state outside the accepted set keeps the immediate path with a named reason
    (`htile_*` in `htile_fallbacks`). `OPGPU_IMMEDIATE_HTILE=1` forces that path for
    differential tests.
  - An immediate DB/HTILE publication is also a dependency on retained colour output: READ_TAGS
    over a metadata alias first publishes pending colour.

  Measured on the Mac with the Celeste title: the title's execute time per frame fell from about
  340 ms to about 130 ms. The frame rate went from 1.3–1.7 to 2.0–3.0 fps with profiling on. The
  GnmCompositor's ctx 2 work, which still runs in series with the title, is now the larger
  share (op-1y2.14, step (c)).
- **Amendment 2026-11-11 (ADR-019 step (c) slice C1, op-1y2.5.1, `docs/research/t8-adr019-c.md`):
  each retained drawing context has its own device heap.** This is step 3b of the op-xe1.28.5
  amendment. The device keeps one deferred heap, up to 336 MiB, for each of the two retained
  contexts, and follows the host mirror's LRU. A switch back to a retained context selects its
  heap and uploads only the pieces that the freshness rules mark as changed. Uploaded identity is
  the context ID plus the allocation generation, so a recreated context ID always gets a fresh
  heap and full initialization. Destroying a context, or a confirmed UNMAP or ATTR that removes
  its GPU authority, removes its heap, also while the context is inactive. A removed heap is
  released only after every queued batch and valid-prefix recovery that uses it has finished.
  Execution stays synchronous and serial.
- **Amendment 2026-11-11 (ADR-019 step (c) slice C0, op-1y2.5.2, `docs/research/t8-adr019-c.md`):
  the guest driver keeps several synchronous transfers outstanding.**
  - `opgpu.c` now keeps up to 16 request records, separate from the 16 command buffers, so contexts
    no longer wait for each other's transfers.
  - Admission across contexts is FIFO by capacity. A waiting full MAP batch cannot be bypassed by
    younger small requests.
  - Each context has at most one executing request; the ioctl that issued it still waits for its
    terminal event.
  - COMPLETE, ERROR, LABEL and FLIP_DONE are routed by exact request, context and submit identity.
  - A control command keeps its descriptor head until all its output, including ERROR, is on the
    used ring.
  - An unpublished MAP failure rolls back only the unsent batch.
  - Reset, detach and timeout drain the ring and start a new epoch.
  - The host still executes requests one at a time. The wire format is unchanged, so
    `graphics/protocol/SPEC.md` does not change.
  - `OPGPU_PROFILE_LIFECYCLE=1` traces each request through ingress, execution, GPU enqueue and
    completion, publication and event delivery. When it is off, it costs nothing.
- **Amendment 2026-11-12 (ADR-019 step (c) slice C5, op-1y2.5.3, `docs/research/t8-adr019-c.md`):
  flips and their display wait run off the execution worker.**
  - A live FLIP is split into preparation (validation, the submit dependency, deadline planning)
    and completion (label rotation stores, `FLIP_DONE`, retirement).
  - A display scheduler thread (`opgpu-display`) waits for the earliest deadline, performs the
    label rotation stores, builds `FLIP_DONE` and hands RAM scanout to the existing scanout worker.
  - The flipping context waits behind its pending flip until `FLIP_DONE` is delivered. Its later
    submits, controls and display commands cannot overtake the flip. Other contexts execute during
    the wait.
  - Mode 3 completes without a pacing wait. The other modes keep the next ordered 60000/1001 Hz
    tick.
  - Requests are still admitted in ingress order, and one publisher assigns event sequences.
  - At most 64 display jobs exist, one per context.
  - Stop, memory-table replacement, reset and disconnect drain or cancel display jobs with the
    connection epoch.
  - The synchronous `Runtime::flip` path (replay) uses the same operations.
  - The v1 wire format and the exact `FLIP_DONE` tuple do not change. The `SPEC.md` session rules
    gain a "Display scheduling" paragraph.
  - Measured on the Mac: the backend no longer spends 11–12 ms per title frame in the flip. The
    frame rate did not change, so that wait was not on the critical path. C5 is kept for direct
    scanout and per-context lanes.
- **Amendment 2026-11-12 (host reads during draw preparation, op-1y2.15.10,
  `docs/research/t8-host-read-extent.md`): exact program extent and one physical read barrier.**
  - A draw no longer publishes pending attachments because a fixed 16 KiB window at its shader
    address overlaps them. The program extent is discovered from bytes outside every pending GPU
    write: dirty resident colour, depth, stencil and HTILE, and held depth, by physical identity.
  - Every CPU read of guest memory while a draw is prepared or recorded goes through one physical
    read barrier. A read that overlaps pending output cancels the unfinished preparation,
    publishes the pending output and retries. Shader and fetch code, scalar descriptors, indices,
    texture snapshots, attachment LOADs and mirror refreshes are covered.
  - Checks that only compare a retained attachment's CPU baseline do not publish; a CPU change
    still takes the publication and reload path.
  - Optional buffer-range hints may skip pending words. The GPU feedback guard covers those reads.
  - Measured on the Mac: the compositor's slow mode (about 13 ms and 5 fence waits per submit)
    is gone, and every steady title submit has 12 fence waits instead of 12 or 18.
- **Amendment 2026-11-12 (ADR-019 step (e) slice E1, op-1y2.15.4, `docs/research/t8-adr019-e1.md`):
  resident attachments behind `OPGPU_MODE=resident`.**
  - Faithful mode (the default) is unchanged and byte-identical.
  - In resident mode, colour, depth, stencil and HTILE outputs become versioned native images at
    lazy boundaries. Guest RAM is written for eager consumers only: intercepted CPU reads, byte
    capture, RAM scanout of a flip, conflicting memory uses and budget pressure. Decision 4's
    stale CPU reads apply only to reads the backend cannot intercept.
  - Later draws restore or sample the native version; overlaps are checked by physical identity.
    Resident preparation reads go through the central read barrier, and completed resident
    versions that will publish are part of its pending set.
  - Measured on the Mac: resident mode is slower than faithful today (op-1y2.15.9). It stays
    opt-in.
- **Amendment 2026-11-12 (ADR-019 step (d), op-1y2.15.3, `docs/research/t8-adr019-d.md`):
  dependency intervals with one completion per host consumer.**
  - Draw work is sealed into dependency intervals. An interval keeps its commands, publication
    plans and owners without being submitted.
  - A host consumer, for example a CPU read, a label, EOP or a flip, completes the retained
    intervals together: one queue submission and one fence wait. Previously each interval waited
    on its own.
  - Every wait records its origin (call site, reason, interval, draw, overlap class), and
    `draw_batch` prints them as `wait_origins`.
  - Faults gate publication through the interval prefix. An earlier fault suppresses all later
    publications; a later fault never suppresses an earlier good one. A saved fault belongs to
    its preparation attempt and is cleared at submit end.
  - Imported depth and stencil planes are admitted as GPU-side plane sources, so they need no
    CPU snapshot.
  - The allocation budget counts real device allocations by identity: imported images,
    conversion buffers and snapshot buffers.
  - Faithful mode stays byte-identical to the base revision on the golden corpus.
  - Merged with open review debt under the merge rule in CLAUDE.md (owner decision 2026-11-12):
    two live-run GPU errors and two review findings, filed as `review-debt` beads.
- **Amendment 2026-11-12 (guest early return, ADR-019 decision 1 amendment, op-1y2.15.12,
  `docs/research/t8-early-return.md`): a GC submit or an ordinary flip returns at durable
  acceptance in the guest kernel.**
  - The ioctl returns when the kernel's per-context FIFO owns the request: validated metadata,
    bounded capacity, and memory, image and token authority. Return is not GPU completion and
    not a host acknowledgement.
  - A sleepable worker per context executes the FIFO in order. For each request it publishes
    the request's fixed MAP plan, then sends a synchronous C0 SUBMIT and waits for the terminal
    response. A submit with a flip is one ordered operation through POLICY, FLIP and the real
    FLIP_DONE. Labels, EOP and flip events appear only on real completion.
  - VM changes (UNMAP, protect, fork) close admission, drain the accepted prefix, and confirm
    UNMAP before backing is freed. Exec, exit and close retire old authority first.
  - Accepted work never needs new credit. Capacity limits refuse new work before acceptance; an
    unpublished C0 capacity refusal of accepted work is retried, never turned into a fault.
  - A fault found after the ioctl returned is delivered as a GPU exception. The image is
    poisoned, and later submits on it fail with EIO.
  - The wire protocol stays v1 (SPEC.md amendment of the same date). The backend is unchanged.
  - Measured on the Mac: the title's frame rate doubles (4.43 to 8.51 fps on the same backend).
  - Merged with open review debt (owner decision 2026-11-12): a copying-fork deadlock in
    pre-admission lock reacquisition (op-1y2.15.18).
- **Amendment 2026-11-12 (ADR-019 step (f) slices F1 and F1b, op-1y2.15.7,
  `docs/research/t8-adr019-f1.md`): an imported range index certifies mirror selections.**
  - A draw's bounded mirror selection is cached by MAP and import-layout identity.
  - An index counts, per readable MAP piece, the pages that are imported and resident.
  - When every selected readable byte is imported and resident, the selection is certified, and
    the per-draw compare of mirror pieces is skipped. Copied or non-resident pieces keep the
    old freshness path.
  - Certification proves geometry and residency only, never that guest contents are clean.
  - MAP, UNMAP and ATTR changes, residency changes and import-layout changes reset or rebuild
    the index.
  - The central read barrier and step (d) completion rules are unchanged: a certified selection
    never skips a needed completion.
  - Measured on the Mac in paired runs: title execute falls by about 20 ms per frame, and the
    title reaches about 12 fps instead of 8-10.
- **Amendment 2026-11-12 (texture idle budget, op-1y2.15.19, `docs/research/t8-overlap.md`):**
  - The idle texture cache's retention ceiling now comes from the device: the minimum of a
    quarter of the device-local heap budget and the recording budget, at most 1 GiB.
  - Within that ceiling the cache keeps the measured working-set high water plus one
    maximum-size texture.
  - On the Mac this removes per-frame texture recreation: title execute falls by about 6 ms
    per frame.
- **Amendment 2026-11-12 (eager submission of sealed intervals, ADR-019 decision 1,
  op-1y2.15.19, `docs/research/t8-overlap.md`):**
  - In faithful mode a sealed dependency interval is submitted to the GPU as soon as it is
    sealed and the queue has drained (`OPGPU_EAGER_SUBMIT=idle`, the default; `0` restores the
    old behaviour). Every wait stays where it is.
  - The join keeps the recovery order: observe all fences, restore the cancelled suffix
    backward, recover the failing prefix, resolve forward, then release labels and EOP.
  - A preparation read that may see bytes of an in-flight publication joins first. Faithful
    observables stay byte-identical.
  - Measured on the Mac: the title's typical frame falls from four display ticks to three,
    15.4 fps instead of 13.1.
- **Amendment 2026-11-14 (guest write tracking, ADR-020, S34 `op-1y2.3`,
  `docs/research/s34-write-tracking.md`):**
  - The backend may learn which guest-physical granules changed between submits from a private
    dirty tracker in our patched QEMU (HVF write protection, protect-then-harvest at submit
    ingress). Stores ordered before a submit are visible to it; stores racing with its GPU
    execution may be missed by that submit and invalidate the next one, as on a console.
  - A per-granule version ledger, fed by harvests and by the backend's own writes, lets faithful
    mode reuse a texture image, a retained attachment or a mirror range whose granules did not
    change. Unknown state takes the existing faithful path; tracking is opt-in until the
    implementation task qualifies it with a byte-oracle check mode.
  - Measured on the Mac (spike prototype): title submit 34.3 -> ~30 ms, texture re-uploads 5x
    fewer, ~0.15 ms per harvest, no missed write in ~36k harvests.

- **Amendment 2026-12-04 (guest completion budgets, op-49p.7):** a cold 18 s pipeline compile of one
  context's SUBMIT on the BC-250 timed out another context's 1 s control and killed the transport.
  - Budgets: SUBMIT, FLIP, CTX_DESTROY, MAP, UNMAP, PROTECT and VIDEOOUT_REGISTER/UNREGISTER/POLICY use
    `submit_timeout_ms` (60 s): they execute or drain GPU work on the single host publisher, or wait
    for the scanout reader's guest-RAM read of up to 128 MiB. CONTEXT_CREATE and unsupported commands
    keep `timeout_ms` (1 s). The paired SUM_SHM/SUM_RAM benchmarks use the 60 s budget; PING keeps 1 s.
  - Watchdog classes, increasing: controls, FLIPs, execution/drain/scanout invalidation. A published
    request renews its budget while a higher-class request, or an older one of its own class, is
    outstanding in any context (this covers a younger SUBMIT blocking delivery of an older FLIP_DONE),
    and whenever the host shows progress: a valid event matched to a live request (LABEL included) or
    an owned command-descriptor completion, even when another caller reaped it. Interrupts,
    notifications, RX replenishment, stale events and queue-1 input do not count.
  - The dependencies cannot form a cycle: with no progress, the oldest request of the highest active
    class exhausts its own budget and declares the transport dead, so a stuck host is still detected.
    Wire format, LABEL delivery, SUBMIT retirement and execution ordering are unchanged.
  - Accepted limit: in byte-capture debugging mode the publisher flushes GPU work before every command,
    so a control can still exceed its 1 s budget there.

- **Amendment 2026-12-04 (copy-path staging cost, op-49p.6):** on the BC-250 copy path one MAP
  metadata rebuild stalled a submit for 16 s: every changed 4-byte word became its own upload and the
  batch's redundant-write detection was quadratic. Metadata rebuilds keep the canonical CPU vector
  authoritative and report at most one upload span per changed 4 KiB metadata page, from its first
  changed word to its last. The Vulkan batch removes duplicate uploads and zero fills with an ordered
  interval index per buffer (O(N log N) bookkeeping plus payload comparisons), keeping whole-write
  invalidation and the draw knowledge reset of the old algorithm. The draw_batch phase reports
  upload_commands, clear_commands and redundant_writes_us; the redundancy timer is a subphase of
  staging_us and is not added to it. Mac A/B on the same Celeste scene: no fps change (4.7-4.8 fps
  against 4.8 on main).

- **Amendment 2026-12-04 (zero-copy guest RAM on Linux/RADV, op-49p.4):** the shared-alias contract
  also admits MESA_RADV on integrated AMD GPUs (vendor 0x1002). On Linux, QEMU RAM is
  `memory-backend-memfd,share=on,seal=on` when the selected opgpu advertises `ram_memfd_dma_buf=true`
  (older backends keep the file default; `OP_OPGPU_RAM=file` stays available). The backend exports each
  bounded, aligned RAM window through `/dev/udmabuf` and imports the dma-buf with
  `VK_EXT_external_memory_dma_buf` and `VK_KHR_external_memory_fd`, with no payload copy. The importer
  checks file extent, page alignment and seals (GROW and SHRINK, no WRITE or FUTURE_WRITE), intersects
  the buffer's memory types with `vkGetMemoryFdPropertiesKHR` and requires HOST_VISIBLE, HOST_COHERENT and
  HOST_CACHED; a write-combined-only match uses copies. Vulkan owns the fd only after a successful
  allocation. A startup alias probe on a sealed memfd (CPU write seen by a GPU read and GPU write seen by
  the CPU mapping, every byte of 64 KiB) must pass before imports are enabled; any failure logs its
  reason and selects copies, and `OPGPU_HOST_IMPORT=off` forces copies everywhere. Shared-file host
  pointers are not used on amdgpu (the kernel rejects file-backed userptr). On the MoltenVK contract a
  failed startup probe still fails construction. Windows are pinned on first use and released at device
  teardown after GPU completion. Measured on the BC-250 (CachyOS 7.3.7, Mesa RADV, KVM guest, 8 GiB):
  the probe passed and Celeste's title menu ran at 19.3 flips/s over 120 s in steady state (median
  interval 50.8 ms, median execute 0.9 ms). Mac gate 574/574; Mac A/B showed no fps regression.

- **Amendment 2026-12-05 (op-1y2.25): physical guest write ledger.**
  `graphics/transport/vhost` owns one shared physical generation ledger fed by
  the QEMU KVM/HVF source and backend host/GPU writes. `RamBacking::generation`
  checks the current physical range and source/table identity, subscribes it,
  and returns a known token only after harvest and with no live/pending writer.
  Revision/history are unknown while subscriptions are unharvested or writers
  remain. `native_textures` preserves content IDs on complete unchanged tokens;
  unknown generations keep the existing refresh path. This adds neither an
  opgpu wire-protocol extension nor a daemon, consistent with ADR-010.

  Check mode retains bounded exact byte baselines (128 MiB / 256 ranges, up to
  64 MiB per range) and never authorizes reuse; on mode has no generation byte
  scan. CPU writes, release scalars and virtqueue raw stores account both sides
  of mutation. Direct GPU colour/Z/stencil/HTILE destinations retain physical
  leases through observed completion, including across sealed intervals; failed
  completion leaves unknown. Host-mirror refresh also revokes device upload
  certificates immediately when bytes change or refresh fails, so a preparation
  retry cannot discard the only upload obligation. Existing dependency, alias,
  faithful/resident/verify, fault-prefix and publication rules remain authoritative.
  Default off and hardware qualification requirements are in ADR-020.
- **Amendment 2026-12-08 (S35 Little Nightmares, op-1y2.22, owner decision): blending on narrow
  float targets.** A GCN colour block converts a 32-bit export into a 16-bit float (or 11/10-bit
  float) target with `CB_COLORn_INFO.ROUND_MODE`; Little Nightmares and Mesa program
  `ROUND_TRUNCATE` for float formats. Without blending, the recompiled pixel shader performs that
  truncation itself, so the stored bits are exact. With blending, the conversion happens after the
  host's fixed-function blend, and Vulkan leaves its rounding undefined. The owner accepted this as
  a named gap (2026-12-08, option A): blended draws into RGBA16F, RG16F, R16F and B10G11R11 targets
  are admitted, and their stored value may differ from GCN by at most one unit in the last place of
  the target format per channel. Unblended narrow-float draws stay exact. `ROUND_MODE=0`
  (round-by-half) still refuses until its tie rule is measured. The gap is recorded in ADR-019.
  Widened the same day (owner decision, review debt op-8g1): the one-ulp bound covers finite,
  normal inputs and results only. NaN, infinities, -0.0, subnormal values and overflow in a blended
  narrow-float draw are unspecified within the gap, for both values of `CB_COLORn_INFO.SIMPLE_FLOAT`
  (0: IEEE special values, Little Nightmares; 1: zero factor gives a zero term, Mesa). Emulating
  either would need programmable blending.
- **Amendment 2026-12-09 (S35 Little Nightmares, op-1y2.22, owner decision): anisotropic
  threshold and bias.** Little Nightmares programs an 8x anisotropic sampler with
  `ANISO_THRESHOLD=0` and `ANISO_BIAS=0`. Vulkan has only `maxAnisotropy`, and host drivers choose
  their own threshold and bias, so the tap selection cannot be reproduced. The owner accepted this
  as a named gap: such samplers are admitted with `maxAnisotropy` set to the guest ratio, and the
  filtered value on surfaces at an angle may differ from GCN. The gap is recorded in ADR-019.
  The owner extended it the same day to mip level selection: anisotropic samples of BCn and plain
  mip chains run on the host sampler, which picks the level with its own LOD rounding, so bands at
  level boundaries may use the neighbouring level. Texel values of each level stay exact.
  Extended 2026-12-10 (owner decision) to explicit-level samples and shaped (cube, array, volume,
  `BASE_LEVEL`) views with an anisotropic sampler, as in UE4's reflection captures.
- **Amendment 2026-12-10 (S35 Little Nightmares, op-1y2.22, owner decision): depth compares on
  16-bit cubes.** UE4's point-light shadows take PCF compare samples of a `Z_16` cube. The
  reference is clamped to [0, 1] as GCN does for fixed-point depth, the compare runs on the host,
  and differences of filtered compares at cube face edges are an accepted gap recorded in ADR-019.
- **Amendment 2026-12-09 (S35 Little Nightmares, op-1y2.22, owner decision): sRGB render
  targets.** Little Nightmares' UE4 GBuffer pass writes six targets at once; slot 3 is
  `COLOR_8_8_8_8` with `NUMBER_SRGB`, blending off and FP16 exports. The GCN sRGB encoder's rounding
  is not documented and Vulkan leaves the sRGB encode's precision open, so the bits cannot be shown
  equal. The owner accepted a named gap: unblended draws into sRGB `8_8_8_8` targets are admitted
  using the host's sRGB format, and R, G and B may differ from GCN by at most one code (alpha exact).
  Blended sRGB draws keep their refusal. A console table of the encoder would close the gap. The gap
  is recorded in ADR-019.

- **Amendment 2026-12-09 (S35 Little Nightmares, op-1y2.22, owner decision): reads of killed
  quads.** After a pixel kill that does not narrow EXEC, lanes of fully killed quads still run on
  the host and may issue texture and buffer reads that GCN skips. The owner accepted this: such
  reads are admitted, writes, exports and LDS still require the lane to be out of EXEC, and a host
  fault in such a lane fails the draw by name instead of producing output. Recorded in ADR-019.

- **Amendment 2026-12-09 (S35 Little Nightmares, op-1y2.22, owner decision): pixel position Z and
  W.** Pixel shaders that read the interpolated depth (`POS_Z_FLOAT`) or clip W (`POS_W_FLOAT`) get
  the host's `FragCoord.z` and `1 / FragCoord.w`. Everything but the last bits of the
  interpolation is exact, and states where more could differ are refused by name; the owner
  accepted the 1 to 2 ulp difference as a named gap, recorded in ADR-019.

- **Amendment 2026-12-09 (S35 Little Nightmares, op-1y2.22, owner decision): pixel depth export
  into 16-bit depth.** The UE4 shadow depth pass writes depth from the pixel shader into a `Z_16`
  target. The GCN float-to-UNORM16 rounding of the depth block is undocumented, so the host's
  conversion is used; the owner accepted a difference of at most one UNORM16 code per pixel as a
  named gap, recorded in ADR-019. Only the `32_R` single-export, late-Z subset is admitted.

- **Amendment 2026-12-09 (S35 Little Nightmares, op-1y2.22, owner decision): counted uniform loops
  before the watchdog.** Until the GPU watchdog (op-3yj.4) exists, a shader loop is admitted only
  with a static termination proof: a uniform counter with a constant initial value, a constant
  step and a constant bound, and a single exit. Every other loop keeps its named refusal
  (`skipped_graphics_loop`). This keeps the rule that a guest shader cannot hang the host GPU.
  Widened 2026-12-10 (owner decision): the loop needs one counted exit with that proof (a branch
  on the counter's compare, or an EXEC test the proof shows to be empty exactly when the compare
  fails); further exits are allowed, because they can only end the loop earlier.
  Widened again 2026-12-10 (owner decision): a uniform loop whose bound is a scalar value read at
  run time (for example from a constant buffer), with a constant initial value and step, is
  admitted with a run-time check. The translated shader counts trips and leaves the loop at 4,096;
  a draw where any invocation reached that cap is failed by name instead of producing a result.
  The guest result of every draw that is not failed stays exact; no accepted gap is involved.

## Elements

| Element | Location |
|---|---|
| `gc` and `dce` drivers | `kernel/sys/compat/orbis/dev/gc` (submit, compute queues, doorbell page), `kernel/sys/compat/orbis/dev/dce` (VideoOut: port, buffers, flip, label area shared with the process); a flip from EOP links the `dce` token with the `gc` submit (S01) |
| Virtio driver (guest) | `kernel/sys/dev/virtio/opgpu` (module `opgpu.ko`, LOCAL_MODULES). Virtio device type 6 ("ioMemory"): stock QEMU accepts only types known by name (1–13, 16–41, 45; a free ID ends with an assertion), and 6 has no specification, no FreeBSD driver and no device in QEMU. The type is the tunable `hw.opgpu.virtio_id`; fallback 10 (opgpu-ping) |
| Protocol specification | `graphics/protocol/SPEC.md` |
| `opgpu` | `graphics/runtime` (binary `opgpu`: vhost backend, executor, MAP memory, display timing, scanout presenter and window) using the crates in `graphics/` ported from unemups4 |
| GFX7 tiling | `graphics/tiling` (`opgpu-tiling`): driven by the Liverpool `GB_TILE_MODE`/`GB_MACROTILE_MODE` table, addresses as in AddrLib (182 surfaces checked bit by bit against AddrLib from Mesa); the pitch is taken from the descriptor; pipe/bank swizzle, PRT and mips open (port 1) |
| PM4 decoder and shadow registers | `graphics/pm4` (`opgpu-pm4`): bytes + VA, memory through a trait, IB jumps returned to the caller; 0 unknown packets in 2.6 million packets from the console (Celeste, Little Nightmares); after `CLEAR_STATE` the context registers are "unwritten" until we have a PS4 state image (port 2) |
| Draw state | `graphics/drawstate` (`opgpu-drawstate`): a typed `DrawState` from the shadow registers and the draw packet, independent of the backend; a catalogue of 1,330 registers generated from Mesa `gfx7.json` (AMD/MIT notice); a missing register goes to an explicit `missing` list and never receives a silent default value; the mapping to host formats and topologies belongs to the backend (port 3). `drawstate::launch` decodes from the `*_PGM_RSRC*`, `COMPUTE_NUM_THREAD_*`, `SPI_PS_INPUT_*` and `VGT_PRIMITIVEID_EN` registers with which a wave starts (system SGPRs and VGPRs, workgroup, LDS); an input that cannot be decided goes to the `ambiguous` list instead of being guessed (port 8-0) |
| Surfaces | `graphics/surface` (`opgpu-surface`): CB/DB/T# → VA range, hardware format (without host mapping), `Layout` from `opgpu-tiling` for each mip level; mips and the 2D → 1D transition as in AddrLib; a non-zero base swizzle, MSAA and unsupported modes are rejected with a named reason (port 4) |
| GCN decoder (GFX7) | `graphics/gcn` (`opgpu-gcn`): all 17 encodings, 1,189 opcodes from the Sea Islands ISA guide with errata confirmed by LLVM and ACO; a named error instead of "unknown instruction"; oracle: 20,724 encodings from `llvm-mc -mcpu=gfx701` (LLVM does not disassemble GFX7, so the corpus is built by assembling); the interpreter and GCN → SPIR-V are the next pieces (port 5) |
| GCN control flow | `graphics/gcn::cfg`: program extent from the jump from offset 0 (GNM gives an address, not a length), whole-wave `s_cbranch_*` conditions as in the ISA guide (VCCZ = VCC == 0), the fetch shader call as a `Call` terminator without stitching streams, a region tree for SPIR-V; every unsupported shape is a named error (port 6) |
| GCN interpreter | `graphics/gcn::interp`: a 64-line wave on `cfg::Program`, whole-wave conditions, MODE (denormals, IEEE, DX10_CLAMP), memory through a trait, images through an `Images` trait (texel addressing and filtering belong to the texture unit, outside the guide); 591 opcodes with a page citation of the guide; test cases in `tests/data/interp_cases.txt` to be reproduced on PS4; 35 open semantic questions (port 7) |
| GCN → SPIR-V recompiler | `graphics/gcn-spirv` (`opgpu-gcn-spirv`, `rspirv`): one call per line, registers without default values, a narrow `HostAbi` belonging to the executor; 8a: SALU, `exp`, `v_interp`; 8b: VALU with per-line masks (`Spread`: Wave/Lane/Any; a line mask read as a value is a named error), the float policy from S21, a static check of register indexes against the allocation, an operand type table shared with the interpreter; 8c: control flow from the region tree, whole-wave jumps, VCC uniformity analysis, the per-line "narrowing only" model, an inlined fetch-shader call; 8d: SMRD and buffers by VA with the page table in the shader, formats, memory rules R-M1–R-M7, the wave error flag; the rest is a named `CompileError`; tests on MoltenVK (`spirv-val`, differential test with the interpreter) |
| Transport vhost-user (host) | `graphics/transport/vhost` (`opgpu-vhost`, Rust, libc only); on the QEMU side the device `vhost-user-test-device-pci` with our ID, guest memory `memory-backend-shm,share=on` (S09) |
| Local transport (bare metal) | `graphics/transport/local` (future) |
| AGC (M7) | `graphics/agc/` (future) |

## Tests

- GNM corpus: mesa-ps4 (RADV on libSceGnmDriver) and a port of VK-GL-CTS (6590 tests) generate known good
  PM4 streams through the original driver.
- Oracles: PM4 dumps from the console (`ps4-gnm-scrape`) and the GCN interpreter from unemups4.
- Integration: homebrew with orbsdk, then games.

## What we do not do

- We do not fork QEMU. On Linux we use stock QEMU. On macOS we need our own build (`--enable-vhost-user`,
  because Homebrew disables vhost-user outside Linux) with one patch from the ADR-011 register
  (`tools/qemu/patches/vhost-user-kick-pipe.patch`, 3 lines), until upstream accepts it (S09).
- We do not write a second renderer (Metal) or a second runtime.
- We do not put the PM4 decoder or the shader compiler into the kernel.

## Unknowns

- Closed: GPU ioctl, submit and flip S01 (`op-5ry.5`); direct memory and export of mappings S02
  (`op-5ry.6`); EOP and flip events in equeue S03 (`op-5ry.7`); vhost-user on macOS S09 (`op-5ry.13`);
  separation of the runtime from unemups4 S11 (`op-5ry.15`).
- Memory coherence: S10 (`op-5ry.14`), open.
- Draw execution, images (8e) and LDS (8f): op-xe1.6 and the `op-3yj` port beads.

## Sources

- mesa-ps4 `src/amd/common/ac_orbis_drm.c`, `src/vulkan/wsi/wsi_orbis.c`; ps4-mesa-docs `docs/PLAN.md`,
  `docs/research/01-submission.md`, `cts.md`.
- unemups4 `crates/gnm`, `crates/gcn`, `crates/gpu`, `core/src/tiling.rs`, `tools/ps4-gnm-scrape`.

**Amendment 2026-11-02 (S30, op-gjz.4):** audio does not need a second runtime beside opgpu. The VM's
audio sink is native sound(4) on QEMU's stock Intel HDA, with a WAV backend for objective checks and
CoreAudio for listening on the Mac. The audio sample clock is the device's, independent of frame pacing
and graphics fences. Carrying PCM over the opgpu transport is a fallback that needs a measured reason
(chapter 07 amendment of the same date).
