# NP dependency DATA calibration (TMPS10059)

Single SPC title derived from [preload-param](../preload-param/README.md).
Read [the preload research](../../../docs/research/t2-preload-param.md) for
its name gate and the limit of main-entry observations. The worker never
contacts a console. All package/deploy/record/log commands below are for
the supervisor. No loader, firmware, architecture or ADR changes.

The ProcParam name is **SceSpcPlayerCore**, exactly TMPS10058's name, with
size `0x50`, magic `0x4942524f`, version 3 and SDK `0x01000051`.
This selects the empty original Sysmodule ordinary preload walk, conditional
on its successful 612 query. Valid libc/memory/filesystem parameters remain.
One variant (`spc`), package title **TMPS10059**, content label
**OPNPDEPSCAL000000** (17 characters, matching preload-param's label).
Package identity and import graph differ from TMPS10058; this is not a
matched-name subtraction experiment.

## Import choice and evidence

The originally requested data-object export does **not** exist in the
measured PS4 11.00 NpUtility: all **101** defined dynamic symbols are
`STT_FUNC`. Orbdata's external ps4libdoc lists no exported `Object` either.
The owner explicitly approved one absolute relocation to an uncalled
**function address**, matching ShellUI's case. This is a DATA *relocation*,
not a claim that its target is a data object.

Chosen symbol: `sceNpTitleMetadataIntCreateRequest`, NID `A1XQslLAA-Y`,
module/library `libSceNpUtility`. ShellUI itself has an `R_X86_64_64`
(type 1), zero-addend relocation to this import at image VA `0xb13df8`.
NpUtility exports it as a strong function at VA `0x19430`. The choice
reproduces a real ShellUI address-table import without depending on that
function's signature or invoking its service behavior.

Local evidence, read without console contact:

- `~/src/orbkit-dev/orbdata/external/ps4libdoc/system/common/lib/libSceNpUtility.sprx.json`
  supplies the export name/NID and module/library identity.
- `~/src/orbkit-dev/orbdata/measured/ps4/images/libSceNpUtility.sprx/identity.json`
  binds the measured image hash to
  `1c90050abb737d3290539f46928fb536faca8773e335523479f06f4ae33f0c60`.
  The same local image under `~/src/orbkit-dev/obj/s24/image/stage/system/common/lib/`
  was independently read for symbol types and export address.
- `~/src/orbkit-dev/orbdata/external/ps4libdoc/system_ex/app/NPXS20001/eboot.bin.json`
  identifies the ShellUI SSL import as module/library **libSceSsl**.
  The local staged ShellUI image (SHA-256
  `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4`)
  confirms the absolute NP relocation and **DT_NEEDED libSceSsl2.prx**.
  That JSON's library rows do not themselves encode DT_NEEDED filenames.

| Import | Form | Provider / module-library identity |
|---|---|---|
| `sceNpTitleMetadataIntCreateRequest` | One R_X86_64_64, no PLT use | libSceNpUtility.sprx / libSceNpUtility |
| `sceNetInit` | Uncalled strong PLT-only | libSceNet.sprx / libSceNet |
| `sceNetCtlInit` | Uncalled strong PLT-only | libSceNetCtl.sprx / libSceNetCtl |
| `sceHttpInit` | Uncalled strong PLT-only | libSceHttp.sprx / libSceHttp |
| `sceSslInit` | Uncalled strong PLT-only | libSceSsl2.sprx / libSceSsl |
| `sceRtcGetTickResolution` | Uncalled strong PLT-only | libSceRtc.sprx / libSceRtc |
| `sceKernelGetCompiledSdkVersion` | Uncalled strong PLT-only | libkernel.sprx / libkernel |
| `malloc` | Uncalled strong PLT-only | libSceLibcInternal.sprx / libSceLibcInternal |
| `sceSysmoduleLoadModule` | Uncalled strong PLT-only | libSceSysmodule.sprx / libSceSysmodule |

DT_NEEDED contains exactly these nine providers, with `.prx` filenames;
SSL uses `libSceSsl2.prx`. The build uses a private copy of the SDK SSL
link stub under that filename, then normalizes only our converted image's
module/library name to `libSceSsl`. It never edits SDK or Sony files.
The final verifier checks filename and identity separately.

## Capture and summary

The freestanding entry calls main directly. Main's first action is the
preload-param capture: one bounded raw **592** census, then **608 flags 1**
metadata in original order. Only after the complete walk does it inspect
its own PLT/GOT slots and read the value in its own absolute NP slot.
It never dereferences or calls that value, including before the census.
There are no explicit loads, unloads, dlsym, probe calls, service operations,
second census or application CRT imports. Original provider initializers
remain in force. Only the existing debug-text import is called, after capture.
The original static formatter, own memory helpers and raw-file logger write
`/data/opexp.log`, then idle.

`summary.py` accepts only the strict ordered `npdeps_summary` grammar:
SPC identity, ProcParam category, 612 category, ordered module basenames,
eight PLT probe loaded/slot categories, and NP loaded/DATA-slot categories.
`provider` for PLT means inside the unique provider's executable segment;
`resolver` recognizes its own PLT continuation or the measured matching
ordinal sentinel, without claiming the resolver works; `other` is unclassified.
NP `provider` means the absolute pointer falls inside a readable segment
of the unique census-visible NpUtility. It does not read the target's memory.
`no` requires a complete census; malformed, oversized, failed or duplicate
censuses cannot prove absence. Failed 612 is recorded but does not establish
the empty-walk prerequisite. Unknown/unavailable results prevent completion.
Only basenames/categories enter the shareable summary; private transport
logs stay outside the repository. VM completion also requires run.end/done,
successful orchestration, cleanup and poweroff. No `.expected` is invented.

| Observation | Interpretation |
|---|---|
| No fresh log, title exits before main (e.g. provider initializer fails) | **The absent log is the result.** No census, negative loaded claim, slot classification or successful preload suppression can be inferred. Keep private startup diagnostics; do not add explicit loads to force success. |
| Complete capture; NP loaded, DATA slot provider | Its imported function address was supplied before main. This is compatible with eager DATA import handling and later dependency/initializer activity; it does not isolate the exact exec/599 boundary. |
| NP loaded, DATA slot other | Presence is observed but binding is unclassified; no call or target dereference is attempted. |
| NP absent in a complete census | Internal-list absence at main only. An absolute relocation alone does not establish retail inclusion policy. |
| Probe loaded/provider, resolver, or other | Record each separately and preserve list order. A PLT-only probe is never invoked to force binding. |
| Invalid ProcParam, failed 612, partial census, missing completion | Gate prerequisite or capture is not established. No preload or exact exec-set inference. |

Even with an empty walk, main may see exec/599 mappings, dependency initializer
loads, optional runtime additions and libkernel's explicit Sysmodule load and
its closure. Neither presence nor subtraction measures an exact post-599 set.
VM direct-jexec results are **kernel ABI calibration**, never firmware-launched
title acceptance or retail behavior ([ADR-014](../../../docs/adr/ADR-014-titles-through-firmware-launcher.md)).

## Supervisor build and VM (bash; no console)

Use a new external build directory and keep manifests/OELFs/build-inputs.
The build reuses preload-param's LLVM, kit linker script, SDK converter,
orbsdk fake-SELF writer and ps4abi logger chain. Stage contains the eboot,
identity manifest and the same ordinary SDK libc/Fios2 PRXs.

```bash
export WT="$HOME/src/orbkit-dev/.worktrees/openprospero-s25"
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export OO_PS4_TOOLCHAIN="$HOME/.local/opt/openorbis"
export ORBSDK_ROOT="$HOME/src/orbis-ports/orbsdk"
export PS4ABI_CONSOLE_RUN="$HOME/src/orbis-ports/ps4-abi-console-run"
export PATH="/opt/homebrew/opt/llvm/bin:$PATH"
export NP_OBJ=/private/tmp/op-npdeps-calibration/build-supervisor
cd "$WT"
PYTHONDONTWRITEBYTECODE=1 python3 tests/experiments/npdeps-calibration/build.py --out "$NP_OBJ"
PYTHONDONTWRITEBYTECODE=1 python3 tests/experiments/npdeps-calibration/verify.py --build "$NP_OBJ"
export NP_VM=/private/tmp/op-npdeps-calibration/vm-supervisor
export NP_IMAGE="$HOME/src/orbkit-dev/obj/s24/image/openprospero.qcow2"
PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/npdeps_calibration_guest.py \
  --app "$NP_OBJ/spc/pkg-stage" --image "$NP_IMAGE" --out "$NP_VM"
```

The existing snapshot transport uses original title libkernel, eight CPUs,
4 GiB and isolated Sony jail/VNET. Tar preserves case. Default QEMU snapshot
mode leaves the source image unchanged. Save identity.json, iso/title.tar,
status/private logs and summary.txt. The NP adapter also saves full private
`dmesg.txt` and `syslog.txt`, PID-filtered `klog.txt` (dmesg/syslog/console),
`title-pid.txt`, `dtrace.txt` and `inputs.txt`. It records the title PID before
the shared lifecycle clears it. FBT traces kernel candidate loads and graph
returns to explain failures that have no kernel refusal message; it does not
call any title import. The shared transport accepts an optional guest command;
other experiments retain their existing commands. An absent-log run deliberately returns
nonzero/incomplete; it is still a measured startup outcome. Package exactly
the VM-tested payload; a rebuild/conversion requires its own VM run.

## Package, deploy and record — supervisor only

Use the supervisor's working signer (preload-param's local signer failed in
AppleCrypto). A fresh package root and successful signing are required;
a partially produced package is unusable. No worker PKG/deployment is claimed.

