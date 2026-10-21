# S07: boundaries of Sony process mappings and 16 KiB pages (`op-s98.14`)

Data: 2026-10-19. Mac, QEMU TCG, image from `main` (`16240c2`) and from branch `m2/16k-boundaries`.
Complements [s07-pages16k.md](s07-pages16k.md). Labels: **MEASURED** (measured in the VM), **READ**
(read in the FreeBSD `stable/15` or our sources), **ASSUMED** (a conclusion).

## Question

The personality gives Sony processes 16 KiB pages only at the syscall boundary (`sce_vm.c`): `munmap` and
`mprotect` extend the range to whole 16 KiB pages, while the kernel's `PAGE_SIZE` stays 4 KiB. This
extension is safe only if no two different mappings share one 16 KiB page. Mappings made by the process's
`mmap` are checked for this. The question concerns mappings that the kernel itself creates.

The console confirms the extension model: `pages16k` and `pages16k_unmap`
([console-2026-10-19.md](console-2026-10-19.md)).

## Method

- `procstat -v` of the `spin` process (image from `tests/orbis/images`) and of the `dynlib_test` process with
  `testmod.prx` loaded. `dynlib_test` is stopped by DTrace (`stop()`) at entry to
  `exit`, so its mappings are still in place.
- The new test image `tests/orbis/images/boundaries.c` reads its own map through
  `kern.proc.vmmap` and checks it itself (section "Test").

## Measurement before the fix (MEASURED, `main` `16240c2`)

`dynlib_test` (test module and TLS) and `spin` have the same stack entries and shared page:

| Start | End | Protection | Type | What | Start / end mod 0x4000 |
|---|---|---|---|---|---|
| 0x400000 | 0x408000 | r-x | sw | image text (`imgact_sce`, `sce_dynlib`) | 0 / 0 |
| 0x408000 | 0x414000 | r-- | sw | image read-only data | 0 / 0 |
| 0x414000 | 0x418000 | rw- | sw | image data | 0 / 0 |
| 0x800000000 | 0x800020000 | r-x/r--/rw- | sw | two copies of `testmod.prx` (594), three segments each | all 0 |
| 0x54957e200000 | 0x54957e204000 | rw- | sw | anonymous `mmap` of the test itself (TLS block) | 0 / 0 |
| 0x7fffdfffe000 | 0x7ffffffde000 | --- | gd | stack reservation (guard) from `exec_map_stack` | **0x2000 / 0x2000** |
| 0x7ffffffde000 | 0x7fffffffe000 | rwx | sw | stack | **0x2000 / 0x2000** |
| 0x7fffffffe000 | 0x7ffffffff000 | r-x | ph | shared page (sigcode, vdso, timekeep) | **0x2000 / 0x3000** |

- The image, the dynlib modules and `mmap` are aligned to 16 KiB.
- The kernel does not create a separate mapping for TLS: `sce_dynlib` only counts offsets, and the TLS
  block is allocated by the process's `mmap` (READ `sce_dynlib.c`, MEASURED above).
- **The stack and the shared page are not aligned.** The top of the stack (0x7fffffffc000–0x7fffffffe000)
  and the shared page lie in one 16 KiB page, 0x7fffffffc000–0x800000000000.
- There is no stack gap: `AT_PS_STRINGS` = 0x7fffffffdfe0, just below the top of the stack.
- ASLR does not apply to Sony processes. The addresses are the same in successive runs, despite
  `kern.elf64.aslr.stack=1` and `shared_page=1`. Reason: `imgact_sce` does not set `MAP_ASLR*` or
  `IMGP_ASLR_SHARED_PAGE` (READ).

### Two causes (READ)

1. The native amd64 sysvec places the shared page 4 KiB below `sv_maxuser`
   (`SHAREDPAGE_LA48 = VM_MAXUSER_ADDRESS_LA48 - PAGE_SIZE`, lowered by one more page by
   `amd64_lower_shared_page`), and the stack ends where it starts (`USRSTACK =
   SHAREDPAGE`). The Orbis sysvec was a copy of the native one.
2. **`imgact_sce` set `p_sysent` only after `exec_map_stack()`.** `exec_map_stack()` takes the address of
   the stack and of the shared page from `p->p_sysent`, so a Sony process got them according to the ABI
   of its parent (the native shell). `imgact_elf` sets `p_sysent` before this call
   (`imgact_elf.c:1354` and `:1436`). Without fix 2, fix 1 does not work (MEASURED: after the sysvec change alone the map was the same).

