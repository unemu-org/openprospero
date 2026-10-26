# T3 service syscalls: callers, retail records and implementation

2026-10-26; worker branch `t3/service-syscalls`, base `main`.
Scope: op-mol.35 (616), op-mol.36 (627), op-mol.38 (638/639), 636, and
573/615/671 reached by the original services in S24. No beads commands were
run, per the assignment. Updated 2026-10-27 with retail interpretation and
target implementations of 615/616/636/638/639. The initial investigation below
preserves the pre-retail questions; the final sections supersede their
UNMEASURED statements and the original `missing` status for these five calls.

**READ** means inspection of the local userspace firmware, orbdata, repository
sources or existing research. **MEASURED (S24)** means an observation in the
existing VM capture, not a retail result. **MEASURED (build only)** means a
local harness/artifact check. **INFERRED** explicitly distinguishes interpretation
from observed ABI accesses. **UNMEASURED** identifies questions for a future
supervisor-run retail experiment. The worker never contacted a console;
the supervisor supplied the later MEASURED retail records below.

Three probes were prepared for owner review: own process/thread names, own process
resident flexible-memory counts, and time conversions. All were built with
`ps4-abi run --no-send`. **Do not treat a successful build as permission to run.**
573 has debugger mutation operations and has no probe. 627 enumerates threads
outside the payload, so has no probe under this assignment's scope. 671 is also
excluded: userspace establishes its counter selectors, but does not establish
an own-process selection argument. Supplying a PID there would invent an ABI.

## Sources and method

**READ, initial investigation:** the contracts marked all seven numbers `missing`.
Its fact anchors use orbdata `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`:

- `measured/ps4/libkernel/{core,kernel}.json`: NIDs, syscall/stub associations,
  wrapper flows and common-library callers.
- `external/ps4libdoc/known-names.json#names` and the corresponding module
  import/export JSON files: symbol identities, not proof of a C prototype.

The available orbdata checkout was `69c9082c4bf10111e34c7a49dd13c5b01fd28f71`;
the cited associations were checked against the actual 11.00 userspace modules.
The census's unknown kernel arity remains unknown until a caller bounds it.
In particular, its explored path misses the guarded thread-name call; that
does not make 616 exclusively a process-name syscall.

Method follows [t2-thread-suspend](t2-thread-suspend.md): resolve userspace
SCE dynamic symbols/relocations, locate their import trampolines, then inspect
the callers and both sides of their result checks. LLVM objdump and Capstone
were reading aids only. No Sony binary, instruction listing or copied constant
table is committed. Offsets below are module-relative **virtual addresses**.
Regular `libkernel.sprx` and `libkernel_sys.sprx` have different offsets.
No retail kernel image was opened or analyzed.

Local firmware root: `~/src/orbkit-dev/obj/ps4fw-11.00/11.00/`.

| Userspace file, relative to that root | SHA-256 |
| --- | --- |
| `system/common/lib/libkernel.sprx` | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
| `system/common/lib/libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| `system/common/lib/libSceLibcInternal.sprx` | `f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1` |
| `system/common/lib/libSceRtc.sprx` | `b05340263cb01606c0bea76b2d1be53739a6dfca75fb51ba228d146450cb3e60` |
| `system/common/lib/libScePsm.sprx` | `3d706d9315e1216ed10e4b11ec177c66dc446533264f12e900427ff0efaf7664` |
| `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| `system/sys/GnmCompositor.elf` | `add635e590dad392a2812fd65e555661dcafcced381968ec7110b11389b1e7ec` |
| `system/priv/lib/libmdbg_syscore.sprx` | `26b4c024630c54f009d799ed6e68af650ff65967aa2bb7fe787769865123827e` |
| `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| `system_ex/app/NPXS20001/eboot.bin` | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |

The additional debugger mutation evidence below is in the userspace
`system/priv/lib/libmdbg_syscore.sprx`, identified by its named exports and
offsets. Earlier related reads:
[t2-diag-r39](t2-diag-r39.md#ranked-next-changes-and-measurements),
[t2-metadbg](t2-metadbg.md), [t2-diag-r45](t2-diag-r45.md).

## What S24 actually reaches

**MEASURED (S24):** capture
`~/src/orbkit-dev/obj/s24/runs/r98-nodraw/`.
`console.log` SHA-256 is
`6dbee699a5063a3584bbafd06a273b2e107d7d5b1100aabaeac82409d5dac1ab`;
`trace.txt` SHA-256 is
`9a5f43b8a46542b360bd8573acde2a6b94cc68d4cb22cf18f122346168e9d49f`.
Counts below count captured `fail #N(...)` returns, all with errno **78
(ENOSYS)**, rather than the throttled console messages. Trace line numbers
refer to newline-delimited records.

| Number | Process | Captured failures | First trace line | Console RIP when printed |
| --- | --- | ---: | ---: | --- |
| 573 | SysCore, pid 1400 | 48 | 23787 | `0x80000262c` |
| 615 | ShellCore, pid 1404 | 10 | 506350 | `0x800002a0c` |
| 616 | ShellCore | 56 | 32701 | `0x800002a2c` |
| 616 | ShellUI `eboot.bin`, pid 1409 | 39 | 93428 | `0x800002a2c` |
| 616 | GnmCompositor, pid 1403 | 2 | 100244 | `0x800002a2c` |
| 627 | ShellCore | 105 | 28872 | `0x800002b8c` |
| 638 | ShellCore | 15 | 35944 | `0x800002cec` |
| 639 | ShellCore | 2 | 37199 | no corresponding unknown-syscall console line |
| 671 | ShellCore | 10 | 506368 | `0x8000030cc` |

