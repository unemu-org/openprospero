# S27.4 — authored input and the original setup path

2026-10-29 · `op-hdt.6` · `s27/setup`, based on `main` `9f8986d`.

**Latest result:** sp5 successfully delivers scripted raw transitions, but
the setup page polls `SystemButtons.Ps`. The final section identifies the
foreground-title Intercepted bit being mistaken for that system PS input,
and implements translation at raw serialization. Retail raw correctness and
the next original-service page reaction remain separate checks.

## Result and scope

S24 can now schedule authored pad transitions against the **existing exact
Sony jail**, using a separately loaded test KLD. It records each attempted
step, its result and its monotonic time alongside the bounded HID/Mbus/IPMI
observer. The KLD is never linked into the personality or staged by the normal
test-image build. There is no production input endpoint.

**Original setup acceptance remains unproved.** The supervisor's subsequent
`sp1` run applied all 13 steps and retained the connect-controller page. The
follow-up below diagnoses a missing logical-controller discovery boundary,
and fixes the export error that initially hid those successful steps.
Existing Mbus discovery and the shared pad state do not yet
implement the HID handle, metadata and report contracts used by libScePad.
No production kernel change is made: the missing facts are identified below.

## Sources and evidence boundaries

`READ` means inspection of the owner's decrypted **11.00 userspace**, not a
retail device measurement. `PRIOR` retains the limits of the cited research.
`POLICY` describes this test harness. `OPEN` is not implemented as success.

Firmware root is `~/ps4-abi-store/ps4/firmware/11.00`. Dynamic NIDs and PLT
relocations were resolved with `tests/orbis/dynlib_oracle.py:Image` and names
from the locked OrbAtlas `external/ps4libdoc/known-names.json`, then callers
were inspected with `llvm-objdump --no-show-raw-insn`. All addresses below are
module-relative virtual addresses. Only authored descriptions and numeric ABI
metadata are recorded here. Private listings remain under
`/private/tmp/s27-setup/`; no firmware bytes or listings belong in git.

| Key | Image relative to firmware root | SHA-256 |
|---|---|---|
| P | `system/common/lib/libScePad.sprx` | `5e6ec9d7d3748d442dda6a1afed8fcce2f1c8fc55c90a767e954da03de2e1915` |
| M | `system/common/lib/libSceMbus.sprx` | `eaf76f448f5475f9babffc197da72b9b8ac0558c6bc6ed4014cd7bc58c1bb61b` |
| U | `system/common/lib/libSceUserService.sprx` | `b1d01f207b402ec5fb5fbff5a69be51385f7e5136a1b6499281760da52432143` |
| S | `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| C | `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| I | `system_ex/app/NPXS20001/eboot.bin` | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |

OrbAtlas remains pinned by `contracts/orbdata.lock` at
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`. Its Pad two-fill observations
establish the public 120-byte output extent, not a kernel report format.
See [S27 source ledger](s27-virtual-pad.md#source-ledger),
[HID state](s27-hid-state.md), [Mbus](s27-mbus.md), and
[T2 HID](t2-hid.md) for earlier sources and explicit virtual-backend policies.
No retail Sony kernel was opened or analyzed. No console was contacted.

## Discovery and routing through the original services

**PRIOR/READ:** SysCore consumes 48-byte topology records from `/dev/mbus`,
queries `0xc0288c01` and recognizes the DS4 vendor/product branch. The exact
consumer and supported subset are in [s27-mbus.md](s27-mbus.md). HID presence
already drives that stream. Button changes intentionally do not produce
topology records. S+0x723d7..0x72424 continues from DS4 classification into
SysCore's device-management routines; recognizing the VID/PID is not a pad
handle or a login.

**READ:** ShellUI and ShellCore consume **SysCore's original `SceMbusIpc`
service**, through libSceMbus. They do not read the kernel Mbus fd themselves
on the inspected paths. ShellUI creates Mbus event subscriptions at
I+0x15a973 and +0x174d45 and receives queued events at +0x15ab15 and
+0x174ed6. ShellCore registers at C+0x4b9f1a and has a receive call at
+0x586aaf. These establish topology/routing consumers, not the exact first
page's acceptance predicate.

The client wrappers below establish useful observer method names. Trace the
wrapper into its private marshaller; a nearby export name alone is insufficient.
The method is sent over the existing IPMI transport to the original server.

| Mbus operation | Wrapper → marshaller; method |
|---|---|
| Bind device with user | M+0x3680 → +0x570; `0xce110004` at +0x5b3 |
| Add handle by user | M+0x3760 → +0x750; `0xce110007` at +0x7a7 |
| Add handle by device | M+0x37c0 → +0x7f0; `0xce110008` at +0x848 |
| Remove handle | M+0x3880 → +0x930; `0xce11000a` at +0x972 |
| Get device info | M+0x4090 → +0x1300; `0xce11001d` at +0x134d |
| Get description | M+0x40e0 → +0x1390; `0xce11001e` at +0x13e1 |
| Get info by bus id | M+0x4120 → +0x1420; `0xce11001f` at +0x146c |
| User login / logout | M+0x46d0/+0x4700 → +0x14b0/+0x1530; `0xce110020/21` |
| Query devices by condition | M+0x41a0 → +0x18b0; `0xce110028` at +0x199f |
| Drain initial device events | M+0x4e9f/+0x4ef0 → +0x19e0; `0xce110029` at +0x1a30 |
| Initialize event polling | M+0x4e76 → +0x1a70; `0xce11002a` at +0x1ab1 |

M+0x4e40 starts the library's polling worker. It registers with the server,
drains initial events using method 29, then waits in kevent and receives
48-byte **IPMI notification envelopes** through its client vtable at
+0x4f71. M+0x48b0 dispatches those events to local subscriptions and callbacks;
`sceMbusEventReceive` at +0x51b0 drains a library queue. These envelopes and
the kernel's 48-byte topology record are different boundaries despite their
equal sizes. Parked kevent threads are normal in the absence of changes.
Method success or client wakeup alone does not establish a controller event
was accepted. Keep syscall errno and the server's method result separate.

## Pad handles, state reads and metadata

**READ:** `scePadOpen` at P+0x580 validates its arguments, finds a library slot
and requests `0x800c4802` at +0x843. Its 12-byte input is
**`{0xffffffff, 3, 0}`**: device selector/sentinel at +0, Pad class 3 at +4
and index 0 at +8. The earlier wording reversed the first two words; the
round-2 analysis below corrects that error. The nonnegative ioctl return
becomes the handle stored by the library. P+0x8f5 then calls
`sceMbusAddHandleByUserId` with the handle and original open arguments.
The cleanup and close paths issue `0x80084803` with selector 3 and that handle
at +0x959/+0xa55. Device-specific opens have a distinct registration path:
P+0x50fa/+0x5426 calls `sceMbusAddHandleByDeviceId`. Do not pretend an idle
query's selector or Mbus local device key is one of these handles.

**READ:** `scePadReadState` at P+0x20a0 calls +0xcf0, which initializes a public
output and calls +0xea0 requesting one sample. That common path:

* issues **`0x8030482e`**, 48-byte outer input, at P+0xfdd;
* supplies a handle at outer +0, sample pointer at +8, requested count at +16,
  two separately addressed scalar outputs at +24/+32 and flags at +40;
* consumes a nonnegative ioctl result as sample count, bounded in the library
  to 64, and advances internal sample storage by **168 bytes**, not 120;
* compares the scalar reached through outer +24 with its cached device key
  at P+0xffb. A changed nonzero key calls the metadata initializer +0x19e0;
* converts internal samples to the public 120-byte form. In the inspected
  conversion branch, timestamp and buttons are read at internal +0/+12
  (P+0x11ab/+0x125d), with public connected/count bookkeeping supplied by
  library state. The second scalar selects conversion behavior; its full
  kernel meaning is still OPEN.

The private direct-data helper P+0x3f0 uses `0x80204829` at +0x4ca; that is
**not** the above `scePadReadState` chain. Likewise `0x80104823` is a
metadata/calibration dependency reached by +0x19e0, rather than the public
state getter itself. The initializer first calls `0x80104801` at +0x1ae3,
checks its returned type byte and flags, then chooses device-specific data
queries. The common branch calls `0x80104823` at +0x1b54 and passes its output
to calibration setup. Zero-filled success for either getter can select the
wrong branch or invalid calibration. The 16-byte outer ioctl request does
not establish the complete nested record extent.

**READ:** ShellUI calls imported `scePadReadState` at I+0xa6, +0x64b6 and
+0xfa6b1; the latter checks the result before consuming the output. This
image has no resolved import of `scePadOpen`, so an invented direct
ShellUI-open sequence is unwarranted: other native/managed wrappers and
system-owned handles must be followed when the live trace reaches them.

**OPEN:** The public PS mask and authored state alone do not establish the
system input route. The complete device-info record, raw sample discriminator,
key/handle relationship, focus-dependent PS delivery and the setup page's
specific wired/PS predicate are not fully established by this inspection.
The code reads additional sample and metadata fields beyond the button word.
Do not emit a public `ScePadData` as a kernel report, forge an IPMI PS event,
or mark setup complete from a successful producer call.

## First-user login is a service operation

**READ:** ShellUI has a path that selects a user and an enumerated Mbus device,
rejects invalid sentinel entries, and calls `sceUserServiceLogin` with both
at I+0x17464b. Another routing path binds devices with a user through
`sceMbusBindDeviceWithUserId` at +0x17625a. ShellCore initializes the
UserService shell interface at C+0x5e38e3; its login handling calls
`sceMbusUserLogin` at +0x5e0fb7 and device binding at +0x5e11b6.

U+0x2860 sends the login operation through +0x430, method **`0x30000`** at
+0x475, to UserService. The wrapper also synchronizes with event flags;
this is not a HID login ioctl. `sceUserServiceGetLoginUserIdList` at U+0x2c00
reads synchronized library lists and fills unused entries with the invalid
sentinel at +0x2caf..0x2ccb. ShellUI queries it at I+0x174330 and registers
UserService callbacks at +0x26d51. Attaching a controller does not manufacture
a valid first user, change these lists or prove a login event occurred.

**OPEN:** This establishes separate discovery, input and user-routing
boundaries. It does not prove login precedes the initial controller-page
transition; first-user creation/selection may be a later setup stage. Keep
registry, user-home, HidConfig and IPMI failures as separate observations.
The current evidence justifies neither pre-creating an invented user nor
changing kernel IPMI replies to simulate login.

## Ranked next kernel work

The later `sp1` analysis below adds an earlier prerequisite to item 1:
class-1 parent discovery is intentionally held back until a corresponding
logical-controller path exists. It supersedes the earlier hypothesis that
an immediately failing HID registration ioctl must be the next live barrier.

1. **Coherent HID registration and physical-device metadata.** Source the
   valid handle allocation/lifetime/error contract for `0x800c4802/0x80084803`
   and the full nested reply for `0x80104801`, including the wired/DS4 type,
   flags and conversion from SysCore's Mbus identity. The wrapper transports
   above are sourced; valid-device replies, authorization and several field
   meanings are not. This is the earliest likely barrier after attach.
2. **The reached report and calibration path.** Establish full nested extents
   and discriminator semantics for `0x8030482e`, its scalar outputs and
   `0x80104823`, then expose bounded shared-state samples through real handles.
   Preserve independent readers, neutral/release/detach and PS transitions.
   Test the actual original Pad library's conversion rather than a synthetic
   public struct. A button offset in one branch is insufficient sourcing.
3. **Only newly reached Mbus/HidControl controls.** Record the first failures
   following topology discovery. Source description/property or connect forms
   if they gate the original server's device publication. Method tables above
   help localize the failure; they do not authorize implementing service
   policy in the kernel or acknowledging every device ioctl.
4. **PS focus and first-user prerequisites.** Once discovery/state work, compare
   neutral and PS-edge traces to isolate the setup predicate. Follow original
   UserService/ShellCore login and registry operations; implement a missing
   kernel primitive only when a failing reached call and its contract identify
   it. No new login syscall, synthetic user or general USB emulator is sourced.

The production kernel is deliberately unchanged. In particular, neither an
arbitrary handle success nor a zero metadata/sample reply is a fully sourced
small next change. The next S24 experiment can narrow which contract is first
reached; it cannot by itself establish retail success payloads.

## Test-only producer and timing contract

`tests/orbis/kmod/s24_pad_test.c` binds and holds the current exact `sony`
prison at load, initializes absent state and releases/detaches on unload.
It depends on `orbis` and exposes only `debug.s24_pad.control`, dynamically
registered for that module's lifetime. Native prison0 `PRIV_DRIVER` callers
can submit `jid:attached:hex-buttons`. The supplied jid must match the pinned
prison, including after jail-name reuse. Jailed and unprivileged writes fail;
the module does not grant Sony processes a feed. Sysctl deregistration drains
handlers before prison release. A sleeping lock serializes state changes.

`--pad-script` requires `--pad-module`. Grammar is a comma-separated list of
`SECONDS:attach`, `SECONDS:detach`, `SECONDS:press:BUTTON` and
`SECONDS:release:BUTTON`, with up to three fractional decimal digits.
Times must be ordered and less than `--wait`; equal times retain order.
There are at most 256 steps. Allowed buttons are `cross`, `circle`, `up`,
`right`, `down`, `left`, `ps`, mapped to the subset in `sce_hid.h`.
Press/release requires an attached pad. Multiple presses combine;
release clears only its button; attach/reconnect and detach clear buttons.

The origin is sampled from the guest monotonic clock immediately before the
main `jexec` launch. A separate native shell worker waits for absolute
deadlines, independent of expensive process snapshots. It polls at 50 ms;
TCG scheduling can add delay. `actual_ms`/`uptime_ms` mark submission just
before the sysctl write, with `rc` recording command completion. This is a
launch-boundary timestamp, not a measured first instruction in Sony code.
The observer emits its clock origin as `S24-PAD-CLOCK`. The later `sp1`
follow-up found that subtracting this value from the KLD clock was invalid.
`trace_ms` now comes only from a matching test-producer probe on the ordinary
DTrace timeline; old runs without that probe retain an unavailable value.

`pad-script-plan.json` preserves every requested step. `pad-script.txt` holds
actual attempts and worker status. `pad-ipmi-summary.json.script` joins them,
retaining `unobserved`/`failed` steps and unavailable clock origins explicitly.
A partial/failed script makes the run fail without hiding an existing
observation error. The worker stops at the observation boundary; module
cleanup happens after DTrace stops, so cleanup detach is not a scripted edge.

## Supervisor experiment

The following command is prepared for the local assets present during this
work. The scratch production module was rebuilt from this checkout and the
test module was compiled separately. `/private/tmp/s27-setup/qemu-offline.py`
removes `run.sh`'s networking options and explicitly adds **`-nic none`**,
using the installed vhost QEMU by default. Preserve that option if replacing
the private wrapper: removing only explicit NICs allows QEMU's default NIC.
All output is private and the base image/providers remain snapshots.

```sh
MAKEOBJDIRPREFIX=/private/tmp/s27-setup/obj \
QEMU=/private/tmp/s27-setup/qemu-offline.py SMP=8 MEM=4G \
python3.14 tests/orbis/syscore_explore.py --private-lock \
  --out /private/tmp/s27-setup/s24 run --label setup-pad-r1 \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /private/tmp/s27-setup/module/orbis.ko \
  --pad-module /private/tmp/s27-setup/s24_pad_test.ko \
  --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /private/tmp/s27-setup/frames \
  --opgpu-frame-interval-ms 1000 --wait 300 \
  --pad-script '60:attach,70:press:ps,71:release:ps,90:press:cross,91:release:cross,110:press:down,111:release:down,130:press:circle,131:release:circle,150:detach,160:attach,170:press:ps,171:release:ps'
```

Rebuild the test module if scratch artifacts are removed; this does not run
the normal image builder or change FreeBSD sources:

```sh
python3.14 - <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, 'tests/orbis')
import build
out = Path('/private/tmp/s27-setup')
out.mkdir(parents=True, exist_ok=True)
print(build.build_hid_state_module('/opt/homebrew/opt/llvm/bin/clang',
    '/opt/homebrew/opt/lld/bin/ld.lld', str(out), name='s24_pad_test'))