```bash
export NP_PKG_ROOT=/private/tmp/op-npdeps-calibration/packages-supervisor
test ! -e "$NP_PKG_ROOT" || exit 1
"$ORBIS_KIT_DIR/scripts/ps4/make-pkg.sh" \
  --eboot "$NP_OBJ/spc/eboot.bin" --out-dir "$NP_PKG_ROOT/spc" \
  --title-id TMPS10059 --title 'OpenProspero NP dependency calibration' \
  --content-label OPNPDEPSCAL000000 --sdk "$OO_PS4_TOOLCHAIN" \
  --extra "$NP_OBJ/spc/npdeps-calibration.json:npdeps-calibration.json" || exit 1
test -s "$NP_PKG_ROOT/spc/IV0000-TMPS10059_00-OPNPDEPSCAL000000.pkg" || exit 1
PYTHONDONTWRITEBYTECODE=1 python3 tests/experiments/npdeps-calibration/verify.py --build "$NP_OBJ"
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH="$WT/tests/orbis" python3 - "$NP_PKG_ROOT" <<'PY'
import pathlib, sys
from npdeps_calibration_guest import validate
meta = validate(pathlib.Path(sys.argv[1]) / 'spc/pkg-stage')
assert meta['variant'] == 'spc' and meta['title_id'] == 'TMPS10059'
print('packaged payload matches VM manifest')
PY
export NP_PKG="$NP_PKG_ROOT/spc/IV0000-TMPS10059_00-OPNPDEPSCAL000000.pkg"
export NP_RETAIL=/private/tmp/op-npdeps-calibration-retail/spc
mkdir -p "$NP_RETAIL/record"
"$ORBIS_KIT_DIR/scripts/ps4/deploy.sh" --pkg "$NP_PKG" --name opexp-npdeps-spc
```

