# T2 — ShellCore's needed modules (op-mol.18, op-mol.11)

2026-10-22, PS4 11.00. Original research below; kernel implementation is recorded at the end.
Firmware was read, never run or copied, from
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/system` (the VM tree, 1752 files) and
`~/ps4-abi-store/ps4/firmware/11.00` (the store, 413 files; it has no `SceShellCore.elf`). This note
holds no Sony bytes or disassembly: only module, library and file names, and counts (ADR-000).
Run logs are under `$MAKEOBJDIRPREFIX/s24/runs/` with `MAKEOBJDIRPREFIX=~/src/orbkit-dev/obj`.

Method (READ): the same Python ELF64 reader as [m2-priv-lib-path](m2-priv-lib-path.md). It walks
`PT_DYNAMIC` up to `DT_NULL` and resolves names through `PT_SCE_DYNLIBDATA + DT_SCE_STRTAB`. It reads
`DT_NEEDED` (1), `DT_SCE_MODULE_INFO`, `DT_SCE_NEEDED_MODULE`, `DT_SCE_MODULE_ATTR`,
`DT_SCE_IMPORT_LIB`, `DT_SCE_IMPORT_LIB_ATTR` and `DT_SCE_EXPORT_LIB`. For relocations it reads
`DT_SCE_RELA` and `DT_SCE_JMPREL`, takes each symbol's `<nid>#<lib>#<mod>` name and decodes the
ids into the object's import library and needed module.

## 1. The module ShellCore fails on: `libScePlayGoDev`

**MEASURED, r20** (`r20-metadbg/trace.txt`; r18 and r19 show the same sequence):

| trace line | event |
| --- | --- |
| 708–712 | SysCore's child 1341 execs `/system/vsh/SceShellCore.elf` and maps it |
| 745–855 | handles 1–18 map in `DT_SCE_NEEDED_MODULE` order: `libSceSysmodule` … `libSceRtc` (`/system/common/lib`, `libSceDipsw` and `libSceFsInternalForVsh` from `/system/priv/lib`) |
| 856 | `dynlib_process_needed_and_relocate` = -1, errno 2 |
| 857–860 | signal 10 (SIGBUS) to 1341; exit |

**READ:** ShellCore's 19th `DT_SCE_NEEDED_MODULE` (id 19), right after `libSceRtc` (id 18), is
`libScePlayGoDev`. r13 names it in the log:
`sce: pid 1291 (SceShellCore.elf): unsupported dynlib: SceShellCore needs libScePlayGoDev: error 2`
(`r13-shell-f00/klog.txt`). In r18–r20 that line is missing. `sce_unsupported()` is limited to 10
lines per second (`kernel/sys/compat/sce/sce_mdbg.c:49`), and SysCore's unknown-syscall and regmgr
lines in the same second used that limit up (`r20-metadbg/klog.txt`). The failure point in the
trace is the same as in r13.

Search (READ, `kernel/sys/compat/sce/sce_dynlib_sys.c`):

- `sce_module_dirs[]` (lines 47–52): the requesting object's directory, `<dir>/sce_module/`,
  `/system/common/lib/`, `/system/priv/lib/`. Only `ENOENT` moves to the next directory.
- Paths are built from the `DT_SCE_NEEDED_MODULE` **name**, not from `DT_NEEDED`
  (lines 152–161). The two relative entries add `.prx` and the absolute ones add `.sprx`.
- For ShellCore the loader tried these paths, all `ENOENT`:
  `/system/vsh/libScePlayGoDev.prx`, `/system/vsh/sce_module/libScePlayGoDev.prx`,
  `/system/common/lib/libScePlayGoDev.sprx`, `/system/priv/lib/libScePlayGoDev.sprx`.
- The first missing module ends the whole 599 (`error = ENOENT`, loop condition at line 138).

SysCore's own prefetch, which reads `/system_ex/app/NPXS20001/vsh_prefetch_list.dat`, opens
`/system/priv/lib/libScePlayGoDev.sprx` and gets `ENOENT`. SysCore then carries on (r20
`trace.txt:198`, then lines 199–250). Sony's own list therefore puts the file in `priv/lib`, the
fourth directory we already search. **This is not a search-order or path bug.**

