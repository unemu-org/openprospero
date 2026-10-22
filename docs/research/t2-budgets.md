# T2 — budgets (609 and the 568–571/650 family) and `SceBootStatusFlags` (op-mol.13)

2026-10-22, PS4 11.00 firmware, target T2. Research only: no kernel code was written. Labels as in
[S24](s24-syscore-blockers.md): **MEASURED** (seen in a VM run or on a console), **READ** (static
reading of an 11.00 module, given as module+offset only), **ASSUMED**. No Sony bytes, disassembly or
decompiled code are in this note (ADR-000). Module offsets are file-relative to the first `LOAD`
segment (SysCore and libkernel_sys load at 0x400000 and 0x800000000 in the VM).

Sources: S24 runs `r19-umtx-args` and `r20-metadbg` (`$MAKEOBJDIRPREFIX/s24/runs/`), orbdata
`measured/ps4/libkernel/core.json` (export entries named below), orbdata
`external/ps4libdoc/known-names.json` (NID names), the decrypted 11.00 modules (read-only), and
[S23](s23-syscore-boot.md) §2 and its table, [M3 authinfo](m3-authinfo.md) §5.3,
[M3 dmem design](m3-dmem-design.md), [S02](s02-direct-memory.md) and `tests/experiments/s02_budget.expected`.

## 1. Result in short

- **`0x8002004e` is `ENOSYS` (78) as an SCE code.** The budget wrappers turn `errno` into
  `0x80020000 | errno` (orbdata `functions.OX9wtyjVAJY.errno_conversion`). The kernel answers 609
  with `nosys` (MEASURED r20: `#609 … errno 78`, five calls, all from SysCore). Nothing else is
  wrong on this path.
- **609 `budget_getid` takes no kernel argument and returns the caller's budget id in `rax`**
  (READ, §2). `sceKernelGetBudget(int64_t *out)` stores the sign-extended 32-bit result in `*out`.
- **SysCore's Umd launcher needs 609 and then 571 in each child** (READ, §3). It fetches its own
  budget id, the child calls `sceKernelSetBudget(id)` between `rfork` and `execve`, and the daemon
  runs in SysCore's budget. No new budget is created on this path; 568 is ShellCore's and the app
  launcher's (T3).
