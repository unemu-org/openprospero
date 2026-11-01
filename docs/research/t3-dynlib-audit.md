# T3: dynlib members and module-info2 (op-hdt.57)

2026-11-01. **Title results implemented.** The owner-supplied
[TMPS10054 record](../../tests/experiments/t3_dynlib_649_660.expected) establishes
649's selector pattern and two rejected 660 inputs. Both contracts are
`partial`: supported 649 metadata is returned from our own loaded objects;
660 rejects the measured seeds without inventing an accepted layout.
The earlier payload-host READ below remains evidence for field meanings,
with its limits preserved. No retail kernel was inspected.

## Sources and method

- [T3 audit, dynlib_list row](t3-experiment-audit.md),
  [retail record](../../tests/experiments/dynlib_list.expected), and
  [probe source](../../tests/experiments/dynlib_list.c) with its
  [raw-syscall helper](../../tests/experiments/dynlib_common.h).
- Earlier READ and limitations: [S04](s04-dynlib.md),
  [593 module info](m2-module-info.md),
  [module names](t1-module-info-name.md), and the
  [retail session](console-2026-10-19.md).
- Before this title-result implementation, `kernel/sys/compat/sce/sce_dynlib*.c` and `sce_dynlib.h`:
  the 649 handler implements only 1, 2 and 8; object metadata contains
  `eh_frame_hdr`, its size and TLS initialization information. 608 leaves
  `eh_frame_addr` zero. 660 has no handler and remains UNIMPL.
- Orbdata was read through Git at the contract lock
  `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, not from its working files.
  The existing contract facts are
  `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x2310]`
  (649, NID `6eh9QGpaRWw`) and
  `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x2430]`
  (660, NID `nTc+tFajGqQ`). `external/ps4libdoc/known-names.json` names
  these `dynlib_get_obj_member` and `__sys_dynlib_get_info2`, and names
  `QgsKEUfkqMA` as `sceKernelGetModuleInfo2`.
- Local decrypted **userspace only**, under
  `~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`: all three
  `libkernel*.sprx` variants. Their executable segments were decoded with
  `/opt/homebrew/opt/llvm/bin/llvm-objdump -d --no-show-raw-insn`;
  direct calls/jumps, address references, dynamic exports and relocations
  were inspected. Temporary disassembly stayed outside the repository.
  Program headers of userspace `libSceLibcInternal.sprx` were also compared
  with its recorded offsets. No retail kernel was read or analyzed.

Input SHA-256 identities (no Sony bytes or disassembly are retained here):

| Userspace image | SHA-256 |
|---|---|
| `libkernel.sprx` | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
| `libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| `libkernel_web.sprx` | `7f044735ae99b166594eab7f62ef57fa08a3371b7584bc97f8382be7474d6d91` |
| `libSceLibcInternal.sprx` | `f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1` |

## 649: callers and metadata matches

READ: each variant exports `6eh9QGpaRWw` as a syscall stub, and has five
direct internal calls to it. All pass a handle, a constant index and the
address of an eight-byte output slot. The slot supplies an init/fini function
pointer or a module-parameter pointer. There is no internal call selecting
3, 4 or 7 in these images. The reference/relocation inspection found no
additional route to these stubs.

| Index and use | `libkernel` call VA | `libkernel_sys` call VA | `libkernel_web` call VA |
|---|---|---|---|
| 1: return init pointer from internal helper | `0x2baf0` | `0x2c660` | `0x1d330` |
| 8: inspect module parameters, size and SDK version | `0x2bd8c` | `0x2c8fc` | `0x338fc` |
| 1: obtain init for load/start | `0x2bfdb` | `0x2cb4b` | `0x33b4b` |
| 2: obtain fini for load/start cleanup | `0x2c23e` | `0x2cdae` | `0x33dae` |
| 2: obtain fini in `sceKernelStopUnloadModule` (`QKd0qM58Qes`) | `0x2c4c3` | `0x2d033` | `0x5773` |

The stubs are at `0x2310`, `0x2e00` and `0x2c950`, respectively.
Orbdata `core.json#functions.6eh9QGpaRWw` independently records an external
Sysmodule caller selecting 8, at `libSceSysmodule.sprx:0x1c6b`.
`structures.json#structures.libkernel:6eh9QGpaRWw:arg2` has no callee
accesses and explicitly establishes no output size. Its caller writes are
not a kernel output layout; the eight-byte result above comes from READ
of the internal libkernel callers and the probe's pointer-sized slot.

MEASURED: the first three objects in the retail record accept indexes
1, 2, 3, 4, 7 and 8; 0, 5, 6 and 9 through 12 fail with EINVAL.
The following are **READ metadata matches**, supporting an interpretation
of 3 as the unwind-header address, 4 as the unwind-frame address and 7 as
the TLS initialization address:

