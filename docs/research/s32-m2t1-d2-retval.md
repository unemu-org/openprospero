# S32 M2t-1 D2: secondary syscall result audit

2026-11-05. READ of this branch's Orbis/SCE implementation and FreeBSD
`03d26200a59`, with host-only authored tests and replay. No VM, kernel build,
retail kernel, firmware binary or disassembly was used. FreeBSD paths below
are relative to the separate `freebsd-src` checkout; repository paths start
with `kernel/` or `tests/`.

## Writers and their scope

The Orbis syscall provider has exactly these second-result writers in the
current OPENPROSPERO amd64 configuration. Names are the actual probe names,
including `compat10.pipe` rather than the implementation name `freebsd10_pipe`.

| Orbis syscall | Second result | Source of the write and dispatch |
|---|---|---|
| 2 `orbis_fork` | Parent flag 0 | `kernel/sys/compat/sce/sce_fork.c:297`; adapter at `:303`; `kernel/sys/compat/orbis/orbis_sysent.c:72` |
| 66 `orbis_vfork` | Parent flag 0 | `kernel/sys/compat/sce/sce_fork.c:297`; adapter at `:310`; `kernel/sys/compat/orbis/orbis_sysent.c:136` |
| 251 `orbis_rfork` | Parent flag 0 | `kernel/sys/compat/sce/sce_fork.c:297`; adapter at `:317`; `kernel/sys/compat/orbis/orbis_sysent.c:321` |
| 42 `compat10.pipe` | Write descriptor | FreeBSD `sys/kern/sys_pipe.c:543`; `kernel/sys/compat/orbis/orbis_sysent.c:112` |
| 459 `kmq_timedreceive` | Explicit zero on successful receive | FreeBSD `sys/kern/uipc_mqueue.c:1905`; forwarding handlers at `:2280` and `:2299`; `kernel/sys/compat/orbis/orbis_sysent.c:529` |

The FreeBSD amd64 catalogue is slightly larger:

| FreeBSD syscall/handler | Second result | Source |
|---|---|---|
| 2 `fork` | Parent flag 0 | `sys/kern/kern_fork.c:118` |
| 66 `vfork` | Parent flag 0 | `sys/kern/kern_fork.c:168` |
| 251 `rfork` | Parent flag 0 | `sys/kern/kern_fork.c:199` |
| 518 `pdfork` | Parent flag 0 | `sys/kern/kern_fork.c:149` |
| 600 `pdrfork` | Parent flag 0 | `sys/kern/kern_fork.c:248` |
| 42 `compat10.pipe` | Write descriptor, with `COMPAT_FREEBSD10` | `sys/kern/sys_pipe.c:530`, `:543` |
| 459 `kmq_timedreceive` | Explicit zero on successful receive | `sys/kern/uipc_mqueue.c:1905`, `:2280`, `:2299` |
| `owait` (compatibility handler) | Wait status, with `COMPAT_43` | `sys/kern/kern_exit.c:880`, `:891`; ordinary `wait4` at `:900` does not write it |
| 20 `getpid` | Parent PID, only with `COMPAT_43` **and** `SV_AOUT` | `sys/kern/kern_prot.c:134`, `:136` |
| 24 `getuid` | Effective UID, with `COMPAT_43` | `sys/kern/kern_prot.c:266`, `:267` |
| 47 `getgid` | Effective GID, with `COMPAT_43` | `sys/kern/kern_prot.c:297`, `:298` |

Fork children receive flag 1 directly in the trapframe, not through an ordinary
second `td_retval[1]` assignment: FreeBSD
`sys/amd64/amd64/vm_machdep.c:314`, `:320`. This hook is inherited by the Orbis
sysentvec (`kernel/sys/compat/orbis/orbis_sysvec.c:280`). It does not create an
ordinary child `syscall:::return` event in `subr_syscall.c`.

OPENPROSPERO includes amd64 GENERIC (`kernel/conf/OPENPROSPERO:12`), which enables
`COMPAT_FREEBSD10` (FreeBSD `sys/amd64/conf/GENERIC:69`) and does not enable
`COMPAT_43`. None of the repository configuration additions enable it either.
The ELF64 vector also lacks `SV_AOUT` (FreeBSD
`sys/amd64/amd64/elf_machdep.c:81`). Thus `getpid`, `getuid` and `getgid` preserve
caller RDX in this oracle. Revisit the writer set if this configuration changes.

