# S11: GPU runtime from unemups4 (and F4: dump replayer)

Spike `op-5ry.15` and foundation `op-5ry.4`. Data: 2026-10-17. Mac (M5 Pro, macOS 27, MoltenVK
from Homebrew, Vulkan 1.4.363), unemups4 @ `6774735`. Branch `spike/s11` from `f58ebdc`.

Labels:

- **MEASURED**: run here;
- **READ**: read in the unemups4 code, with references `file:line`;
- **ASSUMED**: a conclusion.

The entanglement analysis was read by a research agent; I built and ran the prototype myself.

## Summary

**The GPU code from unemups4 is suitable for a runtime, but after a refactor. For a standalone process
(`opgpu`) about 2–3 thousand lines of changes in unemups4 are needed; the prototype alone needed one
11-line fix.**

- **The GPU crates do not depend on the rest of the emulator** (READ, Cargo.toml + Cargo.lock):
  - `ps4-gnm`, `ps4-gcn` and `ps4-gpu` depend only on `ps4-core` and on each other;
  - nothing reaches `memory`, `kernel`, `libs`, `cpu`, `syscalls` or `loader`;
  - the whole coupling goes through about 8 global "seams" in `ps4-core` (`Registered<dyn T>`),
    which the host registers at start;
  - between the PM4 decoder and Vulkan there is already a clean boundary: a list `Vec<BackendCmd>`.
- **The prototype works on the Mac (MEASURED).** Our own dump (protocol messages and page images) contains
  the GCN VS and PS shaders from the unemups4 corpus, a vertex buffer with a V#, a display buffer and PM4. Path:
  1. `opgpu-replay` passes it to the `Executor` from `ps4-gnm`;
  2. the executor recompiles both GCN shaders to SPIR-V and sends 10 backend commands;
  3. `AshBackend` from `ps4-gpu` renders on **MoltenVK**, and flip presents the image.

  The pixel colour `ff 40 80 ff` is exactly the constant `flat_color_ps` (1.0, 0.25, 0.5, 1.0).
- **A real Celeste frame will not render**, because the console dumps (`data/celeste-real-dcb`,
  `ps4-gnm-scrape`) contain only DCB bytes. Shaders, buffers, textures and render targets are missing.
  The converter and the replayer pass all 600 Celeste submits through the real executor: 600 flips,
  5 draws and 1 EOP per frame. Draws are deferred because of missing memory.
- **Three blockers on the way to a clean runtime:**
  1. the assumption "guest address == host address";
  2. the fence policy tuned for games (by default it holds back labels);
  3. the Vulkan backend requires a window.

  The first blocker **contradicts chapter 09** (below). The GPU code also does not build on macOS
  without a fix in `ps4-core` (`guestwatch.rs`).

## First: contradictions with chapter 09

1. **Shared memory: the runtime reads process memory at its own addresses (READ, MEASURED).**
   - `IdentityMem` (`gnm/src/idmem.rs:20-77`, `get_host_ptr(a) == a`), the in-place PM4 view
     (`gnm/src/pm4/decode.rs:292-318`), labels (`exec.rs:9303-9345`), shaders
     (`exec.rs:2496,4021,4272,6251`) and `AshBackend` (`gpu/src/backend.rs:3779,4615,4683,5301`)
     assume host address == guest address.
   - In the emulator this is true. In `opgpu` as a separate process (vhost-user) it would mean mapping
     every GPU-visible page of the Sony process **at the same address** in the runtime process. On macOS arm64
     this is impossible:
     - everything below 4 GiB is `__PAGEZERO`, and Sony executables load at 0x400000
       (S04);
     - host libraries and heaps sit at random addresses. Measured: `0x2_0000_0000`,
       `0x7d_0000_0000` and `0x7e_4000_0000` were taken in successive runs of the prototype;
       `0xf0_0000_0000` succeeded 5 out of 5 times.
   - On Linux (Legion) it is easier, but there is still no guarantee.

   Conclusion: chapter 09 ("the kernel exports mappings VA → page") stands, but **the runtime must translate
   VA to an offset in the region** (change 1 below). This is not an option. The prototype mirrors VA
   only because it chooses the dump base itself.
