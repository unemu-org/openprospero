# T2 — exec libkernel variant (op-mol.6)

2026-10-21, PS4 11.00. Addresses below are module-relative VAs, or offsets within
the named non-mapped ELF program header. Firmware was read only from
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/system`. No Sony binaries, bytes or
decompiled code are included here (ADR-000).

## Evidence and limit

**READ**, Python ELF64/dynamic/symbol-table reader and local llvm-objdump:

| Module + address | Finding |
| --- | --- |
| `SceSysCore.elf`, `PT_DYNAMIC+0x1a0`, `+0x2f0` | `DT_NEEDED=libkernel.prx`, `DT_SCE_NEEDED_MODULE=libkernel` |
| `SceShellCore.elf`, `PT_DYNAMIC+0x2c0`, `+0x5b0` | The same needed filename and module identity |
| `libkernel.sprx`, `PT_DYNAMIC+0x510`; `libkernel_sys.sprx`, `PT_DYNAMIC+0x530` | Both `DT_SCE_MODULE_INFO` names are `libkernel` |
| `libkernel.sprx+0x286c8` → `+0x1d90`; `libkernel_sys.sprx+0x29238` → `+0x2800` | Both entries immediately call 599, before the executable entry; dependency processing therefore cannot choose the initial runtime |
| `libkernel_sys.sprx+0x364c0`, `+0x36720`, `+0x36190` | Exports `BVafm-M0GNw`, `OX9wtyjVAJY`, `5ifAYsFspMM`, the wrappers for 568/609/614 identified in S23 |

**MEASURED, local tables:** compare undefined symbols whose module-id names
`libkernel` against exports by both NID **and export-library name**, not just
filename. All 29 SysCore and 22 ShellCore imports absent from the game variant
have providers in the system variant; none of these imports remains missing.
The three wrappers above belong to export library `libkernel`. File identities
and hashes are in [S24](s24-syscore-blockers.md). The console module-list fixture
also records `libkernel_sys.sprx` at handle 8193 (M2 self-entry §4).

**Inference:** this is an exec-runtime selection made before 599, rather than a
different needed name in these executables. The needed strings contain no path
or `_sys` selector. The available userspace does **not** establish Sony's exact
kernel condition: budget process type, an authenticated SELF attribute, or an
authinfo predicate. In particular, SysCore's comparison with type 2 is evidence
about budgets, not proof of a loader condition. A filename alone cannot decide
this question. Neither a kernel image nor a privileged console trace was read.

## Implementation contract

**ASSUMED compatibility rule:** use the existing identity boundary from
`runtime/policies/authinfo.toml`: default/title (`sp->title`) selects
`/system/common/lib/libkernel.sprx`; listed/system selects
`/system/common/lib/libkernel_sys.sprx`. Currently the listed executables are
SysCore and ShellCore. This introduces no guessed authinfo bits, no extra path
allowlist and no `ptype == 2` heuristic. The policy's vnode walk still determines
identity; a similar filename or an unknown path remains a title.

`imgact_sce` selects after `sce_authinfo_exec`, under the same exclusive process
lock. The existing root-relative loader maps the selected file with the exec
libkernel role, reserves handle 8193, and supplies its entry and `AT_BASE`.
599 reuses that object's `libkernel` module identity for needed imports. A
missing, invalid or inaccessible selected file fails exec without trying the
other variant. Static images retain direct entry. The title loading path and
the title gate's real firmware staging are unchanged. System-file selection
does not implement the budget syscalls themselves.

## Validation

- `test_sce_libkernel.py`: production authinfo walk plus production imgact
  dynamic-exec block with a recording file loader; title, both listed profiles,
  unknown paths, non-2 listed process type, errors without fallback, entry
  bounds, static exec and prior errors. Three tests passed.
- Guest `dynlib/kernel_profile.c`, in the normal dynlib gate: run one image
  from a title path, then both listed system paths. Our independently written
  runtime doubles share module/export identities but return different cookies.
  The test checks 610, the bound import after 599, a single runtime at 8193 and
  its private dependency. Guest fixtures built successfully under the temporary
  directory; the guest check itself has not run in this sandbox.
  Inspection of the built doubles confirms the same `libkernel` identity,
  different cookies, and the probe's sole needed module `libkernel`. All 12
  targeted loader/profile tests passed with these fixtures, including the
  three optional fixture checks skipped by the initial host suite run.
- `python3 tools/contracts/contracts.py check`: passed (364 syscalls, 28 structs).
- `cd tests/orbis && python3 -m unittest`: passed, 308 tests run with 3 optional
  fixture tests skipped. Used Homebrew Python 3.14 explicitly: the shell in
  `tests/orbis` otherwise selected Apple's Python 3.9, which lacks `tomllib`.
- Full requested gate attempted twice with `OP_PS4_FW`, `OP_TITLE_APP` and
  `OP_TITLE_REQUIRED=1`: both returned 3, `check: could not take
  /Users/mikolajmikolajczyk/src/orbkit-dev/obj/image.lock`. No lock existed;
  that directory is outside the sandbox's writable roots. No lock was removed.
  The VM/title gate therefore needs the owner's run outside this sandbox.
- No fresh S24 run: its image/kernel preparation also writes the protected
  shared object tree. Static provider matching above is not a runtime SysCore
  resolution trace. Run the S24 driver on the updated image **without**
  `--workaround kernelsys`; that workaround would hide a selection regression.

## Console questions

1. From a privileged process, record SysCore/ShellCore's mapped runtime paths,
   587 authinfo and 610 type; compare an ordinary title. What kernel/SELF
   attribute actually selects the runtime, and does changing budget type affect it?
2. Which other profiles require `libkernel_sys` or `libkernel_web`? The current
   two-entry policy establishes no general rule for web or other process types.
