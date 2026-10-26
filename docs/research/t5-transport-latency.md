# T5 transport latency — op-xe1.3

## Scope and evidence

Analysis of `~/src/orbkit-dev/obj/s24/runs/r89-nodraw`, against branch
`t5/transport-latency` starting at `5c9a9d0`. No real S24 run was performed
for this change. The kernel still transports opaque IB descriptors and holds
exports; only the host runtime reads/interprets PM4 and performs GPU writes.

Labels used below:

- **OBSERVED**: directly counted or timed in these artifacts.
- **CODE**: established by the implementation, not a measured runtime breakdown.
- **INFERRED**: explanation consistent with the observations and code.
- **UNKNOWN**: these artifacts cannot establish the answer.
- **TESTED**: synthetic host or focused VM validation of this change.

Primary inputs are `gpu-phases.txt`, `opgpu-backend.log`, `gpu-captures.json`,
`gpu-ipc-summary.json`, `stacks.txt`, `trace.txt`, and `terminal.txt`.
`final.txt` additionally supplies the ShellUI thread inventory and kernel
stacks; the dedicated `stacks.txt` contains only compositor and ShellCore
snapshots. `opgpu-launch.json` records the backend invocation and custom QEMU.
`kevents.txt` supplies the delivered event identities.

**OBSERVED — unequal observation windows.** `gpu-phases.txt` has 8,163
complete four-phase samples, all PID 1400 (`GnmCompositor.elf`), submit IDs
1–8163. Their timestamps span 14,947–337,196 ms; the trace spans
319–337,205 ms. The backend log has 51,812 executions/completions, all context
2, with IDs through 51812. The backend remains alive during later snapshot
collection, after the main 300-second wait. Do not divide 51,812 by 300 to
claim measured throughput, or combine the two populations into one latency
distribution. There are no observer error/drop diagnostics in the supplied
GPU/IPC summary; reduced DTrace buffer-size notices are not drop notices.

**OBSERVED — restart accounting.** The task's report says 22 relaunches.
Within this trace there are 12 `eboot.bin` exec-success records and 11 exits;
the terminal contains 12 `launchApp(NPXS20001)` lines and 55 `SHELL UI FREEZE`
messages. Eleven `Initialized PGraphicsDevice` lines include seven with
pointer zero. These counters describe different events and windows; the
artifacts do not independently establish 22 completed relaunches.

Input fingerprints (SHA-256):

| File | Digest |
| --- | --- |
| gpu-phases.txt | `075d92bf1a9d60060bbfbf3806c31241c5f8995c5ab78a79c7127c36bfabdda6` |
| opgpu-backend.log | `4d7d058544382713d4a5e01f1065e1f721b4a002a5b3ddede32e3cb2ee490bea` |
| trace.txt | `f3d7aecb2864332ed8dd1026cd756950663e45ee479599e351c853814e27fba9` |
| final.txt | `2d787d2ad4d04707b4934eed64eb2878b27265a2adc9b540c3168125a4e18c71` |

## Phase distributions

**CODE — definitions matter.** In `gc_exec.c`, `export` brackets `gc_pin`
(including fault/COW/hold work). `transport` brackets **the MAP loop**, not
the SUBMIT exchange. `execute` brackets the synchronous SUBMIT call, including
waiting for host `SUBMIT_COMPLETE` and routing LABEL events. `complete`
brackets DCE finalization and release of the aspace admission gate. Time
waiting for admission, context creation, and time between submits is outside
these four phase measurements. All guest measurements include scheduling
and TCG effects; `execute` is not host execution time alone.

**OBSERVED.** Units below are microseconds; quantiles use nearest rank
(`sorted[ceil(q*n)-1]`). Each row has n=8,163, PID 1400, TID 100224.

