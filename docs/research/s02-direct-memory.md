# S02: direct memory and flexible memory on PS4 11.00

Spike `op-5ry.6`. Date: 2026-10-17. Mac (M5 Pro), QEMU TCG, FreeBSD `stable/15` @ `03d26200a599`, branch `spike/s02` from `b2c1425`.

Labels:

- **MEASURED**: measurement (orbsdk on the console, ATL-88, VM run).
- **READ**: read in the local disassembly of `libkernel.sprx` 11.00 or in FreeBSD sources.
- **ASSUMED**: conclusion that has not been checked.

Addresses are virtual addresses of `libkernel.sprx` 11.00 and serve only as references. The description is in our own words, without code and Sony bytes.

## Result in brief

**Direct memory entirely from `sys/compat`: yes.** No hook in `vm` is needed. The spike's hypothesis is confirmed:

- allocation, release and queries are ioctls on `/dev/dmem0..2` (READ);
- mapping is an ordinary `mmap` (477) on the fd of this device with an offset equal to the "physical" start of the allocation (READ);
- the memory type is an attribute of the allocation.

The prototype (`sys/compat/sce/sce_dmem.c`, `sce_vm.c`) uses only FreeBSD KPI: `cdevsw` with `d_mmap_single`, `vm_pager_allocate(OBJT_PHYS)`, `vm_object_set_memattr`, `vm_map_remove` and `vm_object_page_remove`.

**Flexible memory budget: 448 MiB, ASSUMED.**

- This is the value from unemups4.
- It agrees with 439 MiB free at `main`, which orbsdk measured through `sceKernelAvailableFlexibleMemorySize` (MEASURED).
- The total value has not been measured by anyone; experiment E2 does it.

**VM:** `tests/orbis/run.py` gives **35/35** (MEASURED). This is the 34 existing checks and the `dmem` image with 46 checks. Two old checks changed their expectation, because the Sony bits now have a meaning (point 6).

## 1. Initialization (READ, one-time function 0x16ff0)

Every direct memory function first calls `pthread_once` with the function 0x16ff0. This function does, in order:

1. Through `sysctlnametomib` it stores the MIBs of `vm.ps4dev.trcmem_total` and `vm.ps4dev.trcmem_avail` (trace memory). Absence is not an error.
2. It calls **586** with the argument −1. The result (0…2) is the direct memory "container" of the process; it stores it in 0x5803c. Error: message "failed to choose direct memory pool" and `exit(1)`.
3. It opens `/dev/dmem0`, `/dev/dmem1` and `/dev/dmem2` (`O_RDWR`), all three. The fd with the number of the container becomes the main fd (0x58038). Error opening the main one: "failed to open default direct memory device" and `exit(1)`.
4. ioctl **0x4008800a** (8 B output) on the main fd gives the pool size. It is returned by `sceKernelGetDirectMemorySize`. On the console it is 0x120000000 (MEASURED, orbsdk doc-8). Error: "failed to initialize direct memory" and `exit(1)`.
5. `blockpool_open` (653). Error gives only a message.

Conclusion: libkernel does not start without 586 and without the three devices `/dev/dmem0..2`.

## 2. ioctl of the dmem devices (READ)

Group 0x80. Direction according to FreeBSD: 0xc0 = in/out, 0x80 = in, 0x40 = out (point 7).

| Command | Export | Argument |
|---|---|---|
| 0xc0288001 | `sceKernelAllocateDirectMemory` (0x175d0), `AllocateTraceDirectMemory` | `{u64 start (output: offset “physical”), u64 end, u64 len, u64 align, u32 type}`; libkernel checks nothing, the kernel validates everything |
| 0xc0288011 | `AllocateMainDirectMemory` | the same layout (ASSUMED) |
| 0xc0288010 | `AllocateDirectMemoryForMiniApp` | the same layout (ASSUMED) |
| 0x80108002 | `ReleaseDirectMemory` (0x17800) | `{u64 start, u64 len}` |
| 0x80108015 | `CheckedReleaseDirectMemory` (0x17890) | `{u64 start, u64 len}` |
| 0xc0208004 | `GetDirectMemoryType` (0x17c50) | `{u64 offset; output: u64 start, u64 end, u32 type}`. errno 2 → 0x80020002, 22 → 0x80020016 |
| 0xc0208016 | `AvailableDirectMemorySize` (0x18fa0) | `{u64 start (output: offset), u64 end, u64 align, u64 size (output)}` |
| 0x80288012 | `DirectMemoryQuery` (0x18b20), `…ForId` | `{u32 container, u32 flags, u32 0, u64 offset, u64 info pointer, u64 info size}`; the kernel writes info through the pointer |
| 0x4008800a | `GetDirectMemorySize` (initialization) | `u64` output |
| 0xc018800d | (0x18710) | `{u64, u64, u32}` |
| 0xc018800e | `Suspend/ResumeDirectMemoryRelease` | 24 B |
| 0xc018800f | `ProtectDirectMemory[ForPID]` | 24 B |
| 0xc010801a, 0x2000800b | `ReserveSystemDirectMemory`, `ClearGameDirectMemory` | outside the scope of a game |