- **609 must not land without 571.** Today ShellCore starts only *because* 609 fails: SysCore's
  budget global stays at its initial `-1`, and the child skips 571 (MEASURED r20: child 1341 makes no
  571 call; READ: the global's initial value is `-1`). Once 609 answers, ShellCore's child calls 571
  too, and a missing 571 kills that spawn.
- **`SceBootStatusFlags` is opened, never created, by every 11.00 user module that names it**
  (READ, §6). Its producer runs before SysCore; ASSUMED the kernel (or an init that is not in the
  dump). Independently, our 540 `evf_open` always answers `ESRCH` (`sce_evf.c`), so open-by-name is
  a prerequisite for any producer.
- **Recommendation (§5):** budget objects in a jail-tree table (jail OSD, as event flags and IPMI
  already do), membership in `sce_proc` (ADR-013 class 2), **reporting only** in T2, with an
  ADR-013 amendment: membership set by the parent before `exec` survives `exec`.

## 2. The ABI (READ unless marked)

All budget exports live only in `libkernel_sys.sprx` (orbdata `only_in`); a title's `libkernel.sprx`
has none of them (S23 §2 step 2, MEASURED). Every wrapper below converts `-1`/`errno` the same way.

| Syscall | Export (orbdata `core.json#functions.<NID>`) | Wrapper → kernel | Kernel answer |
|---|---|---|---|
| 568 `budget_create` | `sceKernelCreateBudget` `BVafm-M0GNw`, K_sys+0x364c0 | `(out, name, ptype, res, count, res2)` → `568(name, ptype, res, count, res2)`; on `errno == EPERM` retries 10× with 100 ms sleeps and the log line "Retrying memory space creation" | budget id in `rax`, stored as int64 in `*out` |
| 569 `budget_delete` | `sceKernelDeleteBudget` `vs+KPSoE7AM`, +0x36580 | pass-through, `(id)` | 0 |
| 570 `budget_get` | `sceKernelGetResource` `85QMKsnns2o`, +0x365e0 | pass-through: `(id, entries, int *count)` | fills entries, `*count` in/out |
| 570 | `sceKernelGetResourceOne` `TQxbrxPdIxU`, +0x36650 | `(id, kind, out)` → `570(id, buf[11], &count = 11)`, then copies the entry whose `kind` matches | no match: `0x80020002` (`ENOENT`, produced by the wrapper) |
| 570 | `sceKernelGetResourceLimit` `S2-4Sh3qnm8`, +0x36610 | `(ptype, entries, count)` → `570(-2 - ptype, entries, count)`; `ptype > 3` → `0x80020016` in the wrapper | the limit table of that process type |
| 571 `budget_set` | `sceKernelSetBudget` `nzuKTmqQFXY`, +0x365b0 | pass-through; SysCore passes only `rdi = id` | 0 |
| 609 `budget_getid` | `sceKernelGetBudget` `OX9wtyjVAJY`, +0x36720 | `(out)` → `609()` with `rdi` still holding `out` | id in `rax` (int, sign-extended into `*out`) |
| 610 `budget_get_ptype` | `sceKernelGetProcessType` `+g+UP8Pyfmo` | `(pid)` | process type; already `partial` ([M3 authinfo §5.3](m3-authinfo.md)) |
| 650 `budget_get_ptype_of_budget` | `sceKernelGetProcessTypeOfBudget` `4P1e01mbenA`, +0x36760 | pass-through `(id)` | process type in `rax` |

Structures:

- **Resource entry, 24 bytes:** `u32 kind` at 0, `u64 value` at 8, a third `u64` at 16 (zero in
  every SysCore request; meaning unknown). A query buffer holds at most **11** entries (both
  `GetResourceOne` and SysCore +0x2c360 allocate 11 and pass `count = 11`).
- **Budget ids:** non-negative ids are budgets; **`-2 … -5` are the per-type limit tables** for
  process types 0–3 (from `-2 - ptype`). `-1` is SysCore's "no budget" value (global initialised to
  `-1`, `!= -1` tests before 571 and 569); whether the kernel also takes `-1` as "self" is unknown.
- **Process types:** SysCore's app launcher maps its app type to 0, 1 or 2 (+0x2e6ca) before
  querying limits; 610 = 2 marks a system process (+0x17c06, M3 authinfo). The common names
  (0 big app, 1 mini app, 2 system, 3 non-game mini app) are ASSUMED (community list).
- **Resource kinds:** SysCore's create path asks the type's limits for kinds 1, 2, 4, 10, 5, 6 and 7
  and passes those 7 entries to 568 (+0x2e6da … +0x2e830). **Kind 4 is a CPU affinity mask**: a
  spawned child that is not type 2 reads kind 4 of its new budget and passes the value as a
  16-byte mask to `cpuset_setaffinity(CPU_LEVEL_WHICH, CPU_WHICH_PID, getpid())` (+0x17c18 → +0x17c61).
  The other kinds have no name in any source; memory, threads and descriptor classes are
  ASSUMED. Kinds 3, 8, 9 and 11 are queryable (11-entry buffer) but not requested by SysCore.
- 568 is a "memory space" to libkernel (the retry message), and S02's flexible budget
  (`vm.budgets.mlock_total` 768 MiB / `mlock_avail` 754 MiB for the homebrew host process, MEASURED)
  is very likely one resource of the caller's budget (ASSUMED).
- 609's arguments: libkernel calls the stub with all six registers unchanged, so the kernel sees
  `rdi = out` (orbdata `stub_calls.unchanged`). r19/r20 print zeros for a `nosys` call, so the trace
  says nothing; that the kernel ignores `rdi` is ASSUMED (console question Q1).

