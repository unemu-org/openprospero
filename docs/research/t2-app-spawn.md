# T2 — ShellUI application spawn and 0x809b00ff

2026-10-24; branch `t2/appspawn`, base `610940c`; firmware 11.00.
**Disposition: STOP at the new-mechanism/owner-decision boundary.** No kernel,
contract, policy, fixture or firmware changes were made. Fixing fork/exec alone
cannot remove the observed assertion: the parent fails while acquiring HID
control for application focus, and the child independently fails syscall 600.

**MEASURED-S24** means an observation in the supplied OpenProspero capture,
not a new run or a retail observation. **READ** means repository source or the
supplied Sony userspace, described in our own words. **ASSUMED** marks a proposed
compatibility choice. **OPEN** marks behaviour that this evidence cannot establish.
No retail kernel was read, no console was contacted, and no Sony code listings,
binary bytes or decompilation are included here.

## Evidence and reproducibility

Capture root **R** is
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24/runs/r57-view`.
Firmware root **F** is
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/ps4fw-11.00/11.00`.
Trace references below are physical line numbers, not timestamps. Times are
the trace's millisecond column. Terminal and trace clocks are not equated.

**READ input fingerprints (SHA-256):**

| File relative to F | SHA-256 |
|---|---|
| `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| `system/common/lib/libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| `system/common/lib/libSceHidControl.sprx` | `9a2b08ce90b9869f6fcac6eff5f44ea08f7fc8ba5e343085815f8affb8b8e761` |
| `system_ex/app/NPXS20001/eboot.bin` | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |

**READ method:** use `tests/orbis/dynlib_oracle.py`'s `Image` to decode
`DT_SCE_JMPREL`/symbols, match imported NIDs to library exports, then inspect
the named address ranges with `llvm-objdump -d --no-show-raw-insn`.
SysCore addresses below are image-relative: add its runtime base `0x400000`
to compare with the core's return addresses. Libkernel_sys starts at
`0x800000000`; HidControl starts at `0x8004e8000` in this capture.
The files' synthetic section has VMA zero, so use image-relative addresses
for objdump, despite its section-overlap warning.

## Exact failure producing the assertion

**MEASURED-S24:** `terminal.txt:167–180` identifies application
`NPXS20001`, app type `5`, app id `0x60000201`, local pid `0x10201020`,
sandbox root `/mnt/sandbox/NPXS20001_000`, exec name `/app0/eboot.bin`,
and full source name `/system_ex/app/NPXS20001/eboot.bin`. It reports new
pid `0x437` (1079), then `mbusStartApplicationSub:L3439: setAppFocus failed
(0xFFFFFFFF)` and the `process_spawn.cpp:643` assertion with `0x809b00ff`.
The coredump appinfo failure is explicitly followed by further setup.

| R/trace.txt | Time, caller | Call and result | Causal interpretation |
|---|---|---|---|
| 6372–6373 | 11464 ms, SysCore 1050 / tid 100215 | `rfork(0x1030)`; child 1079 created. Raw registers: `(0x1030, 0x880096d00, 0x417a30, 0, 0, 0)`, post-syscall RIP `0x800000485` | Fork succeeds; the rfork_thread trampoline supplies the child callback/argument independently of the kernel's one-argument rfork ABI. |
| 6374–6375 | 11464 ms, child 1079 | syscall 600, errno 78 / ENOSYS | Separate child preparation failure, before exec. Printed zero arguments are absent decoding, not measured NULL arguments. |
| 6377–6380 | 11464 ms, parent 1050 | 202, MIB `1.14.45.1079`, old/oldlen pointers NULL, errno 1 / EPERM | Another failed operation; not the return chain identified by the assertion. |
| 6400 | 11473 ms, parent 1050 | ioctl 54: fd `-1`, command `0xc0108e1f`, argument `0x7ffffdd69130`, errno 9 / EBADF | Earlier failure; parent proceeds to HID initialization. |
| 6401–6402 | 11474 ms, parent 1050 | **open 5: `rdi=0x8004e8a92`, pathname `/dev/hid`, flags `0` (O_RDONLY), mode `0`; result `-1`, errno `2` / ENOENT** | **The kernel failure propagated by setAppFocus and converted to 0x809b00ff.** |
| 6405 onward | 11476 ms, parent 1050 | signal 10 to itself and interrupted waits | Assertion/termination aftermath, not the original errno. |

**READ, full propagation chain:**

1. SysCore `+0x17394` calls `+0x54760`, which jumps through
   `+0x4d4b0` to `mbusStartApplicationSub` at `+0x4d570`.
2. That function's `+0x4d8cb` calls `+0x5b4c0`, the focus helper.
   Its first-use branch at `+0x5b4e6` calls PLT `+0x91e60`, GOT
   `+0xd5870`, NID `Y1WkAv+vINM`, exported by **libSceHidControl +0x100**.
3. HidControl `+0x111…+0x136` opens `/dev/hid` read-only, caches the
   descriptor, and sets its initialized byte only when open succeeds.
   On this failure it returns the raw libc `-1`. Its pathname at `+0xa92`
   matches the measured register `0x8004e8a92` exactly.