PY
```

Inspect these outcomes in order:

* `script.complete` must be true; every step must be `applied` with `rc=0`.
  Use `trace_ms` for causal windows. `status=ok` means the experiment and
  cleanup completed, not that original setup accepted the controller.
* SysCore's Mbus open should succeed. At attach/detach/reconnect expect
  successful **48-byte reads** and attach info ioctl `0xc0288c01`, bus 1,
  selector 0. Button-only steps should not add topology reads. Check
  `mbus_controls`, `operations`, copy extents, diagnostics and drop counts.
* Look for changed `SceMbusIpc` method results/notifications around discovery
  and subsequent methods 07/08/1d/28/29. Original services still own replies.
  Newly reached HID registration/report/metadata errors are valuable blockers,
  not permission to widen accepted requests. Successful idle queries prove
  shared presence/state only.
* Compare private frame sequences before attach, after neutral attach, after
  PS down/up, then cross/D-pad/circle and reconnect. Passing acceptance means
  an original page transition correlated with the required input and working
  navigation/release on the next page. A static connect page with applied
  script steps is an input-consumer gap, not a renderer or scheduler success.

Use fresh labels/output directories for controls: omit both pad options for
no-pad; use only `60:attach` for neutral; compare attached press-only with
attached press/release for PS-edge behavior. An unattached PS command is
intentionally invalid. Do not reuse mutated partition state between controls.

## Validation and handoff

Artifacts are in `/private/tmp/s27-setup/`:

* Focused parser/runner/observer tests: **62 passed**.
* Full `tests/orbis` host suite: **788 tests, OK, 10 skipped** (114.8 s),
  `orbis-tests.log`.
* Real FreeBSD-header compile/link of `s24_pad_test.ko`: **PASS**, with
  `-Wall -Wextra -Werror`. Direct scratch production build: **65 sources
  compiled, orbis.ko linked**, `module-build.log` and `module/compile.json`.
* Local QEMU KLD check: prison0 state, foreign-jid/unsupported-mask/detached
  button refusal, jailed/unprivileged write refusal, the existing Orbis
  `hid_pad` idle/exec tests, generated PS/cross/release/detach schedule,
  unload endpoint removal and reload. This uses authored probes, not original
  Sony services. **PASS**, `vm-test.log` and `vm-console.log`; final run
  explicitly disables default networking and shows only loopback.
* Shell syntax, Python compilation, tracked diff and new-file whitespace:
  **PASS**. Focused tests were rerun after the final runner adjustment.

The initial local VM check reused a launcher that removed explicit networking
but allowed QEMU to create a default NIC. It was corrected with `-nic none`
and the checks repeated. No remote command or console experiment was issued.
The full merge gate remains for the supervisor; wrappers that can patch
`freebsd-src` were not run.

Beads access failed at the shared external Dolt lock (`openat LOCK: operation
not permitted`); neither a claim nor a tracker update is asserted. The Beads
skill was absent at both documented paths. No bead was closed, no commit or
push was made, and protected architecture/ADR/source/pin/patch paths were not
edited.

Proposed chapter 07 amendment for the supervisor:

> S24 has a separately loaded test-only authored pad producer, bound once to
> the exact live Sony prison and writable only by privileged native prison0
> callers. Absolute launch-relative steps and observed command results are
> retained alongside the pad/IPMI observer. The target kernel retains only
> its kernel producer API. Original setup acceptance, physical HID metadata,
> registration/report delivery and PS routing remain separate evidence gates.

## Follow-up: supervisor sp1 and the missing logical controller

2026-10-29, after supervisor commit `f5df2b0` on `s27/setup`. This section
distinguishes the observed run from the first preparation above. Production
kernel code remains unchanged.

### Run evidence and journal recovery

Private run **R** is
`/Volumes/Dane/orbkit-dev/private/s27-setup-r1/runs/sp1`.
The compressed trace decoded directly from `results.log` equals `trace.txt`.
SHA-256 metadata:

| File | Bytes | SHA-256 |
|---|---:|---|
| `results.log` | 11241500 | `00d52059ccc46506dbe8d6a6bd7a4a9ad330913682abe275ee39cb92ff6d4105` |
| `trace.txt` | 119859304 | `4949ec8e9032818b79fde28766b9895d602209c7be4a6a4af1a615c28649c6c3` |
| original `pad-ipmi-summary.json` | 24649 | `c4cd84b2b1b361c6cb03495d0d055bd1ba07445938d587aa54fb74c3fdc281c0` |

**VM-R:** `results.log:2797–2813` contains the entire authored journal:
13 successful steps, completion marker and worker result zero. Console
export also records guest exit zero and successful bounded teardown. The
host's section regex accepted only word characters; the hyphenated
`pad-script` delimiter was consequently treated as part of `stacks`. The
worker and module had executed correctly. The parser now admits hyphens;
the regression sends generated worker output through the real section
splitter, compressed trace decoder and step summarizer, including a corrupt
trace's diagnostic-export path.

Recovery is saved separately at
`/private/tmp/s27-setup-followup/recovered/{pad-script.txt,pad-ipmi-summary.json,status.txt}`.
The supervisor's originals are unchanged. All 13 recovered steps are
`applied`, all command results are zero, and submission delays are 5–83 ms.
This fixes the experiment status, not the setup acceptance result.

The clock metadata exposed another error: R's KLD session origin is 33089 ms,
while the DTrace origin is 42047 ms. The first producer journal reports
93094 ms; subtracting the DTrace origin would falsely place it at 51047 ms,
although the matching first Mbus read occurs at trace 60600 ms. These clocks
cannot be subtracted as interchangeable epochs. Old recovered steps now
have `trace_ms=null` and `trace_correlation=unavailable`. Future scripted runs
require a bounded, exact-prison FBT observation of native `sysctl` calls to
the existing `sce_hid_pad_set` API. It records entry time relative to the
same `t0` as the device observers and the producer's return error. The
summarizer correlates by ordinal and authored state, never by clock
subtraction. No new production probe or input API is introduced.

**VM-R:** aggregate observation is complete with no observer diagnostics.
SysCore performs three successful 48-byte Mbus reads, at trace 60600/150670/
160626 ms, and two successful class-1/selector-0 info queries at 60601 and
160627 ms. ShellCore has 2417 successful idle queries and ShellUI 3582.
There are no reached HID open-registration/device-info/report ioctls after
attach. The supervisor reports unchanged Mbus client methods versus no-pad.
Private PNGs `../png/f090.png` and `f300.png` were inspected: the same USB/PS
instruction page remains, with different language groups. This is consistent
with live rendering and a controller-discovery gap.

### What the DS4 device-management routines actually do

These are **READ** findings in the same fingerprinted S image, correlated
with R's observed class-1 event and the authored backend in `sce_mbus.c`.
The bounded observer does not instrument these internal userspace returns;
the internal path below is a control-flow explanation, not a claim of a new
instruction-level runtime measurement.

1. S+0x715b4 recognizes VID/PID 0x054c/0x05c4. For event usage selector 1,
   +0x71611/+0x72710 builds one usage entry. It copies info-reply u16 +28
   and +32 into public working-info +0xe8 and +0xea at +0x72723..+0x72740.
   The current backend supplies zeros for both words.
2. At +0x72355, working-info +8 is zero; type at +12 is 1 and the VID/PID
   match. The branch at +0x723d7 therefore calls **+0x4fb50**, rather than
   the ordinary device-add routine +0x4f720. This distinction is deliberate
   in the original userspace.
3. +0x4fb50 takes the existing Mbus mutex and calls **+0x61360**. Its first
   operation, +0x844c0 at callsite +0x613ff, allocates one of sixteen entries
   in a separate USB-side table and stores the decorated device identity,
   classification/usages, VID/PID and auxiliary bytes. There is no kernel
   syscall for this table insertion. With a free slot it returns zero.
   +0x61360 can also link a logical device already present by matching the
   two auxiliary bytes; thus the original code supports either arrival order.
4. After a nonnegative result, +0x72431 calls **+0x52a90** at +0x72439.
   This delegates through +0x66630 to **+0x88050**, which looks for the same
   identity in that USB-side table. The just-inserted entry yields **1**.
   The conditional at **+0x72440** then returns through +0x724fe, before
   +0x526d0/+0x52760 can notify clients. +0x7bc40 on that return path does
   no further work. Merely recognizing the USB parent does not publish a
   usable controller to ShellUI/ShellCore.

**Conclusion:** there is no evidence of a failing kernel call immediately
after the successful DS4 info reply. The parent-only event follows an
intentional userspace holding path. Changing an unmeasured reply word until
this branch happens to be avoided would bypass the original routing policy.

The relevant complementary consumer is **class 0, usage selector 4**:
S's dispatch tables at +0xb1ba8/+0xb1bec select **+0x71ddc**. On its ordinary
metadata path, +0x71e23 calls +0x537a0 → +0x5b5a0 →
`sceHidControlGetDeviceInfo` at +0x5b5cf. That is the missing
**`0x80104801`** boundary. The getter consumes the logical HID key, not the
class-1 parent's arbitrary test key or an idle selector. This branch uses
the returned type byte and identifiers to construct logical-controller
information before entering normal device management. The current producer
emits class-1 topology only; it supplies neither this complementary event nor
the supported HID metadata that it would request. SysCore never reaches
the getter in R, explaining the complete absence of new HID commands.

Pairing must also be coherent. The parent u16 at **Mbus info +28** supplies
the auxiliary byte pair at working-info +0xe8/+0xe9. The logical path takes
**HID device-info +23 into +0xe8 and +22 into +0xe9** at
S+0x71e4a..+0x71e59. The lookup at +0x88350 compares those bytes, and the
normal insertion path +0x83a60 also has an auxiliary-byte matching branch
that excludes an all-zero pair. Another branch compares the HID metadata's
u64 +8 against stored information. This establishes equality dependencies,
not the real values or hardware meanings of these fields. Zero-filled
metadata cannot be assumed to satisfy them. Capture both complete records;
do not infer identifiers from USB descriptor conventions.

The normal path +0x4f720 → +0x60c60 → +0x83a60 performs logical-device
registration; it can then invoke notification generation through +0x5d8a0
and the existing original IPMI queues. A kernel implementation must recreate
the missing topology and HID contracts and let this code run. It must not
synthesize a successful login or send invented client events.

### SysCore syscall failures after attach

Decoded `results.log`/R `trace.txt` was scanned for **all** SysCore failed
syscalls from trace 60600 ms onward. There are only:

| Failure | Count after first attach | Interpretation |
|---|---:|---|
| `orbis_evf_wait`, errno 60 (`ETIMEDOUT`) | 21 | Existing timed waits; first at 62564 ms, another event-flag wait at 65201 ms. |
| `#573`, errno 78 (`ENOSYS`) | 40 | `mdbg_call`, already missing in `contracts/orbis/syscalls.toml`; periodic pairs accompanying the timed-wait diagnostics. |

The first failures occur about two seconds after the info reply, not in its
device-management continuation (`trace.txt:210620–210636` contains the
successful read/query; first failures at 218045/218048/218050). Both failure
classes occur before attach too. No post-attach SysCore ioctl/open/copy
failure or unknown pad syscall appears. Fixing `mdbg_call` cannot be justified
as the controller-publication fix by this evidence. Normal userspace mutex
fast paths and table operations need not produce a syscall trace at all.

### Second installed-title probe round: exact contracts to capture

This is a specification for a **future owner-run installed title**, not a
console action performed here. Extend the existing `s27_pad_probe` approach:
foreground title, its actual logged-in user, one real DS4, own fds/handles,
bounded captures and watchdog. Preserve raw identities and buffers privately;
only reviewed field facts and hashes may enter OrbAtlas/repository notes.
Do not borrow SysCore/ShellCore handles, elevate credentials, set focus,
switch transport or change UserService routing to make a getter succeed.

First establish identities using original services: initialize Mbus, enumerate
the controller through the original device-info interface and capture its
256-byte public record; use `scePadOpen` for the title's actual user, normal
port/index, then `scePadReadState` and `scePadGetDeviceId`. The latter reads
the library's device key at P+0x5a00; it is not the public Mbus id. Convert the
observed public id using `sceMbusConvertToLocalDeviceId2` with bus 0 and 1,
capturing result and the full u64 output. Capture the older conversion's
low-u32 key and bus too, because SysCore sign-extends that local word when
constructing its raw info request. Reject sentinel/failed conversions and
never replace them with key zero or the VM's key one. Keep a private relation
between the public id, parent local key, logical key and Pad handle.

The core raw request list is:

| Full ioctl and fd | Exact input | Capture |
|---|---|---|
| **`0xc0288c01`**, own `/dev/mbus` fd opened O_RDWR as SysCore does | 40-byte outer record: signed local key at +0 (u64), selector **0** at +8 (u32), bus **1** at +12 for the converted DS4 parent; repeat with bus **0** and its separately converted logical key. Initialize +16..+39 to **zero**, matching SysCore's baseline input rather than treating an INOUT body as proven output-only. | All 40 bytes before/after, rc/CF/errno. Especially +28/+29, complete u16 +32, VID/PID +34/+36 and remaining bytes. Selector 0 is the reached S24 request, not proof that retail uses no other selector. If a proper own event supplies another selector, record that tuple before querying it; do not sweep selectors. |
| **`0x800c4802`**, own `/dev/hid` fd | Three u32: **`{0xffffffff, 3, 0}`**, as P+0x836/+0x83c then call +0x843. **Correction after round 2:** the implemented probe sent the first two words in reverse order; its failure does not measure this valid input. Use a distinct bounded raw-registration trial in the title; its nonnegative return is that trial's handle. | Exact outer before/after, rc/CF/errno, handle lifetime and fd relation. Keep this raw handle separate from the library's handle. |
| **`0x8030482e`**, same raw HID fd and its own valid handle | 48-byte outer: u32 handle +0; zero +4; sample pointer +8; requested count **1** +16; zero padding +20; pointers to two independent guarded u32 outputs +24/+32; flags **0** +40; zero +44. These are the ordinary P+0xfdd form. | Guarded sample arena **64 × 168 = 10752 bytes**, although requesting one sample; both u32 outputs separately before/after; entire outer; raw return/count/CF/errno. Capture all changed extents, never just the first 120 bytes. Do not label either scalar without corroboration. This establishes device-key output, discriminator, internal stride and public conversion relation. |
| **`0x80104801`**, own HID fd | 16-byte outer: actual logical device key (u32) +0; padding +4 initialized deterministically; output pointer +8. Obtain the key from the title's original Pad API or the raw read's sourced device-key output, not from the handle value. | Entire outer and **512-byte guarded nested arena**, 0xa5/0x5a trials, with changed extents. Minimum fields of interest: type byte +0, u64 +8, VID/PID +16/+18, auxiliary bytes +22/+23 and flags +36. All additional bytes and untouched regions matter. The allocation is a capture bound, not an assertion that the ioctl writes 512 bytes. |
| **`0x80104823`**, own HID fd, only once a valid same-controller key is established | Same 16-byte key/padding/output-pointer transport, as P+0x1b54. | **512-byte guarded nested arena**, outer before/after, rc/CF/errno, two fills. Calibration, zero divisors and capability/discriminator fields must be identified from actual changed extents; no neutral all-zero reply is justified. |
| **`0x80084803`**, same raw HID fd | Two u32 **`{3, raw_handle}`**. | Close only the raw registration created by the probe, once. Capture rc/CF/errno. Close the library handle through `scePadClose`, not this raw path. |

For every ioctl record entry/completion time, outer identity/size, distinct
nested allocation addresses and capacities, before/after bytes, guard status,
raw return and CF, and captured errno without replacing successful results
with stale errno. Use the existing 512-byte guarded technique for metadata
and a separately allocated, page-rounded 10752-byte sample arena with guards
for reports. Two-fill tests establish written extents, not field meanings.
If a guard changes unexpectedly, stop and retain the failed trial rather
than running further calls on corrupted state.

For the library comparison and possible subsequent setup controls, also
capture **`0x8010480e`** with outer `{own_pad_handle, padding, output_pointer}`
and a guarded **64-byte** controller-information output (P+0x374c), plus
**`0x8010480f`** with output pointer at +0, selector **3** at +8, padding at
+12 and an **8-byte** nested counter. The idle selector is not a handle.
These do not replace the essential parent/child info and raw report captures.
`0x80204829` belongs to the distinct direct-data helper, not the reached
ReadState path; it is not a prerequisite for this round. No Mbus property,
suspend/power command, HID connect/disconnect control, focus or privilege
setter is added to this probe list solely because its number is known.

Run bounded neutral, individual cross/circle/D-pad press/release, then PS
press/release stages; hold edges long enough to observe several samples.
Capture raw and public Pad state together, button word, connection/type and
timestamps. A foreground title may not receive PS because the system consumes
it: record that outcome instead of declaring the mask or hardware absent.
Record whether the original metadata says wired; a cable alone does not
establish the active transport. Repeat neutral and one edge after an
owner-directed detach/reconnect using the new valid identities/handles.

The probe also needs its **own** Mbus subscription/receive queue and public
device-info snapshots before/after reconnect, retaining the full 48-byte
**IPMI notification** records and callback ordering privately. This can
establish original client publication, identity relationships and ordering;
it does **not** automatically establish raw `/dev/mbus` topology bytes. Raw
device open/ioctl denial is a result, not permission to bypass access checks.
Do not drain the raw device stream until reader isolation is independently
established. If the installed title cannot observe the raw class/status/key/
selector/usage event tuple, that fact remains open and needs separately
authorized userspace observation; public IPMI data must not be relabeled as
the kernel event record.

The facts needed before the next kernel implementation are therefore:
**(a)** logical-controller event class/usage/key/selector and its relationship
to the parent; **(b)** real Mbus +28/+29 and HID +23/+22 pairing values and
their lifetime across reconnect; **(c)** full valid HID metadata/type/flags
and the u64 +8 comparison field; **(d)** handle/fd/device-key lifecycle;
**(e)** report discriminator/scalar outputs, complete sample/calibration
extents and PS behavior. Userspace inspection supplies consumers of these
fields, but R supplies no successful real-device payloads. No production
kernel change is fully sourced by the current evidence.

### Follow-up validation

Artifacts under `/private/tmp/s27-setup-followup/`:

* Focused parser/runner/observer tests: **64 passed**, `focused-tests.log`.
* Complete Orbis host suite: **790 tests, OK, 10 skipped** (116.5 s),
  `orbis-tests.log`.
