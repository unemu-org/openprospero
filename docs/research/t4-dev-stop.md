# Persistent deploy: stop READ, dev-tool shortcut and shutdown (2026-11-02)

The supervisor reported that the first TMPS10071 deploy ran, while redeploy
returned `0x80aa0003` from `sceLncUtilKillApp`, logged requester exit 6, and
kept waiting for 24 minutes. The reported result path was unavailable on
this host; these observations are supervisor evidence, not a local VM run.

New supervisor evidence, Legion KVM `/root/op/dev3`: up succeeded in 164 s;
deploy 1 succeeded with no running title. Deploys 2, 3 and 4, during a steady
90-second TMPS10071 loop, each exhausted five attempts: lookup remained
`0x60001907`, ForceKillApp returned `0x80aa0003`, requester exit was 6.
Deploy 5 succeeded after natural title exit. This disproves the earlier
startup-only explanation and any claim that those successful redeploys
demonstrated termination of a live title. Reload took 343 s. These are the
owner's observations; this work did not access the Legion or execute firmware.

## READ scope and source identity

Only original decrypted **userspace** under
`~/ps4-abi-store/ps4/firmware/11.00` was inspected. No retail kernel was
opened. The repository contains derived contracts and addresses only;
binary data and disassembly remain outside it. Addresses are module
virtual offsets, as reported by LLVM objdump.

| File relative to firmware root | SHA-256 |
| --- | --- |
| `system/common/lib/libSceSystemService.sprx` | `54fac564c42cc1aba3b2ff581f95bd6edd40be8e7f7eb9dac9c920674a37e6eb` |
| `system/common/lib/libSceSysCore.sprx` | `9dda941b6da2cf00744dd3377c831080ab37d14cfa53735f7ac0a25144aa4ed1` |
| `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| `system/common/lib/libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |

## Meaning of 0x80aa0003 and caller checks

`0x80aa0003` denotes an **invalid operation/app/process state** in SysCore,
not the LNC caller-permission error. This is a semantic description of
the observed guards, not a claimed SDK macro name. The error alone does
not identify which internal state failed in the supervisor's VM.