**READ:** these RIPs are the return locations inside `_sys` libkernel's
syscall stubs, not service call sites. The trace's four zero arguments come
from missing entries with no decoded argument count; they do **not** prove
null pointers, zero IDs or zero timestamps. The capture does not carry the
user call stack/packet needed to assign every dynamic call to a static site.
Static sites below establish possible consumer behavior; where several exist,
this note does not claim that all were executed in r98.

## Libkernel entries and argument boundaries

**READ:** the following are the observed call forms, not proposed native
FreeBSD typedefs. Raw argument order is RDI, RSI, RDX, R10, R8 after the stub
moves argument four from RCX. The plain stubs use the FreeBSD carry/errno
convention. Except for the conversions' fallback, `sceKernel*` wrappers here
return zero on success and convert errno to `0x80020000 + errno` on failure;
`pthread_getname_np` returns a positive errno instead. ENOSYS therefore becomes
`0x8002004e` at these simple `sceKernel*` boundaries.

| Number / export / NID | Regular libkernel → raw stub | `_sys` libkernel → raw stub | Observed arguments |
| --- | --- | --- | --- |
| 573 `mdbg_call` / `7KuwdAt0kQQ` | system-only export | `+0x2620` | header pointer, operation-arguments pointer, response pointer |
| 615 `sceKernelGetResidentFmemCount` / `a7DM+5cDkAg` | `+0x19c90` → `+0x1f50` | `+0x1a800` → `+0x2a00` | PID, first count pointer, second count pointer |
| 616 `sceKernelGetProcessName` / `fUJRLEbJOuQ` | `+0x15160` → `+0x1f70` | `+0x15cd0` → `+0x2a20` | PID, destination |
| 616 `sceKernelGetThreadName` / `4vkZwDJbMx0` | `+0x15120` → `+0x1f70` | `+0x15c90` → `+0x2a20` | TID, destination |
| 616 `pthread_getname_np` / `9HzfhdtESio` | `+0x8590` → `+0x1f70` | `+0x9100` → `+0x2a20` | public pthread pointer, destination; raw first argument is the thread ID stored in that object |
| 627 `sceKernelGetCpuUsageAll` / `ToISj0q68Qg` | `+0x14f20` → `+0x20b0` | `+0x15a90` → `+0x2b80` | output records, in/out count pointer |
| 627 `sceKernelGetCpuUsage` / `ssmH9nMYO4o` | `+0x150c0` → `+0x20b0` | `+0x15c30` → `+0x2b80` | same transport; no filtering logic in either wrapper |
| 638 `sceKernelConvertUtcToLocaltime` / `-o5uEDpN+oY` | `+0x151d0` → `+0x21f0` | `+0x15d40` → `+0x2ce0` | signed 64-bit UTC seconds, local-seconds pointer, information pointer, DST-correction pointer |
| 639 `sceKernelConvertLocaltimeToUtc` / `0NTHN1NKONI` | `+0x15290` → `+0x2210` | `+0x15e00` → `+0x2d00` | signed 64-bit local seconds, signed DST choice, UTC-seconds pointer, information pointer, DST-correction pointer |
| 671 `get_page_table_stats` / `WtR7OVvUgSo` | `+0x2590` | `+0x30c0` | integer selector A, integer selector B, first output pointer, second output pointer |
| 671 `sceKernelGetPageTableStats` / `tZ2yplY8MBY` | `+0x196e0` → `+0x2590` twice | `+0x1a250` → `+0x30c0` twice | public four output pointers; raw calls use A=-1, B=1 then B=2 |

Pass-through registers left unchanged by a wrapper do not establish extra
parameters. None of 615/616/638/639/671 has an established byte-capacity
argument in these callers. 627 has a **record count**, not a byte count.

### 616: both process names and thread names

**READ:** the process wrapper rejects IDs >=100000 before the syscall; it
sign-extends accepted 32-bit IDs. The thread wrapper rejects IDs <100000 and
zero-extends accepted IDs. Both library-side rejections are ESRCH. They are
not measurements of raw-kernel ID validation or permissions.
`pthread_getname_np` uses its thread object's stored ID, including a direct
self path at regular `+0x8672` / `_sys +0x91e2`. Its other-thread path performs
library validation/locking first. There is no reliable length parameter
preserved through those paths. In particular, a pthread pointer is not the
raw syscall's first argument.

**READ consumers:**

- ShellCore `+0x623849` obtains a process name for a memory-statistics row,
  and skips that row on nonzero return. At `+0x623e14`, a different report
  initializes a 128-byte name buffer and substitutes its existing process
  record's name on failure (`+0x623e1d`).
- GnmCompositor `+0x143f` passes a PID and a zeroed 128-byte stack buffer;
  it does not test this return before copying a shortened name at `+0x1456`.
  **INFERRED:** ENOSYS leaves the zeroed name as the subsequent copy's input.