* The new producer fragment compiled and ran against guest kernel CTF:
  six authored states, six matching producer returns with error zero and
  timestamps on the DTrace timeline, `vm-results.log`; guest exit zero in
  `vm-test.log`. QEMU used explicit `-nic none`, with only loopback present.
  A whole-observer compile attempt on the older scratch module was blocked
  by its missing `ipmi_request` CTF definition; this is distinct from the
  successfully compiled and executed new fragment. Full composition also
  passed the host pointer-type check with pad scripting enabled.

No new original-service VM run or console probe is claimed by this follow-up.
The supervisor's R artifacts were read only. Beads remains unavailable at
the external Dolt lock; no issue closure, commit, push, architecture/ADR edit
or protected-path modification was performed.

## Round 2: measured metadata and the logical-HID slice

2026-10-29 · `op-hdt.6`. **MEASURED-R2** below means the owner's installed
11.00 title with the real DS4, not an agent-run console experiment.
Private evidence is `s27-run2-20261029-1257/ps4-20261029-130830/s27-pad-probe.log`
and the parent's `ps4-klog-20261029-125738.log`; `facts-file.txt` is the
existing aggregate. The file contains all 11 completed phases and the final
measurement checkpoint. Its missing `run.end` is intentional: that receipt
is emitted to klog after the result file is closed. Parsing the result file
with **only that final receipt** appended passes `read_records` and
`validate_measurements`; concatenating both complete logs would duplicate
sequences. Reassembly has no errors and all metadata guards are intact.
No raw capture, physical identity, handle, address or user ID is recorded here.

Each of the three getters has **40 successful captures**: two fills at both
before/after checkpoints in each of ten phases. All successful 64-byte info
records are identical, and all successful 42-byte calibration records are
identical, including `initial_neutral`, every button phase, `reconnect` and
`reconnect_cross`. The 512-byte metadata arenas retain the fill beyond their
written extents. Controller-info's arena is only 64 bytes, so its unchanged
external guards establish its bound. These are written extents, not just
counts of bytes differing from a particular fill.

**Detach is a gap, not a negative metadata measurement:** Pad no longer
provides a valid same-controller key/handle at those checkpoints, and the
probe skips the getters. No detached info/calibration reply or retail errno
for a stale key was captured. Stability on reconnect concerns this controller
in this run, not a general allocation/reuse contract.

### Field facts: info and controller info

**MEASURED-R2:** `0x80104801` and `0x8010480e` return the **same 64-byte
record**, despite their different inputs: logical key versus Pad registration
handle. Every successful `scePadGetDeviceId` writes exactly four bytes;
that key is stable across the ten successful phases, equals **info u32 +4**,
and matches the input of both `0x80104801` and `0x80104823`. Its actual value
is withheld. It is neither the info u64 +8 nor the registration handle.

| Record offset / type | MEASURED-R2 fact | READ consumer / limit |
|---|---|---|
| +0 u8 | Type **1** in every successful capture. | P+0x1b04..+0x1b0a admits types 0/1 to the common calibration path; type 2 has a different branch. S+0x71ddc logical-device handler classifies this field. This alone does not establish USB versus Bluetooth transport. |
| +1..+3 | Written zero. | No further meaning established. |
| +4 u32 | Stable same-controller Pad device key, value withheld. | P+0x3943..+0x3950 reads this field from controller-info and refreshes metadata if the cached key changes. |
| +8 u64 | Stable, nonzero device identity; physical value withheld. | SysCore compares it with stored logical-device information. It is distinct from the +4 key. Treat the MAC-like identity as private. |
| +16 / +18 u16 | Sony DS4 **0x054c / 0x05c4**. | Original VID/PID classification and Pad capability paths. |
| +20 u16 | **0x0100**. | Opaque detail/revision meaning remains OPEN. |
| +22 / +23 u8 | **0 / 0**, stable even on reconnect. | S+0x71e4a..+0x71e59 puts +23/+22 into working-info +0xe8/+0xe9, compared with parent Mbus +28/+29. The nonzero-pair insertion branch does not admit an all-zero pair. |
| +24..+35 | Written zero. | Reserved/unknown. |
| +36 u32 | Flags **0x1b7**; bit 0 is set. | P+0x1af9 tests bit 0 before initializing calibration; other flag meanings remain OPEN. |
| +40 u32 | **0x81000000**. | Opaque detail; no identity or capability interpretation inferred. |
| +44..+51 | Written zero. | Reserved/unknown. |
| +52 u32 | **4486**. | P+0x3909..+0x391a divides by 100 to form the public touch density, **44.86**. |
| +56 / +58 u16 | **1920 / 942**. | P+0x391f..+0x392e copies touch dimensions. These are controller coordinates, not framebuffer dimensions. |
| +60 / +61 u8 | **13 / 13**. | P+0x3933..+0x393f copies the two stick deadzones. |
| +62..+63 | Written zero. | Reserved/unknown. |

The parent Mbus record was **not measured**: title-side `/dev/mbus` open
fails with syscall errno **2 / ENOENT** (wrapper rc -1; raw syscall rc 2,
CF 1). `sceMbusGetDeviceInfoByCondition_` returns **0x809b0080** in all 44
trials. The title receives no notifications on its own subscription. These
facts establish neither an empty system topology nor the parent's pairing
bytes. In particular, do not relabel the measured zero HID pair as a
measured nonzero USB pair or force a wired classification from cable insertion.

### Field facts: 42-byte calibration

**MEASURED-R2 + READ:** the record consists of 21 little-endian 16-bit
words. The interpreted arithmetic below is from P+0x79d0 and +0x89b0 in the
same fingerprinted userspace Pad image, not from a USB format or retail kernel.
Unit-specific endpoint/bias/coefficient values are withheld rather than
replaying the owner's factory fingerprint.

| Offsets | READ use | MEASURED-R2 consistency |
|---|---|---|
| +0/+2/+4 signed16 | Three gyro biases, subtracted from axis endpoints. | Stable signs (-,+,+), each magnitude below 100; endpoints have much larger magnitudes. |
| +6/+8/+10 signed16 | Three positive gyro endpoints. | Positive, above the corresponding biases; stable. |
| +12/+14/+16 signed16 | Three negative gyro endpoints. | Negative, below the corresponding biases; stable. |
| +18/+20 signed16 | Positive/negative calibration speed magnitudes. P+0x89b0 checks both nonzero and divides positive endpoint distances by +18. P+0x7a8c adds the two magnitudes for the other initializer. | Both **540**; stable, nonzero. |
| +22/+24/+26 signed16 | Positive accelerometer endpoints. | Positive and stable. |
| +28/+30/+32 signed16 | Negative accelerometer endpoints. P+0x7a99..+0x7bb1 uses sums of absolute endpoint magnitudes as divisors and derives offsets. | Negative and stable; all axis spans nonzero. |
| +34 signed16 | Conditional scalar, divided by 100 at P+0x7bfc when the alternate initialization argument is nonzero. | Stable negative value, equal to +32 in this run; physical meaning OPEN. |
| +36/+38/+40 signed16 | Triplet divided by 100 at P+0x7bba..+0x7bf0. | Stable signs (-,+,+); physical meaning OPEN. |

The valid calibration has nonzero speeds and nonzero gyro/accelerometer
spans; all-zero success would invalidate the consumer's division/enable
logic. No motion sample format or raw report discriminator follows from
this metadata capture.

### Registration error: correction to the original source reading

**MEASURED-R2:** all eleven raw `0x800c4802` trials with
`{3, 0xffffffff, 0}` return **0x803b000a**, CF **0**, captured errno **0**.
This is a negative HID subsystem status in RAX, not a positive handle, Unix
errno 10, a carry-set syscall failure, or a measured authorization denial.
Consequently there is no owned raw handle, every raw read is skipped with
`raw_handle_unavailable`, and **no `0x8030482e` capture exists**. The public
library's successful open/read does not fill that evidence gap.

**READ correction:** at P+0x821..+0x83c, the ordinary `scePadOpen` caller
stores device sentinel **-1 at +0**, Pad class **3 at +4**, and **0 at +8**,
then calls the registration ioctl at +0x843. The earlier note/probe reversed
its first two words. Independent corroboration: the 11.00 userspace Keyboard
caller at +0x45c..+0x47e has the same sentinel-first form with class **1**
(`system/common/lib/libSceKeyboard.sprx`, SHA-256
`a9cea7d71d2f2f43fb4dfa136fef9fec4372d010f8eccd2169986045469dd0bf`).
The measured rejected request therefore puts an invalid all-ones value in
the class position. **Inference:** the error is consistent with rejecting
that malformed argument/class; the exact symbolic name of 0x803b000a is not
established by these callers. It does not prove that valid raw registration
on an owned fd is prohibited or that a second open is forbidden. A future
owner-run probe must correct the tuple before claiming a valid-registration
measurement. The installed round-2 source/capture is not retroactively changed.

Other results retained: all 11 phases run; `scePadOpen`/`scePadReadState`
succeed, PS **0x80000000** reaches the title and `reconnect_cross` works.
Idle `0x8010480f` writes eight bytes; `scePadGetDeviceId` writes four.
Neither observation sources a raw report, focused system PS delivery or login.

### Implemented virtual policy and remaining errors

The production Mbus subscription now enqueues **class 1 / usage 1 / key 1**
USB parent and **class 0 / usage 4 / key 2** logical controller together at
attach, detach and late attached open. Both retain selector 0. One lock
protects each pair, including replacement after queue overflow; the existing
64-record bound now holds 32 complete transitions. Only attachment changes
produce records. SysCore's original logical-device handler performs metadata
lookup, pairing and client publication; the kernel does not manufacture IPMI
notifications or user bindings.

`0x80104801`/`0x80104823` admit exactly synthetic logical key **2** in the
same prison, returning exactly **64/42** nested bytes. Unknown/absent keys
return ASSUMED ENODEV without output; invalid nested destinations return
EFAULT. Outer padding is ignored. Type, safe scalar fields and reserved bytes
follow the measured record. Identity u64 +8 is ASSUMED **0x020000000001**.
HID +22/+23 is ASSUMED **0x12/0x34**, paired with parent Mbus u16 +28
**0x1234**; this explicitly differs from retail's measured zero HID pair.
The actual USB association and active transport remain unmeasured. Synthetic
factory data uses zero biases, symmetric +/-8192 gyro/accel endpoints, speed
magnitudes 540 and four zero trailing words. It preserves the sourced layout
and nonzero divisors without copying this controller's factory calibration.

To answer `0x8010480e` through its **handle** input, the minimal ordinary
registration form `{-1,3,0}` is admitted. The input and return channel are
READ; allocation/lifetime policy is **ASSUMED**: 16 registrations per cdevpriv,
positive module-lifetime non-reused handles above 0x10000 bounded by INT32_MAX,
EMFILE at exhaustion, no attachment prerequisite, dup shares, independent
opens cannot borrow, exec/exit/final close revoke, physical detach/reconnect
preserves the registration. `0x80084803` takes `{3,handle}`; malformed selector
is EINVAL, stale/foreign handle EBADF. Controller-info resolves an owned live
handle to the same 64-byte logical record, with ENODEV while absent. These
are deliberately limited virtual policies, not claimed retail handle laws.

`0x8030482e` stays on the existing unsupported ENOTTY/diagnostic path,
untouched. Alternate registration forms, physical reports, Mbus class-0 info,
properties, power, battery, spark and name remain errors. Synthetic metadata
and handle allocation are not evidence of setup acceptance. A successful
`scePadOpen` can still encounter missing Mbus binding or raw sample delivery.
See `contracts/orbis/devices.toml` for the explicit admitted subset.

### S24 verification command and publication evidence

After building from this checkout, use the scratch module/test KLD below and
fresh snapshot output/partition state. The offline wrapper explicitly adds
`-nic none`; it is the same local wrapper described earlier. Run this as a
supervisor experiment; this task does not contact the console or network.

```sh
MAKEOBJDIRPREFIX=/private/tmp/s27-logical/obj \
QEMU=/private/tmp/s27-setup/qemu-offline.py SMP=8 MEM=4G \
python3.14 tests/orbis/syscore_explore.py --private-lock \
  --out /private/tmp/s27-logical/s24 run --label setup-logical-hid-r2 \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /private/tmp/s27-logical/module/orbis.ko \
  --pad-module /private/tmp/s27-logical/iso/s24_pad_test.ko \
  --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /private/tmp/s27-logical/frames \
  --opgpu-frame-interval-ms 1000 --wait 300 \
  --pad-script '60:attach,70:press:ps,71:release:ps,90:press:cross,91:release:cross,150:detach,160:attach,170:press:ps,171:release:ps'
```

In `pad-ipmi-summary.json`, inspect:

* `script.complete=true`, all steps applied with rc 0 and matched producer
  `trace_ms`; `aggregation_tail_complete=true`, diagnostics/drop counts clean.
* `operations`: two successful 48-byte Mbus reads per attach/detach/reconnect,
  rather than the previous parent's single record; no topology from button
  edges. `mbus_controls`: successful parent class-1 info. Newly reached
  SysCore `hid ioctl 0x80104801` should succeed, with `copies`/`copy_counts`
  showing the 64-byte nested output. Calibration need not be queried by this
  discovery path; it is a later Pad-library dependency.
* `ipmi`, `ipmi_calls` and `ipmi_queues`: compare against fresh no-pad and
  neutral-attach controls around attach/detach/reconnect. Look for **SysCore
  publication through the original `SceMbusIpc` queues and delivery to the
  original ShellCore/ShellUI clients**, changed initial/event drain behavior
  (methods 29/2a), and successful nonempty enumeration/info handling
  (28/1d) where reached. Keep syscall errno separate from server method result.
  A method count, result zero or wake alone does not prove a pad was published:
  correlate queue delivery and original consumer follow-up in the private
  trace. Summaries intentionally contain no device IDs or notification payloads.
* Record the first newly reached failing HID/Mbus operation. Registration,
  bindings and `0x8030482e` may become the next blocker. A static connect page
  with metadata success is still incomplete setup; page navigation, releases
  and reconnect require original consumer evidence. No full-service S24
  publication/acceptance result is claimed by the authored guest tests below.

### Validation and supervisor handoff

* Full `tests/orbis` host suite: **790 tests, OK, 10 skipped** (126.2 s),
  `/private/tmp/s27-logical/orbis-tests.log`. Focused HID/Mbus suites were
  rerun after the final test additions: **6 + 4 tests, OK**. The host handlers
  run under ASan/UBSan and cover two fills, exact copy extents, key/handle
  separation, capacity, stale/foreign registrations, reconnect, independent
  queues, overflow during copy and jail/process-image isolation.
* Contract suite: **117 tests, OK**; `contracts.py check` passes against the
  local pinned stores/fixtures. No remote store or network access used.
* Real FreeBSD-header production build: **65 sources compiled and orbis.ko
  linked**, `-Wall -Wextra -Werror` through the existing build flags, with
  private compilation commands and log in `/private/tmp/s27-logical/module/`
  and `module-build.log`. Guest binaries and test KLDs compile/link too.
* Offline QEMU scratch-image guest run: **PASS, guest rc 0**,
  `/private/tmp/s27-logical/vm-reconnect-{results,console,test}.log`.
  The revised personality is preloaded before native ELF startup. Only `lo0`
  exists (`-nic none`). The real guest syscall path returns positive
  registration handles, copies metadata within its guards, enforces fd
  ownership and nested faults, and preserves exec/native isolation. Mbus
  checks cover paired attach, late open, detach, **same-jail reconnect** with
  stable HID metadata, final detach, kqueue readiness and interrupted reads.
  These are authored ABI tests, not an original-service publication result.
* `git diff --check` passes. A private comparison found no measured identity
  or device-key literals in the diff. Factory calibration bytes were not
  copied; the synthetic values are documented separately above.

Changes are confined to `sce_hid.{c,h}`, `sce_mbus.c`, device contracts, this
note, host HID/Mbus cases/shim and guest HID/Mbus probes/harness. The installed
probe and raw sample path remain unchanged. No retail Sony kernel was read,
no console/network contacted, no architecture/ADR/pin/patch/FreeBSD source
edited, no commit or push made. Beads show/update attempts fail at the shared
external Dolt lock (`openat LOCK: operation not permitted`); no tracker update
or bead closure is asserted.

Proposed chapter 07 amendment for the supervisor (not applied here):

> The authored pad's Mbus discovery emits a USB parent and complementary
> logical HID record. Their nonzero pairing bytes and device identity are
> explicitly synthetic; the nested 64-byte info and 42-byte calibration
> layouts are measured on 11.00 userspace. Bounded descriptor-owned Pad
> registrations support handle-based controller info under an explicit
> virtual lifetime policy. Raw report delivery, service publication and
> original setup acceptance remain independent evidence gates.

## Supervisor sp2: device publication works; Pad port connection blocks open

2026-10-29 · `op-hdt.6` · baseline supervisor commit `099d6cd` on
`s27/setup` (supervisor reports gate **316/316** for that slice).
**VM-sp2** is `/Volumes/Dane/orbkit-dev/private/s27-setup-r2/runs/sp2`:
`pad-ipmi-summary.json`, `trace.txt`, `results.log`, `console.log`; frames
are in the parent's `frames/`. The supervisor reports the setup page remains
unchanged. This section describes analysis of that run and subsequent authored
host/guest tests, not a new original-service S24 result.

