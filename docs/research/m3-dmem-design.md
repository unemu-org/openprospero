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
| **MEASURED**, superseded by T4 alias 146/148 and implemented in the post-S8 fixes below: ordinary Release with no live allocation succeeds without changes. **ASSUMED** partial coverage retains its atomic EACCES. | Ordinary-hole, repeated-release, foreign-backing and partial-coverage host/guest checks; CheckedRelease remains separate. |
| **MEASURED** `s02_dmem.expected` D5: DirectMemoryQuery flag 1 includes the containing allocation. **ASSUMED** flag 1 otherwise returns the lowest allocation above the token, with the same jail/unit lookup as flag 0; none returns EACCES. Flag 0 stays unchanged; other flags return EINVAL, nested size must be 24, nested copyout faults return EFAULT. | `test_dmem.DirectMemory.test_direct_query_containing_next_none_flags_size_and_nested_fault`; `host/dmem_share.c` token queries before grants and across jail isolation. |
| **MEASURED** `s02_dmem.expected` D3: 572 emits 72 bytes, start/end/offset at 0/8/16, 32-bit prot/type at 24/28, flags byte 0x12 at 32, name at 33, zero tail. `t2_dmem_share.expected` line 89 also has low flags byte 0x12. **ASSUMED** meanings 0x02=direct and 0x10=committed; copy up to 32 existing 588 name bytes. The retail default name "anon:000000015357" is not reproduced yet; default naming waits for console experiment 4. | `host/dmem_share.c` `virtual_query_bytes` compares all 72 bytes and both canaries; `gc_boot.c` and guest `dmem_share.c` use the byte layout. |
| **MEASURED** `s02_dmem.expected` D6 and `t2_dmem_share.expected` line 161: a released direct range returns EACCES without output. **ASSUMED** other holes use the same error. | `virtual_query_bytes` releases the allocation and checks every buffer/canary byte plus no copyout; graphics boot stale-query checks. Existing foreign aliases with retained live backing remain queryable under the sharing policy. |
| **MEASURED** `t2_dmem_share.expected` line 96 pregrant: a reservation answers with its bounds, zero offset/prot/type and flags byte 0x01. **ASSUMED** copy an existing 588 name at 33 just as for direct mappings; unnamed slices stay zero. The retail pregrant default name ("ano..." in the record) is not reproduced yet and waits for console experiment 4. Guard fallback bounds stop at neighbouring metadata within the same VM entry. | `virtual_query_bytes` compares all 72 bytes and canaries, including a named reservation; `reservation_half_named(0/1)` checks lower/upper-half naming and walks contiguous, non-overlapping ranges with `addr = info.end`, flags 0. |
| **ASSUMED** 572 flag 1 from a hole reports the first VM entry above it, including that entry's EOPNOTSUPP if unsupported; it never skips mapped memory to a later answerable entry. Containing entries are answered as for flag 0. Exact 72-byte size and other-flags EINVAL stay policy. Flexible, stack and pool entries keep EOPNOTSUPP pending console experiment 4. | `virtual_query_bytes` exercises next, containing, none and unsupported kinds, including a flexible mapping between a hole and a direct mapping; `host/gc_boot.c` checks flags, size and output faults. |
| **MEASURED** `s02_budget.expected` B1: configured flexible budget is 768 MiB via `vm.budgets.mlock_total`. Width is **READ** in decrypted userspace `libkernel.sprx` 11.00 at 0x19120–0x191a4: oldlen=8 at 0x1915c, 64-bit result load/store at 0x1916e/0x19172; referenced name at 0x37482. **ASSUMED** read-only adapter-private numeric OID and U64 metadata; no native `vm.budgets` registration. `mlock_avail` remains unanswered, pending `op-gf6.7.3`. | `test_sysctl_sony.SonySysctl.test_configured_flexible_budget_name2oid_and_uint64_value`; guest `sysctl_sony.c` name2oid then eight-byte read. No separate sysctl contract catalog exists in this checkout. |
| **MEASURED** `s02_dmem.expected` D4: aliases already work without explicit 643. **MEASURED**, superseded by T4 alias 24-93 and implemented below: modes 0..4 succeed without effect. Out-of-range EINVAL and native denial remain **ASSUMED**. Wrapper modes are the existing userspace reads at 0x197b0/0x197d0/0x197f0. Native dispatch is unchanged and the handler also rejects native callers. | Guest `dmem.c` raw 643 modes 1/2/4 and 0/3; `virtual_query_bytes` also checks native refusal. Contract proto generates the Orbis master and `tools/build/sysent.sh` regenerates its tables. |
| **ASSUMED**, amended 2026-11-02 (`op-gf6.7.4`): tokens equal backing object offsets. Allocate chooses the lowest aligned free jail/unit token within the original bounds clipped to the caller's capacity. Available returns the largest 16 KiB-multiple gap with an aligned start, lowest start on ties, or ENOMEM without output if none (**MEASURED** T4 alloc 242/289/344, implemented below). Both use `sce_dmem_gap`: snapshot all same-prison/unit registered intervals (live, retired/quarantined and pooled), sort once and walk once under the existing locks, O(N log N). Every own reservation is also reserved jail-wide; a free token is therefore a free own backing offset. The former private-first search and Available bisection are removed, as are `direct_delta` and token/offset conversion. Retail D3 has one physical coordinate space; synthetic placement/capacity remain policy. | `host/dmem_share.c` retains named cases `available_a_released_peer_prefix`, `available_b_displaced_title`, `available_c_private_gap_smaller_than_token_gap` with single-coordinate expectations, and adds `available_d_released_peer_bounded_token` for the released 0x8000 peer gap. `available_seeded_property` keeps 640 mixed allocate/release steps and three queries per domain per step; it allocates both the original bounds and the advertised exact interval, checks token equality, and rejects larger lengths (including size+align); an empty search preserves the Available input on ENOMEM and rejects Allocate len=align. `available_fragmented_timing` uses 8,192 live fragmented peer allocations: 0.248 ms measured at `-O2`, with a 25 ms host bound. |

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

## T4 memory profile design (2026-11-02)

Judge-panel result (three independent designs: minimal change, retail-faithful budget model, risk first; one judge that checked the deciding claims against main c78c4f71). Owner decisions 2026-11-02: title runs use 8 GiB guest RAM; deviations (a) to (g) below are accepted and recorded in chapter 05. Slices are beads op-gf6.7.3 (S5) and op-gf6.7.5 to op-gf6.7.12 (S0 to S4, S6 to S8).

**Why this design:** I checked the deciding claims against the code at main c78c4f71.

**Sharing gap is real, and minimal's fix is the safe first step.**
- `sce_dmem_gap` filters on `pool->unit != owner->unit` (kernel/sys/compat/sce/sce_dmem.c:261,271).
- `sce_dmem_find` filters on `pool->unit != unit` (sce_dmem.c:830).
- `sce_dmem_mmap_single` treats only `&sa->dmem[dev2unit(dev)]` as the caller's own pool (sce_dmem.c:1032,1055,1097).
- So a title on dmem1 cannot resolve a unit-0 grant: confirmed.
- Dropping the unit filter gives one disjoint token space per jail. Today only unit 0 has capacity (`sce_dmem_init` sets only `dmem[0].capacity = SCE_DMEM_CAPACITY`), so this is a true no-op. That makes minimal's S1 the safest possible first slice.

**Admission must come after `sce_gpu_revoke`** (minimal and risk-first are right). `gc_revoke` does `sx_xunlock(&sa->lock)` ... `sx_xlock(&sa->lock)` across the GPU round trip (kernel/sys/compat/orbis/dev/gc/gc_exec.c, around 427-434). It is called from 477 at kernel/sys/compat/sce/sce_vm.c:456, before `kern_mmap` at :468. Nothing else in that window drops `sa->lock`: `d_mmap_single` documents that it never takes it.

**Single refund point exists.** `sce_mmap_metadata_remove` (sce_vm.c:159) already returns `bpool.committed`. It is reached from 73 (sce_vm.c:599), revoke (:297) and reconcile (:217). Splits copy records with `*n = *r`, so a `charged` flag survives 74, 379, 588 and cover splits for free.

**Predicate.**
- `sp->title = pol == &sce_authinfo_default` is set at kernel/sys/compat/sce/sce_authinfo.c:199.
- It runs from imgact_sce.c:329, with `sp->lock` and `sa->lock` both held exclusive, before libkernel loads.
- `sce_budget_default` runs later (imgact_sce.c:356), after both locks are dropped. Budget-faithful's hook point is therefore outside the locks.
- The default policy's ptype is already 0 (sce_authinfo_policy.h), so budget-faithful's `&& ptype == 0` adds nothing for the measured case. It only splits unmeasured mixed cases, which costs a rule.

**Budget tables** (kernel/sys/compat/sce/sce_budget_policy.h).
- The system row has kind 3 = {0x30000000, 0xccc000}, and the type-0 row has kind 3 = 0.
- So titles cannot follow the budget. Services can, reproducing B1 exactly: 0x30000000 - 0xccc000 = 0x2F334000 raw, which the wrapper turns into 754 MiB.
- The wrapper formula is checked against the title record: raw 0x1b578000 gives 436 MiB.
- Budget-faithful's per-budget ledger adds cross-process aggregation that no record supports. It would also make default budget 1 a shared, flaky ledger for every unlisted gate image.

**Rejected parts.**
- Budget-faithful's fork EBUSY on charged flexible memory. `sce_fork_memory_busy` (sce_fork.c:220) refuses only dmem or pool state; adding flexible would break every title-role fork fixture.
- Budget-faithful's W2 base 0x1000000000. It contradicts the READ libkernel route 0x3000000000..0x301fffffff to /dev/dmem2.
- Risk-first's S4b transfer widening. sce_dmem.c Transfer says "Cross-class accounting is OPEN; explicitly refuse, never fake a transfer". Title clients already have ptype 0 today, so that failure predates this design.
- Risk-first's dynlib-unload hardening. `sce_dynlib_unload_after` and `out_unmap` only remove objects loaded in the same xlocked call, and 595 retires rather than unmaps, so no 477 record can overlap those ranges.
- Risk-first's windows-before-flip order. It shifts tokens for title-role fixtures that are still on unit 0.

**Chosen order.** Unified space first, title flip second, windows last. The token shift then lands only on services, and windows can be rolled back at any point.

