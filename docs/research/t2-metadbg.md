# T2 — SysCore's `/dev/metadbg` consumer (op-mol.20, step 1)

2026-10-22; branch `t2/metadbg`, base `ef9c7b10ef9a`. Research only;
no device, syscall, contract or devfs change is made here.

**Result:** SysCore requires a valid descriptor and reads an event stream from
it. There is **no observed metadbg ioctl command** to implement. Its event
thread has no retail/development-mode bypass. ShellCore has a separate,
mode-gated debugger client. A blocking empty event queue is a plausible small
first slice, but retail event production and read semantics remain unmeasured;
an always-empty device cannot yet be called a correct retail implementation.

## Evidence and coverage

- **READ** means local static inspection, including an absence within the
  stated search boundary. **MEASURED** identifies either the supplied VM
  captures or a console fixture, explicitly distinguished below.
  **ASSUMED** identifies proposed semantics, interpretation or cost.
- **READ — provenance policy:** [chapter 11](../architecture/11-contracts.md)
  and [device policy](../architecture/07-files-devices.md). Orbdata facts were
  read with `git show` at the commit in
  [orbdata.lock](../../contracts/orbdata.lock),
  `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, independently of its dirty
  working copy. Existing fact records are referenced below, not duplicated.
- **READ — orbdata scope:** all 413 PS4 `kernel.json` datasets with a
  `kernel` member at that lock contain no `/dev/metadbg` string fact in
  `kernel.strings.found`. `measured/ps4/hardware/libkernel.json` is a different
  record shape and is not counted. In particular, the pinned datasets do not
  provide a SysCore/ShellCore device-control-flow census. References to
  `mdbg_service` imports elsewhere are not metadbg descriptor operations.
- **READ — useful pinned references:**

  | Orbdata reference, all at the lock above | What it establishes |
  |---|---|
  | `measured/ps4/libkernel/kernel.json#kernel.strings.found` | Recorded libkernel device strings; no metadbg record. This is not proof about every possible computed path. |
  | `measured/ps4/images/libSceSysCore.sprx/kernel.json#kernel` | A different image from `SceSysCore.elf`; its empty recorded device-string list does not describe the executable. |
  | `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1dd0]` and `core.json#functions.LYbbZxXNAns` in the same directory | The existing 601 transport and its call evidence. |
  | `measured/ps4/libkernel/core.json#functions.7KuwdAt0kQQ` | The separate `mdbg_call` transport; already referenced by the missing 573 contract. |
  | `external/ps4libdoc/known-names.json#names`, `external/ps4libdoc/system/sys/SceSysCore.elf.json`, `external/ps4libdoc/system/vsh/SceShellCore.elf.json`, `external/ps4libdoc/system/priv/lib/libmdbg_syscore.sprx.json` | Import/export identities; not the control flow or retail return values. |