Install the uploaded `/data/pkg/opexp-npdeps-spc-<timestamp>.pkg` with the
package installer. No config file is needed. Start recording in another
terminal **before launching TMPS10059**:

```bash
export PS4ABI_SETTINGS="${PS4ABI_SETTINGS:-$PS4ABI_CONSOLE_RUN/ps4-abi.local.toml}"
test -r "$PS4ABI_SETTINGS" || exit 1
(
  cd "$NP_RETAIL/record" || exit 1
  ps4-abi record t2_npdeps_calibration --binary "$NP_OBJ/spc/eboot.bin" \
    --source "$WT/tests/experiments/npdeps-calibration/main.c" \
    --settings "$PS4ABI_SETTINGS" --hardware "$NP_RETAIL/record/hardware" \
    --captures "$NP_RETAIL/record/captures"
)
```

If main completes, wait for run.end/done and close with the PS button. If
startup dies first, save that outcome and recording. Retain installed title/
content ID, firmware/GoldHEN version, whole source set, manifest and binary
hash beside the record. The logger replaces the shared filename only when
main opens it: an older `/data/opexp.log` is **not** this run's capture.
Use recording/timestamps to establish freshness; if no fresh log exists,
report absent log and do not summarize a prior title's file.

```bash
PS4_LOG_DIR="$NP_RETAIL/logs" "$ORBIS_KIT_DIR/scripts/ps4/logs.sh" opexp
NP_LOG=$(rg --files "$NP_RETAIL/logs" | rg '/opexp[.]log$' | sort | tail -n 1)
test -n "$NP_LOG" || exit 1
python3 "$WT/tests/experiments/npdeps-calibration/summary.py" "$NP_LOG" \
  --variant spc --out "$NP_RETAIL/summary.txt"
```