### Effect (MEASURED, `boundaries` before the fix)

- `mprotect(stack top - 0x1000, 0x1000, RW)`, that is 4 KiB of stack just below the shared page,
  is extended to the shared page. The check "leaves the shared page r-x" does not pass.
- `munmap(lowest 4 KiB of stack)` also removes the 8 KiB stack guard reservation below the stack: the `gd` entry
  ends at 0x7ffffffdc000 instead of 0x7ffffffde000.
- `mprotect(shared page + 0x10, 0x8000, PROT_READ)` gives no error. The extended range
  goes beyond `sv_maxuser`, `kern_mprotect` checks only the wrap-around, and `vm_map_protect`
  clips the range to the map (`VM_MAP_RANGE_CHECK`). The top of the stack is left read-only only, and the
  process ends with SIGBUS (code 138).

### Round 2: MAP_STACK and small RLIMIT_STACK (MEASURED, branch before the round 2 fixes)

- **`mmap(0, 0x20000, RW, MAP_STACK, -1, 0)`** in a Sony process gives a FreeBSD 15 region with a
  downward-growing stack: a 4 KiB guard (`---`, base–base+0x1000) and 124 KiB of stack above it
  (`vm_map_stack_locked`: `init_ssize = max_ssize - sgp`). Both lie in one 16 KiB page.
  `munmap(base + 0x1000, 0x1000)` also removed the guard.
- **Main stack with `ulimit -s 200`:** after touching 190 KiB below the top, the stack grew to
  top − 0x32000 (200 KiB). The stack/guard boundary 0x7ffffffca000 is shifted by 0x2000 from the
  16 KiB boundary. `vm_map_growstack` trims the growth to `trunc_page(lim_cur(RLIMIT_STACK))`
  (READ, `vm_map.c:4770` and `:4830`).
- **Who uses MAP_STACK** (orbdata `f35563c2`, only through git under the lock,
  `measured/ps4/libkernel/kernel.json`): libkernel 11.00 in function 0xd550 calls
  `mmap(address, length, protection, 0x400, -1, 0)` (0xd71c; address, length and protection computed),
  then `mmap(address, length, 0, 0x110, -1, 0)` (0xd745, `MAP_FIXED` with the Sony bit 0x100) and
  `sceKernelSetVirtualRangeName(result of the first mmap, …, "stack guard")` (0xd76c). This is the thread stack
  allocation with libkernel's own named guard. The same pattern is in `libkernel_web` and
  `libkernel_devtoollog` (PS4 and PS5). Apart from these, no measured module passes 0x400 to 477
  (366 `mmap` calls in 1364 files; for 63 the flags are not established).

## Fix (branch `m2/16k-boundaries`)

Each change concerns only Sony processes. Below, for each one: why the FreeBSD process does not
see it.

1. **`orbis_sysvec.c`, shared page and stack:** the base of the shared page rounded down
   to 16 KiB; `sv_usrstack` and `sv_psstrings` shifted by the same difference. The size of the
   stack reservation (`maxssiz`) and the growth (`sgrowsiz`, 128 KiB) are multiples of 16 KiB.
   The remaining 12 KiB of the 16 KiB page with the shared page stays empty. Addresses in the shared
   page (sigcode, vdso, timekeep, RNG) are offsets from `vm_shp_base` (READ).
   *Native:* the sysvec copy (`orbis_sysvec`) is changed; `elf64_freebsd_sysvec_la48/la57` are
   untouched.
2. **`imgact_sce.c`, order:** `p_sysent = sv` before `exec_map_stack()`, as in
   `imgact_elf` (accepted by the coordinator). `sce_proc_free` is idempotent (READ).
   *Native:* the code runs only for a Sony image (`imgact_sce`).
3. **`sce_vm.c`, ranges:** `sce_page_range` rejects with `EINVAL` only a range whose length
   or end wraps after extension. FreeBSD does the rest: `kern_munmap` rejects a range outside the
   map, and `kern_mprotect` clips it to the map (`vm_map_protect`). Clipping is safe, because
   the 16 KiB page with the shared page contains nothing else: `mprotect` above the top
   changes only the named shared page. (Round 1 gave `EINVAL` here also for `mprotect`;
   after alignment there was no longer a reason, and it even rejected `mprotect(0x7fffffffc000, 0x1000, R)`.)
   *Native:* `sce_vm.c` handles only the syscalls of the Orbis table.
