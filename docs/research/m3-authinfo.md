# M3: Sony process identity (authinfo, process type, IDPS)

**T2 update:** the historical 607/ENOSYS conclusions below are superseded by
[t2-fs-sandbox-type](t2-fs-sandbox-type.md): ShellCore establishes the
(path, 0x88-byte authinfo) ABI. A scoped system-caller file-profile query is
now live; reusing exec profiles for files remains ASSUMED, including the
unmeasured NPXS20001 default. The original console title observations remain valid.

Task `op-gf6.5`. Date: 2026-10-20. Mac, branch `m3/authinfo` from `3c0f777`. Corrections after the Sol review and after the run of `tests/experiments/m3_authinfo.c` on PS4 11.00 (game process, `tests/experiments/m3_authinfo.app.expected`, commit `084d9cf`).
Basis: chapter 08 ("Permissions"), [S16](s16-authinfo.md), [S05](s05-init-libkernel.md), [S23](s23-syscore-boot.md), [s98-17](s98-17-eboot-blockers.md) §13–§19, [m3-sysctl-sony](m3-sysctl-sony.md).

Labels:

- **MEASURED**: measurement on the console or in the VM;
- **READ**: read in the disassembly of decrypted 11.00 modules (locally, capstone 5.0.7, read-only, outside the repository) or in FreeBSD sources at the pin;
- **ASSUMED**: a choice or a conclusion without measurement.

Addresses are virtual addresses of PS4 11.00 modules. The repository contains only descriptions of behaviour, numbers and numeric constants, not bytes or listings from Sony.

## 1. Result in brief

- The kernel gives the Sony process authinfo (0x88 B) and the process type at `exec`, solely from `runtime/policies/authinfo.toml`.
- `tools/contracts` compiles the file to `kernel/sys/compat/sce/sce_authinfo_policy.h` (a table of C initializers, committed). `contracts.py check` rejects drift, as with `syscalls.master`, and compares the `fixture:` entries with the console records in the repository. There is no TOML parser in the kernel and no new build step.
- A binary is recognized by the vnode path of it counted from the root vnode of the jail. An unknown binary gets the title profile, **measured**: authid 0, `caps[0]` = `0x2000000000000000` (bit 61), the rest zero, type 0.
- The 587 `get_authinfo` and 610 `budget_get_ptype` (only the Orbis table) are live, with pid conventions measured on the console, and `machdep.idps` (only the Orbis adapter 202): `name2oid` works, and reading the value through a title ends in SIGSYS, as on the console.
- 607 `get_self_auth_info` stays `missing` (`ENOSYS`): the title on the console gets `ENOENT` for every system path and `EPERM` for its own `eboot.bin`, so the ABI is not established.
- appinfo stays zero at `exec`: the launching process fills it, not the kernel (§5.4).
- System identities (SceSysCore, SceShellCore) remain explicit assumptions: the title cannot read them (607), and caps and attrs are not invented.

## 2. How the kernel gets the policy

### Choice: a generator in `tools/contracts`, header in the repository

| Variant | Assessment |
|---|---|
| TOML parser in the kernel | Rejected: a new format in the kernel, new code parsing input in ring 0. |
| Policy loaded from userspace (sysctl, ioctl, a file read by the supervisor) | Rejected for now: a new interface and a new process, and a window in which a Sony process starts without a policy. Chapter 08 says "solely from this file". |
| Separate build step (generator called from the module Makefile) | Rejected: a new step and a build dependency on Python for the kernel. |
| **Generator in `tools/contracts`, committed output, `check` enforces consistency** | **Chosen.** The same mechanism as `syscalls.master` and `*_layout.h`: one generator on the OpenProspero side (chapter 11), one `contracts` step in `tools/check.sh`, the kernel compiles an ordinary header. |