Share only the whitelisted summary or an explicit absent-log outcome.
The worker has executed none of these console commands.

## Host checks

```bash
NPDEPS_BUILD="$NP_OBJ" PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tests/orbis python3 -m unittest \
  test_npdeps_calibration test_preload_param test_dynlib599 test_np_startup test_title
PYTHONDONTWRITEBYTECODE=1 python3 tools/contracts/contracts.py check
git diff --check
```

ASan/UBSan executes the actual capture with only own x86 PLT address acquisition
adapted. Its syscall mock rejects every load/dlsym/service call; probes are
never executed. Cases cover failed/oversized/duplicate lists, malformed names,
PLT bounds/ordinal guards, failed 612, invalid ProcParam, NP presence/absence,
duplicate NP providers and pointer classifications. Final-image mutation
checks (set NPDEPS_BUILD) reject a wrong DATA type/addend, weak binding,
duplicate DATA use, wrong SSL filename, relocation writes outside writable/RELRO
segments and tampered SELF payload. Diagnostic tests check exact PID matching,
all three kernel-message sources, ambiguity rejection and guest shell syntax.

## Measured worker VM result (2026-10-25, diagnosed follow-up)

**Direct-jexec kernel ABI calibration, not firmware title acceptance.**
The title has no identified metadata defect: its nine provider/module/library
identities and every selected export were independently checked against the
local original provider images. The final verifier also requires every
relocation destination to lie inside an own writable or RELRO segment.
No title bytes changed in the follow-up. The original unknown 599 error is
now explained by a defect in the **experimental VM eager policy**.

The image's `orbis.ko` contains experimental executable-DT_NEEDED eager rows
for **Net, Rtc, NetCtl, Ssl2 and Http** in addition to the bootstrap/Hmd rows.
These are visible in the local `openprospero-net`/`openprospero-integ` policy
sources, but are **not this worktree's policy**. The adjacent source.txt's
`b3e3f2a` stamp does not describe those extra experimental changes. The
actual guest `orbis.ko` hash is
`06bb79f7af556b6c07dbeaa350aec47c4dddbf9352eccaa737ad11960a19141a`,
identical to the staged host module inspected for its policy and disassembly.
Original `libSceSsl2.sprx` hash is
`d9b634ceede4051e9dc03aab8ea5b63122bde7a637e506d0dbcf7a1183e8d91e`,
also equal in host and guest.

The causal chain, confirmed by PID-scoped kernel diagnostics, FBT, original
provider metadata, and the matching loader binary/source:

1. The title correctly declares **DT_NEEDED `libSceSsl2.prx`**, while its
   SSL import has module/library identity **`libSceSsl`**, as ShellUI does.
2. The experimental row names `libSceSsl2`. In
   [sce_load_eager_needed](../../../kernel/sys/compat/sce/sce_dynlib_sys.c),
   a filename-stem match selects the row, maps the provider successfully,
   then requires `dep->module.name == sce_eager[k].name` (line 245).
3. The actual `libSceSsl2.sprx` declares **DT_SCE_MODULE_INFO `libSceSsl`**.
   That comparison therefore returns **ENOEXEC**. This path does not emit
   a `sce:` refusal message; dmesg/syslog contain the subsequent crash only.