An audit of all `td_retval` references in `kernel/sys/compat/{orbis,sce}` and
FreeBSD `sys/{kern,amd64}` found no other direct second-result writers for
ordinary Orbis syscall dispatch. In particular, SCE's only second-result
handler write is the shared fork implementation. Calls with two memory outputs
are not automatically two-register result calls: `dynlib_get_proc_param`
copies its outputs at `kernel/sys/compat/sce/sce_dynlib_sys.c:911` and `:913`;
`dynlib_get_info` fills its output buffer starting at `:745`.

Other references do not add syscall writers: XI's fetch initializes the slot
from RDX (`kernel/sys/compat/sce/sce_xi.c:1016`); FreeBSD argument fetch does the
same (`sys/amd64/amd64/trap.c:1146`, `:1180`). Ptrace changes another thread's
saved result (`sys/kern/sys_process.c:1463`); its injected syscall executor saves,
zeros and restores context (`sys/kern/kern_sig.c:2750`, `:2753`, `:2769`). The
ia32/Linux32 fetches belong to other personalities.

## Exact comparison rule

`preserved-caller-rdx` compares `retval[1]` across runs only for the five Orbis
writer names above. All their traced secondary results remain comparable,
including errors that might occur after a write. Every other call must preserve
the raw RDX from its own entry, regardless of errno or primary result. This
same-run invariant is checked before pid/tid normalization, independently on
both runs, so identical corruption on both native runs also fails calibration.
Arguments, `retval[0]`, errno, stdout and status keep their existing comparisons.

The DTrace entry record now appends an eighth field: raw entry RDX from
`curthread->td_uretoff.tdu_retval[1]`. This uses the same CTF member as the existing
return probe. Both native and XI fetch populate it before `syscall:::entry`:
FreeBSD `sys/kern/subr_syscall.c:80`, `:160`, and the fetch sites above.
`syscall:::return` runs before the architecture return-register setter
(`subr_syscall.c:186`, `:211`); on errors, the logged secondary slot must not be
confused with a new user-register result. The architecture setter leaves RDX
alone on errors (`sys/amd64/amd64/vm_machdep.c:563`).

Raw entry RDX is same-run evidence, not a seventh syscall argument and not a
cross-run equality input. Terminal translated child `thr_exit` returns still
receive the preservation check before their documented stream removal. Original
events remain intact; diagnostics keep translated stops separate from native
calibration failures and keep register values private.

## Legacy replay limits and second-pass outcome

