# T2 AJM boot admission (op-mol.78)

2026-10-26. Inventory recorded before implementation. READ evidence is from
11.00 decrypted **userspace only** in `~/src/orbkit-dev/obj/ps4fw-11.00/11.00/`
and symbol names in `~/src/orbkit-dev/orbdata/external/ps4libdoc/known-names.json`.
Offsets are module-relative VAs. No kernel image was inspected. S24 was not run.

## Exact failing call

MEASURED-VM, existing `obj/s24/runs/r90-nodraw`: trace.txt:52345 has ShellUI
PID 1406 opening `/dev/ajm` O_RDONLY, ENOENT. At lines 54196–54198 it issues
`c0288903`, then two `c0288904` requests on fd -1, all EBADF. terminal.txt:1243
prints `scePssSoundPlayerInitialize() res=80b3f001`; Mono subsequently aborts
on the missing `Sce.PlayStation.Core.Audio.Sound:NewFromFileImage` icall.

READ: libSceAudiodec's module initializer +210 tail-calls
`sceAjmInitialize(0, &context)` at +219. libSceAjm +190 implements that context
as an ordinary open fd; +1be opens `/dev/ajm` with flags 0. ENOENT becomes
`0x80930001` at +1f2 and the context stays -1. Audiodec's initializer does not
repair that fd.

The sound initializer is libScePsm +24fe0 -> +1bc70 -> +2eae0 -> +2f7b0 ->
+37750. At +37a9c it calls +3bb50 -> +40870. **The first failing call within
that adapter is `sceAudiodecInitLibrary(1)` at +4088e.** Audiodec +230 maps type
1 to AJM module 1 (jump table at +6460), then +2da calls
`sceAjmModuleRegister(-1, 1, 0)`. Ajm +456 issues `c0288903`; EBADF maps to
`0x80930002` (+469..+471). Psm +40880 presets **0x80b3f001**, and
+40893..+4089c returns it for this negative result (only `0x80930009`, already
registered, is tolerated). +37ab5 preserves the result through cleanup.
The two unregisters are cleanup from +37629 -> +408d0 (types 2 then 1), not
successful initialization or decode attempts.

The caller +bf34a tests the sound initializer's result; failure branches through
+bf353/+bf390 and skips the audio registration loop at +bf506..+bf545. Its
+29e7b0 table includes the NewFromFileImage icall (string pointer at
+29e7c0 -> +20dad8). The constant is a Psm
adapter error, not an AJM ioctl result and not evidence of AudioOut failure.

## Startup inventory and success path

| Library / callsite | Request / layout | Required consumer |
| --- | --- | --- |
| Ajm +1be, Audiodec +219 | open `/dev/ajm`, O_RDONLY | context is the returned fd; no initialize ioctl |
| Psm +4088e, Audiodec +2da, Ajm +456 | `c0288903`, INOUT 40 bytes; i32 result +0, module u32 +8; other bytes undefined | register module 1; result 0 or already-registered `80930009` |
| Psm +408a3, same adapter | same command, module 0 (Audiodec type 2) | register module 0; same result convention |
| Psm +408db/+408f5, Ajm +4f1 | `c0288904`, INOUT 40 bytes; result +0, module +8 | unregister modules 0/1; absent `8093000a` tolerated |
| Audiodec +226, Ajm +238 | `c0288900`, INOUT 40 bytes; result +0, rest undefined | result must be zero, then library closes fd at +24f |

**No AJM instance or batch is required by sound-player initialization.**
Psm +40950 allocates decoder *objects*; constructors +40b60/+413d0 set
`+46c` decoder-context pointer to zero and initialize CPU buffer fields. They
do not call AudiodecCreateDecoder. Psm calls that later at +40dd3/+40ee0 and
+4163c/+41712 when a sound is loaded. AudiodecCreateDecoder can itself issue
control and/or initial run batches (+989..+a45 and codec-specific branches),
so admitting instance creation would imply a substantially larger contract.
Decision: reject **all** instance, memory-registration and batch commands
with ENOTTY, before accessing nested pointers; no silence completion, batch
ID, decoded bytes or audio data is fabricated. This is sufficient for the
READ idle registration path; it deliberately does not make loading encoded
sounds work.

