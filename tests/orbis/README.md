# Orbis exploration runners

## Path-based development gate (`op-c1b.38`, step 1)

`tools/check.sh quick [--base REF]` compares `REF...HEAD` (default `main`) and
adds staged, unstaged and nonignored untracked paths. It prints each path's
first matching rule from `impact.toml`, the selected groups and dependency
closure, canaries and commands before running. Python 3.11 or newer must be
available as `python3`, as for `run.py`. Add `--dry-run` to inspect this plan
without running any checks, builds or VMs.

Docs-only paths (`docs/**` and Markdown outside `tests/`) run host checks only.
Graphics paths select the graphics host suites and the existing `gc_boot`
guest group. Explicit kernel/runtime rules select subsystem groups; every
unmatched path falls back to `tools/check.sh all`. Kernel, GPU and translation
host canaries always run; affected loader and trace families also receive small
guest canaries. Translator differential checks (S32 XI `xlate_* differential`
and M3t groups `xlate`, `m3t2`, `m3t3`) run only in the full gate, never in the
quick selection (owner decision 2026-12-04). Changes to `runtime/orbis-xlate/**`
or `kernel/sys/compat/sce/sce_xi*` print this policy once and still run their
Orbis host tests; having no guest groups does not trigger a full fallback. Selected guest groups use the existing
`check.sh orbis --only` pipeline, including its incremental build, image lock
and `run.py` dependency closure. They therefore require a gate-capable host.
No DTrace coverage map is used in this step.

A successful selected/host-only run returns `5` (`4` with `OP_PIN_OVERRIDE=1`);
a dry run returns `0` only to indicate successful planning. A full fallback
retains the full gate's status. **`tools/check.sh all` remains the merge gate.**
Host selection tests: `(cd tests/orbis && python3 -m unittest test_impact)`.

## Persistent title dev loop (`op-gjz.6`)

`syscore_explore.py dev up` uses the same S24 image, retail providers,
baseline overlays, replacement module, workarounds, audio/GPU backend and
pad options as `run`. With `--pad-module` and no `--pad-script`, it uses a
finite login sequence gated by guest terminal state (`--pad-login` selects
this explicitly). It returns after LoginMgr reports one logged-in user,
ShellUI focuses `ContentAreaScene`, and the pad sequence finishes successfully.
The legacy `--pad-script` still runs at its original offsets and retains its
existing `LoadSync : TopMenu : LayerScene` readiness check. These are log
assertions; the supervisor still checks visible UI and UserService.
`--wait` bounds that readiness wait; it does
not limit the ready session's lifetime. No title is launched during `up`.

The VM remains alive across builds and deploys. Guest memory defaults to
8 GiB (the title-run default); an explicit `MEM` is preserved. Only dev workers
hold `$MAKEOBJDIRPREFIX/image.lock` through module preparation, the session
and shutdown. Ordinary `run` retains main's behavior: wait before boot without
owning the lock; `--private-lock` adds no run-time wait. Dev lock markers
permit automatic recovery after the recorded PID/start-time owner dies;
older dev state can identify a stale dev lock too. Unmarked stale gate locks
retain the existing manual-inspection policy. Private flocks release on exit.

Build the title using [the loop-title instructions](../titles/loop_title/README.md)
and build/rebuild [lnc_kick](../titles/lnc_kick/README.md). The helper must
include the new stop action; `dev up` rejects an older fake SELF. The title
must already be registered through the original ShellCore/DbRecovery flow
in the selected baseline. `--title-app` retains the small kit seed install
used by `run`; use `--share-app` for a full retail tree. Both declare an
exact host directory/ID export at boot. Deploy accepts only those exact
paths and identities; it cannot register a new ID. New source directories
require a later down/up. It never writes registration rows or replaces a
firmware app during storage preparation.
Shared `eboot.bin` must have at least one execute bit because p9fs passes host modes through; use `chmod a+x` on a private copy when needed.