| READ location | Derived behavior |
| --- | --- |
| SystemService +0x58d0, +0x6c80, +0xc250..+0xc2b5 | `sceLncUtilKillApp(int32_t)` supplies force=false and reason=0. Method 0x30002 carries app ID, force byte and reason (12 bytes). The client waits for the completion event, then method 0x30003 retrieves the operation result. The logged failure at client source line 228 corresponds to result retrieval (+0x6d6e..+0x6d98), rather than local argument rejection. |
| SystemService +0x5da0..+0x5db0 | `sceLncUtilForceKillApp(int32_t)` uses that same synchronous implementation, with force=true and reason=0. No invented private IPC is necessary. |
| ShellCore +0x3357c0..+0x335839, +0x681f50..+0x681fe5 | The kill IPC first rejects a small authid class with `0x8094000f`. The predicate reads peer authinfo; this is not a ptype=2 test. Authid zero is outside that excluded set. |
| ShellCore +0x335935..+0x335a11, +0x335c8f..+0x335cce, +0x681360..+0x6813dd | After resolving target ownership, a caller other than the target/associated app needs the authinfo caps[0] bit 62 predicate. Rejection logs that a non-system caller cannot invoke the API and returns `0x8094000f`. The existing exact-path `/lnc_kick/eboot.bin` profile already has this bit and ptype 2; no identity or permission change is needed. |
| ShellCore +0x33be4a..+0x33bee6 | The queued kill job selects service ForceKillApp when the force byte is set, otherwise KillAppWithReason. |
| ShellCore +0x32d200..+0x32d22d, +0x32d270..+0x32d29f, +0x32e6a0..+0x32e6d0 | Both service paths enter LncManager +0x2f94a0 with withSuspend=true; the force service additionally supplies forceKill=true. Reason alone leaves forceKill=false. |
| ShellCore +0x2f9b79..+0x2f9bcf | LNC calls the original SysCore import with forceKill OR the app's internal force flag. Import PLT +0xe1f8f0/GOT +0x13dda58 resolves NID `y55QWr8yzrY` to libSceSysCore +0x12d0. Negative results propagate; the separate no-app case `0x80aa000c` is handled explicitly. |
| libSceSysCore +0x12d0..+0x1306, +0x3680..+0x36ef | Initialization/privileged-client guards return `0x80aa0004` / `0x80aa000b`. Otherwise method 0xaa12000d carries app ID, force byte and reason, and returns the server result. |
| SysCore +0x26ee0..+0x2720c (blockingKill), particularly +0x27087..+0x270ef and +0x2718c..+0x2719f | Non-forced blocking kill requires the predicate at +0x25670 to pass; its failure returns `0x80aa0003`. Force=true bypasses that predicate and proceeds to the original kill. |
| SysCore +0x256cf..+0x258f3, +0x15120..+0x15130 | The predicate checks each live app process through +0x15120, which requires the process object's counter at +0x14 and flag at +0x18 both zero. It is unsafe to infer from the error alone that an additional suspend call would fix the VM state. |
| SysCore +0x1518b..+0x151ba | The process kill also returns `0x80aa0003` for the counter/flag guard when force=false; force=true bypasses it. This independently confirms state-dependent ordinary versus forced kill semantics. |
| SystemService +0x4ed0..+0x4efa | Another wrapper maps `0x80aa0003` to its operation-state error `0x80a10005`; it maps argument errors separately to `0x80a10003`. |
| ShellCore +0x2f96fb..+0x2f9793 | The ordinary kill's preliminary suspend is conditional on app class and internal state. Force=true skips this preliminary suspend. Supplying force is not a guarantee that later termination succeeds. |
| SysCore +0x21b4a..+0x21b85, +0x213d0..+0x215b1 | The forced path still requires live process records and enters process termination. After attempting its processes, it requires `isAllProcessInvalid`; a surviving record returns `0x80aa0003` at +0x215ac. Thus the earlier predicate-bypass observation was insufficient to conclude forced kill would work. |
| SysCore +0x151f7..+0x15243, +0x4780..+0x4894, +0x322b0..+0x322c9, +0x35600..+0x35664 | Process termination reaches import PLT +0x91ab0 / GOT +0xd5698, NID `VinlCA8Vkg8`, `sceKernelTerminateProcess(pid, status_out)`. Failures leave the process record valid; the forced app operation can consequently fail its final invalid-record check. |
| libkernel_sys +0x36210..+0x3624f, syscall stub +0x2e60 | `sceKernelTerminateProcess` retries EINTR and calls syscall 652 (`0x28c`). The current branch's `kernel/sys/compat/orbis/syscalls.master` and generated table still mark 652 `UNIMPL` / `nosys`. Sony kill 37 is also absent here. These tables were inspected, not changed. |
| SystemService +0x58a0 → +0x6640 | `sceLncUtilTerminate` finalizes the client/library, including IPC resources; it is not an alternative target-app close operation. |
| SystemService +0x5a10 → +0x6560 → +0xcaa0; ShellCore +0x33788b..+0x3378a3, +0x30595a..+0x305973 | `sceLncUtilGetAppStatus(void *out)` has no target argument and supplies a 12-byte output to method 0x30013. ShellCore uses the peer PID/appinfo and copies three internal object words (+0, +4, +0x88). It is not a PID list or a permission token. The requester now logs the result and raw words before a live-title stop, without using them to authorize a signal. |

**READ verdict:** no working client-only stop is established with this
personality. The original service path exists, but even the forced path
requires process termination and the ensuing exit observation. A preceding
suspend, a different kill reason, or ShellCore's own kill job does not provide
the missing 652 operation. The current identity already reaches that path;
assigning more permissions is unsupported. GetAppStatus is logged as evidence,
not interpreted as permission to kill. The exact guard that produced each
dev3 result still requires SysCore logs; the error value alone does not prove
which of these state checks failed. No retail-kernel behavior is inferred.

## Explicit dev-tool shortcut

