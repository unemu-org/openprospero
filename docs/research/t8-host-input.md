# T8 host keyboard input review (op-hdt.7, slice 1)

2026-11-05. Branch `t8/host-input`, current-main implementation using the
unmerged S27 design and selected code from `97cf1f41` and `b22f3a96` as reference.
This is a review of the new code in the existing target transport, not a claim
that the S27 branch was reviewed or merged. Owner decision D3 was pending at this review;
it was approved on 2026-11-23 (see the port section below). Architecture and ADR files were
not edited.

## Scope and decisions

The existing opgpu device, connection and runtime carry optional input revision
1 on queue 1. Queue 0 and its feature-disabled peers retain their contract.
One paired poll/state frame contains attachment and the admitted button mask;
there is no raw HID report, host-selected jail, extra daemon, device or socket.
The input family extends the existing versioned protocol because this is
already the guest/runtime boundary (ADR-010); it does not create another
protocol or file format. The additional host queue worker and guest kernel
thread are required to deliver input independently of a blocked draw executor.

Keyboard is the sole production host source in this slice. It is disabled by
default and enabled with `--window --pad-input keyboard`. Arrows are D-pad,
Enter/X cross, Backspace/C circle, Escape/P PS, F8 attach, F9 detach. The first
mapped press publishes neutral attachment before the press. Aliases have
independent pressed state; repeats do not append edges. Focus loss releases
buttons; close and teardown disconnect. No controller API, status overlay,
F1, signal change, Vulkan progress counter or explorer change is included.

## Findings and disposition

Line references below describe this worktree's reviewed code.