- Trophy-free VM policy (ADR-016): dev deploy mounts prison0's `/var/empty` read-only with stock nullfs over a title's `sce_sys/trophy` directory.
- Launch observer: `dev deploy APP --observer tests/orbis/dev_title_launch.d --observer-seconds 30` (1..1800 seconds) starts bounded DTrace before launch (the script must reference `$1`, the Sony jail ID; a start failure prints dtrace's error); `dev logs --observer` waits for completion and fetches compressed output into that deploy's `observer.txt` and `observer.err`. Capture and export are bounded at 16 MiB per stream and 1800 seconds. Export decoding streams to disk; waiting polls briefly without keeping the operation lock or guest shell occupied. Ctrl-C detaches the wait. A running observer prevents redeploy until its deadline.
- Quiet and FMOD observers: `dev_title_quiet.d` keeps failures, text, faults and IPC, excluding per-event records for the three HID requests aggregated by `dev_pad.d`. For FMOD initialization append `dev_fmod_init.d` (AudioOut/Mbus IPC and shared port rows) and then `dev_fmod_window.d` (every syscall plus raw user stacks for 250 ms after each AudioOut port reservation) and pass the concatenation as `--observer`. `dtrace -p` cannot attach to a SELF title (libproc refuses it), so these observers use only syscall, fbt and proc probes.

`dev pad '0:attach,1:press:cross,2:release:cross'` sends an authored script
to the ready session through the existing prison0 shell and
`debug.s24_pad.control`. Offsets start at this command, using the same parser
as `--pad-script`; begin each script with `0:attach`. `--wait` bounds script
execution (default 60 seconds, at most 86400). Scripts last at most 600 seconds
and must end with every button released or the pad detached. The command reports
applied states, timestamps and return codes, and keeps `dev/pad-*/plan.json` and
`result.txt`. One background guest shell job runs the script to its neutral end
even after host disconnection. Its exit trap retries neutralization, preserves
the script's exit status, reports cleanup failure and removes its own PID record.
A running job refuses another script.
`dev pad --cancel` kills that job's process group and retries a neutral write
three times, preserving attachment; a failure is reported loudly. Polls and
automatic cancellation use an opaque generation token recorded with the PID,
so a lost start reply or reused PID cannot cancel a later job. Cancellation also
checks the worker's command line before signalling its process group. Ctrl-C,
transport errors, validation failures and incomplete journals trigger best-effort
cancellation. `dev down` also cancels and neutralizes. READ
`kernel/sys/compat/sce/sce_hid.h:159`: supported buttons
are cross, circle, up, right, down, left and ps. Triangle and options retain
their names in the parser table but fail validation before guest execution.

Append `dev_pad.d` and `dev_audio.d` to the quiet observer for long captures.
The pad fragment prints 10-second aggregates by PID, process name, ioctl
request, kernel errno and returned sample count, plus successful reads containing any non-neutral
button sample. READ `kernel/sys/compat/sce/sce_hid.c:619-714`: this count
inspects our kernel's bounded copyout source, without dumping samples.
The audio fragment prints one-second audiod write counts, successful bytes,
maximum/total wall latency and maximum/total off-CPU time on the sound fd.
It remembers `/dev/aout0` opens and can discover an already-open native PCM fd
on its first `dsp_write` (READ `sce_audio.c:58-73`: aout0 aliases native dsp;
that fallback cannot recover the original open pathname). Off-CPU time includes
scheduling delays as well as blocking. Both fragments truncate aggregates
each interval and flush a partial interval at END. They can also be used
together without the quiet observer when only aggregates are wanted.
ASSUMED steady 8-channel S32 48 kHz throughput is 1,536,000 B/s; compare with
the observed bytes rather than treating this as an assertion.

With `dev up --audio wav` (or `--audio coreaudio`), the guest sets
`hw.snd.verbose=2` and captures `/dev/sndstat` at up, title launch, logs and
down so channel underrun counters survive in the results. The host also saves
`sndstat-logs.txt` and `sndstat-down.txt` in the run directory. No sound sysctl
or snapshot is added when audio is off. Start a fresh session for these hooks.
After down finalizes the private host WAV, run
`python3 -B tests/orbis/wav_check.py "$DEV_OUT/runs/celeste-dev/audio.wav" --activity`.
This reports RMS and peak in S16 units for each one-second window, per-window
and global longest runs of exact all-channel digital silence, and a one-line
silent/active/gaps verdict. `--window-seconds` changes the window; `--start` and
`--end` restrict analysis. ASSUMED verdict policy: any nonzero signal is active;
at least 100 ms contiguous silence, including edges, makes an active file
"gaps". Silence alone does not establish an underrun. Exit status is 1 for
silent, 0 for active/gaps, 2 for invalid input; existing tone analysis is
unchanged without `--activity`. `--recover-to` can recover the existing exact
unfinalized QEMU header into a new private WAV before analysis.

READ (`graphics/runtime/src/vhost.rs:258`, submit/flip profiling): start `dev up` with
`OPGPU_PROFILE_SYNC=1`, then run `python3 tests/orbis/flip_cadence.py LOG
[--from-us N] [--to-us N] [--ctx N]` on `opgpu-backend.log` or a console log.
It reports successful flips, flips per second, median/nearest-rank p90 flip
intervals in microseconds, median submit `execute_us` (including errors), and
submit/flip error counts per context. Bounds include both endpoints and default
to the first/last cadence record across contexts; FPS divides successful flips
by that common window's duration. Intervals use only successful flips inside
the window; unavailable metrics print `n/a`. Error counts are a lower bound:
requests the virtqueue drops for size are not logged, and a rejected request
can repeat after more than 256 other distinct requests. Host test:
`PYTHONPATH=tests/orbis python3 -B -m unittest -q test_flip_cadence`.

Run from the repository root in bash. Set these variables to the **same
values used by the working home-menu3 title run**:

```bash
export S24_OUT="$HOME/src/orbkit-dev/obj/s24"
export DEV_OUT=/private/tmp/op-gjz6-dev
export LOOP_TITLE_OBJ=/private/tmp/claude-501/loop-title-build
export LNC_KICK_OBJ=/private/tmp/s28-lnc-kick/build

# Supply the existing home-menu3 baseline and built modules.
: "${S24_BASELINE:?set to the existing home-menu3 directory}"
: "${ORBIS_MODULE:?set to the built orbis.ko used by the working run}"
: "${S24_PAD_MODULE:?set to the matching s24_pad_test.ko}"

cmake --build "$LNC_KICK_OBJ" -j4
cmake --build "$LOOP_TITLE_OBJ" -j4
python3 -B tests/titles/loop_title/verify.py "$LOOP_TITLE_OBJ"

python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev up \
  --label loop-dev \
  --image "$S24_OUT/image/openprospero.qcow2" \
  --retail-dir "$S24_OUT/image/retail" \
  --baseline "$S24_BASELINE" --module "$ORBIS_MODULE" \
  --launch mini --wait 900 \
  --title-app "$LOOP_TITLE_OBJ/pkg-stage" \
  --lnc-kick "$LNC_KICK_OBJ/eboot.bin" \
  --pad-module "$S24_PAD_MODULE" --pad-login

python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev deploy \
  "$LOOP_TITLE_OBJ/pkg-stage"

# In a second terminal; Ctrl-C detaches the log reader and leaves the VM alive.
python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev logs
```

Keep any extra `--workaround`, audio or GPU options from the working run on
`dev up` too. Omit `--module` when the image already contains the desired
module. Replacement-module preparation may do its existing sequential boot
before the development VM. Do not pass `--launch-title` or `--launch-at`:
each deploy requests its launch immediately after installation. Bounded
observers, native pad tracing and baseline saving are rejected for dev up.
Persistent tracing records only the finite scripted pad probes; title
`sceKernelDebugOutText` messages, including `loop:`, stream in `console.log`
through the kernel's existing `sce_mdbg.c` printf path.

After changing title sources, repeat:

```bash
cmake --build "$LOOP_TITLE_OBJ" -j4
python3 -B tests/titles/loop_title/verify.py "$LOOP_TITLE_OBJ"
python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev deploy \
  "$LOOP_TITLE_OBJ/pkg-stage"
```

Finally:

```bash
python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev down
```

Down gives the disposable dev VM a 30-second clean-shutdown window, including
its normal Sony teardown/export and root-console `poweroff`. If shutdown sticks
at `Stopping jails: sony`, it captures prison0 `jls`, `ps -axlww -J sony` and
`procstat -kk` for each surviving Sony-jail PID before stopping QEMU with the
existing mux quit or SIGKILL. Diagnostics have a separate 15-second host budget;
guest kernel walks run in parallel with individual watchdogs. PID selection
uses the original numeric JID even if the dying jail no longer resolves by name.
An unavailable control shell or incomplete probe is recorded before forcing. Older live ISOs
use a bounded stock-command fallback for the same diagnostic data.

The run directory receives `shutdown-diagnostics.txt` and `shutdown.json`, which
records `clean`, `forced` or an incomplete/failed stop, its reason and method.
The command prints `dev down (forced)` for a completed forced stop; it succeeds
without claiming a clean shutdown. QEMU and the worker must both exit before
state is retired or another VM starts. A zombie QEMU counts as exited; the
worker polls/reaps it before waiting for the shutdown coordinator. Failed
termination retains active state. Down during lock wait or module preparation
signals the worker's recorded PID, allowing its cleanup/finally blocks to run.
Failed downs remove their request; expired, dead-caller or previous-worker
requests cannot silently shorten a later shutdown window.
Logs remain in `$DEV_OUT/runs/loop-dev/`; control state, deploy source records and
per-deploy results move from `$DEV_OUT/dev/` to `dev-ended-*`. Use a new
`--label` for a later up if you want to retain the previous run logs.

After building a replacement kernel module, reload without repeating options:

```bash
python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev reload-kernel /path/to/new/orbis.ko
```

Reload checks the new file and remembered session, performs the same down,
then runs up with the new module after either a clean or a recorded forced
stop. It prints separate shutdown/startup times and total elapsed seconds,
including module preparation and login. A surviving QEMU or worker prevents
another boot. Up's arguments, original working
directory, firmware/requester defaults and VM/build environment (`MAKEOBJDIRPREFIX`,
`ACCEL`, `CPU`, `MEM`, `SMP`, `QEMU`, `QEMU_PREFIX`, `QEMU_VHOST`, `LLVM_BIN`,
`FREEBSD_SRC`, `PATH`, including unset values) are remembered in private
`dev/state.json`. Other environment values come from the reload caller.
A fresh `<base-label>-reload-<nonce>` keeps the previous run logs (the
suffix is replaced on each reload); private
overlays are recreated from the same baseline. Runtime guest changes and
running titles are not resumed. Reload requires a session started with this
runner; older state without remembered options needs an explicit down/up.

Dev down/reload skips the one-shot run's final procstat/stack/core walks,
filesystem listings and database exports. It retains live terminal,
console/results and finite pad/trace evidence, tears down Sony clients and
attempts clean guest poweroff. These retrospective diagnostics previously
ran before teardown and could add minutes to reload. The stop request has a
10-second serial budget inside the clean window. When forced stopping is
needed, bounded jail diagnostics replace the full retrospective capture.
Expect reload to take normal up time plus the short shutdown/diagnostic
window; use the phase timings to verify this on each host. The ordinary `run` diagnostics remain available when needed.

## Guest-driven home-menu3 login

Use the same `--pad-module ... --pad-login --wait 900` command on Mac TCG
and Legion KVM. Inputs follow terminal state, with one login deadline of
`--wait` seconds from Sony launch. Boot/module preparation has its own budget.
There is no fixed 240-second ceiling: `--wait 900` accommodates the roughly
450-second Mac TCG login. The configured deadline still applies to every
gate and retry and is independently enforced by the host.

The sequence waits for successful `sceLoginMgrServerNotifyShellUIState()`
before attaching. Before event watching starts, Cross is permitted only when
the latest focus transition is exactly `DbRecoveryScene : Scene` to
`Parent_Noname : FrameModalScene`. It acknowledges that recovery modal at
most three times, waiting up to five seconds for `START_EVENT_WATCH` after
each pulse. A subsequent focus transition revokes permission for another
Cross. If the watcher starts without this modal, recovery inputs are skipped.
After both `START_EVENT_WATCH` and `WATCH_THREAD_READY`, the populated
`UserSelectWithDevice` panel and an `Event OnControllerActivated` line after
ShellUI readiness are required. They share the original user-panel deadline;
missing activation fails with `controller not activated`. Login never sends PS:
late handling on Mac TCG can open the power Quick Menu over user selection.

User selection waits for item focus `D/89671:0x` after the user-panel line,
then sends Cross only while the latest `OnFocusActiveSceneChanged` target is
exactly `[UserSelectScene : UserSelectScene]`. There are at most three select
attempts, with up to five seconds after each release for `D/93790 start`
(`OnUserSelected`). A dropped press can therefore be retried; a focus change
before acceptance fails immediately with the scene name and prevents another
Cross. Focus is checked again after the neutral interval, just before a press.
Only `D/93790 start` permits waiting for account-confirm loading and its
completed login-flag job, which permit Left and Cross for local login.
Completion requires `loginUserNum : 1` followed by ContentArea focus.

Each press is held one second; user-select Cross and Left/Cross include a
one-second neutral interval after the previous release. These durations allow
input sampling. Every pulse, gate and retry shares the original deadline.
This profile expects the existing home-menu3
local-user flow; other baselines must supply their own timed script.

Before `START_EVENT_WATCH`, a `No heart beat of Shell UI has been observed for
N msec` message after ShellUI readiness, with N at least 16000, stops login
early. The worker captures `timeout -k 2 10 procstat -kk` for the Sony jail's
ShellUI (`NPXS20001/eboot.bin`) and SceShellCore pids, with a 1 MiB output
limit, in `pad-script.txt`, then reports
`pad-login failed: ShellUI heartbeat lost before watch-start`.

The following observations come from the supervisor's text captures under
`/Volumes/Dane/orbkit-dev/private/`. They describe original userspace, not SDK
contracts. Small text excerpts are in `fixtures/pad_login_legion_dev4.txt`
and `fixtures/pad_login_mac_loop2.txt`. The Mac timing fixture contains only
pad journal text and decoded UI-log text with source line numbers, not binary
content or disassembly.

| Observation | Legion `legion-dev4-terminal.txt` | Mac `t4-loop-r1/runs/loop2/terminal.txt` |
| --- | --- | --- |
| LoginMgr init / start initialize / notify success | 1059 / 1117 / 1118 | 1579 / 1822 / 1823 |
| Recovery status `0x81070007`; recovery modal gains focus | 1370 / 1372 | 2279 / 2281 |
| Modal closes / recovery returns to TopMenuBG | Absent through line 2568 | 2309 / 2316 |
| Start event watch / watcher ready | Absent | 2401 / 2433 |
| Populated `UserSelectWithDevice` user-info action | Absent | 2843 |
| Account-confirm loaded / login-flag job finished | Absent | 3082 / 3088 |
| `loginUserNum : 1` / ContentArea focus | Absent | 5340 / 5362 |

`pad_login_mac_loop2_timing.json` correlates the Mac journal with producer
probes and UI writes on the same DTrace clock. The pad attached at actual
60001 ms (producer trace 60458 ms); notify succeeded at trace 107247 ms.
PS presses at trace 130527/170508 ms precede the recovery modal at 198111 ms.
The first Cross, journal actual 210051 ms / producer trace 210507 ms, is
followed by modal dismissal at 210777 ms and watcher start/ready at
212298/212407 ms. This supports acknowledging the recovery modal before
waiting for the watcher. It does not establish PS as the watcher trigger.
Legion reaches the same modal but never dismisses it. Its reported early
attachment is moved after notify. The op-c1b.27 investigation subsequently
measured 33 Legion runs and five Mac runs: Legion needed no PS, activation
preceded event-watch in every run, and no timing threshold separated accepted
and ignored single user-select presses. Failing selects logged item focus but
never `D/93790 start`. Legion `celeste17` lost the ShellUI heartbeat after
recovery dismissal. These measurements motivate the activation requirement,
guarded select retries and early heartbeat failure above.

The Mac excerpt preserves original terminal lines
1579,1822,1823,2279-2283,2309,2316,2397,2401,2403,2433,2498,2843,3082,3088,5340,5362;
the Legion excerpt preserves 1059,1117,1118,1233,1370-1374. Host tests replay
these excerpts plus explicitly authored activation, focus and selection
events in response to inputs, including recovery/select retries, changed
focus, missing markers, heartbeat loss and input failures. The live nmdm
forwarding test also replays this augmented Mac stream through the actual
guest forwarder; the recorded fixtures remain unchanged.

Sequential gates consume increasing terminal line numbers; activation is
checked independently after ShellUI readiness because it can precede the
watcher. The early TopMenu load at Mac line 1857 cannot prove login completion.
`pad-script.txt` records gates, terminal lines, uptime and applied/skipped retry
slots with attempt numbers; the plan and result summary preserve applied,
skipped, failed and unobserved states.
The login worker neutralizes held buttons on failure. The guest detects a
failed worker immediately, skips retrospective diagnostics and tears down;
the host separately enforces the launch deadline (two-second transport
allowance), even if the guest observation loop stalls. Failed-start teardown
has one shared 30-second budget, followed by bounded clean poweroff. The
714-second run's exact phase breakdown cannot be recovered from terminal
text alone; the prior login budget inherited `--wait` without this short cap.

Supervisor acceptance remains a Legion and Mac `dev up` with this profile:
verify notify before attach, recovery acknowledgement before watcher start,
watcher readiness before PS, populated user panel before selection, login and
home focus before READY. On a missing gate, verify nonzero exit, neutral pad,
Sony teardown and a recorded clean/forced VM exit near the launch deadline plus bounded
cleanup. Preserve `pad-script.txt`, `results.log`, `terminal.txt` and phase
wall times. These changes have host validation only.

To retain a known fixed script, replace `--pad-login` with
`--pad-script "$S24_PAD_SCRIPT"`; offsets remain relative to the main Sony
launch as in `run`. Supplying both is an error.

`run --arch arm64` accepts the same `--pad-script`/`--pad-module` pair and
`--pad-login` with `--wait` as its login budget. The arm64 image recipe supplies
`<out>/s24_pad_test.ko`; select it explicitly. Native instruction and SMAP copy
observers remain unavailable on arm64. Persistent `dev` sessions remain amd64 only.
For slower translation, `--pad-script-scale 2` doubles all script offsets from
Sony launch, including pulse widths; the default is 1 on both architectures.
`--pad-script-max-seconds N` explicitly raises the default 600-second duration
limit (maximum 86400); `--wait` must exceed the final scaled offset. Both options
require `--pad-script` and do not alter terminal-gated login. The staged
`pad-script-plan.json` records the effective scaled milliseconds. See the
[arm64 serial job](../../docs/research/s32-m8a-syscore-arm64.md#scripted-pad-producer-on-arm64-2026-11-10)
for the suggested stretched S28 plan and evidence checks.

## Full retail trees: Celeste

Use `--share-app`, **not `--title-app`**, for the owner's dump. The latter
is the existing small kit seed copier and intentionally selects only kit
files. `--share-app` never stages payload files or creates a payload ISO.
The complete directory is exported in place, including `Content/`, root
Mono DLLs and `libfmod*.prx`, `sce_module/` and all of `sce_sys/`. Host
validation opens only `sce_sys/param.sfo` for TITLE_ID; other entries are
checked by name/type, with links and special files refused. No hashing,
ELF inspection, content scan, chmod, xattr or other write targets the dump.
The agent has not read Celeste payloads.
Host metadata validation accepted `/Volumes/Dane/PS4/CUSA11302` with SFO
TITLE_ID `CUSA11302`, including the regular full tree and root DLL/PRX
names. For example, `eboot.bin` is 42,260,040 bytes; its bytes were not opened.

With the same setup variables from the kit example (and a **fresh**
`DEV_OUT`), the supervisor's exact commands are:

```bash
export DEV_OUT=/private/tmp/op-gjz6-celeste
export CELESTE_APP=/Volumes/Dane/PS4/CUSA11302

python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev up \
  --label celeste-dev \
  --image "$S24_OUT/image/openprospero.qcow2" \
  --retail-dir "$S24_OUT/image/retail" \
  --baseline "$S24_BASELINE" --module "$ORBIS_MODULE" \
  --launch mini --wait 900 \
  --share-app "$CELESTE_APP" \
  --lnc-kick "$LNC_KICK_OBJ/eboot.bin" \
  --pad-module "$S24_PAD_MODULE" --pad-login

python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev deploy "$CELESTE_APP"
python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev logs
# Ctrl-C detaches logs. Repeat deploy with the same directory to relaunch.
python3 -B tests/orbis/syscore_explore.py --out "$DEV_OUT" dev down
```

Retain the working run's GPU flags on `dev up` as well, for example
`--opgpu-no-draw --opgpu-module "$OPGPU_MODULE" --opgpu-backend "$OPGPU_BACKEND"`.
Use the same `--opgpu-window` / `--opgpu-draws` flags when needed by that
backend. All existing `run` options are inherited; memory, CPU, image and
baseline selection keep their existing meanings.

The selected host QEMU must provide `virtio-9p-pci` and its local fsdev
backend (macOS builds can omit virtfs). The guest image must contain the
matching stock `virtio_p9fs.ko` and dependencies; the script loads it before
starting Sony code. An unavailable transport is an error, with no copy
fallback. File permissions come from the host export; verify that guest
execution and reads are allowed by the dump's existing permissions. Do not
change the dump to repair a permission or transport failure.

`--share-app` seeds only an **empty mountpoint** on the disposable system_ex
provider before mini boots, refusing an already existing system_ex ID.
No Celeste bytes are written to any image. On deploy, an existing
`/user/app/CUSA11302/eboot.bin` takes precedence over this empty mountpoint;
two populated locations are refused. Otherwise the shared tree covers
`/system_ex/app/CUSA11302`. As in `run`, the home baseline excludes
system_ex and must retain the title's original registration. An empty
mountpoint does not register a title: if CUSA11302 is not yet registered,
LNC may reject launch after the share is mounted. The supervisor must run
the original recovery/update registration flow with that tree available
before accepting the T6 launch; this command does not fabricate registration.

Exports are live, read-only guest views. Keep the source directory itself
at the same path/inode throughout the session. For kit iteration, build
into a separate output and publish the changed files at the declared path;
avoid overwriting files while a title is using them. Each deploy stops the
old instance and unmounts/remounts 9p before launch to discard old guest
vnodes. There is no snapshot guarantee while host files are being changed.
Celeste's dump remains immutable.

## Sharing, control and relaunch evidence

The transport uses stock mechanisms (ADR-010):

- Existing COM2 is a QEMU Unix socket chardev with a `results.log` logfile.
  A stock prison0 `sh` reads it. Commands have unique completion markers;
  no service runs inside the Sony jail. Socket/state access is private to
  the host user.
- Each declared tree gets QEMU `-fsdev local,...,security_model=none,readonly=on`
  and `-device virtio-9p-pci,...,mount_tag=dev<TITLE_ID>`. This exposes only
  the selected root. `none` avoids mapped metadata in the source tree;
  QEMU's read-only flag rejects guest writes. See the
  [official QEMU fsdev options](https://www.qemu.org/docs/master/system/qemu-manpage.html).
- Prison0 uses `mount -t p9fs -o ro dev<TITLE_ID> <installed-title-path>`.
  The matching driver and mount syntax are documented in
  [FreeBSD p9fs(4)](https://man.freebsd.org/cgi/man.cgi?query=p9fs&sektion=4&manpath=FreeBSD+15.1-STABLE).
  Original LNC subsequently makes its normal nullfs sandbox `/app0` view
  from that installed path. `kernel/sys/compat/sce/sce_mount.c` already
  admits that source-directory/nullfs contract and logs the source and
  destination on success; no new kernel filesystem or launcher is added.
- Stop completion precedes unmount and mount; a failed stop leaves the
  running tree alone. Unmount/mount failure prevents launch. The new mount
  remains available if launch fails, allowing original recovery/registration
  work and a later deploy retry.
- The detached Python worker retains Console pipes, drains UART output,
  owns the image lock/GPU backend and performs teardown. Deploy/down use
  host `flock`; PID/start identities detect stale state. `state.json` is
  lifecycle evidence, not a command queue. Each `dev/deploy-*/` stores only
  `source.json` and `result.txt`, including failure diagnostics.

The stop/launch requester is still `/lnc_kick/eboot.bin`, running under the
existing ASSUMED development identity. Stop looks up the **requested title**
with `sceLncUtilGetAppId`, calls `sceLncUtilForceKillApp` on that app ID, and checks
the title lookup again before reporting `LNCKICK dev stop complete`. The launch action
uses the existing `sceLncUtilLaunchApp` path. All errors/timeouts prevent the
next phase; the helper's absence sentinel is exactly signed `-1`.

Stop uses the original forced kill because ordinary kill can reject the
app/process state with `0x80aa0003`. Legion dev3 established that the forced
API also rejects a **steadily running** title, not just a starting one; earlier
successful redeploys followed natural exit. READ traced the forced path to
`sceKernelTerminateProcess` (syscall 652), still `nosys` in this branch, and a
subsequent check that all process records became invalid. No working
client-only suspend/close/kill sequence was established. The requester now
logs `sceLncUtilGetAppStatus` and its three raw words for diagnosis; they are
not a target PID list or signal authorization. Its existing identity passes
the caller check; no broader identity is assigned.

**Dev-tool shortcut:** after exactly five forced state-error attempts and
requester exit 6, the dev guest may SIGKILL the title from **prison0**. A native
`ps` snapshot supplies only `eboot.bin` candidates in the exact Sony jail.
The new requester `probe` action matches the requested title's current LNC
app ID against those candidates' existing 72-byte `sceKernelGetAppInfo`
records. Exactly one matching PID and an unchanged app ID are required;
prison0 then rechecks PID/jail/start-time/command identity before signalling.
The log explicitly says `DEV-TOOL SHORTCUT: prison0 SIGKILL title=... app_id=... pid=...`.
This is test infrastructure, with the usual small ps/check/kill race, and
bypasses graceful client termination. It adds no personality behavior.

After that signal, the new `absent` action polls original GetAppId for up to
30 seconds. **Only -1 allows remount and relaunch:** a dead native PID or
successful SIGKILL alone is insufficient. SysCore/ShellCore must observe the
exit and release the title. If the probe finds the title already absent,
absence verification is still required and no signal is sent. Timeout,
resolver/permission errors, ambiguous/changing identity, another kill error,
or failed absence verification leaves the mount unchanged. No process-name
kill, whole-jail kill, direct target exec or fabricated success is used.

All forced attempts share one 60-second step timer/watchdog; each fallback
step is bounded too, and all remain inside the overall deploy budget. The
complete userspace READ chain, shortcut limits, timer behavior and VM checks
are in [the dev stop research note](../../docs/research/t4-dev-stop.md).
Rebuild the requester and start a fresh dev session; up rejects an older
helper without the PID probe and absence-verification actions.
Every guest step has a 60-second deadline, bounded cleanup and a separate
watchdog. FreeBSD timeout uses `--foreground` to watch the direct command
without adopting or signaling service descendants. The outer guest budget
is 180 seconds plus kill grace; host connect/send/receive share one
240-second budget. The byte-paced control wire contains quote-free base64,
parsed by a child shell, and starts with a shell reset that also completes a
truncated prior word/pipeline. Ctrl-C, timeout or disconnect during send cannot
leave the persistent prison0 shell inside an open quote. Failures retain
diagnostics and release the host lock.

READ evidence is from original decrypted **PS4 11.00 userspace only**, under
`$OP_PS4_FW` (default `~/src/orbkit-dev/obj/ps4fw-11.00/11.00`). Offsets below
are module virtual offsets. No retail kernel was read and no Sony bytes or
disassembly are stored here:

| Source | Derived contract |
| --- | --- |
| `system/common/lib/libSceSystemService.sprx` +0x5ac0, +0x8a20..+0x8b2e, +0xce40..+0xceb3 | `int32_t sceLncUtilGetAppId(const char *title)`; validates a nine-character string; synchronous IPC method 0x3001c returns an i32. Initialization/IPC errors remain negative. |
| `system/vsh/SceShellCore.elf` +0x32e7f0..+0x32e853, +0x305e40..+0x306048 | Service title lookup forwards to the app lookup; the failed/no-match lookup path returns signed -1, while success reads the app object's ID. |
| `libSceSystemService.sprx` +0x58d0..+0x58dd, +0x5da0..+0x5db0, +0x6c80..+0x6e27 | `int32_t sceLncUtilKillApp(int32_t appId)` supplies force=false; `sceLncUtilForceKillApp(int32_t appId)` supplies force=true to the same synchronous IPC implementation. Force still requires working process termination; see the dev-tool shortcut above. |
| `tests/orbis/syscore_guest.sh` optional requester; [s28-launch](../../docs/research/s28-launch.md#read-api-and-parameters) | Existing `/lnc_kick` staging, Sysmodule dependency loading, 24-byte launch parameters and original LNC launch contract. |
| `tools/build/retail-storage-guest.sh` title install | `/app/<TITLE_ID>` on the system_ex provider becomes the original jail's `/system_ex/app/<TITLE_ID>`; directory registration remains owned by the original Shell. |

## Host checks and supervisor VM verification

Run only the affected host modules (no VM and no `tools/check.sh`):

```bash
PYTHONPATH=tests/orbis python3 -B -m unittest -q \
  test_pad_script test_syscore_dev test_syscore_storage test_syscore_launch test_syscore_explore
python3 -B tests/titles/lnc_kick/test_runtime.py
sh -n tests/orbis/syscore_guest.sh
sh -n tests/orbis/syscore_dev_guest.sh
sh -n tools/build/retail-storage-guest.sh
sh -n tools/qemu/run.sh
```

These use authored files, command doubles and mocked QEMU/serial objects.
The retail-share test guards file opens so only param.sfo can be read;
it checks that deploy never calls the ISO builder or title copier.

The supervisor must verify with one VM at a time:

1. On both Mac TCG and Legion KVM, run up with the same state-login command.
   Inspect `pad-script.txt` gate order/terminal lines and visible UI; require
   original UserService login/device binding and home focus before readiness.
   Exercise a missing marker/input failure: bounded failure, neutral pad,
   no readiness. Also smoke-test the unchanged fixed-time script option.
   Up restores home-menu3, completes login, reports readiness once, uses
   8 GiB by default and stays up beyond `--wait`. Another dev worker/check is
   excluded by the dev lock; ordinary run keeps its existing lock behavior. Optional `--module` retains `run`'s sequential
   preparation boot before the single persistent Sony boot.
2. Confirm the selected QEMU supports the local virtfs backend and the
   matching guest p9fs modules load. On an **authored disposable tree**,
   prove guest writes fail. For Celeste, inspect mount flags/names/sizes
   only; never write a probe file into its tree. No deploy payload copy
   or 1.8 GB ISO/image growth should occur.
3. Verify CUSA11302's original registration. Deploy and inspect
   `dev/deploy-*/result.txt` for stop, p9fs installation and launch. Console
   must show the original LNC nullfs source as `/system_ex/app/CUSA11302`
   (or `/user/app/CUSA11302`) and destination `.../app0`. Verify full mixed
   case Content, root DLL/PRX and sce_module filenames/sizes through app0.
   This host-only change does not establish Celeste runtime compatibility.
4. Rebuild lnc_kick and start a fresh session. Repeat at least five kit-title
   redeploys during steady `loop:` heartbeats, well before the 90-second
   natural exit. For a state refusal, require the labelled prison0 shortcut,
   correct target app ID/PID (never ShellUI), original GetAppId -1 before any
   unmount, old process/sandbox disappearance, and a new PID/app ID/heartbeat
   after original LNC relaunch. Natural exit does not count as live-stop
   acceptance. Inject ambiguous/changed PID identity, surviving LNC entry,
   missing markers and unrelated API errors: mounts must stay unchanged.
   Confirm Sony services and COM2 remain usable. Retry after
   natural exit (-1 lookup), and verify local PRX/SaveData access. A failed
   stop, busy unmount, bad mount or launch must report an error.
5. Logs stream new console/klog lines. Detaching/reconnecting leaves the
   VM running. Down finishes Sony teardown, powers off, waits for QEMU and
   backend exit, retires state and releases the lock. Review `status.txt`
   and per-deploy results; source image/baseline and Celeste stay unchanged.
6. Reload a newly built orbis.ko. Require clean old QEMU/backend exit and lock
   release before preparation/boot, the new module actually loaded, remembered
   image/baseline/pad/GPU/audio/CPU/memory options, retained old logs, a fresh
   ready session and plausible elapsed time. An invalid module path or failed
   shutdown must not start another VM; deploy must work after a successful reload.
   Compare the printed shutdown/startup split with a fresh up: shutdown
   should be short, with no final stack/core/database capture delay.
