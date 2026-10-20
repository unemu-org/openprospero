# M2: private libraries in DT_NEEDED lookup (op-s98.20)

The Orbis loader now searches the requesting object's directory (`<dir>/<name>.prx`),
`<dir>/sce_module/<name>.prx`, `/system/common/lib/<name>.sprx`, then
`/system/priv/lib/<name>.sprx`. The existing first three entries retain their order.
The relative directory is calculated from the requesting object's path, including
for dependencies of a module; it is not always the executable's directory.
Only `ENOENT` advances to the next directory. Explicit-path loads are unchanged.
This is an Orbis personality change, not a FreeBSD native rtld search-path change.

Appending private libraries fixes the missing lookup behind the
[NpCommon → Dipsw failure](s98-17-eboot-blockers.md#18-część-b-przebieg-10--preload-modułów-działa).
It does not establish Sony's directory precedence or promise that Dipsw will
initialize successfully: its syscalls/devices and the installed module set still
matter. The older VM observation that Dipsw was absent from the common-only store
is consistent with the full firmware inventory below.

## Evidence: decrypted 11.00 firmware, read only

Inspected the local tree `~/src/orbkit-dev/obj/ps4fw-11.00/11.00/` on
2026-10-20. No Sony binaries or disassembly were added to this repository, and
none were executed. The inventory covers the immediate regular files in
`system/common/lib` (436) and `system/priv/lib` (23), plus every dynamic ELF
under `system_ex` (45). Nested common-library assets are outside this comparison.

Method: read ELF64 little-endian headers/program headers with Python `struct`;
walk `PT_DYNAMIC` up to `DT_NULL`; resolve strings through
`PT_SCE_DYNLIBDATA.p_offset + DT_SCE_STRTAB`. Read `DT_NEEDED` (1),
`DT_SCE_MODULE_INFO` (0x6100000d), and `DT_SCE_NEEDED_MODULE` (0x6100000f,
name offset in the low 32 bits). For the filename inventory, normalize a needed
name's `.prx` suffix to `.sprx` and compare exact basenames. In particular,
NpCommon contains both `DT_NEEDED=libSceDipsw.prx` and
`DT_SCE_NEEDED_MODULE=libSceDipsw`; OpenProspero constructs the lookup path from
the latter. A module identity is distinct from a filename.

The following DT_NEEDED basenames have a file in **priv only**, with counts of
referring ELF files in each scanned area. Append `.prx` for the literal needed
string and `.sprx` for its firmware filename.

| Name | common/lib | priv/lib | system_ex |
| --- | ---: | ---: | ---: |
| libSceAudiodReport | 0 | 1 | 0 |
| libSceAudiodecCpuDts | 1 | 0 | 0 |
| libSceAudiodecCpuDtsHdMa | 1 | 0 | 0 |
| libSceAudiodecCpuLpcm | 1 | 0 | 0 |
| libSceComposite | 16 | 1 | 8 |
| libSceDipsw | 6 | 0 | 7 |
| libSceFsInternalForVsh | 0 | 0 | 1 |
| libSceGnmDriver_sys | 1 | 1 | 0 |
| libSceLoginMgrServer | 0 | 0 | 1 |
| libSceMarlin | 0 | 0 | 4 |
| libSceNpRemotePlaySessionSignaling | 0 | 0 | 2 |
| libSceVisionManager | 0 | 0 | 1 |

The remaining 11 private filenames were not targets of `DT_NEEDED` in this scan:
`libSceAc3Enc`, `libSceDiscMapForVsh`, `libSceDseehx`, `libSceDtsEnc`,
`libSceS3da`, `libSceSdma`, `libSceSulphaDrv`, `libSceVencCore`,
`libSceVencCoreForNeo`, `libSceVorbisDec`, `libmdbg_syscore` (all `.sprx`).
This does not rule out explicit loads or dependencies elsewhere in the firmware.

Common-library consumers, grouped by their private filename target:

| Private target | Consumers in system/common/lib (suffixes omitted) |
| --- | --- |
| libSceDipsw | libSceNpCommon, libReactNative.Modules.Vsh, libScePsm, libSceTextToSpeech, libSceTtsCoreEnUs, libSceTtsCoreJp |
| libSceAudiodecCpuDts, libSceAudiodecCpuDtsHdMa, libSceAudiodecCpuLpcm | libSceAudiodecCpu |
| libSceGnmDriver_sys | libSceCompositeExt |
| libSceComposite | LoginMgrUIProcess, SecureUIProcess, UIProcess, WebBrowserUIProcess, custom_video_core, libReactNative.Modules.Vsh, libSceGLSlimServerVSH, libSceNKWebKitRequirements, libSceOrbisCompat, libScePigletv2VSH, libScePsm, libSceTextToSpeech, libSceTtsCoreEnUs, libSceTtsCoreJp, libSceVideoCoreInterface, webapp |

Thus private dependencies of common modules are not confined to NpCommon.
For example, `system_ex/app/NPXS20001/eboot.bin` needs Composite, Dipsw,
FsInternalForVsh, LoginMgrServer, Marlin and VisionManager by these names.

## Shadowing and the order decision

There are **zero identical filenames across common/lib and priv/lib** in this
11.00 inventory. Consequently there is no same-path-suffix, different-content
collision that can decide which system directory must come first.

There **is a module-identity collision with different contents**, which must not
be confused with a filename collision:

| File | DT_SCE_MODULE_INFO | SHA-256 |
| --- | --- | --- |
| system/common/lib/libSceCompositeExt.sprx | libSceComposite | 56f3a5407c2ff349c60d250a47a7414c07f410da55f457cd93c26e4a57127175 |
| system/priv/lib/libSceComposite.sprx | libSceComposite | 4079ab837abf5f1ce8a4d1456e5d78441ddd9b78e7139989ef4652d33253f27d |

These are the only common/priv shared module identity in the scan. A lookup of
`libSceComposite` constructs `libSceComposite.sprx`, so it does not discover
`libSceCompositeExt.sprx` merely by searching common first. However, an already
loaded CompositeExt can satisfy the loader's identity-based reuse check. This
patch does not change that behavior. Within priv, `libSceVencCore.sprx` and
`libSceVencCoreForNeo.sprx` also share identity `libSceVencCore` and have different
hashes; automatic Neo selection is outside this change.

Printable path strings give evidence that both system-library locations are used
by Sony userspace. Offsets below are **file offsets**, not code addresses:

| File | Offset | String |
| --- | --- | --- |
| system/common/lib/libkernel.sprx | 0x3e807 | /system/common/lib/libSceSysmodule.sprx |
| system/common/lib/libkernel.sprx | 0x3ee11 | /%s/common/lib/%s |
| system/common/lib/libSceSysmodule.sprx | 0xac60 | /%s/priv/lib/%s.sprx |
| system/common/lib/libSceSysmodule.sprx | 0xac75 | /%s/common/lib/%s.sprx |
| system/common/lib/libSceSysmodule.sprx | 0xac93 | /%s/priv/lib/%s.prx |
| system/common/lib/libSceSysmodule.sprx | 0xaca7 | /%s/common/lib/%s.prx |
| system/common/lib/libSceSysmodule.sprx | 0xad53 | /app0/sce_module/%s.prx |
| system/common/lib/libSceSysmodule.sprx | 0xb23d | /%s/priv/lib/%s.sprx |

Sysmodule additionally has `priv_ex`, `common_ex`, `ForNeo`, `ForNeoMode` and
debug path templates. The libkernel `_sys` and `_web` variants have the same
common-directory templates; none of the three contains a printable private
path template. Sysmodule's private templates are explicit-load hints (with a
root substitution), not a measured kernel DT_NEEDED fallback trace. String
placement does not establish control flow or directory precedence.