4. **`sce_vm.c`, MAP_STACK:** a Sony `mmap` with MAP_STACK checks the arguments as FreeBSD does (fd −1,
   protection RW, otherwise `EINVAL`), and then maps the range as one ordinary anonymous mapping,
   without a downward-growing region and without the kernel's guard. Justification:
   - the only measured user (libkernel 0xd550) maps the whole stack length, and places the guard itself
     with a second `MAP_FIXED` `mmap` named "stack guard". The kernel's guard is therefore redundant;
   - the FreeBSD 15 region breaks the invariant: a 4 KiB guard and the stack in one 16 KiB page,
     growth trimmed by the guard;
   - rejecting MAP_STACK would break thread creation;
   - a 16 KiB guard only for Sony would need its own version of `vm_map_stack` (the guard size is the
     global `security.bsd.stack_guard_page`, which we do not change).

   The difference visible to the process: the whole region is RW from the start (pages arrive lazily anyway), and
   there is no kernel guard below it. The console (FreeBSD 9) did not have the stack guard from 2017 (ASSUMED,
   for experiment op-5ry.56).
   *Native:* the change is in `sys_orbis_mmap`; the native `mmap` (`sys_mmap`) is untouched.
5. **Main stack (round 4, replaces `sv_fixlimit` from round 2):** a fixed 2 MiB stack with a 16 KiB guard,
   without growth; described in section "Round 4". `sv_fixlimit` from round 2 is removed.

Alignment was not fixed by narrowing `munmap` or `mprotect`. Nothing global changes:
neither `security.bsd.stack_guard_page` nor the `vm_map` defaults.

## Measurement after the fix (MEASURED, round 4, `ulimit -s 200`, with the MAP_STACK region)

| Start | End | Protection | What |
|---|---|---|---|
| 0x400000 | 0x41c000 | r-x, rw- | image `boundaries` |
| 0x2b24b366c000 | 0x2b24b3674000 | rw-, r-- | two `MAP_ALIGNED_SUPER` mappings of 16 KiB each |
| 0x2b8776200000 | 0x2b8776220000 | rw- | MAP_STACK region: one mapping |
| 0x7fffffdf8000 | 0x7fffffdfc000 | --- | guard 16 KiB |
| 0x7fffffdfc000 | 0x7fffffffc000 | rwx | main stack: one entry, 2 MiB, without `KVME_FLAG_GROWS_DOWN` |
| 0x7fffffffc000 | 0x7fffffffd000 | r-x | shared page; 0x7fffffffd000–0x7ffffffff000 empty |

All boundaries are multiples of 0x4000, except the end of the shared page (the object is
4 KiB), after which there is nothing up to the end of its 16 KiB page.

The same layout with `ulimit -s 8192`: the limit does not affect the Sony stack.

FreeBSD process in the same image (`boundaries_native`, ASLR disabled by `proccontrol`,
`ulimit -s 200`): MAP_STACK gives a 4 KiB guard and 124 KiB of stack, the stack grows to exactly 200 KiB
(top − 0x32000), and the shared page is the native 4 KiB below `sv_maxuser`
(0x7fffffffe000–0x7ffffffff000). The native layout and behaviour are unchanged.

## Test (`tests/orbis/images/boundaries.c` and `boundaries_native.c`, checks in `run.py`)

`boundaries` is run twice, as `sh -c 'ulimit -s 200; ulimit -d 4100; exec ./boundaries $$'`
and with `ulimit -s 8192`: `getpid` (20) is not yet in the Orbis table, and the pid is needed for
`kern.proc.vmmap`. (Rounds 2 and 3 ran it with `grow`, touching 190 KiB below the top;
the fixed stack does not grow, so round 4 checks only the map.) Each "unchanged" check compares two complete, successful map snapshots. A failed
snapshot fails the check.

The neighbour checks (`neighbour`) prove the effect: before the call, only a named mapping lies in the extended
16 KiB pages; after the call, its part in those pages has disappeared (`munmap`) or has a new protection (`mprotect`), its parts
outside them and all other mappings are as they were, and the number of entries matches. An implementation that does nothing fails.

