# T2 — measured named-object limits

2026-10-23; PS4 11.00; target T2; branch `t2/namedobj-limit`.
**MEASURED-RETAIL** identifies the supervisor's value-free retail report
(raw capture not inspected by this worker). **MEASURED-OP** identifies the
supplied OpenProspero trace or explicitly identified local tests. **READ**
means our source or cited original userspace analysis. **INFERRED** connects
observations; **ASSUMED** is implementation policy; **OPEN** is undetermined.
No retail kernel was inspected and this worker never contacts the console.

## Retail measurement and applied contract

The supervisor ran `tests/experiments/t2_namedobj_limit.c` in the payload's
own retail process. The name scan tested byte lengths excluding NUL, each
with an explicit terminator and immediate deletion of successful creates.
The capacity phases used calibrated six-byte names, distinct content
addresses owned by the payload, and complete cleanup between phases.

**MEASURED-RETAIL:**

| Observation | Reported result |
|---|---|
| Longest accepted name | **31 bytes excluding NUL** |
| First rejected length | **32 bytes excluding NUL**, errno **63 (`ENAMETOOLONG`)** |
| Phase 0: type `0x101` mutex | **4,031 new live registrations**, then errno **35 (`EAGAIN`)**, last successful ID **4095 / 0x0fff** |
| Phase 1: type `0x102` condition | **4,031 new live registrations**, then errno **35**, last successful ID **12287 / 0x2fff** |
| Phase 2: alternating mutex/condition | **4,031 new live registrations**, then errno **35**, last successful ID **20479 / 0x4fff** |
| Cleanup | Complete after every phase |

The supervisor reports approximately **65 pre-existing host-process
registrations**, establishing the **4,096-slot per-process table** used for
this measured contract (4,031 probe entries plus 65 baseline entries).
The directly measured probe count is 4,031; it is not itself the entire
process's capacity. This is a payload-host measurement, not a ShellCore run.

