# S32 M2t-1 D3: native calibration and mutable thread outputs

2026-11-05. Host-only READ of the OpenProspero compatibility source and the
FreeBSD `03d26200a59` checkout, authored host tests and local V3 replay.
No VM, kernel build, retail kernel analysis, commit or remote sync. Capture
values remain outside the repository. Record numbers below are zero-based
per-thread signature indices. FreeBSD paths refer to the separate checkout.

## OSEM: an impossible delete argument, not a missing creation

The earlier inventory's OSEM allocator scope remains jail-tree shared.
`kernel/sys/compat/sce/sce_sema.c:116` starts the counter at a positive ID;
`:367`, `:429` and `:481` reject exhaustion above `INT_MAX`. The only
publication helper assigns the counter and writes `retval[0]` at `:384-388`.
Its only two call sites are create at `:436` and open at `:483`; no IPMI
handover, pointer-output creation, predefined OSEM handle or alternate syscall
publisher exists in this implementation. Dispatch is explicit at
`kernel/sys/compat/orbis/orbis_sysent.c:619-621`.

The delete argument is `uint32_t`
(`kernel/sys/compat/orbis/syscalls.master:1546-1548`). Source therefore proves
that zero and the unsigned range above `INT_MAX` cannot be allocated OSEM IDs.
Lookup requires the ID and owner to match an existing handle
(`kernel/sys/compat/sce/sce_sema.c:221-230`). Delete forwards directly to that
lookup (`:550-552`); a missing handle returns `ESRCH` (`:515-518`).

V3's T0 record 1409 in both native runs of both images is such an impossible
delete argument; the paired return reports the source-required error. There
is no creation to expose in the trace. The oracle now tags these inputs for
exact equality and independently requires `ESRCH`. It still compares the
primary result, all other arguments and the raw RDX invariant. It does not
rename or ignore an invalid argument. Unknown IDs within the allocated range
still require observed creation, including when their calls fail. This rule
applies only to delete, whose source has no earlier argument validation.

## Thread output: first remaining stop at record 1639

The differing call is successful 455 `orbis_thr_new`: T0 record 1639 is the
`child-tid` idout's value, and 1640 is its `parent-tid` value. Native2's
outputs resolve to the observed child thread. Native1's outputs do not name
an observed thread; they match the source-defined thread-exit state marker.
No private value or destination address is reproduced here.

The creation writes an actual global TID through both non-null pointers at
`kernel/sys/compat/sce/sce_thread.c:270-273`. Its native path uses
`thread_create` (`:365`), whose initializer runs before making the child
runnable (FreeBSD `sys/kern/kern_thr.c:258`, `:298-299`). This happens before
the parent returns. Orbis 431 dispatches to native `sys_thr_exit`
(`kernel/sys/compat/orbis/orbis_sysent.c:501`), which overwrites its non-null
state pointer with a fixed completion marker (FreeBSD
`sys/kern/kern_thr.c:333-336`). The translated exit has the analogous write
at `kernel/sys/compat/sce/sce_xi.c:840-842`.

The V3 timestamp order is decisive about the opportunity for a race:
native1 records parent return, child `thr_exit` entry, then the parent's
output packet; native2 records the parent's output packet before the child's
exit entry. The output probe reads user memory after the syscall return,
not the kernel's original copyout event
(`tests/orbis/xlate_trace.py`, `_sony_id_dtrace`). Both output reads can
therefore observe completion state rather than the allocated TID.

This is a source-supported race explanation, but V3 does not record the two
destination pointers from the thread parameter block. The `thr_exit` entry
does record its state pointer; it cannot be linked to either output
destination from V3 evidence. Thus the specific overwrites and pointer aliasing
are not proven. A state marker cannot safely be renamed as the child TID,
and equal invalid output words in both runs must also fail. Calibration
stops here; no later mismatch or join normalization was pursued.

A future capture needs the original creation TID and its destination evidence
before the child becomes runnable, or destination/writer evidence sufficient
to validate each observed state transition. Merely rebinding a return-time
non-TID word to the first observed child is insufficient. This pass adds no
speculative probe or unsupported normalization. Public idout diagnostics now
name the syscall, field and differing component without printing values.

## Private replay

Both Sony sessions in each local V3 log (checks and results) parse without
errors. The corresponding parsed raw runs are identical across the two files,
and independent replay produces the same calibration outcomes.

