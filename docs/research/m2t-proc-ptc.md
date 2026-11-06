# M2t: what does `kern.proc.ptc` measure?

2026-11-05, M2t-1 worker P. **No console measurement exists.** This is
an experiment and an untested hypothesis, not an ABI contract or a virtual-TSC
definition. Source: [m2t_proc_ptc.c](../../tests/experiments/m2t_proc_ptc.c).
The app oracle [m2t_proc_ptc.app.expected](../../tests/experiments/m2t_proc_ptc.app.expected)
is deliberately empty until an owner console run.

Evidence labels: **READ** identifies source findings (including inherited
findings cited from S32); **ASSUMED** identifies the untested process-start
hypothesis; **MEASURED** applies only to local host builds and synthetic
validation below, never to console behavior.

**READ (inherited):** [S32 section 3.11](s32-arm64-x86jit.md#311-time)
reports that libkernel uses a sysctl-provided base with its TSC reads.
This finding is inherited from that note, not independently established here.
**READ:** the current OpenProspero
[`kern.proc.ptc` implementation](../../kernel/sys/compat/sce/sce_sysctl.c#L605)
returns ENOENT; this experiment does not change that implementation or
define translated time.

**ASSUMED:** `kern.proc.ptc` is a constant process-start TSC shared by the
process's threads. If so, in a fresh game
application `(rdtsc - ptc) / machdep.tsc_freq` should be close to clock 15.
Clock 4 is the proposed contrast for a different time origin. These are
predictions for an owner console run, not measured relations.

**READ:** the method follows revision 2 of the private M2t slice-1 design,
sections 2.2 and 8 P, including its judgment and critique dispositions. It uses our own
code, with the raw-call conventions of `m1_clocks.c` and
`t2_bootmode_sysctl.c`, and the thread prototypes used by `t1_mxcsr.c`.
No Sony module, instruction bytes, disassembly or retail kernel was read.

## Method and interpretation

**READ (experiment source):** only raw Orbis sysctl 202 and clock_gettime 232
are issued by this experiment.
Sysctl's new pointer is always NULL/0 for leaf reads. Its only non-NULL use is
the lookup name supplied to name2oid `{0,3}`. The other operations are fenced
RDTSC and resolved `scePthreadCreate`/`scePthreadJoin`; the existing ps4abi
runtime supplies symbol resolution and logging.

1. Resolve `machdep.tsc_freq`, then query its size and read it. Resolve
   `kern.proc.ptc`, query its size with old=NULL, then read it three times on
   the main thread and once on a newly created, joined thread. Resolution
   failure stops that leaf's reads; frequency failure still permits ptc
   equality and ordering observations.
2. For each 202 invocation, record return value, carry and returned size.
   Lookup MIBs and read buffers start filled with 0xa5 and have 16-byte
   guards on both sides. `outside` counts changed guard bytes. MIBs are
   bounded to 24 integers and reads to 64 bytes. Only a successful,
   guard-preserving, exactly eight-byte read is decoded as a little-endian
   unsigned value. Other widths are reported without interpreting them.
3. Bracket each read with `LFENCE; RDTSC; LFENCE`. `tsc_bracket_ordered`
   checks the two edges of that read. Retain each read's endpoint, starting
   with the frequency read, and compare the next read's start against it.
   `tsc_previous_comparable` reports whether an endpoint exists;
   `tsc_previous_ordered` records that cross-sample relation (zero when
   incomparable). `tsc_ordered` requires both the bracket and, when
   comparable, the previous-endpoint relation to be non-decreasing.
   Retain the observed endpoint even after a failed read or ordering check.
   Main-thread samples run serially; thread creation publishes the last
   endpoint to the child, which alone samples after that handoff. The
   existing join/atomic completion wait orders the child's completion before
   the main thread returns. For each ptc read, clock 15 and clock 4 are sampled
   before and after that bracket; every clock call records rc and carry.
   Clock buffers also use sentinel guards; malformed times are rejected.
4. `constant comparable 1 equal 1` means a later ptc value equals the first
   successful round-0 value. The child compares against that same baseline.
   `comparable 0` means missing evidence, never successful equality.
   `base_not_after_tsc` checks that subtraction would not underflow.
5. Convert the TSC bracket minus ptc to an age interval in nanoseconds using
   the frequency. Quotient/remainder arithmetic avoids overflowing ticks
   times 1e9; zero frequency, unsupported frequency above `ULONG_MAX/1e9`,
   backwards TSC and arithmetic overflow invalidate the comparison.
6. `compare` reports `valid`, interval `overlap`, `age_before_clock` and
   whether the interval separation is at most 1 ms, 10 ms, 100 ms or 1 s.
   These thresholds are descriptive measurements, not acceptance limits.
   Overlap also counts as within each threshold. Invalid comparisons have
   every relation bit clear. An overlap includes call and logging latency;
   it is not a claim of simultaneous samples or exact clock equivalence.

**ASSUMED (interpretation to test):** the app is fresh as a process, but the
experiment starts after app and host initialization, not at exec. There are
no sleeps between re-reads; ordinary
sampling and logging separate them. Constant values across those reads and
the child support a process-wide base, but do not prove its origin. Clock-15
agreement, clock-4 contrast and a second fresh application launch are needed
to assess the start-time hypothesis. A payload host may predate the payload
by a long interval, so its result must be labelled separately.

**READ (experiment source):** the experiment reports create and join errors
separately. If create succeeds but join fails, it waits for an atomic
child-completion flag before returning,
so the child cannot retain pointers to expired stack storage or log after
`run.end`. This wait has no timeout: the allowed call set does not include a
watchdog sleep or process exit. A blocked child or join leaves the capture
incomplete, not a successful measurement. Host tests stub thread creation
synchronously and do not establish real console thread behavior.

## Owner run and privacy (O7)

**READ (planned procedure and privacy rule):** run the TMPS10054 app host
first, using the established [host procedure](../../tests/experiments/host/README.md), with the one-line
configuration `m2t_proc_ptc`. Use a fresh application process for each run.
An optional payload run is a contrast, with its own capture and context;
never combine its output with the app oracle. The owner alone deploys,
connects, records and collects logs. This worker did none of those operations
and did not probe console ports.

The default build defines `M2T_PTC_PRIVATE=0`. It records relations, sizes,
errors and validity flags, with no raw MIB components, leaf values, TSC
samples or clock values. Keep full captures private outside the repository,
including the runtime's stamps and diagnostics. Only reviewed, permitted
summary records may populate the app `.expected`, after O7 decides the data
rule. A successful local build supplies no expected console results.

The dormant compile-time switch `M2T_PTC_PRIVATE=1` adds `ptc_private` records
for resolved MIB components, bounded returned value bytes, both TSC samples
and valid clock samples. Do not enable or publish these before O7. The app
can enable it at configure time with `-DCMAKE_C_FLAGS=-DM2T_PTC_PRIVATE=1`;
the payload CLI has no compiler-definition option, so enabling it there
requires an explicitly edited private copy of the experiment. There is no
runtime configuration or environment switch on the console.

## Local build and verification

**MEASURED (local host validation only):** both builds were repeated on
2026-11-05 from branch `spike/s32-m2t-ptc`, HEAD `3d6ae9e3` with the review
fixes uncommitted and private output disabled. Artifacts are outside the
repository at `/private/tmp/openprospero-m2t-ptc-review.F6nSRR/` and are temporary.
No other worktree or dependency checkout was edited.

Payload, using the existing `ps4-abi-console-run` release CLI and its pinned
LLVM 22.1.8:

```bash
ABI="$HOME/src/orbis-ports/ps4-abi-console-run"
BUILD_ROOT=$(mktemp -d /private/tmp/openprospero-m2t-ptc.XXXXXX)
mkdir -p "$BUILD_ROOT/payload-root/hardware" "$BUILD_ROOT/payload-root/abi-core"
ln -s "$PWD/tests/experiments" "$BUILD_ROOT/payload-root/hardware/experiments"
ln -s "$ABI/abi-core/runtime" "$BUILD_ROOT/payload-root/abi-core/runtime"
ln -s "$ABI/pins.toml" "$BUILD_ROOT/payload-root/pins.toml"
"$ABI/target/release/ps4-abi" run m2t_proc_ptc --no-send \
    --root "$BUILD_ROOT/payload-root" --out "$BUILD_ROOT/payload"
```

**READ (build tooling):** the temporary root supplies the CLI's expected
layout without changing any checkout. Its stamp says `commit unknown` because this root has no Git
metadata; the app stamp retains the real repository provenance. The CLI's
`--no-send` branch returns before settings are read or any connection is
opened. Mutable experiment state lives on the stack.

**MEASURED (local host):** the payload build passed the CLI's relocation and
writable-data checks. The
[README CMake recipe](../../tests/experiments/host/README.md#building)
passed with the kit toolchain and `--parallel 4`, using
`$BUILD_ROOT/exp-host` instead of `obj/exp-host` to keep build artifacts outside
the repository. The unchanged CMake
glob included `m2t_proc_ptc` in `exp_table.c`; the full app linked, generated
`eboot.bin` and staged TMPS10054 under `pkg-stage`. Compilation used
`-Wall -Wextra -Werror`; no PKG was generated.

**MEASURED (local host):** from `tests/orbis`,
`python3 -m unittest test_m2t_proc_ptc` passed six
tests. These compile the real experiment with synthetic syscall/TSC/thread
responses and check equality, clock relations, default privacy, missing or
malformed MIBs, carry errors, widths, guard damage, changing ptc, zero
frequency, backwards/future timestamps, invalid clocks and thread errors.
The added regression test injects backwards steps between main-thread
rounds and across the main-to-child handoff while preserving increasing
timestamps inside each bracket. Both cases produce different ordering
records from the normal case and invalidate the affected clock comparison.
They also check conversion overflow. No raw Orbis syscall executes.

**MEASURED (local host scope):** no kernel build, VM, QEMU, `tools/check.sh`,
Rust build or console run was performed. No console measurement exists.
**READ (slice-1 merge requirement):** the supervisor must run VP, the full
firmware/title-required gate on a scratch main worktree with this change applied, alone, before
merging to main (slice-1 sections 2.2, 2.6 and 9). Console execution and O7
remain owner work; the virtual-TSC definition and conformance fixture follow
that measurement. Beads storage was inaccessible in this sandbox
(`openat LOCK: operation not permitted`), so issue status could not be updated.

## Result: owner run 2026-11-06 (MEASURED)

PS4 11.00 (firmware 11.008.001), app form TMPS10054, stamp `e53bd78+op6b12860f`; capture in
`tests/experiments/m2t_proc_ptc.app.expected` (relations and sizes only; `private 0`, so no raw
values were recorded; loader address lines are left out as in the other app results).

- `machdep.tsc_freq` resolves and reads as an 8-byte value; usable as the TSC frequency.
- `kern.proc.ptc` resolves (12-byte MIB) and reads as an 8-byte `u64` with no error.
- Within one process it is constant: equal in three main-thread rounds and in the child thread.
- It is never later than the TSC read around it (`base_not_after_tsc 1` in every round).
- Converted with `machdep.tsc_freq`, the interval from `kern.proc.ptc` to the read overlaps clock 15
  within 1 ms in every round, on both threads; it does not match clock 4.

So `kern.proc.ptc` is the TSC value at process start, and clock 15 is the process time
`(rdtsc - kern.proc.ptc) / tsc_freq`. This confirms the hypothesis of the S32 note, section 3.11,
and defines the virtual TSC contract for M2t: per-process base fixed at start, monotonic counter,
clock 15 derived from it. The payload contrast run is still optional.
