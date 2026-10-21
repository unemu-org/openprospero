# S16: authinfo in dumps

Spike `op-5ry.20`. Date: 2026-10-17. Mac (M5 Pro). Branch `spike/s16` from `cc1d5ec`.
Store: `~/ps4-abi-store` (PS4 11.00, PS5 7.00, `callers` directories).

Labels:

- **MEASURED**: read from the files in the store here (only numbers, offsets and header fields);
- **READ**: read in the disassembly of `libkernel.sprx` 11.00 and a few system libraries, in
  `orbsdk/tools/orbis-elf.py` or in public descriptions;
- **ASSUMED**: a conclusion.

The addresses are virtual addresses of PS4 11.00 modules. There are no Sony bytes here, only a
description of behaviour, syscall numbers, field offsets and authid values. I made the disassembly
locally (capstone 5.0.7) on the files in the store.

## Contradictions with the architecture

None. Two additions:

- Chapter 08 says that authid and capabilities "are to come from authinfo". The SELF header, however,
  gives only the authid (and the program type). Capabilities and attributes are not in any explicit
  field of the file. Sony's kernel supplies them through syscalls 587/607.
- ADR-000 (we do not decrypt SELF) is sufficient. The SELF header is explicit, and authinfo can be
  read on the console with a syscall. Neither path requires decryption.

## Summary

**authinfo is available only after a change to the dumping tool.**

1. **The store does not have authinfo today** (MEASURED):
   - all firmware modules are plain, decrypted ELFs: PS4 11.00 413/413, PS5 7.00
     537/537 (including 12 `.self` files);
   - none has a SELF header or bytes after the last ELF structure.
   - SELF headers exist only in `callers` (3 games), but these are fake SELFs from the games' dump. They have the
     default authid `0x3100000000000001`/`…02`, program type 1 ("fake") and an empty authinfo block.
   - The only original, encrypted SELF is `sce_sys/about/right.sprx` (authid
     `0x350000000001869f`). Its header can be read without decryption.
2. **The SELF header gives the authid, the program type and the versions, but not the capabilities** (READ,
   public descriptions and `orbis-elf.py`). The full authinfo (0x88 bytes: authid, 4×caps, 4×attrs and the
   rest) is returned by Sony's kernel through syscalls **587 `get_authinfo(pid, buf)`** and **607
   `get_self_auth_info`**. A dumping tool on the console can call them for every file or process.
3. **Sony code queries authinfo in 23 PS4 modules and 36 PS5 modules** (MEASURED: import NID).
   - Each library has compiled in the same set of about 36 small predicates.
   - Mainly three are in use: bits 62, 61 and 60 of the word `caps[0]`.
   - The second kind of predicate compares the authid with a list of constant authids of system processes.
   - At start, libkernel sets the default thread stack size based on bit 62.
4. **Recommendation: (c) both.**
   - In the store: next to the ELF a file `.authinfo.json` with the SELF header fields and the authinfo from syscall 607.
   - In the repo: a declarative policy file per binary, checked by a test against the store.

## 1. What is in the store (MEASURED)

Tool: `tools/diagnostics/self_probe.py` (our code). It classifies a file as ELF or SELF.
It prints `e_type`, the types of SCE program headers, the presence of the SELF magic anywhere in the file, the bytes after
the last ELF structure and, for SELF, the fields before the encrypted content.

```
python3 -I tools/diagnostics/self_probe.py ~/ps4-abi-store > ~/src/orbkit-dev/obj/s16/store.tsv
```

| Set | Files | Container | SELF header | Bytes after ELF |
|---|---|---|---|---|
| PS4 11.00 firmware | 413 `.sprx` | ELF `0xfe18` | none | 0 in all |
| PS5 7.00 firmware | 521 `.sprx`, 12 `.self`, 3 `.elf`, 1 `.prx` | ELF (`0xfe10` ×15, `0xfe18` ×522) | none | 0 in all |
| PS4 `callers/npxs` | 63 | ELF | none | 0 |
| PS4 `callers/cusa-03173`, `cusa-05952` | 9 + 9 | SELF PS4 (magic `4F 15 3D 1D`) | present | — |
| PS5 `callers/ppsa-01341` | 4 | SELF in PS4 format (the same magic) | present | — |

- The 12 `.self` files from PS5 7.00 are plain ELFs (`e_type` 0xFE10 for processes, e.g. `NKWebProcess`,
  `ScePlayReady2`). The extension stayed, the container disappeared during the dump.
- The SELF magic inside an ELF (not at the start) appears in 4 PS4 `npxs` programs and in PS5
  `libSceSysBridge`. It is constant code that checks the magic of foreign files, not an embedded header. Each
  of these files has 0 bytes outside the ELF structures.