- Module: `tools/contracts/authinfo.py`. `contracts.py gen` writes the header, `contracts.py check` compares it with the policy file and checks `store:` entries against the store.
- File validation: exactly `[default]` and `[[binary]]`; each entry has `authid`, 4 × `caps`, 4 × `attrs` (u64 as text `0x…`), `ptype` (int 0…0x7fffffff) and `source`.
- `source` is `store:<path relative to the store>`, `fixture:<tests/experiments/….expected>#<record>[+<record>…][; note]` or `assumed: <reason>`. An empty reason is an error. The default profile cannot have `store:` (it does not describe any file).
- `fixture:` points to records `sce.authinfo` of the experiment `m3_authinfo`: the record `A1 587 …` must be successful (rc 0, zero tail, canary untouched) and have the same authid, caps and attrs; the record `A3 610 …` the same process type. Each record must occur exactly once, and a `fixture:` source must cover all fields (at least one A1 record and one A3 record); fields not measured require an `assumed:` entry.
- The path must be absolute, normalized (no `.`, `..`, `//`, no trailing `/`), made of printable ASCII characters without quotes and backslash, at most 1023 bytes. A duplicate is an error.
- A `store:` entry points to `<module>.authinfo.json` in the format of S16 (`ps4-abi-authinfo/1`). `check` compares `source_path`, authid, caps and attrs. The store is outside the repository (`$PS4ABI_STORE`, by default `~/ps4-abi-store`). A missing store with an existing `store:` entry is an error, not a skip. Today there is no `store:` entry at all (S16: the store has no authinfo), so `check` does not read the store.
- The header also keeps the source of each entry as a comment.

### Identity key: the vnode path in the jail

The kernel walks up the vnode tree from the executed file (`vn_vptocnp(9)`: name and parent, from the name cache or `VOP_VPTOCNP`), until it reaches the root vnode of the calling jail (`cr_prison->pr_root`, a field fixed since the jail was created; `rootvnode` for prison0). The root of a mounted file system passes to the covered vnode, like `vn_fullpath_dir()` (with the same check of unmounting under the vnode lock). The assembled path is compared exactly, byte by byte, with the paths from the policy. Reaching `rootvnode` before `pr_root` means "outside the jail".

Why a walk over vnodes (review by Sol, two rounds): the string `pr_path` is fixed when the jail is created and does not follow a rename of a directory on the host, and two separate `vn_fullpath_global` calls (for the file and for `pr_root`) do not share a snapshot: a rename of the root directory between them gave a correct SysCore a title profile. The walk ends at the vnode identity of `pr_root`, so the name of the root directory and its ancestors is not read at all. I chose the walk instead of retrying with validation, because the FreeBSD KPI gives it cleanly: `vn_vptocnp`, `VV_ROOT`, `mnt_vnodecovered`/`v_mountedhere`, `VN_IS_DOOMED` and `rootvnode` are exported, and the loop is the same as in `vn_fullpath_dir` (static). A rename of a component *below* the root of the jail during the walk may give a mixed name, as in any `vn_fullpath`; the result is then at most a title profile.

| Candidate | Assessment |
|---|---|
| **Walk over vnodes to `pr_root`** | **Chosen.** The same paths as on the console (`/system/sys/SceSysCore.elf`), works for ELFs from a dump and for fake SELF, the cost of one walk over the name cache per `exec`. |
| String `pr_path` | Rejected (review by Sol): does not follow a rename of the root directory of the jail. |
| Two `vn_fullpath_global` (file and `pr_root`) and truncation of the prefix | Rejected (review by Sol): no shared snapshot; a rename between calls breaks the match. |
| Path given to `execve` (`imgp->execpath`) | Rejected: relative to the chroot, does not resolve symlinks, depends on the caller. |
| `vn_fullpath_jail` | Rejected: for a process outside the jail the first `chroot` sets `pwd_jdir` (READ, `pwd_chroot`, `kern_descrip.c`), so a chroot would change the identity. |
| Hash of the file content | Rejected for now: reads the whole file at every `exec`; a file on the image (fake SELF) has a different hash from the ELF in the store; the store has no hashes. May return as an extra field of an entry. |
| SELF header fields (authid, program type) | Rejected: ELFs from a dump have no SELF header (S16), the header carries neither caps nor attrs, and in a fake SELF the authid is the tool's default value. The header is not authenticated (`sce_image.c`). |

