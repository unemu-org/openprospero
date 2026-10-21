# M2: syscall 593, sceKernelGetModuleInfo (op-s98.19)

The Orbis table now implements `dynlib_get_info(int handle, void *info)`.
This is the syscall behind `sceKernelGetModuleInfo`, distinct from 608's
extended result. It uses the same process module table, handle lookup, shared
lock, module name and segment records as 608. Native FreeBSD retains its own
593 (`inotify_add_watch_at` at the FreeBSD pin).

## Evidence and its limits

- [VM blocker, section 17](s98-17-eboot-blockers.md#17-part-b-run-9):
  Sysmodule reaches 593, receives ENOSYS, and reports
  `sceKernelGetModuleInfo() fails (80020000)`. This motivates the implementation;
  it does not establish successful output fields or error precedence.
- [Console result](../../tests/experiments/dynlib_list.expected), recorded in
  [the 2026-10-19 session](console-2026-10-19.md): 593 with handle 8193 and an
  input size of `0x160` succeeds and changes bytes through `0x15f`, leaving the
  rest of the `0xa5` buffer untouched. The experiment passes `(handle, buffer)`.
  It records neither a hex dump nor the resulting size word nor negative cases.
- Orbdata at `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`:
  `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1cf0]`
  establishes syscall number 593.
  `measured/ps4/libkernel/core.json#functions.kUpgrXIrz7Q` records the
  Sysmodule caller with an integer handle and address in argument 1.
  `measured/ps4/libkernel/structures.json#structures.libkernel:kUpgrXIrz7Q:arg1`
  records the caller's 8-byte preset of `0x160` at offset zero. **Its callee
  accesses are empty**: this is not evidence for any other field offset or for
  the kernel's validation policy.
- READ, local `libkernel.sprx` 11.00, export `kUpgrXIrz7Q` at `0x2c920`:
  the wrapper forwards the original handle and pointer to stub `0x1cf0`
  (call at `0x2c953`). It does not convert the output structure. Its error
  translation recognizes ESRCH, EFAULT and EINVAL; this alone does not prove
  which inputs cause them. Only these behavioral facts are retained here.
- The public PS4SDK `SceKernelModuleInfo` layout is described in the local
  orbsdk checkout's `abi/measure/README.md`, table row for
  `sceKernelGetModuleInfoFromAddr`: size_t + char[256] + four 16-byte segments
  + uint32_t + uint8_t[20] = 352 bytes. That note attributes the declaration
  to `ps4dev/ps4sdk` (Unlicense). No public header was downloaded in this task.
  The 424-byte FromAddr output mentioned there belongs to the extended layout;
  it must not replace the directly measured 352-byte 593 result.

## Implemented layout

`struct sce_module_info` has size **0x160**, alignment 8. The extent is MEASURED;
the alignment and field interpretation below are **ASSUMED** from the public
layout described above, consistent with the measured extent. The size word's
input offset/width/preset also has the orbdata caller evidence above.

| Offset | Bytes | Field | Source of returned value |
|---|---:|---|---|
| 0x000 | 8 | size | zero, ASSUMED by analogy with measured 608 behavior |
| 0x008 | 256 | name | basename of `obj->path`, same bounded NUL-terminated copy as 608; see [T1 correction](t1-module-info-name.md) |
| 0x108 | 64 | segments[4] | `obj->segs`, same records/order as 608 at 0x160 |
| 0x148 | 4 | segment_count | `obj->nsegs`, same value as 608 at 0x1a0 |
| 0x14c | 20 | fingerprint | per-object copy from DT_SCE_FINGERPRINT, ASSUMED |

Each segment is the existing 16-byte `sce_module_segment`: 8-byte address,
4-byte size, 4-byte protection at offsets 0, 8, 12. Unused segment slots and
name padding are zeroed. No TLS, handle or reference-count fields belong in
this result. The contract and generated assertions cover every top-level field;
the existing segment assertions cover its members. The contract's `read:`
anchor names the wrapper identifying this interface, **not a measured proof of
the field offsets**; this distinction is intentional while the contract is
`partial`.

The loader treats DT_SCE_FINGERPRINT as an offset into its kernel-owned
PT_SCE_DYNLIBDATA copy, requires all 20 bytes to be in bounds, and stores them
on the object. Offset zero is valid. An absent tag leaves zero bytes; an
out-of-range tag rejects the image with ENOEXEC. This mapping and the absent-tag
policy are ASSUMED, not a console result. It avoids synthesizing a digest or
exposing an unbounded pointer. The test images use distinct, own `--brand`
values in the SDK's leading DYNLIBDATA bytes, where its fingerprint tag points.
608 has no established fingerprint output field, so it remains unchanged.

## Validation and errors

As with 608: copy in the 64-bit size, require an exact match, allocate a zeroed
result, find the live handle under the process module lock, snapshot its data,
unlock, copy out exactly the result extent, free it. Thus:

| Input | Raw errno | Evidence |
|---|---|---|
| live handle, size 0x160, valid output | success | MEASURED for handle 8193 |
| any other size | EINVAL (22), buffer unchanged | ASSUMED from 608 |
| unknown or retired handle, valid size | ESRCH (3), buffer unchanged | ASSUMED from 608 |
| unreadable size word or unwritable result | EFAULT (14) | ASSUMED from 608/FreeBSD user copies |
| bad handle plus bad size | EINVAL before handle lookup | ASSUMED from 608 |
| bad handle plus unreadable size | EFAULT before handle lookup | ASSUMED from 608 |

A copyout fault may deliver a prefix; no all-or-nothing guarantee is made for
EFAULT. Successful output size zero is also ASSUMED from 608's measured behavior,
not inferred from the last-changed-byte report for 593.

## Tests

- `tests/orbis/dynlib/main.c`: raw 593 for executable, own libkernel double and
  testmod; compare **every byte** against a result constructed from 608's name,
  all four segments, segment count, zero size and distinct own fingerprint
  fixtures. Require the entire tail from 0x160 to 0x200 to retain its pattern.
  Also exercise wrong sizes (including 608's size and UINT64_MAX), unknown and
  retired handles, NULL/invalid pointers, a size word crossing into a protected
  page and a readable but unwritable output. Error checks identify assumptions.
  `run.py` requires all five 593 success lines, and the 593 contract names
  the byte-comparison anchor.
- `tests/orbis/test_sce_module_info.py`: execute production 593/608 handlers,
  real handle lookup and ABI definitions with host adapters; exact output and
  tail checks, name truncation/termination, zero unused slots, retired handles,
  validation precedence, copy failures (including partial delivery), allocation
  cleanup and lock release before output.
- `tests/orbis/test_sce_image.py`: execute the production dynamic parser for
  ELF and fake SELF; absent fingerprint, offset zero, last valid 20-byte range,
  one-byte overrun, end offset and UINT64_MAX.
- `tools/contracts/test_contracts.py`: compile the production types and
  generated assertions; wrong 593 size or field offsets must fail compilation.

Local validation on 2026-10-20: contract check PASS (including regenerated
sysent comparison), 83 contract tests PASS, 9 image-reader tests PASS, 5
module-info tests PASS and 34 host runner tests PASS. Both changed kernel C files pass a FreeBSD-target
syntax check against the local stable/15 headers and existing OPENPROSPERO
configuration; the unchanged SHA1 NID code emits two pointer-sign warnings.
`build.build_dynlib` builds all eight manifest images in a temporary directory,
including the new guest checks. Guest checks have **not been executed**:
no VM, `tools/check.sh`, console access or network was used for this task.

## Open questions

Console measurements are still needed for actual name/segment/fingerprint
bytes and offsets, output size preservation versus zeroing, size rejection,
ESRCH/EINVAL/EFAULT precedence, absent fingerprints and malformed fingerprint
tags. The existing console experiment measures only the success extent. The
contract stays `partial` until these are established. The implementation does
not establish whether Sysmodule startup advances beyond the section-17 blocker;
that requires an authorized later VM run.
