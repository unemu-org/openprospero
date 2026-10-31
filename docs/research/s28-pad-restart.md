# S28: ShellUI restart and final pad removal

2026-10-31 · `op-hdt.27` · branch `s28/title`.

The supplied title9 run does **not** prove that a ShellUI restart loses the
jail's virtual pad. Its first ShellUI is killed by our final stack diagnostic;
its replacement registers, binds and reads successfully. The later device
removal is consistent with the harness's intentional producer unload after
observation. There are no scripted presses after the restart in this run.
The repair removes live ptrace core capture from that diagnostic. No HID/Mbus
kernel policy change is justified by this evidence.

## Evidence and clock boundaries

Sources, read only:

- `/Volumes/Dane/orbkit-dev/private/s28-title-r9/runs/title9/`
- `/Volumes/Dane/orbkit-dev/private/s28-title-r8/runs/title8/`

Line references below are to those original files, not copied excerpts. No
retail kernel was read or analysed. The HID/Mbus contracts remain those in
[s27-hid-state.md](s27-hid-state.md), [s27-mbus.md](s27-mbus.md) and their
subsequent READ transport implementations. Existing shared-client IPMI policy
is described in [s28-ipmi-concurrent.md](s28-ipmi-concurrent.md).

**MEASURED:** title9 `results.log:340` finishes the configured 1400-second
wait with the launched program alive. Final stack collection begins at
`results.log:3948`, after that observation window. `trace.txt:1` supplies
the trace clock origin, guest uptime 42520 ms. Ordinary timestamped trace
rows are milliseconds since that origin. Terminal lines have no common
per-line timestamp and must be correlated by process identity and events.

### Why the first ShellUI ended

| Source in title9 | Observation |
|---|---|
| `terminal.txt:1287,1314` | Launch NPXS20001, PID `0xabd` = 2749. |
| `terminal.txt:1728–1734` | Registration `0x10001`, connected count one. |
| `terminal.txt:1826` | Early launch-service freeze warning says it is sending SIGQUIT. This is far earlier than the eventual exit; the same PID continues through login and the final snapshot. |
| `results.log:4328,4466–4467` | Final stack capture of PID 2749 fails with file-size-limit exhaustion; `gcore-rc=153` = 128 + SIGXFSZ (25). |
| `trace.txt:5225097,5225113` | PID 54675 executes `gcore`, then sends SIGSTOP (17) to ShellUI 2749 at trace time 1457876 ms. |
| `trace.txt:5266985,5267000–5267002` | At 1469016 ms gcore receives SIGXFSZ; at 1469017 ms its exit sends SIGKILL (9) to ShellUI and gcore exits by signal. |
| `trace.txt:5267422–5267423` | ShellUI exits by signal at 1469135 ms and notifies SysCore. |
| `terminal.txt:9203,9209,9228–9249` | Mbus session death, NOTE_EXIT, app deletion, then ShellCore restarts ShellUI. |

**READ:** the exact run's `iso/stacks.sh:18` invokes gcore inside
`ulimit -f 524288` and `timeout -k 2 20`. The pinned **FreeBSD** source
`usr.bin/gcore/gcore.c` attaches with PT_ATTACH, requests PT_COREDUMP and
detaches only on the normal return path. FreeBSD `sys/kern/kern_exit.c`
defaults `kern.kill_on_debugger_exit` to one and sends SIGKILL to a traced
child when its debugger exits. The trace directly exhibits that chain.
This is our diagnostic killing a live service through ordinary FreeBSD
ptrace semantics. It is not evidence of an intrinsic ShellUI crash, a
late launch-service watchdog kill, or a HID teardown crash. Disabling the
global debugger-exit policy would change unrelated native process semantics
and is unnecessary.

**MEASURED control:** title8 repeats the same late diagnostic failure:
`stacks.txt:442–443` reports the size limit and status 153;
`trace.txt:5335820–5335821` records gcore 54684's SIGXFSZ and SIGKILL to
ShellUI 2611; `trace.txt:5337195` records ShellUI's exit. Its working user
binding is visible at `terminal.txt:5267–5273`. Its restart at
`terminal.txt:9513` is likewise a final-diagnostic event.

### Why the replacement count falls from one to zero

| Source in title9 | Observation |
|---|---|
| `trace.txt:5267436–5267438` | SysCore issues `0x80084806` (DISCONNECT_PORT) just after old ShellUI exit; result zero. This is shared route cleanup, not pad presence removal. |
| `trace.txt:5280949–5280960` | New ShellUI PID 54686 registers with `0x800c4802`, receives handle `0x10002`; SysCore CONNECT_PORT `0x80084805`, CONNECT_HANDLE `0x800c480a`, SET_HANDLE_STATE `0x800c480d` all succeed at 1477958–1477960 ms. |
| `terminal.txt:9312–9319` | New scanner TID `0x18b06` opens device `0x2`; count one, owner `0x1209c6c6`, model DUALSHOCK4. This is already a user-owned device. |
| `trace.txt:5300881,5300916` | Uncapped per-device aggregates show new InputCtrl's `0x8030482e`: one successful result-one read and 53 successful result-zero reads. Per-operation tracing was already capped; the aggregates are not timestamped individual reads. |
| `trace.txt:5289745` | Harness sends SIGTERM to the main DTrace observer at 1485922 ms. |
| `terminal.txt:9442,9444,9450–9452` | Removal of USB parent `0x1000000000001` and logical device `0x2`, then Mbus event **2 REMOVED**, successful pad close, count zero. It is not an OWNERCHG event. |

