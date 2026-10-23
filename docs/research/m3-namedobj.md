# M3: named objects (op-gf6.6)

Orbis 557 and 558 now maintain process-local registrations in `sce_proc`,
under its existing `sx` lock. Each registration owns a copied name, an
opaque pointer-sized object value, a type and a positive ID. This is the
bookkeeping needed by libkernel's mutex initialization and equeue paths;
it does not implement mutex locking or `_umtx_op` (454).

## Evidence and ABI choices

The facts remain in orbdata at `contracts/orbdata.lock`
(`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`). References, rather than
copies of its argument/type records:

| Reference at that commit | What it establishes |
|---|---|
| `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1af0]` | Raw create syscall number; contract fact for 557. |
| `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1b10]` | Raw delete syscall number; contract fact for 558. |
| `measured/ps4/libkernel/core.json#functions.3CNY4Z0Luc8` | Create argument forwarding and call-site type constants (`flows`, `call_constants`). |
| `measured/ps4/libkernel/core.json#functions.E7CmfLfeSuQ` | Delete argument forwarding and equeue type constant (`flows`, `call_constants`). |
| `measured/ps4/libkernel/core.json#functions.D0OdFMjp46I` | Equeue wrapper's arguments, widths and syscall reachability. |
| `measured/ps4/libkernel/core.json#functions.cmo1RIYva9o` | Mutex initializer's arguments, widths and reachability of 557. |
| `measured/ps4/libkernel/kernel.json#kernel.stub_calls.functions[function=0x13aa0]` | The mutex initializer reaches the create stub. |

**READ, libkernel 11.00 offsets:** mutex initialization at `0x13af4`
packs the returned ID with `id | 0x1010000`. Destruction at
`0x30d26–0x30d2e` extracts a 16-bit ID and the type from the upper word.
Consequently, IDs must fit in 16 bits: an ID at or above `0x10000` can
alias an older registration and corrupt the packed type. These offsets
establish the representable range, not the kernel's allocation algorithm.
Zero is encodable, but neither this path nor the measured positive equeue
ID establishes that zero is a valid kernel ID. We conservatively reserve
zero and return IDs in `[1, 0xffff]` until a console probe establishes more.

These are OrbAtlas observations of PS4 11.00 library code, not console
measurements of the kernel implementation. In particular, both raw stubs
have unknown `kernel_arity`; register forwarding does not establish an
exact arity or a C typedef. The `proto` declarations in the syscall
contracts are OpenProspero conventions for the observed S03 interface:
create takes a name pointer, an opaque `uintptr_t` value, and an `int` type;
delete takes an `int` ID and an `int` type. Type and ID use the low 32 bits
of their syscall argument slots. Keeping the object value at pointer width
supports both user mutex addresses and descriptor values without reading
either as memory. No Sony code or binaries are included.

The existing READ account in [S03](s03-equeue.md) and
[chapter 06](../architecture/06-processes-threads.md) establishes the wrapper
sequence: kqueue, then 557; the handle has the fd in the low 32 bits and
named object ID in the high 32 bits. Deletion is 558 then close; create
failure closes the newly opened kqueue. The equeue type comes from the
referenced orbdata call constants, also described in S03.

**MEASURED console evidence:**
`tests/experiments/s03_equeue_user.expected`, U1, records successful create
and handle `0x403f00000007` (ID `0x403f`, fd 7); U6 records successful
deletion. This proves a working handle instance, not how IDs are allocated.
At the original M3 revision there was no raw namedobj error/limit
experiment in `tests/experiments`. The supervisor has since run the T2
probe: 4,096 process slots, EAGAIN at capacity, 31 name bytes accepted and
32 rejected with ENAMETOOLONG (see [the T2 note](t2-namedobj-limit.md)).
`s05_init_values.expected` measures startup sysctls and other calls, not
namedobj. The incremental IDs and unconditional delete
success of the [S05 prototype](s05-init-libkernel.md) were **ASSUMED**.

