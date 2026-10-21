op-s98.1 design: done

# M2 — fake SELF and process entry through libkernel

Design of 2026-10-19, branch `m2/self-entry`. Implementation: section 7. Sections 1–6 keep the
historical record of the design, including the proposals of decisions and tests at that time. It covers blockers 1 and 2
from [S98.17](s98-17-eboot-blockers.md), and for blocker 3a it defines the required interface from `op-s98.2`.
The policy for unresolved imports remains in `op-s98.6`.

**Recommendation:** a limited reader of the explicit fake SELF in `sys/compat/sce`, used by
`imgact_sce` and the existing vnode loader. Without reconstructing the whole ELF file, cryptography and the
FreeBSD rtld. A dynamic executable receives two objects from exec: the executable under handle 0 and
`/system/common/lib/libkernel.sprx` under the reserved handle 8193. RIP points to the entry of
libkernel; `AT_ENTRY` points to the entry of the executable, `AT_BASE` to the base of libkernel. Recognised static images
without both dynamic tables keep the direct entry and do not require libkernel.

This is a proposal to change the ban on the SELF parser in chapter 04, for the supervisor's decision. `docs/architecture`
and the ADRs were not changed. A container parser does not mean support for encrypted retail SELFs.

## 1. Sources and limits of the evidence

Read: [S98.17, especially 1/3/6/7](s98-17-eboot-blockers.md),
[chapter 04](../architecture/04-loader-dynlib.md),
[chapter 14](../architecture/14-prospero.md), [S04](s04-dynlib.md),
[S05](s05-init-libkernel.md), [S17](s17-systrace-orbis.md),
[dynlib hardening](harden-dynlib.md),
[S07/op-s98.14](s07-16k-boundaries.md), `imgact_sce.c`, `sce_dynlib*.c`,
`orbis_sysvec.c` and `tests/orbis/{build.py,run.py,dynlib_oracle.py,dynlib/}`.
The exec mechanism was also checked in the local FreeBSD `sys/kern/{kern_exec,imgact_elf}.c`
and `sys/amd64/amd64/exec_machdep.c`.

**READ:** the local OpenOrbis `~/.local/opt/openorbis/scripts/make_fself.py`, classes
`SignedElfFile`, `SignedElfEntry`, `SignedElfExInfo`, and `docs/MD/OELF Specification/`
(`PS4 ELF Specification.md` and the description of DYNLIBDATA). These are a reference script and the OELF documentation;
the source of the binary `create-fself-macos` used is not supplied in this installation. I do not assume
that the reference Python script and the binary tool have the same implementation. The rule in `~/src/orbkit-dev/obj/exp-host/CMakeFiles/exp_host.dir/build.make`
confirms `create-fself-macos`, the input `exp_host`, the outputs `exp_host.oelf` and `eboot.bin`,
PAID `0x3800000000000011`.

**MEASURED, reading our own artefact:** the header and all eight container entries of
`~/src/orbkit-dev/obj/exp-host/eboot.bin` were read again with `struct` in Python,
without running the file. Size 787776 B, SHA-256
`072fe9765d84e9df4761a9702c7a56efd5b7567d2475e37d8e0d07af84e39d0e`.
Below are descriptions of fields and numerical values, without byte fragments. Agreement of the whole segments
with `.oelf` is an earlier measurement from S98.17, not a new runtime test.

S05 distinguishes a reading of the entry contract from a measurement of initialisation in the VM; I do not present
either as a new console measurement. The console handles come from
[`dynlib_list.expected`](../../tests/experiments/dynlib_list.expected).
No Sony modules or orbdata were read in this session; only the pin
`contracts/orbdata.lock` (`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`) was read. Any further
verification of orbdata must use only `git show` of this revision, never the working tree.

`bd prime` and `bd show op-s98.1` reported that the local Dolt is unavailable:
`openat LOCK: operation not permitted`; `bd show` additionally reported an unavailable gate file
in the shared checkout. The task status was not changed. No build, VM tests,
`tools/check.sh`, network or console contact was performed. No binaries or copies of modules were created.

## 2. Layout of the fake SELF and its validation

### 2.1. Headers and entries

Fields are little-endian. The main header is 0x20 B; the table starts directly after it.

| Offset | Field | Size | Own `eboot.bin` |
|---|---|---:|---|
| 0x00 | magic | u32 | `0x1d3d154f` |
| 0x04 | version | u8 | 0 |
| 0x05 | mode | u8 | 1 |
| 0x06 | endian | u8 | 1 |
| 0x07 | attributes | u8 | 0x12 |
| 0x08 | key_type | u32 | 0x101 |
| 0x0c | header_size | u16 | 0x400 |
| 0x0e | meta_size | u16 | 0x3d0 |
| 0x10 | file_size | u64 | 787776 |
| 0x18 | num_entries | u16 | 8 |
| 0x1a | flags | u16 | 0x22 |
| 0x1c | reserved | u32 | 0 |

Each table entry is 0x20 B: `properties` u64 at +0, `offset` u64 at +8,
`filesz` u64 at +0x10, `memsz` u64 at +0x18. **The `memsz` of a SELF entry describes the container data,
not the BSS size from the ELF.** In this profile `filesz == memsz == p_filesz` of the data entry.

`properties`: bit 0 order, 1 encrypted, 2 signed, 3 compressed; bits 8–10 window bits,
11 has_blocks, 12–15 exponent of the block size relative to 4 KiB, 16 has_digests,
17 has_extents; bits 20–35 index. For data the index points to a PHDR; for metadata
the reference script writes the number of the associated SELF data entry. One must not interpret
the index of the metadata as a PHDR index, nor bit 20 alone as an independent flag of the entry type.
In this file there are four pairs: signed+digests metadata and signed+blocks data, blocks of 16 KiB,
without encryption, compression and extents. Unknown combinations are rejected.

| Metadata / data entry | Metadata offset / size | Data PHDR | SELF data offset | Data filesz |
|---|---|---:|---:|---:|
| 0 / 1 | 0x7d0 / 0x540 | 0, LOAD RX | 0xd10 | 0xa8000 |
| 2 / 3 | 0xa8d10 / 0x60 | 1, SCE_RELRO | 0xa8d70 | 0xc000 |
| 4 / 5 | 0xb4d70 / 0x20 | 2, LOAD RW | 0xb4d90 | 0x750 |
| 6 / 7 | 0xb54e0 / 0x60 | 9, DYNLIBDATA | 0xb5540 | 0xb000 |