## 2. The module is absent from 11.00, and retail ShellCore needs it anyway

**READ, file inventory.** A case-insensitive search for `*playgo*` finds only
`common/lib/libScePlayGo.sprx`, `common/lib/libScePlayGoDialog.sprx` and a dialog `.rco` resource,
in both the VM tree and the store. A scan of all 541 dynamic images in the VM tree finds no
`DT_SCE_MODULE_INFO` or `DT_SCE_EXPORT_LIB` named `libScePlayGoDev`. `libScePlayGo.sprx` exports
`libScePlayGo` and `libSceDbgPlayGo` only.

**READ, ShellCore's tables.** ShellCore lists `libScePlayGoDev` in `DT_NEEDED`
(`libScePlayGoDev.prx`), in `DT_SCE_NEEDED_MODULE` (id 19) and in `DT_SCE_IMPORT_LIB` (id 21). It has
9 relocations against it, all `R_X86_64_JUMP_SLOT` in `DT_SCE_JMPREL`, `STB_GLOBAL`, `STT_FUNC`. There
are no data or weak references.

**READ, orbdata.** `orbdata/external/ps4libdoc/system/vsh/SceShellCore.elf.json` lists the same
9 imports from `libScePlayGoDev` on every firmware from 1.05 to 9.00. Eight have names:
`scePlayGoDevInitialize`, `scePlayGoDevTerminate`, `scePlayGoDevAddMappingInfo`,
`scePlayGoDevGenerateKernelHashTable`, `scePlayGoDevGetHashTableInfo`,
`scePlayGoDevReleaseHashTable`, `scePlayGoEmuFsLoadChunkMappingInfo` and
`scePlayGoEmuFsEnableChunk`. One, `cAw4WutZf5A` (from 1.76), has no name. No file in ps4libdoc's
retail dumps exports `libScePlayGoDev`, on any firmware. From the names, this is the devkit
PlayGo emulation used to test chunked installs from a host.

**The same pattern holds elsewhere in ShellCore's graph** (READ: `DT_NEEDED` closure from
ShellCore, 58 objects, case-sensitive file match in `common/lib` then `priv/lib`):

| missing module | needed by | references to it |
| --- | --- | --- |
| `libScePlayGoDev` | ShellCore | 9 strong JUMP_SLOT |
| `libSceAppChecker` | ShellCore | 3 strong JUMP_SLOT |
| `libScePerf` | ShellCore | 0 relocations |
| `libSceAbstractTwitch` | `libSceAbstractStorage` (also a SysCore prefetch) | 1 strong JUMP_SLOT |

Across the whole 11.00 tree, 22 `DT_NEEDED` basenames match no file. Seven are font or FreeType
names with a `-module` or `-PRX` suffix, which look like aliases for files that do exist (not
checked). Most of the rest are debug or devkit modules: `libScePerf` (also needed by `libScePsm` and `libSceOrbisCompatForVideoService`),
`libSceRazorCpu_debug`, `libSceDbgAddressSanitizer`, `libSceDeci4h`, `libSceDbg`, `libSceAppChecker`
and `libScePlayGoDev`. `libScePsm` (two missing needs) is in SysCore's prefetch list for the shell UI.

## 3. How the Sony loader treats a missing `DT_NEEDED`

**READ: no per-entry field marks a need as optional.** In ShellCore every `DT_SCE_NEEDED_MODULE`
value has the same layout: name offset, version bytes and id. `libScePlayGoDev` has version 1.1, the
same as the modules that exist (`libSceRtc`, `libkernel`). All 60 `DT_SCE_IMPORT_LIB_ATTR` values are
`0x9`, whether or not the library exists. The only `DT_SCE_MODULE_ATTR` is ShellCore's own (id 0,
attr 0). There is no `DT_SCE_*` weak or optional flag, and no SDK, dipsw or module-list gate in the
dynamic section. The only difference between present and missing modules is whether the file exists.

