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
[chapter 06](../architecture/06-procesy-watki.md) establishes the wrapper
sequence: kqueue, then 557; the handle has the fd in the low 32 bits and
named object ID in the high 32 bits. Deletion is 558 then close; create
failure closes the newly opened kqueue. The equeue type comes from the
referenced orbdata call constants, also described in S03.

**MEASURED console evidence:**
`tests/experiments/s03_equeue_user.expected`, U1, records successful create
and handle `0x403f00000007` (ID `0x403f`, fd 7); U6 records successful
deletion. This proves a working handle instance, not how IDs are allocated.
There is no raw namedobj error/limit experiment in `tests/experiments` at
this revision. `s05_init_values.expected` measures startup sysctls and
other calls, not namedobj. The incremental IDs and unconditional delete
success of the [S05 prototype](s05-init-libkernel.md) were **ASSUMED**.

[S98 section 13](s98-17-eboot-blockers.md#13-część-b-przebieg-5) records
the latest startup failure immediately after 557 returns ENOSYS, in the
libc trap. Its rows 557/558 identify this bead as the next startup blocker;
they do not establish complete console semantics.

## Implemented policy (ASSUMED unless identified above)

* Maximum 1,024 live objects per process, statically constrained to no more
  than `0xffff`; maximum name is 255 bytes plus NUL. Names are copied with
  `copyinstr` before taking the SCE lock.
* IDs use the lowest free positive value, reusing freed IDs. The table is
  sorted by ID, so finding the first gap takes at most 1,024 comparisons;
  the next ID is at most the live count plus one and fits the 16-bit ABI.
  This deterministic policy avoids namespace exhaustion during churn and
  needs no separate allocation bitmap. The choice of lowest free is
  **ASSUMED**, not an attempt to reproduce the console's sample ID. Exec
  starts a new namespace. Reuse means an old ID can refer to a new object
  of the same type after deletion; this ABI provides no generation field
  to distinguish them. Only simultaneously live IDs are guaranteed unique.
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
| No NUL within 256 bytes | `ENAMETOOLONG` (63) | **ASSUMED:** FreeBSD `copyinstr` result and our name bound. |
| 1,024 live entries | `EMFILE` (24) | **ASSUMED:** process-local handle limit, analogous to a full descriptor table. Freed IDs remain reusable. |

There are no measured raw errors to override these choices. Error
precedence is name copy first, then capacity for create; ID lookup
first, then type match for delete. Failed calls consume neither IDs nor
slots. Each creator allocates and initializes one candidate with `M_WAITOK`
outside the shared SCE lock, then checks capacity and inserts under the
lock. A caller that loses the capacity race unlocks and frees its candidate
before returning `EMFILE`. Deletes and dynlib operations can acquire the
lock while allocation sleeps. The 1,024 limit bounds published entries;
each in-flight creator can additionally hold one unpublished candidate.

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
after churn and verifies the older object survives. A forced two-creator
race for the last slot checks that the losing allocation is freed. The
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

Local validation for this change: nine namedobj host tests, ten sysctl
host regression tests, seven runner unit tests, 82 contract unit tests,
contract checking (including generated-file drift), and compilation/linking of the freestanding
guest image. Kernel syntax checks against the local pinned FreeBSD headers
passed for namedobj, dynlib, sysctl, the generated syscall table and the
Orbis sysvec (existing dynlib pointer-sign warnings suppressed). Guest
execution and real libkernel/libc startup were
deliberately not run under the task's no-VM/no-console rules.

## Planned console experiment (not run)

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
they do not assume our 1,024-entry or 255-byte limits.

## Open questions

Raw console results are still needed for invalid IDs/types/names, limits,
duplicate and empty names, accepted type bits, and ID allocation/reuse.
Whether named objects need further interactions beyond this bookkeeping
is unmeasured. General fork and inherited libc state remain op-s98.9;
mutex slow paths remain separate from 557/558. The startup blocker is
addressed at the syscall level; advancement of the real startup trace
requires a later authorized guest run.

## Summary

Namedobj IDs now respect libkernel's 16-bit mutex representation and reuse
the lowest free positive ID. Sleeping allocation is outside the shared
SCE lock, with capacity checked at insertion. Each guest run must report
its complete assertion set. Raw console errors, limits and allocation
policy remain assumptions pending the planned experiment above.