**Trust.** Recognition by name is only as reliable as the file tree. Whoever can create a file under a path from the policy (or replace `/system` in the jail) gets the system identity. The precondition is therefore `/system` in the jail mounted read-only by the supervisor and not writable by processes of the jail; the kernel does not check this today. Until this condition is enforced (a task of the supervisor), the system entries cannot be the basis of a security decision in the kernel.

Consequences (checked by tests in the guest and on the host):

- **A symlink** is not an identity: the vnode name of the target counts.
- **chroot** does not change the path (the walk ends at `pr_root`, not at the chroot directory). The Sony process has no `chroot` anyway (61 is blocked, chapter 03).
- **Jail**: the path counts from the root of the jail, with a boundary at a component (`/j/orbis` does not match `/j/orbisx/...`); a rename of the root directory or of its ancestors on the host, also during the walk, does not change the result. Mount points (e.g. `/system` from nullfs) are walked through.
- **Hard link**: the name cache may return any name of the same file; a link in a writable directory gives at most the title profile or the same entry.
- **Unresolved name** (no entry in the name cache, vnode reclaimed, unmounted during the walk, file outside the jail, a vnode that is not a regular file): title profile and one line `sce: … unsupported authinfo: … not resolved` in the log (with a limit). This is the safe direction: the title profile is the least privileged and measured, so an error never raises a process to the system identity, and the title behaves as on the console.
- authinfo **does not give FreeBSD privileges**: it does not change `ucred`, does not pass through `priv(9)` or MAC. The only effect in the kernel is reading `machdep.idps` (§5.5).

## 3. Default profile and entries

The default profile (`[default]`) is the title profile: every binary not on the list, including titles (`/app0/eboot.bin` has the same path in every game).

| Field | Value | Basis |
|---|---|---|
| authid | 0 | MEASURED: `A1 587 getpid` and `A1 587 pid0` in `m3_authinfo.app.expected` (TMPS10054, PS4 11.00) |
| caps[0] | `0x2000000000000000` (bit 61) | MEASURED, as above |
| caps[1..3], attrs[0..3], +0x48…+0x87 | 0 | MEASURED ("rest-zero 1", canary under +0x88 untouched) |
| ptype | 0 | MEASURED: `A3 610 getpid` and `A3 610 pid-1` |

Effect of bit 61 and the absence of bit 62: libkernel chooses the default thread stack size from the second branch (READ 0x33484–0x334a1); the predicates of bit 61 in libkernel, Sysmodule, Http/Ssl and AudioIn/Camera (S16) are true. The values are one measurement of one application (the experiment host, a developer package); that every title has the same ones is ASSUMED.

Entries in the file:

| Path | authid, caps, attrs | ptype | Source |
|---|---|---|---|
| `/system/sys/SceSysCore.elf` | 0 | 2 | `assumed:` SysCore compares 610 with 2 (READ SysCore +0x17c06, in the child after `rfork`); the rest unmeasured |
| `/system/vsh/SceShellCore.elf` | 0 | 2 | `assumed:` as SysCore (process started by SysCore, S23) |

Zero caps of system processes (less than a title) are almost certainly inconsistent with the console, but the title cannot read them (607 gives `ENOENT`), and any other choice would be invented. Measurement requires a privileged process on the console (587 for the pid of a service) or a dumper with 607 (S16 §4).

## 4. Contracts and tests

