# F3: kernel lab (first version, Mac)

Foundation `op-5ry.3`. Date: 2026-10-17. Mac (M5 Pro), QEMU 11.1.2 TCG, FreeBSD `stable/15` @
`03d26200a599`, branch `spike/f3` from `558a6b9`. Everything in the "Result" section was measured on
the Mac. Parts on the Legion (KVM, CI) were not run.

## Result in brief

- `tests/orbis/run.py` builds the test files and the image, boots the VM and checks the personality,
  the "hello" experiment and DTrace. Result: **20/20 checks**, exit code 0, **98 s** from zero to
  poweroff (TCG, build of the test files and the image included; kernel and world built earlier).
- **"hello" gives lines on the VM console in the format of the console klog.** The klog cut from the VM
  capture, compared after removing the receive time, is identical to the expected one:

  ```
  22:18:03.885 <118>run.begin hello601
  22:18:03.887 <118>stamp    commit e53bd78   package none   title none
  22:18:03.887 <118>sce.hello mdbg_service op 7 reached the log
  22:18:03.887 <118>sce.hello nid sceKernelDebugOutText 9JYNqN6jAKI
  22:18:03.888 <118>run.end hello601
  ```

- **The payload is byte for byte what goes to the console.** `tests/orbis/build.py` builds it the same
  way as `ps4-abi run` in ps4-abi-console-run: the same CFLAGS, runtime, `payload.ld`, lld arguments,
  checks and pinned LLVM 22.1.8. For `hello` at `e53bd78-dirty` it gives
  `sha256 2e3c316b2da3b4702c8277130f7f429f69ecf4ea5e7e03b9554950878b3f2da2`. Exactly the same was
  printed by `./target/release/ps4-abi run hello --no-send`.
- **Changes in the FreeBSD tree outside ADR-011: none.** `git -C freebsd-src status` shows only the
  two registered patches (`mktables`, `systrace.c`).

## What was built

### Kernel (`kernel/sys/compat`)

| File | Contents |
|---|---|
| `sce/sce.h` | `ET_SCE_*`, `PT_SCE_*`, mdbg constants, `sce_exec_sysvec`, `sce_unsupported()` |
| `sce/imgact_sce.c` | **stub** of the activator (`EXEC_SET(sce)`), described below |
| `sce/sce_mdbg.c` | 601 `mdbg_service`, op 7; `sce_unsupported()` (log limited to 10/s); SDT `sce:::mdbg-out-text` |
| `orbis/syscalls.master` | 1 `_exit`, 4 `write`, 73 `munmap`, 74 `mprotect` (NOPROTO), 477 `orbis_mmap`, 601 `orbis_mdbg_service` (STD), the rest 0–1023 UNIMPL |
| `orbis/orbis_sysvec.c` | `sysentvec` (a copy of the native ELF64), `orbis_nosys`, `orbis_fetch_syscall_args`, SDT `orbis:::nosys`, sets `sce_exec_sysvec` |
| `orbis/orbis_misc.c` | adapter `mmap`, passing 601 to `sce_mdbg_service()` |
| `orbis/orbis_*.{c,h}` | generated (`tools/build/sysent.sh`) |
| `modules/orbis/Makefile` | one module `orbis.ko` from `compat/orbis` and `compat/sce` |

`orbis_test` (700) from S17 was removed. Its role (arguments, result, errno in DTrace) was taken over
by the real syscalls: `munmap(len 0)` gives `EINVAL`, and `mmap` with an unknown `prot` bit also gives
`EINVAL`.

### Contracts (`contracts/`)

`contracts/orbdata.lock` (orbdata `e00305260c5f`) and `contracts/orbis/syscalls.toml`. Six records with
`class`, `fact` and `status`. The facts come from `orbdata/measured/libkernel.json`. In each case the
libkernel export performs exactly this one syscall, and orbdata gives `corroborated_by` and
`freebsd_name`:

| nr | export (NID, address) | kernel_arity | class | status |
|---|---|---|---|---|
| 1 | `_exit` (`6Z83sYWFlA8`, 0x28b0), `freebsd_name sys_exit` | 1 | freebsd | implemented |
| 4 | `_write` (`FxVZqBAA7ks`, 0x2910), confirmed by `write` (`FN4gaPmuFV8`) | 3 | freebsd | implemented |
| 73 | `munmap` (`UqDGjXA5yUM`, 0x9f0) | 2 | freebsd | implemented |
| 74 | `mprotect` (`YQOfxL4QfeU`, 0xa10) | 3 | freebsd | implemented |
| 477 | `mmap` (`BPE9s9vQQXo`, 0x125a0); `sceKernelMmap` (`PGhQHd-dzv8`) also hits 477 | 6 | adapter | partial |
| 601 | `mdbg_service` (`LYbbZxXNAns`, 0x1dd0); `sceKernelDebugOutText` (`9JYNqN6jAKI`) calls it with `rdi = 7` | none | sony | partial |

I recalculated the NIDs with the algorithm from chapter 04 and they agree with orbdata. The records
point to the fact as `measured/libkernel.json#functions.<NID>`. Chapter 11's example uses
`#sceKernelDlsym`, but the NID is the key in the file.

### `imgact_sce` (stub in the place described in chapter 04)

- Recognizes an ELF64 x86-64 with `e_type` 0xFE00 or 0xFE10 and a `PT_SCE_PROCPARAM` header.
- Maps the `PT_LOAD` segments at their `p_vaddr` and starts at `e_entry` with `sce_exec_sysvec`.
- Rejects with `ENOEXEC` and one line via `uprintf` an image that requires relocation (`p_vaddr == 0`,
  i.e. PIE, like the real eboot) and an image with `e_entry` outside all `PT_LOAD` segments. I added
  these checks after exp-loader with entry 0 got SIGSEGV.
- **`sv_coredump` is handled.** `elf64_puthdr` reads only `machine` from the brandinfo. The activator
  therefore sets `p_elf_brandinfo` to a static `Elf64_Brandinfo` (`EM_X86_64`), not entered into
  `elf_brand_list`. The native `elf64_coredump` works: the `crash` test (ud2) gives `crash.core`, and
  `readelf -h` shows `Type: CORE`, `Machine: Advanced Micro Devices X86-64`.

### 601 `mdbg_service`

- Op 7: `copyinstr(rsi)` up to 1024 bytes; longer text is truncated. The final `\n` is removed. Then
  `printf("[%d %s] %s\n", pid, comm, text)`, i.e. msgbuf and the console, without syslogd.
- Any other op: `sce_unsupported` (`sce: pid N (comm): unsupported mdbg_service: op 3`) and `ENOSYS`.
- That the text is in `rsi` is known from the console (ps4-abi-console-run `docs/console-experiments.md`,
  2026-09-26). What the console returns for other ops is not measured.

### `exp-loader` (F1, OpenProspero side)

`tests/orbis/images/exp_loader.c` and `exp_payload.S` (the payload embedded via `.incbin`). It is a Sony
ELF (0xFE10 + `PT_SCE_PROCPARAM`), static, without libkernel, using only 477, 74, 73, 601 and 1:

1. If the payload is an ELF (ps4-abi sends a linked ELF to the console, not a flat image; as ps4-abi
   puts it, "a flat image has never been shown to run"), the `PT_LOAD` segments go to
   `base + p_vaddr`. A flat image goes to `base`.
2. `mmap` RW, copy, then one `mprotect` with the sum of the segment flags. A separate `mprotect` per
   segment did not work: text (R+X) and rodata (R) share a 4 KiB page, the second call took X away and
   the payload got SIGBUS (FreeBSD reports a protection error as SIGBUS).
3. Call of the entry as a C function, then `exit(0)`.

**BinLoader register convention: ASSUMED.** Neither the sources nor the ps4-abi-console-run documentation
describe it. Their payloads read no register: `_start` aligns the stack, calls the runtime and does
`ret`. exp-loader calls the entry with `rdi = rsi = 0` and the stack aligned to 16 at the moment of
`call`. A payload that reads an argument will see 0 here.

