# M1: processes of both ABIs at the same time (`op-5xv.4`) — design

Status: **accepted; phase A implemented** (point 6). P4b, P6b, G1 and G2 moved to `op-s98.9` (M2). Labels: **MEASURED** (measured),
**READ** (read in the source), **ASSUMED** (assumed). Data: OpenProspero `main` at `2c8aec7`,
FreeBSD `03d26200a599` (`tools/pins`), records `contracts/orbis/syscalls.toml`. Measurements in the VM: image
from the last `tools/check.sh`, TCG, console session with `tools/qemu/run.sh -snapshot` (script in a
temporary directory, not in the repository).

## 0. Starting point (MEASURED)

- **Live Orbis records (21):** 1, 4, 6, 73, 74, 165, 202, 362, 363, 477, 591, 592, 594, 595, 596,
  598, 599, 601, 608, 649 and 659.
- **The Orbis process has no child processes or reading today:** `fork` (2), `read` (3),
  `open` (5), `wait4` (7), `getpid` (20), `kill` (37), `execve` (59), `vfork` (66), `rfork` (251)
  and `sigaction` (416) are `missing`, that is `ENOSYS`. Everything that requires an Orbis process to
  fork, run a program, wait or handle a signal cannot be examined today without bringing records to life
  (point 3).
- **`ps -o emul` shows the ABI of a process:** this field is `p_sysent->sv_name`. A running `spin` image
  has `EMUL` = `Orbis ELF64`, and everything else in the system `FreeBSD ELF64`. This is direct
  observation that both ABIs live in one kernel at the same time.
- **`vmstat -m`, type `sce_dynlib`:** with one `spin` process InUse 2 (8320 B); after `pkill spin`
  InUse 0. The dynlib table in `p_emuldata` disappears when the process exits with a signal.
- **`kern.signosys` = 1, `kern.lognosys` = 0:** a native process gets `SIGSYS` for an unknown
  number. An Orbis process does not get it (READ: `orbis_sysvec.c` clears `SV_SIGSYS`).
- **Numbers where the tables diverge** (Orbis record versus FreeBSD under the pin):

  | nr | Orbis | FreeBSD |
  |---|---|---|
  | 591 | `dynlib_dlsym` (sony, partial) | `setcred` (STD) |
  | 592 | `dynlib_get_list` | `exterrctl` |
  | 594 | `dynlib_load_prx` | `inotify_rm_watch` |
  | 598 | `dynlib_get_proc_param` | `jail_remove_jd` |
  | 601 | `mdbg_service` (sony, partial) | `pdwait` (STD) |
  | 650 | `budget_get_ptype_of_budget` (missing) | no entry (outside the table) |
  | 304 | `kldload` (freebsd, missing; policy `op-5xv.8`: never for Sony) | `kldload` |

## 1. What "at the same time" must prove and how to see it

| # | Property | How we observe it | Today |
|---|---|---|---|
| P1 | Two processes, one per ABI, live and execute syscalls in overlapping windows | (a) `ps -o pid,emul,wchan` at the moment both are blocked in a syscall of their own table: the Orbis process in `kevent` (`kqread`), the FreeBSD process in `read` from a FIFO (`piperd`); (b) DTrace `syscall:orbis::entry` and `syscall:freebsd::entry` with `timestamp` and `pid`: the entries of both processes interleave round by round | possible now |
| P2 | The FreeBSD process gets FreeBSD semantics on Orbis numbers | 591 `setcred(0, NULL, 0)` → `EINVAL` (READ: `size != sizeof(wcred)`); 601 `pdwait(-1, …)` → `EBADF` (READ: `kern_pdwait` → `fget`); 304 `kldload("")` → an errno other than `ENOSYS` (ASSUMED, recorded at the first run); 650 → `SIGSYS`, and after `SIG_IGN` `ENOSYS` (READ `kern_sig.c` `nosys`, MEASURED `kern.signosys` = 1) | possible now |
| P3 | The Orbis process gets Sony semantics or `ENOSYS` on the same numbers | 591 with an unknown handle → `ESRCH` (dynlib); 601 op 7 → 0 and a line in klog; 304 → `ENOSYS` without a signal, line `unknown syscall 304` and probe `orbis:::nosys`; 650 → `ENOSYS` without a signal | possible now |
| P4a | A FreeBSD process forks and the child runs a Sony program | the driver (native `sh`) does `fork` + `exec` of an Orbis image; the child has `EMUL` = `Orbis ELF64`; the parent gets the status through `wait4` | possible now (today every `./syscalls` from the shell does this) |
| P4b | An Orbis process forks and the child runs a FreeBSD program | Orbis image: `fork`, in the child `execve` of a native program, in the parent `wait4` | **moved to `op-s98.9`**: requires live 2, 59 and 7 and kernel change G1 (point 3) |
| P5 | Lifetime of `p_emuldata` without a leak and without use-after-free | `vmstat -m` `sce_dynlib` InUse before and after each scenario must be equal; scenarios: normal exit, kill by signal, `exec` FreeBSD→Sony, `exec` Sony→FreeBSD (P4b), `fork` (P4b) | exit and kill: MEASURED working (2 → 0); `exec` FreeBSD→Sony: there is a test in `run.py`; `exec` and `fork` from Orbis: waiting for P4b |
| P6 | Signals and `wait` between parent and child of different ABIs | (a) FreeBSD parent, Orbis child: `kill -TERM` of the child blocked in `kevent`, `wait4` in the parent gives `WIFSIGNALED` with `SIGTERM`, and the table is freed; (b) Orbis parent, FreeBSD child: `wait4` and `kill` from the Orbis process | (a) possible now; (b) waiting for P4b. Signal handlers in the Orbis process are outside M1: 416 `missing`, and the Sony `mcontext` layout is S06 `undecided` (417, 421–423) |

