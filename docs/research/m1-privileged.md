# M1: policy for privileged calls for Sony processes (`op-5xv.8`) — design

Status: **accepted and implemented** (decisions, console results and implementation in point 7). Markers: **MEASURED** (measured),
**READ** (read in the source), **ASSUMED** (assumed). Data: orbdata `f35563c` (read-only via git), FreeBSD `03d26200a599`,
OpenProspero `main` at `2f7d0d8`. Scope: only the privileged call policy; `fork`/`vfork`/`rfork` with `p_emuldata` is `op-s98.9`.

## 1. Number list (MEASURED: records, FreeBSD `syscalls.master` at the pin, orbdata)

"Reaches" means:

- **libkernel:** a stub in `kernel.json` or an export that executes the number (`core.json`);
- **other libraries:** an import of a libkernel export in `kernel.json` of one of the 22 measured libraries
  or of the 391 images (`measured/ps4/images`), searched by NID (`external/ps4libdoc/known-names.json`)
  in all of `measured/ps4` outside the libkernel directories.

### List from chapter 03

| Group | nr | Record (class, status) | FreeBSD entry | Who reaches it in orbdata |
|---|---|---|---|---|
| kld | 304 `kldload`, 305 `kldunload`, 306 `kldfind`, 307 `kldnext`, 308 `kldstat`, 309 `kldfirstmod`, 337 `kldsym` | `freebsd`, `missing` | `STD` | only the libkernel export of the same name and a stub in `libkernel_devtoollog`. **No other library or image imports these exports** |
| kld | 444 `kldunloadf` | `freebsd`, `missing` | `STD` | only non-exported stubs (`libkernel` 0x1670, `libkernel_devtoollog`) |
| mount | 21 `mount`, 22 `unmount`, 378 `nmount` | `freebsd`, `missing` | `STD` | as above: export of the same name, devtoollog; no imports |
| reboot | 55 `reboot` | `freebsd`, `missing` | `STD` | libkernel exports `reboot` and `sceKernelReboot` (and `2wKjID0iGVM`). `sceKernelReboot` is not imported by any image (it appears only in `libkernel_web`, a libkernel variant) |
| swap | 85 `swapon` | `freebsd`, `missing` | `STD` | export `swapon`, devtoollog; no imports |
| swap | `swapoff` (424 `COMPAT13`, 582 `STD`) | **no record** (S06 does not classify it) | | nobody |
| chroot | 61 `chroot` | `freebsd`, `missing` | `STD` | export `chroot`, devtoollog; no imports |
| ktrace | 45 `ktrace` | `freebsd`, `missing` | `STD` | export `ktrace`, devtoollog; no imports |

### Other privileged calls

| nr | Record | Who reaches it in orbdata | Notes |
|---|---|---|---|
| 390 `kenv` | `freebsd`, `missing` | export `kenv`; no imports | write and reset require privileges (READ) |
| 50 `setlogin` | `freebsd`, `missing` | export `setlogin`; no imports | `PRIV_PROC_SETLOGIN` |
| 26 `ptrace` | `freebsd`, `missing` | export `ptrace`; no imports | debugging another process |
| 122 `settimeofday` | `freebsd`, `missing` | **`libSceRtc` imports `sceKernelSettimeofday` (2 calls)** | `PRIV_SETTIMEOFDAY` |
| 233 `clock_settime` | `freebsd`, `missing` | **`libSceRtc` imports `clock_settime` (2), `libSceSystemService` imports `sceKernelNotifySystemSuspendStart` (1), which reaches 233** | `PRIV_CLOCK_SETTIME` |
| 140 `adjtime` | `freebsd`, `missing` | only non-exported stubs | `PRIV_ADJTIME` |
| 23, 126, 127, 182, 183 (`setuid` and family) | `freebsd`, `missing` | `libSceLibcInternal` imports `seteuid`/`setegid`; `libkernel_web` the rest | credentials; Sony processes run as root today |
| 329 `sched_setscheduler` | `freebsd`, `missing` | `libSceLibcInternal` | real-time priorities require privileges |
| 203/204/324/325 (`mlock`…) | `freebsd`, `missing` | `libSceFont*`, `libSceAvcap`, `libScePsm` and others (`sceKernelMlock`) | privilege only beyond `RLIMIT_MEMLOCK` |
| `jail*` (338, 436, 506–508), `acct` (51), `quotactl` (148), `ntp_adjtime` (176), `mknod` (14, 498) | no record | nobody (14 and 498: only non-exported devtoollog stubs) | stay `UNIMPL` |
| 559 | `sony` `set_vm_container` | `sceKernelSetVmContainer` | on FreeBSD this is `mknodat`, but the number is Sony's; outside the policy |