### Summary

Final design for op-gf6.7: the measured title memory profile, flexible charging and cross-container sharing. Read only; nothing was changed. Root: the repository. ADR-010: no new process, lock, file format or VM hook.

1. **Profile.** A two-row const memory profile (SERVICE, TITLE) in sce_dmem.c, pointed to from `sce_aspace` (ADR-013 class 1). It is chosen once at exec from the existing identity `sp->title`, right after `sce_authinfo_exec`. `sce_dmem_init` installs SERVICE, so lazy state, host doubles and every pre-exec aspace behave exactly as today.
   - TITLE: 586(-1)=1, dmem1 0x120000000, dmem0 closed (EPERM), dmem2 0, mlock_total 448 MiB, charging on. All MEASURED (t4_dmem_ctx, t4_flex_*).
   - SERVICE: today's values (unit 0, 768 MiB, no charging). MEASURED for the payload, ASSUMED for the listed services.
2. **Ledger.** One flexible-memory ledger per aspace: `sa->flex_charged`, plus a `charged` flag on SCE_MMAP_FLEXIBLE records.
   - Admission is in 477 under the `sa->lock` that 477 already holds, after `sce_gpu_revoke` and before `kern_mmap`. A map that does not fit gets EINVAL with no state change.
   - Refunds happen only in `sce_mmap_metadata_remove`.
   - MADV_FREE, mlock, faults and MAP_SYSTEM do not touch it. MAP_FIXED is net zero.
3. **One direct-memory token space per jail.** The unit filter goes from `sce_dmem_gap` and `sce_dmem_find`; "own pool" means any pool of the caller's aspace. A title on dmem1 can then map a service grant from unit 0, and the reverse.
   - A later slice adds disjoint windows: unit 1 at 0 (MEASURED), unit 0 at 0x2000000000 (INFERENCE from D3), unit 2 at 0x3000000000 (READ). Objects are sized base+capacity, so token == object offset still holds.
4. **Title answers.** 609 returns ENOSYS for titles (MEASURED). 628 becomes a named EOPNOTSUPP, which keeps the pre-flip 0x8002002d once 586=1 makes it reachable (READ).
5. **mlock sysctls.**
   - Title: mlock_total = 448 MiB; mlock_avail = 448 MiB minus the live ledger (raw bytes; the wrapper floors).
   - Services, in the final slice: the caller budget's kind-3 row (B1-exact 768/754), with three-int OIDs (MEASURED width 12).

**Slices.** Nine slices, each mergeable on its own:
- S0 docs/READ audit
- S1 jail token space + census
- S2 fixture migration
- S3 title profile flip + 628
- S4 609 ENOSYS
- S5 ledger + title mlock_avail
- S6 unit windows
- S7 service mlock from budget + OID width
- S8 VM retail oracle + docs closure

Every code slice runs the full gate. S1, S3, S5, S6 and S7 add an S24 boot to ShellUI. S3 and S5 add the T4 title gate (`OP_PS4_FW` + `ORBIS_KIT_DIR` + `OP_TITLE_REQUIRED=1`).

### Data model

**1. Profile** (new; const data; two instances in kernel/sys/compat/sce/sce_dmem.c; declared in sce_dmem.h)
```c
struct sce_mem_profile {
	u_int    unit;                      /* 586(-1) answer, selected container */
	uint64_t capacity[SCE_DMEM_UNITS];  /* SIZE ioctl; allocator bound */
	u_int    closed;                    /* bit u: every ioctl and mmap on dmem<u> -> EPERM */
	uint64_t flex_total;                /* mlock_total; 0 = caller budget kind-3 row (from S7) */
	bool     flex_charge;               /* 477 charges flexible maps */
};
static const struct sce_mem_profile sce_mem_service =
    { 0, { SCE_DMEM_CAPACITY, 0, 0 }, 0, 768ULL << 20 /* 0 from S7 */, false };
static const struct sce_mem_profile sce_mem_title =
    { 1, { 0, 0x120000000ULL, 0 }, 1u << 0, 0x1c000000ULL, true };
```

TITLE values:
- unit 1: MEASURED (ctx 9).
- dmem0 size returns EPERM and writes nothing: MEASURED (ctx 12-13).
- dmem0 EPERM for the other ioctls and for mmap: ASSUMED. libkernel uses only the selected fd (READ, m3-dmem-design "First calls").
- dmem1 = 4.5 GiB: MEASURED (ctx 15). dmem2 = 0: MEASURED (ctx 18).
- 448 MiB: MEASURED (ctx 5-6).
- Charging on: MEASURED (t4_flex_charge, t4_flex_refund).

