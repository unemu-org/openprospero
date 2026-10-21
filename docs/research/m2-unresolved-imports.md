# M2: unresolved imports at game start on 11.00

Task `op-s98.6`, branch `m2/unresolved-imports`, 2026-10-19.
**Stage: console measurement read, policy and own tests implemented;
host checks finished, execution tests in the VM not run.**
No commits, VM, `check.sh`, network connections or new attempts on the
console were made. The supervisor kept the partial implementation in WIP `1732648`.
Beads: `bd prime`, `bd show op-s98.6`, `bd update op-s98.6 --claim`,
`bd close op-s98.6` and an attempt to create a diagnostics task all failed with
`openat LOCK: operation not permitted`; the task status was not changed.

## 1. Measurement result and encoding — MEASURED 10/10

HW source: [m2_unresolved.app.expected](../../tests/experiments/m2_unresolved.app.expected),
commit `6573ab7`. The experiment ran in the **game process on PS4 11.00**,
`sw = 0x11008001`. The title started, so the start-up 599 succeeded. The process had
31 modules, including the game's variant of `libkernel.sprx`
(handle 8193) and `libSceLibcInternal.sprx` (handle 2).

All three checks pointed to real export addresses:
`getpid`, `sceKernelGetProcParam`, `scePthreadSelf`. Ten missing
imports had stable, non-zero values with the prefix `0xeffffffe`.
Lookup of each name in all 31 modules: 31 misses, 0 other errors.
No missing function was called. The observer label
`unreadable-nonzero` describes the lack of a readable mapping, not a stub address.

**NN is the zero-based index of the `DT_SCE_JMPREL` entry**, in units of
`Elf64_Rela` (24 bytes), separately for each object. The slot value:

```text
0xeffffffe00000000 | (uint32_t)indeks_JMPREL
```

This is the index into the whole PLT table, which also covers resolved imports,
not a count of the misses alone. It is not the SYMTAB index, the import ordinal, the
name offset or the NID ordinal in STRTAB. Below is a direct comparison
with a second ELF read; for each row `NN == indeks_JMPREL`.

| Name / NID | GOT `r_offset` | NN (hex) | JMPREL (from 0) | SYMTAB | Import / NID in STRTAB (from 0) | `st_name` |
|---|---:|---:|---:|---:|---:|---:|
| `__getcwd` / `Qsxbb+aty0U` | `0x138180` | `0x54` | 84 | 4 | 2 | `0xd0` |
| `fork` / `cjt-4ySmYTs` | `0x138150` | `0x4e` | 78 | 36 | 34 | `0x2d0` |
| `fstatat` / `t6haf4s-eE0` | `0x1381a8` | `0x59` | 89 | 37 | 35 | `0x2e0` |
| `link` / `Pd7KtJ1gybk` | `0x138288` | `0x75` | 117 | 44 | 42 | `0x350` |
| `pathconf` / `oc98+zOImus` | `0x138238` | `0x6b` | 107 | 49 | 47 | `0x3a0` |
| `readlink` / `pd02UI9TbOA` | `0x138268` | `0x71` | 113 | 58 | 56 | `0x430` |
| `setpgid` / `8fryvN6BDtY` | `0x1381f0` | `0x62` | 98 | 125 | 123 | `0x860` |
| `setsid` / `edJoqV2FIWs` | `0x138158` | `0x4f` | 79 | 126 | 124 | `0x870` |
| `statfs` / `ngZnQWyUvGI` | `0x138230` | `0x6a` | 106 | 133 | 131 | `0x8e0` |
| `vfork` / `9jJTRrWCWK0` | `0x1381d8` | `0x5f` | 95 | 140 | 138 | `0x950` |

The import ordinal means walking the named `SHN_UNDEF` GLOBAL/WEAK symbols
in SYMTAB order; the NID ordinal is the order of the full names `NID#lib#mod`
in STRTAB. In this image both ordinals are equal. They are not equal to NN.
All ten entries have `STB_GLOBAL`, `STT_FUNC`, `SHN_UNDEF`,
`R_X86_64_JMP_SLOT` (7), addend 0, a full name `<NID>#A#B` and one slot.
There are no data relocations, COPY or TLS relocations for them.

### What is known about the prefix