- **READ — supplemental images:** external local store
  `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/ps4fw-11.00/11.00/`, identities
  in [S23 section 1](s23-syscore-boot.md#1-evidence-and-limits-of-the-result).
  Capstone 5.0.7, ELF program headers, SCE dynamic symbols and PLT relocations
  were inspected outside this repository. A literal-path census of all 541
  ELF files under `system` and `system_ex` found `/dev/metadbg` only in
  `system/sys/SceSysCore.elf`. No such literal occurs in ShellCore, the three
  local libkernel variants, or `libmdbg_syscore.sprx`. `libmdbg_deci.sprx` has
  pinned name metadata but is absent from this local store; its behaviour
  is not established. This census does not exclude computed paths, indirect
  descriptor transfers or unseen images.
- **READ — descriptor-specific coverage:** SysCore's executable PT_LOAD
  instructions were searched for references to the descriptor global at
  +0xd81d0 and the initializer. The references are the initializer's existing
  descriptor check/store and the event thread's checks/reloads. The observed
  consumers pass it only to `read`; no observed address-taking or descriptor
  export establishes another module's access to this particular descriptor.
  Static absence is not a runtime measurement.
- Supplemental references use chapter 11's `read:<image>@11.00#<VA>` form.
  All addresses below are module-relative VAs. Only our descriptions of
  behaviour are retained here; no Sony bytes, disassembly or decompiled code.

## What r18 and r19 actually measured

**MEASURED — VM, not retail:** the capture root is
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24/runs/`.

| Capture | Evidence |
|---|---|
| `r18-console-pairs/trace.txt:776` | SysCore pid 1336 opens `/dev/metadbg` with flags `0x100002`; result -1, errno 2 (`ENOENT`). |
| `r19-umtx-args/trace.txt:804` | Same path, flags, result and errno. |
| r18 `terminal.txt:24,27`; r19 `terminal.txt:26,31` | Initialization failure followed by the pre-initialization diagnostic. |
| Both `cores.txt:259,270,297` | Faulting `SceMdbg:Event` thread, tid 100175, PC `0x438be8`; SysCore base `0x400000`, hence +0x38be8. |

The earlier analysis was read using
`git -C /Users/mikolajmikolajczyk/src/orbkit-dev/openprospero show t2/syscore-abort:docs/research/t2-umtx.md`,
section “609 and the actual fatal condition”. These captures never acquired
a metadbg descriptor: they establish neither a successful device read nor
its retail return, blocking, framing or error semantics. The failed 601
operation from `fs_cleaner` is a separate call, not device traffic.

## Descriptor operations and error paths

The following is the complete **observed descriptor-use set**, within the
static boundary above. Input/output directions describe transfer relative
to userspace; there are no `_IOC` encodings to decode for this descriptor.

| Operation | Arguments, direction and source | Result/error handling; evidence |
|---|---|---|
| `open` | `/dev/metadbg`, `0x100002` (`O_RDWR | O_CLOEXEC`); no create mode. `read:SceSysCore.elf@11.00#0x38ce0`, call +0x38d12, store +0x38d1a. | **READ:** if the saved fd is already different from -1, skip initialization. Otherwise open; -1 logs errno, but still attempts thread creation. **MEASURED VM:** ENOENT in both runs. Successful retail open **unmeasured**. |
| Header `read` | fd, stack buffer, 32 bytes; kernel → user. `read:SceSysCore.elf@11.00#0x38c1c`, call +0x38c24. | **READ:** result 0 immediately repeats the read. Every nonzero result, including -1 or a positive short read, proceeds to interpret the buffer; no header errno handling or full-length check. A persistent EOF would busy-loop; error/short data can interpret stale or uninitialized fields. |
| Payload `read` | fd, allocated buffer, length from the fourth 64-bit header word; kernel → user. `read:SceSysCore.elf@11.00#0x38c50`, call +0x38c62. | **READ:** zero length bypasses allocation/read and dispatches the header. Any nonzero upper 32 bits of length call `abort` (+0x38cd5). Allocation failure logs and returns to header read without draining payload. Payload read result ≤0 logs errno, frees the buffer and resumes header reads; a positive short read logs but dispatches with the original declared length. |
| `ioctl` | **No command, size or direction found** on the saved metadbg descriptor. | **READ absence**, not a measured empty Sony ioctl ABI. Do not assign other devices' ioctl imports to metadbg. |
| `write`, `readv`/`writev`, `pread`/`pwrite` | No use found on this descriptor. | **READ absence**; do not invent a transmit protocol. |
| `poll`/`select`, `kqueue`/`kevent` | No registration/wait found on this descriptor. | **READ absence**. The event thread waits by reading, not by an equeue event. Other fds used with kevent in these modules are not evidence about metadbg. |
| `mmap` | No mapping found on this descriptor. | **READ absence**; no backing memory or mmap operation is required by this consumer. |
| `close`, `dup`, descriptor transfer | No explicit use found on the saved descriptor. | **READ absence**. CLOEXEC and normal process exit still require kernel descriptor cleanup; open lifetime and multiple-open policy on retail are unknown. |

**READ — framing, not a console structure measurement:**
`read:SceSysCore.elf@11.00#0x38c00` and +0x38c83 pass the first three
64-bit header words to a dispatcher, followed by payload pointer and declared
length. The fourth word controls payload length. These accesses establish
the consumer's 32-byte expectation, not every kernel producer's complete
record layout or allowed sizes. They do not justify generating a structure
contract from an invented orbdata fact.

**READ — why results matter:** the dispatcher
`read:SceSysCore.elf@11.00#0x37870` recognizes first-word values 2, 3, 4 and
21 through its table at +0xa9ac0; other values reach the payload cleanup.
Type 3 further selects on the second word. The handlers update debugger
tracking state, invoke callbacks and enter exception/coredump handling;
for example +0x379c3 enters +0x37ba0. Names/meanings of the kernel event
classes, their subscriptions and which events retail emits are **ASSUMED /
unknown**, rather than inferred as a complete ABI from this switch.
Payload ownership reaches cleanup in the dispatcher. Fabricated zero headers
would repeatedly wake the thread while conveying no real event.

**READ + ASSUMED inference — progress:** a valid fd removes the measured
pre-init trap. The event thread can then remain asleep awaiting the next
32-byte header; its loop does not require an initial success record or an
ioctl handshake before reading. An empty-queue wait is consistent with the
consumer, but neither capture proves that withholding all events lets the
rest of T2 boot. This thread handles substantive events; it is not evidence
for a permanently inert debugger on retail.

## Retail and the actual gates

**MEASURED — console metadata:**
[t2_dev_list.expected](../../tests/experiments/t2_dev_list.expected:46)
establishes a character device, mode 0600, uid 0, gid 0 (root:wheel), on
retail PS4 11.00. Existence and mode do not establish open success, stream
contents or whether another reader is permitted. The console fixture was
not generated again in this task.

**READ — SysCore has no quiet retail bypass on this path:** main creates
`SceSysCore:DevPort` with entry +0x1480 at +0xdc8. Within that entry, dipsw
1, devkit/testkit predicates and network checks select surrounding DevPort
work, but their branches converge on the call at +0x1599 to +0x35540.
That routine calls the metadbg initializer at +0x3555d without a mode test.
Inside +0x38ce0, the only skip predicate is an already-initialized fd.
`SceMdbg:Event` checks fd == -1 at +0x38bd1; its diagnostic and deliberate
trap at +0x38be8 are not guarded by dipsw, development mode, 606 or 612.
Failure to create the thread logs a separate error; it is not a retail
selection mechanism.

**READ — ShellCore does have a quiet client path:** its initialization table
index 5 points to `read:SceShellCore.elf@11.00#0x608d20`. It calls
`sceKernelIsDevelopmentMode`, then (when zero) `sceKernelIsAssistMode`.
If both are zero it returns success without initializing the ShellCore
debugger client. Otherwise it calls `libmdbg_syscore` export
`DFWZL-CN90E` and logs a negative result. The matching finalizer +0x608d70
has the same gate. These are libSceDipsw getters for switches 0 and 2
([t1-dipsw](t1-dipsw.md)); they are not the 612 process-type query.
With the project's all-off dipsw policy this particular ShellCore client
stage is skipped. This does not skip SysCore's event reader.

**READ — other interfaces are separate:** local `libmdbg_syscore` has
`/dev/dldbg` and `/dev/fsctrl` paths, and its own debug/IPC/equeue functions;
none establishes access to SysCore's metadbg descriptor. libkernel supplies
the ordinary open/read syscall wrappers, not another observed metadbg
initializer. `mdbg_call` is syscall 573 (system libkernel +0x2620), used by
SysCore's debugger control routines and currently `missing` in
[syscalls.toml](../../contracts/orbis/syscalls.toml). `__sys_debug_init`
is another transport, syscall 560 (system libkernel +0x2480).

The existing syscall **601** is implemented in
[sce_mdbg.c](../../kernel/sys/compat/sce/sce_mdbg.c), not `sce_dbg.c`.
It implements only output-text operation 7; unknown operations diagnose and
fail ENOSYS. It does not create an fd, implement reads, or feed an event queue.
The common name does not establish a kernel connection between its other
operations and metadbg. Neither 601 nor the existing device implementations
can replace this event descriptor unchanged. How 573, 560 and non-text 601
operations affect retail event production remains **unknown**.

## Smallest defensible implementation proposal

**ASSUMED design, conditional on the console observations below:** add one
`sce_metadbg.c` cdev under `sys/compat/sce`, using the existing dipsw/dmem
registration and teardown pattern, mode **0600 root:wheel**. Add its module
build/lifecycle hooks, `metadbg` unhide in
[devfs.orbis.rules](../../config/devfs.orbis.rules), and a `partial` device
record in [devices.toml](../../contracts/orbis/devices.toml), referring to
the actual measurements/static sources. Do not add a known-ioctl allowlist:
the observed set is empty. Unknown commands return **ENOTTY** with a bounded
diagnostic including command and encoded size. Unsupported operations must
fail, never return synthetic success. Retain the Sony-personality checks
at open and use, consistent with existing Sony cdevs; no process-name test.

The required substantive operation is **read with an empty-queue wait**:
zero-byte reads complete with zero transfer; a nonempty blocking request
waits interruptibly for real data, and an empty nonblocking request returns
EAGAIN. These are proposed FreeBSD-style semantics, **not measured Sony
answers**. In particular, do not repeatedly return EOF, immediate EAGAIN to
the blocking reader, an error, or a zero-filled 32-byte event. SysCore does
not safely handle those as an idle indication. Correct wakeup, teardown,
signal/restart behaviour and jail separation are part of the implementation,
not reasons to keep a thread permanently in uninterruptible sleep.

The first slice can explicitly have **no event producers implemented**:
there is no evidence-backed event to fabricate. Such a slice models an empty
event queue and addresses the measured trap, but stays `partial` and does
not claim retail event parity or T2 completion. If ordinary retail boot
requires event delivery, the smallest *correct* implementation must also
translate those measured kernel events, retain per-reader framing across
header/payload reads and implement the measured ownership/subscription
rules. Choosing a global queue, one reader per jail or one queue per open
before observing retail would invent an ABI. No syscall-573 success stub,
debugger control operation or guessed event producer is authorized by this
research result.

**ASSUMED cost:** roughly 1–2 engineering days for the empty-queue cdev,
lifecycle/devfs/contract integration and host/guest tests, after its scope is
accepted and read semantics settled. Real event delivery is a separate
measurement-dependent extension (several more days at minimum); the present
evidence cannot give a reliable upper bound. Verification should cover
blocking without CPU spin, nonblocking/zero-length reads, signal and exit
cleanup, unload with a waiting reader, isolation, mode, unknown-ioctl failure
and a fresh S24 run proving that SysCore+0x38be8 is no longer reached.
Before live ABI/layout records, persist the missing caller evidence in
OrbAtlas and obtain the console confirmation required by chapter 11.

## Questions for owner-run, read-only console observation

No console was contacted, no ports probed, and no experiment was run here.
These questions distinguish measurements still needed from the proposal:

1. On a retail 11.00 boot with development **and assist** modes zero, does
   read-only process/fd/thread introspection show SysCore holding metadbg,
   its access/CLOEXEC flags, and `SceMdbg:Event` asleep in the device read?
   Record available wait-channel/stack metadata. If these introspection
   interfaces are unavailable through ps4-abi, report that limitation rather
   than treating an unobservable thread as absent. Existing metadata already
   settles the node permissions; do not repeat it as a stream measurement.
2. Can passive observation of the **existing SysCore reader**, without adding
   a competing reader, establish whether it completes reads at idle or during
   ordinary startup, their sizes and event classes? Does normal boot require
   events before services become usable? If passive tracing is unavailable,
   this is an unresolved question, not a reason to consume the stream from a
   second descriptor. Reading a live queue can remove another consumer's event.
3. What are the read-only-observable open/subscription rules: is SysCore the
   sole holder, are there other holders, and are their streams independent?
   Opening another fd might itself register/replace a consumer; settle that
   before an open/read experiment. Node mode alone does not settle it.
4. Once independent readers are established safe, can an owner-run bounded
   probe on its **own** descriptor establish empty nonblocking errno,
   zero-length read, blocking-read interruption, short-buffer/framing and
   close behaviour without taking SysCore's events? Until then these are
   deferred questions. Do not provoke crashes, attach/stop processes, change
   switches or call unknown debugger selectors to manufacture test data.

There is no identified metadbg query ioctl to propose today. Direction bits
alone do not make a guessed ioctl read-only; no guessed ioctl sweep or
state-changing ioctl belongs in these experiments.

## Local validation and handoff

Only this research note is changed. No implementation or console payload is
added. Validation on the unchanged implementation:

- `python3 tools/contracts/contracts.py check`: **PASS**, 364 syscalls,
  28 structs, against the pinned inputs.
- Host unittest discovery: contracts **98 passed**; Orbis **356 run, OK,
  3 skipped**; experiment host **51 passed**. Python emitted existing
  unclosed-file/subprocess `ResourceWarning`s; none failed a suite.
- `git diff --check` and the new file's `git diff --no-index --check`
  whitespace check: **PASS**. No VM/console run was performed.

Beads was not run and issue state was not changed, per the task's
sandbox rule; the referenced project/global Beads skill files were absent.
No commit, push or Dolt sync is attempted. Step 1 ends here.

## Console measurement (supervisor, 2026-10-22)

The experiment is `tests/experiments/t2_syscore_threads.c` and its output is `t2_syscore_threads.expected`. The raw klogs are in `~/src/orbkit-dev/logs/console-2026-10-22`. It ran on a PS4 11.00 retail console, in GoldHEN's host process (SceSpZeroConf). It is read-only: sysctl `kern.proc` only, and it never opens `/dev/metadbg`.

- **MEASURED: retail SysCore (pid 38) holds `/dev/metadbg` open as fd 24 during normal operation.** The open succeeds on retail and the descriptor stays live, which fits the event thread's read loop.
- **MEASURED: SysCore's fds 0, 1, 2 and 4 are `/dev/console`.** This confirms the console path of op-mol.17.
  - The other descriptors in the table: `sbl_srv`, `notification2`/`4`, `/user/data/sce_logs/log.bin`, `camera`, `hmd_*`, `mbus` and `hid`, plus sockets (type 5), kqueues (type 14) and pipes (type 3).
- **MEASURED: the Sony kernel has no thread-listing sysctl nodes.** `kern.proc.pid_td` (17), 24 and 16 all return ENOENT, so we have no wmesg for the SceMdbg:Event thread. Whether it sleeps in `read` remains READ, not MEASURED.
- **MEASURED: `kinfo_proc` `ki_structsize` is 1096 on this console**, against 1088 in stable/15. The fields used (pid, comm) sit at the FreeBSD offsets, which the self record checks.

**Consequence for the design:** a device that opens and then blocks in `read` on an empty queue matches everything measured. It is still unproven whether retail delivers any event during an ordinary boot.

## Step 2 — empty event queue implementation

Supervisor-authorized implementation, 2026-10-22. The measurement above
supersedes step 1's unknown successful retail open: SysCore holds fd 24.
The event thread's wait state, event production, framing and subscription
semantics remain unmeasured. The implementation stays **partial**.

### Device and caller policy

[`sce_metadbg.c`](../../kernel/sys/compat/sce/sce_metadbg.c) creates
`metadbg` with mode **0600 root:wheel**, matching the console fixture. It
loads after dipsw in the Orbis module, unwinds previously created devices
if creation fails, and is destroyed on successful module unload.
[`devfs.orbis.rules`](../../config/devfs.orbis.rules) explicitly unhides
it in the Sony jail; other filtered devfs mounts need their own rule.
The record in [`devices.toml`](../../contracts/orbis/devices.toml) cites
the consumer and console fixtures and documents the missing producers.
No ioctl or event-layout contract was invented; contracts generation
therefore produces no new syscall/layout definitions.

**Implementation policy, not a new console measurement:** as with dipsw,
open requires `td_proc->p_sysent == sce_exec_sysvec`, with a non-NULL Sony
sysvec. Read and ioctl check the caller again, including inherited
descriptors after a native exec. All other callers get **EPERM**, including
native root in either prison0 or the Sony jail. A distinct future Prospero
sysvec also gets EPERM, as with dipsw; extending this policy belongs to T7.
Devfs separately checks
uid/gid permissions. There is no process-name exception.

**Multiple openers are allowed.** The retail observation proves one live
holder; it does not establish exclusivity or justify an EBUSY check. The
device has one empty wait queue, no event records or producers, and no
per-open allocation. Sharing an empty wait channel makes no assertion
about how a future producer will distribute events across readers or jails.
That policy must be established before events are implemented.

### Waiting, errors and lifetime

- A nonzero blocking read calls `msleep(..., PWAIT | PCATCH, "metadbg", 0)`.
  It does not modify the uio or user buffer. Spurious wakes recheck the
  predicate and sleep again. Signal errors **EINTR/ERESTART** propagate
  unchanged; no EOF or dummy header is emitted.
- An empty **O_NONBLOCK** read returns **EAGAIN**. A zero-length read
  completes without transferring data, as proposed in step 1; it is not an
  EOF indication for a nonzero request. These are explicit FreeBSD-style
  policies, not measured Sony read results.
- The defensive teardown path sets the shutdown predicate and wakes readers while holding
  the device's `MTX_DEF` mutex. Readers then fail **ENXIO**. It releases the
  mutex before `destroy_dev()`, which prevents new driver calls and drains
  active calls; only then is the mutex destroyed. `msleep` atomically drops
  and reacquires that mutex. No spin lock is held across sleep and no lock
  is held across the devfs drain.
- Ordinary close needs no destructor: there is no per-open memory, queue
  record, retained thread or process reference. **A concurrent close of an
  fd does not cancel an already referenced read syscall**; FreeBSD retains
  its file reference until that operation returns. Signal, process exit or
  device teardown ends the wait. PCATCH lets a dying process leave the
  wait before its descriptors are released. Closing one opener does not
  terminate other openers' reads. This uses ordinary descriptor semantics
  rather than inventing a cross-reader close notification.
- The module's pre-existing `sce_inuse()` guard refuses unload while any
  Orbis process lives. Since only Orbis callers can read, wake-on-unload
  with active readers is **unreachable through the current module API**.
  Keep wake-before-drain as defensive lifetime code. The host harness calls
  teardown directly with active readers; that is not a kernel unload test.
- Native file-control ioctls **FIONBIO/FIOASYNC** return success after the
  caller check: the file layer owns the nonblocking/async flags, and there
  is no producer or asynchronous notification. In particular,
  `fcntl(F_SETFL, O_NONBLOCK)` must not roll back because its FIONBIO failed.
  These acknowledgements do not establish a Sony ioctl protocol.
- Every other ioctl returns **ENOTTY** for an authorized caller. The existing
  bounded one-shot diagnostic pattern logs the command and encoded size,
  once per group/number per module lifetime. Size/direction variants share
  a slot; the fixed bitmap occupies 8 KiB. No Sony payload is treated as a
  recognized query or state change.
- Write and kqueue filter use the pinned devfs **ENODEV** defaults. For
  mmap, the default `d_mmap_single` ENODEV falls back to the device pager;
  the default `d_mmap` probe then makes the userspace mapping fail **EINVAL**.
  **Poll needs an explicit override:** FreeBSD's default
  `no_poll` calls `poll_no_poll`, which reports ordinary read/write
  readiness. This device instead returns **0**, no events, so poll/select
  wait for their timeout or a signal on the empty queue. No selrecord is
  needed while there is no producer. POLLNVAL would describe a descriptor
  that is not open and make poll return immediately, while select ignores
  it. Returning an errno from d_poll would interpret that number as events.

The FreeBSD lifetime/default-method references are `kern/kern_conf.c`
(`destroy_devl`, `prep_cdevsw`, `no_poll`), `fs/devfs/devfs_vnops.c`
(`devfs_read_f`, `devfs_close_f`), `kern/sys_generic.c` (`poll_no_poll`),
`kern/kern_descrip.c` (F_SETFL), `kern/vfs_vnops.c` (`vn_ioctl`),
`vm/vm_mmap.c` and `vm/device_pager.c` (mmap fallback and probe)
at the project's pin. The full kernel build/WITNESS runtime has not been
run here; compilation and host doubles do not substitute for it.

### Tests and local validation

The `metadbg` group in [`tests/orbis/run.py`](../../tests/orbis/run.py)
builds a freestanding Sony probe and a native access probe. The guest
harness is bounded by `timeout` and checks `ps` state **S** and wait channel
`metadbg` after the READY marker. A live PID, a stopped **T** process, or
elapsed time alone cannot satisfy the blocking assertion. It tests:

- O_RDWR with CLOEXEC, a second opener, empty nonblocking read, unchanged
  buffer, F_SETFL enabling nonblocking mode followed by read/EAGAIN and
  restoring blocking mode, zero-length read, unknown ioctl, failing write
  and poll returning no events;
- SIGUSR1 interruption and SIGKILL/exit of a separately observed sleeping
  reader, with both processes reaped;
- native EPERM in prison0 and the jail, 0600 uid/gid 0 in the jail, and a
  temporary hide of the jail node yielding ENOENT while the host's node
  remains present and refuses native access. The devfs unhide is restored
  on exit and the restored node is checked.

Orbis sigreturn remains missing. To check **EINTR** without enabling an
unrelated ABI, the SA_SIGINFO handler inspects saved RAX and carry in the
native ucontext currently produced by `orbis_sendsig`, then exits without
returning through the trampoline. The host test checks those two offsets
against pinned FreeBSD headers. This verifies the interrupted result once
run in the guest; it does **not** establish Sony signal-frame or sigreturn
compatibility.

Host tests compile the production driver, with pthread-backed real waits
and doubled signal/devfs primitives, under ASan/UBSan. They exercise
spurious wakes, EINTR and ERESTART propagation, two readers released by
direct defensive teardown (not module unload), drain without holding the mutex, failed-create cleanup, repeated
load/unload, caller checks, unchanged residual, nonblocking reads, polling
and one-shot diagnostics. The driver compiles against real FreeBSD headers;
both it and the edited image-activator lifecycle also pass syntax checking
with the existing configured OPENPROSPERO kernel headers. Both guest images
compile; no guest execution or console contact was performed here.

Initial step 2 local results: contracts `gen` and `check` **PASS** (364 syscalls,
28 structs; generated content unchanged). Host unittest discovery:
contracts **98 tests, OK**; Orbis **361 tests, OK, 3 skipped**; experiment
host **51 tests, OK**. Orbis includes five metadbg host tests and driver
compilation with WITNESS/INVARIANTS defined. Existing Python ResourceWarnings
about unclosed files/subprocess streams remain non-fatal. `sh -n` of the
guest harness, `git diff --check`, and whitespace checks of all eight new
files **PASS**. These are local checks, not a full VM merge gate.

### Supervisor review corrections

The real gate `obj/check/20261022-113301/build.log` failed: the initial
compile check omitted `-Wcast-qual`, so it missed a cast erasing volatile
from the diagnostic bitmap during reset. The bitmap is now non-volatile;
it is initialized before device publication and accessed atomically after
publication. The wait channel was already a non-volatile shutdown boolean.
No qualifier-erasing cast remains. Both host-driver and FreeBSD-header
compilation now use the real module warning set, including `-Wcast-qual`,
`-Wstrict-prototypes`, `-Wmissing-prototypes`, `-Wpointer-arith`, `-Wundef`
and `-Werror`. A regression control reinstates the old cast in a temporary
file and requires that compile to fail with `-Wcast-qual`.

The review also corrected file-control ioctl handling, poll readiness,
the mmap error description, and the unreachable current module-unload
scenario, as reflected above. Dipsw's corresponding file-control issue
is intentionally outside this change.

Review-fix validation: the **exact failed-gate compiler command** now builds
`sce_metadbg.o` successfully, with dependency outputs disabled and the object
redirected to `/private/tmp`; the compiler, configured kernel/module headers,
target, code-generation and warning flags are otherwise unchanged. Contracts
check **PASS**. Host discovery: **98 contract tests, 361 Orbis tests (3
skipped), 51 experiment-host tests, all OK**. The five metadbg tests include
the qualifier regression control and updated native-control/poll checks;
the changed guest image compiles. `git diff --check` **PASS**. Existing
ResourceWarnings remain non-fatal. The full kernel gate and guest/S24 runs
have not been rerun here.

### Proposed chapter 07 amendment (supervisor to apply)

> **MetaDebugger event device (op-mol.20).** `/dev/metadbg` is a Sony-only
> cdev, 0600 root:wheel, explicitly unhidden in the jail's devfs. Retail
> PS4 11.00 SysCore holds it open during normal operation (MEASURED);
> its event thread reads a header and optional payload (READ). The current
> partial implementation has no event producers: nonzero blocking reads
> sleep interruptibly on an empty queue and nonblocking reads fail EAGAIN.
> Defensive teardown wakes readers with ENXIO, but current module unload
> refuses live Orbis processes. Multiple opens are allowed because
> exclusivity is unmeasured. Unknown ioctls fail ENOTTY with a bounded
> diagnostic; native FIONBIO/FIOASYNC acknowledge the file-layer flags.
> Write/kqueue fail ENODEV, mmap fails EINVAL via the device pager, and poll
> reports no events. A distinct future Prospero sysvec gets EPERM (T7).
> Event delivery and retail read/subscription
> semantics remain unmeasured. This removes the absent-descriptor barrier;
> it does not establish T2 boot completion. See `docs/research/t2-metadbg.md`.

### S24 re-run r20 (supervisor, 2026-10-22)

Image from commit `51026b2`, label `r20-metadbg`, with the same wait and workaround set as r18 and r19. The raw outputs are in `$MAKEOBJDIRPREFIX/s24/runs/r20-metadbg`. The gate passed 224/224 before the run, including the `metadbg` guest group. The gate kernel has no WITNESS (op-c1b.5).

- **MEASURED:** SysCore's `open("/dev/metadbg", 0x100002)` returns fd 16. The SceMdbg:Event trap at +0x38be8 is gone, and so is the "mdbg call before init()" line.
- **Next barrier (MEASURED):** SysCore prints `System CPU cores: c0`, then calls `cpuset_setaffinity(level 2, which 3, id 3, setsize 16)`, gets EPERM and logs `ERROR : cpuset_setaffinity : errno = 1`. Its main thread then takes SIGBUS at libSceLibcInternal +0x35954, which is the same location op-mol.15 recorded in r14. The earlier failures had masked this path. It belongs to op-mol.15.
- The event thread's wait state is not traced. The trace shows no read error from fd 16.
