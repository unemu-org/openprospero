# T1: Sony memory calls — GPU protection bits, 379 and the memory pool (op-gf6.8)

Scope: Orbis (PS4 11.00) processes only. Before this change the title start path
(`docs/research/s98-17-eboot-blockers.md` section 21, gate group `title`) logged
`failed to initialize blockpool: Function not implemented` (653 `blockpool_open` → `ENOSYS`) and got
`EINVAL` from 74 `mprotect(0xfe0000000, 0x10000, 0x10)`. Neither was fatal for hello601, but both
send libraries down error paths the console never takes.

Evidence classes as in `docs/research/m3-authinfo.md`: **READ** (disassembly of the decrypted 11.00
modules, read-only, outside the repository; no Sony code or disassembly is reproduced here, only
module and address), **MEASURED** (PS4 11.00 console), **ASSUMED**. There is no console measurement
of any call in this note; every edge behaviour below is provisional.

## Evidence

| What | Evidence |
|---|---|
| 653 is called once, with 0, by libkernel's direct-memory initializer | READ libkernel 0x16ff0 (the `pthread_once` body of every `sceKernel*DirectMemory*`): after the size ioctl on the selected `/dev/dmem` fd, `call 0x2350` (653 stub) with `edi = 0` at 0x17244; the result goes to the global 0x580b0; on -1 it only prints the diagnostic (0x17254-0x1727e) |
| The fd at 0x580b0 is the pool's handle | READ: `sceKernelMemoryPoolExpand` 0x19d80 → ioctl(fd, 0xc020a801, 32-byte INOUT), `sceKernelMemoryPoolGetBlockStats` 0x19e80 → ioctl(fd, 0x4010a802, 16-byte OUT), `sceKernelMemoryPoolReserve` 0x19f30 → 477 mmap(addr, len, prot **0x33**, flags \| **SHARED** \| ALIGNED(log2 align), **fd**, 0) |
| Expand payload | READ 0x19d80: `{u64 len @0, u64 search start @8, u64 search end @16, u32 log2(align) << 24 @24}`; alignment must be a power of two (else 0x80020016 in userspace); on success the wrapper returns the u64 @8 as the physical (direct) offset; the kernel returns the carved offset, which is the jail/unit token (2026-11-02, op-gf6.7.4: tokens are the backing offsets) |
| Stats payload | READ 0x19e80: 16 bytes out, copied as `min(size, 16)` to the caller. Four `int32` counters (available flushed, available cached, allocated flushed, allocated cached): order ASSUMED from the public SDK structure |
| Reserve flags | READ 0x19f30: user flags limited to 0x90 (FIXED, NO_OVERWRITE) |
| 654/655/657/673 are plain passthroughs | READ: Commit 0x19cf0 → 654, Decommit 0x19d20 → 655, Batch 0x19cc0 → 657, Move 0x19d50 → 673; arguments untouched, errno → SCE code. Argument order of Commit `(addr, len, type, prot, flags)` and Decommit `(addr, len, flags)` ASSUMED from the public SDK signatures |
| No 11.00 system module imports the pool API | grep of the firmware's `system/` tree for the NIDs (Commit `Vzl66WmfLvk`, Batch `YN878uKRBbE`, Move `e1GIcX4AlY4`, …): only libkernel. Callers are game code; batch/move layouts have no evidence here |
| `mprotect(…, 0x10)` comes from libSceGnmDriver | READ libSceGnmDriver 0x2c0: allocates 64 KiB of type 3 direct memory and maps it with `sceKernelMapNamedDirectMemory` prot **0x13**; 0x350 tail-calls `sceKernelMprotect(page, 0x10000, 0x10)`, 0x370 the same with 0x13 (orbdata `measured/ps4/libSceGnmDriver/kernel.json`, export `vSMAm3cxYTY` at those sites) |
| 379 arguments | READ: `sceKernelMtypeprotect` 0x18f70 passes its four arguments unchanged; orbsdk signature `(const void *addr, size_t len, int type, int prot)` |
| 628 is reached only from container 1 | READ: `sceKernelMapDirectMemory2` 0x19370 returns 0x8002002d without a syscall unless the 586 result (global 0x5803c, written at 0x1711f) is 1. Our 586 returns 0 (measured D1, m3-dmem-design.md), so titles never reach 628 |

## Implemented semantics

**74 `mprotect` GPU bits** (`sce_vm.c`). Sony protection = CPU bits 0-2 plus GPU read 0x10 and GPU
write 0x20. The CPU part is applied exactly through `kern_mprotect`; the GPU part is never turned
into CPU access. So `0x10` alone leaves the CPU **no access**, which is what the separate PS4 bits say
and what libSceGnmDriver evidently wants (it toggles its page between "GPU only" and "CPU RW + GPU
read"). With no GPU yet (T5) the GPU part is recorded in the mapping metadata (`sce_mmap_attr`,
same records as 477/588) for the future `MAP` export; a CPU-only call keeps recorded GPU bits
(policy of m3-dmem-design.md). Any other bit still fails `EINVAL` in `kern_mprotect`.
Alternative considered and rejected: treating GPU read/write as CPU read/write. It would hide CPU
accesses the console faults on; the GPU runtime will read through the object, not through the CPU
protection.