**The question about the extra fields in `0xeffffffe` remains open.**
The whole sample comes from the same importer and the same library/provider.
The local library id is 0 (`A`, `libkernel`), the needed module is 1
(`B`, `libkernel`), the id of the module's own libc is 0, and its process handle is 2.
The upper 32 bits are identical in 10/10 measurements; they are not the literal value
of any of these identifiers. This does not rule out an encoded field, a tag or a transformed
id. Without measuring other importers/libraries these possibilities cannot be told apart.
The implementation uses a fixed prefix according to the adopted policy; its generality beyond
this sample is an assumption.
NN was verified exactly for the indices in the table, not for all possible
32-bit values.

## 2. Reproducibility and data origin

READ: only local read-only files from
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`.
No binaries, code, disassembly or raw Sony tables were copied into the repo.
Addresses, NIDs, indices and checksums are results of metadata analysis
in line with [ADR-000](../adr/ADR-000-sony-binary-provenance.md).

| File | SHA-256 |
|---|---|
| `libSceLibcInternal.sprx` | `f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1` |
| `libkernel.sprx` | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
| `libkernel_sys.sprx` (comparison, outside the game graph) | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |

Method of the independent check (Python `struct`, without executing the module):

1. Read the PHDR `PT_DYNAMIC` and `PT_SCE_DYNLIBDATA`.
2. From `DT_SCE_{STRTAB,STRSZ,SYMTAB,SYMTABSZ,JMPREL,PLTRELSZ}` determine
   the tables in the file; the offsets are relative to DYNLIBDATA, not to the mapping base.
3. For each slot from the HW result find exactly one JMPREL entry
   with that `r_offset`; decode `r_info >> 32` as the symbol index.
4. Check the full name, binding, symbol type, relocation type and addend.
   Compare the JMPREL entry index with the lower 32 bits of the measured slot.
5. Independently count the named imports and the NIDs in STRTAB and read
   `st_name`; compare the alternative encodings with the table above.
6. Read the local ids from `DT_SCE_MODULE_INFO`, `NEEDED_MODULE` and `IMPORT_LIB`.

Result: **10/10 matches for JMPREL and 0/10 for the other candidates**.

An earlier design `5a9b452` established the closure of the start-up 599:
9 Sony libraries + executable, 578 named imports, 568 with an export,
10 misses only in libc. It did not cover later loads through 594. The game variant K
does not export these ten NIDs; K_sys exports them as
WEAK. A weak export in an unloaded K_sys does not change the strong import from libc.
The names were confirmed with the NID hash from
`external/ps4libdoc/known-names.json` in the orbdata pinned at
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`; the records
`measured/ps4/libkernel/core.json` have `only_in: libkernel_sys.sprx` for them.
Orbdata was read through `git show` of this revision, without working files.
Correction of earlier notes: `Qsxbb+aty0U` is `__getcwd`, not `fork`.

The observer [m2_unresolved.c](../../tests/experiments/m2_unresolved.c) remains read-only:
it checks the firmware, handles/segments through 592/608, the libc base anchors
through 591 (`malloc`, `memcpy`), the rights and read range of each slot through
`sceKernelQueryMemoryProtection`, three checks, and slot stability.
It does not parse Sony metadata under a wrong `base + offset`: the DYNLIBDATA of this image
is not mapped, and under the code base there is no ELF header. It does not call 599 again,
does not load modules, does not change the GOT and does not execute missing functions.
The earlier hypotheses about zeros, a code stub or a lazy binder were
replaced by the measurement above; we do not implement a stub or a resolver
on first use.

## 3. Implementation: compatibility with the console

[sce_dynlib.c](../../kernel/sys/compat/sce/sce_dynlib.c) and
[sce_dynlib.h](../../kernel/sys/compat/sce/sce_dynlib.h):

- The resolver separates a correct import without an export from the current provider
  (`success`, `defsym == NULL`) from a missing provider (`ENOENT`) and from bad
  indices/names/ids (`ENOEXEC`). It still searches by NID, library and module;
  the address of a correct export equal to 0 does not become a miss.
- A strong unresolved JMP_SLOT in JMPREL gets
  `SCE_UNRESOLVED_JUMP_BASE | indeks_JMPREL`. The index is passed by the loop over
  the whole table, including resolved entries. The write does not depend on the NID,
  the SYMTAB order or the number of the missing import. 599 performs the remaining
  relocations and returns success. The same rule applies at 594.
