# M1: contract generator `tools/contracts` (`op-5xv.1`) — design

Status: design accepted with the coordinator's corrections and implemented (section 9). Markers: **MEASURED** (measured),
**READ** (read in the source), **ASSUMED** (assumed).

The task follows from chapter 11. It is the first task of M1, and `op-5xv.2` (the table of 369 numbers from
S06) uses it.

## 1. Tool and language

- **Python 3, the standard library only** (`tomllib`, `json`, `subprocess`, `unittest`).
  - The repository already uses Python without dependencies for host tools (`tools/qemu/smoke.py`,
    `tests/orbis/run.py`, `tests/orbis/build.py`), so this is not a new moving part (ADR-010).
  - `tomllib` requires Python ≥ 3.11 (READ). The Mac has 3.14 (MEASURED); the Linux host in CI must
    have ≥ 3.11.
  - Lua 5.4 stays only for the upstream `sys/tools/syscalls/main.lua` (`tools/build/sysent.sh`).
    I do not write our own code in it.
  - I do not add the generator to OrbAtlas (chapter 11, ADR-010).
- **One file** `tools/contracts/contracts.py` with three commands:
  - `gen` writes the generated files;
  - `check` generates in memory, compares with the repository and checks the facts; non-zero exit code on
    any drift;
  - `report` prints the coverage report.
- **Tests:** `tools/contracts/test_contracts.py` (`unittest`).

## 2. Reading orbdata at a locked commit

- Repository of orbdata: `ORBDATA` (default `~/src/orbkit-dev/orbdata`). Commit:
  `contracts/orbdata.lock`.
- Each file is read through `git -C $ORBDATA cat-file --batch` with `<commit>:<path>`. Never from the
  working copy, so uncommitted changes in `names/` have no effect (`git show` gives the same; batch
  for speed).
- A missing commit in the repository is a named error.
- A fact carries the commit hash (`orbdata@<hash>:…`). The hash must be a prefix of the commit from the lock,
  otherwise it is an error.