| Image | Native calibration | T0 equality | Translated observation |
|---|---|---|---|
| `xlate_lk_empty` | PASS, complete stdout/status/streams | 1641 / 1641 records | LIFT, status 70, EXIT UNKNOWN_INSN, one LIFT; prefix 790 / 1641, main marker absent |
| `xlate_lk_thr` | FAIL, mutable output evidence unresolved | 1639 / 1655 records; first stop `orbis_thr_new` `child-tid` value | LIFT, status 70, EXIT UNKNOWN_INSN, one LIFT; differential withheld because calibration fails |

Both native runs check 703 raw RDX preservations for the empty image and 708
for the threaded image, with no violations or legacy evidence exclusions.
All four native runs pass the OSEM record 1409 validation. The empty image's
passing calibration does not make its translated run green. The threaded
image retains explicit independent output-identity failures in native1 at
records 1639 and 1640.

## Host validation and handoff

Authored regression tests cover exact impossible-delete inputs across the
source-derived range, mismatching invalid arguments, successful/wrong-error
deletes, unknown in-range IDs, malformed out-of-type arguments, and keeping
other OSEM operations strict. Thread regressions retain failures when only
one or both native runs observe the completion state, retain raw evidence,
and check value-free field diagnostics.

From `tests/orbis`, `python3 -m unittest test_xlate_trace test_run` passed
all **181 tests** in 172.577 seconds with Python 3.14.7 explicitly selected
on PATH. The default interpreter in that directory is Python 3.9 and cannot
import the runner's `tomllib`; its initial targeted-test import failure was
resolved by selecting the supported interpreter. Existing
`dynlib_oracle.py` unclosed-file ResourceWarnings remained non-fatal.
`git diff --check` passed.

Changed files: `tests/orbis/xlate_trace.py` (invalid-delete validation and
field diagnostics), `tests/orbis/test_xlate_trace.py` (four host regressions),
`docs/research/s32-m2t1-d2-retval.md` (inventory clarification), and this note.

Beads `prime`, `search M2t` and `show op-xe1.26.5` cannot acquire the shared
Dolt database lock in the sandbox (`openat LOCK: operation not permitted`).
Issue state is unchanged; no bead was closed. All changes remain uncommitted
on `spike/s32-m2t1-d3`.

## Second pass: global TIDs and complete preservation/consumer evidence

2026-11-05. Host-only implementation, authored tests and replay of both private
V3 logs. No capture values were copied into the repository. This pass supersedes
the D2 legacy-RDX exclusion rule: missing preservation evidence now prevents
PASS, including when both native runs lack the same evidence. Raw entry RDX
continues to come from `curthread->td_uretoff.tdu_retval[1]`, independently of
the decoded argument structure. Lossless legacy third arguments remain usable;
all other legacy gaps fail with `legacy-entry-rdx-unavailable`.

### TID identity and memory transitions

FreeBSD `sys/kern/kern_thread.c:234-256` allocates global TIDs, with the range
documented in `sys/sys/proc.h:975-977` and `sys/sys/umtx.h:50-57`. Successful
thread-creation outputs may establish an identity even when the child has no
syscall stream. An output is not required to match an observed thread. Maps
span the run's threads and retain alias relationships; low completion/sentinel
words do not establish TIDs. `thr_self` must report its own thread identity.

Direct kill, wake, name, suspend/resume/context and rtprio consumers use the
same TID map. The dual PID/TID get-name interface uses its source-defined
range split (`sce_proc_info.c:43-55`); cpuset TID selectors likewise use the
map. Fixed self/all-thread selectors stay exact. Optional recorded umtx
`owner32`/`owner64` inputs share this map, retaining contested bits and exact
unowned/robust sentinels. Existing captures have no pointed-to owner snapshots;
this pass does not add broad mutex-memory reads.

Sony output format **2** adds four fields to successful `orbis_thr_new`
packets: `created-tid`, `creation-stamp`, `child-tid-destination` and
`parent-tid-destination`. FBT entry/return probes for the native
`sce_thr_init` and XI `sce_thr_adopt_init` callbacks snapshot the child's TID
and the original kernel-owned parameter destinations before the child becomes
runnable (`sce_thread.c:263-299`, FreeBSD `kern_thr.c:258-299`,
`sce_xi.c:813-822`). The native callback must succeed; values are emitted only
after the overall creation syscall succeeds. No post-return reread of the
mutable user parameter block supplies those destinations. Short/partial
parameter guards remain. Absent FBT origin evidence emits an explicit overflow
failure; `-Z` cannot silently weaken the oracle.

