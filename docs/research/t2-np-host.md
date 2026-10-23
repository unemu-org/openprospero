# Who hosts SceNpMgrIpc on retail (passive census inconclusive)

2026-10-23; op-mol.42; PS4 11.00. **STOP at the passive ABI boundary.**
The payload is an observation-only process census. The supervisor ran it on
retail; this worker did not contact a console. Retail endpoint presence,
owner and creation time remain **UNKNOWN**. A
process census alone cannot answer the ownership question. No IPMI
connection variant is implemented.

Context: [NP allocator](t2-np-alloc.md),
[startup eligibility](t2-dynlib-startup.md) on `t2/np-alloc`,
[r42](t2-diag-r42.md), [IPMI plan](t2-ipmi-plan.md),
[S22 ABI](s22-ipmi.md), and
[ADR-014](../adr/ADR-014-titles-through-firmware-launcher.md).
The current owner authorization covers only this passive probe; it does not
reopen the IPMI plan's historical console handshake experiments.

## Supervisor retail result (value-free)

**MEASURED, supervisor-reported:** the passive census returned
`census layout_unrecognized`; every endpoint remained `unknown`, and the
probe reported `decision stop_no_passive_owner_query`. No usable process
census, owner identity or creation order was obtained. This result does not
establish an absent process or endpoint, and it supplies no corrected record
layout. No numeric diagnostics or private capture contents are reproduced.

**Owner decision:** do not perform the intrusive connect. The historical
variant below remains unimplemented and is not a proposed next console run.

## Method and evidence boundary

**READ:** the pinned orbdata is
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, as in
[`contracts/orbdata.lock`](../../contracts/orbdata.lock). Only userspace
metadata and existing research were inspected, including
`external/ps4libdoc/system/common/lib/libSceIpmi.sprx.json#libraries` and
`measured/ps4/libkernel/core.json#functions.Hk7iHmGxB18` (the 622 library
stub). The dataset's `libkernel/kernel.json` describes **userspace libkernel**,
not the retail kernel. Export names aid navigation; they are not proof of
runtime behavior or a complete inventory of private interfaces.

