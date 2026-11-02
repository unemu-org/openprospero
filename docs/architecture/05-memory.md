# 05 — Memory

## Goal

A Sony process sees the Sony memory model: 16 KiB pages, direct memory as a physical pool that the
process maps itself, flexible memory with a limit, JIT through shared memory with two views, and a
shared CPU/GPU address space. Underneath is plain FreeBSD `vm`; the Sony model is policy and
accounting laid over its objects, not a second memory subsystem.

## Decisions

- **Direct memory is the devices `/dev/dmem0..2`, not a family of syscalls** (S02 (`op-5ry.6`),
  libkernel 11.00 read, prototype on branch `spike/s02`). On first use libkernel calls 586 (container
  selection), opens three devices and reads the pool size with ioctl 0x4008800a; if anything fails,
  the process exits. Allocation, release, type, available size and query are ioctls on `/dev/dmem`
  (table in `docs/research/s02-direct-memory.md`); mapping is `mmap` (477) on the device descriptor,
  with the offset in the pool as the "physical address" and `MAP_SHARED | MAP_ALIGNED`. Validation
  (16 KiB alignment, allowed bits, code 0x80020016) is already done by userspace.
- **The pool does not require physically contiguous pages:** one `OBJT_PHYS` object per memory type
  (the type sets the cache mode), allocation accounting every 16 KiB, and the "physical" address is the
  offset in the pool. Pool size as on the console: 0x120000000 (orbsdk doc-8); 2 MiB alignment is only
  an SDK convention. No hook in `vm` (S02).
- **Flexible memory is ordinary anonymous memory with a limit.** `MapFlexibleMemory` is an anonymous
  `mmap` without `MAP_SHARED` and `MAP_PRIVATE`, and release is `madvise(MADV_FREE)`, not `munmap`.
  The Sony budget reads from the sysctl `vm.budgets.mlock_total`/`mlock_avail`. Value: 448 MiB
  (assumption from unemups4, consistent with the orbsdk measurement: 439 MiB free at start);
  console measurement: experiment `s02_budget`.
- **The 16 KiB page is a contract of the personality, not a change of `PAGE_SIZE` (S07
  (`op-5ry.11`)).** The kernel stays at 4 KiB, and `vm` has everything needed (`MAP_ALIGNED`,
  `kern_mmap`, `kern_munmap`, `kern_mprotect`). Adapters 477, 73 and 74 apply FreeBSD rules with a
  16 KiB page: ranges expand to full 16 KiB pages, places chosen by the kernel are aligned to 16 KiB
  (`MAP_ALIGNED(14)`), and `EINVAL` is only for an unaligned `MAP_FIXED` and length 0. This agrees with
  the orbsdk measurement: `mprotect` on part of a page changes the whole 16 KiB page and returns no
  error. `hw.pagesize` = 16384 through the adapter `__sysctl` (202), because `getpagesize` is libkernel
  code that reads this sysctl; `AT_PAGESZ` = 16384 and `AT_PAGESIZES` starting at 16384 in auxv. Code:
  `sys/compat/sce/sce_vm.c`, about 125 lines.
- **No two mappings of a Sony process share a 16 KiB page** (op-s98.14,
  `docs/research/s07-16k-boundaries.md`), because only then is the expansion of `munmap`/`mprotect`
  safe. Everything applies only to Sony processes; the native layout is unchanged:
  - the shared page lies on a 16 KiB boundary (`orbis_sysvec.c`), and `imgact_sce` sets `p_sysent`
    before `exec_map_stack`;
  - the main stack is a fixed 2 MiB RW with a 16 KiB guard, without growth, as on PS4 (measurement
    `m2_s07_stack`: one 2 MiB entry, 16 KiB guard, `RLIMIT_STACK` 2 MiB); mapping checks `RLIMIT_AS`
    and racct and does not overwrite other entries;
  - `RLIMIT_STACK` of a Sony process is read as min(limit, 2 MiB) in 16 KiB steps (it never grows, so
    there is no privilege bypass), also in `AT_USRSTACKLIM`; lowering the limit changes protection only
    inside the original stack range, in 16 KiB steps;
  - `MAP_STACK` is an ordinary anonymous mapping (the guard is placed by libkernel), and every placement
    chosen by the kernel, including `MAP_ALIGNED_SUPER`, is at least 16 KiB;
  - a range outside the map: `munmap` gives `EINVAL`, `mprotect` clips, as in FreeBSD and on PS4
    (measurement `m2_s07_mprotect_top`).
  Open: the stack top on PS4 is 0x7eeffc000, ours is 0x7fffffffc000 (address space layout).
