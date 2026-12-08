# S35: Gnm compute queues (batches 9, 10 and 11)

Status 2026-12-08: implemented on `port/s35-compute-queues`, host-tested. Board build and a Little
Nightmares run are outstanding. Bead `op-1y2.22.9`.

## Why

Little Nightmares (UE4) maps a compute queue with `sceGnmMapComputeQueue`. The kernel answered
`ioctl 0xc030810d size 48: ENOTTY`, so the queue never existed. The graphics queue then waited
(`WAIT_REG_MEM` Equal 1) on fence slots 0x8853c7800 and 0x8853c7bf8 that only the compute ring
writes. The wait used up its poll budget and failed the submit. The other S35 batches cannot
remove this stall: the producer of the fence is missing.

## Evidence (READ, libSceGnmDriver.sprx 11.00, userspace only)

All offsets are into the module's text segment. The NIDs were computed from the names with the
usual suffix and match the module's export table:

| function | NID | offset |
|---|---|---|
| `sceGnmMapComputeQueue` | `29oKvKXzEZo` | 0x3cf0 |
| `sceGnmMapComputeQueueWithPriority` | `A+uGq+3KFtQ` | 0x3e10 |
| `sceGnmUnmapComputeQueue` | `ArSg-TGinhk` | 0x3f30 |
| `sceGnmDingDongForWorkload` | `byXlqupd8cE` | 0x3f60 |
| `sceGnmDingDong` | `bX5IbRvECXk` | 0x4020 (jump to 0x3f60) |
| `sceGnmSubmitDone` | `yvZ73uQUqrk` | 0x1720 |

### Map: `sceGnmMapComputeQueue(globalPipe, queue, ringBase, ringSizeInDw, readPtr)`

The public wrapper at 0x3cf0 checks its arguments before any ioctl:

| check | error |
|---|---|
| global pipe > 6 | 0x80d17000 |
| queue > 7 | 0x80d17001 |
| size not a power of two (`blsr`) | 0x80d17002 |
| ring not 256-byte aligned (low byte) | 0x80d17003 |
| read pointer not 4-byte aligned | 0x80d17004 |
| priority > 1 (priority form only) | rejected |

It derives `me = (global >> 2) + 1`, `pipe = global & 3`,
`log2 = floor(log2(sizeInDw))` (the loop at 0x3d90) and `vqid = 1 + queue + 8 * global`
(`lea 0x1(%r15,%rbx,8)` at 0x3d73). It calls 0x5a30, or 0x5bc0 for the priority form, and returns
`vqid`. It records `{ringBase, doorbell}` in its table at `0x10100 + 16 * (vqid - 1)`.

0x5a30 issues `ioctl(fd, 0xc030810d, &arg)`; 0x5bc0 issues `0xc030811a`. The 48-byte argument
is built on the stack at -0x60:

| offset | field | source |
|---|---|---|
| 0x00 | u32 me | 1..2 |
| 0x04 | u32 pipe | 0..3 |
| 0x08 | u32 queue | 0..7 |
| 0x0c | u32 vqid | 1..56 |
| 0x10 | u64 ring VA | 256-byte aligned |
| 0x18 | u64 read-pointer VA | 4-byte aligned |
| 0x20 | u64 doorbell base | global at 0x10500: the VA of the mmapped `/dev/gc` page |
| 0x28 | u32 log2 of the ring size in dwords | |
| 0x2c | u32 priority | 0xc030811a only; for 0xc030810d it is uninitialised stack |

Nothing is read back from the argument; only the ioctl result is used. On success, 0x5b1d
computes the queue's doorbell word: `base + 4 * (queue + 8 * (pipe + 4 * me) - 0x20)`, which is
`base + 4 * (vqid - 1)`. Two magic identities use `base + 0xf0` and `base + 0xec` (0x5ab4,
0x5af0). The public wrapper cannot reach them because their `me` values are not 1 or 2, so the
kernel rejects them. A debug table at 0x10508 is filled only when a debug area exists.

