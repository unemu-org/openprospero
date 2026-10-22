# T2 — fs_cleaner identity and Sysmodule's Fios2 preload (op-mol.19)

2026-10-22, PS4 11.00. Initial research on `t2/sysmodule-list` at `2ba4ccb`; implementation
amendment on main `085589c` plus the committed research. Sections 3–4 describe the pre-fix
evidence; sections 5–7 describe the implementation. No console contacted or new VM run performed.
**READ** means static control flow or project source; **MEASURED/VM** means the existing S24
capture; **ASSUMED** marks a proposed compatibility answer, not a retail measurement.

## 1. Finding

fs_cleaner falls through to the **entire default title identity**, not just a zero 612 word.
That explains both decisions in the failure:

1. With 612 flags zero, Sysmodule does not suppress its early Fios2 preload.
2. With the default profile's `caps[0]` bit 61, Sysmodule chooses the title-supplied
   `/app0/sce_module/libSceFios2.prx` path for that preload.

Its SDK is `0x11008001`, exactly the SDK in SysCore and ShellCore's ProcParams. Selecting
the other SDK-dependent list would not remove Fios2: both lists start with the same entries.
Changing dipsw is likewise not a fix for the process identity.

**Limit:** the available READ evidence establishes the predicates, not fs_cleaner's actual
retail 612 word or authinfo. In particular, it does **not** prove that retail returns exactly
`0x20`, or even that retail suppresses Fios2 instead of loading its system copy. The implemented
system profile below carries the same explicit assumption already used for SysCore/ShellCore.

## 2. Inputs and provenance

Read-only inputs outside the repository:

- `~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`: `libSceSysmodule.sprx`,
  `libkernel.sprx`, `libkernel_sys.sprx`.
- The firmware store above contains libraries but no fs_cleaner/SysCore/ShellCore executables.
  Those were read from `~/src/orbkit-dev/obj/ps4fw-11.00/11.00/system/`, and compared with
  `obj/s24/extra/system/` and `obj/s24/image/stage/system/`: all three copies of each executable
  are identical (SHA-256 comparison).
- `~/src/orbkit-dev/orbdata`, referenced in place, not copied or retyped. Import identities
  were checked against `external/ps4libdoc/system/common/lib/libkernel.sprx.json` at the
  repository's `contracts/orbdata.lock` pin `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`.
- `$MAKEOBJDIRPREFIX/s24/runs/r26-cpuset/{trace,deci}.txt`, where
  `MAKEOBJDIRPREFIX=~/src/orbkit-dev/obj`. These are historical VM evidence, not console output.

Local ELF64 program-header/dynamic/symbol/relocation parsing and Homebrew `llvm-objdump` were
used. All firmware addresses below are module-relative VAs, except explicitly named file
offsets. Only conclusions, addresses and metadata are recorded here: no Sony bytes, listings
or decompiled code ([ADR-000](../adr/ADR-000-sony-binary-provenance.md)).

| File | SHA-256 |
| --- | --- |
| `fs_cleaner.elf` | `51e66d1dbfacdd00efe6c2e7aeb476b7b91cac347ac8310233ebd1139f35ffef` |
| `libSceSysmodule.sprx` | `43c456e00b59b2bd1303023cbcb463f50c0647854b4837468f8fc6c290b55c23` |