- **`mmap` bits that Sony adapter 477 translates** (S02): protection 0x10/0x20 (GPU) is recorded for the
  `MAP` export; 0x80 with `MAP_FIXED` is `MAP_EXCL`; 0x100 is a range reservation, i.e. `MAP_GUARD`;
  0x2000 (`MAP_SYSTEM`) does not count against the game budget; 0x200000 and 0x400000 do not change the
  mapping; an anonymous mapping without both flags is `MAP_PRIVATE`. Note: at Sony, 0x2000 is
  `MAP_SYSTEM`, and in FreeBSD this value is `MAP_GUARD`, so the bits must not be passed through
  without translation.
  Status (op-gf6.14, `docs/research/m3-mmap-bits.md`): adapter 477 has an explicit bit table; an unknown
  bit gives `EINVAL` with an entry in the log. `MAP_SYSTEM` gives ordinary anonymous memory, for now
  without a budget counter (budget and direct memory: `op-gf6.7`). GPU attributes and `MAP_SYSTEM` are
  stored next to the mapping and cleared on `munmap`, `exec` and after a failed `MAP_FIXED` (state
  checked against the `vm` map). `MAP_GUARD` checks the input values before rounding to 16 KiB. The
  effect of bits 0x200000 and 0x400000 is an assumption.
  588 (`mname`, op-gf6.15, `docs/research/m3-mname.md`) writes the range name into the same mapping
  metadata. The range expands to 16 KiB boundaries, must be fully mapped, and the name is up to 32 bytes
  including the terminating zero; these rules are assumptions, but they cover all constant names from
  libkernel and libc 11.00 (the longest has 31 bytes). Nothing reads the name yet (572 is not
  implemented).
- **Direct memory, step 1 (op-gf6.7, `docs/research/m3-dmem-design.md`, `sce_dmem.c`):** only for Sony
  processes. A pool per process with three devices `/dev/dmem0..2` (0: 768 MiB, a measurement for this
  profile; 1 and 2 open but are empty); 586(-1) gives pool 0. Each pool and memory type has one lazily
  created `vm_object` `OBJT_PHYS`; the "physical address" returned to the application is the offset in
  the pool (assumption, computed in one place). ioctl: size, allocation (rolled back entirely if the
  `copyout` of the result fails), release (first unmaps all mappings, then removes the pages), free
  memory; an unknown ioctl gives `ENOTTY`. Mapping goes through adapter 477 and `d_mmap_single`, and the
  metadata is in the same ranges as op-gf6.14/.15. A native process is rejected on `open`, `ioctl` and
  `mmap`. The Orbis table adds 5 (`open`), 54 (`ioctl` through the adapter) and 586. Not included:
  flexible memory budget and 572 (next steps of the project). Fork: ADR-013 — the dmem domain and
  the memory pool live in `sce_aspace`; an `RFMEM` child shares them, and a copying fork from a
  process with live direct memory or a pool reservation fails with `EBUSY` (ASSUMED policy: Sony's
  accounting after a copying fork is unknown). The copy child inherits the parent's `vm_ssize` for
  the fixed 2 MiB Sony stack (`sce_fork.c`).