- `libScePsm +0x13ce4f` asks for its own process name after `getpid` and only
  uses that buffer if the call succeeds; failure takes the alternate path at
  `+0x13ce77`. This is a userspace route available inside ShellUI. ShellUI's
  r98 RIP alone does not distinguish Psm from pthread consumers.

**UNMEASURED:** output capacity/termination/padding, exact kernel copy width,
raw null-output error, and whether raw thread/process IDs share a fixed
layout. The 128-byte consumers establish adequate caller storage, not the
syscall's maximum name length. No rename is needed or included in the probe.

### 615: resident flexible-memory counts

**READ:** ShellCore `+0x328169` supplies a PID from a process record and two
stack output locations. It consumes **64-bit** results and subtracts one
from the other at `+0x32819a` onward. A failure zeroes that record's accounting
fields at `+0x328172`; it does not invent successful counts.
`+0x6237b4` also passes a process-record PID and two output pointers, skips
the row on failure, and consumes low 32-bit words on success. That smaller
consumer is not evidence that the outputs are only 32 bits.
`libScePsm +0xcd420…+0xcd473` lazily caches its own `getpid()` result, then
forwards the caller's two output pointers to this export. ShellUI's executable
also imports it; an import alone does not establish execution in r98.

**INFERRED:** these are frame counts, with a 16 KiB unit suggested by the
ShellCore report's shift by four when displaying KiB (`+0x623b81`). Exact
total/resident/shared meanings, rounding, permissions and consistency between
the two snapshots need a retail result. The probe labels them first/second
count rather than assigning an unmeasured meaning.

**UNMEASURED:** output widths, upper bits, whether either output is optional,
and the null-pointer error/partial-copy order. There is no size field to fuzz.

### 627: a thread census, not an established own-PID query

**READ:** ShellCore `+0x60ce6c` and `+0x60cf03` initialize an integer capacity
to `0xc00` and pass a records pointer plus its address. The backing region is
`0x1e000` bytes, exactly 3072 records of **40 bytes**. `+0x60c46f` uses the same
form. No inspected wrapper inserts a PID filter.

`+0x60ccc0` processes snapshots with 40-byte strides. The consumer reads
two 32-bit identity fields at record offsets 0/4 and four 64-bit accounting
fields at 8/16/24/32. It matches the second identity against its eight idle
thread IDs, compares both identities across snapshots, and forms deltas from
the four counters. The name lookup at `+0x60c4c5` passes the second identity
to `sceKernelGetThreadName`. **INFERRED:** the identity pair is PID/TID and
the accounting pairs are seconds/subseconds for two CPU-time categories;
the arithmetic uses a 1e9 subsecond divisor. Those category names and the
count's truncation/error semantics still require measurement.

On nonzero return, `+0x60c474` returns without consuming the records;
`+0x60cf08` jumps past sample processing. The polling loop remains live and
retries later. **MEASURED (S24):** repeated ENOSYS returns are consistent with
that loop, not proof of valid empty accounting samples.

**Disposition:** no 627 probe. Even a capacity-one successful request could
return somebody else's thread. A zero-capacity/error-only experiment would
not settle the required layout and has no established own-object selection.
An owner can authorize a separate global read-only accounting experiment;
that would exceed the current scope. This is a scope exclusion, not a claim
that 627 mutates system state.

### 638/639: conversion outputs and the ENOSYS fallback

**READ:** regular libkernel `+0x151d0` and `+0x15290` first invoke the raw
syscalls. Any nonzero result enters a fallback which invokes
`gettimeofday(NULL, &timezone)` (syscall 116). The wrapper can therefore
return **success despite raw ENOSYS**, losing the raw error. If this fallback
itself fails, the wrapper converts its errno. It is unsafe to use a wrapper
return as a measurement of 638/639 support.

The fallback's writes establish this userspace information layout:

| Offset / object | READ fallback write |
| --- | --- |
| converted-seconds output | 8-byte signed seconds |
| information +0 | 8-byte UTC seconds, including for UTC→local |
| information +8 | 4-byte signed base correction in seconds |
| information +12 | 4-byte signed DST correction in seconds |
| separate DST output | 4-byte correction in seconds |

For 638, the fallback computes `local = utc + 60*(tz[0]+tz[1])`, stores
the original UTC value in information +0, and scales each timezone word
by 60 for the two corrections. For 639, it subtracts the same combined
correction; its fallback does **not** use the caller's DST choice. It checks
each output for null before writing. This is **READ fallback behavior**,
not proof that the raw kernel accepts the same optional outputs, widths or
historical/DST rules. No output size or flags field is passed.

**READ consumers:** `libSceLibcInternal +0x19a7` and `+0xbb38` call 638 with
an output-seconds pointer, a 16-byte information buffer and null separate-DST
output; on a negative wrapper return they skip calendar conversion. Its
`+0xc364` passes a local-seconds scalar and `tm_isdst` to 639, then calls 638
on the result at `+0xc37f`; either negative return selects the failure path.
The information's DST field is used by calendar conversion.
`libSceRtc +0x531` similarly passes converted seconds, information and a null
DST output to 638; `+0x5e7` passes DST choice -1, two output buffers and null
separate-DST output to 639. Both stop their conversion on negative return.
Regular `libc.sprx` has parallel caller paths (orbdata `callers` entries).

