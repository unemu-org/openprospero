# S27.1 installed pad probe — owner runbook

`op-hdt.3`, branch `s27/pad-probe-app`, base `main@f3d08fa`.
**Prepared only. No console execution or retail measurements are claimed.**
This is an ordinary installed PS4 **11.00** application, title **TMPS10060**,
“OpenProspero S27 pad probe”, content label `OPS27PADPROBE000`.
Launch it from the console menu and keep it in the foreground. The earlier
payload lost input to ShellUI; this source is never sent with `ps4-abi run`.

The [S27 note](../../../docs/research/s27-virtual-pad.md#console-probes-to-settle-unknowns)
is the experiment specification. Some proposed subcases require contracts the
note explicitly leaves OPEN. This preparation executes the established subset
and records explicit skips for the rest. In particular **there is no Mbus
initialization, device-info call, subscription or receive yet**: export names
and unprototyped declarations do not establish a non-invasive client contract.
An otherwise complete run does not close those research questions.

## Build and inspect locally (no console connection)

Run from this worktree's root in **bash**, using the same kit toolchain,
environment and `ps4_create_eboot()` recipe as `tests/orbis/title_guest.py`
(called by `tools/check.sh orbis --only title`) and `tests/experiments/host`.
This hardware-only interactive app is deliberately not registered in the
automatic VM gate and does not replace its title.

```bash
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="${OO_PS4_TOOLCHAIN:-$HOME/.local/opt/openorbis}"
export PS4ABI_CONSOLE_RUN="$HOME/src/orbis-ports/ps4-abi-console-run"
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"
export S27_OBJ="$(mktemp -d /private/tmp/s27-pad-probe.XXXXXX)"

python3 tests/experiments/s27_pad_probe/test_probe.py
python3 tests/experiments/s27_pad_probe/test_safety.py
python3 tests/experiments/host/test_host.py
cmake -S tests/experiments/s27_pad_probe -B "$S27_OBJ" \
  -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" -DPS4_BUILD_PKG=OFF
cmake --build "$S27_OBJ" -j4
cat "$S27_OBJ/s27-pad-probe.json"
shasum -a 256 "$S27_OBJ/eboot.bin" \
  "$S27_OBJ/pkg-stage/sce_module/libc.prx" \
  "$S27_OBJ/pkg-stage/sce_module/libSceFios2.prx"
```

The build uses `-Wall -Wextra -Werror`, corrected compatibility headers, no
compatibility archive/libc16 objects, no optional kit runtime and no SDL pad
backend. Local C adapters supply only monotonic/realtime clocks and the kernel
stat mode field needed here. The local abort/assertion handler marks the run
incomplete and uses the already-open result logger and klog; it never opens an
abort log or reads an environment-selected output path. A small original font
and CPU framebuffer provide the instructions.
`stage.py` checks the final **own** OELF's module dependencies and exact imports
from **libkernel**, Pad, UserService, VideoOut and SystemService, then stages
`eboot.bin`, the manifest and the SDK's local `libc.prx`/`libSceFios2.prx`. Unknown
imports/providers, the generic compatibility fatal reporter and extra staged
modules are rejected. The manifest records source/header/module hashes and repository,
runner, kit and compatibility checkout commits. The shared stamp marks dirty
experiment sources; keep the exact source tree with the private capture.

Build directories must resolve outside this repository. Neither Sony runtime
modules, packages, binaries, raw reports, result files nor hardware identifiers
belong in git. Only own source and aggregate, reviewed findings can be added.
No retail Sony kernel is needed, opened or analyzed.

## Package locally

Package the freshly verified eboot with the kit's normal title packager. Its
automatic SDK module staging is the same as the existing experiment host.
The content label is exactly 16 characters and matches the stamp/manifest.

```bash
export S27_PKG="$S27_OBJ/IV0000-TMPS10060_00-OPS27PADPROBE000.pkg"
"$ORBIS_KIT_DIR/scripts/ps4/make-pkg.sh" \
  --eboot "$S27_OBJ/eboot.bin" --out-dir "$S27_OBJ" \
  --title-id TMPS10060 --title 'OpenProspero S27 pad probe' \
  --content-label OPS27PADPROBE000 --sdk "$OO_PS4_TOOLCHAIN" \
  --extra "$S27_OBJ/s27-pad-probe.json:s27-pad-probe.json" &&
test -s "$S27_PKG" &&
shasum -a 256 "$S27_PKG" "$S27_OBJ/pkg-stage/eboot.bin"
```

Signing must finish successfully before upload. In this worker environment
earlier experiment titles encountered AppleCrypto RSA key-import restrictions;
if that happens, rerun the same packaging command in the owner's normal local
shell. A file left by a failed signing attempt is not an installable result.
Record the package hash outside git alongside the manifest and source snapshot.

## Tomorrow: install, capture, run

These are **owner actions**, not commands already executed. Use the existing
private console address settings; do not put addresses or credentials in the
repository. Set `ORBIS_CONSOLE` in your shell so deploy and logging use the same
console (their fallback addresses differ).

1. Archive any earlier `/data/s27-pad-probe.log` **before launching again**.
   Each launch replaces this title's log. Start with one normally associated
   pad and a USB data cable, already logged into the intended user. Note your
   existing USB/Bluetooth communication setting privately; the probe never
   changes it. A connected cable may still leave input on Bluetooth.
2. Upload the successfully built package with the existing deployment tool:

   ```bash
   "$ORBIS_KIT_DIR/scripts/ps4/deploy.sh" --pkg "$S27_PKG" --name s27-pad-probe
   ```

   Install `/data/pkg/s27-pad-probe-YYYYMMDD.pkg` with the console package
   installer, reinstalling TMPS10060 after a rebuild. Upload alone does not
   install or launch it.
3. Before launch, start the normal klog collector in another terminal. Keep its
   output and all result files in a private directory outside every checkout:

   ```bash
   export S27_RUN="$(mktemp -d /private/tmp/s27-pad-capture.XXXXXX)"
   PS4_LOG_DIR="$S27_RUN" "$ORBIS_KIT_DIR/scripts/ps4/logs.sh" klog
   ```

   Preserve `S27_RUN` in the shell used for retrieval. The collector runs until
   you interrupt it. No payload is sent. If a runner capture is used instead,
   retain the raw capture, not a hardware-ingestion record falsely claiming
   the unexecuted Mbus calls.
4. Launch **OpenProspero S27 pad probe** from the console menu. The app verifies
   firmware, initializes its own UserService/Pad clients and opens its own pad
   and read-only HID handles. Initialization/permission failures are evidence;
   it never tries privilege/focus setters to recover. The screen must show the
   current phase. A black screen is an incomplete run: collect klog and close
   the title normally instead of assuming observations happened.
5. For each phase, read the screen, **press and release OPTIONS** to arm it,
   then perform the action during the preparation/observation windows. OPTIONS
   is only a UI shortcut using the SDK button interpretation. It never advances
   a phase during sampling. Each phase waits independently; there is no
   automatic transition to the next physical action.

| Phase token | Owner action |
|---|---|
| `initial_neutral` | Pad connected, all buttons released. |
| `unplug` | Arm while connected; remove USB during the five-second preparation. Leave it out for observation. Do not infer physical device absence if Bluetooth remains active. |
| `wired_neutral` | Arm, plug USB during preparation; hands off afterward. |
| `cross`, `circle` | Hold the named button when HOLD appears, release when RELEASE appears. |
| `dpad_up`, `dpad_right`, `dpad_down`, `dpad_left` | Hold only that direction at HOLD, release at RELEASE. |
| `ps` | Press PS once at HOLD and release it. If Shell opens, return to this title through the normal menu. Note privately what Shell did and whether the observation window had already ended. |
| `reconnect` | Unplug and replug USB during preparation; hands off afterward. The title closes/reopens only its own pad handle. |
| `idle` | Wait, all buttons released. |
| `late_reader` | During the three-second READER PAUSED window press/release cross. The first subsequent call is `scePadRead(count=1)`, before ReadState. Release and wait afterward. |

Each preparation lasts five seconds; each observation has two four-second
halves, initially HOLD/OBSERVE then RELEASE. There is no pad polling during the
late-reader pause. The normal observation loop makes two adjacent ReadState
calls at approximately 20 ticks/sec and two `Read(count=1)` calls every 200 ms,
plus one local UserService event dequeue/sec. File logging and scheduling can
reduce that rate: use recorded times, not nominal sampling frequency. These
are sequential observations, not identical replays or a full history-depth
measurement. PS can change system focus or suspend the title; that gap is part
of the evidence, and absence in title reports cannot exclude system delivery.

If OPTIONS is unavailable (disconnected pad, no handle, SDK mapping mismatch),
advance with a private owner file, without reattaching just to control the app:

```bash
# Replace token with the exact phase currently shown on screen.
printf '%s\n' wired_neutral > "$S27_OBJ/s27-pad-probe.next"
"$ORBIS_KIT_DIR/scripts/ps4/deploy.sh" \
  --also "$S27_OBJ/s27-pad-probe.next:/data/s27-pad-probe.next"
```

The app reads this file only while awaiting that exact token; it never writes
or deletes it. A token cannot advance a different phase. Before a repeat run,
replace the file with an empty file if it contains `initial_neutral` to avoid
unintentionally arming the first phase. A phase has a 120-second arming deadline;
the shared process watchdog has a 30-minute total deadline, including file I/O
and synchronous library calls. It terminates a stuck process without pretending
to have completed the evidence. Close via Shell if a call hangs; retain the
last `enter` record. An API failure, guard change or file failure never triggers
a routing/privilege workaround.

6. After DONE, copy the result **before another launch**:

   ```bash
   PS4_LOG_DIR="$S27_RUN" "$ORBIS_KIT_DIR/scripts/ps4/logs.sh" s27-pad-probe
   ```

   This fetches `/data/s27-pad-probe.log` over the existing FTP service into a
   timestamped local directory reported by the script. The same marked lines
   are printed to klog, except `run.end`, which is a klog-only receipt emitted
   after successful fsync and close. DONE also requires this success. Keep the
   klog through that receipt, then close the title normally with PS and stop the
   collector. Preserve an incomplete file and klog if the title exits early.

## Parse and report facts

```bash
python3 tests/experiments/s27_pad_probe/parse.py \
  "$S27_KLOG_CAPTURE" > "$S27_RUN/facts.txt"
```

Set `S27_KLOG_CAPTURE` to **one complete klog capture**, from `run.begin` through
the post-close `run.end`. Do not concatenate file and klog: duplicate sequences
are rejected. The parser returns 0 only for complete structured measurements
(including explicitly skipped subcases) with the finalization receipt, and 2
for missing/truncated/mixed evidence, failed guards, aborts or incomplete phases.
You can also pass the fetched result file to obtain the same private aggregate
summary, but it always returns 2 with **finalization unconfirmed**, since a file
cannot attest to its own successful close. Preserve both channels; a file-only
measurement checkpoint is never a successful-finalization claim.

Schema 2 ends measurements with a cleanup checkpoint advertising `final_seq`
and `operation_count`. The parser requires every sequence through that count,
setup and cleanup calls, ordered phases/stages, arming and observation-window
boundaries, two-fill before/after snapshots and pad samples in both observation
halves. Unavailable pad/HID handles require explicit skips in the relevant
stage; a skip with an owned handle is invalid. Directory-open failures remain
observations; successful opens require bounded enumeration and close evidence.
The late-reader pause and first history read are checked separately. API errors
remain evidence; completeness does not require a successful read or getter.
Raw return codes/errno/CF and buffer changes are grouped by phase, stage and
operation. It reports candidate button bits relative to wired-neutral,
connection/count/transport values under **SDK layout hypotheses**, event types
and times, sampling gaps, and USB node counts. Positive handles, user IDs,
device-node names and raw report bytes are withheld in its output. Review even
this aggregate report before sharing it; retain the original file privately.
Owner confirmation of the physical actions is still required.

Each buffer record has monotonic start/end microseconds, sequence, local pad
handle generation, raw library return, immediately captured errno, fill, logical
size, observed changed-byte count/bounds, complete hex output and a guard result.
Fills are `0xa5` and `0x5a`. Every prefix/suffix byte and the entire unused
512-byte envelope are checked, not only one canary. Changed bytes give a **lower
bound**, not proof of every write: an output byte can equal the fill. Firmware
is an in/out buffer with a size input, so its changed extent includes that input.
`scePadRead` counts are kept even when zero/negative. A local handle generation
is not a Sony connection generation. UserService dequeues and history reads
may return different items across fills; never pair them as repeated events.

Raw HID open/ioctl/close records preserve the untouched syscall result and
carry flag, with errno derived only when carry is set. The paired nested-buffer
record shares `start_us` and says `cf na`; look at the raw record for carry.
Public library calls expose no raw syscall carry (`cf na`), and errno 0 does
not override a negative library return. The app records a wall-clock anchor as
well, but monotonic time controls deadlines. The file ends with the measurement
checkpoint, including the expected operation count/last sequence. Only klog gets
`run.end`, after the shared host has synced and closed the file successfully;
crashes/timeouts/finalization failures have no receipt and the UI shows
INCOMPLETE if finalization returns a failure.

## Source/table and safety review

Compared against `tests/experiments/host`, `t2_hid_readonly.c`, the S27 note and
the local runner's `docs/console-experiments.md` and runtime. This title reuses
the host's resolver, formatter, `<118>` markers, build/firmware stamps, durable
file logger and process watchdog. The shared host supports an overridable log
path/creation mode; this title requests `0666`, like the other experiments, because the console FTP server refuses a `0600` file (550) owned by the title. Its finalizer now returns status
and emits `run.end` only to klog after successful fsync/close, for every host
consumer. Existing titles retain `/data/opexp.log` and their original mode. This interactive
app uses `sce.s27` operation records and the source inventory below, rather
than claiming to be six payload experiments registered with the runner. The
supplied parser consumes its file/klog directly; it is not automatic OrbAtlas
ingestion or a payload source-table record.

| Family | Executed calls / signature source / limits |
|---|---|
| `s27_pad_queries` | SDK `orbis/Pad.h`: `Init(void)`, `Open(user,type,index,NULL)`, `Close(handle)`, `GetControllerInformation(handle,info)`. SDK `_types/pad.h` supplies type 0, 120-byte reports, 28-byte information and UI OPTIONS mapping, all treated as hypotheses and checked at build time. Unknown capability/version/idle/device getters are availability lookups only; the SDK declares them `void function()` under “not reversed”, and locked orbabi supplies no complete signatures. No guessed cast is called. |
| `s27_pad_buttons` | SDK `ReadState(handle,data)` and `Read(handle,data,1)`, owned handle only. All bytes captured privately; no assumed PS mask. Two fills, reconnect, idle and late-reader stages as above. |
| `s27_hid_queries` | Exact established battery getter from `../t2_hid_readonly.c`: `/dev/hid` O_RDONLY, ioctl `0x8010480c`, outer `{u32 id=0,u32 subtype=1,u64 pointer}`, 64-byte logical nested buffer plus guards/envelope. Key 0 is only an absence/candidate query, never the opened pad's observed device key. Other HID getters/private input selector are skipped until key/signature/layout evidence exists. No command fuzzing or direct HID stream reads. |
| `s27_mbus_queries` | Resolve Init/device-info/description/event names among already-loaded modules; log presence only. No public header/measurement here establishes full signatures or per-client subscription/consumption semantics. All calls/subscriptions remain explicit skips; no `/dev/mbus` open/read, no global queue consumption, no guessed event masks. |
| `s27_user_events` | SDK `UserService.h`/`_types/user.h`: initialize a fresh local client, initial user getter (two fills), login-user list (two fills), nonblocking `GetEvent(event)` on that client, terminate only our initialization. Even already-initialized setup is refused to avoid claiming a borrowed event client. Event types/layout are SDK claims. No callback on another client, login/logout/name/account/registry calls. SystemService status/event getters skipped for missing signatures. |
| `s27_usb_queries` | `opendir/readdir /dev`, bounded to 4096 entries; local `s27_stat_mode` calls `sceKernelStat` only on `usb`, `usbctl`, `ugenN.N` and reads its uint16 mode at offset 8; untouched SCE rc/errno and names/metadata in private log. No device-node open, Usbd initialization, descriptors or ioctl until read-only backend setup is established. No claims of DS4 visibility from node names. |

Local infrastructure uses libc file I/O only for the result/owner token, the
existing klog logger, module lookup of our own process, clocks and threads.
UI uses VideoOut main-bus open/register/status/flip, own direct-memory
allocation/mapping, and `sceSystemServiceHideSplashScreen()` as normal title
startup. No process inspection, other-process handles, trace/hooks/injection,
focus/privilege setters, binding/login/registry writes, USB claim/reset/config/
detach/transfers/report requests, or pad outputs (rumble/LED) occur. Library
initialization and owned handle lifecycles are the note's allowed local setup;
errors stop the relevant setup instead of authorizing broader changes.

## Offline validation and handoff

Review-fix validation on 2026-10-28: PS4 compile/link/create-fself and the
restricted final import/staging verification passed with all artifacts outside
the repository (`/private/tmp/s27-review-fixes`). The local link contains neither
the compatibility archive nor libc16 objects. No packaging or console execution
was performed for these fixes; the owner will rebuild and package.

`test_probe.py` runs the real phase controller and final UI selection with
synthetic public API/clock/owner-file/UI doubles, and substitutes an asserting
raw-call double for `raw.c`. It checks all phases, handle skips, late-reader
behavior, raw statuses, startup/deadline/guard failures, parser privacy, package
stamp identity, finalization failure UI, zero measurements, lost cleanup tails,
per-phase measurements/windows and explicit skips. `test_safety.py` checks exact
import rejection, the generated CMake link with a synthetic toolchain, package
identity, clock/stat-mode adapters and all local fatal paths with IO traps.
The shared host tests inject actual fsync/close failures and EINTR, assert the
returned status, and forbid writing `run.end` to the file. These are offline
regressions, not console evidence.

Build/first-console behavior is still subject to owner validation: foreground
Pad access, scanout, result-path permissions and private service visibility.
Mbus and the other skipped ABI questions stay OPEN for separately sourced
signature/subscription work. SysCore's privileged queue and ShellUI's first-boot
PS predicate cannot be inferred from this title alone. No architecture/ADR,
kernel, contract, pin, build patch or firmware tree changes are made.

Beads read/claim was attempted but the shared Dolt/gate locks are outside this
worker's writable area (`openat LOCK: operation not permitted`). The supervisor
must review/update `op-hdt.3` when storage is accessible. Leave it open; this
worktree is uncommitted and nothing has been installed, launched or pushed.

## Owner measurement and OrbAtlas ingestion proposal (2026-10-29)

This dated section supersedes the preparation-only execution status above.
The owner ran the installed foreground title on PS4 11.00 with a real DS4.
Only aggregates are recorded here; captures, manifests and identifiers remain
private. The result file covers all 13 phases and passes measurement validation;
its missing post-close `run.end` is expected. Klog contains that receipt but
lost approximately 29% of records. Neither channel alone establishes a complete
measurement **and** successful finalization. Preserve their separate custody;
do not splice them into a purported complete klog.

| Evidence status | Qualifying observation and limit |
|---|---|
| **MEASURED**, under **ASSUMED SDK layout** | Candidate button-word masks: cross `0x4000`, circle `0x2000`, up/right/down/left `0x10/0x20/0x40/0x80`, PS `0x80000000`. PS appeared in this foreground title's `scePadReadState`; the system notification route and setup predicate are not established. |
| **MEASURED**, under **ASSUMED SDK layout** | Connected/count remained 1/1 and controller-information connection-type byte remained 0, including cable removal. **ASSUMED:** Bluetooth probably maintained the connection. Zero is not a measured wired-transport enum. |
| **MEASURED** | Visible USB-node count was 4 with the cable and 3 without. This does not identify the removed device or establish DS4 descriptors/input transport. |
| **MEASURED**, event meaning **ASSUMED** | The probe's fresh UserService client received one SDK-type-0 event, then `GetEvent` returned `0x80960007`. This is a local-client observation, not pad-discovery or login-policy evidence. |
| **MEASURED** | HID open succeeded; the candidate battery query failed with errno 1. It establishes that query's refusal, not valid-key behavior, report layout or all getter permissions. |
| **MEASURED**, under **ASSUMED SDK layout** | The first `scePadRead(count=1)` after a three-second pause had an empty button word despite an owner-confirmed cross press/release during the pause. This does not establish history depth, FIFO semantics or losslessness. |
| **MEASURED**, lookup scope only | Loaded-module lookup found Pad DeviceInfo/Capability/VersionInfo/IdleCount/DeviceId and Mbus Init/GetDeviceDescription; Mbus GetDeviceInfo/CreateEvent/ReceiveEvent were not found by that lookup. No missing name proves firmware-wide absence; no presence proves a callable signature or safe subscription. |

Read-only inspection of **OrbAtlas `0432ae3c`** covered
`crates/atlas-app/src/commands/klog.rs`, `atlas-format/src/runs.rs`,
`atlas-measure/src/hardware/{log,run,fills,user_id,records}.rs`, and
`docs/klog-cut.md` (crate paths after the first are under `crates/`).
`ingest-klog` discovers a run record plus its log, not an arbitrary log alone.
It accepts flat `orbatlas-hw-run/1` or directory `orbatlas-hw-run-dir/1`
records and their historical aliases. Log lines require host receive timestamps
and `<118>` markers; targets map tags to verified library/module exports and
argument numbers. Numeric evidence methods are two fills (`0xaa`/`0x55`),
read-extent search, and directory stepped runs. Directory runs also check
`run.call`, source/build custody and applicable nonce/stamp declarations.

**MEASURED tooling limitation:** S27's shared `sce.s27` tag carries key/value
operations with `0xa5`/`0x5a` fills, phases, guards and sequences. Those bodies
become `Entry::Text`, not numeric hardware observations. Declaring the tag as
context preserves no measured facts; inventing per-function target mappings
cannot separate its operations. The result file lacks receive timestamps and
the receipt. Existing `transport: server` records do not add an S27/file
decoder or waive these checks. Existing user masking recognizes specific text
and login-list dump forms, not S27's embedded raw buffers. Direct ingestion
or merely renaming tags/fills would therefore be incorrect and could disclose
identifiers. No ingestion or writes to OrbAtlas/data stores were performed.

**Proposed OrbAtlas change:** add a reviewed S27 schema-2 installed-title
importer and evidence method. Validate sequence/checkpoint/phase/guard rules;
retain each channel's hash and line provenance, the actual fills, timestamps,
source manifest and execution profile. Map `op` to verified exports, argument
positions and phase/stage; keep raw HID statuses distinct from library returns
and resolve-only availability. Treat independent two-fill calls as sequential
observations. Mask identifiers in structured buffers before any public output.
Support the file as a measurement source with finalization explicitly
unconfirmed; any separate klog receipt must remain separately sourced.
Extend hardware validation/output for temporal samples, statuses, enumeration
counts and lookup scope; these are not all structure-size observations.
Only after this review can the table's scoped observations become hardware
evidence. Semantic button/connection/event field names remain sourced
interpretations in OrbAtlas names data, not inferred raw HID contracts.

### VM observability and remaining evidence

S24 now composes `tests/orbis/pad_trace.py`: exact Sony-jail/service filtering,
current-cdev HID/Mbus classification, successful/failed open/ioctl/read,
caller PCs, and actual copy extents/results. Each class reserves at most 4096
operations across CPUs, with 16 device-copy records per operation and 16 IPMI
result writes per call; suppression and pending calls remain visible. Only
sourced focus/battery selectors/counts are decoded. IPMI records correlate
endpoint allowlist, request sequence, method, queue index/size, errno, result32
and method result across threads, replacing the unbounded raw IPMI word dumps.
`pad-ipmi-summary.json` withholds identities/PCs and reports budgets/drops.
Existing S24 klog/other trace output remains private. Offline composition does
not establish guest-CTF compilation or live S24 acceptance; missing required
probes stop the guest before Sony launch. VM traces are not hardware evidence.

Device counts now run outside raw caps, keyed by command, process/thread name,
caller, result and errno. The summary resolves captured callers against existing
module maps to a basename plus offset; unmapped/ambiguous callers stay explicit.
Raw device and request samples also have a per-key limit, and each sampled IPMI
request reserves its completion. Uncapped copy/IPMI aggregations preserve counts
after sampling stops; DTrace loss diagnostics still qualify them. The amd64 copy
observer traces the selected SMAP/ERMS implementations, since `copyin`/`copyout`
themselves are IFUNC resolvers. Request records supply method correlation when
copy metadata is absent; non-method transport operations are labelled accordingly.

**OPEN for op-hdt.3:** raw report/selector/count and public-to-kernel mapping;
device-info transport fields; Mbus initial/change records and readiness filter;
PS route/predicate. A next reviewed console round must first source getter and
per-client Mbus signatures/ownership, then compare explicit transport modes,
owned-wrapper syscall metadata, bounded history reads and an owned subscription
across initial/attach/detach/PS phases. Stop if a subscription could drain the
global queue. The system PS predicate additionally needs a separately
authorized VM observation with deterministic authored input. No retail process
inspection or privilege/focus/login mutation belongs in the console round.
