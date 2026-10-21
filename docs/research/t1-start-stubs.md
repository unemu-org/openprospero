# T1: start-path stubs 532, 605 and 612 (op-gf6.11)

Scope: Orbis (PS4 11.00) processes only; native FreeBSD keeps 532 `wait6` and 605 `pdptrace`.
Before this change the PS4 host app (`eboot.bin`, gate group `title`) got `ENOSYS` from 532
`regmgr_call` (6 calls), 612 `get_proc_type_info` (7 calls) and 605 `workaround8849` (1 call) on
its start path (`docs/research/s98-17-eboot-blockers.md` sections 20-21). None of them was fatal,
but each made a library take an error path chosen by `ENOSYS`, not by the console's answer.

Evidence classes as in `docs/research/m3-authinfo.md`: **READ** (disassembly of the decrypted 11.00
modules, read-only, outside the repository; no Sony code or disassembly is reproduced here),
**MEASURED** (PS4 11.00 console), **ASSUMED**. Image hashes (SHA-256, from orbdata `core.json`):
libkernel `b3e13917…7c2f`, libSceSysmodule `43c456e0…5c23`, libSceRegMgr `ef1b035c…f298`.

## 532 `regmgr_call`

Number fact: `orbdata@f35563c2bf5f:measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x17f0]`
(export `7NwggrWJ5cA`, `__sys_regmgr_call`). The orbdata `core.json` record of that export lists the
call sites and the constant first argument: libSceRegMgr (one thin function per operation, ops
0x0-0x3a), a private copy of the same wrappers in libSceSysmodule and libSceLibcInternal (ops 0x18,
0x19, 0x1e), and libkernel (ops 0, 1, 2, 0x19, 0x30).

| What | Evidence |
|---|---|
| ABI `(int op, int id, int *result, void *value, size_t len)`, five registers | READ: every wrapper loads `edi` = op, `esi` = id, `rdx` = address of a local status word, `rcx` = value buffer, `r8d` = its length (libkernel 0x34d80, 0x34de0, 0x34e50, 0x34ec0, 0x360e0); `r9` is never set (orbdata `stub_calls`: `unchanged: [r9]`) |
| Status | READ: when the call returns 0 the wrapper returns the status word; when it fails it returns an SCE code made from errno (libkernel 0x14e50). No library compares the status with a particular code; only 0x800d0202 (NULL argument) and 0x800d0208 are produced in userspace (libkernel 0x36146 ff., the same in Sysmodule and libc) |
| A kernel function, not a service | READ: libSceRegMgr, libSceSysmodule, libc and libkernel issue 532 directly; no IPMI or socket is involved. The registry is kernel state on the PS4 |
| libkernel's own start read (0x2a17e-0x2a1c6) | READ: op 0x19, id 0, value `{u64 name hash 0x1be26343c3d71f40, u32 0, u32 out}` of 0x10 bytes. Status != 0 **or** value 0 → the default branch (0x2a247: no extra reservation); values 0x280, 0x800, 0x1400 select carve-outs of the address space (0x2a1cc, 0x2a28c, 0x2a2d2). A devkit memory setting by its shape. Not reached in the title run below (no log line with this hash) |
| The six title calls | all op 0x19 (by name hash), see "Title run" |