The "overlapping windows" dimension (P1) is measured by an event, not by time. In each round
both processes are blocked in a syscall at the same time, and this is visible in one `ps` snapshot. The interleaving
of syscalls in DTrace is supporting evidence.

## 2. How the test runs in the guest

### Programs

- **`tests/orbis/images/parallel_orbis.c`** (Sony image, built like the others through
  `tests/orbis/build.py`): kqueue (362), with `EVFILT_READ` and `EV_CLEAR` on fd 0 (FIFO from the driver). The Orbis process has no `read` (3 `missing`), so it waits for data through `kevent` (363,
  live) and does not consume them: `EV_CLEAR` re-arms the event on each new write.
  - In each round it executes 591, 601, 304 and 650.
  - On fd 1 (FIFO to the driver) it prints lines `ok   <name>`/`FAIL <name>`, and then
    `round <k> blocked` just before the next `kevent`.
  - It defines number 304 as `ENOSYS_PROBE_KLDLOAD`, so that `contracts.py check` makes sure it never becomes live without moving the probe (mechanism from `op-5xv.2`).
- **`tests/orbis/images/parallel_native.c`** (FreeBSD program): the same freestanding style as the
  images (its own `_start`, raw `syscall`, no libc), but a plain FreeBSD ELF (`EI_OSABI` =
  FreeBSD, without the Sony `e_type`). `build.py` gets a rule `build_native` (the same clang and lld,
  without `make_sce`).
  - It reads tokens with `read` from fd 0.
  - It sets `SIG_IGN` for `SIGSYS` through `sigaction`.
  - In each round it executes 591, 601, 304 and 650 and prints lines in the same format.
  - The alternative is a build in the sysroot of the world with `build.sh` (with libc). I reject it: a dependency on
    world objects for one file, and the Sony images are freestanding anyway.
- **`tests/orbis/parallel.sh`** (driver, native `/bin/sh`, copied into the image):
  - Creates four FIFOs and starts both processes in the background (P4a for the Orbis process).
  - For each of R rounds (R = 3): writes a token to both input FIFOs and reads from the output FIFOs
    until `round <k> blocked` from both.
  - Then, in a loop with an iteration limit, waits until `ps -o pid,emul,wchan` shows both processes
    blocked (`kqread` and `piperd`). It prints a snapshot and the line `parallel: both blocked in
    round <k>`.
  - At the end: `kill -TERM` of the Orbis process (blocked in `kevent`), `wait` for both, exit statuses,
    `vmstat -m` before and after.

### No dependence on time

- Each step waits for an event: opening a FIFO blocks until the other side opens it, reading a line blocks until
  a write, and `kevent`/`read` block until a token.
- The only loop is "wait until `ps` shows both processes in `wchan`". Its result does not depend on
  speed, because each process prints `blocked` just before entering the syscall in which it stays until the next
  token. The limit is only a fuse against hanging, and when exceeded it gives
  FAIL with a snapshot.
