# S32 M8a: S24 SysCore harness on arm64 HVF

2026-11-09, op-xe1.26.11. Host implementation only; no kernel, runtime or image
build and no VM execution were performed for this change. Guest DTrace compilation
and actual translated service progress remain serial-queue validation work.

`syscore_explore.py image/run --arch arm64` reuses A1's source snapshot and the
factored `tools/s32/arm64-build.sh` recipe: kernel, world if its bootstrap is absent,
arm64 runtime, then the existing arm64 image builder. The runtime is installed at
`/root/orbis/orbis-xlate`. The amd64 image/run defaults remain unchanged, including
the current CLI default of mini. Arm64 defaults to direct SysCore; mini is explicit.
S24's r9/r14 removed the historical kernel/library workarounds; later S27 runs use
the implemented contracts. This rung therefore defaults to no workarounds.

The existing aarch64 runner supplies `virt`, HVF, host CPU, EFI, snapshot root disk,
and PL011 on stdio. The configuration ISO and retail providers use the existing
serial-selected virtio disks. Results use `/dev/ttyV0.1`. Sony console and deci
retain their separate jail-owned nmdm pairs from `orbis-console.sh`; their drain
logs reach the host in the existing result sections. They require no host UARTs
or additional QEMU serial devices. Retail storage preparation remains shared with
the amd64 mini path; direct retains its existing jail layout and identity setup.

Before any Sony prelaunch, arm64 sets the translator, guest signals, start flags
and translation of every exec, and clears inherited selection filters. The shared
observer uses guest syscall arguments from `td_sa.args`, drops native x86 register
and user-stack observations, and adds XI refusal/report codes. Native sampled PCs
are explicitly labeled as host PCs. Required XI/syscall/process probes are checked
and the composed script is compiled in the guest before Sony startup.

The initial M8a rung refused GPU host/vhost and captures. The first GPU rung
below enables an opt-in subset. Audio, native instruction probes, debugger
snapshots, module replacement boots and persistent dev sessions
retain named refusals or skips. Core dumps and x86 core reading are disabled for this rung.
The scripted pad producer is enabled by the later rung below.
Skipped built-in diagnostics appear in `setup.txt`, `stacks.txt`, `cores.txt` and
`skips.txt`; absence of these diagnostics does not claim hardware or UI acceptance.

Example serial job, assuming a warm arm64 world and the usual queue environment:

```sh
set -eu
umask 077
export A1_ACCEL=hvf
out=/private/tmp/s32-m8a-direct-r1
python3 tests/orbis/syscore_explore.py --out "$out" image --arch arm64
python3 tests/orbis/syscore_explore.py --out "$out" run --arch arm64 \
    --label direct-r1 --wait 180
```

The VM leg has a 14-minute wall deadline, including boot, observation/export and
shutdown; failed runs are stopped through the existing console cleanup. The image
build is separate from that deadline. Cold world builds can take longer. Add
`--launch mini` for the supervisor comparison. `A1_ACCEL` must select HVF.

The focused host suite passes 157 tests. Tests exercise command construction with an argument-recording QEMU double,
both launch modes with mocked consoles, the guest translation branch and failure
stop, observer composition, image staging and cold/warm build commands. All test
temporary directories are created beneath a unique worktree-local `TMPDIR` and
removed afterwards. Broader audio/dev suites encounter five existing tests that
require output outside the repository. All five reproduce on the original
`dce086a6` harness with the required temporary layout. Production path restrictions
were retained.

Beads read/claim attempts failed because the shared database lock is outside the
writable worktree (`openat LOCK: operation not permitted`). No bead was closed.

## First arm64 GPU rung (2026-11-10)

Implemented on `spike/s32-a2-m3tfix` from arm64 integration `58bf3153`, following
the read-only GPU study in Codex session `01a1c2d8-64c1-7893-9f0e-70d34dfb4b84`.
This is host-validated preparation for a serial job; no kernel/runtime/image build
or VM was run for this change. It does not establish rendered-frame acceptance.