The exclusion rule described below is historical. The
[D3 second pass](s32-m2t1-d3-calibration.md#second-pass-global-tids-and-complete-preservationconsumer-evidence)
now makes every unavailable entry-RDX preservation check a named failure that
prevents PASS; it also extends thread-origin, exit-state and consumer evidence.

The old entry format contains the name and six decoded arguments. The provider
zeros unused arguments (FreeBSD `sys/cddl/dev/systrace/systrace.c:198`) and converts
through generated typed argument structures (`:209`). Therefore old `arg2` is
usable only for calls with at least three arguments **and** a lossless 64-bit
third type. An `int` third argument loses upper RDX bits. The replay helper derives
lossless coverage from `kernel/sys/compat/orbis/orbis_systrace_args.c`; unknown
names/types are uncovered, never assumed to be raw registers.

For each uncovered legacy return, `legacy-entry-rdx-unavailable` explicitly
excludes secondary equality and reports the syscall name and invocation count
per run. This is a trace-evidence limitation, not a claim that preservation was
verified. New captures provide the raw field for every entry, including short
and narrow-argument calls; no live DTrace capture was attempted in this task.

Replay of the private V2 `xlate-checks.log` parsed both complete image sessions
without errors. Both native pairs now first differ at **T0 record 1065**, the
successful return of **`orbis_evf_create` (538), `retval[0]`**. The native streams
have 1407 records for `xlate_lk_empty` and 1417 for `xlate_lk_thr`. Each native run
has 330 legacy returns with lossless entry-RDX evidence; no preservation failure
was found among those. Earlier secondary-only differences at records 103 and
191 no longer block calibration under the named legacy exclusion rule.

Both translated runs independently retain **LIFT, status 70, EXIT UNKNOWN_INSN,
one LIFT report**. The translated differential remains unevaluated because native
calibration fails on the primary result. No new normalization of that result was
introduced. No trace register values, addresses, instruction bytes or timings
are reproduced here.

## Second-pass host validation

From `tests/orbis`, `python3 -m unittest test_xlate_trace test_run` passed all
154 tests with Python 3.14.7 selected on PATH. The system Python 3.9 cannot
import the runner's required `tomllib`. The entry-probe format check also passed
separately after its raw-field assertions were added. `git diff --check` passed.
Beads inspection could not open the shared database lock in the sandbox
(`bd show op-xe1.26.5`: `openat LOCK: operation not permitted`); issue state was
not changed. All implementation and audit changes remain uncommitted.

## Third pass: object-ID allocator audit

2026-11-05. READ of every `td_retval` assignment, copyout and ID/handle
allocator in `kernel/sys/compat/sce`, plus the active Orbis dispatch table
and the FreeBSD implementations to which it forwards. This extends the
section 6.4 comparison rule in the private slice design: a source-proven
shared allocator needs an exact renaming, while per-image numbers stay exact.
No architecture/ADR file was changed. No allocator in this SCE audit returns
a kernel pointer as an object ID; the varying IDs below come from shared
counters or shared slots.

### SCE object handles and selectors

Paths in this table are relative to `kernel/sys/compat/sce/`. A pointer
argument being printed is **not** evidence of the value written through it:
the entry/return probes record six argument values and two result registers,
without dereferencing output pointers (`tests/orbis/xlate_trace.py`, `DTRACE`
and `DTRACE_SONY`). The visibility column is essential to interpreting this
inventory, including the pointer-output APIs outside the visible-ID subset.

| Orbis syscall | Output and allocator source | Scope / comparison | Trace visibility |
|---|---|---|---|
| 538 `orbis_evf_create` | `sce_evf.c:433`; publish assigns `next_id++` at `:424`, returns it at `:429` | **Jail-tree shared**, domain selected at `:134-144`, OSD installed at `:177`; rename | `retval[0]` |
| 540 `orbis_evf_open` | `sce_evf.c:515`, publication at `:544` through the same `:424-429` helper | **Jail-tree shared**; every open creates a distinct handle, including boot objects; rename | `retval[0]` |
| 549 `orbis_osem_create` | `sce_sema.c:392`; publish assigns `next_id++` at `:384`, returns it at `:388` | **Jail-tree shared**, domain at `:96-137`; rename | `retval[0]` |
| 551 `orbis_osem_open` | `sce_sema.c:451`, publication at `:483` through the same helper | **Jail-tree shared**; every successful open gets a new handle; rename | `retval[0]` |
| 557 `orbis_namedobj_create` | `sce_namedobj.c:64`, lowest free positive ID at `:83-100`; table initialized by `sce_dynlib.c:224` | **Per image**, deterministic for the same allocation/delete order; compare exactly | `retval[0]` |
| 568 `orbis_budget_create` | Jail-tree domain at `sce_budget.c:137-179`; first free created slot at `:513-524`, result at `:534` | **Jail-tree shared**, IDs 4..19; rename. Slots can be reused after deletion and final reference drop (`:80-102`, `:543-573`) | `retval[0]` |
| 609 `orbis_budget_getid` | `sce_budget.c:325-347`, returns current membership's ID at `:345` | Defaults 0..3 (`:156`) are fixed and stay exact; a created budget uses its existing canonical ID, never creates one | `retval[0]` |
| 54 `orbis_ioctl`, `SCE_HID_REGISTER` | Dispatch `sce_dmem.c:459-486`; module-global registration counter `sce_hid.c:53`, allocation/result `:827-842`, seed `:1060` | **Module-global**, monotonic registration IDs; rename only this command's successful result | `retval[0]`; later handles inside ioctl request memory are **unrecorded** |
| 594 `dynlib_load_prx` | `sce_dynlib_sys.c:561`, output at `:615`; address-space counters initialized in `sce_dynlib.c:176-177`, handles/TLS indices assigned at `:1094-1102` | **Per address space**, deterministic load order; executable/libkernel have reserved handles; compare exactly | `*handle` **unrecorded**; later direct handle arguments are recorded and stay exact |
| 592 `dynlib_get_list`, 659 `dynlib_get_list2` | `sce_dynlib_sys.c:701-709`, wrappers at `:714`, `:720` | Return existing per-image module handles, **exact**, no allocation | Output array **unrecorded** |
| 608 `dynlib_get_info_ex` | `sce_dynlib_sys.c:803-804`, copyout at `:822` | Existing module handle and TLS index are **per address space**, exact | Output structure **unrecorded** |
| 586 `orbis_dmem_container` | `sce_dmem.c:1227`; fixed service/title profiles at `:55-62` | Fixed profile unit, **deterministic**, not an object allocation; exact | `retval[0]` |
| 622 `orbis_ipmimgr_call`, ops 0/2/4 | Jail-tree domain/counter `sce_ipmi.c:199-218`; server/client/session `kid = next_kid++` at `:834`; output through `result` at `:840`; register result remains zero at `:2377` | **Jail-tree shared** KIDs, never pointer-derived. A creation-to-use bijection requires the actual copyout value | `*result` **unrecorded**; subsequent KID is a recorded direct argument |
| 622, op 0x241 | `sce_ipmi.c:1586`, asynchronous request context counter; copyout through nested `a.context` at `:1617` | **Jail-tree shared** context IDs, separate namespace from KIDs | Nested output and later context inputs **unrecorded** |
| 622, op 0x201 | `sce_ipmi.c:1089`, `:1141-1158` | Copies existing client/session KIDs into control messages; no new identity | Output control block **unrecorded** |

EVF handle consumers are 539 delete, 541 close, 542 wait, 543 trywait, 544
set, 545 clear and 546 cancel, all with the handle in argument 0:
`sce_evf.c:645-672`, `:824-835`. OSEM consumers are 550 delete, 552 close,
553 wait, 554 trywait, 555 post and 556 cancel, also argument 0:
`sce_sema.c:550-575`, `:690-701`. Both allocators reject counter exhaustion
instead of wrapping (`sce_evf.c:406`, `sce_sema.c:367`); delete/close never
make an old number available for another creation.

D3 inventory clarification: allocated OSEM IDs are restricted to positive
`int` values (`sce_sema.c:116,367,384,429,481`). A 550 delete argument outside
that range, within its declared `uint32_t`, cannot identify an allocated object;
it stays exact and must return `ESRCH` (`:221-230,515-518,550-552`). This does
not waive missing creation evidence for an ID inside the allocated range.
See [D3 calibration](s32-m2t1-d3-calibration.md) for the V3 stop and the
separate return-time thread-output capture limitation.

Budget consumers are 569 delete, 570 get, 571 set and 650
get_ptype_of_budget, with argument 0 holding the ID (`sce_budget.c:350`,
`:389`, `:434`, `:543`). Default budget IDs remain exact. The negative
policy selectors of 570 also remain exact, including the intentionally
absent -1 (`:366-371`); they are not allocated IDs. A successful delete
allows a later creation to reuse that budget number; its first canonical
name is retained, so the two runs must have exactly the same reuse/alias
pattern. A duplicate creation without a successful delete fails.

IPMI's direct KID is argument 1. The supported consumers are enumerated by
`sce_ipmi.c:2215-2223`; diagnostic op 0x10 has an event identifier instead
(`:2157-2189`), and create ops 0/2/4 do not look up the input KID
(`:2248-2251`). None of those fields is blindly treated as an object handle.
HID registration consumers include unregister, controller-info, raw-read,
connect/disconnect-handle and set-handle-state (`sce_hid.c:639-642`, `:770-791`,
`:846-866`); their IDs live in pointed-to requests. Fixed device keys and
port codes are not allocated handles. The internal HID pad-client counter
(`sce_hid.c:251`, used by `sce_mbus.c:157`) is not returned as an Orbis
syscall handle and is not renamed.

454 `orbis_umtx_op` creates no user-visible kernel ID: it operates on the
original user mutex/condition/rwlock/semaphore address and delegates to native
umtx queues (`sce_umtx.c:181-282`). Named-object registration of a mutex
pointer still returns the deterministic 557 ID, not a kernel mutex pointer.
593 `dynlib_get_info` returns metadata without a handle field
(`sce_dynlib_sys.c:745-775`); 660 `dynlib_get_info2` has no successful output
(`:874-886`). Registry policy IDs, clock IDs, auth IDs and event filter
identifiers are selectors/metadata, not newly allocated object handles.

### File descriptors and inherited FreeBSD ID APIs

File descriptors are **per process**, selected from the lowest available
slot (`sys/kern/kern_descrip.c:2157-2193`, `:2355`). They stay exact, including
the inherited table and descriptor reuse. No blanket renaming by syscall
name or by equal integer values is allowed. The SCE descriptor producers are:

| Orbis syscall | Source / result |
|---|---|
| 113 `orbis_socketex` | `kernel/sys/compat/sce/sce_net.c:58`; native socket fd in `retval[0]` (the netif special case forwards at `sce_netif.c:361`) |
| 141 `orbis_kqueueex` | `kernel/sys/compat/sce/sce_net.c:109`; native kqueue fd in `retval[0]` |
| 482 `orbis_shm_open` | `kernel/sys/compat/sce/sce_shm.c:39`; FreeBSD `sys/kern/uipc_shm.c:1376`, `:1394`; fd in `retval[0]` |
| 603 `orbis_rdup` | `kernel/sys/compat/sce/sce_rdup.c:63-69`; allocates in the **caller's** fd table, `retval[0]` |
| 653 `orbis_blockpool_open` | `kernel/sys/compat/sce/sce_blockpool.c:218-225`; `finstall`, `retval[0]` |

For completeness, the active Orbis table also dispatches these native handle
producers (the following paths are in the separate FreeBSD checkout):

| Orbis syscall(s) | Allocation/result source | Scope and visibility |
|---|---|---|
| 5 `open`, 499 `openat` | `sys/kern/vfs_syscalls.c:1138`, `:1154`, result `:1341` | Per-process fd, **exact**, `retval[0]` |
| 30 `accept`, 97 `socket` | `sys/kern/uipc_syscalls.c:375`, `:179` | Per-process fd, **exact**, `retval[0]` |
| 41 `dup`, 90 `dup2`, 92 `fcntl` descriptor-duplication commands | `sys/kern/kern_descrip.c:375-395`, `:409`, result `:1161` | Per-process fd, **exact**, `retval[0]`; `dup2` has an explicit target |
| 42 `compat10.pipe` | `sys/kern/sys_pipe.c:542-543` | Per-process fds, **exact**, both result registers |
| 135 `socketpair` | `sys/kern/uipc_syscalls.c:644-652` | Per-process fds, **exact**; pointed-to pair **unrecorded** |
| 362 `kqueue` | `sys/kern/kern_event.c:1207`, result `:1290` | Per-process fd, **exact**, `retval[0]` |
| 404 `ksem_init`, 405 `ksem_open` | `sys/kern/uipc_sem.c:484-496`, wrappers `:621`, `:638`; semid copyout is the fd (`:433-458`) | Per-process fd-backed semid, **exact**; pointed-to ID **unrecorded**, later scalar semids recorded |
| 457 `kmq_open` | `sys/kern/uipc_mqueue.c:2111`, `:2120` | Per-process fd, **exact**, `retval[0]` |
| 27 `recvmsg`, for SCM_RIGHTS | `sys/kern/uipc_usrreq.c:3548-3580` | Installs per-process fds, **exact**; ancillary output **unrecorded**; register result is a byte count |
| 484 `cpuset` | `sys/kern/kern_cpuset.c:366`, output `:1859` | **Global** `alloc_unr` ID, pointed-to value **unrecorded** |
| 486 `cpuset_getid` | `sys/kern/kern_cpuset.c:1959-1962` | Existing global cpuset ID; pointed-to value **unrecorded** |
| 2 `orbis_fork`, 66 `orbis_vfork`, 251 `orbis_rfork` | `kernel/sys/compat/sce/sce_fork.c:296`, adapters `:303`, `:310`, `:317` | **Global** child PID, `retval[0]`; process identity, not an EVF/OSEM namespace |
| 455 `orbis_thr_new`, 432 `thr_self` | `kernel/sys/compat/sce/sce_thread.c:362-365`; FreeBSD `sys/kern/kern_thr.c:165-168`, `:315-323` | **Global** TID, pointed-to values **unrecorded**; existing thread identities are observed in trace headers |

Current-process PID and observed thread identity normalization remains the
existing `P`/`T0...` rule; it is not a license to rename arbitrary child PIDs
or cpusets whose creation has not been established. No such new normalization
was added. FD, named-object and fixed-container result integers and direct
named-object/dynlib handle inputs are protected against accidental collisions
with the generic PID/TID normalizer.

488 `orbis_cpuset_setaffinity` can also lazily create a child cpuset through
native `sys_cpuset`; its ID is copied into internal scratch memory, not
returned to the caller (`kernel/sys/compat/sce/sce_cpuset.c:47-52`). It does
not introduce a visible handle creation in this trace.

The device audit also found 54 `orbis_ioctl` outputs that are not visible as
IDs in this trace: LVD attach obtains a global native md unit with
`MD_AUTOUNIT` (`kernel/sys/compat/sce/sce_lvd.c:696-713`); direct-memory
allocation returns an offset token through the ioctl buffer
(`sce_dmem.c:420-434`) whose placement excludes reservations in the same jail
(`:304-328`); blockpool expansion returns that allocator's offset
(`sce_blockpool.c:94-100`). These are shared allocation results, not
pointer-derived IDs. Their output buffers are unrecorded and receive no
inferred renaming. VM mapping results are addresses and retain their existing
placement and equality checks.

### Exact renaming and replay stop

The new normalization walks each run in timestamp order across all its
threads. Every successful recorded creation assigns one name in its allocator
namespace; later scalar uses must resolve to that name. Maps persist through
close/delete. A non-bijective creation, unknown/use-before-create ID, invalid
allocated range or unsupported hidden handle input fails independently on
both runs, even if both have identical bad evidence. Unrelated equal integers,
flags, errno, failed-creation results and caller RDX are not renamed. The
original events remain intact. Canonical per-thread streams must compare in
full; public diagnostics contain no private values.

Private V2 replay now passes the EVF return at T0 record 1065 in both images.
The **first remaining differing record is 1070, entry to 622
`orbis_ipmimgr_call`, argument index 1 (KID), op 0x400**. The preceding
op-2 creation at records 1068/1069 succeeds. Source proves its KID is
run-dependent (`sce_ipmi.c:834`), but V2 records only the result pointer, not
the ID copied through it at `:840`. Thus the precise connection between that
creation and record 1070 cannot be established from the capture. Mapping the
first used KID to an anonymous preceding create would accept an arbitrary
uncreated handle. The oracle explicitly fails this missing creation evidence,
and still compares the raw KID; it never ignores it or binds it on first use.

This is an evidence stop, **not an unexplained allocator difference**. A
future trace must record the successful 622 op-0/2/4 copyout values before a
bijective IPMI renaming can be implemented and verified. HID consumers and
other hidden outputs need equivalent evidence if reached. No capture format
was changed speculatively, and no later calibration difference was normalized.

| Image | Native equal T0 prefix / native total | First remaining difference | Native calibration | Translated evidence |
|---|---|---|---|---|
| `xlate_lk_empty` | 1070 / 1407 | Record 1070, 622 entry, KID argument | FAIL, creation output missing | LIFT, status 70, EXIT UNKNOWN_INSN, one LIFT |
| `xlate_lk_thr` | 1070 / 1417 | Record 1070, 622 entry, KID argument | FAIL, creation output missing | LIFT, status 70, EXIT UNKNOWN_INSN, one LIFT |

Both sessions parse without errors. Both native runs still have 330 checked
legacy RDX preservations with no violations. The translated differential
remains unevaluated; its uncalibrated T0 prefix is 680 records in both images,
with no main marker. The full-stream validation also flags OSEM
use-before-create evidence at record 1202 (`orbis_osem_delete`, 550), in each
native run; it is not waived merely because both runs do it. No captured ID,
pointer, instruction, stdout byte or timing was added to this note or tests.

### Third-pass host validation

Authored tests cover every visible creator/consumer family, cross-thread
maps, separate namespaces with overlapping raw IDs, inconsistent later uses,
unknown/use-before-create IDs, failed creates, duplicate allocations after
delete, the budget slot-reuse rule, exact fixed budget IDs/selectors, HID
duplicate IDs, missing IPMI/HID evidence, PID collisions and preservation of
the raw RDX checks. The private capture remains outside the repository.

From `tests/orbis`, `python3 -m unittest test_xlate_trace test_run` passed
all **164 tests** on the final code, with Python 3.14.7 selected explicitly
on PATH. The system Python 3.9 attempt could not import `tomllib`; the
supported interpreter resolved that environment failure. Existing
`dynlib_oracle.py` unclosed-file ResourceWarnings were non-fatal.
`git diff --check` passed. Beads `prime`, `search m2t` and
`show op-xe1.26.5` could not acquire the shared Dolt database lock in this
sandbox (`openat LOCK: operation not permitted`); issue state is unchanged.
No commit, VM run or kernel build was performed.

## Fourth pass: pointer-output ID evidence

2026-11-05. Host-only change to the Sony legs' DTrace program and oracle.
The earlier inventory's **unrecorded** labels describe V2; the following
outputs now have dedicated successful-return reads. No capture was replayed
or collected in this pass. All added test values are authored integers.

### Source and field sizes

Argument indices below are zero-based. SCE paths are relative to
`kernel/sys/compat/sce/`; FreeBSD paths are relative to the separate source
checkout used in the preceding audit. Each payload `copyin` reads exactly
one ID field, never the surrounding structure, message payload or register
stream. Nested pointer members, array counts and ancillary headers are read
separately as routing metadata, only on successful return.

| Syscall / subcommand | Recorded destination and ID size | Source |
|---|---|---|
| 622 op 0: server; op 2: client; op 4: session KID | Argument 2 (`result`) **+0**, **4 bytes** for all three | Type selection `sce_ipmi.c:765`; shared counter `:834`; `ipmi_out(&v->kid, result, 4)` at `:840`; dispatch `:2248-2250`; successful register result zero `:2377` |
| 622 op 0x241: new async context | Pointer at argument 3 +32, destination +0, 4 bytes | `sce_ipmi.h:27-50`; allocation `sce_ipmi.c:1586`; copyout `:1617` |
| 622 op 0x201: existing control KID | Pointer at argument 3 +16, destination +12, 4 bytes | Receive block `sce_ipmi.h:12`; control layout `sce_ipmi_layout.h:175-178`; selection/copyout `sce_ipmi.c:1141-1158`; no-connection/wake sentinel is UINT32_MAX |
| 594 `dynlib_load_prx` | Argument 2 +0, 4 bytes | `sce_dynlib_sys.c:615` |
| 592/659 `dynlib_get_list`/`dynlib_get_list2` | Argument 0 +4*i, 4 bytes each; 8-byte count through argument 2 | `sce_dynlib_sys.c:701-709` |
| 608 `dynlib_get_info_ex` | Argument 2 +0x108 handle and +0x10c TLS index, 4 bytes each | `sce_dynlib.h:97-98`; `sce_dynlib_sys.c:803-804,822` |
| 135 `socketpair` | Argument 3 +0/+4, 4-byte descriptors | FreeBSD `sys/kern/uipc_syscalls.c:644-652` |
| 404/405 `ksem_init`/`ksem_open` | Argument 0 +0, **8-byte semid_t**, even though its value is an fd | FreeBSD `sys/sys/_semaphore.h:31`; `sys/kern/uipc_sem.c:433-458` |
| 484 `cpuset`, 486 `cpuset_getid` | Argument 0/3 +0 respectively, 4 bytes | FreeBSD `sys/kern/kern_cpuset.c:1859,1959-1962` |
| 432 `thr_self` | Argument 0 +0, 8-byte long | FreeBSD `sys/kern/kern_thr.c:85-97,315-323` |
| 455 `orbis_thr_new` | Pointers at argument 0 +48/+56, 8-byte long at each destination; null destinations explicitly absent | FreeBSD `sys/sys/thr.h:48-62`; `sce_thread.c:270-273` |
| 27 `recvmsg`, SCM_RIGHTS only | Each ancillary descriptor, 4 bytes; no message data or unrelated ancillary payload | FreeBSD `sys/sys/socket.h:442-450,494-498,561-587`; fd installation `sys/kern/uipc_usrreq.c:3548-3580` |
| 54 `orbis_ioctl`, LVD attach 0xc0286d00 | Argument 2 +4, 4-byte unit | `sce_lvd.h:7-22`; `sce_lvd.c:696-713` |
| 54, dmem allocate 0xc0288001/0xc0288010/0xc0288011 | Argument 2 +0, 8-byte offset token, kept exact | `sce_dmem.h:9-12`; `sce_dmem.c:432-434` |

HID registration's ID already leaves through the result register; its pointed-to
request does not receive that ID (`sce_hid.c:827-842`). HID consumer request
memory remains outside this output-only addition, and the existing explicit
missing-input failure remains. No ID output was invented for metadata-only
593, unsupported 660, pointer-based umtx objects, internal 488 scratch output,
or the internal HID pad-client counter.

### Record contract and comparison

The record format is:

```text
PID TID TIMESTAMP idout SYSCALL FIELD SLOT VALUE
```

`VALUE` is hexadecimal in DTrace output. The parser also accepts synthetic
decimal integers. On Sony exec, `SYSCALL=- FIELD=version SLOT=0 VALUE=1`
announces required output coverage. Each selected successful return is followed
on the same thread by `begin 0 0`, its ID fields, and `end 0 0`. A syscall error
emits no packet and performs no output read. Fixed scalar fields use slot 0;
arrays use zero-based slots. Nullable thread destinations use slot -1/value 0
to mean absent, without dereferencing null. Short thread parameter blocks do
not cause reads past their supplied extent; a partially supplied pointer emits
an explicit overflow failure. Lists and SCM_RIGHTS packets include
a `count` field. Counts, slots and framing are tagged comparison metadata,
never subjected to PID/TID substitution.

The program saves syscall argument pointers in thread-local state at entry;
all output reads and nested pointer resolution happen on successful return.
It clears that state on every return, including errors. Extra entry/return
probes attach only to 27, 54, 135, 404, 405, 432, 455, 484, 486, 592, 594,
608, 622 and 659. Ioctl/IPMI selectors restrict output reads further. Module
lists have a 64-ID ceiling; ancillary walking has a 64-step ceiling (a step
consumes a header or a descriptor). An `overflow` field explicitly fails the
oracle if a ceiling or malformed extent prevents complete evidence. There is
no successful silent truncation. DTrace faults/drops remain harness failures.

Packets must match a successful entry/return pair on their own thread. Missing,
duplicate, unexpected, out-of-range or misplaced fields fail independently in
each run. The version marker requires packets even for exact-ID calls; legacy
V2 remains parseable but cannot establish an IPMI creation without its actual
KID output. Equality of two incomplete native traces cannot waive that failure.

An observed KID creation assigns an `ipmi#N` name shared across the run's
threads; direct KID consumers and recorded control KIDs must use an established
name. Async context IDs have their own `ipmi-context#N` namespace. Duplicate
allocations fail, and failed syscalls introduce no identity. Cpuset creations
and LVD units likewise establish separate namespaces; existing cpuset outputs
need prior creation evidence. Their unrecorded inputs and reuse lifetimes do
not gain inferred mappings. Thread outputs use existing observed thread
identities and fail if no matching thread identity is available. FD/semid,
dynlib handles/TLS indices and dmem offsets remain exact, including accidental
numeric collisions with PID/TID. The RDX invariant still runs on untouched raw
entries/returns before any object renaming. Original events are retained.

These are return-time observations of user memory, not atomic kernel allocation
events. Another thread can overwrite or free an output destination before the
probe reads it; nested routing blocks must also remain stable until return.
Such evidence must be reviewed as a capture limitation, never repaired by
binding an arbitrary first-use value. IDs produced by another untraced process
still lack creation evidence.

### V3 expectation

Keep V3 output private: actual `copyin` values are run-dependent and must not
be committed. Each native leg should announce output format 1. The successful
op-2 create preceding V2's T0 record 1070 should now contain a four-byte `kid`
record between its return and the following op-0x400 entry. That record must
establish the KID used by the entry, allowing calibration past the former
1070 stop without guessing. New packet records change subsequent record indices.

This does not predict a green calibration: V2 also contained OSEM
use-before-create evidence at its record 1202. If V3 reproduces it, it must
still fail. Missing IPMI packets, hidden HID inputs, IDs from untraced creators,
copyin faults or capture-limit overflows must likewise remain explicit stops.
The translated UNKNOWN_INSN/LIFT outcome needs fresh evidence; recording IDs
does not implement the missing instruction or authorize an accepted divergence.

### Fourth-pass host validation

From `tests/orbis`, `python3 -m unittest test_xlate_trace test_run` passed all
**177 tests** on the final implementation (Python 3.14.7 explicitly on PATH).
The directory's default Python 3.9 could not import `tomllib`; the supported
interpreter resolved that environment failure. Existing `dynlib_oracle.py`
unclosed-file ResourceWarnings remained non-fatal. `git diff --check` passed.

Synthetic tests cover parser round trips and malformed records; all three KID
creators; separate overlapping context IDs; cross-thread KID use; recorded
control KIDs; exact pointer outputs and PID collisions; nullable thread fields;
cpuset/LVD outputs; array counts/limits; same-probe timestamps; format-version
coverage; missing packets/fields; failed/unpaired/wrong-thread returns; unknown
IDs; and duplicate creations/fields. Static probe checks enforce syscall-specific,
success-only, ID-sized reads and short thread-parameter extent guards.

No live DTrace compilation or capture, private replay, VM run, kernel build,
commit, or sync was performed. Beads `prime`/`show op-xe1.26.5` could not acquire
the shared Dolt database lock (`openat LOCK: operation not permitted`); issue
state is unchanged. The three changed files remain uncommitted for supervisor
review.
