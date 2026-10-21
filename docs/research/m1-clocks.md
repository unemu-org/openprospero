# M1: Sony clock identifiers (232/234/235, `op-5xv.7`) — design

Status: **accepted and implemented** (result `m1_clocks`, decisions and implementation in point 7).
Labels: **MEASURED** (measured), **READ** (read in the source), **ASSUMED** (assumed). Data:
`tests/experiments/s06_edge.expected` (PS4 11.00, 2026-10-19, host process `ScePartyDaemon`
with raised privileges, `docs/research/console-2026-10-19.md`), orbdata `f35563c` (read-only
through git), FreeBSD `03d26200a599` (`sys/sys/_clock_id.h`, `sys/kern/kern_time.c`).

## 0. Current state (MEASURED)

- 232 `clock_gettime`, 234 `clock_getres` and 235 `ktimer_create` are records `adapter`, `missing`.
  A Sony process gets `ENOSYS` from them today.
- Under the FreeBSD pin: 232 `clock_gettime`, 234 `clock_getres`, 235 `ktimer_create`, all
  `STD`. `clock_nanosleep` is 244 and has no record: S06 does not classify it and orbdata does not
  reach it.
- **Who reaches 232/234/235 (orbdata, libkernel exports):**
  - 232: `clock_gettime`, `sceKernelClockGettime`, `sceKernelGetProcessTime`;
  - 234: `clock_getres`, `sceKernelClockGetres`;
  - 235: `ktimer_create`.
- **Identifiers passed by callers** (`core.json`, `call_constants` of argument 0,
  call sites in other images):

  | id | Who passes it (MEASURED) |
  |---|---|
  | 0 | `clock_gettime`: `libScePigletv2VSH`, `libScePsmUtil`; `sceKernelClockGettime`: `libSceRtc`, `libSceCustomMusicCore`, `libSceVrTracker` |
  | 4 | `clock_gettime`: `libSceJsc`, `libSceOrbisCompat`; `sceKernelClockGettime`: `libSceCustomMusicCore`, `libSceFios2`, `libSceHttp` and others |
  | 12 | `clock_gettime`: `libSceNKWebKit` |
  | 13 | `clock_gettime`: `libSceLibcInternal`, `libc` |
  | 14 | `clock_gettime`: `libSceNKWebKit` |
  | **15** | `clock_gettime` from **inside libkernel**, from the function `sceKernelGetProcessTime` (0x14d50) |
  | **16, 17, 18, 19** | `clock_gettime`: one function each in `libSceRtc` (0x640, 0x7a0, 0x880, 0x6f0) |
  | 1–3, 5–11, 20 | nobody in the measured images |

  For 234 and 235 orbdata has no identifier constants.

## 1. Meaning of identifiers and collisions with FreeBSD `stable/15`

Values from `s06_edge` in one session. Time since start (`id 4`) is about 364 s, wall-clock
time 1792411091 s.

| id | PS4 (MEASURED) | Reading | FreeBSD `stable/15` (READ `_clock_id.h`) | Collision |
|---|---|---|---|---|
| 0, 9, 10 | 1792411091 s | wall-clock time | `REALTIME`, `REALTIME_PRECISE`, `REALTIME_FAST` | no |
| 1 | 0,067 s | CPU in user mode | `VIRTUAL` | no |
| 2 | 3,32 s | total CPU | `PROF` | no |
| 3, 6 | `EINVAL` | no clock | none (`EINVAL`) | no |
| 4, 5, 7, 8, 11, 12 | ~364 s | time since system start | `MONOTONIC`, `UPTIME`, `UPTIME_PRECISE`, `UPTIME_FAST`, `MONOTONIC_PRECISE`, `MONOTONIC_FAST` | no |
| 13 | 1792411091 s, nsec 0 | seconds of wall-clock time | `SECOND` | no |
| 14 | 0,33 s | thread CPU | `THREAD_CPUTIME_ID` | no |
| **15** | **342,8 s** | ≈ id 4 minus 21,6 s: **time since process start**, not CPU time (that one is ≤ 3,32 s, id 2). The name `sceKernelGetProcessTime` (READ) matches; the exact definition is ASSUMED | `PROCESS_CPUTIME_ID` (process CPU time) | **yes** |
| **16–19** | **`EIO`** | Sony clocks used by `libSceRtc`; `EIO` in the host process, meaning unknown | 16 = `TAI` (wall-clock time + TAI), 17–19 none (`EINVAL`) | **yes** (16 works in FreeBSD, 17–19 give another error) |
| **20** | **367,1 s** | grows like a clock since start, but 2,7 s ahead of id 4 in the same series; offset or elapsed time between reads, unknown | none (`EINVAL`) | **yes** |