### Unmap: `sceGnmUnmapComputeQueue(vqid)`

0x3f30 does nothing for vqid 0. Otherwise it derives `me = ((vqid - 1) >> 5) + 1`,
`pipe = ((vqid - 1) & 0x1f) >> 3` and `queue = (vqid - 1) & 7`. 0x5d50 then issues
`ioctl(fd, 0xc00c810e, {u32 me, u32 pipe, u32 queue})`.

### Doorbell: `sceGnmDingDong(vqid, nextStartOffsetInDw)`

0x3f60 takes a mutex and calls 0x6910 (workload accounting). It then tests and clears the byte at
0x10040, which `sceGnmSubmitDone` sets (0x17a7, also 0x1919).

- **Byte set:** the first DingDong after each `sceGnmSubmitDone` calls 0x61a0. That function
  issues `ioctl(fd, 0xc010811c, {u32 me, u32 pipe, u32 queue, u32 offset})` and stores nothing
  itself, whether the ioctl succeeds or fails.
- **Byte clear:** every other call runs `sfence` (0x3ff4) and stores the u32 offset to the
  queue's doorbell word directly (0x4007).

So the doorbell ioctl is on the ordinary path, not debug-only as `s01-gpu-videoout.md` §4
assumed: the kernel must do the store itself.

## Design

### Kernel (`kernel/sys/compat/orbis/dev/gc/gc_queue.c`, `gc_queue.h`)

- The argument checks are plain functions in `gc_queue.h` (`orbis_gc_queue_id`,
  `orbis_gc_queue_map_check`) so host tests can call them. ASSUMED: the ring is 2^2..2^22
  dwords, at most 16 MiB, the largest ring the runtime snapshots.
- **Map:**
  - The doorbell word must lie in this file's own `/dev/gc` page as mapped by the caller (the
    VM entry's object is the file's RAM object) and must be GPU-W.
  - The ring must be GPU-R and the read pointer GPU-W, both checked with
    `orbis_graphics_range`.
  - The kernel zeroes the queue's doorbell word. ASSUMED: a new hardware queue starts at write
    pointer 0, and the page keeps the word of an earlier mapping.
  - It creates the runtime context if needed, sends `QUEUE_MAP` with graphics sx dropped, and
    records the queue per file: 56 slots, state free/busy/mapped.
  - A mapped identity gets EBUSY. Without opgpu the queue is recorded and nothing is sent.
- **Unmap:** sends `QUEUE_UNMAP` only to the context and epoch the queue was announced to. The
  slot is freed either way.
- **Doorbell ioctl:** the queue must be mapped and the offset below the ring size. A release
  fence and `suword32` follow. No message is sent: the runtime reads the word at its next service
  point.
- No memory is pinned or exported here. Ring, read pointer and doorbell page are ordinary
  GPU-visible process memory, and every submit exports them (`gc_pin` in `gc_exec.c`; the
  doorbell page has Sony prot 0x22, so it arrives with `attr` GPU-W). `gc_exec.c` is unchanged.

### Protocol (`graphics/protocol/SPEC.md`, amendment 2026-12-08)

`QUEUE_MAP` keeps its 48-byte layout. Its last field, never implemented before, is now
`u64 doorbell_va`: the process VA of the queue's doorbell word, instead of an offset into a
doorbell page. The runtime reads the word through the ordinary MAP table with GPU-W authority,
because the command processor consumes the word, not a shader. The other fields:

- `queue` = vqid;
- `pipe` = global pipe;
- `slot` = queue;
- `ring_log2` counts bytes (dword log2 + 2).

The new SPEC section "Compute queues" defines the service points, acquisition, the packet set,
read-pointer publication, waits, faults and fences.

### Runtime

`graphics/runtime/src/compute_queue.rs` (batch 9):

- `QueueMap::validate`. Unique (ctx, queue) and (ctx, pipe, slot); no fallback to another queue.
- `acquire` reads the doorbell (acquire fence). A write pointer at or past the ring size is a
  queue fault, never masked. It copies `[rptr, wptr)` modulo the ring into one immutable
  snapshot, joined across the seam.