- **GPU protection bits, 379 and the memory pool (op-gf6.8, `docs/research/t1-memory.md`,
  `sce_vm.c`, `sce_blockpool.c`):** 74 `mprotect` accepts the Sony GPU bits 0x10/0x20. The CPU part
  (bits 0-2) is applied exactly, so 0x10 alone leaves the CPU no access (libSceGnmDriver toggles a
  64 KiB page between 0x10 and 0x13); the GPU part is recorded in the mapping metadata for the `MAP`
  export, and a CPU-only call keeps it. 379 `mtypeprotect` sets the CPU protection and records the
  memory type and GPU bits per range; pages are not moved between the per-type objects, so the host
  cache mode stays that of the backing (provisional). 653 `blockpool_open` returns a descriptor (a
  personality file object, no device node) to the process's pool: its ioctls expand the pool with
  direct memory from the process's domain (that memory can then be neither mapped nor released through
  `/dev/dmem`) and report block statistics; its `mmap` (through adapter 477) reserves a range backed by
  one `OBJT_PHYS` object with no CPU access. 654 commits 64 KiB blocks of a reservation with a type and a
  protection (bounded by the expanded total), 655 decommits them (no CPU access, pages invalidated, the
  next commit reads zeros); 74 and 379 cannot give CPU access to an uncommitted block (`EACCES`,
  provisional); `munmap` of a reservation returns its committed blocks. 657 (batch), 673
  (move) and 628 (`mmap_dmem`, reached only from container 1) are not implemented.
- **Memory types (garlic/onion, WB/WC) and the GPU-visible flag** are attributes of the mapping. The
  mesa-ps4 measurement uses protection `0x33` (CPU_RW | GPU_RW) and type WB_ONION. In the kernel these
  are `pmap` attributes (cache mode) plus a "GPU-visible" bit in the personality data, exported to the
  GPU runtime (chapter 09).
- **JIT:** `sceKernelJitCreateSharedMemory` (syscall 533) and `JitCreateAlias` (534) create one `vm`
  object with two mappings: write and execute. orbsdk measured that mapping direct memory right away as
  RX gives `EACCES`, while RW works, followed by `mprotect` to RWX.
- **Memory syscalls measured on 11.00:** `mmap` 477, `mtypeprotect` 379, `virtual_query` 572,
  `virtual_query_all` 674, `is_stack` 547, `enable_dmem_aliasing` 643, memory pools 654/655/657/673,
  page table statistics 671. The `sceKernel*DirectMemory` family did not appear on the measured path as
  any syscall of its own; it is probably an ioctl on the device (S02 (`op-5ry.6`)).
- **Shared CPU/GPU address space.** The GPU uses the same virtual addresses as the process (mesa-ps4
  reports that the RADV address window equals the direct memory arena). The kernel exports to the GPU
  runtime the mappings VA → physical page for GPU-visible pages.

## Elements

| Element | Location |
|---|---|
| `sce_dmem.c`: pool, allocations, direct memory mappings | `sys/compat/sce` |
| `sce_vm.c`: 16 KiB, flexible budget, memory types, JIT | `sys/compat/sce` |
| `sce_blockpool.c`: memory pool 653-655 | `sys/compat/sce` |
| Export of GPU mappings | `kernel/sys/compat/orbis/dev/gc` (chapter 09) |

## Interfaces

- Syscalls and ioctls from the table above, with error semantics matching the console.
- To the GPU runtime: a stream of events "mapped / unmapped / attributes changed" for the GPU-visible
  pages of a given process (chapter 09).

## What we do not do

- We do not change the global kernel `PAGE_SIZE`.
- We do not write our own physical allocator next to `vm_page`.
- We do not emulate the physical addresses of the console; the "physical" address of direct memory is
  an offset in the pool.

## Unknowns

- The direct memory mechanism and its ioctl: S02 (`op-5ry.6`).
- The 16 KiB page: S07 (`op-5ry.11`).
- CPU/GPU coherence at runtime: S10 (`op-5ry.14`).

## Sources

- orbsdk `abi/orbis_abi.h`, `runtime/liborbis/src/orbis_jit.c`, `.backlog/docs` doc-8, doc-25.
- mesa-ps4 `src/amd/common/ac_orbis_drm.c` (arena, protection 0x33, WB_ONION).
- ps4-abi `measured/libkernel.json`; unemups4 `crates/libs/src/libkernel/mman.rs`.

