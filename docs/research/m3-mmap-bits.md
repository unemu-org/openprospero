# M3 mmap bits — op-gf6.14

Local implementation on `m3/mmap-bits`, 2026-10-20. Scope: Orbis syscall
477, retaining the S07 16 KiB rules. No direct-memory device, 586, 572, 643,
or game/system budget accounting. Architecture documents are unchanged.

## Evidence and bit table

`orbdata@f35563c2bf5ff4bf8baf0e474a01c445674bab7f` is the lock in
`contracts/orbdata.lock`. The existing syscall record refers to
`measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x2990]`:
477. Export `mmap` (`BPE9s9vQQXo`, 0x125a0) reaches that stub with six
arguments. These are **orbdata observations**, not measurements of kernel
semantics for every flag.

The table below distinguishes **READ** (11.00 wrapper inspection, summarized
in S02/S07), **MEASURED** (a recorded console/guest observation), and
**ASSUMED** (our compatibility choice). References are behavior descriptions;
no Sony bytes, disassembly, or decompiled source are included here.

| Sony input | FreeBSD request / effect | Evidence |
|---|---|---|
| prot `0x01` | `PROT_READ` | S07, BSD CPU protection correspondence; existing adapter |
| prot `0x02` | `PROT_WRITE` | S07, existing adapter; libc heap requests RW, measured guest trace below |
| prot `0x04` | `PROT_EXEC` | S07, existing adapter |
| prot `0x10` | GPU read attribute; remove from CPU prot | READ S02/S07; CPU/GPU split required by chapter 05; no GPU export yet |
| prot `0x20` | GPU write attribute; remove from CPU prot | READ S02/S07; same limitation |
| flag `0x000001` | `MAP_SHARED` | READ S02 direct/reserve wrappers; no dmem implementation here |
| `0x000002` | `MAP_PRIVATE` | Existing BSD correspondence; ASSUMED for raw Sony call |
| `0x000010` | `MAP_FIXED` | READ S02/S07 wrappers, including libkernel stack guard at 0xd745 |
| `0x000080` | `MAP_EXCL` when FIXED, otherwise consume | READ S02 NO_OVERWRITE; mapping to FreeBSD EXCL is the chapter 05 adapter choice, not a new console measurement |
| `0x000100` | `MAP_GUARD`, remove SHARED/PRIVATE/ANON | READ S02 ReserveVirtualRange (`0x101` plus alignment), S07 stack guard (`0x110`); chapter 05 |
| `0x000200` | `MAP_HASSEMAPHORE` | ASSUMED, retain previously accepted BSD bit |
| `0x000400` | Validate STACK, then one plain anonymous private mapping | READ libkernel 0xd550 / S07 boundaries; pre-existing adapter, unchanged |
| `0x000800` | `MAP_NOSYNC` | ASSUMED, retain previously accepted BSD bit |
| `0x001000` | `MAP_ANON`; default PRIVATE if neither class given | READ flexible wrapper 0x17340 (S02); measured S07 anonymous mappings |
| `0x002000` | SYSTEM metadata, **zero native flag bits** | READ MapNamedSystemFlexibleMemory (S02); MEASURED OpenProspero libc heap failure in S98.17 §14. Ordinary anonymous mapping follows chapter 05; budget exclusion deferred to op-gf6.7 |
| `0x004000` | `MAP_EXCL` | ASSUMED legacy compatibility: previously accepted; FreeBSD 9 did not have EXCL; Sony support remains unknown |
| `0x020000` | `MAP_NOCORE` | ASSUMED, retain previously accepted BSD bit |
| `0x040000` | `MAP_PREFAULT_READ` | ASSUMED, retain previously accepted BSD bit |
| `0x080000` | `MAP_32BIT` | ASSUMED, retain previously accepted BSD bit |
| `0x200000` | Consume; no VM flag | READ S02 direct wrapper accepts it; ignoring placement effects is ASSUMED/chapter 05 |
| `0x400000` | Consume; no VM flag | READ S02 flexible/direct wrappers; ignoring coalescing/placement effects is ASSUMED/chapter 05 |
| `0xff000000` field | Rebuild `MAP_ALIGNED(n)` from unsigned Sony exponent | READ S02/S07 alignment wrappers; existing 16 KiB minimum and SUPER handling retained |
| Every other flag / protection bit | `EINVAL` with existing `unsupported mmap: prot … flags …` diagnostic | Fail-closed chapter 03 policy |

