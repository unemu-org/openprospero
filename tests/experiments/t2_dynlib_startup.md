# Prepared measurement: startup eligibility and first explicit start

op-mol.42, 11.00. **Not run; no expected results are supplied.**

The missing measurement is a **phase comparison in the same process**,
not another list obtained after process startup. The collector
[t2_dynlib_startup.c](t2_dynlib_startup.c) queries only the calling process:
592/659 in order, then 608 with flags 1 and 2, 649 indexes 1 and 8, and
591 in the two initializer-name forms used by original libkernel. It prints
absolute initializer/finalizer addresses and explicit null flags, the first
segment base, full TLS/state word and reference count. It never executes
an address it obtains and never issues 594, 595 or 599. Each list is bounded
at 128 objects; a failed or oversized list is explicitly incomplete.
Diagnostic output is the observer's only intended write outside its stack.

## Required observation boundaries

1. **Phase 1:** immediately after the process's natural 599 returns,
   **before libkernel's first startup 592** (K_sys+0x2bb57). This establishes
   the input to the startup object cache, before any subsequent preload.
2. **Phase 2:** immediately before ShellCore's natural mode-1 Sysmodule
   request at H+0x609e59. Record whether intervening natural load/unload or
   module-start events occurred. For the object of interest, record the
   actual earlier initializer invocation, arguments and result if present.
3. **Phase 3:** immediately after that natural request returns. Passively
   record its underlying 594 result/handle and any initializer invocation,
   arguments and result. Compare the same object's base and handle, not
   merely its filename, across all phases. The observer initiates no load.

`T2_DYNLIB_PHASE=1/2/3` labels these invocation boundaries; it does not
create them. The default is **0: late-only**. An ordinary experiment-host
launch or payload in its usual eboot process provides phase 0 and **cannot
settle ShellCore's startup contract**. 592/608 have no target-PID argument.
Do not label an eboot observation as a ShellCore observation.

The collector is prepared source, **not a supplied ShellCore injection or
startup interception facility**. A supervisor-selected, separately reviewed
observation facility must arrange the boundaries and passively retain the
natural call results. No ptrace attach, breakpoints, code patch, hooks,
process restart or console connection is implemented by this probe.
If such phase access is unavailable, the correct result remains
STOP; repeatedly running the late-only collector cannot replace it.
This is the smallest missing observation protocol, not a claim that the
existing late-payload harness can execute it.

An own-module/title fixture with an observer in its first dependency
initializer can calibrate ordinary dependency-list behavior. It observes
**during**, not before, the startup loop; it does not by itself establish
the system-process/ShellCore profile. A controlled explicit load in that
fixture would be a separate active experiment, not this read-only probe.

## Outcome interpretation

| Same-process observation | Meaning and next repair candidate |
|---|---|
| Object absent from phase-1 592 but visible in another measured list, then first natural 594 exposes it with reference count 1 and delivers mode 1 | Distinct mapped/activation visibility is supported for this object/context. Establish the generic predicate and dependency/reference/unload rules before implementing it. Presence in 659 alone does not define that predicate. |
| Object absent from every phase-1 list, then first appears at a natural later load | Startup discovery/loading differs. Correlate the object's actual imports and process/preload parameters; do not implement only a 592 filter. |
| Object already in startup cache, but the later 594 returns another handle/base | Investigate instances, namespaces or path reuse. An unconditional same-path reuse rule may be wrong; a startup-list filter alone does not explain this. |
| Object already started before the dependency loop, whose initialized bit causes it to be skipped | Follow the earlier original preload/start and its arguments. The late 592 list does not establish that this object received the loop's zero arguments. |
| Object starts with zero/null during normal dependency init and succeeds | Reject deferred activation as the explanation in this context. Investigate the genuine endpoint producer, order/namespace and init state that differs from our VM. |
| Only 608 high state bits differ | Their consumers must show a causal selection effect. K_sys copies those bits but its startup loop does not use them to skip initialization. Flipping them alone is not an evidenced fix. |
| Query error, truncation, unverified phase, different processes or only post-start data | Inconclusive; no kernel semantic change. |

Even a positive visibility result establishes an observed transition, not
a universal attribute mask. The generic rule needs a comparison object
(ordinary dependency versus explicitly managed dependency) under the same
profile and startup boundary, followed by own-module guest regressions.
