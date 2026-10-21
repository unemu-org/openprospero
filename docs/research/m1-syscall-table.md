# M1: Orbis syscall table from ATL-88 (`op-5xv.2`) — design

Status: **accepted and implemented** (decisions in point 9, implementation results in point 10). Labels: **MEASURED** (measured), **READ** (read in the source), **ASSUMED** (assumed). Data: orbdata `f35563c` (lock `contracts/orbdata.lock`), FreeBSD `03d26200a599` (`tools/pins`), table S06 (`docs/research/s06-syscalls-orbis.md`), generator `tools/contracts` from `op-5xv.1` (`23e57cd`).

## 1. Scope: which numbers get a record

MEASURED:

- orbdata reaches 385 numbers: stubs in 22 libraries plus calls through stubs.
- S06 classifies 369 numbers: 215 `freebsd`, 139 `sony`, 10 `adapter` and 5 `undecided` (417, 421, 422, 423, 454).
- Differences:
  - 26 (`ptrace`), 66 (`vfork`), 251 (`rfork`) and 421 (`getcontext`) are in S06, but have no stub in any `kernel.json`. Each has a libkernel export that performs exactly this one number (`core.json`: `ZtQi1QZANgc`, `9jJTRrWCWK0`, `bSDxEpGzmUE`, `dar03AOn+nM`).
  - 20 numbers have a stub but are not in S06: 14, 132, 377, 384–389, 409–411, 415, 497, 498, 516, 517, 589, 590, 597. All of them are unexported stubs in `libkernel_devtoollog`; no export reaches them, and S06 took numbers reached by exports and libkernel stubs.

**Proposal (approved):**

- A record is given to every S06 number with class `freebsd`, `adapter` or `sony`: 364 records (21 existing plus 343 new, all new ones with `status = "missing"`).
- The 5 `undecided` numbers get no record until experiments E1/E2 settle them; they stay `UNIMPL`. The report shows them as "undecided (S06)".
- The 20 numbers that come only from `libkernel_devtoollog` get no record. The report shows them as "reached, no class". When S06 or a new spike classifies them, they get a record.
- A number without a stub (26, 66, 251, 421) gets the export fact (point 5); 421 still has no record (`undecided`).

## 2. What a record does to the table

- **Rule (approved):** a live entry (`NOPROTO`/`STD`) generates only a record with `status` equal to `partial` or `implemented`. A `missing` record stays `UNIMPL`, that is `ENOSYS` with a diagnostic line and the probe `orbis:::nosys`, like a number without a record.
- Reason from chapter 03:
  - "The personality table contains exactly the numbers that are needed; the rest return `ENOSYS` with a diagnostic entry";
  - "We do not fake success for an unknown number";
  - "A number does not mean FreeBSD semantics": class `freebsd` in S06 rests on a matching name and arity (MEASURED/READ), not on checked behaviour.
  - Enabling the 215 FreeBSD implementations at once would change the behaviour of the real Sony userspace without a test. A number moves to `partial`/`implemented` only with a test (point 4).
- Fields: `proto` (for `adapter`/`sony`), `test` and `overrides_freebsd` are required only for live statuses; for `missing` they are allowed but optional. `check` verifies the fact of every record, including `missing`.

## 3. `COMPATn` and `NOSTD` entries

### Which numbers this concerns (MEASURED at the pin, parser corrected, point 7)

Among the S06 numbers of class `freebsd`, FreeBSD at the pin has an entry other than `STD`:

| FreeBSD entry type | Numbers (name) |
|---|---|
| `COMPAT10` | 42 `pipe`, 434 `_umtx_lock`, 435 `_umtx_unlock` |
| `COMPAT11` | 188 `stat`, 189 `fstat`, 190 `lstat`, 196 `getdirentries`, 272 `getdents`, 395 `getfsstat`, 396 `statfs`, 397 `fstatfs`, 493 `fstatat` |
| `COMPAT12` | 482 `shm_open` |
| `COMPAT14` | 79 `getgroups`, 80 `setgroups` |
| `NOSTD` (module `sem`) | 400–408, 441 (`ksem_*`) |
| `NOSTD` (module `mqueuefs`) | 457–462 (`kmq_*`) |

