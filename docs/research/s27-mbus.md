# S27.3 — SysCore Mbus discovery

2026-10-29 · `op-hdt.5`, overlapping `op-mol.25` · `s27/mbus`.

## Consumer inventory, before implementation

Sources are read-only supplied decrypted **11.00 userspace** images under
`~/ps4-abi-store/ps4/firmware/11.00`. No retail kernel, console or network is
consulted. Only authored descriptions and numeric ABI metadata belong here;
instruction listings and image data remain outside git.

* `S` = `system/sys/SceSysCore.elf`, SHA-256
  `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb`.
* `M` = `system/common/lib/libSceMbus.sprx`, SHA-256
  `eaf76f448f5475f9babffc197da72b9b8ac0558c6bc6ed4014cd7bc58c1bb61b`.
  This matches the pinned OrbAtlas image in the S27 source ledger.
* Prior research: `git show t2/mbus:docs/research/t2-mbus.md` and that
  branch's patch history (including the supervisor's passive console run).
  The run inventories holders and filesystem metadata; it does not measure
  driver replies, event data or second-reader semantics.
* Retail metadata: `tests/experiments/t2_dev_list.expected:47-48` establishes
  separate `mbus` and `mbus_av` 0600 root:wheel character devices.
* Owner-supplied VM S24 `s27-state-r1`: SysCore's Mbus worker opens O_RDWR,
  gets ENOENT and ends. Its independent `SceMbusIpc` server answers clients.

`READ` below means userspace consumer inspection, not a retail device result.
`ASSUMED` means an explicit virtual-backend policy. References are module
relative VAs in `read:SceSysCore.elf@11.00#...` form.

| Boundary | READ operations and source |
|---|---|
| libSceMbus | `sceMbusInit` M+0x32c0 creates an IPMI client of `SceMbusIpc` (+0x3307/+0x33a1); description export +0x40e0 uses the client too. No device open/read/write/ioctl imports were found. Client event kqueues are separate from SysCore's fd. |
| Open | S+0x6f3d9/+0x6f3e7: `/dev/mbus`, O_RDWR, saved fd; failure ends this worker. |
| Read readiness | S+0x6f451: EVFILT_READ (-1), EV_ADD, fd ident, zero fflags/data/udata. Registration failure ends worker. |
| Other filters | S+0x6f4b5: separate EVFILT_REG_EV (-19), ident 1, data 16. Already admitted by `sce_event.c` (`t2-kq-filter19.md`); not a Mbus device filter. EVFILT_USER (-11) is userspace callback machinery. |
| Wait/read | S+0x6f5b1 waits for one event with 2 s + 500000 ns timeout; matching fd readiness reads **48 bytes** at +0x6f614. Short/failed/EOF reads produce diagnostics; empty readiness must never spin. |
| Write | S+0x6facf writes one **48-byte** callback envelope, retrying EINTR. No unconditional startup write found; unsupported writes must fail. |
| Close | S+0x72a00 closes during cleanup. No poll/select/mmap/dup was found on this fd in the prior bounded census. |

| Full ioctl | Outer transport and sourced use | Admitted reply |
|---|---|---|
| `0xc0288c01` | 40 bytes; GET_DEVICE_INFO. S+0x70371/+0x70398 constructs signed local id at +0 (u64), event selector at +8 (u32), bus class at +12 (u32). Class 1 follows this path. Other branches use classes 0/5/12/13. | Only the authored pad's class-1, selector-0 key; absent/other keys are ENODEV, unsourced forms remain errors. |
| `0xc0108c02` | 16 bytes; suspend control, S+0x6fe65, first word 1. | ENOTTY; no suspend backend. |
| `0xc1108c03` | 272 bytes; description/property header of four u32 at +0..+12, body 256 bytes at +16. S+0x6ff81. Class branches 0/1/14; some input words uninitialized. | ENOTTY; no sourced property body. |
| `0xc0188c04` | 24 bytes; USB power policy, S+0x700ff, words +0/+4, u64 +8, result word +16. Meaning of +8 unestablished. | ENOTTY; no power-policy backend. |

## Reached event layout

S+0x70160 decorates the local id at event +8 with bus-class bits; class 1
adds bit 48. S+0x70260 dispatches **u32 status at +4**: 0 removes a device
(+0x702be), 1 enters discovery (+0x70353). **u32 class at +0** selects the
discovery branch. Class 1 calls GET_DEVICE_INFO above and then +0x715b4
reads **u16 vendor at ioctl +34**, **u16 product at +36**. The explicit
0x054c/0x05c4 branch at +0x715c9/+0x715e6 is the original DS4 path.
Event **u32 +16** feeds the ioctl selector; **u32 +20** selects usage
construction: 1, 2, 3 have distinct branches (+0x715f2..+0x7161b,
+0x726db..+0x72748). The same code copies ioctl **u16 +28** and **u16 +32**
to supplemental public information. Their full semantics remain OPEN.
Event +24..+47 is not needed by these attach/detach branches.