**READ / INFERENCE:** the exact run's `iso/guest.sh:821–839` takes stacks,
stops/waits for DTrace, exports the finished pad script, then calls
`pad_cleanup`. Its `pad_cleanup` unloads `s24_pad_test` at line 276. The
test module's MOD_UNLOAD calls `sce_hid_pad_set(pad_prison, false, 0)`
(`tests/orbis/kmod/s24_pad_test.c:70–76`). The kernel Mbus subscriber then
queues the USB/logical removal pair. This explains the observed pair and
the later REMOVED event. It is an inference from the measured ordering and
the exact harness, not a captured post-observer kernel detach call: the
observer has deliberately stopped before cleanup. The trace cannot supply
a line for a detach it no longer observes. Its uncapped Mbus read aggregate
at `trace.txt:5300886` contains just the two initial attachment records.

**MEASURED:** `pad-script.txt:157–160` contains the last Cross down/up at
guest uptimes 1276317/1277361 ms, followed by completion and worker status
zero. Old ShellUI exit is at guest uptime 1511655 ms; replacement
registration is at 1520478 ms. All 157 scripted steps precede the restart.
The run therefore does not test button navigation after restart. Earlier
home-screen input failures require separate evidence; the final count-zero
row cannot explain presses made minutes before it.

## Kernel lifetime audit and regression

**READ:** `sce_hid_file_free()` and `sce_hid_file_detach()` clear only that
file's registrations, privileges and kernel subscription. Neither publishes
pad absence nor sends Mbus topology. `sce_hid_pad_client_close()` removes
one subscriber under the domain mutex. DISCONNECT_HANDLE clears only the
target registration's binding; DISCONNECT_PORT clears only an encoded route.
The shared presence/generation lives in exact-jail OSD, independent of these
objects. Mbus topology is emitted by `sce_mbus_notify()` on attachment
changes, subscribed through the existing HID API. There is no kernel call
from process/fd teardown to `sce_hid_pad_set()`.

Added host coverage executes the existing production HID handlers with
ASan/UBSan. It tests final close, image detach with a surviving fd, explicit
unregister, SysCore DISCONNECT_PORT, replacement registration/rebinding,
numeric PID reuse with distinct images, rejection of stale handles and a
delayed old descriptor destructor. A topology subscriber sees no removal;
the replacement reads current neutral and Cross down/up. Only an explicit
authored physical detach notifies absence. The existing production Mbus
suite separately verifies coherent parent/logical attachment and removal
pairs. No device/user owner map or re-registration policy is invented.

## Repair

`tests/orbis/syscore_stacks.sh` now always uses the existing bounded DTrace
ustack collector plus procstat thread inventory. It no longer attaches a
live service with gcore or a debugger. This removes both the observed
SIGXFSZ failure path and the equivalent timeout-kills-debugger path without
changing FreeBSD or the pad contract. The tradeoff is explicit in the output:
sampling covers scheduled threads and can miss sleepers; procstat retains
their inventory. Existing offline analysis of naturally produced crash
cores is unchanged.

The shell host regression executes the actual helper with mock process
inventory and collectors while gcore, lldb and gdb are installed as forbidden
sentinels. It checks that only the selected jail's ShellUI is sampled and
that an empty target set performs no capture. The GPU capture composition
test now checks the retained sampling path rather than requiring core
debugger commands.

The intentional producer unload remains an actual detach. Suppressing that
event in HID/Mbus would violate the existing authored-state contract.
No kernel source, architecture document, ADR, pin, patch or FreeBSD source
is modified by this change.

## Validation and handoff

- Focused HID/Mbus, live-stack helper, GPU capture, pad-script and composed
  observer tests: **37 passed**, `/private/tmp/s28-pad-restart-focused.log`.
  These include production HID/Mbus under ASan/UBSan, real FreeBSD header
  compilation and guest-probe compilation; no guest execution is claimed.
- Complete Orbis host discovery: **916 run, OK, 10 skipped** (129.3 seconds),
  `/private/tmp/s28-pad-restart-orbis-host.log`.
- `sh -n tests/orbis/syscore_stacks.sh` and `git diff --check`: **PASS**.
- `tools/check.sh kernel`: **PARTIAL PASS**, expected exit **5**. Pins,
  contracts and kernel/module build passed (18 seconds). Logs:
  `/private/tmp/openprospero-s28-cached-build/check/20261031-145451/`;
  summary `/private/tmp/s28-pad-restart-build.log`.

The build reused the isolated cached object/bootstrap prefix documented in
[s28-ipmi-concurrent.md](s28-ipmi-concurrent.md). It used `JOBS=4`,
`MAKEOBJDIRPREFIX=/private/tmp/openprospero-s28-cached-build` and
`GIT_OBJECT_DIRECTORY=/private/tmp/openprospero-s28-build/git-objects`,
with read-only object alternates for FreeBSD, orbdata and orbsdk. Pin checks
were not bypassed. Existing FreeBSD patches were already applied; the
wrapper did not modify the shared source. The kernel source is unchanged,
so the incremental build preserves the existing module bytes.

Handoff module: `/private/tmp/s28-pad-restart/orbis.ko`, with
`orbis.ko.debug` beside it. SHA256:
`3de87efa92b3195c3f64a19392557a8ca3f7913a0bc00b6bd72275bd8156862b`.
The helper repair is staged by the next normal image/run preparation; it
is not contained in orbis.ko. No S24 run, console work, commit, push, or
architecture/ADR edit was performed. Existing run artifacts were untouched.

`bd prime`, `bd show op-hdt.27`, claim and append-notes could not access the
shared external Beads database/gate lock (`operation not permitted`). No
issue update or closure is asserted. The supervisor can attach this note
with `bd update op-hdt.27 --append-notes` and review these worktree changes;
no Git or Dolt remote operation is required for this handoff.