- `contracts/orbis/syscalls.toml`: 587 and 610 have `status = "partial"`, a prototype and a test; 607 returns to `missing`. 587 overrides a live FreeBSD number (`timerfd_settime`): `overrides_freebsd`. 610 lies beyond the end of the stable/15 table (605).
- `contracts/orbis/types.toml`: `struct sce_authinfo` (0x88 B, alignment 8, authid +0, caps +0x08, attrs +0x28, the rest +0x48) with the facts `read:libkernel.sprx@11.00#…` (§5.1).
- Tests in the guest: `tests/orbis/images/authinfo.c` run five times (from an unknown path, from `/system/sys/SceSysCore.elf`, through a symlink, in a `chroot`, in a jail). The title values are written into the test from the console records, independently of the generated table; the system entry the test takes from the table (values ASSUMED). It checks the pid conventions 587/610, 16 guard bytes after 0x88, an untouched buffer on every error (`ESRCH`, `EFAULT`, `ENOSYS`), 607 as an `ENOSYS` probe (`ENOSYS_PROBE_GET_SELF_AUTH_INFO`, so the contract cannot revive it without changing the test), a second Orbis process, a native process and `name2oid` for `machdep.idps`.
  `tests/orbis/images/authinfo_idps.c` runs in its own process: after a successful `name2oid` it reads the value, and `run.py` checks that the shell reports 128 + 12 (SIGSYS). `authinfo_native.c` checks that 587 is still `timerfd_settime` (`EBADF`), 607 and 610 give `ENOSYS`, and the native sysctl does not know `machdep.idps`.
- Host tests: `tools/contracts/test_authinfo.py` (file validation, `store:` on the default profile rejected, generator, header compilation, comparison with the store and with the console records), `tests/orbis/test_sce_authinfo.py` (production `sce_authinfo.c` with doubles: path matching, the jail boundary, a rename of the root directory and of an ancestor injected before each step of the walk, mount points, unmounting, unresolved names, the vnode reference count, pid conventions, untouched buffer on errors; compilation with FreeBSD headers at the pin) and `test_sysctl_sony.py` (SIGSYS for the title, value for a profile from the list).

## 5. ABI

### 5.1 587 `get_authinfo(pid, info)`

| Element | Value | Proof |
|---|---|---|
| Number and stub | 587, libkernel 0x1c70 (export `igMefp4SAv0`) | MEASURED (orbdata `kernel.json`) |
| Arguments | `rdi` pid, `rsi` buffer 0x88 B | READ: the predicates 0x1e400–0x1f800 zero 0x88 B and pass their argument as pid; libkernel calls them with `getpid()` (0x22b11, 0x33482) |
| `getpid()` and 0 | the calling process, result 0, exactly 0x88 B | MEASURED (A1) |
| −1 | `ESRCH`, buffer untouched | MEASURED (A1 `pid-1`: rc 3, canaries) |
| Layout | authid +0, caps[0..3] +0x08, attrs[0..3] +0x28, +0x48…+0x87 zero | READ (S16, predicates: authid 0x1e620, `caps[0]` bit 62 0x1e500, `attrs[0]` 0x1e400); zero tail MEASURED |
| Another pid > 0 | visible (`p_cansee`) Orbis process; otherwise `ESRCH`, an error of `p_cansee` passes on | ASSUMED, rule of `kern.proc.appinfo` |
| Native process, nonexistent, pid < −1 | `ESRCH`, buffer untouched | ASSUMED |
| Bad buffer | `EFAULT` | ASSUMED (copyout) |

### 5.2 607 `get_self_auth_info` — not implemented

| Element | Value | Proof |
|---|---|---|
| Number and stub | 607, libkernel 0x1e90 (export `p2xgfB-30g8`) | MEASURED (orbdata) |
| First argument | a pointer | READ: SysCore at +0x17a48 checks it against NULL and passes it to 607 (+0x8de4c) |
| Title on the console | `ENOENT` for SceSysCore, SceShellCore, libkernel, Sysmodule, `/system` and a missing path; `EPERM` for `/app0/eboot.bin`; buffer untouched | MEASURED (A2) |
| In our system | `missing`, `ENOSYS` with an entry in the log (`orbis_nosys`) | — |

The result does not confirm that the argument is a path (`ENOENT` for existing files may mean the sandbox of the title, another namespace or another kind of argument), so an implementation with fixed paths would be a guess. To be established: a measurement from a system process.

### 5.3 610 `budget_get_ptype(pid)`