SysCore/ShellCore and libkernel variant identities agree with
[S23 §1](s23-syscore-boot.md#1-evidence-and-limits-of-the-result) and
[the runtime-selection note](t2-libkernel-sys.md). The dumps are decrypted ELFs without
the original SELF authinfo; a ProcParam is not authenticated process identity.

## 3. READ: what selects the preload and its path

### SDK and process parameters

Sysmodule initialization calls `sceKernelGetCompiledSdkVersion` at `+0xcc0`, saves the result
at `+0x187f8`, and reads it through `+0xf40`. The game libkernel implementation at `+0x1a920`
and system implementation at `+0x1b490` both obtain the executable ProcParam through 598,
validate its size, magic and nonzero version, and read its u32 SDK at `ProcParam+0x10`.
It is not the firmware-wide `kern.sdk_version` answer or Sysmodule's own module SDK.

| Executable | `PT_SCE_PROCPARAM` VA | File offset | Size / version | SDK at +0x10 |
| --- | --- | --- | --- | --- |
| fs_cleaner | `0x8000` | `0xc000` | `0x60` / 5 | `0x11008001` |
| SysCore | `0xd8000` | `0xdc000` | `0x60` / 5 | `0x11008001` |
| ShellCore | `0x13e4000` | `0x13e8000` | `0x60` / 5 | `0x11008001` |

Sysmodule's `+0xf50` returns the cached process appinfo qword at appinfo+0x20,
obtained at `+0xd67` from `kern.proc.appinfo`. At `+0x26d0`, SDK
at least `0x02500000` **and bit 63 of that appinfo qword** select a separate explicit-mask
preload path. OpenProspero initializes appinfo to zero, though a launcher may subsequently
write it. The r26 diagnostic's line tag 720 (`deci.txt:8`) corresponds to the ordinary
first-loop error at `+0x2faa`–`+0x2fd8`; the explicit-mask Fios2 error uses tag 913 at
`+0x2d60`–`+0x2d91`. This identifies the ordinary path in this capture without guessing
the live appinfo value. The appinfo mask must not be confused with SELF authinfo or ProcParam.

On the ordinary path, `+0x2f80` selects list `+0x8a60` if SDK exceeds `0x04ffffff` or
development mode is true; otherwise it selects `+0x89c0`. Both lists contain Fios2 (index 3)
in the first four walked entries: Mat, DiscMap, Fios2, libc. Their RazorCpu ordering difference
is described in [the owner's reading, §8](t2-proc-type-flags.md#8-sysmodule-preload-lists-read-owner-2026-10-21).
fs_cleaner therefore uses the newer list even with retail development mode zero.

### 612 filters: whether Fios2 is attempted

The first loop at `+0x2fea` identifies Fios2 through `+0x1b60` (index 3), libc through
`+0x1b90` (index 4), and DiscMap through `+0x2600` (index `0x22`). For these entries it
applies the process filters at `+0x3020` before calling the loader at `+0x3126`.

| Predicate | Where read | Consequence for this first loop |
| --- | --- | --- |
| 587 authinfo `caps[0]` bit 62 | `+0x3970`, called at `+0x3027` | A true result skips the entry |
| 612 flags bit `0x20` | `+0x295a`–`+0x2a26`, global `+0x189c9`, tested at `+0x303a` | Set bit skips Fios2/libc/DiscMap |
| Executable-name filters, including 612 bits `0x02` and `0x10` | `+0x27d0` initialization | Additional special-process skips; no fs_cleaner match on the inspected path |
| 612 bit `0x40` with other process/ProcParam conditions | `+0x2a3c`, `+0x2aae`, `+0x3043` | Conditional skips, not evidence that all system processes have this bit |

The 612 reads during initialization precede this first loop. The additional call at `+0x31ea`
belongs to the later loop; it is not the first opportunity to classify the process.

Clarification to the earlier §8 shorthand: the byte tested at `+0x3043`/`+0x3242` is
`+0x1885e`, a name-dependent state associated with the `0x10` path, not `+0x1885f`.
612 bit `0x80` populates `+0x1885f`, read through `+0x3850` elsewhere. Neither the earlier
single-bit VM results nor this reading establish `0x80` alone as a Fios2 suppression flag.

### Authinfo: where an attempted Fios2 load goes

At `+0x1530`, the module table entry at `+0x107d0 + 3*0x40` identifies Fios2 and has
module flags `0x4`. These are **module-table flags**, not the 612 process flags.

`+0x1604`/`+0x1611` test two predicates:

- `+0x3810` → `+0x3a00`: successful 587, `caps[0]` bit 61.
- `+0x3830` → `+0x4980`: successful 587, `caps[0]` bit 60.

With either predicate true and module flag `0x4`, execution reaches `+0x165e`, then
`+0x1713`: construct the application PRX path and attempt the load at `+0x178f`.
Without either capability, `+0x162b` calls the ordinary path builder `+0x1e50`; Fios2's
module flag `0x4` reaches `+0x2274` and the common system-library path. Debug/registry
conditions can choose the debug application name, but the normal name is exactly the one
seen in r26. This path selection is a separate decision from which preload list was chosen.

For the ordinary-list path and absent the other special-process filters:

| Process inputs | Fios2 result (READ) |
| --- | --- |
| 612 `0x20` | Skipped before the loader |
| 587 `caps[0]` bit 62 set | Skipped before the loader |
| 612 zero, bit 62 clear, bit 60 or 61 set | Attempt application Fios2 PRX |
| 612 zero, bits 60–62 clear | Attempt `/system/common/lib/libSceFios2.sprx` |

Sysmodule does not query 610 in this decision chain. A `ptype` of 2 alone does not select
these branches. No READ evidence establishes an equation between 610, 612 and authinfo;
they are independent policy outputs in our model.

### Dipsw and retail

`+0xf70` uses `+0x4d10`: open `/dev/dipsw`, issue read ioctl `0x40048806`, compare the
result with 1. This affects list order and development/debug paths. Sysmodule's failure path
also tests development conditions before allowing a system-path retry (`+0x1854`);
the retail path can terminate after a missing application Fios2. The r26 failure is therefore
consistent with the current retail-mode answer, not evidence for changing it to development
mode. See [T1 dipsw](t1-dipsw.md); r26 logs device opens but does not print the returned ioctl
word. There is no successful fallback to system Fios2 in the recorded fs_cleaner path.

## 4. What we answer, and what retail evidence actually supports

**MEASURED/VM, r26 `trace.txt`:**

| Lines | Observation |
| --- | --- |
| 94–99 | SysCore 612 flags `0x20` |
| 750–778 | Child pid 1345 execs `/system/sys/fs_cleaner.elf` successfully |
| 774 | Child maps `/system/common/lib/libkernel.sprx`, the game variant |
| 919–924 | fs_cleaner 612 flags `0x0`, six reads |
| 927 | Sysmodule load succeeds |
| 932–938 | Application Fios2 load fails `ENOENT`; mdbg op 3 receives `0xa0020102`; signal 4; exit |
| 1014–1019 | ShellCore 612 flags `0x20` |

`deci.txt` lines 4–8 name the application Fios2 path, error `0x80020002` and termination.
Signal 4 is present in r26 itself, not just the earlier r18 report in
[the spawn note](t2-spawn-console.md#s24-re-run-r18-supervisor-2026-10-22).

**READ, the r26/r31 baseline implementation:** [authinfo.toml](../../runtime/policies/authinfo.toml) lists
only SysCore and ShellCore. `sce_authinfo_exec` resolves the executed vnode against that
same table at exec and assigns authinfo, 610 type, 612 flags and the title/system boundary.
fs_cleaner had no entry, so its pre-fix model answers were:

| Output | fs_cleaner before fix | Listed SysCore/ShellCore baseline | Actual retail fs_cleaner |
| --- | --- | --- | --- |
| 612 +0xc | 0 (VM confirms) | `0x20` (VM confirms) | Unknown |
| 587 `caps[0]` | `0x2000000000000000` (READ policy; not printed by this trace) | 0 (ASSUMED policy) | Unknown |
| 610 ptype | 0 (READ policy; value not printed here) | 2 (ASSUMED policy) | Unknown |
| Exec libkernel | game (VM confirms) | system (policy boundary) | Not established by this read |
| Compiled SDK | `0x11008001` (READ image) | Same (READ images) | Image metadata known; live syscall unmeasured |

The **exact demonstrated model mismatch** is system-service exec falling through to the title
profile: the absent `0x20` skip lets Fios2 reach the loader, and title capability bit 61 then
selects `/app0`. It is broader than an incorrect search directory or missing file. SysCore
and ShellCore's `0x20` remains the experiment-selected assumption from
[op-mol.8](t2-proc-type-flags.md), not a stock-retail reference word.

**Retail answer:** READ proves that a process with `0x20` will not preload Fios2 on this
path; READ also proves that zero 612 flags need not imply an application PRX load. It cannot
decide which case describes retail fs_cleaner. Its ELF needs only libc-internal and libkernel,
not Fios2, but that does not exclude runtime preloading. Thus “fs_cleaner must never load
Fios2 on retail” and “retail fs_cleaner returns 612 = 0x20” are both unproven. The missing
SELF identity or a console measurement is necessary to name a numeric retail-versus-VM
612 mismatch. No such value is invented here.

## 5. Implemented model correction (2026-10-22)

**MEASURED/VM, existing r31-rdup capture:** after budgets and syscall 603 rdup reached main,
all five daemon children reached exec, read zero 612 flags, attempted application Fios2 and
received signal 4. Inputs are `$MAKEOBJDIRPREFIX/s24/runs/r31-rdup/{trace,deci}.txt`.
These are pre-fix measurements, not evidence that the new profile has run successfully.

| Child | Exec path in trace.txt | Zero-flags lines | Signal 4 line |
| --- | --- | --- | --- |
| orbis_audiod | 711 | 1273–1278 | 1342 |
| GnmCompositor | 723 | 1096–1101 | 1201 |
| fs_cleaner | 811 | 971–976 | 989 |
| SceVdecProxy | 849 | 1086–1093 | 1192 |
| SceVencProxy | 885 | 1034–1039 | 1052 |

[authinfo.toml](../../runtime/policies/authinfo.toml) now recognizes these exact executed vnode
paths through the **same exec identity policy** as SysCore and ShellCore:

- `/system/sys/fs_cleaner.elf`
- `/system/sys/orbis_audiod.elf`
- `/system/sys/GnmCompositor.elf`
- `/system/sys/SceVdecProxy.elf`
- `/system/sys/SceVencProxy.elf`
- `/SceSysAvControl.elf`
- `/mini-syscore.elf`

The two root executable entries were requested by the supervisor as known system services;
r31 does not establish their startup behaviour. Every added entry uses authid/caps/attrs zero,
policy ptype 2 and `proc_type_flags = "0x20"`, with an `assumed:` source citing this section
and the VM system-preload experiment. These remain compatibility placeholders, especially
the zero system capabilities; they are not console or SELF evidence. With the new budget
implementation, an existing assigned budget supplies the live 610 type; policy ptype is the
fallback when no budget is assigned. That does not change the authinfo/612/runtime boundary.

The existing generator produces `sce_authinfo_policy.h` (nine entries in total), and the
unchanged exec path derives authinfo, 612 flags and `libkernel_sys` selection from membership
in that table. No prefix, basename, caller, parent-process or `ptype == 2` heuristic was added.
Unknown executables retain the title profile. The supervisor-controlled immutable image
precondition applies to the two root-level files as well as `/system`.

Identity tests now execute production `sce_authinfo.c` against the production policy, checking
all seven paths and subsequent exec of unknown paths: 587 words, fallback 610 type, 612 flags
and title classification. The libkernel-profile test runs production authinfo and the production
exec selection block for fs_cleaner followed by unknown/title children. This verifies that exec
recomputes the boundary rather than retaining a service identity on an unknown image.

**S24 r32 (supervisor, 2026-10-22).** Branch t2/sysmodule-list, gate 235/235, label `r32-services`; raw outputs in `$MAKEOBJDIRPREFIX/s24/runs/r32-services`.
- **MEASURED: the early Fios2 594 call is gone.**
  - fs_cleaner and orbis_audiod now exit normally (exit reason 1).
  - VdecProxy and VencProxy get past Sysmodule and are killed later. The cause is not analysed yet.
  - GnmCompositor still ends with signal 4 after `Get CU Mask Fails`, which is GPU territory (T5).
- ShellCore reaches `ModuleLoaderSync` and is killed at about 11 s.
- This validates the compatibility fix. It does not establish retail values.

**Console measurement (supervisor, 2026-10-22).** See `tests/experiments/t2_proc_type_info.expected`, captured in the GoldHEN host SceSpZeroConf, a retail system process: 612 flags `0x53`, ptype 2, non-zero authid and caps. Per the review, the services keep the assumed `0x20`. One elevated host's flags are not evidence for other services' flags. Measurements of the services themselves are still pending.

## 6. Read-only console measurement to resolve the assumption

Implemented [`t2_proc_type_info.c`](../../tests/experiments/t2_proc_type_info.c), following
[`t2_syscore_threads.c`](../../tests/experiments/t2_syscore_threads.c) and
[`t2_dev_list.c`](../../tests/experiments/t2_dev_list.c). The owner will run it; no console
result or expected-output fixture has been created.

The probe uses its own raw x86-64 syscall wrapper, with carry captured immediately, and
`ps4abi_record` for evidence. It queries only the calling process:

1. Raw 20 obtains the host pid. Read-only 202 `{1,14,1,pid}` reads its kern.proc record
   into a guarded stack buffer. Output includes returned length, structsize, pid at +0x48,
   bounded comm at +0x1bf and a check of the assumed 0x440 layout. A layout/query failure
   does not prevent the independent identity measurements.
2. Raw 612 is called twice with a freshly canary-filled buffer whose leading u64 is `0x10`.
   Output includes return, carry, returned size, u32 at +8, flags at +0xc and every guard word
   from +0x10 onward. A separately initialized `0x40` control reports untouched-buffer status;
   [S05](../../tests/experiments/s05_init_values.expected) tested that invalid size, so its
   EINVAL was not a successful zero-flags measurement.
3. Raw 587 for pid 0 and self prints return/carry, all 17 result qwords (authid, caps, attrs,
   unknown tail), untouched-buffer status and the two guard words beyond 0x88.
4. Raw 610 for self and -1 prints its actual return and carry. No equality with 612+8 or
   expected system ptype is assumed.

There are no resolved libkernel calls in the experiment, device opens, target-process queries,
process injection, execs, budget/identity changes or sysctl writes. All query outputs are local
stack buffers; the runtime's normal evidence logging is the only output operation. The payload
passes the existing builder's checks for zero relocations, zero writable allocated bytes and
entry at zero. No global pointer arrays or absolute function pointers are used.

GoldHEN's host is a system process on the retail console; the self record identifies which
one actually runs the payload. Previous hosts were ScePartyDaemon and SceSpZeroConf
([console session](console-2026-10-19.md)). Record the GoldHEN version alongside the runtime's
firmware stamp and retain the raw capture outside the repository. Elevation may change
capabilities, and **612 has no target-pid argument**, so a host result cannot by itself establish
fs_cleaner's retail word. Future read-only extensions could query other visible pids with
587/610 or read ProcParam/sandbox status; they are not part of this focused probe.

If fs_cleaner cannot be observed in process, its exact 612 answer remains open. A further
read-only method is an already available privileged inspector reading the live target's
Sysmodule classification globals and the kernel fields consumed by the 11.00 612 handler,
after those field locations have been established independently. Global `+0x189c9` alone
only reveals the cached bit-`0x20` decision (also gated by authinfo), not the whole 612 word.
No unsupported remote-pid form of 612, kernel modification or process injection is proposed.

## 7. Validation and handoff

- `python3 tools/contracts/contracts.py gen`: regenerated the policy header; no other generated
  file changed.
- `python3 tools/contracts/contracts.py check`: passed, 365 syscalls, 28 structs and nine binary
  identity entries; the sole console fixture remains the original title default.
- `python3 -m unittest discover -s tools/contracts -p test_authinfo.py`: 15 tests passed.
- From `tests/orbis`, Python 3.14: `-m unittest test_sce_authinfo test_sce_libkernel
  test_start_stubs`: 25 tests passed, including the FreeBSD-header compile check. The initial
  shell-selected Python 3.9 run lacked `tomllib`; the supported interpreter run passed.
- The existing `tests/orbis/build.py` `build_payload` built `t2_proc_type_info.c` with pinned
  LLVM 22.1.8 and the external ps4-abi runtime in `/tmp/op-mol19-payload-hg2cegsc/`.
  Its relocation, writable-section and entry checks passed. No console upload or execution.

The implementation changes the policy and generated table, the two host test modules, the
new probe and this note. Kernel implementation code, architecture/ADRs, FreeBSD source,
build patches and pins are unchanged. No Beads commands or commits were made in this step.
S24 validation and the console probe run remain with the supervisor/owner.