The production table is `sce_mmap_bits[]`, rather than a native allowlist.
In particular Sony SYSTEM never accidentally becomes native GUARD. For normal
non-anonymous mappings, absence of SHARED/PRIVATE is left for FreeBSD to
validate; only anonymous/STACK requests get the historical private default.
Reservation CPU protection, fd, original offset and permitted translated
GUARD flags are checked before STACK rewriting or 16 KiB normalization, using
FreeBSD's GUARD preconditions. In particular offsets 1..0x3fff cannot become
zero and allow an unaligned returned pointer or FIXED address. The reservation
translation still deliberately consumes Sony SHARED/PRIVATE/ANON bits.
Explicit anonymous/STACK validation retains the S07 order (bad anonymous
offset cannot be hidden by STACK).

GPU/system attributes of successful 477 calls are stored in
`sce_proc.mmap_attrs`, protected by the existing personality lock. The interval
is the actual returned mapping, before restoring the file's in-page offset.
Replacement and successful widened munmap trim/split/remove these attributes.
On failed FIXED replacement without EXCL, the adapter rechecks the normalized
target under the native map's read lock and removes attributes from holes.
`vm_map_fixed` can delete the old range before `vm_map_insert` fails (for
example, swap reservation failure); syscall failure does not imply preservation
of that range. Surviving entries retain their attributes, including on early
validation/RLIMIT_AS failure; EXCL/NO_OVERWRITE cannot delete the old range.
The failure path uses the requested normalized interval, never `td_retval`.
Exec/exit release the list with the process
state. `system` is the named future game-budget exclusion point. No accounting
counter or limit is introduced. CPU-only mprotect leaves these GPU attributes
intact; GPU protection in mprotect is handled since op-gf6.8
(`t1-memory.md`). The future MAP
consumer must use live VM entries for CPU protection/backing and intersect
these attributes with the live map. This change does not implement that export
or attributes for mappings made by future non-477 facilities. Process-state
fork support is a separate existing work item (op-s98.9); it must copy these
attributes when implemented.

Sources: [S02](s02-direct-memory.md) sections 4, 5 and prototype translation;
[S07](s07-pages16k.md) section 2; [S07 boundaries](s07-16k-boundaries.md);
[S98.17](s98-17-eboot-blockers.md) section 14;
chapter 05's Sony bits and 16 KiB page decisions. Prototype branch `spike/s02`
was read with `git show` only; its dmem, query and budget implementation was
not imported.

## Hint address and 16 KiB placement

The failing recorded call is
`mmap(0x880000000, 0x1000000, PROT_READ|PROT_WRITE, 0x3000, -1, 0)`.
This is a 16 MiB anonymous SYSTEM heap, **without FIXED**. The adapter now
requests native PRIVATE|ANON|ALIGNED(14), RW, with that hint. It returns the
address that `kern_mmap` actually chose, adding the file's in-page offset only
for a file mapping. It does not report the requested hint as success when the
VM chose a different address.