ShellCore reaches both numbers in r98, with the implementations above
available through its libc/RTC libraries; it does not directly import these
two exports. **INFERRED:** the fallback explains why ENOSYS can be tolerated.
The r98 trace alone does not establish the configured timezone, actual
converted values, which library path was active, or the fallback's success
for every invocation.

**UNMEASURED:** raw error versus wrapper success; nullable outputs;
exact write widths; negative/epoch/modern timestamps; DST choice -1/0/1.
The proposed probe compares raw and public-wrapper calls independently.
It does not set timezone, clock, registry values or DST policy. Sampling
fixed dates cannot prove a complete historical timezone database.

### 671: CPU/GPU counter pairs with unresolved scope

**READ:** ShellCore `+0x623b20` calls the plain export with A=0, B=1 and
two distinct **32-bit** stack outputs; `+0x623b57` repeats with B=2. A -1
return causes errno logging, after which processing continues using the
already-zeroed outputs. It computes first minus second for each pair at
`+0x623bbc` / `+0x623bd5`; its report identifies the pairs as CPU and GPU
page-table statistics. The subtraction supports a total/free interpretation,
but that meaning is **INFERRED**, not a measured allocation accounting rule.

The public convenience wrapper instead supplies A=-1, B=1 then B=2, with
two 32-bit outputs per call; only after both calls succeed does it copy all
four words to its caller's pointers. Failure returns a converted errno.
It has no PID input. Neither caller establishes whether A denotes a PID,
a process/budget class, an accounting domain, or another selector.

**Disposition:** no 671 probe. Both observed forms are aggregate-looking,
and neither proves an own-process form. No mutation was identified, but an
own-PID cast would be unjustified. An owner decision can permit the exact
known A=0/-1 read-only forms, or further userspace evidence can establish a
confined selector first. Counter units, unsupported selectors, permissions,
optional outputs and partial-copy behavior remain **UNMEASURED**.

### 573: debugger transport; no console experiment

**READ:** `mdbg_call` is distinct from syscall **601** `mdbg_service` and
from `/dev/metadbg`; implementing one does not implement the others.
SysCore has many calls through its `+0x91840` import trampoline. Examples
`+0x35005`, `+0x351ce`, `+0x3a650`, `+0x3b0a0`, `+0x3b740` all pass three
stack pointers. In the inspected family, the header is 32 bytes, has value
1 at +0 and family selector `0x1e` at +8; the operation arguments occupy a
64-byte region, with target PID at +0 and suboperation at +8. The response
is a 32-byte stack region whose first 64-bit word is status and next word
is an operation-dependent value. These are observed packet envelopes, not
a universal structure definition for every operation.

Result handling differs by caller. `+0x35005` checks transport failure,
obtains errno and converts it; after successful transport it separately
checks response status. `+0x351ce` substitutes ENOSYS on transport failure
and otherwise uses response status. `+0x3a650` collapses a transport failure
to -1; `+0x3b0a0` collapses it to zero. The notification helper at
`+0x3b6e0` returns a converted error, but its caller at `+0x44cc` does not
check that result before continuing (also [t2-diag-r45](t2-diag-r45.md)).
**MEASURED (S24):** 48 captured transport failures do not identify the
suboperations, their target PIDs or their intended effects. Packet/user-stack
capture in OpenProspero would be needed to attribute those exact failures;
no arbitrary debugger command is justified by the stub RIP.

**READ mutation evidence:** `libmdbg_syscore` exports
`sceDebugWriteProcessMemory` at `+0x4940`. Its `+0x49c1` call first checks
target debug status; after validation, `+0x4a5e` sends a family-`0x13`
request containing target PID, remote address, input data pointer and byte
count. This is a write operation on a selected process. The module also
contains debugger attach, register-write and execution-control interfaces;
those names alone are not assumed to share one packet layout.

Libkernel additionally exports `sceKernelDebugGetSdkLogText`
(`P9M5RftRHFE`, `_sys +0x35ab0`) and `sceKernelDebugGetPrivateLogText`
(`QipjH+VV2CU`, `+0x35ba0`). They construct family-`0x32` packets, pass the
caller's buffer/capacity and a mode to the same 573 stub, inspect response
status/value, then return a view past a 24-byte prefix in that caller buffer.
`coredump.elf` imports these; their names do not authorize reading system
logs in this own-object task.

**Owner decision needed:** identify and authorize an individual operation
and its target/effects before any 573 measurement or implementation. No 573
probe, even a null-pointer or nominal query trial, is included. No debug
attach, notification, process memory/register write, suspend/resume, coredump
trigger or log retrieval is performed by the prepared probes.

## Exact proposed probe behavior

All experiment-owned mutable state, output buffers, guards and resolved
function pointers are local stack variables. There are no non-const static
objects or pointer tables. The shared
[`t3_service_probe.h`](../../tests/experiments/t3_service_probe.h) issues raw
syscalls with carry recorded separately; RDX is declared an output/clobber
for the possible secondary return. Wrapper records use carry **-1** as a
sentinel meaning “not a raw invocation”, never a fabricated raw carry bit.
All unused syscall argument registers are initialized.

Each non-null output is writable stack storage initialized to `0xa5`, with
guards on both sides. Logged tails distinguish a four-byte write from an
eight-byte write and show untouched padding. Canaries detect an overwrite;
they are not a guard-page or kernel fault-recovery mechanism. These tests
provide full backing storage even when varying a hypothesized length. They
cannot prove that a genuinely short mapping is safe.