| Element | Value | Proof |
|---|---|---|
| Number and stub | 610, libkernel 0x1ed0 (no export) | MEASURED (orbdata) |
| Wrapper | `sceKernelGetProcessType(pid)` (0x233e0) returns `rax` from 610, the error as an SCE code | READ |
| `getpid()` and −1 | process type (title: 0) | MEASURED (A3); libc calls with `getpid()` (0x999) and −1 (0x2e7d1), READ |
| 0 | `ENOSYS`, no signal | MEASURED (A3 `pid0`: rc 78) |
| Result | `ptype` from the policy in `rax` | ASSUMED: on the console the type belongs to the budget (568/571); until the budgets we take it from the policy |
| Another pid > 0, pid < −1, native | as 587 | ASSUMED |

### 5.4 appinfo (`kern.proc.appinfo`, 0x48 B)

Unchanged: zero at `exec`. `sceKernelSetAppInfo` (libkernel 0x1e0f0, export `CkomU+GYCQ8`) is a sysctl write `{1, 14, 35, pid}` with 0x48 B (READ), and SysCore calls it for the child at spawn (+0x17234, S23). The values are therefore given by the launching process, not by the kernel. The only measurement (S05 V2, the GoldHEN host process) describes a process started by the console launcher and says nothing about the values at `exec` itself. The write through 202 is `op-s98.11`.

### 5.5 `machdep.idps` (16 B)

| Element | Value | Proof |
|---|---|---|
| Who reads it | `sceKernelIsDevKit`, `IsGenuineDevKit`, `IsTestKit`, `IsGenuineTestKit`, `IsCEX`, `IsGenuineCEX`, `IsGenuineKratosCex`, `IsKratos`, `IsGenuineN`, `GetProductCode`, `GetIdPs`, `IsAllowedToSelectDvdRegion` (0x1ba10–0x1c07c) through `sysctlbyname`, 16 B | MEASURED (orbdata `kernel.json` `calls`) and READ |
| `name2oid` | success, OID 8 B (two components) | MEASURED (A4) |
| Reading the value through a title | the process dies of SIGSYS (12) | MEASURED (A4: no `run.end`, signal 12) |
| In ours, title | `tdsignal(td, SIGSYS)` to the calling thread only for this read, result `ENOSYS` (as `nosys()`); `SV_SIGSYS` for Orbis stays disabled | choice; the signal matches the measurement, errno with the ignored signal ASSUMED |

Signal masking and which thread the console directs the signal to are not measured; our behaviour is the `tdsignal` semantics of FreeBSD (a blocked signal waits as pending, the call returns `ENOSYS`).
| In ours, profile from the list (system processes) | 16 B: bytes 4–5 = `01 83`, the rest zero | ASSUMED: access by system processes is unmeasured; we assume they read it (the family `IsDevKit`/`IsCEX` is in the libkernel of every process). Meaning of +4 (big-endian): 0x0181 DevKit, 0x0182 TestKit, 0x0183…0x0191 CEX, 0x01a0 Kratos (READ); 0x0183 is the lowest CEX code, the region unmeasured; no IDPS of a console is copied |
| Metadata, `next` | consistent with the adapter, no signal | — |

The native FreeBSD sysctl tree does not change: a native process gets `ENOENT` for `machdep.idps` (test in the guest).

## 6. Isolation from FreeBSD

- 587 and 610 are only in the Orbis table (607 is not live anywhere). The native 587 is `timerfd_settime`; 607 and 610 do not exist in stable/15 (test in the guest).
- The target 587/610 must have the Sony `p_sysent`; a native process gets `ESRCH`.
- authinfo and ptype lie in `p_emuldata` (`struct sce_proc`, under `sp->lock`), set only in `imgact_sce` (together with the `title` flag). `fork` from an Orbis process is not live yet (`op-s98.9`); when it is, the copy of `sce_proc` must copy authinfo, ptype and `title` (ASSUMED: the child inherits the identity up to `exec`).

## 7. FreeBSD interfaces used in this task (for the ADR-011 table)

