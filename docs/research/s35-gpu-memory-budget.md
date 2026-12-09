# S35: live GPU memory budget for the idle pools

2026-12-09. Target implementation on `fix/s35-gpu-memory-budget`. No architecture or
ADR files changed. No VMs, board jobs or pushes; the board was only read (sysfs,
kernel journal).

## Problem

Little Nightmares on the BC-250 (run ln20) stopped at t = 135 s: RADV printed
`Not enough memory for command submission` and the kernel journal has 908
`amdgpu ... *ERROR* Not enough memory for command submission!` lines within one
second, which is the amdgpu CS ioctl failing to validate the submission's BOs into
GTT. The board has 7 968 534 528 bytes of GTT (`mem_info_gtt_total`, and the TTM
`pages_limit` of 1 945 443 pages is the same 7.42 GiB) plus a 512 MiB VRAM carveout,
about 250 MiB of which the desktop uses.

The run had 25 guest import windows pinned (6.00 GiB). Every pool cap was fixed or
derived once from the heap budget at device creation, before any import: idle
buffers 1 GiB (`reuse.rs`), idle staging 32 MiB, idle depth and colour images
64 MiB each (`depth_image_pool.rs`), idle targets 256 MiB (`target_cache.rs`), idle
textures up to 1 GiB and recording admission 768 MiB to 1 GiB (both from the
creation-time heap budget, `texture.rs`, `batch.rs`). Together about 3.4 GiB, against
1.4 to 1.7 GiB of real headroom once the windows were in place. Until now the log had
no counter that showed any of this.

## Do imports count against the same memory? Yes, on RADV

- Kernel, `drivers/gpu/drm/amd/amdgpu/amdgpu_dma_buf.c`,
  `amdgpu_dma_buf_create_obj()` (torvalds/linux master, read 2026-12-09): a foreign
  dma-buf (our udmabuf) becomes an `ttm_bo_type_sg` BO created in
  `AMDGPU_GEM_DOMAIN_CPU`, then `bo->allowed_domains = bo->preferred_domains =
  AMDGPU_GEM_DOMAIN_GTT`. Validation for a CS places it in TT, so it occupies the GTT
  manager (`mem_info_gtt_used`) like any GTT allocation.
- Mesa RADV, `src/amd/vulkan/winsys/amdgpu/radv_amdgpu_bo.c`,
  `radv_amdgpu_winsys_bo_from_fd()`: the BO's `preferred_heap` comes from
  `ac_drm_bo_query_info`; with `AMDGPU_GEM_DOMAIN_GTT` set, the import's size is added
  to `allocated_gtt`, RADV's per-process GTT usage.
- Mesa RADV, `src/amd/vulkan/radv_physical_device.c`,
  `radv_physical_device_init_mem_types()` and `radv_get_memory_budget_properties()`
  (Mesa 26.3-devel; the APU branch is unchanged upstream): on an APU RADV exposes fake
  heaps, 2/3 of GTT + visible VRAM as a DEVICE_LOCAL heap and 1/3 as a GTT heap. Both
  budgets are cut from one `total_free_space = total_heap_size - max(internal usage,
  system usage)`; each heap's budget is its share of that plus its own internal usage.
  An APU's imports are in the GTT heap's `heapUsage`, and its `heapBudget` can exceed
  that heap's size.
- MoltenVK, `MoltenVK/GPUObjects/MVKDevice.mm` (KhronosGroup/MoltenVK main 5189f8de):
  on unified memory there is one DEVICE_LOCAL heap of system-memory size;
  `heapBudget[0]` is `MTLDevice.recommendedMaxWorkingSetSize` and `heapUsage[0]` is
  `MTLDevice.currentAllocatedSize`. Whether no-copy host-pointer buffers are in
  `currentAllocatedSize` was not established. The formula below does not depend on it.

What the BC-250 actually reports (Celeste and ln21 memory lines, below): this RADV
clamps each `heapBudget` to its heap size, while the 1/3 GTT heap's `heapUsage`
includes the imported windows and exceeds that size. Celeste at 36 fps with 18 windows
(4.5 GiB) showed GTT heap `2835132416/2835132416/5696913408` (size/budget/usage) and
device-local heap `5670273024/1690476544/84307968`: total budget 4.38 GiB below total
usage 6.74 GiB, while the game ran fine. The total budget is therefore not a limit on an
APU, and `sum(budget) - sum(usage)` is 0 although RADV still reports 1.6 GiB of
headroom on the device-local heap.

## First version and its regression

The first version also fed `budget - min(imported, usage)` into recording admission
and the texture ceiling. On Celeste that collapsed to 1 byte: the texture idle bound
became 0, every texture was evicted at every submit, and Celeste on the BC-250 fell
from 36.0 to 7.5 fps (bisected to that commit). The fix below scales only idle pools
and computes free space per heap.

## Formula (`graphics/vulkan/src/memory_budget.rs`)

From one `vkGetPhysicalDeviceMemoryProperties2` sample, with
`VkPhysicalDeviceMemoryBudgetPropertiesEXT` chained (the extension is now enabled
when supported):

- Heaps: on an integrated GPU or a single-heap device, all heaps; otherwise the
  largest DEVICE_LOCAL heap, as before. Each heap's budget is clamped to its size.