The harness also performs its normal symbol resolution and logging. The
following lists describe the **experiment calls** in addition to that
unchanged runtime. No probe opens a device, file, service, named object or
another process. No probe forks, creates threads, renames an object, changes
memory mappings, sets a clock, or changes scheduler/debugger state. The
runtime's process-local initialization is the same as earlier experiments.

| Probe | Exact sequence |
| --- | --- |
| [`t3_service_names.c`](../../tests/experiments/t3_service_names.c) | Get own PID using 20; stop if invalid. For that PID call raw 616 with a 128-byte output three times, unused third register 0/1/128; once with null output; once independently through `sceKernelGetProcessName`. Obtain current TID using 432 into a guarded 64-bit slot; stop if that lookup fails, changes guards or yields an invalid ID. Repeat the same four raw queries plus one `sceKernelGetThreadName` query for **that current TID only**. Log return/carry, guard status, first NUL, last changed byte, and all 128 output bytes as sixteen numeric words. Ten name calls total if both IDs and exports are available. No fabricated missing/foreign IDs and no setters. |
| [`t3_service_fmem.c`](../../tests/experiments/t3_service_fmem.c) | Get own PID using 20; stop if invalid. Call raw 615 with that PID for four pointer combinations: both outputs, first null, second null, both null. Each actual output has 16 writable bytes with exterior guards. Independently call `sceKernelGetResidentFmemCount` once with both outputs. Log return/carry and both words from each output even on error, preserving evidence of partial writes. Five count calls total when the export is available. No special PID 0/-1 and no allocation or memory setter. |
| [`t3_service_time.c`](../../tests/experiments/t3_service_time.c) | For each seconds value **0, 1, -1, 1704067200, 1711846800, 1720051200**, call raw 638, its public wrapper, raw 639 with DST choice -1, and its public wrapper with -1, all with full outputs. Then, for timestamp 0, call each raw syscall with converted-seconds null, information null, separate DST null, and all three null, independently. Finally call raw 639 for timestamps 1704067200 and 1720051200 with each choice 0 and 1. Full outputs have 8-byte converted/DST slots and 32-byte information storage, each guarded; the known information prefix is 16 bytes. Log raw/wrapper return, carry/sentinel, guards and all output/tail words. **36 conversions**: 24 raw and 12 wrapper calls if exports resolve (638:16 total, 639:20). Wrapper failure may additionally invoke read-only syscall 116. No clock/timezone setters, realtime reads for the input, or persistent configuration. |

No source for 573/627/671 is included. Their exclusions above are deliberate;
a successful build of the three eligible probes does not resolve those
three syscall contracts. The supervisor supplied `.expected` records after
this build-only handoff. A completion record means that the sequence returned,
not that every call or canary check succeeded. A fault or missing end record
is an incomplete experiment, not an error-code measurement.

## Build-only validation and handoff

**READ tooling:** the installed release harness's
`probe-cli/src/main.rs::run_experiment` returns at the `if no_send` branch
before reading console settings or connecting to logging/payload sockets.
Its unchanged `abi-core/src/run.rs` builds freestanding x86-64 FreeBSD code
with pinned LLVM **22.1.8**, `-Wall -Wextra -Werror`, and checks relocation
and writable-data constraints. No tool contacted a console during this task.

The temporary root `/private/tmp/op-t3-service-syscalls/root` links the
existing harness runtime and `pins.toml`, and the three C sources plus their
shared header. Artifacts remain outside git. The temporary root is not a
git checkout, so each harness stamp says `commit unknown`; the hashes below
identify the exact artifacts.

**MEASURED (build only):** all three `run --no-send` commands exited zero.
An independent ELF section-table read also found **no nonempty writable or
relocation sections** in any of the three final payloads.

| Payload, under `/private/tmp/op-t3-service-syscalls/` | Bytes | SHA-256 |
| --- | ---: | --- |
| `names/t3_service_names.elf` | 11496 | `e11f1b53ba5c78e3cb6195fa7eb2d91ecc30e99fd3f39b772cf4ffb0bf4c6eaa` |
| `fmem/t3_service_fmem.elf` | 10920 | `ea5697f59c39d0922a13e780d451e1055c4e11f67087fa376bda3576f934218a` |
| `time/t3_service_time.elf` | 11632 | `ec8dc10f33de28cbd4897e75af33e328bbcea4c79993947615b5b7ba8b82d233` |

Rebuild from this worktree, still **without sending**, using a fresh root:

```sh
T3ABI=/Users/mikolajmikolajczyk/src/orbis-ports/ps4-abi-console-run
T3SRC="$PWD/tests/experiments"
T3BUILD=$(mktemp -d /private/tmp/op-t3-service-XXXXXX)
T3ROOT="$T3BUILD/root"
mkdir -p "$T3ROOT/hardware/experiments" "$T3ROOT/abi-core"
ln -s "$T3ABI/pins.toml" "$T3ROOT/pins.toml"
ln -s "$T3ABI/abi-core/runtime" "$T3ROOT/abi-core/runtime"
for T3FILE in t3_service_probe.h t3_service_names.c t3_service_fmem.c t3_service_time.c; do
    ln -s "$T3SRC/$T3FILE" "$T3ROOT/hardware/experiments/$T3FILE"
done
for T3NAME in names fmem time; do
    "$T3ABI/target/release/ps4-abi" run "t3_service_$T3NAME" --no-send \
        --root "$T3ROOT" --out "$T3BUILD/$T3NAME"
done
```

