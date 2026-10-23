# System DT_NEEDED inclusion and uncalled import slots (TMPS10056)

Owner-authorized op-mol.42 follow-up to
[startup N37](../../../docs/research/t2-dynlib-startup.md#n37--stop-the-generic-loader-rule-is-not-established).
Sibling of [np-startup](../np-startup/README.md), sharing its CRT, logger,
formatter, kit packaging and focused snapshot-VM transport. No observer PRX,
app-local probe dependency, early initializer or dependency-table rewriting.
Only the supervisor contacts retail; the worker runs the VM.

## Selection and what runs

READ of the original 11.00 **userspace** libSceSysmodule, SHA-256
`43c456e00b59b2bd1303023cbcb463f50c0647854b4837468f8fc6c290b55c23`,
confirmed all 38 indices plus two terminal zeros at both +0x89c0 and
+0x8a60, resolving their names through the 64-byte rows at +0x107d0.
These are SDK-order variants, each filtered for the current process, rather
than separate title/system lists. Their complete names and predicates are
in [N34](../../../docs/research/t2-dynlib-startup.md#n34--read-sdk-tables-process-filters-and-original-start-arguments).

| Role | DT_NEEDED / uncalled import | READ basis |
|---|---|---|
| Outside both tables | libSceRandom.prx / sceRandomGetRandomNumber | Neither table includes Random. Sysmodule row 130 and the SDK public enum agree on ID 0x00ba. |
| Title-preload control | libSceRtc.prx / sceRtcGetTickResolution | Rtc is row 9, position 11 in both tables; N26's retail title census includes it. |
| Minimal-set control | libkernel.prx / sceKernelGetCompiledSdkVersion | The title runtime is mapped before 599. This title never invokes its selected SDK-version import. |

Random is small and has only libkernel/LibcInternal DT_NEEDED dependencies.
The available system copies of the two tables' libraries, Sysmodule and
their recursive DT_NEEDED closure contain no incoming Random edge. Five
debug/profiler candidates are missing in this retail dump; this static
check is not a complete inventory of dynamic loads. Random's presence at
main would not by itself prove which loader stage included it.

All three probe symbols are **strong R_X86_64_JUMP_SLOT imports**, with no
data/function-pointer relocations that could force an absent provider to
fail startup differently. Inline address acquisition uses `lea name@PLT`;
the title decodes only its own verified PLT and reads its own GOT slot.
None of these three imports is called, including Random after loading.
The final OELF verifier checks exact dependency and encoded provider names,
one strong JUMP_SLOT per import, matching PLT/GOT/index, and readable
LOAD/RELRO coverage. The ordinary Sysmodule call is a separate import.

Snapshots are `main` (first action before logger setup), `before` (after
emitting saved main diagnostics), and `after` (immediately following the
conditional load). They query self 592, bounded to 128 handles, and 608
flags 1/2 plus 649 indices 1/8 for each found target. A failed, oversized,
duplicate or partially unreadable census cannot prove absence. These are
sequential observations, not an atomic list/mapping timeline. No 659-based
visibility assumption is used. `loaded no` means absent from a complete
self 592 census; it does not independently prove no hidden mapping exists.

Slot bounds use hidden symbols in our own linker script for `.got.plt`:
608 omits RELRO in the current VM. PLT reads still require the executable's
readable 608 range. No Sony code or data bytes are read through these slots.
An optional 591 export query follows the slot sample and is never called.

The summary classes are:

- `provider`: value lies in an executable segment of the unique intended
  provider. The exact export-address comparison is retained privately.
- `resolver`: value equals our own PLT continuation, or the measured
  `0xeffffffe00000000 | JMPREL-index` unresolved sentinel. The latter is
  a trap marker; this category does not assert a functioning lazy resolver.
- `other`: any other readable slot value, including zero or an unfamiliar
  resolver form. Do not execute it to discover its meaning.
- `unavailable`: slot form/bounds could not be validated.

Only if Random is definitely absent at both main and the immediate baseline
does the title make **one** SDK-public
`sceSysmoduleLoadModule(ORBIS_SYSMODULE_RANDOM)` request (ID 0x00ba).
Success or rejection is recorded, followed by another snapshot. There are
no retries, unloads, WithArg/internal fallback, service calls or writes to
Sony state. Original startup/load may execute its ordinary constructors;
the measurement itself only reads metadata and our own slots. The logger
writes its own `/data/opexp.log`, then the title idles for PS-button close.

`dyn599_summary` contains only fixed phase/target names and categorical
findings. Handles, addresses, counts, query/load results, segment metadata,
references, TLS/init values and exact dlsym comparisons are `dyn599_private`.
Keep full logs private. `summary.py` rejects unexpected summary fields.
`COMPLETE` requires every phase and target exactly once plus run.end/done
and cleanup; it means observation completeness, not retail compatibility.

## Build (bash; no console)

Use a fresh external directory. A package made from these staged bytes is
the same payload as the VM run; do not relink between VM and retail.

```bash
export WT="$HOME/src/orbkit-dev/.worktrees/openprospero-dynlib599"
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="$HOME/.local/opt/openorbis"
export PS4ABI_CONSOLE_RUN="$HOME/src/orbis-ports/ps4-abi-console-run"
export D599_OBJ=/private/tmp/op-dynlib599/build-sup
cd "$WT"
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"
cmake -S tests/experiments/dynlib599 -B "$D599_OBJ" \
  -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
  -DORBIS_COMPAT_DIR="$ORBIS_COMPAT_DIR" \
  -DPS4ABI_CONSOLE_RUN="$PS4ABI_CONSOLE_RUN" -DPS4_BUILD_PKG=OFF
cmake --build "$D599_OBJ" -j 4
cat "$D599_OBJ/pkg-stage/dynlib599.json"
shasum -a 256 "$D599_OBJ/pkg-stage/eboot.bin" \
  "$D599_OBJ/pkg-stage/sce_module/libc.prx" \
  "$D599_OBJ/pkg-stage/sce_module/libSceFios2.prx"
```

Manifest schema 1 binds the eboot and both SDK PRXs, identifies TMPS10056
and phases main/before/after, and records the verified own import sites.
The stage contains only that manifest, eboot and the two ordinary SDK
modules. The runner also permits the kit's subsequent packaging metadata.
Unexpected files/modules, obsolete observers and mismatched hashes fail.

## VM, exact same payload

This focused **kernel ABI calibration** runs a direct `jexec` title with
the original title libkernel in the existing snapshot image, eight CPUs,
4 GiB and isolated Sony jail/VNET. It is not a firmware-launched title
acceptance run (ADR-014), and supplies no retail inclusion rule. Tar
transport preserves module filename case. Cleanup and shutdown are bounded.
The image is not modified. The output directory must be new.

```bash
PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/dynlib599_guest.py \
  --app "$D599_OBJ/pkg-stage" \
  --image "$HOME/src/orbkit-dev/obj/s24/image/openprospero.qcow2" \
  --out /private/tmp/op-dynlib599/vm-supervisor
```

Keep `identity.json`, `iso/title.tar`, private logs/status and safe
`summary.txt`. Check all three staged payload hashes against that identity
again after packaging. A rebuild with another source stamp needs another VM
run. This sibling uses its focused runner; it does not change the ordinary
title gate selection or invent retail `.expected` output.

## Package and retail — supervisor only

Package the tested eboot with the existing helper and **no observer extra**.
The only extra is our identity manifest. Signing must succeed before any
upload; a stale or partially written PKG from a failed invocation is unusable.

```bash
export D599_PKG="$D599_OBJ/IV0000-TMPS10056_00-OPDYNLIB59900000.pkg"
"$ORBIS_KIT_DIR/scripts/ps4/make-pkg.sh" \
  --eboot "$D599_OBJ/eboot.bin" --out-dir "$D599_OBJ" \
  --title-id TMPS10056 --title 'OpenProspero dynlib 599 probe' \
  --content-label OPDYNLIB59900000 --sdk "$OO_PS4_TOOLCHAIN" \
  --extra "$D599_OBJ/dynlib599.json:dynlib599.json" &&
test -s "$D599_PKG" &&
shasum -a 256 "$D599_OBJ/pkg-stage/eboot.bin" \
  "$D599_OBJ/pkg-stage/sce_module/libc.prx" \
  "$D599_OBJ/pkg-stage/sce_module/libSceFios2.prx" "$D599_PKG"
```

After successful signing and identity comparison:

```bash
export D599_RETAIL=/private/tmp/op-dynlib599-retail
mkdir -p "$D599_RETAIL"
"$ORBIS_KIT_DIR/scripts/ps4/deploy.sh" --pkg "$D599_PKG" --name opexp-dyn599
```

Install `/data/pkg/opexp-dyn599-<timestamp>.pkg` using the package installer
(TMPS10056). No configuration file is needed. Before launch, start record
in another terminal with the same exports and existing private settings.
The record CLI has no `--root` option:

```bash
export PS4ABI_SETTINGS="${PS4ABI_SETTINGS:-$PS4ABI_CONSOLE_RUN/ps4-abi.local.toml}"
test -r "$PS4ABI_SETTINGS"
mkdir -p "$D599_RETAIL/record"
(
  cd "$D599_RETAIL/record"
  ps4-abi record t2_dynlib599 --binary "$D599_OBJ/eboot.bin" \
    --source "$WT/tests/experiments/dynlib599/main.c" \
    --settings "$PS4ABI_SETTINGS" --hardware "$D599_RETAIL/record/hardware" \
    --captures "$D599_RETAIL/record/captures"
)
```

Launch **OpenProspero dynlib 599 probe**, wait for run.end/host done, then
close with the PS button. Download into this explicit private directory and
extract the whitelisted summary:

```bash
PS4_LOG_DIR="$D599_RETAIL/logs" "$ORBIS_KIT_DIR/scripts/ps4/logs.sh" opexp
D599_LOG=$(rg --files "$D599_RETAIL/logs" | rg '/opexp[.]log$' | sort | tail -n 1)
test -n "$D599_LOG"
python3 "$WT/tests/experiments/dynlib599/summary.py" "$D599_LOG" \
  --out "$D599_RETAIL/summary.txt"
```

Retain the firmware/GoldHEN version and private binary/source identities
with the run. Share only the summary. No console command above was run by
the worker, and no retail result is supplied by this fixture.

## Outcome table: inclusion and binding are separate

Interpret complete controls first; compare `before` with `after` for the
load, and `main` with `before` for logger/elapsed-time changes.

| Retail observation | Inclusion / binding consequence for our loader |
|---|---|
| Rtc and kernel present, both slots provider | Controls work; imports can be bound by main. Rtc may have arrived via preload, so this alone says nothing about its 599 membership. |
| Random absent at main, slot resolver/other | DT_NEEDED does not unconditionally make this non-table system provider visible by main. Our eager traversal differs for this title. A minimal bootstrap plus later preload is consistent; exact exec-versus-599 selector remains unmeasured. |
| Random present at main, slot provider | System imports outside the two preload tables can arrive and bind by main. This refutes an exhaustive minimal-set-plus-these-tables model, assuming no other dynamic producer. It supports broader early inclusion, but does not prove all DT_NEEDED or ShellCore follow the same rule. |
| Random present, slot resolver/other | Provider presence and slot binding are distinct; inspect private exact-address data. Do not infer it is callable. |
| Random absent before, load success, present after, slot becomes provider | Arrival automatically binds the earlier uncalled import. Our current pending-new-objects-only relocation is insufficient for this case; measure generic rebinding/lifetime before implementing it. |
| Same provider-arrival transition, slot stays resolver | No eager rebinding of this slot by the post-load sample. Call-time lazy resolution remains untested because the import is never invoked. Our stable-sentinel assumption is consistent only with this observed interval. |
| Provider arrives, slot changes to other | A slot update occurred, but provider binding/resolver meaning is unclassified. Keep addresses private; no callable/lazy-resolution claim. |
| Random already present at main; load skipped | The title does not exercise a later provider. No late-binding conclusion, even if the slot is provider in every phase. |
| Load rejected, or success without provider appearance | The title API cannot establish late-provider binding on this run. Record the result; no internal/WithArg fallback. |
| Main differs from before | Elapsed/logger/background activity is a confound; the before/after pair is the narrower load comparison. |
| Missing control, unknown presence, incomplete capture, unavailable slot or unfamiliar resolver | Affected conclusion is inconclusive; do not substitute an eligibility mask or treat a failed query as absence. |

A main-entry-only title cannot identify the exact pre-599 bootstrap set,
separate exec mapping from 599 mapping or arbitrary earlier dynamic loads,
prove ShellCore's authenticated inclusion predicate, or test execution-time
lazy resolution. It can falsify an unconditional-inclusion model and measure
automatic binding when the requested absent-to-present transition occurs.
Keep N37's STOP until retail supplies those missing distinctions. No kernel,
ABI contract, architecture or ADR semantics change in this work.
