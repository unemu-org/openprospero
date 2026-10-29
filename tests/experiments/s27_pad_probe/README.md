# S27 installed pad probe, round 2 — owner runbook

`op-hdt.3`, branch `s27/pad-probe-2`, based on `s27/setup`.
**Prepared only. No console execution or retail measurements are claimed.**
This is the existing ordinary installed PS4 **11.00** title **TMPS10060**,
“OpenProspero S27 pad probe”, content label `OPS27PADPROBE000`.
Reinstall this title and launch it from the console menu, in the foreground.
Never send this source through `ps4-abi run`.

The exact scope is [Second installed-title probe round](../../../docs/research/s27-setup.md#second-installed-title-probe-round-exact-contracts-to-capture).
Round 2 adds owned Mbus observation and the specified raw HID calls. It replaces
round 1's battery/key-zero, USB enumeration, history/late-reader and idle phases.
Denial, absent exports and failed conversions remain results. No routing,
privilege, login, focus, transport or device configuration workaround is used.

## Build and inspect locally

Run from the worktree root in **bash**, with the existing local kit and SDK.
All outputs must stay outside git. These commands do not contact the console.

```bash
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="${OO_PS4_TOOLCHAIN:-$HOME/.local/opt/openorbis}"
export PS4ABI_CONSOLE_RUN="$HOME/src/orbis-ports/ps4-abi-console-run"
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"
export S27_OBJ=/Volumes/Dane/orbkit-dev/private/s27-build-2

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

The build retains `-Wall -Wextra -Werror`, corrected compatibility headers,
local fatal handling, the exact final libkernel/provider import inventory,
and no compatibility archive/libc16 objects, optional kit runtime or SDL.
`stage.py` rejects unknown imports/providers, generic abort reporters and extra
staged modules. Mbus and `scePadGetDeviceId` are resolved by name among this
process's loaded modules; they add no direct imports or private-module loader.
The manifest hashes own sources, SDK headers, eboot and local staged modules,
records checkout revisions, and identifies round 2 / capture schema 3. Retain
that manifest and the exact dirty source tree with the private capture.

## Package locally

Use the same packager as the existing title. Signing must finish successfully.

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

If AppleCrypto rejects RSA key import in the worker sandbox, rerun this command
in the owner's normal shell. A file left by failed signing is not installable.
If the external volume is unavailable to the worker, its build can be retained
under `/private/tmp/s27-build-2`; the owner can rebuild at the path above.
Keep packages, runtime modules, logs, identities and raw buffers outside git.
No retail Sony kernel is needed, opened or analyzed.

## Install, capture and run — owner actions only

Use the existing private address settings. Set `ORBIS_CONSOLE` in the owner's
shell so the deploy and logging tools select the same console.

1. Archive any earlier `/data/s27-pad-probe.log` before launching again; each
   launch replaces it. Start with one normally associated DS4, logged into
   the intended user. Note USB/Bluetooth settings privately. A cable alone
   does not establish the active transport; the probe never switches it.
2. Upload and then install the package through the normal package installer:

   ```bash
   "$ORBIS_KIT_DIR/scripts/ps4/deploy.sh" --pkg "$S27_PKG" --name s27-pad-probe
   ```

   Install `/data/pkg/s27-pad-probe-YYYYMMDD.pkg`, replacing TMPS10060.
   Upload alone does not install or launch it.
3. Start the usual klog collector before launch, in another terminal:

   ```bash
   export S27_RUN="$(mktemp -d /private/tmp/s27-pad-capture.XXXXXX)"
   PS4_LOG_DIR="$S27_RUN" "$ORBIS_KIT_DIR/scripts/ps4/logs.sh" klog
   ```

   Preserve `S27_RUN` for retrieval and retain the raw klog through `run.end`.
4. Launch **OpenProspero S27 pad probe** from the console menu. The app checks
   11.00, initializes its local clients, opens the title user's Pad handle,
   its own read-only HID fd and its own O_RDWR Mbus fd. Mbus denial is expected
   to be possible and does not authorize a bypass. A black screen or missing
   DONE is an incomplete run: retain klog and close through the normal Shell.
5. Read each phase screen, then **press and release OPTIONS** to arm that
   phase. Perform the action during its five-second preparation and two
   four-second observation halves. OPTIONS never advances a sampling window.

| Phase token | Owner action |
|---|---|
| `initial_neutral` | Connected, all buttons released. |
| `cross`, `circle` | Hold the named button at HOLD; release at RELEASE. |
| `dpad_up`, `dpad_right`, `dpad_down`, `dpad_left` | Hold only that direction at HOLD; release at RELEASE. |
| `ps` | Press PS at HOLD, then release. If Shell opens, return through the normal menu. Note privately whether focus/suspension interrupted observation. |
| `detach` | Arm while connected; disconnect the controller during preparation and leave it detached through observation. A USB unplug with Bluetooth still connected is not a detach; use the ordinary owner-controlled disconnect action without changing settings through the probe. |
| `reconnect` | Arm using the owner file if needed; reconnect during preparation and leave buttons released. The probe creates fresh owned handles and resolves fresh identities. |
| `reconnect_cross` | Hold cross at HOLD; release at RELEASE. |

If OPTIONS is unavailable, upload the exact token currently shown:

```bash
# Replace reconnect with the phase currently awaiting arming.
printf '%s\n' reconnect > "$S27_OBJ/s27-pad-probe.next"
"$ORBIS_KIT_DIR/scripts/ps4/deploy.sh" \
  --also "$S27_OBJ/s27-pad-probe.next:/data/s27-pad-probe.next"
```

The app reads this file only while awaiting its exact token and never changes
it. Before repeating a run, empty a stale `initial_neutral` token. Arming has
an independent 120-second deadline; the shared watchdog bounds the whole
process, including blocked calls and file I/O, to 30 minutes. A guard violation
retains the failed capture and stops further device API calls, including normal
resource cleanup and VideoOut updates on possibly corrupted state. The screen
stays unchanged; only file/klog evidence records the failure. Close the title normally.

Public ReadState pairs run nominally at 20 ticks/sec; raw sample pairs run at
most every 200 ms, with public/Mbus observations on the same timeline. Logging
the entire arena can lower this rate substantially. Use actual timestamps and
sampling gaps, not the nominal rate. A phase boundary snapshot queries metadata
with both fills. The full run may produce a large log; allow private storage
for it. PS absence in title reports cannot exclude system-only delivery.

6. After DONE, fetch the file before another launch:

   ```bash
   PS4_LOG_DIR="$S27_RUN" "$ORBIS_KIT_DIR/scripts/ps4/logs.sh" s27-pad-probe
   ```

   This retrieves `/data/s27-pad-probe.log` through the existing FTP service.
   Creation mode **0666** makes it fetchable by that service, unlike round 1's
   formerly private mode. The same records go to klog, except `run.end`: with
   `PS4ABI_RUN_END_KLOG_ONLY`, that receipt is emitted only after successful
   fsync and close. DONE requires that success. Retain both channels, then
   close via Shell and stop klog. Keep partial evidence if anything fails.

## Parse privately

```bash
python3 tests/experiments/s27_pad_probe/parse.py \
  "$S27_KLOG_CAPTURE" > "$S27_RUN/facts.txt"
```

Use **one** complete klog capture from `run.begin` through post-close `run.end`.
Do not concatenate it with the file; duplicate sequences are rejected. A fetched
file can be summarized too, but returns 2 with **finalization unconfirmed**:
it cannot attest to its own successful close. Return 0 requires the ordered
phase windows, setup/cleanup, counts, complete allocation captures and klog
receipt; API errors and explicit conditional skips remain valid observations.
Schema 3 is intentionally distinct from the previous round's schema 2.

The parser reassembles 192-byte chunks by trial, target, role and before/after
boundary. It rejects missing/overlapping chunks, changed allocation identity,
aliased outputs, invalid pointers/outer inputs, wrong CF channels and failed
guards. Unknown skip details, export names/availability and other displayed
symbolic values are rejected and withheld even in invalid summaries.
Output withholds user/public/local identities, handles, addresses,
node names and raw bytes. It reports status/counts, complete changed extents,
public button candidates, metadata candidate offsets and notification/callback
ordering brackets. Field meanings and physical actions require owner review.
IPMI notifications remain distinct from raw kernel topology events.

## Source and safety review

The public SDK still supplies only the established Pad/UserService/UI types.
The additional call signatures were checked against the supplied **11.00
userspace** source ledger in [s27-setup.md](../../../docs/research/s27-setup.md#sources-and-evidence-boundaries)
and the existing private userspace listings. No instruction listings or Sony
image bytes are copied into this repository. Module-relative offsets below are
ABI metadata; they are not claims of console execution.

| Boundary | Reviewed contract and limits |
|---|---|
| Mbus init | `int sceMbusInit(void)`, M+0x32c0; idempotent process-local IPMI client, also used by Pad. No other process's client is borrowed. `sceMbusTerm` is a no-op at M+0x3570 and is not called. |
| Enumeration | `int sceMbusGetDeviceInfoByCondition_(condition,start,out,capacity,count_out,aux_out,stride)`, M+0x41a0 → +0x18b0, method 28. Initializer M+0x4170 sets first four words to all ones, zero body, user -1 at +200. Wildcard snapshot starts at 0, capacity 16, stride 256. The return bounds copied records; both independent u32 outputs and all 4096 bytes are captured. Saturation/ambiguity is explicit, never a reason to select an arbitrary device. |
| Public identity | `int sceMbusGetDeviceInfo_(u64 id,void *out,int size)`, M+0x4090 → +0x1300, requires 256. Public id is record +0 (ShellUI I+0x15b535). Select only a unique public record whose successful bus-0 conversion matches the title's Pad key in both enumeration trials; preserve the entire record privately. |
| Conversions | `int sceMbusConvertToLocalDeviceId2(u64 id,u32 bus,u64 *out)`, M+0x5800; bus 0 and 1 independently. Older `int sceMbusConvertToLocalDeviceId(u64 id,u32 *key,u32 *bus)`, M+0x57e0. Both outputs are captured separately with two fills; zero/sentinel/failed/unstable results cannot supply raw query keys. |
| Own subscription | `int sceMbusEventCreate_(u32 mask,void *queue,int count,const callbacks *,void *arg)`, M+0x4ac0/+0x4ad0; five public arguments, wrapper supplies its internal sixth. Use ShellUI's observer mask 0x5fffff (I+0x174d28), NULL queue for the library's own 32×48 allocation, direct callback NULL and a queue-ready callback that only increments an atomic ordering counter. Local slots are 0..7; destroy only the returned slot using `int sceMbusEventDestroy(int)`, M+0x5010. No bus-status-control subscription or global raw stream consumption. |
| Own receive | `int sceMbusEventReceive(int slot,void *out,int count,int blocking)`, M+0x51b0. Count 1, blocking 0, full 48-byte IPMI envelope, at most 32 per tick. Empty/error returns are retained; the ready counter brackets each receive. Consecutive fills can consume different events. |
| Public Pad | SDK Init/Open/Close/ReadState for actual initial user, standard port/index. Runtime `int scePadGetDeviceId(int handle,u32 *key)`, P+0x5a00, after ReadState. This is a device key, not a public Mbus id or a raw handle. Invalid/unstable keys skip keyed HID getters. |
| Raw Mbus | Own O_RDWR `/dev/mbus` open. If permitted, only `0xc0288c01`: signed converted key +0, selector 0 +8, separately converted bus 1/0 +12, zero +16..39. No read, property, power or suspend call. Never substitute key zero/one or infer a raw tuple from an IPMI envelope. |
| Raw HID lifecycle | Own O_RDONLY `/dev/hid`; `0x800c4802` exactly `{3,0xffffffff,0}`. Nonnegative raw return is this registration's handle. `0x80084803` exactly `{3,raw_handle}`, once per owned registration; library handles close only through `scePadClose`. |
| Raw reports | `0x8030482e`, 48-byte outer with own raw handle +0, sample pointer +8, count 1 +16, independent guarded u32 pointers +24/+32, zero padding/flags. Separately mapped 16-KiB-rounded data arena captures **all 64×168=10752 bytes**, including the tail, plus both scalars and outer before/after. Scalars have no asserted meanings. |
| Raw metadata | `0x80104801` / `0x80104823`: valid same-controller Pad key +0, zero padding +4, nested pointer +8; **512-byte** guarded nested capture each, two fills. `0x8010480e`: own library Pad handle and **64-byte** nested arena. `0x8010480f`: pointer +0, selector 3 +8, zero +12, **8-byte** nested counter. No key inferred from a raw sample's unestablished layout. |

Every ioctl captures exact outer inputs, nested addresses/capacities, before
and after bytes, raw rc/CF/derived errno, guards and timing. `entry_us` and
`completion_us` bracket the syscall itself; `start_us` includes the preceding
before-buffer logging. Successful raw calls report errno 0 rather than stale
libc errno. Public calls report immediately captured library rc/errno and
`cf na`. Two-fill changes are lower bounds on writes, not field definitions.
Metadata guards include every prefix/suffix byte and unused 512-byte envelope;
report guards include the complete leading/trailing 16 KiB and unused rounded
arena. Detach/reconnect closes only owned registrations/Pad handles, clears the
key, and requires fresh reads/getters/conversions before keyed metadata.

Local infrastructure retains the owner token, shared logger/watchdog, clocks,
UserService local client/event dequeue and CPU framebuffer. No USB descriptor,
raw stream, process inspection, injection/hook, other-process handle, focus/
privilege setter, routing/login mutation, rumble/LED or report-output call is
added. Offline tests execute the real phase controller with asserting API/raw
call doubles and synthetic original test data; they never link `raw.c` or
connect to the console. `test_safety.py` verifies the fatal boundary, guards,
exact import gate and build policy. Keep the console capture private; only
reviewed aggregate facts may enter research notes or OrbAtlas.