exp-loader's own lines go through 601 **without** `<118>`, as the GoldHEN lines on the console do, so
the klog cut leaves them out.

### Klog format and how it was checked

Source: `ps4-abi-console-run/docs/hardware-schema.md` and `hardware/2026-09-25-hello-9/run.klog`.

- A klog line has the form `HH:MM:SS.mmm ` (the UTC receive time on the host side) followed by the payload
  text byte for byte. The text begins with `<118>`, which **the payload itself writes**. The console adds
  no process prefix: lines in `run.klog` begin with `<118>`.
- The cut: lines from `run.begin <name>` to `run.end <name>` that contain `<118>run.`, `<118>sce.`
  or `<118>stamp `.

`tests/orbis/klog.py` does the same from the VM capture. It takes the line from the first `<118>`, i.e.
strips the `[pid comm] ` prefix, and `smoke.Console` stamps the lines with the UTC receive time. The check
compares the result with `tests/experiments/hello601.expected` (equal) and with the real console record
`hardware/2026-09-25-hello-9/run.klog` for `hello`:

```
only on the console:
  <118>stamp    commit d7a7667-dirty   package none   title none
  <118>stamp    firmware 11.008.001 (0x11008001), rc 0
  <118>run.call swversion sceKernelGetSystemSwVersion
  <118>sce.swversion sceKernelGetSystemSwVersion rc 0x00000000, string 11.008.001
only in the VM:
  <118>stamp    commit e53bd78-dirty   package none   title none
```

The `run.begin hello` and `run.end hello` lines are identical. The differences are the commit (a different
runtime version; the normalisation from F1 is meant to mask identifiers) and everything that requires
`dynlib_dlsym` (591), i.e. M2/M3. In the VM, 591 and 592 give `ENOSYS` with a line in the log, and the
ps4-abi runtime writes notes about it (`<118>ps4-abi: … resolved in no module, last error 0x4e`), which
the cut omits, as on the console. `hello601` does nothing that requires dlsym. Its only expected
difference from the console is the `stamp    firmware …` line, which the VM will not print before M3.
I did not run it on the console (out of scope).

### DTrace (from the runner)

These work: `syscall:orbis::entry|return` with arguments, result and errno
(`DT return orbis_mdbg_service = -1 errno 78`, `DT return orbis_mmap = -1 errno 22`,
`DT return munmap = -1 errno 22`, `DT return write = 16 errno 0`), `orbis:::nosys` (650 in the table,
5000 outside it), and `sce:::mdbg-out-text` with the text of each klog line. `tools/diagnostics/orbis-syscalls.d`
also knows the last probe.

### Tests (`tests/orbis`)

- `build.py`: test images (`syscalls`, `crash`, `exp-loader-<payload>`) and payloads (`hello601` from
  `tests/experiments`, `hello` from ps4-abi-console-run); `payloads.json` with sha256 and commit.
- `run.py`: `build.py` + `mkimage.sh IMAGE_EXTRA=…` + boot + 20 checks. Exit code ≠ 0 on any FAIL. It
  saves `console.log`, `checks.txt` and `runs/<date>-<name>/run.klog` (+ `diff-vs-console.txt`). Options
  `--no-build` and `--no-image`; `ACCEL=kvm` on the Legion.
- `klog.py`: the klog cut (also as a CLI: `klog.py <capture> <name>`).
- `tests/orbis/s17/` was removed, because `run.py` covers all its checks.

Errors caught along the way: exp-loader without `sce_crt.S` had entry 0 (SIGSEGV), and with a separate
`mprotect` per segment it got SIGBUS. After both fixes the run gives 20/20.

## Dependencies on external repositories

`tests/orbis/build.py` reads ps4-abi-console-run (`PS4ABI_CONSOLE_RUN`, default
`~/src/orbis-ports/ps4-abi-console-run`): the payload runtime, `payload.ld` and `hardware/experiments/hello.c`.
It also uses its pinned LLVM from `~/.cache/ps4-abi-llvm/22.1.8/<host>` (`LLVM_BIN` overrides it).
`hello601.c` lies in this repository. The ps4-abi commit goes into the payload stamp, so the expected
result contains `{commit}`.