- Program header types in the firmware ELFs:
  - PS4: `SCE_DYNLIBDATA`, `SCE_MODULE_PARAM` or `SCE_PROCPARAM`, `SCE_RELRO`, `SCE_VERSION`;
  - PS5: `SCE_COMMENT`, `SCE_MODULE_PARAM` or `SCE_PROCPARAM`, `SCE_VERSION`, `GNU_RELRO`.
  - None carries an authid.

SELFs in `callers` (header fields, MEASURED):

| File | key type | authid | program type | app/fw versions | encrypted segments | authinfo block in the signature |
|---|---|---|---|---|---|---|
| `eboot.bin`, `sce_module/*.prx` (3 games) | 0x101 | `0x3100000000000001` (eboot CUSA) or `…0002` | 1 (fake) | 0 / 0 | no | empty (0x100 zero bytes) |
| `sce_sys/about/right.sprx` (PS4) | 0x501 | `0x350000000001869f` | 5 (NPDRM dynlib) | 0x10000000000 / 0x10000000000 | yes | signature (255 non-zero bytes) |

Conclusion (ASSUMED, from the fields): the game SELFs in `callers` were produced by a dumper in the style of `make_fself`:
- the default authid and type 1 are the default values of OpenOrbis `make_fself.py`;
- the versions are zero;
- the NPDRM control block has type 3;
- the authinfo field in the signature is empty.

Their authid is therefore not the authid of the original. `right.sprx` is the original, which the dumper did not
touch. On it one can see that the SELF header with the authid is explicit, although the content is encrypted.

## 2. Where authinfo lies and where to get it

### The SELF container, in our own words (READ)

Sources: psdevwiki "SELF File Format" and "Authentication ID"; orbsdk `tools/orbis-elf.py`
(`make_self`, BSD, ours), which writes fake SELFs accepted by the console; OpenOrbis
`scripts/make_fself.py` (GPL-3, only as a reference, I did not copy the code).

- Common header (0x20 bytes):
  - magic;
  - version, mode, endianness, attributes;
  - key type;
  - header and metadata size;
  - file size;
  - number of entries and flags.
- Entry table, 32 bytes each. Each entry describes one content block: a segment or its table of
  blocks, with the bits "encrypted", "compressed", "signed".
- A copy of the ELF header and the program headers, in the clear.
- **Extended SCE info**, aligned to 16 (0x40 bytes, in the clear):
  - authid (program authority id, u64);
  - program type (u64): 1 fake, 4/5 NPDRM exec/dynlib, 8/9 system exec/dynlib, …;
  - application version;
  - firmware version;
  - 32-byte digest.
- Optional NPDRM control block: type 3, with a content id. NPDRM programs have it.
- Metadata with keys and signature, encrypted in the originals. In a fake SELF the last 0x100
  bytes of the metadata can carry authinfo (0x88 bytes). `make_fself.py --auth-info` does this, and
  HEN uses it with a fake signature.

### Authinfo fields that matter (READ)

A 0x88-byte buffer, filled in by syscall 587. The layout is confirmed by the disassembly of the predicates in
libkernel (section 3): each one zeroes exactly 0x88 bytes and reads fields at these offsets.

| Offset | Field | Who reads it (READ) |
|---|---|---|
| 0x00 | authid (u64) | predicates "is this process X": comparison with 21 constants `0x38000000xxxxxxxx` and two ranges |
| 0x08 | caps[0] | bits 62, 61, 60 (`shr 0x3e/0x3d/0x3c`), byte 0x16 bit 7 and byte 0x17 bits 5/6 |
| 0x10 | caps[1] | bit 57 (one predicate) |
| 0x18–0x27 | caps[2], caps[3] | no reads in predicates |
| 0x28 | attrs[0] | byte 0x2a bits 6/7; in the buffer from 607 bit 26 (`bextr 0x11a`) |
| 0x38 | attrs[2] | byte 0x38 from 607 (one predicate) |
| 0x48–0x87 | rest | no reads |

The names of the bits (e.g. which bit is "system" and which is "debug") come from public descriptions. I did
not verify them and we do not need them for the decision: the kernel has to return the same bits as the console.

### Where a dumping tool can get them (READ, ASSUMED)

- **The SELF header on the console disk** is explicit (MEASURED on `right.sprx`). It gives the authid, the
  program type and the versions without decryption. It contains no capabilities or attributes.
- **Syscall 607 `get_self_auth_info`**:
  - based on the public syscall list, it takes the SELF path and a 0x88 buffer (ASSUMED; the disassembly
    shows only that the second argument is a 0x88 buffer);
  - a dumper that opens every file anyway can call it and save the result;
  - it works in every process: libkernel exports a wrapper (`p2xgfB-30g8`).