- **No re-binding is ASSUMED, with no console measurement.** An object with
  sentinel slots is marked as fully relocated. A repeated 599
  and a later 594 of a provider exporting the missing NIDs leave the sentinels
  unchanged. The regression test pins the current kernel policy,
  it does not confirm Sony's behaviour.
- **Strong unresolved DATA stays a refusal with `ENOENT` and a named diagnostic
  `unresolved-data`**, including GLOB_DAT and R_64. There is no console measurement of DATA:
  we do not put a sentinel in place of data. Missing TLS and other unconfirmed
  types also stay errors; a missing dependency file is not tolerated.
  The new `unresolved-data` log limits and escapes the module and symbol text
  locally; it does not change the general hygiene of existing `sce_unsupported` calls.
- **Unresolved WEAK stays as before: `ENOENT`, without a write
  to the slot**. The existing kernel did not apply the `S=0` or `S+A` rule
  for unresolved WEAK. The design proposal of zero was not implemented.
  Resolved WEAK still use the export.
  A sentinel is allowed only for `STB_GLOBAL`; reserved or unknown bindings, e.g. 3, keep
  `ENOENT` without writing a sentinel.
- A JMP_SLOT placed outside JMPREL does not have this index; when the export is missing
  it is rejected with `ENOEXEC`, instead of an invented NN. The index fits
  the lower word thanks to the existing limit of 8192 entries.
- Validation of the writable target/RELRO precedes the write of the sentinel. Metadata,
  unsupported types and real errors keep the refusal, the transactionality of
  594 and the permanent failure of a failed 599. 591 still returns `ESRCH` when the export is missing.
  The code is only in the Sony loader; the native rtld is not changed.

Proposed console experiment for re-binding: in our own modules create a GLOBAL/JMP_SLOT import
without an export at the current provider, read the slot after the first 599, repeat 599
and read the slot again. Then, through 594, load our own provider with a matching module/library
identity and an export of this NID; confirm success and the availability of the export through 591.
Read this same slot directly after 594 and after the next 599, recording the results of the
syscalls, the export address and the slot value at each stage. The control
should be a freshly loaded importer binding this NID to the new export.
Do not execute the sentinel. Refusing to load the provider does not settle
re-binding. **The experiment remains a proposal, it has not been run.**

### First call and diagnostics — explicit follow-up