**Decision.** No registry contents are measured, and the only start-path value read (call 1) has
the same effect for "missing" and for 0. A kernel registry with invented defaults would be a
service built on guesses (chapter 08: "we do not implement a service based only on function
names"). 532 is therefore live as "no registry": every operation fails `ENOENT`, reads nothing it
needs and writes nothing; one rate-limited log line names op, id, length and, for the by-name ops,
the 64-bit name hash (`sce_start.c`). `ENOENT` rather than a status word because the kernel does
not produce Sony codes (chapter 03, "Error codes"), and every caller treats any failure as "use the
default". Status `partial`, provisional.

A read-only registry becomes justified when a console measurement gives the values a title reads
(or the original `system_data` registry files are available to the kernel), not before.

## 605 `workaround8849`

Number fact: `kernel.stubs.found[address=0x1e50]` (export `jTPE1AS7uak`, `__sys_workaround8849`).

| What | Evidence |
|---|---|
| Only caller | READ: libkernel 0x29f94 `edi` = 0x78028a00, call 0x1e50; orbdata `stub_calls` lists no other site and `core.json` no caller of the export |
| Effect | READ: rax 0 sets the dword 0x71274 = 1 (0x29fa2); anything else leaves it 0. The only reader (0x2c1b9) enables a timing measurement after a module load when a debug bit is also set |
| Console | MEASURED (`tests/experiments/s05_init_values.expected`, GoldHEN process): 605(0) → `EINVAL` |

**Decision.** `EINVAL` for every id: the measured answer for 0 and the flag-off path for
0x78028a00. That the console also fails 0x78028a00 for a title is ASSUMED.

## 612 `get_proc_type_info`

Number fact: `kernel.stubs.found[address=0x1f10]` (export `nG-FYqFutUo`, `__sys_get_proc_type_info`).
orbdata `core.json` lists the callers: libSceSysmodule `0x27d0` (six sites) and `0x2c70` (one site),
the seven calls of the title trace.

| What | Evidence |
|---|---|
| Argument | READ: Sysmodule 0x295a-0x2aff stores 0x10 in the first qword of a stack buffer before **every** call and passes its address in `rdi` |
| Output | READ: only the dword at +0xc is read: bits 0x80 (0x2a1e), 0x20 (0x2a18), 0x10 (0x29ac), 0x40 (0x2a66, 0x2aae) and 0x02 (0x2a7d). These select system-process cases (web process and named executables compared with the procparam or module name); the dword at +8 is not read |
| Failure | READ: a failed call skips the flag; at 0x2aff a failure goes to the same `sceKernelGetAppInfo` path that success reaches after its procparam check (0x2b6f → 0x2b08) |
| Console | MEASURED (`s05_init_values.expected`): size 0x40 → `EINVAL`, buffer unchanged |

**Decision.** Size 0x10 is answered `{0x10, 0, 0}` (no flags; an ordinary title is ASSUMED to have
none); every other size fails `EINVAL` without output; an unreadable or unwritable buffer `EFAULT`.
Size 0x40 → `EINVAL` is the measured part.

## Tests

- Guest group `start_stubs` (`tests/orbis/images/start_stubs.c`): the arguments of the READ callers,
  in the jail; the record anchors are its checks.
- Host `tests/orbis/test_start_stubs.py`: the production handlers with replaced `copyin`/`copyout`
  (status words and buffers untouched, log text, sizes, faults) and a FreeBSD-headers compile with
  the generated argument layout.

## Title run

Gate `tools/check.sh all` on this branch, 2026-10-21: PASS, 195 orbis checks, log
`obj/check/20261021-160156/` (title artifacts under `orbis/runs/title/`). hello601 still writes the
expected log. The failed-syscall trace for `eboot.bin` has no 532, 605 or 612 any more; `ENOSYS`
remains only for 653 `blockpool_open` (op-gf6.8), 99 and 113 (Sony networking).

The 532 log lines name the six registry reads; each caller was READ for what it does with a failure:

| Name hash (op 0x19) | Caller (READ) | On failure |
|---|---|---|
| 0x0c82671adf0eeb34 | libSceLibcInternal 0x2ebf0 | success **and** value > 0 selects a special branch; failure = value 0 |
| 0x1ac46343411b3f40 | libSceSysmodule 0xe19 | bits 1 and 2 of the value set two flags; failure = no flags |
| 0x503f69bde385a6ac | libSceSysmodule 0xe73 | flag set only for success with value 1 |
| 0x2d946f62aef8f878 | libSceSysmodule 0xebf | flag set only for success with value 1 |
| 0x32ab6083911038b2 | libSceCommonDialog 0x1874 (also 0x1c14) | field +0x2c keeps its preset value |
| 0x1867623ad98d3b92 | libSceCommonDialog 0x11d3 | as above, preset defaults kept |

So every start-path registry read treats "missing" exactly like value 0 or the preset default;
`ENOENT` changes no branch compared with a key that holds 0. Whether the console holds non-zero
values for these keys is the open question.

## Console questions

1. 532 on a retail title: rax/errno, the status word and the value for op 0x19 with each of the
   six name hashes above (and 0x1be26343c3d71f40), and for `sceRegMgrGetInt` of a key that does
   not exist. This settles
   `ENOENT` versus a 0x800d02xx status, and the values a title reads.
2. 605(0x78028a00) in a title: rax and carry.
3. 612 with size 0x10 in a title and in a system process: rax, the dwords at +8 and +0xc; and size
   0x18 (exact size versus minimum).