The script has nine applied steps, every rc and producer error zero, with
correlated producer times. Aggregation tail is complete and diagnostics are
empty. Six successful 48-byte Mbus reads establish delivery of the two-record
attach/detach/reconnect stream. SysCore now reaches `0x80104801` twice, both
successful. ShellUI's `ScePsP:CtrlScanner` obtains two distinct registration
handles, closes each, and queries logical info successfully. **Original
service publication is no longer just an expectation:** aggregate
`SceMbusIpc` method `0xce11001d` has eight successes; `0xce110028` has eight
results of **1** and 29 results of **0**. The raw bounded `ipmi_calls` section
captures only an early subset; use `ipmi` for those full-run counts.

### First failed scanner open, with causal ordering

**VM-sp2:** at trace **60933 ms**, the scanner successfully registers a Pad
handle, then sends method **`0xce110008`**. At **60935 ms**, SysCore's
`SceMbusIpcDispatche` issues **`0x80084805`**, which fails ENOTTY. At
**60936 ms** the original server returns method result **`0x809b00ff`**;
at **60937–60938 ms** the scanner unregisters its handle. The same sequence
recurs after reconnect. No `0x8030482e` is reached. Private `results.log`
lines 4667–4675 also show that ADD notification reached the scanner and that
`scePadDeviceOpen` failed. No private handles, process IDs, user IDs or
notification payloads are copied here.

**READ:** P's `scePadDeviceOpen` at +0x5180 calls
`sceMbusAddHandleByDeviceId` at +0x5426. A negative result selects
+0x5435..+0x5462, preserving the error while unregistering the handle;
thus the close is failed-open cleanup, not evidence of a working input reader.
M+0x37c0 obtains the caller PID and delegates to +0x7f0, which sends method
08 at +0x848. Its 32-byte request carries library type at +0, registration
handle +4, public device ID +8, two port/index scalars +16/+20, another scalar
+24 and caller PID +28. P supplies Pad library type **0**, port type **2**
on the observed device-open path and zero for the last scalar. The method
result is separate from IPMI syscall errno and propagates back to P.

The inspected server add-by-device handler family includes
S+0x7bd50 → +0x48360 and S+0x7bfc0 → +0x4a460; the latter validates the
request's PID against the original session before processing it. The port
allocation path +0x5f0c0 calls +0x60860 at +0x5f242 and propagates a negative
backend result. The original error table at S+0xadb50 maps backend **-1**
to **0x809b00ff** (for example at +0x4841e..+0x48430 and
+0x4a5da..+0x4a5f8). This is a generic translated backend failure, not a
new missing IPMI primitive. The VM ordering identifies which backend fails
in this run; no instruction-level measurement of those internal functions
is claimed.

### Each newly reached failure: transport, consumer and disposition

The existing P/M/S/I fingerprints and address convention above apply.
Additional **H** is `system/common/lib/libSceHidControl.sprx` from 11.00,
SHA-256 `9a2b08ce90b9869f6fcac6eff5f44ea08f7fc8ba5e343085815f8affb8b8e761`.
Only decrypted userspace was inspected; private listings remain under
`/private/tmp/s27-routing/` and the earlier `/private/tmp/s27-setup/`.

| Failure in sp2 | READ transport and caller | Setup implication / implementation |
|---|---|---|
| HID **0x80084805**, ENOTTY twice | H+0x150/+0x17b..+0x18e and P+0x55b0/+0x55e4 send **two u32**, logical key +0 and **encoded port +4**. S+0x5b1d0 forwards the key and port to H at +0x5b214. | **Reached open gate:** its negative result propagates through the original service and aborts scanner open. Implement the sourced Pad port family with explicit virtual state/validation below. |
| HID **0x80084806**, ENOTTY twice | H+0x1b0/+0x1db..+0x1ee and P+0x5610/+0x5644 use the same two-word layout. S+0x5b228 is the disconnect half of the same backend. The run has one IPC-dispatch call and one Kmod-event call at physical detach. | Removal/cleanup companion, not a button getter. Implement idempotent route removal, including after physical detach. Do not make it unplug the authored device. |
| HID **0x8010480c**, ENODEV 24 times | H+0x490/+0x4c0..+0x4db sends **key u32 +0, subtype 1 +4, nested pointer +8**. S+0x5b680/+0x5b6af forwards the device key; the private diagnostics confirm it is the valid synthetic logical key. S+0x82713..+0x82720 consumes **nested u32 +0 and u8 +4**. | **No open gate on this path:** failure branches to +0x82728, supplies **5/0**, fills ordinary info and returns zero at +0x826d6. The complete nested written extent and successful battery enum/flags remain OPEN. Keep ENODEV with untouched output even for an attached valid key, rather than invent an eight-byte battery reply from the caller's stack reservation. |
| HID **0x80084827**, ENOTTY three times | P+0x5810/+0x584f..+0x5864 is `scePadDisableVibration`: key u32 +0 and **zero-extended u8 argument in u32 +4**, total eight bytes. I+0x1881e4 converts a public Mbus ID to **bus-0 local key**, then +0x1881f4 calls P. It is not a Pad-handle query. | **No setup predicate established:** I+0x179056 and +0x179296 ignore the return and continue their device loops; +0x1a1fc7 also continues to success. Implement stored boolean disable policy for the synthetic device, without claiming rumble/output support. |
| Mbus **0xc0288c01**, bus 0 / selector 0, ENOTTY twice | S+0x70371..+0x70398 sends the familiar **40-byte INOUT** envelope: sign-extended low local key at +0, selector +8, class +12. Logical discovery still follows its failure: +0x703a5 prints, +0x70fbf resumes dispatch, and the class-0/usage-4 branch +0x71ddc obtains **HID** metadata at +0x71e23. | **Not the observed publication/open gate.** The full class-0 info body remains unsourced; the retail title never opened Mbus. Retain ENOTTY and preserve the input, including for the valid logical key. Do not copy the USB-parent descriptor into a different class merely to suppress a diagnostic. |
| Mbus IPMI **0xce110008**, **0x809b00ff** twice | P+0x5426 → M+0x37c0/+0x7f0/+0x848, failed-open cleanup described above; original server translates its backend failure. | **Consequence of the port-connect failure in sp2**, not a kernel IPMI method to synthesize. Keep the original server responsible for replies, routing and user/handle binding. After fixing the reached port request, follow the next backend operation rather than returning a canned method success. |

The Mbus diagnostic about `getAttachDeviceUsbPortInfo` is also present in
sp2 before logical-device publication succeeds. Parent detail words and USB
port properties remain synthetic/OPEN; the present evidence does not make
that warning a reason to bypass original discovery policy.

### Encoded ports and the implemented virtual state

**READ:** a port is neither selector 3 nor a registration handle. S+0x46a80's
Pad library/type tables map library **0**, port type **2** through
+0x46ba0 to usage mask **0x1000000**. The type-2 branch at +0x6b8c4..+0x6b8df
ORs **0x10020000** with a slot returned by +0x6d280. That allocator checks
24 entries and returns **0..23** (+0x6d3c4 is the final slot), giving the
admitted family **0x10020000..0x10020017**. Standard Pad type 0 instead
maps to mask 0x100000, whose +0x6b803 branch uses 0x10000000; that distinct
family is not the scanner's observed type-2 path and remains unadmitted.
The +0x60860 dispatch passes the encoded result through the default HID vtable: relocated slot S+0xd4a88
is +0x5b1d0, called through vtable +0x10 at +0x60b5e. Other port families
in the same allocator are for other device paths and remain unadmitted.

**ASSUMED virtual policy:** only existing system profiles may mutate these
shared physical-device controls. Titles return EPERM; native/cross-prison/
process-image access retains the existing driver gates. Only synthetic key
`SCE_HID_PAD_KEY` is accepted; a parent/unknown key returns ENODEV. Invalid
port family/range or disable value outside **0/1** returns EINVAL. These are
virtual errno/authorization choices, not retail measurements.

Each exact-jail domain stores 24 route bits for its sole logical pad and
one vibration-disable bit. Connect requires attachment and sets only the
requested route. Disconnect clears that route idempotently, even after the
producer has detached. Disable/enable vibration requires attachment and
changes only that policy bit. The state is shared across independent system
fds and survives their close/image exit. Button changes preserve it;
physical detach clears it and reconnect starts clear. The same domain mutex
serializes controls with physical state changes and callbacks. Control calls
do not increment sample history or generate Mbus events. There is no new
producer, device feed, getter, actuator or user-assignment shortcut.

The remaining handle backend is distinct: H+0x210/+0x23b..+0x251 transports
**three u32** for **0x800c480a**; H+0x270/+0x29b..+0x2b5 transports two u32
plus trailing -1 for **0x800c480b**. S+0x5b240 calls the connect helper at
+0x5b294 after deriving a target handle from a caller record at +0x58d20.
These controls must eventually connect a target process's registration to a
port; the present descriptor-owned metadata registrations do not implement
that cross-process association. Their lifetime, validation and authorization
are not measured here, so they remain ENOTTY. The source table plus their
possible next reachability does not justify marking them complete. Raw
**0x8030482e** remains untouched and unsupported.

### Next S24 expectation

Use the earlier full S24 command with fresh label **`setup-pad-routing-r3`**,
output root **`/private/tmp/s27-routing/s24`**, module
**`/private/tmp/s27-routing/module/orbis.ko`**, test KLD
**`/private/tmp/s27-routing/iso/s24_pad_test.ko`**, and frames under
**`/private/tmp/s27-routing/frames`**. Retain the existing offline QEMU
wrapper (`-nic none`) and the same nine-step `--pad-script` for comparison.
These artifacts are built locally; the command is for the supervisor to run.

Expect the same successful script/topology/HID metadata and original service
enumeration as sp2. In `pad-ipmi-summary.json.operations`, the reached Pad
**0x80084805/06** should return zero, and ShellUI's **0x80084827** should
return zero while attached. The driver still refuses unknown port families
and all title attempts; do not broaden an EINVAL without recording the
actual newly reached form privately and sourcing it.

For the causal acceptance test, examine `ipmi` (complete aggregates) and the
private trace around method **0xce110008**. The observed 05 failure should
be gone. The next failure may be **0x800c480a** handle connection, another
original-service operation, or a later state read; method 08 is **not yet
promised to succeed**. If 08 still returns 0x809b00ff, find its newly reached
backend error instead of assuming it is the same cause. A scanner handle
that remains live followed by **0x8010480e**, **0x80104823** and eventually
**0x8030482e** would establish further progress; sample reads will still fail
until their full record/scalar contract is sourced.

The 24 battery errors and class-0 Mbus errors may persist intentionally;
they are not the disappearance criteria for this slice. A page transition
is not predicted from port control alone, since no original raw button
reader has executed yet. Keep publication, successful scanner open, actual
sample consumption and setup navigation as separate observations.

The complete comparison command is:

```sh
MAKEOBJDIRPREFIX=/private/tmp/s27-routing/obj \
QEMU=/private/tmp/s27-setup/qemu-offline.py SMP=8 MEM=4G \
python3.14 tests/orbis/syscore_explore.py --private-lock \
  --out /private/tmp/s27-routing/s24 run --label setup-pad-routing-r3 \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /private/tmp/s27-routing/module/orbis.ko \
  --pad-module /private/tmp/s27-routing/iso/s24_pad_test.ko \
  --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /private/tmp/s27-routing/frames \
  --opgpu-frame-interval-ms 1000 --wait 300 \
  --pad-script '60:attach,70:press:ps,71:release:ps,90:press:cross,91:release:cross,150:detach,160:attach,170:press:ps,171:release:ps'
```

### sp2 follow-up validation and handoff

Final validation uses the dedicated type-2 family **0x10020000**, with
independent literal guest/host ABI checks and explicit refusal of the distinct
standard-Pad base **0x10000000**. These checks accompany the decoded userspace
library/type jump tables and allocator branches above; sharing a macro between
implementation and tests alone would not distinguish the two families.

* Full host suite: **790 tests, OK, 10 skipped**, 118.1 s,
  `/private/tmp/s27-routing/orbis-final-tests.log`. The production HID/Mbus
  handlers execute under ASan/UBSan. New cases verify all 24 dedicated-port
  slots, duplicates, exact input preservation, malformed keys/families/values,
  title and cross-jail refusal, state shared across independent fds, button
  changes preserving controls and physical detach/reconnect clearing them.
  Attached valid-key battery and class-0 Mbus queries retain their unsourced
  errors and untouched output.
* Contract suite: **117 tests, OK**, `contracts-final-tests.log`;
  `contracts.py check`: **PASS**, `contracts-final-check.log`.
* Production build against real FreeBSD headers: **65 sources compiled and
  orbis.ko linked**, `module-build.log` and `module/compile.json`. This uses
  the existing warning/error flags and generated local headers without
  modifying FreeBSD sources or running the protected build/patch wrappers.
* Offline scratch guest: **PASS, rc 0**, `vm-final-test.log`,
  `vm-final-results.log`, `vm-final-console.log`. The revised personality is
  preloaded; QEMU has `-nic none`, and only `lo0` exists. The authored probe
  also runs through the existing system-profile fixture path, refusing to
  overwrite any existing file and removing its own fixture on exit. Guest
  checks cover accepted port/vibration controls, the dedicated/standard family
  distinction, invalid input and pointer faults, denied title controls, and
  the retained battery/class-0 Mbus errors. Existing metadata, exec/native,
  Mbus readiness and same-jail detach/reconnect checks still pass.
* Shell syntax and `git diff --check`: **PASS**. No firmware bytes/listings,
  physical identities, raw handles, process IDs or user IDs were added to git.

Changed production files are `kernel/sys/compat/sce/sce_hid.c` and
`sce_hid.h`. Also changed: `contracts/orbis/devices.toml`, this note,
`tests/orbis/host/{hid,mbus}.c`, `tests/orbis/images/{hid,hid_pad,mbus}.c`
and `tests/orbis/hid_state_guest.sh`. Production Mbus, IPMI, registration and
raw-sample code are unchanged. A new original-service S24 run is left to the
supervisor using the command above; the supervisor's sp2 files are unchanged.
No console/network contact, retail-kernel inspection, commit, merge, push,
bead closure or protected-path edit was performed. The attempted Beads update
again failed at the external Dolt lock (`openat LOCK: operation not permitted`);
no successful tracker update is asserted.

Proposed chapter 07 amendment for the supervisor (not applied):

> SysCore's original services now publish the authored logical controller to
> Mbus clients. The HID domain retains bounded, system-controlled dedicated
> Pad ports and device vibration-disable policy separately from physical
> attachment and registration handles. Unmeasured reply bodies remain errors
> even for a present device. Successful publication, scanner handle connection,
> raw sample consumption and setup navigation are separate acceptance steps.


## Supervisor sp3: connect the scanner's process-owned handle

2026-10-29, follow-up to the committed port/vibration slice. Private input:
`/Volumes/Dane/orbkit-dev/private/s27-setup-r3/runs/sp3`, inspected locally;
no console or network contact. Evidence is the supervisor VM run, **not a new
retail measurement**. The prior fingerprinted 11.00 **userspace** modules H,
S, M and P are the sources below; no retail kernel was inspected. Offsets are
module-relative. No captured handle, PID, user ID, controller identity, bytes
or disassembly is reproduced here.

### Observed blocker and sourced transport

The aggregate confirms one scanner registration and close, successful port
connect/disconnect and three successful vibration-policy controls. The next
failures are one each of `0x800c480a`, `0x800c480b`, `0x800c480d` with
ENOTTY. Original Mbus method **0xce110008** still returns **0x809b00ff** once.
Battery has 22 ENODEV calls; class-0 Mbus device info remains ENOTTY. There
are no `0x8030482e` reads. The setup page is unchanged (supervisor report).

Each new request is a **12-byte input**, three inline 32-bit words. There is
no pointer or nested output. Do not confuse its second word with a logical
device key or the encoded port:

| Command | READ transport and wrapper | READ SysCore consumer; setup consequence |
|---|---|---|
| **0x800c480a**, connect handle | H+0x210 stores PID at +0, registration handle at +4, encoded port at +8; command at +0x248, ioctl at +0x251. | S+0x5b240 obtains PID through +0x58d20 and calls connect at +0x5b294. The +0xd4a78 vtable's +0x18 entry resolves to this function. It is reached from +0x6d8f0 → +0x65210 → +0x654c8 after the port has been created. **Confirmed next scanner-open blocker.** |
| **0x800c480b**, disconnect handle | H+0x270 stores PID at +0, registration handle at +4, literal **-1** at +8; ioctl +0x2b5. | The same S+0x5b240 backend takes its disconnect branch at +0x5b2ae; +0x67a00/+0x67cac selects this vtable entry with connect=false. This is handle cleanup after unbinding, not another physical-device detach. Its failure in sp3 is on the event-poller path; it does not explain the earlier failed open. |
| **0x800c480d**, set handle state | H+0x790 forwards PID, registration handle, state; ioctl +0x7d1. | S+0x5b2c0 passes literal **0** at +0x5b2f8 (vtable+0x20); S+0x5b310 passes literal **1** at +0x5b34b (vtable+0x28). Event-poller handling +0x6e373 → +0x6e410 → +0x6e6b1 reaches the latter entry; +0x6a010/+0x6a301 is another caller. Both values are sourced. Their retail report/focus semantics remain **OPEN**; an independent initial setup gate is not established. |