| Check | Before round 1 | Before round 2 | After |
|---|---|---|---|
| every mapping starts on a 16 KiB boundary | FAIL | FAIL (MAP_STACK, stack at the limit) | ok |
| no two mappings share a 16 KiB page | FAIL | FAIL | ok |
| stack grew 190 KiB below the top (limit 200 KiB) | — | FAIL (unaligned boundary) | (rounds 2–3) ok; round 4: replaced below |
| main stack: one 2 MiB entry below the top, without `GROWS_DOWN`, 16 KiB guard below it, with a 200 KiB and 8 MiB limit | — | — | ok (round 4) |
| `munmap` of the second 4 KiB of the MAP_STACK region changes only its first 16 KiB page | — | FAIL (guard removed) | ok |
| `mprotect` of the top 4 KiB of the stack changes only the top 16 KiB page of the stack | FAIL | ok | ok |
| `munmap` of the lowest 4 KiB of the stack changes only its lowest 16 KiB page | FAIL | ok | ok |
| `mprotect` from the shared page above the top is clipped and changes only it | SIGBUS | FAIL (`EINVAL`) | ok |
| wrapping `munmap` and `mprotect` ranges (4 of them), `munmap` above the top | EINVAL, unchanged | the same | the same |
| FreeBSD process: MAP_STACK, stack limit and native shared page | — | — | ok |

Overflow: `size < len` and `addr + size < addr` in `sce_page_range` catch the wrap-around. The end
of the range is checked for `munmap` by `kern_munmap`; `mprotect` clips it to the map as FreeBSD does.

## Round 3: placement by the kernel and order of the MAP_ANON checks

### Placement with MAP_ALIGNED_SUPER (MEASURED before the fix, READ)

- `sce_vm.c` passed `MAP_ALIGNED_SUPER` through unchanged. Checks:
  - `MAP_ALIGNED_SUPER` gives `VMFS_SUPER_SPACE` without alignment. `pmap_align_superpage` does nothing
    below 2 MiB (`amd64/pmap.c:10340`), and above it aligns according to the offset and colour of the object.
  - The `kern_mmap` hint and the fallback address of `vm_map_find_min` are
    `round_page(vm_daddr + lim_max(RLIMIT_DATA))`, aligned only to 4 KiB (`vm_mmap.c:357`,
    `:1658`). For a Sony process `vm_daddr` is 0, because `imgact_sce` does not set it.
  - `vm_map_find_locked` applies explicit alignment (`VMFS_ALIGNED_SPACE(n)`, through
    `vm_map_alignspace`) after each search, also with those hints
    (`vm_map.c:2269`).
- Measurement: two `MAP_SHARED|MAP_ANON|MAP_ALIGNED_SUPER` mappings of 0x1000 each (RW and R), with
  `ulimit -d 4100`, landed at 0x…63000 and 0x…67000, that is in one 16 KiB page.
- **Fix (Sony path only):** `MAP_ALIGNED_SUPER` becomes `MAP_ALIGNED(21)` from 2 MiB upwards
  (an address aligned to 2 MiB is aligned to 16 KiB; anonymous superpages with offset 0
  stay) and `MAP_ALIGNED(14)` below it. Every placement chosen by the kernel thus has an explicit
  alignment of at least 16 KiB. A file mapping of ≥ 2 MiB with an offset not aligned to 2 MiB loses the
  matching of the address to the offset modulo 2 MiB (cost: no superpages for such a file).
  *Native:* `sys_mmap` unchanged.
- After the fix: 0x…ac000 and 0x…b0000, separate 16 KiB pages (MEASURED).

### MAP_STACK|MAP_ANON with an offset

- FreeBSD rejects an explicit `MAP_ANON` with fd ≠ −1 or offset ≠ 0, before it looks at MAP_STACK
  (`vm_mmap.c:240`). The round 2 adapter zeroed the offset for MAP_STACK earlier, so
  `mmap(MAP_STACK|MAP_ANON, offset 0x4000)` succeeded (MEASURED).
- Fix: the same check, in the same order, before handling MAP_STACK. After the fix
  `EINVAL`, map unchanged (MEASURED).

### Test

`boundaries` also checks:

- `AT_USRSTACKBASE` must exist and be aligned to 16 KiB; its absence fails the check, and is not skipped;
- the stack after growth has exactly the expected size (top − 0x30000);
- two SUPER mappings;
- MAP_STACK|MAP_ANON with an offset.

`boundaries_native` requires the top of the stack and exactly 200 KiB.

## Round 4: fixed main stack of the Sony process (review points 4 and 5, implemented)

### Two defects it removes

- **4 KiB guard at the end of the reservation.** `vm_map_growstack` limits the growth to the free space
  in the reservation minus the `stack_guard_page` guard (`vm_map.c:4787`, `:4827`). With `maxssiz` of 512 MiB
  and a limit at least as large, the stack could reach the base of the reservation B + 4 KiB, and then
  `munmap(B + 4K, 4K)` extended to the 16 KiB page covered the guard. A growth `sgrowsiz`
  that is not a multiple of 16 KiB broke the alignment earlier.