## 3. Direct memory mapping (READ, common function 0x17990)

`sceKernelMapDirectMemory(addr*, len, prot, flags, start, align)` and `MapNamedDirectMemory` (the same, later **588** with a name) call 0x17990 with the container number. This function:

- returns 0x80020016 when:
  - the container > 2;
  - the flags contain anything outside `0x10 | 0x80 | 0x400 | 0x200000 | 0x400000`;
  - `align` is not a power of two;
  - `prot` contains anything outside `0x37` (CPU R/W/X, GPU R/W);
  - any of `addr`, `len`, `start`, `align` is not aligned to 16 KiB;
- with `MAP_FIXED` and `addr = 0`:
  - a newer SDK (version > 0x16fffff) gets 0x80020016;
  - an older one gets the warning "map(addr=0, flags=MAP_FIXED)", and the flag is removed;
- with `addr = 0` as a hint it gives:
  - 0x880000000, when the calling code lies in the window 0x8_0000_0000 (return address);
  - otherwise 0x200000000;
  - 0, when the bit in the global 0x8e488 is set;
- removes the bit 0x400 (it is a flag of libkernel itself);
- adds `MAP_SHARED` and `MAP_ALIGNED(log2(max(align, 16 KiB)))`;
- calls **`mmap(477)` on the dmem fd with `offset = start`**:
  - offsets 0x3000000000…0x301fffffff go through the fd `/dev/dmem2`;
  - all others through the container fd;
- in container 1 (under some conditions) it takes another route: `sceKernelMapDirectMemory2` → **628** (`mmap_dmem`, with the memory type in the argument).

The spike's hypothesis is confirmed: direct memory is an ioctl of the device plus an ordinary `mmap` on the fd of this device. The memory type is an attribute of the allocation (ioctl), not of the mapping. Only `sceKernelMtypeprotect` (379) changes it.

## 4. Flexible memory (READ, MEASURED)

- `sceKernelMapFlexibleMemory(addr*, len, prot, flags)` (0x17340):
  - `len` ≥ 16 KiB and aligned to 16 KiB;
  - flags only from `0x10 | 0x80 | 0x400000`, `prot` only from `0x37`; otherwise 0x80020016;
  - address hints as above;
  - the call is `mmap(hint, len, prot, flags | MAP_ANON, -1, 0)`, **without `MAP_SHARED`
    and `MAP_PRIVATE`**.
- `sceKernelReleaseFlexibleMemory(addr, len)` (0x17450): alignment to 16 KiB, then **`madvise(addr, len, 5)`** (`MADV_FREE`). It is not `munmap`: the mapping stays, and the pages return to the budget (ASSUMED: the Sony kernel subtracts them from the budget).
- `MapNamedSystemFlexibleMemory` adds 0x2000 (`MAP_SYSTEM`, system budget).
- Budget:
  - `sceKernelConfiguredFlexibleMemorySize` reads the sysctl `vm.budgets.mlock_total`;
  - `sceKernelAvailableFlexibleMemorySize` reads `vm.budgets.mlock_avail`, subtracts 1 MiB and rounds down to 1 MiB.
- Numbers:
  - 439 MiB free at `main` in every crt variant of orbsdk (MEASURED, doc-19, through `AvailableFlexibleMemorySize`);
  - one title got 427008 KiB = 417 MiB in total (MEASURED, doc-25);
  - unemups4 assumes 448 MiB (READ).
  The total 448 MiB minus what the libraries take before `main` gives 439–440 MiB. This fits the rounding in `mlock_avail` (ASSUMED). Nobody has measured the value of `mlock_total`; E1 does it.
- `sceKernelSetGameDirectMemoryLimit` writes `kern.dmem.game_budget_limit`.

## 5. Other calls (READ)