The initial worker stopped at this boundary. The owner could review each sequence above
and retain the eventual raw harness log, firmware/context and source/artifact
identity when running an approved probe. Elevated payload-host observations
will establish that host's own-object behavior, not system-service privileges
or cross-process permissions. The following implementation distinguishes
measured output boundaries from assumed native mappings and error policies.

## Retail record (2026-10-27, supervisor runs)

The three probes ran on the retail PS4 11.00 in the GoldHEN payload host process (pid 46,
`ScePartyDaemon`). Records: `tests/experiments/t3_service_{names,fmem,time}.expected`. The second
`t3_service_fmem` run is the complete one (the harness reported a missing `run.begin` line, a log
reader artefact; all probe lines arrived). The time probe reflects the console's timezone
configuration. Its constant 638 correction word of 3600 does not mean every
historical input had that offset or that DST was absent; interpretation follows.

## Retail interpretation and target adapters (2026-10-27)

The retail records are from supervisor commit `8791a92`. No additional probe
was sent by the worker. The original probes and their records are unchanged.

### 616 names (MEASURED)

Own PID 46 returned the process name `ScePartyDaemon`: 14 characters plus NUL,
15 bytes changed, all remaining bytes through 127 and both guards untouched.
Own TID 101297 returned `GoldHENLoader`: 13 characters plus NUL, 14 bytes
changed, with the same untouched tail. Raw third-register values **0, 1 and
128** produced the same strings and boundaries; that register is not a
capacity in these observations. Both public wrappers returned zero with the
same boundaries. Both own-ID forms with NULL destination returned raw
**EFAULT (14), carry 1**, without changing the output storage.

The target adapter copies the native `p_comm` or `td_name` snapshot through
its terminating NUL only. Sony thread creation's stored name already becomes
`td_name` in `sce_thread_schedtail`; ordinary native renames are consequently
visible too. The native name capacity remains the capacity of these fields;
this probe does not establish Sony's maximum name length. There is no third
argument in the generated syscall prototype.

**ASSUMED:** IDs below 100000 select processes, IDs at/above it select threads
(the READ public-wrapper split); nonpositive, missing, exiting and non-Sony
targets return ESRCH. Other processes must pass native `p_cansee`, preserving
jail/credential visibility. Retail measured own targets only. Name lookup and
snapshot occur under PROC_LOCK; copyout occurs after unlocking, so a failing
user copy cannot sleep with the process mutex held or retain a target pointer.

### 615 memory counts (MEASURED / READ / ASSUMED)

**MEASURED:** first output **0x39d = 925**, second **0x13ad = 5037**, identical
for the raw full-output call and the wrapper. Each is an **eight-byte** write;
its following eight-byte poison word and exterior guards remain intact. Both
outputs are required. A NULL first output returns EFAULT and leaves the
second unchanged. A NULL second output returns EFAULT **after copying the
first count**. Both NULL returns EFAULT. Prevalidating both destinations would
therefore contradict the measured partial-write order.

**READ interpretation:** ShellCore consumes the first as resident usage and
the second as total mapped/allocated usage, and reports second minus first
as the nonresident difference (`+0x32819a…+0x3281a5`). Its KiB conversion by a
four-bit shift establishes the consumer's **16 KiB frame unit**. The returned
numbers represent approximately 14.45 MiB resident and 78.70 MiB total in
that host. The probe did not allocate/fault memory, so it does not independently
calibrate the unit or establish shared-page, reservation, swap or direct-memory
inclusion rules. Those meanings must not be promoted to fully measured budget
accounting.

**ASSUMED implementation mapping:** Sony range metadata is not complete
flexible-memory accounting: CPU-only anonymous mmap may have no metadata;
there is no maintained per-Sony-image resident/committed frame counter.
The implementation uses the referenced native vmspace's live RSS bytes for
the first count and `vm_map.size` bytes for the second, each rounded up to
16 KiB frames. This includes executable/file/direct mappings and virtual
reservations; it is a reporting approximation, not an exact fmem budget
counter, charge, limit or promise of committed physical memory. Native RSS
and virtual size are not an atomic physical-memory transaction. The contract
is deliberately **partial** until exact Sony inclusion/accounting is available.

Target lookup holds process lifetime, excludes exec while obtaining a vmspace
reference, and applies native visibility to live Sony processes. It takes no
VM lock under PROC_LOCK. The map lock protects the size snapshot; the vmspace
reference survives exec/exit and is dropped before any user copy. Nonpositive
IDs and unsupported targets return ESRCH (ASSUMED). The two eight-byte copyouts
follow the measured order and never copy native struct padding.

### 638/639 records and DST (MEASURED)

The probe supplies **32 writable bytes** for `info`; retail writes only its
**16-byte prefix**. Its final two words remain poison on every logged info
line. Thus calling this a 32-byte kernel output, or zeroing its tail, would
be incorrect.