- **Permanent rounding through `sv_fixlimit` (round 2).** `kern_proc_setrlimit` passes the new
  limit through `sv_fixlimit` before writing (`kern_resource.c:750`), so the stored hard limit was
  rounded and inherited, also after a native `exec`; also through the passed sysctl 202
  (gap op-s98.11).

### Facts (MEASURED)

- PS4 11.00, `m2_s07_stack` (`tests/experiments/m2_s07_stack.expected`,
  [s07-stack.md](s07-stack.md)), system process SceSpZeroConf, not a game:
  - `kern.usrstack` = 0x7eeffc000;
  - main stack: **one 2 MiB RW entry**, 0x7eedfc000–0x7eeffc000, flags 0 (no growth marking),
    just below `usrstack`;
  - below it 16 KiB with no rights, above it 16 KiB r-x (type 5: shared page or sigcode);
  - `RLIMIT_STACK` cur = max = 2 MiB;
  - thread stacks have the same shape (2 MiB, some 128 and 64 KiB, with 16 KiB without rights below each);
    all 81 boundaries are multiples of 16 KiB.
- PS4, `pthread_attr_get_np` of the main thread: 2 MiB (orbsdk doc-8); consistent with the map.

### Implementation (`imgact_sce.c`, `sce_fixed_stack`)

After a successful `exec_map_stack()`, in the Sony process:

1. `vm_map_remove` of the FreeBSD reservation `[vm_maxsaddr, vm_stacktop)` (the downward-growing stack and the
   stack gap with the 4 KiB guard);
2. `vm_map_fixed` of the guard `[top − 2 MiB − 16 KiB, top − 2 MiB)` with `MAP_CREATE_GUARD`;
3. `vm_map_fixed` of an ordinary anonymous mapping `[top − 2 MiB, top)` with the protection that
   `exec_map_stack` would give (`imgp->stack_prot` or `sv_stackprot`; from round 5 RW); `vm_map_insert`
   reserves swap for the whole range, so the stack is "reserved in full";
4. `vm_maxsaddr = top − 2 MiB`, `vm_ssize = btoc(2 MiB)`.

Condition: `vm_stacktop == sv_usrstack`, aligned to 16 KiB; otherwise `ENOEXEC`. The Sony process does not
get `MAP_ASLR_STACK`. The `sv_fixlimit` from round 2 is removed (round 5 introduces a different, pinning
limit; below). Round 5 also changes steps 2–3: `vm_map_insert` under the lock instead of `vm_map_fixed`,
with limits and `racct` (below).

### Every interaction with `exec_map_stack` and the rest of FreeBSD (READ, `kern_exec.c`, `vm_map.c`)

- `exec_map_stack` still does everything except the stack: the size of the reservation (`maxssiz`, without changing
  `RLIMIT_STACK`, because `imgp->stack_sz` = 0), maps the shared page (without ASLR below
  `sv_shared_page_base`), sets `vm_stacktop`, `vm_shp_base`, `vm_maxsaddr`, `vm_ssize`. We replace
  only the stack mapping and two fields.
- `p_sysent` is already Sony before `exec_map_stack` (round 1), so the addresses come from `orbis_sysvec`.
- `exec_copyout_strings` (strings, `ps_strings`, auxv) writes later below `vm_stacktop`, already into the
  new mapping (MEASURED: `AT_USRSTACKBASE`, `AT_TIMEKEEP`, the auxv tests in `pages` and the rest of
  `run.py` pass).
- `AT_USRSTACKBASE` = `round_page(vm_stacktop)`, `kern.usrstack` = `round_page(vm_stacktop)`: unchanged.
- `vm_map_growstack` no longer applies to the Sony stack: the entry has no `MAP_ENTRY_GROWS_DOWN`, and below it lies
  the guard. A fault below the stack hits the guard (SIGSEGV), not the growth.
- `racct` (`RACCT_STACK`) and `ki_ssize`: `vm_ssize` = 2 MiB after `exec`. After `fork`, `vmspace_fork`
  counts the child's `vm_ssize` only from `GROWS_DOWN` entries (`vm_map.c:4369`), so the Sony child has
  `vm_ssize` 0. This is only bookkeeping (`ki_ssize`, `RACCT_STACK`); the child's layout is the same.
- `kern.proc.vmmap`/`procstat -v` show the stack as an ordinary `sw` entry and guard `gd`.
- `exec_free_abi_mappings`, `vm_shp_base` and the shared page: unchanged.

