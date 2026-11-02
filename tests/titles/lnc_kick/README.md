# Development launch requester

Console packages are built with the kit outside this repository (ADR-016).

Bead `op-hdt.26`, ADR-014 amendment of 2026-10-31. This tiny C-only kit
program calls the original `sceLncUtilLaunchApp` once and exits. LNC,
ShellCore and SysCore still launch the target. It does not establish T3's
home-tile/pad acceptance step. The 11.00 READ sources, parameter layout and
ASSUMED development identity contract are recorded in
[Development launch requester](../../../docs/research/s28-launch.md#development-launch-requester).

Build in bash, outside the repository, as for `menu_title`:

```bash
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="${OO_PS4_TOOLCHAIN:-$HOME/.local/opt/openorbis}"
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"
cmake -S tests/titles/lnc_kick -B /private/tmp/s28-lnc-kick/build \
  -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
  -DORBIS_COMPAT_DIR="$ORBIS_COMPAT_DIR" -DPS4_BUILD_PKG=OFF
cmake --build /private/tmp/s28-lnc-kick/build -j4
python3 -B tests/titles/lnc_kick/test_runtime.py
```

Outputs: `lnc_kick`, `lnc_kick.oelf` and fake SELF `eboot.bin`. No package,
SFO, local PRX, kit runtime or compatibility archive is needed. The build
verifies its exact imports: libkernel, Sysmodule and UserService. It calls
original `sceSysmoduleLoadModuleInternal(0x80000010)` so Ipmi and RegMgr
start before SystemService, obtains the handle with
`sceSysmoduleGetModuleHandleInternal`, and resolves the original
`sceLncUtilLaunchApp` by name. It also explicitly loads UserService
(`0x80000011`) before calling its API. Direct `sceKernelLoadStartModule`
of SystemService skips these prerequisites and caused kick1's OPLT trap.
Do not substitute the SDK's differently
aligned `LncAppParam` declaration.

Add to an existing `syscore_explore.py ... run` command (with a fresh label):

```bash
--title-app /private/tmp/menu-title/pkg-stage \
--launch-title TMPS10070 --launch-at 180 \
--lnc-kick /private/tmp/s28-lnc-kick/build/eboot.bin \
--module /private/tmp/s28-lnc-kick/module/orbis.ko
```

`OP_LNC_KICK` can supply the helper path instead of `--lnc-kick`. The last
argument is the module containing the new development authinfo profile;
use its equivalent path when building elsewhere. No VM is started by the
build or host tests above. Keep the existing image, provider, baseline,
CPU, graphics and pad options appropriate to that VM.

Both launch options are opt-in and require mini boot. `--launch-at` is an
absolute guest monotonic uptime, in whole seconds (0..86400), independent
of the main `--wait` observation window. If activation is already late,
the worker requests immediately and records the sampled clock. Choose a
window long enough to include the request and its completion. A guest
check requires an eboot under `/system_ex/app/<TITLE_ID>` or
`/user/app/<TITLE_ID>` at activation. `--title-app` supplies the former;
registration still belongs to the original DbRecovery/AppDb flow.

The runner snapshots the helper onto its private ISO, installs it as
`/lnc_kick/eboot.bin`, and writes `/lnc_kick/title_id` beside it. That file
contains exactly nine uppercase TITLE_ID characters/digits, optionally
followed by one newline. The executable does not depend on argv. When the
file is absent only, `-DLNC_TITLE_ID=TMPS10070` is the build-time default.
Unreadable, malformed, oversized or truncated config fails before launch.

The helper logs every step with `sceKernelDebugOutText` prefix `LNCKICK`
and mirrors those lines to stdout. `runs/<label>/lnc_kick.txt` retains the
clock, helper output, process exit code and worker completion/cancellation.
`lnc-kick-plan.json` records source SHA-256, title and deadline;
`lnc-kick-status.json` records exit status (null if no completed call) and
worker completion. The guest bounds the helper at 60 seconds with a
2-second kill grace, cancels/reaps it when the observation ends, and caps
each worker output file at 4 MiB. Timeout, interruption, missing target,
nonzero helper exit or missing completion makes the run fail.

Helper exit codes: 0 for a nonnegative launch result (an app ID), 2 for
config failure, 3 for module/resolver failure, 4 for UserService/no-user
failure, 5 for a negative launch API result. The raw 32-bit API result is
logged in hexadecimal before exit; the process exit code does not truncate
it. No launch retry is made. The original call can still fail on firmware
state, title registration or missing launcher contracts; a successful build
or mocked test is not a successful firmware launch.

The optional `stop\n` action in `/lnc_kick/action` looks up the configured
title, invokes original `sceLncUtilForceKillApp(appid)` from the existing
system requester context, and verifies that lookup now returns signed -1.
Exit 6 means stop/resolver/absence-verification failure. Ordinary KillApp
can return `0x80aa0003` for app/process state; the forced export carries the
firmware's own force flag through ShellCore to SysCore. The READ evidence
and caller checks are in [the dev stop note](../../../docs/research/t4-dev-stop.md).
The supervisor observed that state error from ForceKillApp even during a
steady 90-second loop (Legion dev3). Stop permits five total forced calls, waiting one second
after each state error except the last, and looking up the title again before
retrying. Only `0x80aa0003` is retried; other errors fail immediately. A
disappeared title still requires a final -1 verification. Exhaustion logs
`dev stop state retries exhausted` and exits 6. The original 60-second guest
step timer covers every call and delay together; a blocked API cannot extend it.
Force still reaches original `sceKernelTerminateProcess` (652), currently
missing in the personality, and SysCore can reject surviving process records.
No working client-only suspend/close alternative was established. Before
stopping a live title the requester logs original `sceLncUtilGetAppStatus`
and its three raw words; these diagnostics grant no signal permission.

The dev guest now has a labelled **dev-tool shortcut**, described in the
[research note](../../../docs/research/t4-dev-stop.md). It can use native
prison0 SIGKILL after this exact forced state-error exhaustion. This requester
never sends that signal. Its new `probe\n` action reads `/lnc_kick/pids`, a
newline-separated positive PID list from a native Sony-jail ps snapshot,
and matches exactly one candidate's `sceKernelGetAppInfo` app ID against the
requested title's current GetAppId. That existing read API is an additional
verified libkernel import. No match, ambiguity, malformed input, an app-ID
change or a read failure exits 6. Signed -1 reports `dev probe absent`.

The new `absent\n` action polls GetAppId with up to 30 one-second waits and
reports `dev wait-absent complete` only for -1; errors, a changing live ID or
deadline exit 6. The dev guest requires this observation after any native
signal, before remounting or original LNC relaunch. A dead PID alone is not
completion. Rebuild the helper and restart dev up to replace both helper and
guest script on the private ISO; up rejects helpers lacking these actions.
