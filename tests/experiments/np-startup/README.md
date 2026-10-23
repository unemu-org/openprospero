# Main-entry NP heap calibration (TMPS10055)

Owner-authorized op-mol.42 experiment. The worker runs the VM only. Console
commands below are for the supervisor; **none were run here**. See
[the research note, N23–N28](../../../docs/research/t2-dynlib-startup.md).

The two retail observer-title attempts failed because the app-local observer
was never loaded. Moving its export away from zero did not repair that failure.
The complete second crash census already contains NpCommon and NpManager.
Our VM auto-loaded the observer from the same title: this is a measured startup
discovery difference, not evidence of a zero-valued-symbol lookup restriction.
The old observer source/build/order machinery is removed. No kernel fix is made.

## What runs

The eboot keeps real, uncalled import references to `sceNpCheckNpAvailability`
from NpManager and `sceNpArchInit` from NpCommon. **Neither is called.** Only
PLT address references (`lea name@PLT`) are retained: the old function-pointer
array introduced DATA relocations and therefore exercised the owner's
eager-DATA refusal instead of ordinary preload. The verifier now requires
exact JUMP_SLOT imports. This source revision needs a new binary/VM identity;
earlier retail run hashes remain historical. Only
ordinary system-library dependencies remain; no own PRX, observer import or
post-link dependency reordering is used. The standard kit eboot helper builds
it, and the verifier checks the exact dependency set and encoded import identities.

There are three snapshots, emitted in this order:

1. **Phase 2:** the first action in main, before logger setup or title work.
2. **Phase 4:** immediately before the single Sysmodule load, after saving
   phase 2 diagnostics. No logging intervenes between this snapshot and the call.
3. **Phase 3:** immediately after that call returns.

There is no phase 1, early initializer, or startup-loop observation. These
records answer the narrower question: **after ordinary title startup, does
NpCommon still have its global backing and mspace handle, or did cleanup
already destroy them?** They cannot identify every earlier initializer/caller.

Each phase queries 592/659 (bounded to 128 handles), 608 flags 1/2, 649
indexes 1/8 and 591 start-name/NID/anchor data for NpManager and NpCommon.
Private diagnostics retain list order, handles, bases, references, raw init
pointers with null flags, architecture/mode words, backing and mspace handle.
State reads require matching READ 11.00 export anchors and readable segment
bounds. No code bytes are read or query-derived addresses called. These are
sequential snapshots, not atomic observations of background initialization.

Summary output reports categorical presence/readability and common heap
`present` (both backing and handle nonzero), `absent` (both zero), `partial`,
or `unavailable`. `lifecycle failed_cleanup` requires the validated N4 cleanup
word and both pointers cleared. `present` alone does not prove allocator health;
`absent` alone cannot distinguish not-yet-initialized from destroyed. The exact
architecture word remains private. A failed anchor is unavailable, never zero.
Load transitions remain indirect; unchanged state does not prove no callback ran.

## Exact title load API

The SDK exposes `sceSysmoduleLoadModuleInternal(enum OrbisSysModuleInternal id)`
with a 32-bit ID. The title calls it **once with `0x8000000d` (NpManager)**.
This argument-free API forwards size 0/null arguments if Sysmodule reaches
LoadStartModuleForSysmodule; its own bookkeeping can short-circuit the load.
No public 16-bit `OrbisSysModule` ID names NpManager in this SDK. Using its
internal ID through the 16-bit public declaration would truncate it.

ShellCore's WithArg size-4/mode-1 path is not used; a supported ordinary-title
contract for it is unestablished. Both retail crashes preceded the argument-free
call, so they say nothing about its permissions. A returned rejection is a valid
measurement. No availability, account, login, title-data, settings or network API
is called by our code. Only original module start can do its normal IPC/network
work. There are no retries, unloads or terms. The standard logger writes its own
`/data/opexp.log`; after completion the title idles for a PS-button close.

## Build or rebuild locally (bash; no console)