After AJM registration, Psm +37efe/+37f15 configures normal and optional
`0x400` output via +380f0 -> +38950 -> +3f8f0. +3f09d calls
`sceAudioOutInit`; +3f030 chooses 48000 Hz, stereo for normal output and
8 channels for `0x400`, 32-bit samples. **Opening the normal output port is
also required before successful return:** +37fde calls +3e610, whose virtual
method +98 resolves through vtable +299208/+2992a0 to +3fdf0, then +3fe40.
That calls `sceAudioOutOpen` (+3fed3) or `sceAudioOutOpenEx` (+3fec4). The
optional secondary output follows at +38008. Volume/output calls are separate
playback operations. AudioOut +d40 uses Mbus, IPMI audio service and named event flags;
Open +420 delegates to its userspace port/service machinery. These are
independent prerequisites after the failing AJM call, not additional AJM
ioctls. This tree has no AJM-backed AudioOut port implementation; r90 has a
running original audiod and existing IPC/event support, but its failed writes
on fd -1 do not prove a functioning output port. This task makes no end-to-end
AudioOut or ShellUI success claim.

## ASSUMED boot policy

Follow chapter 07's cdev, full-command dispatch, Sony-only personality,
unknown-ENOTTY diagnostics and filtered jail exposure, without editing the
architecture documents. Reuse the UVD/VCE cdevpriv/aspace/module lifetime and
interruptible codec sx lock. Retail `t2_dev_list.expected:84` measures AJM
as character device root:wheel **0644** (mode 0x21a4). Expose only `ajm` in
ruleset 100; native open/ioctl/mmap fail EPERM.

Only modules 0 and 1 are admitted, as inert per-open bits. ASSUMED duplicate
registration reports `80930009`, absent unregister `8093000a` in the result
field (ioctl itself succeeds). Unsupported module values fail EINVAL without
changing the envelope or state. A successful finalize clears registration and
invalidates subsequent startup requests on that open (EINVAL); duplicate fds
share this state, fresh opens do not. Only the defined result word is written;
undefined input/padding is ignored and preserved. No nested pointer is read.
Last close releases state and the held aspace; copying fork and either exec
cannot reuse it, RFMEM can until exec. All unknown full request identities,
including altered sizes/directions and work submissions, remain ENOTTY with
16 distinct diagnostics plus a bounded saturation diagnostic/counter.
Read/write remain unsupported; mmap is EINVAL. No completion producer exists.

## Requests deliberately outside the initial boot contract

The r91 correction below supersedes command 05 with an explicit codec refusal.
All are READ 40-byte INOUT `c02889xx` envelopes in libSceAjm. They remain
ENOTTY, regardless of active/finalized state; the boot driver never follows
addresses in them. They are tested with poison nested addresses.

| Suffix / Ajm ioctl callsite | Public operation |
| --- | --- |
| 01 / +30b | MemoryRegister |
| 02 / +3ad | MemoryUnregister |
| 05 / +5cf | InstanceCreate (flags u64 +8, codec u32 +16, output ID i32 +20) |
| 06 / +817 | InstanceDestroy (instance u32 +8) |
| 07 / +8d7 | BatchStartBuffer (commands VA u64 +8, size u32 +16, priority u32 +20, auxiliary pointer u64 +24, output ID i32 +32) |
| 08 / +98e | BatchWait (batch u32 +8, timeout u32 +12, error pointer u64 +16) |
| 09 / +a47 | BatchCancel (batch u32 +8) |
| 0a / +6ac | InstanceExtend |
| 0b / +77c | InstanceSwitch |

## Validation and handoff

MEASURED-HOST:

- `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis`:
  **711 tests, OK, 8 skipped**. Includes ASan/UBSan execution of the production
  AJM dispatcher plus codec cdevpriv/lock/lifetime code, node/open failure
  unwind, exact preserved-envelope outputs, malformed command identities,
  invalid module selectors, independent opens, finalize, bounded diagnostics,
  interruptible lock errors, native/aspace refusal and last-close reclamation.
- `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tools/contracts`:
  **117 tests, OK**.
- `PYTHONDONTWRITEBYTECODE=1 python3 tools/contracts/contracts.py check`:
  **365 syscalls, 39 structs, OK**. AJM device record remains **partial**.
- All **58** module translation units compile/link against the existing real
  FreeBSD headers and kernel flags into `/private/tmp/op-ajmboot/module/orbis.ko`.
  Outputs are private; no writes to FreeBSD sources or their shared build tree.
- `git diff --check` and separate whitespace/newline checks of new files pass.