2. **Shape of a submit (READ).** The executor accepts one DCB + CCB pair per submit
   (`SubmitRange`, `gnm/src/driver.rs:14`). `IT_INDIRECT_BUFFER` is tracked only on compute queues;
   on graphics it is logged as unsupported (`exec.rs:625-638`). "Submit (list of IBs)"
   from chapter 09 requires the runtime to follow IB chains on graphics (change 6). The draft 0 protocol
   therefore carries at most one DCB and one CCB.
3. **Fence (READ).**
   - Chapter 09 says: "after the signal opgpu writes the label and sends a completed fence".
   - unemups4 by default **holds back** the EOP/EOS labels and writes them only when it decides that the game
     is polling (`gnm/src/fence_policy.rs:188-270`). On top of that there are rescue paths for Little
     Nightmares (`throttle_completion.rs`, `chunk_retire.rs`, about 1.5 thousand lines in total).
   - For OpenProspero this must be replaced by a faithful write at completion (change 4).
   - Today every command list waits synchronously for its Vulkan fence (`backend.rs:3544-3563`).
     The label is therefore "after the GPU" trivially, but without parallelism.
4. **Presentation and CI (READ, MEASURED).**
   - `VulkanContext::new(window)` (`gpu/src/vulkan.rs:240`) always creates a window surface, so the backend
     has no headless mode. A Legion without a screen ("render to file" from chapter 09)
     requires change 5.
   - Presentation is driven by the window redraw event. In the prototype a flip from a dump did not give
     a present before the process ended; only two extra flips forced a read (`render.rs`).
5. **MoltenVK (MEASURED).** It works. Additionally, MoltenVK has `VK_EXT_external_memory_host`
   with `minImportedHostPointerAlignment = 16384`. This answers the "MoltenVK to be checked"
   from chapter 09 (coherence, S10): importing process memory without a copy is possible on the Mac too,
   and the 16 KiB granularity matches the Sony page (S07).
6. **Side path for embedded shaders (READ).** The HLE libSceGnmDriver binds "embedded" shaders
   outside PM4 (`tl.bind_embedded`, `libs/.../shader_bind.rs:194,213`). With the original Sony driver
   there is no such path, and it should not be in the protocol. The prototype does not use it.

## 1. Entanglement with the emulator

### Dependency graph (READ; `cargo tree` does not work, because the unemups4 workspace requires x86jit from `file:///home/mikolaj/src/x86jit`)

| crate | dependencies in the workspace | external dependencies |
|---|---|---|
| `ps4-core` | — | bitflags, libc, thiserror, tracing |
| `ps4-gcn` | ps4-core | rspirv 0.13, half, thiserror, tracing |
| `ps4-gnm` | ps4-core, ps4-gcn | tracing (deliberately without ash/winit) |
| `ps4-gpu` | ps4-core, ps4-gnm, ps4-gcn | ash 0.38, ash-window, gpu-allocator, winit 0.29, softbuffer, gilrs, crossbeam, rayon, half, rspirv |

There is no naga, shaderc or glslang: SPIR-V is emitted by rspirv.

Reverse dependencies (who reaches for the GPU):

- `ps4-libs` → `ps4-gnm`;
- `app/unemups4` → `ps4-gnm`, `ps4-gpu`;
- `ps4-memory` → `ps4-gnm` (dev only);
- the emulator kernel only through the seams from `ps4-core`.

### Contact points with the emulator

