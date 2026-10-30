# S27 BootManager completion flag (VM observer)

Add to the existing unattended S24 command:

```sh
--observer tests/experiments/s27_bootmanager_flag.d \
--observer-at 700 --observer-target eboot.bin --observer-duration 300
```

700 is absolute guest monotonic uptime, matching home2c's early start;
the discovery gate now removes its later noisy traffic. Ready appears around 900 s.
Pad-script scheduled times have their own origin: in home2c, its nominal
980 s cross occurred at uptime 1014.257 s, and an earlier cross occurred
at 910.343 s. Do not infer the dismissal time from the nominal schedule.
This window observes through roughly 1000 s plus activation overhead,
or ends cleanly when the pinned first ShellUI exits.
Keep the harness wait long enough to finish/export (at least 1080 s of
guest uptime). Check actual BEGIN precedes the UI transition being studied. This replaces any
other `--observer` script. No S24 or console run was performed for this revision.

The harness selects the oldest live exact-name `eboot.bin` in the Sony
jail, supplies host PID/TID as `$1/$2`, preflights without `-Z`, rechecks
that generation, and never switches to its successor. Verify the selected
PID is the **first ShellUI generation** using the main boot trace: if it
already exited before selection, the oldest survivor is not a substitute.

## Filtering and name discovery

Calls **538–546** are create, delete, open, close, wait, poll (`trywait`),
set, clear, cancel. Every thread in the pinned process is observed. Full
B/R records are emitted only for:

- Any operation whose resolved name is `SceShellUIBootManager`.
- Before BootManager is known, set, clear, poll or wait whose **raw input
  pattern includes bit 31**. Once known, these operations on other handles
  contribute only A aggregates. BootManager-name calls remain full for
  every pattern; lifecycle calls below remain full on every handle.
- Every create, open and close, including failed requests.

Everything else contributes once to an **A** aggregate keyed by handle,
resolved name and syscall number, printed at END. A call is classified
when its name becomes available, or at return if still unknown. A cached
name, lifecycle operation or bit-31 pattern permits immediate selection.
Unknown-name waits are classified at the locked SDT entry snapshot,
including waits still blocked at END. A deferred B retains its original
entry time, call ID, PC and caller; file order can differ from entry order.
Selection remains fixed for an admitted B/R pair: a wait admitted before
BootManager discovery still gets its R afterwards.

Names are cached by handle and retained after close/delete: IDs increase
monotonically within this kernel's EVF domain. `sce:::evf-state` resolves
pre-attachment handles on set/clear/wait/poll. Read-only FBT entry probes
on `evf_remove_handle` and `evf_abort` resolve successful close/delete and
cancel under the domain lock, before removal/cancellation, using kernel
CTF. This does not traverse unlocked lists or read released handles.
Create/open names are read after kernel validation (also on EPERM/ESRCH/
ENOSPC), and successful handles enter the same cache. An invalid handle,
or an uncached permission-denied close/delete that never reaches these
hooks, has name `?`; no name is guessed. Failed create/open has handle zero.
An unnamed operation still blocked before reaching a name hook cannot yet
be classified. These limits do not turn unknown calls into BootManager evidence.

A host replay of the reported 27-second capture retains **3,364 of 9,997**
entries by lifecycle/raw-bit31 criteria: 3,362 polls and two clears. Other
entries become aggregate candidates; none had a BootManager name. At that
rate, 120 seconds needs about **3 MB** of B/R output, before stacks and
aggregates. A 400-second window would exceed the harness's 4 MiB limit.
Traffic can change later in boot; output limits still invalidate a capture.
Home2c exhausted this budget at 880.873 s. Replaying the new discovery gate
against that capture excludes subsequent unrelated bit-31 polls after the
BootManager H at 801.379 s: 10,118 full calls remain and 9,882 become
aggregates. See the research note for coverage.

## Records

`observer.txt` is exported before bulk logs. Times are absolute uptime ms;
hexadecimal fields omit `0x`. The header defines the B/R columns:

- **B:** original entry time, TID, unique call timestamp in ns, syscall
  number, input handle, currently resolved name, pattern, mode/attributes,
  numeric user PC/caller, BootManager-name match and raw pattern-bit31 match.