**Applied contract** (EAGAIN and the 31-byte name limit MEASURED; the exact 4,096 cap INFERRED from 4,031 measured new registrations plus the payload host's existing objects, whose count was not measured): `SCE_NAMEDOBJ_MAX = 4096`; a full table returns
`EAGAIN` (target errno 35), replacing the provisional `EMFILE` policy.
`SCE_NAMEDOBJ_NAME_MAX = 32` includes the terminating NUL: a 31-byte string
plus NUL fits, while a 32-byte string plus NUL does not. `copyinstr` into
that 32-byte buffer implements the observed `ENAMETOOLONG` boundary without
an off-by-one change. Empty-name behavior and name-error precedence at a
full table remain **ASSUMED**, not established by this scan.

## ID progression: observed, exact allocator OPEN

**MEASURED-RETAIL:** after complete deletion of each probe-owned set, the
next phase does not immediately reuse the previous numerical IDs. The
phase endpoints are `0x0fff`, `0x2fff`, `0x4fff`, separated by **0x2000**
(8,192 = 2 × 4,096). **INFERRED:** this is consistent with a 4,096-slot
table and a generation or monotonic component in the returned ID.

**OPEN:** these endpoints alone do not determine the slot bits, generation
bits, initial generation, per-slot versus global progression, wrap policy,
zero-ID validity, or how the scan and unrelated process activity affect
allocation. Do not invent an ID formula from the endpoint arithmetic.
**No allocator change is made.** Our sorted table still allocates the
lowest free positive ID, reuses freed IDs immediately, and reserves zero;
this is explicitly **ASSUMED** and differs from the measured immediate
reuse observation. Stale same-type IDs can refer to a replacement object
under our policy; retail stale-handle behavior needs its own measurement.

**READ**, [M3 research](m3-namedobj.md): libkernel 11.00 packs mutex IDs with
`id | 0x1010000` and extracts the low 16 ID bits on delete. The retained
`SCE_NAMEDOBJ_ID_MAX = 0xffff` is an ID representation bound, distinct from
the measured live capacity. Our allocation cannot exceed 4,096 with the
current live cap and remains within that representation.

## r44 and superseded assumptions

**MEASURED-OP**, [r44 E2/E3](t2-diag-r44.md): ShellCore has 1,053 successful
creates minus 29 deletes = **1,024 live registrations**, followed by 13
`EMFILE` failures under the original assumed cap. BGFT proceeds after a
failed mutex initializer and locks an untouched handle, then aborts. The
caller chain is a register-matched static reconstruction, not a complete
captured backtrace. The diagnosis is exhaustion of our old table, not
measured retail exhaustion or a named-object leak.

The first repair expanded the assumed cap to 65,535 and retained `EMFILE`;
the current retail result **supersedes both assumptions**. The measured
4,096 cap still removes the artificial r44 1,024 barrier. Original BGFT/T2
completion has not been validated by this worker.

The initial probe generated **68-byte names** and the supervisor reported
`ENAMETOOLONG` on every first create, with zero new entries. That invalid
capacity run prompted the length scan and short-name generator. At that
time our kernel accepted 255 bytes plus NUL and was more permissive than
retail. The new measured 31-byte bound corrects that discrepancy.

**MEASURED-OP comparison**, r44 `trace.txt`, exact PID 1400 namedobj path
rows: **1,066 calls**, maximum recorded name length **31 bytes**.
`SystemLoggerCompanionAppTypeMtx` (line 2752) and
`SceUserServiceEventCbInfoRWLock` (line 5617) reach 31 bytes;
`SceBgftTaskQueue` (line 5840) is 16 and `EseRemoteDlTimerFile`
(line 5889) is 20. These recorded real ShellCore names fit the measured
bound. This trace is not an independent retail limit measurement.

## Allocation, memory and lifetime

**READ implementation:** an entry has a list link, opaque user value, ID,
type and fixed 32-byte name. `sizeof(struct sce_namedobj)` is now **64 bytes
on amd64**: **262,144 bytes (256 KiB)** maximum requested entry storage per
table, plus the 24-byte table and allocator metadata/rounding. This is an
allocation bound, not a measured physical-memory footprint. No eager
full-table allocation, unbounded name storage or extra per-ID array exists.

Name copy precedes capacity checking. Under `sce_proc.lock`, create checks
`count + pending`, returns `EAGAIN` at 4,096, or reserves one slot before
allocating with `M_WAITOK` outside the lock. Insertion converts that
reservation into a live entry. Thus candidates plus live entries cannot
exceed the cap, and deletes can run while allocation sleeps. Applying the
same refusal to pending reservations is **ASSUMED** concurrency policy;
the retail probe measures published live entries, not racing allocations.

Dense tables append in constant time. Hole searches and deletes remain
bounded linear operations. Wrong-type delete preserves entry and capacity.
Opaque content is never dereferenced, freed, or treated as a file reference.
Existing exec/exit/final-reference cleanup frees live entries; final teardown
asserts there are no pending reservations.

## Probe and supervisor run command

The probe first scans name lengths 1–64 as type `0x101`, recording longest
accepted length, first rejection/errno and cleanup counts. It continues
after length rejections, skips capacity on other errors, and stops with
backing retained if cleanup cannot complete. It then tests mutex,
condition and alternating types until first failure or 70,000 entries.
Normally names use two phase-prefix characters plus four base36 digits
(six bytes total). A smaller accepted length uses a bounded shorter
namespace. All registrations/content belong to the payload's process;
output contains only summary counts, status/errno and IDs, with no names,
content, addresses or private values. A failed create assigns no returned
ID: `first_failure_id = -1` means unavailable; `first_failure_index` records
the attempted name index. The mapping is bounded at 5,046,272 bytes.
Every owned delete is attempted; failed cleanup is retried once before
stopping further phases. Successful cleanup precedes unmapping.

For a future supervisor rerun, start at this worktree root. This worker may
build with `--no-send` only; the last command is supervisor-only.

```bash
umask 077
ABI="$HOME/src/orbis-ports/ps4-abi-console-run"
RUNROOT="$(mktemp -d /private/tmp/t2-namedobj-retail.XXXXXX)"
mkdir -p "$RUNROOT/hardware"
ln -s "$PWD/tests/experiments" "$RUNROOT/hardware/experiments"
ln -s "$ABI/abi-core" "$RUNROOT/abi-core"
ln -s "$ABI/pins.toml" "$RUNROOT/pins.toml"
shasum -a 256 tests/experiments/t2_namedobj_limit.c > "$RUNROOT/source.sha256"
cd ~/src/orbis-ports/ps4-abi-console-run
./target/release/ps4-abi run t2_namedobj_limit --no-send --root "$RUNROOT" \
    --out "$RUNROOT/build"
# Supervisor only: this command contacts the console.
./target/release/ps4-abi run t2_namedobj_limit --root "$RUNROOT" \
    --out "$RUNROOT/build" --hardware "$RUNROOT/records" \
    --captures "$RUNROOT/captures"
```

## Current measured-contract validation

**MEASURED-OP, current revision:**

- `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis
  -p 'test_*.py'`: **522 tests pass, five skips**. Tests assert the 4,096
  cap, 64-byte entry size, full-table `EAGAIN`, 31-byte acceptance/32-byte
  rejection, no allocation on failed calls, pending-reservation accounting,
  mixed types, concurrency, ID reuse and final-reference cleanup. Remaining
  lowest-free/error-precedence expectations are labelled ASSUMED policy.
- `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s
  tests/experiments/host -p test_namedobj_limit.py -v`: **five tests pass**
  with ASan/UBSan, including synthetic 4,031-entry/EAGAIN observations and
  the 31/32 name boundary, bounded unique names and cleanup failures.
- `PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tools/contracts python3 -m unittest
  discover -s tools/contracts -p 'test_*.py'`: **112 tests pass**.
  `python3 tools/contracts/contracts.py check`: **pass** (365 syscalls,
  34 structs). `git diff --check`: **pass**.
- All **38 personality module translation units** compile with the existing
  kernel build's flags/warnings and link to a private `orbis.ko`. The guest
  and unrun retail payload compile/link with pinned LLVM 22.1.8. The payload
  passes the entry/relocation/writable-section checks; it is never sent.

Focused VM command:

```bash
IMAGE=/private/tmp/op-namedobj-measured/openprospero.raw \
PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/run.py \
    --out /private/tmp/op-namedobj-measured/run --no-build --no-image --only namedobj
```

The VM uses a private clone of the existing base staging tree with the
complete rebuilt module, current namedobj image, devfs rules and freshly
packed dispatch plan. **11/11 checks pass**, expected exit **5** for a
partial run. Both guest invocations emit all 16 assertion markers and exit
zero, including exact 31/32 name boundaries, all 4,096 live registrations,
the next create's `EAGAIN`, mixed types, cleanup/recovery, 65,537 packed-ID
churn cycles and live entries reclaimed at process exit. Invocation times
are **1.560 s / 1.486 s**. Clean poweroff; no panic. This is a focused run,
not the full merge gate.

Scratch is `/private/tmp/op-namedobj-measured/`; logs and build commands
remain there. The private raw disk, intermediate UFS and staging tree are
deleted after validation. Earlier 65,535-cap validations under
`/private/tmp/op-namedobj-limit/` are historical and do not validate these
measured bounds. No original ShellCore run, console operation,
architecture/ADR edit or commit is part of this revision.

## Proposed chapter 06 amendment text (not applied)

Replace the named-object bullet's limit/error assumption text with:

> **MEASURED retail PS4 11.00 (supervisor probe):** the per-process live cap
> is **4,096**; a full table returns `EAGAIN` (35). Names accept **31 bytes
> excluding NUL** and reject 32 with `ENAMETOOLONG` (63), implemented with a
> 32-byte buffer including NUL. Live entries plus pending allocations are
> bounded by the cap, with 64 bytes requested per entry on amd64 (256 KiB
> total before allocator overhead). Capacity is reserved before sleeping
> allocation outside the SCE lock; pending-reservation behavior is ASSUMED.
> Retail phase endpoints `0x0fff`, `0x2fff`, `0x4fff` after complete cleanup
> show IDs are not immediately reused, consistent with slot/generation or
> monotonic progression. The exact rule remains OPEN; our lowest-free
> positive ID reuse remains ASSUMED. The 16-bit ID representation bound is
> distinct from the live cap. Evidence, probe and tests:
> `docs/research/t2-namedobj-limit.md`.