Type-3 direct memory keeps its Sony allocation type, per-type objects and query
metadata. Only its arm64 host backing changes to write-back RAM. The arm64
write-combining attribute is device-like memory, unsuitable for ordinary
translator RAM accesses; amd64 retains its existing write-combining selection.
No x86jit or `graphics/` host runtime changes are needed for this rung.

`--opgpu-draws` and `--opgpu-no-draw` opt into the existing Mac opgpu vhost backend,
arm64 module and optional frame files. GPU mode defaults to `MEM=32G` on arm64;
an explicit `MEM` still wins. ShellUI currently reaches about 18 GiB RSS from
x86jit code memory (op-xe1.26.28, fix pending), so use 32G for the job below.
The effective QEMU `-m` value also sizes `memory-backend-file`; bare integers have
QEMU's MiB meaning. The 32 GiB `runs/<label>/opgpu-ram` file lives on the private
volume beside the other run artifacts, is created with sparse truncation and
`prealloc=off`, and is unlinked on normal exit and handled startup/run failures.
The backend and QEMU are reaped before cleanup. Forced host termination may leave
the private run directory for manual cleanup.

The shared build recipe stages the exact arm64 kernel-build `opgpu.ko` at
`<out>/opgpu.ko`. After image installation, `arm64_image` refreshes that file from
`image/stage/boot/kernel/opgpu.ko`, so the run selection matches the installed
image even if installation strips the module. This path is the arm64 GPU default;
`--opgpu-module` can select it explicitly. An already loaded image module is
accepted only when its installed bytes match the selected module. A mismatch or
load failure stops before Sony startup. The shared PING gate remains mandatory.
Arm64 additionally selects interrupt wait mode with a 2-second control timeout,
checks eight PINGs, checks one 1 MiB RAM checksum, and requires an increased
interrupt counter and a live device before any prelaunch.

The arm64 GPU DTrace fragment records PID/TID, wire context and submit identity,
ioctl return values, submission/flip metadata, phases and transport completion
results. A successful SUBMIT/FLIP transport return follows its matched completion;
a nonzero result is failure evidence. It uses kernel metadata and no native x86
registers, stack unwinds, IB addresses/headers, GPU byte dumps or IPC payload
captures. Existing shared stdout/process/syscall diagnostics remain. Required
metadata probes are checked individually and the script is compiled before Sony
startup. Native instruction and SMAP pad/IPMI observers are not staged. Runtime IB capture is disabled
on arm64. Byte-capture switches and window presentation retain named refusals;
use `--opgpu-frames`. GPU-disabled runs report a GPU skip; enabled runs report
only the unsupported GPU byte observers, alongside the other arm64 skips.
`opgpu-launch.json` records guest architecture, resolved QEMU executable, backend
arguments, module hash, effective memory, CPU count and forwarded QEMU arguments.

Exact serial job command, using the existing firmware environment and prebuilt
Mac GPU backend/QEMU with vhost-user support (run from this worktree):

```sh
set -eu
umask 077
export A1_ACCEL=hvf
export MEM=32G
export QEMU="$HOME/src/orbkit-dev/qemu-aarch64/bin/qemu-system-aarch64"
out=/Volumes/Dane/orbkit-dev/private/s32/m8a-gpu-r1
backend="$PWD/graphics/runtime/target/release/opgpu"
python3 tests/orbis/syscore_explore.py --out "$out" image --arch arm64
python3 tests/orbis/syscore_explore.py --out "$out" run --arch arm64 \
    --label draws-r1 --launch direct --wait 180 --opgpu-draws \
    --opgpu-module "$out/opgpu.ko" --opgpu-backend "$backend" \
    --opgpu-frames "$out/frames/draws-r1" --opgpu-frame-interval-ms 1000
```

