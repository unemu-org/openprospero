# T2: ShellUI heartbeat — Mono shutdown suspension retry (op-mol.77)

2026-10-26, branch `t2/shellui-heartbeat`, starting commit `89e420b`.

**MEASURED** means a recorded run or check. **READ** means inspection of
project source or decrypted **userspace** modules. Interpretations and
unproved mechanisms are stated explicitly. No retail kernel was read or
analysed; no Sony bytes or disassembly are included here.

## Diagnosis

**Current outcome (r103-hmd):** the measured HMD boot devices and shared
read-only disconnected status page remove the subsequent HMD native crash.
The original ShellUI survives the 300-second no-draw window, with continuing
event-loop work and no normal managed-main return into Mono shutdown.
There are **10 startup SHELL UI FREEZE** reports, all before XfGraphics
initialization in terminal order, and none afterward. Intermittent one-second
heartbeat warnings remain. No new native/managed fatal is observed in this
window; unsupported HMD ioctls still return ENOTTY. The r98/r102 diagnoses
below describe the earlier failures resolved by the successive changes.

**MEASURED, r98:** `SceShellUIMain` is repeatedly suspending another thread,
getting its user context and resuming it. All these syscalls succeed.

**READ of the measured call stack:** this is a Mono **shutdown** suspension
retry loop on the main thread: the managed
entry point has already returned to PSM, which is shutting Mono down.
ShellUI is no longer completing event-loop frames. It is not stuck waiting for a 632
acknowledgement, and its observed hot path is not a GPU label/EOP poll,
flip/vblank status query, or a failed-syscall retry.

**Follow-up diagnosis (r98 full console stack, confirmed in r101):** managed
main returns after an unhandled exception from
`SharedStoreUriManager.GetGuid` → `NotifyHashedOpenPsId` →
`SystemLoggerShellUI.Initialize` → `OnAppLaunched`. The immediately
preceding failing lookup is **`machdep.openpsid_for_sys` (ENOENT)**.
The earlier screenshot exception has the same type/code but a different
stack; it is not the fatal exception that starts shutdown. See the
supervisor follow-up below. The supervisor subsequently measured the
OpenPSID ABI; the implementation and r102 follow-up are recorded at the end.

**READ:** the existing op-mol.77 investigation identifies
`SceLncUtilKeepAliveShellUI` as a semaphore consumed once per ShellUI
event-loop frame. Failing to finish the frame explains the missing heartbeat.
The earlier `0x80020039` is ENOTCONN on ShellCore → SysCore
`SceSysCoreApp2`, method `0xaa120013`; that is a separate channel, not
evidence that this busy main thread is sending a heartbeat and getting that
error. This paragraph records the bead's prior userspace findings, rather
than claiming a new semaphore-name trace in r98.

## r98 evidence

