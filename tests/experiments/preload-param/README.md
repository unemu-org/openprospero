# Matched process-name preload calibration (TMPS10057 / TMPS10058)

Owner-authorized op-mol.42 follow-up to the
[original-userspace parameter reading](../../../docs/research/t2-preload-param.md).
Based on [dynlib599](../dynlib599/README.md)'s bounded own-slot reader and
snapshot VM transport. No console contact by the worker; only the supervisor
runs the retail commands below. No loader change, Sony patch or observer PRX.

## Pair and capture

One freestanding ELF supplies both titles. The **only OELF difference** is
the 17-byte string addressed by `sceProcParam+0x18`: control
`OpPreloadControl`, SPC `SceSpcPlayerCore`. Both have size `0x50`, magic
`0x4942524f`, version 3 and SDK `0x01000051`. SDK below 2.50 forces the
ordinary table path regardless of the appinfo selection mask. SPC's empty
walk additionally requires successful syscall 612, which each title records.
Valid libc/memory/filesystem parameter blocks remain present.

`build.py` converts one linked ELF, copies that OELF, changes only the own
name buffer, then wraps both with the existing orbsdk fake-SELF writer.
`verify.py` checks the final OELFs differ nowhere else. The SELF files also
differ in their **derived integrity digest**; their embedded headers and all
other payload bytes are checked equal. No code, dependency, attribute,
relocation, embedded title-ID or build-stamp difference is introduced.
TMPS10057 and TMPS10058 are **package metadata**, permitting side-by-side
installation. SFO `TITLE` and other settings stay equal; `TITLE_ID` and
`CONTENT_ID` necessarily differ. This package-identity difference remains
a possible upstream retail-policy confound; it is absent in the direct VM
runs, which execute both at `/app0/eboot.bin` under the same title profile.

| Target | Uncalled strong PLT-only import | Role |
|---|---|---|
| Random | `sceRandomGetRandomNumber` | Outside both preload tables; retail TMPS10056 negative control. |
| Rtc | `sceRtcGetTickResolution` | Title-table member. |
| NpManager | `sceNpCheckNpAvailability` | Title-table member. |
| NpCommon | `sceNpArchInit` | Title-table member. |
| libkernel | `sceKernelGetCompiledSdkVersion` | Runtime/bootstrap control. |
| LibcInternal | `malloc` | Expected early provider; never allocate through this import. |
| Sysmodule | `sceSysmoduleLoadModule` | Expected by main; imported but **never called**. |

The final verifier requires exactly these seven DT_NEEDED/provider identities,
one strong JUMP_SLOT and no DATA/TLS/duplicate use for each probe, and the
matching own PLT/GOT/ordinal. Disassembly rejects direct calls/jumps to any
probe. The only other imported function is the existing debug-text transport
`sceKernelDebugOutText`, called after capture. Own compiler memory helpers
and the existing ps4abi formatter are linked statically.

The own entry calls main directly. Main's first action captures **one raw
592 census**, at most 128 handles, and 608 flags 1 for each returned handle.
Names are saved in original list order. Each target's own GOT slot is read
after validating its PLT form, executable range, alignment and own-linker
GOT bounds (including RELRO, which VM 608 omits). It then records 612's
success/error and checks 598 identifies our own block with the expected
SDK and relocated name pointer. No kernel-returned pointer is dereferenced.

All capture data is saved before opening the logger. The program emits the
saved census and categories, then idles. It performs **no explicit load,
unload, target call, dlsym, second census, service operation or Sony-state
write**. Original runtime/initializer behavior remains in force. The
logger uses raw file syscalls plus ordinary debug text and writes only
`/data/opexp.log`. There are no application libc/Fios2 imports or CRT calls
that would break main when SPC successfully suppresses those preloads.

`preload_summary` contains only control/SPC, query/capture categories,
ordered **basenames**, and target loaded/slot categories. No addresses,
handles, references, flags, return/error numbers or scalar state are emitted.
`provider` means the slot points inside the unique intended provider's
executable segment. `resolver` recognizes the own PLT continuation or the
previously measured sentinel with matching JMPREL ordinal; it does not prove
a working lazy resolver. `other` stays unclassified. Invalid/partial/oversized
censuses or duplicate handles/targets cannot prove absence; malformed or
unterminated names cannot enter the summary. Failed 612 is a valid observed
result, but prevents attributing successful suppression to this gate.

`summary.py` rejects unexpected fields. Completion requires the full ordered
record grammar and every target once; VM completion additionally requires
run.end/done, successful guest orchestration, cleanup and shutdown. A complete
capture is not a retail compatibility pass. No `.expected` file is invented.

## Supervisor build and VM (bash; no console)

Use a **new** external build directory. The build script uses LLVM and the
existing SDK converter, kit linker script, orbsdk SELF writer and ps4abi
formatter. No external checkout is edited. It refuses to build in this repo.