The image leg removes `MEM` from build environments (bmake interprets it as a
target); the run retains 32G. Use a fresh output/label for each serial job. The
existing 14-minute arm64 VM deadline still includes observation, export and
shutdown. Frame files and all guest/runtime evidence remain private. Substitute
`--opgpu-no-draw` for the transport/scanout comparison. Do not infer GPU success
from an empty frames directory or from missing observer records.

Validation for this rung: 147 host tests passed across `test_syscore_arm64`,
`test_s24_nodraw`, `test_syscore_trace`, `test_gpu_ipc_trace`,
`test_syscore_explore`, `test_dmem`, `test_syscore_launch`,
`test_syscore_storage`, `test_syscore_observer` and `test_syscore_locks`.
The dmem tests execute authored host VM doubles against production C, including
both cache-attribute branches and unchanged type/query metadata. Launch tests use
command/console doubles and an argument-recording executable, including actual FD
inheritance through `run.sh`; none starts QEMU. Test temporary files were under a
unique worktree-local `TMPDIR`, removed afterwards. Shell syntax and
`git diff --check` also pass. Guest CTF compilation, transport and rendered-frame
validation remain for the documented serial job. Beads access is still blocked
by the shared database lock permissions; no issue was closed.

## Scripted pad producer on arm64 (2026-11-10)

Implemented from arm64 integration `76148959` on `spike/s32-a2-m3tfix`.
The milestone context supplied for this task is that the original ShellUI renders
the USB/PS controller prompt under HVF with `MEM=32G`, mini launch, draws and
`--xlate-start-flags 0x160000`. ShellUI composes about 40 seconds after scanout
starts. That is not the script clock: pad deadlines remain absolute offsets from
the main Sony launch, sampled just before `jexec`, as on amd64.

The private arm64 recipe explicitly adds `s24_pad_test` to `LOCAL_MODULES` for
both buildkernel and installkernel. Its new module Makefile compiles the existing
`tests/orbis/kmod/s24_pad_test.c` with FreeBSD's arm64 kernel module rules and
the matching kernel toolchain. Production module defaults are unchanged. The
recipe stages the exact arm64 object at `<out>/s24_pad_test.ko`, alongside
`opgpu.ko`; `arm64_image` refreshes both from `image/stage/boot/kernel` after
installation. The producer is loaded only when requested, after the Sony jail
exists. Its initial binding must equal that exact jail ID; the existing module
pins the prison and does not follow jail-name reuse.

Source inspection confirms `sce_hid.c` is included unconditionally in
`kernel/sys/modules/orbis/Makefile`, and `sce_hid_pad_set` is a global function
without an architecture guard. Inspection of FreeBSD's
`sys/cddl/dev/fbt/aarch64/fbt_isa.c:fbt_invop` confirms entry arguments map to
`arg0/arg1/arg2` and the return value maps to `arg1`, matching the shared producer
fragment. No translated user register or SMAP dependency is involved. This is
source evidence, not an installed-module probe measurement: before Sony launch,
the guest requires both `fbt:orbis:sce_hid_pad_set:entry` and `:return` separately,
checks for numeric listing rows, then compiles the final arm64 trace including
the producer fragment. Missing probes or a compile failure stop the job.
The amd64 SMAP copy observers remain skipped, with their named reason in setup.

`--pad-script` and `--pad-module` are now accepted by the arm64 host and guest.
`--pad-login` is also available on bounded `run`; its terminal-gated budget is
`--wait`, recorded as `PAD_LOGIN_BUDGET`. Persistent `dev` sessions and native
instruction probes retain their arm64 refusals. The known S28 fixed plan remains
the starting point for this translated experiment; terminal-gated login has not
been established as equivalent on arm64.

`--pad-script-scale` defaults to 1 on both hosts. It multiplies every absolute
launch offset, including press/release pulse widths, and rounds to the nearest
millisecond (half up). It does not move the origin to first scanout or ShellUI
composition. `--pad-script-max-seconds` defaults to 600, preserving the existing
amd64 bound; longer plans require an explicit limit of at most 86400 seconds.
The final scaled offset must be strictly less than `--wait`. Both options apply
only to authored timed scripts. `pad-script-plan.json` and the generated shell
contain the effective scaled deadlines, and `pad-script.txt` reports scheduled
and actual milliseconds against the launch origin.