The PID interpretation is established by the original Mbus add-handle caller,
not inferred from a wrapper argument name. Its server handler S+0x4a460
retains the supplied registration handle, takes the calling PID from its
seventh argument (+0x4a4c6), and constructs the two-word caller record at
+0x4a507..+0x4a512. Constructors +0x58d00/+0x58d10 and accessor +0x58d20
establish PID at record+0. S+0x4a635..+0x4a644 sends encoded port, registration
handle and that caller record to +0x5f5b0. S+0x6d9df/+0x6d9e2 forwards handle
then port to +0x65210. Thus the control fd belongs to SysCore but the target
registration belongs to the scanner process. A current-fd registration search
would fail even after replacing ENOTTY.

The connect error propagates through +0x5b299, +0x654cb, +0x6d9fa and the
+0x5f5b0 caller to S+0x4a653/+0x4a6ae's negative-result translation. This is
why **0xce110008 / 0x809b00ff** remains a backend consequence. No kernel IPMI
method success is fabricated; the original service must complete its own
bookkeeping. Battery and class-0 Mbus reply layouts remain unresolved as
recorded in sp2, with their existing errors intact.

### Implemented state and limits

The transports above are **READ**; the following authorization, lifetime,
errno and single-pad route policies are **ASSUMED**, recorded in
`contracts/orbis/devices.toml`:

* Only existing system profiles may issue handle controls (title EPERM).
  The target may be a title. Lookup uses exact prison pointer, opening PID,
  live image owner and never-reused registration handle across all HID
  cdevpriv entries, under the existing HID lifetime mutex. Wrong PID/jail,
  unknown or revoked registration returns EBADF; invalid PID/handle returns
  EINVAL. No credentials or target authority are transferred.
* Connect accepts only the already-sourced dedicated Pad port family
  **0x10020000..0x10020017**. A missing pad or unconnected port returns
  ENODEV; other families return EINVAL. Success retains port and current
  attachment generation on the registration. Duplicate connect is idempotent.
  Physical reconnect increments generation and clears domain ports; a saved
  binding token from a prior generation does not describe that new attachment.
* Disconnect accepts only the sourced -1 third word and clears that live
  registration's port/generation, even while physically detached. Duplicate
  cleanup succeeds while the registration remains live. It preserves the
  registration and retained state. Cleanup after unregister/close/exec/exit
  returns EBADF; it never resurrects a stale target.
* Set-state retains opaque **0/1**, independently of pad presence or binding;
  other values return EINVAL. Their meaning is not labeled enable/disable,
  and no focus, report or sample effect is asserted. Unregister zeroes the
  whole registration; final close frees it; image exec/exit clears it under
  the same lifetime lock. A reused numeric PID cannot recover an old handle.

All user input arrives through FreeBSD's ioctl copy. The traversal callback
allocates nothing, dereferences no user pointer and stores no process pointer
beyond the existing image owner. Lock order remains HID mutex, cdevpriv
traversal, domain mutex. Pad updates hold only the domain mutex, so they cannot
invert this order. The new controls neither advance samples nor emit topology.
Controller-info's earlier attached/own-registration metadata policy is
unchanged; this iteration does not infer additional metadata restrictions
from the new opaque state. No raw report path was touched.

### Next short S24 run