**MEASURED:** inputs are the existing
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24/runs/r98-nodraw/`
artifacts, especially `trace.txt`, `final.txt`, `stacks.txt`, `terminal.txt`
and `opgpu-backend.log`. `status.txt` is `ok`.

**MEASURED:** `final.txt:139` names pid **1409**, TID **100477** as
`SceShellUIMain`; its sampled kernel stack is a syscall-return path through
`sce_thread_context_syscall_leave`. `stacks.txt:379` records its userspace
stack. These are snapshots, not an on-CPU profile.

**MEASURED:** streaming the thread-context records in `trace.txt` gives:

| Syscall | Entries by caller 100477 | Matching returns | Return result / errno | Longest entry → return |
| --- | ---: | ---: | --- | ---: |
| 632 `orbis_thr_suspend_ucontext` | 330,214 | 330,214 | always 0 / 0 | 93 ms |
| 634 `orbis_thr_get_ucontext` | 330,214 | 330,214 | always 0 / 0 | 55 ms |
| 633 `orbis_thr_resume_ucontext` | 330,213 | 330,213 | always 0 / 0 | 18 ms |

**MEASURED:** every context admission in this process has caller **100477**;
the counts above therefore also match the process-wide END aggregates.
The first suspend/get is at observer time **57,711 ms**, and the last
records are at **346,978 ms**. There are no unmatched syscall entries or
returns in these three categories. The one fewer resume describes the
end-of-observation state, not a 632 that never returned. At millisecond
precision, 308,729 of the 330,214 suspends return in the same millisecond,
and 21,097 in the next millisecond. These are elapsed trace times, not
per-call CPU measurements.

**MEASURED:** target counts for 632 and 634 agree individually:

| Target TID | Final thread inventory name | Suspends / gets each |
| --- | --- | ---: |
| 100619 | unnamed | 48,121 |
| 100616 | unnamed | 48,120 |
| 100620 | unnamed | 48,120 |
| 100643 | Threadpool worker | 48,119 |
| 100629 | SceShellUIRPProhbit | 48,119 |
| 100628 | SceShellUIHIDFocus | 44,763 |
| 100627 | SceShellUIAppFocus | 44,762 |

**MEASURED:** the other targets account for only 90 suspends/gets in total.
After 340 seconds the sequence repeatedly cycles through
**100616, 100643, 100619, 100629, 100620**, using the same get-context output
buffer `0x7fffffffb1d0`. The final inventory puts all five in `sceevf`;
the later stack snapshot catches several transiently runnable. Their
captured user PCs are at the event-flag wait stub, rather than GPU code.
The SGen worker and Finalizer are sleeping in `ucond` and `usem`.
Their state alone would not distinguish GC from shutdown; the caller below
does distinguish them.

**MEASURED:** caller 100477 also has **990,586 successful umtx op-20
returns**, with **990,585 recorded entries**: 660,427 on `0x800da70b0`
and 330,158 on `0x800da7140`. Those addresses are inside the mapped Mono
data area. Keep the entry/return discrepancy explicit; do not silently
derive complete syscall counts from the verbose records alone. r98's END
aggregates merge all threads for other syscall categories:
`gettimeofday` 660,446, `orbis_umtx_op` 1,004,189, and `nanosleep` 1,502.
Those three totals must not be attributed entirely to the main thread.

**MEASURED:** ShellUI has only **19 ioctls** in the complete process END
aggregate; just four ShellUI GPU ioctl records are emitted. In contrast,
the GPU submit END aggregate assigns **17,323** submissions to
**GnmCompositor pid 1403**, not ShellUI. Its EOP delivery count is 17,322.
The backend's broader lifetime summary reports **18,118 submits, zero
errors**. Those scopes differ and are not interchangeable. This establishes
continuing compositor activity while the main thread retries suspension;
the count alone would not exclude a separate ShellUI GPU wait.

**MEASURED:** `terminal.txt` has **10** `SHELL UI FREEZE` lines.
`final.txt:8` gives **11:01.44** CPU time for the entire **81-thread process**.
That is not eleven minutes of CPU time for TID 100477. r98 did not collect
per-thread CPU time; use the caller counts and captured stack to identify
its activity instead.

## Userspace interpretation

**READ:** mapped `libmonosgen-2.0.sprx` base in r98 is `0x8009e4000`.
The main-thread stack resolves as follows (module-relative virtual offsets,
not copied instructions):

| Stack PC | Module / offset | Role established by userspace read |
| --- | --- | --- |
| `0x800002c6c` | libkernel_sys `+0x2c6c` | syscall 634 return site |
| `0x800c46ed1` | libmonosgen `+0x262ed1` | immediately after get-context in async suspend |
| `0x800c49f8b` | libmonosgen `+0x265f8b` | suspend/check/retry machinery |
| `0x800bfa86e` | libmonosgen `+0x21686e` | `mono_thread_suspend_all_other_threads` |
| `0x80038d333` | libScePsm `+0xc1333` | shutdown after managed main returns |

**READ:** Mono `+0x262e70` calls suspend, immediately calls get-context,
converts the context through its callback, and records whether it can
continue. Nonzero syscall errors take a fatal-report path, which is
inconsistent with the measured successful returns. `+0x265dd0` checks the
suspend result and the predicate at `+0x265d20`; a rejected suspension is
resumed through `+0x265ac0` → `+0x262f70`, then tried again.
The outer loop at `+0x216630` handles the remaining threads.

**READ, decisive shutdown provenance:** the actual 11.00 ELF export
`VyZfeEo8tqc` has value **`0x216630`**, and PSM's call at `+0xc132e`
imports that exact NID. Orbdata's libmonosgen name metadata identifies it
as **`mono_thread_suspend_all_other_threads`**. PSM's surrounding calls are:

| PSM call site | Resolved import / NID |
| --- | --- |
| `+0xc1318` (also `+0xc139d` on the other branch) | `mono_runtime_run_main` / `DaAUUF+1JfU` |
| `+0xc1324` | `mono_runtime_set_shutting_down` / `4gh3IM9SXw8` |
| `+0xc1329` | `mono_threads_set_shutting_down` / `3BjB1psEx8s` |
| `+0xc132e` | `mono_thread_suspend_all_other_threads` / `VyZfeEo8tqc` |
| `+0xc1333` (not yet reached by this call) | `mono_environment_exitcode_get` / `opkpBy1S9Ek` |

**READ:** both managed-main call branches converge on these shutdown calls.
The Mono function also asserts `shutting_down` before its suspension loop.
The captured `+0xc1333` is the return address of the still-active suspend
call, not evidence that the exit-code getter completed. This establishes
shutdown rather than ordinary stop-the-world GC, despite their shared
lower-level suspension machinery. Name metadata is
`orbdata/external/ps4libdoc/system/common/lib/libmonosgen-2.0.sprx.json`;
addresses/NIDs were independently matched against the decrypted userspace
ELF symbols and PSM relocations.

**MEASURED:** before the scene-load messages, `terminal.txt:1837` records a
`PsmNativeException` from screenshot initialization, followed by more scene
loads through `SystemErrorDialog`. There are also vision initialization
errors. These logs alone do not establish which condition made managed
main return, or whether the screenshot exception was fatal or handled.
Do not equate the shutdown stack with proof of that earlier error's cause.

**READ:** the rejection predicate has multiple reasons: an explicit
thread-info field at `+0x300`, a runtime callback, saved stack-pointer
bounds, and an instruction-location check. Thus success of 632/634 does
not prove Mono considers the resulting state safe. Upstream Mono also
describes retrying suspension until a target leaves an unsafe region
([Mono thread suspension source](https://github.com/mono/mono/blob/main/mono/utils/mono-threads.c));
that source is background, not an exact symbol/layout oracle for Sony's fork.

**READ:** the compatibility adapter in
`kernel/sys/compat/sce/sce_thread_suspend.c` acknowledges an in-syscall target
from its saved entry context, lets its kernel continuation proceed, and
gates subsequent userspace return. It does not finish its wait or alter its
return value. See [the implementation and retail probe record](t2-thread-suspend.md)
for the established semantics and remaining context uncertainty.

**Initial diagnosis boundary (superseded for the main-return cause below):** the repeated successful API sequence and Mono stack
establish shutdown suspension retry as the main-thread blocker. They do not yet
identify which rejection predicate stays true, or prove that aborting an
event-flag/IPMI wait, changing a saved RIP, or changing context layout is
correct. They also do not establish why managed main returned. No
compatibility fix is justified from these observations. In particular,
do not synthesize frame keepalives or turn this successful syscall sequence
into forced success somewhere else.

## Observer changes and repeat runs

**READ:** `tests/orbis/syscore_guest.sh` now counts ShellUI syscall entries
by pid/TID/syscall and returns by pid/TID/syscall/errno. It also aggregates
19 Hz user/kernel CPU samples by thread, user PCs for `SceShellUIMain`, and
prints at most four successful 634 scalar snapshots per caller/target.
The context offsets follow the established userspace layout; there is no
instruction-byte capture. Default process-wide syscall aggregates remain.
The PC histogram is a statistical sample, not a complete instruction trace.

**MEASURED:** the requested offline `opgpu` build passes. The sandbox cannot
write the shared Beads store, image/object tree or worktree git metadata.
Instead of rebuilding the shared image, repeat runs use private overlays
under **`/private/tmp/op77-s24/runs/`**, backed by the existing
`/Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.raw`. Both staged modules
are byte-identical to those carried by r98, checked by SHA-256:

| Module | SHA-256 |
| --- | --- |
| orbis.ko | `2474e050f05769b3bbd058da9b21029445f97891178da5d9dea5024434779faa` |
| opgpu.ko | `f427c3aadd4f9c4e71eeddf62d34888a21ff677a9d44fbd9f64726e672006696` |

**MEASURED, r99-hb:** a 300-second run with the first observer reproduces
the runnable ShellUI process (pid 1371, 81 threads, process CPU 11:03.78).
It captures successful contexts for distinct target stacks, including
event-flag waits with RIP `libkernel_sys+0x224c` and RAX 542. However,
DTrace reports an out-of-scratch-space error, millions of buffer drops,
and `processing aborted: Abort due to systemic unresponsiveness`.
Its END counters were not exported. This trace is **partial**, and cannot
establish exhaustive per-thread counts or absence of later activity.

**MEASURED:** the old driver nevertheless writes `status.txt = ok` because
the guest exits zero and jail cleanup succeeds. The driver now rejects
drop/error/fault/abort/failure diagnostics in the observer's stderr section;
ordinary buffer-size notices and firmware error text remain acceptable.
A regression test covers this distinction. The r99 status file is retained
as original evidence, not rewritten to conceal the old reporting bug.

**READ:** the lighter observer removes hot-path user-stack printing and
user-stack aggregation, retaining scalar context samples and PC counts.
This reduces observation cost; r99 alone does not establish the precise
cause of its observer overload. The original r98 trace remains the primary
complete evidence for the syscall loop.

**MEASURED:** `bd show op-mol.77` fails against the live shared store with
`openat LOCK: operation not permitted`. A filesystem copy of the embedded
database under `/private/tmp/op77-beads` permits `bd --readonly show
op-mol.77`: the issue is already IN_PROGRESS. The live bead is unchanged;
no bead was closed, committed or remotely synced.

The repeat invocation (r99 used the same options with its own label) is:

```sh
QEMU=/private/tmp/op77-s24/qemu-offline.py \
python3 tests/orbis/syscore_explore.py --out /private/tmp/op77-s24 run \
  --label r100-hb --wait 300 \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.raw \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --module /Volumes/Dane/orbkit-dev/obj/s24/image/stage/boot/kernel/orbis.ko \
  --opgpu-no-draw \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/s24/image/stage/boot/kernel/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/debug/opgpu"