`clock_getres` (MEASURED): 13 → 1 s; 14 → 1000 ns; 15–20 → `EINVAL`; 0–12 not measured.

- FreeBSD (READ `kern_clock_getres`): 13 → 1 s, matches.
- 14 → `1e9 / cpu_tickrate() + 1` ns, that is nanoseconds. **PS4 gives 1000 ns**, which also fits
  the `clock_gettime` values of 1, 2 and 14 on PS4, all multiples of 1000 ns.
- 15 → a value in FreeBSD, `EINVAL` on PS4.
- 16 → a value in FreeBSD (`TAI`), `EINVAL` on PS4.
- **orbsdk** (`abi/orbis_abi.h`, `[KERNEL]`) confirms 0, 1, 2 and 4 (`REALTIME`, `VIRTUAL`,
  `PROF`, `MONOTONIC`) and that 4 is monotonic.

## 2. Adapter 232 and 234 (235 separately, point 3)

**232 `clock_gettime(id, tp)`** (`orbis_clock_gettime`):

| id | What the adapter does | Basis |
|---|---|---|
| 0–2, 4, 5, 7–14 | FreeBSD `kern_clock_gettime` unchanged | PS4 values match FreeBSD semantics (MEASURED) |
| 3, 6 | `EINVAL` (FreeBSD gives the same) | MEASURED, PS4 `EINVAL` |
| 15 | time since process start: `nanouptime()` minus `p_stats->p_start` (READ: `microuptime` at `fork`, `kern_fork.c:790`) | PS4 value (MEASURED), meaning ASSUMED; experiment, point 5 |
| 16–19 | `EIO` and the line `sce: … unsupported clock_gettime: id N` | MEASURED, PS4 `EIO` (in the host process; for an ordinary game ASSUMED) |
| 20 | `EINVAL` and a diagnostic line | meaning unknown, nobody passes it; we do not guess (chapter 03: "we do not fake it") |
| negative and > 20 | `EINVAL` | FreeBSD accepts negative ids as CPU clocks (`CPUCLOCK`); Sony has no 247 `clock_getcpuclockid2` in the table, so it cannot obtain such an id; PS4 behaviour unknown (experiment: -2, 21–24) |

**234 `clock_getres(id, tp)`** (`orbis_clock_getres`):

| id | What the adapter does | Basis |
|---|---|---|
| 13 | `kern_clock_getres` (1 s) | MEASURED, matches |
| 14 | `{0, 1000}` | MEASURED, PS4 1000 ns (FreeBSD gives nanoseconds) |
| 0–2, 4, 5, 7–12 | FreeBSD `kern_clock_getres` | ASSUMED, until the experiment (`getres` 0–12) |
| 3, 6, 15–20 and the rest | `EINVAL` | MEASURED for 15–20; for 3 and 6 like `clock_gettime` (ASSUMED) |

- **Records:** 232 and 234 become `partial` (adapter with incomplete knowledge of 20 and 0–12), each with
  an anchor to check in the guest. Class `adapter` and `overrides_freebsd` with the reason
  ("Sony clock identifiers").
- **Code:** new `kernel/sys/compat/sce/sce_clock.c` (two handlers and one id table); prototypes
  in the contract.

## 3. 235 `ktimer_create` and `sigevent`

- `ktimer_create(clock_id, evp, timerid)` requires two things we do not know:
  - which clock ids the PS4 accepts;
  - the layout of the Sony `sigevent`. D5 from `op-5xv.3`: waits for an experiment or an explicit ASSUMED.
- **Proposed decision:**
  - 235 stays `missing` (`ENOSYS`) in M1.
  - The console experiment (point 5) checks the accepted ids with `evp` = NULL. Without `sigevent` this is
    safe: the timer is created without an event, is not armed, and is deleted at once.
  - The `sigevent` layout needs a separate experiment: the size and the fields the kernel reads. Together with
    235 and 236–239 (`ktimer_*`, today `missing`) it goes to a new bead in M2, because M1 closes on this
    task.
- 236–239 have no clock identifier in their arguments, so this table does not concern them.

## 4. Tests in the guest

Image `tests/orbis/images/clocks.c` with anchors for records 232 and 234.

- **Assertions from PS4 values (MEASURED):**
  - ids 0, 9 and 10 give wall-clock time (seconds > 1,7·10⁹);
  - id 13 has nsec = 0, and seconds equal to id 0 ±1;
  - id 4 does not decrease between two reads;
  - ids 3 and 6 give `EINVAL`, 16–19 `EIO`;
  - `getres` 13 = {1, 0}, 14 = {0, 1000}, 15–20 `EINVAL`.
