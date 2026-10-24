# T2 — native devctl for AutoMount (op-mol.46)

2026-10-24; PS4 11.00; `t2/devctl`, base `c6b4c0d`.
**READ** identifies original Sony userspace or named FreeBSD/project source;
**MEASURED** identifies a retail fixture or explicitly named OpenProspero
experiment; **INFERRED** connects those observations; **ASSUMED** identifies
proposed implementation policy; **OPEN** identifies an unresolved question.
No retail kernel or hardware console was used. No Sony code, bytes or
disassembly is included here.

**Owner decision, 2026-10-24: expose native FreeBSD `/dev/devctl` in the
Sony jail.** Host device-event visibility is accepted (security deferred,
P4). The native device has a single reader, so the image explicitly sets
`devd_enable="NO"` and no competing host reader may retain it. A service
override keeps the native queue active while devd is disabled. This replaces
the earlier requirement for an isolated Sony-only stream. No new device,
symlink, queue, kernel hook or syscall adapter is added.

`config/devfs.orbis.rules` unhides **only `devctl`**, not `devctl2` or storage
devices. `tools/build/mkimage.sh` installs the explicit devd setting with its
reason. The native-device record is in `contracts/orbis/devices.toml`; guest
coverage is the `devctl` group in `tests/orbis/run.py`.

**Native nonblocking caveat:** an initial flags-4 open does not initialize
this pinned driver's separate nonblock field. The EAGAIN test therefore
clears then sets native FIONBIO explicitly; another probe tests the unmodified consumer's
open/read sequence without that ioctl. ShellCore was not observed issuing
FIONBIO in the READ path. Do not claim that a quiet raw open/read returns
EAGAIN merely because the file has O_NONBLOCK. S24 must establish the effect
on original userspace; sorter construction precedes the reader thread.

## Original userspace, before choosing the device