MEASURED-VM: offline 8-CPU TCG, rebuilt module in a private qcow2 overlay of
the existing image. **13/13 runner checks PASS (PARTIAL)**, including AJM,
codec boot, graphics boot and S03 events. The AJM fixture prints **40 passing
assertion lines** and exit 0. Native fixtures pass in prison0 and the Sony
jail; `/dev/ajm` reports `644:0:0`. Copying fork and Sony/native exec refuse
the inherited context, RFMEM preserves it, duplicate close preserves modules,
separate opens and close/reopen have independent state. Unsupported work
requests preserve their poison envelopes. The VM shuts down without panic.

```sh
IMAGE=/private/tmp/op-ajmboot/openprospero.qcow2 \
QEMU=/private/tmp/op-ajmboot/qemu-offline.py \
PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/run.py --no-build --no-image \
  --out /private/tmp/op-ajmboot --only ajm_boot --only codec_boot \
  --only gc_boot --only events
```

Runner exit **5** means a successful focused partial run, not a full merge
gate. Evidence in `/private/tmp/op-ajmboot/`: `all-host.log`,
`focused-host.log`, `contract-tests.log`, `contracts.log`, `build.log`,
`vm.log`, `checks.txt`, `results.log`, `console.log`; annotated userspace
analysis stays private there. No Sony bytes are checked in. No S24, Beads,
commit/push, architecture/ADR, pins/patches or FreeBSD-source changes.
The remaining integration boundary is the original AudioOut service/port and
any later encoded-sound creation; these focused probes do not establish that
ShellUI's sound initialization or subsequent Mono application now succeeds.

## r91 correction: the next failure and audiod core (2026-10-26)

This section supersedes the initial module allowlist and instance refusal above.
Only existing supervisor captures were read; this work did not run S24.

### Evidence from r87, r90 and r91

MEASURED-VM: r87 trace:6739/6763 and r90-nodraw trace:27104/27658 show
original audiod's two `/dev/ajm` opens returning ENOENT, with instance-create
requests on fd -1 returning EBADF. Neither capture's cores.txt contains an
audiod core. Their ShellUI instances fail the first decoder registration,
so they never attempt the PSM AudioOut port startup.

In **r91-nodraw**, trace:52540 shows ShellUI PID 1407 opening `/dev/ajm`
O_RDONLY as **fd 4**, success. Both `c0288903` calls at :54474/:54478 return
**0**, so jail exposure and the decoder module arguments no longer block it.
Its AudioOut library uses IPC, not a direct `/dev/aout*` open. At :54610 onward
it sends real audio-service methods `12340000`, `1234000f`, `12340001`, and
`12340002`; the last call loses the server and returns **ESRCH** at :55100.
terminal.txt:1238 reports the restricted channel 7 open; :1241 reports
`sceAudioOutOpen` error **80020003**, and :1242 the PSM adapter error
**80b3f001**. READ PSM +3fed3 calls `sceAudioOutOpen`, +3fed8 takes its
negative-result branch, and +3ffae supplies **80b3f001** for this error.
The unregisters at trace:55109–55112 are cleanup, not the cause.

Audiod PID 1400 opens AJM **fd 6** at :27542, registers a codec at :27543
(EINVAL), then tries instance creation at :27567 (ENOTTY). The corresponding
DTS sequence uses **fd 7**, :27639–27646. READ original libSceAc3Enc +1dc/+362
selects codec **7**; libSceDtsEnc +1dc selects **10**. Their startup registers the
module then creates an encoder. On a negative InstanceCreate result both
libraries return before building an initial control batch. Original audiod
+3d0d6/+3d684 ignores the failed encoder creation and retains its invalid
encoder sentinel. These are optional encoders; neither negative result is
the instruction that crashes. Previously ENOENT skipped the encoder modules'
registration/mutex-init branch; the callers still attempted InstanceCreate.

The new core is a **shared-memory page fault**, exposed by ShellUI advancing
past AJM initialization. cores.txt records RIP **0x41c87a**, RAX
**0x8003c8020**, RCX **0x40c**, client PID **0x57f**, channel **7**.
READ audiod +1c87a executes `movl 0x3c(%rax,%rcx,4),%edx`; +f5b0 computes
RCX = channel * 0x94. The fault address is **0x8003c908c**, offset **0x108c**
from the client's control mapping at 0x8003c8000. The VM map is 16 KiB long,
but its POSIX shm object was truncated to **0xf28** bytes by original
AudioOut +3ff9/+3eec. Native FreeBSD backs that extent with one 4 KiB page;
the read falls in its unbacked second native page and raises SIGBUS. Audiod
+f835 maps this same object by its real fstat size and +f881 advances the
control pointer by 32. This is unrelated to a null encoder or rejected batch.
The stack is +1c87a <- +fa4d <- +2aaf0 <- original IPMI dispatcher, matching
the pending AudioOut open. The process exits by signal at trace:55101 and
the client receives ESRCH immediately afterward.