### Calls still live today through which a Sony process has privileges (gap G-P1)

- **202 `__sysctl` (adapter, `partial`):** everything except `hw.pagesize` goes to FreeBSD's `sys___sysctl`
  (READ `sce_vm.c:166–190`). Writing to a sysctl without `CTLFLAG_ANYBODY` requires `PRIV_SYSCTL_WRITE`
  (READ `kern_sysctl.c:2388–2400`).
  - MEASURED: an Orbis process has this privilege. `events.c` writes `debug.sce_event_post`
    (`CTLFLAG_WR`, no `ANYBODY`) and the check passes in every `check.sh`, because the tests run as root.
  - A Sony process can therefore today write any sysctl.
- **165 `sysarch` (`freebsd`, `implemented`):** covers `I386_SET_IOPERM`, which requires only `PRIV_IO`
  (READ `sys_machdep.c:471`). Root in a Sony process gets access to I/O ports.
  (`dynlib/main.c` uses only `AMD64_SET_FSBASE`.)

## 2. Mechanism: what a suspended call returns and where the policy lives

### What PS4 returns

**No facts.** MEASURED: there is no hardware run or result in orbdata `hardware/`, in
`ps4-abi-console-run/hardware` or in `orbsdk` (`abi/`, `docs/`) that calls any of these. The names appear
only in export lists and declarations. We do not know whether PS4 returns `EPERM`, `ENOSYS`, or something else.

**Proposal:** suspended calls stay `UNIMPL`, that is `ENOSYS`, the line `orbis: pid … unknown syscall N`
and the probe `orbis:::nosys`.

- This is today's state (all are `missing`) and the rule of chapter 03 ("the rest returns `ENOSYS`
  with a diagnostic entry").
- The value from the console changes this only if a measurement shows a different one. A console experiment
  (later, with the owner) calls each number with arguments that change nothing:
  - `kldstat(-1, NULL)`, `kldfind("")`;
  - `unmount("", 0)`, `nmount(NULL, 0, 0)`;
  - `chroot("")`, `ktrace("", 0, 0, 0)`, `swapon("")`;
  - **without** `reboot`, because there is no argument for it that has no effects.
- The result will show whether the game process gets `ENOSYS`, `EPERM` or an argument error.

### Where the policy lives

- **(A) Table and contract (proposal for M1).**
  - A suspended call has no live entry, so there is no mechanism in the kernel: the number goes to `orbis_nosys`.
  - The contract records the decision (point 3), and `check` does not allow it to be bypassed.
  - Zero moving parts at run time.
- **(B) priv(9) through MAC for gap G-P1.** A `mpo_priv_check` hook in the personality module: a process with
  `p_sysent == sce_exec_sysvec` gets no privileges outside the allowed list.
  - READ: `options MAC` is in GENERIC (line 87), and `priv_check_cred` calls `mac_priv_check` (`kern_priv.c:104`).
  - One place covers all paths to privileges: sysctl writes, `sysarch IOPERM` and every future live call
    (ioctl, `setuid` once it comes alive, `mlock` above the limit).
  - The hook receives `cred`, not the process; identifying via `curthread->td_proc->p_sysent` is an
    approximation (privileges are usually checked against the current thread; ASSUMED for all paths).
    The alternative is a MAC label on `ucred` assigned at `exec`.
- **(C) Jail (`jail`) at `exec`.** Rejected.
  - It changes more than the policy requires: hostname, visibility of mounts and sysctls, network, devfs.
  - It does not cover the list: `chroot` and `ktrace` are allowed in a jail (READ `prison_priv_check`).
  - That is more moving parts than (A) and (B) together (ADR-010).
- **(D) Adapters for 202 and 165:** 202 rejects writes outside the allowed list, and 165 passes only
  `FSBASE`/`GSBASE`/`TLSBASE`/`XFPUSTATE`/`PKRU` operations. Less code than (B), but every future live
  call has to be reviewed separately.

**Recommendation:**

- (A) now, for the list from chapter 03 and `kenv`, `setlogin`, `ptrace`.
- For G-P1 a decision between (B) and (D) (D3 below). I prefer (B): one FreeBSD hook instead of reviewing
  each call, in line with ADR-010.
- G-P1 is a kernel change, so I do not make it without consent.