Use the supervisor's same offline wrapper and staged service image, swapping
in this module. The scratch build/test artifacts for this iteration are under
`/private/tmp/s27-handles`; the test-only S24 KLD is in its `iso` directory.
For example (adapt the supervisor's image/backend paths if different):

```sh
MAKEOBJDIRPREFIX=/private/tmp/s27-handles/obj \
QEMU=/private/tmp/s27-setup/qemu-offline.py SMP=8 MEM=4G \
python3.14 tests/orbis/syscore_explore.py --private-lock \
  --out /private/tmp/s27-handles/s24 run --label setup-pad-handles-r4 \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /private/tmp/s27-handles/module/orbis.ko \
  --pad-module /private/tmp/s27-handles/iso/s24_pad_test.ko \
  --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /private/tmp/s27-handles/frames \
  --opgpu-frame-interval-ms 1000 --wait 210 \
  --pad-script '60:attach,70:press:ps,71:release:ps,90:press:cross,91:release:cross,150:detach,160:attach,170:press:ps,171:release:ps'
```

In `pad-ipmi-summary.json`, check `script` completion and applied steps,
then `operations` for **0x800c480a success** and removal of ENOTTY on all
three new commands. Live-target disconnect and 0/1 state changes should
succeed; stale cleanup may now report EBADF as explicitly documented above.
Check `ipmi`/`ipmi_calls` and the ordered private trace for **0xce110008
success**, or identify its next backend failure. Keep successful publication
and query0xce110028 reporting a device count of1 as regression checks
(the method status itself is success0). A scanner handle that
survives add-handle should let Pad proceed to **0x8010480e** and
**0x80104823**; newly reached **0x8030482e ENOTTY** would be useful progress
and remains deliberately unsupported. Do not require raw reads if another
new prerequisite fails first. Battery/class-0 Mbus errors can persist. No
setup-page transition is claimed before original Pad sample consumption.


### sp3 follow-up validation and handoff

Focused validation only, as requested; the full gate remains for merge:

* **HID: 6 tests, OK**, `/private/tmp/s27-handles/hid-tests.log`.
  Production handlers run under ASan/UBSan, including a system caller
  controlling a separate title process/image, exact-jail and PID isolation,
  malformed tuples, absent/unrouted pad, idempotence, retained opaque states,
  detach/reconnect generations and unregister/exec/exit/final-close revocation.
* **Mbus: 4 tests, OK**, `mbus-tests.log`, preserving existing paired-device
  behavior and unsupported logical-info output.
* **Contracts: 117 tests, OK**, `contracts-tests.log`; generator check
  **PASS**, `contracts-check.log`.
* **Production build: 65 sources compiled and orbis.ko linked**,
  `module-build.log`, against the existing generated FreeBSD headers and
  warning/error flags; no protected build inputs were modified.
* **Offline guest: PASS, rc0**, `vm-test.log`, `vm-final-results.log`,
  `vm-final-console.log`. Updated personality preloaded in a private scratch
  image, QEMU `-nic none`, only `lo0`. The authored system-profile probe
  verifies cross-fd handle connection, both states, disconnect, unchanged
  inputs, invalid tuples/pointers, title refusal and unregister/final-close
  revocation. Existing HID metadata/lifetime and Mbus attachment tests pass.
  The guest uses independent fds in one process; the separate target-process
  case is covered by the host test. Original-service S24 r4 remains for the
  supervisor; this guest result does not claim scanner or page progress.
* `git diff --check`: **PASS**.

Changed files: `kernel/sys/compat/sce/sce_hid.c`, `sce_hid.h`,
`contracts/orbis/devices.toml`, `tests/orbis/host/hid.c`,
`tests/orbis/images/hid_pad.c`, and this note. No production Mbus/IPMI or raw
sample implementation changed. No commit, merge, push, bead closure,
architecture/ADR edit, protected-path edit, console/network contact, firmware
byte/listing or private-controller identifier was introduced. The attempted
Beads progress-note update failed at the shared database lock (`openat LOCK:
operation not permitted`); no successful tracker change is asserted.

Proposed chapter 07 amendment for the supervisor (not applied):

> SysCore's HID handle controls address a target process PID and registration
> handle, independently of its control fd. The exact-jail registration owner
> and image lifetime constrain cross-process routing. A binding retains the
> encoded Pad port and attachment generation; handle state0/1 remains opaque
> until report semantics are sourced. Handle control does not itself provide
> raw sample delivery or establish setup navigation.


## Supervisor sp4: provisional raw samples for a reacting setup page

2026-10-29, `op-hdt.6`, follow-up to the committed handle-control slice.
Private evidence: `/Volumes/Dane/orbkit-dev/private/s27-setup-r4/runs/sp4`,
read locally. Its aggregate confirms successful handle controls and removal
of the failed **0xce110008** result. Scanner controller-info **0x8010480e**
succeeds; InputCtrl reaches **0x8030482e** **6317** times, all ENOTTY, and
scanner reaches **0x80104831** twice, both ENOTTY. The unchanged page is the
supervisor's observation. This is **VM evidence**, not a new console capture.

The owner explicitly authorized a provisional raw implementation to prioritize
page response, with retail correctness settled afterward. Consumer facts below
are **READ** from the previously fingerprinted 11.00 userspace P; values and
kernel policies not measured on the console are **ASSUMED**, recorded beside
this command in `contracts/orbis/devices.toml`. No retail kernel, network or
console was accessed and no private controller identity is copied.

### Consumer contract and the second calibration path

P+0xea0 builds the **48-byte input** at +0xf96..+0xfdd: handle+0, sample
pointer+8, requested count+16, device-key output pointer+24, conversion output
pointer+32, flags+40. Padding is ignored. Its nonnegative return is a count,
bounded to64; samples advance by **168 bytes** (+0x111c/+0x113d/+0x1380).
The conversion reads timestamp+0, buttons+12, four stick bytes+16..19 and
trigger bytes+20..21 (+0x11ab..+0x1229, +0x13f6..+0x1498). The scalar through
outer+24 is read as u32 and compared against the cached logical key at
+0xffb; a changed key runs +0x19e0. The scalar through +32 is read as u32;
nonzero chooses +0x113d's conversion branch, including the library's neutral
orientation initialization. Its broader kernel meaning remains OPEN.

Ordinary callers supply flags0 or4 (+0xf73..+0xfd1), or2 (+0x21d9,
+0x2667). Their exact retail history/snapshot meanings are not established;
the implementation treats all three as bounded-history reads. The private
flags3 caller at +0x766b uses a distinct large-count request and remains
unsupported (EINVAL), rather than inferring it from the ordinary path.

**0x80104831 is now sourced.** P+0x19e0 initializes metadata using the logical
device key. For dedicated port type2, +0x1bed checks the Sony VID/PID. The
current synthetic DS4 identity takes +0x1c9e, which computes the command as
**0x80104823 + 0x0e**, places key at outer+0 and output pointer at+8, then
calls ioctl at **+0x1cb3**. It passes the returned data to +0x8d10 twice and
+0x7cb0. A failed ioctl reaches **+0x1d99**, clearing the library's connected
state. Therefore raw-read success alone can still produce a disconnected
public result if this calibration request fails; its occurrence during
polling does not make it optional for the metadata initializer.

The calibration consumers establish five **unsigned u16 words**:

| Offset | READ consumer | ASSUMED virtual value and reason |
|---|---|---|
| +0 | +0x7da9 loads it into additional numeric configuration | 0; no extra correction intended, meaning OPEN |
| +2 | +0x8d1d checks nonzero; +0x7cf5 is a numerator | 540; nominal gyro scale |
| +4 | +0x8d10 checks nonzero and uses +4/+2; +0x7cd9 is a denominator | 8192; finite gyro ratio consistent with virtual calibration endpoints |
| +6 | +0x7d04 checks nonzero and uses +6/+8 | 1; nominal acceleration scale |
| +8 | +0x7ce6 checks nonzero, denominator for +6 | 8192; nominal acceleration range |

The implementation copies **ten bytes**, the consumer minimum. The complete
retail reply extent and all values are **ASSUMED**, not a measured ten-byte
layout and not the earlier measured 42-byte calibration record. Unknown keys
or absent pad return ENODEV; nested output faults return EFAULT.

### Implemented report and history policy

Each own-fd registration retains its own history cursor. A successful new
binding starts at the current attached state; duplicate connect preserves
the cursor. Reads require its connected dedicated Pad port and current
attachment generation. Another fd cannot borrow it, and existing image/jail
checks still apply. Unregister, final close and image teardown revoke it.
Opaque handle states0/1 remain retained without inventing a report-filtering
meaning; round3 focus/state tests must settle those effects.

The returned records are fully initialized, with these **ASSUMED** choices:

* Timestamp+0 is the authored transition's monotonic microsecond time. This
  supplies ordered event times; it does not claim retail periodic sampling.
* Word+8 is0, with its meaning OPEN. Buttons+12 retain the **MEASURED** masks:
  PS80000000, cross4000, circle2000 and directions10/20/40/80. Releases and
  simultaneous measured masks pass through unchanged.
* Stick bytes+16..19 are128, matching the library's public neutral convention;
  trigger bytes+20..21 are0. There is no authored analog input.
* Bytes+22..167 are0, representing no authored motion, touch or extension.
  This covers every remaining byte, including consumed touch selection+23
  and later extension lengths. It is a synthetic initialized payload, not
  a claim that these fields are reserved or zero on a retail DS4.
* Both nested scalar outputs write exactly **four bytes**. Device key is
  synthetic logical key2 while bound/present. Conversion selector is1 to
  use the non-motion branch and library neutral orientation. Neither output
  value/extent has yet been measured for this command on the console.

Counts1..64 are accepted. Reads return oldest unread transitions, up to the
requested count. Attached empty history returns count0/key2; absent, unbound
or stale-generation routes return count0/key0 without writing a sample.
Conversion remains1 in both cases. Thus a detach can notify the consumer
without claiming an attached zero-button sample. Reconnect requires an
explicit current-generation binding and starts with the new current state.

More than64 unread transitions returns EOVERFLOW and positions the next read
at the latest state. A simultaneous read of the same registration returns
EBUSY. Nested copy faults retain its cursor for retry; earlier nested writes
may have completed. Output snapshots are bounded heap allocations copied
outside mutexes, with no large kernel-stack buffer. Commit checks that the
registration and binding still match. These are **ASSUMED** allocation,
ordering, error and overflow policies; all are explicit in the contract.

The earlier console result that PUBLIC `scePadReadState` returns current state
after a pause does not measure raw history semantics. This iteration follows
the owner's requested bounded-history model. In particular, a paused raw
count1 read can return an old unread edge. Round3 must compare direct raw
count1/count64 calls with the original library's public result before this
policy can be called retail-correct.

### Round3 capture that settles the assumptions

Use the installed probe with corrected registration input
**{0xffffffff,3,0}**, preserving the returned live handle on the same fd.
The old swapped words yielded no usable raw handle and settled none of this
format. Keep the capture private. Capture guarded 64×168 sample storage,
independently guarded scalar outputs and complete return/count/CF/errno,
with two different arena fill patterns. Cover neutral, each measured button,
simultaneous masks, release, held repeats, paused count1/count64 and physical
detach/reconnect. Record raw timestamps alongside public Pad timestamps.
Exercise sticks, triggers, motion and touch to identify all remaining fields;
repeat across reconnect and relevant focus/state changes.

Also issue **0x80104831** using the logical device key into a larger guarded
arena with two fills. Capture every changed extent, all five consumed words
and any later bytes, plus the public calibration/motion output. This settles
its actual extent, word0, ratios and units. Bad pointers/concurrent readers
and >64-transition stress settle the provisional error/cursor policies.
The per-field settlement requests are recorded directly in the contract so
no synthetic value is mistaken for a retail measurement.

### Next short S24 expectation

Repeat the sp4 script with
`--module /private/tmp/s27-raw/module/orbis.ko` and
`--pad-module /private/tmp/s27-raw/iso/s24_pad_test.ko`; keep the offline
wrapper and the same attach/PS/cross/detach/reconnect timings. The complete
command in the preceding section remains applicable after substituting
`s27-raw` for `s27-handles` and labeling it `setup-pad-raw-r5`.

In `pad-ipmi-summary.json`, require all script steps applied, retained
successful **0xce110008**, and **0x80104831 success**. **0x8030482e** should
now return nonnegative counts rather than ENOTTY: initial/changed states
supply168×count sample bytes, with four-byte key and conversion copies;
idle polls can legitimately return0. A few overflow/cleanup errors are
separate from persistent ENOTTY and should be checked in order. Watch the
frames for a reaction to PS and cross, then inspect any newly reached backend
failure if the page remains static. This worker has not run original-service
S24 r5 or observed a page reaction; the offline authored tests below verify
the kernel transport/history, not the original library or retail behavior.


### sp4 follow-up validation and handoff

* **HID: 6 tests, OK**, `/private/tmp/s27-raw/hid-tests.log`. Production
  ASan/UBSan tests exercise all measured button masks, simultaneous PS/cross,
  release, ordered batched history, independent registration cursors, exact
  168-byte stride/output guards, count/flag limits, three nested copy-fault
  retry points, explicit overflow/resync, wrong fd/jail, detach/reconnect and
  stale binding revocation. Calibration31 checks cover the nominal consumed
  words, assumed ten-byte write extent, unknown/absent keys and nested faults.
* **Mbus: 4 tests, OK**, `mbus-tests.log`; paired publication is unchanged.
* **Contracts: 117 tests, OK**, `contracts-tests.log`; generator check
  **PASS**, `contracts-check.log`.
* **Production build: 65 sources compiled and orbis.ko linked**,
  `module-build.log`, using existing generated FreeBSD headers and warning
  flags without changing protected sources/build inputs.
* **Offline guest: PASS, rc0**, `vm-test.log`, `vm-final-results.log`,
  `vm-final-console.log`. Updated module preloaded in a private scratch image;
  QEMU has `-nic none` and the guest only `lo0`. The authored system-profile
  probe exercises real ioctl return counts, independent-fd ownership, neutral
  sample/scalar guards, nested fault retry, empty history, flags, oversized
  count, disconnect key0 and calibration31's consumed values/extent. Existing
  title/native/exec and Mbus tests pass. Changing-button and overflow cases
  execute in the production-handler host test; guest attachment is neutral.
* Shell syntax checks and `git diff --check`: **PASS**.

Full host suite/full merge gate were deliberately deferred for this fast
iteration. No original-service S24 r5, public Pad conversion test, console
raw report capture or reacting setup page is claimed by these authored tests.

Changed files: `kernel/sys/compat/sce/sce_hid.c`, `sce_hid.h`,
`contracts/orbis/devices.toml`, `tests/orbis/host/hid.c`,
`tests/orbis/images/hid_pad.c`, and this note. No commit, push, merge, bead
closure, architecture/ADR edit, protected-path edit or private controller
identity/byte dump was introduced. Beads progress-note update again failed
at the external shared Dolt lock (`openat LOCK: operation not permitted`),
so no successful tracker change is asserted.

Proposed chapter07 amendment for the supervisor (not applied):

> The authored pad exposes a provisional 168-byte internal read transport
> through process-owned bound registrations, with bounded independent history
> cursors and synthetic neutral non-button fields. The dedicated-port ratio
> calibration getter uses its userspace consumer minimum. Kernel behavior and
> all values not captured on a retail controller remain explicitly ASSUMED;
> original-service page response and retail report correctness are separate
> verification steps.


## Supervisor sp5: the controller page polls system PS, not Intercepted

2026-10-29, `op-hdt.6`. Private input:
`/Volumes/Dane/orbkit-dev/private/s27-setup-r5/runs/sp5`; frames are in the
sibling `frames` directory. The observer confirms **6255 empty** and **10
one-sample** successful **0x8030482e** calls, successful calibration31 and
handle controls, and no failed **0xce110008**. Ten sample deliveries match
the two attach snapshots plus eight button press/release transitions; detach
reports a zero key without an attached sample. The page continuing to rotate
controller instructions is the supervisor's frame observation.

### Read-only managed inspection and source identity

The relevant assemblies are native AOT ELF modules containing embedded PE
metadata. Inspection found `PageControllerSetup` in `app.exe.sprx`, in the
`Sce.Vsh.ShellUI.Settings.InitialSetup` namespace. **Its IL bodies are stripped**:
these MethodDef rows refer to the same placeholder at RVA0x2050, containing
only a return. The wrapper's IL is stripped as well. Consequently this note
does not pretend to recover an executable condition from that placeholder IL.
The retained method/field/MemberRef metadata and Mono AOT method-address table
identify the compiled methods; the predicate below comes from their native
userspace bodies. No binary, IL listing or native disassembly is added to git.

Additional fingerprinted 11.00 userspace sources:

| Source | SHA-256 |
|---|---|
| `system_ex/app/NPXS20001/psm/Application/app.exe.sprx` | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |
| `system/common/lib/Sce.PlayStation.Orbis.dll.sprx` | `a65dba370fe8f99609abb209a5e8ca85773734b0f0c000eb9ce70b2aaf658b81` |
| `system/common/lib/Sce.PlayStation.Core.dll.sprx` | `9fbabe476478c7a3701724ec151d4ef19b35cf72f3294ad86f75fe83bbb0a8f7` |
| `system/common/lib/libScePsm.sprx` | `3d706d9315e1216ed10e4b11ec177c66dc446533264f12e900427ff0efaf7664` |

The extraction/parsing helpers and all private listings remain under
`/private/tmp/s27-page`. Firmware files were read only. No retail kernel,
console or network was accessed.

### Exact page predicate, in own words

`PageControllerSetup.CheckSystemButtonsState`, MethodDef **0x06006430**, is
AOT-mapped to **app+0x37dfc0**. It iterates the controller indices and polls
`Sce.PlayStation.Orbis.Input.InputManager.GetSystemButtonsState`, receiving
`ControllerInfo` and the system-button state. Its acceptance branch is:

1. `ControllerInfo.Connected` must be true (native +0x37e01f).
2. Its **HardwareType must equal Dualshock4 (1)**. The native code
   boxes the hardware type and compares it with a boxed1 at
   +0x37e048..+0x37e063. The sp9 analysis below corrects the earlier
   mistaken interpretation as a GamePad capability flags check.
3. `SystemButtons.Ps` must be exactly the pressed value1 (+0x37e069).
4. The controller's `firstPsState[index]` latch must be clear. The constructor
   initializes `isFirstCheck` true (+0x37c7cb) and allocates the latch array.
   A PS already held on the first check sets that controller's latch. A later
   release clears it; a fresh press then stops the check timer and invokes
   `OnPsButtonPushed` (+0x37e08f..+0x37e0c0). The periodic callback clears
   `isFirstCheck` after its first invocation (+0x37e190..+0x37e19e).

`OnPageActivated` (MethodDef0x0600642a, app+0x37c960) creates the check timer
with a **0.1-second** interval (+0x37ca29). `OnPsButtonPushed`
(MethodDef0x06006431, app+0x37e160) submits the page/navigation request.
The controller instruction text/language animation and this polling timer
are separate mechanisms; seeing the animation continue proves neither a
successful native PS conversion nor a failed IPMI call.

**There is no ConnectionType/USB/wired test in this acceptance predicate.**
`ControllerInfo` metadata separately names `Connected`, `IsRemote`,
`ConnectionType` and `Capability`; the page reads Connected and device type,
then PS and its own first-check latch. That rules out adding a USB flag solely
to satisfy this page. It also means an arbitrary new ShellCore PS notification
is not the condition this page polls. Other system PS routes may exist, but
no replacement ShellCore/IPMI event was invented for this fix.

### Native source feeding that condition

The Orbis managed wrapper has `InputManager.GetSystemButtonsState` overloads
(MethodDefs122/123; native +0x1da0/+0x1e00) and an internal-call declaration
`GetSystemButtonsStateNative` (MethodDef112). The registered native signature
is retained in libScePsm; its registration pair at **+0x2a0a80/+0x2a0a88**
selects **+0x14f540**. The wrapper includes `ControllerInfo` and system-button
outputs plus an optional ordinary gamepad-button output.

libScePsm+0x14f5f8 gets controller info through +0xb6740; +0x14f600 refuses
button processing for a disconnected controller. The controller-info getter
copies its native connected byte to output+16 (+0xb679d..+0xb67a2), matching
the page's check. System buttons for non-user-bound controller indices use
the cached state at +0x14f73e..+0x14f774. This is fed by the original PSM
controller/input processing, not by a fabricated setup-specific event.

The original controller polling path calls **scePadReadState** at
libScePsm+0x2899e, then processes that public state via +0x28a10 → +0x29ca0.
This establishes why a successful raw ioctl is necessary but insufficient. The
public ReadState helper also restores its cached public state when a raw read
returns0 (P+0xd79..+0xe20), provided the library remains connected. Empty
polls therefore need not erase a held button or require periodic duplicate
samples; the low positive sample count is not itself the wrong-bit fix.
The previously sourced Pad conversion copies the internal button word at
raw+12 to public buttons (+0x11ab/+0x11b3).

**The decisive mismatch is the PS bit:**

* libScePsm **+0x29cd3** tests public button **0x00010000**. On a new press,
  **+0x29e99..+0x29ec0** updates its cached system-button state and emits the
  PS-related callback kind **0x12**; a release follows the opposite branch.
* The high bit **0x80000000** has its own branch at
  **+0x2a4e2..+0x2a517**, emitting kind **0x1f**. The managed Core enum names
  that high bit **Intercepted**. It is not the PS input tested above.
* The console title probe really observed the high bit on a physical PS
  press. That remains a **MEASURED foreground-title observation**. Treating
  it as the privileged raw PS mask was the faulty **ASSUMED interpretation**.
  A system-consumed/intercepted PS press is not evidence that the system
  controller reader receives PS through the same bit.

The sp5 serializer passed the authored high-bit marker unchanged. Even though
all ioctl calls succeeded, the original PS decoder's bit16 test remained
false. No choice of scalar conversion1, timestamp, key2 or wired flag can
turn bit31 alone into that PS state. The scalar/neutral-field assumptions
remain provisional, but they are not a substitute for this missing bit.

### What the run can and cannot show after each press

Use **producer probes**, not subtraction of the printed clock epochs, to
align the trace. `S24-PAD-CLOCK` and the KLD clock do not share the DTrace
origin. The correlated press records are:

| Script press | Producer `trace_ms` | Following release `trace_ms` |
|---|---:|---:|
| PS70 | 70543 | 72945 |
| PS110 | 110571 | 111551 |
| PS170 | 170547 | 171577 |

The first hold lasts roughly2.4 seconds in the producer trace, and the others
roughly1 second: far longer than the page's0.1-second check interval. The
kernel history aggregate reports all ten non-detach transitions delivered.
This is not evidence of a missing or too-short scheduled PS edge.

The ordered observer records are **bounded**. The only individually captured
168-byte copyout is the initial neutral sample at trace60619; the aggregate
records ten such copyouts. Every CPU reaches the512 syscall-record budget,
so later missing individual copy records cannot establish that the reader
stopped. In the three-second windows after PS70/PS110/PS170, the retained
records show respectively one generic ShellUI IPMI request and one ShellCore
write, periodic ShellUI requests of methods0x30005/0x3000f, and no retained
pad/IPMI record. Those generic records do not identify a successful PS event
or page navigation. None exposes the userspace converted buttons or the
managed `Ps` field. The trace therefore confirms delivered kernel transitions
and continued activity, while the **specific wrong-bit diagnosis comes from
the serializer plus the compiled consumer**, not an unsupported absence claim
about all ShellCore activity.

### Sourced fix and remaining assumptions

The fix changes **only raw serialization**: the authored/internal PS action
marker80000000 becomes raw/public **00010000**, and the Intercepted bit is
removed for that authored system-controller action. Cross, circle, directions,
releases and combinations retain their prior measured values. Script masks,
internal history, jail/registration ownership and Mbus/IPMI routing remain
unchanged. There is no UI bypass and no synthesized login/navigation event.

The consumer's bit test and Intercepted distinction are **READ**. Applying that
mapping to our virtual physical-PS action is **ASSUMED system exposure policy**,
recorded in `contracts/orbis/devices.toml`. Round3 still needs corrected
registration **{0xffffffff,3,0}** and a raw PS/interception capture in the
appropriate system/focus context. The foreground title observation by itself
cannot settle raw privileges or focus/interception policy. All other raw-field
and calibration assumptions from sp4 remain marked for that capture.

### Next S24 expectation

Use `/private/tmp/s27-page/module/orbis.ko` and
`/private/tmp/s27-page/iso/s24_pad_test.ko`, keeping the same sp5 script and
offline wrapper. No new control, event or wired-state override is required.
The ioctl count pattern may look almost identical: the old mistake was the
contents, so success counts alone are not an acceptance signal.

After a neutral attach, the next fresh PS press should make the page stop
cycling the controller instructions and submit its next-page request. Inspect
the frames immediately after PS70; cross90 may then act on the subsequent
page. The exact later navigation path depends on the original services. If
the controller page persists, inspect the native `ControllerInfo.Connected`,
`Type`, converted public bit16 and `SystemButtons.Ps` next, using a userspace
observer with an independent budget; the current syscall-only trace cannot
prove those values. Original-service S24 r6/page reaction is left to the
supervisor, not claimed by this worker's authored tests.


### sp5 follow-up validation and handoff

* **HID: 6 tests, OK**, `/private/tmp/s27-page/hid-tests.log`. Production
  handlers execute under ASan/UBSan. The independent numeric report oracle
  expects PS00010000 and PS+cross00014000, rejects Intercepted on those
  authored actions, and verifies release/cross/directions. A separate
  internal history reader still observes the original80000000/80004000
  markers after serialization. Existing ownership, exact output extents,
  fault retry, calibration, history and overflow tests pass.
* **Mbus: 4 tests, OK**, `mbus-tests.log`; publication is unchanged.
* **Contracts: 117 tests, OK**, `contracts-tests.log`; generator check
  **PASS**, `contracts-check.log`.
* **Production build: 65 sources compiled and orbis.ko linked**,
  `module-build.log`, using the existing generated FreeBSD headers and
  warning/error flags without editing protected build inputs.
* **Offline guest: PASS, rc0**, `vm-test.log`, `vm-final-results.log`,
  `vm-final-console.log`. Revised module preloaded; QEMU `-nic none` and
  only guest `lo0`. Existing real-ioctl metadata, neutral raw transport,
  ownership/native/exec and Mbus tests pass. The changing PS-bit case runs
  in the production-handler host test; this neutral guest smoke test does
  not execute the original managed page or claim a page reaction.
* `git diff --check`: **PASS**. Full host suite/merge gate deferred.

Changed files: `kernel/sys/compat/sce/sce_hid.c`, `sce_hid.h`,
`tests/orbis/host/hid.c`, `contracts/orbis/devices.toml`, and this note.
No original firmware file was changed. No commit, merge, push, bead closure,
architecture/ADR edit, console/network contact, retail-kernel inspection,
protected-path edit, firmware byte/IL/native listing or captured controller
identifier was introduced. The Beads progress update again failed at the
external shared database lock (`openat LOCK: operation not permitted`);
no successful tracker change is asserted.

Proposed chapter07 amendment for the supervisor (not applied):

> Keep authored action markers distinct from serialized raw/public Pad bits.
> A foreground title can observe an interception flag when the system handles
> PS; this does not establish the privileged raw PS mask. The original initial
> controller page polls connected GamePad system-button state with a fresh-PS
> latch. Kernel read success, native input conversion and managed page
> acceptance are separate verification steps.

## sp6 follow-up: observe delivery before changing another ABI value

**2026-10-29, op-hdt.6.** The supervisor's private sp6 run disproves the
previous prediction of a page transition after the bit16 change. It records
11 successful one-sample reads and6461 successful empty reads from
`ScePsP:InputCtrl`; controller metadata and the dedicated calibration getter
succeed. The page remains on the controller instructions. The earlier bit
distinction is still READ, but it was insufficient to establish the cause of
the stuck page. No new kernel-value change is justified by success counts.

The sp6 observer has no raw header/scalar capture. Its general per-command
detail reservations are bounded separately from the uncapped result counts;
in particular, early empty polls can exhaust the detail quota for this
command before a later press. Neither a missing later detail row nor eleven
positive returns proves the value of a converted public or managed button.

### Authored raw-read observability

`tests/orbis/pad_trace.py` now generates a separate capture for **our VM's**
`0x8030482e` copyouts. It is not a retail capture tool. A completed48-byte
outer copy supplies the nested sample/key/conversion destinations, retained
only inside the observer. The capture reads the completed kernel copyout
source while it is still live; it never dereferences that buffer after the
handler frees it, and never rereads racing userspace memory.

For each admitted positive sample copy it records bytes0..23 as six u32 hex
words, unrolled for every member of a batch of at most64 records, stride168.
Those bytes include timestamp0..7, opaque word8..11, buttons12..15,
sticks16..19, triggers20..21 and the two following discriminator bytes.
Separate completed4-byte copies retain the scalar outputs through outer+24
and+32. A terminal record supplies the ioctl result, errno, requested/copy
counts, flags, thread and trace time. Addresses and registration handles are
not printed. This deliberately permits the authored synthetic key scalar,
not private controller identity metadata.

The positive-copy budget is **256 calls split across CPUs** (at least one per
CPU), independent of general device/IPMI reservations. Empty polling cannot
consume it. A second64-call budget retains the first successful empty poll
per thread and changes of its output scalars. A reserved completion survives
CPU migration. `pad-sample-budget` seen/admitted totals expose saturation.
The maximum positive batch produces64 bounded header rows; the sample tail
and motion/identity records are never dumped.

In `pad-ipmi-summary.json`, inspect **`authored_samples`** and
**`authored_sample_budgets`**. Each successful read contains `trace_ms`,
`result`, `requested`, `copied`, `flags`, `device_key`, `conversion` and
`headers`. Headers contain `index`, exact little-endian `bytes_0_23`, decoded
`timestamp_us`, `word_8` and `buttons`. No PID/TID/call identity or absolute PC
is exported in this summary. Correlation uses those private identities
internally, tolerates records arriving from CPU buffers out of order, and
publishes headers only for a matching successful syscall return. Copy faults,
missing headers/scalars/terminal records and malformed extents are explicit
diagnostics. A completed sample copy followed by a failed scalar copy is
not reported as delivered input. Counts/diagnostics still do not prove
absence beyond a bounded capture or across DTrace loss.

### Consumer checks and comparison with the current kernel

READ below means the same11.00 userspace fingerprints already recorded in
the sp5 section. P denotes libScePad; M denotes libScePsm. Addresses are
module-relative references, not copied instructions. Managed IL remains
stripped; the page condition comes from metadata and its mapped AOT body.
**Compatible** means the authored implementation satisfies the sourced
static condition; it does not assert that sp6's live userspace passed it.

| Check / source | Current output or state; conclusion |
|---|---|
| Library initialized, valid library handle, nonnull output, requested count1..64, mutex/handle lookup (P+0xea0..0xf54) | Successful raw polling establishes that the caller reached the ioctl. Kernel additionally checks own live registration, image, fd and exact jail. |
| Live port binding, enabled port, matching attach generation | The kernel returns data only for that registration's current binding. sp6's positive reads establish delivery through this gate, not managed slot membership. State0/1 is retained without an invented sample mask. |
| Nonnegative ioctl return and batch count (P+0xfe2..0x107c) | sp6 has count0/1 successes. A positive count alone says nothing about the serialized bytes; new capture records them. |
| Scalar+24 versus cached key, zero/nonzero distinction (P+0xfe8..0x1052) | Bound attached reads, including empty polls, output synthetic u32 key2. Metadata0e+4 and the logical key use2 too. A changed nonzero key refreshes metadata; equality does not discard a report. Unbound/absent output0 remains ASSUMED disconnection policy. |
| Metadata refresh and calibration failure (P+0x19e0..0x1d99) | `0x80104801` succeeds with type1, flags1b7 and DS4 VID/PID054c/05c4. Dedicated port type2 takes getter4831 for this product; sp6 observes it succeed. A failed getter would clear the library's connected state. Synthetic calibration values remain ASSUMED. |
| Library port/filter collision checks (P+0x1de0,0x1e20,0x1983; controller getter+0x37b9..0x3890) | DeviceOpen initializes its private user/filter state separately from ordinary user opens. Port types0/2 are admitted; the fallback checks other matching opens and a special054c/0bb2 case. Our05c4 is outside that special case. No evidence establishes a new filter mismatch; do not equate the registration handle with the device key or userId. |
| Scalar+32 conversion branch (P+0x1133) | Synthetic u32 value1 selects the nonzero branch. Its button load is raw+12 and its public button store is+0. There is no required magic nonzero value or additional PS translation in that branch. New capture verifies the actual scalar. |
| Connected/public sample and opaque raw header (P+0x1191,0x125d; zero branch+0x1290) | The nonzero branch writes public connected+0x4c=1. Raw+8 is not a connection-validity gate there; the zero-conversion motion path uses it separately. Filling raw+8 with a guessed connected flag is unwarranted. |
| Raw discriminator and neutral fields (P+0x114b..0x1170,0x125d..0x127f) | Zero touch selector+23 selects no touch; sticks128 and triggers0 remain synthetic neutral. Motion/touch fields are not a prerequisite of the PS test. This does not validate real raw layout/cadence beyond the READ consumers. |
| Timestamp (P+0x125d, M+0x28900→0x28a10→0x29ca0) | Authored transition timestamps are monotonic microseconds and are copied to public+0x50. No timestamp ordering/freshness rejection precedes the PS bit test in this path. Motion/timer helpers elsewhere are not evidence of such a PS gate. New headers let S24 check actual ordering rather than infer it from return counts. |
| Empty read/current button state (P+0xcf0..0xea0) | ReadState initializes neutral, then restores cached public state when no new raw sample arrives and the library remains connected. Held input need not produce periodic duplicate raw reports. A neutral attach and explicit release are already authored. |
| Scanner selects a valid pad and InputCtrl polls an admitted internal type (M+0x286aa..0x286df,0x28971..0x289c8) | Positive raw reads prove an active scanner entry and valid Pad handle reached this call. They do not prove the later input context accepted its public state. |
| Input context initialized, started, not stopped/suppressed (M+0x28a40..0x28a58) | Context+0x20 and+0x24 must be nonzero, +0x28 zero. Constructors/start/stop maintain these entirely in userspace. They are **unobserved** in sp6; none is a field we can fix by guessing another raw byte. |
| Button capability, enabled mask, registered callback (M+0x29caa..0x29cc7) | Bit0 must be present in both context masks+0x14/+0x10 and callback+0x148 nonnull. Metadata flags1b7 is supplied to GetCapability (P+0x6260); PSM transforms capability/type separately (+0x294bf..0x29681). Type-dependent masks admit buttons, but runtime enable/callback state is **unobserved**. HID flags and PSM masks are different structures. |
| Native PS edge and interception (M+0x29cd3..0x29ec0,0x2a4e2..0x2a517) | PS public10000 changes cached bit40000 and emits kind12 only on a transition. Intercepted80000000 has a separate branch/kind1f. Current authored PS serializes10000 with Intercepted cleared; release serializes0. This exposure policy remains ASSUMED pending the corrected-registration round3 console capture. |
| Callback routing/processing mode | The physical-slot callback route (M+0x228c0) validates slot0..7, processing mode and a global suspension state before updating the system-button cache. M+0x226c0 reads that cache. These userspace mode/suspension values are **unobserved**, not interchangeable with kernel focus-list contents. |
| UserId/port binding and manager membership (M+0xb6740,0xb68e0,0x14f540) | GetSystemButtonsState validates initialization, pointers and index0..23; it obtains ControllerInfo from the manager. Its connected flag comes from manager membership, not directly from public PadData.connected. Indices0..7 read the physical system-button cache; connection-type2 takes a separate path that skips that cache. Indices8..23 read a separate live-slot cached SystemButtons record. SysCore's successful add-handle and raw reads do **not** establish which manager slot is connected or its userId/type. Those values remain **unobserved**. The kernel delegates user binding to the original services. |
| Managed GamePad/connected and fresh-PS latch (app+0x37dfc0) | The page needs ControllerInfo.Connected, Type==HardwareType.Dualshock4(1), Ps==1 and a clear per-slot first-press latch. M+0xb6740 maps internal type1 to managed Dualshock4(1); other types map differently. A live manager type/connected mismatch would block the page even with correct raw buttons. No userId equality, timestamp or wired/USB predicate occurs in this page condition. |
| First-check suppression and subsequent release | The first timer check suppresses a PS already held on that first check; release clears its latch. Later fresh presses qualify. The old script already attached neutral well before PS. Extending that interval is a controlled reproduction, not an established fix. |

The audit therefore establishes **no additional sourced kernel mismatch** to
patch in this slice. In particular, it does not justify changing scalar1,
key2, the timestamp, flags1b7, user binding or focus policy. Keeping those
assumptions explicit is preferable to claiming a second fix from a failed
page prediction. Once the authored capture confirms delivery, the remaining
runtime boundary is the converted public state, PSM context/mode and manager
ControllerInfo/SystemButtons. The present kernel observer cannot claim those
userspace values; direct observation there is still required if the page
remains stuck. Existing battery and class0 Mbus-info errors are unchanged.

### Next short S24

Reuse the committed r6 kernel and test modules and the existing offline S24
command, with this checkout's regenerated observer. No kernel rebuild is
needed for this observability slice. Replace only the script argument with:

```sh
--pad-script '60:attach,75:press:ps,77:release:ps,90:press:cross,92:release:cross,110:press:cross,112:release:cross,130:press:down,132:release:down,140:press:cross,142:release:cross'
```

Attach itself publishes a neutral sample. There are15 seconds for scanner,
Pad cache and the0.1-second page timer to observe released PS before a
two-second hold. No redundant unchanged button update is needed to create
another neutral history entry.

Expected **observer** sequence: a neutral header near attach, PS10000 near75,
release0 near77, and unchanged measured cross4000/down40 masks at their
scripted edges. Bound reads should show `device_key=2`, `conversion=1`,
`word_8=0`, increasing timestamps and `copied=result`. Inspect the recorded
bytes rather than accepting these expectations as observations. Verify
`positive-copy.seen == admitted`, no incomplete/failed/malformed sample
diagnostics and no DTrace loss. Align with the producer's `trace_ms` through
the existing `script` summary, not by subtracting unrelated clock origins.

This run is diagnostic: a page reaction is not promised. If correct raw
headers reach ShellUI yet the page persists, do not change another raw field
without observing the public buttons/connected flag, PSM enable/callback and
manager slot's Connected/Type/Ps. If the captured bytes or scalars differ
from the authored contract, fix that concrete delivery mismatch first.

### sp6 follow-up validation and handoff

* **Host:46 tests PASS**, `python3.14 -m unittest discover -s tests/orbis
  -p 'test_pad*.py'`; **composition:5 PASS**, pattern `test_syscore_trace.py`.
  Includes independent little-endian header expectations, PS/release batches,
  empty/disconnect scalars, cross-CPU record ordering, capture after general
  reservations are absent, partial copy faults, missing records, malformed
  words/indices and the64-member generated capture bound.
* **Offline guest:PASS, rc0**, `/private/tmp/s27-r7/vm-test.log` and
  `vm-final-results.log`. QEMU used the existing authored-test snapshot with
  `-nic none`; guest interface inventory was onlylo0. The unchanged production
  module served real ioctls to the authored SysCore-profile fixture. The
  changed device/copyout D clauses compiled and ran against guest kernel CTF.
  The scratch module lacks private IPMI CTF, so this focused D program omits
  the unchanged IPMI/general aggregate tail; this is not a full S24 compiler
  or original-page test. The standard S24 composition still passes host lint.
* The guest observer captured one delivered neutral header, attached-empty
  key2/selector1 and disconnected-empty key0/selector1. A deliberately bad
  scalar pointer produced a completed sample copy followed by EFAULT; the
  summary excluded that partial read. Positive-copy budget totals were2/2,
  including that faulted attempt, and empty-change totals2/2. The private
  summary assertion passed. Its intentional missing general END and one
  expected failed sample return are accounted for; no PS/page reaction is
  claimed by this neutral guest fixture.
* `git diff --check`: **PASS**. No kernel/contract values changed, so no
  production rebuild or full merge gate was run for this observer-only slice.

Changed files: `tests/orbis/pad_trace.py`, `tests/orbis/test_pad_trace.py`, and
this research note. The D fragment is generated by the existing S24 path;
there is no second checked-in D implementation. Private artifacts are under
`/private/tmp/s27-r7`. No commit, push, bead closure, protected-path edit,
retail-kernel inspection, console/network contact or firmware listing/bytes
in git. The progress update to op-hdt.6 failed at the shared Beads database
lock (`openat LOCK: operation not permitted`); no tracker change is asserted.

Proposed chapter10 amendment for the supervisor (not applied):

> For authored virtual input, retain a separately bounded copyout-content
> observation through syscall completion. General syscall detail quotas can
> be exhausted by empty polling before an interactive edge. Successful raw
> delivery, public library conversion and managed controller membership must
> each be verified; none implies the next.

## sp7 follow-up: opt-in userspace boundary probes

**2026-10-29, op-hdt.6.** The supervisor's private sp7 summary establishes
correct authored delivery to InputCtrl: neutral attach, public/raw PS10000
near75.3 and120.3 seconds, releases near77.7 and122.3, key2, selector1 and
monotonic timestamps. The controller page remains unchanged. These are
**VM observations**, not a new retail raw measurement. No kernel input,
metadata, privilege, binding or conversion value changes in this slice.

`--pad-native-trace` adds a separate optional userspace observer. It resolves
one exact-jail `eboot.bin` PID owning `app.exe.sprx`, then resolves Pad, PSM
and app bases **in that same PID** through `kern.sce.dynlib_maps`. This matters:
sp7 contains two different eboot processes mapping PSM. Picking the first
eboot or first basename match would instrument the wrong process. Busy,
missing or ambiguous module tables are retried; all probe addresses must be
inside the resolved executable ranges. Host firmware and the VM's canonical
original files must match the source fingerprints before arming. Pad SHA-256
is `5e6ec9d7d3748d442dda6a1afed8fcce2f1c8fc55c90a767e954da03de2e1915`;
PSM/app fingerprints are the sp5 table above.

### FreeBSD pid-provider transport

The kernel pid provider works for the Sony personality, but stock
libdtrace's process/module resolver expects the native FreeBSD rtld/AT_BASE
environment. A freestanding fixture first reproduced failure to create an
absolute-address probe through that resolver. The optional worker therefore
uses an authored native helper, `pad-native-register`, to submit resolved
addresses through FreeBSD's existing **FASTTRAPIOC_MAKEPROBE** ioctl on
`/dev/dtrace/fasttrap`. This is the public native FreeBSD transport, not a new
Sony ioctl or KLD. Its fixed amd64 structure is296 bytes, one offset probe
at offset0, with a named `s27-pad` module and stage name. Arguments and numeric
ranges are checked; no firmware instruction is embedded in the helper.

The D program matches `pid<resolved-pid>*:s27-pad:<stage>:0`, additionally
predicating every point on the **exact PID and jail**. The trailing wildcard
avoids libdtrace's numeric-provider rtld lookup; it does not broaden the
predicate. Fasttrap supplies the temporary instrumentation and removes it
when disabled/exited. There are no firmware-file writes, manual instruction
patches, kernel input changes, original-process replacements or fabricated
button/navigation callbacks. The helper and worker exist only for this
optional S24 observation, not in the product's input flow.

The local FreeBSD userspace `dt_pid.c`, `dt_cc.c`, `dt_isadep.c`, libproc and
librtld_db implementations, plus the public fasttrap ABI, supplied this
tooling contract. No FreeBSD source was edited and no retail kernel was read.

### Points and fields

All offsets below are READ from the previously fingerprinted11.00 userspace;
probes fire **before** the referenced instruction. Numeric process/handle,
controller identity and userId values are omitted from the summary.

| Stage | Source / captured boundary |
|---|---|
| `read-enter`, `public-result` | M+0x2899e / +0x289a3 bracket the InputCtrl call to scePadReadState. Record the actual return status, public PadData button word including Intercepted, connected+0x4c and timestamp+0x50. Empty-read cache restoration is included. |
| `raw-result`, `key-check` | P+0xfe2 captures raw return and scalar+32; key is only nonzero/zero. P+0xffb records equality with the cached key and library connected state. No raw handle or private key is printed. |
| `library-state`, `library-disconnect`, `conversion` | P+0x1052 / +0x188a / +0x1133 expose connected/key-presence, port type, private filter presence, the disconnect branch and actual conversion selector. ReadState's per-thread bracket limits these to the InputCtrl route. |
| `metadata-enter`, `metadata-result` | P+0x19e0 / +0x1d9f retain the metadata-refresh state pointer internally, then record connected, port type and capabilities after the getter/calibration path. This also covers scanner initialization outside ReadState. The pointer is cleared without emission. |
| `input-gates` | M+0x28a40 records public buttons/connected plus context initialized, started, stopped, button capability, enabled mask and callback presence. Also captures the sourced global processing-mode and suspension scalars; these are not invented kernel focus flags. |
| `ps-dispatch`, `intercept-dispatch` | M+0x29ec0 / +0x2a517 record callback slot, kind, mask and press/release argument. Callback classification reports whether it is the sourced physical callback and, when inside PSM text, its module-relative offset. No absolute callback address is emitted. |
| `callback-mode`, `callback-suspend`, `callback-cache` | M+0x22904 / +0x22919 / +0x2299a expose the physical callback's mode/suspension checks and the cache-update/event path. Mode must be0 and suspension must differ from1 on this route. A different callback target is identifiable at dispatch instead of being silently classified as this route. |
| `managed-enter`, `managed-result` | M+0x14f540 / +0x14fa16 bracket GetSystemButtonsStateNative. Record index, API status, output validity, ControllerInfo connected/type/remote/connection type, user-unassigned boolean, SystemButtons word and separate ordinary GamePadButtons word. Invalid indices use bucket-1, not an unbounded map key. A return with no observed entry does not fabricate outputs. |
| `page-check`, `page-type`, `page-accept` | app+0x37e01f / +0x37e061 / +0x37e0a8 record the page's actual returned connected/type/Ps, first-check and per-index latch, the hardware-type equality result, and the branch that accepts a fresh PS before timer stop/navigation. No setup-page bypass is implemented. |

In the native summary, `buttons` at public/input stages is **PadData**:
`ps_bit` tests10000 and `intercepted` tests80000000. At `managed-result`,
`buttons` is **Core.GamePadButtons**, whose10000 is Enter, not system PS.
There `ps` comes only from SystemButtons byte0 (`system_word & 255`).
Do not repeat the earlier mistake of comparing these two button encodings.

The optional kernel fragment independently captures completed8-byte
`0x80084809` setter inputs and their syscall results, then correlates them
with the selected PID. `privilege_updates` contains selector/level/result/
errno, not a guessed effective getter. A rejected setter does not establish
an applied level. `privilege_budget` reports selected-PID seen/admitted
counts. Existing bounded focus-list selector/count observations remain in
`hid_controls`; no owner PID list is dumped.

### Bounds, clocks and failure reporting

Native polling stages record the first value and changes, with a separate
**256-record quota per stage per CPU**. Timestamps do not themselves trigger
new records. PS/interception callbacks, conversion and acceptance points
retain bounded individual events. Hit, change and admitted counts are
uncapped aggregations; saturation is explicit. Per-thread scratch storage
keeps a snapshot consistent across a point's clauses, and the per-CPU quota
does not depend on a racy cross-CPU counter. Raw-read/kernel trace budgets
remain separate.

Native rows carry guest uptime milliseconds. The summary uses the existing
`S24-PAD-CLOCK` origin to provide `trace_ms`, directly comparable with raw
sample and producer records; missing origins remain explicit. Inspect
`armed_trace_ms` to ensure probes were active before the press. Output
validity, missing completion, DTrace errors/drops and worker unavailability
remain explicit. No absence claim follows from an exhausted detail budget.

Both observers stop before input/service cleanup. The worker's records are
appended to the main trace only **after its DTrace writer has closed**, so a
later write cannot overwrite them. They use the existing lossless compressed
export. `pad-native-summary.json` is also available as `native` inside
`pad-ipmi-summary.json`. An opted-in run fails observation status if it did
not arm, finish or complete its worker, or reports observer diagnostics.
It preserves the other run artifacts for diagnosis.

### Next S24 command

Reuse the exact tested sp7 modules; this slice needs no kernel rebuild. The
driver builds the optional native registrar with the existing pinned LLVM
toolchain. The private wrapper below disables all QEMU NICs. This is prepared
for the supervisor, not run against the original services by this worker:

```sh
QEMU=/private/tmp/s27-setup/qemu-offline.py SMP=8 MEM=4G \
python3.14 tests/orbis/syscore_explore.py --private-lock \
  --out /Volumes/Dane/orbkit-dev/private/s27-setup-r8 run --label sp8 \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /Volumes/Dane/orbkit-dev/private/s27-setup-r7/runs/sp7/iso/orbis.ko \
  --pad-module /Volumes/Dane/orbkit-dev/private/s27-setup-r7/runs/sp7/iso/s24_pad_test.ko \
  --pad-native-trace --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/private/s27-setup-r7/runs/sp7/iso/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /Volumes/Dane/orbkit-dev/private/s27-setup-r8/frames \
  --opgpu-frame-interval-ms 1000 --wait 180 \
  --pad-script '60:attach,75:press:ps,77:release:ps,120:press:ps,122:release:ps'
```

First require `ready`, `ended`, `worker_complete`, a suitable
`armed_trace_ms`, empty `diagnostics` and no relevant `saturated` stages.
Then compare raw delivery with **public-result → input-gates → ps-dispatch →
callback checks → managed-result → page-check/type/accept**, across all
manager indices. Do not assume the raw port index equals the manager index.

Public PS disappearing implicates Pad conversion/cache/filter state. Public
PS present with a false input gate or absent dispatch narrows the loss to
PSM processing. Dispatch with no physical callback path is distinguished by
callback classification/relative offset. Successful callback/cache activity
with managed Ps0 or disconnected/non-GamePad membership narrows it further.
Managed Ps1 reaching the page exposes its actual latch/type decision. These
are diagnostic branches, not claims about which one caused sp7's failure.

### Validation and handoff

* **55 host Pad/observer tests PASS**, including the exact runtime AWK
  resolver with two eboots, missing/ambiguous/malformed maps, fingerprint
  mismatch, field/identity filtering, status/clock handling, per-stage bounds,
  optional privilege capture, CLI staging and production worker shell with
  successful stop and a registration failure. **23 S24 tests PASS**.
* Native registrar and authored Orbis fixture compile/link with the existing
  pinned LLVM22.1.8, without Sony runtime dependencies. All20 named points
  were registered and the complete native D program compiled/enabled in the
  offline guest. Nine boundary stages were exercised with live authored
  register/structure layouts; unused stages were registered on an uncalled
  fixture point, not claimed as original-code execution.
* **Offline Orbis-jail guest PASS, rc0**, artifacts under
  `/private/tmp/s27-r8`. QEMU `-nic none`, guest onlylo0. Twelve public-state
  calls collapse to four changes; neutral/PS/release reach the public,
  dispatch, managed and page records. An authored fourth phase disables the
  button gate while public PS remains set, and the trace exposes that exact
  condition while managed Ps stays0. This validates the observer's ability
  to distinguish a loss; it does not reproduce or diagnose the original UI.
* The kernel observer simultaneously captured real title-profile privilege
  setters, selectors3/1, level1, both correctly rejected EPERM, and level256
  correctly rejected EINVAL. The full u32 level is retained, not just byte4.
  Selected-PID privilege budget3/3, clock correlation, complete native END,
  no native diagnostics and private summary assertions all passed.
* `git diff --check`: PASS. Full merge gate deferred; no kernel or contract
  value changed. No commit, push, bead closure, architecture/ADR edit,
  protected-path edit, retail-kernel inspection, retail-console/network
  contact or firmware bytes/listings/owner identifiers in git.

Changed files under `tests/orbis/`: `pad_native_trace.py`,
`pad_native_guest.sh`, `pad_trace.py`, `syscore_explore.py`,
`syscore_guest.sh`, `syscore_trace.py`, `images/pad_native_register.c`,
`images/pad_native_trace.c`, `images/pad_native_trace.S`,
`test_pad_native_trace.py` and `test_pad_script.py`, plus this note.
The Beads progress update failed at the shared database lock
(`openat LOCK: operation not permitted`); no tracker change is asserted.
The optional
worker is test infrastructure using existing FreeBSD tracing; it adds no
product input transport. Proposed chapter10 amendment (not applied):

> Separate raw delivery, library conversion, native dispatch and managed
> membership when tracing virtual input. Resolve userspace probe addresses
> from the target's own loader table and pinned source images. Record scalar
> changes independently of polling volume, and retain readiness, loss and
> quota information alongside the boundary values.

## S24 sp8: native observer failed at ISO template lookup (2026-10-29)

**MEASURED, VM tooling:** sp8 did not fail in fasttrap registration. Its
private `trace.txt` records all20 registrar executions and then the worker
output ends with `sed: /mnt/pad-native.d.in: No such file or directory`.
The worker used `set -e`, so this unsuccessful render exited before starting
its native DTrace process. The earlier successful calls let it reach this
line; there was consequently no `pad-native-ready` or `pad-native-end`.
`proc:::exit` reports an exit **reason** in this observer, not the program's
exit status. Reason1 alone did not establish a registrar failure.

The actual sp8 `guest.iso` directory contains `PAD-NATIVED.IN`, whereas its
host staging directory contains `pad-native.d.in`. S24's unchanged
`hdiutil makehybrid -iso` packaging removes the extra dot. FreeBSD cd9660's
case folding cannot restore that dot. The previous offline guest used the
manually staged single-extension `native-template.d` and registered probes
outside the production worker, so it did not cover this packaging boundary.
These are observations about our tooling and authored filenames; they say
nothing yet about where the original ShellUI drops PS.

The production template is now `pad-native-template.d` throughout staging
and consumption. A host regression creates an ISO with the actual S24
packaging arguments and checks both its stored name and template contents.
The worker verifies its required staged files before registering probes,
reports a successful registration count, reports the exact failed stage and
helper exit status, and always emits its exit status and current phase.
Unanticipated `set -e` exits also get an `unexpected-<phase>` reason. Native
registrar argument/open/ioctl/close failures report the operation, numeric
errno and return value without addresses or observed process/device data.

The small worker log and DTrace stderr now appear as a plaintext
`=== pad-native ===` section in `results.log`, exported separately to
`pad-native.txt`. They remain in the existing lossless trace export.
`pad-native-summary.json` additionally exposes `worker_status` (status and
phase), `worker_failures` and `registered`; it retains support for the old
success marker. No kernel, HID sample values, privilege values, firmware
files, pins or architecture/ADR documents changed.

Validation:

* **56 host Pad/observer tests PASS**, including the real ISO name/content
  round trip, successful worker stop, injected helper status17, missing
  template rejection and an unanticipated loader status23 with its phase.
  **23 S24 host tests PASS**. Shell syntax and `git diff --check` PASS.
* **Offline guest PASS, rc0**, artifacts `/private/tmp/s27-r9`. The guest
  mounts an ISO built with S24's packaging arguments and runs the production
  worker, registrar, resolver and unmodified native D template. Only the
  three module-map rows and stage offsets describe the authored fixture
  instead of original userspace; real jail process discovery and image
  hashing remain active. All20 registrations succeed; ready/end and worker
  status0/phase complete are present, with no observer diagnostics or
  saturated stages. Authored public changes are neutral/PS/release/PS;
  managed/page probes and three page-accept hits are recorded.
* Guest negative cases produce a missing-template preflight failure and a
  native ioctl failure with errno3 for a nonexistent target. The latter
  confirms that an actual registrar syscall failure is now distinguishable
  from the process-provider exit reason. QEMU has `-nic none`, guest onlylo0;
  no original services, console or network were contacted.

### Next S24 command after sp8

No kernel rebuild is needed. Use the owner's current module artifacts and
backend; the driver rebuilds the registrar during staging:

```sh
QEMU=/private/tmp/s27-setup/qemu-offline.py SMP=8 MEM=4G \
python3.14 tests/orbis/syscore_explore.py --private-lock \
  --out /Volumes/Dane/orbkit-dev/private/s27-setup-r9 run --label sp9 \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /Volumes/Dane/orbkit-dev/obj/s27setup3/orbis.ko \
  --pad-module /Volumes/Dane/orbkit-dev/obj/s27setup3/s24_pad_test.ko \
  --pad-native-trace --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /Volumes/Dane/orbkit-dev/private/s27-setup-r9/frames \
  --opgpu-frame-interval-ms 1000 --wait 180 \
  --pad-script '60:attach,75:press:ps,77:release:ps,120:press:ps,122:release:ps'
```

First require registered20, ready/end/worker_complete true,
worker_status status0/phase complete, empty diagnostics/failure list and an
arming time before the scripted input. Then compare public-result,
input-gates, PS dispatch, callback checks, managed-result and page decisions
at each PS edge. If registration or enabling fails, `pad-native.txt` and the
plaintext results section must explain why. This change restores observation;
it makes no claim that the setup page will advance. Bead op-hdt.6 stays open;
its attempted progress note was blocked by the local Dolt LOCK permission
error. No commit was made.

## S24 sp9: dedicated topology, not the measured HID type (2026-10-29)

**MEASURED, VM:** sp9's native observer armed before input. The first PS at
about75.6s reaches public state but PSM's start/button-enable/callback gates
are closed. They open around100s. At about120.6s the next PS crosses public
state, the input gates, kind18 press dispatch, the physical callback/cache,
and managed SystemButtons.Ps1. The page observes connected1/type3/Ps1 with
its first-press latch clear. Its type comparison returns false. The sample
key, conversion and PS path therefore worked on that second press; the
rejection is the hardware classification.

### Correction to the earlier page analysis

The previous note and authored fixture conflated two different managed
enums. `ControllerInfo.Type` has field signature **HardwareType**, not
`InputDeviceType`. The latter describes `ControllerInfo.Capability` and
contains GamePad=1 as a bit flag. The former names **Dualshock4=1** and
**DedicatedController=3**. Both constants and field types are retained in
the fingerprinted Orbis assembly's managed metadata.

The page boxes HardwareType1 and the returned HardwareType, then performs
its virtual equality check (app+0x37e036..+0x37e063). It requires
**Type == HardwareType.Dualshock4 (1)**, not `HasFlag(GamePad)`. Type3
would pass an invented bit0 check; it fails the actual equality, exactly as
sp9 observed. Earlier predicate text above and the contract have been
corrected. Connected, Ps==1, the first-check/release latch and the absence
of a USB/ConnectionType predicate remain as previously sourced. No page
logic or original executable is patched.

### Source of managed type3 and the sourced correction

The P/M/S/app fingerprints and userspace-only address convention above still
apply. This trace distinguishes four different type namespaces:

| Boundary | READ source and effect |
|---|---|
| Kernel Mbus logical event | Its class/usage selects the discovery branch. SysCore +0x7107a/+0x71088 uses the class0 table at +0xb1bec. Usage4 selects +0x71ddc, which sets logical kind12 even when HID type is1. Usage0 selects +0x71098 -> +0x721c3. |
| HID metadata | Both branches fetch `0x80104801`. The standard branch at S+0x72215..+0x72245 admits HID type1; +0x7225c..+0x72271 recognizes VID054c/PID05c4; +0x729e4 sets logical kind2. Identity and pairing still follow the original common discovery path. |
| PSM native controller kind | M+0x285eb..+0x28679 maps the Mbus listing's kind at +12 to the scanner's native kind: logical2 -> native1; logical12 -> native3. The consistency table at M+0x1b2644, consumed at +0x2829e..+0x282c4, independently has these same mappings. This classification is carried through the existing controller state, not read from a new ioctl byte. |
| Managed HardwareType | M+0xb6740/+0xb6781..+0xb679a maps the native kind through +0x21d408 into ControllerInfo+12. Native1 -> Dualshock4(1); native3 -> DedicatedController(3). The managed wrapper and the page receive this result. |

**MEASURED-R2 rechecked privately:** all40 successful nested captures of
`hid_info` and all40 of `hid_controller_info` have **HID type byte+0 =1**,
flags+36=0x1b7 and detail+40=0x81000000. These are four captures per successful
phase: initial neutral, seven button phases, reconnect and reconnect_cross.
Detach has no successful getter capture. No serial/MAC-like field, key,
handle or user ID is reproduced. The result file's absent post-close
`run.end` receipt remains expected; the parent klog receipt established
completion in the earlier round2 analysis.

The kernel already returns these measured type/flags/detail values from
both getters. Changing HID type1 to another value would contradict the
capture and would not remove usage4's hardcoded kind12. Controller-info
`0x8010480e` feeds Pad metadata and dimensions, but it does not supply this
managed hardware classification. Neither its private identity bytes nor
those in `0x80104801` need changing.

The fix is the logical Mbus event's **usage4 -> usage0**, on attach, detach,
late-open snapshots and overflow recovery. This is a **READ userspace
classification dependency** applied to the **ASSUMED authored topology**;
the title could not open retail Mbus, so usage0 is not relabeled as a retail
capture. The USB parent, local keys, pair and identity remain synthetic.
No button, raw conversion or timestamp values changed.

SysCore's standard Pad port path also needs to work: S+0x46a80 maps Pad
type0 to mask0x100000, and +0x6b803/+0x6b811 allocates
**0x10000000 | slot**. Dedicated type2 uses +0x6b8c4 and base0x10020000.
Both call the existing bounded24-slot allocator. The HID domain now admits
both sourced families with independent route bits, preserving all existing
jail/profile/handle/generation checks and sample cursors. Other families
remain EINVAL. Physical detach clears both families. No user binding,
login, IPMI reply or setup-specific success is manufactured. Contracts
retain ASSUMED policy and the unsourced raw-field/capture qualifications.

### Worker diagnostics and observation lifetime

sp9 reports `target-exited`, worker status1/phase observing, after a complete
registered20/ready/end trace. Its target exits around252s; the run's
180-iteration observation loop has already ended and final process/stack
diagnostics are underway. The old parent left native observation running
through those slow snapshots. Native cleanup now runs at the **WAIT window
boundary**, before the final snapshot section, and still closes its DTrace
writer before export. A target/observer exit during the requested window
continues to be a failure; the summary does not mask those diagnostics.

### Validation and next S24

* **89 focused host tests PASS:** HID6, Mbus4, Pad/observer56, S24 driver23.
  HID production handlers run under ASan/UBSan. Both complete raw-read test
  paths run with independent standard/dedicated bindings; all24 slots,
  cross-family isolation, detach clearing, invalid-family/boundary errors,
  jail/profile checks and measured metadata are checked. The worker regression
  verifies that a target exiting inside observation still fails explicitly.
  Mbus checks the new usage0 across attach/detach/snapshot/overflow cases.
* **117 contract tests PASS; contract check PASS.** Shell syntax and
  `git diff --check` PASS. The complete65-source orbis module builds and
  links at `/private/tmp/s27-r10/module/orbis.ko`.
* **Offline guest PASS, rc0, 170 checks**, artifacts `/private/tmp/s27-r10`.
  The rebuilt module boots in an isolated authored image. HID/handle/raw
  tests execute with both port families, and Mbus verifies usage0 events.
  The authored native fixture now uses exact hardware equality: type3/Ps1
  is rejected; type1/Ps1 yields page-accept. The production worker from the
  mounted ISO stops while its target remains alive, then the target exits;
  ready/end/worker_complete are true, registered20, diagnostics and saturated
  stages empty. This validates authored plumbing, not original-service UI
  navigation. QEMU `-nic none`, guest onlylo0; no console/network/retail kernel.

Run the original services with the rebuilt orbis module and the owner's
unchanged pad producer/backend. Press/release at130/132s and140/142s, after
sp9's observed100s start and116.5s page checks:

```sh
QEMU=/private/tmp/s27-setup/qemu-offline.py SMP=8 MEM=4G \
python3.14 tests/orbis/syscore_explore.py --private-lock \
  --out /Volumes/Dane/orbkit-dev/private/s27-setup-r10 run --label sp10 \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /private/tmp/s27-r10/module/orbis.ko \
  --pad-module /Volumes/Dane/orbkit-dev/obj/s27setup3/s24_pad_test.ko \
  --pad-native-trace --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /Volumes/Dane/orbkit-dev/private/s27-setup-r10/frames \
  --opgpu-frame-interval-ms 1000 --wait 180 \
  --pad-script '60:attach,130:press:ps,132:release:ps,140:press:ps,142:release:ps'
```

Expected native evidence is connected **type1**, page-type accepted1 and,
on a fresh PS with open gates, **page-accept** followed by the original
navigation callback. Inspect frames after130s for the setup transition.
If a new condition blocks progress, the native chain remains observable.
Require worker status0/phase complete and empty diagnostics for the window.
The bead remains open; the attempted op-hdt.6 progress update was blocked by
the local Dolt LOCK permission error. No commit was made.