| Object | 649(3) | 649(4) | 649(7) | Local ELF comparison |
|---|---|---|---|---|
| payload-host `eboot.bin` | `+0x6b306c` | `+0x5cd468` | `+0x720060` | Host executable not inspected; no identity inferred from its filename |
| `libkernel_sys.sprx` | `+0x50024` | `+0x3dc68` | `+0x0` | `PT_GNU_EH_FRAME.p_vaddr = 0x50024`; decoded frame pointer `0x3dc68`; empty `PT_TLS` |
| `libSceLibcInternal.sprx` | `+0x126e94` | `+0xf9368` | `+0x142900` | `PT_GNU_EH_FRAME.p_vaddr = 0x126e94`; decoded frame pointer `0xf9368`; `PT_TLS.p_vaddr = 0x142900` |

Both unwind headers use a signed 32-bit PC-relative frame pointer. Decoding
that pointer relative to its own address (header VA + 4) produces the
649(4) values above. Libc's TLS file/memory sizes are `0x180`/`0x560`,
also matching 608 in the record.

These matches are stronger than an arbitrary offset guess, but do not
provide a libkernel consumer of 3/4/7, a policy for missing or malformed
unwind metadata, or a complete TLS absence rule. The probe prints zero
both for a NULL pointer and for an address equal to the first segment's
base, so the `+0x0` result alone cannot resolve that distinction. No
successful 660 structure follows from these matches.

## 660: a forwarding wrapper, no field consumer

READ: `sceKernelGetModuleInfo2` (`QgsKEUfkqMA`) wraps the exported raw stub
`__sys_dynlib_get_info2` (`nTc+tFajGqQ`) in all three variants:

| Variant | Wrapper VA | Raw stub VA | Call VA |
|---|---|---|---|
| `libkernel.sprx` | `0x2d340` | `0x2430` | `0x2d373` |
| `libkernel_sys.sprx` | `0x2deb0` | `0x2f60` | `0x2dee3` |
| `libkernel_web.sprx` | `0x1edf0` | `0x2c730` | `0x1ee23` |

The wrapper preserves the incoming handle and buffer pointer around
synchronization calls, forwards them unchanged to 660, then returns zero
on success or translates errno. It does not initialize a size word,
allocate an output buffer, copy an output structure or consume any of
its fields. The wrapper's stack scratch space belongs to synchronization;
it is not the buffer passed to 660. No direct internal caller or address
reference to this wrapper was found, nor a relocation referring to it.
Thus there is a wrapper **caller of the syscall**, but no established
**consumer of its output layout**. This refines S04's shorthand that 660
has “no consumer in libkernel.”

Orbdata `core.json#functions.nTc+tFajGqQ` establishes the raw stub and
syscall 660, while explicitly reporting no callers in its caller corpus
and no arity bound. At this lock, `QgsKEUfkqMA` has no `core.json`
function record, and neither NID has a `structures.json` structure record.
Absence from that corpus is not proof that the export has no callers
elsewhere in firmware.

MEASURED: `dynlib_list.c` fills a `0x400`-byte buffer with `0xa5`, writes
the eight-byte value **0x1a8** at offset zero, and invokes
`660(handles[1], buffer, 0, 0)`. The helper does not initialize the fifth
or sixth argument registers. Retail
returns raw EINVAL (22), carry set, and reports the last non-sentinel byte
at offset 7. The probe itself already changed bytes 0 through 7. This
does **not** establish an eight-byte kernel write, a successful output
extent, a returned size word, or any field offsets. It does not establish
why EINVAL occurred. In particular, 660 cannot be treated as 608 merely
because the experiment tried 608's size. The older module-name note's
claim that this probe used `0x200` is contradicted by the probe source;
the input is `0x1a8`.

## Process context and implementation boundary

The record describes a GoldHEN payload host: its 33-object set, object
order, references, TLS assignments, executable and chosen libkernel
variant belong to that process. A title or service must report its own
loaded objects and addresses. The numeric ELF matches identify metadata
within those particular userspace builds; they are not constants to
return for other objects. Even handle 8193's observed name is
`libkernel_sys.sprx` here, not the title runtime `libkernel.sprx`.

## TMPS10054 title result and decisions

**MEASURED:** the new [record](../../tests/experiments/t3_dynlib_649_660.expected)
and [source](../../tests/experiments/t3_dynlib_649_660.c) describe retail
11.008.001, with 31 loaded objects. The sampled objects are handle 0
`eboot.bin`, 8193 **`libkernel.sprx`**, and 2 `libSceLibcInternal.sprx`.
For all three, indexes 1/2/3/4/7/8 succeed and write exactly the eight-byte
slot; 0/5/6/9 return EINVAL without modifying it. Guards are preserved.