| Point | Mechanism | Depth |
|---|---|---|
| Memory read | `BoundedRead` (`core/src/bounded_read.rs:31`), 76 uses in gnm | wide, but uniform: one trait |
| "Identity" read | `IdentityMem`, `from_raw_parts` | about 15 places; **the main blocker** |
| Memory write | `WriteGuest` (`core/src/write_guest.rs:38`), labels through identity | narrow |
| CPU write tracking | `DirtySource` (`core/src/dirty.rs:25`), by default `AlwaysDirty` | one trait, optional |
| Memory release | `MemoryFreeSink::notify_free` | narrow |
| Threads | gnm has its own `gpu-timeline` thread; ps4-gpu has a display thread with the Vulkan device (`GpuCommand` channel) | self-contained |
| Completions | `CompletionSink {emit_label, submit_done}` (`gnm/src/engine.rs:111`) | trait, but the fence policy depends on equeue counters from the emulator kernel |
| VideoOut/flip | `VideoOutSink`, `PresentSink`, `DisplayBufferSource` | narrow traits |
| HLE libSceGnmDriver | `libs/src/libscegnmdriver/` (3033 lines): reading DCB/CCB tables, `driver().submit*`, `GpuTimeline::submit` | thin client of the public gnm API |
| Diagnostics | `guestwatch` (mprotect, SIGSEGV), `smoke`, about 53 `UNEMUPS4_*` switches and per-game visual hacks (`exec.rs:1901-1925`) | optional |

`KernelInterface` (`core/src/kernel.rs:30`) is not used by the GPU crates; the only exception is
`arena_bounds()` in `pm4/decode.rs:306`. From `VirtualMemoryManager` only
`get_host_ptr`, `read_bytes_ranged` and `write_bytes` are used.

### Minimal interface (draft)

```rust
/// What the runtime gets from the host (the kernel via the protocol, or the replayer).
pub trait ProcessMemory: Send + Sync {
    fn read(&self, va: u64, out: &mut [u8]) -> Result<(), Fault>;          // via MAP → backing
    fn write(&self, va: u64, data: &[u8]) -> Result<(), Fault>;            // labels, DMA_DATA
    fn host_ptr(&self, va: u64, len: u64) -> Option<NonNull<u8>>;          // import without a copy, stable while mapped
    fn mapping(&self, va: u64) -> Option<Mapping>;                         // base, len, attr (GPU-R/W, memory type)
}
pub trait DirtyTracker: Send + Sync {                                      // S10; none = everything dirty
    fn take_dirty(&self) -> Vec<(u64, u64)>;
}
pub trait GpuEvents: Send + Sync {                                         // → messages LABEL / SUBMIT_DONE / FLIP_DONE
    fn label(&self, ctx: u32, va: u64, value: u64, width: u8);
    fn submit_done(&self, ctx: u32, submit_id: u64);
    fn flip_done(&self, ctx: u32, videoout: u32, index: u32, arg: u64);
}
pub struct GpuRuntime { /* per-process context */ }
impl GpuRuntime {
    pub fn new(mem: Arc<dyn ProcessMemory>, dirty: Option<Arc<dyn DirtyTracker>>,
               events: Arc<dyn GpuEvents>, present: Present /* Window | Headless{png} */) -> Self;
    pub fn map(&self, m: Mapping); pub fn unmap(&self, va: u64, len: u64);   // MAP / UNMAP / ATTR
    pub fn register_videoout(&self, vo: u32, index: u32, buf: VideoOutBuffer); // VIDEOOUT_REGISTER
    pub fn submit(&self, submit_id: u64, ibs: &[Ib], flip: Option<Flip>);     // SUBMIT (+ FLIP)
}
```

Counterparts in unemups4:

- `BoundedRead` + `WriteGuest` → `ProcessMemory` (they already match);
- `DirtySource` → `DirtyTracker`;
- `CompletionSink` → `GpuEvents`, with the label write moving into the runtime;
- `VideoOutSink` + `PresentSink` → `register_videoout`/flip;
- `PresentSink::run_command_list` + `BackendCmd` remains the internal boundary gnm → backend.

The protocol that follows from this interface is in `graphics/protocol/SPEC.md` (draft 0):

- HELLO, CONTEXT_CREATE/DESTROY, MAP/UNMAP/ATTR/DIRTY, SUBMIT, FLIP, VIDEOOUT_REGISTER towards the
  runtime;
- LABEL, SUBMIT_DONE, FLIP_DONE, ERROR towards the kernel;
- dump format: the same messages plus page images, expected responses and reference images.

## 2. Prototype `opgpu-replay` (F4)