The normal requester stop remains **GetAppId(title), ForceKillApp(appid),
GetAppId(title)**, with five bounded attempts only for `0x80aa0003`. Only
signed -1 means absence. Resolver, permission, transport and timeout failures
remain failed stops. There is no direct title exec or manufactured success.

When the step records exactly the forced state-error exhaustion and requester
exit 6, `syscore_dev_guest.sh` may use this **dev-tool shortcut**, entirely in
test infrastructure:

1. Prison0 snapshots `ps` PID/jail/start-time/command records and supplies only
   `eboot.bin` PIDs in the exact `sony` jail to `/lnc_kick/pids`.
2. The requester's new `probe` action resolves the requested title again and
   reads candidates through the existing `sceKernelGetAppInfo(pid, out)` API.
   Its 72-byte appinfo contract supplies app ID at offset zero (READ evidence:
   [t2-appinfo-id](t2-appinfo-id.md)). Exactly one positive matching PID and
   an unchanged LNC app ID are required. Malformed input, lookup/read errors,
   zero matches or multiple matches fail closed. A title that already exited
   is handled by absence verification without signalling anything.
3. Prison0 rechecks the candidate's PID/jail/start-time/command identity and
   issues the native utility `kill -KILL PID`. The result log says
   `DEV-TOOL SHORTCUT: prison0 SIGKILL title=... app_id=... pid=...`.
   A process name alone never authorizes this signal. There is a small ordinary
   ps/revalidation/kill race; this is a development utility, not an atomic
   process-handle API. Multiple title processes require investigation rather
   than a broader kill. No Sony service, ShellUI or entire jail is selected.
4. The requester's new `absent` action polls the original GetAppId for at most
   30 one-second waits, under the existing step deadline. Only -1 completes;
   errors, an app-ID change while polling, or a live ID at the deadline fail.
   **SIGKILL success or a missing native PID is insufficient.** SysCore and
   ShellCore must observe the exit and LNC must release the title before
   unmount, remount and original LNC relaunch can proceed.

This shortcut bypasses original client-driven termination, including its
normal graceful application close path. It is not a personality contract or
proof that 652 is implemented. It is available only through the opt-in dev
runner; `run`, the fixed-time pad script, syscall dispatch and identity policy
are unchanged. Future faithful termination work must replace this shortcut
with tested original-service behavior. An old requester is rejected at up;
rebuild it and start a fresh session to stage the new helper and guest script.

## Reload shutdown overhead

Reload already performed exactly one down and one up. The extra down work
was the ordinary run's retrospective capture: `snap final` (unbounded kernel
stack walks), per-process procstat, up to 32 userspace stack captures (2 s
sampling each, up to 8 s timeout each), core/debugger walks, filesystem
listings and database exports, **before** Sony teardown. That code can readily
account for minutes. The reported 343 − 164 = 179 s is not a measured breakdown
of these substeps; the Legion timing logs were unavailable here.

Dev shutdown now skips those captures on both normal down/reload and failure.
It retains the live terminal artifact, console/results logs, finite pad/trace
journals and bounded Sony teardown, then attempts guest poweroff and waits for
QEMU/backend exit. Ordinary `run` still collects its full diagnostics. The
host stop request has a 10 s serial budget. The subsequent shutdown policy
was revised after the Legion/Mac evidence below: a completed forced stop of
the disposable dev VM now permits a new boot. Reload prints separate
shutdown and startup elapsed times plus the total. Startup still includes
the existing optional module preparation boot; no second preparation or warm
kernel replacement is introduced. The expected result is normal up time plus
a short shutdown; actual Legion/TCG timing remains supervisor validation.

## Runner behavior