In addition, 363 `kevent` (`COMPAT11`), but it is an `adapter` with its own prototype, so this does not apply to it.

### Form of `COMPATn` (experiment, MEASURED)

A manual entry for 188 in a copy of `syscalls.master` in a fresh temporary directory, passed through `tools/build/sysent.sh`:

```
188	AUE_STAT	COMPAT11|NOPROTO {
		int stat(
		    _In_z_ const char *path,
		    _Out_ struct freebsd11_stat *ub
		);
	}
```

- `syscalls.conf` with `compat_set=""` (today): the FreeBSD generator ends with a Lua error (`init_sysent.lua:139`), exit code 1. A `COMPATn` entry therefore requires `compat_set="native"`.
- With `compat_set="native"`: `orbis_sysent.c` gets
  `{ compat11(AS(freebsd11_stat_args),stat), .sy_auevent = AUE_STAT, … }` and the macro `compat11(n, name)` → `freebsd11_##name` under `#ifdef COMPAT_FREEBSD11`, and `nosys` otherwise. `orbis_proto.h` does not declare `freebsd11_stat_args` (`NOPROTO`); the declaration comes from `sys/sysproto.h`. The name in `orbis_syscalls.c`: `"compat11.stat"`.
- Kernel build with this variant (`tools/build/build.sh kernel` from the worktree directory, then restored): passes; `llvm-nm orbis.ko` shows `U freebsd11_stat`, that is, the module resolves the entry to the FreeBSD 11 implementation. The kernel has `T freebsd11_stat`, `freebsd10_pipe`, `freebsd10__umtx_lock`, `freebsd11_getdirentries`, `freebsd12_shm_open`, `freebsd14_getgroups` (MEASURED `llvm-nm`); the GENERIC that `OPENPROSPERO` includes has `COMPAT_FREEBSD10`, `11`, `12`, `14` (READ).
- Execution (that a call to 188 from a Sony process reaches `freebsd11_stat`) is not yet checked: this is the test of the first `COMPATn` record at implementation (point 4).
- **Proposal:**
  - `syscalls.conf`: `compat_set="native"`.
  - A `freebsd` record above a `COMPATn` entry generates `<nr>\t<AUE>\tCOMPATn|NOPROTO { <prototype
    FreeBSD> }`, with `NORETURN` if FreeBSD has it, and without `CAPENABLED`.
  - `check` verifies that the option `COMPAT_FREEBSDn` is in the kernel configuration (`OPENPROSPERO` plus the `GENERIC` included at the pin). Without it, the macro silently gives `nosys`, which bypasses `orbis_nosys` (no line and no probe).
  - `OPENPROSPERO` today names explicitly only `COMPAT_FREEBSD11`; the other three come from GENERIC. Whether to add them explicitly is decided by the owner of chapter 02 (kernel configuration), following their rule "options listed explicitly".

### `NOSTD` (`ksem_*`, `kmq_*`)

READ:

- Natively these slots are in `sysent` as `lkmressys` with `SY_THR_ABSENT`. The module `sem` (`kern/uipc_sem.c`, `optional p1003_1b_semaphores`, not in GENERIC) registers its handlers when loaded through `syscall_helper_register(ksem_syscalls, …)`, that is, into the native table. The array `ksem_syscalls` is `static`.
- **freebsd32:** the table has the same slots as `lkmressys`/`SY_THR_ABSENT`, and the module `sem` registers a separate list `ksem32_syscalls` through `syscall32_helper_register` (uipc_sem.c, section `COMPAT_FREEBSD32`). The module knows the freebsd32 table by name.
- **linux:** `linux_misc.c` calls `sys_kmq_unlink` and `kern_kmq_*` directly, and `MODULE_DEPEND(linux, mqueuefs, 1, 1, 1)` makes the kld linker load `mqueuefs` and resolve symbols between modules.
- **Can the personality refer to the module's sysent:** not to the table (it is `static` and registered only in the native and freebsd32 tables). To the functions `sys_ksem_*` and `sys_kmq_*`, yes, as linux does: through `MODULE_DEPEND` and ordinary symbols.