The ELF starts at `E = 0x20 + num_entries * 0x20`, here 0x120. Its header is 0x40 B,
`e_phoff=0x40`, `e_phentsize=0x38`, `e_phnum=10`, `e_type=0xfe10`, `e_entry=0x6f168`.
This is a copy of the headers, **not the whole ELF appended after the prefix**. The virtual offsets of the ELF for the four
data segments are 0x4000, 0xac000, 0xb8000 and 0x10bba8, respectively.

After the headers, aligned to 16 B, lies the extended info of 0x40 B:
PAID u64, ptype u64, app_version u64, fw_version u64, digest 32 B. Here the offset is 0x390,
ptype 1 (fake), versions 0. The next NPDRM control block is 0x30 B, so the end is 0x400.
The script further reserves 0x50 B of metadata per entry, a footer of 0x50 B and a signature of 0x100 B:
`meta_size = num_entries * 0x50 + 0x50 + 0x100`, here 0x3d0. The data starts after
`header_size + meta_size = 0x7d0`; the payloads and the segment metadata have separate ranges from the table.
The digest, signature, PAID and control block are neither verification of origin nor a source of permissions.

### 2.2. Validation before use

The proposed first profile is exactly the explicit fake SELF of the above OpenOrbis family.
Supporting further variants requires separate own fixtures; we do not loosen validation
on the basis of the file name. Design limits, not a Sony measurement: at most 64 PHDRs and 128 SELF
entries (two entries per PHDR), a logical file range of the ELF at most 1 GiB. We keep the existing
limits for dynlib, symbols, relocations, TLS and the mapped image.

1. `VOP_GETATTR`: a regular file, a non-negative size, at least 0x20 B. Every read must
   return the whole requested range; a short read/truncation does not become zeros. `file_size`
   must equal the real size; we do not allocate a buffer of that size.
2. For every physical range `(off, len)` first `off <= size`, then
   `len <= size - off`; before conversion check `off_t`, `size_t` and the length limit of a
   single read. Multiplications, sums and alignments are computed only after the overflow check.
3. Check the header profile, reserved fields, the number of entries and the whole table range. `E`, the ELF header,
   `e_phoff + e_phnum * e_phentsize`, the aligned extended info and the control block must fit in
   `header_size`. For the first profile require a layout and sizes consistent with the formulas in 2.1;
   `header_size + meta_size` must fit in the file. The footer and signature
   remain uninterpreted, but their range may not go beyond the declared metadata.
4. ELF64 LE AMD64, current ELF versions and header sizes; exec only FE00/FE10
   with PROCPARAM, module FE18. Read the PHDRs from the vnode, without assuming that everything fits
   in the first page of `image_header`. Do not follow `e_shoff`, do not read sections or debug data;
   their offsets are not an input to any loader operation.
5. Every SELF entry, including metadata: a check of the physical range, 16 B alignment, no collision
   with the main header/metadata and other non-empty entries. Explicit data:
   `filesz == memsz`; the size must correspond to the PHDR. Metadata: a correct association with one
   data entry and a size of `0x20 * ceil(p_filesz / 0x4000)` without overflow.
   Do not scan the payload for an ELF magic.
6. Data: the PHDR index in range, without duplicates; exactly one provider for every
   non-empty LOAD/RELRO/DYNLIBDATA required by this profile. Other standalone segments of the
   container (e.g. COMMENT/VERSION), extents, compression, unknown bits: in the first profile `ENOEXEC`. Empty
   segments do not require a read, their offsets must still be within the limit of the
   logical file; they must not be used to extend the range or the allocation.
7. Every non-empty PHDR range must have coverage in the logical ELF view: its own data entry
   or an unambiguous subrange of a delivered segment. PROCPARAM, TLS, INTERP, EH_FRAME
   may overlap a parent segment; that is not a duplicate of a SELF entry. `PT_DYNAMIC`
   may lie in DYNLIBDATA outside the LOAD. A lack of coverage, an overflow or an ambiguity
   is `ENOEXEC`. Do not compare the ELF `p_offset` with the physical size of the SELF: these are different axes.
8. The hardened parser still applies: LOAD/RELRO on 16 KiB boundaries in the **ELF** and VA,
   disjoint after rounding, `p_filesz <= p_memsz`, correct VA ranges after adding the base,
   parameters/TLS in the mapping, tables in DYNLIBDATA. The offset of SELF data, e.g. 0xd10,
   need not be aligned to 16 KiB. The entry of both objects being started must lie
   in an executable segment; check the addition of the base before comparison.

A recognised container with an encrypted or retail profile is refused with **`ENOEXEC`**, with the diagnostic
`encrypted SELF is unsupported` or `unsupported SELF profile`. We do not attempt decryption,
an external helper or a fallback to a native ELF. `EAUTH` would suggest a signature verification that
was carried out, which does not happen here. A damaged header of a recognised SELF also gives
`ENOEXEC`; only the absence of the magic of a supported format allows the activator to return −1.
The original I/O error must be kept; VFS errors (e.g. `EACCES`, `ENOENT`) are not format errors.

### 2.3. Where we unpack

| Variant | Mechanism and cost | Consequence |
|---|---|---|
| Kernel — recommended | `imgact_sce` recognises the container, a limited reader in `compat/sce` translates the loader's reads from ELF offsets to the vnode | `execve` of the unchanged `eboot.bin`; the new parser surface requires the validation above and a correction of chapter 04 |
| Host tool before installation | The host parser checks the same ranges, reconstructs the headers and segments under `p_offset` into a plain ELF, removes unreconstructed references to sections | A smaller kernel, compatibility with today's chapter 04; the file that runs is the converted one, so it does not count as a direct exec of the original SELF |