**Amendment 2026-10-25 (op-mol.66, `docs/research/t2-dmem-gpu-map.md`):** the Orbis `mmap` flag
`0x800000` is admitted only when the file is a `/dev/dmem*` device. libkernel_sys's private
direct-memory mapping wrapper (NID `qtHOLtFWq7Y`) always adds it; its retail meaning is unknown
(ASSUMED: no semantics beyond admission). GnmCompositor maps 16 MiB of direct memory with GPU-only
protection (0x30) through it; the CPU sees `PROT_NONE`, and the GPU protection is recorded as before.

**Amendment 2026-10-25 (op-mol.75, `docs/research/t2-dmem-sharing.md`, retail experiment
`tests/experiments/t2_dmem_share.expected`): direct memory is shareable between processes.**
Allocation tokens are stable across processes. An owner grants another process a maximum protection
for a range (dmem ioctl `0xc018800f`; pid 0 with prot 0 denies everyone else); the grant is checked
only when the other process maps the range (477 or batch map 548), so a later downgrade or revoke
leaves existing mappings (MEASURED). The owner is never restricted by its own grants. Budget
transfer `0xc018800d` within the caller's own class is accepted without changing the counters
(MEASURED); other classes return `EOPNOTSUPP` (ASSUMED). Owners may grant to their children; other
targets need a trusted system profile in the same jail (ASSUMED). Owner exit or exec withdraws the
authority to create new mappings; existing grantee mappings keep their backing until unmapped
(ASSUMED).

**Amendment 2026-10-30 (op-hdt.8, `docs/research/s27-home.md`):** Orbis syscalls 75 `madvise`,
203 `mlock` and 204 `munlock` are FreeBSD's native calls (firmware-pinned numbers; native errors,
accounting and limits); `sceKernelReleaseFlexibleMemory` uses 75 with advice 5. Jail permission for
mlock: chapter 07. The dmem ioctl `0xc0288011` (`sceKernelAllocateMainDirectMemory`, READ: a 40-byte
record with zero bounds, length, alignment and type; the token returns at +0) is served by the same
bounded allocator, token ownership and copy rollback as `0xc0288001`, over the caller's existing
capacity; nonzero bounds give `EINVAL`. Placement over the whole capacity is ASSUMED. AV Capture
Manager (NPXS21003) allocates 24 MiB this way before it sets its boot-status flag; without the ioctl it
exited with `ENOTTY` and ShellUI's VideoRecording wait timed out.

**Amendment 2026-10-31 (op-hdt.15, `docs/research/s28-budget.md`, `s28-launch.md`): budgets a game
launch creates.** Orbis 568 creates a budget (ShellCore LncBudget for a gd title: nine kinds read with
570(-2), then 568), 569 deletes it, 571 lets SysCore's spawn child join a created id, and 570/650 answer
for created ids. Storage is bounded (16 slots, ids 4-19, ASSUMED), owned by the budget table; delete
unlinks at once and reclaims when the last member leaves. The measured type-limit tables apply where they
match; the rest is ASSUMED in the contracts. Syscall 675 (Reserve2mbPage) succeeds for amount 0 without
reserving anything and refuses nonzero amounts (proper-path op-q8o.4); 648 records app states 1-8 per
process. With these, SysCore's createApp spawns a game-category title (live S24 kick3).