- **Syscall 587 `get_authinfo(pid, buf)`** gives the authinfo of a running process. The harness (S14)
  can call it for services after start.
- Reading the `ucred` structure from the console kernel would also work, but it requires a kernel exploit. I do
  not propose this.

## 3. Where Sony code asks about its identity (READ, MEASURED)

### Syscalls and sysctls in libkernel 11.00

| Export (NID) | Address | Mechanism | What it returns / checks |
|---|---|---|---|
| `get_authinfo` (`igMefp4SAv0`) | 0x1c70 | syscall **587** `(rdi, rsi)` | authinfo of the process into a 0x88 buffer |
| `get_self_auth_info` (`p2xgfB-30g8`) | 0x1e90 | syscall **607** `(rdi, rsi)` | authinfo of a SELF file (ASSUMED: path) |
| `sceKernelGetAppInfo` (`G-MYv5erXaU`) | 0x1e060 | `__sysctl` (202), MIB `{1, 14, 35, pid}`, 0x48 bytes | app info of the process (`kern.proc.appinfo`) |
| `sceKernelGetProcessType` (`+g+UP8Pyfmo`) | 0x233e0 | syscall **610** `budget_get_ptype` | process type in the budget |
| `sceKernelIsDevKit` (`QNjGUdj1HPM`) | 0x1ba10 | `sysctlbyname("machdep.idps")`, 16 bytes | product code at +4 == 0x8101 |
| `sceKernelIsDebuggerAttached` (`K0ZTCJ-wFrM`) | 0x22ce0 | syscall **601** `mdbg_service` | — |

Export names come from the NID base of orbsdk (`nids/libkernel.yaml`, ps4libdoc ∩ exports 11.00).
Numbers and arguments come from the disassembly and from `ps4-abi-console-run/measured/libkernel.json`.

### Authinfo predicates

- Libkernel 11.00 has a block of 36 small functions between 0x1e400 and 0x1f800. Each zeroes the 0x88 buffer,
  calls 587 or 607 with the caller's argument, and checks one field.
- The same block is compiled into the libraries that import 587/607. It has the same constants in the
  same order, e.g. in `libSceUserService`, `libSceSysmodule` and `libSceIpmi`.
- Kinds of predicates:
  - 21 comparisons of the authid with a constant, e.g. `0x3800000000000006`, `0x3800000000000010`,
    `0x380000000000003c`, `0x3800000010000009`;
  - two range tests:
    - authid − `0x3800000010000004` ∈ {0, 13, 14};
    - authid class `& 0xff0f000000000000` ∈ {`0x3801…`, `0x3802…`};
  - 9 bit tests of `caps[0]`/`caps[1]`/`attrs[0]`;
  - 4 tests on the buffer from 607.
- Actually called (direct calls counted, PS4 11.00):

| Module | Predicates with calls (number of call sites) |
|---|---|
| `libkernel` | caps[0] bit 62 (2: thread start at about 0x33484 and 0x22b18), bit 61 (1) and bit 60 (1) in one internal function at about 0x2a367 (target not determined) |
| `libSceSysmodule` | bit 62 (11), bit 61 (1), bit 60 (1) |
| `libSceSystemService` | bit 62 (5), authid range `0x3800000010000004+{0,13,14}` (2) |
| `libSceVideoOut` | bit 62 (4), bit 60 (1) |
| `libSceHttp`, `libSceSsl` | bits 62, 61, 60 (2–3 each) |
| `libSceUserService`, `libSceSaveData` | bit 62 (2, 1) |
| `libSceIpmi` | authid range (2) |
| `libSceAudioIn`, `libSceCamera` | bits 62/61, 61/60 |

The most important behaviour in libkernel: at thread initialisation libkernel calls `getpid` (20),
then the bit 62 predicate. When the bit is set, the default stack size is 0x200000 (2 MiB); otherwise the value
from another variable (READ 0x3347d–0x334a1). Without 587 (today `UNIMPL` in our `syscalls.master`) the predicate
returns −1 and libkernel takes the second branch.

Reach of the imports (MEASURED, NIDs in the symbol table):

| | PS4 11.00 | PS5 7.00 |
|---|---|---|
| 587 `get_authinfo` | 23 modules | 36 modules |
| 607 `get_self_auth_info` | 24 | 36 |
| `sceKernelGetAppInfo` | 29 | 63 |
| `sceKernelGetProcessType` | 5 | 5 |

PS5 has no `PT_SCE_DYNLIBDATA`, so I did not disassemble its predicates. The presence of the same NIDs
points to the same mechanism (ASSUMED).