**Proposal (for decision):**

- The `ksem`/`kmq` records get a new field `requires_module = "sem"` / `"mqueuefs"`.
- When a record is live, the generator makes a plain `NOPROTO` entry from it (without `NOSTD`), and `check` requires `MODULE_DEPEND(orbis, <module>, 1, 1, 1)` in the personality code (linux pattern).
- For decision, all 16 records stay `missing`, and the generator refuses a live record above `NOSTD` (today's list of allowed flags).

## 4. Tests

- **`test` field for a `freebsd` pass:** the test is a program in `tests/orbis/` run as a Sony image (an ELF file with a Sony `e_type`, like `tests/orbis/images/syscalls.c`). It performs a raw `syscall(nr, …)` from an Orbis process and checks:
  - one successful path with a result known from FreeBSD (e.g. `getpid` = the pid from `getppid` of the parent, `dup` returns a new descriptor);
  - one error path with a FreeBSD errno (e.g. a bad descriptor → `EBADF`).
  - For `COMPATn` also the layout of the old structure (e.g. the size of `freebsd11_stat`).
  - The mere fact that the number does not return `ENOSYS` is not sufficient.
- **Form of the field:** the test file path as today, with an optional anchor `#<check name>` (`tests/orbis/images/syscalls.c#getpid`). `check` verifies that the file exists and that the anchor appears in the file as a check name. Live statuses require `test`.
- **`tests/orbis/run.py`:** today it has a fixed list of checks. Proposal: the test images print the check name, and `run.py` after a run compares the set of anchors from live records with the set of checks that passed. A live record without a passed check is a FAIL.
- **ATF (`op-5xv.5`):** the same key. `Kyuafile` in the guest is generated from live records (one entry per test file), and the anchors become ATF test case names.
- **Coverage report:** columns number, name, class, status, live in the table (yes/no), kind of fact (stub/export), type of FreeBSD entry (`STD`/`COMPATn`/`NOSTD`/none), test. Totals: live by class, `missing` by class, `undecided (S06)`, reached without class (devtoollog), `COMPATn` and `NOSTD` pending.

## 5. Facts

MEASURED for the 369 S06 numbers:

| Kind of fact | Count | Notes |
|---|---|---|
| libkernel stub (`measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=…]`) | 296 | 454 has two stubs (0x1690 exported, 0x2ba0 internal); selection by address picks one |
| libkernel export with one number (`measured/ps4/libkernel/core.json#functions.<NID>`) | 73 | including 26, 66, 251, 421, which have no stub anywhere |
| stub only in `libkernel_devtoollog` | 0 | not needed |
| only `read:` | 0 | |

- Order of selection: libkernel stub (with the NID, if present), otherwise libkernel export with exactly one number.
- **S06 vs FreeBSD at the pin (classes `freebsd` and `adapter`):** the name of the FreeBSD entry equals the name in the "stable/15" column of S06 for all numbers; 0 differences (after the parser fix).
- **S06 vs orbdata (numbers):** 4 S06 numbers without a stub (above, they have an export fact); 20 orbdata numbers without an S06 class (devtoollog). The class disagreement cannot be measured from orbdata: orbdata has no classes, and S06 classes are S06's decisions.

## 6. What changes for Sony userspace

- According to point 2, adding 343 `missing` records does not change the generated table or `orbis_*.c/h`: each of these numbers was and stays `UNIMPL`. At implementation this is checked: `syscalls.master` and the `sysent.sh` outputs byte for byte as before (expected, to be measured).
- The same 21 numbers work as today. New numbers start to work only when their record moves to `partial`/`implemented` with a test; each such step is a separate change with its own test.
- **The existing 56 checks in `tests/orbis`** will show no regression, including:
  - `syscall 650 (inside the table) fails ENOSYS` and `orbis:::nosys inside the table` (650 is in S06 as `sony` `budget_get_ptype_of_budget`, which stays `missing`, so `UNIMPL`);
  - `5000 beyond the table`.
  - New numbers are not shown by these checks. Note: when 650 becomes live someday, the test must choose another number without a live record; `check` can enforce this (the number used by the test has no live record).

## 7. Finding in the merged code: `parse_master` drops entries

- MEASURED: the `ENTRY` expression in `tools/contracts/contracts.py` requires exactly one tab between columns. In `sys/kern/syscalls.master` of FreeBSD at the pin there are 606 numbers in entries, and the parser saw 603. Skipped:
  - 41 `AUE_DUP\t\tSTD` (two tabs);
  - 554 `AUE_GETDIRENTRIES STD` (a space);
  - 600 with space alignment.
- Effect: the `freebsd` record for 41 (`dup`, class `freebsd` in S06) would get the error "FreeBSD has no entry", and an `adapter`/`sony` record on 554 or 600 would bypass the `overrides_freebsd` check.
- **Fix in this task (approved):**
  - any whitespace between columns;
  - a test with the shapes of 41, 554 and 600;
  - a new check: the number of numbers from `parse_master` must equal the number of numbers from entry lines (without comments) in the FreeBSD file at the pin; a difference is a named error, not a silent skip.

## 8. Implementation plan (after acceptance)

1. Fix `parse_master` with tests and the count check (point 7).
2. Generator: status rule (point 2), `compat_set="native"` and the `COMPATn|NOPROTO` entry (point 3), check of the option `COMPAT_FREEBSDn`; refusal of `NOSTD` pending the decision.
3. 343 new records from S06 (class, name, fact according to point 5, `status = "missing"`), appended by a one-off script in a temporary directory, not in the repository; `check` verifies every fact.
4. `test` field with an anchor and a check in `run.py` (point 4); report with the new columns.
5. Gates: `unittest -W error`, `contracts.py check`, build, full `tools/check.sh`; proof that the table and `orbis_*.c/h` are byte for byte as before adding the records.

## 9. Decisions (project acceptance)

- **`NOSTD`:** the `requires_module` field plus `MODULE_DEPEND(orbis, <module>, 1, 1, 1)` checked by `check`. A live `NOSTD` record may refer only to a function visible outside in the kernel or module. Now nothing becomes live: all 16 records stay `missing`.
- **`test` = path#anchor:** `check` verifies that the anchor exists; `run.py` ends with an error when the anchor of a live record is not among the passed checks. The generated `Kyuafile` waits for `op-5xv.5`; here only the rule (below).
- **`COMPATn`:** `check` reads the effective kernel configuration and rejects a live `COMPATn` record without the option. `OPENPROSPERO` unchanged. Switching `compat_set="native"` only when the output stays byte for byte the same; otherwise postponed to the first live `COMPATn` record.
- **`ENOSYS` probes:** `check` rejects a live record on a number that a test uses as an `ENOSYS` probe; the numbers come from the tests.

## 10. Implementation (`op-5xv.2`)

### What was done

- **`parse_master`:** any whitespace between columns. New check: every number from an entry line (a line starting with a number) must be read; otherwise a named `freebsd` error with the list of numbers. MEASURED: at the pin the parser reads 606 numbers (previously 603); 41, 554 and 600 are in the unit test.
- **Status rule:** a live entry generates only `partial`/`implemented`; `missing` gives the same as no record (a unit test compares the whole output). `proto` (`adapter`/`sony`) and `test` are required only for live statuses. The fact and the FreeBSD name (for class `freebsd`) are checked for every record.
- **`COMPATn`:** a `freebsd` record above a `COMPATn` entry generates `COMPATn|NOPROTO` (with `NORETURN`, without `CAPENABLED`). A live such record requires:
  - `compat_set="native"` in `syscalls.conf` (otherwise the FreeBSD generator ends with a Lua error, point 3);
  - the option `COMPAT_FREEBSDn` in the effective configuration: `DEFAULTS` of config(8), then `kernel/conf/OPENPROSPERO` with `include`s resolved (first `kernel/conf`, then `sys/amd64/conf` of FreeBSD at the pin), `nooptions` removes it.
  MEASURED: the effective configuration has `COMPAT_FREEBSD4`, `5`, `6`, `7`, `9`, `10`, `11`, `12`, `13`, `14` and `32`.
- **`compat_set="native"` is not enabled.** MEASURED (today's `syscalls.master` in a fresh directory through `tools/build/sysent.sh`): with `native`, `orbis_sysent.c` gets 54 new lines (definitions of the `compat*` macros), and `orbis_proto.h` gets empty `#ifdef COMPAT_*` blocks; `orbis_syscall.h`, `orbis_syscalls.c` and `orbis_systrace_args.c` unchanged. The output is not byte for byte the same, so the switch waits for the first live `COMPATn` record; until then `check` rejects such a record with the named error `compat`.
- **`NOSTD`:** the `requires_module` field (`sem` or `mqueuefs`) goes together with a `NOSTD` entry, in every status. A live record requires `MODULE_DEPEND(orbis, <module>, 1, 1, 1)` in `kernel/sys/compat/orbis/*.c` (outside comments), and that `sys_<name>` is not `static` in the module's source at the pin (`uipc_sem.c`, `uipc_mqueue.c`; the file must declare the module in version 1). The generator makes a plain `NOPROTO` from it. READ/MEASURED: `sys_ksem_*` (10) and `sys_kmq_*` (6) are visible outside at the pin (`int` on the line above the definition), so a live `ksem` record is not an error of visibility today; the missing `MODULE_DEPEND` stops it. All 16 records stay `missing`.
- **343 new records** (one-off script outside the repository, orbdata read-only through git): 210 `freebsd`, 5 `adapter`, 128 `sony`, all `missing`. Facts: 271 libkernel stubs, 72 libkernel exports with one number. Name from the "Sony" column of S06, otherwise from the FreeBSD 9 column; 678 and 679 have no name in S06 and got `unnamed_678`/`unnamed_679` with a comment. The classes of the existing 21 records agree with S06. Totals: 215 `freebsd`, 10 `adapter`, 139 `sony` = 364. The five `undecided` numbers stand in the `undecided` field of `syscalls.toml`; `check` ensures they have no record.
- **`test` with an anchor:** `tests/<file>#<check name>`. `check` verifies that the name appears in the file as a string literal (`check(…, "<name>")` in the image, `r.check("<name>", …)` in `run.py`). `run.py` collects the checks that passed: lines `ok   <name>` from the images `syscalls`, `pages`, `events` and `dynlib_test` and its own checks, and adds one check: every live record with an anchor has a passed check of that name. Today no record has an anchor (21 live ones point to a file), so this check counts 0.
- **Rule for `Kyuafile` (`op-5xv.5`, not implemented):** one entry per test file of live records; anchors become ATF case names, and a live record without a case of that name is a generator error.
- **`ENOSYS` probes:** the numbers come from the test: `tests/orbis/images/syscalls.c` defines `ENOSYS_PROBE_INSIDE 650` and `ENOSYS_PROBE_BEYOND 5000` and uses them in calls and check names; `run.py` reads the same lines for DTrace and log checks; `check` collects every `#define ENOSYS_PROBE_*` from `tests/orbis/images/*.c` and rejects a live record on such a number (a missing definition is also an error, so the check does not disappear silently).
- **Report:** columns number, name, libraries, class, status, live, fact (`stub`/`export`/`read:`), FreeBSD entry (`STD`/`COMPATn`/`NOSTD`/other flags/`none`), test. Totals (MEASURED at lock `f35563c`): 385 numbers reached; 364 records, 21 live; `freebsd` 5 live / 210 `missing`, `adapter` 5 / 5, `sony` 11 / 128; `undecided` 5; reached without class 20 (devtoollog); facts: 292 stubs, 72 exports; `COMPATn` pending 15, `NOSTD` pending 16.

### Checks (MEASURED)

- `syscalls.master` and the `sysent.sh` outputs (`orbis_proto.h`, `orbis_syscall.h`, `orbis_syscalls.c`, `orbis_sysent.c`, `orbis_systrace_args.c`) generated from the 364 records in a fresh directory are byte for byte as on `main`; `kernel/` has no differences from `main`.
- Named errors on real data (record changed only in memory): 188 live → `compat_set="native"`; 400 live → `MODULE_DEPEND(orbis, sem, 1, 1, 1)`; 650 live → `ENOSYS` probe; 41 live → passes (after the parser fix).
- `python3 -W error -m unittest` in `tools/contracts`: 58 tests, OK. `contracts.py check`: ok.
- Full `tools/check.sh` (all steps): PASS in 323 s; `tests/orbis/run.py` 57/57 (56 as before plus the new anchor check, today 0 anchors); the probe checks 650 and 5000 pass with the numbers read from `syscalls.c`.


### Review, round 1: gate fixes (not yet active)

- **config(8) keywords:** `option`/`nooption` next to `options`/`nooptions` (READ: `lang.l`, keyword table). Option lists are read with quoted values (`A="x, y"`); a list that cannot be read is a named error.
- **Order of `include` as in config(8)** (READ: `Makefile.inc1` runs `config` in `sys/amd64/conf` with `-I KERNCONFDIR -I KRNLCONFDIR`; `main.cc` adds each `-I` through `SLIST_INSERT_HEAD`, so the last is first; `lang.l` `include()` tries the current directory, then `../../conf`, then the `-I` paths): `sys/amd64/conf`, `sys/conf`, `sys/amd64/conf`, `kernel/conf`. A file in `kernel/conf` therefore does not override a FreeBSD file of the same name. `DEFAULTS` only from `sys/amd64/conf` (`main.cc`). Test with overriding files.
- **`MODULE_DEPEND`:** only a line counts from column 0, outside any preprocessor condition (`#if`/`#ifdef`/`#ifndef` … `#endif`), after masking comments and string literals. Searched in all `.c` files of `SRCS` in `kernel/sys/modules/orbis/Makefile` (through `.PATH`, so also `compat/sce`). Tests: `#if 0`, `#ifdef`, the `#else` branch, a string literal, `"/*"` inside a literal, comments, indentation, another version, another module, a `#define` with continuation, a file outside `SRCS`.
- **`ENOSYS` probes:** `#define ENOSYS_PROBE_*` from `.c` and `.h` files in `tests/orbis/images`, the value as a C integer constant (decimal, `0x`, octal, suffixes `u`/`l`). An unreadable value, no value, a function-like macro and two different values for one name are named errors; no definition at all is also one. `run.py` takes the numbers from the same function (`contracts.probe_defines`).
- **Anchors:** only a plain string literal in the place of the check name counts: the last argument of `check(…)` in C, the first argument of `r.check(…)` in `run.py`. A literal in `printf`, in a comment, in another string or in a details argument is not a name. A name built with a macro (`"syscall " STR(…)`) or with an f-string cannot be an anchor (also written in the header of `syscalls.toml`). MEASURED: the test files contain 9 (`syscalls.c`), 15 (`pages.c`), 31 (`events.c`), 31 (`dynlib/main.c`) and 26 (`run.py`) names suitable as anchors.
- **Entry line:** every line starting with a digit is an entry line, so `77` or `12abc` is a named `parse_master` error.
- **`compat_set`:** read as in `sys/tools/syscalls/config.lua`: a value in quotes or without, a `#` comment allowed; absent means the default `native` from `config.lua`; two `compat_set` lines, or a line at which `config.lua` would stop, is an error.
- Checks after the round (MEASURED): `unittest -W error` 62 tests OK; `contracts.py check` ok; generated files byte for byte as `main`; full `tools/check.sh` PASS in 392 s, `run.py` 57/57.