```

**READ:** the private QEMU wrapper runs the existing vhost-enabled QEMU,
replacing the launcher's user-network device with `-nic none` for this
restricted environment. These repeat runs therefore do not claim identical
network conditions to the supervisor's original r98 run.

## r100: intact per-thread measurement

**MEASURED:** `/private/tmp/op77-s24/runs/r100-hb/` is the 300-second
repeat with the lighter observer. The exported trace is **484,439,305
bytes**. Observer stderr contains only the buffer/aggregation size notices,
with **no drops, faults or aborts**; the new status assessment is `ok`.
The final snapshot identifies **pid 1368 / TID 100465** as
`SceShellUIMain`, still runnable. The process has 81 threads and CPU time
11:09.93. ShellCore emits **10** freeze lines again.

**MEASURED:** the new END aggregates assign these calls specifically to
**TID 100465**, rather than to the process:

| Syscall | Main-thread entries | Return results |
| --- | ---: | --- |
| `orbis_thr_suspend_ucontext` | 299,073 | 299,073 success / errno 0 |
| `orbis_thr_get_ucontext` | 299,073 | 299,073 success / errno 0 |
| `orbis_thr_resume_ucontext` | 299,073 | 299,073 success / errno 0 |
| `gettimeofday` | 598,148 | all success |
| `orbis_umtx_op` | 899,427 | 899,425 success; 2 ETIMEDOUT |
| `orbis_ioctl` | 14 | all success |
| `orbis_kevent` | 4 | all success |
| `orbis_clock_gettime` | 44 | 34 success; 10 EIO |

**MEASURED:** the main thread has **4,387 kernel** and **220 userspace**
on-CPU samples: approximately **95.2% kernel** among its samples. The
busiest individual user PC is `libkernel_sys+0x1d0c` (umtx return, 15
samples); others include `+0xecc` (9), `+0x2c2c` (632 return, 5), and
`+0x2c4c` (633 return, 4). There are only 220 user samples, so this is not
a precise instruction-level time distribution. It supports a syscall-heavy
retry rather than a sustained userspace GPU-label spin. TID **100577**
alone has another **4,814 user-mode samples**, illustrating why process
CPU time cannot be equated with main-thread CPU time.

**MEASURED:** the repeatedly sampled targets are now **100604, 100607,
100608, 100617, 100632** (43,538–43,541 suspends/gets each), plus **100615
and 100616** (40,646 each). The first five contexts have RIP
`libkernel_sys+0x224c`, RAX **542** and distinct target stack pointers:

| Target | Saved RSP | EVF wait pattern (RSI) |
| --- | --- | --- |
| 100604 | `0x7ffffd847888` | `0x100000000000` |
| 100607 | `0x7ffffccb7888` | `0x400` |
| 100608 | `0x7ffffcbb3878` | `0x80000000000` |
| 100617 | `0x7ffffc497878` | `0x8000000` |
| 100632 | `0x7ffffbc774d8` | `0x40000000000` |

**MEASURED:** all five have the same EVF handle **172** (RDI `0xac`),
waiting on different bits. The other two have RIP `libkernel_sys+0x2aec`,
RAX **622** (IPMI), RSI `0x52`. These are successful saved waiter contexts,
not zero or main-thread stack snapshots. The sampled scalar fields do not
identify which Mono rejection predicate is true.

**MEASURED:** the final main-thread stack at `stacks.txt:401` again goes
through Mono `+0x21686e` and PSM `+0xc1333`, this time sampled through
the gettimeofday path. Combined with the import resolution above, this
independently repeats the **shutdown suspension retry** diagnosis.

## Validation and handoff

**MEASURED:** offline `opgpu` build passes; `sh -n
tests/orbis/syscore_guest.sh` and `git diff --check` pass. The focused host
suite passes **35 tests**:

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_syscore_trace test_syscore_explore test_gpu_ipc_trace test_gpu_capture
```

**MEASURED:** staging the five changed files on this branch fails with
`fatal: Unable to create '/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-hb/index.lock': Operation not permitted`.
No commit was possible from this sandbox. No other branch was used.
The implementation changes concern observation and reliable run status;
there is no speculative heartbeat or suspension-semantics fix.

## Supervisor follow-up: what made managed main return?

Follow-up starts from the supervisor's commit `c68fa80`. The earlier
"why main returned" boundary above is refined here; the Mono retry is a
consequence, not the initial failure to address.

### r98 ordering, without conflating early suspends with shutdown

**MEASURED:** observer milliseconds and original `trace.txt` line numbers
for pid 1409 are:

| Time (ms) | Trace line | Event |
| ---: | ---: | --- |
| 57,711 | 194678 | first 632 by main TID 100477, target 100560 |
| 57,711–57,720 | 194680–194914 | 29 gets using output buffer `0x7fffffffa990` |
| 58,085–58,093 | 196117–196330 | another 29 gets using `0x7fffffffa3b0` |
| 58,181 | 196863 | AppMain.Main `app.Launched : start` |
| 58,187 | 196900–196902 | sysctl lookup `machdep.rcmgr_utoken_store_mode` fails ENOENT |
| **58,190** | **196915–196916** | **open(`/dev/sshot`, 2) = -1, errno 2** |
| 58,408 | 198494–198495 | syscall 75 gets ENOSYS (78) |
| 58,606 | 199719 | AppMain.Main `app.Launched : end` |
| **58,639** | **199931–199934** | explicit `Unhandled Exception: ...PsmNativeException: 0xffffffff` |
| 58,645 | 199956 | `Killing this process. Generating the crash dump report.` |
| 58,650 | 199962–199966 | second explicit unhandled-exception report, same type/code |
| 58,655 | 199998 | second crash-report message |
| **58,656** | **200004–200007** | shutdown suspension/get sequence starts, buffer **`0x7fffffffb1d0`** |

**MEASURED:** the shutdown buffer accounts for **330,156** gets through
346,978 ms. The first two finite batches account for the other **58**.
Thus the very first 632 precedes screenshot initialization; it is not the
beginning of the persistent shutdown loop. Treating every 632 as evidence
of shutdown would get the cause/effect order wrong.