| Output | Measured write and interpretation |
| --- | --- |
| converted seconds | signed 64-bit scalar |
| info +0 | signed 64-bit **last transition UTC**, not the input or converted timestamp |
| info +8 | signed 32-bit standard/base offset, seconds |
| info +12 | signed 32-bit daylight correction, seconds |
| separate word | 32-bit correction; its upper poisoned 32 bits remain untouched; interpretation depends on direction/hint below |

All three destinations are independently optional: the raw single-NULL and
all-NULL cases return zero with carry clear and preserve absent-output
storage. Positive and negative seconds work. Logged raw and wrapper pairs
agree; the first raw 638 timestamp-zero result line is absent from the saved
record, so that particular return is established by its wrapper line, not an
invented raw observation.

| Input seconds | 638 converted | 639 converted, hint -1 | Historical info observed |
| ---: | ---: | ---: | --- |
| -1 | 3599 | -3601 | epoch-era rule |
| 0 | 3600 (wrapper) | -3600 | transition -37242000, standard 3600, daylight 0 |
| 1 | 3601 | -3599 | epoch-era rule |
| 1704067200 | 1704067200 | 1704067200 | transition 1698541200, standard 0, daylight 0 |
| 1711846800 | 1711850400 | 1711846800 | 638 info transition 1711846800, standard 0, daylight 3600 |
| 1720051200 | 1720054800 | 1720047600 | transition 1711846800, standard 0, daylight 3600 |

The transitions correspond to 1968-10-26 23:00 UTC, 2023-10-29 01:00 UTC,
and 2024-03-31 01:00 UTC. The March input is in the local spring gap in the
reverse direction; it is not evidence that every conversion is a simple
symmetric subtraction at the same epoch-second input.

**MEASURED separate word (corrected after review):** 638 returned **3600 for
every logged input**, even winter 2024 whose historical conversion offset was
zero. For 639, the epoch returned **0**, but **winter, March and July 2024
returned 3600**. In particular, `639(1704067200, hint)` returned converted
**1704067200**, separate word **3600**, for all three hints **-1, 0 and 1**
(`t3_service_time.expected` lines 17, 40, 42). Summer returned **1720047600**
for each hint. The hint must not replace the historical conversion offset with
a current offset. Nor is the separate word simply the returned record's
daylight field: winter's returned standard and daylight fields are both zero.
The earlier interpretation of these lines was incorrect and is superseded here.

**ASSUMED generalization, not uniquely determined by these measurements:**
638's separate word is the installed zone's total offset at the current wall
time. 639's separate word is that current total **minus the returned record's
standard field**, independently of the measured hint values. For the saved
record's summer-current context, this gives epoch 0, winter 3600, summer 3600.
The host replay fixes `now` at July 2024 to make this assumption explicit.
Other zones and changed-current-rule behavior remain unmeasured. Conversion
itself uses the selected record's `standard + daylight`, preserving both fields
verbatim. An unusual historical base is not repaired from a previous record.

Local lookup compares each later transition plus its supplied total against the
input. Thus the measured spring gap uses the preceding record; folds choose
the later record (ASSUMED). Info is the UTC-selected record at the input (638)
or converted time (639), including its original transition and both fields.
Hints -1/0/1 share this policy; other hints return EINVAL (ASSUMED). Conversion
and separate-word arithmetic is checked before any user output is touched.
Copy order remains converted seconds, 16-byte info, 32-bit separate word;
faults retain earlier copies (ASSUMED ordering, nullable outputs MEASURED).

### Userspace timezone installation boundary (READ)

ShellCore selects the configured zone using registry key **0x05010000
(`DATE_time_zone`)** (`+0xd7cba0`, read at `+0xd7cbdb`). The current immutable
registry policy supplies **0x25 (37)**. `+0xd7ee90` selects the userspace timezone
store entry, trying the settings-app override under `system_data` before the
firmware store at `/system/priv/etc/timezone.dat`. ShellCore parses that data,
expands calendar rules and constructs transition records at
`+0xd7cd61…+0xd7ced6`. `+0xd7cf10` installs them through **636
`sceKernelSetTimezoneInfo(records, count)`**: a pointer and a **32-bit record
count**, not a byte length. Each record is 16 bytes:
`{ int64_t transition; int32_t standard; int32_t daylight; }`.
ShellCore caps its output at **300 records**. That is a userspace caller limit,
**not a measured kernel limit**. This is existing userspace evidence; no retail
kernel was read, and no further console experiment was run.

The inspected userspace store's SHA-256 remains
`87ebddb5b4dc9eff3d9d86b4d06a8d64e2c916828433ad80df94ca69cf35ef22`.
Its zone-37 data supports the observed epoch and 2024 intervals. The kernel
now consumes only the installed records; the TMZN/TZif parser, native VFS
loader, POSIX calendar expansion and internal `sce_regmgr_get_int` helper have
been removed. The obsolete helper's `int32_t` declaration also broke the
freestanding `regmgr` guest image; that image is now compiled as a regression
check with the service tests.

### 636 bounded jail state (supervisor redesign, 2026-10-27)

636 is implemented using FreeBSD jail OSD, keyed directly by the caller's
credential's `cr_prison`. No process-root vnode or executable owns the state.
Consequently an application's inner chroot, exec or installer exit leaves the
jail's table available. Different jails have independent tables; child jails
have their own state (no implicit ancestor lookup). Jail OSD teardown frees
the table; module deregistration invokes the same destructor.