### External `setrlimit(RLIMIT_STACK)`

Round 4 described this as "the same as natively". That was wrong (review of round 4, MEASURED below):
the native stack has a reservation `maxssiz`, in which nothing else may lie, and the fixed Sony stack
does not have it. The fix is in round 5, below.

### Costs and differences

- Memory: 2 MiB of reserved anonymous space per process, pages arrive lazily (previously
  128 KiB plus 512 MiB of address space itself).
- A program that needs more than 2 MiB on the main stack gets SIGSEGV on the guard, as on
  PS4.
- `RLIMIT_STACK` does not limit or change the Sony stack (MEASURED: 200 KiB and 8 MiB, the same
  layout); from round 6 the Sony process sees it as min(limit, 2 MiB) in 16 KiB steps.
- *Native:* the code works only in `imgact_sce`. `exec_map_stack`, `vm_map_growstack`,
  `stack_guard_page`, `maxssiz` and `sgrowsiz` are untouched. `boundaries_native` still sees growth
  up to the limit (200 KiB) and the native MAP_STACK.

### Open layout differences

- **Top of the stack:** PS4 `kern.usrstack` 0x7eeffc000, ours 0x7fffffffc000. We keep our address
  of the stack and of the shared page; the layout of the Sony process's address space is a separate question.
- **Stack protection:** closed in round 5 (RW as on PS4).
- The PS4 measurement comes from a system process; the game (application S54, op-5ry.55) may differ.

### Alternatives (rejected before the decision)

| Variant | Point 4 (4 KiB guard) | Point 5 (limit) | Sony only | Reason for rejection |
|---|---|---|---|---|
| growth + `sv_fixlimit` (round 2) | no | no (permanent rounding) | yes | review |
| `P2_STKGAP_DISABLE` for the Sony process | yes | no | **no**: cleared in `do_execve` (`kern_exec.c:922`, after imgact from `:768`); it survives only `P2_STKGAP_DISABLE_EXEC`, which passes to the child's native `exec` | also no guard |
| global `stack_guard_page = 4` | yes | no | **no** | owner's prohibition |
| own handling of growth (hook in `vm`, ADR-011) | yes | yes | yes | new hook in `vm` for one case; ADR-010 |
| **fixed 2 MiB stack + 16 KiB guard** | yes | yes | yes | chosen, consistent with PS4 |

## Round 5: limits, exclusive insertion, `setrlimit` from outside, RW stack

### Limits and `racct` of the fixed stack

- Before: `vm_map_fixed` does not check `RLIMIT_AS` (`RLIMIT_VMEM`) or `RACCT_VMEM`/`RACCT_STACK`, and
  setting `vm_ssize` does not charge `RACCT_STACK`. MEASURED (state of round 4):
  `sh -c 'ulimit -v 1024 && exec ./syscalls'` ran the image with a 2 MiB stack at a 1 MiB limit.
- Now `sce_fixed_stack` under the map lock:
  1. removes the reservation (`vm_map_delete`);
  2. calls `kern_mmap_racct_check(td, map, 2 MiB)`: `RLIMIT_VMEM` relative to `map->size` and
     `RACCT_VMEM` (and `RACCT_MEMLOCK` with `MAP_WIREFUTURE`), as `vm_mmap` does;
  3. with `racct_enable` charges `RACCT_STACK` with 2 MiB; on refusal it returns `RACCT_VMEM` to
     `map->size`;
  4. inserts the guard and the stack through `vm_map_insert`;
  5. on error removes the inserted guard and reverses both charges.

  The guard is not counted in `map->size` (`MAP_ENTRY_GUARD`, `vm_map.c:1830`).
- An error ends `exec` (the address space has already been destroyed, so the process dies). `imgact_sce`
  prints `imgact_sce: the main stack cannot be mapped (error N)`. MEASURED after the fix: with
  `ulimit -v 1024` the message with error 12 and "Abort trap"; with `ulimit -v 65536` the image works; the system
  keeps working.

### Exclusive insertion

`vm_map_fixed` without `MAP_CHECK_EXCL` first removes what lies in the range. With `kern.maxssiz`
smaller than 2 MiB + 16 KiB the new stack reaches beyond the removed reservation and could delete an image
segment. `vm_map_insert` under the lock refuses on overlap (`KERN_NO_SPACE`), so a collision ends
`exec` with `ENOMEM`. `maxssiz` is a loader tunable; there is no test for it in the VM (we do not change it
in the image).