## 3. Who calls what in SysCore 11.00 (READ)

| Site | Path | What it does with the budget |
|---|---|---|
| +0x925 | `main`, right after the Sysmodule preload | 609 into a global (initial `-1`); on error logs `[SceSysCore] sceKernelGetBudget failed` and goes on. The global is passed as the budget of the ShellCore spawn (+0xc95 → +0x2110) and of two later spawns (+0x11b0, +0x1224). |
| +0x395f | Umd launcher (`[Syscore Umd]`, Audiod, GnmCompositor, VdecProxy, VencProxy) | 609 into the spawn parameter block (+0x1980); **on error the launch returns the SCE code** — MEASURED `launching … failed ret=0x8002004e` ×4. On success the block reaches the `rfork` path. |
| +0x21d0 | `rfork_thread` child entry (MEASURED: `rfork … regs(0x1030, …, 0x4021d0, …)`) | if the parameter's budget `!= -1`: 571(id); non-zero → spawn error. Then `chroot`, `sceKernelSetVmContainer` (559), `/dev/deci_*`, `execve`. |
| +0x17bed | second spawn child (process-spawn helper) | 571(id); failure writes `sceKernelSetBudget failed` and the child aborts; then 610(getpid) ≠ 2 → 570 kind 4 → `cpuset_setaffinity`. |
| +0x2e830 / +0x2e880 | app launcher `_appOnSpawnProcess` | either 568 with the type's limits (create a new budget) or 609 (own budget). T3. |
| +0x2eeae, +0x1f778, +0x20a70, +0x2ee9d | app teardown and state checks | 569(id) and 650(id). T3. |

ShellCore 11.00 has the same family in its launch service (`lnc_budget.cpp` assertion strings:
`sceKernelGetBudget(&m_budget)`, `sceKernelCreateBudget(&m_budget, name, proc_type,
&m_resources.at(0), m_resources.size(), &m_resources.at(0))`, `sceKernelGetResourceLimit(proc_type,
res, &num)`, `sceKernelDeleteBudget(m_budget)`), plus CPU-budget control for audio, IME and the
in-game store. That is T3.

**What T2 needs:** 609 for SysCore (and every daemon that asks), 571 for an id the caller may join
(its own, inherited budget at minimum), and 610 consistent with the budget. 570 kind 4 is needed
only for children whose type is not 2; Umd's daemons are system processes in SysCore's budget
(ASSUMED type 2, so the 570 branch is skipped). 568/569/650 are not on the T2 path.

## 4. What retail answers

Not measured for system processes. Known: the homebrew host's flexible budget (s02_budget, above).
Unknown: the ids (SysCore's, a title's), what the kernel stores per budget, the contents of the
limit tables `-2…-5`, whether a title may read them, errors for a foreign or missing id, and whether
a budget changes the process type that 610 reports.

**Proposed read-only console experiment `tests/experiments/t2_budget.c`** (raw syscalls, no
relocations, one string per record, as `t2_dev_list.c`), run in the GoldHEN host process:

1. 609 with `rdi` = a buffer filled with `0xa5`: result, carry, and whether the buffer changed (Q1).
2. 610(-1) and 650(id from 1): does the budget type equal the process type?
3. 570(id, buf[11] filled `0xa5`, &count=11): count, then each entry's kind/value/third word, raw.
4. 570(-1, …) and 570(-2 … -5, …): allowed for a title, and the limit tables if so.
5. 570 with `count = 1` on its own id: truncation or an error (sizes the kernel's contract).
6. 540 `evf_open("SceBootStatusFlags")`; if it opens, 543 `trywait(id, ~0, OR = 2, &result)` (no
   clear bit, so read-only), then 541 close. Prints the open errno or the current pattern.

No 568/569/571 call: they change state. A system-process view (SysCore's own id) needs a payload
injected into SysCore and is out of scope for a read-only experiment.

## 5. Design

### 5.1 Fit with existing mechanisms

- **racct/rctl** (in GENERIC, `RACCT_DEFAULT_TO_DISABLED`): subjects are process, user, login class
  and jail; there is no arbitrary process group. A budget as a nested jail would give
  `prison_racct` per budget but also changes visibility, chroot and privileges; rejected. racct stays
  the per-process meter it already is (`imgact_sce.c` stack/VMEM).
- **sce_dmem / flexible ledgers** ([M3 dmem design](m3-dmem-design.md)): the planned
  `game_reserved`/`system_reserved` ledgers are what a memory kind would charge; keying them by
  budget instead of by process is a later step, not T2.
- **FreeBSD cpuset**: kind 4 is an affinity mask that Sony userland applies itself through
  `cpuset_setaffinity`; the kernel only has to store and report it.
- **authinfo/ptype**: 610 comes from the profile today. M3 authinfo §5.3 already assumes the type
  belongs to the budget; with budgets, a process's 610 answer = its budget's type (ASSUMED; Q2).
- **ADR-013**: lists "budget membership" as process identity (copied on every fork, recomputed at
  exec). **Conflict:** SysCore sets the budget in the child *before* `execve`; recomputing it from the
  policy at exec would drop it. Amendment needed: a membership set through 571 survives `exec`; the
  policy only sets the default for a process that arrives without one (exec from a non-Sony parent,
  i.e. `opsupervisor` starting SysCore).

### 5.2 Where budgets live

| Option | Shape | Verdict |
|---|---|---|
| A. Per-process integer only | `sce_proc.budget` from the profile; 609 returns it, 571 accepts only the caller's own id | Enough for T2 Umd, but 568/570 later need objects anyway, and an id with no object is a fake |
| **B. Jail-tree table + membership** | Budget objects `{id, name, ptype, resources[≤11], members}` in a jail-OSD domain on the Sony jail root (same pattern as `sce_evf.c`); `sce_proc` holds a counted reference | **Recommended.** One mechanism already used twice (ADR-010); deletion and isolation follow the jail |
| C. Global kernel table | One table for all jails | Rejected: two Sony jails would share ids |

Life cycle under B:

- **Domain creation** (first Sony process in a jail tree): one system budget, type 2. Its id and its
  resource table come from `runtime/policies` as `assumed:` (later `fixture:` from Q3); the limit
  tables `-2…-5` likewise. No value is invented in C code.
- **exec from a non-Sony parent:** membership from the profile (system profiles → system budget;
  the title profile → a title budget, created on demand with the title limits, ASSUMED).
- **fork / rfork:** the child references the parent's budget (ADR-013 class 2).
- **571(id):** the id must exist in the caller's domain; then the membership moves. Unknown or
  foreign id: a named error (`ESRCH`, ASSUMED until Q4), logged through `sce_unsupported`.
- **exec after 571:** membership kept (amendment above).
- **exit:** the reference drops; an object with no members and no creator handle stays until 569.
- **568/569/650 (T3):** create stores the requested table and answers the granted table in `res2`
  (ASSUMED equal to the request until measured); 569 of a budget with members is a named error;
  650 returns the stored type.
- **570:** own or listed id → the stored entries, `*count` = number stored; `count` too small →
  truncate or error per Q5; unknown kind in 568's request → `EINVAL`.

### 5.3 Enforcement in T2

**Reporting only.** The kernel stores and returns the tables; it does not charge memory, threads or
descriptors against them, and `vm.budgets.mlock_avail` stays as M3 decided. This is not faked
success: every answer comes from a stored object whose values are labelled in the policy, and calls
outside the stored state return named errors. Enforcement per kind is a later task each, after the
kind's meaning is measured (memory onto the dmem/flexible ledgers, kind 4 needs none).

### 5.4 Order of work

1. ADR-013 amendment (membership across exec) and chapter 03 (budget table in the jail domain).
2. 609 + 571 + 610-from-budget together (never 609 alone, §1), with the system budget and policy.
3. 570 for own and `-2…-5` ids once Q3 gives values (or as `assumed:`), 568/569/650 under T3.

## 6. `SceBootStatusFlags`

**Producer.** READ: every 11.00 module in `/system` that contains the name was checked at each
reference to it — SysCore (+0x945, +0x2917, +0x3600, +0x31e92, +0x37ee0), ShellCore (11 sites),
orbis_audiod, GnmCompositor, SceVdecProxy, SceVencProxy, orbis_setip, libSceAvSetting,
libmdbg_syscore, libSceComposite — and each one **opens** the flag (540) and never creates it. Not
checked: libScePsm, libSceCompositeExt and the NPXS21000–21006/20001 apps (they also only contain
the name). So the flag exists before SysCore starts. ASSUMED: the kernel creates it, or the
kernel-embedded early init that starts SysCore on the console (not in the dump). Q6 can show whether
it exists in a running system and its bits; it cannot show who created it.

**Bits and waiters** (READ; S23 table rows for `0x40`, `0x400` and others still apply):

| Bit | Set by | Waited/polled by |
|---|---|---|
| `0x2` | SysCore after UMD init (+0xbca) and twice more; orbis_setip | — |
| `0x4` | not found | GnmCompositor polls, libSceComposite waits, ShellCore polls |
| `0x40` | SysCore after Mbus (S23) | ShellCore polls |
| `0x80` VSH_READY | ShellCore; SysCore when ShellCore fails to start | SysCore waits, 10 s |
| `0x100`, `0x800` | not found | ShellCore waits |
| `0x200` | SysCore (+0x37ef9, mdbg start) | libmdbg_syscore waits |
| `0x2000` | not found | SysCore waits 1 s after setting `0x20000`, logs and continues |
| `0x4000` SYS_DAEMONS | ShellCore | SysCore waits, 40 s |
| `0x8000` | SceVencProxy | — |
| `0x80000` CPUSET | ShellCore | SysCore waits |

Bits with no setter found (`0x4`, `0x100`, `0x400`, `0x800`, `0x2000`) are candidates for the
creator or for modules not scanned; a kernel that sets them would be guessing, so it must not.

**Design.** Two prerequisites, in order: (1) 540 open-by-name for flags with attr `0x100`
([M3 evf](m3-evf.md): "publish iff attr & 0x100"; today `ESRCH` always); (2) the creator. Options:

- **Kernel, at evf domain creation** (recommended): `sce_evf.c` creates the flag in the jail-tree
  domain it already owns, owned by the domain, not by a process; name and attributes (ASSUMED
  `0x121`: shared, multi-waiter, FIFO) and initial bits (0) from the policy. Fits "recreate the
  contract where Sony put it" if the console kernel is the creator; no new process.
- `opsupervisor` creates it: impossible without an Orbis helper process (a new moving part).
- SysCore patch or pre-created by a fake init: rejected (no per-binary patches, ADR-011).

## 7. Tests (for the implementation tasks)

- Host (`tests/orbis`): 609 in a Sony process returns the domain's system budget for a system
  profile; same id in an `RFMEM` child and after a copying fork; 571(own) succeeds; 571(unknown) and
  571(id of another jail tree) give the named error; 571 before `execve` survives `exec` (child's
  609 after exec); 610 equals the budget type; 609/571 from a FreeBSD process: `ENOSYS`; 570 on own
  id returns the stored count and entries, `count` too small per Q5; jail teardown frees the domain.
- Contracts: 609 and 571 `partial` with `proto`/`test`; 610 note updated; 570/568/569/650 stay
  `missing` until T3.
- S24 re-run: no `sceKernelGetBudget failed`; Umd children reach `execve` of orbis_audiod etc.
  (their own failures are new findings); ShellCore's child calls 571 and still execs.
- Evf: open-by-name of a `0x100` flag; a kernel-created `SceBootStatusFlags` visible in the Sony
  jail tree and not outside it; SysCore's `Boot evf opening failed` gone.

## 8. Console questions

- **Q1** Does 609 write through `rdi` or depend on any register? (experiment step 1)
- **Q2** Is 650(own budget) equal to 610(-1) for a title? (step 2)
- **Q3** A title's own budget table and the limit tables `-2…-5`, or the error for them. (steps 3–4)
- **Q4** Error for 570 on an unknown id; by analogy the 571 error. (add `570(0x7fff, …)` to step 4)
- **Q5** 570 with a short `count`. (step 5)
- **Q6** Does `SceBootStatusFlags` exist for a title, and which bits are set after boot? (step 6)
- Open, not answerable by a title: SysCore's budget id and type, who creates the boot flag, whether a
  child's budget survives `exec` on retail (READ says SysCore relies on it).

## Console measurement (supervisor, 2026-10-22)

The experiment is `tests/experiments/t2_budget.c` and its output is `t2_budget.expected`. It ran on a PS4 11.00 retail console through `ps4-abi run`, in GoldHEN's elevated host process SceSpZeroConf. It is read-only.

**609 and the budget type**
- **MEASURED:** 609 returns the budget id in rax (0 here) and leaves the `rdi` buffer untouched (still 0xa5). So the kernel ignores `rdi`, which answers Q1.
- **MEASURED:** 610(-1) and 650(0) both return 2. This system process has process type 2, and budget 0 is of type 2.

**570 on budget 0**
- **MEASURED:** it returns 11 entries. When asked for 1, it returns 1 entry; count 1 truncates without an error.
- **Entry layout (MEASURED):**
  - w0 has the kind in its low 32 bits (1..11) and a flag in its high 32 bits. The flag is 1 for every kind except kind 4, where it is 6.
  - w1 is the limit and w2 is the current use.
- **Measured values:**
  - kind 1: limit 0x1a800000 (424 MiB), used 0x11424000.
  - kind 2: limit 0xee800000, used 0xbc0b8000.
  - kind 3: limit 0x30000000 (768 MiB, the s02 budget figure), used 0xccc000.
  - kind 4: CPU mask 0xc0, the same system cores as the cpuset measurement.
  - kinds 5..11: count-like limits (0x400, 0x400, 0x200, 0x100, 0x100, 0x400, 0x1c00) with their uses.

**570 on other ids**
- **MEASURED:** -1 returns ESRCH.
- **MEASURED:** -2..-5 return limit tables with w2 = 0.
  - -2 (ptype 0): kind 1 is 0x148000000 (5.1 GiB), kinds 2 and 3 are 0, the CPU mask is 0x3f (game cores 0-5), and kind 5 is 0x101.
  - -3 (ptype 1): memory 0x30000000/0x70000000/0x10000000, CPU 0x3f.
  - -4 (ptype 2): the same limits as budget 0, CPU 0xc0.
  - -5 (ptype 3): all zero.
  - Which ptype is game, mini-app or system is ASSUMED: 0 = game, 2 = system.

**SceBootStatusFlags**
- **MEASURED:** the flag exists on retail and opens by name from this process (id 32831). A non-clearing trywait returns pattern 0x7fffde, and close succeeds.
- The flag is therefore created before or independently of any process that only opens it, which fits the READ creator analysis: the kernel or an early init.

**Design input:** a reporting-only budget table can carry these retail values verbatim as the jail's system budget 0 and the ptype limit tables. 609 should return the id in rax, and 570 should truncate to the requested count.

## Implementation (op-mol.13, 2026-10-22)

`kernel/sys/compat/sce/sce_budget.c` implements **reporting only**, with 609 and 571
introduced together. The seed is `runtime/policies/budgets.toml`. The existing
contracts generator compiles it into `sce_budget_policy.h`; gen/check compare
all 165 words with `tests/experiments/t2_budget.expected`, including the upper
32-bit flags and the used words. No resource limit is enforced.

### Objects, identity and lifetime

- A jail OSD slot on the top-level jail owns an immutable budget table. Descendant
  jails share that table; separate jail trees get independent objects. Publication
  uses `pr_mtx` and reserved OSD storage, following EVF/IPMI. Membership owns a
  domain reference. Jail teardown and the last reference release the table.
- **MEASURED seed:** system budget 0, type 2, all 11 entries exactly as measured;
  limit tables -2 through -5 are the four measured tables, with zero used words.
- **ASSUMED defaults:** each non-system policy type has a separate default budget:
  type 0 -> id 1, type 1 -> id 2, type 3 -> id 3. Each carries its measured type
  limits with zero use. These ids and initial usages were not measured. An image
  arriving without explicit membership follows its authinfo policy type, retaining
  today's process-type default. There is no per-binary budget exception.
- `sce_proc` holds membership and an explicit-assignment bit under its existing
  lock. Every copying or sharing fork holds another reference and copies the bit;
  changes to the bit remain local to the child. A 571 assignment survives a Sony
  exec per the owner-approved ADR-013 amendment. The image activator holds that
  reference **before** `exec_new_vmspace` invokes `sv_onexec_old`, transfers it to
  the fresh `sce_proc`, and releases it on failure. An exec without an assignment
  selects the new image's default. Native exec drops Sony state as before.
- Authinfo, the title/system image profile and 612 flags still come from the new
  executable's policy. 610 reports the effective budget type. Thus an unlisted
  daemon explicitly assigned to SysCore's budget retains type 2 without inheriting
  SysCore's other image identity or changing exec-root selection.
- No allocation or user access takes place under a jail mutex. Jail publication
  and membership locking are separate; the code never nests `pr_mtx` under the
  process-state/aspace lock. Jail attachment across trees with live membership
  returns `EBUSY`, following EVF/IPMI; attachment within a tree is allowed.

### Answers and remaining assumptions

| Call | T2 behavior | Evidence / boundary |
|---|---|---|
| 609 | caller's budget id in `rax`; no kernel arguments, ignores `rdi` | MEASURED |
| 610 | effective budget type; existing pid lookup and visibility rules unchanged | MEASURED self conventions; policy/default membership ASSUMED |
| 650 | stored budget type; negative/absent ids `ESRCH` | MEASURED `650(0) = 2`; other errors ASSUMED |
| 570 | 24-byte kind/flag, limit, used entries; min(requested count, 11) entries and resulting count | MEASURED count 1 and 11, -1 `ESRCH`, four limit tables; extension to other counts ASSUMED |
| 571 | own inherited budget succeeds and marks membership explicit | READ SysCore +0x21d0/+0x17bed; permission rule ASSUMED |
| 568 / 569 | `EOPNOTSUPP`, one diagnostic per operation per process image | READ: not needed by the T2 Umd/ShellCore spawn path; creation/deletion remain T3 |

571 does **not** invent an authinfo capability bit. The READ evidence requires
only that a child join its inherited budget. T2 permits exactly that operation:
a different existing local budget gives `EPERM`; a missing/negative id gives
`ESRCH`, with one diagnostic for unsupported assignment per image. Failed sets
leave both membership and the explicit bit unchanged. A numeric id always names
an object in the caller's own jail-tree table; it cannot select another tree's
object, even when the two tables use the same number.

570 returns `EINVAL` for a negative count (ASSUMED), copies no entries for zero,
and clamps larger counts to 11. Invalid pointers give `EFAULT`; a failed entry
copy does not update count. Missing ids give `ESRCH` before accessing pointers.
The `used` words in budget 0 are the **MEASURED snapshot, ASSUMED as this jail's
reported use**, explicitly marked in the policy and generated header. The other
resource meanings have not been established; even kind 3's relation to flexible
memory is ASSUMED. Existing VM/dmem ledgers are per address space, not per budget,
and cannot cheaply supply a correct aggregate across members and shared RFMEM
address spaces. No snapshot is described as live accounting or enforcement.

### Contracts and verification

568–571, 609 and 650 are `sony` / `partial`, including the named-error T3
boundaries; 610 remains `partial` and its note now describes effective membership.
568–571 explicitly override the colliding stable/15 syscalls only in the Orbis
table. Native syscalls keep their original dispatch. The old 650 ENOSYS probes in
the syscall and parallel-ABI fixtures move to unused slot 1023.

Guest group `budget` builds only our own freestanding images. It stages the
fixture at the listed SysCore path, refuses an existing file, and cleans up its
own fixture. It checks every measured word, untouched tail bytes, counts 0..12,
-1/absent ids, invalid pointers, named errors, copying-fork inheritance, and 571
in copying and RFMEM children (including SysCore's exact `0x1030` flags) before
exec into an unlisted image. A subsequent
unassigned child verifies that the first child's set did not alter the parent.
The native fixture exercises stable/15 568–571 and absent 609/610/650 both inside
and outside the Sony jail. Its pipe is syscall **42**, never Orbis 542.

Host tests execute the production budget code under ASan/UBSan with allocation,
copyin/out and lock checks, concurrent domain publication, descendant/sibling-tree
isolation, explicit exec holds, OSD destruction with live references, and one-shot
diagnostics. Existing production fork and p_emuldata lifetime harnesses now cover
membership copying and transfer through old-state destruction. The authinfo test
checks budget type independently from the new image's profile. Kernel-header
compilation uses the module warning flags, including `-Werror`, `-Wcast-qual`,
WITNESS and INVARIANTS. All five changed kernel translation units also compile
as optimized amd64 kernel objects with these warning flags and pass a relocatable
link. Local results: 401 `tests/orbis` host tests run, OK with four skips (optional
fixture/tooling checks); 98 contracts host tests pass; contracts gen, sysent gen,
contracts check and `git diff --check` pass. Guest execution and the full VM gate
remain supervisor validation; building guest images and host tests do not
establish an S24 result.

Suggested validation from an environment allowed to build and boot the VM:
`tools/check.sh orbis --only budget --only fork --only authinfo --only parallel`
(partial gate); `tools/check.sh all` remains the merge gate.

### S24 re-run r30 (supervisor, 2026-10-22)

Branch t2/budgets on main after op-mol.12, label `r30-budgets`. The gate passed 234/234 first. The raw outputs are in `$MAKEOBJDIRPREFIX/s24/runs/r30-budgets`.

- **MEASURED: the budget barrier is gone.** SysCore's Umd launcher logs `launching Audiod PID=0x540`, `GnmCompositor PID=0x541`, `VdecProxy PID=0x544` and `VencProxy PID=0x545`, where it used to log `sceKernelGetBudget failed 8002004e`.
- ShellCore still starts, and it now gets further: `ModuleLoaderSync 5082 msec`. It then takes SIGSEGV at about 9.5 s. That crash is not analysed here.
- **Next barrier (MEASURED):** each daemon child opens deci stdio, calls 603 `rdup` (ENOSYS, unimplemented) and takes SIGSEGV before `execve`. This is op-mol.29.

### Proposed chapter text (03 Personality; supervisor edits the chapter)

Budget objects live in a jail-tree OSD domain, shared by descendant jails and
independent across jail trees. T2 reports the PS4 11.00 measured system budget 0
and the four process-type limit tables from `runtime/policies/budgets.toml`,
validated by contracts against the console fixture. Resource enforcement and
live aggregate usage accounting are deferred; reported system usages are an
explicitly assumed snapshot. Membership is process identity in `sce_proc`: every
fork copies a counted reference, and membership explicitly assigned by 571
survives Sony exec under the 2026-10-22 ADR-013 amendment. Unassigned execs choose
the authinfo policy default. The effective budget determines 610's process type;
other image identity is recomputed normally. 609 returns the id in `rax`, 570
reports bounded tables, and 650 reports the stored type. T2 571 allows joining
the inherited budget; other moves have named errors. Budget create/delete remain
named `EOPNOTSUPP` boundaries for T3.