**MEASURED:** `terminal.txt:1834` records `[sshotlib:52] error. 2`, followed
by native screenshot initialization failure and the managed stack through
`ScreenShot.Initialize` → `AppMain.OnAppLaunched`. Lines 1841–1864 then
record further LoadSync messages, ending with `SystemErrorDialog`.
Those terminal lines establish a screenshot initialization exception, but
do **not** identify it as the later fatal exception. The full console
stack below distinguishes two exceptions with the same type and value.

**Measurement limit:** neither `[sshotlib:52]` nor the LoadSync strings
appear in the original `trace.txt`. They are untimed terminal writes.
The failing open has an exact observer timestamp; the later diagnostic
prints and last LoadSync have only terminal ordering in r98. Do not assign
the last LoadSync the timestamp of a nearby unrelated syscall, or mix the
`SERIAL_PRINT_TIME_TICK` values with observer milliseconds. The new bounded
`ui-log` observer records write timestamps to address this gap in repeats.

### The screenshot ENOENT is a device open, not a missing SPRX

**READ:** the failing pointer `0xc9e096` is ShellUI eboot base `0x400000`
plus relative `0x89e096`, the `/dev/sshot` string. The statically linked
sshotlib initializer at **eboot `+0xef490`** checks its cached fd, calls
ordinary `open` with flags **2 (O_RDWR)** at `+0xef4b1`, and saves the fd.
On -1 it prints the sshotlib source line number **52**, reads errno, prints
that errno and returns -1. On a valid fd it returns zero. **There is no
initializer ioctl, memory mapping, device read, sysctl or dynlib call.**
The adjacent finalizer at `+0xef500` closes the fd.

**MEASURED + READ:** this matches the exact r98 `fail open`/`path open`
pair, the sshotlib line-52 errno **2**, the native -1 result, and the managed
`PsmNativeException` value **0xffffffff**. Nearby sysctl failures, optional
Mono assembly path probes and missing `/dev/srtc` are separate records;
none explains this line-52 error as directly.

**READ:** do not confuse this static sshotlib with the public
`libSceScreenShot.sprx`. Orbdata's
`measured/ps4/images/libSceScreenShot.sprx/kernel.json` has no `/dev/`
string census entry. Its open at `+0x4cf`, in the function starting
`+0x3b0`, opens a caller-supplied overlay file **O_RDONLY**, then fstats and
reads it. Its API/import names come from
`external/ps4libdoc/system/common/lib/libSceScreenShot.sprx.json`.
The public SPRX itself already loads successfully at 21,911 ms in r98.
The new device is justified by the actual static captor consumer, rather
than interpreting the public overlay-file open as `/dev/sshot`.

### H2: syscall 75

**READ:** `contracts/orbis/syscalls.toml` declares **75 = madvise**, class
`freebsd`, status `missing`. Orbdata's
`measured/ps4/libkernel/kernel.json` records user-library stub `+0xa30`,
NID **`Jahsnh4KKkg`**, number 75; ps4libdoc names that export `madvise`.
The actual r98 `libkernel_sys` stub return PC is `0x800000c0c`, consistent
with the `_sys` module's different stub placement.
This JSON is a userspace-libkernel census, not a retail kernel image.

**MEASURED:** r98 records just one eboot call and one ENOSYS return at
58,408 ms, **218 ms after the screenshot device open has already failed**.
The old missing slot has no systrace argument decoder, so its displayed
zero arguments do not establish a NULL address, zero length or advice 0.
The new observer records the real RDI/RSI/RDX, TID and caller stack for
this slot. `madvise` remains unchanged during the screenshot comparison.

### Target change and validation scope

**READ:** `sce_sshot.c` adds `/dev/sshot` with descriptor admission/close
only. Its cdevpriv reference prevents module unload even if a descriptor
survives native exec or is passed to a native process. Open and driver
operations require the Orbis sysvec; native callers get EPERM. Module
load failure rolls back the previously loaded devices. Devfs exposes the
node inside the Sony jail. Mode **0600 root:wheel** is a conservative
compatibility policy, not a measured retail mode.

**READ:** no capture operation is reported successful. The static client's
next capture call at `+0xef59f` uses command **0xc0709d01**; all commands
reaching the driver are refused with ENOTTY without modifying output.
Streams and mappings are refused. Native generic devfs/ioctl handling still
has the exceptions described in the device contract. This is sufficient
for the observed open-only initializer without guessing a capture ABI or
manufacturing pixels. A future capture implementation requires separate
evidence; no retail probe was run.

**MEASURED:** complete module cross-compile/link passes with warnings as
errors; SHA-256 is
`dffc46eb710e2577ea60135d887ffbbd4211d16cac162e76f4ffaf15743dd0ec`.
The focused VM verifies that hash, compiles the full updated DTrace
observer, passes all seven Sony descriptor checks plus native host/jail
isolation checks, and verifies `600:0:0`. Production-handler sanitizer tests
cover allocation-failure rollback, multiple open-file holds, native-exec
refusal, unchanged ioctl/stream output, and reload. Logs and private image:
`/private/tmp/op77-sshot/{module.log,host.log,focused-host.log,vm/console.log}`.

**READ:** S24 replacement-module installation can now copy the matching
devfs rules into its private overlay as well as the module. The base image
remains unchanged. The staged ISO name is `devfs.rules` because ISO name
normalization removes extra periods; the source is still
`config/devfs.orbis.rules`. A host regression verifies the install chain.

### H1 is falsified: the fatal exception is the OpenPSID/GUID path

**MEASURED, original r98 `console.log:793–814`:** unlike DTrace's
strsize-limited mdbg record, the full kernel-console message retains the
fatal managed stack. Its frames are:

`PsmNativeException.Throw` → **`SharedStoreUriManager.GetGuid`** →
**`SystemLoggerShellUI.NotifyHashedOpenPsId`** →
**`SystemLoggerShellUI.Initialize`** → `AppMain.OnAppLaunched` →
`PUI.Application.OnLaunched`.

**MEASURED:** `OnAppLaunched` is at **+0xd5** in the fatal stack; the
earlier screenshot terminal stack is at **+0x61**. Both carry exception
type `PsmNativeException` and value `0xffffffff`. Equating them from the
truncated common prefix was wrong. r98 had already advanced to a distinct
failure in the launch handler. The explicit unhandled reports in the
timeline refer to this GUID exception, not the screenshot exception.

**MEASURED:** `trace.txt:199882–199884`, **58,629 ms**, records failed
name2oid for **`machdep.openpsid_for_sys`**, ENOENT, immediately before
the 58,639 ms unhandled GUID exception. No value read follows that failed
name lookup. The missing name, rather than an incorrect returned identity
value, is the first incompatibility on this fatal path.