## Conflicts with the architecture and the task

1. **Chapter 10, Decisions ("Sony's klog (syscall 601) goes to `msgbuf` with the process prefix, as on the
   console").** The console records do not confirm this: lines from port 3232 have no process prefix, only
   the payload text with its own `<118>`. In OpenProspero the `[pid comm] ` prefix is present (useful when
   several processes write), and the klog cut strips it. Proposed sentence: "601 op 7 writes to msgbuf and
   the console as `[pid comm] <text>`; the text is byte for byte the process's text. On the console the line
   has no prefix, so the comparison takes the line from the first `<118>` (`tests/orbis/klog.py`)."
2. **Chapter 10, probe names.** The generator gives STD handlers names with the prefix `sys_`, and the
   native `sys_mmap` already exists, so the personality entries are called `orbis_mmap` and
   `orbis_mdbg_service`. These are also the probe names (`syscall:orbis:orbis_mmap:entry`) and the names in
   `ktrace`. NOPROTO entries have FreeBSD names (`syscall:orbis:write:entry`). Nicer names would require a
   change to the generator (`init_sysent.lua` hard-codes `^linux` and `^freebsd`), i.e. a hook from
   ADR-011. For now I adopted the prefix `orbis_`.
3. **F1 (`op-5ry.1`), "exp-loader (built with orbsdk via orbis-elf.py)".** This cannot be done yet.
   `orbis-elf.py build` requires a linked orbsdk image: for a PIE without an interpreter it gives
   `expected exactly one PT_INTERP, found 0`, and with an interpreter `no DT_PLTGOT`. Its output has imports
   and relocations, i.e. it needs dynlib (M2, op-s98.1). exp-loader is therefore built with the method from
   S17 (a linker script with `PHDRS` and `e_type` set in Python). After M2 it can switch to `orbis-elf.py`.
4. **F1 and the task speak of a "flat payload".** ps4-abi sends a linked ELF to the console, because a flat
   image was never shown to work. exp-loader supports both variants, and the test uses the ELF, the same
   file that goes to the console.
5. **F3 (`op-5ry.3`), "End when … `dtrace -n 'systrace_orbis:::entry'`".** After S17 the correct form is
   `syscall:orbis::entry` (chapter 10 already has it, the bead description does not yet).
6. **Chapter 06, Elements.** `sce_mdbg.c` is where the chapter wants it (`sys/compat/sce`). According to
   chapter 04, `imgact_sce` is there too. Both are for now compiled into `orbis.ko`; a separate module
   `sce.ko` makes sense only with a second personality. This is a new decision to record in chapter 02.
7. **Chapter 03 ("Types as generated code… `_Static_assert`").** F3 adds no types; 477 and 601 have no
   structures. No conflict.
8. **Chapter 11.** `contracts/` uses the anchor `#functions.<NID>`, not `#<name>` from the example.
   `tools/contracts` (generator and coverage report) does not exist yet.
9. **ADR-011.** No new changes in the FreeBSD tree.

## Steps on the Legion

```sh
# after S08b (op-5ry.23): tree, build.sh all, LLVM 22.1.8 for payloads
git clone <ps4-abi-console-run> ~/src/orbis-ports/ps4-abi-console-run   # payload runtime
(cd ~/src/orbis-ports/ps4-abi-console-run && scripts/fetch-llvm.sh)    # LLVM 22.1.8 linux-x64
./tools/build/build.sh kernel
ACCEL=kvm python3 tests/orbis/run.py          # 20 checks, exit code 0
```

## What is measured and what is assumed

- Measured (Mac, TCG): all 20 checks, the klog results, the payload sha256, the times.
- Assumed: the register convention and memory protection of BinLoader; the values the console returns for
  unknown `mmap` bits and 601 ops; that `hello601` on the console would give these same lines plus
  `stamp firmware` (not run on the PS4).

## Time

About 2 hours.