The kernel does not create a temporary file, a new vnode or a full `.oelf` buffer. It has a small,
immutable description of the source: the headers, a limited table of ranges and the vnode. For a plain ELF the read
is direct; for a SELF a request from the PHDR range `j` goes to
`self_entry.offset + (elf_offset - phdr[j].p_offset)`. The headers have their own range in the container.
The reader supports only covered ranges and refuses to read holes. The same description must serve
LOAD, DYNAMIC and DYNLIBDATA; the shifting of the header in `imgact_sce` alone is not enough.
This is a local change to the read source of `sce_dynlib_load`, without a new FreeBSD hook (ADR-010).
594 may use the same reader for an allowed module profile; it does not get a looser
parser. Sony files in part B remain decrypted ELFs outside the repository.

## 3. Exec through libkernel

### 3.1. Choice of image and the guest path

The first Orbis profile: a **dynamic** executable (DYNAMIC and DYNLIBDATA present) always loads
`/system/common/lib/libkernel.sprx`. The absence of one of these two segments is an error,
not a switch to static mode. Both absent: keep the current path for static own
images `tests/orbis/images`, `AT_BASE=0`, RIP=`AT_ENTRY`. Do not introduce a global tunable
that bypasses libkernel for a dynamic image. `PT_INTERP` from OpenOrbis does not select
`/libexec/ld-elf.so.1`; that is not a contract of the FreeBSD rtld.