The sentinel is a **non-canonical address**, not the address of an executable stub.
Calling through the slot leads to #GP. In the pinned FreeBSD
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`,
`sys/amd64/amd64/trap.c`, the user branch `T_PROTFLT` selects
**`SIGBUS`, `BUS_OBJERR`**, then `trapsignal()`; the default action ends the
process. This is not a measured Sony signal: the HW experiment only read the slots.
There is no stub, no new mapping and no code run in the kernel by the import.

**The named log `sce.dynlib unresolved-call`, limited concurrently and
containing the NID when it can be recovered, remains a follow-up.**
The available hooks were checked: `orbis_sysvec` inherits the native sysentvec;
`sv_trap` is called for page faults, but not for #GP (also on the
FRED path). `sv_sendsig` handles delivery of a signal to a user handler,
not the default fatal termination. There is no suitable personality hook covering this case;
wrapping these functions alone would bypass the normal crash.

The follow-up requires a hook before the default fatal #GP handling, limited by
the personality choice to the Sony process, and preserving the existing signal.
It is not enough to compare `si_addr`, CR2 or RIP with the prefix: a #GP on an indirect
jump keeps the RIP of the jump instruction; CR2 applies to #PF. The jump target must be
recovered safely (e.g. a bounded read of the PLT slot), the upper 32 bits checked,
and for a NID also the importer object and the JMPREL index must be determined, with lifetime
protection of the metadata. The same index in many modules is ambiguous. The log should
have bounded/escaped fields and an independent, synchronised limit;
if there is no certain match, report an unknown NID. Do not change the behaviour of the
native process, and do not declare a recovered NID on the basis of NN alone.
The attempt to create a Beads entry for the follow-up hit the LOCK error described above.

## 4. Own fixtures and execution test

Sources in [tests/orbis/dynlib](../../tests/orbis/dynlib):
`unresolved.c`, `unresolved_main.c`, `unresolved_start.S`.
[build.py](../../tests/orbis/build.py) builds the module `unresolved.prx` and the executable
`unresolved_test`. It changes two imported NIDs in our own ELF to the NIDs of our own
names `m2_missing_first` and `m2_missing_second`, keeping the real needed provider
`testmod`. No loaded module exports them.
It computes the expected slots from the finished JMPREL and writes them in a header outside the repo.
For this toolchain the indices are 1 and 0 respectively; they are not symbol indices.
The program reads the real GOT through its own PLT and checks the exact
value of both sentinels after a successful 599. A repeated 599 must also succeed.
Before the first call of the wrappers, it compares their own PLT/GOT slots
with the exports `unresolved_value` and `unresolved_call` obtained through 591;
it requires non-zero, canonical user addresses. A sentinel on a wrapper
ends the test with an error instead of counting the expected SIGBUS as a pass.

`unresolved-provider.prx` is our own variant of `testmod`, with the same
module and library identity, but exporting both missing NIDs.
The test loads it with a later 594, confirms both exports through 591 and requires
unchanged sentinels both after 594 and after the next 599.

The variants `unresolved-data.prx`, `unresolved-r64.prx` and `unresolved-weak.prx`
change one reference to GLOB_DAT, R_64 or a WEAK binding. Loading through
594 must refuse with `ENOENT` without returning a handle. They contain only our own code.

[exec_errno_native.c](../../tests/orbis/images/exec_errno_native.c), mode
`unresolved`, runs three separate Sony processes in turn: an observation (exit 0),
a call to the first and the second miss (both exactly SIGBUS, checked through
wait4). It disables the core dump in the child. The supervisor checks its native
personality after each exit, and the absence of a `sce_dynlib` leak after reaping the children.
[run.py](../../tests/orbis/run.py) requires the whole result and three sets of
markers about 599/sentinels and the refusal of DATA/WEAK. It does not yet expect
a named #GP log; the diagnostics are the described follow-up.
It also requires three markers of correct wrapper bindings and three markers of
sentinel behaviour after a late provider; the child statuses remain strict.

**These execution tests were not run**: there is no new VM result and no confirmation
of the signal by execution in this session. The build and host tests below
do not replace the final process-status check in the VM.

## 5. Host checks

- Re-run of the read-only parser of the Sony ELF and the HW comparison: 10/10, exact
  r_offset, indices, names, types and addends; alternative encodings excluded
  in this sample. No copying of Sony bytes.
- `python3 tests/orbis/build.py --out /tmp/op-s98-6-impl`: full build PASS,
  including the modules, negative variants, the Sony executable and the native supervisor.
- `M2_FIXTURE_DIR=/tmp/op-s98-6-impl/extra/root/orbis/dynlib python3 -m unittest
  discover -s tests/orbis -p 'test_*.py' -v`: **19/19 PASS**.
  The new `test_sce_unresolved.py` compiles the real functions of the resolver
  and the relocation loop with host adapters, using the production structures.
  16 cases cover indices 0/2 interleaved with a resolved import,
  strong DATA/TLS, WEAK, a correct export at address 0, R64 addends,
  a wrong library, missing/old/pending provider, bad metadata/target and
  idempotence. A separate reader of our own fixture confirms both misses
  GLOBAL/FUNC/JMP_SLOT and the difference between the symbol index and JMPREL.
- Cross-compilation of the changed `sce_dynlib.c` for FreeBSD15 amd64 with LLVM21,
  the headers of the pinned FreeBSD and the existing kernel build: PASS
  with `-Wall -Werror -Wno-pointer-sign`. Without the last flag the existing
  SHA1Update/SHA1Final calls report two signedness warnings;
  they do not concern this change. A full buildkernel and KLD linking were not run.
- `git diff --check`: PASS. No changes to `docs/architecture`, no new
  binaries in the repo. Runtime/VM, `check.sh`, network and console were not run.

Checks of the review fixes (local, without Sony binaries):

- `python3 tests/orbis/build.py --out /tmp/op-s98-6-review`: PASS, including the
  late provider and the strengthened test executable.
- `M2_FIXTURE_DIR=/tmp/op-s98-6-review/extra/root/orbis/dynlib
  PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis
  -p 'test_*.py' -v`: **20/20 PASS**; the relocation harness covers 31 cases,
  including all bindings 3–15, no re-binding after the export is made available,
  and escaping of control characters and the length limit of the new log text.
  A separate metadata test checks the identity and both exports of the late provider.