## 3. How the contract records the policy

- **New record field** `withheld = "<reason in one line>"`. Requirements:
  - only class `freebsd`;
  - live statuses (`partial`, `implemented`) are a named error (`withheld`), just like a live record on the `ENOSYS` probe;
  - the reason is required (one line, no control characters, like `override_reason`).
- **Generator:** output unchanged. The entry stays `UNIMPL`, so `syscalls.master` and `orbis_*.c/h` are byte for byte
  as today (to be measured at implementation).
- **Report:** a new total "withheld (policy)" with the list of numbers.
- **Records with `withheld`:** 304–309, 337, 444, 21, 22, 378, 55, 85, 61, 45, 390, 50 and 26.
  - 18 numbers in total. Reasons: "kernel modules" (kld*), "mounting" (mount), "system restart" (55), "swap" (85),
    "change of root" (61), "kernel tracing" (45), "kernel environment" (390), "session login" (50),
    "debugging other processes" (26).
  - Whether to keep 26 `ptrace` in this group: D2.
- **Without `withheld`, decided separately (D4):** 122, 233 and 140 (setting the time), because `libSceRtc`
  and `libSceSystemService` reach them.
- **Probe 304:** stays an `ENOSYS` probe in `parallel_orbis.c`. `withheld` and the probe independently
  forbid revival, which is consistent.

## 4. Tests in the guest (without side effects)

- **Image `tests/orbis/images/privileged.c`:** for each of the 18 numbers a call with arguments that have no
  effects (as in the console experiment; for 55 zero arguments). The call never reaches FreeBSD code,
  because the number is `UNIMPL`, so `reboot` is safe here too.
  - Check per group: "kld*: 304–309, 337, 444 fail ENOSYS" and similarly; the process survives.
  - `run.py` checks, by the image's pid, the line `unknown syscall N` in `dmesg` for each number.
    `ppsratecheck` 10/s: the image calls 18 numbers, so a short gap between groups is needed, or the log limit
    raised in the test (to be decided at implementation; no `sleep` as synchronization).
- **G-P1 (after decision D3):**
  - a write to `kern.hostname` through 202 (restored at once) should give `EPERM`, and a read works;
  - `sysarch(I386_SET_IOPERM)` should give `EPERM`;
  - a native process (from `op-5xv.4`) does the same and gets success;
  - `debug.sce_event_post` (test `events.c`) then has to be marked `CTLFLAG_ANYBODY` or added to the allowed list.
- **Anchors:** `withheld` records are not live, so they do not need anchors. The checks in `privileged.c`
  are the evidence of the policy, not of the records.

## 5. Chapter 03 assumption against the facts

- **Confirmed (MEASURED)** for `kld*`, `mount`/`unmount`/`nmount`, `reboot`, `swapon`, `chroot` and `ktrace`:
  none of the 22 libraries nor any of the 391 images in orbdata imports their exports. They are reached only by
  libkernel exports of the same name (thin wrappers) and `libkernel_devtoollog`. Withholding them takes nothing
  that Sony libraries use.
- **Extended:** `kenv`, `setlogin` and `ptrace` have the same shape (only an export of the same name).
- **Changed:**
  - Setting the time (122, 233, 140) cannot be withheld blind, because `libSceRtc` and `libSceSystemService`
    call them. This is decision D4.
  - Chapter 03 does not mention privileges reachable through calls that are already live (202 and 165, G-P1),
    and this is today a real route to root privileges for a Sony process.

## 6. Decisions

- **D1:** mechanism (A), that is the `withheld` field in the contract, `UNIMPL` in the table and rejection in
  `check`, for the 18 numbers.
- **D2:** whether to withhold 26 `ptrace` (debugging other processes), or leave it `missing` with no policy
  until needed (e.g. a Sony debugger).
- **D3:** G-P1 through the MAC hook `mpo_priv_check` in the personality (B), through adapters 202 and 165 (D),
  or postpone to M2. This is a kernel change.
- **D4:** setting time: leave `missing` (`ENOSYS`, `libSceRtc` gets an error), mark `withheld` despite the imports,
  or plan an adapter (e.g. `EPERM` as on PS4, if measurement shows it).
- **D5:** the console experiment from point 2 as an entry in `tests/experiments/` now (to run with the owner), or later.

## 7. Decisions, console result and implementation

### Decisions

- **D1:** mechanism (A). `withheld` field (one-line reason, class `freebsd` only); a live status with `withheld`
  is an error named `withheld`. Generator output unchanged, report with a total.