Original decrypted files were read from local
`obj/ps4fw-11.00/11.00/system/`. H below means SceShellCore; C means
libSceAutoMounterClient. Addresses are image-relative ELF VAs. Imported
targets were resolved with the ELF dynamic relocations and the known-name
dictionary at orbdata `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, pinned by
`contracts/orbdata.lock`. Current LLVM disassembly rechecked the open/reader
and client initialization; prior r45 analysis provided navigation for sorter
construction. Private analysis is under `/private/tmp/op-devctl/`.

| Image | SHA-256 |
|---|---|
| SceShellCore.elf | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| libSceAutoMounterClient.sprx | `a74e33971c4d65ff5e4b2ae4267c8ea0283f3323e864bdf9c560bad373ae0755` |

**READ:** the supplied library inventory contains
`libSceAutoMounterClient.sprx`, rather than a standalone
`libSceAutoMounter.sprx`. The device reader and EventSorter implementation
are linked into ShellCore. The client library has no `/dev/devctl` literal
or open/read/poll/kqueue/ioctl imports. C+0x530…0x6a8 initializes USB-storage
support, registers internal callbacks, obtains the existing device list,
and initializes each listed device. The empty-list branch at C+0x67e
returns zero. This is separate from the ShellCore stream reader; it is not
evidence of a second devctl consumer or a required attach-event replay.

| Original location | Behavior, in our words (READ) |
|---|---|
| H+0x176cc0…0x176d5f | Reads external-HDD policy from RegMgr `0x78408400`. A zero policy does not skip the devctl open. |
| H+0x176d5f…0x176dd1 | Calls imported `sceKernelOpen` on `/dev/devctl`, flags **4**, third argument zero: **O_RDONLY plus O_NONBLOCK**. Stores the descriptor globally; a negative result returns before creating EventSorter. |
| H+0x176d7c…0x17717e | Initializes disc/external-storage components and callbacks. Calls sorter setup at H+0x176f9b, then creates the `SceAutoMount` thread at H+0x177156. There is no devctl read or wait for a devctl record in this initializer. Other subsystem errors remain independent dependencies. |
| H+0x173cc0…0x173f46 | Allocates/initializes EventSorter through H+0x18e470, configures event IDs `0x310006` and `0x320006`, starts its worker, and registers callbacks. These are userspace event IDs, not devctl text types or kernel subscription ioctls. |
| H+0x173f50…0x174120 | Media-listener setup rejects a null sorter with `0x80f40009`. Starting an existing sorter does not wait for a devctl record. |
| H+0x177190…0x17719e | The new thread initializes its notification resources, then enters H+0x177370, the devctl reader. |
| H+0x17739b…0x17741d | Before its read loop, queries `/dev/cd0` state and conditionally performs optical-device work. A query error is logged and proceeds to the loop. This is an inventory/state query, not a required initial stream record. |
| H+0x17745a…0x177487 | Calls imported `sceKernelRead` for **0x3ff / 1,023 bytes**, checks the result, and adds its own trailing NUL on positive reads. The data is parsed as text, not a binary header/payload structure. |
| H+0x1774b4…0x1774de | Ignores records whose first byte is not `!`. Tries the DEVFS/CDEV notification fields: type token (up to 16 characters) and cdev token (up to 63). |
| H+0x1775b0…0x1775d4, H+0x177450 | A nonpositive read is logged; `0x80020023` is explicitly recognized as EAGAIN. The loop sleeps **one second** before retrying, including after other read failures. Returning zero repeatedly is an error/logging path, not an appropriate idle contract. |

No poll, select, kqueue registration, write or device-specific ioctl on this
descriptor occurs in the inspected initializer/reader path. That finding
is scoped to this consumer; it does not establish their retail absence
across all Sony userspace.

### Notifications and startup requirements

**READ**, H+0x1774b4…0x177da3:

- DEVFS system, CDEV subsystem: **CREATE** and **DESTROY**, with a `cdev`
  name beginning with `da`, enter USB-storage handling. Names containing
  `daiscsi` are excluded; `.crypt` names are filtered according to the
  external-HDD policy. The consumer builds `/dev/` paths from device names.
- CAM system, SCSI_CD subsystem: **MEDIA_EVENT**, with a cdev name, triggers
  optical-media state processing.
- UMASS system, EXTHDD subsystem: **RESUME_TIMEOUT**, with a cdev name,
  triggers the external-storage timeout path.
- CAM/SCSI_CD **ERROR** for the specifically checked `cd0_048000` name
  enters a separate optical-error handler.
- Generic FreeBSD `+` attach, `-` detach and `?` nomatch lines are ignored
  by this loop. They are not the CREATE/DESTROY notifications above.

The parser processes one read as one notification; no assembly of split
records was found. A future producer should preserve complete text records
and choose a bounded length compatible with this reader. Newline framing
is established for FreeBSD devctl below, not measured from a retail Sony
stream in this task.

**INFERRED:** no mandatory first notification, attach replay, stream-ready
acknowledgment, or notification count gates AutoMount/EventSorter setup on
this path. With no modeled Sony-visible removable storage, the consumer can
wait without CREATE/DESTROY, MEDIA_EVENT, RESUME_TIMEOUT or ERROR records.
The latter two are exceptional conditions, not startup-success tokens.
A nonblocking quiet stream returning EAGAIN matches the explicit retry
branch. A blocking-open variant should sleep interruptibly rather than
return EOF, but that variant is **ASSUMED**, not what ShellCore opens here.

**OPEN:** the quiet stream has not been tested with original ShellCore.
It cannot guarantee that disc setup, later inventory queries, mounts,
callbacks or other initializers succeed. Missing notifications also mean
that USB hotplug and optical/media changes are not implemented. This task
does not invent successful mounts or disconnected records.

**MEASURED retail provision:** `tests/experiments/t2_dev_list.expected:9`
lists devctl as a character device, 0600, uid/gid zero. It does not establish
its open exclusivity, read results, ioctls, or notification contents.
**MEASURED OpenProspero r45:** open flags 4 fail ENOENT before sorter setup;
MediaEventListener subsequently reports the absent sorter. See
[r45 E2/E3](t2-diag-r45.md). Every nonzero startup-table initializer result
independently latches the safe-mode reboot policy; DataTransfer remains an
independent failure. No latch or Sony initializer was modified.

## Comparison with native FreeBSD

**READ**, pinned FreeBSD `03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`:
`sys/kern/kern_devctl.c` (especially `devctl_init`, `devopen`, `devread`,
`devioctl`, `devpoll`, `devkqfilter`), `share/man/man4/devctl.4`, and
`sbin/devd/devd.cc:1048`. Sources were read only.
The public [devctl manual](https://man.freebsd.org/cgi/man.cgi?manpath=FreeBSD+13.1-RELEASE&query=devctl&sektion=4)
also describes its text protocol and single-reader design; the pinned
source, rather than that older manual version, determines details here.

Native devctl is a global 0600 root:wheel cdev created without jail-specific
credentials. `devopen` allows one active opener, regardless of access mode;
another gets EBUSY. There is no Sony-personality or jail-event filter.
Normal host devd opens it O_RDONLY|O_CLOEXEC and retains it. A devfs unhide
would therefore expose the host stream or contend with devd, not create a
private Sony stream. The owner now accepts that shared endpoint; the image
reserves its reader by disabling devd rather than adding a personality filter.

Native reads consume one newline-terminated ASCII record; a small read
discards the untransferred suffix. Empty blocking reads wait interruptibly;
the driver's nonblocking mode gives EAGAIN. FIONBIO/FIOASYNC and SIGIO-owner
controls are supported; poll and EVFILT_READ reflect the queue. The stream includes
`!` notifications as well as `+`, `-` and `?` device-tree events. It is not
an initial inventory API or a binary Sony event queue.

**READ nuance:** this pinned native `devopen` ignores its `oflags` argument,
and `devread` tests the driver's `nonblock` field rather than its `ioflag`
argument. FIONBIO sets that field. The inspected native devfs open path does
not issue FIONBIO to initialize it. Thus a direct flags-4 open alone should
not be assumed to provide EAGAIN on native devctl. The owner selected native
semantics unchanged; the focused guest test below checks this distinction.

## Why the earlier isolated-device design was discarded

The first research turn tested a separate Sony cdev with a covering devfs
symlink. **MEASURED OpenProspero**, `/private/tmp/op-devctl/run/`: after
rule reapplication and symlink removal, native devctl became visible.
**READ:** FreeBSD devfs unhide clears the same DE_WHITEOUT bit that removal
sets; there is no independent removal protection. That candidate was removed.
The owner-selected native node requires neither that alias nor a devfs rule
extension. The original failed test logs remain in scratch; they are not
validation of this implementation.

## Implemented native contract

The consumer requirements are **READ** as above. Selecting the global native
stream and accepting host-event visibility are **owner policy**, not a
measured retail isolation contract. Other behavior comes from native FreeBSD;
there is no Sony event fabrication or compatibility ioctl implementation.

| Surface | Behavior and evidence boundary |
|---|---|
| Namespace/metadata | Native `/dev/devctl`, no symlink, unhidden by ruleset 100; 0600 root:wheel. Native `devctl2`, physical disks and md disks stay hidden. Retail devctl metadata matches the fixture above. |
| Open | READ consumer flags 4, O_RDONLY plus O_NONBLOCK; native root access in either prison0 or the jail. One reader globally; another opener gets EBUSY. |
| Quiet read | A native FIONBIO clear/set toggle enables EAGAIN without returned data. Raw flags-4 behavior is separately probed; no extra ioctl is attributed to ShellCore. |
| Records | Native host notifications, including newline-terminated DEVFS/CDEV CREATE records. Host visibility is intentional, including names for disks that the jail cannot open. |
| Readiness/control | Native poll/kqueue and supported ioctls retain their implementations. Guest probes exercise poll readiness and FIONBIO; no Sony-specific ioctl was required by READ. |
| Lifetime | Native last close releases exclusivity and resets the driver's nonblock state. Host devd is disabled; no test reader or scratch md device may survive the guest test. |

`devd_enable="NO"` is explicit because omission would use the base image's
service default. **READ installed base rc scripts:** `/etc/rc.d/devd`
otherwise invokes `devd_off`, setting `hw.bus.devctl_queue=0`. The image
therefore installs `/etc/rc.conf.d/devd` with `devd_offcmd=":"`. This uses
native rc.subr's service-configuration override, loaded after the script
defines its hook. A global rc.conf offcmd override alone is insufficient at
boot: rc.subr caches the already-loaded global configuration. No base rc
script or kernel source is modified.

**MEASURED diagnostic experiment:** the initial disabled-devd image logged
`hw.bus.devctl_queue: 1000 -> 0` and warned that the DEVCTL UMA keg still
contained 154 items. Reading queued boot records then faulted in
`uma_zfree_arg` from native `devread` (the full backtrace is in
`/private/tmp/op-devctl-native/diagnose/console.log`). The guest tests now
refuse to read a disabled queue, and the service-specific override prevents
that boot transition. Do not disable the queue after boot as a substitute
for reserving its single reader.

FIONBIO also needs care: kern_ioctl skips the driver when the requested
file flag already matches. Since flags-4 open already sets the file bit,
the synthetic nonblocking test explicitly clears and then enables it to
initialize native devctl's separate field. Neither operation is attributed
to the original ShellCore reader.

The daemon setting is an image policy, not a kernel prohibition on a future
manual devd start or another program opening the device. The supervisor must
continue to reserve this single reader for AutoMount.

## Validation

The focused guest test runs in the disposable VM, with host commands only
in prison0. It checks no devd process and no devctl holders before and after
its work. A Sony process opens with flags 4, explicitly toggles FIONBIO off then on,
drains boot events, and checks EAGAIN with an unchanged buffer and quiet
poll. The host attaches a **1 MiB malloc-backed md disk**; the Sony reader
must receive its textual CREATE record while the disk itself remains hidden.
The same probe is built as a native executable and repeats the event test
in prison0. Competing opens in both directions must report EBUSY. Scratch
md units are detached and readers are reaped on success and failure.

A separate fresh-open probe issues no FIONBIO. It consumes any delayed host
records before classifying the quiet read. An actually sleeping read is
interrupted with SIGUSR1, requiring EINTR and no buffer mutation; an immediate
EAGAIN must likewise leave the buffer unchanged. Sony and native raw results
must match. The native CV wait name is `dev cv` (READ from the staged FreeBSD
kernel); checking for a wait named `devctl` would incorrectly miss it. It exits from the handler, without
using an unimplemented Sony sigreturn. This is compared with the same native
probe. Rule reapplication and successful opens after last close are checked.

**MEASURED OpenProspero final validation, 2026-10-24:**

- `python3 -W ignore::ResourceWarning -m unittest discover -s tests/orbis
  -p 'test_*.py'`: **526 tests, no failures, five skips**. The first full run
  hit the existing lifecycle timeout-diagnostic race; its isolated 11-test
  rerun and this final full rerun pass. Two new host tests check the precise
  rule, devd settings, probe builds and runnable device-contract anchor.
- `python3 tools/contracts/contracts.py check`: pass (**365 syscall records,
  34 structs**). `git diff --check` and shell syntax checks: pass.
- Focused command: `TMPDIR=/private/tmp/op-devctl-native
  IMAGE=/private/tmp/op-devctl-native/openprospero.raw python3
  tests/orbis/run.py --out /private/tmp/op-devctl-native/run --no-build
  --no-image --only devctl`: **10/10 checks pass**, exit **5** for a partial
  run, clean poweroff, no panic. This is not the full merge gate.
- `run/results.log` records the Sony and native readers receiving a
  newline-terminated DEVFS/CDEV CREATE notification for `md0`, opposing
  opens getting EBUSY, the md node remaining hidden, quiet EAGAIN and no
  buffer mutation after the FIONBIO toggle, quiet poll, successful reopen
  after last close and rule reapplication, 0600 root:wheel, no devd process,
  an enabled queue and no remaining devctl holder. Scratch md units are
  detached by the harness.
- **Raw flags-4 quiet reads block in both Sony and native processes.** Both
  enter the native `dev cv` wait, are interrupted with SIGUSR1, and expose
  EINTR with unchanged buffers. The raw test does not issue FIONBIO. Thus
  the requested EAGAIN behavior is established **with the explicit toggle**,
  not for original ShellCore's open/read sequence alone. This is a measured
  native compatibility limit; no syscall shim or driver change conceals it.

The private image used the existing staged kernel/module plus the current
rule file, exact mkimage rc configuration, current test probes and dispatch
plan. No kernel code changed. Tested SHA-256 values:

| Artifact | SHA-256 |
|---|---|
| Native kernel | `627b5e727578c7541fe4e43b945bfc311cdfb2bae348740bb5cb809d206a223a` |
| orbis.ko | `105e94a3aef7f09331c32f6bd4ab3ebbea68fb74a8f97082c25fcd57856980ae` |

Logs and build recipes remain under `/private/tmp/op-devctl-native/`.
The UFS intermediate, final raw disk and private staging tree were deleted
once QEMU exited. These synthetic tests do not establish original
AutoMount/EventSorter success.

## S24 re-run — supervisor to fill

No original-userspace S24 run was performed here. Record the original
flags-4 open result; whether its reader blocks, receives host records or
returns EAGAIN; AutoMount result; actual EventSorter construction and
subscriptions; MediaEventListener result; and any remaining startup-table
failures and deferred safe-mode reboot. Do not infer T2 success from these
synthetic device probes or clear the original startup error latch.

## Proposed chapter 07 amendment text (not applied)

> **2026-10-24, native devctl (op-mol.46, owner decision).** Original
> ShellCore opens `/dev/devctl` read-only and nonblocking, then its AutoMount
> thread reads textual notifications in buffers of 1,023 bytes (READ).
> Ruleset 100 exposes native FreeBSD devctl as an explicit exception to this
> chapter's host-devices-hidden policy. The jail intentionally sees host
> device events; this security cost is accepted as P4. Native devctl has one
> reader shared with the host, so the VM image explicitly disables devd and
> no competing host reader may hold the device. Its service-specific off
> hook override preserves the native queue, which the base disabled-service
> path otherwise destroys. This adds no kernel device
> or event forwarding service. Other disks and devctl2 stay hidden. Native
> semantics remain in force: this pinned driver needs FIONBIO to enable its
> nonblocking field; flags 4 alone do not establish EAGAIN on a quiet read.
> Sorter construction precedes the reader; original-userspace integration
> remains for S24. Research and tests: `docs/research/t2-devctl.md` and the
> `devctl` group in `tests/orbis/run.py`.