```bash
export WT="$HOME/src/orbkit-dev/.worktrees/openprospero"
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export OO_PS4_TOOLCHAIN="$HOME/.local/opt/openorbis"
export ORBSDK_ROOT="$HOME/src/orbis-ports/orbsdk"
export PS4ABI_CONSOLE_RUN="$HOME/src/orbis-ports/ps4-abi-console-run"
export PATH="/opt/homebrew/opt/llvm/bin:$PATH"
export PP_OBJ=/private/tmp/op-preload-calibration/build-supervisor
cd "$WT"
PYTHONDONTWRITEBYTECODE=1 python3 tests/experiments/preload-param/build.py --out "$PP_OBJ"
PYTHONDONTWRITEBYTECODE=1 python3 tests/experiments/preload-param/verify.py --build "$PP_OBJ"
```

Stages are `$PP_OBJ/{control,spc}/pkg-stage`, each with eboot, identity
manifest and the same two ordinary SDK PRXs. No application observer or
extra dependency is present. Keep `build-inputs.json`, both manifests and
both OELFs outside the repository. The manifest binds all three runtime
files and the verified imports/name location. Rebuilding/converting again
may change image metadata: **run the actual rebuilt pair in the VM** and
package those exact bytes, without relinking afterward.

```bash
export PP_VM=/private/tmp/op-preload-calibration/vm-supervisor
export PP_IMAGE="$HOME/src/orbkit-dev/obj/s24/image/openprospero.qcow2"
for variant in control spc; do
  PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/preload_param_guest.py \
    --app "$PP_OBJ/$variant/pkg-stage" --image "$PP_IMAGE" \
    --out "$PP_VM-$variant" || exit 1
done
```

This uses the existing snapshot image, original title libkernel, eight CPUs,
4 GiB and isolated Sony jail/VNET. Tar transport preserves case. It changes
neither kernel nor image. This is a direct-jexec **kernel ABI calibration**,
not firmware-launched title acceptance (ADR-014). Save each `identity.json`,
`iso/title.tar`, status/private logs and safe `summary.txt`. The current VM
eager loader should retain all imported targets even in SPC; the complete
lists can still differ for table candidates outside that eager closure.

## Package, deploy and record — supervisor only

The worker's local signer fails in AppleCrypto; no usable worker PKG is
claimed. Use the supervisor's working signer. Keep package outputs separate
from the VM stages. Require a **fresh** package root, successful signing and
matching payload identities before deployment; a partial PKG is unusable.

```bash
export PP_PKG_ROOT=/private/tmp/op-preload-calibration/packages-supervisor
test ! -e "$PP_PKG_ROOT" || exit 1
for variant in control spc; do
  case "$variant" in control) title_id=TMPS10057;; spc) title_id=TMPS10058;; esac
  "$ORBIS_KIT_DIR/scripts/ps4/make-pkg.sh" \
    --eboot "$PP_OBJ/$variant/eboot.bin" --out-dir "$PP_PKG_ROOT/$variant" \
    --title-id "$title_id" --title 'OpenProspero preload calibration' \
    --content-label OPPRELOADCAL00000 --sdk "$OO_PS4_TOOLCHAIN" \
    --extra "$PP_OBJ/$variant/preload-param.json:preload-param.json" || exit 1
  test -s "$PP_PKG_ROOT/$variant/IV0000-${title_id}_00-OPPRELOADCAL00000.pkg" || exit 1
done
PYTHONDONTWRITEBYTECODE=1 python3 tests/experiments/preload-param/verify.py --build "$PP_OBJ"
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH="$WT/tests/orbis" python3 - "$PP_PKG_ROOT" <<'PY'
import pathlib, sys
from preload_param_guest import validate
root = pathlib.Path(sys.argv[1])
for variant in ('control', 'spc'):
    meta = validate(root / variant / 'pkg-stage')
    assert meta['variant'] == variant
    print(variant, 'packaged payload matches VM manifest')
PY
```

Select and complete one title at a time. The logger replaces the same file
on each launch, so download/extract one result before launching the other.
Both titles display the same package title; distinguish them by title ID.

```bash
export PP_VARIANT=control  # then repeat this section with spc
case "$PP_VARIANT" in control) PP_TITLE_ID=TMPS10057;; spc) PP_TITLE_ID=TMPS10058;; *) exit 1;; esac
export PP_PKG="$PP_PKG_ROOT/$PP_VARIANT/IV0000-${PP_TITLE_ID}_00-OPPRELOADCAL00000.pkg"
export PP_RETAIL="/private/tmp/op-preload-calibration-retail/$PP_VARIANT"
mkdir -p "$PP_RETAIL/record"
"$ORBIS_KIT_DIR/scripts/ps4/deploy.sh" --pkg "$PP_PKG" --name "opexp-preload-$PP_VARIANT"
```