| Export | Call |
|---|---|
| `sceKernelReserveVirtualRange(addr*, len, flags, align)` | `mmap(addr, len, 0, flags \| 0x101 \| MAP_ALIGNED, -1, 0)`; 0x100 is range reservation, the counterpart of FreeBSD's `MAP_GUARD` |
| `sceKernelMtypeprotect` | 379, arguments unchanged |
| `sceKernelVirtualQuery` / `VirtualQueryAll` | 572 / 674, arguments unchanged |
| `sceKernelQueryMemoryProtection` | 547 |
| `sceKernelBatchMap[2]` | 548 |
| `sceKernelEnableDmemAliasing` / `…2` | 643 with argument 2 / 1 (another copy: 4) |
| `sceKernelMemoryPoolCommit/Decommit/Batch/Move` | 654 / 655 / 657 / 673 |
| `sceKernelMemoryPoolExpand` | ioctl 0xc020a801 on the fd from 653: `{u64 len, u64 start (output), u64 end, u32 MAP_ALIGNED}` |
| `sceKernelMemoryPoolGetBlockStats` | ioctl 0x4010a802 (16 B output) |
| `sceKernelJitCreateSharedMemory` / `…Alias` | 533 / 534 |

ATL-88 assigns to the family `sceKernel*DirectMemory` a broad set of syscalls (open, ioctl, mmap and everything that initialization reaches, MEASURED). There is no syscall of its own for allocation: allocation is an ioctl.

## 6. Prototype

### Files

| File | Content |
|---|---|
| `compat/sce/sce_dmem.{c,h}` | devices `/dev/dmem0..2`, pools, ioctls from point 2, `d_mmap_single`, 586, 643 |
| `compat/sce/sce_vm.c` | 477: translation of Sony bits, flexible budget; 73/74: ranges and GPU bits; 572; sysctl `vm.budgets.mlock_*` |
| `compat/sce/sce_dynlib.{c,h}` | fields in `sce_proc`, freed at exit and `exec` |
| `compat/orbis/syscalls.master` | 5 `open`, 54 `ioctl`, 75 `madvise` (FreeBSD), 572, 586, 643 (Sony) |
| `contracts/orbis/syscalls.toml` | records 5, 54, 75, 572, 586, 643; description of 477 |
| `tests/orbis/images/dmem.c`, `run.py`, `build.py` | VM test |

### Design

- **Pool per process and unit.** Unit 0 has 0x120000000 B, units 1 and 2 are empty (ASSUMED). Allocations are a sorted list with granularity 16 KiB. Choosing the place is first fit with alignment. `Available` returns the largest free hole (ASSUMED).
- **Pages.** There is one `OBJT_PHYS` object per memory type, for the whole pool, created lazily. Its `memattr` is the cache mode of the type: 3 (`WC_GARLIC`) → write-combining, the rest → write-back (ASSUMED for types other than 0, 3 and 10). The offset means the same thing in every object, and only the object of the allocation's type gives pages. There is no physical contiguity. Chapter 05 still says that the "physical" address is the offset in the pool, and the GPU runtime reads through mappings.
- **`d_mmap_single`:**
  - the range must lie in allocations of one type, otherwise `EINVAL` (ASSUMED);
  - a second mapping of the same range without 643 gives `EBUSY` (ASSUMED);
  - the check goes over the map entries of the process with this object;
  - `vm_mmap_cdev` rejects `MAP_PRIVATE` (libkernel always gives `MAP_SHARED`).
- **Release:**
  - unmaps the range from the process (`vm_map_remove` over the entries with the pool object);
  - removes the pages, so a new allocation reads zeros;
  - splits allocations when the middle is released;
  - `CheckedRelease` of a hole gives `ENOENT`, an ordinary `Release` of a hole passes (ASSUMED).
- **477, translation of Sony bits:**
  - `prot` 0x10/0x20 (GPU) are removed and stored in the process ranges for the `MAP` export (chapter 09);
  - 0x80 with `MAP_FIXED` gives `MAP_EXCL`; without it, it is skipped;
  - 0x100 is `MAP_GUARD` (reservation; `SHARED`/`PRIVATE`/`ANON` are removed);
  - 0x2000 is `MAP_SYSTEM`: a mapping outside the game budget;
  - 0x200000 and 0x400000 are skipped (ASSUMED: placement hints).
- **Budget:**
  - flexible = anonymous, not `MAP_GUARD`, not `MAP_SYSTEM`;
  - exceeding gives `ENOMEM` (ASSUMED);
  - with `MAP_FIXED` the difference against the replaced ranges is counted;
  - `munmap` (73) returns the budget;
  - `madvise(MADV_FREE)` (75) does not return the budget (ASSUMED; E2 B4 checks the console);
  - the value is set by the sysctl `debug.sce_flexible_budget`;
  - `vm.budgets.mlock_total`/`mlock_avail` show it to the process.