4. SysCore's focus helper branches directly to its return on a negative
   initializer result (`+0x5b4eb…+0x5b566`). No focus ioctl is issued.
5. `mbusStartApplicationSub`'s `+0x4daef` error arm prints `setAppFocus
   failed`. Its relative jump table at `+0xab640`, index `-1 + 0x1b = 26`,
   selects `+0x4d9d1`, which returns **0x809b00ff**.
6. `+0x173ba` invokes the assertion helper with that result and the
   line-643 diagnostic string. **MEASURED-S24 core:** `cores.txt`'s backtrace
   contains `0x42d767 → 0x4173bf → 0x416642`, matching this assertion
   return site, not a child exec failure.

**READ meaning:** `0x809b....` is the **Mbus application-management error
family** on this path; `0x809b00ff` is its generic/internal failure mapping.
It is neither FreeBSD errno 255 nor an encrypted-image/decryption error.
The underlying errno here is **ENOENT (2)**, obscured because HidControl
returns `-1` and Mbus converts that return value rather than its errno.
This identifies the family and this mapping from the supplied implementation;
an official symbolic enum spelling for `...00ff` is **OPEN**.

**READ next HID boundary, not reached:** after initialization, SysCore
`+0x5b532…+0x5b53b` supplies selector 3 and a zero-initialized 20-byte
focus record (enable and resolved primary pid, followed by three zero words).
PLT `+0x91e70`, GOT `+0xd5878`, NID `JcPje9m3yyc`, resolves to
HidControl `+0x420`. That wrapper builds a **24-byte IN ioctl**
`0x80184808`: selector at +0, pointer to the record at +8, byte 1 at +16;
padding is not initialized by the wrapper. Expected record values here are
`{1, 1079, 0, 0, 0}` from the supplied app's primary-pid setup (**READ
inference**, not an ioctl payload measured in r57). Device ownership,
focus effects, competing callers and lifecycle semantics remain **OPEN**.
Opening a dummy node is therefore not a complete fix.

## Application spawn, in our own words

**READ:** this is SysCore's application process-spawn helper at `+0x16af0`,
with child callback `+0x17a30`; it is distinct from the earlier service
launcher callback `+0x21d0` discussed in
[fork/exec research](t2-fork-exec-wait.md) and [budget research](t2-budgets.md).
Both use the supported shared-VM `RFPROC | RFMEM | RFCFDG` flags `0x1030`.
The parent prepares strings, argv, application metadata and a private child
stack, starts the child, publishes appinfo and does Mbus application/focus
setup before releasing the spawn synchronization. Merely observing a new
pid is not proof that ShellUI has execed.

**READ child order:**

1. Clear the file creation mask. When the full executable pathname exists,
   query its sandbox-type byte and call **600 `sceKernelSandboxPath` with
   the full executable pathname**. For this launch that is
   **`/system_ex/app/NPXS20001/eboot.bin`**, not the sandbox root and not
   `/app0/eboot.bin`. Parent `+0x16df9` places processParam+0x402 into
   parent-frame+0x48; callback argument is parent-frame+0x40, so child+8
   supplies this fullPath to PLT `+0x91140` at `+0x17a62`. That PLT's GOT
   `+0xd51e0` is NID `ASVb7Y-pR4Y`; libkernel_sys `+0x176f0` calls raw
   stub `+0x2820` (600), converting errno to SCE status on failure.
   **The argument value is READ; its pointer address is not captured.**
2. Optionally call **602 `sceKernelRandomizedPath`** with its configured
   path as argument 1 and NULL arguments 2/3 (`+0x17a83`). This is a
   separate calling shape from the implemented selector-0 word query.
   Whether this optional string is present in r57 is **OPEN**: 600 fails
   before it. No randomized-path setter semantics are established here.
3. **Separately call chroot 61** with the configured root; the default
   root comes from appParam+0x11, `/mnt/sandbox/NPXS20001_000` for this
   launch. Then chdir to `/` and open the standard console descriptors.
   `+0x17a95` uses PLT `+0x90c10`, GOT `+0xd4f48`, NID `AKknh8Cx-V8`,
   libkernel_sys `+0xb80`, raw syscall 61. Thus 600 must not be equated
   with chroot solely from its name. Its additional kernel effects are
   **OPEN**. No jail-create or jail-attach call is established on this path.
4. Duplicate requested descriptors through 603, apply the existing
   conditional process/budget setup, wait on the spawn semaphore, and
   call **execve 59 with `/app0/eboot.bin`**, argv and NULL environment
   (`+0x17bd9`). In the parent's namespace the equivalent file is
   `/mnt/sandbox/NPXS20001_000/app0/eboot.bin`, backed by the nullfs view
   of `/system_ex/app/NPXS20001` described in [nmount research](t2-nmount.md).

**MEASURED-S24:** child 1079 records only the 600 failure before later
supervisor cleanup; there is no exec entry for it. **READ:** the error
arm saves errno in shared spawn state, opens/waits on
`SceSysCoreProcSpawnSema`, then would close it and exit. **MEASURED-S24:**
at `trace.txt:520984–520991` cleanup kills 1079, interrupting
`osem_wait(0x2e, 1, NULL)` before its exit. This agrees with the parent
dying before synchronization completes; it does not show a running ShellUI.

## Existing decisions and the stop condition

**READ repository:**

- [ADR-013](../adr/ADR-013-sony-state-across-fork.md) already admits this
  rfork shape and its state lifetime rules. Budget 571 is implemented,
  and explicit membership survives exec under its amendment. The
  application callback conditionally sets its prepared budget and tests
  ptype 610; r57 does not reach those operations. No application-specific
  budget id, new ptype or privilege grant is justified by this failure.
- Syscall 600 is `missing` in `contracts/orbis/syscalls.toml` and remains
  UNIMPL in the Orbis table. Syscall 61 is also UNIMPL. 602 currently admits
  only the selector-0 query (`orbis_misc.c`), with an empty word; passing
  this optional setter-shaped call to it would not implement the setter.
- [Chapter 07](../architecture/07-files-devices.md) chooses jail/nullfs
  views without reproducing the random word. Existing device contracts
  and devfs policy provide no Sony `/dev/hid` driver. Native FreeBSD HID
  is not evidence of support for Sony's `'H'` ioctl protocol. The earlier
  `/dev/mbus` failures and AV notifications do not provide HID semantics.
- The file sandbox-type result is a different read-only operation, 607.
  The [recorded retail probe](t2-fs-sandbox-type.md#retail-probe-result-2026-10-24)
  gives NPXS20001 byte zero; it says nothing about syscall 600's effects.
- **READ local file:** supplied `NPXS20001/eboot.bin` is a 12,832,648-byte
  plain ELF (fingerprint above), not an encrypted SELF container. Exec has
  not been attempted here, so neither a SELF-only requirement nor successful
  loading of this ELF follows. Implementing decryption or requiring another
  dump is not a justified response to this assertion.

**Conclusion:** the immediate blocker requires a new Sony HID-control
device/protocol; complete launch also needs a decision on 600's executable
path preparation, the separate native chroot entry, and any reached 602
setter shape under the existing empty-word policy. Static userspace reveals
calls and error propagation, not the missing retail kernel semantics.
Returning success without those effects would conceal the next boundary.
The task's explicit new-mechanism stop condition therefore applies.

| Option | Consequence |
|---|---|
| **Recommended: approve a scoped follow-up for HID focus and application sandbox preparation, with evidence before implementation** | Establish the minimal Sony HID initialization/focus contract and lifetime, and syscall 600's success/error/identity effects using authorized console evidence or a reviewed compatibility policy. Preserve jail/nullfs and ADR-013. Add stateful tests, then enable ordinary chroot with namespace/isolation tests and address 602 only if reached. |
| Approve a headless HID focus model as an explicit compatibility assumption | Could remove the immediate parent assertion with validated, stored focus ownership and no input producer. This needs owner acceptance of the unmeasured model and does not resolve child 600. |
| Defer application launch while retaining current failures | Keep the current service boot scope and expose the two blockers honestly. Do not patch Sony userspace, fake exec success or map the app into a different path as a substitute. |

Future focused validation should prove the HID open/focus sequence and
unrelated-process isolation, then a child that performs executable-path
preparation, confinement, budget assignment and exec with parent metadata
unchanged. A synthetic ELF can test those mechanisms before original ShellUI.
Any authenticated/encrypted SELF dependency discovered later is a separate
owner stop, not evidence that it is needed now.

## Validation

**MEASURED host validation:**

- `TMPDIR=/private/tmp python3 -m unittest discover -s tests/orbis -p 'test_*.py'`:
  **583 tests, OK, 5 skipped**, exit 0. Log:
  `/private/tmp/op-appspawn/host-tests.log`.
- `TMPDIR=/private/tmp python3 -m unittest discover -s tools/contracts -p 'test_*.py'`:
  **112 tests, OK**, exit 0. Log:
  `/private/tmp/op-appspawn-contract-tests.log`.
- `python3 tools/contracts/contracts.py check`: **PASS**, 365 syscalls,
  34 structs. `git diff --check`: **PASS**.

Existing test helpers emit unclosed-file `ResourceWarning` messages; neither
suite reports failures. No code changed, so no focused VM run or image
creation is required or claimed. Scratch is `/private/tmp/op-appspawn`;
no VM disk images were created. The sole changed file is this research note.
Changes remain uncommitted; `bd`, git commit/push and remote sync were not run.

## S24 re-run — supervisor to fill

No S24 re-run was performed. Record the run directory; parent HID open,
initialization and focus results; child 600's raw registers/path and result;
any 602/61 call; budget membership/ptype; and the 59 exec pathname/result.
Confirm a ShellUI image exec and its next boundary independently of the new
pid and the absence of this assertion. Keep retail measurements distinct
from OpenProspero behaviour and compatibility assumptions.
