# M1: kernel structure layout tests (`op-5xv.3`) — design

Status: **accepted and implemented** (decisions and results in point 6).
Markers: **MEASURED** (measured), **READ** (read in the source), **ASSUMED** (assumed).
Data: orbdata `f35563c` (lock `contracts/orbdata.lock`), FreeBSD `03d26200a599` (`tools/pins`),
OpenProspero `main` at `56e81fd`. The orbdata reading scripts (only `git show` at the lock) are in a
temporary directory, not in the repository.

## 0. Where the sources are that the bead points to (MEASURED)

- **`orbis_abi.h` is not in orbabi, but in orbsdk:** `~/src/orbis-ports/orbsdk/abi/orbis_abi.h`.
  Last changed in commit `802706e403e1` (2026-09-23); orbsdk HEAD is `aab618d`.
  - It is a hand-written header, for userspace: `#error` if `__ORBIS__`/`__PS4__` is missing. It cannot
    be included in a kernel build.
  - Constants are marked with their source: `[KERNEL]` (measured on the console by reading a buffer filled
    with a pattern), `[SONY]`, `[LIBC]` and `[HEADER]`.
  - Relevant to us is the section "[KERNEL] structs libkernel writes" (measured 2026-09-21): `kevent` 32 B and
    its fields, `timespec` 16, `timeval` 16, `sigaction` 32, `sigset` 16, `rusage` 144, `pollfd`,
    `iovec`, `stack_t`. In addition, sections of `struct stat` (offsets measured on the console) and `struct dirent`.
  - A note from the header itself: `dirent` is the shape of the sysroot header, "the kernel side is
    unmeasured". This is not a kernel measurement.
- **orbabi** (`~/src/orbkit-dev/orbabi`) is generated from orbdata `a3975d9` by orbatlas
  `3f7bd7f` (`orbabi.toml`).
  - Commit `a3975d9` is not on our lock line `f35563c`: the branches diverged, 20 and 27
    commits from the common ancestor.
  - `include/orbis/libkernel.h` declares only prototypes; `struct stat` there is a forward declaration
    without a layout. **orbabi gives no kernel structure layout today, so we do not pin it.**
- **orbdata `structures.json` for libkernel at the lock:** 524 argument records. Records of functions that pass
  a pointer straight to a syscall (`stat`, `fstat`, `sceKernelStat`, `kevent`,
  `sceKernelWaitEqueue` arg1, `clock_gettime`, `getdents`, `sysctl` arg2, `sigaction`…) have no range or accesses:
  libkernel does not touch the buffer itself, so there is nothing to measure. The useful
  records are in the table in point 1.

## 1. Structures that the personality copies from or to the Sony process

### Today (MEASURED: grep `copyin|copyout|SYSCTL_IN` in `kernel/sys/compat/{orbis,sce}`)

| Structure | Definition | Copying | Sources of truth (point 2) |
|---|---|---|---|
| `sce_module_info_ex` (0x1a8) with `sce_module_segment` (16 B) | `sce/sce_dynlib.h:65`, `:71` | `sce_dynlib_sys.c:346` (copyin of the `size` field), `:377` (copyout of the whole) | orbdata `f7KBOafysXo:arg2` (lower bound 0x1a8); `read:libkernel.sprx@11.00#0x1eb0` (fields) |
| `sce_kevent` (32 B, FreeBSD 11 `kevent`) | `sce/sce_event.c:64`, manual size assert `:73` | `sce_event.c:265` (copyin of the change list), `:296` (copyout of events) | orbsdk `ORBIS_ABI_KEVENT_*` (console); orbdata accessors `sceKernelGetEvent*` arg0; FreeBSD `struct freebsd11_kevent` (`sys/sys/event.h:96`) |
| `struct bintime` (16 B), HR timer filter data | FreeBSD `sys/sys/time.h:53` | `sce_event.c:237` | orbdata `sceKernelAddHRTimerEvent` `R74tt43xP6k:arg2` (range 16, reads 0/8 and 8/8) |
| `struct timespec` (16 B), timeout 363 | FreeBSD | `sce_event.c:318` | orbsdk `ORBIS_ABI_TIMESPEC_SIZE`; orbdata `sceKernelNanosleep` `QvsZxomvUHs:arg1` (write 0/16), `pthread_cond_timedwait` `27bAgiJmOh0:arg2` (reads 0/8, 8/8) |
| `u_long` array `AT_PAGESIZES` | — | `orbis/orbis_sysvec.c:119` | FreeBSD (native auxv write), `read:` S05/S07 |