**Inference (strong, READ only):** retail ShellCore boots on every retail 11.00 console, and its
graph has four needed modules with no file in the retail firmware. The Sony loader therefore does
**not** fail 599 on a missing needed module: it skips it. The imports then stay unresolved. All 13
such references in ShellCore's graph are strong function JUMP_SLOTs, and these already get the
measured `0xeffffffe00000000 | jmprel_index` value (chapter 04, "Import without a provider";
`sce_dynlib.c:1141-1163`). Calling one raises a fault in the caller, which is consistent with
ShellCore calling `scePlayGoDev*` only on devkits.

**ASSUMED:** whether the kernel is silent about a skipped module; whether it skips only on
`ENOENT` or on any open error; whether 594 (`dynlib_load_prx`) skips the same way as 599. No console
measurement covers these.

## 4. Proposed fix

1. **Missing needed module = skip, not error** (fixes op-mol.11 and op-mol.18 step 1). In
   `sce_load_needed()` (`sce_dynlib_sys.c:150–166`), when every directory gives `ENOENT`, log
   it (rate-limited, `missing-module`) and continue with the next entry. Every other error (EACCES,
   ENOEXEC, a name with `/`) still fails. The current relocation policy decides what happens to
   the imports. *Evidence:* READ (sections 2 and 3), not MEASURED. Do not provide the module:
   the 11.00 dump has no copy, and a substitute would be a replacement service (ADR-010, owner
   preference for original services).
2. **Build the file name from `DT_NEEDED`, not from the module name** (this will be the next
   failure after step 1). READ, ShellCore:
   - `DT_NEEDED=libSceSsl2.prx`, but the module is `libSceSsl`, and the needed version `0x0201`
     matches `libSceSsl2.sprx`'s `MODULE_INFO`. r20 `trace.txt:849` shows that we mapped
     `libSceSsl.sprx` (version `0x0101`) instead.
   - `DT_NEEDED=libSceJson2.prx`, module `libSceJson`. ShellCore imports library `libSceJson2`,
     which only `libSceJson2.sprx` exports. We would map `libSceJson.sprx` and leave 122 references
     unresolved, including 3 `R_X86_64_64` GLOBAL data references, so 599 would fail with
     `unresolved-data`/`ENOENT`.
   - `DT_NEEDED=libSceLibreSsl.prx`, module `libSceLibreSSL`. The file is `libSceLibreSsl.sprx`, so
     the module-name path misses on case-sensitive UFS. On the Mac's file system it is found.
   - `DT_NEEDED=libSceNpSns.prx` has no `DT_SCE_NEEDED_MODULE` entry at all (47 against 46).
     `libSceNpSns.sprx` identifies as module `libSceNpManager`. Its 7 imports would never be
     loaded, and `sce_find_module()` (line 150) would treat that module as already loaded.

   So the two lists are not paired by index. Load by `DT_NEEDED` file names and skip a file whose
   path is already loaded. Keep the module-identity reuse for `libkernel` only: the exec-role
   object chosen by op-mol.6 is `libkernel_sys.sprx`, and `libkernel.prx` must not map a second
   runtime. `sce_resolve()` already looks for exports in every object with the module name
   (`sce_dynlib.c:1046–1061`), so `libSceNpSns` binds once it is loaded. *Evidence:* READ for the
   tables; the dedup rule is ASSUMED. Bring the limits in line too: ShellCore has 60 import
   libraries against `SCE_DYNLIB_MAX_LIBS` 64.
3. **Tests:** a host test with an object that needs a module that does not exist (expected: 599
   succeeds, JUMP_SLOT sentinels are written), and one that needs `foo2.prx` whose module is `foo`
   (expected: `foo2` is mapped).

## Owner questions (read-only)