**READ:** orbdata's libkernel census identifies
`sceKernelGetOpenPsIdForSystem` / **`ul57hvm6mBc`**, function `+0x1c3c0`,
calling `sysctlbyname("machdep.openpsid_for_sys", ...)` at `+0x1c3f7`.
The userspace wrapper passes the caller's output buffer, an initial size
**16**, and no new value. The public `sceKernelGetOpenPsId` /
**`DLORcroUqbc`**, `+0x1c420`, uses `machdep.openpsid` with the same size.
These are regular libkernel offsets; `_sys` has its own placement.
The system wrapper preserves sysctlby's failure result, consistent with
the observed managed error **-1 / 0xffffffff**.

**Measurement boundary:** userspace reads establish the names and requested
16-byte output, but not the retail numeric OIDs, privilege gates,
short-buffer behavior, or identity scope/stability. Existing `machdep.idps`
behavior includes a measured title SIGSYS gate; it is not evidence that an
OpenPSID query has the same gate or the same value. Copying IDPS, returning
zeroes, inventing a GUID or mapping the Sony name to a host identity would
not be a measured implementation of this interface.

**READ, probe design only:**
[`t2_openpsid_readonly.c`](../../tests/experiments/t2_openpsid_readonly.c)
and [its protocol](../../tests/experiments/t2_openpsid_readonly.md) use
owned guarded buffers, no setters, devices, process/service control or
kernel inputs. Default selection resolves the two names and queries sizes
only. Separate supervisor builds opt into public or system value reads,
reporting only lengths/status/guards and equality, never identifiers,
hashes or UUIDs. A terminating privilege failure is an incomplete sequence,
not fabricated success. All three selections cross-compile with warnings
as errors; **none was deployed or run**. Further identity implementation
stops at this requested measurement boundary.

### r101 counterfactual and syscall-75 caller

**MEASURED:** `/private/tmp/op77-s24/runs/r101-sshot` is a **300-second**
no-draw run of the cross-compiled module above. It uses the validated
private image `/private/tmp/op77-sshot/vm/boot.qcow2`, the same opgpu module
as r98/r100 and the existing local backend; no `madvise` or identity
implementation was changed. Its trace is **367,834,441 bytes**, with no
DTrace errors, drops or aborts. `ui-startup.json` is an external decoded
copy of the bounded stdout/stderr records; truncation remains explicit.

**MEASURED:** pid **1374**, main TID **100469**, has this order:

| Observer ms | Event |
| ---: | --- |
| 63,593 | first main-thread 632 stack is in finite Mono suspension work |
| 63,712 | `/dev/sshot` O_RDWR succeeds, fd 27 |
| 63,712 | next sshot operation **0xc0709d01** gets ENOTTY |
| 63,713–63,738 | screenshot mapping/init fails with **0x80c30001**, logged with its managed stack |
| **63,780** | timestamped last LoadSync, **SystemErrorDialog**, main stdout |
| **63,970** | syscall 75, **TID 100574**, followed by recognition-allocator cleanup warning |
| 64,200 | app.Launched end |
| **64,229** | main's name2oid **machdep.openpsid_for_sys** fails ENOENT |
| **64,240 / 64,251** | fatal unhandled **0xffffffff**, full console stack still `SharedStoreUriManager.GetGuid` |

**MEASURED:** the sshot open failure is removed, but the full screenshot
captor needs a later mapping ioctl. That remains unsupported and now
produces a **different code from the fatal exception**. Despite this
change, the fatal GUID stack and **10 SHELL UI FREEZE** lines remain.
The main thread completes **207,168** suspend/get/resume calls of each
kind and is still runnable at the final snapshot. This is not a heartbeat
fix and does not establish the capture ioctl's ABI. The open-only device
is a separately tested bootstrap improvement, not a claim that screenshot
initialization or capture is fully implemented.

**MEASURED, syscall 75:** raw registers are address **0x813e00000**,
length **0x500000 (5 MiB)** and advice **5**. The caller is **Threadpool
worker 100574**, not `SceShellUIMain`. Its stack enters native eboot at
**0x663dd5** (module-relative **+0x263dd5**), then `+0x263d5e`,
`+0x25f9f7`, `+0x259e72`, followed by managed-worker frames.

**READ:** eboot's call at `+0x263dd0` resolves via its ELF import
**`teiItL2boFw` = `sceKernelReleaseFlexibleMemory`**. The surrounding
function references the source name **rcg_allocator.h** and destructor
**`~RcgAllocator`**. It passes exactly 5 MiB, logs a recognition warning on
failure, then proceeds to unmap/free cleanup. The libkernel release path
uses `madvise` advice 5 (`MADV_FREE`). Thus H2 is a real missing memory
advice operation in recognition cleanup, not the main-thread exception
source. No conclusion about its arguments was drawn from r98's zeros.

**MEASURED:** final validation: **723 Orbis host tests pass, 8 prerequisite
skips**, including loader rollback and the private devfs-rule install;
contract check passes **365 syscalls / 39 structs**; focused VM and module
compile pass; `git diff --check` passes. The OpenPSID probe's three builds
compile only. The live bead remains unchanged and open. Git's shared
metadata remains outside this sandbox's writable roots; the supervisor
handles committing this follow-up.


## OpenPSID implementation after the supervisor's retail run (2026-10-26)

**MEASURED, retail, supervisor run:** commit `292f80f` records the approved
own-buffer experiment in `tests/experiments/t2_openpsid_readonly.expected`
and the protocol's **Retail record**. Public `machdep.openpsid` is **7.1076**;
`machdep.openpsid_for_sys` is **7.1075**. Both report 16 for NULL output.
Capacities 0/1/15 return ENOMEM and leave oldlen at the passed capacity;
16/17/32 return 16 bytes, oldlen 16, without changing the suffix. These
measurements came from an escalated payload host, not a title or ShellUI.
They establish neither cross-name equality nor the title privilege gate.
The requested target short-buffer contract additionally preserves every
output byte (the original probe checked the suffix and guards).

**OWNER policy, 2026-10-26:** OpenProspero's value is generated randomly once
at the installation's first boot, lives on persistent data and survives
reboots. It is never copied from a console. **MEASURED (supervisor run, case 3):** both names
return the same value on retail, so they share the one installation value.
**ASSUMED admission:** every Orbis process may read them; no new title
SIGSYS or privilege gate is inferred from the separate `machdep.idps`
measurement. The existing IDPS gate is unchanged. SysCore/ShellCore/ShellUI
therefore need no credential workaround to read OpenPSID.

**READ, target implementation:** `sce_sysctl.c` adds the two measured leaves
to the Orbis-only name2oid/metadata/walk table and shadows numeric reads,
writes and malformed descendants before native dispatch. A short read
returns ENOMEM before any copyout, leaving output and oldlen untouched.
A complete read copies exactly 16 bytes from a mutex-protected snapshot;
user copies run outside the lock. Writes return EPERM, malformed read
shapes EINVAL. Metadata and size queries work before installation handoff;
value reads then fail ENXIO rather than exposing a zero or per-boot value.
These pre-handoff/error-shape policies are **ASSUMED**, not retail results.