Install the uploaded `/data/pkg/opexp-preload-<variant>-<timestamp>.pkg`
using the package installer. No config file is needed. Start recording in
another terminal **before launching the selected title**:

```bash
export PS4ABI_SETTINGS="${PS4ABI_SETTINGS:-$PS4ABI_CONSOLE_RUN/ps4-abi.local.toml}"
test -r "$PS4ABI_SETTINGS" || exit 1
(
  cd "$PP_RETAIL/record" || exit 1
  ps4-abi record t2_preload_param --binary "$PP_OBJ/$PP_VARIANT/eboot.bin" \
    --source "$WT/tests/experiments/preload-param/main.c" \
    --settings "$PS4ABI_SETTINGS" --hardware "$PP_RETAIL/record/hardware" \
    --captures "$PP_RETAIL/record/captures"
)
```

Wait for run.end/done and close with the PS button. The common binary has
no package-specific stamp; retain the actual installed title/content ID,
firmware/GoldHEN version, manifest, whole source set and binary hash beside
the recording. A missing package stamp is not evidence that it was not
installed. Download only into this explicit private directory:

```bash
PS4_LOG_DIR="$PP_RETAIL/logs" "$ORBIS_KIT_DIR/scripts/ps4/logs.sh" opexp
PP_LOG=$(rg --files "$PP_RETAIL/logs" | rg '/opexp[.]log$' | sort | tail -n 1)
test -n "$PP_LOG" || exit 1
python3 "$WT/tests/experiments/preload-param/summary.py" "$PP_LOG" \
  --variant "$PP_VARIANT" --out "$PP_RETAIL/summary.txt"
```

Share **only** the whitelisted summary. All console commands above are
supervisor instructions; the worker has not run them.

## Outcome table and the exec-set limit

Let C and S be complete control and SPC main-entry 592 lists. Compare
membership **and order**; missing/failed records are not negative evidence.
Module presence means internal-list visibility, not independently observed
physical mapping. First verify SPC name/ProcParam and 612 success.

| Observation | What follows |
|---|---|
| S loses table entries; C-minus-S follows the ordinary preload order | Identifies modules whose **main-entry presence depends on the control startup path**, consistent with preload loads and their dependency closure. Given equal early loader policy and no unrelated removals/additions, these are control-preload additions. No initializer timing is directly captured. |
| SPC lacks Rtc/NpManager/NpCommon while control includes them | They are not inevitably visible by main with empty table preload. This discriminates the current eager VM behavior. It does not by itself isolate exec mapping from 599. |
| SPC includes any of those table targets | Empty table traversal did not remove earlier/other mapping sources. Presence cannot be attributed to this callback and does not prove 599 alone mapped them. |
| SPC lacks Random, slot resolver/other | Repeats the outside-table negative inclusion case; no binding call is attempted. |
| SPC includes Random, slot provider | A source outside the ordinary preload tables supplied it before main. It may be an exec/599 dependency or a dynamic load from an initializer. |
| S consists only of executable/libkernel/LibcInternal/Sysmodule | A useful small **main-entry** set. Libkernel explicitly loads Sysmodule after 599; no proof these were exactly 599's objects. |
| S and C equal | May reflect eager early mapping of all candidates; does not refute the statically established name gate. Compare the measured VM baseline. |
| SPC query error, invalid ProcParam, incomplete capture or pre-main failure | Gate prerequisite/capture is not established; no preload/exec-set conclusion. Do not compensate with explicit loads. |
| S has members absent from C, or variant identity/profile is inconsistent | Earlier policy, package identity, dynamic activity or failure history differs. The simple preload-subtraction model is insufficient. |

Even with effective suppression, S can contain objects mapped by exec,
599, the earlier dependency initializers, optional sanitizer loading,
libkernel's later explicit Sysmodule load and that load's dependency/start
closure. Conversely, initializer unloads would invalidate an unconditional
superset claim. Subtracting Sysmodule is insufficient because these sources
can overlap. **Neither list measures the exact post-599 boundary or 599's
new mappings separately from preexisting exec mappings.** A package/name
could also influence hidden retail loader policy. Thus C-minus-S is a
controlled preload attribution only under the stated equal-early-policy
assumption; it is not a new retail 599 predicate or a ShellCore rule.

## Host checks

```bash
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tests/orbis python3 -m unittest \
  test_preload_param test_dynlib599 test_np_startup test_title
git diff --check
```

Native ASan/UBSan exercises the actual capture with only x86 address
acquisition replaced: safe slot ranges and resolver ordinals, oversized,
failed/partial/duplicate censuses, invalid module names, failed 612,
wrong ProcParam pointers, malformed names and absence. Its syscall adapter rejects
loads/dlsym/other operations. Other checks cover summary privacy/ordering,
unexpected records, wrong variant/identity, stale extra modules and changed
payload bytes. The final image/pair verifier and same-binary VM capture
are required separately; host checks alone do not establish retail behavior.