- **Console file check (optional, for certainty only):** on the PS4 11.00 console, using the
  existing read-only FTP listing, does any of
  `/system/priv/lib/libScePlayGoDev.sprx`, `/system/common/lib/libScePlayGoDev.sprx`,
  `/system/common/lib/libScePerf.sprx`, `/system/common/lib/libSceAppChecker.sprx` or
  `/system/common/lib/libSceAbstractTwitch.sprx` exist? Expected: none. If one exists, the dump is
  incomplete and the fix is to install it in the VM tree, not step 1.
- **Measurement that would make step 1 MEASURED:** a `tests/experiments` program of our own, in the
  `m2_unresolved` style. Load (594) our own `.prx` whose `DT_NEEDED`/`DT_SCE_NEEDED_MODULE` names a
  non-existent `libOpMissing`, with one JUMP_SLOT import from it. Record the 594 return value and
  the slot value. Expected: success and `0xeffffffe…`. Run only through `ps4-abi run`.

## Console measurement (supervisor, 2026-10-22)

The experiment is `tests/experiments/t2_shellcore_libs.c` and its output is `t2_shellcore_libs.expected`. The raw klog is in `~/src/orbkit-dev/logs/console-2026-10-22`. It ran on a PS4 11.00 retail console through `ps4-abi run`. It is read-only: lstat and directory listings only.

- **MEASURED: none of the five modules exists on retail.** `libScePlayGoDev` (priv/lib, common/lib and vsh/sce_module), `libScePerf`, `libSceAppChecker` and `libSceAbstractTwitch` all return ENOENT. `/system/vsh/sce_module` does not exist either.
- **MEASURED: our dump has the same entries.** Retail `/system/common/lib` has 440 entries and `/system/priv/lib` has 25. Both counts include `.` and `..`, which leaves 438 and 23 files, exactly as many as the VM tree `obj/ps4fw-11.00/11.00`.
- Only `libScePlayGo.sprx` and `libScePlayGoDialog.sprx` match the PlayGo, Perf, AppChecker or Twitch filter.

**Consequence:** retail ShellCore boots with needed modules that do not exist. The Sony loader must therefore skip a needed module whose file is missing. Fix (a) rests on that: READ plus a MEASURED absence. The `m2_unresolved`-style experiment would still measure the exact slot value.

## Implementation

2026-10-22, op-mol.18. The implementation uses `DT_NEEDED` filenames in their own dynamic-tag
order. `DT_SCE_NEEDED_MODULE` remains the independent id/version/name table used to decode
imports. There is no positional pairing: the unequal counts and the NpSns entry in section 4
rule that out. No filename is reconstructed from a module identity, and a filename without a
corresponding module entry is still loaded.

- `sce_dynlib.c` validates and retains the filename strings separately. All four name tables
  reject overflow instead of silently dropping entries; the existing limit of 64 accommodates
  ShellCore's 60 import libraries. The copying fork rebases the new string pointers along with
  the existing metadata pointers.
- `sce_dynlib_sys.c` searches the requesting object's directory, its `sce_module/`, common,
  then priv, as before. Relative searches use the exact filename. System searches replace a
  final `.prx` with `.sprx`, preserving the rest, including case; an existing `.sprx` suffix
  is retained. Empty names, paths and `..` are refused, and filename/path overflow fails.
- Loaded paths are reused, including cycles. Module-identity reuse is restricted to the
  existing `libkernel` exception, so the profile-selected exec runtime remains pinned and two
  distinct files identifying as another module can both load.
- An exhausted `ENOENT`/`ENOTDIR` search emits an escaped `dynlib missing-module` diagnostic
  per discovery attempt, containing the importer and requested filename, then continues.
  A regular file in place of a directory cannot contain the requested dependency, so
  `ENOTDIR` continues the search too. Completion marks the object's needs processed, so repeated
  599 does not search or log again; a retried, previously rolled-back 594 may log again.
  Filename and constructed-path overflow are logged through `sce_dynlib_refused()` with the
  requested filename before returning `ENAMETOOLONG`. The missing diagnostic has no dependency
  on `sce_unsupported()`'s global rate budget. Other errors, including `EACCES`, `EIO` and
  malformed-image `ENOEXEC`, still abort. The same graph walk serves startup 599 and later 594;
  594 retains rollback on failure. An explicitly requested missing 594 path still fails.