| Interface | Where | Notes |
|---|---|---|
| `vn_vptocnp(9)`, `vref`/`vrele`/`vput`, `vn_lock` | `sce_authinfo.c` | walk up to `pr_root`; every reference released |
| `rootvnode`, `VV_ROOT`, `v_mount->mnt_vnodecovered`, `v_mountedhere`, `VN_IS_DOOMED` | `sce_authinfo.c` | walk through mount points as `vn_fullpath_dir` |
| `struct prison` `pr_root` through `td_ucred->cr_prison` | `sce_authinfo.c` | field `(c)`: fixed since the jail was created |
| `pfind`, `p_cansee`, `PROC_LOCK`/`PROC_UNLOCK`, `P_WEXIT` | `sce_authinfo.c` | the same rule as `sce_sysctl.c` |
| `tdsignal(9)` with `SIGSYS` | `sce_sysctl.c` | as `kern_nosys`, under `PROC_LOCK` |
| `copyout(9)` | `sce_authinfo.c` | after releasing the locks |
| `sx_assert`, `sx_slock`/`sx_sunlock` | `sce_authinfo.c`, `sce_sysctl.c` | the `sce_proc` lock |

## 8. What was not done

- System identities not measured (§3); 607 not implemented (§5.2).
- At M3, no policies in the kernel based on authinfo apart from reading `machdep.idps`.
  T2 subsequently uses the same default/title versus listed/system boundary to select the exec
  libkernel variant; see [t2-libkernel-sys](t2-libkernel-sys.md). This does not establish Sony's
  exact authinfo predicate or the relationship to budget process types.
- appinfo unchanged (§5.4). 612 `get_proc_type_info` stays `missing`.
- Enforcement of `/system` read-only in the jail: a task of the supervisor (§2).
- Chapter 08 and the ADR were not changed (the supervisor does it). Proposal for 08, the point "Source in the repository" and "What the kernel must answer": "The kernel does not read TOML: `tools/contracts` compiles the file to `sce_authinfo_policy.h`, and `contracts.py check` enforces consistency, also with the console records (`fixture:`). A binary is recognized by the vnode path relative to the root directory of the jail (walk over vnodes to `pr_root`), so the policy is as reliable as `/system` read-only, which the supervisor enforces. An unknown binary gets the measured title profile (authid 0, `caps[0]` bit 61, type 0); system processes have explicit assumptions. The kernel answers 587 and 610 with the pid conventions of the console (587: 0 = me, −1 = `ESRCH`; 610: −1 = me, 0 = `ENOSYS`); 607 stays `ENOSYS` until the ABI is established; a title reading `machdep.idps` gets SIGSYS as on the console (`docs/research/m3-authinfo.md`)."

## 9. Measurement on the console

`tests/experiments/m3_authinfo.c`, result `tests/experiments/m3_authinfo.app.expected` (PS4 11.00, game process TMPS10054, 2026-10-20):

- A1: 587 `getpid()` and 0: rc 0, authid 0, `caps[0]` = `0x2000000000000000`, the rest zero, nothing past 0x88; −1: `ESRCH`, buffer untouched.
- A2: 607: `ENOENT` for every system path, directory and missing path; `EPERM` for `/app0/eboot.bin`; buffer untouched.
- A3: 610 `getpid()` and −1: 0; 0: `ENOSYS`.
- A4: `machdep.idps`: `name2oid` rc 0, 8 B; reading the value killed the title with the signal SIGSYS (no `run.end`).

Open questions:

1. Authinfo and the type of system processes (SysCore, ShellCore): requires a measurement from a privileged process or a dumper with 607.
2. ABI of 607 (path or another argument; whether `ENOENT` is the sandbox of the title).
3. Whether 587/610 for another pid requires permissions or zeroes caps.
4. Whether system processes can read `machdep.idps`, and what the code of the CEX region is.
5. Process types (0/1/2…) and their relation to the budgets 568–571.
6. Whether every title has the same profile as the experiment host (developer package).