### `setrlimit(RLIMIT_STACK)` from outside

- Problem (READ, `kern_resource.c:768`–`:795`): when the current limit changes,
  `kern_proc_setrlimit` calls `vm_map_protect` on `[round_page(vm_stacktop) − limit, …)`.
  `vm_map_protect` walks the entries across holes. Natively the range lies within the stack reservation, in which
  nothing else lies. The fixed Sony stack has no reservation, so the range may cover unrelated
  mappings, and split the stack at a 4 KiB boundary.
- MEASURED (state of round 4): `spin` started with `ulimit -s 8192`, the native helper
  `rlimit_native` sets it to 200 KiB through `kern.proc.rlimit`. The stack 0x7fffffdfc000–0x7fffffffc000
  split into `---` 0x7fffffdfc000–0x7ffffffca000 and `rwx` 0x7ffffffca000–0x7fffffffc000:
  a split at a 4 KiB boundary and the rights of the lower part of the stack removed.
- Round 5: pinned limit. The Orbis `sv_fixlimit` reported `RLIMIT_STACK` as 2 MiB/2 MiB, so
  the branch with `vm_map_protect` never ran. **Rejected in round 6**, because it allowed
  raising the hard limit without privileges (below).

### Round 6: monotonic view of the limit instead of pinning

- **Permission bypass in round 5 (MEASURED).** `kern_proc_setrlimit` checks permissions for the
  *request* against the stored hard limit (`kern_resource.c:694`), and only then calls
  `sv_fixlimit` and writes the result (`:750`). Pinning turned every request into 2 MiB/2 MiB.
  Measurement on the round 5 kernel, process `nobody`, inherited hard limit 200 KiB:
  - a request of 64 KiB passed and wrote 2 MiB/2 MiB;
  - the next request of 2 MiB passed (`raise-setrl-errno=0`).

  The hard limit rose from 200 KiB to 2 MiB, and children would inherit this higher limit.
- **Fix (`orbis_sysvec.c`, `orbis_fixlimit`):** each of `rlim_cur` and `rlim_max` is
  min(value, 2 MiB) rounded down to 16 KiB (a negative value and `RLIM_INFINITY` give 2 MiB).
  - The function is monotonic and never raises a value: v(x) ≤ x, and x ≤ y ⇒ v(x) ≤ v(y),
    so `cur ≤ max` is preserved.
  - The stored value is v(request) ≤ request, and the request passed the permission check.
    An unprivileged process therefore cannot store anything beyond what it could have requested: the hard limit
    can only shrink.
  - Values ≥ 2 MiB are read as 2 MiB, as on PS4.
- **What the protection branch of `kern_proc_setrlimit` then does:** it compares the old and new limit as seen through
  v. Both are multiples of 16 KiB not greater than 2 MiB, so the range
  `[top − larger, top − smaller)` lies in the fixed stack and is aligned to 16 KiB:
  - lowering the limit removes the rights of the part of the stack below the new limit;
  - raising it restores RW (`sv_stackprot`).

  This is the FreeBSD semantics for lowering a limit, and I consider it acceptable: the process itself (or its
  owner) limits its own stack, and the change touches no other mapping and does not break the 16 KiB
  invariant. The stack at `exec` stays fixed, 2 MiB regardless of the limit (on PS4 the limit is always
  2 MiB). An inherited limit below 2 MiB therefore does not remove rights at `exec`; only the view of the
  limit is smaller until someone changes it. I considered matching the stack size to the limit at `exec`,
  but rejected it: it would change the layout relative to PS4 without need.
- **What is stored and inherited:**
  - a store happens only on an explicit setting of the limit for a Sony process, and is not higher than the
    request (2 MiB for requests ≥ 2 MiB, rounded down to 16 KiB for smaller ones);
  - an inherited limit that nobody sets stays unchanged;
  - children (today there are none: Orbis fork gives `ENOSYS`) would inherit the stored value, which is never
    higher than the request, and therefore not higher than the setter's hard limit.
- **AT_USRSTACKLIM:** the native auxv write takes the raw `pl_rlimit[RLIMIT_STACK].rlim_cur`
  (`imgact_elf.c:1551`). `orbis_copyout_auxargs` rewrites this entry after the native write to the value
  seen through v. MEASURED: before the fix 0x32000 (200 KiB) and 0x800000 (8 MiB); after the fix
  0x30000 and 0x200000.