Scalars without a structure (the size follows from the prototype in `syscalls.toml`, not from `types.toml`):
- 591 address u64 (`sce_dynlib_sys.c:288`);
- 592/659 array of `int` handles and a `size_t` counter (`:311`, `:318`);
- 594 `int` handle (`:235`);
- 649 8 B value (`:410`);
- 598 two u64 (`:434`, `:436`);
- 202 name `int[2]`, `size_t`, `int` (`sce_vm.c:172–188`);
- `copyinstr` strings (`sce_dynlib_sys.c:207`, `:277`, `sce_mdbg.c:71`).

The counter in 592 is 8 B (`size_t`) according to the S04 reading; for this structure that is READ, not an orbdata fact.

Out of scope:
- **`sce_event_post_req`** (`sce_event.c:330`): our own test sysctl, not Sony ABI.
- **ELF file structures** (`Elf64_Dyn`, `Elf64_Sym`, `Elf64_Rela`): `sce_dynlib.c:306–311` checks
  them at load time against `DT_SCE_SYMENT`/`DT_SCE_RELAENT`. This is the file format, not a layout passed through a syscall.

### Next in M1 and just after it (READ: beads and `docs/research/s06-syscalls-orbis.md`)

| Structure | When | Sources of truth |
|---|---|---|
| `struct timespec` for 232/234 (`clock_gettime`/`clock_getres`, adapters) | `op-5xv.7` (M1) | as above |
| `struct sigevent` for 235 `ktimer_create` (adapter) | `op-5xv.7` (M1) | FreeBSD `sys/sys/signal.h:173`. No orbdata fact and no orbsdk constant. That the Sony layout equals FreeBSD is ASSUMED; it needs an experiment |
| `freebsd11_stat` (188, 189, 190, 493) | first live record of `COMPAT11` (S06: M3) | orbsdk `ORBIS_ABI_STAT_*` (console); FreeBSD `sys/sys/stat.h:122` |
| `freebsd11_dirent` (196, 272) | as above | FreeBSD `sys/sys/dirent.h:80`; orbsdk `ORBIS_ABI_DIRENT_*` is only the header shape, unmeasured on the kernel side |
| `freebsd11_statfs` (395–397) | as above | only FreeBSD `sys/sys/mount.h:116` |
| application info 0x48 B (sysctl `{CTL_KERN, KERN_PROC, 35, pid}`) | adapter 202 (S05) | only `read:` (S05); no orbdata fact |

## 2. Source of truth for each structure and how to refer to it

Kinds of sources, from the strongest:

1. **Measurement on the console in orbsdk** (`[KERNEL]` in `orbis_abi.h`): offsets and sizes read from
   a buffer that the kernel or libkernel wrote. Today this applies to `kevent`, `timespec` and `stat`.
2. **orbdata `structures.json`.** Today the fact has only the form of a lower bound: the range of
   accesses fits in `size`.
   - Accessor records of events give more: each reads exactly one field (MEASURED, all
     `evidence: observed`, `libkernel_sys` equal):
     - `sceKernelGetEventId` `mJ7aghmgvfc:arg0` (0/8);
     - `…Filter` `23CPPI1tyBY:arg0` (8/2);
     - `…Fflags` `Q0qr9AyqJSk:arg0` (0xc/4);
     - `…Error` `Uu-iDFC9aUc:arg0` (0xc/4);
     - `…Data` `kwGyyjohI50:arg0` (0x10/8);
     - `…UserData` `vz+pg2zdopI:arg0` (0x18/8).
   - The access at an offset is MEASURED. That it is the `data` field follows from the function name
     (`names`, written by a person), so it is READ.
   - `flags` (10/2) has no accessor.
3. **Own FreeBSD type** (`freebsd11_*`, `bintime`, `timespec`, `sigevent`): says what the kernel
   copies, not what Sony expects. An assert on it makes sure that raising the FreeBSD pin does not change the
   layout silently.
4. **`read:`** (S04, S05): reading of libkernel code in our own words, with an address. It needs confirmation
   by an experiment.

**How to refer to orbsdk without retyping (chapter 11):** I propose a new form of fact for a field
or size:

```toml
fact = "orbsdk@802706e403e1:abi/orbis_abi.h#ORBIS_ABI_KEVENT_FILTER"
```

