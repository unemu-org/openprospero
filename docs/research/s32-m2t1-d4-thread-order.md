# S32 M2t-1 D4: causal thread creation evidence

2026-11-05, second pass. This supersedes the first pass's timestamp
lower bound and its inference that a numerically early initialization stamp
invalidated creation evidence. Host-only source inspection, authored tests
and private V4 replay; no VM, kernel build, retail kernel analysis, commit
or remote sync. Capture payloads and detailed replay diagnostics remain
outside the repository.

## Why timestamps cannot prove this order

In the separate FreeBSD `03d26200a59` checkout,
`sys/cddl/contrib/opensolaris/uts/common/dtrace/dtrace.c:3420-3425`
implements DTrace `timestamp` by caching `dtrace_gethrtime()` in the probe's
machine state. The amd64 implementation,
`sys/cddl/dev/dtrace/amd64/dtrace_subr.c:333-353`, scales
`rdtsc() - tsc_skew[curcpu]`. Its initialization returns early for a VM at
`:300-301`, before the physical-machine per-CPU skew measurement at
`:303-320`. These sources provide no cross-vCPU ordering guarantee or
capture-specific skew bound under QEMU TCG. A thread can also migrate
between its syscall entry and initialization probes.

The oracle uses each thread's recorded sequence, retaining equal or
decreasing header timestamps without sorting that sequence. CPU-buffer
interleaving supplies no happens-before edge. No timestamp window, modulo
reconstruction, low-word comparison or measured skew allowance is used.
The initialization stamp remains required packet evidence with a positive
unsigned-width value; it is not an ordering key. The earlier width
hypothesis is not established or needed by this comparison rule.

## Source-supported causal rule

`kernel/sys/compat/sce/sce_thread.c:270-273` writes the new thread's TID
through both non-null destinations in `sce_thr_init`; the native path calls
`thread_create` at `:365`. In FreeBSD `sys/kern/kern_thr.c:258`, the creator
invokes that initializer with the child as argument, then makes the child
runnable at `:298-301`. The capture's paired initialization callback and
successful parent return therefore establish:

- Parent `orbis_thr_new` entry precedes initialization and every child event.
- Initialization precedes the parent's successful return and child publication.
- Child activity and completion may precede the parent's return probe.

An observed identity is distinct from a thread learning that identity. The
oracle gathers identity outputs before checking uses, so CPU-buffer
serialization cannot decide whether a TID is known. For a TID created in
the run, an explicit consumer must follow a recorded learning path in its
own sequence: the creator's successful `orbis_thr_new` return, or the
child's own successful, identity-matching `thr_self` output. Direct TID
arguments, cpuset TID selectors and umtx owner inputs use the same check.
Another thread's use fails without a recorded transfer path, regardless
of how much later its clock appears. A trace-header child identity proves
child activity after publication; it does not grant every other thread
knowledge of that TID. Pre-existing stream identities have no creation
write claimed in this run.

For output transitions, the parent's observed completion word supplies a
read-from edge only when a validated exit observation names the exact
original destination and child writer. A post-write observation probe may
appear later than the parent's read; its timestamp and CPU-buffer position
are not read ordering evidence. The parent's own output sequence may
observe the birth TID followed by completion, but cannot revert to the
birth TID after observing completion at the same destination. Missing or
wrong writer, word, destination and origin evidence still fail. Duplicate
TID allocations fail conservatively: buffer serialization alone cannot
prove retirement before reuse or distinguish thread generations.

Return association, packet version/completeness, global TID range,
nullable destinations, RDX preservation, exact arguments/results,
stdout/status and complete per-thread comparisons remain enforced. Sony
native-mmap post-checks and accepted-stop validation also use the relevant
thread's recorded sequence. No join normalization or accepted translated
stop was introduced.

## Selector review fixes

The affinity setter's provider is `orbis_cpuset_setaffinity`, as recorded in
`kernel/sys/compat/orbis/orbis_syscalls.c` and implemented by
`kernel/sys/compat/sce/sce_cpuset.c:81-115`. It participates in the same TID
checks as the native cpuset getters and `cpuset_setid`.

The repository's ABI fixture defines `CPU_WHICH_TIDPID` as **10** in
`tests/orbis/test_cpusets.py:41`; the oracle now uses that value. The
separate FreeBSD checkout's `sys/sys/cpuset.h:113` defines **9**. This pass
honors the repository value requested for the oracle; it does not change
that external checkout or claim the two definitions agree. Only the global
TID range of the combined selector is treated as a TID; a low PID stays a
PID and other selector values do not introduce TID identities.

Fixed selectors are specified per syscall. In particular,
`kernel/sys/compat/orbis/orbis_misc.c:133-141` calls native `thr_set_name`
and converts `ESRCH` to success for `id == -1` in the Orbis adapter. This
allows the signed and unsigned trace encodings of that selector only for
the documented provider, without adding it to native `thr_set_name`,
`thr_wake` or the ucontext calls. This adapter exception does not itself
prove a rename of the caller. Kill broadcast selectors remain exact
(FreeBSD `kern_thr.c:430-499`); rtprio's zero selects the caller
(`kern_resource.c:328`, repository `sce_thread.c:418`).

## Replay and validation

Both private V4 logs parse successfully and replay to the same outcomes.
Both images now pass native calibration, including the threaded creation
packet previously rejected by the timestamp lower bound. Both translated
runs still stop with `LIFT` / `UNKNOWN_INSN` before the main marker. Their
full differentials remain failures; the threaded differential is now
evaluated and also reports the absent child stream. No translated stop was
accepted. Exact progress and diagnostics remain with the private captures.

Authored regressions cover skewed and equal clocks, reversed clocks within
a thread, child activity before parent return, independent CPU-buffer
interleavings, parent/child learning before and after use, unproven transfers
through direct/cpuset/umtx consumers, exit read-from evidence and monotonic
output transitions. Selector regressions exercise the provider name,
combined-selector value and PID distinction, known/unknown TIDs, and
syscall-specific signed/unsigned fixed selectors. Existing malformed,
missing, duplicate and failed-return evidence checks remain.

From `tests/orbis`, `python3 -m unittest test_xlate_trace test_run` passed
all **200 tests**, with Python 3.14.7 selected on PATH. The platform's
Python 3.9 cannot import the runner's `tomllib`. An earlier suite run hit
the existing RSS sampler test's short-checkpoint timing failure; its
isolated rerun and the final full suite passed. The strengthened
child-before-parent-return regression also passed separately. Existing
`dynlib_oracle.py` unclosed-file warnings remained non-fatal.
`git diff --check` passed.

Beads `prime` and `show op-xe1.26.5` cannot open the shared Dolt lock in the
sandbox (`openat LOCK: operation not permitted`). Issue state is unchanged;
no bead was closed. Changes remain uncommitted on `spike/s32-m2t1-d4`.