**Amendment 2026-11-02 (op-gf6.7.1, `docs/research/m3-dmem-design.md` "Slice 2-3 evidence
register"): direct-memory queries and 572 follow the retail records.** This replaces "572 is not
implemented" above and the 448 MiB budget value. 572 answers direct mappings with the measured 72-byte
layout (flags byte at 32, `0x12` for committed direct memory; the 588 name at 33), reservations with rc 0
and flags `0x01`, and holes or released ranges with `EACCES`; flexible, stack and pool ranges stay
`EOPNOTSUPP` until console experiment 4. Checked release (`0x80108015`) refuses a range not fully covered
by live allocations with `ENOENT`; DirectMemoryQuery flag 1 returns the containing allocation or the next
one; Available and Allocate walk the same jail-wide token space. 643 accepts modes 1, 2 and 4 without
effect (ASSUMED). The Sony sysctl `vm.budgets.mlock_total` is 768 MiB (8 bytes, measured `s02_budget`
B1); `mlock_avail` and flexible charging wait for console experiments 5 and 6 (op-gf6.7.3).

**Amendment 2026-11-02 (op-gf6.7.2, records `tests/experiments/t4_*.expected`, `docs/research/m3-dmem-design.md`
"T4 console evidence register"): an ordinary title has its own memory profile on retail.** Measured in a packaged
homebrew title: 586(-1) selects container 1; `/dev/dmem1` reports 4.5 GiB and holds the title's direct memory,
`/dev/dmem0`'s size ioctl fails with `EPERM`; `vm.budgets.mlock_total` is 448 MiB and `mlock_avail` exists. Flexible
memory is charged when 477 maps it, for the full length and before any touch; a map that does not fit fails with
`EINVAL`; `munmap` refunds, `MADV_FREE` does not; `MAP_SYSTEM` is not charged; 609 is `ENOSYS` for a title. The
768 MiB values and the absence of charging come from a payload daemon and stay the ASSUMED profile of the listed
Sony services until a service-context record exists. **VM status:** implemented 2026-11-02 (op-gf6.7 S1 to S8); see the status lines below. The implementation slices are under op-gf6.7 and each appends its status here.

**Amendment 2026-11-02 (op-gf6.7, design in `docs/research/m3-dmem-design.md` "T4 memory profile design"):
decision.** The VM gets two const memory profiles, SERVICE (today's values, ASSUMED for listed Sony services) and
TITLE (the measured title values), chosen once at exec from the existing title identity (`sp->title`, the authinfo
default) and held in `sce_aspace`. Flexible memory is charged per address space at 477 map time under the aspace lock,
refused with `EINVAL` when it does not fit and refunded only where mapping metadata is removed. Direct-memory tokens
form one space per jail across units, so a title on dmem1 can map a service grant from unit 0. Owner decisions: title
runs (title gate, S24 title runs, T6) use 8 GiB of guest RAM because a title's 4.5 GiB of direct memory cannot be paged
out; accepted deviations from retail, each with a risk row: a copying fork copies the flexible charge; no 10.5 MiB entry
charge; lazy residency instead of resident-after-map; `MADV_FREE` may lose content under host memory pressure; one
448 MiB limit for every title; services keep payload-derived values. (Deviation (f), 628 as a named `EOPNOTSUPP`,
was withdrawn: the S0 READ audit showed titles route ordinary direct maps to 628, so S3 implements it.) Implementation slices S0 to S8 are beads under op-gf6.7.
**Status 2026-11-02 (S4, op-gf6.7.9):** 609 returns `ENOSYS` for titles (MEASURED); system processes keep their budget id.
**Status 2026-11-02 (op-gf6.7 S1-S3, S5, S8, op-gf6.7.13):** direct-memory tokens form one space per jail across
units (S1); titles get the TITLE profile at exec: 586 = 1, dmem1 4.5 GiB, dmem0 closed with `EPERM`, `mlock_total`
448 MiB, and 628 `mmap_dmem` maps direct memory with 477's rules (S3); title flexible memory is charged at 477 map
time, refused with `EINVAL` when it does not fit, refunded by `munmap` and `MAP_FIXED` replacement and not by
`MADV_FREE`, with `MAP_SYSTEM` exempt, and `mlock_avail` reports the remaining budget (S5); Available returns `ENOMEM`
when nothing fits, ordinary Release of a hole returns 0 and 643 accepts modes 0 to 4 (op-gf6.7.13). Mutators that
revoke GPU exports re-check the copying-fork gate and revoke again after waiting, so a mutation always follows a
revoke in the same lock hold. The title gate replays the six `t4_*` retail records (S8) with named masks for the
accepted deviations and known divergences tracked as op-gf6.7.11, .14, .15, .16 and .17. Title runs use 8 GiB guests.