- `free = sum over heaps of max(budget - usage, 0)`. An over-committed heap counts 0
  and the others keep their share of the driver's free space; on a RADV APU that is
  at least the device-local 2/3 of RADV's total free space, so the estimate is
  conservative but never 0 while the driver reports headroom. Without the extension:
  `free = heap size - imported - idle`.
- `idle` = bytes the idle pools hold now (in the usage, and evictable).
- `reserve = recording admission limit + 128 MiB`, for the next recording interval and
  driver-internal allocations.
- `room = free + idle - reserve`, the bytes all idle pools may hold together.
- `scale = clamp(room / sum(ceilings), 1/8, 1)`; `cap = ceiling * scale` for buffer,
  staging, depth, colour, target and idle textures. At scale 1 every cap is exactly the
  old static value. 1/8 is the floor: warm caches survive, at a reuse cost.
- Never changed by the plan: recording admission and the texture device bound (both
  still from the creation-time heap budget), and the texture high-water working set,
  which the texture trim keeps even when the scaled cap is lower. Those images are
  needed again next submit, so evicting them adds re-uploads without lowering peak
  memory.

When it runs: at device creation (after the import probe), at the end of a submit
when 250 ms have passed or the imported bytes changed, and never per draw. A lowered
cap evicts LRU idle entries at once; idle entries have no command, framebuffer or
recovery owner, so this is the same destruction as an age or byte trim. Import
semantics are unchanged.

Worked numbers (tests in `memory_budget.rs`):

- Celeste, the sample above with 241 MiB idle: free 1.36 GiB, reserve 1.125 GiB, room
  482 MiB, scale 0.196. Every cap stays above what Celeste held idle in that log
  (buffer 200 vs 125 MiB, target 50 vs 22 MiB, texture 200 vs 109 MiB); recording
  admission stays 1 GiB.
- ln21 (Little Nightmares, 20 windows, 5.0 GiB): device-local heap
  `5670273024/1735761920/41697280`, 131 MiB idle. Free 1.58 GiB, room 594 MiB, scale
  0.24: idle caps total 594 MiB instead of 2.4 GiB.
- ln20-like (6 GiB imported, 1 GiB of own GTT buffers): the floor, idle caps 308 MiB.
- The 64 GiB Mac (MoltenVK budget 55.7 GiB, measured): scale 1 even with a 16 GiB guest
  imported whole, so every cap is today's.

## Reading the counters

Every 4096 commands the vhost summary adds one line:

```
opgpu: memory source=ext unified=true import_windows=25 import_bytes=6442450944
  import_failed_windows=0 heaps=0:host:SIZE/BUDGET/USAGE,1:local:SIZE/BUDGET/USAGE
  budget=.. usage=.. free=.. idle=.. reserve=.. room=.. scale_ppm=..
  plan_age_ms=.. refreshes=.. recording=CUR/CAP residency=CUR/CAP
  staging_live=CUR/CAP buffer=CUR/CAP staging=.. depth=.. colour=.. target=..
  texture=CUR/CAP
```

(one line in the log; wrapped here). `source=ext` means live
VK_EXT_memory_budget values, `heap_size` means none. `heaps=` is a fresh sample:
`size/budget/usage` in bytes per heap, at most VK_MAX_MEMORY_HEAPS entries. The fields
from `budget=` to `scale_ppm=` are the plan applied `plan_age_ms` ago; `budget` and
`usage` are sums for reference only (on an APU `budget` can be below `usage`, see
above), `free` is the per-heap figure the caps use. `scale_ppm` is
1 000 000 when nothing is constrained and 125 000 at the floor. Pool pairs are idle
bytes and the cap in force; `texture` is the budget the last trim applied, 0 before
the first submit. `recording` is in-flight bytes against admission. `residency` and
`staging_live` are the existing fixed limits, for scale.

A `phase=memory_budget` line is also printed when the plan changes import bytes or
moves the scale by 1/16 or more, with the caps and the number of entries evicted.
To check the diagnosis on the next board run: `import_bytes` plus the own usage in
`heaps=` should track `mem_info_gtt_used + mem_info_vram_used` minus the desktop.

## Tests

`memory_budget.rs`: Mac and pre-import BC-250 keep every static cap; the exact
Celeste numbers keep every cap above Celeste's idle bytes, recording admission at
1 GiB and the texture working set, even at the floor; ln21 and ln20 numbers shrink
idle pools; caps fall monotonically per window; idle bytes count as reclaimable room;
the floor holds at zero room; no-extension and discrete paths; refresh rate limit;
plan application evicts idle buffers and targets but not the active pair, and full
scale restores the static caps; the report line is bounded. `reuse.rs` and `target_cache.rs`:
lowered caps evict LRU and never exceed the configured ceiling. `texture.rs`: the
scale evicts stale images but not the working set, and the device bound still wins.
One ignored live test prints this host's line (run on the Mac, above).

## Follow-ups, not done here

- Import windows are 256 MiB and are never released. Smaller windows, or releasing
  windows the guest no longer maps, would pin less; both change when a range is
  importable, so they need their own task.
- Recording admission stays static (1 GiB on these hosts). When `free + idle` is
  below it, an interval can still fail at submission. Lowering it changes flush points
  on every host and needs a measured check (the first version showed the risk).
- The mirror heap (336 MiB) and native residency (256 MiB) limits stay fixed;
  they are shown in the line, not scaled.
- Discrete GPUs use one heap's numbers; not a target host.