There is no initial-list ioctl or empty-list wire record in this inspected
startup path. An initially absent pad is represented by **no records**.
ASSUMED per-open snapshot: opening while attached queues one attach record;
opening while absent queues nothing. Later attach/detach transitions fan out
independently to each open. Button changes are not Mbus topology events.

ASSUMED virtual identity: local key 1, class 1, selector 0, usage selector 1,
vendor/product 0x054c/0x05c4, remaining event bytes and unestablished detail
words zero. This chooses the consumer's explicit DS4 branch without a real
serial/address or a fabricated user association. It is not a measured USB
descriptor or proof that every original HID getter can yet consume this key.
Only +16..+39 of the admitted info reply are initialized; its 16-byte input
header is retained. Unknown requests never become zero success replies.

## Implementation and lifetime review

`sce_mbus.c` creates only `mbus`, root:wheel 0600. Open and every device
entry require the current Orbis sysvec. Each file pins its originating prison;
operations through a descriptor passed into another prison fail EXDEV.
Native exec/inherited use fails EPERM. ASSUMED access policy: another Orbis
image in the same prison may use a shared descriptor; no process, PID, login
or user ownership is inferred from a bus subscription.

The existing exact-jail HID domain remains the authority for presence. New
kernel-only `sce_hid_pad_subscribe()` installs a callback on an existing
client and delivers the current snapshot under the same domain mutex. This
closes the snapshot/subscription race. Subsequent callbacks occur only for
attachment changes. Closing the client waits out callbacks and removes their
argument before freeing the file. One Mbus open consumes one of the existing
64 combined HID/Mbus kernel-client slots per prison. No extra OSD slot, device
registry, thread, service, host protocol or input endpoint is introduced.

The only nested order is HID domain mutex then Mbus file mutex. The callback
only queues authored data and calls FreeBSD wakeup, selwakeup and knlist
notification. Reads and info queries never call HID under the file mutex;
all user copies happen outside mutexes. A copying flag serializes readers
sharing one file while a stack snapshot is copied. The cdevpriv destructor
closes its HID client, drains selinfo/knlist state and releases its prison.
The module busy guard includes Mbus descriptors, even after native exec;
load failure and normal unload release Mbus before HID.

ASSUMED stream policy: zero-length read succeeds; shorter than 48 is EINVAL;
larger reads return one complete record. Empty nonblocking reads give EAGAIN;
blocking reads sleep interruptibly, never EOF. Copy faults retain a record
unless explicit overflow supersedes it; as with ordinary FreeBSD uiomove,
a fault after copying a prefix need not undo that prefix. Each open has 64
records. At capacity, discard old queued topology, retain the transition at
loss and subsequent transitions, and report EOVERFLOW once before returning
them. Overflow during a copy cannot consume the replacement queue. This is
explicit topology recovery, not lossless delivery or a PS-button protocol.

Read readiness is exactly one complete record (48 bytes), including a pending
overflow indication; empty/copying queues report no readiness. `poll` uses
selrecord and returns only read bits. EVFILT_READ uses knlist with the file
mutex; other cdev filters return ENODEV. A producer can run in native context:
its notification hint does not impersonate a consumer. Consumer scans recheck
sysvec and prison, including transferred kqueues. FIONBIO/FIOASYNC retain
FreeBSD file-layer flag handling. Unknown full ioctl identities and writes
return ENOTTY with 16 bounded diagnostic entries plus one saturation message;
mmap returns EINVAL. No fabricated driver-write acknowledgement is added.

## Changed files

| Area | Files |
|---|---|
| Device and shared state | `kernel/sys/compat/sce/sce_mbus.c`, `sce_mbus.h`, `sce_hid.c`, `sce_hid.h` |
| Lifecycle/build/visibility | `kernel/sys/compat/sce/imgact_sce.c`, `kernel/sys/modules/orbis/Makefile`, `config/devfs.orbis.rules` |
| Contract/evidence | `contracts/orbis/devices.toml`, this note |
| Host production tests | `tests/orbis/host/mbus.c`, `mbus_shim.h`, shared `hid_shim.h`, `tests/orbis/test_mbus.py`, `test_sce_preload.py` |
| Guest tests/staging | `tests/orbis/images/mbus.c`, `mbus_native.c`, `tests/orbis/kmod/mbus_state_test.c`, `tests/orbis/mbus_guest.sh`, `build.py`, `run.py` |
| Bounded observer | `tests/orbis/pad_trace.py`, `test_pad_trace.py` |

## Validation

Artifacts are under `/private/tmp/s27-mbus/`, outside git. The host harness
compiles the **production HID and Mbus handlers together**, with the shared
production diagnostic limiter, ASan and UBSan. It checks no-pad, attach,
detach, reconnect, independent/late readers, button-only quietness, copy
faults, exact queue capacity/overflow, overflow during copy, native producer
notifications, foreign-jail descriptor/kqueue checks, native exec semantics,
client exhaustion, load/open failure unwind and close racing a producer.
Real FreeBSD headers compile the complete device source separately.