- `publish_rptr` is a 4-byte release write.

`graphics/runtime/src/executor.rs` (batch 11):

- **Service points:** `Run::service_queues` runs the context's queues in queue order. It runs
  before each graphics submit, after its completion flush, and inside an unsatisfied graphics
  `WAIT_REG_MEM`. A context without queues returns at one map lookup, so the draw path is
  unchanged for Celeste.
- **Ring execution:** each queue runs on a nested `Run` in ring mode with its own `State`, the
  shared backing, sink and draw engine, at most 64 acquisitions per service. `ring_admit` is the
  MEC packet whitelist (SPEC lists it). Admitted packets then go through the graphics arms with
  their validation. `DISPATCH_INDIRECT` with a 64-bit argument address is turned into a direct
  dispatch after the drain, then runs through the batch 6 compute execution.
- **Yield and resume:** an unsatisfied ring `WAIT_REG_MEM` sets `yielded`; `Run::ib` rewinds to
  that packet and returns blocked. The frames (ring plus nested IBs) stay in
  `Queue::pending` until the next service.
- **Read pointer:** after every retired ring packet the ring frame's `resume` advances. The read
  pointer is published from it: precise for faults and yields. An `INDIRECT_BUFFER` counts as
  consumed once entered.
- **Graphics waits:** an unsatisfied graphics wait services the queues and polls again. It
  allows `Limits::queue_wait_rounds` (20 000) rounds without progress, sleeping
  `queue_wait_sleep_us` (50 µs) between them; progress resets the count, and a hard cap is 16x.
  It then fails with `Fault::UnsatisfiedWait`: address, last value, reference, mask, function and
  each queue's state. Without a mapped queue it fails at once. The wire code is still
  `BAD_PACKET`, so the kernel keeps the prefix and the context.
- **Queue faults:** they stop only that queue. They are logged and their read pointer stays on
  the faulting packet. No `ERROR` is sent and no later fence of the queue is written.

## Refusals that remain (each named in the fault text)

- On a compute ring:
  - draws and all graphics/context state;
  - `SET_SH_REG` outside `COMPUTE_*`;
  - CE packets and `INDIRECT_BUFFER_CONST`;
  - `EVENT_WRITE_EOP`;
  - `RELEASE_MEM` with an interrupt (a v1 `LABEL` has no queue identity, so the kernel would post
    the graphics event);
  - `CHAIN` out of the ring;
  - PFP-engine `WAIT_REG_MEM`/`DMA_DATA`, `WRITE_DATA` to a non-ME engine;
  - Type0/Type1 packets, and a packet crossing the doorbell write pointer.
- `EVENT_WRITE_EOS` and `CS_PARTIAL_FLUSH` stay refused here until `fix/s35-event-write` merges;
  this branch reuses the shared arm and does not duplicate it.
- The batch 6 limits apply to every dispatch: LDS, scratch, image stores and the others.

## Open risks

- **Kick latency.** A direct doorbell store is seen only at the next graphics submit or
  unsatisfied graphics wait. A title that waits on the CPU for compute output without submitting
  graphics work stalls; the reserved `DOORBELL` 0x33 would fix that.
- **Queue lifetime.** The kernel keeps queues per file, the runtime per context. Two `/dev/gc`
  files of one process mapping the same identity get the runtime's `BAD_MESSAGE`. The last close
  sends no `QUEUE_UNMAP`; `CONTEXT_DESTROY` at exit removes the queues.
- **Read-pointer start.** The read pointer is not written at map time; the first service that
  executes work publishes it.
- **Captures.** Captures and replay windows do not record `QUEUE_MAP`.
- **Wait cost.** An unsatisfiable graphics wait can hold the vhost worker for up to about one
  second (20 000 x 50 µs) before it faults.


## Review 1 fix (2026-12-08)

Review 1 listed four P1 findings and no P2 findings. Corrections:

- Compute labels now spend the same response label budget as graphics. The counter survives
  queue changes, acquisitions and wait/service rounds, and is checked before a store. Queue
  diagnostics keep their own delta; the response summary counts all labels.
- `Mappings`/`Backing` now expose scalar acquire reads paired with the existing release stores.
  The live RAM implementation validates all fragments and performs one aligned atomic 32- or
  64-bit load, refusing discontiguous or unaligned physical/host scalars before touching output.
  Doorbells use GPU-W authority; polled labels use GPU-R authority. Command/draw backing wrappers
  preserve these operations rather than falling back to byte copies. Observing new ring work
  also acquires CPU input freshness before fetching its bytes.
- Empty SUBMITs (no IBs, no flip) service compute work through the existing kernel FIFO/export,
  worker and runtime executor path. Map exports the queue's memory, and DingDong admits a kick
  before publishing its pointer. A capacity/gate failure therefore publishes no new pointer.
  Direct stores and compute-to-compute waits are serviced by a timeout task while queues are
  mapped, at most once per 10 ms (rounded up to a kernel tick). Polls reuse retained export plans,
  do not fault process pages or wait on VM/fork gates, and skip busy FIFOs/controls. No work or
  timer is added to contexts without mapped compute queues.
- Every mapped kernel queue retains its owning image. Explicit unmap and last GC-file close
  stop its watch and send QUEUE_UNMAP under the existing image-control/drain mechanism. Last
  close uses the retained image, including an inherited fd closed by another process. Process
  exit marks the image retired, drains both tasks, and destroys the runtime context; a later
  inherited-file close only releases its retained image, without a stale unmap.

Regression coverage: live maximum-event response with compute plus graphics and compute-only
kicks; multi-queue/wait-round label exhaustion; ordered doorbell accessor propagation; concurrent
32/64-bit scalar reads; empty-submit message replay; blocked unmap/remap and context destruction;
kernel DingDong kick and failed-admission pointer preservation; kernel timer kick, gate deferral,
last-close teardown and exit draining. C regressions are authored for supervisor execution on the
board. No C compilation or linking, VM or board run was performed for this fix on the Mac.


## Review 2 fix (2026-12-08)

Section B lists one P1 (direct-doorbell kicks omit post-ioctl GPU mappings) and no P2s.
The earlier timer used only cached exports, so a new buffer could fault a compute ring even
though a DingDong had succeeded before that buffer was mapped.

- The syscall adapter and timer now share `gc_pin_vm`, with explicit image, VM and credentials.
  Each FIFO retains its admitting image's VM and credentials; detach drains both tasks and
  retires exports/context before releasing those references outside graphics sx. VM/COW
  materialization uses the retained credentials rather than the taskqueue thread's credentials.
- Before each timer admission, reserve preparation ownership under graphics/aspace sx, refresh
  all GPU-visible mappings with the existing protection/COW/budget checks, then build the plan.
  The existing FIFO publishes MAPs before the empty SUBMIT. Cached pages are reused. Failed pin
  or plan preparation releases its owner and retries without sending a stale SUBMIT; any partial
  pins remain in the normal revocable cache. Fork, revocation and control gates still defer work.
- This supersedes Review 1's statement that polls never fault process pages. Newly mapped GPU
  memory must be faulted/pinned before it can be used. No timer is added to graphics-only images;
  the mapped-compute timer's scan/fault cost still needs measurement on the board.

C regressions extend the production admission/poll/plan/worker harness to cover two mappings
added after the last ioctl, MAP-plan publication before the modeled transport completion,
pin/plan failure with successful retry, gate deferral, and VM/credential lifetime through detach.
The production pin harness separately checks discovery of a new GPU-write extent in the retained
owner VM, unchanged GPU permissions, exclusion of CPU-only memory, and cached page accounting.
Concurrent harness doubles follow the explicit VM/credential API.

Mac validation: runtime Rust tests 655 passed / 218 ignored; vhost 64 passed / 3 ignored, both
with `RUSTC_WRAPPER= RUSTFLAGS='-C link-arg=-fuse-ld=lld' cargo test --offline`. Python AST and
five generated C harness sources checked. No C compilation/linking or C test execution was done;
board execution and kernel build remain required. No VM was started.

