# 11 — Contracts and data sources

## Purpose

Every contract we implement (syscall, ioctl, structure, behaviour) has one record in
`contracts/`. The record points to a fact in orbdata and says what state the implementation is in.
OrbAtlas measures and stores the facts; OpenProspero does not copy them, it only refers to them.

## Decisions

- **OrbAtlas provides facts, OpenProspero makes choices** (ps4-abi decision-17, ADR-009).
- **Sources of facts that already exist:**

  | Source | Format | What it provides |
  |---|---|---|
  | `orbdata/measured/<platform>/<library>/{core,structures,…}.json` | `orbatlas/2` | Arities, widths, layouts (`structures`), syscalls reached through exports (`core`) |
  | `orbdata/names/*.yaml` | `orbatlas-names/1` | Names and types, with a reference to the source of each field |
  | `orbabi/include/orbis` | C with `_Static_assert` | Library headers |
  | `orbabi/include/orbis/availability.json` | JSON | NID availability per firmware |
  | `orbsdk/abi/orbis_abi.h`, only the `[KERNEL]` sections (owner decision 2026-10-19) | C, `enum` constants | Kernel structure layouts measured on the console with the pattern in the buffer (kevent, timespec, stat); commit in `contracts/orbsdk.lock` |
  | `orbdata/measured/<platform>/<library>/kernel.json` (ATL-88) | `orbatlas/2`, `kind=kernel` | Syscall stubs (also unexported ones), ioctl, device paths, sysctl per platform |

- **Contract record** (`contracts/orbis/<area>.toml`):

  ```toml
  [[syscall]]
  nr = 591
  name = "dynlib_dlsym"            # convention, not a fact
  fact = "orbdata@<commit>:measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1cb0]"
  class = "sony"                   # freebsd | adapter | sony
  status = "implemented"           # missing | partial | implemented
  test = "tests/abi/dynlib_dlsym"
  ```

  The fact for a syscall is a stub from `kernel.json` selected by address, or an export from `core.json`
  selected by NID (the export must reach exactly that one number). Since ATL-88, unexported stubs
  (e.g. 596, 599) also have facts in orbdata. The form `read:<image>@<firmware>#<address>` stays for
  what orbdata does not measure (today: field offsets of `sce_module_info_ex`); such a fact requires a
  description in `docs/research/` and confirmation by an experiment on the console, and the coverage
  report counts it separately. Only descriptions of behaviour and structure layouts, in our own words,
  with the address as a reference, go into the repository, never bytes or code from Sony (ADR-005).
  The first records are in `contracts/orbis/syscalls.toml`, and the orbdata commit is in
  `contracts/orbdata.lock` (F3).

  `observed` and `verified` are not fields: they follow from the kind of evidence in orbdata
  (measured, hardware, names). `status` is the only field that OpenProspero maintains.
- **Only what follows from facts and contracts is generated:** the whole `syscalls.master` of the
  personality (`freebsd` entries take the prototype and the audit event from FreeBSD at the commit
  from `tools/pins`; `adapter` and `sony` have a `proto` prototype in the contract; an entry on a live
  FreeBSD number requires `overrides_freebsd` with a reason; the rest is `UNIMPL`), `<header>_layout.h`
  headers with size, alignment and offset assertions (`contracts/orbis/types.toml`; C definitions are
  written by a human) and the coverage report. Implementations are written by a human.
  `tools/contracts/contracts.py check` (step `contracts` in `tools/check.sh`) rejects every drift: a
  fact inconsistent with orbdata at the lock, a manual change to a generated file, a `sysent.sh`
  result different from the repository. orbdata is read only through git at the commit from the lock,
  never from the working copy (`docs/research/m1-contracts.md`).
- **Facts about structure layouts (op-5xv.3, `docs/research/m1-struct-layouts.md`):**
  `contracts/orbis/types.toml` generates assertions of size, alignment and offsets for personality
  types and for FreeBSD types that the personality copies into the Sony process
  (`orbis_freebsd_layout.h`); each assertion names its fact. A fact is tied to its meaning, not only
  to its value: an orbsdk constant must have the structure prefix and the field name, an access record
  from orbdata must belong to the declared function (name from orbdata at the lock) and have an access
  exactly at the field's offset and of its width, and a zeroing record (memset) proves only the lower
  bound of the size. orbsdk is read, like orbdata, only through git at the commit from the lock; the
  orbsdk dirent section is not a measurement and is rejected. A wrong size of a copy into a process,
  which the assertions do not see, is caught by checks in the guest (363, 608).
- **A fact about a structure from `structures.json` is a lower bound:** it proves the extent of
  accesses (at least this size), not field offsets. Writes by the caller past the end of the buffer
  are not a field (orbdata method: "never a size").
- **One generator on the OpenProspero side**, `tools/contracts`, which reads orbdata at a given commit
  and the files in `contracts/`. We do not add a `sys/compat` generator to OrbAtlas until a second
  consumer needs it.
- **Traces from OpenProspero to OrbAtlas** require a decision on the OrbAtlas side about a new kind of
  evidence; today it accepts only the console klog (`ingest-klog`).

## Interfaces

- Input: orbdata at the commit stored in `contracts/orbdata.lock`.
- Output: `sys/compat/*/syscalls.master` (generated entirely), `*_layout.h`, coverage report (not committed).

## What we do not do

- We do not rewrite definitions from orbdata by hand.
- We do not keep implementation status in OrbAtlas.
- We do not publish our own "ABI schema" next to orbdata.

## Unknowns

- Exact size of `sce_module_info_ex` (0x1a8 ASSUMED, lower bound MEASURED): experiment on the console in `op-5xv.3`.
- Form of the `COMPATn` entry in the personality table: `op-5xv.2` (the generator refuses it today).

## Sources

- orbatlas `docs/architecture.md`, `.research/kernel-interfaces-plan.md`, decision-20.
- ps4-abi `docs/names-schema.md`, `docs/measured-schema.md`, decision-17.

## Amendments

- **2026-11-03, userspace library replacements have contracts (ADR-017,
  `docs/research/t6-vm-trophy-library.md`).** An export contract selects its module, library and
  named symbol from orbdata at the contract lock; its NID stays derived from that source and is
  never stored twice. It records implementation status, behaviour evidence (a READ reference into
  the research note) and its test, in the same model as the other contracts. Structure assertions
  may target a userspace runtime header instead of a kernel header. The existing checker validates
  these records (the names exist in orbdata, the built module exports exactly the recorded set);
  there is no separate generator or database. Static userspace readings stay READ evidence and do
  not count as console measurements.