### Revised contract

- AJM now admits inert module registrations **0, 1, 7, 10**, independently per
  open. Other in-range codecs return the READ library error **80930008**
  (`codec is not supported`), rather than a syscall EINVAL that libSceAjm
  mislabels as `context does not exist`.
- Full command **c0288905** is recognized solely to **decline** instance
  creation: codec at +16, flags u64 +8, result +0, ID +20. Registered codecs
  return **80930008**, unregistered codecs **8093000a**, ID **-1**. No instance
  is created; no flag, data buffer or nested pointer is interpreted. Other
  bytes remain unchanged. Codecs >22 fail EINVAL without output. Finalized
  opens remain invalid. All batches and memory requests remain ENOTTY.
  Encoder initialization consequently completes its mutex setup and takes
  the supported negative-create branch without submitting a control batch.
- A Sony-only **480 ftruncate adapter** supplies 16-KiB extents for ordinary
  POSIX shm. **ASSUMED bounded boot policy:** its rounded extent is also
  visible through fstat. This deliberately does not claim exact retail
  logical-length semantics for sub-page shm truncation. Zero releases the
  object; growth/shrink operate on rounded extents using native fo_truncate.
  Regular files keep exact byte lengths; native processes retain native
  ftruncate; native large-page shm retains its own alignment requirements.
  Negative lengths, descriptor/capability checks, FWRITE errors, seals,
  allocation/accounting and lifetime stay with native file operations.
  Rounding overflow fails EFBIG. The adapter holds the selected file through
  the operation and never re-resolves the descriptor after checking its type.
  No filename, PID, Sony code address or audio-service response is special-cased.

This shm adapter fixes the reached crash without creating hardware audio nodes,
accepting real codec work or manufacturing an AudioOut service response.

### Focused original-service probe

The standalone original daemon is feasible: `tests/orbis/ajm_audiod_native.c`
execs original 11.00 audiod in the Sony jail with a retained real fd-3 UMD
socket peer. It does not send UMD events or start SysCore. The optional client
`tests/orbis/images/ajm_audio.c` runs through the original libkernel CRT,
Sysmodule, Audiodec and AudioOut exports. It calls the same decoder types,
restricted normal output parameters (255, 0, 0, 256, 48000, 0x10004), and
secondary output parameters (255, 1, 0, 256, 48000, 0x10005), then closes both.
No encoded sound or PCM buffer is submitted.

An initial isolated run correctly stopped at missing `SceMbusIpc` inside
AudioOutInit; that endpoint belongs to SysCore and is present in the real S24.
The final focused setup uses **test-only** `ajm_mbus.c`: an in-memory registry
that accepts actual Mbus connect/register/remove requests, retains each real
client handle/PID, rejects duplicate/absent entries and checks registrations
balance after both clients exit. It consumes native IPMI client-death
notifications, releases that session's handles and destroys the ended session.
It has no devices, focus, routing or event producer;
unrecognized methods fail. It is not a production Mbus implementation or
retail Mbus measurement. The original audiod alone supplies every AudioOut
service reply, and no original executable is patched.

MEASURED-VM (original AudioOut export run): decoder registrations return 0,
AudioOutInit returns 0, restricted normal port returns **0x20000007** and
secondary port **0x20010008**. Both close and decoder termination succeed;
audiod remains alive after the client exits; there is no core. Its AC3/DTS
startup issues module 7/10 registrations and declined instances, without any
AJM BatchStart request. This exercises the exact channel that faulted in r91,
using the original producer and original client library.

### Initial Sony thread policy: a second startup dependency

The full original PSM initializer exposes a further dependency after the port
opens. READ libkernel_sys +8c50 returns a pthread's cached scheduling policy;
+c2f0 accepts only FIFO (1) or RR (3) for `pthread_setschedparam`. A fresh Sony
process previously received native NORMAL from the initial `rtprio_thread`
lookup, which libkernel maps to OTHER (2). Its default inherit-scheduling
attribute propagates that policy to PSM's output worker. PSM +2e710 obtains
the policy, queries its limits and calls `pthread_setschedparam` with that
same policy. The OTHER setter fails EINVAL inside the original library;
PSM +3ffd8 then destroys the worker and joins it at +2e6ab. Its output-flush
wait needs unavailable hardware timing, so the isolated probe waits in cleanup.
This failure was beyond the r91 audiod crash and is not an AJM batch failure.