Build outputs stay outside the worktree. This uses the same kit, overlay, CRT,
logger, formatter and package tools as [the experiment host](../host/README.md).
`build-sup` may be reused: configuration removes the old observer target, and
verification removes its stale PRX from `pkg-stage`. Old build outputs elsewhere
are ignored. No orbsdk observer builder or SELF rewriter is needed.

```bash
export WT="$HOME/src/orbkit-dev/.worktrees/openprospero-np-alloc"
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="$HOME/.local/opt/openorbis"
export PS4ABI_CONSOLE_RUN="$HOME/src/orbis-ports/ps4-abi-console-run"
export NP_OBJ=/private/tmp/op-np-alloc/title/build-sup
cd "$WT"
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"
cmake -S tests/experiments/np-startup -B "$NP_OBJ" \
  -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
  -DPS4ABI_CONSOLE_RUN="$PS4ABI_CONSOLE_RUN" -DPS4_BUILD_PKG=OFF
cmake --build "$NP_OBJ" -j 4
cat "$NP_OBJ/pkg-stage/np-startup.json"
shasum -a 256 "$NP_OBJ/pkg-stage/eboot.bin" \
  "$NP_OBJ/pkg-stage/sce_module/libc.prx" \
  "$NP_OBJ/pkg-stage/sce_module/libSceFios2.prx"
```

Manifest schema 2 requires `capture=main-entry`, phases `[2,4,3]`, and hashes
of the eboot and both SDK PRXs. Old observer manifests or staged observer files
are refused by both VM runners. `PS4_BUILD_PKG=OFF` still stages the complete
app; it does not sign a PKG. Keep this stage for the exact retail comparison.
The worker's current outputs are `build-main-entry` and `vm-main-entry` beside
`build-sup`; the old worker/supervisor observer builds are historical only.

## VM with the same payload

The focused runner boots a snapshot of the existing Sony-userspace image with
eight CPUs/4 GiB, real title libkernel and an isolated Sony jail/VNET. It uses
`title_guest.command`, tar staging to preserve filename case, bounded execution,
private capture, title cleanup and VM shutdown. The disk image is not modified.

```bash
PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/np_startup_guest.py \
  --app "$NP_OBJ/pkg-stage" \
  --image "$HOME/src/orbkit-dev/obj/s24/image/openprospero.qcow2" \
  --out /private/tmp/op-np-alloc/title/vm-supervisor-main-entry
```

The output directory must be new. It contains identity, private logs/status,
and safe `summary.txt`. `COMPLETE` means the three bounded phases and completion
markers were captured and cleanup succeeded; it is not NP-start success or a
retail compatibility claim. Missing anchors/targets remain inconclusive for
state even if the bounded metadata observation completed.

The standard title gate builds/selects only this calibration when
`OP_NP_STARTUP_TITLE=1`; an explicit `OP_TITLE_APP` must have a matching schema-2
manifest. The ordinary experiment host remains the default. For the supervisor
in a build-enabled workspace:

```bash
OP_NP_STARTUP_TITLE=1 OP_TITLE_REQUIRED=1 \
OP_PS4_FW="$HOME/src/orbkit-dev/obj/ps4fw-11.00/11.00" \
ORBIS_KIT_DIR="$ORBIS_KIT_DIR" tools/check.sh orbis --only title
```

This is a partial gate, not a merge gate. No retail `.expected` is invented.

## PKG and console — supervisor only

**PKG signing must succeed locally before upload/install.** The existing signer
failed in the worker sandbox's AppleCrypto RSA key import in prior attempts;
the supervisor successfully packaged the earlier titles locally. Package the
new staged payload, with **no observer extra**. Do not install an old PKG left
from a failed signing attempt.