The code is in `graphics/tools/replay/`: its own crate on BSD-2-Clause, 956 lines of Rust. The unemups4 crates
are path dependencies through the link `graphics/third_party/unemups4`
(`graphics/tools/link-unemups4.sh`, in gitignore). Nothing from unemups4 is copied into the
repository, but the built binary is a GPL-3.0 combined work, until the owner changes the
licence (`graphics/third_party/README.md`).

| Command | What it does | Result (MEASURED) |
|---|---|---|
| `convert-scrape <dir> <out>` | `ps4-gnm-scrape` dumps → OpenProspero dump; each buffer under a synthetic VA (the console dump has no addresses) | Celeste: 600 submits, 2.4 MB of pages |
| `run <dump>` | only the PM4 decoder (`ps4_gnm::pm4::decode`) and protocol responses (LABEL from `EVENT_WRITE_EOP`, SUBMIT_DONE, FLIP_DONE) | Celeste: 5 draws and 1 EOP per frame, 1800 responses (600 LABEL) |
| `make-triangle <corpus> <out>` | synthetic dump: `passthrough_vs.sb` and `flat_color_ps.sb` from the unemups4 corpus (the authors' own shaders, read at run time), V#, 3 vertices, a 256×256 BGRA8 display buffer, PM4 with `SET_SH_REG`/`SET_CONTEXT_REG` (CB_COLOR0, viewport, scissor), `DRAW_INDEX_AUTO`, flip | 7 records, 320 KiB |
| `exec <dump>` | real `Executor` from `ps4-gnm`; maps the dump regions at their VA, registers the `BoundedRead`/`WriteGuest` seams, writes the `BackendCmd` lists | triangle: `CreateRenderTarget CreatePipeline BindPipeline CreateBuffer UploadBuffer BindStorageBuffer SetRenderTarget SetViewport SetScissor DrawAuto`; Celeste: 600 flips, 0 lists (draws deferred, no shader memory) |
| `render <dump> <png>` | as `exec`, and the sink is `GpuManager` from `ps4-gpu` (`AshBackend`, winit window, MoltenVK); PNG from a read of the backend's swapchain | triangle in colour `ff 40 80 ff` (`flat_color_ps`), `kind=Videoout fmt=B8G8R8A8Unorm`, `videoout_drawn=true` |

Running on the Mac requires `DYLD_LIBRARY_PATH=/opt/homebrew/lib` so that ash finds
`libvulkan.dylib`. Full pipeline:

```sh
graphics/tools/link-unemups4.sh                        # UNEMUPS4=<checkout with macOS fix>
cd graphics/tools/replay && cargo build
opgpu-replay make-triangle $UNEMUPS4/crates/gcn/tests/corpus tri.opgpu
DYLD_LIBRARY_PATH=/opt/homebrew/lib opgpu-replay render tri.opgpu frames/
```

Errors found along the way:

- Page images can arrive after the `MAP` message, so the replayer fills the mapping at a later page record.
- Without `VIDEOOUT_REGISTER` and `CB_COLOR0_*` pointing to the flip buffer, the presentation is a black screen.
- A flip from a dump did not manage to trigger a window redraw before the process ended.

### What is needed for a real Celeste frame

The console dump must contain the memory that PM4 addresses: shaders `.sb` (`SPI_SHADER_PGM_*`),
V# and T# descriptors, vertex and index buffers, textures (`0x9afc28000` etc.), render targets
and labels, and in addition the real VAs of the DCB buffers. The `ps4-gnm-scrape` plugin already has
`VBUF` records with the base address (dumps `dumps/scrape2`, 191 MB). Shaders and textures are missing.
The simplest route is to extend the plugin to dump the pages indicated by PM4 (proposal for a bead).

### Regression test (seed)

The dump format has records with an expected response and an expected image, but comparison is not
implemented yet. A window-less mode is also missing (change 5). This is the next step of F4.

## 3. Numbers

### unemups4 code that would go to `opgpu` (READ, `wc -l`)

| crate | src | tests |
|---|---|---|
| `ps4-gnm` | 26 545 | 21 517 |
| `ps4-gcn` | 28 964 (including the interpreter 5278, used only as a test oracle) | 26 823 |
| `ps4-gpu` (lib) | 12 339 | 989 |
| `ps4-core` (GPU part: `gpu.rs` 2730, `tiling.rs` 894, `memory.rs`, seams) | about 5 000 | — |
| **Total runtime core** | **about 70 thousand** | about 50 thousand |

The `ps4-gpu` tool binaries (5.6 thousand) are optional.

### OpenProspero glue (MEASURED)

| File | Lines |
|---|---|
| `protocol.rs` | 258 |
| `main.rs` | 196 |
| `run_exec.rs` | 145 |
| `synth.rs` | 108 |
| `guest.rs` | 86 |
| `scrape.rs` | 85 |
| `render.rs` | 78 |
| **Rust total** | **956** |
| `SPEC.md` | 89 |

The target `opgpu` with the vhost-user transport is an estimated additional 1.5–2 thousand lines (ASSUMED).

### Changes in unemups4 (for the relicensing and refactor plan)

| # | Change | Size |
|---|---|---|
| 0 | **Build on macOS:** `core/src/guestwatch.rs` reads `uc_mcontext.gregs` (Linux only) and passes the wrong type to `mincore`. Fix: `cfg(target_os = "linux")` and a cast (done in the clone `~/src/orbkit-dev/unemups4-s11`, patch in `obj/unemups4-s11-macos.patch`). | 11 lines |
| 1 | **Removal of the assumption guest VA == host VA:** `IdentityMem` replaced by translation through `ProcessMemory::host_ptr`; PM4 view, labels, shader resolution, `cs_ring`, the `get_host_ptr` places in `AshBackend`. **Mandatory for `opgpu`.** | S–M (about 15 places, about 300 lines) |
| 2 | A narrow memory trait instead of `VirtualMemoryManager` in `ShaderProvider`, `ResourceCache` and `AshBackend::new`/`run_display_loop` | M (about 40 signatures plus mocks in tests) |
| 3 | Seams attached to the instance instead of global (`bounded_read()`, `TIMELINE`, `driver()`, `cs_ring::QUEUES`, `fence_policy::POLICY`); needed for several Sony processes on one runtime | M–L (about 150 places, mechanical) |
| 4 | A faithful label write instead of `fence_policy`; removal of `throttle_completion`/`chunk_retire` and of the equeue counters from `core/src/gpu.rs` | S to rewire, about 1.5 thousand lines to remove |
| 5 | Presentation without a window: `VulkanContext` without a surface, offscreen target plus PNG; the winit, softbuffer and gilrs loop in a separate frontend crate | M (about 500–800 lines; the window-less code already exists in the `tex_quad`/`layer_quad` binaries) |
| 6 | `IT_INDIRECT_BUFFER` chains on the graphics queue | S–M |
| 7 | Split of `ps4-core` into GPU types and the rest of the emulator | S–M (mainly moving files) |
| 8 | The embedded-shader side path as an explicit API or removal | S |
| 9 | Removal of the HLE-only parts (`pm4::emit`, `GnmDriver`), per-game diagnostics and `UNEMUPS4_*` switches (or moving them behind a feature) | S–M |

Minimum for a clean library: changes 0, 1, 2, 4, 5 and 7, about 2–3 thousand lines of changes. Minimum for a
prototype with a VA mirror: only change 0.

## Steps on the Legion

Without a screen `render` cannot run today, because change 5 is needed. `exec` and `run`
work:

```sh
cargo build
opgpu-replay make-triangle … && opgpu-replay exec tri.opgpu
```

On Linux `ps4-core` builds without fix 0. Rendering with a window (X/Wayland) through RADV/lavapipe
should be checked once there is a screen or change 5 (ASSUMED that it works as on the Mac).

## What is measured and what is assumed

- Measured (Mac):
  - build of the GPU crates with fix 0;
  - conversion and decoding of the 600 Celeste submits;
  - executor runs (Celeste and the triangle);
  - rendering of the triangle through MoltenVK with the expected colour;
  - `VK_EXT_external_memory_host` in MoltenVK;
  - address collisions with the VA mirror.
- Read: the dependency graph, contact points, sizes, the call chain (agent's report,
  references in the text).
- Assumed: the size of the `opgpu` transport; behaviour on Linux.

## Time

About 2.5 hours against a limit of 4 days.