**READ, persistent source / minimum moving parts:** the existing prison0
retail-storage preparation discovers the provider by exact QEMU serial,
checks that it is neither partitioned nor mounted, and labels it. Before
mini-syscore starts, it temporarily mounts only `/dev/label/da0x9.crypt`,
runs `tools/build/orbis-identity.sh` on that persistent data root and
unmounts it. Mini-syscore then mounts the original partitions itself.
The helper is also installed as `/etc/identity.sh`; direct S24 uses the
persistent root underlay's `/system_data`. No firmware file, existing
service, daemon, crypt layer or native mount policy is replaced.

**READ:** first boot reads 16 bytes from the guest's `/dev/random`, stores
32 lowercase hex digits plus newline in `.openprospero/openpsid` (directory
0700, file 0600), syncs a complete temporary file and publishes it with a
non-replacing hard link, then syncs the directory entry. Later boots
validate and reuse that same file. A malformed file or symlink fails
startup; it is never silently regenerated. The helper hands the parsed
value to native **`kern.sce.openpsid_seed`** using the existing sysctl
mechanism. This write-only native control has no PRISON/ANYBODY flag and
explicitly refuses jailed credentials. The first valid value latches for
the kernel lifetime; repeating that same value succeeds, replacement
returns EBUSY. The native tree never acquires either Sony machdep leaf.
The native handoff is implementation policy, not a retail interface.

**READ, probe extension:** `T2_OPENPSID_VALUES=3` reads both measured numeric
OIDs into separate guarded stack buffers in one process and reports only
status/length/guards and equality (or -1 for unavailable). The arrays and
identifiers stay on the stack; no non-const static data or pointer tables
are introduced. **MEASURED:** all four probe selections cross-compile
with warnings as errors and have no writable data sections. The new
comparison selection was **not deployed or run**. The supervisor's prior
three retail records remain unchanged.

**MEASURED, validation:** the Orbis host suite runs 727 tests, with 8
prerequisite skips and no failures. Production adapter tests cover title/system reads, exact OIDs,
capacities 0/1/15/16/17/32, all-byte preservation on ENOMEM, suffix
preservation, faults, write refusal, descendant shadowing, no delegation,
pre-handoff failure and idempotent/non-replaceable native handoff. Script
tests exercise new installation, reuse, distinct random installations,
corruption and symlink refusal. Contract validation passes 365 syscalls /
39 structs. The full module cross-compiles and links against FreeBSD
headers; its SHA-256 is
`4df7110dd622b24c7769dda73d1db5ee8474dfae9584c7df0ae2a2f8e50de216`.

**MEASURED, focused guest:** `/private/tmp/op77-openpsid/vm` has two complete
boots against the same private writable UFS data provider, separate from
the shared S24 image. Both pass the Orbis ABI fixture; the second compares
the persisted identity with its first-boot baseline using equality only.
The native helper is idempotent, the file is mode 0600, a jailed native
handoff fails, and the Sony name remains absent in the native tree.
Observer compilation and clean shutdown pass on both boots. Temporary
builds, private disks and all identifier state remain outside the repo.


### r102: identity failure removed; native graphics crash exposed

**MEASURED:** `/private/tmp/op77-openpsid/s24/runs/r102`, label **r102**,
uses the module hash above, mini-syscore and the same existing no-draw
backend/opgpu module as r101. The requested observation is **300 seconds**;
status is **ok**. The trace is **124,502,407 bytes**. Observer diagnostics
contain only the usual buffer/aggregation size notices, no errors/drops.
The first-boot helper runs on the private snapshot of the real system_data
provider before mini-syscore. S24 deliberately snapshots the data providers,
so cross-run identity persistence is established by the separate two-boot
writable-provider test, not by comparing independent S24 snapshots.

**MEASURED:** the initial ShellUI is **pid 1393, main TID 100119**. Its
recorded OpenPSID read succeeds; ShellCore also reads the system OID
successfully. In this observer's milliseconds:

| ms | Initial ShellUI event |
| ---: | --- |
| 63,169 | main prints the former last LoadSync, SystemErrorDialog |
| **63,622** | main reads **7.1075**, result 0, errno 0 |
| 64,756 | main loads a further **BGScene** |
| 64,770 / 65,277 | main prints **Initialize XfGraphics** |
| **65,304** | worker **TID 100639** prints Mono's native SIGSEGV crash banner |
| 65,307 | worker's fatal-report mdbg operation **0x11** gets ENOSYS; subsequent fatal signal 4 |
| 67,212 | process exits with the proc probe's reason 2 |

**MEASURED:** no fatal `SharedStoreUriManager.GetGuid` / unhandled
`0xffffffff` stack remains. The first four complete startup attempts each
perform only **58** main-thread suspends, gets and resumes, exactly the
finite initialization batches; the persistent Mono shutdown retry is gone.
There is no observed normal managed-main return into that old shutdown
path: the first main is still doing scene/graphics initialization when a
worker crashes. An interim main-thread IPMI sleep is not evidence of a
persistent IPMI hang; it subsequently prints BGScene and XfGraphics.

**MEASURED:** heartbeat is **not fixed**: terminal.txt contains **45 SHELL
UI FREEZE** lines. ShellUI exits and is relaunched repeatedly (1393, 1459,
1510, 1565, then additional pids). The final process inventory is a newer
instance, **1718**, rooted at `/mnt/sandbox/NPXS20001_000`, not the first
instance surviving in its former busy loop. The retained screenshot error
is still **0x80c30001**; it precedes later scene initialization and is not
the new fatal native crash.

**MEASURED:** the first four attempts log XfGraphics initialization before
the native SIGSEGV banner. Later attempts additionally log
`sceCompositorInitWithProcessOrder` failure **0x80d40009**, then a managed
native-wrapper stack through `PsmGraphicsContext.Create` →
`GraphicsContext..ctor` → `UIRenderer..ctor` → `UISystem.InitializeGraphics`
→ `Application.Run` → `AppMain.Main`. This later startup failure is distinct
from the initial worker crash; it must not be treated as the first cause
without fault provenance.


### New native fatal: HMD status mapping was never initialized

**MEASURED:** the bounded native FreeBSD `fbt::trapsignal:entry` observer
records saved **user** registers and a user stack before Mono consumes a
fault. It copies no code bytes. This is tracing our target FreeBSD kernel,
not reading or analysing a retail kernel. Diagnostic **r102-fault2** uses
the identical target module and no-draw backend, with a 90-second requested
window. Its trace is **44,608,307 bytes**, and contains only normal DTrace
buffer notices. Observation and trace export completed, but the guest's
bounded teardown reports **teardown-left=1 / teardown-status=1**; this is
not a successful full S24 run. The main 300-second r102 remains status ok.

**MEASURED, diagnostic first instance 1392:**