| Phase | Min | p50 | p90 | p95 | p99 | p99.9 | Max | Mean | Sum (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| export | 3 | 6 | 11 | 17 | 36 | 23,121 | 11,887,846 | 5,692.03 | 46.464 |
| transport (MAPs) | 0 | 2 | 5 | 8 | 23 | 1,618,375 | 32,399,755 | 15,743.07 | 128.511 |
| execute (SUBMIT RTT) | 334 | 573 | 857 | 1,027 | 1,470 | 3,029 | 6,589 | 627.09 | 5.119 |
| complete | 1 | 4 | 9 | 14 | 29 | 97 | 230 | 5.31 | 0.043 |

| Phase | >1 ms | >100 ms | >1 s |
| --- | ---: | ---: | ---: |
| export | 17 | 5 | 4 |
| transport | 17 | 17 | 17 |
| execute | 462 | 0 | 0 |
| complete | 0 | 0 | 0 |

The rare MAP bursts dominate the measured sums. Four matching export/transport
outliers occur on submits 217 (10.445/32.400 s), 943 (11.409/24.698 s),
1684 (11.493/24.798 s), and 2416 (11.888/25.167 s). The first submit's MAP
transport is 2.129 s. The median and p99 describe cached exports and must not
be used to dismiss these cold/export-growth stalls.

Per-process coverage is explicit:

| Process | Phase samples | Interpretation |
| --- | ---: | --- |
| GnmCompositor, PID 1400 | 8,163 per phase | Distribution above |
| ShellUI (`eboot.bin`), PIDs 1406, 1476, 1527, 1579, 1632, 1647, 1662, 1677, 1692, 1707, 1722, 1862 | 0 | No phase distribution; no observed GC submits |
| SceShellCore, PID 1401 | 0 | No observed GC submits |
| SceSysAvControl, PID 1365 | 0 | DCE traffic, no observed GC submits |

**OBSERVED — host execution.** The separate 51,812-sample context-2 host
distribution is min 142, p50 226, p90 257, p95 282, p99 340, p99.9 524,
max 3,940 us; total 12.114438 s. This timer includes runtime sink packet
logging inside execution, but excludes subsequent event formatting/output,
capture observation before execution, and transport/guest scheduling.

Reproduce guest quantiles without depending on terminal summaries:

```sh
python3 - <<'PY'
from collections import defaultdict
from pathlib import Path
from math import ceil
import re
p = Path.home() / 'src/orbkit-dev/obj/s24/runs/r89-nodraw/gpu-phases.txt'
groups = defaultdict(list)
for line in p.open():
    m = re.fullmatch(r'\s*\d+ (\d+) (\S+) gpu-phase phase (\w+) submit \d+ us (\d+) tid \d+\n', line)
    if m:
        groups[m[1], m[2], m[3]].append(int(m[4]))
for key, values in groups.items():
    a = sorted(values)
    print(key, 'n', len(a), 'min', a[0], 'quantiles',
          [a[ceil(q*len(a))-1] for q in (.5, .9, .95, .99, .999)],
          'max', a[-1], 'sum_us', sum(a))
PY
```

## Where transport time goes

**CODE — serialization.** There is one split virtqueue for the whole device.
The original driver has one command slot, 32 preposted receives on the
observed 64-entry ring, and `sc->run` held across the complete call.
`gpu_busy` separately serializes submits/revocation within an aspace.
Every physically contiguous export run gets a separate MAP command, kick,
host processing, used-ring return, guest interrupt/rearm/wakeup, and next
command. The driver has at most one live command device-wide, regardless
of how many receive descriptors it has posted. A ring size of 64 is not a
64-submit pipeline.

**OBSERVED — notifications.** Launch arguments have no `--poll`; EVENT_IDX
is negotiated. The last backend statistics line reports 778,629 descriptors
served, 467,750 kicks, and 362,215 interrupts. These are whole-log counters,
including RX and display traffic, not SUBMIT counts or per-phase counters.
The recorded driver waits in `opgexec`; its live path always sleeps/rearms
and uses a roughly 10 ms fallback wakeup. The ping `wait` sysctl only
changes the benchmark path, not live submission behavior.

**CODE — polling.** The backend normally arms `avail_event` and waits on
the kick fd, with a 200 ms poll timeout as a fallback. `--poll` instead
busy-polls the avail ring and suppresses normal guest kicks. This option
does not remove the original one-command or completion serialization and
can compete with TCG vCPU threads for host CPU. Neither the guest's 10 ms
fallback nor the host's 200 ms fallback proves a missed kick occurred in
this run. **UNKNOWN:** no timestamped kick-to-service, scheduler, queue
occupancy, or IRQ-latency trace exists to allocate the 128.511 s among those
causes quantitatively.

**CODE — host MAP service.** `Mappings::map` scans the context's mappings
for overlap and sorts the vector after insertion; `spans` also searches
linearly. Those operations can add service cost as the export set grows.
The run has no per-MAP host timing or map-count time series, so neither
their share of the tail nor a reason to attribute it all to notification
overhead is established. Publication batching leaves those algorithms
unchanged; this is a limit on the expected improvement.

**CODE — SUBMIT return.** A used SUBMIT descriptor is not completion.
The submitting syscall returns only after matching `SUBMIT_COMPLETE` (or
ERROR); its stack-local callback target is valid only during that call.
The pages, process/image owner, DCE token, and revocation gate remain owned
until then. **INFERRED:** an asynchronous pipeline could improve other
workloads, but removing this wait alone does not fix the measured MAP-loop
tail. It would require durable callback/process ownership, outstanding
submit tracking, ordered flip completion, and draining on exit/exec/revoke.
That larger lifetime change is not justified as this patch's first fix.

**OBSERVED — logging.** `opgpu-backend.log` is 84,696,333 bytes. It contains
310,852 LABEL lines (36.85 MB), 103,619 shared-memory barrier lines
(17.39 MB), 51,807 skipped-draw lines (8.17 MB), 51,812 execution timing
lines (2.94 MB), 51,812 completion lines (4.48 MB), and 53,655 flip event
lines (5.67 MB), plus display commands and transport diagnostics. Routine
formatting and stdout writes run on the queue worker. **UNKNOWN:** their
exact wall-time cost is not instrumented; 85 MB does not prove seconds
spent blocked on disk. The earlier host execute timer excludes event-line
output, so it cannot measure total logging cost.

**CODE/INFERRED — TCG and pinning.** This macOS launch uses the custom
QEMU with TCG, 8 vCPUs, 4 GiB RAM. Faulting and COW-resolving export pages,
per-MAP guest syscalls/wakeups, scheduler work, and software interrupts all
run through emulation. `gc_pin` includes expensive first-export page work
and runs under the graphics lock; batching MAPs cannot remove that 46.464 s
export component. No host CPU profile or page-fault accounting was recorded,
so TCG's percentage of either tail remains **UNKNOWN**.

## ShellUI: what actually waits

**OBSERVED — no own GPU workload.** Every observed `gpu-submit`, IB capture,
and four-phase sample belongs to PID 1400. The capture JSON's other PIDs
are DCE-only (1365: 3,507 records; 1401: 1); PID 1400 has 4,096 bounded IB
records and 588 DCE records. The kevent artifact has 8,163 deliveries, all
filter -14, ident 0x41, to the compositor. There are no ShellUI GC submits,
own EOP deliveries, or `gpu-flip` records in the observation window.
This is bounded-observation evidence, not proof about code never reached
outside that window. Creating a PGraphicsDevice does not imply a GC submit.

**OBSERVED — compositor replies on the main thread.** First ShellUI PID
1406/TID 100199 writes a 16-byte header and 28-byte body on connection 222
at 26,584 ms, then blocks reading a 16-byte reply until 28,751 ms: 2,167 ms.
The next 4,280-byte read completes at 28,753 ms. Corresponding startup
reply reads take 1,471 ms for PID 1476, 1,552 ms for PID 1527, 1,757 ms for
PID 1579, and 1,824 ms for PID 1632. The IPC summary reports 261 completed
operations, 5,472 captured bytes, and zero outstanding observed operations.
Payload capture is bounded (64 bytes per record); these numbers establish
round-trip waits, not decoded compositor protocol semantics or a permanent
unanswered request. The long first reply completes just before the first large export/MAP
burst (submit 217, export starts about 28,752 ms and ends at 39,197 ms;
MAPs finish at 71,597 ms). Its 2,167 ms wait cannot be attributed to that
later burst. **INFERRED:** later export contention can delay compositor
progress, but a causal link to the heartbeat failure is unproven.

**OBSERVED — snapshots and their limits.** `stacks.txt` shows compositor
TID 100224 sleeping in `opgexec`, event handler 100233 in `kqread`, and its
camera thread in `nanslp`. It has no ShellUI user stack. `final.txt`'s
later PID 1722 inventory identifies `SceShellUIMain` TID 101169 running
(priority 163) and `SceShellUIVideoOutE` TID 101459 asleep in `kqread`.
Other workers are in condition-variable, semaphore, event-flag, IPMI, or
input/event waits. No named render thread is identifiable in that inventory;
the video-out event thread must not be relabeled as one. Snapshot collection
and trace termination are not atomic (PID 1722 subsequently exits at
328,369 ms and PID 1862 starts). **UNKNOWN:** ShellUI main's precise user
instruction, the identity/stack of its render thread in earlier instances,
and the dependency preventing heartbeats. No evidence here supports stating
that its main/render thread is blocked on its own SUBMIT_COMPLETE/EOP.

**CODE — display distinction.** DCE vblank uses a guest timer, separate
from the host synthetic display tick. Backend FLIP_DONE is a distinct event
and has its own tuple validation. A video-out thread in `kqread` can simply
be waiting for display events; with no ShellUI flips/EOPs observed, it does
not establish a flip/vblank deadlock. The compositor's successful EOP
deliveries likewise do not prove ShellUI received a heartbeat-producing
compositor response or rendered a frame.

## Change selected by the evidence

1. Batch up to 16 independent, unchanged v1 MAP frames on separate readable
   descriptors, notify once, and drain all published heads before returning.
   Keep receive capacity reserved. Match ERROR against every sequence in
   the active batch, including wrapping sequences. Reject malformed batches
   before publication. A partial enqueue or timeout makes the transport
   dead until reset; published buffers and uncertain page holds remain
   retained. Every attempted extent remains included in revocation.
2. Keep the existing synchronous SUBMIT/event ownership and VM lifetime
   barriers. Cached submits allocate no MAP batch buffer. No kernel PM4
   reads, PM4 decoding, or synthetic completion is introduced.
3. Default host logging uses cumulative command/submit/event/error/packet
   counts, queue high-water mark, execution sum/max, and a fixed eight-bucket
   execution histogram. Emit a summary every 4,096 executed commands and
   on stop/reset. Error detail has an eight-message connection budget.
   `opgpu vhost ... --verbose` restores packet/event/display/timing lines.
   Counter bounds do not limit delivery or replay of protocol events.
4. Expose `dev.opgpu.0.live_commands`, `live_batches`, and `live_max_batch`
   to distinguish actual publication depth from ring capacity. Both modules
   must be rebuilt together because the private transfer KPI gained a count.

The change targets export round trips and routine queue-worker I/O. It does
not claim a ShellUI freeze cure or a reduction in page-fault/COW work without
a new S24 run; such a run is explicitly excluded from this task.

## Validation

**TESTED — host checks.** Run from this worktree:

```sh
python3 -m unittest discover -s tests/orbis -p 'test_*.py'
python3 -m unittest discover -s tools/contracts -p 'test_*.py'
python3 tools/contracts/contracts.py check
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml
RUSTC_WRAPPER= cargo clippy --offline --all-targets --manifest-path graphics/runtime/Cargo.toml -- -D warnings
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/transport/vhost/Cargo.toml
RUSTC_WRAPPER= cargo clippy --offline --all-targets --manifest-path graphics/transport/vhost/Cargo.toml -- -D warnings
git diff --check
```

The Orbis host suite runs 709 tests successfully, with eight environment or
optional-input skips. The contracts unit suite passes 117 tests. The contracts
check passes against 365 syscalls, 39 structs, the locked orbdata/orbsdk, and pinned FreeBSD.
Runtime cargo tests pass 37 cases (one private-capture test intentionally
ignored); transport cargo tests pass 23 cases. Both clippy invocations pass
with warnings denied. Host tests execute production publication/wait and RX
code under ASan/UBSan: batch publication before first kick, draining despite
an early error, sequence wrap, prepublication rejection, partial enqueue,
timeout, event ownership, duplicate/late events, and export revocation.

**TESTED — focused custom-QEMU VM, production backend, default logging.**
Modules built using `tests/vhost/build_nodraw.py`, with captured pinned
compiler flags and existing generated headers; FreeBSD source, pins, and
the shared base image were read-only. The VM uses a scratch qcow2 overlay,
custom `~/src/orbkit-dev/qemu-vhost/bin/qemu-system-x86_64`, TCG, 8 vCPUs,
2 GiB shared guest RAM, and inherited socketpair transport (no host network
listener). No firmware or real S24 workload is launched.

```sh
python3 tests/vhost/build_nodraw.py --out /tmp/t5-latency-pass/modules
RUSTC_WRAPPER= cargo build --offline --bins --examples --manifest-path graphics/runtime/Cargo.toml
python3 tests/vhost/run_nodraw.py --out /tmp/t5-latency-pass --skip-build --socketpair
```

The focused guest passes: no-device/native refusal, PING, actual host-written
labels and timestamp, interrupt selector silence/delivery, EOP ownership,
private COW coherence, fork/exec retirement, concurrent unmap/replacement,
shape validation, independent vblank, token/flip ordering, display context
isolation, and final live-device PING. `live_max_batch=16`; host queue
high-water mark is also 16. Backend output is 12 lines rather than routine
per-packet/per-event output. Errors remain eligible for bounded detail;
the quiet-log verifier explicitly distinguishes those from routine events.

The new `gc_exec bench` fixture maps 64 disjoint GPU-visible extents, performs
an initial submit, then measures 256 cached submits, each followed by a real
EOP and duplicate-event check. It requires initial completion <2 s, warm
p99 <50 ms, and >50 submits/s; a failure fails the focused VM run.

| Synthetic VM | Initial export + submit/EOP (us) | Warm p50 | Warm p99 | Warm max | Warm mean | Submits/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Original GC MAP loop, current quiet host | 35,289 | 215 | 296 | 1,108 | 223 | 4,484 |
| Batched MAP loop, current quiet host | 17,721 | 217 | 604 | 1,156 | 241 | 4,140 |

The comparison module was built in `/tmp/t5-baseline` by replacing only
`gc_exec.c` with `git show HEAD:kernel/sys/compat/orbis/dev/gc/gc_exec.c`,
using the same current private header/transport, compiler flags, and quiet
host. Its `live_max_batch=1` and host queue high-water mark is 1. All guest
checks passed; its log was revalidated after correcting the verifier to
allow a bounded ERROR from the intentional unmap race. This isolates the
MAP publication change from logging, but these are single samples, not a
controlled benchmark campaign. The initial operation was about 2x faster;
warm results show noise and no demonstrated improvement. These small
synthetic timings do not predict a new S24 tail or heartbeat outcome.

**TESTED — observer reliability.** The first extended lifetime run passed
guest assertions but failed observer validation on 198 DTrace drops during
the throughput burst. The focused script now drains at 100 Hz; validation
still rejects any drops/faults instead of accepting incomplete evidence.

The rerun in `/tmp/t5-latency-lifetime-pass` passes, with no observer drops
or faults, using the same modules and the test-only extended WAIT-budget
backend. It validates sibling mmap progress during an in-flight submit,
unmap waiting until completion, unchanged MAP reuse, replacement memory
without late writes/events, actual EOP copyout, and verbose
LABEL/SUBMIT_COMPLETE/FLIP_DONE ordering. Its benchmark records initial
19,594 us, warm p50 406 us, p99 978 us, max 1,336 us, mean 432 us, and
2,313 submits/s. Observer/verbose overhead and the extended WAIT fixture
make this a correctness run, not a production-backend performance comparison.

```sh
# Copy the already built module directory into the fresh output directory first.
python3 tests/vhost/run_nodraw.py --out /tmp/t5-latency-lifetime-pass --skip-build --socketpair --verbose --lifetime-tests
```

All changes remain uncommitted. No Beads command, real S24 run, remote
sync, architecture/ADR edit, pin/build-patch edit, or FreeBSD-source write
was performed.

## S24 r90-nodraw (2026-10-26)

MEASURED: compositor phase maxima complete 0.9 ms, execute 19 ms, export 12.1 s, transport 22.6 s.
ShellUI heartbeat warnings: r82/r87 (no opgpu) 10 "SHELL UI FREEZE" and no relaunch; r88 20 and 2
relaunches; r89 55 and 22; r90 55 and 28. The warnings predate the executor: ShellUI's heartbeat to
ShellCore fails independently of GPU work (ShellCore logs `sceApplicationSignalShellCoreHeartBeat()
returned 0x80020039` in earlier runs); with the executor ShellUI gets far enough to be relaunched.
Next: the heartbeat path (T2 bead).