- No `sleep` as synchronisation.

### `run.py` and anchors

- New step `r.sh("./parallel.sh; echo rc=$?")`:
  - `r.image("tests/orbis/images/parallel_orbis.c", o)`, `r.image("tests/orbis/images/
    parallel_native.c", o)`; the driver's lines are told apart by the process prefix, as in round 2 of
    `op-5xv.3`;
  - checks in `run.py`: "parallel: both ABIs blocked in their own syscall at once (3 rounds)",
    "parallel: an Orbis child of a FreeBSD shell, killed by SIGTERM, reported to its parent and
    its table freed".
- DTrace: a pair of probes with `timestamp` for `execname` `parallel_orbis` and
  `parallel_native` is added to the `DTRACE` script. Check: in each round both processes have an entry, and the order of rounds
  interleaves.
- **Record anchors:** 591 and 601 get anchors for checks from `parallel_orbis.c` ("591 with
  an unknown handle fails ESRCH while a FreeBSD process gets setcred's EINVAL"). Existing anchors at file level stay where they are.

## 3. Gaps in the kernel and contracts that the test reveals

- **G1, `fork` and `p_emuldata` (READ):**
  - FreeBSD on `fork` copies the fields of `struct proc` from `p_startcopy` to `p_endcopy` and zeroes from
    `p_startzero` to `p_endzero` (`kern_fork.c:443–449`). `p_emuldata` lies outside both
    ranges (`sys/proc.h`). The `sys/compat/sce` code has no `fork` handling: `grep` finds neither
    `process_fork` nor a write to `p_emuldata` outside `sce_proc_get`/`sce_proc_free`.
  - **Effect:** the child of an Orbis process gets the Orbis `p_sysent` (copied), but an empty dynlib table
    (`p_emuldata` NULL from the new structure; ASSUMED that it is always NULL, because every owner
    zeroes it on exit). The modules are mapped in the copied address space, but 592
    will show 0, and 591 will give `ESRCH`.
  - Today this is unreachable, because `fork` is `missing`. Chapter 03 already says that "`fork`, `vfork` and
    `rfork` must handle the process personality data (`p_emuldata`)".
  - **Proposal:** an `EVENTHANDLER(process_fork)` in `sce` (registered when the module loads, works only for
    `p1->p_sysent == sce_exec_sysvec`). It copies the table (objects with
    reference counts, the same addresses), and for `RFMEM` (shared address space) a decision separately.
    One FreeBSD mechanism instead of three adapters (2, 66, 251), in line with ADR-010. For decision
    (D2), without a code change in this task.
- **G2, records for P4b and P6b:** 2 `fork`, 59 `execve` and 7 `wait4` (and 20 `getpid` for the
  readability of the test) must become live, each with a test.
  - The S06 class is `freebsd`. For 2 after G1 it stays `freebsd`, because the handler works regardless of
    the number.
  - `execve` from an Orbis process to a FreeBSD program: `orbis_onexec_old` frees the table, and the native
    ELF activator sets the native `sysentvec` (READ). To be checked by test P5.
- **G3, signals with a handler in the Orbis process:** outside M1. 416 `sigaction` is `missing`, and the Sony
  signal frame (`mcontext`) is S06 `undecided`. In M1 we check only the default actions (P6a).
- **No gap in P1–P3, P4a, P5 (exit) and P6a** according to the code (READ) and measurements (MEASURED,
  point 0). The test will confirm it or show a bug; I do not fix a kernel bug without consent.

## 4. `tools/check.sh` and time

- **No new step:** the test is one call in `tests/orbis/run.py` (step `orbis`), plus two images in
  `build.py` and a script in `IMAGE_EXTRA`.
- **Time (ASSUMED, I will measure at implementation):** starting a process in TCG takes a fraction of a second; 3 rounds
  of 4 syscalls per process and one `ps` snapshot per round give a few seconds. The `orbis` step takes today
  about 145–150 s (MEASURED in the last three runs), so the addition is small.
- **P4b and P6b** (after G1 and G2) come in through the same driver as a second scenario, once the records
  become live.

## 5. Plan and decisions

- **Phase A (this task, no kernel changes):**
  - P1, P2, P3, P4a, P5 (exit, kill, `exec` FreeBSD→Sony) and P6a;
  - two programs, the driver, checks and anchors 591/601;
  - probe `ENOSYS_PROBE_KLDLOAD` for 304.
- **Phase B (after decisions):**
  - G1 (`process_fork` handler);
  - G2 (records 2, 59, 7, 20 live with tests);
  - P4b, P5 for `fork` and `exec` from Orbis, P6b.
- **Decisions:**
  - **D1:** whether the DoD "processes of both ABIs work at the same time" is closed by phase A (two ABIs in one
    kernel at once, each with its own semantics, and a FreeBSD parent with an Orbis child), with P4b and P6b
    going to a separate bead with G1 and G2.
  - **D2:** G1 through `EVENTHANDLER(process_fork)` in `sce` (a copy of the table) or through adapters
    2/66/251; the behaviour for `rfork(RFMEM)`.
  - **D3:** the native program as a freestanding FreeBSD ELF (proposal) or a build in the sysroot
    of the world.
  - **D4:** 304 `kldload` as an `ENOSYS` probe (consistent with policy `op-5xv.8`: never for Sony) or
    another number.

## 6. Decisions and implementation of phase A

### Decisions

- **D1:** phase A (P1, P2, P3, P4a, P5 for exit and kill, P6a) closes the M1 DoD point. P4b, P6b,
  G1 and G2 move to **`op-s98.9`** (M2): copying the table at `fork` is a dynlib matter.
- **D2 (record for `op-s98.9`, not implemented here):**
  - G1 through `EVENTHANDLER(process_fork)` in `sce`, a FreeBSD mechanism (ADR-010), one place
    instead of three adapters.
  - `rfork(RFMEM)` from an Orbis process is rejected with a named error, until orbdata shows
    a Sony library that uses it.
- **D3:** the FreeBSD program as a freestanding FreeBSD ELF, with the same clang/lld rule.
- **D4:** probe 304. S06 classifies 304 as `freebsd` (`kldload`, record `missing`; READ
  `contracts/orbis/syscalls.toml`), that is a privileged call which `op-5xv.8` does not give to
  Sony processes. The condition of consent is met.

### What was done

- **`tests/orbis/images/parallel_orbis.c`** (Sony image): kqueue and `EVFILT_READ`|`EV_CLEAR` on
  fd 0. After each token it executes 591 (unknown handle), 601 op 7, 304 and 650 and checks the result.
  It defines `ENOSYS_PROBE_KLDLOAD 304`, so `contracts.py check` rejects a live record 304.
- **`tests/orbis/images/parallel_native.c`** and **`images/native_crt.S`** (FreeBSD program):
  `sigaction(SIGSYS, SIG_IGN)`, `read` of a token, then 591 `setcred(0, NULL, 0)`, 601
  `pdwait(-1, NULL, WEXITED)`, 304 `kldload("")` and 650.
- **`tests/orbis/build.py` `build_native`:** the same clang flags as the images, lld `-static
  -nostdlib -e _start` with the default layout. It checks that the result is `ET_EXEC` with `EI_OSABI` =
  FreeBSD (9), because after that `imgact_elf` recognises the brand; we do not assume it from the
  target triple alone.
- **`tests/orbis/parallel.sh`** (driver, `/bin/sh` in the guest):
  - four FIFOs;
  - 3 rounds plus a final snapshot;
  - in each round polling of `ps -o pid= -o wchan=` until the Orbis process is in `kqread` and
    the FreeBSD process in `piperd`; then a snapshot `ps -o pid,emul,stat,wchan,comm`;
  - a limit of 200 polls every 0.05 s (10 s) is only a fuse. When it is exceeded the driver
    prints `parallel: FAIL …` with a `ps` snapshot and exits with code 1;
  - at the end `SIGTERM` to the Orbis process, EOF to the FreeBSD process, both statuses and `sce_dynlib`
    InUse before, during and after.
- **`tests/orbis/run.py`:**
  - the step `parallel.sh`; lines `orbis: ok …` and `native: ok …` are collected by `r.image` with a tag;
  - checks: both processes blocked at the same time in each round; `emul` side by side;
    the Orbis child of the FreeBSD shell killed by `SIGTERM`, reported to the parent, table freed;
    line `unknown syscall 304` from `parallel_orbis`;
  - DTrace: only "both providers worked for both processes" (`syscall:orbis` with `dynlib_dlsym` in
    `parallel_orbis`, `syscall:freebsd` with `setcred` in `parallel_native`). No claim about
    order, because that depends on time.
- **Anchors:** 591 → "parallel: 591 is dynlib_dlsym: an unknown handle fails ESRCH", 601 →
  "parallel: 601 is mdbg_service: op 7 prints a line", both in `parallel_orbis.c`.

### Values: where they come from

| Call (FreeBSD process) | Value | Source |
|---|---|---|
| 591 `setcred(0, NULL, 0)` | `EINVAL` | READ (`size != sizeof(wcred)`); confirmed in the first run |
| 601 `pdwait(-1, NULL, WEXITED)` | `EBADF` | READ (`wait6_checkopt`, then `fget_procdesc`). Note: the design gave `pdwait(-1, …)` without an option; MEASURED in the first run: option 0 gives an error other than `EBADF`, because `wait6_checkopt` rejects it as `EINVAL` before it checks the descriptor. The test therefore uses `WEXITED` |
| 304 `kldload("")` | `ENOENT` (2) | **first run** (MEASURED: `native: kldload("") errno 2`), checked exactly from then on |
| 650 | `ENOSYS` with `SIGSYS` ignored | READ (`nosys`, `kern.signosys` = 1 MEASURED) |

| Call (Orbis process) | Value | Source |
|---|---|---|
| 591 with handle 0x7fff | `ESRCH` | READ (`sys_dynlib_dlsym`) |
| 601 op 7 | 0 and a line in klog | READ and MEASURED (line `[pid parallel_orbis] <118>parallel: …` on the console) |
| 304, 650 | `ENOSYS`, without a signal | READ (`orbis_nosys`, without `SV_SIGSYS`) |
| `wchan` while waiting | `kqread` (Orbis), `piperd` (FreeBSD) | MEASURED in the first run (`ps` snapshot) |

### Results (MEASURED)

- Snapshots from the run: in each of the 4 rounds `parallel_orbis` (`Orbis ELF64`, `S+`, `kqread`) and
  `parallel_native` (`FreeBSD ELF64`, `S+`, `piperd`) are blocked at the same time.
- `orbis status 143` (`SIGTERM`); `sce_dynlib in use: before 0, while running 2, after 0`.
- DTrace in one run: `parallel_orbis` has `dynlib_dlsym`, `orbis_mdbg_service`, `#304`,
  `#650`, `orbis_kevent`, `kqueue` and `write`; `parallel_native` has `setcred`, `pdwait`,
  `kldload`, `read`, `sigaction`, `write` and `_exit`.
- **The first two runs showed two bugs in the test, not in the kernel:**
  - `ps -o pid=,wchan=` gives a `pid` column with the header `,wchan=`, so the polling saw nothing and the fuse fired with a snapshot, as designed;
  - `pdwait` with options 0 (above).

- **Two full runs of `tools/check.sh` after the fixes** (stability):
  - PASS in 316 s and 299 s;
  - `run.py` 62/62 in both, including 5 new `parallel` checks and anchors of 4 live records
    (363, 608, 591, 601);
  - in both the same statuses and counters: `orbis status 143`, `native status 0`, `sce_dynlib`
    0 → 2 → 0.
- **Time cost:**
  - `parallel.sh` itself took 2 s in both runs (`parallel-seconds=2`);
  - the `orbis` step took 157 s and 142 s, which is within the earlier 142–150 s;
  - the difference disappears in the TCG spread.

### Review, round 1: fixes

- **Every wait has a limit:**
  - a line from a process: `read -t 10`;
  - `ps` polling: 200 × 0.05 s, as before;
  - the whole run: a `SIGALRM` guard after 60 s, which also covers FIFO opening and the final
    `wait`.
- **Errors and signals:** `SIGPIPE` (a process closed its FIFO before a token was written), `SIGINT`,
  `SIGTERM` and any earlier termination (`EXIT`) lead to one path. It prints
  `parallel: FAIL <reason>` and a `ps` snapshot, kills both processes, removes the FIFO directory and exits with
  code 1. Wrong statuses at the end end the same way.
- **Forced stall (MEASURED, by hand in the VM, not in `run.py`):**
  - `PARALLEL_STALL=2` makes `parallel_orbis` skip the line of round 2 (`--stall 2`);
  - result: `parallel: FAIL no line from fd 5 for 10 s, waiting for 'orbis: round 2 blocked'` with a
    snapshot, exit code 1 after 11 s;
  - then `pgrep` finds no `parallel_` processes, the directory `/tmp/parallel.*` has disappeared,
    `sce_dynlib` InUse 0;
  - a normal run in the same session: exit code 0.
  - The `SIGPIPE` path was not forced in the VM; it leads to the same function `fail`.
- **601:** new check in `run.py` "parallel: 601 in the Orbis process prints its klog line
  (mdbg_service)" looks in the console for the line `[<pid> parallel_orbis] <118>parallel: 601 is
  mdbg_service in the Orbis process` with the pid that the driver prints. The anchor of record 601
  points to this check.
- **DTrace:** the driver prints `parallel: pids orbis <pid> native <pid>`. The check requires
  exactly `DT par orbis <pid> dynlib_dlsym` and `DT par native <pid> setcred` for these pids.
- **`build_native`:** checks the magic, 64-bit `EI_CLASS`, little-endian `EI_DATA`, `EI_OSABI`
  FreeBSD and the full `e_type` = `ET_EXEC` (2 bytes).
- **Anchor 591:** points to the check of successful symbol resolution in `dynlib/main.c`, that is
  "591 dlsym by NID text". The `ESRCH` check in `parallel_orbis.c` stays as an extra.
- **Gates (MEASURED):**
  - `unittest -W error` OK;
  - `contracts.py check` ok;
  - two full `tools/check.sh`: PASS in 318 s and 305 s, `run.py` 63/63 in both, step `orbis` 153 s
    and 149 s, `parallel.sh` 1–2 s.

### Verification, round 3

- **`cat <&6` replaced by a bounded `read -t` loop.** `sh` runs the `SIGALRM` trap only
  between commands, not during an external foreground command, so `cat` could have stalled the
  guard. I chose a loop, not `set -T`, so as not to change trap handling in the rest of the
  script.
- **`read -t` timeout and the deadline of the whole run:** both end `read` with code 128+n.
  `timed_out` compares the clock with the start of the run and reports "deadline" when it has passed.
- **Guard:** it does not hold the driver's descriptors (`exec </dev/null >/dev/null 2>&1` in
  a subshell), and `cleanup` also kills its `sleep` (`pkill -P`). Previously an orphaned `sleep`
  held the caller's pipe open and the pipeline waited 60 s.
- **Second knob, manual:** `PARALLEL_NATIVE_IGNORE_EOF=1` (`--ignore-eof`). On EOF
  `parallel_native` writes `native: ignoring EOF` to stderr and sleeps for an hour with its output open.
- **Finding from this (MEASURED, test error, not kernel):**
  - The knob worked non-deterministically (1 out of 4 runs). Cause: both test crts
    (`images/sce_crt.S` from before this task and the new `images/native_crt.S`) passed `rsp`
    to `main` as the address of `argc`.
  - READ `sys/amd64/amd64/exec_machdep.c:443–444`: `exec_setregs` sets `rdi` = address of `argc`,
    and `rsp` = `((stack - 8) & ~0xF) + 8`, that is `argc` or 8 bytes below it, depending on
    the alignment of the argument and environment strings.
  - Both crts now pass `rdi` unchanged. `pages.c` (the only earlier user of the `main` argument, it reads
    auxv) still passes; the case `rsp` ≠ address of `argc` did not occur in its call.
- **Forced failures (MEASURED, by hand in the VM, 3 times each, deterministic):**
  - `PARALLEL_STALL=2`: `parallel: FAIL no line for 10 s, waiting for 'orbis: round 2 blocked'
    on fd 5` with a snapshot, exit code 1 after 10–11 s;
  - `PARALLEL_NATIVE_IGNORE_EOF=1`: `native: ignoring EOF`, then `parallel: FAIL no line for
    10 s, waiting for native to close its output after EOF on its input` with a snapshot
    (`parallel_native` in `nanslp`), exit code 1 after 11 s;
  - after each failure no `parallel_` processes and no `/tmp/parallel.*` directory, `sce_dynlib`
    InUse 0;
  - a normal run in the same session: exit code 0.
- **Full `tools/check.sh`:** PASS in 308 s, `run.py` 63/63 (including `S07 pages`).
- **`unittest -W error`:** OK. **`contracts.py check`:** ok.