- **Lock:** the orbsdk commit in `contracts/orbsdk.lock` (full 40 digits, like `orbdata.lock`).
- **Reading:** `check` reads the file through `GitReader` at this commit (never from the working copy).
  It finds the enum constant `NAME = <C constant>` outside comments (the reader `tools/contracts/source.py`
  from `op-5xv.2`) and compares it with the offset or size in `types.toml`. A missing constant or
  a different value is a named error.
- **Measurement only:** we accept only constants from the section marked `[KERNEL]`. The `dirent` constants
  stand in the `[KERNEL]` section, but the header itself says it is the header shape. Therefore for `dirent`
  the orbsdk constant is not a fact, only a reference in a comment.
- **To decide (D1):**
  - (a) this form of fact and the orbsdk lock;
  - (b) no lock, orbsdk constants only in comments (weaker: nothing checks drift);
  - (c) first move the orbsdk measurements into orbdata as a new kind of evidence on the OrbAtlas side.
    Correct in the long run, but it is an OrbAtlas decision and outside this task.
  - Chapter 11 today names orbabi as the source, not orbsdk, and chapter 03 says that "the first
    set comes from orbsdk assertions". Choice (a) requires a note in chapter 11 (yours).
- **Fact of a field from orbdata (D2):** `fact` on a field in the form
  `orbdata@…/structures.json#structures.libkernel:<NID>:arg<N>`.
  - `check` requires the record to have an access exactly at the field's offset with a width equal to the
    field's size. The rules of today's structure fact also apply: matching `from` and a range
    no larger than `size`.
  - This does not break the rule from chapter 11 ("a structure fact is a lower bound, not offsets"):
    the fact proves an access at an offset, and assigning it to the field rests on the accessor name.
  - The report counts such fields separately as "accessor access".
  - To decide: adopt this form or leave the accessors as a comment.

Proposed records (all values from the table in point 1):

| Structure | `size`/`align` | Fields with a fact |
|---|---|---|
| `sce_module_info_ex` | 0x1a8 / 8, as today | 5 fields from `read:`. After the experiment (point 3) the size from the console result; the fact stays `read:` + orbdata, with the description of the result in a note |
| `sce_module_segment` | 16 / 8 | `addr`, `size`, `prot` from `read:` (S04) |
| `sce_kevent` | 32 / 8 | all 6 fields: orbsdk for 6, orbdata accessor for 5 (without `flags`) |
| `freebsd11_kevent` | 32 | the same facts as `sce_kevent`: assert that FreeBSD at the pin has the same layout |
| `bintime` | 16 | `sec` 0/8, `frac` 8/8: orbdata `R74tt43xP6k:arg2` |
| `timespec` | 16 | `tv_sec` 0/8, `tv_nsec` 8/8: orbsdk (size), orbdata `27bAgiJmOh0:arg2` (accesses) |
| `freebsd11_stat` | entry when the first `COMPAT11` record becomes live | 12 fields from orbsdk `ORBIS_ABI_STAT_*` |
| `sigevent` | entry from `op-5xv.7` | only FreeBSD and `read:`; we add an orbdata fact only with the experiment |

`freebsd11_dirent` and `freebsd11_statfs` wait for live records in M3; we do not add them now.

## 3. What is generated and which tests run where

### Generated (`tools/contracts`)

- **`types.toml` gets a field `defined_by`:**
  - `personality` (default, as today): a person writes the C definition in `header`, and the generator writes
    `<header>_layout.h`, which the header includes at the end;
  - `freebsd`: a FreeBSD type. The assertions go to one generated file
    `kernel/sys/compat/orbis/orbis_freebsd_layout.h`, which `orbis_sysvec.c` includes. The file defines the
    needed `_WANT_FREEBSD11_KEVENT` before `sys/event.h` (READ: `freebsd11_kevent` is only under
    this macro; `freebsd11_stat` and `freebsd11_dirent` are also under `_KERNEL`).
- **The `fact` field on `[[struct.field]]`** is optional. A field without a fact inherits the structure's fact
  (today: `read:`).
- **The message of each assertion names the fact,** e.g.
  `"sce_kevent.filter: offset 0x8 (orbsdk@802706e403e1:abi/orbis_abi.h#ORBIS_ABI_KEVENT_FILTER)"`.
  A compile error says at once which measurement does not match.
- **`sce_kevent` moves from `sce_event.c` to `sce_event.h`** (`types.toml` requires the header).
  The manual assert `sce_event.c:73` disappears, because the generated one replaces it. The change in `sce_event.c`
  is mechanical.