Source inspection of the local pinned FreeBSD stable/15 tree
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`:

- `sys/vm/vm_mmap.c:kern_mmap` can move a hint falling inside the potential
  data/heap range to the end of RLIMIT_DATA. SYSTEM does not alter this.
- `vm_mmap_object` uses `vm_map_find_min` for non-FIXED mappings. That routine
  first searches at/above the hint, and can retry at its default address if
  the high search fails. FIXED uses `vm_map_fixed` instead.
- `sys/vm/vm_map.c:vm_map_find` can randomize even a nonzero hint with ASLR;
  the `vm.cluster_anon` setting also affects clustering. There is no universal
  promise to return `0x880000000`.
- With ASLR disabled, default `vm.cluster_anon=1`, a free suitable hint outside
  the potential heap, and room for the whole allocation, first-fit returns
  `0x880000000`. An occupied hint can return another free address and must not
  replace the old mapping. This is a source-derived expectation, not a guest
  measurement made during this work.
- The adapter rounds a non-FIXED hint upward and passes explicit alignment.
  Search fallback therefore also respects at least 16 KiB. SUPER continues to
  mean explicit 2 MiB alignment for sizes >= 2 MiB, 16 KiB below that. Invalid
  large alignment exponents remain intact for native EINVAL validation
  (unsigned extraction prevents accidental clamping of exponents >= 128).
  Fixed offsets/lengths, widened unmap/protect, stack layout and kernel
  PAGE_SIZE remain as before.

The guest test runs with `proccontrol -m aslr -s disable` and checks the free
heap hint, occupied-hint relocation, unaligned hint `0x880000001` becoming
`0x880004000`, rounded coverage, and writable first/last heap bytes.
It assumes the default clustering tunable. With ASLR enabled the exact numeric
return is intentionally delegated to FreeBSD; host tests check that the
actual VM return value survives the adapter.

**Open question:** PS4's address layout differs (S07: stack top 0x7eeffc000
versus our 0x7fffffffc000). Its hint fallback, ASLR policy, and any Sony
placement-bit semantics have not been measured here. No Sony address-window
policy or new fixed reservation is inferred from libc's heap hint.

## What 601 op 3 means

READ of the local 11.00 `libSceLibcInternal.sprx` and `libkernel.sprx`, outside
the repository (both SHA256 values match their pinned orbdata kernel facts), resolves libc's PLT entry 0x208 / GOT 0x137f88 through its
JMPREL symbol `OMDRKKAZ8I4#A#B`. The pinned orbdata name source
`external/ps4libdoc/system/common/lib/libkernel.sprx.json` calls that NID
**sceKernelDebugRaiseException**; libkernel exports it at 0x22d40.

Behavior, in our own words:

- Libc's allocation helper at 0x2f1e0 takes a failed allocation path through
  0x2f325, prepares failure context (including marker 0xaaaa and the allocation
  error), then chooses error `0xa002000e` if error reporting itself failed, or
  `0xa002008f` otherwise. A parallel failure path uses marker 0xbbbb.
- At 0x2f37e libc calls DebugRaiseException with that error and a zero second
  argument. Its next instruction, 0x2f383, is an unconditional illegal-
  instruction trap: the exact SIGILL offset recorded in S98.17 §14.
- Libkernel's 0x22d40 wrapper rejects a nonzero second argument. Otherwise it
  sign-extends the supplied 32-bit error into argument 1 and calls the 601
  stub at 0x1dd0 with op=3 and argument 2=0 (call at 0x22d59).

Thus **yes: this op 3 is a failure-path debug exception report after the
allocation error**, not the allocator asking for more memory. The wrapper
and name are evidenced; the kernel's debugger/exception delivery and return
semantics are not. Returning success would not avoid libc's following trap.
It remains ENOSYS with its existing diagnostic; it is not a trivial evidenced
no-op. Removing the heap mmap failure should avoid this particular branch,
but a fresh guest trace is needed to confirm startup proceeds.

## Changed files

- `kernel/sys/compat/sce/sce_vm.c`: explicit translation, retained attributes,
  replacement/unmap cleanup; original 16 KiB normalization retained.
- `kernel/sys/compat/sce/sce_dynlib.h`, `sce_dynlib.c`: attribute definition,
  per-process list, initialization and final-reference cleanup.
- `contracts/orbis/syscalls.toml`: 477 implementation description and suite anchor.
- `tests/orbis/images/mmap_bits.c`, `mmap_bits_native.c`, `mmap_probe.h`:
  guest mapping tests and shared kinfo observer.
- `tests/orbis/test_mmap_bits.py`: adapter and kinfo oracle host checks.
- `tests/orbis/build.py`, `run.py`, `test_run.py`: build registration,
  execution/contract recording, complete-output validation and its tests.