SERVICE values:
- 768 MiB in unit 0 and no charging: MEASURED for the payload (s02_dmem D1, s02_budget B1/B2); ASSUMED for the listed services.
- Units 1 and 2 empty: ASSUMED (today's behaviour).

`SCE_DMEM_CAPACITY` stays as the SERVICE unit-0 value, so host tests that use it keep compiling.

**2. `struct sce_aspace`** (kernel/sys/compat/sce/sce_dynlib.h:287; ADR-013 class 1)
- `const struct sce_mem_profile *mem;` Immutable after exec, so it can be read without a lock.
- `uint64_t flex_charged;` Protected by `sa->lock`; always a multiple of 16 KiB.
- Defaults: `sce_dmem_init` sets SERVICE. Exec calls `sce_dmem_profile(sa, sp->title)`.
- RFMEM: the child shares the aspace, so it shares profile and ledger.
- Copying fork: `sce_aspace_copy` (sce_fork.c:68) copies `mem` next to the existing capacity copy. It recomputes `flex_charged` as the sum of the copied charged records, with a KASSERT that this equals the parent's value. ASSUMED; needs an ADR-013 amendment.
- Exec: fresh aspace, so the ledger starts at 0. MEASURED: every run starts at the same entry value.

**3. `struct sce_mmap_attr`** (sce_dynlib.h:236) gains `bool charged;`. It is set only on kind SCE_MMAP_FLEXIBLE, when the system bit is clear and the profile charges.
- Invariant: `sa->flex_charged == Σ(end - start)` over charged records, and `sa->flex_charged <= mem->flex_total`.
- Every chargeable title map now gets a record. Today a plain anonymous map has none.
- SERVICE anonymous maps still get no record: the boot path's malloc traffic is unchanged.
- 572 is unchanged: sce_vm_query.c:48 returns EOPNOTSUPP for any kind other than DIRECT, which is the same answer as "no record".

**4. Token space**
- Tokens stay backing offsets in the pool's per-type OBJT_PHYS objects (op-gf6.7.4).
- S1 widens the registry walk from (prison, unit) to the prison. Each pool's own capacity still bounds its own tokens.
- S6 adds `static const uint64_t sce_dmem_base[SCE_DMEM_UNITS] = { 0x2000000000, 0, 0x3000000000 };`, keyed by unit and the same for both profiles. Objects are sized `base + capacity`, so token == object offset still holds. A CTASSERT checks that the windows are disjoint.
  - Unit 1 at 0: MEASURED (t4_dmem_alloc tokens lie in the search bounds).
  - Unit 0 at 0x2000000000: INFERENCE (D3 returned 0x200ea00000 for bounds (0, 0x30000000); GnmCompositor's first arm, READ).
  - Unit 2 at 0x3000000000: READ (libkernel route).

**5. Unchanged**
- Budget objects (reporting only, immutable entries).
- `sp->title`, `ptype`, `budget` (ADR-013 class 2).
- The grant table, quarantine, the registry lock and the lock order: sp sx, then aspace sx, then registry sx, then map, then object.

### Profile predicate

**Rule (ASSUMED boundary, MEASURED anchors):** the profile is TITLE iff `sp->title` is set after `sce_authinfo_exec`, i.e. the exec vnode's jail-relative path matches no entry in runtime/policies/authinfo.toml. Otherwise it is SERVICE.

Anchors:
- TMPS10054 ran on the default profile (MEASURED: m3_authinfo; t4_dmem_ctx line 4 "auth unchanged ordinary-title") and got 586(-1)=1.
- The elevated payload is a system process (MEASURED: t2_budget 610=2) and got 586=0 and 768 MiB.

**Where it is applied.** kernel/sys/compat/sce/imgact_sce.c, inside `if (error == 0)` directly after line 329.
- At that point `sp->lock` and `sp->aspace->lock` are held exclusive, the aspace is fresh, no user code has run and libkernel is not yet loaded.
- `sce_dmem_profile(sa, title)`:
  - takes `sce_dmem_lock` (aspace, then registry: an existing order);
  - KASSERTs that every pool has no allocations, `mmap_attrs` is empty and `flex_charged == 0` (the loader creates no records);
  - writes `dmem[i].capacity` and `sa->mem`.
- Foreign registry walkers read capacity only under `sce_dmem_lock`.
- If exec fails afterwards, `sce_proc_free` drops the aspace.

**Why only this input (ADR-010).**
- It is the same boundary that already selects libkernel.sprx or libkernel_sys.sprx (imgact_sce.c), refuses 607, 568 and IDPS, and grants system authority in `sce_dmem_target`.
- Default authinfo ptype is already 0 (sce_authinfo_policy.h), so adding "ptype == 0" changes nothing for the measured title. It would only send mixed, unmeasured cases (budget.c after-set) to SERVICE.

**Rejected inputs.**
- Budget membership and ptype: 571 can change them before exec.
- 559 SetVmContainer: READ, called by SysCore's spawn child, but its arguments are unknown and it is nosys today. It is reserved as a future pre-exec override feeding the same function.
- ProcParam: no evidence.

**Lifetime.**
- RFMEM: SysCore's 0x1030 spawn child shares SysCore's SERVICE aspace until its execve, even after joining a gd budget with 571.
- Every Sony exec recomputes the profile from the new image; a native exec drops it.
- Lazy `sce_proc_get` state keeps SERVICE memory while `sp->title` defaults to true for authority. This is safe because only imgact assigns TITLE (ASSUMED).

**Census (S1).** One bounded log line when an image under /system or /system_ex gets the default profile. It exposes unlisted firmware images (WebKit processes, NPXS apps) before S3 changes what TITLE means.

**609.** `sys_orbis_budget_getid` (kernel/sys/compat/sce/sce_budget.c:325) returns ENOSYS when `sp->title`, read under `sx_slock(&sp->lock)`, whatever the budget membership.
- MEASURED: ctx 10 and flex_charge 4, rc 78 cf 1. No signal, because the Orbis sysvec never sends SIGSYS.
- Membership-independence is ASSUMED.
- The title libkernel has no budget exports (READ t2-budgets section 2).
- 570, 571 and 650 for titles are unchanged (unmeasured).

### Flexible charging

**Scope.** Only `sys_orbis_mmap` in kernel/sys/compat/sce/sce_vm.c, and only when `sa->mem->flex_charge` is set (TITLE). SERVICE keeps exactly today's path: no record, no admission (MEASURED payload B2: 1 GiB of maps, available unchanged).

**What counts as flexible.** Computed after `sce_mmap_translate`, the MAP_STACK-to-anonymous conversion and the 16 KiB rounding (so SCE_MAP_RESERVE, which clears MAP_ANON, is excluded):
```c
charge = sa->mem->flex_charge &&
    (flags & (MAP_ANON | MAP_GUARD)) == MAP_ANON &&
    (uap->flags & SCE_MAP_SYSTEM) == 0 ? size : 0;
```
- MEASURED: sceKernelMapFlexibleMemory maps are charged; MAP_SYSTEM (0x2000) is never charged.
- ASSUMED charged: raw anonymous PRIVATE and SHARED maps, PROT_NONE anonymous maps, GPU-prot flexible maps and MAP_STACK thread stacks.
- ASSUMED not charged: file, dmem, blockpool and guard maps, and kernel-internal maps (exec segments, main stack, dynlib segments, PLT thunks). Because of this the VM has no 10.5 MiB entry charge.
- Amount: the full `roundup(len + pageoff, 16 KiB)` at map time, before any touch (MEASURED: exact 16 MiB steps, flex_charge 14-210; 16 KiB granularity ASSUMED).

**Admission**, under `sp->aspace->lock` exclusive (taken by `sce_aspace_xlock`, which also waits on the fork gate). It sits after `sce_gpu_revoke` (sce_vm.c:456), which may drop and retake the lock, and immediately before `kern_mmap` (sce_vm.c:468):
```c
if (charge != 0) {
	old = (flags & (MAP_FIXED | MAP_EXCL)) == MAP_FIXED ?
	    sce_mmap_charged(sp, addr, addr + size) : 0;   /* charged overlap */
	if (sa->flex_charged - old + size > sa->mem->flex_total) {
		sce_unsupported_once(...requested, charged, limit, prot, flags...);
		sx_xunlock(&sa->lock); free(attr, M_SCE_DYNLIB); return (EINVAL);
	}
}
```
- A refused map leaves no VM entry, no record and no charge, and the process is not faulted. MEASURED: wrapper 0x80020016 (errno 22) for a 16 MiB map at raw avail 0x578000 (flex_charge 207).
- ASSUMED: an exact fit is admitted, and FIXED replacements are admitted on net rather than gross length. The net-zero result itself is MEASURED (flex_refund).

**Commit.**
- The attr is allocated (M_WAITOK, before the lock) when `charge != 0`, in addition to today's GPU/SYSTEM/fd condition.
- On success, the existing `sce_mmap_metadata_remove(addr, addr+size)` first refunds the replaced charged records. Then `attr->kind = SCE_MMAP_FLEXIBLE; attr->charged = true; sa->flex_charged += size;` and the insert condition gains `|| attr->charged`.
- The lock is held continuously from admission to insert; the S5 review asserts this.
- On a failed destructive FIXED, the existing `sce_mmap_metadata_reconcile` removes the vanished records, which refunds them. The new charge was never added.

**One refund point:** `sce_mmap_metadata_remove` (sce_vm.c:159). It subtracts the overlap of each charged record, next to the existing `bpool.committed` decrement. It covers:
- 73 munmap: refunds exactly the unmapped length (MEASURED: a 16 MiB slice of a 64 MiB map).
- Revoke.
- Reconcile.
- FIXED replacement: net zero (MEASURED).
- Direct or 548 maps FIXED over flexible memory: a pure refund (ASSUMED).

**No ledger effect:**
- 75 MADV_FREE (MEASURED; flex_refund 58-60).
- Read faults, writes, 203 mlock (MEASURED).
- 74, 379, 588 and cover: they only split records, and the flag survives.
- 548 inherits 477.

**Lifetime.**
- Exec and exit drop the aspace and its ledger.
- RFMEM shares the ledger.
- A copying fork copies records and ledger: the child starts with the same charge and has its own limit (ASSUMED; ADR-013 point-4 amendment). Live direct memory and pool reservations still return EBUSY.

**Locks.** No new lock and no new lock order. The ledger is touched only under `sa->lock`, never under a VM map or object lock, never in a fault or destructor.

**Sysctl** (kernel/sys/compat/sce/sce_sysctl.c:133 table, :688 handler):
- **S3:** `mlock_total` returns `sa->mem->flex_total`: 448 MiB for titles, 768 MiB for services. 8 bytes, writes EPERM (MEASURED).
- **S5:** a new adapter-private row `vm.budgets.mlock_avail` (U64, read-only, 8 bytes).
  - Title: raw `flex_total - flex_charged` under `sx_slock(&sa->lock)`. The libkernel wrapper's floor((raw - 1 MiB)) stays in userspace (READ 0x19070; MEASURED raw 0x1b578000 shows 436 MiB).
  - Service: the handler returns ENOENT, the same wrapper failure as today's missing name. Transitional.
- **S7, services:** hold `sp->budget` under `sp->lock` (entries immutable), then drop the lock.
  - `total` = kind-3 limit; `avail` = limit - min(limit, used).
  - Fallback 768/768 when there is no budget or no nonzero kind-3 entry (ASSUMED).
  - Budget 0 gives 0x30000000 total and 0x2F334000 raw, i.e. 754 MiB: B1-exact. This is INFERENCE plus a static used snapshot (ASSUMED).
  - Titles cannot follow the budget: type-0 kind 3 = 0 (MEASURED t2_budget id -2) while they report 448.
  - Both leaves move to three-int OIDs `{CTL_VM, SCE_VM_BUDGETS, leaf}` (MEASURED name2oid width 12; adapter-private numbers ASSUMED).

**Point (4), conclusion.** The kind-3 match is used only for services and only as a rule for reading values. It is not a ledger owned by the budget: no record shows cross-process aggregation.

**Rejected.**
- racct/rctl: no subject for a shared RFMEM aspace, no SYSTEM exemption, returns ENOMEM.
- Pager or fault hooks: charging is at map time (MEASURED).
- A per-budget ledger: no evidence, and it would make default budget 1 a shared, flaky ledger.

### Direct-memory sharing across containers

**Failure today (verified).** The registry walk keys on (prison, unit):
- `sce_dmem_gap` at kernel/sys/compat/sce/sce_dmem.c:261,271;
- `sce_dmem_find` at :830;
- `mmap_single`'s own-pool and pooled checks use `&sa->dmem[dev2unit(dev)]` (:1032, :1055, :1097).

libkernel sends every token outside 0x3000000000..0x301fffffff through the container fd (READ s02-direct-memory section 3). After the flip, a title maps a GnmCompositor, Vdec or ShellUI grant through dmem1 and gets EACCES. Separate per-unit spaces cannot be kept, because both units' tokens start at 0, so the same number would name two allocations.

**S1: one token space per jail** (sce_dmem.c only, about 20 lines; no behaviour change, since only unit 0 has capacity today):
- `sce_dmem_gap`: drop `pool->unit != owner->unit ||` in both loops. Allocate and Available in any unit avoid every live, retired or pooled interval in the prison, bounded by the owner's own capacity. The KASSERT on overlapping reservations still holds.
- `sce_dmem_find`: drop the unit parameter and filter. GetType, Query (flag 1 "next" across units, ASSUMED) and `mmap_single` resolve a token anywhere in the prison.
  - MEASURED consistent: payload D5 Query from container 0 found the [0, 0x10000) type-3 run.
  - Unchanged: tokens are queryable before any grant (MEASURED t2_dmem_share), and the check `qa->container == dev2unit(dev)` stays.
- `sce_dmem_mmap_single`:
  - "own" becomes "the pool lies in `sa->dmem[0..SCE_DMEM_UNITS)`", both in the grant bypass and in the `shared` marking;
  - the pooled-coordinate EINVAL precheck walks all own units;
  - the capacity check already uses the found pool.
- Unchanged:
  - grants (pid plus image identity, checked at map time; MEASURED semantics);
  - authorization in `sce_dmem_target` (owner to its own child; a system profile to any Sony process in the jail; ASSUMED);
  - quarantine and reaping;
  - Release, CheckedRelease, Protect, Transfer and Allocate, which act on the caller's fd-unit pool;
  - 548, which delegates to 477;
  - the lock order: caller aspace sx, then registry sx; never a foreign aspace lock.

**S3: own-pool consumers move to the selected unit `sa->mem->unit`:**
- `sce_bpool_expand` (kernel/sys/compat/sce/sce_blockpool.c:86);
- `orbis_codec_scanin` (kernel/sys/compat/orbis/dev/uvd/codec.c:158);
- `sce_dmem_register` from kernel/sys/compat/sce/sce_scanin.c:223.

All three are needed because a title's unit 0 is closed with capacity 0. Own allocations are always in the selected unit, since the other units of a profile have capacity 0 or are closed.

**Effects after S3:**
- service to title: a service allocates in unit 0 and grants (pid, 0x33); the title maps through dmem1 via 477 or 548.
- title to own child running a listed binary: the title allocates in unit 1; the child maps through dmem0.
- 572 reports the owner's token in both processes (MEASURED t2_dmem_share R5).

**Transitional divergence, S1 to S5 (ASSUMED, same coupling as today's single 768 MiB space).** Title and service tokens share coordinates [0, 768 MiB). A title's first fit and Available are therefore lowered by service occupancy, and title allocations can take service headroom.

**S6: disjoint windows** remove that coupling. They also reproduce the D3 shape for services and the MEASURED title coordinates:
- Unit 1 [0, 0x120000000): MEASURED.
- Unit 0 [0x2000000000, +0x30000000): INFERENCE.
- Unit 2 at 0x3000000000: READ.

Token == object offset holds because objects are created with `vm_pager_allocate(OBJT_PHYS, NULL, base + capacity, ...)`. That size is only a pindex bound; pages stay lazy (READ phys_pager). The sites that change:
1. `sce_dmem_bounds`: `start' = base + roundup(start, align)`, `end' = base + rounddown(min(end, cap), 16K)`. Bounds are relative to the window (D3 shape). The base is 2^37-aligned, so alignment is identical up to 2^37.
2. `sce_dmem_range`: requires `base <= token` and `token + len <= base + cap`.
3. `mmap_single`: overflow-safe `*offset + size <= base + cap`.
4. Object size.
5. Available's output start becomes relative (ASSUMED, so it feeds straight back into Allocate; identical for titles).
6. Allocate, blockpool expand and codec carve output absolute tokens (MEASURED D3 shape for Allocate and 572).

GnmCompositor's first arm [0x2000000000, 0x2080000000) still gets EAGAIN and its READ fallback [0, 0x5000000000) succeeds, exactly as today. GPU export uses `VM_PAGE_TO_PHYS`, not tokens.

**Rollback of S6:** set all bases to 0. This is valid at any time, because S1 keeps tokens disjoint without windows.

**Out of scope, unchanged here** (beads under T5/T6):
- a title granting a foreign service (Vdec, VideoCore, compositor) stays EPERM under the ASSUMED authorization;
- GnmCompositor's Transfer with a title's selector 0 stays EOPNOTSUPP. It already does today, and the code deliberately refuses cross-class transfers.

### Test migration

**Gate rule:** every code slice runs `tools/check.sh all`; docs-only slices run no gate. Host tests run production code under doubles with ASan/UBSan.

**Host tests** (tests/orbis):

S1 (host/dmem_share.c, test_dmem_share.py):
- `cross_unit_tokens_disjoint`: aspace A on unit 0 at 768 MiB and B on unit 1 set to 4.5 GiB never overlap; B's Available excludes A's intervals.
- `cross_unit_find`: GetType and Query through B's dmem1 return A's interval.
- `cross_unit_grant_map`: EACCES before the grant; the mapped object and offset after it; an owner mapping through another unit's fd stays on the owner path.
- `cross_unit_release_quarantine`.
- `available_seeded_property` extended to mixed units and token uniqueness.
- Existing named cases unchanged.

S3:
- Profile application at exec, title versus listed: KASSERT preconditions, SERVICE default for `sce_aspace_alloc` and lazy state.
- RFMEM shares the profile; a copying fork copies it (update the capacity-copy asserts in host/fork.c and fork_shim.c).
- Title SIZE per unit, with EPERM and the output canary untouched; every other ioctl on dmem0 returns EPERM.
- Selected-unit consumers: blockpool expand, codec scanin, scanin register.
- 586 = `mem->unit`.
- 628 returns EOPNOTSUPP.

S4: test_budget.py: title 609 returns ENOSYS; system 609 returns its id; host doubles set `sp->title` explicitly.

S5 (test_mmap_bits.py-style harness over production sce_vm.c):
- The charge equals the rounded length.
- Boundaries at total - 16 KiB, total and total + 16 KiB; a refusal changes no entry, record or charge.
- Partial munmap refunds exactly.
- FIXED replacement is net zero, including at the limit; a FIXED|EXCL failure changes nothing.
- An injected failure of a destructive FIXED: reconcile refunds only the vanished part.
- 74, 379 and 588 splits keep the invariant.
- SYSTEM, direct, pool, guard and file maps are never charged; SERVICE never charges or refuses.
- Revoke refunds. RFMEM shares the ledger; a copying fork copies it.
- Two threads admitting near the limit never exceed it.
- A seeded property test of at least 1000 steps asserting `flex_charged == Σ charged records <= total` after every step.
- test_sysctl_sony.py: the mlock_avail row, raw value = total - charged.

S6:
- Mechanical expected-token updates (+0x2000000000) for SERVICE-default doubles: test_dmem.py, host/dmem_share.c, host/gc_boot.c, host/codec_boot.c, host/scanin.c, host/dmem_lifecycle.c, test_dmem_lifecycle.py. Bounds arguments are unchanged.
- Window edges: a token below base; a token at base+cap; a length crossing the end; object size; relative Available output.
- gc_boot's 0x300000000 probes stay EACCES.

S7 (test_sysctl_sony.py, test_budget.py):
- Three-int OIDs with name2oid, next and oidfmt metadata.
- Budget 0 gives 0x30000000 / 0x2F334000.
- A created budget without kind 3 falls back to 768/768.
- 570 output byte-identical.

**Guest images** (tests/orbis/images). Every unlisted image becomes a title at S3.

S2 (test-only, gate green before and after):
- Add dmem_select.h, doing what libkernel does: 586(-1) gives the unit, open /dev/dmem<unit>, the SIZE ioctl gives the capacity, bounds are (0, cap).
- Migrate the hard-coded /dev/dmem0, 0x30000000 and 768 MiB in: dmem.c, dmem_gpu.c, dmem_share.c, dmem_lifecycle_test.h (dmem_driver), mempool.c, gc_boot.c, scanin.c, codec_boot.c, gpu_capture_probe.c, fork_orbis.c (line 242).
- Profile-specific checks become per-mode tables, following sysctl_sony's `system` argument, with today's values in both modes for now.
- run.py:
  - add a staged-system dmem run (copy to /system/sys/SceSysCore.elf with the existing refuse-if-exists-then-remove pattern);
  - add a cross-profile dmem_share variant: the owner staged at the listed path, the child unlisted, and the reverse case where a title owner's child execs the listed path. Check sentinels both ways, 548 with done=1, denial before the grant, and quarantine after release.
- Unaffected: dmem_native.c (native, EPERM) and gc_exec.c (0x300000000 is only a VA).

S3 (title-mode tables switch to MEASURED values):
- dmem.c:
  - 586(-1)=1;
  - dmem0 opens, but SIZE, allocate, available and mmap return EPERM with the canary intact;
  - dmem1 = 0x120000000; dmem2 = 0;
  - the first token lies inside the bounds;
  - 586(0) is still EPERM;
  - raw 628 returns EOPNOTSUPP.
  Replace "586 query selects direct pool zero"; the system mode keeps 0 / 768 MiB.
- sysctl_sony.c `configured_flexible`: 448 MiB as a title, 768 MiB with `system`.
- The cross-profile dmem_share variant now really crosses units.

S4, budget.c:
- The title branch expects `609 == -ENOSYS` with the process alive.
- The after-default, after-created and after-set children (which exec /root/orbis/budget unlisted) verify membership through 610(-1) == the argv type, 650(argv id) == type and the existing 571/569 checks.
- The pre-exec fork child and every system-mode 609 check are unchanged.

S5:
- sysctl_sony.c title, by deltas only: name2oid works, 8 bytes, avail <= total.
  - an untouched 16 MiB 477 map: -16 MiB raw;
  - touch, read or mlock: 0;
  - MADV_FREE: 0;
  - munmap: +16 MiB;
  - FIXED over charged memory: 0;
  - a 16 MiB MAP_SYSTEM map: 0;
  - a map larger than avail: errno 22, the process survives, avail unchanged.
- sysctl_sony.c system mode: mlock_avail read is ENOENT (transitional).
- fork_orbis.c title mode: after an anonymous map, the copying-fork child's avail equals the parent's, and each is independent afterwards.
- tests/titles/loop_title: README/verify drop "the VM's currently expected available-flexible error"; avail now succeeds and is logged.

S6: staged-system dmem: a token from (0, cap) lies in [0x2000000000, 0x2030000000), token - base lies in the bounds, and the 572 offset equals the token. The cross-profile share still passes.

S7: sysctl_sony system mode: total 0x30000000, avail raw 0x2F334000 (wrapper 754 MiB, B1); name2oid returns 12 bytes for both names in both modes.

No edits expected for launch.c, service_syscalls.c and process_suspend.c: no dmem, no 609, and 16-64 KiB maps that fit in 448 MiB. A grep found no title image with large anonymous maps; the S5 full gate confirms.

**Contracts** (contracts/orbis/syscalls.toml, devices.toml; then `contracts.py check`):
- the 586 fact per profile;
- 609 title ENOSYS (MEASURED);
- 628 EOPNOTSUPP (ASSUMED);
- dmem sizes per profile;
- the mlock leaves.

**Live checks:**
- S24 boot to ShellUI home: GnmCompositor initialises, no 0x80d40009, ShellUI alive for 300 s.
- The T4 title gate with `OP_PS4_FW`, `ORBIS_KIT_DIR` and `OP_TITLE_REQUIRED=1`. Grep the logs for the census and refusal lines and log the maximum charge.

### Slices

Ordered. Each slice merges alone and keeps the gate green.

**S0 (docs and READ only, no gate).**
- READ audit of title libkernel.sprx, userspace only and never the retail kernel:
  - every reader of the 586 global (0x5803c, written at 0x1711f) and each container-1 branch;
  - which title-loaded modules import sceKernelMapDirectMemory2.
  The result goes in a section of docs/research/m3-dmem-design.md.
- Dated ADR-013 amendment: the memory profile and flexible ledger are class-1 aspace state; the profile is chosen at exec from the class-2 title identity; a copying fork copies the flexible ledger, while live direct memory and pool reservations still refuse.
- Rows in docs/architecture/15-risks.md.
- Gate for S3: no unhandled container-1 branch, other than 628.

**S1 (one token space per jail, plus census).**
- Changes: unit filter dropped in `sce_dmem_gap` and `sce_dmem_find`; own pool = any pool of the caller's aspace; pooled precheck over all own units; comments change from "jail/unit" to "jail"; the /system and /system_ex default-profile census log line.
- Tests: the S1 host cases; full gate; S24 boot, then grep the census.
- No visible behaviour change. Rollback: revert.

**S2 (test-only fixture migration).**
- dmem_select.h, the ten images, per-mode tables (today's values in both modes), the staged-system dmem run and the cross-profile dmem_share variant.
- Full gate (contracts, host and guest).
- Rollback: revert.

**S3 (title profile flip, op-gf6.7.2 VM side).**
- Changes:
  - `struct sce_mem_profile`, the two rows, `sa->mem`, `sce_dmem_profile()` after imgact_sce.c:329, and the copy in `sce_aspace_copy`;
  - 586 returns `mem->unit`;
  - the `closed` EPERM check at the top of `sce_dmem_ioctl` (so SIZE writes no output) and in `mmap_single`;
  - blockpool expand, codec scanin and scanin register use `mem->unit`;
  - `mlock_total` comes from the profile;
  - 628 becomes STD in kernel/sys/compat/orbis/syscalls.master, returning EOPNOTSUPP with a one-shot `sce_unsupported`.
- Prerequisites: S0's audit is clean, and the S1 census lists no unlisted boot image. Otherwise list those images in authinfo.toml with ASSUMED rows first.
- Tests: S3 host cases, the S3 guest tables, contracts; full gate; S24 boot; T4 title gate.
- Docs: chapter 05 status line.
- Rollback: point TITLE at the SERVICE values (data only).

**S4 (609 ENOSYS for titles).**
- sce_budget.c:325 and the budget.c migration; contracts entry.
- Full gate.
- Independent: it may merge any time after S0.

**S5 (flexible ledger and title mlock_avail, op-gf6.7.3).**
- Changes: `sce_mmap_attr.charged`; `sa->flex_charged`; classification, admission and commit in 477; refund in `sce_mmap_metadata_remove`; ledger recompute in the fork copy; the mlock_avail row (title live, service ENOENT); the refusal diagnostic.
- Tests: S5 host suite and property test; guest sysctl_sony, fork_orbis and loop_title; full gate; T4 title gate with the maximum charge logged; S24 boot (the 477 hot path changed, though the service branch is the same code).
- Docs: chapter 05 status line.
- Rollback: TITLE `flex_charge = false` (data only).

**S6 (unit windows).**
- Changes: the `sce_dmem_base[]` table and CTASSERT; window-relative bounds and relative Available output; the window range check in `sce_dmem_range` and `mmap_single`; object size base+capacity.
- Tests: S6 host migration and edge cases; staged-system guest D3-shape check; cross-profile share; full gate; S24 boot (compositor first arm EAGAIN, then fallback OK).
- Rollback: all bases to 0, valid at any time.

**S7 (service mlock from the caller's budget and three-int OIDs).**
- SERVICE `flex_total = 0`, meaning read the kind-3 row with a 768 fallback; mlock_avail answered for services; both leaves at `{CTL_VM, SCE_VM_BUDGETS, leaf}`.
- Tests: S7 host and guest; full gate; S24 boot (ShellUI now receives an answer).
- Rollback: revert to the constant and ENOENT.

**S8 (VM retail oracle and docs closure).**
- Build t4_dmem_ctx, t4_flex_charge, t4_flex_refund and t4_dmem_alloc as packaged VM titles under the title-gate environment, where the harness can launch them. Otherwise fold their deterministic assertions into the title-mode images.
- Normalize VA, pid, fd and commit, then diff against tests/experiments/t4_*.expected.
  - Asserted: 586, the sizes, EPERM, 448 MiB, width 12, 609 ENOSYS, the charge, refund, FIXED, SYSTEM and MADV_FREE deltas, and EINVAL at exhaustion.
  - Reported only: the entry charge (retail 0xa88000; this tests the ASSUMED classification), residency, Available ENOMEM, GetType run merging, and the 572 flexible flags.
- Mark the T4 register rows as implemented. File beads under op-gf6.7, and under T5/T6 where noted:
  - Available ENOMEM; GetType/Query run merging;
  - 572 flexible 0x11, stack 0x15 and anon names;
  - 643 modes 0 and 3; Release of a hole returning 0;
  - 628 `mmap_dmem` proper;
  - per-title flexible size (ProcParam);
  - munlock EINVAL for titles;
  - a tree for mmap_attrs;
  - title grants to foreign services; compositor transfer selector 0.

### Risks

1. **Unlisted firmware images silently become titles at S3.** They would get dmem1, charging, a closed dmem0, 609 ENOSYS and the 628 refusal. Examples: WebKit UIProcess or SecureWebProcess, and NPXS apps missing from authinfo.toml.
   - Mitigation: the S1 census line plus an S24 grep gate S3; list such images with ASSUMED rows, or accept them as titles.
   - The 609 change is moot for them, since unlisted images already load the title libkernel (READ imgact_sce.c).
2. **Title flexible use above 448 MiB now fails with EINVAL.** The classification is ASSUMED for PROT_NONE anonymous maps, MAP_SHARED anonymous maps and MAP_STACK. A title library reserving a large PROT_NONE anonymous arena would fail where retail might not.
   - Mitigation: the refusal diagnostic (requested, charged, limit, prot, flags); the T4 loop title logs its maximum charge (it mallocs 8 MiB per second; Sony libc reuse is not measured); the S8 entry-charge comparison; a console probe.
   - Rollback is data (one bool); a permissive classification is a one-line change.
3. **586 = 1 changes the title libkernel's branches.** READ: sceKernelMapDirectMemory2 starts issuing 628 instead of returning 0x8002002d itself. Other readers of the global are unknown until S0.
   - Mitigation: 628 returns EOPNOTSUPP (0x8002002d, the same as before); the S0 audit is a prerequisite.
4. **Shared coordinates during S1 to S5** (ASSUMED; same coupling as today's single 768 MiB space).
   - A title's first fit and Available are lowered by service occupancy below 768 MiB.
   - Large title allocations can take service headroom, and GnmCompositor could get EAGAIN while a title runs.
   - The "type-3 run at token 0" from retail is not reproduced.
   - Fixed by S6; schedule S6 earlier if a T4 run shows service EAGAIN.
5. **S6 moves service tokens on the boot path to 0x20xxxxxxxx.** The evidence is one D3 sample plus the compositor's READ arms (INFERENCE). Any service that uses token values as bounds, other than the compositor's recoverable first arm, would change behaviour.
   - Mitigation: its own slice; a single base table used at every capacity check; host edge tests; an S24 boot. Rollback is the bases set to 0 at any time.
   - Graphics code uses pages, not tokens (orbis/dev/gc).
6. **Guest RAM.** The guest default is 4 GiB (tools/qemu/run.sh `MEM=4G`). A title reports 4.5 GiB of lazy but unswappable OBJT_PHYS direct memory, plus 448 MiB flexible and the services' 768 MiB.
   - Touching past guest RAM stalls in page waits instead of failing cleanly.
   - Gate fixtures stay small. Commercial titles (T6) need more guest memory. Owner decision.
7. **Copying fork copies the ledger** (ASSUMED; ADR-013 amendment). The child and parent are both charged for copy-on-write pages. No retail record exists.
8. **Record growth.** Every title flexible map now has an mmap_attrs record. The TAILQ costs O(n) per map and unmap, so malloc-heavy titles could slow down. Bead for a tree.
9. **Service values are ASSUMED from a GoldHEN-elevated payload** until a record from inside a listed service exists. S7 answers mlock_avail for services for the first time (ShellUI's path changes) and returns a static used snapshot (754), not live accounting. Mitigation: its own slice with an S24 boot.
10. **MEASURED deviations the VM keeps** (document them, do not hide them):
    - no 10.5 MiB entry charge, because loader segments and the main stack are not charged;
    - lazy residency (retail mincore shows pages resident right after the map);
    - MADV_FREE may drop content under host memory pressure;
    - native munlock;
    - 572 for flexible ranges still EOPNOTSUPP;
    - no Available ENOMEM and no GetType run merging yet;
    - OID width 2 until S7.
11. **One fixed 448 MiB title limit.** It comes from one homebrew title. It may be a default that ProcParam mem_param overrides (OPEN), so T6 may need per-title values.
12. **Locks.** Admission must stay after `sce_gpu_revoke`, which drops `sa->lock`. The review must confirm `sa->lock` is held continuously from admission through insert, and run WITNESS/INVARIANTS builds. Profile application uses the existing order sp, then aspace, then registry.
13. **Out-of-scope gaps that stay as they are.**
    - A title granting a foreign service (Vdec, VideoCore, compositor) is EPERM under the ASSUMED authorization.
    - Compositor Transfer with a title's selector 0 is EOPNOTSUPP, as today.
    Both block the T5/T6 compositor client path, not T4.
14. **Gate churn:** about 12 images, budget.c and the loop title. S2 lands profile-agnostic first, so any image missed shows up as a FAIL in its group at S3, never as a silent pass.

### Accepted deviations (owner, 2026-11-02)

1. **Guest memory for title runs.** Titles keep the MEASURED 4.5 GiB direct-memory capacity: it is lazy but cannot be paged out, and the guest default is MEM=4G.
   - Option A: raise the default for the title gate, S24 and title runs to 8G or more. The cost is host memory on the Mac (worst-case target); the Legion has 32 GB and the BC-250 has 16 GB.
   - Option B: keep 4G and accept that a title touching more than about 2.5 GiB stalls rather than failing cleanly.
   Shrinking the reported capacity is not proposed, because it would contradict the record.
2. **Accept these deviations from retail**, each documented in chapter 05 and the risk map:
   - (a) The ADR-013 point-4 amendment: a copying fork copies the flexible charge instead of returning a named error. Retail is unknown, and a named error would break title forks.
   - (b) No 10.5 MiB entry charge.
   - (c) Lazy residency instead of retail's resident-after-map.
   - (d) MADV_FREE may lose content under host memory pressure.
   - (e) One 448 MiB limit for every title until the ProcParam question is answered.
   - (f) 628 as a named EOPNOTSUPP instead of a real `mmap_dmem`.
   - (g) Service values remain payload-derived assumptions, and services read a static used snapshot (754 MiB), not live accounting.
3. **Optional: console hands for one probe round.** No slice is blocked by it. It would settle the main ASSUMED rules:
   - mlock_total and mlock_avail read from inside a listed Sony service;
   - whether PROT_NONE, MAP_SHARED and MAP_STACK anonymous maps are charged in a title;
   - the argument shape and result of 628 from a title.

## S1 implementation (2026-11-02)

ASSUMED sharing policy, implemented in `kernel/sys/compat/sce/sce_dmem.c`:
Allocate and Available walk every pool in the caller's jail, including live,
retired and pooled reservations, within the allocating pool's capacity. GetType,
Query (including flag 1's next search) and mmap resolve tokens across units.
Any pool in the caller's aspace is own memory for grant bypass and shared
marking; the pooled-coordinate precheck covers every own unit. Foreign maps
still require the existing pid/image grant and protection checks. No foreign
aspace lock is taken. Release, CheckedRelease, Protect and Transfer still act
on the fd's unit.

**ASSUMED empty-unit rule (owner decision, 2026-11-02):** mmap through an fd
whose own unit has zero capacity returns EACCES, even for an own token in
another unit or a valid foreign grant. Retail mapping through an empty unit is
unmeasured. This preserves the existing `test_dmem` expectation. A nonempty fd
unit can map another unit's grant, bounded by the found owner's capacity. This
qualifies the sharing section's mmap rule; it does not restore a unit filter
in token lookup or gap search.

ASSUMED profile boundary: `sce_authinfo.c` emits one bounded
`sce.authinfo census pid=... default title profile: /system...` line per exec
image that resolves under `/system/` or `/system_ex/` and misses the policy
table. It uses the backing vnode's jail-relative path, including through a
sandbox view. File authinfo queries do not emit the census. The line uses
`printf`, independently of the shared `sce_unsupported` per-call budget.

Host validation executes the production handlers with a second unit's capacity
set only in the double (`test_dmem_units`, `host/dmem_units.c`). It covers a
unit-1 client mapping a unit-0 grant and a unit-0 client mapping a unit-1 grant,
queries before grants, protection narrowing, revocation, jail isolation, own
maps across units without shared marking, pooled EINVAL, empty-unit EACCES,
disjoint tokens across units and aspaces, and Available/Allocate agreement
while foreign, pooled and quarantined intervals occupy both units. Production
init still gives capacity only to unit 0. The existing `test_dmem`,
`test_dmem_share` and its seeded property cases are unchanged.

## S0 READ audit (2026-11-02)

READ only: decrypted PS4 11.00 userspace, title
`/system/common/lib/libkernel.sprx`. Addresses below are module-relative virtual
addresses, not file offsets. Method: LLVM disassembly of the executable load
segment; enumerate references overlapping the result word, follow its consumers
and the common mapping helper, and inspect SCE dynamic symbols and relocations.
No retail kernel was opened or analysed. Only descriptions, addresses and NIDs
are recorded here; no Sony bytes or disassembly are added to the repository.

### Result word and complete reader inventory (READ)

Verified: the once initializer at **libkernel.sprx@11.00 +0x16ff0** calls the
586 wrapper **+0x1c50** at **+0x17117**, with argument -1, and stores its result
at **+0x1711f** into the 32-bit word **+0x5803c**. The error comparison precedes
the store; the error branch is **+0x17125**. There is one instruction writing
the word and eleven instructions reading it. The word is not exported; no
address-taking reference, absolute pointer to it or relocation addend naming it
was found in this image.

| Reader in libkernel.sprx@11.00 | Consumer and effect of container 1 (READ) |
|---|---|
| +0x17156 | Initializer compares with 0; branch +0x1715d skips selecting dmem0 as the default fd when the result is 1. |
| +0x171a2 | Initializer compares with 1; branch +0x171a9 falls through to check the dmem1 open result and install that fd at +0x58038 (+0x171b4). |
| +0x171ee | Initializer compares with 2; branch +0x171f5 skips selecting dmem2 as the default fd when the result is 1. All three fds are still opened; SIZE is issued only on the selected fd (+0x17210 to +0x17229). |
| +0x17954 | `sceKernelMapDirectMemory` (+0x17920) passes the selected container to common helper +0x17990, call +0x1796f. |
| +0x179eb | Common helper +0x17990 compares the cached result with 1; branch +0x17a01 selects the ordinary mmap path or the conditional 628 route described below. It tests the cached container, even when an internal caller supplied a different explicit container. |
| +0x18588 | `sceKernelMapNamedDirectMemory` (+0x18540) passes the selected container to the same helper, call +0x185ac; naming follows only if mapping succeeds. |
| +0x18b5e | `sceKernelDirectMemoryQuery` (+0x18b20) places the cached container in the ioctl argument (+0x18b73), and uses the default fd. No special container-1 branch. The kernel's existing argument-container == fd-unit check is compatible. |
| +0x193a6 | `sceKernelMapDirectMemory2` (+0x19370), branch +0x193b2: any container other than 1 returns 0x8002002d locally. Container 1 may reach 628. |
| +0x198b5 | The #M library export of `sceKernelMapDirectMemory` (+0x198a0) passes the cached container and forces flag 0x400 before calling +0x17990 at +0x198c6. This bypasses the helper's 628 route. |
| +0x1991a | The #M library export of `sceKernelMapNamedDirectMemory` (+0x198e0) likewise forces flag 0x400 and calls +0x17990 at +0x1992b. |
| +0x19bbb | Export NID `qtHOLtFWq7Y` (+0x19b40; name unresolved in the pinned name store) indexes the fd array +0x61580 with the cached container at +0x19be3 and maps through +0x125a0, call +0x19bec. Container 1 selects dmem1; no special comparison or new syscall. |

### Container-1 branches and the indirect 628 route (READ)

The special comparisons with 1 are **libkernel.sprx@11.00 +0x171a2**
(default fd), **+0x179eb** (common mapping helper), and **+0x193a6**
(MapDirectMemory2). The initializer's comparisons with 0 and 2 also change their
outcomes when 586 changes from 0 to 1; all three are accounted for above.
The other readers only propagate the selected container to an fd or ioctl.

At **libkernel.sprx@11.00 +0x179eb to +0x17a66**, the common helper tail-calls
MapDirectMemory2 when all these conditions hold:

- the cached container is 1;
- bit 0x2 of the word at +0x8e48c is clear (test +0x17a0a);
- the token is outside [0x3000000000, 0x3020000000) (comparisons +0x17a1e
  and +0x17a29);
- input flag 0x400 is clear (test +0x17a2e);
- the SDK version word at +0x617a0 is at least 0x02500000 (comparison +0x17a3e).

It supplies memory type -1 at **+0x17a50**, then jumps at **+0x17a66**.
There is no retry through 477 if MapDirectMemory2 fails: it is a tail-call.
Consequently, the ordinary and named mapping APIs can reach 628 without any
module importing MapDirectMemory2. `sceKernelInternalMapDirectMemory`
(**+0x195d0**, call **+0x1961d**) and
`sceKernelInternalMapNamedDirectMemory` (**+0x19640**, call **+0x1968d**)
also enter this helper; its container-1 test still uses the cached result.
The #M export variants listed above force 0x400, so they keep the 477 path.

Inside **libkernel.sprx@11.00 +0x19370**, the non-1 branch at **+0x193b2**
returns 0x8002002d. In container 1, the same bit at +0x8e48c can still refuse
locally (**+0x193ca**, branch **+0x193ce**); validation failures return EINVAL.
Otherwise **+0x1943a** calls wrapper **+0x20d0**, which issues **628**. The
ordinary mapping arm instead calls **+0x125a0** at **+0x17bb4**, which routes to
477, selecting dmem2 for the special token window and the supplied container's
fd otherwise (**+0x17b61 to +0x17bae**). No other container-1-specific syscall
route was found.

### Title-loaded module imports (READ, with MEASURED census scope)

The import NID is **`BQQniolj9tQ`**, verified against the export at
**libkernel.sprx@11.00 +0x19370**. SCE symbol-table inspection found **no
undefined import of this NID** in any of the **541 decrypted firmware userspace
images** scanned: `.sprx`, `.prx`, `.elf`, `.self`, `.sexe` and `eboot.bin`
under the local 11.00 userspace root (including `/system`, `/system_ex` and
`/preinst`). The scan inspected dynamic symbol tables, not string occurrences
or just DT_NEEDED. It includes all firmware modules in the **MEASURED**
31-image title census in `tests/experiments/t3_dynlib_649_660.expected:7-67`.

For the non-firmware part of that census, the local `exp-host`,
`exp-host-authinfo`, `exp-host-t1lib` and `t4-exp-host` title packages were also
checked: `eboot.bin`, `sce_module/libc.prx` and
`sce_module/libSceFios2.prx` contain no such undefined import. These are local
builds, not a claim that they are byte-identical to the historical console
build. Their clear SELF containers were unpacked outside the repository with
the SDK's `load_image` reader before inspecting symbols. This is an import
census of the available images, not a claim about every commercial title or
future dynamically resolved function.

A relevant positive control is **libSceGnmDriver.sprx@11.00 +0xc098**, the
relocation slot importing `sceKernelMapNamedDirectMemory`, whose title libkernel
export is **+0x18540**. Thus the absence of a direct MapDirectMemory2 import
does **not** remove the indirect 628 risk for title-loaded modules.

**S0 verdict (READ): no unhandled container-1 branch other than the 628 route
was found.** Default-fd selection and the Query container field are covered by
the planned title profile and S1 sharing. **S3 must account for the indirect
628 route from ordinary, named and internal direct-memory maps.** Returning
EOPNOTSUPP from 628 preserves the old *explicit MapDirectMemory2* refusal; it
does not preserve successful ordinary maps that previously used 477. There is
no userspace fallback on that route. That limitation must be resolved or
explicitly accepted before claiming the S3 flip preserves the ordinary mapping
APIs.


## S3 implementation and 628 READ layout (2026-11-02)

The owner superseded accepted deviation (f) for S3: implement 628, since S0
found no fallback for ordinary/named/internal title mappings. No retail kernel
was opened. The following READ is from decrypted PS4 11.00 userspace
`/system/common/lib/libkernel.sprx`; addresses are module-relative virtual
addresses. No Sony bytes or disassembly are stored here.

**READ, public wrapper versus syscall.** `sceKernelMapDirectMemory2` at
**+0x19370** receives `(address_pointer, length, memory_type, prot, flags,
direct_offset, alignment)`. The alignment is the public seventh argument,
read at **+0x193d4**, checked for a power of two and 16 KiB granularity at
**+0x193dd..+0x193fa**, raised to at least 16 KiB at
**+0x193fc..+0x19407**, and converted to an exponent at
**+0x1940b..+0x1941a**. Input flag bits 24 through 28 must be clear
(**+0x193e4..+0x193ed**). The exponent must be at most 31
(**+0x19415..+0x19418**). Zero alignment is accepted and selects 16 KiB.

At **+0x1941d..+0x19437**, the call loads these six syscall arguments:

| Syscall argument | Meaning | READ locator |
|---|---|---|
| 1 | Address value loaded from the caller's pointer | +0x1941d |
| 2 | Length in bytes | +0x19421 |
| 3 | Signed memory type | +0x19425 |
| 4 | CPU/GPU protection word | +0x19428 |
| 5 | Flags, including log2(alignment) in bits 31:24 | +0x1941a, +0x1942f..+0x19437 |
| 6 | Direct-memory offset/token | +0x1942b |

The call at **+0x1943a** reaches **+0x20d0**, the 628 syscall wrapper.
There is no seventh syscall argument. The result is an address, written back
to the caller's address pointer at **+0x19447** only on success. The ordinary
mapping helper supplies memory type -1 at **+0x17a50** and tail-calls the
public wrapper at **+0x17a66**. The wrapper checks and error conversion are
userspace behavior; the kernel adapter does not duplicate pointer copyin or
alignment conversion that has already happened.

**ASSUMED kernel semantics.** 628 selects `sa->mem->unit`, implicitly maps
shared direct backing, accepts type -1 or the same explicit types as 379,
and records an explicit type without changing the backing object's cache
mode. It uses 477's translation, GPU revoke, admission context, DIRECT metadata
and failure reconciliation. Its fd-less backend calls the same
`d_mmap_single` on the selected device and native `vm_mmap_object`; it never
publishes a temporary process fd. Protections, unknown flags, original
length/offset alignment, missing allocations, grants and VM errors follow
477's direct-memory path. The existing private Sony bit is accepted as in
477. Anonymous, stack and reservation requests are invalid for direct memory.
No kernel-only retail error distinction has been measured.

**MEASURED profile values; ASSUMED selection boundary.** The two immutable
rows, the exec hook after `sce_authinfo_exec`, fork copying, closed-unit
checks and selected-unit consumers implement the S3 design above. The
`flex_charge` policy is true for TITLE, but S3 does not charge mappings;
`flex_charged` remains zero until S5. SERVICE still supplies lazy/pre-exec
state. 609, token windows, mlock_avail, residency and OID width keep their
pre-S3 behavior. The title guest table now expects 448 MiB and unit 1 with
4.5 GiB; SERVICE retains its payload-derived values.

**ASSUMED host policy, owner decision 2026-11-02.** The Orbis runner defaults
to `MEM=8G` when its selected, staged title group will run. The SysCore
explorer defaults to `MEM=8G` for `--title-app` or `--launch-title`, including
its opgpu shared RAM backend. Explicit MEM settings are preserved and other
runs default to 4G.

Host coverage executes production profile preconditions, SERVICE defaults,
TITLE capacities and untouched ioctl canaries, 586, fork copy/RFMEM, 628
metadata/type/alignment/error behavior, uncharged S3 maps and selected-unit
blockpool/codec/scanin consumers. Guest coverage checks 628/477 coherent
aliases and 572's direct token and explicit type with the existing 72-byte
query ABI. It compiles with the gate's freestanding flags; a VM boot is still
needed to validate real residency and placement.

## S5 implementation (2026-11-02)

**MEASURED rules implemented:** TITLE flexible maps charge the full rounded
length before touch, SYSTEM is exempt, exhaustion returns EINVAL without a VM
change, munmap refunds the removed length, FIXED replacement is net zero and
MADV_FREE/reads/writes/mlock do not change the ledger. Evidence remains the T4
console register above; host doubles do not establish new retail facts.

**ASSUMED classification and admission:** the translated MAP_ANON class,
excluding MAP_GUARD and SYSTEM, includes raw PRIVATE/SHARED, PROT_NONE, GPU
flexible maps and converted MAP_STACK. Exact fits and FIXED admission net of
charged overlap are admitted. SERVICE retains its uncharged anonymous path.
Kernel-internal loader and stack mappings are outside 477, so the accepted
missing entry charge and lazy residency deviations remain.

The ledger is the sum of charged disjoint metadata records under the existing
aspace lock. Admission follows GPU revoke, whose round trip may drop that lock;
there is no lock drop between admission and record insertion. Successful maps
remove replaced metadata before charging/inserting the new record. The sole
refund operation is in `sce_mmap_metadata_remove`, including failed destructive
FIXED reconciliation and revoke. Splits copy the charged flag. Refusals log
requested bytes, live charge, limit and original prot/flags once per process,
using a dedicated atomic flag instead of the shared `sce_unsupported` budget.

**READ sysctl wrapper contract:** `mlock_avail` returns eight raw bytes through
the same Sony adapter mechanism as `mlock_total`; the userspace wrapper retains
its 1 MiB subtraction and floor. TITLE reads total minus the locked ledger.
SERVICE reads still return ENOENT until S7 (ASSUMED transitional policy).
Adapter-private two-int OIDs remain until S7.

**Proposed ADR-013 amendment (ASSUMED, accepted T4 design):** the immutable
memory profile and flexible ledger belong to class-1 aspace state. RFMEM shares
them. A copying fork copies charged records, recomputes their total and asserts
that it matches the parent's ledger; parent and child then have independent
limits. Live direct allocations and pool reservations still refuse copying
fork. This slice does not edit the ADR or architecture chapters.

Host checks execute production mmap/removal/split/reconcile/revoke and fork
copy paths, net admission at the limit, concurrent last-page admission, a
competing charge during GPU revoke, direct FIXED refunds, sysctl widths and raw
values, and a 1600-step property sequence with seed `0x5f1e2026` against an
independent per-page model. Guest `sysctl_sony` checks title charge/refund deltas
and over-budget/exact-fit admission; `fork_orbis` checks copied and independent
charges. The loop title host expectation now requires a successful available
query, while retaining an injected-error case. Guest images compile with the
gate flags; WITNESS/INVARIANTS header checks and contracts pass. VM execution,
the title gate and an S24 boot have not been run for this slice.

Validation: all 110 focused unittest cases pass, including the changed harness
and its scanin consumer. The wider Orbis host suite passes 1063 cases with 10
skips when excluding the unchanged `test_gate` module. Initial full discovery
hit 12 gate-harness failures because its temporary repository omits the script
for the existing `keys` step; its scanin duplicate-helper error was fixed and
rerun successfully. The loop runtime passes 40 ASan/UBSan scenarios. Both changed
guest images compile and link with `build.IMAGE_CFLAGS`; contracts and
`git diff --check` pass. No real full gate, commit or beads change was made.

## S8 VM retail oracle (2026-11-02)

`tests/orbis/title_guest.py` now runs all six T4 probes as ordinary TMPS10054
titles in group `title`, through the same firmware swap, jail launch, bounded
wait, tracing and cleanup as the T3 probes. Each experiment starts a new host
process. The existing host CMake glob compiles all six sources and generates
their selection table; no second probe runner or VM hook is added. Inputs
remain `OP_PS4_FW` and `ORBIS_KIT_DIR` (or a freshly rebuilt `OP_TITLE_APP`).
Title runs default to 8 GiB through the existing runner policy.

The oracle is `tests/orbis/t4_memory_guest.py`. It compares the complete ordered
log against `tests/experiments/<probe>.expected`, requiring exactly one host
completion at the end and allowing only the existing resolver diagnostics.
Missing, extra, duplicated and reordered rows fail. The retail records remain
unchanged. Every unmasked value, including success/error codes, carry, firmware,
container, sizes, types, protections, explicit names, poison words and guards,
must match exactly. The observed retail `flex_charge` cleanup result is 0,
because retail munlock returned EINVAL; this is retained, with a coupled VM
alternate described below. A T4 record missing from the checkout is an error.

Every applied mask is printed. Every observed known divergence is printed with
its bead, original record line, actual row and retail row. Artifacts under
`<out>/runs/title-<probe>/` retain `opexp.log`, trace, kernel log and step, plus
`retail-oracle.txt` containing masks, divergences and failures. Known divergences
are exact alternate replies with mandatory rows, rather than SKIPs or arbitrary
regex wildcards. A retail reply also passes, so fixing a deferred behavior does
not require continuing the old deviation.

Record locators below omit `t4_` and `.expected`. Accepted-deviation letters
refer to the design above. Build/placement values and the unsettled reuse
observation have no applicable (a)-(g) letter; their permission is the S8
normalization rule and the evidence register, not an invented ABI waiver.

| Mask | Record lines | Scope and justification |
|---|---|---|
| `BUILD_STAMP` | all, 2 | Build identity, no deviation letter: accept only the existing validated commit-stamp grammar; package and title remain exact. |
| `DESCRIPTOR` | ctx 12/15/18; alloc, alias, vq_bytes 5 | Open-file placement, no deviation letter: successful nonnegative descriptors only; path, result carry and all close results remain exact. |
| `TOKEN_PLACEMENT` | alloc 7/9/25/77/231-282; alias 8/151; vq_bytes 12 | Occupancy-dependent placement, no deviation letter: bind returned allocations and observed gaps; translate subsequent references and derived search bounds. Fixed search inputs, lengths, alignment, capacity, end-exclusive fits and token-minus-S remain exact. Check bounds/alignment and reject overlaps with live owned allocations. Available tail gaps must still reach the search end; gap sizes reflect placement rather than a changed capacity. |
| `VA_PLACEMENT` | alias 9-22; vq_bytes 13-74; flex_charge 16/21; flex_refund 16/58/78-85 | VM placement, no deviation letter: bind successful map addresses and translate queries, wire bounds and offsets from those bindings. Successful addresses must be nonzero and page aligned. The stack sample may relocate with its measured bounds. Query lengths, direct offsets, flags, types and FIXED requested/returned identity remain exact. |
| `ANON_DEFAULT_NAME` | vq_bytes 16/57; alias 13 | S8 default-name allowance, no deviation letter: only the `anon:` default name bytes at wire offsets 33-63 are normalized. Accept an empty VM default or `anon:` plus exactly twelve hex digits and NUL padding. Byte 32 flags, byte 64, explicit 588 names and all other padding stay exact. |
| `ENTRY_CHARGE` | ctx 8; flex_charge 11-13, 16-205, 212-535; flex_refund 8-10 and later snapshots | **(b)** Missing retail entry charge: one page-aligned raw entry baseline between retail `0x1b578000` and 448 MiB. Recompute every raw balance and wrapper value from the measured operations and this baseline, preserving all charge/refund/FIXED/SYSTEM/MADV_FREE deltas. At exactly 448 MiB, clone one measured success and cleanup block for map 28; the following refusal must still be EINVAL. Arbitrary repeated or missing blocks fail. |
| `LAZY_RESIDENCY` | flex_charge 21/222 and other mincore rows; flex_refund 58/60/84/86 | **(c)** Only successful mincore `nonzero` counts may range from 0 to the exact entry count. Return codes, vector width, unchanged count, validity and guards remain exact, including ENOMEM on unmapped ranges. |
| `MADV_FREE_CONTENT` | flex_refund 59 | **(d)** Allow loss of content before retouch under host pressure: `0 <= pattern-5a <= nonzero <= 1024`. Counts of pages, address and stage remain exact. FIXED fresh-zero samples (85) are asserted. |
| `UNSETTLED_REUSE` | alias 159 | The register explicitly leaves content after cross-type reuse unsettled, conflicting with D6; no deviation letter. Only the two sampled byte values vary. Token identity (`same`), seeded state and sample offsets remain exact. |

**READ userspace clarification for the exact-fit edge:** decrypted PS4 11.00
`/system/common/lib/libkernel.sprx`, wrapper at **+0x19070**, specifically
**+0x190c2..+0x190d8**, clamps raw availability to at least 1 MiB, subtracts
1 MiB, then floors to MiB. Thus raw zero yields wrapper zero, rather than an
unsigned underflow. The oracle and the independent exact-fit fixture include
this case. No Sony bytes or disassembly are stored here; no retail kernel was
read.

Known divergences on the S1-S5 base (these are not accepted-deviation masks):

| Entry | Evidence and bounded current VM alternative | Bead |
|---|---|---|
| `S7_OID_WIDTH` | ctx 5/7; flex_charge 12 and repetitions; flex_refund 9 and repetitions: name2oid is 8 bytes instead of 12, with success and intact guards. Value reads must still be exactly 8 bytes. | `op-gf6.7.11` (S7) |
| `DIRECT_RUN_OR_NEXT` | alloc 11-340: current GetType/Query returns the containing allocation instead of the adjacent same-type run; flag-1 next search can choose a different run. Only the exact live owned allocation's bounds are accepted as the alternate; errors, token input, type and padding stay asserted. | `op-gf6.7.14` |
| `VQ_SIZE_OR_KIND`, `VQ_UNWRITTEN_REPLY` | vq_bytes query groups: sizes 64/80/128 return EINVAL; at size 72 flexible/SYSTEM/stack return EOPNOTSUPP. An alternate error requires every dumped output word to retain poison, with guards/tails intact. Each differing header and reply row is reported, rather than dropping an unsupported group. | `op-gf6.7.15` |
| `VQ_RESERVATION_FLAGS` | vq_bytes 306-345 and hole-next groups: size-72 reservations return flag 0x01 instead of 0x00. Only that flag differs after placement/default-name normalization; range, protection/type and padding stay asserted. | `op-gf6.7.15` |
| `TITLE_MUNLOCK`, `MUNLOCK_CLEANUP` | flex_charge 577/629: VM munlock succeeds; retail returns EINVAL and therefore sets cleanup-ok 0. VM cleanup-ok 1 is accepted only together with that successful munlock, and both differences are reported. All ledger deltas stay exact. | `op-gf6.7.17` |

**S6/S7 service coverage remains pending:** unit-0 windows are `op-gf6.7.10`
(S6), and service budget-derived total/availability plus three-int OIDs are
`op-gf6.7.11` (S7). The six retail records are ordinary title records, contain
no service-context values, and therefore cannot validate those service values.
No title record is relabeled as service evidence, and no service answer is
masked by this oracle. Accepted deviation **(g)** remains the design's separate
service assumption. Existing parent `op-gf6.7` scopes the other deferred retail
behaviors; no new child IDs were invented and no beads were changed.

The register's profile and flexible-ledger rules now have title-oracle coverage
on top of S3/S5. This is not a claim that all register rows are implemented:
the explicit divergences above remain. Deviation (f) was superseded by S3's
628 implementation; there is no 628 refusal mask. Architecture/ADR closure is
left to the supervisor, as required for workers.

Validation: `PYTHONPATH=tests/orbis python3 -m unittest test_t4_memory test_title
test_np_startup test_npdeps_calibration test_preload_param test_dynlib599`
passes 65 tests with one existing skip (`NPDEPS_BUILD` is unset). These include
all six unmodified records, the full current-VM 572 response matrix, named-mask
mutations, rejection of unmasked ABI/canary changes, a zero-entry-charge exact
fit with map 28 and its refund, and title-gate execution/report artifacts.
`git diff --check` passes.

The VM title gate was not run: the shared object directory has an existing
`image.lock`, process inspection is denied in this sandbox, and rebuilding a
current S5 kernel/image requires writes outside its allowed roots. No shared
lock/image was changed or stale image claimed as current. From this worktree,
with the shared gate available, the exact partial gate command is:

```sh
OP_PS4_FW="$HOME/src/orbkit-dev/obj/ps4fw-11.00/11.00" \
ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit" \
OP_TITLE_REQUIRED=1 MEM=8G tools/check.sh orbis --only title
```

A passing partial gate returns 5 by policy. No full gate, commit, kernel edit,
architecture/ADR edit or beads change was made by S8.


## Post-S8 regression, fork admission and op-gf6.7.13 fixes (2026-11-02)

**READ, S3 regression root cause.** The supplied gate log
`obj/check/20261102-144636/orbis.log:66-110` fails TITLE lifetime checks and,
with a SERVICE owner, the unlisted TITLE peer's query-bearing phases. The
supplied S2/S3 bisect logs record a pass at `9adaced4` and failure at S3
`209d16b2` (rebased `7c4c4586`). These are guest observations, not retail
measurements. Source inspection finds that the guest's `query()` left
`sce_dmem_query_args.container` zero while `dmem_select()` correctly reopened
586's selected unit, including in `exec_child()` and `life_worker()`.
`sce_dmem_ioctl` requires Query's container to equal `dev2unit(dev)` before its
jail-wide token lookup. S2 selected unit 0 for both profiles and concealed
this mismatch; S3 selects unit 1 for TITLE, so Query returns EINVAL instead of
the expected success/EACCES. In the lifecycle case the worker reports failure
before the owner-exit/exec handshake can complete. In later share phases a
failed query prevents the sentinel write, causing dependent coherence checks
to fail as well.

**ASSUMED design boundary, unchanged:** a title cannot issue its own ioctl or
mmap through closed dmem0, even using an inherited descriptor. The cross-profile
sharing section requires a peer to use its own selected fd for a foreign token.
GetType/Query/mmap resolve foreign pools globally; map-time grants remain keyed
by PID and image identity, not by the accessing fd's unit. The guest now supplies
its selected unit in every Query, rather than changing kernel policy or any
measured error, lifetime, coherence, grant or cleanup check. Host tests execute
the actual guest helper against the production dispatcher for TITLE/TITLE,
SERVICE/TITLE and TITLE/SERVICE; wrong-container queries still fail. They also
retain closed-dmem0 rejection despite a valid foreign grant and denial after a
same-PID image change. The exec helpers already selected fresh fds; no stale-fd
rerouting fix was needed.

**READ, fork race correction.** A successful `sce_aspace_fork_wait()` can drop
the aspace lock. A GPU submit can re-pin a revoked range before the waiter
reacquires that lock. 477 FIXED, 73, 74/379, blockpool map/unmap, direct Release
and scanout now loop over revoke, check `fork_copies` while locked, and wait
only if closed. After any gate wait they repeat revoke before mutation. Direct
Release repeats the whole object sweep. `orbis_gc_forward_flip` rechecks the
fork gate after every `gcsubmit` sleep and rechecks GPU contention after a fork
gate sleep before setting `gpu_busy`. `sce_fork` retains the second
`sce_fork_memory_busy` check after its own revoke.

Host race tests inject a fork during revoke and a GPU re-pin before the gate
wait returns, requiring revoke/wait/revoke and unchanged fork snapshots. They
cover EINTR/ERESTART without mutation, both direct object types, both blockpool
operations, and production scanout/GC submit. Submit cases cover gpu_busy,
gpu_changing, another contender during the fork wait and interrupted admission.
These host doubles establish source behavior, not retail scheduling facts.

**MEASURED behavior implemented, op-gf6.7.13:** T4 alloc 242/289/344 requires
ENOMEM with the complete Available output untouched when no gap fits. T4 alias
146/148 requires ordinary Release without a live owned overlap to return zero
without GPU revoke, VM removal, allocator or retained-foreign-backing changes.
**ASSUMED:** malformed/out-of-capacity ranges and partial coverage retain their
previous errors; CheckedRelease still requires complete live coverage. T4 alias
24-93 (including 66/80) requires 643 modes 0..4 to succeed without affecting
aliases. Contracts and guest/host checks follow these rules. The S8 oracle now
requires these retail replies exactly; the three corresponding known-divergence
rows and alternate responses have been removed. Retail records are unchanged.


Validation for these fixes: 254 Python unittest cases across the affected and
consumer modules pass with one existing skip (`NPDEPS_BUILD` is unset):

```sh
PYTHONPATH=tests/orbis:tools/contracts python3 -m unittest \
  test_dmem test_dmem_share test_dmem_units test_mmap_bits \
  test_dmem_lifecycle test_dmem_select test_gc_admission test_gc_boot \
  test_gc_exports test_gc_scanout test_scanin test_fork test_fork_guest \
  test_t4_memory test_title test_np_startup test_npdeps_calibration \
  test_preload_param test_dynlib599 test_contracts test_dce_exec test_opgpu_events
```

The modules were run in two batches (169 with the skip, then 85). Header syntax
checks include the modified dmem/VM/fork/blockpool/GC code with FreeBSD headers,
WITNESS and INVARIANTS. Explicit compile/link checks using `build.IMAGE_CFLAGS`
pass for `dmem`, `dmem_share`, `dmem_gpu`, `mmap_bits`, `gc_boot`, `scanin`,
`fork_orbis`, `dmem_native` and `dmem_driver`. Temporary regression controls
restore the old zero-container guest helper, VM revoke/wait, scanout revoke/wait
or GC submit admission; each is rejected by the new host assertions.
`python3 tools/contracts/contracts.py check` and `git diff --check` pass.
No supervisor gate or VM execution was run; no commit, beads mutation,
architecture/ADR edit or retail-kernel read was made.