- Missing-file discovery records a skipped flag per importer and needed-module index, only
  when the declared module name exactly matches the missing filename's `.prx`/`.sprx` stem.
  The independent tables are never paired by ordinal, and an unknown missing-file alias does
  not authorise fallback for an unrelated module name. These scalar flags and diagnostic flags
  are copied with the object at fork, without new pointers to rebase.
- Relocation permits an absent provider only if this importer recorded that module as skipped.
  A module-name mismatch, an import with no `DT_NEEDED`, and an unrelocated provider left by
  failed startup still fail with `ENOENT`; a failed provider also defeats an existing skip
  marker. A permitted GLOBAL JMPREL miss receives `0xeffffffe00000000 | jmprel_index`, and the
  first successful sentinel write logs an escaped `unresolved-provider` line once per
  (object, module name), independently of the missing-file diagnostic. DATA, WEAK and other
  unsupported unresolved cases still fail. Invalid symbol/module/library metadata remains
  `ENOEXEC`. No provider or export is synthesized.

The missing-file decision rests on READ plus MEASURED retail absence above. Error selectivity,
path deduplication, and applying the rule to dependency discovery during 594 are implementation
policy; the retail file listing did not measure those details.

Own guest fixtures in `tests/orbis/dynlib/needed_main.c` and `build.py` cover successful startup
with an absent needed file and exact, stable sentinel slots; loading `testmod2.prx` for module
identity `testmod` while `testmod.prx` also exists; and refusing a readable parent whose first
dependency is mode 000, even with a readable common-directory fallback. The last probe drops uid
to 65534 before 594 and checks `EACCES`, an unchanged output handle and rollback of the object
list. `run.py` sets mode 000 inside the guest because image staging normalises data-file modes.
No Sony image, code or disassembly is used by these tests.

Host coverage executes the production parser, graph walk and relocation code. It includes
unequal/reordered filename and module-id tables, the SSL2/Json2/LibreSsl filename cases, shared
module identities, path reuse/cycles, the pinned libkernel variant, missing needs followed by
present or failing needs, malformed strings, limits, truncation, error propagation and the
independent escaped diagnostic. Existing image-reader and runner adapters include the new table
and guest command.

Initial implementation validation, before the supervisor review below (local, no retail console contact):

- All 28 translation units of `kernel/sys/modules/orbis` compiled with LLVM 21 for
  `x86_64-unknown-freebsd15.1` and linked as `orbis.ko.full`. The command retains the actual
  module build's warning and ABI flags, including `-Werror`, `-Wcast-qual`,
  `-Wstrict-prototypes`, `-Wmissing-prototypes`, `-Wpointer-arith`, `-Wundef`, `_KERNEL`,
  `KLD_MODULE`, `KLD_TIED`, and the existing kernel's generated option/interface headers.
  Objects, commands and the module are under `/tmp/op-mol18-kernel/`; the real kernel object
  tree was used for headers, without rebuilding or installing into that tree.
- Own fixtures built through `build_dynlib()` under `/tmp/op-mol18-vm/` (no payload metadata
  queries needed). `M2_FIXTURE_DIR=/tmp/op-mol18-vm/extra/root/orbis/dynlib
  PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis -p 'test_*.py'`:
  **388 tests PASS**, including the existing dynlib host tests and the new absent-provider
  relocation cases.
- `python3 tools/contracts/contracts.py check`: **PASS** (365 syscalls, 28 structs).
  Contracts host tests: **98 PASS**.
- Scratch UFS/QEMU image with the rebuilt module and our own runtime fixtures:
  `IMAGE=/tmp/op-mol18-vm/openprospero.raw SMP=2 MEM=2G PYTHONDONTWRITEBYTECODE=1
  python3 tests/orbis/run.py --out /tmp/op-mol18-vm --no-build --no-image --only dynlib`:
  **61/61 checks PASS**, including all six S04 oracle comparisons, the existing unresolved-slot
  and rollback tests, and the new missing-file, filename-selection, EACCES and one-shot log
  checks. The runner returns 5 for this successful partial selection; it is not the full merge
  gate. Logs: `/tmp/op-mol18-vm-verified.log`, `/tmp/op-mol18-vm/results.log` and
  `/tmp/op-mol18-vm/console.log`. No original SysCore/ShellCore execution was attempted.