| ID | Weight | Finding / evidence | Disposition |
|---|---|---|---|
| T1 | design | READ `graphics/transport/vhost/src/lib.rs:130`: the graphics executor mutex cannot service input while a draw owns it. READ S27 note at `b22f3a96`, “Late-response and merged-input recovery”: live-3 reported `execute_max_us=18962492`; this is inherited evidence, not a new measurement. | Separate endpoint mutex and existing per-queue worker. Queue 1 neither processes nor stops through the executor mutex. MEASURED: real kick/call/ring test delivers three snapshots before the draw gate opens, with and without EVENT_IDX. |
| T2 | bug | READ `graphics/transport/vhost/src/lib.rs:400`: a RAM-table read lock retained across execution would serialize input setup/table access. | Each worker retains a `GuestRam` clone; table replacement joins workers before replacing mappings. MEASURED: input completes while the table write lock and draw executor are both held. |
| T3 | ABI risk | READ `graphics/protocol/input.h:1`, `graphics/transport/vhost/build.rs:23`: duplicated wire constants could drift. | C header generates six checked Rust constants; packed frame size assertion and kernel button-mask CTASSERT. Revision, slot, length, directions, addresses and state fields are validated. MEASURED: Rust frame/descriptor rejection tests and production C handler tests. Full kernel compilation remains unverified. |
| T4 | loss / overload | READ `graphics/transport/vhost/src/pad.rs:78`: coalescing snapshots can lose PS press/release edges. | Acknowledged FIFO, bound 128 including the initial neutral snapshot; only matching head ACK removes an entry. Exact last-request replay, wrapping request sequence, nonzero sample IDs, new-epoch current-state resynchronization. Overflow logs once, replaces pending state with detached neutral, disables publishing until runtime restart. MEASURED: exact bound, ACK, replay, wrap, epoch and overflow tests. |
| K1 | memory safety | READ `kernel/sys/dev/virtio/opgpu/opgpu.c:237`: a deadline does not transfer ownership of a descriptor back from the host. | Retain buffer and request until dequeue/reset. Old epoch/sequence replies retire without HID application. Protocol errors disable only the epoch; producer/enqueue errors retry without acknowledging a failed sample. MEASURED: ASan/UBSan harness models a 19-second delay, unchanged host-owned request, late recovery, stale replies, sequence wrap and new epoch with an outstanding descriptor. |
| K2 | stuck input | READ S27 handler at `b22f3a96:kernel/sys/dev/virtio/opgpu/opgpu.c`: its late deadline was diagnostic only and could retain held buttons forever if the host disappeared while graphics was idle. | Deliberate deviation: after one second without valid current-session progress, release to detached neutral, retaining exact prison, ACK, sequence and descriptor. Retry a failed neutral release; stale replies and enqueue retries do not renew the deadline. A late valid response can reapply even the last acknowledged sample after neutralization. Explicit dead/reset/detach/shutdown also release. MEASURED: delayed/missing reply, unchanged sample restoration, failed neutral release retry, repeated enqueue failure, refused detach and declared-dead cases in the production-handler harness. |
| K3 | isolation / lifetime | READ `kernel/sys/dev/virtio/opgpu/opgpu.c:274`, `tests/orbis/kmod/s24_pad_test.c:83`: select the exact jail named `sony` under `allprison_lock`, hold that prison and do not follow name reuse in the same epoch. | Same binding as the KLD; HID calls occur outside the virtqueue mutex. `pad_run` serializes worker/reset, detach joins the producer only after control removal succeeds (a refused detach preserves the binding), and `MODULE_DEPEND(opgpu, orbis, ...)` pins the producer implementation. The production path calls only `sce_hid_pad_set`. MEASURED: absent jail, exact-jail removal/replacement, no sibling/prison0 writes and timed producer channel in the host harness. Actual module/prison lifecycle requires VM validation. |
| K4 | resource lifetime | READ `kernel/sys/dev/virtio/opgpu/opgpu.c:1232`: new input allocation/thread failures can occur after interrupt setup and BAR mapping. | Complete fallible input setup before publishing sysctls; stop the device and unmap BAR on attach failure before freeing descriptor storage and locks. Reset and detach drain both queues before freeing/reusing storage. READ review; full attach failure/interrupt behavior requires supervisor kernel/VM checks. |
| R1 | stuck input | READ `graphics/runtime/src/input.rs:51`, `graphics/runtime/src/window.rs:103`: alias releases, repeat/focus events and window closure must not retain a button. | Independent key bits, synthetic/repeat suppression, focus release, close disconnect and destructor disconnect. Event-loop return disconnects before waiting for the backend. MEASURED: keyboard state tests, actual winit focus/close event dispatch without a window/GPU, and CLI rejection/help test. Physical event delivery remains unverified. |
| C1 | compatibility | READ `graphics/transport/vhost/src/lib.rs:800`: enabling another ring must be optional for existing peers. | Feature bit 0, MQ protocol bit and two-queue advertisement only with a source; queue 1 delivery requires device feature negotiation. MEASURED: actual feature/queue-number replies with/without a source, old guest selecting only existing bits, queue 0 execution, and refused unnegotiated input. |

The guest timer sleeps approximately 8 ms, rounded to at least one kernel tick;
completion interrupts wake the existing graphics channel, not the producer's
stop/timer channel (READ `opgpu.c:363`). Diagnostics have bounded budgets.
The one-second release bound is subject to kernel scheduling (ASSUMED); it is
not a hard real-time guarantee. Sequence exhaustion is not practically tested.
Like the existing KLD, teardown's final `sce_hid_pad_set(false, 0)` is best
effort: the HID producer can refuse any transition at u64 sequence exhaustion
(READ `kernel/sys/compat/sce/sce_hid.c:190`).

## Review follow-up: six corrections (2026-11-05)