```bash
export PKG="$NP_OBJ/IV0000-TMPS10055_00-OPNPSTARTUP00000.pkg"
"$ORBIS_KIT_DIR/scripts/ps4/make-pkg.sh" \
  --eboot "$NP_OBJ/eboot.bin" --out-dir "$NP_OBJ" \
  --title-id TMPS10055 --title 'OpenProspero NP startup calibration' \
  --content-label OPNPSTARTUP00000 --sdk "$OO_PS4_TOOLCHAIN" \
  --extra "$NP_OBJ/np-startup.json:np-startup.json" &&
test -s "$PKG" &&
shasum -a 256 "$NP_OBJ/pkg-stage/eboot.bin" \
  "$NP_OBJ/pkg-stage/sce_module/libc.prx" \
  "$NP_OBJ/pkg-stage/sce_module/libSceFios2.prx" "$PKG"
```

The three payload hashes must match the new VM identity. Then deploy using
the existing tooling:

```bash
export NP_RETAIL=/private/tmp/op-np-alloc-retail
mkdir -p "$NP_RETAIL"
"$ORBIS_KIT_DIR/scripts/ps4/deploy.sh" --pkg "$PKG" --name opexp-np
```

Install `/data/pkg/opexp-np-<timestamp>.pkg` in the package installer, replacing
TMPS10055. No cfg is needed. Before launching, start record in another terminal
with the same exports and the owner's existing private log settings. The
current `record` CLI has no `--root` option:

```bash
export PS4ABI_SETTINGS="${PS4ABI_SETTINGS:-$PS4ABI_CONSOLE_RUN/ps4-abi.local.toml}"
test -r "$PS4ABI_SETTINGS"
mkdir -p "$NP_RETAIL/record-main-entry"
(
  cd "$NP_RETAIL/record-main-entry"
  ps4-abi record t2_np_startup --binary "$NP_OBJ/eboot.bin" \
    --source "$WT/tests/experiments/np-startup/main.c" \
    --settings "$PS4ABI_SETTINGS" --hardware "$NP_RETAIL/record-main-entry/hardware" \
    --captures "$NP_RETAIL/record-main-entry/captures"
)
```

Launch **OpenProspero NP startup calibration**. Wait for run.end/host done,
then close with the PS button. Download and extract the summary privately:

```bash
PS4_LOG_DIR="$NP_RETAIL/logs-main-entry" "$ORBIS_KIT_DIR/scripts/ps4/logs.sh" opexp
NP_LOG=$(rg --files "$NP_RETAIL/logs-main-entry" | rg '/opexp[.]log$' | sort | tail -n 1)
test -n "$NP_LOG"
python3 "$WT/tests/experiments/np-startup/summary.py" "$NP_LOG" \
  --out "$NP_RETAIL/summary-main-entry.txt"
```

Full logs/record captures contain `_private` numeric diagnostics and remain
private. Publish/compare only the whitelisted summary. Old observer summary
records are rejected. No console command above was executed by the worker.

## Outcome table

| Main-entry / before / after observation | Supported interpretation |
|---|---|
| Phase 2 common has backing and mspace handle | Ordinary title startup left heap storage present; inspect the private architecture word. This alone does not test an allocation. |
| Phase 2 common has the N4 failed-cleanup word and both pointers cleared | Startup has already destroyed the global heap; compare VM/retail service/order evidence. |
| Phase 2 common has no backing/handle but a different word | Absence is measured; destroyed versus never initialized is unresolved. |
| Phase 2 and phase 4 differ | Logger setup or elapsed/background work changed state before the explicit load. |
| Load changes instance, references or validated state between 4 and 3 | An explicit-load transition is observed; initializer invocation is indirect. |
| Successful load, unchanged instance/references/state | No observable first-start transition; Sysmodule bookkeeping/idempotence may explain it. No proof that no callback ran. |
| NP differs between 592 and 659 | Distinct visibility in the same phase; no universal eligibility mask inferred. |
| Load is rejected on retail | Record the title-path error; do not inject WithArg/mode 1. |
| Partial pointers, invalid anchor/range, duplicate target, truncation or query failure | The affected state observation is inconclusive; keep diagnostics private. |

The retail crash list is evidence of objects present and their reported order,
not a measured timeline of initializer calls. This title does not establish
ShellCore's profile or authorize a generic loader activation fix.