## Review 3 fix (2026-12-08)

Review 3 lists one P1 (doorbell work can outrun its mapping snapshot), with no P2s.
Refreshing maps before SUBMIT alone was insufficient: a direct store after the plan froze could
make any later acquisition execute work whose resources were absent from that plan.

The kernel now acquires each watched queue's write pointer **before** the graphics pin/plan
synchronization. The per-image watch retains each queue identity and doorbell VA. Atomic acquire
loads use the owning context's retained GPU-W pages through temporary kernel aliases, under the
same aspace lock and preparation owner. Missing cached doorbell pages are repinned from the
retained VM/credentials; the full scan still follows acquisition. The request retains the acquired
pointers with its immutable plan. The existing worker/FIFO publishes MAPs, then the previously
reserved `DOORBELL` (0x33), then SUBMIT. Graphics submissions and timer kicks share this ordering.
There is no new runtime thread or reverse mapping-fetch protocol.

DingDong supplies its ioctl pointer before pinning instead of acquiring the old shared word.
Admission publishes the shared word after successful preparation and before FIFO commitment;
a failed store admits no work, and failed preparation does not publish the pointer. The
admission-only path without an attached runtime still stores the word. Other queues in that
request use their acquired shared pointers as usual.

Each runtime queue starts with announced write pointer zero. Queue acquisition uses only that
announcement, across repeated acquisitions, graphics waits, post-submit service and resumed
blocked frames. No executor service point rereads a live doorbell. The next synchronized kick
announces later stores after exporting their resources. This deliberately replaces the older
late-live-doorbell behavior: a store during a running graphics wait is deferred to the next kick,
and cannot resolve that wait in the current SUBMIT. Board validation must check title scheduling
and the extra per-queue control-message cost. Kernel/runtime must be deployed together; older
queue captures without DOORBELL announcements need those announcements to execute ring work.
Capture-window queue-state seeding remains the pre-existing gap described above.

Regressions cover a newly published unmapped-buffer reference after a plan freezes, both on live
vhost and through message replay; resumption of an older blocked snapshot; a second acquisition
and post-submit service; next-kick mapping publication and successful rptr/fence progress; exact
DOORBELL framing; duplicate replay that cannot rewind a newer announcement; unknown identities;
and refusal to read the live word even through an atomic accessor. Existing queue tests now
explicitly model the kernel's acquisition/sync boundary. Re-enabling the old executor live read
makes the new regression fail with the reviewed `BadAddress` and permanently stopped queue.
The original late-live-doorbell test is superseded by the synchronization-bound regression.

The production C admission/poll/worker harness freezes a plan, then publishes a new GPU mapping
and direct doorbell. It checks that the worker sends the old acquired pointer, and the next poll
exports the mapping before announcing/completing its work. It also checks the ioctl override,
failed admission and failed shared-word store. Queue and concurrent harness doubles follow the
updated watch/kick API. These C sources were generated but not compiled or executed on the Mac.

Mac validation (only affected Rust crates), using
`RUSTC_WRAPPER= RUSTFLAGS='-C link-arg=-fuse-ld=lld' cargo test --offline`:

- `graphics/runtime`: **660 passed, 0 failed, 218 ignored**.
- `graphics/transport/vhost`: **65 passed, 0 failed, 3 ignored**.
- rustfmt checks pass for changed runtime Rust files; protocol/ping keep their established compact
  style. Python AST parsing and generation of admission, concurrent, real-DCE, copying-fork and
  queue C sources pass. `git diff --check` passes.
- The negative-control test exits 101 with `BadAddress { reason: "unmapped" }` at the new buffer.
- Existing warnings: unused `import_gpu` in draw.rs and future incompatibility in `block` 0.1.6.
  The empty wrapper bypasses the sandbox-incompatible configured sccache, retaining requested
  linker flags. Logs are `/private/tmp/op-s37/s35-review3-{runtime,vhost}-tests.log`,
  `s35-review3-focused.log`, `s35-review3-doorbell-tests.log` and
  `s35-review3-negative-control.log`; uncompiled C is in `s35-review3-c-sources/`.