- **Assertions from assumptions (ASSUMED, described in the name of the check):**
  - id 15: 0 ≤ id 15 ≤ id 4 and it does not decrease; the test process starts a fraction of a second before the read,
    so id 15 is small;
  - id 20 and id > 20 and negative ids: `EINVAL`.
- **Native, unchanged:** a FreeBSD process still gets `PROCESS_CPUTIME_ID` for 15 and `TAI` for
  16. The check in `parallel_native` (two lines) shows that the adapter does not leak into the native
  ABI.
- Diagnostic lines `unsupported clock_gettime: id 16` and `… id 20` in `dmesg` with the pid.

## 5. Console experiment (written now: `tests/experiments/m1_clocks.c`)

- **`clock_getres` for ids 0–12:** read only.
- **Three rounds of reads of ids 4, 15, 20, 4:** whether 15 and 20 are monotonic clocks with a constant offset
  from 4 (differences in each round). Decides the ASSUMED for 15 and 20.
- **`clock_gettime` for 16–19 again** (whether `EIO` is constant) and for 21–24 and -2.
- **`ktimer_create(id, NULL, &t)` for ids 0, 4, 13, 15, 16 and 20:** each created timer is deleted at once
  (`ktimer_delete`, 236). Nothing is armed.
- It builds with payload rules (MEASURED: ELF 11392 B), without the `ps4-abi` table. The owner runs it; I do not touch
  the console ports.

## 6. Decisions

- **D1:** the mapping from point 2, including `EIO` for 16–19 (as the PS4 in the host process) and `EINVAL`
  for 20 until the experiment.
- **D2:** id 15 as time since process start (`p_start`), ASSUMED until the experiment on whether it is
  `EINVAL` until measured. Note: libkernel calls 15 in `sceKernelGetProcessTime`, so `EINVAL`
  would break that export.
- **D3:** `getres` 14 = 1000 ns (PS4) instead of the FreeBSD value.
- **D4:** 235 (and 236–239 and `sigevent`) stays `missing` and goes to a new bead in M2.
- **D5:** 232 and 234 as `partial` with anchors to `clocks.c`.

## 7. Result of `m1_clocks`, decisions and implementation

### Console result (MEASURED, PS4 11.00, 2026-10-19, `tests/experiments/m1_clocks.expected`)

Host process: `SceSpZeroConf` (pid 71), started again earlier in the session. In `s06_edge`
it was `ScePartyDaemon`. Both have privileges raised by GoldHEN.

- **id 15:** id 4 − id 15 = 750,947851 s in all three rounds, with stability better than
  1 µs (750,947850927; …847; …851088). So 15 grows the same way as 4, with a constant offset.
  In `s06_edge` the offset was ~21,6 s in another host process.
  - This confirms "time since process start", measured in two processes (no longer ASSUMED).
  - **Only the start event stays assumed:** `fork` or `exec`.
- **id 20:** id 20 − id 4 = 2,613136 / 2,613118 / 2,613112 s (`s06_edge`: ~2,7 s, consecutive
  reads), and the nanoseconds are full microseconds.
  - This is a clock similar to time since start, with an offset and a resolution of 1 µs.
  - The origin of the offset is unknown.
- **`getres`:** 0, 4, 5 and 7–12 give 81 ns; 1 and 2 give 1 ms; 3 and 6 `EINVAL`. Together with `s06_edge`:
  13 = 1 s, 14 = 1000 ns, 15–20 `EINVAL`.
- **`clock_gettime`:** 16–19 `EIO` again (second host process); 21–24 and -2 `EINVAL`.
- **`ktimer_create(id, NULL, &t)`** accepts only 0 and 4. For 13, 15, 16 and 20 it gives `EINVAL`.

### Decisions

- **D1:** the mapping from point 2. 16–19 give `EIO` (measured in two host processes). 20
  stays `EINVAL`: orbdata shows no caller, so we do not emulate a clock whose offset we cannot explain. The measurement is recorded above.
- **D2:** id 15 = `nanouptime()` minus the process start.
  - The start event is FreeBSD `p_stats->p_start`, that is `microuptime()` at `fork`
    (`kern_fork.c:790`, READ).
  - A Sony process started from a shell thus gets time from the `fork`, which precedes its `exec`.
    Whether the PS4 counts from `fork` or from `exec` is still ASSUMED.
- **D3:** `getres` answers with the PS4 values, not with the FreeBSD value computed from the tick rate:
  - 81 ns for 0, 4, 5 and 7–12;
  - 1 ms for 1 and 2;
  - 1 s for 13;
  - 1000 ns for 14.
  - The value from the console is the contract.
- **D4:** 235, 236–239 and `sigevent` go to the bead in M2 that the coordinator sets up. The measured
  ids accepted by `ktimer_create` are 0 and 4.