**379 `mtypeprotect(addr, len, type, prot)`** — partial. Type 0..10 and protection within 0x37, else
`EINVAL`. The CPU protection is applied as in 74; the memory type and the GPU bits (exactly as given,
0 clears) are recorded per range. Pages are **not** moved between the direct pool's per-type
objects, so the host cache mode stays that of the backing (m3-dmem-design.md forbids changing a
populated object's memattr). Any live range is accepted (ASSUMED).

**653 `blockpool_open(flags)`** (`sce_blockpool.c`). Flags 0 only (others `EINVAL`, ASSUMED). Returns
a descriptor: a personality file object (no device node, type "unkn" in FreeBSD's listings, not
passable). The pool belongs to the process like the direct domain; every descriptor is a handle to
it and its operations resolve the calling Orbis process (native callers: `EPERM`/`ENODEV`).

- **Expand (ioctl 0xc020a801):** length must be whole 64 KiB blocks (ASSUMED block size),
  alignment `max(2^shift, 64 KiB)`; the memory is carved from the process's direct domain (pool 0)
  with the dmem allocator (`EINVAL`/`EAGAIN` as for an allocation) and marked pooled: it cannot be
  mapped (`EINVAL`) or released (`EINVAL`) through `/dev/dmem`, ASSUMED. The pool total grows; it
  never shrinks (no 11.00 API does).
- **Stats (ioctl 0x4010a802):** available = (total − committed) / 64 KiB, allocated = committed /
  64 KiB, both reported as "flushed"; "cached" is always 0 (no flush state is modelled).
- **Reserve (mmap on the fd, through adapter 477):** MAP_SHARED, offset 0, length in whole blocks.
  One `OBJT_PHYS` object per reservation, mapped with **no CPU access** (max protection all); the
  metadata record is kind `POOL`, uncommitted.
- **654 commit:** whole 64 KiB blocks, inside reservations, not yet committed (else `EINVAL`), type
  0..10, protection within 0x37; `ENOMEM` past the expanded total. The CPU part is applied, type and
  GPU bits are recorded, committed bytes grow. Flags are accepted and logged (meaning unknown).
- **655 decommit:** inside reservations (else `EINVAL`); CPU access removed, the object's pages
  invalidated (`vm_object_page_remove`; the phys pager zero-fills them on the next fault), committed
  bytes shrink. Uncommitted blocks in the range are left as they are.
- **74 and 379 on a reservation:** CPU access to a pool range comes only from 654. 74 or 379 over a
  range that reaches any uncommitted block fails `EACCES` (errno ASSUMED) and changes nothing;
  over committed blocks they work as on any mapping. Without this rule a title could `mprotect` a
  reserved range RW and fault in phys-pager (unpageable) pages outside the committed total and the
  direct domain. Applying the change to the committed parts only was rejected: it would report
  success for blocks that stayed inaccessible. No 11.00 system module calls 74/379 on pool memory,
  so no READ decides between the two.
- **munmap / FIXED replacement of a reservation** returns its committed blocks to the pool (the
  accounting is in `sce_mmap_metadata_remove`, the one place every vanished range goes through).
- The pool is freed with the process image (exec, exit), like the direct domain.

## Left for a follow-up bead

- **657 `blockpool_batch`** and **673 `blockpool_move`**: the wrappers pass arguments through; the
  batch entry layout and move's arguments have no evidence in the 11.00 system modules. Needs a READ
  of a game that uses them, or a console experiment.
- **628 `mmap_dmem`**: container 1 only (above); not on a title's path.
- 379 page moves between type objects (real cache-mode change) and the GPU export of all recorded
  attributes (chapter 09, T5).
- The pool's "cached" vs "flushed" block states, and what 654/655 flags mean.
- The four start-path `ioctl` `ENOTTY` failures in the title trace (not identified; the trace has no
  arguments).

## Known gap: fork (for op-s98.9)

Orbis fork is not live (op-s98.9). When it is, a child inherits a reservation's `OBJT_PHYS` object
(MAP_SHARED, so the mapping is shared) but not the `sce_proc` records that mark it as a pool range
and count its committed blocks; in the child it would be an ordinary shared mapping that 74 could
make accessible. op-s98.9 must copy or drop the pool records and accounting with the mapping
metadata (as m3-mname.md already asks for the other records), or refuse fork while a pool
reservation exists. The bead's notes need this item (not written here: no bd writes in this task).

## Console questions

1. `mprotect(p, len, 0x10)` on a CPU-RW mapping: does a CPU read then fault? (Expected yes.)
2. 379 on flexible (non-direct) memory and on a pool block: accepted? Does 572 report the new type?
3. Pool: block size (64 KiB?), expand with a non-block length, reserve with a non-block length,
   commit of an already committed block, commit past the total (`ENOMEM`?), decommit of uncommitted
   blocks, contents after decommit + commit, stats after each step, `blockpool_open(1)`.
4. Can direct memory given to the pool be mapped or released through `/dev/dmem0`?
5. `mprotect`/379 over a reserved but uncommitted pool block: which errno (`EACCES`?), and does a
   range mixing committed and uncommitted blocks fail as a whole?
6. 657 entry layout and 673 arguments (a title using `sceKernelMemoryPoolBatch`/`Move`).

## Tests

- Guest: `tests/orbis/images/mempool.c`, gate group `mempool` (run inside the jail).
- Host: `tests/orbis/test_mmap_bits.py` (74 GPU bits, holes, 379 validation and records, pool
  accounting on unmap), `tests/orbis/test_dmem.py` (pooled memory neither mappable nor releasable;
  the blockpool record in `contracts/orbis/devices.toml`).

## Title run

Focused gate `tools/check.sh orbis --only mempool --only title` (2026-10-21, run
`obj/check/20261021-163627`): hello601 still passes (log equals `hello601.app.expected`); the
failed-syscall trace drops from 87 to 85 lines: `#653 = -1 errno 78` and `orbis_mprotect = -1
errno 22` are gone, and the klog no longer has `unknown syscall 653`. The libkernel blockpool
diagnostic is no longer printed. Remaining start-path failures are outside this bead (532 registry,
99/113 networking, four `ioctl` `ENOTTY`, `open` `ENOENT`, `dlsym`).