The [47-op inventory](t2-ipmi-plan.md#1-transport-and-operation-inventory)
does not expose a supported enumerate-by-name/owner/creation-time operation:

| Candidate | Why this probe does not use it |
|---|---|
| 622 `0x302`, session `getClientPid` | Requires a server-side session and returns the **client** PID, not the named server's owner. |
| `0x465`, session `getServer` | Returns the server-local object pointer, not its PID; not a global name lookup. |
| `0x469`/`0x46a`/`0x46b` diagnostic getters | Object-based; nested output extents and semantics are unestablished. No guessed buffer or foreign KID scan. |
| `0x271`/`0x372`, blocker-PID diagnostics | Targets a PID/app ID and diagnoses blocking, not an endpoint name. No evidenced name-to-owner mapping. |
| `0x10`, `0x12d`/`0x12e` | Dispatcher diagnostics and start/pause dump operations, not an enumeration interface. No dump is requested. |
| Named objects 557/558 | Create/delete registrations; no evidenced cross-process IPMI enumeration. The IPMI plan explicitly separates their names from 622 publication. |
| Client create/connect | Create changes transport state; connect can run the real server's acceptance callback. Neither is passive. |

No supported passive ownership query was found in this inspected surface.
This does not establish that every unknown private interface is absent.
No speculative sysctl subtree, syscall selector or output structure is tried.
No retail kernel file, dump, address, instruction or symbol is read/searched.

**READ, existing userspace evidence:** S22 follows ShellCore's name/config
flow into `Server::create` for `SceNpMgrIpc` at H+0x6a0622 → H+0x6a06c2.
**MEASURED VM, not retail:** NP allocator N3 records the early ShellCore
client's ESRCH at 8706–8707 ms and its own server publication at 9166–9167 ms.
These facts motivate the question; they do not identify the live retail
registration or exclude another producer. R42's `NpIdMapper` event flag is
not evidence that a separate IPMI endpoint with that name exists.

## What the payload observes

[`t2_np_host.c`](../../tests/experiments/t2_np_host.c) follows the existing
`t2_syscore_threads.c` pattern: getpid (20), `__sysctl` (202) with
`{1,14,1,self}` and `{1,14,8,0}`. Both use **newp=NULL, newlen=0**.
The only other payload syscalls are anonymous/private mmap (477) and munmap
(73) for its own guarded 2-MiB scratch buffer. There is no service request,
622 call, named-object operation, module load, process-memory inspection,
file write or modification of another process. Output uses the existing
ps4-abi logger. Ordinary payload launch/logger activity is the harness's
baseline, not a claim that executing code leaves the host process unchanged.

The upstream FreeBSD 9 amd64 layout hypothesis is `sizeof(kinfo_proc)=0x440`,
PID at `0x48`, `ki_start` timeval at `0x150`, and 20-byte `ki_comm` at
`0x1bf`. The offsets were checked by compiling the prefix of upstream
`sys/sys/user.h` at `4e26149e5c0c0cd171a9ea428eafec0c80946c30`, with
explicit amd64 scalar typedefs. This checks the upstream arithmetic, **not
the Orbis layout**. The earlier SysCore probe uses the same size/PID/comm
hypothesis. No retail-kernel source was needed.

The probe requires the exact self-record size and PID, then complete list
records with the same stride, unique PIDs, and an agreeing self name/start
tuple. It rejects truncated/oversized/failed/guard-damaged replies without
printing any process presence/order claims. It never parses an ENOMEM
partial result. An unsupported layout remains unrecognized; no alternate
offset search or PID-number ordering is attempted. These checks cannot
independently prove the time field's retail semantics.

Only executable basenames, PIDs and start-time scalars are decoded. Names
are bounded and restricted to letters, digits, dot, underscore and hyphen;
other names are redacted. No argv, environment, executable paths, account
data, login/UID fields, authinfo or raw record bytes are printed. No returned
kernel pointer is printed or followed.

- `sce.np_host_summary`: names and enum-only findings. Process presence is
  `found`/`not_found` **within the caller-visible complete snapshot**.
  Relative order is `before`, `after`, `same_start`, `self` or `unknown`.
  Duplicate ShellCore names and missing/invalid timeval fields yield unknown.
- `sce.np_host_private`: query status/length/guards, process PIDs and start
  seconds/microseconds. Keep the complete capture outside the repository;
  share only the summary-tag lines. The probe emits no addresses.
- Endpoint records for `SceNpMgrIpc`, `SceNpService`, `SceNpIdMapper` and the
  `SceNpMgr` family are always `presence unknown owner unknown
  creation_order unknown method unavailable`, even if a matching process
  name is present. These labels do not assert all these endpoints exist.

Process birth time is not executable entry, initializer time or server
creation time. An older process can publish a server after ShellCore starts.
A settled census cannot recover exited producers, a previous registration,
or endpoint publication at ShellCore's first NP call. Wall-clock changes,
restricted visibility and the assumed layout further limit interpretation.

## Outcomes and next decision

| Observation | Meaning / next work |
|---|---|
| Supervisor retail census | `layout_unrecognized`; endpoints unknown; `stop_no_passive_owner_query`. Owner and creation order remain unmeasured. No intrusive connect will be performed. |
| Only this census is run | Caller-visible process names and plausible relative birth order, if permitted. Endpoint owner remains unknown. |
| A separately approved observation establishes **ShellCore hosts it** | ShellCore's own startup must survive the early ESRCH differently. Compare its first NP start eligibility/arguments and init order with later publication; do not infer the answer from an ordinary title. |
| A separately approved observation establishes **another process hosts it** | Identify and start that genuine producer through firmware, compare with SysCore's spawn list in [S24](s24-syscore-blockers.md), and establish publication before the first NP client call. An older PID/birth time alone is insufficient. |
| Sysctl denial, unknown layout, or ShellCore not found | Report unavailable or not found in the visible snapshot. Do not infer absent endpoint, absent system process, or another owner. |

## Historical intrusive variant — declined by the owner

**Not implemented, not authorized by this probe, and not a complete owner
measurement.** The smallest evidenced live-endpoint test is a single
zero-payload IPMI handshake, with no method invocation. A connection alone
does **not** return the server PID or its creation timestamp; approval of
this variant would not by itself answer ownership. A separate supported
owner-correlation method would still be required. Do not substitute an
unmeasured diagnostic buffer or kernel inspection to fill that gap.

The exact transport sequence to review, using the six-argument 622 ABI
`(op,kid,result32*,args*,args_size,cookie)` and cookie
`0xdeadbadecafebeaf`, would be:

1. **Create one client:** `op=2`, `kid=-1`, 24-byte args containing the local
   client-object pointer, `"SceNpMgrIpc"` name pointer, and client-config
   pointer. Use the existing C1/C2 0/0 configuration: zeroed 0x150 bytes,
   size at +0, sync count 1 at +8, capacities 256 at +16/+24, parameter/flag
   zero at +0x140/+0x144; local userData zero. Retain the returned client
   KID. This already allocates transport state and is outside passive scope.
2. **One connect:** `op=0x400`, owned client KID, 32-byte args
   `{data=NULL, size=0, server_result=&result, timeout=&budget_us}`, with a
   finite, nonnull input budget of **500000 us**. No NULL/default/infinite
   connect, retries, automatic service initialization or NP method calls.
   Record transport, operation and server results separately.
3. **Real server effects:** its dispatcher can receive the connect request,
   execute its acceptance handler, allocate/register a server-side session
   (`op=4`) and reply (`op=0x212`), or reject it. Authentication, per-client
   bookkeeping and callback side effects are real and cannot be promised
   harmless. No client-supplied application payload is necessary for these
   effects. The actual endpoint may reject a bare probe client.
4. **Clean disconnect:** after connect has returned, with the same owned
   client KID, `op=0x310` with 8-byte args `{timeout=&budget_us}` and a fresh
   **500000-us** finite budget. The genuine server can run its disconnect
   handler, reply (`op=0x222`) and release its own session (`op=5`). Attempt
   this after failed connect too, to account for possible late acceptance;
   ENOTCONN is a distinct cleanup observation. Destroy only the local
   client with `op=3`, zero-size/no args, after calls have completed. Never
   destroy the foreign server or its session; never destroy a pending
   connect as cancellation. A failed orderly disconnect is an incomplete
   run, not claimed clean cleanup. No 0x520 termination workaround.

These timeout values are proposed budgets, not measured retail guarantees.
The existing IPMI plan records unestablished delayed-accept/cancellation
behavior and a pending-NULL teardown failure. No guaranteed bounded,
clean foreign-server handshake can be claimed from those captures. Owner
review must consider both that uncertainty and the missing PID correlation.

## Supervisor setup and commands

Only the supervisor may contact the console. All build/capture paths stay
outside this repository. `RUNROOT` uses the experiment sources from **this
worktree**, not the harness's own hardware/experiments directory:

```sh
WORKTREE=/Users/mikolajmikolajczyk/src/orbkit-dev/.worktrees/openprospero-np-host
HARNESS="$HOME/src/orbis-ports/ps4-abi-console-run"
RUNROOT=/private/tmp/op-np-host/runroot
LOG=/private/tmp/op-np-host/owner-run
mkdir -p "$RUNROOT/hardware" "$LOG/hardware" "$LOG/captures"
ln -sfn "$WORKTREE/tests/experiments" "$RUNROOT/hardware/experiments"
ln -sfn "$HARNESS/abi-core" "$RUNROOT/abi-core"
ln -sfn "$HARNESS/pins.toml" "$RUNROOT/pins.toml"
cd ~/src/orbis-ports/ps4-abi-console-run
./target/release/ps4-abi run t2_np_host --no-send --root "$RUNROOT" --out "$RUNROOT/build" --hardware "$LOG/hardware" --captures "$LOG/captures"
```

Exact supervisor console command (the census only; no IPMI connection):

```sh
cd ~/src/orbis-ports/ps4-abi-console-run && ./target/release/ps4-abi run t2_np_host --root "$RUNROOT" --out "$RUNROOT/build" --hardware "$LOG/hardware" --captures "$LOG/captures"
```

This symlink-only root has no Git repository, so the harness stamp reports
`commit unknown`. Retain the build SHA-256 and source/runtime identities in
the supervisor's private run record; do not present that stamp as the
worktree commit. No console command above was executed by this worker.

## Offline validation

The pinned LLVM 22.1.8 `ps4-abi run --no-send` build passes with the normal
freestanding runtime and `-Wall -Wextra -Werror`; no send path executes.
The resulting ELF is **13072 bytes**, SHA-256
`8c7496a3112c8a4d8b266d84463f35c606b00ddc9435509524f1380ac1c33d98`.
The experiment-host suite passes **61 tests**, including five new probe
tests with multiple synthetic cases. `git diff --check` passes; new,
untracked files are also checked individually against `/dev/null`.
Host doubles exercise the complete payload with ASan/UBSan, enforce only
the four allowed syscall numbers/argument shapes, and check complete versus
partial/denied/malformed snapshots, scratch cleanup, PID reuse, duplicate
identities, invalid times, bounded name redaction, summary privacy, and
unknown endpoint ownership even with a matching process name.

```sh
python3 -m unittest discover -s tests/experiments/host -p 'test_*.py' -v
git diff --check
```

Build artifacts and upstream layout checks are under
`/private/tmp/op-np-host/`. Changes remain uncommitted. Beads was not run
under the task's sandbox restriction. No architecture/ADR/kernel code was
changed, and no private console logs were read.