The path means a **file in the guest**, delivered to the local image by the supervisor.
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib` is only a host source for part B,
never a path hard-coded in the kernel. We use `namei`/`vn_open_vnode` as
`sce_dynlib_load_path`, with the current root/jail and credentials. An absolute path is relative
to the process root; one must not bypass the jail or go to the host. VREG, readability and the absence of
`MNT_NOEXEC` are checked before opening, symmetrically to 594. Do not select libkernel from argv,
an environment variable, INTERP or the directory of the executable.

The first image B should be unsandboxed (`585=0`, consistent behaviour of 602 as a separate
task M3), with libraries under `/system/common/lib`. For a jail/sandbox the supervisor exposes this
same directory **inside** its root; if later 585/602 announce a randomised path,
`/<word>/common/lib` must point to the same set, and the search for needed must use the same
process configuration. The kernel does not guess the word and does not ask userspace during exec. The lack of
a fixed alias means a path error; the full creation of a sandbox does not belong to this task.

### 3.2. Objects and handles

We load the executable first (`is_exec=true`), then libkernel (`is_exec=false`, FE18).
We do not relocate in exec and we do not call init. Both dynamic objects remain `pending`
until the first 599. The shared table contains them in the order `[executable, libkernel]`.
598 still points to the PROCPARAM of the executable; 608/649 for libkernel describe its own segments
and MODULEPARAM. The TLS index is independent of the handle — we do not write the number 8193 into the DTV.

Console: `dynlib_list.expected` shows `eboot.bin` h=0, **`libkernel_sys.sprx` h=8193**,
then libc h=2. This is a system process; it does not prove the name of the variant or the whole numbering of a game.
S05 used the application `libkernel.sprx`. I recommend 8193 as an explicitly reserved handle of the
libkernel role also for this application profile, with confirmation of the variant by the supervisor.
We do not derive from 8193 a general rule for encoding handles, nor do we copy the console refs=3.

The loader needs an explicit role of the exec-libkernel object, instead of "the first ordinary module + a change of
handle after publication". The ordinary allocator still starts from 1 and skips 0 and 8193, checks
collision and overflow; we do not shift all subsequent handles to 8194. Within the limits of the
current 256 objects the numbers still do not correspond to the full console numbering.
Libkernel remains pinned by exec: 595 may not withdraw the last reference of this role
(proposal `EBUSY`, a local policy to be approved, not a Sony measurement).

A needed `libkernel` must find the already loaded provider by MODULE_INFO; one must not open a
second copy because of the name `libkernel.prx`, `.sprx` or another spelling of the path. An explicit 594 of the
same libkernel should also return this object, and not create a second runtime/TLS.
The resolution of versions MODULE_INFO/IMPORT_LIB for general modules remains a gap of dynlib;
do not extend the libkernel alias to any module with a similar name.

### 3.3. Order, locks and the exec error

1. With `imgp->vp` locked, recognise and validate the source/headers, prepare limited copies of the metadata.
   Where possible, detect format errors before destroying the old VM.
   Do not hold pointers to `image_header` as the headers of the unpacked ELF.
2. Release the executable lock before `exec_new_vmspace(imgp, sv)`, as now. This call invokes the **old**
   `sv_onexec_old`, which frees the previous `p_emuldata`. Do not set `p_sysent=sv` before it:
   the old personality must perform its cleanup.
3. New `sce_proc_get`, then `sx_xlock(sp)`, then re-lock the executable vnode. Map the executable with the existing
   `sce_dynlib_load`, check the entry. Release its vnode lock before `namei` of libkernel; do not hold
   two vnodes during the lookup of the second file. Under `sp->lock` open/map/close libkernel through the common VFS path, check
   the entry, select the final RIP and auxv. On exit restore the `imgp->vp` lock required by exec.
4. Release `sp->lock`; **set `p_sysent=sv` before `exec_map_stack`**. This preserves the fix of
   op-s98.14: the stack and the shared page come from the Sony sysvec, also after exec from a native shell.
   Then `exec_map_stack`, then `sce_fixed_stack`, only later the standard copying of
   argv/envp/auxv and `exec_setregs`. Do not add `MAP_ASLR_STACK` or our own stack fixup.
5. Publish `imgp->auxargs`, `entry_addr`, the brand and the other results only after the success of
   loading and of the stack. `imgp->interpreted=0`: we do not run a second exec of an interpreter.

The source description is released on every path; the durable data needed by dynlib are already a copy
of the object. The vnode references, pn_buf and the libkernel opens must be balanced also on a
read error. The original vnode of the executable remains owned by `kern_exec`.

Before `exec_new_vmspace` an error leaves the previous program. After it we do not promise a return
to the shell in the same process: `vmspace_destroyed` triggers the native path of a fatal
exec error. The local rollback removes all objects and their reservations of the new exec under sx
(the existing `sce_dynlib_unload_after(..., NULL)`), frees the table after releasing sx, and the metadata
and unpublished auxargs. The stack/shared page and the whole new VM are cleaned up by the failed-exec path.
Do not restore the old `p_sysent` after the old VM has been destroyed; the table cleanup must be explicit,
because on some errors `p_sysent` still points to the old personality. `sce_proc_free` must be
safe with a later `sv_onexit`; do not free the same memory twice.
A missing libkernel gives `ENOENT`, noexec/file type `EACCES`, bad format/entry `ENOEXEC`, no VM
`ENOMEM`; do not replace them with success or with a direct start of the application.

### 3.4. Registers, auxv and the fixed stack

We do not build the stack by hand: the native `exec_copyout_strings`, the ELF fixup and the amd64 `exec_setregs`
already provide `argc`, `argv[]`, NULL, `envp[]`, NULL, pairs of auxv terminated by `AT_NULL`.
`%rdi` points to `ap` with `argc`; libkernel organises its own frames itself. We do not call its
`e_entry` as an ordinary C function.

| Field | Dynamic exec | Basis |
|---|---|---|
| RIP / `imgp->entry_addr` | `libkernel.base + libkernel.e_entry` | S05, VM run; not `DT_INIT` |
| `%rdi` | pointer to `argc` in the initial stack | S05 and the native `exec_setregs` |
| `aa->entry` / `AT_ENTRY` (9) | `exec.base + exec.e_entry`, non-zero | the only auxv field used directly by the libkernel entry according to the S05 reading |
| `aa->base` / `AT_BASE` (7) | load bias of libkernel, not its entry and not the executable | S05 prototype |
| `AT_PAGESZ`, `AT_PAGESIZES` | 16384; table with 16 KiB in first place | current Orbis/S07 adapter |
| `AT_PHENT`, `AT_PHNUM`, flags | executable, not libkernel | native ELF contract |
| `AT_PHDR` | real address of the PHDR, if the table is in a LOAD; otherwise 0 as today | do not write the SELF offset or a kernel address; a separate PHDR mapping is not a requirement of the S05 entry |
| `AT_USRSTACKBASE` | current Sony `vm_stacktop`, aligned to 16 KiB | op-s98.14 |
| `AT_USRSTACKLIM` | monotonic view of the limit from `orbis_copyout_auxargs` | min(limit, 2 MiB), down to 16 KiB |
| `AT_STACKPROT` (23) | RW, currently 3 | do not remove/zero to get around musl |

S05: a missing/zero `AT_ENTRY` aborts initialisation; the first operation of libkernel is 599,
so its entry must reach the syscall without any prior relocations. After init libkernel jumps
to `AT_ENTRY` with the same `%rdi=ap` and `%rsi=cleanup` belonging to libkernel. The kernel
does not set `%rsi` to the target cleanup and does not perform this jump for libkernel.

The fixed stack of op-s98.14 remains one mapping of **2 MiB RW without GROWS_DOWN**, with a
16 KiB guard below it. Keep `kern_mmap_racct_check`, the RACCT_STACK/VMEM charges, the exclusive insertion
under the map lock and `vm_ssize`; do not replace it with `vm_map_fixed`, which could delete the image.
Keep the current shared page, AT_TIMEKEEP, no stack ASLR and the view of RLIMIT_STACK. This is not
the task of changing the top to the console's 0x7eeffc000.

Limitation: S98.17 showed that the static musl of this particular OpenOrbis interprets a
non-zero auxv type 23 as a secure start and calls `poll(209)`. S05 proves the compatibility of the stack
with the entry of libkernel/orbsdk, **not** the full compatibility of all auxv types with OpenOrbis musl.
Recommendation for the first B: keep auxv and separately deliver a correct 209 and fd 0–2/devfs
null (M3), instead of removing AT_STACKPROT. The full table of Sony's auxv remains a research question.
op-s98.1 alone does not promise that this host reaches `main`.

## 4. What 599 must do (blocker 3a)

Today's `sys_dynlib_process_needed_and_relocate` calls `sce_load_needed` only for
handle 0. If the executable needs a libkernel already present from exec, the module lookup
skips the recursion and the dependencies of libkernel are not visited. Adding the mapping
of libkernel alone does not fix 599.

In `op-s98.2` one needs a graph pass from **all roots from exec** and the newly
discovered objects, with the marks unvisited/in progress/ready. An object already present in the table
also needs its needed list visited; an edge to "in progress" closes a cycle without a second
load. The acceptable implementation is a limited queue over the table instead of recursion;
a limit of 256 objects and validation of names without `/` and `..` apply. For the first pass
keep a deterministic insertion order: exec, libkernel, then the discovered modules
in the order of needed. Do not call it Sony's proven topological order.

First close the whole graph, then relocate all `pending` objects (including both roots).
S05 points to libc and GnmDriver and further dependencies of libkernel; S98.17 describes ten
objects together with the executable. Do not hard-code these ten names: read the needed modules
from the tables, reusing the objects already present. The real 592/608 should then show
the whole set, and the relocations of libkernel may point to exports of libc.

Success of 599: all roots and dependencies relocated, `pending` cleared. Subsequent 599 calls
do not load a second copy, do not repeat relocations, do not increase refs and do not call init.
Init/TLS and the later 596 are performed by libkernel, in line with S04/S05. The current relocation types
cover the set of this experiment; the lack of COPY in S98.17 does not require an extension of 596 in this task.

An error in 599 keeps the current hardening principle: partly written GOTs may point to newly
loaded modules, so **do not apply a rollback of 594** that unmaps only the new objects.
Keep the mappings until exit, clear `pending`, persist the state of the failed start; a later
599 must return the remembered error, instead of quietly trying the partial graph again.
594 still may not bind to unrelocated objects or hand out their handles; the existing isolation of
`pending`/`relocated` must remain. After an error in 599 libkernel ends the start with a trap,
which S05 saw as SIGBUS. Everything is freed on exit. This is a different transaction boundary from
the **rollback of exec before entry into userspace**, where no new object may yet execute code.

`op-s98.6` settles the unresolved GLOBAL and WEAK, the versions of the providers and the diagnostics of NID,
library and module. S98.17 found ten strong libc imports without an export in libkernel;
the S05 prototype bound them to zero. **We do not carry this stub over into this project.** For the
decision of .6 we keep today's `ENOENT`; the first B may correctly end on this blocker.

## 5. Test design and handover of part B

### 5.1. Own images in `tests/orbis`

The extension of `build.py` is to generate from our sources a small FE10 with procparam, an import and
a relocation, and an own FE18 under the guest name `libkernel.sprx`. This is an explicit **test double**,
without Sony code: the entry writes a marker before 599, checks the stack/auxv, calls 599
and jumps to AT_ENTRY. The path before 599 must be PIC, without GOT/relocations. The executable checks the marker
and its own relocated pointer, so the test detects a direct start of the application.
The double must not be installed into image B with the real libkernel.

The fake SELF is built during the build from this ELF according to the explicit profile 2.1; the fixture is the generator
and the sources, not a saved binary blob. It is worth adding a variant created by a local OpenOrbis
create-fself, when the SDK is available, and comparing the description of the ranges independently. The generator should
place data at offsets other than `E + p_offset`, take into account the unmapped DYNLIBDATA
from DYNAMIC and the PROCPARAM subsegment, so that a faulty "strip the prefix" parser does not pass the test.
Encryption in the test means setting the flag in **our own** container, without a retail file.

| Group | Check |
|---|---|
| Entry | Plain OELF and fake SELF give the same AT_ENTRY, a separate RIP in the double, AT_BASE of its base; the native PT_INTERP is not run |
| Stack | argc/argv/envp with several arguments and an environment, terminators, `%rdi=ap`, AT_NULL; the static variant has AT_BASE=0 and works without libkernel |
| Dynlib | Before 599 `[0,8193]`; after 599 a dependency needed only by the double, a cycle of two own modules, exports and RELATIVE/JUMP_SLOT; a second 599 without change of list/refs/values |
| Role handling | 598 executable; 608/649 libkernel; no second copy of libkernel with needed/594; 595 does not withdraw the role pinned by exec |
| VFS errors | Missing libkernel, directory/FIFO/device, noexec, no read permission; a library syntactically correct but with an entry outside X; no fallback to the application |
| Rollback | Repeated error after mapping the executable and after libkernel, no growth of the `sce_dynlib` allocations after exit; low RLIMIT_AS and stack errors; the native shell still works |
| Path root | Two isolated root/jail with their own different doubles, and no libkernel inside one root; a file outside it must not be chosen |
| Regression | pages/boundaries, 16 KiB guard, 2 MiB RW stack, small/large limits and external setrlimit, native boundaries, Orbis systrace and the return exec of a native ELF |

The existing `dynlib_test` itself runs `s04_rtld()` with init/TLS. After adding the entry through the double,
one must settle **one** owner of init/TLS in this test: the minimal double handles only
599 and the jump, and the existing test still does init/TLS; a test of a repeated 599 is then deliberate.
Do not call init twice. Update the expected number of objects and `dynlib_oracle.py` for the additional
8193; do not remove the assertions about init called once or about TLS. Static images in `images/` still
check the independent path without libkernel. The code of the new tests and of the loader: English, C style(9).

### 5.2. Negative SELF fixtures

Each case is created by changing one field of our own container and must check the errno
and the reason for the refusal, not merely a non-zero exit of the shell. A native small launcher with pipe/wait
distinguishes `execve=-1, ENOEXEC` before the destruction of the VM from a fatal error after this boundary.
The parser tests should reach the refusal already in the preflight.

- Truncation of the header, table, ELF, PHDR, extended info, metadata and the last payload;
  `file_size` smaller/larger than the file, zero and over-limit num_entries/e_phnum.
- `offset` close to UINT64_MAX, a wrapping sum offset+size, a wrapping multiplication/align;
  header/metadata sizes beyond EOF or overlapping the table, an incorrect ELF entry size.
- Wrong endian/version/key/profile/reserved, encrypted/compressed/extents and unknown flags;
  a retail ptype despite explicit data → ENOEXEC, without attempts at decryption.
- PHDR index beyond the end, a duplicate provider, a missing provider, metadata pointing to the wrong entry,
  overlapping payloads, a payload in the header, `filesz != memsz` and a mismatch with p_filesz.
- PHDR without coverage or a subsegment running one byte past its parent; DYNAMIC outside DYNLIBDATA;
  an impermissible file/VA overflow, filesz>memsz, a collision of 16 KiB pages, entry outside X.

The added checks of `run.py` should still use DTrace run separately with a PID/name filter,
as in S17; `dtrace -c`/`truss` do not support this ABI. For 599 an observation of the entry and the errno
is required, and for the rollback a comparison of memory after the finished processes. The host parser test alone does not
replace the refusal of the kernel. Here these tests are only a design; they have not been written or run.

### 5.3. Part B — performed by the supervisor

After acceptance of the design and a separate implementation the supervisor builds the kernel and runs the extended
`tests/orbis/run.py` with its own double. Then it creates a **separate local** staging/image/log
outside the repo, without the double, with the real decrypted 11.00 modules from the indicated store.
The store remains read-only; copies into the private guest image do not go into git.
The existing `IMAGE_EXTRA` mechanism in `tools/build/mkimage.sh` allows delivering directories;
a separate driver modelled on `run_s05.py` described in S05 is needed, which this branch does not have.
I do not present the nonexistent option `run.py --exe` as a ready command.

Layout B: `/system/common/lib` with a local set of modules, the own unchanged `eboot.bin`
under `/app0`, a writable `/data`, `/data/opexp.cfg` selecting `hello601`, the needed devfs
and a consistent unsandboxed profile. Diagnostically first the `.oelf`, then mandatorily the original fake SELF; both should give
the same sequence of entry/599. Do not call the `.oelf` alone a pass of SELF.

The supervisor collects separately: the refusal of the parser/exec; the base and entry of each root; the RIP of the entry,
AT_ENTRY/AT_BASE; the first 599, the module graph and the first unresolved relocation; the stage after 599;
the jump to the executable; only then init/musl/main/configuration and the six lines of hello601.
Compare the list with the roles 0/8193 and the actual libkernel variant, without expecting all 33
modules of the system process from the console. The logs contain descriptions of events, errno, names/NID and addresses,
without dumps, listings or bytes of Sony modules. A full hello also requires .6 and the blockers of M3;
a controlled stop on `ENOENT` in 599 is a diagnostic result, not a success of the whole.

## 6. Risks, supervisor decisions and proposed sentences for 04/14

The largest risks: a wrong mixing of ELF/SELF offsets; a too-wide parser accepting unsupported properties;
reversing the order of sx/vnode; a leak of the table after exec from a native
process; omitting the dependencies of the existing libkernel; a second copy of the runtime; a change of the stack
of op-s98.14; over-interpretation of the system measurement of handles and of the collision of auxv type 23.
Copying of anonymous segments remains the existing mechanism; COW, full unload,
ASLR and general versioning are not conditions for realising this design.

Decisions to be approved before implementation:

1. Adopt a limited kernel parser with profile 2.2 and ENOEXEC for retail SELF, which requires
   removing the present absolute exclusion of SELF from chapter 04; the installation alternative
   requires accepting that a direct exec of the original container is outside the criterion of this iteration.
2. Adopt the application `/system/common/lib/libkernel.sprx`, handle 8193 as an exec role, and the
   refusal of the last 595 with EBUSY; confirm whether the system variant is to remain outside M2.
3. Adopt the static exception without libkernel, a common resolver of paths relative to the process root,
   and the unsandboxed profile of the first B. A full randomised sandbox requires joint work of M3.
4. Include blocker 3a in the work of `op-s98.2` before evaluating the entry with the real libkernel; the persisted
   error of 599 and the ban on retrying a partial start are a local design, not a measured Sony semantics.
5. Leave the unresolved policy in `op-s98.6`; do not make the completion of the entry design itself depend on hello. Keep the current auxv in the first B and resolve 209/fd in M3;
   the target full auxv contract still requires proof.

**Only proposed sentences for the supervisor, without editing the architecture:**

- Chapter 04, format: "The loader accepts a decrypted ELF and a limited, explicit profile of the
  OpenOrbis fake SELF; it translates segment ranges from the vnode, does not decrypt retail SELF
  and rejects them with ENOEXEC."
- Chapter 04, start: "A dynamic Orbis exec maps the executable and the application libkernel
  from the system directory inside the process root; it starts at the e_entry of libkernel,
  with AT_ENTRY of the executable and AT_BASE of libkernel. A static image without dynamic tables
  keeps the direct entry."
- Chapter 04, dynlib: "Both objects from exec are roots of the first 599; the kernel closes
  the dependencies before relocation, libkernel performs init/TLS. A separate policy for
  unresolved imports does not follow from the historical binding to zero in the S05 prototype."
- Chapter 04, stack: "Setting Sony's p_sysent precedes exec_map_stack, and the fixed
  2 MiB RW stack with a 16 KiB guard is created before the native copying of arguments and auxv."
- Chapter 14: "The image source layer (ELF or an explicit container) is separate from the choice
  of the PS4/PS5 format per image. The OpenOrbis fake SELF profile and handle 8193 are findings
  of the Orbis design; they do not prove container support, the libkernel variant or the Prospero numbering."
- Chapter 14: "Prospero may use the same exec cycle and cleanup boundaries after measuring
  its own entry contract; this design does not add a PS5 format parser or its sysvec."

## 7. Implementation of op-s98.1 — 2026-10-19

The decisions of the owner and the supervisor were implemented: a limited kernel parser exclusively for the explicit
OpenOrbis fake SELF, the application `/system/common/lib/libkernel.sprx` with the exec role and handle
8193, `EBUSY` for the last 595 of this role, and the static exception. The scope of 3a covers
closing the dependencies of both roots before relocation, needed for the dynlib regression and the first
entry of B. Further graph work belongs to `op-s98.2`; unresolved remains in `op-s98.6`.
`docs/architecture`, the ADRs, auxv beyond the required `AT_BASE`, the native exec and the paths of native
processes were not changed. No decryption and no cryptographic authorisation code was added.

### 7.1. Reader and the exec cycle

`sce_image.{c,h}` keeps a limited description of the source, a copy of the ELF and at most 64 PHDRs,
without reconstructing the file and without a buffer of the container size. It reads the headers from the locked
vnode with a text reference for the whole read interval. It checks the size of the VREG, the completeness of the read, the profile, the exact file size, the table limits,
the header/meta formulas, the fake ptype, the properties and the links of the metadata/data pairs, alignment,
disjointness of the physical and logical ranges, and the PHDR coverage. A separate view of the headers
serves PHDRs outside the payloads; when a LOAD contains the headers, its read uses the payload.
The container's `PT_DYNAMIC` must be a subrange of DYNLIBDATA. The logical SELF offsets have a
limit of 1 GiB, and every physical read checks the range, `off_t` and the length limit of `vn_rdwr`.

A recognised SELF is checked before `exec_new_vmspace`; errors in the tables and encryption return
to the old program with `ENOEXEC`. The common ELF/SELF preflight also checks `p_filesz <= p_memsz`,
alignment and disjointness of the virtual pages, the VA range, the span limit and the entry of the executable
in the first LOAD X (without rounding the end of the text). The parser of the dynamic tables still works
after mapping; the comment does not promise a preflight of all format errors. The lack of a magic does not allow a search for an ELF inside the file.
Encrypted and retail/unsupported profiles have named logs, respectively
`encrypted SELF is unsupported` and `unsupported SELF profile`. I/O and VFS errors keep their errno.
The loader uses the same reader again for LOAD, DYNAMIC and DYNLIBDATA, also for 594.

`imgact_sce`, after mapping the dynamic executable, releases its vnode before opening
libkernel through the common `sce_dynlib_load_path`. `namei` works with the credentials and the root/jail
of the current process; `kern_exec` holds its own reference `imgp->textset` from
`exec_check_permissions` until the end of exec, also through the vnode unlocks. The
594/needed/libkernel path symmetrically performs `VOP_SET_TEXT` before the first read and
`VOP_UNSET_TEXT_CHECKED` after the last (also after a loader error); a failed SET does not perform UNSET.
The existing shared RW writes/mappings exclude SET via `ETXTBSY`. The copied anonymous mappings of modules do not need a text reference after the reads are finished; before open VREG and noexec are checked. Both objects remain pending,
RIP points to the entry of libkernel, `AT_ENTRY` is still the executable, and `AT_BASE` the base of libkernel.
Both entries must lie in the text. An image without DYNAMIC and DYNLIBDATA keeps the direct
start; the absence of only one table is an error. The libkernel role has its own allocation 8193; ordinary
handles still start from 1, skip the reservation and have overflow/collision control.
Needed finds the existing MODULE_INFO `libkernel`; a 594 of another path with the same exact
identity returns the pinned object after rejecting the temporary mapping of a second copy.

On an error after the VM swap the new table and reservations are explicitly removed under sx, keeping the
order of sx/vnode; the vnode of the executable returns with the lock required by exec. There is no promise
of a return to the old program after this boundary. `sce_fixed_stack` was not changed: it remains
2 MiB RW, a 16 KiB guard, the RACCT accounting, and the setting of `p_sysent` only after the old
cleanup but before `exec_map_stack` (op-s98.14).

599 walks the table in insertion order, including the newly appended objects, and visits the
needed of each pending object once. The existing libkernel no longer skips its dependencies;
cycles close by reusing objects instead of recursion. Only after the graph is closed are the pending objects relocated. The result of the first 599 is durable: subsequent calls return
the same result, without repeating a partial start. A failure leaves the mappings until exit,
disables pending and keeps the isolation of 594 from unrelocated objects.

### 7.2. Generated fixtures and guest assertions

`tests/orbis/build.py` generates everything from the sources of this repository. Git contains no
binary fixtures, Sony files or fragments of them. The built ELFs `syscalls`, `dynlib_test` and
`testmod.prx` receive containers with separate copies of the headers, pairs of metadata/data
and payload offsets other than `E + p_offset`. The dynamic fixture contains an unmapped
DYNLIBDATA/DYNAMIC and a PROCPARAM subsegment. The manifest `payloads.json` lists the valid
and refused files, so the runner does not maintain a second list of negative cases.

29 negative variants are produced. To the existing cases were added a duplicate,
an index beyond the PHDR and a missing provider, a logical collision, a PHDR without coverage, DYNAMIC outside DYNLIBDATA,
a physical misalignment, filesz above memsz, a VA collision and an entry outside the text. Truncation of the table
and of the payload keeps `file_size == actual size`; the bounded table is checked
before the header envelope, so the case hits the table check. A segment-size change alters both
filesz/memsz fields of the entry, keeping their equality, and only then does it not match the PHDR.
Removing a provider rebuilds the correct envelope and the metadata/data pairs. The encrypted flag
changes only our own container, not a retail SELF.

The manifest assigns each file the expected reason for refusal. `run.py` requires ENOEXEC and the matching
kernel log with the PID of the current caller; an incorrect magic requires no refusal by the SCE
parser (fallthrough of the activators). The interval between series takes the log limit into account. The native
`exec_errno_native` repeats 32 direct execve calls in the same live process. After each it checks its own
`kern.proc.vmmap` (the full start/end/prot/flags/type) and `kern.sce.proc_state == 0`.
A new read-only sysctl shows only the state of the caller: the bit of the Sony sysvec and the bit of the presence of p_emuldata,
without pointers. At the end it compares the InUse of `sce_dynlib` with the initial one, summing the allocation counts
minus the frees of all CPUs from `kern.malloc_stats`, as vmstat does. The statistics buffer is
allocated once, before the VM snapshot, with a size obtained from the sysctl (MAXCPU may be 1024).
The static ELF/SELF are run with libkernel temporarily moved aside and must have identical
stdout and status 0.

The own double `dynlib/libkernel.S` is installed in the test staging under the proper path,
and the own `bootdep.c` as `/system/common/lib/bootdep.sprx`. The double before 599 needs no
GOT: it reads the stack/auxv, checks AT_BASE, the list `[0,8193]`, the last 595 → EBUSY, and writes
the marker `self-entry: libkernel before 599`. After 599 it calls the import only of its dependency
bootdep, passes the cookie of the executable and jumps to AT_ENTRY. The executable additionally needs
`libkernel`, so the list after 599 must be `[0,8193,1,2]` without a second runtime copy.

`dynlib/main.c` checks the cookie, argc/argv/envp, AT_ENTRY/AT_BASE and the 16 KiB auxv, the idempotent
599, the 608/649 role, the 594 alias and refs/595. It still performs init/TLS itself, keeping the assertion
of a single init of the original testmod. An additional 594 of the own fake SELF testmod checks the common
reader and the working RELATIVE/JUMP_SLOT. The oracle takes the new objects into account without changing the numbering
of the ordinary modules. `run.py` requires the same set of correct assertions for ELF and SELF;
DTrace runs separately, with a name filter, and observes the entry and the errno of 599.

### 7.3. Host validation and handover to the supervisor

Performed without VM, network, console and `tools/check.sh`:

- `python3 tests/orbis/build.py --out /tmp/op-s98-self --ps4abi
  ~/src/orbis-ports/ps4-abi-console-run` — success; own modules, executable,
  launcher and all negative containers built.
- `python3 tools/contracts/contracts.py check` — success, 364 syscalls and 6 structures.
- Independent comparison of the payloads of the three valid containers with the ELF — identical data,
  different physical offsets; the oracle correctly computes six expected lines for four objects.
- Cross-compilation of 14 C units of the Orbis module by Clang 21 and relocatable link `ld.lld -r`
  to `/tmp/op-s98-kmod/orbis.ko` — success with the existing generated kernel headers.
  This is validation of the module's compilation, not a full build or a load test.
- `tools/build/build.sh kernel` — blocked by the sandbox; the default invocation stopped
  at `sysctl ... Operation not permitted`, and `JOBS=2` at the lack of write permission in the external FreeBSD
  tree during the check/application of the patches (`unable to create temporary file:
  Operation not permitted`). The permissions and the shared tree were not changed.

The supervisor performs the full build and the extended `tests/orbis/run.py`: only the VM can confirm
the kernel's errno, the absence of a leak, the real RIP/auxv, DTrace 599, init/TLS and the stack/native regression.
The root/symlink, libkernel refusal, rollback after mapping both roots and after a persistent
599 error scenarios added in round 2 are described below. Their execution in the VM remains the duty
of the supervisor; the host compilation is not a measurement of these behaviours.

Part B first run: a separate staging outside the repo, without the double and bootdep, an unsandboxed root,
the application libkernel and its dependencies in `/system/common/lib`. First the own `.oelf`,
then the original own fake SELF. The expected first proof is the entry of libkernel and the first
599; a possible unresolved `ENOENT` belongs to `.6`. No `main`/hello is promised before M3
(poll 209 and fd). The auxv remains present. Sony files may go only into the supervisor's private image
outside the repo, and the logs contain descriptions of events without bytes/dumps.

Beads is still unavailable because of `openat LOCK: operation not permitted` and the error of the
workspace gate; the task status must be updated by the supervisor. No commits, sync or push were performed.


### 7.4. Round 2 — fixes after an independent review

According to the handover to the supervisor, the previous VM gate passed 114 Orbis checks. In this round
no VM or `tools/check.sh` was run. The changes to the integration tests are ready for a new gate:

- A minimal chroot `/tmp/m2-root` contains only its own executable and its own root-probe variant of libkernel.
  The absolute symlink `/../../inside.sprx` must reach the double inside the root, print a separate marker
  and exit with 42 before 599. A symlink to `/tmp/m2-outside.sprx`, existing only outside, and the absence
  of libkernel in the chroot must each give ENOENT at lookup,
  without picking up an existing libkernel from the host root of the guest.
- The native launcher does 16 fork/exec/wait for each refusal after the VM swap, requires SIGABRT,
  preservation of its own native state, and an identical InUse after the children exit.
  A correct static executable under the name libkernel is rejected as "not a Sony module".
  Our own testmod as libkernel is rejected on identity after mapping the second root.
  An executable with an invalid STRTAB is rejected when parsing DYNAMIC after the first mapping.
  Each test requires a specific diagnostic of the stage; it does not accept a non-zero status alone.
- `fail-partial-reloc` has the first RELATIVE to its own RW slot, and a second relocation of an
  unsupported type. The failure-probe variant of libkernel works without GOT, requires ENOEXEC and
  the correct value of the first write, overwrites the slot with a sentinel, and then 32 times
  checks the persistent ENOEXEC and the unchanged slot, the list and refs of all four objects.
  The runner requires the marker, status 0, no growth of InUse after exit, and exactly 33 returns
  of 599 with errno 8 in DTrace. The original double is restored after the attempt.

Host validation of round 2:

- `python3 tests/orbis/build.py --out /tmp/op-s98-round2` — success, including the native helper,
  both double variants, the failure executable and 29 negative SELFs, built solely from our own sources.
- The temporary harness `/tmp/op-s98-reader-harness.py` compiles the current C code of `sce_image.c`
  with a VFS adapter to regular files. It confirmed the errno and the specific branch for all
  29 fixtures, the acceptance of three valid SELFs, and the agreement of the reads of every non-empty PHDR
  with its own source ELF. It does not emulate exec, the vnode locks or the FreeBSD VM.
- Cross-compilation of 14 C units of the module by Clang 21 and the link `ld.lld -r` to
  `/tmp/op-s98-round2-kmod/orbis.ko` — success, with the existing OPENPROSPERO headers.
- `python3 tools/contracts/contracts.py check` — success, 364 syscalls and 6 structures;
  syntax parsing of both Python files and `git diff --check` — success.

Sections 1–6 of the architecture and the design were not edited. No commits, sync,
network, console contact or reading of Sony data were performed. Beads still refuses access to Dolt
(`openat LOCK: operation not permitted`); the status of op-s98.1 is updated by the supervisor.

### 7.5. Round 3 — gate 408ce14 and the shared choice of text

The report `/tmp/op-s98.1-round2-orbis.log` and the full record
`/tmp/op-s98.1-round2-console.log` were read: the supervisor passed 128/130 checks.
The full record shows 16 refusals of `fail-after-exec` with the correct reason
`a table outside PT_SCE_DYNLIBDATA`, but with the absolute path
`/root/orbis/dynlib/fail-after-exec`. The assertion expected a relative path;
earlier logs of the wrong libkernel identity came from the previous scenario.
Now the attempt has an explicit setup in a separate root: restoration of the double with the
`libkernel` identity, installation of the faulty executable under `/app/fail-after-exec`, and a check of
both copy results. The helper prints the PID of each child; the runner requires the correct
reason and path for all 16 current PIDs, alongside SIGABRT and no leak.

`sce_image_text()` selects the first LOAD X, also an empty one, both in the preflight
and when determining the text range in the loader. It does not select a next segment
when the first cannot contain the entry. The new own ELF and fake SELF fixtures have
an empty LOAD X before the real text. The assertions require 32 direct ENOEXEC
without a change of VM/personality/InUse and `entry is outside the text segment` for the PID
of the helper; for the ELF they additionally check the shell status 126. The existing `badentry`
has the same requirements instead of expecting an error after the VM swap.

All reads of statuses and counters in `run.py` use separate, anchored
`name=value` lines. The remaining reads of stdout, klog and DTrace are anchored to the
format of the emitter; kernel diagnostics to the specific reason line. The searches for fragments
`rc=0`, `leak=...` and `reloc-log=...` have disappeared. The host tests of the parser
reject the echo of the command, reasons from the previous attempt, and an incomplete set of child PIDs.

Host validation of round 3:

- `python3 tests/orbis/build.py --out /tmp/op-s98-round3` — success.
- `python3 -m unittest discover -s tests/orbis -p test_run.py -v` — 5/5.
- Harness of the real C `sce_image.c` with a VFS adapter: 30 negative SELFs,
  three valid SELFs and reads of their PHDRs, `badentry` and the new ELF — expected results.
  The same new ELF and SELF are wrongly accepted by the preflight from HEAD before the fix.
- Cross-compilation of 14 C units from the module Makefile and link `ld.lld -r` to
  `/tmp/op-s98-round3-kmod/orbis.ko` — success, with the existing kernel headers
  and the standard FreeBSD `-Wno-pointer-sign`.
- Reproduction of the saved console responses, without VM: all 128 checks
  for which the record contains the required data still pass after adapting the result format
  of the helper. Four new/changed scenarios do not have a complete set of data
  in the old record; this is not a new runtime gate.
- `python3 tools/contracts/contracts.py check`, Python syntax parsing and
  `git diff --check` — success.

No VM, `tools/check.sh`, network or console was run. No Sony data was read,
the architecture was not edited and no commits were created. The new gate is run by the supervisor.
Beads still reports `openat LOCK: operation not permitted`; the status remains unchanged.