- **New checks in `check`:**
  - orbsdk fact (point 2);
  - orbdata fact of a field;
  - the name and header of the FreeBSD type exist at the pin;
  - the file `orbis_freebsd_layout.h` is included by the personality code and is in the module's `SRCS`
    (the same reader as for `MODULE_DEPEND`).

### Tests

- **Compile-time assertions (kernel, `build` step in `tools/check.sh`).** They check that the C definitions
  have the layout from the contract. They do not check that the kernel copies as many bytes as needed.
- **Test in the guest (worth it, small cost):** two checks in existing images, with anchors of
  records 363 and 608, filled with a pattern like the console experiment, so that the texts can be compared:
  - `events.c`: wait for two events into a 160 B buffer filled with a pattern. The second event must be at
    offset 32, and the bytes from 64 untouched (the same measurement as orbsdk `s.kevent`);
  - `dynlib/main.c`: 608 into a 0x200 buffer filled with a pattern with `size` = 0x1a8 writes up to 0x1a8 and
    not further.
  - These checks catch a bug that the assertions cannot see: a wrong size in `copyout`.
- **Console experiment 608:** `tests/experiments/m1_info_ex_size.c` (sketch in this commit, expected result
  empty, not run).
  - First handle from 592; for `size` 0x1a8, 0x1b0, 0x1a0, 0x160, 0x130 and 0: buffer 0x200 with 0xA5,
    608(h, 1, buf).
  - It writes rc, carry, `size` after the call, up to which byte the call wrote, and whether 0x1a8–0x1af
    were left untouched.
  - It answers the question from `op-5xv.1`: whether the whole structure is 0x1a8 and whether the PS4 kernel rejects another
    `size` (our kernel gives `EINVAL`, `sce_dynlib_sys.c:349`).
  - Run with the owner through `ps4-abi-console-run`, later. The result goes to `.expected`, and the test in the guest
    compares itself with it.
- **ATF (`op-5xv.5`):** the tests in the guest will run there together with the rest.

## 4. Cost and risk

- **What breaks the build today:** only the assertions of `sce_module_info_ex` (5 fields, size, alignment) and the manual
  size assert of `sce_kevent`.
  - A wrong number in `types.toml` or a wrong C definition ends the kernel build with an error
    `_Static_assert` in `sce_dynlib.h`.
  - The message today gives the structure and the field, and after the change also the fact.
- **After the change:**
  - Every mismatch between the contract and the C definition (ours or FreeBSD at the pin) is a compile error of
    `orbis.ko` with the fact in the message.
  - A mismatch between the contract and the source (orbsdk, orbdata) is an error of the `contracts` step, before
    the build starts.
  - Raising the FreeBSD pin that changes `freebsd11_*`, `bintime` or `timespec` will stop the build.
- **What the assertions will not catch:**
  - The contract and the C definition can both be wrong in the same way, because both come from the same `read:`. Only the
    console (experiment) or a guest test compared with the console result catches this.
  - For `sce_module_info_ex` five field offsets rest only on `read:`.
- **Cost:**
  - generator: field `defined_by`, field fact and orbsdk fact (about 150 lines with tests);
  - `contracts/orbsdk.lock`;
  - moving `sce_kevent` into the header;
  - two checks in the guest;
  - zero cost at run time.
- **Risk:**
  - orbsdk renames a constant: `check` reports a named error when the orbsdk lock is raised, and not silently;
  - orbsdk is an SDK repository, not a data set: whether its measurements have the status of a fact is decided by
    D1.

## 5. Decisions to make

- **D1:** the orbsdk fact form with a lock (`orbsdk@<commit>:abi/orbis_abi.h#<CONSTANT>`,
  `contracts/orbsdk.lock`), only a comment, or ingest into orbdata first.