- MEASURED after the fix:

  | Case | Result |
  |---|---|
  | root, `spin` with 8 MiB, setting 200 KiB | read 192 KiB; map: only `[top − 2 MiB, top − 192 KiB)` has `---`, the rest of the stack `rw-`, guard and other entries unchanged |
  | `nobody`, hard 200 KiB: request 8 MiB | `EPERM`, read 192 KiB |
  | `nobody`, after that lowering to 64 KiB | read 64 KiB |
  | `nobody`, after that raising to 2 MiB | `EPERM`, read still 64 KiB |

### RW stack

- `orbis_sysvec.sv_stackprot` = `VM_PROT_READ | VM_PROT_WRITE`. The stack is RW as on PS4 (`p=3`),
  and `AT_STACKPROT` follows from it (`imgact_sce` does not set `stack_prot`). MEASURED: `spin`
  `AT_STACKPROT` from EXECUTABLE to NONEXECUTABLE, stack `rw-`.
- Nothing needs an executable stack: signal trampolines are in the shared page
  (`sv_sigcode` in vdso, `SV_DSO_SIG`), and the test images do not execute code from the stack (`run.py`
  passes in full).
- *Native:* `sv_stackprot` of the native sysvecs unchanged.

### `vm_ssize` after fork

`vmspace_fork` counts the child's `vm_ssize` only from `GROWS_DOWN` entries (`vm_map.c:4369`), so the
Sony child would have 0. Today this is dormant (Orbis fork gives `ENOSYS`); recorded for op-s98.9. The fix
is not trivial (the sysentvec has no hook after `vmspace_fork`).

### Test

- `boundaries` also compares `kve_flags` and `kve_type` in the snapshots (the type of unrelated mappings; the
  parts of the named mapping have no type, because truncating an untouched anonymous entry gives it an object
  and its type changes from NONE to SWAP).
- The guard below the stack must have `KVME_TYPE_GUARD` (an entry from `MAP_CREATE_GUARD`, not an ordinary
  `PROT_NONE`).
- Stack `rw-`. A probe of changing the protection of the top page of the stack changes it to `rwx` and back: `R`
  would take away writes to the test's own frames, argv and auxv, which lie in this page.
- `run.py`:
  - `ulimit` settings are joined with `&&`;
  - new checks: `kern.proc.rlimit` on a running `spin` (map unchanged, read 2 MiB) and
    `ulimit -v 1024` / `65536`.

## What remains

- If Sony processes ever got ASLR, `exec_map_stack` randomises the stack and the shared page with
  4 KiB granularity, and `sce_fixed_stack` will refuse (`vm_stacktop != sv_usrstack`). Those addresses
  will then need to be aligned too.
- The shared page cannot be removed by `munmap` of an address in its 16 KiB page: the extended range
  ends at 0x800000000000, above `sv_maxuser` (0x7ffffffff000), so `kern_munmap` gives
  `EINVAL` (MEASURED: "munmap past the top of user space"). `mprotect` of this range
  is clipped and changes only the shared page, as on PS4 (`s07-more.md`).
- The stack limit set for a Sony process is stored as min(request, 2 MiB) rounded down to
  16 KiB, never higher than the request; lowering removes the rights of part of the fixed stack (round 6, above).
- `kern.maxssiz` < 2 MiB + 16 KiB: a collision ends `exec`, without a test in the VM.
- The child's `vm_ssize` after fork (op-s98.9).
- Open layout difference from PS4: the top of the stack (0x7eeffc000 versus 0x7fffffffc000).

## For chapter 05 (coordinator)

Proposed sentences (accepted in chapter 05 with two review fixes of round 6: "monotonic" refers to normalised limits, and "never another mapping" means "only the original stack interval"; the process's `MAP_FIXED` may replace the page there):

- No two mappings of a Sony process share a 16 KiB page, because only then is the extension of
  `munmap`/`mprotect` in `sce_vm.c` safe.
- The shared page lies on a 16 KiB boundary (`orbis_sysvec.c`), the main stack is a fixed 2 MiB RW with a
  16 KiB guard without growth, and `RLIMIT_STACK` is read as min(limit, 2 MiB) in 16 KiB steps
  (`imgact_sce.c`, `orbis_sysvec.c`; on PS4 2 MiB), MAP_STACK is an ordinary anonymous
  mapping, and every placement chosen by the kernel has an alignment of at least 16 KiB.
- A range outside the map: `munmap` gives `EINVAL`, and `mprotect` clips, as FreeBSD and PS4 do.

Cases for the console (clipping of `mprotect` above the top, MAP_STACK, RLIMIT_STACK) are in the note of
bead op-5ry.56.