| ms | Event |
| ---: | --- |
| 18,289 | `libSceHmd.sprx` maps at **0x800204000** |
| **19,561** | `open("/dev/hmd_cmd", O_RDWR)` fails **ENOENT** |
| 22,970 | subsequent dynlib load of that library succeeds |
| **60,974** | worker **100637**, SIGSEGV/code 1, address **0x4**, **RAX=0**, RIP **0x80020821d** |
| 60,976 | same worker prints Mono's native SIGSEGV banner |
| **60,978** | same worker takes SIGILL/code 5 at **0x800aad283**, after fatal-report mdbg 0x11 failed |

**MEASURED:** the primary fault stack is
`0x80020821d` → `0x4a67ba` → `0x4a6668` → `0x800008043`.
The module map gives **libSceHmd +0x421d**, native **eboot +0xa67ba /
+0xa6668**, then libkernel_sys's thread entry. The next instance (1454,
worker 100759) repeats the same fault PC/address at **99,358 ms**.
The subsequent SIGILL maps to **libmonosgen-2.0 +0xc9283** and has the
crash-handler stack; it is secondary, not evidence of an initial unsupported
CPU instruction. No persistent Mono shutdown retry is needed to explain
these process deaths.

**READ, userspace and orbdata:**
`images/libSceHmd.sprx/identity.json` identifies the enclosing export at
**+0x4210**, NID **`1PNiQR-7L6k`**;
`external/ps4libdoc/system/common/lib/libSceHmd.sprx.json` names it
**`sceHmdInternalMmapIsConnect`**. It reads the connection word at offset
**4** through the library's global status pointer at **+0x9c050**. The
pointer's initial file value is NULL; this getter rejects only the
MAP_FAILED sentinel, not the never-initialized NULL state. The observed
RAX=0/address=4 is therefore the exact failure of this connection query.

**READ:** Hmd's initializer **+0xbf0** first opens `/dev/hmd_cmd`, then
`/dev/hmd_snsr`, `/dev/hmd_3da`, `/dev/hmd_dist`, all read-write. Only after
those opens does it map **0x4000 bytes, PROT_READ / MAP_SHARED**, from
hmd_dist and save the status pointer. The first open failure returns -1
before this mapping. Orbdata's kernel-call census independently records
the paths, open flags and mmap arguments. This explains the primary fault:
our missing HMD device prevents initialization, and a later ShellUI worker
still calls the mapped-status getter. It is not an OpenPSID byte/size
failure, a normal managed-main return, or the later compositor-allocation
error. The status pointer starts NULL in the original userspace image;
there is no evidence of the loader replacing a valid initializer with zero.

**MEASURED / remaining boundary:** `t2_dev_list.expected` already establishes
retail HMD node presence, but not the disconnected HMD ioctl replies,
status-page layout/lifetime, or initialization protocol. This task adds no
guessed HMD mapping or success replies and does not patch the Sony getter
or its globals. The requested OpenPSID implementation is validated; the
next boot blocker is now localized to the HMD device contract. No further
retail experiment was run, and the new cross-name identity probe remains
supervisor-selectable and unrun.


## Disconnected HMD target implementation after retail measurement

**MEASURED, retail, supervisor:** commit `417986a` records
`t2_hmd_readonly.expected` with PS VR disconnected. All four O_RDWR opens
succeed; a simultaneous second hmd_cmd open succeeds; hmd_dist maps 0x4000
bytes read-only/shared at offset zero. The connection word **+4 is zero**.
Only +0x17c=1 and +0x19c=0xffff have disclosed nonzero values. The four
other nonzero words (+0x198/+0x1a4/+0x1a8/+0x1ac) were redacted by the
probe; their values and semantics remain unknown.

**READ, target:** `sce_hmd.c` provides `/dev/hmd_cmd`, `/dev/hmd_snsr`,
`/dev/hmd_3da`, `/dev/hmd_dist`, all mode **0666 root:wheel** (the earlier
retail dev-list record), unhidden in the Sony devfs rules. Only the Orbis
sysvec is admitted at open/driver operations; native callers get EPERM.
Opens are non-exclusive. Per-descriptor references pin the module after
native exec or descriptor passing, following sshot's lifecycle pattern.
Module registration unwinds every created node and the status object on
failure; unload checks outstanding descriptor references.

**READ:** a single kernel-owned **0x4000-byte OBJT_PHYS** VM object is
populated before publishing the devices and shared by every status mapper.
It contains zeroes except the two disclosed measured words. **ASSUMED,
owner policy:** the four redacted retail words are zero; no console bytes
or inferred identity/calibration values are substituted. VM mappings own
references independently of descriptors; the page survives close or module
unload without a callback into module text. No driver updates or headset
connection events are invented for this disconnected snapshot.

**READ:** only hmd_dist's exact 0x4000-byte, offset-zero MAP_SHARED mapping
is admitted. Unsupported ranges, private mappings and other HMD nodes
return EINVAL; write/execute requests return EACCES. These rejection codes
are **ASSUMED** policy, not retail measurements. Orbis mmap sets a
**PROT_MAX(PROT_READ)** ceiling and checks the actual held file again at
kern_mmap admission, protecting against fd replacement during preflight.
Native mprotect therefore refuses later write or execute promotion, including
after the original descriptors have closed. This uses the existing graphics
mmap protection mechanism; no native VM implementation is edited.

**READ, status consumers:** the formerly crashing export
`sceHmdInternalMmapIsConnect` (libSceHmd +0x4210, fault +0x421d) reads the
32-bit connection word at +4. The library also has byte getters at
+0x22a0/+0x22d0 reading +0x17c. A review of its 27 direct references to the
status-pointer global found no direct scalar reads of the four redacted
word offsets; this is not proof that no other/bulk-copy path can consume
them. Their boot relevance is unmeasured, and the zero policy remains
explicitly ASSUMED.

**READ, ioctls:** the retail probe measured no ioctl result. All requests
reaching these drivers therefore return **ENOTTY without modifying the
payload**, with bounded per-node command/size diagnostics (16 distinct
commands and a saturation notice; rate-limited requests remain eligible
for logging). Ordinary native devfs ioctl exceptions remain as with sshot.
Read/write streams return ENODEV; no sensor samples, controller commands,
menu-state persistence or successful control replies are fabricated.

**MEASURED, validation:** the full Orbis host suite ran **730 tests, 8
prerequisite skips, no failures**. New sanitizer checks execute production
handlers with VM/descriptor doubles: failed allocation and each partial
node-creation rollback, native denial, simultaneous opens, shared-object
identity, exact complete page contents, map restrictions, diagnostic
retry/deduplication, native inherited-operation refusal and mapping refs
surviving descriptor/module release. The mmap adapter's production check
is covered for the read-only ceiling and write/execute denial; loader
rollback includes HMD registration failure. Contract validation passes
**365 syscalls / 39 structs**.