FreeBSD's stock timeout has a second relevant behavior: by default it
acquires a process reaper, waits beyond direct-child exit while descendants
remain, and signals those descendants on timeout. `--foreground` disables
that behavior. See [stable/15 timeout.c](https://raw.githubusercontent.com/freebsd/freebsd-src/stable/15/bin/timeout/timeout.c),
the acquire branch, `send_sig`, and child-completion branch. The precise
descendants/state behind the supervisor's long wait are not established
without VM process evidence.

Both dev control's outer timeout and each guest step now use
`--foreground`. The outer command uses exec so its timer watches the
deploy script itself. Guest locate, stop, unmount, mount, verification and
launch each have a 60-second timer and 2-second kill grace, plus a separate
63-poll watchdog. That watchdog never waits on a still-live PID. Known
nonzero requester exit logs fail immediately, including an exit adapter
that logs failure but stalls in `_exit`. Cleanup signals only the recorded
direct command and timer, with a bounded grace; it never signals the jail,
Sony services, or target title by process name. A surviving command PID
prevents subsequent deploy from modifying mounts until it exits.

Step output and stdin are detached from the control UART. Diagnostics
name the failed/timed-out step and preserve its log. Missing successful
requester exit or missing verified stop marker also fails. The overall
guest command is bounded at 180 seconds plus kill grace. The independent
host 240-second absolute budget includes connect, paced send and receive;
timeouts/disconnections preserve received output in deployment result.txt.
No error advances to a later deploy phase. A failed stop leaves the mount
untouched; a later failure retains the current mount for diagnosis/retry.

## Validation and supervisor handoff

Light host checks exercise requester API/resolver failures (including
`0x80aa0003` from the forced API), surviving app IDs, guest stop/mount/
unmount/launch failures and hangs, failure logged before hung process exit,
missing completion markers, serial deadlines and retry after cleanup.
They execute no firmware. They cannot prove original service teardown in
the VM. No VM runs, tools/check.sh, beads, commits, architecture or ADR
changes were made.

Completed checks for this revision: 78 host unittest cases in
`test_pad_script`, `test_syscore_dev`, `test_syscore_launch` and
`test_syscore_explore`; 69 requester/exit-adapter scenarios under ASan/UBSan;
shell syntax checks for both guest scripts; `git diff --check`. These cover
unique/ambiguous/missing/changing app identities, PID-list parsing/read errors,
the absence deadline, signal-before-absence-before-remount ordering, fallback
failures leaving mounts alone, and clean dev shutdown skipping diagnostics.

The supervisor must rebuild lnc_kick and start a fresh dev session so the
private ISO includes the updated guest script and helper. No kernel/module
policy change is required. Verify at least five TMPS10071 redeploys while a
steady heartbeat still runs, each well before its 90-second natural exit.
Require the labelled shortcut and the correct app ID/PID (distinct from
ShellUI), SIGKILL, original lookup -1, old process/sandbox removal, then
remount and original LNC launch with a new live instance/heartbeat. Check
natural exit separately; it does not establish live-stop acceptance.

Inject identity ambiguity, changed PID identity, missing marker, a surviving
LNC entry, unrelated API error and hung step. No failure may advance mounts
or launch. Sony services and COM2 must survive; confirm FreeBSD's actual
PID/timeout cleanup and successful later retry. Keep the SysCore termination
and requester raw status logs to distinguish missing 652 from other state
guards. Measure reload's new shutdown/startup timings on Legion and Mac TCG;
expect startup comparable to a fresh up and short clean shutdown. Require old
QEMU/backend exit and lock release before the new module's preparation/boot;
an incomplete stop with a surviving QEMU or worker must not start another VM.

## Stuck jail removal during dev shutdown (2026-11-02)

The supervisor's Legion run now logged in in 93 s and completed six live-title
deploys in 17–19 s each. Reload then stalled at `System shutdown time has
arrived` / `Stopping jails: sony`, with no `Powering off`. Sony teardown had
reported status 0 (program status 137); that does not prove the jail can be
removed by rc.shutdown. The Mac session also failed to record clean shutdown.
No kernel cause is established by these messages alone.

Dev down now gives the guest one 30-second clean window from the stop request.
The worker uses the remaining window for poweroff and does not retry poweroff
after timeout. Before a forced stop, it attempts prison0 `jls`, jail-filtered
`ps -axlww -J sony`, a PID inventory and `procstat -kk` for every surviving Sony
process, using the original numeric JID to include dying-jail processes even
when name lookup fails. Native probes run in parallel with per-probe 2-second timeouts and
3-second polling watchdogs; no watchdog waits on a live stuck process. The
host caps diagnostic transport at 15 s and preserves partial/error output in
`shutdown-diagnostics.txt` in the run directory. An older live ISO falls back
to stock prison0 commands within the same host budget.

After diagnostics, the worker requests QEMU mux quit, falling back to SIGKILL.
The down caller can also stop a stalled older worker's QEMU, rechecking its
recorded PID and start time after diagnostics. A shutdown lock prevents two
controllers from reading COM2 at once. `shutdown.json` records the reason,
method, diagnostic path and whether exit was verified; forced exit is explicitly
labelled and never recorded as clean. The next up recreates its private disk
state from the baseline; forced disk state is not promoted or resumed. This
is dev tooling, not personality behavior.

Reload accepts a recorded forced stop once the old QEMU and worker have both
exited and released their locks. It retains separate shutdown/startup/total
phase times. Failure to stop either process retains active state and prevents
another boot. Host tests cover clean/forced paths, partial diagnostics, older
ISOs, mux failure, surviving QEMU, changed PID identity and reload ordering.
The supervisor should verify the new diagnostic artifacts and a successful
reload after the next stuck-jail shutdown on both Legion and Mac; no VM was
run for this change.

Validation for this shutdown revision: 91 host unittest cases across
`test_syscore_dev`, `test_pad_script` and `test_syscore_explore`, shell syntax
checks for both guest scripts, and `git diff --check`. No VM run, tools/check.sh,
beads operation or commit was performed.

## Verified dev-loop review corrections (2026-11-02)

The 17 supplied review entries consolidate to nine defects; the repeats do
not change their scenarios. All nine were confirmed in the branch. Ordinary
run now only waits for the image lock, with no lifetime ownership or private
flock wait. Dev workers alone retain their long lease. A marker tied to their
PID/start-time owner permits stale-dev-lock recovery; matching older private
dev state also permits recovery, while stale gate locks retain main's policy.
Tests patch both Lock and wait_free and use private temporary lock paths.

QEMU identity rejects zombie state, and the worker polls/reaps its child before
waiting for shutdown.lock. The zombie scenario is tested with kill(pid, 0)
still succeeding and the worker unable to acquire shutdown.lock until down
finishes; live diagnostics survive and reload proceeds. Startup down sends
SIGTERM to the actual worker, unwinds a lock wait or preparation Console, and
records completion. Failed downs always remove their shutdown request. A
request must match worker/run/caller identity; stale requests cannot grant
or remove a fresh poweroff window. A live down holding operation.lock keeps
its original expired deadline rather than obtaining a second clean window.

The persistent shell now receives a quote-free encoded line with a reset
prefix. A child shell parses decoded quotes. The native decoder uses
[`base64 -d` from FreeBSD bintrans(1)](https://man.freebsd.org/cgi/man.cgi?query=base64&sektion=1&manpath=FreeBSD+15.0-RELEASE+and+Ports.quarterly),
which reads raw base64 and writes decoded output to stdout. Tests truncate the wire at payload
and pipeline boundaries and inject KeyboardInterrupt/send timeouts, then run
a fresh command through a real host shell. Resolved run and control paths are
checked against every export before staging/deletion; both a symlinked runs
parent and a symlinked label into the shared app are refused without mutation.

Login uses the configured --wait budget rather than a fixed 240-second cap;
a host replay at 450 seconds succeeds with --wait 900. Linux GPU metadata pins
and records the actual PATH-selected QEMU, with explicit QEMU and macOS vhost
prefix precedence preserved. Both platform branches are exercised using
authored executables and Console doubles; ISO tests accept and check xorriso
and hdiutil. These checks boot no VM and read no Sony kernel or binary content.

Validation: the combined seven-module host suite passed 139 cases; the added
owner-publication cancellation case and focused worker checks also passed
(140 distinct cases total). Shell syntax and diff checks passed. Linux
branches were exercised with authored launch doubles, not a VM. No commits,
beads operations, tools/check.sh runs or architecture/ADR edits were made.