- **572:**
  - the map entry at the address (with flag 1: the next one);
  - the type and the "direct" bit from the mapping object, so it is a real attribute, not a write;
  - the GPU and "flexible" bits from the process ranges;
  - `committed` = not `MAP_GUARD`; `stack` = `GROWS_DOWN`;
  - the layout of the structure (0x48 B) is ASSUMED; E1 D3 prints the console one.
- **586(−1)** returns 0 (ASSUMED). Setting the container gives `EPERM` with a log.
- **643** enables aliasing for the process, regardless of the argument.

### Result in VM (MEASURED)

`tests/orbis/run.py`: **35/35**. "S02 dmem" is 46 checks:

- 586, three devices, pool size;
- allocation and its errors:
  - 4 KiB → `EINVAL`;
  - alignment 4 KiB and 48 KiB → `EINVAL`;
  - type 11 → `EINVAL`;
  - 8 GiB → `EAGAIN`;
- type, query with flag 1, `Available`;
- mapping with GPU bits, read and write, 572 (direct, type 3 from the object, GPU bits, offset);
- aliasing: `EBUSY`, then 643 and the same bytes under the second address;
- mapping a hole, through a hole and private → `EINVAL`;
- release unmaps, and a new allocation reads zeros;
- `CheckedRelease` of a hole → `ENOENT`, split when the middle is released;
- budget:
  - 448 MiB, and `mlock_avail` drops by 400 MiB;
  - another 100 MiB → `ENOMEM`, but with `MAP_SYSTEM` it passes;
  - `munmap` returns the budget;
- 0x80 + `MAP_FIXED` over a mapping ends with an error;
- `madvise`;
- reservation through 0x100 is "unbacked" in 572, and `MAP_FIXED` in it works.

Changed expectations of old checks (the Sony bits now have a meaning):

- `syscalls.c` checks the unknown bit `prot` 0x40 instead of 0x10;
- `run.py` looks for "unsupported mmap: prot 0x41";
- `pages.c` checks that 0x2000 (`MAP_SYSTEM`) maps.

### What is missing

- 379 `mtypeprotect` (changing the type requires moving pages between objects).
- 588 range names, 628 `mmap_dmem`, 547/548, memory pools 653–657/673.
- Ioctls `0xc0288010`/`11`, `0xc018800d..f` and trace memory.
- A pool shared by `fork` (the child inherits the `MAP_SHARED` mapping, and a release in the parent removes the pages without unmapping them in the child).
- The budget check is not atomic with `kern_mmap` for two threads.

## 7. Correction of S01

In `docs/research/s01-gpu-videoout.md` the legend of the ioctl direction is reversed. In FreeBSD `IOC_OUT` = 0x40000000 (the kernel copies to the user), and `IOC_IN` = 0x80000000. The correct form is therefore: 0xc0 = in/out, **0x80 = in, 0x40 = out**. Examples from S02: 0x4008800a (pool size, output) and 0x80108002 (release, input). The S01 tables with command numbers are correct. Only the description of the direction changes.

## 8. Experiments on the console

They build with the ps4-abi rules (`build_payload`; MEASURED: 12 424 and 11 320 B, without relocations and without writable bytes).

- `s02_dmem.c` (E1):
  - D1: 586(−1) and the pool size;
  - D2: error codes of allocation (4 KiB, alignment 4 KiB and 48 KiB, type 11, 8 GiB, start 4 KiB);
  - D3: allocation of type 3, mapping 0x33, raw 9 qwords from 572;
  - D4: a second mapping without aliasing;
  - D5: type of a hole, `CheckedRelease` of a hole, `Query` with flag 1;
  - D6: release of a mapped range, 572 after it, zeros after a new allocation.
- `s02_budget.c` (E2):
  - B1: `Configured`/`Available`;
  - B2: `MapFlexibleMemory` in 16 MiB steps until an error (measured budget and error code);
  - B3: `MAP_SYSTEM` over the budget;
  - B4: whether `ReleaseFlexibleMemory` returns the budget.

Order: E2, then E1.

## 9. Open questions

1. Flexible budget on 11.00 for a homebrew process and the error code after exceeding it (E2).
2. Error codes of allocation, mapping and release (E1 D2, D4, D5).
3. Whether release unmaps (E1 D6) and whether `madvise(MADV_FREE)` returns the budget (E2 B4).
4. Layout of 572 (E1 D3) and the names of types 1, 2, 4–9.
5. Which container the game gets (586) and what is in pools 1 and 2.
6. Meaning of 0x200000 and 0x400000.

## Steps on the Legion

`ACCEL=kvm python3 tests/orbis/run.py`.

## Time

About 4 hours (including an interrupted first attempt) against a limit of 4 days.