The creation timestamp checks causality within that invocation, through its
successful return; it is not compared numerically across runs. This also keeps
an old completion observation at a reused destination from explaining a new
creation's output.

Native 431 has no successful syscall-return probe. Both exit paths attempt the
fixed state write immediately before `kern_umtx_wake(td,state,INT_MAX,0)`
(FreeBSD `kern_thr.c:329-339`, `sce_xi.c:835-843`). A bounded FBT probe at that
wake's successful return records:

```text
PID TID TIMESTAMP idwrite thr_exit state DESTINATION VALUE
```

It reads exactly one eight-byte state word, only for the matching non-null
exit destination and source-defined wake arguments. The validator requires a
matching same-thread exit entry, the exact destination, the source-required
completion word, and no duplicate observation. A non-null exit with no
observation fails with `thr-exit-state-evidence-missing`. This records observed
post-write memory, as idout does; it does not claim that the ignored `suword`
return was successful or that user memory is immutable.

Only the original created TID, its original destination, and that TID's
completion observation after creation and before the output read can explain
an overwritten output. Both possible observations then name the same created
thread. The state observation itself remains in the compared thread stream,
with its destination and fixed word exact. Missing, late, wrong-destination,
wrong-writer or wrong-word evidence fails with
`thread-output-transition-evidence-missing`; it never binds a state marker as
an allocated TID. A TID word observed after a matching completion also fails.

These probes require FBT and CTF for the local compatibility implementation.
No live DTrace compilation was performed; missing probes, CTF failures,
copyin faults or drops cannot certify a passing capture. Return-time packet
reads still have the documented interleaving limits and can fail conservatively.

### IPMI contexts and cpuset consumers

IPMI 0x242 and 0x243 take their context at argument 3 +4; 0x444 takes it at
argument 3 +0 (`sce_ipmi.h:34-46`, `sce_ipmi.c:1646-1669`). Their entry probes
read exactly four bytes and emit `idin orbis_ipmimgr_call context 0 VALUE`.
Each input must belong to that thread's pending invocation and an earlier
successful 0x241 context output. The separate KID check remains. Missing,
duplicate, unknown or unpaired contexts fail, including on syscall errors;
a successful KID creation cannot establish a context. Invalid input pointers
can fault the capture and never waive evidence requirements.

`cpuset_setid` now renames argument 2 through the cpuset namespace and requires
observed successful creation. Its other arguments and result remain compared.
The accepted-stop path also explicitly rejects invalid/missing same-run
identity and RDX evidence before considering an accepted prefix.

### Replay and validation

Both private logs contain complete, matching Sony sessions. Both replay with
zero parser errors and the same outcomes:

| Image | Native T0 equal prefix / total | Calibration | Translated observation |
|---|---|---|---|
| `xlate_lk_empty` | 1641 / 1641 | PASS | LIFT, status 70, EXIT UNKNOWN_INSN, one LIFT; prefix 790 / 1641, no main marker |
| `xlate_lk_thr` | 1639 / 1655 | FAIL: missing output-transition and exit-state evidence | LIFT, status 70, EXIT UNKNOWN_INSN, one LIFT; differential withheld |

V3 has raw entry RDX but neither the original creation/destination fields nor
the exit-state observation. Global renaming alone cannot safely advance its
record 1639. A capture with the new records is required to settle that race
and discover any later calibration stop. No join-timing normalization was added.

Authored host regressions cover all three review counterexamples (corrupted
translated secondary result without raw entry RDX, 0x444 without context
creation, and an uncreated cpuset passed to setid), each context consumer,
global TIDs without their own streams, later TID uses and owner flags,
same-thread self outputs, nullable outputs, valid completion interleavings,
and missing/late/duplicate/malformed origin, input and exit evidence. Existing
raw events remain intact.

From `tests/orbis`, `python3 -m unittest test_xlate_trace test_run` passed all
**189 tests** in 175.030 seconds with Python 3.14.7 selected on PATH. The
default Python 3.9 cannot import the runner's `tomllib`; the supported
interpreter resolved that environment failure. Existing `dynlib_oracle.py`
unclosed-file ResourceWarnings remained non-fatal. `git diff --check` passed.

Changed files are `tests/orbis/xlate_trace.py`, its host tests, this note and
the D2 note's supersession notice. Beads `prime`, `search M2t` and
`show op-xe1.26.5` still cannot open the shared Dolt lock in this sandbox
(`openat LOCK: operation not permitted`); issue state is unchanged. No bead
was closed. No commit, VM, kernel build or remote sync was performed.