- **D2:** the fact of a field from an orbdata accessor record (an access at an offset of the field's width).
- **D3:** FreeBSD types in `types.toml` with `defined_by = "freebsd"` and one generated assertion file
  in `compat/orbis`; whether also `freebsd11_kevent` (cross-checked with `sce_kevent`).
- **D4:** two checks in the guest (363 and 608) with anchors now, or after the console result.
- **D5:** whether `sigevent` (235) waits for the experiment, or enters now as a FreeBSD type with only
  `read:`.

## 6. Decisions and implementation (`op-5xv.3`)

### Decisions

- **D1 (owner):** orbsdk is the second source of facts. The form
  `orbsdk@<commit>:abi/orbis_abi.h#<CONSTANT>`, commit in `contracts/orbsdk.lock`, reading through git
  at the lock (`$ORBSDK`, default `~/src/orbis-ports/orbsdk`). Only constants from the
  `[KERNEL]` section count; the `struct dirent` section is rejected. A missing checkout ends the `contracts` step
  with an error.
- **D2:** a fact of a field from an orbdata accessor record requires an access exactly at the field's offset with its width.
  The report counts such fields separately ("access-named").
- **D3:** `defined_by`, `orbis_freebsd_layout.h`, `fact` on a field, the fact in every assertion message,
  `sce_kevent` in `sce_event.h`, the cross record `freebsd11_kevent`.
- **D4:** both checks in the guest with anchors.
- **D5:** `sigevent` without a record; it comes with `op-5xv.7`.

### What was done

- **orbsdk lock:** `contracts/orbsdk.lock` = `aab618d819231da9a916c70bcc7f1a5c5400db9f` (orbsdk HEAD;
  `abi/orbis_abi.h` last changed in `802706e4`).
- **Reader:** `tools/contracts/source.py` `enum_constants` reads enums outside comments and assigns each one to a
  section from the header comment `/* ---- [TAG] title`. The section markers are
  parsed; the constant names are not hard-coded. Only the section titled
  `struct dirent` is rejected, with the reason in the code (`facts.ORBSDK_REFUSED`).
  - A constant outside `[KERNEL]` that is missing, given twice, or with a value that is not a single
    integer C constant is a named error.
- **Facts:**
  - the orbsdk fact on a structure equals `size`, on a field the offset;
  - the orbdata fact on a field passes the rules of the structure fact and has an access `offset`/`width` equal to
    the field;
  - a fact may not contain a quote or a backslash, because it goes into a C string.
- **Records of `types.toml`** (6 structures, 24 fields):
  - `sce_module_info_ex` with no change to the numbers;
  - new `sce_module_segment` (`read:`);
  - `sce_kevent` (personality) and `freebsd11_kevent` (FreeBSD, `_WANT_FREEBSD11_KEVENT`), both with
    six fields: orbsdk for all, orbdata accessor for five;
  - `bintime` and `timespec` (FreeBSD).
  - Report: fields with an orbsdk fact 12, access-named 14, without a measured offset (`read:` or no
    fact) 8.
- **Generated:**
  - `sce_dynlib_layout.h` (now with facts in the messages);
  - new `sce_event_layout.h`;
  - new `compat/orbis/orbis_freebsd_layout.h`.
  - `check` verifies that the FreeBSD header at the pin defines every structure, and that some file
    in the module's `SRCS` includes `orbis_freebsd_layout.h` as its first header
    (`orbis_sysvec.c`).
- **Kernel:** `struct sce_kevent` moved from `sce_event.c` to `sce_event.h`; the manual size assert
  removed (the generated one replaces it). `orbis_sysvec.c` includes
  `orbis_freebsd_layout.h` first.
- **Guest tests (with record anchors):**
  - 363: `events.c` "363 kevent: two events in a 160-byte buffer, the second at offset 32,
    nothing written from 64 on";
  - 608: `dynlib/main.c` "608 writes its 0x1a8-byte result and nothing from 0x1a8 on".
  - Both pass in TCG.
- **Fix in `run.py`:** the expression for the `ok` line did not accept the klog prefix
  `[<pid> dynlib_test] `, with which the `dynlib_test` lines (written by 601) reach the console.
  The anchor to `dynlib/main.c` could therefore never pass. MEASURED: the first full
  `check.sh` gave "56/57" with this anchor counted as failed, although the line
  `dynlib: ok   608 writes …` was on the console. After the fix it passes; it was not a kernel bug.
- **Experiment:** `tests/experiments/m1_info_ex_size.c` compiles with the payload rules of
  `tests/orbis/build.py` (`build_payload`, runtime `abi-core/runtime` from ps4-abi-console-run, which is where
  `ps4abi.h` comes from). MEASURED: ELF 10960 B; as a control `dynlib_list.c` the same
  (11336 B). The IDE does not see `ps4abi.h`, because this header is in ps4-abi-console-run, not in the
  repository. Not run; `.expected` empty.

### Checks (MEASURED)

- `unittest -W error`: 76 tests OK. This includes a clang compilation of both generated headers against the
  real definitions (`-D_KERNEL`, FreeBSD headers from the tree at the pin):
  - positive: both headers compile;
  - negative: a wrong number (`sce_kevent.filter`, size of `sce_module_info_ex`, size of
    `freebsd11_kevent`, offset of `timespec.tv_nsec`, size of `bintime.frac`) does not compile, and the
    message contains the fact.
- `contracts.py check`: ok (orbdata `f35563c2bf5f`, orbsdk `aab618d81923`).
- **Build:**
  - `kernel` and `kernel.full` have the same hash as before the change.
  - `orbis.ko` has a different hash, but all sections loaded apart from `.note.gnu.build-id` are byte for
    byte the same (`.text`, `.rodata`, `.data` and the rest).
  - Only `.note.gnu.build-id` and `.gnu_debuglink` differ, and in `orbis.ko.full` the
    `.debug_*` sections (different line numbers and new header files). The build-id is computed from the whole file
    together with the debug information, so this is an effect, not a code change.
- Full `tools/check.sh`: PASS in 298 s, `run.py` 57/57; anchors 363 and 608 passed
  ("2 named").


### Review, round 1: fixes

- **A fact tied to meaning, not only to value.** The reviewer measured four false matches; each is now a test and a
  named error:
  - `ORBIS_ABI_DATA_ST_DEV` (0) for any field at 0;
  - `TIMESPEC_SIZE` as the size of `sce_module_segment`;
  - the accessor `GetEventId` for `sce_module_segment.addr`;
  - a memset record for a 32 B field at a multiple of 0x20.
- **orbsdk rules:**
  - the path is only `abi/orbis_abi.h`;
  - a structure declares `orbsdk_prefix` (e.g. `ORBIS_ABI_KEVENT_`);
  - the size fact must be `<prefix>SIZE`, the field fact `<prefix><FIELD IN UPPERCASE>`.
  - The `orbsdk_name` exception on a field is supported, but today no field uses it: the names of all 12 fields with
    an orbsdk fact (`ident`, `filter`, `flags`, `fflags`, `data`, `udata` in
    `sce_kevent` and `freebsd11_kevent`) match the prefix. The exception will be needed only when
    the field name in C differs from the constant name (e.g. `st_mode` versus `ORBIS_ABI_STAT_MODE`
    in `freebsd11_stat`), and then the justification will go into this note.
- **orbdata accessor fact rules:**
  - a field declares an `accessor`, and the record's function must have this name in orbdata at the lock
    (`external/ps4libdoc/known-names.json`, read through git);
  - an access at the field's offset must not be a zeroing write (`zero: true`). A memset record may
    be only a lower bound on the structure size.
  - Accessors in `types.toml`:
    - `sceKernelGetEventId`, `…Filter`, `…Fflags`, `…Data`, `…UserData` (fields of `kevent`);
    - `sceKernelAddHRTimerEvent` (`bintime`);
    - `pthread_cond_timedwait` (`timespec`).
- **Section headers of orbsdk:** only a comment opened in column 0 in the code counts, outside
  preprocessor conditions. The exception is the include guard (`#ifndef X`/`#define X` …
  the last `#endif`), which covers the whole `orbis_abi.h`. Enums under `#if 0` and other
  conditions do not count. Tests: a header in prose, in a string, indented, an enum under `#if 0`
  and `#ifdef`, a file with a guard.
- **Prefix `ORBIS_ABI_DIRENT_`** is rejected regardless of the section title.
- **`orbis_freebsd_layout.h`:** it must be the first line of code in `orbis_sysvec.c` (which must be in
  `SRCS`), outside conditions.
  - Instead of `source.unconditional_lines`, which skips directive lines, I use `source.line_depths`
    (condition depth for each line) from the same module.
  - Rejected: an include under `#if 0`, code or a `#define` before it, an include only in another
    file.
- **`align = 8`** for `freebsd11_kevent`, `bintime` and `timespec`. MEASURED: a clang test on the
  FreeBSD headers at the pin passes with the assertion `_Alignof == 8`.
- **Test 608:** `last == 0x1a7`. This is the last byte of `ref_count` (u32 at 0x1a4), that is its upper
  byte. For every number smaller than 2^24, also 0, it has the value 0x00, and `copyout` always writes it.
  Since 0x00 ≠ 0xA5, the condition holds also when `ref_count` = 0.
- **`run.py`:** the klog prefix must carry the process name of the image. `r.image(…, klog="dynlib_test",
  tag="dynlib:")`; a line of another process does not count. Images without klog accept only
  `ok   <name>` from the start of the line.
- **Checks (MEASURED):**
  - `unittest -W error`: 81 tests OK, including the positive and negative clang tests of both headers;
  - `contracts.py check`: ok;
  - full `tools/check.sh`: PASS in 311 s, `run.py` 57/57, anchors 363 and 608 passed.