4. The FBT trace shows successful candidate loads for LibcInternal,
   Sysmodule, **Net, NetCtl, Http, Ssl2**, followed immediately by
   `load-graph-return 8` and syscall 599 errno 8. There is **no**
   `data-need-enter` event: the graph exits before NpUtility DATA discovery.
   Matching `orbis.ko` disassembly has the post-load module-name comparison
   at `sce_load_graph+0x2d2`, branching to the ENOEXEC return on mismatch.

Thus this is neither a defect in the title's SSL metadata nor the intended
observation of missing Net/Http before an NpUtility initializer. Net/Http
were already mapped by the extra eager rows; initialization and the main
census were never reached. Those rows materially affect this result and
prevent this image from measuring the intended NP dependency case. The
correct title metadata was not changed to accommodate the incorrect row.
No kernel, experimental policy, provider or source image was modified.

Build: `/private/tmp/op-npdeps-calibration/build-final/`.
Final diagnostic capture:
`/private/tmp/op-npdeps-calibration/vm-refusal-proof/`.
The guest used original userspace, eight CPUs, 4 GiB and isolated Sony
jail/VNET. Private `klog.txt`, full dmesg/syslog, `dtrace.txt`, input hashes,
PID, serial/console logs, title tar and identity manifest are retained.

| Final observation | Result |
|---|---|
| Import / relocation / SELF / stage verification | Pass: nine DT_NEEDED providers, eight strong PLT-only probes, exactly one strong R_X86_64_64 NpUtility function-address import |
| Saved VM tar vs build | Manifest and all three runtime hashes match |
| Main-entry log / safe summary | **Absent** / empty; explicit absent-log outcome, no census inference |
| Exact 599 failure | Experimental Ssl2 eager row rejects provider's correct `libSceSsl` module identity |
| Title exit | Signal 10, status 138, following 599 ENOEXEC |
| 592 census / NP slot / probe classifications | Unobserved |
| Orchestration / cleanup | guest-exit=0, title-left=0, restore success, VM powered off |
| Completion oracle | Incomplete, runner exit 1; no retail/firmware acceptance claim |

Each diagnostic run held only a disposable scratch disk and optical image;
all generated `.qcow2` and `.iso` files were deleted after shutdown. No
console run or signed package is claimed. The unchanged eboot SHA-256 is
`a28a0b6790b2ce598aac3f4e27682b7fbd9274d19754f801d1a0a17dba99149f`.

Validation: **40 host tests pass**, including native ASan/UBSan, final-image
mutation checks and kernel-message filtering. Contracts check passes
(365 syscalls, 34 structs). New-file whitespace, Python syntax, runbook bash
syntax, relative links and `git diff --check` pass. Preload-param and
protected project paths remain unchanged. The shared NP transport only adds
an optional guest-command argument with its original default behavior.
Changes remain uncommitted. No Beads command was run.

## Retail result (2026-10-25)

The supervisor packaged the VM-tested payload, and the owner installed TMPS10059 on a retail
PS4 11.00 and launched it from the menu while `ps4-abi record` ran. SysCore started it as
appType 0. The title reached `main` and logged a complete capture (private record under
`/private/tmp/op-npdeps-calibration-retail/`). Whitelisted summary, MEASURED:

| Item | Result |
|---|---|
| ProcParam / 612 | valid / success |
| 592 census at `main` | eboot.bin, libkernel.sprx, libSceLibcInternal.sprx, libSceSysmodule.sprx |
| Net, NetCtl, Http, Ssl, Rtc probes | not loaded, slot at the resolver |
| libkernel, LibcInternal, Sysmodule probes | loaded, slot at the provider |
| NpUtility function-address DATA import | **NpUtility not loaded**, slot `other` (not inside any provider) |

Interpretation (MEASURED for this title): an absolute `R_X86_64_64` relocation to a function
exported by a module does not make retail load that module at exec, and it does not load the
module's DT_NEEDED closure either. The relocation stays unbound until the module arrives by
another path. The slot's exact value is not part of the summary and stays OPEN. A true data
object (`STT_OBJECT`) import and TLS imports were not tested.

The VM on main (`/private/tmp/op-npdeps-calibration/vm-main`) loads NpUtility and NpCommon by
"eager by data import", runs NpUtility's initializer before `main` and dies at
`dynlib lazy-miss libSceNet … sceNetInit`. That is the same failure as ShellUI in S24 r63.