- **D5:** 232 and 234 have status `partial` and anchors to `clocks.c`.

### What was done

- **`kernel/sys/compat/sce/sce_clock.c`** (in the module's `SRCS`):
  - `sys_orbis_clock_gettime`: ids 0–2, 4, 5 and 7–14 go to `kern_clock_gettime`; 15 is time since
    process start; 16–19 give `EIO`; the rest `EINVAL`. Each refusal gives the line
    `sce: … unsupported clock_gettime: id N: …`.
  - `sys_orbis_clock_getres`: NULL `tp` gives 0 before the id is checked; for a non-empty `tp`
    the table of PS4 values, the rest `EINVAL`.
- **Records 232 and 234:** `adapter`, `partial`, `overrides_freebsd` with the reason, prototypes
  `orbis_clock_gettime`/`orbis_clock_getres` (the same types as FreeBSD) and anchors:
  - "232 clock_gettime: id 15 is the time since the process started (ASSUMED start event:
    fork)";
  - "234 clock_getres: the PS4's resolutions (81 ns, 1 ms, 1 s, 1000 ns) and EINVAL for 15-20".
- **`tests/orbis/images/clocks.c`**, 10 checks:
  - wall-clock 0, 9 and 10;
  - 13 is whole seconds;
  - 4 does not decrease;
  - 1, 2, 5, 7, 8, 11, 12 and 14 work;
  - 15: 0 ≤ 15 ≤ 4, small in a fresh process and at a constant distance from 4 (±1 ms);
  - 3 and 6 give `EINVAL`, 16–19 `EIO`, and 20–24 and -2 `EINVAL`;
  - the full `getres` table;
  - `getres(20, NULL)` and `getres(0, NULL)` give 0.
- **`parallel_native.c`:** a check that a FreeBSD process gets for 16 and 18 FreeBSD answers,
  and not the Sony `EIO` (18 is `EINVAL` in FreeBSD).
  - The first version assumed that 16 (`CLOCK_TAI`) works natively. MEASURED in the VM: it does not work,
    because `sysclock_snap2bintime` returns an error without NTP data (READ `kern_time.c`). The check
    therefore claims only "not `EIO`".
- **`tests/experiments/m1_clocks.expected`:** the console result in the format of the other files.

### Review, round 1

- **Log:** clock refusals do not go through the shared limit `sce_unsupported()` (10 lines/s for
  everything). A game whose `libSceRtc` asks about 16–19 in every frame would use up that limit and hide
  other lines.
  - Choice: one line per id, call and process. A bit for ids 0–30 in the process `sce_proc`, a separate
    word for `clock_gettime` and `clock_getres` (`clock_logged[2]`, `atomic_testandset_int`), bit
    31 shared for every other id.
  - `sce_proc` already exists for every Sony process (created by `imgact_sce`), so this adds
    no new state beyond one word.
- **Check of id 15 robust against TCG:** reads 4, 15, 15, 4 always give `a − b ≤ d − c`, and the
  difference is loosely bounded by 50 ms.
- **Order in `getres` (MEASURED, PS4 11.00, 2026-10-19, second run):**
  `getres(20, NULL)` and `getres(0, NULL)` return 0. The PS4 checks NULL `tp` before the id,
  as FreeBSD does. The adapter now keeps this order; for a non-empty `tp` a wrong id still
  gives `EINVAL` and one line through `sce_clock_refused`. The results are recorded in
  `tests/experiments/m1_clocks.expected`, and both cases are checked by `tests/orbis/images/clocks.c`.
- **`clockid_t`:** the adapter reads only the low 32 bits, as native FreeBSD does. The PS4 behaviour for
  the high bits is not measured.
- **id 14:** the same kind of clock (thread CPU). FreeBSD gives values in nanoseconds, and the PS4 in
  full microseconds (`s06_edge`). The adapter passes the FreeBSD value through; the difference in precision
  is recorded and deliberate.
- **`override_reason` 232/234:** "15 (process time), 16-19 EIO".

### Gates (MEASURED)

- `unittest -W error` OK; `contracts.py check` ok.
- Full `tools/check.sh` after rebase onto `9b8975f`: PASS in 290 s, `run.py` 65/65. This includes `clocks
  image: every check passes`, the native check and the anchors of 7 live records. The `dmesg`
  shows `unsupported clock_gettime` lines for 3, 6 and 16–21.
- After round 1: `unittest -W error` OK, `contracts.py check` ok, full `tools/check.sh` PASS in
  294 s, `run.py` 65/65. `dmesg` has one line per refused id and call: 20 lines, including
  `getres` 3, 6 and 15–20 separately from `gettime`.
