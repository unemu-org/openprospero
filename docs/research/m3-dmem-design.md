# M3 direct/flexible memory — op-gf6.7

Design only, 2026-10-20, branch `m3/dmem`, base `aacb89a0bfdf`.
First delivery: the complete direct-memory allocation/map path below, without waiting
for 572, GPU execution, or an unmeasured flexible-memory charging policy.

## Evidence and limits

**M** = recorded console/guest measurement; **R** = local source/module read; **A** = proposed
compatibility policy, requiring a test, not a Sony fact.
Sources: [chapter 05](../architecture/05-memory.md), [S02](s02-direct-memory.md),
[S98.17 §16](s98-17-eboot-blockers.md#16-part-b-run-8--main-reached),
`tests/experiments/s02_{dmem,budget}.{c,expected}`, current `sce_vm.c` / `sce_dynlib.h`.
Prototype read with `git show spike/s02:<path>` (tip `ca4d8c17620c`):
`kernel/sys/compat/sce/sce_dmem.{c,h}`, `sce_vm.c`, `tests/orbis/images/dmem.c`.
Its 46 guest checks establish feasibility, not PS4 conformance; do not merge it.
FreeBSD reads refer to `~/src/orbkit-dev/freebsd-src`, stable/15 `03d26200a599`.

Per [chapter 11](../architecture/11-contracts.md), orbdata was read through git at
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f` (`contracts/orbdata.lock`), files
`measured/ps4/libkernel/{kernel,core,structures}.json`. Useful selectors:
`kernel.stubs.found[address=0x1c50/0x1c10/0x2290]` = 586/572/643;
`kernel.calls.found[at=0x17229/0x1763c/0x19006/0x18b90]` = size/alloc/available/query ioctls;
`core.functions.rTXw65xmLIA/L-Q3LEjIbgA/pO96TwzOm5E/C0f7TJcbfac` identify exports.
Static paths do not prove runtime order or complete structure sizes. Module references below
are image-relative virtual offsets in local 11.00
`libkernel.sprx` (SHA-256 `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f`).
Only behavioral descriptions and offsets belong in the repository.

## First calls, from eboot startup

1. **M:** S98.17 §16 records successful loader/libc startup, Base Mode / Gnm init,
   then 586 returning `ENOSYS`, the pool-choice diagnostic and `exit(1)`.
   Earlier 5/54 failures and missing trace-memory sysctls were tolerated. This is the available
   dynamic evidence; it contains no caller stack for 586.
2. **R:** entry through libkernel `0x286c8`, startup `0x29780`, then the eboot entry;
   a conditional libkernel startup path itself calls GetDirectMemorySize at `0x2a13c`
   and AvailableDirectMemorySize at `0x2a167`. Do not infer the caller from the error text:
   the fatal diagnostic is in libkernel's once initializer `0x16ff0`, not host source.
3. **R:** current local homebrew `obj/exp-host/exp_host.oelf`: `_start` `0x70398` →
   `_start_ps4_c` → `__libc_start_main` `0x70581` → constructors → host `main` `0x10eb0`.
   `main` selects `/data/opexp.cfg`, then opens the log and runs the selected experiment.
   Its linked musl allocator calls the `orbis-compat` `__mmap` interposer `0x75c0`.
   First carve: GetDirectMemorySize at `0x78c3`, AllocateDirectMemory at `0x78dc`
   `(0, size, max(128 MiB, request) rounded to 2 MiB, 2 MiB, type 0, &phys)`,
   then MapDirectMemory at `0x7934` `(&null, len, CPU_RW=3, flags=0, phys, 2 MiB)`.
   Failed map releases (`0x7993`); successful carves stay for reuse. Source: external
   `orbis-compat/src/orbis_mmap.cpp:addCarveLocked`, corroborated in binary.
4. **R, mandatory order within first direct call:** GetDirectMemorySize `0x16fd0`
   (also Allocate/Map/Available) runs `pthread_once(0x16ff0)`:
   optional `vm.ps4dev.trcmem_total/avail` MIB lookups → **586(-1)** (`0x17117`) →
   **5 open** `/dev/dmem0`, `1`, `2`, `O_RDWR=2` (`0x17151/0x1719d/0x171e9`) →
   **54 ioctl 0x4008800a**, 8-byte size output on selected fd (`0x17229`) →
   **653 blockpool_open(0)** (`0x17244`, failure only logs) → return cached size.
   Failed 586, selected-device open, or size ioctl exits; other opens are attempted but their
   failure is not independently fatal. Returning a pool index outside 0..2 is unsafe.
5. **R, next on the carve path:** Allocate `0x175d0` → **54 / 0xc0288001** at `0x1763c`;
   Map `0x17920` → helper `0x17990` → **477 mmap** via `0x125a0` at `0x17bb4`.
   Map adds SHARED and alignment (2 MiB here: high byte 21), offset = returned phys token;
   a null hint normally becomes `0x200000000` for this caller. It issues no allocation ioctl.
   Release `0x17800` → **54 / 0x80108002**, not 73; explicit unmap uses **73**.
   Named maps additionally call **588**; CPU/GPU users need 74 with GPU-bit translation.
   **572/643 are not prerequisites here**; 628 is a conditional container-1 path.

Static order after today's failure is a prediction, not a new guest trace. The current eboot
SHA-256 is `07924ba6bb4bdce493216cf1b4757a31ae9673bce20b8a5543faa5a08084e758`, oelf
`530c800429627c44dbc67f42f8618d322c23a00636c2c0088d8d84d0088d110a`; they differ from
S98.17 §0's earlier artifacts. Pin hashes in the next guest trace, capture 586's caller PC,
and distinguish libkernel startup, host malloc and the selected experiment. Imports alone
do not establish that GetType/Query/643, graphics ioctls or every experiment runs first.

## Device ABI to implement

LP64, little endian; offsets below are bytes. `u64` pointers are user addresses, never kernel
pointers. FreeBSD ioctl direction: `0x40` OUT, `0x80` IN, `0xc0` INOUT. Kernel returns BSD errno;
Sony wrappers translate, e.g. EINVAL 22 → `0x80020016`, EAGAIN 35 → `0x80020023`.

| Command / wrapper offset (R) | Payload, including padding; output |
|---|---|
| `0x4008800a`, init | 8 B: `u64 size` OUT |
| `0xc0288001`, Allocate `0x175d0`; Trace `0x19230` | 40 B: `u64 start@0,end@8,len@16,align@24; u32 type@32,pad@36`; start becomes phys |
| `0x80108002`, Release `0x17800`; Trace `0x192e0` | 16 B: `u64 start@0,len@8` |
| `0x80108015`, CheckedRelease `0x17890` | same 16 B |
| `0xc0208004`, GetType `0x17c50` | 32 B: `u64 offset@0,start@8,end@16; u32 type@24,pad@28`; last three fields OUT |
| `0xc0208016`, Available `0x18fa0` | 32 B: `u64 start@0,end@8,align@16,size@24`; start/size OUT |
| `0x80288012`, Query `0x18b20`, ForId `0x18bd0` | 40 B: `u32 container@0,flags@4,zero@8,pad@12; u64 offset@16,info_ptr@24,info_size@32`; nested output `{u64 start,end; i32 type,pad}` (24 B candidate) |
| `0xc0288010`, MiniApp `0x17740` | same writes as Allocate; privileged policy deferred |
| `0xc0288011`, Main `0x17690` | 40 B: first 16 B zero; `u64 len@16,align@24; u32 type@32`; phys OUT at 0; **not six-argument Allocate** |

Do not copy implicit padding from user input back as kernel data. Nested query size/flags,
short buffers and faults need independent validation; the candidate 24 B output follows S02,
not ioctl's 40 B outer size. Snapshot under lock, zero output, unlock before nested copyout.
Also R, deferred (unknown commands return ENOTTY, not success), each 24 B:
`0xc018800d` (`0x18710`): `u64 arg0@0,arg1@8; u32 arg2@16,pad@20` (meanings unknown);
`0xc018800e` suspend/resume (`0x187b0/0x18840`): `u64 start@0,len@8; u32 mode@16,pad@20`,
mode 0/1; variants `0x19470/0x19520` need separate policy reads;
`0xc018800f` protect/PID (now implemented with the restricted policy below;
`0x188d0/0x18970`): `u64 start@0,len@8; u32 pid@16,prot@20`,
ordinary protect writes pid=0. Field roles beyond the caller's writes remain unmeasured.
ReserveSystem `0xc010801a`, ClearGame `0x2000800b`, batch `0xc0408013/0xc0388014/0x80108017`,
trace policy, 379, 628 and blockpool 653–657/673 are separate work, not demo success stubs.

## Measurements that supersede the spike

| Evidence | Consequence |
|---|---|
| D1: `586(-1) rc 0 failed 0 size 0x30000000` | **586 returns 0; 0x30000000 is GetDirectMemorySize (768 MiB)**, not the syscall result. Older orbsdk 0x120000000 is a different profile. |
| D2: 4 KiB length, align 4/48 KiB, type 11 → `0x80020016`; 8 GiB → `0x80020023`; start 4 KiB succeeds | Validate length/alignment/type; accept unaligned search starts (round-up policy A), unlike the prototype. |
| D3 phys `0x200ea00000`, query-next D5 returns `[0,0x10000)` type 3 | Absolute phys tokens, search/query coordinates and reported size cannot be equated from this sample. |
| D4 second mapping succeeds without explicit 643 | No prototype EBUSY gate; byte coherence still needs checking on the console. |
| D5 GetType at presumed hole succeeds; checked release at another presumed hole gives `0x80020002` | ENOENT for every GetType hole is unproven; outputs were not logged. |
| D6 release succeeds; 572 then errno 13; same token reallocated, byte0 zero | Revoke mappings and zero reuse; the sample tests one queried VA and one byte, not every alias/page. |
| B1 768 MiB configured, 754 MiB available; B2 untouched maps reach 1024 MiB, available unchanged; B3 SYSTEM succeeds | Reject 448 MiB default and eager mmap-length enforcement. Neither hard limit nor SYSTEM exemption was tested at charged exhaustion. |
| B4 MADV_FREE succeeds, available unchanged, another map succeeds | Does not prove charged pages were refunded: the experiment never touched them. |

572 D3's 72-byte dump has start/end/phys at 0/8/16, prot `0x33` at 24, type 3 at 28.
At **32** the bytes decode as `0x12` followed immediately by `anon:000000015357\0`.
Use an explicit byte serializer: candidate flags byte@32, name@33 (32 B), zero tail to 72;
the prototype's `u32 bits; char name[32]` puts the name at 36 and is wrong for this sample.
Direct=2 and committed=16 explain `0x12` (**A** bit meanings); other bits/total size remain probes.

## Kernel model and integration

**A:** process-owned domain, three device-unit pools, sorted allocation intervals `[start,end), type`;
v1 unit 0 capacity = 768 MiB, units 1/2 openable but empty.
Make capacity/profile explicit, permitting the older 4.5 GiB configuration; never allocate it eagerly.
586(-1) returns unit 0; setting other values initially EPERM with a diagnostic (unmeasured).
Use synthetic phys tokens equal to pool offsets starting at 0 for v1: consistent across allocate,
mmap and query, not host physical addresses. This is a deliberate approximation of D3/D5;
keep token↔pool-offset translation centralized so later console profiles can change it.

One lazily created **FreeBSD vm_object per pool per memory type**, as chapter 05 specifies:
`vm_pager_allocate(OBJT_PHYS, NULL, capacity, ..., 0, cred)`; pool owns one reference,
each mapping another via `d_mmap_single`. Object pindex uses native 4 KiB pages; allocation,
release and mapping boundaries stay 16 KiB. Phys pager supplies zero-filled managed pages
on demand (`sys/vm/phys_pager.c`); no physical-contiguity promise or private physical allocator.
Set memattr before first page: type 0/10 WB, type 3 WC (chapter 05 policy, cache equivalence
unmeasured). Accepting types 1,2,4..9 as WB is **A**, log that fallback; 11 is measured invalid.
Do not change a populated object's memattr to implement 379; aliases must retain one cache mode.

Allocation **A**: lowest aligned fit in `[searchStart, min(searchEnd, capacity))`;
align 0 → 16 KiB; otherwise power of two ≥16 KiB. Round start up, end down;
checked additions/rounding prevent wrap, signed negative bounds rejected. Length must be positive
and multiple of 16 KiB; no fit → EAGAIN (observed for 8 GiB, generalization A).
Available uses the same gap walker, returns largest aligned gap (lowest tie, A). Direct allocation
consumes direct capacity once; VA aliases never consume it again. Native resource limits still apply.
Mapping checks full allocation coverage, same type across the range (A: EINVAL otherwise),
positive aligned length/offset, shared mapping; FreeBSD `vm_mmap_cdev` rejects PRIVATE.
Multiple shared aliases use the same object/offset. 643 wrappers at `0x197b0/0x197d0/0x197f0`
pass 2/1/4 and discard syscall errors; provide raw-call tests. Initially record/accept these
modes idempotently (A), without disabling aliases that already worked in D4; reject unknowns.

Release removes every VA overlap of the released object-offset range, including partial aliases,
before freeing pages with `vm_object_page_remove`; split intervals for middle release. Prevalidate
and reserve split records before revocation; errors must not publish a half-reusable interval.
73 removes VA/metadata only, not the direct allocation. Closing an fd does neither.
Checked release requires complete allocation coverage, ENOENT otherwise (partly measured);
ordinary release of holes succeeds (A). GetType v1 uses containing allocation, ENOENT on gaps
(A, consciously not claimed to reproduce D5); query flags 0=containing, 1=containing-or-next (A).

Extend existing `sce_mmap_attr` intervals, **not the spike's parallel `sce_vmr` list**:
store mapping kind (direct/flexible/reservation/other) and flexible reservation charge;
preserve GPU bits, SYSTEM and inline name from op-gf6.14/.15. Direct type/offset/backing identity
come from live VM object + entry offset, not a second independent VA→phys table.
Split/trim/merge all attributes together; direct release calls the same removal helpers as 73.
477 retains its bit table and 16 KiB placement; successful FIXED replaces old records,
failed destructive FIXED reconciles surviving VM entries and charges, EXCL failure changes nothing.
74 must strip/validate GPU bits and update attributes only after successful CPU protection;
CPU-only 74 preserves GPU metadata (current policy). 588 names must survive both operations.
572 intersects live VM entry bounds with metadata/type boundaries; CPU prot from VM, GPU/name
from metadata, direct token from object offset. Hole → EACCES as D6; next/short-size rules A.

Retain `sp->lock` as the v1 sleepable transaction lock across allocator, 477/73/74/588 and release.
**Avoid recursive acquisition:** current 477 holds it through `kern_mmap`; transplanting the
spike's self-locking callback would deadlock. `d_mmap_single` must use a locked helper/assertion;
all admitted dmem mmap paths follow this contract. Order: personality sx → VM map → VM object as native
KPI requires; release map locks before page removal, never acquire personality sx from a fault.
Preallocate split records outside VM locks; reconcile currently may allocate under a map read
lock, so refactor that helper before adding charge updates. No user copyout or M_WAITOK under
map/object locks. Concurrent allocate/map/release is serialized through publication/rollback.
Allocation result delivery is part of that transaction: native `sys_ioctl`'s final
INOUT copyout happens after the driver returns, so Orbis 54 adapts Allocate only.
It snapshots the public payload, retains the destination in a private kernel envelope,
and calls `kern_ioctl` with the original command so fd/capability checks still apply.
The driver copies out while holding `sp->lock` and removes the tentative allocation
on failure before unlocking. There is no writability preflight or second copyout after
commit. Other commands delegate to `sys_ioctl`; another device receiving the same
40-byte command retains normal INOUT copying. Native syscall dispatch is unchanged.

Initialize pools with `sce_proc_get`; losing lazy-init state must free its empty domain.
Existing `sv_onexec_old`/`sv_onexit` detach state through `sce_proc_free`; final `sce_proc_release`
drops pool object references and intervals, while VM mappings keep their own references until
vmspace teardown. Exec starts a new domain, including Orbis→native; surviving fd denotes only
a unit and resolves the calling Orbis process's new domain, never the previous image's pool.
Native callers are rejected at open/ioctl/mmap even with an inherited/transferred fd.
Register cdevs only with SCE support, expose via the Orbis jail's devfs rules; registration may
create global nodes, so visibility alone is not the isolation boundary. No native syscall override.

Fork/vfork/rfork remain missing in this delivery (op-s98.9). Before enabling them:
independent child metadata, referenced shared direct domain/objects,
vmspace membership and revocation across **all** members, including release racing fork/exit;
shared-VM children share VM metadata. Never copy sx/list heads or give the child empty allocation
state behind inherited shared mappings. Parent exit drops membership, not surviving child pages.
That cross-process release transaction needs a domain lock above per-map locks and stable
vmspace references; it is a prerequisite to fork enablement, not an implicit v1 guarantee.

## Flexible budget: separate reservation from charging

Flexible is ordinary anonymous non-guard memory; SYSTEM=0x2000 is already consumed by 477,
never forwarded as native GUARD. Maintain `game_reserved`, `system_reserved`, `direct_allocated`
separately. Direct/guard/file mappings do not count as game flexible. Splits, munmap, FIXED
replacement/failure and exec adjust the reservation ledger atomically under the VM transaction.
**Reservation is not consumption:** B2 forbids using `game_reserved` for PS4 admission/available.

Target charged ledger: `game_charged` counts unique committed flexible backing in 16 KiB units,
once across aliases; SYSTEM goes to its own ledger and is exempt from the game limit (**A**).
Configured budget 768 MiB (**M for this homebrew profile**, not all Sony titles). Available wrapper
`0x19070` returns `floor(max(raw_avail-1 MiB,0)/1 MiB)*1 MiB`;
754 MiB therefore implies raw avail in [755,756) MiB, **not a measured raw 754 MiB**.
Do not inject a fictional 14 MiB startup charge or hard-code Available to 754.

Charging on first materialization, MADV_FREE refund and refault are still **A**. Native anonymous
faults do not call `sce_vm.c`: neither a reservation counter nor a sampled resident-page count
implements durable commitment/enforcement (eviction, COW, fork and refault matter).
M3 budget acceptance needs experiments below to identify the charging event. Then use an
existing suitable VM KPI, or evaluate a personality-owned pager; if this requires
a VM change, use chapter 15's named-hook + ADR fallback. S02 proved direct objects, not this.
Until resolved, merge reservation bookkeeping and Configured only; leave Available unavailable
(ENOENT) rather than invent dynamic values, and do not impose an eager 768 MiB mmap cap.
75/MADV_FREE keeps VA/metadata and delegates native advice with 16 KiB bounds, without refunding
reservation. Charged refunds belong to the later measured policy. ENOMEM on charged
exhaustion, exact granularity and the failure channel are also unmeasured.

## Ordered implementation slices and acceptance tests (future work)

Each slice includes contracts/generated registration, focused host tests and a guest image/runner
anchor; retain existing native-personality, mmap-bits and mname regressions. No blanket success stubs.

1. **Demo unblock: 586 + 5/54 + cdev size/allocate/release + object-backed 477**, with lifetime,
   lock integration and metadata removal from day one. Include Available ioctl for the conditional
   startup/memory-census paths. This is the smallest coherent path; 586 alone only moves the fatal.
   Host: ioctl sizes/offsets/zero padding, deterministic gap search, arithmetic limits, rollback,
   callback under already-held sx, refcounts and native rejection. Guest: raw init sequence,
   128 MiB type-0 allocation/map at 2 MiB alignment, first/last 16 KiB writes, alias coherence,
   close-with-live-map, unmap then release, repeated exec/exit, two-process isolation.
   Then original eboot + hello601 config: capture call order/next blocker; require pool-choice,
   open/size failures gone and carve success. Full hello601 markers depend also on file/Gnm blockers.
2. **Allocator/query edge semantics + raw 643.** Add checked release, GetType, DirectMemoryQuery;
   host interval/fragmentation/overflow/property cases, nested copyout faults, short query buffers;
   guest D2/D4/D6 equivalents, partial release of multiple aliases, zero reuse across memory types,
   mapping holes/mixed types, race map vs release. Measured D2 codes are mandatory; first fit,
   largest gap, GetType holes, mode handling and partial release expectations are labeled A.
3. **572 + GPU 74 + 588 readback.** Host byte serializer/canary buffers, VM/metadata intersections,
   FIXED insertion failure, partial protect/unmap/name retention; guest 72-byte D3 dump, flags/name
   offsets, direct/anonymous/guard and post-release EACCES, GPU attributes and CPU permissions.
   D3 field offsets and D6 errno are M; unspecified flag bits, 72-byte total and size errors are A.
4. **Flexible reservation ledger + 75 + Configured sysctl through Sony 202 adapter.** Host exact
   split/replacement/failure accounting, SYSTEM exclusion, shadowed writes rejected; guest B2
   untouched 1 GiB still maps, B3 SYSTEM maps/names, MADV_FREE retains VA, Configured=768 MiB.
   Native sysctl tree stays unchanged. Extend existing Sony name2oid/numeric/metadata handling;
   don't register global `vm.budgets` nodes. 768/B2 are M; reservation classification is policy A.
5. **Measured flexible charging and Available/enforcement.** Gate on console experiment results;
   host admission/refund race tests and guest touched/untouched, SYSTEM, advice/refault, COW,
   exhaustion/rollback tests must match the chosen charging event. Read raw and wrapped sysctls;
   avoid testing a constant 754 MiB. Reassess chapter 15 risk/ADR before calling budget complete.
   Fork support remains gated on op-s98.9 and the domain lifetime protocol above.

## Console experiments that settle the remaining questions

Run later, separately authorized; none were run for this design.

- Pin title/auth/SDK context; raw 586(-1), size ioctl on **each** fd, raw budget sysctls before/after
  libc init. Compare app vs payload to distinguish 768 MiB from 4.5 GiB and determine units 1/2.
- Allocate with nonzero/unaligned bounds, alignment 0/16 KiB/2 MiB, fragmented gaps, all types;
  log input bounds, returned phys, GetType outputs and Query(0/1) outputs together. Establish
  search-coordinate↔phys translation, end exclusivity, first/largest fit and real holes.
- Map two aliases, compare writes both ways before/after raw 643(1/2/4/invalid); partial release,
  ordinary/checked holes, cross-type reuse, query every old VA. Catch faults in a separate process.
- Pattern-fill 572 buffers of several sizes with canaries; query direct/flexible/SYSTEM/guard,
  middle/next/hole and named mappings. Establish byte flags, name capacity, total/short-size rules.
- Repeat B2 with writes to every 16 KiB page in small batches, raw/wrapped available and resident
  stats after each batch; separate read faults, writes, mlock, SYSTEM and direct. Stop at a safe
  bounded limit; record syscall error vs fault/termination. Untouched B2 never measured exhaustion.
- On **charged** memory: MADV_FREE, munmap, fixed replacement, refault, pressure/eviction and
  aliases; observe refunds/double charges. Only after this choose the enforcement/refund mechanism.

This session wrote only this note. No code/build/VM/check.sh/network/console or git mutation.
`bd prime` could not load the shared Dolt database (`openat LOCK: operation not permitted`);
the Beads skill is absent at both instructed paths. No claim/close or tracker mutation was attempted.

## Slice 1 implementation evidence register (2026-10-20)

The paragraph immediately above records the earlier **design-only** session. This implementation
edits files on `m3/dmem`; no VM, `tools/check.sh`, network, console, commit or push was used.
No new console measurements are claimed. Supervisor decisions in the implementation request
approve the A policies below; they do not turn them into Sony measurements.

| Mark | Values used by this slice and their authority |
|---|---|
| **M** | Existing D1/D2/D6: selected pool 0; homebrew profile size `0x30000000` (768 MiB); 16 KiB allocation lengths, invalid type 11/alignment 4 or 48 KiB → EINVAL, oversized 8 GiB → EAGAIN; release revokes the sampled VA and reuse reads zero. The broader all-alias/all-page guarantees are implementation policy. |
| **R** | 586 selector `-1`, three `/dev/dmem0..2` opens with O_RDWR=2, 54 commands `0x4008800a`, `0xc0288001`, `0x80108002`, `0xc0208016`; payload sizes 8/40/16/32 and all field offsets/padding from the ABI table above. Recorded in `contracts/orbis/{syscalls,devices,types}.toml`; generated layout assertions include pad@36. Wrappers at `0x17117`, `0x17151..0x17229`, `0x1763c`, `0x17800`, `0x18fa0`, `0x17bb4` are the existing local 11.00 reads, not new runtime order. |
| **R** | Local stable/15 `vm_mmap_cdev` rejects PRIVATE, calls `d_mmap_single` before insertion and transfers one object ref; failed insertion drops it. `OBJT_PHYS` supplies zero pages; native pindices use 4 KiB. `vm_object_set_memattr` requires the object write lock and returns a VM status; page removal takes that lock and drops dirty pages with options=0. Native slot 586 remains `timerfd_gettime`. |
| **A** | Synthetic token=pool offset, starting at 0; capacity is the explicit compile-time homebrew profile. Units 1/2 have capacity 0. 586 setters return EPERM with a diagnostic. Open requires both FREAD/FWRITE (EACCES otherwise); native open/device ioctl/shared mmap return EPERM. Unknown device commands return ENOTTY. These errno choices, zero padding and LP64 alignment 8 are compatibility policy backed by host tests, not fresh measurements. |
| **A** | First aligned fit; alignment 0→16 KiB, otherwise power-of-two ≥16 KiB; round search start up/end down, clamp end to capacity, reject signed-negative bounds. No fit→EAGAIN; malformed lengths/types/ranges→EINVAL. Available returns largest aligned gap, lowest tie, `(start,size)=(0,0)` if empty. Release holes inside capacity succeeds; middle release splits allocations. |
| **A** | SHARED, full allocation coverage and one type per mapping; original offset/length must be positive-length 16 KiB ranges before 477 rounding. One lazy object per pool/type, owning ref plus mapping refs; types 0/10 WB, 3 WC, 1/2/4..9 logged WB fallback. Cache equivalence is unmeasured. All matching live VM aliases are removed before pages in every type object; 73 and close retain allocation. Exec domains and two-process pools are independent; fork remains out. |

Validation after review fixes: Orbis host suite **93 tests, 2 skipped**, contract tooling **82 tests**, contract
facts/generated-file check, changed kernel source syntax checks against local stable/15 headers,
and compile/link of the three new freestanding guest fixtures. Host doubles exercise padding,
gaps/limits, rollback, already-held sx, reference counts, release ordering and native rejection;
production `sce_proc_get/free/release` tests cover losing lazy init and VM refs surviving detach.
Guest/eboot acceptance remains **unrun**, as required; first/last 16 KiB writes, coherent aliases,
close/unmap/release and synchronized two-process isolation have runner anchors, not observed passes.
The guest also maps an allocation argument page read-only and requires three real syscall-54
Allocate attempts to return EFAULT, each leaving the entire capacity available. The host
transport double covers failed and partial copyout under the sx, retention of pre-existing
allocations, one successful delivery, sign-extended commands, copyin/fd/capability errors,
and ordinary INOUT delegation to other devices.

Orbis slot 59 remains nosys (exec/fork is op-s98.9). The fixture no longer attempts self-exec:
`run.py` launches four independent `dmem` lifetimes from the native shell, each leaving an
allocation and live bytes for exit. Every invocation must independently supply every guest
anchor and a zero exit status. Separate native rejection and two-process isolation invocations
also require their own complete output/status; an unchanged, present `sce_dynlib` malloc count
across the batch checks allocation/metadata cleanup. Native rejection opens all three units
and requires EPERM. Same-process inherited-fd exec transitions cannot be guest-tested in this
slice; host doubles retain fresh-domain resolution and native inherited-fd ioctl/mmap checks.

No semantic deviation from slice 1. There is no jail provisioner in this tree, so
`config/devfs.orbis.rules` supplies ruleset 100 (standard jail rules plus `dmem[0-2]`) for later
installation; no host/jail configuration was changed. Flexible charge/reservation accounting,
GPU-74 translation, 572/588 readback and fork stay in their later slices. Open questions remain
actual console token translation/cache equivalence and the already-listed edge semantics;
next authorized guest run must establish the original eboot's next blocker. Beads claim/close
remain unavailable: shared Dolt `openat LOCK: operation not permitted`; neither skill path exists.

## T2 scanin follow-up: direct-range protection and registrations (2026-10-22)

The owner selected inert headless option A after the research in
[t2-av-devices.md](t2-av-devices.md). READ fixes protect #15's 24-byte layout:
`u64 start,len; i32 pid; u32 prot`. Ordinary ProtectDirectMemory writes pid 0;
ForPID forwards its fourth argument. Both the static SceSysAvControl wrapper
and orbdata's `libkernel/core.json` caller for VideoOutSecondary (`0x24c0`)
pass protection `0x10`. These reads do **not** recover retail page-table,
PID-access, alias or engine semantics. Nothing here labels them MEASURED.

`sce_dmem.c` now supports #15 as direct-allocation access policy, separate from
CPU mmap/mprotect and VA GPU metadata. ASSUMED headless policy accepts mode
`0x10` as a device-readable grant and zero as revocation; other modes return
EOPNOTSUPP with a diagnostic. Only pid zero or the current PID is supported
(EPERM for any other PID, including negative IDs). A nonempty, signed,
16 KiB-aligned range must be completely covered by the caller's non-pooled
allocations. Gaps/pooled memory fail EACCES; arithmetic/alignment failures give
EINVAL. All coverage/hold checks precede mutation. Allocator records split at
range boundaries; protection affects only the requested range. It never
silently grants CPU access, removes CPU read permissions for mode `0x10`,
changes names, or claims to program an absent GPU/DCE page table.

This is enforced state: the new `sce_dmem_register` API requires type-compatible
allocation coverage with the device-read grant and a live contiguous VA alias
to the matching pool/type VM object at exactly the supplied token offsets.
Anonymous lookalikes, stale/replaced mappings, wrong offsets/types/units and
foreign domains cannot register. CPU protections are independent; no user VA
is dereferenced or retained after validation. Range registration splits records,
increments interval holds and retains the VM object **and address-space domain**.
Release overlapping any hold returns EBUSY before revoking aliases/removing
pages; changing its grant also returns EBUSY. Reapplying the same grant is
idempotent. Multiple/overlapping registrations count independently; unheld
subranges remain releasable. Reused allocations start without a device grant.
A VM-object reference by itself would not provide these reclaim guarantees.

`sce_dmem_unregister` cannot be interrupted: under the domain sx it drops
interval holds, then drops object/domain references outside that sx. It does
not free the caller-owned allocation. Scanin invokes it on unregister, last
close, owner exec and exit, including when a passed/inherited file remains open.
Lock order is scanin sx -> aspace sx -> VM map -> object. Registration/protect
honor the copying-fork gate; unregister changes no VM and cannot fail cleanup.
Copying fork remains refused with live dmem, while RFMEM shares the domain;
registration ownership remains the opening image, not every RFMEM child.

The policy is deliberately bounded by the available READ evidence and the
owner's option A decision. Hardware permissions, cross-PID protection and
additional modes require further evidence and a backend; T5 must replace this
inert device-access layer when it creates a real producer. Tests exercise
production dmem/VM plus scanin code under host doubles/sanitizers and provide a
raw-syscall guest image, including RFMEM owner exit/exec with retained fds.

## Slice 2-3 evidence register (2026-11-02)

Implementation for `op-gf6.7.1`, branch `t4/dmem-queries`. These rules supersede the
older design-only policies above where they differ. No new console measurement is
claimed. Record labels below refer to files under `tests/experiments/`.

| Rule and evidence | Implementation test |
|---|---|
| **MEASURED** `s02_dmem.expected` D5: CheckedRelease `0x80108015` on a hole returns ENOENT. **ASSUMED** partial coverage also returns ENOENT without revoking aliases or removing pages; fully covered owner/unit ranges use ordinary Release. Validation and release authority remain unchanged. | `test_dmem.DirectMemory.test_checked_release_hole_partial_atomicity_and_covered_alias_revocation`; guest `dmem.c` checks hole, partial coverage and success followed by GetType ENOENT through raw 54. |
| **ASSUMED** ordinary Release holes retain EACCES; retail is unmeasured, console experiment 3. | Same host test and existing arithmetic/release regressions. |
| **MEASURED** `s02_dmem.expected` D5: DirectMemoryQuery flag 1 includes the containing allocation. **ASSUMED** flag 1 otherwise returns the lowest allocation above the token, with the same jail/unit lookup as flag 0; none returns EACCES. Flag 0 stays unchanged; other flags return EINVAL, nested size must be 24, nested copyout faults return EFAULT. | `test_dmem.DirectMemory.test_direct_query_containing_next_none_flags_size_and_nested_fault`; `host/dmem_share.c` token queries before grants and across jail isolation. |
| **MEASURED** `s02_dmem.expected` D3: 572 emits 72 bytes, start/end/offset at 0/8/16, 32-bit prot/type at 24/28, flags byte 0x12 at 32, name at 33, zero tail. `t2_dmem_share.expected` line 89 also has low flags byte 0x12. **ASSUMED** meanings 0x02=direct and 0x10=committed; copy up to 32 existing 588 name bytes. The retail default name "anon:000000015357" is not reproduced yet; default naming waits for console experiment 4. | `host/dmem_share.c` `virtual_query_bytes` compares all 72 bytes and both canaries; `gc_boot.c` and guest `dmem_share.c` use the byte layout. |
| **MEASURED** `s02_dmem.expected` D6 and `t2_dmem_share.expected` line 161: a released direct range returns EACCES without output. **ASSUMED** other holes use the same error. | `virtual_query_bytes` releases the allocation and checks every buffer/canary byte plus no copyout; graphics boot stale-query checks. Existing foreign aliases with retained live backing remain queryable under the sharing policy. |
| **MEASURED** `t2_dmem_share.expected` line 96 pregrant: a reservation answers with its bounds, zero offset/prot/type and flags byte 0x01. **ASSUMED** copy an existing 588 name at 33 just as for direct mappings; unnamed slices stay zero. The retail pregrant default name ("ano..." in the record) is not reproduced yet and waits for console experiment 4. Guard fallback bounds stop at neighbouring metadata within the same VM entry. | `virtual_query_bytes` compares all 72 bytes and canaries, including a named reservation; `reservation_half_named(0/1)` checks lower/upper-half naming and walks contiguous, non-overlapping ranges with `addr = info.end`, flags 0. |
| **ASSUMED** 572 flag 1 from a hole reports the first VM entry above it, including that entry's EOPNOTSUPP if unsupported; it never skips mapped memory to a later answerable entry. Containing entries are answered as for flag 0. Exact 72-byte size and other-flags EINVAL stay policy. Flexible, stack and pool entries keep EOPNOTSUPP pending console experiment 4. | `virtual_query_bytes` exercises next, containing, none and unsupported kinds, including a flexible mapping between a hole and a direct mapping; `host/gc_boot.c` checks flags, size and output faults. |
| **MEASURED** `s02_budget.expected` B1: configured flexible budget is 768 MiB via `vm.budgets.mlock_total`. Width is **READ** in decrypted userspace `libkernel.sprx` 11.00 at 0x19120–0x191a4: oldlen=8 at 0x1915c, 64-bit result load/store at 0x1916e/0x19172; referenced name at 0x37482. **ASSUMED** read-only adapter-private numeric OID and U64 metadata; no native `vm.budgets` registration. `mlock_avail` remains unanswered, pending `op-gf6.7.3`. | `test_sysctl_sony.SonySysctl.test_configured_flexible_budget_name2oid_and_uint64_value`; guest `sysctl_sony.c` name2oid then eight-byte read. No separate sysctl contract catalog exists in this checkout. |
| **MEASURED** `s02_dmem.expected` D4: aliases already work without explicit 643. **ASSUMED** policy A: modes 1, 2 and 4 succeed without changing policy; other modes return EINVAL. Wrapper modes are the existing userspace reads at 0x197b0/0x197d0/0x197f0. Native dispatch is unchanged and the handler also rejects native callers. | Guest `dmem.c` raw 643 modes 1/2/4 and 0/3; `virtual_query_bytes` also checks native refusal. Contract proto generates the Orbis master and `tools/build/sysent.sh` regenerates its tables. |
| **ASSUMED**, amended 2026-11-02 (`op-gf6.7.4`): tokens equal backing object offsets. Allocate chooses the lowest aligned free jail/unit token within the original bounds clipped to the caller's capacity. Available returns the largest 16 KiB-multiple gap with an aligned start, lowest start on ties, or zero size if none. Both use `sce_dmem_gap`: snapshot all same-prison/unit registered intervals (live, retired/quarantined and pooled), sort once and walk once under the existing locks, O(N log N). Every own reservation is also reserved jail-wide; a free token is therefore a free own backing offset. The former private-first search and Available bisection are removed, as are `direct_delta` and token/offset conversion. Retail D3 has one physical coordinate space; synthetic placement/capacity remain policy. | `host/dmem_share.c` retains named cases `available_a_released_peer_prefix`, `available_b_displaced_title`, `available_c_private_gap_smaller_than_token_gap` with single-coordinate expectations, and adds `available_d_released_peer_bounded_token` for the released 0x8000 peer gap. `available_seeded_property` keeps 640 mixed allocate/release steps and three queries per domain per step; it allocates both the original bounds and the advertised exact interval, checks token equality, and rejects larger lengths (including size+align); zero size rejects len=align. `available_fragmented_timing` uses 8,192 live fragmented peer allocations: 0.248 ms measured at `-O2`, with a 25 ms host bound. |

Contracts in `contracts/orbis/{devices,syscalls}.toml` distinguish these measured
samples from assumed policies. The 572 layout is explicitly serialized; snapshot
locks are released before copyout. No Sony bytes or disassembly are stored here.

## T4 console round (run 2026-11-02)

`op-gf6.7.2`, branch `t4/dmem-console`: six independent probes for host title
TMPS10054. **Run 2026-11-02** on the owner's PS4 11.00, each with separate consent,
from build eab7f7c0 (the records carry `{commit}`). All six completed;
`t4_flex_charge` stopped before its write stage because the untouched maps had
already used the budget. The probes that touch direct memory open the container
586(-1) selects (1 for this title). Results: the register below.
Records use `sce.<probe-name>`, raw carry/BSD errno or hexadecimal Sony wrapper
status, output canaries, cleanup results and a final `done` on every return.

| Probe | What it settles / records | Safety limit; host budget |
|---|---|---|
| `t4_dmem_ctx` | T3-style title/auth-unchanged context, own 609/610, 586(-1), size on separate dmem0/1/2 fds; entry name2oid/read of mlock_total and mlock_avail with width/value. | Read only, no allocation/mapping; close each fd immediately. 10 s. |
| `t4_dmem_alloc` | Search bounds versus token, unaligned start, bounded end, alignment 0/16 KiB/2 MiB, types 0–10, three 64 KiB allocations/middle hole/exact bounds; observed Available start S gives `(S,S+len)`, `(S,S+len-PAGE)` and `(S+PAGE,S+2*len)` trials, plus just-released token bounds, token-minus-S and end-exclusivity observations; GetType, guarded 24-byte Query(0/1), Available before/after, checked hole/partial/full release and ordinary cleanup. | No mappings/touches; below 256 KiB live. A split owned 48 KiB anchor pins a 16 KiB hole; 32 KiB trials cannot occupy it. Partial checked release names an owned page and its released neighbour, using the anchor if fragments are noncontiguous. 30 s. |
| `t4_dmem_alias` | Two 477 views, bidirectional patterns before/after 643 modes 1/2/4/0/3; partial release, 572 at start/middle/end of both aliases, ordinary hole/repeated release, type-0 reuse with two sampled offsets seeded distinctly on the released page and cross-read before release, then sampled through the fresh mapping with `same`/`seeded`. | 64 KiB plus 16 KiB reuse; query live CPU RW/type before cross-reads; never dereference old aliases after release; unmap every view. 20 s. |
| `t4_vq_bytes` | 572 flags 0/1, sizes 72/64/80/128: default/named direct (588 names of 15/31/32/40 characters, including refusal errno and preserved-name dumps), unnamed wrapper-mapped direct for the S02 D3 default-name comparison, flexible/SYSTEM both untouched and page-written, reservation, stack and owned VA hole. Dump only bytes 0–71 as nine qwords, including error/short-buffer replies; log rc/errno and only canary integrity, changed-byte count and first changed offset for bytes 72–127 (first = -1 if intact), never their values, including for 80/128-byte requests (owner decision 2026-11-02). | 16 KiB direct in two views, two flexible pages (one byte written per page), three reserved pages; unmap remaining views and release backing. 20 s. |
| `t4_flex_charge` | Entry Configured/Available, untouched maps then per-page writes in 16 MiB steps, separate fresh read-only touch, mlock/munlock and fully written SYSTEM; wrapped/raw availability, mincore nonzero-entry counts for the observed 16 MiB step and own-budget 570 kind/limit/used rows at every snapshot; separate post-munlock/pre-release snapshot, and refunds after ReleaseFlexibleMemory and munmap. | Maximum 512 MiB game reservation; clean before separate 16 MiB stages. Fresh Available before each write/mlock: stop below 64 MiB or if the batch exceeds Available minus 32 MiB. 60 s. |
| `t4_flex_refund` | Written 64 MiB: 16 MiB MADV_FREE, re-touch, munmap, owned MAP_FIXED replacement and fresh writes; wrapped/raw availability and own-budget 570 kind/limit/used after each step and at exit; before re-touch/fixed writes, count retained 0x5a/nonzero page samples and mincore entries before/after the reads. | Same 64 MiB stop/32 MiB spare rule; FIXED only within the owned mapping; track partial unmap for cleanup. 40 s. |

The original 80/128-byte 572 cases remain unchanged; added comparisons use
64/72-byte queries. Residency vectors use one byte per 16 KiB page, as measured
in `m2_s07_mincore.expected`; failed/poisoned vectors are marked invalid rather
than counted as resident. Charge snapshots log the observed step VA (or no-step
at entry); after munmap, mincore records its result without dereferencing the old VA.
Both flexible probes resolve only their own 609 budget ID for read-only 570,
with guards on the eleven-row table and the count's alignment padding. Refund
sample reads can refault pages, so snapshots bracket those reads separately
from the later writes. End-exclusivity is logged as an inference, not a fact.

Exact-token search bounds may be refused: S02 does not establish coordinate
translation. Alias reuse retries `(0,cap)` and records token equality; a different
token does not prove zero reuse. The refund probe explicitly skips anonymous
aliases because the established APIs expose no same-backing handle; a fresh
SHARED anonymous map would not prove identity. No fork, fault injection,
exhaustion, eviction or pre-libc observation is covered. Missing `done`/host
completion means incomplete evidence; a stuck syscall/fault can prevent cleanup.

Build only: all six compile/link into `exp_host` with Clang 23.1.2 and
`-Wall -Wextra -Werror`, with their budgets registered. Outputs are under
`/private/tmp/claude-501/t4-dmem-console`: the existing preferred volume rejected
subdirectory creation with `Operation not permitted`. Build target `exp_host`
creates ELF/eboot without staging or packaging. No probe execution, console
connection, deployment, commit or Beads mutation.

## T4 console evidence register (2026-11-02)

MEASURED in the title context (TMPS10054, after libc init, one homebrew title).
Records are `tests/experiments/t4_<name>.expected`; line numbers are record lines.
The VM is not changed by this register; the slices in bead op-gf6.7 implement it.

| Rule | Record | Replaces |
|---|---|---|
| 586(-1) is 1 for a title | ctx 9 | 586 = 0 (payload D1, T2 elevated host) as a title answer |
| Size ioctl: dmem0 `EPERM` with no output, dmem1 0x120000000 (4.5 GiB), dmem2 0; all three open read-write | ctx 12-19 | dmem0 768 MiB as a title's pool |
| `vm.budgets.mlock_total` 448 MiB; name2oid gives a three-int OID; 8-byte value | ctx 5-6 | 768 MiB (payload B1) as a title answer |
| `vm.budgets.mlock_avail` exists, 437.47 MiB at entry (0xa88000 below total) | ctx 7-8, flex_charge 13 | "mlock_avail waits for the experiments" |
| 609 is `ENOSYS` for a title, no signal | ctx 10 | 609 returning a budget id to titles |
| In container 1, allocation is first fit over the search bounds and the returned token lies in those bounds (one coordinate space); not settled for container 0, where payload D3 returned 0x200ea00000 for bounds (0, 0x30000000) | alloc 9, 25, 64, 77, 232-282 | the bounds-versus-token caveat, for container 1 only |
| Available is the largest gap, not first fit, and returns `ENOMEM` without output when nothing fits | alloc 7, 242, 289, 344 | Available returning size 0 |
| GetType and DirectMemoryQuery report the run of adjacent allocations of one type | alloc 11-340 | one allocation per answer |
| CheckedRelease of a partly covered range is `ENOENT` | alloc 328-338 | (confirms op-gf6.7.1) |
| Two `MAP_SHARED` aliases are coherent; partial release revokes exactly the released page in both; ordinary Release of an already released range returns 0 | alias 23-148 | ordinary Release of a hole returning `EACCES` |
| 643 accepts modes 0 to 4 with no effect | alias 24-93 | modes 0 and 3 `EINVAL` (ASSUMED policy A) |
| Direct memory released and reallocated at the same token as another type kept its bytes | alias 159 | conflicts with payload D6 (zero after whole same-type release); not a rule yet |
| 572: flexible and `MAP_SYSTEM` ranges answer flags 0x11, the main stack 0x15 with name "main stack", `ReserveVirtualRange` reservations 0x00; sizes 64, 80 and 128 are accepted and min(size, 72) bytes are written; nothing past offset 72 changes | vq_bytes | "flexible, stack and pool ranges stay `EOPNOTSUPP`"; the T2 0x01 was an anonymous `PROT_NONE` map, not a reservation |
| Unnamed mappings carry the name `anon:` plus 12 hex digits | vq_bytes | **INFERENCE** that the digits are the title-side return address that made the mapping (the build was rebuilt from the same sources, not hashed) |
| Flexible memory is charged at 477 map time by the full length before any touch; read faults, writes and `mlock` add nothing; mincore shows every page resident right after the map | flex_charge 14-210 | charging by touch or no charging |
| A map that does not fit fails with `EINVAL` (wrapper 0x80020016); the process is not faulted | flex_charge 207 | unknown exhaustion channel |
| `munmap` refunds exactly the unmapped length; a `MAP_FIXED` replacement of charged memory is net zero with fresh zero pages | flex_charge, flex_refund | |
| `ReleaseFlexibleMemory` (75, `MADV_FREE`) refunds nothing and keeps residency and content, observed without memory pressure | flex_charge, flex_refund 58-60 | refund on `MADV_FREE` |
| `MAP_SYSTEM` flexible memory is never charged | flex_charge | |

Open after this round: the services profile (no record from inside a Sony service;
the payload values 768 MiB / 754 MiB match the system budget's kind-3 row in
`t2_budget.expected`, which suggests `mlock_total`/`mlock_avail` follow the
caller's budget rather than a constant), the profile predicate, what makes up the
10.5 MiB entry charge, whether reuse keeps bytes in general, the owner of the
type-3 run at token 0 (probably libSceGnmDriver's 64 KiB allocation during title
start, `s05-init-libkernel.md`), and 628 for titles.