- **Moving the lock is needed and belongs to this task.** The lock points to `e00305260c5f`,
  and from there to `f35563c` (today's HEAD of orbdata) the data layout changed (READ):
  - `e003052`: `orbatlas/1`, one file per library, `measured/libkernel.json` with
    `functions.<NID>.syscalls`;
  - `f35563c`: `orbatlas/2`, a directory per library: `measured/ps4/<lib>/{core,kernel,structures,
    values,…}.json`. `kernel.json` (kind `kernel`, ATL-88) has `stubs` (297 libkernel syscall stubs,
    296 numbers, with a NID only for exported ones), `stub_calls`, `calls`, `strings`.
    `kernel.json` is in 22 PS4 libraries (MEASURED: 22 files `measured/ps4/<lib>/kernel.json`;
    next to them are the directories `callers`, `hardware`, `images`).
  - The table of 369 S06 numbers, the input for `op-5xv.2`, was made from the ATL-88 summary at `f35563c`.
    Only there do stubs without an export have facts. MEASURED: 596 (`0x1d50`), 599 (`0x1d90`), 455, 586 and
    591 (`0x1cb0`) are in `kernel.stubs` at `f35563c`. Today's `read:` facts for 596 and 599
    therefore get an orbdata fact.
  - Conclusion: the lock moves to `f35563c2bf5f…` (the full hash is in the file), and the 20 records of
    `syscalls.toml` get new fact paths. `check` verifies each rewritten fact against the number,
    so the rewrite cannot silently change anything.
- Note: chapter 11 names the ATL-88 format `orbatlas-kernel/1`. In the data it is `schema =
  "orbatlas/2"`, `kind = "kernel"` (READ). The chapter will get a note about this at merge.

## 3. Formats in `contracts/` (state after review round 1)

### `contracts/orbdata.lock`

`orbdata = "<commit>"`, exactly 40 hexadecimal digits (otherwise a named error).

### `contracts/orbis/syscalls.toml` — fields from chapter 11 plus new ones

| Field | Type | Meaning |
|---|---|---|
| `nr`, `name`, `fact`, `class`, `status` | as in chapter 11 | `nr` 0–1023, unique |
| `test` | path | file under `tests/`, without `..`, must exist |
| `proto` | text, required for `adapter` and `sony`, forbidden for `freebsd` | one line `<type> <name>(<parameters>);`; the generator writes one parameter per line; OpenProspero convention, not a fact |
| `freebsd` | text, optional, not for `sony` | name of the FreeBSD entry at the pin, when different from `name` (number 1: `_exit`) |
| `audit` | text, optional | `AUE_*` for `sony` (default `AUE_NULL`); `adapter` takes the FreeBSD audit event under this number |
| `overrides_freebsd`, `override_reason` | bool, text | required when an `adapter`/`sony` record takes a number that FreeBSD at the pin has as a live `STD` entry |

Every other field and every wrong type is a named error.

- Class `freebsd`: a `NOPROTO` entry with the prototype and the audit event from `sys/kern/syscalls.master`
  of FreeBSD at the commit from `tools/pins`. Only a FreeBSD `STD` entry with at most
  `CAPENABLED` and `NORETURN` is accepted; `CAPENABLED` disappears, `NORETURN` stays. `COMPATn` (undecided,
  `op-5xv.2`), `OBSOL`, `UNIMPL`, `RESERVED`, `NOSTD`, `NODEF`, `NOTSTATIC`, `NOLIB`, `SYSMUX` and
  everything else is an error.
- Classes `adapter` and `sony`: a `STD` entry with `proto`. When FreeBSD at the pin has a live
  `STD` entry under this number, the record must have `overrides_freebsd = true` with a reason. Today this applies to 11 of 16
  records (section 10).
- **Call facts, only two forms** (`orbdata@<hash>:<path>#<selector>`):
  - stub: `measured/<platform>/<lib>/kernel.json#kernel.stubs.found[address=0x…]`; its `nr`
    must equal the `nr` of the record;
  - export: `measured/<platform>/<lib>/core.json#functions.<NID>`; its `syscalls` must be
    non-empty and contain exactly one number, equal to `nr` (ABI-5).
  - A selector on the very key being checked (e.g. `[nr=1]`) would be a tautology, so there are no other forms.
    The selected element must be a record (a dictionary). A selector matching zero or several
    elements is an error.
  - `read:<image>@<firmware>#<address>` stays allowed (chapter 11); the report counts it separately.

### `contracts/orbis/types.toml`

```toml
[[struct]]
name = "sce_module_info_ex"          # convention
header = "compat/sce/sce_dynlib.h"   # under kernel/sys; C definition written by hand
size = 0x1a8
align = 8
fact = ["orbdata@…:measured/ps4/libkernel/structures.json#structures.libkernel:<NID>:arg2",
        "read:libkernel.sprx@11.00#0x1eb0"]

[[struct.field]]
name = "handle"
offset = 0x108
size = 4
```

- The generator does not write structure definitions. For each header `header` it generates
  `<header>_layout.h` next to it (here `kernel/sys/compat/sce/sce_dynlib_layout.h`), included after the
  definition, with a `_Static_assert` of the size, the alignment, and the offset and size of each field.
- Fields: unique names, no overlap, within `size`; a wrong type is a named error.
- **Fact from `structures.json`:** the selector must have the form `structures.<lib>:<NID>:arg<N>`, and
  `<lib>` must match the directory of the path. The record must have `from` with the same NID and
  argument, `access_extent.bytes`, and a non-empty list `accesses`. The range must fit in `size`
  and every access in the structure. This is a lower bound on the size; it says nothing about field offsets.

## 4. What is generated, where, and whether committed

| Output | From what | Where | In the repository |
|---|---|---|---|
| `syscalls.master` | `syscalls.toml` + FreeBSD `syscalls.master` at the pin | `kernel/sys/compat/orbis/` | yes; header "GENERATED by tools/contracts, do not edit" |
| `orbis_*.c/h` | `syscalls.master` through the upstream `main.lua` (`tools/build/sysent.sh`, unchanged) | as today | yes, as in FreeBSD |
| `<header>_layout.h` | `types.toml` | next to the header with the definition | yes |
| coverage report | `syscalls.toml` + `kernel.json` of 22 libraries | stdout | no |

- `syscalls.master` is generated in full. Each entry has a comment `; <class> <fact>`, each number
  without a record is `UNIMPL` within the range (0–1023).
- Generated files are committed, because the kernel build does not depend on orbdata or on Python.

## 5. Drift detection (`tools/contracts check`)

Each point is a named error. `check` is the `contracts` step in `tools/check.sh` before the build.

1. **Sources:** the orbdata checkout exists, the lock has 40 digits and its commit is in the repository;
   the FreeBSD tree is at the pin from `tools/pins` (`pin_check`, `OP_PIN_OVERRIDE=1` gives a
   warning); `git cat-file` rejects paths with a newline or NUL, a response other than a blob
   is read to the end and only then reported as an error, and the death of the git process is a named error.
2. **Fact ↔ orbdata:** the commit prefix of the fact matches the lock; the fact has one of the allowed forms;
   the path and selector give a record; the number (stub) or the only number of `syscalls` (export)
   equals `nr`; for types, the rules of section 3 apply.
3. **Contract ↔ contract:** fields and types, unique numbers, classes and statuses, `proto`, the FreeBSD name,
   `overrides_freebsd` with a reason, the test path under `tests/`; structure fields.
4. **Contract ↔ `syscalls.master` and `<header>_layout.h`:** the generated text equals the file
   in the repository byte for byte.
5. **`syscalls.master` ↔ `orbis_*.c/h`:** `tools/build/sysent.sh` (the same Lua 5.4) into a
   temporary directory; each file compared byte for byte, and the set of files marked "automatically
   @generated" in the personality directory must equal the set that `sysent.sh` writes. No Lua
   is an error of the step.
6. **orbdata ↔ contract (coverage, not an error):** a number reached in orbdata without a record is
   "missing" in the report.

## 6. Coverage report

One row per number that orbdata knows (stubs and `stub_calls` of 22 libraries) or the contract:

- `nr`, name;
- which libraries and how many exports reach it (from `kernel.json`);
- class, status, test;
- kind of fact (`orbdata` / `read:`).

At the end, totals: numbers in orbdata, with a record, by class and status; `read:` facts; tests without a file.
Markdown format on stdout. JSON only when there is a consumer (ADR-010).

## 7. Tests

- **`unittest` on a small orbdata repository in a temporary directory.** Commit through `git
  commit-tree --no-gpg-sign`, because the global signing hook rejects the test identity; the real repo
  is not touched. Cases:
  - a stub and export fact with the correct number passes;
  - a wrong number, a wrong commit prefix, a missing path, a missing selector and an export with two numbers give
    an error;
  - a change in the orbdata working copy (a file other than in the commit) does not change the result.
- **Generator:**
  - a golden test of `syscalls.master` from a small contract and a small FreeBSD file;
  - a `COMPAT11` entry;
  - `UNIMPL` ranges at the edges (0, 1023, adjacent numbers);
  - `check` detects a manual change in `syscalls.master`.
- **Types:**
  - `<header>_layout.h` compiles with the definitions (`cc -target x86_64-unknown-freebsd
    -ffreestanding -fsyntax-only`);
  - a changed offset in the contract gives a compile error;
  - an access from `structures.json` outside the field gives a `check` error.
- **On real data:**
  - `tools/contracts check` with the new lock: all 20 records pass;
  - `gen` gives a `syscalls.master` equivalent to today's: the same numbers, types and prototypes, different
    only in the header and comments;
  - `sysent.sh` gives the same `orbis_sysent.c` etc.;
  - the full `tools/check.sh` passes.

## 8. Out of scope and open points

- PS5 (Prospero): the same construction, `contracts/prospero/`, when M4 comes. The generator takes the
  personality directory as an argument, without separate code.
- ioctl and sysctl as records: later, when there is a consumer.
- **Open for `op-5xv.2`:** how exactly to write a `COMPATn` entry as `NOPROTO` in the personality table
  (`syscalls.conf`, `compat_set`). To be settled by a test when the first such number enters the contract.

## 9. Implementation (MEASURED, unless marked otherwise)

Files: `tools/contracts/contracts.py` (575 lines), `tools/contracts/test_contracts.py` (23 tests),
`contracts/orbdata.lock`, `contracts/orbis/syscalls.toml`, `contracts/orbis/types.toml` (new),
generated `kernel/sys/compat/orbis/syscalls.master` and `kernel/sys/compat/sce/sce_dynlib_layout.h`,
step `contracts` in `tools/check.sh`.

### Lock and facts

Lock: `e00305260c5f…` → `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`. There are 21 records, not
20: 19 with an orbdata fact and 2 with a `read:` fact. All new facts are ATL-88 stubs, that is
`orbdata@f35563c2bf5f:measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=…]`, and
`check` verifies that the stub at this address has the record's number:

| nr | old fact | new fact |
|---|---|---|
| 1 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.6Z83sYWFlA8 (`_exit`) | `…kernel.json#kernel.stubs.found[address=0x28b0]` |
| 4 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.FxVZqBAA7ks (`_write`) | `…kernel.json#kernel.stubs.found[address=0x2910]` |
| 6 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.bY-PO6JhzhQ (`close` @0xd950) | `…kernel.json#kernel.stubs.found[address=0x26b0]` |
| 73 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.UqDGjXA5yUM | `…kernel.json#kernel.stubs.found[address=0x9f0]` |
| 74 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.YQOfxL4QfeU | `…kernel.json#kernel.stubs.found[address=0xa10]` |
| 165 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.b7uXQmnfB2s | `…kernel.json#kernel.stubs.found[address=0xf70]` |
| 202 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.k+AXqu2-eBc (`getpagesize`) | `…kernel.json#kernel.stubs.found[address=0x1010]` |
| 362 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.nh2IFMgKTv8 | `…kernel.json#kernel.stubs.found[address=0x1390]` |
| 363 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.RW-GEfpnsqg | `…kernel.json#kernel.stubs.found[address=0x13b0]` |
| 477 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.BPE9s9vQQXo (`mmap` @0x125a0) | `…kernel.json#kernel.stubs.found[address=0x2990]` |
| 591 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.LwG8g3niqwA (`sceKernelDlsym`) | `…kernel.json#kernel.stubs.found[address=0x1cb0]` |
| 592 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.u+mlUkWpU3Y (`sceKernelGetModuleListInternal`; `syscalls` empty!) | `…kernel.json#kernel.stubs.found[address=0x1cd0]` |
| 594 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.nZHk+lpqwVQ | `…kernel.json#kernel.stubs.found[address=0x1d10]` |
| 595 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.GQli4UAXTfQ | `…kernel.json#kernel.stubs.found[address=0x1d30]` |
| 596 | `read:libkernel.sprx@11.00#0x1d50` | `…kernel.json#kernel.stubs.found[address=0x1d50]` |
| 598 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.959qrazPIrg (`sceKernelGetProcParam`) | `…kernel.json#kernel.stubs.found[address=0x1d70]` |
| 599 | `read:libkernel.sprx@11.00#0x1d90` | `…kernel.json#kernel.stubs.found[address=0x1d90]` |
| 601 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.LYbbZxXNAns | `…kernel.json#kernel.stubs.found[address=0x1dd0]` |
| 608 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.HZO7xOos4xc (`sceKernelGetModuleInfoInternal`; `syscalls` empty!) | `…kernel.json#kernel.stubs.found[address=0x1eb0]` |
| 649 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.6eh9QGpaRWw | `…kernel.json#kernel.stubs.found[address=0x2310]` |
| 659 | `orbdata@e00305260c5f:measured/libkernel.json#`functions.P0jjY6bxakI | `…kernel.json#kernel.stubs.found[address=0x2410]` |

- One form of fact for all: a stub is direct proof that the number comes out of libkernel
  at this address; the export that leads to it stays in the comment of the record.
- **Found while rewriting:** the old facts for 592 and 608 pointed to exports whose
  `syscalls` in orbdata is empty (`e003052` and `f35563c`). By the ABI-5 rule ("an export
  performs exactly this one number") these facts proved nothing; now they are the stubs `0x1cd0` and
  `0x1eb0`.
- **596 and 599:** `read:` facts replaced by the stubs `0x1d50` and `0x1d90` from orbdata. Report: 0 `read:`
  facts in `syscalls.toml`.

### `syscalls.master` generated in full

- `proto` moved from today's `syscalls.master` to the 16 `adapter`/`sony` records; 5
  `freebsd` records take the prototype and the audit event from `sys/kern/syscalls.master` of FreeBSD at
  `03d26200a599` (`tools/pins`). Number 1 has `freebsd = "_exit"` (the name of the FreeBSD entry).
- Flags of the `freebsd` entry: `NOPROTO` instead of `STD`, `CAPENABLED` removed (as so far: Sony does not get
  capability mode), the rest kept (`NORETURN` for 1). `adapter` gets the FreeBSD audit event under this number,
  `sony` `AUE_NULL` (or the `audit` field).
- **Proof of equivalence before switching:** `normalized()` (entries without comments, blank
  lines and indentation: number, audit event, flags, prototype lines, function name) for
  today's `syscalls.master` and the generated one: 1024 entries in both, **equal**. They differ only in the
  header and the comments `; <class> <fact>`. `tools/build/sysent.sh` on the generated file gives
  byte for byte the same `orbis_proto.h`, `orbis_syscall.h`, `orbis_syscalls.c`, `orbis_sysent.c` and
  `orbis_systrace_args.c` (no change in git).
- A `COMPATn` entry (also `OBSOL`, `UNIMPL`) for class `freebsd` is an error "COMPATn entries are not
  decided yet (op-5xv.2)" (test `test_compat_is_refused`).

### Types

- `contracts/orbis/types.toml`: `sce_module_info_ex` (size 0x1a8, alignment 8, five fields from the
  earlier manual assertions). Facts: `structures.json#structures.libkernel:f7KBOafysXo:arg2`
  (`sceKernelGetModuleInfoFromAddr`, argument 2, write range 424 = 0x1a8 bytes) and the reading of the
  converter 608 (`read:`).
- **Change from the design:** instead of one `orbis_types_assert.h`, `<header>_layout.h` is generated next to the header
  with the definition (here `compat/sce/sce_dynlib_layout.h`), included at the end of the definition, because the assertion must
  follow the structure definition. An `#include` replaced the manual assertions in `sce_dynlib.h`. The
  `orbis_sysctl_args` assertion in `sce_vm.c` stays: it is equality of two types, not a layout from a fact.
- **Change of the rule for the fact from `structures.json`:** the design required that every access lie in
  one declared field. Record `f7KBOafysXo:arg2` consists only of zeroing writes (13 × 32 bytes from
  0 and 8 bytes under 0x1a0, all `zero: true`): clearing a buffer, not writing fields. Such data
  does not support a per-field rule, so there is none (review round 1 corrected my first
  explanation "the compiler merges the writes": it is the tail of a `memset`). The rule checks only the size
  from below; section 10.

### Reading orbdata and tests without commits

- `GitReader` (`git cat-file --batch` with `<lock>:<path>`, `list_dir` through `git ls-tree`) and
  `DictReader` (an in-memory dictionary) have the same interface `read(path) -> bytes`. Unit tests
  use `DictReader`; I do not build any test commit.
- Git path: an integration test on the real orbdata at the lock commit (comparison with `git
  show`), plus named errors: missing directory, missing commit. Skipped when `$ORBDATA` is absent; in
  `check.sh` a missing orbdata is an error of the step.
- **The working copy does not matter:** the test replaces `open` and `os.open` so that every opening of a
  path under `$ORBDATA` aborts the test, and reads `names/libkernel.yaml`, which in the orbdata
  working copy has uncommitted changes. The reader gives the content from the commit (equal to
  `git show`), different from the file on disk. Nothing is written to orbdata (the test only reads the file
  from disk for comparison).

### Step `contracts` in `tools/check.sh` (fails closed)

- No `$ORBDATA`: "source: no orbdata checkout at …", exit code 1. No lock commit: "orbdata
  commit … is not in …". Python < 3.11: a named error (the system `/usr/bin/python3` is 3.9.6),
  `check.sh` calls `python3` from `PATH`.
- Lua: `tools/build/sysent.sh` (the same Lua 5.4 used for generating the tables), run in a
  temporary directory; `LUA=/nonexistent/lua` gives "sysent: … failed", exit code 1. No skipping.
- A manual change of `syscalls.master` (`orbis_munmap` → `orbis_munmapx`): "generated: … differs from
  the contracts", exit code 1.

### Report (state at `f35563c`)

Numbers reached in orbdata (stubs and calls through stubs in 22 libraries): 385; with a contract
21; without a contract ("missing") 364; contracts for numbers that orbdata does not reach: 0; `read:`
facts: 0. Classes: freebsd implemented 5, adapter implemented 2, adapter partial 3, sony
implemented 1, sony partial 10.

### Gates (MEASURED, Mac M5 Pro)

- `python3 tools/contracts/test_contracts.py`: 23 tests OK (`-W error::ResourceWarning`).
- Compilation of the assertions `clang -target x86_64-unknown-freebsd14 -ffreestanding -fsyntax-only`:
  the good case passes; a wrong offset and a wrong size give an error with the name of the assertion.
- `tools/contracts/contracts.py check` on real data: ok (21 syscalls, 1 structure).
- Build (`tools/check.sh all`, build step) with `sce_dynlib_layout.h` in the modules: PASS.
- Full `tools/check.sh all`: pins 1 s, contracts 0 s, build 61 s, mkimage 69 s, smoke 19 s,
  orbis 151 s (56 PASS); total 301 s, PASS.

## 10. Coordinator review, round 1

### Size of `sce_module_info_ex` (0x1a8) — what the orbdata data say at `f35563c`

- **MEASURED (`structures.json`):**
  - `libkernel:f7KBOafysXo:arg2` (`sceKernelGetModuleInfoFromAddr`, argument 2): 14 accesses,
    all zeroing writes (`zero: true`): 13 × 32 bytes from 0 and 8 bytes under 0x1a0;
    `write_extent` = `access_extent` = 424 = 0x1a8. The function clears exactly 0x1a8 bytes.
  - The same record: `caller_writes` from 3 call sites are 8 bytes under 424 (0x1a8), that is just after
    this range, `import_value: true`, values `0048013900000000`, `0098003900000000`,
    `00f8073900000000`.
  - `libkernel:RpQJJVKTiFM:arg2` (`sceKernelGetModuleInfoForUnwind`): range 304 = 0x130;
    the callers write 0x130 at offset 0 (the `size` field, which the caller sets) and 8 bytes under 0x140
    with the **same** import values (`0048013900000000`, `0098003900000000`).
  - `libkernel:kUpgrXIrz7Q:arg1`: the callers write 0x160 at offset 0 (also the `size` field).
- **The orbdata method on `caller_writes`** (READ, `methods.ba5103e33bc9`): "A neighbouring local of
  the caller's is indistinguishable from a field, so a write here may belong to another object …
  Never a size".
- **Conclusion:** the same 8-byte write of an import value stands just after two different structures (after
  0x1a8 and 0x10 bytes after 0x130) in the same callers, so it belongs to the caller's frame, not to a
  structure field (MEASURED: equal values and offsets). That it is a stack protector canary (the value from the
  import `__stack_chk_guard`) is ASSUMED.
- The size 0x1a8 rests on the range of zeroing writes (a lower bound, MEASURED) and on the
  S04 reading (READ: the caller sets `size` = 0x1a8, the converter reads 0x1a8). That the whole structure
  is exactly 0x1a8 is ASSUMED.
- **What orbdata does not settle:** the result converter of 608 (`sceKernelGetModuleInfoInternal`,
  `HZO7xOos4xc`) has no record in `structures.json`, and the PS4 kernel (copy-out of 608) is not
  measured in orbdata (`measured/ps4/images` are userspace libraries). The `modlist` experiment in
  `hardware/` concerns 592/659, not 608. I do not change the size 0x1a8.
- **Question for the console**, recorded in `op-5xv.3` (kernel structure layout tests): a 0x1b0 buffer with a
  pattern, `size` = 0x1a8, a call to 608 through the stub; which bytes the kernel changes (whether 0x1a8–0x1af
  stay untouched) and whether `size` = 0x1b0 changes the result.
- The five field offsets and the alignment rest only on the `read:` fact (S04); the size only on the range
  of zeroing writes. `types.toml` says the same. I do not restore the per-field rule:
  zeroing writes say nothing about fields.

### Code changes (MEASURED by tests)

- Structure fact: only a `structures.json` record with the selector `structures.<lib>:<NID>:arg<N>`, the same
  library as the directory of the path, `from` matching the NID and argument, required
  `access_extent.bytes` and non-empty `accesses`; otherwise a named error (previously default values
  let through a stub and `#kernel`, and the list gave `AttributeError`).
- `git cat-file`: a path with `\n`, `\r` or NUL is an error; a response with another object (a tree) is
  read to the end before the error; the death of the git process is "died", not `BrokenPipeError`. The reproduction
  `nl.py` is the test `test_path_framing` (after the refusal the next read gives the right file).
- Call facts: only a stub by address or an export by NID; the selected element must be a record;
  a scalar target is "not a record".
- FreeBSD flags: a list of allowed ones (`STD`, `CAPENABLED`, `NORETURN`); the test rejects `SYSMUX`,
  `OBSOL`, `UNIMPL`, `RESERVED`, `NOSTD` and `COMPAT11`.
- **`overrides_freebsd`:** an `adapter`/`sony` record on a number that FreeBSD at the pin has as a live
  `STD` entry requires `overrides_freebsd = true` and `override_reason`. Of the 16 records this applies to 11;
  I added the flag with the reason explicitly to each:

  | nr | class | FreeBSD entry (stable/15) | reason in the contract |
  |---|---|---|---|
  | 73 | adapter | `munmap` | 16 KiB pages (S07) |
  | 74 | adapter | `mprotect` | 16 KiB pages (S07) |
  | 202 | adapter | `__sysctl` | Sony names and `hw.pagesize` (S05, S07) |
  | 477 | adapter | `mmap` | 16 KiB pages and Sony flags (S02, S07) |
  | 591 | sony | `setcred` | Sony range from 532 (chapter 03) |
  | 592 | sony | `exterrctl` | as above |
  | 594 | sony | `inotify_rm_watch` | as above |
  | 595 | sony | `getgroups` | as above |
  | 596 | sony | `setgroups` | as above |
  | 598 | sony | `jail_remove_jd` | as above |
  | 601 | sony | `pdwait` | as above |

  Not applicable: 363 (FreeBSD `COMPAT11`), 599 (`UNIMPL`), 608, 649, 659 (no entry).
- Lock: exactly 40 hexadecimal digits (lowercase).
- `check` itself runs the FreeBSD `pin_check` from `tools/pins` (the tree with `main.lua`) and compares the set of
  files "automatically @generated" in the personality directory with the set that `sysent.sh` writes
  (test: an extra `orbis_old.c` with this marker is an error).
- Contract fields: an unknown field and a wrong type are named errors; structure fields without duplicates and without
  overlap; `test` under `tests/`, without `..`.
- Fact comments in `syscalls.toml`: each starts with the address of the stub; the export (with NID and
  address) is named as the one that leads to the stub (6, 202, 477, 591, 592, 598, 608).
- `contracts.py`: 722 lines; tests: 38.

## 11. Coordinator review, round 2 (validation; MEASURED by tests and the reviewer's `ty.py`)

- **Keys and numbers:** `[[struct]]` accepts only `name`, `header`, `size`, `align`, `fact`,
  `field`; a field only `name`, `offset`, `size` (the optional field fact from the design was dropped, because nothing
  checked it). A typo (`algin`, `ofset`) is a named error. `size`, `align` and the field size are integers > 0,
  `offset` ≥ 0; `true`/`false` are rejected.
- **Names:** the structure name, field, call (`name`) and `freebsd` are non-empty C identifiers;
  `audit` matches `AUE_[A-Z0-9_]+`.
- **`proto`:** one line (in the contract 16 prototypes rewritten to one line; the generator
  writes one parameter per line as FreeBSD does, `(void)` on one line; the generated `syscalls.master` byte
  for byte unchanged). Allowed characters: letters, digits, `_`, space, `*`, `,`, `(`, `)`, `[`, `]` and
  one `;` at the end; the whole is parsed as `<type> <name>(<parameters>);` with balanced brackets
  and non-empty parameters. A new line, a tab, a brace or a second statement will not pass, so
  `proto` cannot add an entry to the table.
- **`header`:** a relative `.h` path (letters, digits, `_`, `/`, `.`, `-`), without `..`, not
  absolute; the generator writes under `kernel/sys`.
- **Facts:** no `\n`, `\r` or NUL; character classes without whitespace and without `@`/`#` inside;
  matching of the whole text (`fullmatch`, not `$`, which lets a final newline through). A fact
  is the only contract text copied into a comment of `syscalls.master`, so the comment is always
  one line.
- **Override:** `overrides_freebsd = true` and a non-empty, one-line `override_reason` only
  together; an override on a number without a live FreeBSD `STD` entry at the pin (e.g. `COMPAT11` 363 or
  no entry like 599) is an error.
- `ty.py`: each of the 11 cases is rejected with a named error.
- Split: `contracts.py` exceeded 800 lines, so the readers and facts are in
  `tools/contracts/facts.py` (234 lines); `contracts.py` (≈ 605 lines) imports and re-exports them,
  the command and the path unchanged. Tests: 44.