MEASURED-VM before the default-policy correction: policy queries return
min 0/max 167 for policy 2; the main thread's DTrace user stack passes through
PSM +2e6b0 and +3fd5f (join/cleanup), while its worker waits in `evf_wait`.
Selecting FIFO/700 through the original pthread API makes the unmodified
PSM initializer return 0 and open channels 7 and 8. That experiment identifies
the dependency; the final fixture does **not** select a policy itself.

**ASSUMED boot default:** Sony `sv_setregs` now publishes FIFO/700 using the
existing per-thread approximation. This matches the READ default libkernel
attribute (common libkernel +582a8; see t2-thr-new.md), but the initial-thread
default itself has not been measured on retail. Actual threads run as native
timeshare. No scheduling privilege is granted. Old Sony state is still cleared
on exec; only entry to a Sony image publishes the new default, so exec into
native code clears it. Explicit changes and thread/fork inheritance retain
their existing rules. Host tests cover default publication, native scheduling,
old-state cleanup and independent inherited records; guest startup and native
twins check the two different initial readbacks.

The optional PSM client obtains the real module base via its exported
`PsmFramework::RegisterInternalCall` (+c2250), calls the original restricted
option (+1bc10) and sound initializer (+24fe0), and exits. Neither original
code nor original data is patched. It does not request a sound or a decode.
It deliberately omits sound finalization: the original null-output drain
waits for hardware timing absent from this focused VM. The separate export
client tests real port closes; this work does not implement playback timing,
PCM transport, encoded audio or a successful full ShellUI/Mono boot.

MEASURED-VM with the final module and no client scheduling workaround:
original **scePssSoundPlayerInitialize = 00000000**; the original AudioOut
client opens/closes both ports and releases both decoder registrations;
original audiod remains alive afterward, with **no core**. DTrace records
module **7** and **10** registrations returning 0, and their InstanceCreate
results **80930008**, IDs **ffffffff**. The only AJM commands in both
original clients and audiod are register, unregister and declined create;
there is **no batch submit**. The test bus observes balanced registrations
and client-death cleanup with no unknown methods. Evidence is retained in
`/private/tmp/op-ajmfix/original-console.log` and `original-proof.log`.

### Final validation of the r91 correction

- Full host discovery: **715 tests OK, 8 skipped**; includes production AJM
  and shm handlers under ASan/UBSan, priority state/lifetime tests, guest
  builds and the optional original-library client/launcher build.
- Contract test discovery: **117 tests OK**. Contracts check: **365 syscalls,
  39 structs OK**. `git diff --check` passes.
- All **59** module translation units compile/link against the existing real
  FreeBSD headers into a private module; no shared build tree is modified.
- Offline 8-CPU TCG with that module: **20/20 checks PASS (PARTIAL)** for
  AJM, codec/graphics boot, S03 events, thread priorities and startup syscalls.
  The shm fixture reads/writes the exact +108c fault offset and +3fff tail,
  verifies two shared mappings, zero/regrow, last-close lifetime and native
  byte extents. Native jailed FIFO still gets EPERM. Sony/default and native
  initial-priority readbacks both pass. The VM shuts down without panic.
- Separate original-audiod/original-PSM run: **PASS**, as recorded above.

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tools/contracts
python3 tools/contracts/contracts.py check
git diff --check
IMAGE=/private/tmp/op-ajmfix/openprospero.qcow2 \
QEMU=/private/tmp/op-ajmfix/qemu-offline.py PYTHONDONTWRITEBYTECODE=1 \
python3 tests/orbis/run.py --no-build --no-image --out /private/tmp/op-ajmfix \
  --only ajm_boot --only codec_boot --only gc_boot --only events \
  --only thr_prio --only start_syscalls
```

Focused runner exit **5** denotes success with partial coverage. Private
artifacts: `all-final-host.log`, `contract-final-tests.log`,
`contracts-final.log`, `build.log`, `vm-final.log`, `checks.txt`, `results.log`,
`console.log`, `original-console.log`, `original-proof.log`; the optional
original-service orchestration is retained as `original.py` beside them.
No real S24 was run. No Beads, commits, protected-path writes, architecture
or ADR edits were performed. Retail shm logical lengths and the initial
thread default remain explicitly ASSUMED; playback/drain timing is absent.

## S24 re-run (r92-nodraw, 2026-10-26)

MEASURED (opgpu no-draw mode): no `0x80b3f001`, no unregistered audio icalls, no process dumps core,
audiod stays alive; ShellUI reaches `SystemSound::Initialize()` and is still relaunched (32 deletions);
the next cause is open.