An update accepts **1..1024 records**. This is an **ASSUMED resource bound**,
chosen above the known 300-record caller cap, not a retail maximum. One record
is a fixed-offset baseline with **zero transitions**; it works across the signed
seconds range subject to checked conversion arithmetic, including a baseline
transition of INT64_MIN. The first record also supplies the baseline before
its timestamp. Later UTC timestamps must increase strictly. Duplicate or
unsorted records return EINVAL. Zero/excess counts return EINVAL before any
allocation or copy; bad source pointers return EFAULT. These error choices are
ASSUMED pending retail setter measurements.

The kernel copies the bounded array once into a private allocation and validates
it completely before publication: count, ordering, 32-bit standard-plus-daylight
sums, later transition-plus-total arithmetic, and representability of every
current-total-minus-historical-standard pair in the separate 32-bit result.
Overflow returns EOVERFLOW. Baseline transition arithmetic is never evaluated:
it has no local lookup boundary. Query-time timestamp overflow also returns
EOVERFLOW. Supplied fields are retained verbatim; no history or calendar is
reconstructed in the kernel.

OSD reservation happens before `pr_mtx`. The fully validated table is swapped
under that mutex and the displaced table is freed after unlocking. Queries do
the bounded conversion while holding the same mutex, retaining only scalar
results for subsequent copyout. They cannot observe a partial update or keep a
freed table pointer. Failed copyin or validation leaves the installed state
unchanged. No allocation, userspace copy or file operation runs under `pr_mtx`.

Before any installation, 638/639 return **ENXIO**, leave outputs untouched and
emit a bounded diagnostic (one per direction per module lifetime). This is
**ASSUMED; retail initial behavior is unmeasured**. There is no silent UTC
fallback. Setter privilege policy is unmeasured: the implementation limits
updates to the caller's own jail without inventing additional authorization.

### Proposed ADR-010 amendment text (for the supervisor)

> ShellCore already selects the configured timezone, parses firmware and settings data, and installs transition records through syscall 636. OpenProspero implements this existing boundary using bounded state attached to the caller's jail. Syscalls 638/639 query that state independently of process chroot and executable lifetime. The kernel does not parse timezone files or duplicate userspace calendar expansion.

This is proposed text only. This worker did not edit `docs/architecture/` or
`docs/adr/`.

### Validation and disposition

Target sources are `sce_proc_info.c`, the record-only `sce_timezone.c/.h`, and
the jail OSD handlers in `sce_clock.c`. Contract 636 is **implemented**, with its
pointer/uint32 argument layout generated into the Orbis syscall and trace
files. 615/616/638/639 remain **partial** for their documented assumptions;
573, 627 and 671 retain their prior disposition. No native syscall vector is
changed. The original probes and saved `.expected` records are unchanged.

The host service test compiles the production handlers under ASan/UBSan and
replays **all 35 saved time queries**, including wrapper observations, optional
outputs and the winter -1/0/1 regression. Every logged info prefix is compared
to the saved words; missing log lines are not invented. Expected converted
values and separate words come directly from `t3_service_time.expected`, not
from retyping the implementation's assumptions in a parallel expected table.
The record input is a fixed, hand-authored set of three **observed ABI records**
for the sampled zone-37 intervals: `(-37242000,3600,0)`,
`(1698541200,0,0)`, `(1711846800,0,3600)`. This is not a complete timezone
history and is not used as production configuration. No firmware bytes or
calendar table enter the repository. Names and memory write boundaries also
replay the saved `t3_service_names.expected` and `t3_service_fmem.expected`
observations through native test doubles; the VM accounting approximation
remains explicitly ASSUMED.

Additional host cases exercise pre-install ENXIO and diagnostic bounds, bad
counts/pointers/order/arithmetic, preservation after failed updates, source
snapshot isolation, one-record fixed offsets (including negative offsets and
an INT64_MIN baseline), exact output tails and sequential faults, independent
jails, credential/process replacement in the same jail, acceptance of 300 and
1024 records, concurrent publishers/readers, and OSD destruction without leaks.
All four touched translation units compile against actual FreeBSD kernel
headers with module warning flags. Guest build coverage includes both
`service_syscalls` and the formerly failing `regmgr` image. All five contract
selectors resolve to the service test group.

The guest fixture installs its own explicit records, rejects invalid updates
without losing state, checks the measured conversions/hint independence,
nullable outputs, fixed zones and installer exit. The runner also stages the
existing system-profile fixture path, forks/execs the fixture, performs a real
inner chroot to `/tmp`, then installs from inside that root; the waiting parent
must see the update after the child exits. Both runs, every named check and
both exit statuses are required. Staging refuses an existing fixture path and
cleans up its own copy. Guest images are **built, not run by this worker**;
no VM, gate or console was started. The supervisor runs the VM gate.

**MEASURED (local validation, 2026-10-27):** host unittest discovery under
`tests/orbis` passed **736 tests, 8 skipped**; the service cases execute under
ASan/UBSan. Contract-tool unittest discovery passed **117 tests**.
`tools/contracts/contracts.py check` passed for 365 syscalls and 39 structs,
including generated-file consistency. `git diff --check` passed. The VM gate
remains the supervisor's next validation step.