- **D2:** 26 `ptrace` withheld. The list has 18 numbers: 304–309, 337, 444, 21, 22, 378, 55, 85, 61, 45, 390, 50 and 26.
- **D3:** G-P1 fixed with adapters (D), not with a MAC hook.
  - Reasons: adapters are narrow and easy to review, do not require an assumption about `cred` and `curthread`,
    and the personality already has adapters.
  - **The `mac_priv_check` hook becomes a candidate when a third live call with a path to privileges appears.**
- **D4:** setting time (122, 233, 140) stays `missing` (`ENOSYS`), without `withheld`. The console decides.
- **D5:** experiment `tests/experiments/m1_privileged.c` written and run.

- **Amendment 2026-10-21 (owner decision, replaces D3; `op-gf6.24`,
  [m3-sony-jail.md](m3-sony-jail.md)):** G-P1 and every later live path to a privilege are closed by
  a FreeBSD jail, not by adapters (D3 as decided) and not by a MAC hook (the abandoned `op-gf6.23`,
  branch `m3/mac-priv`). `imgact_sce` refuses to exec a Sony image in prison0 (`EPERM`), so every Sony
  process is jailed; the jail `sony` (`tools/build/jail.conf`) denies what `prison_priv_check` denies,
  hides prison0 processes and allows sysctl writes only for `CTLFLAG_PRISON`/`CTLFLAG_ANYBODY` OIDs.
  This closes the 202 write gap (`op-s98.11`) with the probes `sysctl-write` and `sysctl-hostname` as
  evidence. The 165 adapter stays as the operation contract; `debug.sce_event_post` became
  `CTLFLAG_PRISON` (the hook acts on the caller only). The "third live call" trigger for a
  `mac_priv_check` hook above no longer applies. Follow-up, not done here: inside the jail most of
  the 18 `withheld` numbers are denied by the jail itself, so D1/D2 could shrink to kld*, chroot and
  ktrace (plus a decision on setlogin and ptrace); m3-sony-jail.md §9.

### Console result (MEASURED, PS4 11.00, 2026-10-19, `tests/experiments/m1_privileged.expected`)

**Caveat:** GoldHEN runs the payload in a system daemon (`ScePartyDaemon`), which it elevates itself
(`docs/research/console-2026-10-19.md`). The `EPERM` and success responses therefore describe this elevated
process, not an ordinary game.

| Call | PS4 | Reading |
|---|---|---|
| `kldstat(-1)`, `kldfind("")`, `kldnext(0)` | `ENOSYS` (78) | **The PS4 kernel itself answers kld* with `ENOSYS`, even to an elevated process. Consistent with `UNIMPL` from D1** |
| `mount("","")` | `ENOENT` | the call exists; order differs from FreeBSD 15 (`EINVAL`) |
| `nmount(NULL,0)` | `EINVAL` | exists (`iovcnt` check) |
| `unmount("")` | `EINVAL` | exists; permission check passed (elevated process) |
| `swapon("")` | `EPERM` | permission denied even in an elevated process |
| `chroot("")` | `EPERM` | denied; FreeBSD 15 would give `ENOENT` (lookup before permission), so PS4 checks permission earlier or blocks `chroot` separately |
| `ktrace("",SET,0)` | `EINVAL` | exists (no facility) |
| `kenv(GET,missing)` | `ENOENT` | exists, read works |
| `setlogin(long)` | `EINVAL` | permission check passed, name rejected |
| `ptrace(READ_D,99999)` | `EPERM` | denied before the pid lookup (FreeBSD: `ESRCH`) |
| `settimeofday(NULL,NULL)` | 0 | permission to set the time exists (elevated process) |
| `clock_settime(MONOTONIC)` | `EINVAL` | permission passed, or clock id checked first |
| `adjtime(NULL,&old)` | 0 | read works |

- **Conclusions:**
  - kld* is `ENOSYS` on PS4 too, which confirms withholding directly.
  - The other withheld calls exist in the PS4 kernel, and some deny even an elevated process (`swapon`, `chroot`, `ptrace`).
  - What an ordinary game gets is not measured. `ENOSYS` in OpenProspero stays as decision D1.
  - Setting the time works in an elevated process. For a game the measurement is still open (D4).

### What was done