No C compiler/linker, C executable, VM, board, commit, push or Dolt sync was run. Native kernel
build, C host suites and title/gate/performance checks remain the supervisor's board work.
Beads operations cannot open the shared database (`openat LOCK: operation not permitted`);
no issue was changed or closed. The supervisor must record these results in `op-1y2.22.9`.

## Review 4 fix (2026-12-08)

Review 4 A lists one P1: a compute producer published after the graphics submission's pointer
capture could not unblock that submission. Part B lists no P1/P2 findings. This supersedes Review
3's scheduling limitation above: synchronized late announcements can now resume that same submit.
No live-doorbell read was restored.

The live executor reuses the compute ring's blocked-frame mechanism for graphics memory waits.
It retains the original acquired roots, nested frames and packet positions, completed-root flags,
summary, acquisition/event budgets and fault trace. Available compute work is serviced first;
when the wait still does not hold, the lane is released without ERROR or SUBMIT_COMPLETE. Draw
publication is drained at that boundary, and preparation caches are ended/restarted across the
suspension so late producer writes cannot inherit an old preparation epoch. Synchronous replay
keeps its existing bounded service-round failure behavior.

The live session retains the original command head and request reservation. MAP additions and
DOORBELL updates may pass it, while other commands of that context remain behind it. A successfully
announced pointer schedules a single resumption of producer service and the saved graphics wait.
With no update, the runtime waits for ingress or one absolute one-second deadline; it has no
periodic wait retry or sleeping executor loop. The deadline starts at the first blocked memory
wait and is never renewed by updates or stop/resume. On expiry the saved execution is tested again
and an unsatisfied wait produces the existing diagnostic ERROR. Prefix labels are delivered once;
the terminal cached result includes them for duplicates, and terminal events precede returning the
original head. Other contexts can execute while the graphics context is blocked. Reset discards
retained work with the old epoch.

The kernel timer no longer skips every occupied FIFO. During the worker's synchronous SUBMIT
wait it acquires fresh pointers, refreshes the retained owner's mappings and publishes MAPs then
DOORBELLs beside that waiter, without another SUBMIT. Graphics sx protects an awaiting/publishing
handshake: the timer cannot overlap the worker's initial MAP/bell publication, and retirement
cannot overtake a timer publication. Its temporary preparation owner is released on every path;
publication errors feed the original worker's failure/retirement policy. A publication generation
supersedes older queued pointer snapshots, preventing those requests from later rewinding a ring.
Full admission capacity and a control draining the accepted head do not block its producer updates;
VM/fork mutation gates still defer the timer. A separate one-thread taskqueue services timers so
all eight synchronous SUBMIT workers can wait without starving their producers. Detach drains
that timer queue before releasing the retained VM/credential authority.

Three CPU-only live-queue regressions cover graphics waiting before compute's doorbell, a newly
mapped producer buffer, resumption inside a nested IB, command-byte recycling after acquisition,
exactly-once prefix and final fences, completion identity, ordered later controls, duplicate
requests, lack of polling without ingress, a fixed timeout across unchanged updates and stop/resume,
short ERROR receives, retained/replayed command heads, reset and another context's progress.
Disabling the graphics yield path makes the late-producer test fail (exit 101), reproducing
UnsatisfiedWait instead of retaining the graphics wait.

The production C admission/worker regression publishes a new buffer and direct doorbell inside an
active SUBMIT transfer, with another older kick queued behind it. It checks immediate MAP-before-bell
publication without another SUBMIT, unchanged FIFO/owner counts, released timer ownership and
suppression of the queued stale snapshot. Host doubles distinguish the timer queue from the
submit-worker queue. These sources were generated but not compiled or executed on the Mac.

Mac validation, only `graphics/runtime`:

- `CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2 RUSTC_WRAPPER= RUSTFLAGS='-C link-arg=-fuse-ld=lld' cargo test --offline`:
  **663 passed, 0 failed, 218 ignored**. The first full run with two regressions also passed
  (662 passed); the final run includes the independent-context/head-replay regression.
- The negative-control test fails as expected with the resume path disabled. It was restored
  before the passing full run. Changed Rust files pass rustfmt; `git diff --check` passes.
- Python AST parsing and generation of admission, concurrent, real-DCE and copying-fork C harnesses
  pass. These checks make no C syntax or execution claim.
- Existing warnings: unused `import_gpu` in draw.rs and future incompatibility in `block` 0.1.6.
  The empty wrapper bypasses sandbox-incompatible sccache. A rebuild hit filesystem exhaustion;
  regenerable runtime incremental caches were removed, then the final suite ran with incremental
  compilation disabled and two build jobs to bound space use.
- Logs: `/private/tmp/op-s37/s35-review4-runtime-tests.log`,
  `s35-review4-regression.log`, `s35-review4-negative-control.log`, `s35-review4-focused.log`.
  Uncompiled C sources: `/private/tmp/op-s37/s35-review4-c-sources/`.

Supervisor board validation must run the C admission/concurrency/queue suites and native kernel
build, then exercise graphics WAIT -> later direct compute doorbell -> compute label -> original
graphics fence, including a new mapped buffer, queued ioctl kicks, eight occupied submit workers,
control/teardown, timeouts and mapped-queue cost. Kernel and runtime must be deployed together.
No C compiler/linker, C executable, VM, board, commit, push or Dolt sync was run here. Beads prime,
show and notes update remain blocked by `openat LOCK: operation not permitted`; no bead was changed
or closed. The supervisor must record these results in `op-1y2.22.9`.

## Review 5 fix (2026-12-08)

Review 5 B identifies two P1s and no P2s. The Review 4 timer publisher still met the
transport's same-context retirement barrier, so its MAP/DOORBELL could not reach a retained
SUBMIT. Separately, the live executor reduced graphics' CPU wait budget from 1,024 observations
to one and faulted immediately when no compute queue was mapped. Review 4's claims of complete
late-producer progress and no periodic retry are superseded here.

The ownership model was recorded in the external handoff before implementation. Each stream
owns its blocked WAIT_REG_MEM: compute retains its frame/read pointer, graphics retains the
original SUBMIT, command snapshots, precise position, budgets and final-fence ownership. Producer
service publishes compute labels and rechecks the same condition. Graphics keeps its configured
CPU acquire-poll budget; an unsuccessful live wait can suspend regardless of queue presence.
Synchronized doorbells and scheduled 1 ms wakes retry it, so CPU stores require no ingress
message. Those wakes never acquire newer live doorbell pointers. One absolute one-second live
deadline is preserved across retries and stop/resume; synchronous execution retains its existing
poll/service bounds. Invalid controls/addresses may fault the owning stream; compute faults stay
local. Neither queue absence nor a faulted compute producer proves that a CPU cannot release a
memory wait, and neither causes premature live ERROR.

`Run::wait_memory` now holds the CPU polling, compute yield, producer-service and graphics
suspension/timeout policy together; `wait_ready` is the single scalar acquire/comparison path.
This replaces the duplicated live/replay service loops and removes live graphics' one-poll
shortcut and unconditional no-queue fault. The session schedules timer wakes through the existing
backend deadline API. Each timer-ready context is retried once per backend pass, while a fresh
doorbell can make it ready again immediately: several expensive CPU waiters cannot monopolize
the worker and starve ingress. Prefix/final fences and original completion identity remain owned
by the original request.