### What our kernel must match

1. Syscall 587 `get_authinfo(pid, struct authinfo *)`:
   - fills 0x88 bytes;
   - returns 0 or an error;
   - the predicates treat an error as "don't know" (−1), not as false.
2. Syscall 607 `get_self_auth_info(…, struct authinfo *)`: authinfo of the file.
3. Syscall 610 `budget_get_ptype(pid)`.
4. Sysctl `kern.proc.appinfo` (MIB 1.14.35.pid, 0x48 bytes) and `machdep.idps` (16 bytes).
5. Source of the values: authinfo pinned to the process at exec, from the per-binary policy (section 4).

## 4. Recommendation: (c) both

**(a) In the store, next to the ELF: a file `<module>.authinfo.json`.** The store is outside the repo, so Sony's bytes
may lie there. Proposed format:

```json
{
  "schema": "ps4-abi-authinfo/1",
  "source_path": "/system/common/lib/libSceSysmodule.sprx",
  "firmware": "11.00",
  "elf_sha256": "…",
  "self_header": {
    "magic": "4f153d1d", "key_type": "0x…", "flags": "0x…",
    "header_size": 0, "meta_size": 0, "file_size": 0, "entries": 0,
    "authid": "0x38000000000000xx", "program_type": "0x9",
    "app_version": "0x…", "fw_version": "0x…", "digest": "…"
  },
  "authinfo": {
    "method": "syscall 607 on the console, path above",
    "authid": "0x…", "caps": ["0x…", "0x…", "0x…", "0x…"],
    "attrs": ["0x…", "0x…", "0x…", "0x…"], "rest_hex": "…"
  },
  "dumper": {"name": "…", "version": "…"}
}
```

- Optionally the raw SELF header (up to the end of the NPDRM block) as `<module>.selfhdr`, so that all
  fields can be interpreted again later.
- `MANIFEST.tsv`: each new file gets its own row (path, sha256, bytes, from), as today.
- I also propose a `kind` column (`elf`, `authinfo`, `selfhdr`), so that tools do not guess from the
  extension.
- For service processes: a second file `<process>.authinfo.runtime.json` from syscall 587 (pid after start,
  harness S14). The authinfo of a process may differ from the authinfo of the file.

**(b) In the repo: a declarative policy per binary**, e.g. `runtime/policies/authinfo.toml`:

```toml
[[binary]]
path = "/system/common/lib/libSceSysmodule.sprx"   # or process: /system/vsh/SceShellCore.elf
authid = "0x38000000000000xx"
caps = ["0x…", "0x…", "0x…", "0x…"]
attrs = ["0x…", "0x…", "0x…", "0x…"]
source = "store:ps4/firmware/11.00/…/libSceSysmodule.authinfo.json"   # or "assumed: <reason>"
```

- The numbers are facts about the console, not Sony's code or bytes. They may enter the repo the way syscall
  numbers do.
- An entry without a source in the store has `source = "assumed: …"`. This is exactly the "explicit assumption" from chapter 08.

**Why both:** the store keeps the measurement, and the repo keeps the decision. A test in the repo checks that every
entry `source = "store:…"` matches the file in the store. The kernel reads only the policy. When the dumper cannot be
changed (e.g. for PS5), (b) works on its own, with explicit assumptions.

**Impact on chapter 08:** replace the sentence "Process identifiers (authid, capabilities) are to come from
authinfo, which the current dumps do not contain" with:

> The authinfo of a process comes from the policy file in the repo (authid, caps[4], attrs[4] per binary).
> We measure the values on the console with syscall 607 during the dump (store: `<module>.authinfo.json`), or with 587
> for running services. Without a measurement the entry is an explicit assumption. The kernel implements 587, 607,
> 610, `kern.proc.appinfo` and `machdep.idps` (S16).

**Impact on ADR-000:** the decision does not change. I propose adding one sentence:

> SELF headers (explicit) and the result of the authinfo syscalls may be saved in the store next to the ELFs. Only
> numeric values in the policy file go into the repo.

## Steps on the console (not the Legion)

To be done by the owner of the dumper; this spike does not require changes in the store.

1. In the PS4 dumper, for every file: read the SELF header up to the end of the extended info and
   call 607 on the path. Save `.authinfo.json`.
2. On PS4, check exactly what 607 accepts (path or descriptor). Check this on one file before the mass dump.
3. Harness S14: for every service after start, call 587 with its pid.
4. The same for PS5 7.00, if the PS5 dumper allows calling the syscall.

## Files

- `tools/diagnostics/self_probe.py`: ELF/SELF classification and header fields (numbers only).
- Results: `~/src/orbkit-dev/obj/s16/store.tsv` (outside the repo).