| 649 index | eboot.bin | libkernel.sprx | libSceLibcInternal.sprx | VM decision |
|---|---|---|---|---|
| 1 | own module +0x11a584 | own module +0 | own module +0 | init: load bias + DT_INIT |
| 2 | own module +0x11a584 | own module +0x365f0 | own module +0xd3d50 | fini: load bias + DT_FINI |
| 3 | own module +0x16cea8 | own module +0x4ce64 | own module +0x126e94 | unwind-header address |
| 4 | own module +0x14a338 | own module +0x3c150 | own module +0xf9368 | decoded unwind-frame address |
| 7 | raw word 0x57cde8, non-NULL | own module +0 | own module +0x142900 | TLS initialization address |
| 8 | NULL | own module +0x58000 | own module +0x13c000 | module parameters; NULL for executable |

Offsets above identify the measured builds only. **READ:** libkernel callers
already establish 1/2/8's uses. The earlier userspace ELF comparisons identify
3/4/7 as strong metadata matches, rather than new caller-derived meanings.
**ASSUMED:** those matches are generalized to our modules. The base-valued
init replies are DT_INIT tags with value 0 (libkernel and libSceLibcInternal
11.00 both carry `DT_INIT 0x0`), so 649 returns the same load bias + DT_INIT
and DT_FINI that 608 reports. An object without the tag gets NULL, as in 608;
no record has such an object, and libkernel's LoadStart and StopUnload call
the 649 value whenever it is non-NULL, so a base fallback would run the
module's first function. Executable process parameters are not module
parameters. No claim is made
that the host executable's raw TLS word must fall in a mapped segment.

**Decision / READ:** 649 now returns each object's init/fini, unwind header,
bounded decoded frame pointer, TLS init and module parameters. The loader reads
the first eight unwind-header bytes from its file snapshot and recognizes the
observed version-1, signed-32-bit PC-relative encoding (`0x1b`). Decoding is
relative to the encoded pointer's own address (header +4), and the result
must lie inside that object's reported segments. 608 exposes the same decoded
frame address. **ASSUMED fallback:** absent/short/malformed/unsupported unwind
headers retain the previous zero frame answer; other encodings remain
undecidable. No frame size is inferred. Other absent metadata retains its
current zero answer. Loader and
copying-fork object metadata stay per object; no retail address is hardcoded.

**MEASURED 660:** all six calls (three handles, two passes each) use a
`0x400`-byte buffer. Pass 0 is entirely `0xa5`; pass 1 writes the eight-byte
size seed `0x1a8` at offset zero, leaving the remainder `0xa5`. Both return
EINVAL (22), carry set, raw `0x16`, **zero changed bytes relative to input**,
and intact guards. Every printed word remains its input, including the seed.
There is **no successful size or output layout** in this record. The READ
forwarding wrapper still provides no field consumer from which to derive one.

**Decision:** install a partial 660 handler for the two measured seeds:
EINVAL with no output, preserving the prior ENOSYS answer for other size
words. A fault reading the seed uses native EFAULT (**ASSUMED**); handle/error
precedence beyond these valid-handle samples is unmeasured. No successful
structure, minimum length, flags behavior or extra fields are invented.
The contract entries retain their orbdata syscall identities and explicitly
cite the new record and sampled rows as MEASURED facts in comments.

**Coverage:** the title-class `dynlib_test` checks every index 0–9 for each
of its first three objects, and both complete `0x400`-byte 660 passes with
guards. Init/fini are related to 608/base, unwind pointers to the object's
segments and encoded header, TLS to 608, and module parameters to the module
with a NULL executable result. Addresses and our module sizes are never
compared with the retail literals. Missing metadata uses the documented
fallback. Host tests run production handlers and decoder against independently
constructed metadata, the retail success/error rows, signed/bounded pointer
cases, exact output extents and the unmeasured-size ENOSYS fallback. Guest
source was compiled, not executed in a VM.

## Requested local validation

No VM or console commands, `bd`, commits or remote operations were run.

| Exact command | Result |
|---|---|
| `python3 -m unittest discover -s tests/orbis -p 'test_dynlib*.py'` | 12 passed, 0 failed, 0 skipped |
| `python3 -m unittest discover -s tests/orbis -p 'test_sce_*dynlib*.py'` | 18 passed, 0 failed, 1 skipped (`M2_FIXTURE_DIR` unset) |
| `python3 -m unittest discover -s tests/orbis -p test_sce_module_info.py` | 6 passed, 0 failed, 0 skipped |
| `python3 tools/contracts/contracts.py check` | PASS: 366 syscall records, 43 structures; 0 failures |
| `python3 tests/vhost/build_nodraw.py --out /private/tmp/t3-final-modules` | PASS: 2 modules (`orbis/orbis.ko`, `opgpu/opgpu.ko`), 0 failures |
| `git diff --check` | PASS, 0 whitespace errors |
