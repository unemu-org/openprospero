# T1: module-info file names (op-4h1.1)

2026-10-21. The RTC comparison exposed a difference hidden by the experiment's
temporary acceptance of names with or without `.sprx`: OpenProspero returned
`libSceRtc`, while the PS4 11.00 console returned `libSceRtc.sprx`.

## Evidence

All records below are existing console results, not regenerated VM expectations.

| Record | Interface | Names observed |
|---|---|---|
| [dynlib_list.expected](../../tests/experiments/dynlib_list.expected) | 608, flags 1 | `eboot.bin`, `libkernel_sys.sprx`, `libSceLibcInternal.sprx`, `libSceRtc.sprx`, other system `.sprx` files |
| [dynlib_loadstart.expected](../../tests/experiments/dynlib_loadstart.expected) | 608 after raw 594, repeated load, one unload | `libSceRandom.sprx` in all three queries |
| [m2_unresolved.app.expected](../../tests/experiments/m2_unresolved.app.expected) | 608, flags 1, inside the title | `eboot.bin`, `libkernel.sprx`, title modules `libSceFios2.prx` and `libc.prx`, system `.sprx` files |
| [t1_sonylib.app.expected](../../tests/experiments/t1_sonylib.app.expected) | 592/608 module selection | `libSceRtc.sprx` and `libSceLibcInternal.sprx` accepted; the old helper also accepted extensionless names, so this record alone is not conclusive |

These observations support reporting the loaded path's basename, preserving its
extension. They do not support appending `.sprx` to every ELF module identity or
hardcoding the main object's name to `eboot.bin`. In particular, the same runtime
identity can appear as `libkernel_sys.sprx` in the payload host and `libkernel.sprx`
in a title. Applying the basename rule to our S04 executable named `dynlib_test`
is an inference from those records; a renamed main executable has not been tested
on the console.

## Implementation and API audit

`sce_module_filename()` takes the basename of the loader's saved `obj->path`.
Both implemented name outputs, 593 and 608, copy it into their zeroed 256-byte
fields with `strlcpy`, retaining truncation and NUL termination. 608 flags 1 and
2 use the same name. Flag 1 has direct console evidence; flag 2 and the 593 name
rule are assumptions consistent with the shared object table. The existing 593
console probe establishes its successful copyout extent only; see
[m2-module-info.md](m2-module-info.md).

`obj->module.name` remains the DT_SCE_MODULE_INFO identity. DT_NEEDED discovery,
import binding, the pinned libkernel identity and its aliases continue using it.
594 path reuse and 591 handle-based symbol lookup retain their existing behavior.
An alias returning the pinned libkernel handle reports the original loaded file
name, rather than the alias path. This preserves object identity; alias naming
has not been measured on the console.

659 (`dynlib_get_list2`) shares the handle-list implementation with 592 and has
no name field. A subsequent 593/608 query uses the corrected name. The narrower
console selection for 659 remains an independent open question. 660 (`get_info2`),
656 (`get_info_for_libdbg`) and 672 (`get_list_for_libdbg`) are `missing` in the
contract and UNIMPL in the generated table. The 660 console probe returned
EINVAL with size 0x200; it establishes no successful name output. No layouts or
handlers are invented for these interfaces. Existing READ anchors identify
their stubs in `libkernel.sprx@11.00`: 660 at `0x2430`, 656 at `0x23b0`, 672 at
`0x25b0` (also recorded in `contracts/orbis/syscalls.toml`).

## Checks

- Host tests execute the production 593/608 handlers and internal module lookup
  with different ELF identities and paths: main `.bin`, system `.sprx`, title
  `.prx`, renamed relative paths, flags 1/2, zero padding and long-name termination.
- S04 checks require exact file names in 593 and both 608 flags, retain the
  independent fingerprint/segment/tail comparison and handle-based dlsym tests,
  check the pinned runtime's original name after an alias load, and require the
  fake SELF's distinct filename. The 659 list is checked for matching handles
  that can be queried through 608.
- The independent S04 oracle uses image file basenames for object lines; it
  still reads ELF identities and symbols independently for other fixture checks.
- RTC and MXCSR experiments now require exact `.sprx` names. Their console
  expected records stay unchanged.

Local validation (2026-10-21):

- With Python 3.14 on PATH, `python3 tools/contracts/contracts.py check` PASS
  (364 syscalls, 28 structs), and `cd tests/orbis && python3 -m unittest` PASS
  (306 tests, three skipped). The shell's default Python 3.9 lacks `tomllib`;
  validation was rerun with the installed 3.14 interpreter.
- `sce_dynlib_sys.c` passes a FreeBSD 15.1 target syntax check with `-Werror`,
  the local stable/15 headers and the existing OPENPROSPERO generated headers.
- `build.build_dynlib` builds all nine manifest images in a temporary directory.
  The independent oracle returns `dynlib_test`, `libkernel.sprx`, `testmod.prx`,
  `bootdep.sprx`; the optional `test_sce_dynlib_paths.OwnFixtures` check passes
  against those freshly built images.
- Both changed title probes compile using the existing title-host target flags
  with `-Wall -Wextra -Werror`. They are app experiments with writable state;
  an initial attempt through the flat-payload builder was rejected by that
  builder's no-writable-data rule. No full app rebuild or guest execution was
  performed here. Rebuild the host app to exercise the stricter name selection
  when using a prebuilt `OP_TITLE_APP`.
- The requested full gate was attempted twice with `OP_PS4_FW` pointing to
  `~/src/orbkit-dev/obj/ps4fw-11.00/11.00`, `OP_TITLE_APP` to
  `~/src/orbkit-dev/obj/exp-host-t1lib/pkg-stage`, and `OP_TITLE_REQUIRED=1`.
  Both attempts exited 3: `check: could not take
  /Users/mikolajmikolajczyk/src/orbkit-dev/obj/image.lock`. No lock existed at
  inspection; the shared obj directory is outside this sandbox's writable roots.
  The gate cannot create its lock or build there. No lock was deleted. The owner
  must run `tools/check.sh all` with the inputs above outside the sandbox.

## Console questions

1. Dump successful 593 name bytes for main, system and title modules, and compare
   them with 608 flags 1 and 2 on the same handles.
2. Obtain successful 660 and 656 results with established sizes/layouts; measure
   their names and 659/672 selection rather than assuming the 592/608 contract.
3. Check renamed executables, renamed modules, symlinks and repeated loads through
   alternate paths: does the name follow the first requested basename or a
   canonical vnode name? Ordinary loaded paths are the implemented case.