**Decision:** retain existing local/sce_module/common precedence and append priv.
The inventory establishes the need for priv and contains no filename shadowing
that forces a reversal. The common templates in libkernel are consistent with
keeping common as the first system directory, but do not prove that order.
Sony's actual order, and any process-type restrictions on private lookup, remain
unmeasured. Do not add system_ex or variant-selection rules on this evidence.

## Regression coverage and local validation

`tests/orbis/test_sce_dynlib_paths.py` compiles the actual directory array,
`sce_find_module`, `sce_load_needed` and `sce_load_graph` with a fixture file-loader
adapter. It tests each search directory with later shadows present, a common
module discovering a priv-only dependency, missing names, non-ENOENT failures
that must stop lookup, and the existing path-name rejection. It also tests that
completed graph discovery does not repeat the lookup.

`build_dynlib` now stages two of our own `bootdep` modules with the same identity
and exports: the normal common copy returns `0x53454c46`; the private shadow
returns `0x50524956`. The existing `dynlib_test` startup verifies the normal
cookie, so common-over-priv precedence is observable. The guest runner also
starts a fresh `priv_needed_test` after moving the good copy into priv with no
common copy, then restores both files with an exit trap. This small executable
imports only libkernel, checks the loaded dependency's cookie with 591, and
avoids dynlib_test's separate explicit common-path load. It exercises a dependency
of the common libkernel test double without Sony code or extra module identities.
An optional host fixture test (`M2_FIXTURE_DIR`) verifies the generated identity,
exports, distinct function bytes, and lack of local bootdep overrides.