**MEASURED, focused guest:** `/private/tmp/op77-hmd/vm` boots the replacement
module and private devfs rules. Sony fixture checks pass for all four
opens, repeated cmd opens, unknown ioctl/stream refusal, exact mapping
shape, full status contents, independent maps, failed write/execute mmap,
failed write/execute mprotect and readable maps after every fd closes.
Native host and jailed native opens fail EPERM. Mode 0666, observer
compilation, module hash and clean shutdown pass. The first host harness
attempt lost a native-result marker during asynchronous console logging;
the repeat separated those commands and completed. No target change was
needed for that transport issue.

**MEASURED:** the module cross-compiles and links against target FreeBSD
headers. Its SHA-256 is
`b9c8b8ea07954ecec91cbc44919db7ce8f3610b73dd101ba8a3654182e42a3fe`.
Artifacts and userspace READ working files stay in `/private/tmp/op77-hmd`;
no retail kernel was read, no Sony bytes/disassembly were put in the repo,
and no architecture/ADR, bead, pin, build patch or FreeBSD source was edited.


### r103-hmd: original ShellUI survives; startup freezes remain

**MEASURED:** `/private/tmp/op77-hmd/s24/runs/r103-hmd`, **300-second**
requested observation, mini-syscore, opgpu no-draw, same existing opgpu
module/backend as r102. The validated private boot overlay contains the
module hash above and new devfs rules. `status.txt` is **ok**; bounded
teardown and shutdown complete. Trace size **173,302,379 bytes**; DTrace
reports only normal buffer/aggregation size notices, with no errors/drops.
The actual command was:

```sh
QEMU=/private/tmp/op77-s24/qemu-offline.py python3 tests/orbis/syscore_explore.py \
  --out /private/tmp/op77-hmd/s24 run --label r103-hmd --wait 300 \
  --image /private/tmp/op77-hmd/vm/boot.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --opgpu-no-draw \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/s24/image/stage/boot/kernel/opgpu.ko \
  --opgpu-backend graphics/runtime/target/debug/opgpu
```

**MEASURED:** original ShellUI **pid 1398, main TID 100195** remains the
same process throughout the observation. It opens hmd_cmd/snsr/3da/dist
successfully at observer **20,796–20,797 ms**, fds 4/5/6/7. SysCore,
ShellCore, GnmCompositor and audiod also open all four nodes successfully.
No HMD SIGSEGV, secondary Mono fatal SIGILL, unhandled GUID exception or
ShellUI restart occurs. The trace's eventual process exit at **339,162 ms**
is in the harness teardown, not an observed boot crash.

**MEASURED:** main logs further BGScene at **73,003 ms**, XfGraphics at
**73,023 / 73,670 ms**, BGLayerPlugin at **73,793 ms**, FirstClear at
**74,159 ms**, and further theme/game/quick-menu/notification scenes through
**81,737 ms**. Bounded original stdout records are decoded externally in
`ui-startup.json`; they are not Sony code/disassembly. Final kernel stacks
place main in an interruptible `evf_wait`; another inventory catches it
running. Its per-thread syscall totals over the trace are:

| Main-thread operation | Entries / outcome |
| --- | --- |
| suspend/get/resume user context | **56 each**, finite initialization |
| event-flag wait | **9,704**, 9,703 successful returns; one EINTR at teardown |
| semaphore trywait | **38,797**, 2,100 successes / 36,697 EBUSY |
| ioctl | **9,717** |
| IPMI call | **19,445** |

**Interpretation:** this is continuing event-loop work, not the old Mono
shutdown suspension retry. A successful event-flag wait snapshot alone
would not prove progress; the returning waits, ongoing other calls and
later scene logs supply that evidence. We do not identify every semaphore
trywait with the keepalive object: the observer's legacy name tracing only
matches missing-slot names, not the implemented osem call names.

**MEASURED, heartbeat:** terminal.txt contains **10 SHELL UI FREEZE** lines,
all before its first XfGraphics marker (last freeze line 1989, first marker
2064). There are **no further freeze reports** through the remaining
observation/collection. Later `No heart beat ...` messages do still report
roughly one-second delays (one reaches 2,083 ms); they do not grow into the
previous sustained freeze/restart behavior. Thus freeze reporting does
**not disappear from the complete cold-start log**. The persistent missing
heartbeat caused by managed shutdown/native HMD failure is removed in this
run; perfect latency or a direct per-object heartbeat count is not claimed.

**MEASURED, stack limitation:** ShellUI's final gcore exceeds the existing
256 MiB bound (`gcore-rc=153`). Its scheduled-thread fallback completes but
provides no user frames in that sample. The main's event-flag kernel stack,
thread inventory, syscall totals, scene log and fault probe remain available.
No missing final user stack is treated as evidence that main returned.

### Actual HMD ioctls and the remaining boundary

**MEASURED:** matching group 0xa0 ioctl failures to each process's successful
open records yields the following requests. All return **ENOTTY (25)**:

| Caller | HMD cmd fd | Command | Calls in trace |
| --- | ---: | --- | ---: |
| SysAvControl 1355 | 16 | **0x8008a018** | 82 |
| SysAvControl 1355 | 16 | **0x8010a019** | 82 |
| SysCore 1387 | 5 | **0x8001a029** | 1 |
| ShellUI 1398, main | 4 | **0x8008a02e** | 1 |

**MEASURED:** no failed group-0xa0 ioctl from ShellCore's own HMD fds is
observed. Its successful opens are fds 4/5/6/7 at **16,521 ms**. This does
not claim absence of generic devfs controls that bypass the driver.

**READ:** the terminal labels `SCE_HMD_CMD_IOCTL_GET_MENU_SETTING` and
`...SET_MENU_SETTING` belong here to **SysAvControl**, not proof of
ShellUI issuing both commands. SysAvControl's original userspace call
sites **+0x13750 / +0x1380a** pair those labels with **0x8008a018 /
0x8010a019** respectively (the latter is constructed from the former plus
0x80001). GET passes an inline pointer to its own result buffer; SET passes
16 inline bytes. The failure path logs errno and continues. That READ
identifies the calls, not valid contents for a successful reply.
The terminal now reports errno **0x19 (ENOTTY)** instead of the former
**0x9 (EBADF)** because a real descriptor reaches our refusing driver.
The native Hmd library also has a request **0x8008a02e** at +0x327a; it is
the one observed from ShellUI. No menu/state reply is inferred from the
read-only status-page measurement.

**Remaining outcome:** there is **no newly observed fatal boot blocker**
in this no-draw run. HMD menu/control ioctls and the screenshot mapping
ioctl remain unsupported; AvSetting still logs its pre-existing ENOTCONN
errors. These are explicit remaining ABI gaps, not demonstrated causes of
a new crash or steady-state freeze here. No pixels/rendering correctness
or real headset operation is established by no-draw survival. The requested
boot status contract is implemented and tested without adding guessed
control success, hardware activity, a userspace daemon or Sony patches.