- **R:** return time, TID, matching call ID, raw result, errno, handle,
  resolved name, locked snapshot phase, before/after/result patterns,
  state/result validity, BootManager match, bit-31 request marker and
  before/after bit-31 values. A lifecycle B may have `?` until R resolves it.
- **H:** identifies `SceShellUIBootManager` and bit `80000000`, at most
  once per CPU, including handles created before attachment.
- **A:** END-only suppressed-call count by handle/name/op. Counts include
  classified outstanding calls; they are invocation counts, not successes.
- **O:** END-only orphan-return count by syscall name/errno when entry
  preceded attachment. Missing arguments/handle/name are not reconstructed.
- **S/F:** main-thread user PC/caller/RSP/RBP, then twelve bounded frame
  slots: sample time, depth, validity, frame address and return PC. Join
  numeric PCs to private module mappings offline.
- **T:** once-per-second sample count/age. Sleeping or unscheduled main
  threads can lack a user-mode sample that second; missing/stale samples
  are explicit. **X** records target exit and stops observation. **C** gives
  total entries, matched returns, selected calls, name/aggregate slots,
  samples and ticks.

SDT set snapshots precede awakened-waiter consumption. Create/open and
FBT-only operations have no locked state snapshot. **sv=0** means state
unavailable; **rv=0** means no result snapshot was copied to the user
pointer. A wait/poll's internal result can still exist with a null pointer.
Before/after bit values are **-1** when state is unavailable.

Create's pattern is initial bits and mode is attributes. Open/delete/close
use zero pattern/mode placeholders. Clear's pattern is a **KEEP mask**:
selection and B's raw marker test inclusion of bit 31, as requested;
R's `bit31_requested` instead marks an actual request to clear bit 31
(bit excluded). For other operations it tests inclusion. Any BootManager
clear remains selected regardless of its mask. Cancel records the raw
result, not the optional affected-waiter count. B without R at exit/window
end can be an outstanding wait; it is not a successful completion.

## Bounds and acceptance

CPU IDs **0–7** are supported. The cap is **20,000 selected full calls**
(at most 40,000 B/R rows), **4,096 name slots**, **8,192 aggregate slots**
and **600 stack samples**, twelve frames each, at most one per second.
Ordinary traffic consumes aggregate counts, never the full-call budget.
Per-CPU monotonic counters are summed before full-row output; counters
avoid lossy shared increments. Duplicate concurrent discoveries and keys
seen on multiple CPUs conservatively consume additional slots. Dynamic
storage is 16 MiB, aggregation storage 4 MiB and the trace buffer 4 MiB.
Caps, unsupported CPUs or DTrace faults produce **S27-BOOTFLAG-INVALID**
and an unsuccessful exit. Frame walking stops explicitly on invalid,
nonmonotonic, alignment or range boundaries; no raw stack payload or
symbols are exported. Frame-pointer omission limits these samples.

Require **S27-BOOTFLAG-END invalid 0**, harness END/export markers and
successful worker status. Reject any INVALID, missing END, DTrace error,
fault, drop, file-limit termination or forced kill. The harness separately
rejects drop diagnostics and retains its **4 MiB per-stream file limit**;
it can trigger before the selected-call cap. Shorten/reposition an
oversized capture rather than accepting partial data. Target exit ends
this generation cleanly. Aggregates print before the script END marker.

Join BootManager set/clear/poll by PID, handle/name and B/R call ID. Compare
bit-31 before/set/after with the later poll's locked result. Stacks can
help distinguish health-warning entry, lock/timer, animation, completion
callback and BootManager dispatch. A 1 Hz sample can miss a short callback;
selected EVF calls supply its set/poll boundary. Do not infer managed field
values solely from sampled PCs.

## Preflight

All **41** host harness/staging/lifecycle and trace-composition tests pass.
Exact-source observer staging and pointer-type lint pass. Local DTrace
syntax compilation passes with `-e -Z -x nolibs` and private stand-ins for
macOS's unavailable kernel typedefs, register constants and EVF structures.
These check D syntax/types, **not FreeBSD probe or CTF binding**. The exact
source still requires the harness's normal FreeBSD `dtrace -e` preflight
against Orbis syscall, EVF SDT, the two existing Orbis FBT functions, profile
and proc probes, with `struct evf_handle`/`struct evf_object` CTF available.
Both FBT function symbols were verified in an existing local Orbis module;
no new kernel probes or kernel changes are required.