Local validation: `build_dynlib` completed using the installed orbsdk toolchain
with output under `/tmp` (nine hashed fixtures plus runtime/dependency copies).
All 71 host tests passed with `M2_FIXTURE_DIR` pointing at that build and
`PYTHONPATH=tests/orbis:tests/vm`, running `python3 -m unittest
test_sce_dynlib_paths test_sandbox_path test_sce_unresolved test_sce_image
test_sce_module_info test_sce_dynlib_log test_run -q`.
The complete `sce_dynlib_sys.c` passed a clang syntax check targeting
`x86_64-unknown-freebsd15` against the local stable/15 headers, and
`git diff --check` passed. The new guest cases and the console experiment below
were not run; no full kernel build or tools/check.sh run was performed.

## Proposed console experiment (not run)

Follow the small `tests/experiments/dynlib_loadstart.c` style: `ps4abi_record`
records, raw 594/592/608 calls, and a blank `.expected` until observed. Use only
newly authored fixtures and a disposable writable test root; do not overwrite
firmware modules or rely on Sony module initializers.

1. Build a parent PRX needing a unique module such as `opPrivOrderProbe`, plus
   two provider PRXs with exactly that module/library identity and an exported
   cookie returning distinct constants. Place the parent in a separate directory
   with neither local nor `sce_module/` provider. In an isolated root exposing
   the usual `/system` paths, place one provider at
   `/system/common/lib/opPrivOrderProbe.sprx` and the other at
   `/system/priv/lib/opPrivOrderProbe.sprx`. Record process type/privileges and
   both file hashes. This setup requires a console environment that permits the
   isolated paths; do not substitute measurements of a bare explicit-path load.
2. In a fresh process with no probe module already loaded, raw-load the parent
   with 594. Record error/handle, the new 592/608 objects, and the provider's
   cookie through the parent's bound import (or 591 on its dependency handle).
   No initializer is required. A versus B identifies the winning system path.
3. Swap the cookies between common and priv and repeat in a **fresh process**.
   Then repeat with only the priv provider present and with a corrupt common
   provider plus valid priv provider. These distinguish path precedence from
   identity reuse, priv visibility and error fallback.
4. To measure the full existing sequence, repeat with competing providers beside
   the parent and in its `sce_module/`, removing each winning location in turn.
   Repeat for a game and a system process if available: precedence or visibility
   may depend on personality policy. If the root cannot expose both test system
   directories, record that limitation; app-local probes alone cannot settle
   common-versus-priv order.