- **Contract:**
  - `withheld` on 18 records (reasons: kernel modules, mounting, restart, swap, change of root,
    kernel tracing, kernel environment, session login, debugging other processes);
  - `check_records` rejects a live status (`withheld: syscall N: withheld from Sony processes …`),
    a class other than `freebsd`, and an empty or multi-line reason;
  - report: "withheld from Sony processes (policy, op-5xv.8): 18 (…)".
  - MEASURED: with only the `withheld` fields (165 in memory as on `main`), the generated `syscalls.master`
    is byte for byte the same as on `main`; entries stay `UNIMPL`.
- **202 `__sysctl` (`kernel/sys/compat/sce/sce_priv.c`, `sce_vm.c`):**
  - reads unchanged;
  - a request with a new value passes only for the `CTL_SYSCTL` meta tree (`name2oid` and other queries
    that take input as a new value and change nothing) and for OIDs from the `sce_sysctl_writable` list;
  - the rest: `EPERM` and the line `sce: … unsupported sysctl: write to …`.
  - The list has one entry: `debug.sce_event_post`, the anchor for the tests. No live record needs any other OID:
    orbdata has no facts about sysctl writes, and the only write in the tests is `events.c` (MEASURED).
  - The names on the list are translated to kernel OIDs by `sysctl.name2oid` (`kernel_sysctl`), without the
    internal sysctl API.
- **165 `sysarch`:** record changed from `freebsd` to `adapter` (`overrides_freebsd`, prototype
  `int orbis_sysarch(int op, _In_z_ char *parms);`); S06 classifies it as `freebsd`, but the policy restricts the operations.
  - **Choice:** only `AMD64_GET_FSBASE` (128) and `AMD64_SET_FSBASE` (129) pass.
    - MEASURED in orbdata: the only operation constant passed to 165 is 0x81 (`AMD64_SET_FSBASE`,
      through `amd64_set_fsbase` in libkernel);
    - no image imports `sysarch` or `amd64_set_fsbase`;
    - our tests use only `AMD64_SET_FSBASE` (`dynlib/main.c`); the read is a read-only pair.
  - `GSBASE`, `TLSBASE`, `XFPUSTATE` and `PKRU` are not reached, so they give `EINVAL`.
  - `I386_SET_IOPERM` gives `EPERM`; every other operation gives `EINVAL`, as unknown in FreeBSD
    (consistent with `s06_edge`: `sysarch(999)` gives `EINVAL`).
  - Anchor 165: "sysarch(AMD64_SET_FSBASE)" in `dynlib/main.c`.
- **Tests in the guest (`tests/orbis/images/privileged.c`, `run.py`):**
  - 4 checks of withheld groups (`ENOSYS`; `reboot` is safe because the number is `UNIMPL`);
  - `name2oid` and reading `kern.hostname` work, writing gives `EPERM`, and the name does not change;
  - `sysarch(I386_SET_IOPERM)` gives `EPERM`, `AMD64_GET_FSBASE` works, operation 999 gives `EINVAL`;
  - in `run.py` the FreeBSD shell sets the hostname (success), then restores the previous one (`restored=yes`);
  - `events.c` (write to `debug.sce_event_post`) still passes.
- **Finding along the way (MEASURED):** the first version also rejected the write in `events.c`.
  `kernel_sysctl()` reports the result length through `retval`, not through `oldlenp` (READ `kern_sysctl.c`),
  so the length comparison of the OID never matched. The check in `events.c` caught this. Fixed: the length is taken from `retval`.

### Gates (MEASURED)

- `unittest -W error`: OK (new test `Withheld`).
- `contracts.py check`: ok.
- Output byte for byte for `withheld` records: as above.
- Full `tools/check.sh` (after rebase on `main` at `a7849e1`): PASS in 326 s, `run.py` 65/65, including
  `privileged image: every check passes` and the hostname check; anchors 5 live records.


## Review, round 1, and owner decision (2026-10-19)

- The review rejected the 202 filter: **TOCTOU**. The adapter copied the OID name from process memory and checked
  that copy, then called `sys___sysctl`, which copies the name a second time (`kern_sysctl.c:2445–2455` on pinning).
  A second thread could swap the name between the copies.
- The fix (one copy of the name passed to `userland_sysctl`) was not made: the agent was stopped twice by the
  safety classifier and, per the rule, did not try further. The race test was also dropped.
- **Owner decision:** merge without the 202 filter. Included: 165 `sysarch` (FSBASE only, IOPERM `EPERM`) and the
  18 `withheld` records. 202 stays as it was before the task: a Sony process can write any sysctl. The gap is in
  `op-s98.11`, to be closed before M3.
- The test `privileged.c` no longer checks 202; `run.py` no longer sets the hostname.