Suggested first arm64 plan: the amd64 `s28-svc-r4/runs/svc4` authored sequence,
stretched by 2. Attach moves from 60 to 120 seconds, PS pulses from 130/132 and
170/172 to 260/264 and 340/344, and the final release from 821 to 1642 seconds.
This is a suggested timing experiment, not a claim of reaching the home screen.
The 1700-second script budget and 1800-second observation leave room after the
last release. The existing arm64 wall deadline grows to `max(840, --wait + 480)`
seconds; it includes boot, observation, export and shutdown.

Exact serial job command, for later authorized execution from this worktree
with the existing firmware environment and prebuilt Mac GPU backend/QEMU:

```sh
set -eu
umask 077
export A1_ACCEL=hvf
export MEM=32G
export QEMU="$HOME/src/orbkit-dev/qemu-aarch64/bin/qemu-system-aarch64"
out=/Volumes/Dane/orbkit-dev/private/s32/m8a-pad-r1
backend="$PWD/graphics/runtime/target/release/opgpu"
pad_plan='60:attach,130:press:ps,132:release:ps,170:press:ps,172:release:ps,'\
'210:press:cross,211:release:cross,240:press:cross,241:release:cross,270:press:cross,271:release:cross,'\
'320:press:left,321:release:left,325:press:cross,326:release:cross,'\
'380:press:left,381:release:left,385:press:cross,386:release:cross,'\
'440:press:left,441:release:left,445:press:cross,446:release:cross,'\
'720:press:down,721:release:down,760:press:cross,761:release:cross,820:press:cross,821:release:cross'
python3 tests/orbis/syscore_explore.py --out "$out" image --arch arm64
python3 tests/orbis/syscore_explore.py --out "$out" run --arch arm64 \
    --label mini-pad-r1 --launch mini --wait 1800 \
    --xlate-start-flags 0x160000 --opgpu-draws \
    --opgpu-module "$out/opgpu.ko" --opgpu-backend "$backend" \
    --opgpu-frames "$out/frames/mini-pad-r1" --opgpu-frame-interval-ms 1000 \
    --pad-module "$out/s24_pad_test.ko" --pad-script "$pad_plan" \
    --pad-script-scale 2 --pad-script-max-seconds 1700
```

Use a fresh output directory/label. All build, image, frame, guest and runtime
artifacts stay private. For acceptance, retain setup's binding/probe/compile
results, `pad-script-plan.json`, `pad-script.txt`, `trace.txt`,
`pad-ipmi-summary.json`, `terminal.txt`, frame files and `opgpu-backend.log`.
Require successful producer returns correlated to the applied states and visible
UI progress; a completed script alone does not establish login or a home screen.
No kernel/runtime/image builds, VMs or retail kernel inspection were performed
for this implementation. Guest CTF compilation and actual producer/UI behavior
remain validation work for the documented job.

Host validation: 114 selected Python tests passed across `test_pad_script`,
`test_syscore_arm64`, `test_syscore_trace`, `test_syscore_explore`,
`test_s24_nodraw`, `test_syscore_launch`, `test_syscore_observer` and
`test_syscore_locks`. The unrelated existing arm64 dmem test that compiles a C
shared library was excluded to honor the no-build constraint. Tests execute
command doubles and authored shell only. They cover cold/warm arm64 module
staging, installed-module refresh, CLI budgets and scaling, timed/login ISO
staging, exact jail binding, each missing producer probe, and failure of final
trace compilation before Sony launch. Temporary files use a unique worktree-local
`TMPDIR`, removed after each run. Shell syntax, the documented 29-step plan and
`git diff --check` also pass. Beads read/claim remains blocked by the shared Dolt
database lock permissions; no issue was closed and no commit or push was made.