- `tests/orbis/images/pages.c`, `syscalls.c`: SYSTEM success and new unknown
  protection bit; run.py's diagnostic expectation changes with the latter.
- `tests/orbis/test_namedobj.py`, `test_sce_unresolved.py`: process-state test
  fixtures; final-reference cleanup test includes retained mmap attributes.
- `docs/research/m3-mmap-bits.md`: this evidence and handoff note.

## Contracts and validation

The existing 477 contract remains `partial`, retains its pinned orbdata fact,
and now anchors `tests/orbis/run.py#Sony mmap bits and native MAP_GUARD isolation`.
The runner requires every named check from both new images, both zero exit
codes, and no FAIL line. The old unknown-protection test now uses 0x40 because
0x10 is GPU_READ; its expected kernel diagnostic is updated. The existing
pages test now expects SYSTEM mapping success.

- `tests/orbis/images/mmap_bits.c` checks each table bit and CPU/GPU protection
  through `kern.proc.vmmap` kinfo, plus exclusion overlap, GUARD reservation /
  fixed stack guard, original nonzero offsets, unaligned FIXED reservations,
  invalid GUARD fd/STACK/flags, heap hints, alignment, invalid bits and classes.
  A self-only `kern.proc.rlimit` write temporarily lowers soft RLIMIT_AS to
  zero and restores it, checking that a failed FIXED request preserves the
  old mapping and contents. This is an **early** failure: stable/15's
  `kern_mmap_racct_check` runs before `vm_map_fixed`. It does not exercise
  deletion followed by failed insertion or observe private GPU/system metadata.
  A deterministic swap-failure guest test is not included: RLIMIT_SWAP
  enforcement requires `vm.overcommit`'s RLIMIT bit and a caller without the
  swap-limit bypass privilege; the normal root guest does not ensure either.
  No global accounting policy is changed to force exhaustion.
- `mmap_bits_native.c` is a native FreeBSD ELF: raw 0x2000 still makes a GUARD
  and raw RW/0x3000 still fails EINVAL. Guard kinfo flags are COW|NEEDS_COPY
  (3), as derived from native `vm_mmap_object` / `vm_map_insert`; guards have
  no CPU protection and cannot be replaced by FIXED|EXCL. Overlap returns
  **ENOMEM**, as native `vm_map_insert` returns KERN_NO_SPACE, which
  `vm_mmap_to_errno` maps to ENOMEM.
- Host `test_mmap_bits.py` compiles the production adapter with VM doubles.
  It checks exact forwarded flags/protections, original diagnostic arguments,
  16 KiB/file-offset behavior, actual return/error propagation, and metadata
  lifetime on failed calls, replacement and partial unmap. Its interval-map
  double deletes before a forced insertion failure as native `vm_map_fixed`
  does, independently checking the resulting VM holes and metadata removal,
  split/trim/whole-range cleanup, early failures, and EXCL preservation.
  Both review regressions fail against the original `d7677d8` adapter.
  Its kinfo tests
  run the guest parser against malformed/truncated/missing/wrong records.
  These tests prove adapter behavior, not native VM placement.
- Host runner tests reject incomplete marker output even with exit status 0.

Validation completed locally:

- Orbis host suite: 66 tests run, 64 passed, 2 existing skips.
- Contract host suite: 82 tests passed; pinned contract/generated-file check passed.
- Review follow-up: `sce_vm.c` cross-compiled with the local kernel's generated
  options and FreeBSD headers (`-Wall -Wextra -Werror`, unused parameters
  exempted, as for kernel headers). The original implementation also compiled
  `sce_dynlib.c`.
- Review follow-up: `mmap_bits`/`mmap_bits_native` cross-compiled, linked, and
  passed the build helper's Sony/native image validations. The original
  implementation also compiled the updated `pages`/`syscalls` images.
- `git diff --check` passed.

No VM, console, network, `tools/check.sh`, git commit or remote operation was
run. Host/contract checks and cross-compilation results are recorded in the
handoff. Guest execution and a fresh libc startup trace remain unmeasured.
Beads could not open the shared database lock outside this worktree's writable
sandbox; op-gf6.14 could not be claimed or closed in this session.