The transport admission predicate now permits ordered MAP/DOORBELL updates past a published
same-context SUBMIT. It keeps that SUBMIT's original outstanding record and callback, serializes
additional SUBMITs and other controls until retirement, and preserves unpublished predecessor
capacity reservations. Batch publication uses available command slots and drains between chunks;
requiring all 16 slots together would still deadlock beside a retained head. A publishing record
reserves order until the entire batch is sent, keeping MAP sequences contiguous and preventing a
bell or younger request from overtaking an unfinished batch. Any partial publication failure or
capacity timeout fails the connection closed, retaining published storage until reset. Published
MAP chunks use the execution budget while draining GPU work. Producer MAP/bell requests have no
submit identity, so LABEL routing still has exactly one possible SUBMIT owner; ERROR routing still uses the command sequence. No GC timer
special path, second SUBMIT, fabricated label or early completion was added.

Regressions:

- An authored CPU release on the second and final configured graphics polls succeeds in both
  live and synchronous execution without compute mapped; the original trailing fence and
  SUBMIT_COMPLETE execute. Against the original executor plus this test, it fails with the exact
  reported immediate `UnsatisfiedWait` (negative-control exit 101).
- A live CPU release after suspension completes without any doorbell, with or without a mapped
  compute queue. An unsuccessful scheduled wake preserves the absolute deadline; no-queue expiry
  produces ERROR only at that deadline, retaining the completed prefix and omitting the final
  fence. Three slow waiters also reach their waits without starving ingress or timing out early.
- The C concurrency harness calls production `opgpu_transport_call`, admission, receive and
  used-ring reaping. Same-context two-MAP and maximum 16-MAP batches publish while SUBMIT remains
  outstanding; the maximum batch drains its first 15 MAPs to publish the final one. Its later
  doorbell waits for every MAP, then publishes before SUBMIT retirement. Producer
  labels route exclusively to the original SUBMIT. A subsequent destructive control remains
  blocked until that SUBMIT's real terminal completion. This directly covers the restriction
  missing from the earlier GC send-double regression. The source is generated but uncompiled
  and unexecuted on the Mac; native validation remains required.

Validation on the Mac (only affected Rust crate `graphics/runtime`):

- `RUSTC_WRAPPER= RUSTFLAGS='-C link-arg=-fuse-ld=lld' CARGO_TARGET_DIR=/private/tmp/op-s37/queues-target CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2 cargo test --offline`:
  **667 passed, 0 failed, 218 ignored**. The first full run before the timer-fairness regression
  passed 666/0/218. The restored full run includes the original late-compute producer, retained
  frames, duplicate/head, timeout and independent-context tests.
- The CPU-poll regression fails against the original executor with exit 101 and the exact
  `UnsatisfiedWait` diagnostic; the fixed executor was restored before the passing runs.
- Both changed Rust files pass rustfmt; `git diff --check` passes. Python AST parsing and both
  production transport C harness source generations pass without any compiler or executable.
  The existing GC rollback tests now model fully occupied slots to retain their unpublished
  refusal/retry coverage; maximum-batch partial-capacity progress is tested with a real head.
- Logs: `/private/tmp/op-s37/s35-review5-runtime-tests.log`, `s35-review5-memory-waits.log`,
  `s35-review5-negative-control.log`, `s35-review5-timer-fairness.log`.
  Generated, uncompiled C: `/private/tmp/op-s37/s35-review5-c-sources/`.
- Existing warnings remain: unused `import_gpu` in draw.rs and future incompatibility in
  `block` 0.1.6. The empty wrapper bypasses sandbox-incompatible sccache.

Supervisor native validation: run `python3 tests/orbis/test_opgpu_batch.py` (including real
transport concurrency, rollback and both late-producer batch sizes), the GC queue/admission and
existing concurrency/scanout/boot/DCE suites, then the native kernel build and gate. Exercise a
late direct compute doorbell with new mappings while the original graphics SUBMIT waits, including
16 discontiguous fresh mappings, and verify its original trailing fence. Also check CPU-produced
waits without compute, multiple blocked contexts, controls/close/exit, bounded timeouts and polling
cost. No C compilation/linking, C test executable, VM, board, commit, push or Dolt sync was run.
Beads prime/show/notes remain blocked by `openat LOCK: operation not permitted`; no bead was
changed or closed. The supervisor must record these results in `op-1y2.22.9`.