The guest KLD has no feed endpoint. Load attaches a neutral pad only in the
temporary `mbus-state-test` jail; unload detaches it and releases the prison.
The test never binds the live Sony session. Its userspace probe exercises
real devfs/cdevpriv, EVFILT_READ and the separate -19 registration, native
poll, 48-byte guarded reads, info output bounds, explicit refusals, late
clients and independent queues. The shell verifies a real `sce_mbus` sleep,
signals it, checks EINTR, unloads the KLD and removes its jail.

* Focused host/observer/preload regressions: **38 tests, OK**,
  `review-tests.log` (the initial full suite exposed a missing Mbus double
  in the existing preload harness; it is updated, including failed-load
  unwind and later-device failure cases).
* Final complete Orbis host suite: **782 tests, OK, 10 skipped** (112.7 s),
  `orbis-host-tests-final.log`.
* Contract suite: **117 tests, OK**, `contracts-tests.log`.
  `python3.14 tools/contracts/contracts.py check`: **PASS**,
  `contracts-check.log` (365 syscalls, 39 structs).
* Direct scratch build: **65 module sources compiled and `orbis.ko` linked**,
  `module-build.log`, commands in `module/compile.json`. This reuses existing
  kernel flags/generated headers, without build wrappers or FreeBSD patches.
* `git diff --check`: **PASS**.
* Offline VM: **11/11 selected checks PASS**, `vm-run.log`,
  `run/results.log`, `run/console.log`. Command:
  `IMAGE=/private/tmp/s27-mbus/openprospero.raw QEMU=/private/tmp/s27-hid-state/qemu-offline.py TMPDIR=/private/tmp python3.14 tests/orbis/run.py --out /private/tmp/s27-mbus/run --no-build --no-image --only mbus --only hid`.
  The wrapper removes QEMU networking. Exit 5 is the intentional PARTIAL
  result, not a merge gate. Guest shutdown is clean. The final load-failure
  unwind adjustment was compiled and host-tested after image staging; it
  does not change the successfully loaded guest device handlers.

No retail device probe or original-service S24 run is claimed. The mandatory
`tools/check.sh all` merge gate remains for the supervisor's build environment;
this worker does not run wrappers that may modify `freebsd-src`.

## Next live S24 and op-hdt.6

Default state remains absent. In `pad-ipmi-summary.json` expect SysCore's
`mbus open` operation to have **errno 0**, replacing ENOENT. The empty bus
requires no startup info ioctl or read completion; an empty `mbus_controls`
map is valid. An open return alone cannot prove the worker survived: confirm
`SceMbusKmodEventPol` in the thread snapshot, a continuing kevent wait, and
absence of read-filter/registry-registration failure or repeated EOF.

With a separately authorized guest producer targeting that exact session,
attach/detach should yield **mbus read result 48, errno 0**, once per edge
for SysCore's open. Attach should reach `0xc0288c01`, outer size 40, bus 1,
selector 0, result 0; `mbus_controls` now reports those bounded scalars while
omitting device keys. Copy counters should show 40-byte outer in/out copies,
no nested buffers. Other selectors/classes retain ENOTTY, other/absent keys
ENODEV; record any newly reached form rather than broadening success blindly.
Look separately at `SceMbusIpc` methods/results and notifications. Existing
successful methods (including 0xce110007/0a/0d/28/29/2a/2f/3c) remain the
original server's answers. Counts and timing may change with real discovery;
this adapter does not fabricate IPMI messages or user bindings.

For `op-hdt.6`, original setup acceptance is still OPEN. Demonstrate the
worker surviving on original SysCore, late original clients enumerating the
same pad and original ShellCore/ShellUI receiving discovery. The task-2 raw
HID registration/report/device-info mapping is still incomplete; this change
does not make its unsourced getters succeed. Source any reached controls,
description data, transport metadata and PS notification/predicate before
admitting them. Compare clean-partition no-pad, attached-neutral, PS-only and
attached PS down/up runs, then cross/circle/D-pad, release and reconnect.
Keep registry/HidConfig/IPMI errors separate. No page transition or full S27
task-3 acceptance gate is asserted by synthetic driver tests.

## Proposed chapter 07 amendment

For the supervisor to apply; architecture and ADR files are unchanged:

> `/dev/mbus` is an Orbis-only 0600 character device bound to each open's
> exact prison. Its SysCore discovery stream uses the HID domain's presence
> state, independent bounded per-open queues, and native cdevpriv, selinfo
> and knlist lifetimes. An absent initial bus is quiet; attached late opens
> receive a topology snapshot. READ userspace transports and explicit
> ASSUMED virtual identity/queue policies are recorded in s27-mbus.md and
> devices.toml. The original Mbus server owns IPMI, handles and user routing;
> unsupported property, suspend, power and write requests remain errors.

## Tracker and handoff

`bd prime`, `bd show op-hdt.5`, `bd show op-mol.25` and
`bd update op-hdt.5 --claim` could not access the shared external database
lock (`openat LOCK: operation not permitted`); workspace gate acquisition
also fails outside the writable worktree. No claim, issue update, closure,
commit, push or remote synchronization is asserted. No forbidden paths were
edited, and no console or network was contacted.
