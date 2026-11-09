# S32 M2t-1 D6: mmap census and the optional join wait

2026-11-05. Host-only work on `spike/s32-m2t1-d6`, based on
`spike/s32-arm64-x86jit` at `2c82fa73`. Design: private
`s32-m2t-slice1.md`, sections 6.3–6.5. No VM, kernel build, commit,
remote sync, Sony binary inspection or retail kernel analysis. Private
capture payloads and detailed replay diagnostics remain outside the repository.

## Independent mmap evidence

`tests/orbis/xlate_trace.py`, `_census`, compared the number of native
`mmap:return` records with `run.native.get('mmap', 0)`. The aggregate comes
from the translator's FreeBSD entry probes; the return evidence comes from
a separate, explicitly selected mmap return probe. Both Sony translated
runs have successful, band-valid return evidence but no mmap entry aggregate.
The absent aggregate was incorrectly interpreted as a measured zero.
Native calibration legs have neither kind of native evidence and still must
not contain either; guest Orbis mmap returns remain a separate placement check.

The fix includes observed mmap returns in the native call-name census,
requires nonempty return evidence and checks every successful result against
the translator band. An entry aggregate, when present, must still match the
return count exactly. Existing same-thread BAND_FULL association remains.
The fix neither fabricates an entry count nor changes raw records. This
capture establishes the mismatch between the two probe products; it does
not establish why the entry aggregate was absent.

## Evidence for the join path

The fixture's own `images/xlate_lk_thr.c` calls one `scePthreadCreate`, then
`scePthreadJoin`, checks the return value and TLS, and emits the main marker.
V6d's translated T0 has one additional complete `orbis_umtx_op` invocation
immediately before that marker. Its operation is the source-defined long-word
WAIT, its expected value is the child identified by the successful creation
packet, and its object is exactly that child's `thr_exit` state destination.
The same child has a validated completion observation at that destination.
The invocation succeeds with no timeout or auxiliary arguments. Both native
legs have the same creation and exit evidence and no corresponding wait.
Removing just this pair leaves every surrounding thread stream equal.

READ, separate FreeBSD checkout `03d26200a59`:

- `lib/libthr/thread/thr_join.c:171-184` waits on the joinee's TID word while
  the thread has not reached the terminated state.
- `lib/libthr/thread/thr_umtx.c:183-191` implements that long-word wait with
  the expected TID and the supplied timeout.
- `sys/kern/kern_thr.c:329-339` writes completion and wakes the exit word;
  our translated counterpart is `kernel/sys/compat/sce/sce_xi.c:835-842`.
- `sys/kern/kern_umtx.c:1269-1317` compares the word before sleeping and
  may return success without sleeping if the word has already changed.

This identifies the optional join wait path. It does not prove a duration
of kernel sleep or impose an ordering on different CPU buffers. Completion
can race with the kernel's comparison. No Sony function address, bytes or
disassembly is needed for the identification.

## Exact named normalization

`join-exit-word-wait-v6d` is enabled only for `xlate_lk_thr` and printed in
its verdict. It replaces the previously disabled, overly general duplicate
umtx folding. The signature may omit a contiguous suffix of complete waits
immediately before the main marker, only after the single successful creation
and its output packet. Each wait must name the created child as its expected
value, use that child's non-null, observed exit word, use long-word WAIT with
all other arguments zero, and return primary zero with errno zero. The child
must retain its exit entry and matching completion observation.

Only the measured WAIT form is enabled. Wake, mutex, uint/private wait,
timed, interrupted, failed and other unmeasured forms remain exact. Calls
on other words or threads, before creation, after the marker or separated
from the marker by another call remain exact. There is no address mask,
timestamp window or general deletion of umtx operations. Independent packet,
identity, exit-write and raw RDX checks still validate every invocation,
including those omitted from the compared signature. Stdout, status and all
remaining per-thread records must match; raw evidence is retained unchanged.

The design originally held join normalization pending native timing evidence.
Here native/native calibration is already equal; the user's D6 instruction
authorizes the rule if the translated capture proves this particular join
wait. No accepted-stop entry or other normalization was added.

## Replay and validation

Both private V6d logs parse without Sony errors and contain identical raw
Sony runs. Both images pass native calibration and their full translated
differentials. The empty image reaches main with the expected status and
complete equality. The threaded image reaches main with the expected status
and complete equality after the named wait normalization. Neither has a LIFT
stop. Replay checks that removal of only the identified wait pair makes all
thread streams equal and that verdict evaluation leaves raw runs unchanged.
The private replay script and report remain beside the capture.

Authored host regressions cover independent mmap returns, missing return
evidence, invalid placement, mismatching present counts and forbidden native-leg
evidence. Join regressions cover optional/repeated waits in calibration and
translation, preservation of raw evidence, changed arguments/results/RDX,
unsupported operations, missing or invalid creation/completion evidence,
wrong threads, window boundaries, intervening and surrounding calls, stdout
and status. All identities and addresses in these tests are authored.

From `tests/orbis`, `python3 -m unittest test_xlate_trace test_run` passed
all **204 tests** in 170.396 seconds with Python 3.14.7 selected on PATH.
The default interpreter in that directory is Python 3.9 and initially failed
to import the runner's `tomllib`; selecting the supported interpreter resolved
that environment failure. A focused rerun also passed after strengthening the
negative return tests to preserve otherwise valid RDX evidence. Existing
`dynlib_oracle.py` unclosed-file ResourceWarnings remained non-fatal.
`git diff --check` passed.

Changed files: `tests/orbis/xlate_trace.py`,
`tests/orbis/test_xlate_trace.py`, and this note.

Beads `prime`, `show op-xe1.26.5` and an append-notes update cannot open the
shared Dolt lock in this sandbox (`openat LOCK: operation not permitted`).
Issue state is unchanged; no bead was closed. All changes remain uncommitted.