1. **Unload race.** READ `kernel/sys/dev/virtio/opgpu/opgpu.c:384`:
   `kthread_add` now retains `pad_thread`; detach and shutdown request stop
   under `mtx` and sleep on that thread address. The worker makes no early
   completion announcement and ends in `kthread_exit`. READ the pinned
   FreeBSD `sys/kern/kern_kthread.c:374` and the
   [17c0d2d43a28 unload-race fix](https://reviews.freebsd.org/rG17c0d2d43a28e1e2c81033bed7951bab4c7cb25d):
   the kernel's own wakeup establishes that the thread has left module code.
   MEASURED: a pthread-backed ASan/UBSan test pauses immediately before that
   wakeup and verifies shutdown has not returned or stopped virtio. Repeated
   shutdown/stop does not wait again on the exited thread.
2. **Allocation failure.** READ `opgpu.c:1146`: a NULL input
   `contigmalloc`, including with `M_WAITOK`, now takes the existing attach
   unwind with `ENOMEM` before sglist construction. MEASURED: the extracted
   production allocation block returns `ENOMEM` with zero sglist accesses;
   thread-add failure still leaves storage for unwind. The harness models
   the fail-path cleanup; real interrupt/allocation teardown remains unverified.
3. **Disabled rings.** READ `graphics/transport/vhost/src/lib.rs:87`,
   `:484`, `:784`: each worker shares its ring's enable mutex with control
   dispatch. A disable waits for any executing operation and its completion.
   Started disabled rings return chains with zero written bytes, without
   executing graphics, writing response buffers, delivering samples or
   changing endpoint/FIFO acknowledgement state. Ring completions and
   notifications still occur, as allowed for processing disabled rings.
   READ the [vhost-user ring-state contract](https://www.qemu.org/docs/master/interop/vhost-user.html#ring-states):
   `SET_FEATURES` without `F_PROTOCOL_FEATURES` implicitly enables all rings;
   protocol-aware peers initially have disabled rings. MEASURED: actual
   request dispatch and workers exercise initial disable, enable, disable
   and re-enable on both queues in kick and polling modes, including legacy
   implicit enablement and preservation of an unacknowledged FIFO head.
   Queue 1 also progresses while queue 0's disable waits for a blocked draw.
4. **Stale-response lease.** READ `opgpu.c:310`: only a valid
   current-session response successfully delivered (or already applied)
   renews the one-second release deadline. Enqueue and stale dequeue no
   longer clear lateness or renew the lease. Attach/reset initialize the
   lease without retaining held state. MEASURED: 250 stale replies at
   simulated 8 ms intervals for each of old sequence and wrong epoch leave
   the deadline unchanged and release held buttons; a valid late reply
   restores input. Host-owned descriptors remain retained until dequeue.
5. **Dying first jail.** READ `opgpu.c:276`: check liveness under
   the lookup's prison lock before taking a reference or setting
   `pad_bound`. MEASURED: a dying first `sony` candidate is rejected, then
   a live candidate under the same name binds on the next tick. Once a
   live binding was admitted, the existing no-replacement rule still holds
   for that epoch. No parent/sibling binding was added.
6. **Power lifecycle.** READ `opgpu.c:1297`, `:1317`: shutdown
   marks the transport detaching, drains any active graphics/reset through
   `run`, joins the producer after its neutral release, then stops virtio.
   Reset refuses `ENXIO` after teardown begins, so a later control write
   cannot revive the stopped device. Suspend returns `EBUSY` without state
   changes, including for feature-disabled peers. This deliberately chooses
   the brief's simpler option: no device/ring restore or input epoch resume
   machinery is claimed. MEASURED: production shutdown/suspend handlers,
   the reset guard, input release, stop ordering, and thread-exit interlock
   execute under ASan/UBSan. A refused suspend preserves held input and its
   outstanding poll. Actual bus power ordering and kernel scheduling remain
   ASSUMED until supervisor validation.

The follow-up changes only `opgpu.c`, transport `src/lib.rs`, the two host C
input harnesses, their Python runner and this note. It adds no process,
protocol, file format or GPU execution change. The new lifecycle harness uses
authored FreeBSD primitive doubles; it does not prove the native scheduler or
interrupt behavior.

## Second review follow-up: readiness and polling (2026-11-05)

Two further bugs were corrected on top of `6a7d8d35`. Production changes are
confined to guest producer readiness and queue-0 polling; the Rust runtime,
transport and wire protocol remain as before.

1. **K5: input before DRIVER_OK.** READ pinned FreeBSD
   `sys/dev/virtio/pci/virtio_pci_modern.c:1143-1149`: `device_attach` returns
   before the bus sets DRIVER_OK and invokes `VIRTIO_ATTACH_COMPLETED`.
   A runnable producer created inside attach could therefore publish to a
   disabled ring and mistake a zero-length completion for a protocol failure.
   READ `kernel/sys/dev/virtio/opgpu/opgpu.c:379`, `:410`, `:1357`: the worker
   now checks `pad_ready` under `mtx`; only the registered attach-completed
   callback sets it, renews the initial lease and wakes the producer. The
   existing generated `virtio_if.h` supplies the method descriptor. Thread
   creation remains fallible inside attach. MEASURED: the lifecycle harness's
   `kthread_add` double starts a real pthread and forces an entire early timer
   tick before returning. No producer step occurs until the post-DRIVER_OK
   callback; polling then starts. The feature-disabled callback is a no-op.
   Reset already holds `pad_run` until `virtio_reinit_complete`, so it does
   not expose a new interval for premature producer work.
2. **K6: control polling excludes input and teardown.** READ
   `opgpu.c:763`: `wait=1` previously held `mtx` for the entire control-request
   timeout, potentially 60 seconds. The loop now drops `mtx` around each
   bounded `cpu_spinwait` and reacquires it before inspecting the ring/state.
   This uses the brief's permitted alternative to another input mutex: `run`
   continues to serialize queue 0 and retain the request slot, while the
   producer needs only `pad_run` and `mtx`. The documented lock order is
   `run -> pad_run -> mtx`, omitting locks not needed; HID delivery stays
   outside `mtx`. MEASURED: the ASan/UBSan production-handler harness now uses
   pthread mutexes and executes production `opgpu_call` with `wait=1` and
   `timeout_ms=60000`. With that call gated inside its first polling wait,
   another thread executes the production input step, applies held buttons,
   then releases them at the one-second lease deadline. Shutdown sets
   `detaching` before that wait resumes; the control call then cancels while
   retaining its outstanding descriptor, releases `run`, and shutdown stops
   the device. Neither input action waits for control completion.

ASSUMED: native FreeBSD scheduling, interrupt delivery and mutex contention
permit the intended approximately 8 ms cadence; host doubles do not establish
a real-time bound. Kernel compilation and VM lifecycle/input acceptance remain
the supervisor's checks below. Only `opgpu.c`, the two existing host C input
harnesses, their Python runner and this note changed in this follow-up. No new
production process, protocol, file format or synchronization primitive was
introduced.

## Validation (MEASURED on this Mac)

All Cargo commands used `CARGO_BUILD_JOBS=4 RUSTC_WRAPPER=` and `--offline`.
No VM, kernel build, QEMU command, console connection, network probe, Sony
binary, firmware, title code or shader was accessed. No changes were committed,
merged, pushed or rebased. No Beads writes were attempted; `bd prime` reported
`openat LOCK: operation not permitted`. Both referenced Beads skill paths were
absent. The supervisor owns issue updates.

Commands rerun after both review follow-ups and final results:

```sh
CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/transport/vhost/Cargo.toml
# 40 passed, 0 failed, 1 existing CPU benchmark ignored.
CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml
# 321 passed, 0 failed, 147 explicit GPU/private tests ignored.
python3 -m unittest discover -s tests/orbis -p 'test_opgpu*.py'
# 5 passed, including immediate-start and control/input concurrency under ASan/UBSan.
python3 -m unittest discover -s tests/vhost -p 'test_*.py'
# 2 passed.
```

The focused `python3 -m unittest discover -s tests/orbis -p
'test_opgpu_pad.py'` also passed both tests. Runtime tests were additionally
rerun with `--quiet` to retain all per-binary result counts: 321 passed,
147 ignored, zero failures. `git diff --check` passed. The checks below
(Clippy, explicit runtime binary/example build, Rust formatting and Python
byte-compilation) are retained results of the first follow-up; they were not
rerun for this C-only correction.

Strict transport Clippy (`cargo clippy --offline --manifest-path
graphics/transport/vhost/Cargo.toml --all-targets -- -D warnings`) fails on two
pre-existing lints in unchanged `src/mem.rs:335` and `:488`:
`chunks_exact_to_as_chunks` and `needless_range_loop`. With only those baseline
lints exempted it passes:

```sh
CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/transport/vhost/Cargo.toml --all-targets -- -D warnings -A clippy::chunks_exact_to_as_chunks -A clippy::needless_range_loop
```

The command `CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo build --offline
--manifest-path graphics/runtime/Cargo.toml --bins --examples` also passed, including the authored `pad_probe` source. Scoped
`rustfmt --edition 2021 --config skip_children=true --check` on every changed
Rust file, `python3 -m py_compile tests/orbis/build.py
tests/orbis/test_opgpu_pad.py tests/vhost/run_nodraw.py`, and `git diff --check`
passed. Unrelated transport files were not reformatted.

The runtime reports the existing dependency `block v0.1.6` future-compatibility
warning. No GPU execution logic changed; ignored GPU/private tests were not
run. Focus/key delivery on a real macOS window is ASSUMED until owner acceptance.

## Supervisor validation and proposed architecture amendments

Kernel build and VM acceptance are intentionally unverified here. Run:

```sh
tools/check.sh kernel
CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= python3 tests/vhost/run_nodraw.py --out /private/tmp/t8-host-input-vm --pad-tests --socketpair
CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= python3 tests/vhost/run_nodraw.py --out /private/tmp/t8-host-input-vm-poll --pad-tests --socketpair --poll
```

The runner builds/stages the authored `pad_probe` host source and read-only
`opgpu_pad_test` guest observer. It checks idle input before any graphics
submit, exact `sony` versus sibling state, then the existing graphics checks.
Use a fresh output directory for each run. Kernel detach/reset/shutdown, refused suspend, real 8 ms
scheduling and host-loss behavior still need VM validation. In the supervisor's
VM, hold a button during backend loss and repeated unload/reload; verify neutral
input before shutdown and `EBUSY` with working input after a refused suspend. The host C harness
executes production handlers with authored queue/prison doubles; it does not
prove FreeBSD interrupt/thread behavior or original service consumption.

In an interactive supervisor VM, use these guest-console commands (shutdown
last), with input active. READ FreeBSD `sys/kern/subr_bus.c:5657`: devctl accepts
the attached device name `opgpu0`. These lifecycle checks were not run here:

```sh
devctl suspend opgpu0
# Expected: EBUSY; pad_updates can still advance with new host input.
kldunload opgpu && kldload /boot/kernel/opgpu.ko
# Repeat while holding/releasing input; no panic or stale jail binding.
shutdown -p now
# Producer must exit and neutralize before virtio device power-down.
```

For manual keyboard acceptance, the supervisor's existing two-queue vhost
launch must pass `--window --pad-input keyboard` to opgpu and expose
`num_vqs=2`; exercise all keys, alias holds, focus loss, F8/F9 and close. No
explorer option was added because that task owns those files. Original-service
routing and a Celeste response are owner acceptance observations, not claims
made by these host tests.

Proposed chapter 09 / ADR-010 amendment (supervisor applies after D3):

> Host keyboard input uses optional input revision 1 of the existing opgpu
> protocol and connection. Feature bit 0 negotiates paired PAD_POLL/PAD_STATE
> messages on queue 1; queue 0 retains graphics. Independent queue workers and
> a sleeping guest producer allow input while draw execution blocks. The
> producer binds the exact jail named `sony` and calls `sce_hid_pad_set`; the
> original services retain handles, users and routing policy. A bounded
> acknowledged FIFO preserves admitted button edges, and missing replies
> release input to neutral while retaining safe late-response recovery. This
> adds no daemon, socket or device. Virtio-input was rejected for this slice:
> it would add another VM device and input contract/lifecycle while still
> needing a bridge to the Sony HID producer and an exact-jail binding policy.
> Reusing the required graphics boundary adds fewer moving parts (ADR-010).

Proposed chapter 07 sentence:

> The host input feed is opgpu queue 1 (feature-negotiated input revision 1),
> whose guest producer binds the exact `sony` jail and calls `sce_hid_pad_set`.

Historical decision status (2026-11-05): D3 was unconfirmed at the original
review. The 2026-11-23 approval below supersedes that status. This slice still
supplies no physical controller source.

## Port to current main and live arm64 sessions (2026-11-23)

**D3 APPROVED by the owner, 2026-11-23.** Input revision 1 uses queue 1 of
exactly the existing opgpu device and connection. The guest producer binds the
exact `sony` jail and calls `sce_hid_pad_set`. The earlier pending-decision
statements are historical; no new device, daemon or input API was introduced.
The supervisor still applies the chapter 09 / ADR-010 amendment.

The reviewed `t8/host-input` slice (`c8dae2dc`, base `ba4b3899`) was ported onto
`t8/host-input-2` at `fcee4220`. Main's history for all three conflicted files
was read before resolution. The runtime keeps context-scoped streaming capture
syntax and `runtime.lane.draws`, adding the keyboard option to the usage text.
The transport keeps initial polling and asynchronous graphics completion
wakeups together with independently locked input, ring-enable serialization
and both sets of tests. Only queue 0 obtains/consumes the executor completion
wakeup: even starting queue 1 during an already blocked draw must not acquire
the executor lock. The worker test now starts input after the draw enters.
The guest retains main's concurrent transfer admission, completion routing,
reset interlock, early live-buffer allocation and monotonic reset epoch. Input
initialization shares that epoch, set once before producer creation; reset
renews its cursor and lease. Every input lease now uses `get_cyclecount()` and
`OPGPU_CYCLE_FREQ`, preserving main's arm64 generic-timer support.

`syscore_explore.py run` and `dev up` accept `--opgpu-pad-input keyboard` with
`--opgpu-window` and an existing GPU mode. It forwards `--pad-input keyboard`
and exposes `num_vqs=2`; without input, the existing one-queue launch remains.
The two-line arm64 window refusal and its two negative test rows were removed,
matching `port/arm64-window` (`d1c46bb4`). Tests cover accepted arm64 bounded/dev
options, refusal without a window, backend argv and queue count, including the
actual mocked arm64 run launch. `build_hid_state_module` now accepts
`arch="arm64"` as well as its unchanged amd64 default, with the matching target,
machine headers and kernel ABI flags. This does not translate the authored
x86 userspace fixtures into arm64 binaries.

### Authored login producer to keyboard handoff

READ `sce_hid_pad_set`: both sources update the same `sce_hid_domain(pr)->current`
pad sample under the domain mutex. There is no source identity or merge of
buttons; the last actual write wins. READ `s24_pad_test.c`: its load/unload and
explicit control writes are the only updates; it has no repeating producer.
The login script emits a finite sequence and a final neutral-button write.
The host keyboard starts detached until a mapped press/F8. Previously its
initial detached sample, or a timeout/teardown before any key, could overwrite
the authored boot producer.

The smallest rule is local to the existing guest producer: before its first
**successfully applied attached host sample in an epoch**, it acknowledges
valid detached samples without writing HID. Timeout, protocol failure,
reset/teardown and prison release also leave the authored pad untouched while
host ownership has not begun. The first attached sample takes ownership;
failed HID writes neither take ownership nor advance the acknowledgement.
Thereafter host detach, focus release, timeout/recovery and teardown retain
the reviewed behavior. Reset ends ownership and starts a fresh epoch. No wire
field or personality arbitration mechanism was added.

Intended use: let `--pad-login` finish and the dev session become ready, then
use the window keyboard. Do not send concurrent authored `dev pad` scripts
while using the keyboard. This rule supports the sequential handoff; it does
not claim general multi-producer arbitration. The ASan/UBSan production-handler
harness proves boot PS state survives idle polling, duplicate detached samples,
startup timeout, binding release and a new epoch; scripted writes still work;
a failed first attach preserves boot state; successful attachment takes over;
and host presses, timeout release, late restoration and detach work afterward.

### Validation for this port

MEASURED, host only; no kernel/module objects, images, VMs or live GPU instance
were built/run for guest validation. LLVM clang syntax analysis uses the real
FreeBSD headers, with generated interface headers and machine symlinks only in
scratch. The persistent check script and exact eight clang commands are in
`/private/tmp/sol-hostinput/check-headers.py` and `header-commands.txt`; the
handoff reproduces them. Both amd64 and arm64 pass for `opgpu.c`, `input.h`
(size and field offsets), `opgpu_pad_test.c`, and the actual `build.py` module
recipe changed to `-fsyntax-only` with linking suppressed. The regression test
executes the real recipe with only its object/link actions intercepted.

Commands (Python 3.14; the default Xcode Python 3.9 lacks `tomllib`):

```sh
CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/transport/vhost/Cargo.toml
# 41 passed, 0 failed, 1 existing CPU benchmark ignored.
CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml
# 517 passed, 0 failed, 211 explicitly ignored (GPU/private/benchmark).
CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo build --offline --manifest-path graphics/runtime/Cargo.toml --bins --examples
# PASS, including pad_probe; existing block v0.1.6 future-compatibility warning.
# From tests/orbis, with Python 3.14 selected as python3:
python3 -B -m unittest test_opgpu_pad test_syscore_arm64 test_syscore_dev test_syscore_explore
# 159 tests; only the 3 known main failures below.
python3 -B -m unittest discover -s tests/orbis -p 'test_opgpu*.py'  # from repo root
# 8 passed, including concurrent transfers and both real kernel-header targets.
python3 -B -m unittest test_s24_nodraw test_pad_script test_syscore_dev.DevHost.test_arm64_dev_keyboard_window_and_pad_login_options
# From tests/orbis: 43 passed.
python3 -B -m unittest discover -s tests/vhost -p 'test_*.py'  # from repo root
# 2 passed.
```

The three expected focused failures were left unchanged:
`Arm64.test_image_uses_a1_snapshot_builds_and_stages_arm_runtime` (`/private/var`
versus `/var`), `DevHost.test_arm64_9p_and_bidirectional_results_reach_recording_qemu`
and `DevHost.test_arm64_dev_reuses_run_gpu_pad_and_startup_settings` (16G versus
32G). New input/window/producer tests pass.

A broader run selected 391 host C tests/checks, excluding guest builds and
non-host probes; eight additional host cases and the three debugger harness/
header checks passed separately. Every file under `tests/orbis/host` was traced
to its test runner (the HID cases header is included by `host/hid.c`). Seven compiler
error records occurred across six unrelated tests: the DevAct, HID, ICC, Mbus
and NPDRM production harnesses extract the shared logger without its new
`sce_rdup_log_failure` prototype/`proc.p_oppid` double; the XI child-syscall
harness omits `sce_thread_xi_dynlib_seal` for both host architecture cases.
A repeat verified all 27 repository text inputs of those six tests were
byte-identical to main and reproduced all seven errors. No unrelated fixes
were made. Selection, exclusions, full errors and repeat evidence are in the
handoff directory (`host-c-tests.txt`, `host-c-excluded.txt`, `host-c.log`,
`host-c-supplement.log`, `host-c-debugger.log`, `baseline-errors.log`).

The two default-ignored CPU benchmarks were run separately with `--ignored
--nocapture` and passed (one transport, one runtime; debug-profile timings are
not performance qualification). The remaining 210 GPU/private runtime test
names and reasons are listed in `runtime-tests-not-run.txt`; those checks were
not silently skipped or claimed as run. Rust formatting and `git diff --check` pass. The three source
files have no conflict markers; the git index still has its original unmerged
entries because this task forbids writing `.git`. Nothing was committed,
pushed, merged or synced. Beads remains inaccessible (`openat LOCK: operation
not permitted`); the supervisor owns the issue update and index resolution.

ASSUMED until supervisor validation: real FreeBSD thread/interrupt behavior,
arm64/amd64 kernel linking, native window focus/key delivery and translated
Sony service consumption. Rebuild both kernels/modules and the arm64 image
from these dirty sources, rebuild the release host backend, then boot a fresh
arm64 dev session with `--opgpu-draws --opgpu-window --opgpu-pad-input keyboard
--pad-module <matching-arm64-s24_pad_test.ko> --pad-login`. After readiness,
verify attach/PS/cross/D-pad, focus-loss release, detach/reattach, blocked draws,
backend loss, reset and shutdown. Run the authored observer on both guests and
the full supervisor gate. No live acceptance is claimed here.