- `git diff --check`: **PASS** (the sole requested git command). No Beads operations,
  architecture/ADR edits, commits or pushes.

### Supervisor review corrections

The broad acceptance of resolver `ENOENT` was removed. Host tests cover the three rejected
absence cases, positive skipped-provider relocation, refusal of a failed provider despite a
skip marker, unrelated skip flags, duplicate module-name diagnostics and repeated relocation.
Path tests cover `ENOTDIR` fallback/exhaustion, conservative skip attribution, reuse of a failed
provider's path without marking it skipped, and named overflow refusals. The own missing-module
fixture now declares module `op-absent` for filename `op-absent.prx`, rather than relying on an
unrelated `testmod` identity to authorise the miss.

Review validation: all 28 module translation units compiled and linked again with the same real
kernel warning flags. Own fixtures were rebuilt in `/tmp/op-mol18-review-fixtures/`.
`M2_FIXTURE_DIR=/tmp/op-mol18-review-fixtures/extra/root/orbis/dynlib
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis -p 'test_*.py'`:
**395 PASS**. Contracts check: **PASS** (365 syscalls, 28 structs); contracts host tests:
**98 PASS**. The final bounded-name comparison also passed the path harness. Logs are
`/tmp/op-mol18-review-{host,contracts,contract-host,paths,compile}.log`;
`git diff --check`: **PASS**. The VM gate (228/228) and S24 r23 ran after these corrections; see "S24 re-runs r22 and r23".; the 61/61 result
above belongs to the initial implementation.

### Proposed chapter 04 amendment (supervisor to apply)

Replace the path-name restriction's reference to `DT_SCE_NEEDED_MODULE` with `DT_NEEDED`, and
extend "Searching DT_NEEDED" with:

> Dependency discovery follows `DT_NEEDED` filenames in tag order; the independent
> `DT_SCE_NEEDED_MODULE` table supplies module ids for import resolution, not file paths.
> The tables need not have equal counts or matching order. Search the requesting object's
> directory and its `sce_module/` with the exact filename, then common and priv with a final
> `.prx` translated to `.sprx`; preserve filename case. Reuse a loaded path, and reuse module
> identity only for the exec-selected libkernel variant. If every location returns `ENOENT`
> or `ENOTDIR`, log the missing filename per discovery attempt and continue. A missing file
> authorises unresolved-provider fallback only for an exact match between its filename stem
> and a declared module name, recorded per importer. Other absent providers still fail,
> including providers left unrelocated by failed startup. Log `unresolved-provider` once per
> (object, module) when a permitted miss receives its sentinel; DATA and WEAK remain errors.
> Other file errors still fail; 594 rolls back its new objects. Retail
> 11.00 ShellCore requires absent modules (READ plus MEASURED absence, op-mol.18); precise
> Sony error selectivity and 594 dependency behaviour remain unmeasured.

### S24 re-runs r22 and r23 (supervisor, 2026-10-22)

- **r22** (image `bcab713`) and **r23** (image `cc81cca`, after the review fixes) both ran after a green gate, 228/228 each.
- **MEASURED: original ShellCore now maps 58 modules, against 18 before.** The klog shows `missing-module` for `libScePlayGoDev`, `libScePerf`, `libSceAppChecker` and `libSceAbstractTwitch`, and `unresolved-provider` for the three modules whose imports are used.
- **MEASURED: ShellCore is still alive at the end of the run**, state `R`, 0.80 s CPU, one thread. SysCore died earlier on the cpuset barrier (op-mol.15).
- No failing syscall from ShellCore follows the module mapping. The S24 trace prints only failures and selected paths, so what ShellCore does next is not visible yet. A wider trace is needed.