[S98 section 13](s98-17-eboot-blockers.md#13-part-b-run-5) records
the latest startup failure immediately after 557 returns ENOSYS, in the
libc trap. Its rows 557/558 identify this bead as the next startup blocker;
they do not establish complete console semantics.

## Implemented policy (measured bounds; other choices ASSUMED)

* **MEASURED retail PS4 11.00, supervisor T2 probe:** maximum **4,096 live
  objects per process**, returning **EAGAIN (35)** at capacity. The name
  maximum is **31 bytes excluding NUL**: 31 accepted, 32 rejected with
  **ENAMETOOLONG (63)**. Our buffer is 32 bytes including NUL. This supersedes
  the original assumed 1,024 cap and provisional assumed 65,535 cap/EMFILE.
  See [the retail result](t2-namedobj-limit.md). Names are copied with
  `copyinstr` before taking the SCE lock.
* IDs use the lowest free positive value, reusing freed IDs. The table is
  sorted by ID. A dense table appends in constant time; otherwise finding
  the first gap takes at most 4,096 comparisons. The next ID is at most
  the live count plus one and fits the 16-bit ABI.
  This deterministic policy avoids namespace exhaustion during churn and
  needs no separate allocation bitmap. The choice of lowest free is
  **ASSUMED** and differs from the T2 observation: after full cleanup,
  retail phase endpoints progress 0x0fff, 0x2fff, 0x4fff. A slot/generation
  or monotonic component is plausible, but its exact rule remains OPEN.
  We retain our allocator rather than invent a formula from three endpoints.
  Exec starts a new namespace. Reuse means an old ID can refer to a new object
  of the same type after deletion; our allocator provides no generation
  distinction within the returned ID. Only simultaneously live IDs are guaranteed unique.
* Duplicate and empty names are accepted, with independent IDs. Types
  are opaque 32-bit values, compared exactly, with no whitelist or inferred
  interpretation of their bits. An object value of zero or an inaccessible
  pointer is accepted and never dereferenced. These choices need console
  probes, especially for libc naming operations.
* Delete removes only a matching registration. It never closes a file,
  frees user memory or operates on the registered mutex. A wrong type
  leaves the entry and capacity intact. There is no cross-process lookup.

All failures return ordinary FreeBSD errno with the syscall carry flag;
libkernel performs its own conversion to Sony error codes. No output
pointer receives the create result: the positive ID is in the syscall
return register, and successful delete returns zero.

| Condition | Errno | Evidence / rationale |
|---|---|---|
| Unknown ID, including zero, negative or deleted without reuse | `ESRCH` (3) | **ASSUMED, READ-supported:** S03 describes DeleteEqueue translating ESRCH from 558 to its bad-handle error; no raw console result. FreeBSD also uses ESRCH for missing identified objects. |
| Existing ID, different type | `EINVAL` (22) | **ASSUMED:** invalid argument combination; no entry removed. |
| Inaccessible name, including NULL | `EFAULT` (14) | **ASSUMED:** FreeBSD `copyinstr` result. S03's NULL check in the library wrapper returns EINVAL before the raw syscall and does not establish raw 557's result. |
| 32-byte name, excluding NUL (32-byte buffer has no room for its terminator) | `ENAMETOOLONG` (63) | **MEASURED-RETAIL**, supervisor probe: 31 accepted, 32 rejected. |
| 4,096 live entries (or live plus pending reservations) | `EAGAIN` (35) | **MEASURED-RETAIL** cap and live-full errno; applying it to pending reservations is ASSUMED. Freed slots remain reusable. |

The T2 probe measures the name boundary, capacity errno and ID progression;
other raw error policies remain unmeasured. Error precedence is ASSUMED:
name copy first, then capacity for create; ID lookup first, then type match
for delete. Failed calls consume neither IDs nor slots. After name copy, each creator reserves capacity under the shared
SCE lock before allocating one candidate with `M_WAITOK` outside that lock.
Insertion converts the reservation into a live entry under the lock. A
caller finding live plus pending entries at the cap returns `EAGAIN`
without allocating. Deletes and dynlib operations can acquire the lock
while allocation sleeps. At most 4,096 entries, including unpublished
candidates, exist per table: 64 bytes each on amd64, 262,144 bytes total
before allocator rounding/metadata. No eager full-table allocation or
unbounded name storage is added. Full tables and freed capacity keep the
`EAGAIN`/lowest-free reuse policy (the latter remains ASSUMED).

## Lifetime and fork

The table is initialized alongside the existing dynlib/event/sysctl state.
`sce_proc_free` detaches it at exit or replacement exec through the
existing Orbis `sv_onexit` / `sv_onexec_old` hooks. The final
`sce_proc_release` frees every entry and its embedded name before freeing
the process state. Outstanding external references may delay reclamation;
the replacement image cannot see the detached table. A losing lazy-init
allocation also destroys its empty named object table.

The smallest fork policy is **ASSUMED: an empty, independent table in the
child, no inherited registrations or shared ownership**. There is no new
fork syscall or hook in this change: Orbis fork/vfork/rfork remain missing,
and general SCE process-state fork handling belongs to op-s98.9. At the
pinned FreeBSD source, `p_emuldata` is outside `p_startcopy..p_endcopy`
(`sys/sys/proc.h`, `sys/kern/kern_fork.c`); no namedobj state is copied by
the native field-copy operation. Any future SCE fork hook must initialize
the child's table independently rather than shallow-copying the parent
list. This policy does not claim inherited libc mutex IDs will work after
fork; that interaction remains for op-s98.9.

Both syscall slots are registered only in `orbis_sysent`; the module builds
the shared SCE implementation. Native FreeBSD 557/558 retain getfsstat and
fhstatfs. The contracts explicitly record those collisions and overrides.

## Validation

`tests/orbis/test_namedobj.py` compiles the production handlers and the
production `sce_proc_get/hold/release/free` block with host doubles for
kernel primitives, the actual `sce_proc` declaration, and pthread locks.
It covers name ownership, full-width opaque values, wrong types, double
delete, bad names, process isolation, duplicate/empty names, all observed
type constants, lowest-free ID reuse, cleanup after detach and the final
reference, and concurrent create/delete/capacity races. It runs 65,537
create/delete cycles with an older same-type object kept live, verifies
16-bit mutex packing and stored values, then deletes through the packed ID
after churn and verifies the older object survives. A paused allocation
reserves the last slot while other creates return `EAGAIN` without allocating;
a delete proceeds, and the paused creator safely reuses the freed ID. The
copyinstr and allocation doubles assert that user access and `M_WAITOK`
allocation happen without the SCE lock.

`tests/orbis/images/namedobj.c` is a freestanding guest image covering the
round-trip and error cases, maximum terminated/unterminated names, unique
IDs through the capacity limit, recovery and lowest-free reuse, and an
equeue-like kqueue + 557 / 558 + close sequence. It verifies the fd still works after
558 and is invalid after close, plus the wrapper's create-failure cleanup
sequence. It also performs 65,537 creates/deletes using the mutex packing
convention with a same-type guard kept live, then checks that packed delete
after churn removes the new object and preserves the guard. It leaves a
full table for exit cleanup. The build stages this image, and the runner
executes it twice. Each run requires all 16 expected `ok` markers in its
own output, zero status, and no `FAIL`; markers from the earlier run cannot
complete a truncated later run. Host regressions check missing/duplicate
markers, echoed commands, status failures and agreement with guest labels.
The two live syscall contracts point to literal check-name anchors there.

Original M3 validation (historical): nine namedobj host tests, ten sysctl
host regression tests, seven runner unit tests, 82 contract unit tests,
contract checking (including generated-file drift), and compilation/linking of the freestanding
guest image. Kernel syntax checks against the local pinned FreeBSD headers
passed for namedobj, dynlib, sysctl, the generated syscall table and the
Orbis sysvec (existing dynlib pointer-sign warnings suppressed). Guest
execution and real libkernel/libc startup were
deliberately not run under the task's no-VM/no-console rules.

## Original broader console experiment plan (T2 bounds now measured)

Follow the `tests/experiments/s03_equeue_user.c` / `s05_init_values.c`
style in a future `m3_namedobj.c` payload: raw 557/558 calls with separate
return-value and carry reporting via `ps4abi_record("namedobj", ...)`.
Record firmware, process context, case ID, arguments, returned ID/errno
and cleanup result. Keep its `.expected` observations unpopulated until an
authorized 11.00 console run; do not turn current assumptions into expected
console results. Use only registrations owned by this experiment.

| Case | Probe and observation |
|---|---|
| N1: missing ID | Call 558 with 0, -1, `0x10000`, and an ID just deleted by this payload before any reuse. Record raw errno, including whether zero is rejected. |
| N2: type mismatch | Create a type `0x101` entry; delete it as `0x107`, then as `0x101`. Record both results to establish errno and whether mismatch preserves the entry. Repeat with observed types `0x102–0x104` and opaque type bits. |
| N3: bad/long names | Raw 557 with NULL, address 1 and an inaccessible page; separately probe terminated lengths 0, 254, 255, 256, 257, then larger bounded lengths to locate the actual limit. Put an unterminated name immediately before an inaccessible page to distinguish name-length rejection from a read fault. Record errno without wrapper conversion. |
| N4: duplicates | Create equal names with distinct opaque values, first at equal types and then different types; also try two empty names. Record IDs/errors and delete each successful registration independently. |
| N5: live limit | Keep unique-name registrations live until failure or a hard cap of 65,536 attempts. Record the last success, first failure/errno, and live count; free one owned entry and retry to check capacity recovery. Repeat a bad-name call while full to measure error precedence. Existing runtime registrations may reduce available capacity; reaching the probe cap establishes only a lower bound. |
| N6: allocation/reuse | Log an initial ID sequence, free selected holes in reverse order and recreate to distinguish lowest-free, FIFO and monotonic allocation. Keep a same-type guard live through 65,537 create/delete cycles, checking ID width, mutex packing, reuse and successful guard deletion afterward; record boundary iterations and the first anomaly. Repeat in a fresh process to distinguish process-local sequencing from global state. |

Keep a bounded ledger of every successful raw create and its type, clean
up all remaining entries on each case's exit, and stop on the first
unexpected failure during churn. These probes measure kernel behaviour;
the T2 probe has now measured the 4,096-slot and 31-byte limits, while
other cases in this original broader plan remain open. The concrete T2 limit probe is
`tests/experiments/t2_namedobj_limit.c`; it uses a 70,000-create safety cap
per phase and is described in [the T2 note](t2-namedobj-limit.md).

## Open questions

Further raw console results are needed for invalid IDs/type mismatches,
duplicate and empty names, accepted type bits, and the exact ID allocation,
generation and wrap rule. The T2 name boundary and live cap/error are measured.
Whether named objects need further interactions beyond this bookkeeping
is unmeasured. General fork and inherited libc state remain op-s98.9;
mutex slow paths remain separate from 557/558. The startup blocker is
addressed at the syscall level; advancement of the real startup trace
requires a later authorized guest run.

## Summary

Namedobj IDs now respect libkernel's 16-bit mutex representation and reuse
the lowest free positive ID. Sleeping allocation is outside the shared
SCE lock, with capacity reserved before allocation. Each guest run must report
its complete assertion set. T2 applies the measured 4,096 live cap, EAGAIN
and 31-byte name boundary, with capacity reserved before allocation; current
host and guest validation is recorded in [the T2 note](t2-namedobj-limit.md).
Our exact ID allocation and remaining error policies stay ASSUMED.
