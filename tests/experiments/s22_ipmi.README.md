# S22 console experiments (`op-5ry.58`)

Console packages are built with the kit outside this repository (ADR-016).

Console results from **2026-10-20** are recorded in the nine `.app.expected`
files and [the results report](../../docs/research/s22-console-results.md).
Five runs have `run.end`; four are partial. PS4 **11.00**, game host **TMPS10054**.
The owner launches each run manually in a fresh title process, receives both
klog and `/data/opexp.log`, then closes the title before choosing the next cfg.
The agent does not build PKGs, run VMs, contact the console, or use the network.
No Sony binary, implementation, or decompiled code belongs in this repository.
ABI observations are documented in [S22](../../docs/research/s22-ipmi.md) and
[M3](../../docs/research/m3-ipmi-design.md); the raw layouts remain hypotheses.

## Nine owner launches, in order

Put exactly **one** name in `/data/opexp.cfg`. A composite is an ordinary
experiment name in the existing CMake glob; the single-cfg parser is unchanged.
Do not automate these launches. After a partial composite, preserve the evidence;
remaining subcases were not run. Individual selectors remain available for a
later owner-directed investigation, outside this nine-launch plan.

1. **`s22_sync_all`** — the eight ordinary E+ subcases, in this order:
   `s22_evf_sema`, `s22_sema`, `s22_evf_wait`, `s22_sema_wait`,
   `s22_evf_prio`, `s22_sema_prio`, `s22_evf_delete`, `s22_sema_delete`.
   Public EVF 538–546 / sema 549–556: create/open/close, polls, finite waits,
   AND/OR, clear, cancel and delete; FIFO/priority attributes. The delete
   subcases now **join finite waiters before deleting**. They measure lifetime
   cleanup, **not** delete waking a queued waiter. No reliable observation of
   kernel entry is available; a userspace start flag or sleep proves nothing.
   Cancel's returned waiter count is the evidence for queued waiters.
2. **`s22_ipmi`** — E1 raw client create, raw six-register 622 getter `467`,
   comparison with resolved libkernel `ipmimgr_call`, raw client destroy.
   Raw RAX/carry, operation result, userData, pointers, cookie and guards are
   independent observations. No libSceIpmi load, anchor check or import patch.
3. **`s22_ipmi_lnc`** — E2 raw client for `SceLncService`, connect, only sync
   method `0x30013`, no input, one guarded 12-byte output, independent transport
   and server results, actual size and bytes, disconnect and raw destroy.
   Descriptor mode 1 at args+40, input count 0 and NULL input pointer reproduce
   SystemService's 11.00 GetAppStatus call; mode 0 requires exactly 1 in/1 out.
   No SystemService initializer, suspend semaphore, or state-changing method.
4. **`s22_ipmi_all`** — seven subcases, in order: `s22_ipmi_connect`,
   `s22_ipmi_sync`, `s22_ipmi_async`, `s22_ipmi_queue`, `s22_ipmi_flags`,
   `s22_ipmi_recreate`, `s22_ipmi_handshake`. Every subcase owns a new raw
   `OpS22Echo` server/client/session. Registration failure aborts the composite;
   preserve EPERM/SIGSYS and do not elevate or change authinfo.
5. **`s22_ipmi_wake`** — raw `202 {1,0,0}` on the owned server while the raw
   201 receiver is live. Record control/payload; no library-local stop flag
   or equivalence to dispatcher destruction is claimed.
6. **`s22_sema_max`** — exactly one invalid input: after draining initial 2,
   signal 4 into the owned semaphore with max 3. Capture the actual status;
   setup and cleanup use valid inputs.
7. **`s22_ipmi_err_name`** — exactly one invalid input: finite connect to
   nonexistent own `OpS22Missing`; handshake/timeout canaries, raw teardown.
8. **`s22_ipmi_err_kid`** — exactly one invalid input: getter on a just-destroyed
   owned KID. Recreate only after the error probe, record opaque IDs.
9. **`s22_ipmi_err_size`** — exactly one invalid input: raw client create outer
   size **23**, expected 24. If unexpectedly accepted, destroy the returned KID
   and mark incomplete. Never run a C++ destructor on this path.

`hello601` is the existing optional host/channel control, not a tenth S22 run.
Expected empty/full/timeout outcomes and handshake −7 are protocol observations;
the three `err_*` selectors remain separate and are last. No fuzzing, operation
scan, service-method enumeration, privileged sysctl or process/thread signals.

## Raw IPMI measurement and its limits

**The import-slot wrapper is removed.** No mprotect, writable import page,
restoration failure, public IPMI object, constructor, callback, library
create/initialize, dispatcher or destructor is involved. Every possibly failing
transport operation is a raw 622 call from the experiment itself. E1 alone also
calls the libkernel getter stub, which translates syscall errors without the
fatal libSceIpmi cleanup paths. Public-library behavior and retry policies are
not measured by these probes; no safety skip is currently necessary.

The dedicated raw receiver handles at most 128 records, with a 12-second local
loop budget and the outer process deadline below. Each **individual** 201 can
block: its optional pointer is NULL and is not described as a finite timeout.
The 256-byte control window and 1024-byte payload window have immediate 16-byte
canaries. Both full capacities are logged on successful delivery; unchanged A5
is not proof that a byte was unwritten, nor are capacities measured record sizes.
Control `kind +8`, `dispatchKid +12`, `object +16` are hypotheses. **No received
pointer is dereferenced.** Only known connect/disconnect, selected sync/async,
and B0 control kinds are handled. Unexpected kinds abort, rather than guessing
a callback. Session `4 → 212`, `222`, `232`, `242`, `444` and correlation fields
are raw hypotheses; a failed reply aborts. No successful preflight licenses a
later public call that could trap.

Sync `0x22550001` / async `0x22550002` use lengths 0/1/15/16/17 and one/two
contiguous descriptors. The dispatcher sends an **independent controlled reply
fixture**, result `0x2255` / `0x2256`. This replaces the old library-decoded echo:
raw 201 input bytes are preserved for manual packing analysis, while distinct
reply bytes and actual sizes test the return path. The dispatcher uses only
locally published single-flight fixture/context state, waits finitely for it,
and finishes its guard checks before the client reuses that state. This does
not establish a general request decoder, cross-thread reply affinity, competing
requests, or context recovery from an unknown payload. The 11.00 descriptor
sync reply has descriptor count at +4 and mode 1 at +16. Every async variant
uses the descriptor mode 1: invoke 241 at +40 (Ipmi+0xcd0), reply 242 at +24
(Ipmi+0x3ac0) and result 243 at +32 (Ipmi+0xdb0). The sixth 622 argument
follows each wrapper: block +0 for 320/241/242/243, the method id for 444
(Ipmi+0x2be2-0x2bed), the fixed library cookie otherwise. The offline doubles
assert these modes and sixth arguments per op. Other async fields remain
hypotheses, not frozen ABI.

Queue 0: empty poll, at most 16 try-send calls (EAGAIN stops), guarded drains,
finite empty get and emptyMsgQueue. A cap hit is not proof of fullness.
Flags: empty poll, session set, AND poll, OR/clear-pattern, unmatched finite
wait. Modes remain hypotheses. Recreate performs two complete owned lifecycles
under the same endpoint name, with all workers joined/objects destroyed between
cycles. Handshake rejects only this experiment's connect with −7.

Every raw call announces its op, role, TID, sequence, KID, six arguments and
cookie immediately, then records raw RAX/carry/errno, result32, arguments before
and after, guards and duration. **No 201 failures are coalesced or discarded.**
Only exact raw errno 35 / operation result `0x80020023` is recognized as EAGAIN;
other errors, including every EINTR, abort and stay visible. **There are no
library retries and no automatic EINTR retry.** Intentional signal injection
is excluded. Poll/result loops have explicit iteration limits.

Every output destination is guarded: result32, bits, timeout, actual size,
method result/context, payload/control, public handles, thread handles and waiter
outputs. Contiguous ABI descriptor actual-size fields are bounded by immutable
capacity/following-pointer fields (checked as sentinels) and outer array canaries.
No guard is inserted into a required 24-byte descriptor stride.

## Process deadline, teardown and capture markers

**The host's run enforcer guarantees termination.** Every S22 source declares
`exp-host budget-us` (singles 45 s, `s22_ipmi_all` 135 s, `s22_sync_all` 150 s:
15 s per subcase plus 30 s margin). Right after the cfg is accepted, before the log is opened and before any export
lookup, the host starts one thread (linked `pthread_create`, `clock_gettime`,
`usleep`, `_exit`) that does no I/O and calls `_exit(1)` at that budget. It
covers export resolution, every log write, joins, checkpoints, `run.end`, the
final fsync and close. It stands down only after the evidence is finalized;
the title then idles as before (this console has no clean exit: both `_exit`
and returning from `main` end in SIGSYS / CE-34878-0), so a good capture never
ends in a timed `_exit`. If the host cannot start it, nothing runs. The per-subcase check below is an
inner check that names the stuck operation.

**The main thread is an inner watchdog.** Each subcase, including create, cleanup and
trace output, runs in a worker with a fixed **15,000,000-us** process-time budget.
Ops without a finite ABI timeout, especially **320 and 201**, run only in worker
threads. Connect has an explicit 1,000,000-us input; missing-name 100,000 us;
queue/flags/public EVF/sema waits 50,000 us; E+ waiters 200,000 us. The raw
8-byte disconnect timeout-pointer interpretation is a hypothesis and is also
protected by the watchdog. No timeout field is invented for 320.

At expiry the main thread records this message in a preallocated buffer:

```text
watchdog: <subcase> stuck in <op>; dispatcher <op>; subcase deadline expired; process exit after 100000us grace; no run.end
```

An already running logger thread makes a best-effort write to klog and
`/data/opexp.log`, without fsync. The main thread calls **`_exit(1)`** after a
fixed **100,000-us grace period**, without waiting for logging to finish.
Blocked logging can lose this final message but cannot delay the exit.
Fatal teardown failures use the same path. There is **no run.end, C++ destructor, library cleanup, signal
cancellation, or return to the host idle loop**. The supervisor explicitly
approved process exit as the lifetime boundary: kernel process teardown owns
all remaining IPMI objects and threads. Scheduling latency can add to wall time.
`_exit` is resolved before starting any worker; missing
watchdog/join/clock exports prevent the subcase from starting. A title already
killed by SIGSYS cannot be recovered by a userspace watchdog. Earlier host
observations reported SIGSYS on exit; preserve the actual termination log,
without treating it as a completed run or retrying with more privilege.

Normal teardown stops the raw receiver via the owned server's 202, performs
**bounded joins** using `pthread_timedjoin_np` with an absolute realtime deadline
one second ahead, then destroys session/client/server via raw 5/3/1. E+ joins
all waiters before closing/deleting owned handles. A changed canary, failed join or failed destroy
records best-effort evidence and exits the entire process after the same grace
period. No worker/handle storage is
reused before successful joins. No `release_client` wait or untimed join remains.
An unexpected call result aborts subsequent work; completed teardown
can return, but the host explicitly suppresses `run.end` for that incomplete
run. This host extension does not alter cfg parsing.

A failed log write or checkpoint marks the run incomplete, so the host never
prints `run.end` for a partial file copy. `run.end` is written to the file
last, then fsync and close; klog receives it only after both succeeded.
Recreate does not start cycle two after a failed checkpoint. Composites announce `subcase.begin` and `subcase.end`, announce each risky call,
and checkpoint completed evidence before advancing. All `run.call` tags have
a monotonically increasing invocation suffix across the whole composite; none
are reused. A subcase fails closed. Only a fully completed composite gets the
ordinary host `run.end`. The capture parser rejects duplicate invocation tags.

E5 remains a later **two-process** stage. These same-image fixtures do not prove
cross-address-space copies, pointer isolation, KID ownership between processes,
peer identity, creator-exit behavior or inheritance. No launch/kill/service
control probes are included.

## Owner build/run/capture and placeholders

The owner builds/reinstalls the host using [host/README.md](host/README.md#building).
Keep all objects, PKGs, record directories and captures outside this checkout.
The provenance stamp must cover the new headers/selectors. For **each** name
in the ordered nine-launch plan, with `OBJ`/`KIT` from the host README:

```sh
# Owner only. Install the newly built host PKG first.
EXP=s22_sync_all
printf '%s\n' "$EXP" > "$OBJ/opexp.cfg"
"$KIT/scripts/ps4/deploy.sh" --also "$OBJ/opexp.cfg:/data/opexp.cfg"

# Start capture BEFORE launching TMPS10054 by hand.
SCRATCH="$OBJ/record-$EXP"
ps4-abi record "$EXP" --binary "$OBJ/eboot.bin" \
    --source "tests/experiments/$EXP.c" --root "$SCRATCH" \
    --hardware "$SCRATCH/hardware" --captures "$SCRATCH/captures"

# After completion, watchdog exit or crash: receive evidence BEFORE another launch.
PS4_LOG_DIR="$OBJ/logs-$EXP" "$KIT/scripts/ps4/logs.sh" opexp
# Preserve raw klog too, then close the title with PS. Next name, fresh process.
```

`record` requires `run.end` and can reject partial runs: preserve raw logs even
when it does. After an IPMI registration failure, independent E+ captures remain
useful. Never synthesize dispatcher results, retries, errno, or `run.end`.

The nine `<cfg>.expected` files and the old individual E+ placeholder remain
empty: game-host observations belong in `<cfg>.app.expected`. These captures
follow `m2_unresolved.app.expected`: only the experiment's `<118>run.begin`,
stamp with `{commit}`, actual TMPS10054 package/title, `sce.s22`, invocation
tags and `run.end` if present. A final `#` comment explains each missing
`run.end`; it is not a synthesized console line. Capture gaps and thread
interleaving are preserved. Watchdog/crash captures are partial evidence.

S22 normalizes variable addresses as `{addr_N}`, TIDs as `{tid_N}`, and the
peer PID as `{pid}`; numbering is local to each capture and repeated tokens
preserve identity. In hex dumps `{addr_N_le64}` replaces exactly eight
little-endian pointer bytes, `{addr_N_le56}` the seven captured bytes of the
last pointer in the size-23 probe, and `{pid_le32}` four PID bytes. Measured
durations use `{us}`, absolute join deadlines `{deadline}`, and positive
remaining connect time `{timeout_remaining}`. Zero remaining time and fixed
input budgets stay literal. Concrete opaque KIDs/handles, non-pointer bytes,
raw statuses, actual sizes and canaries are retained. Raw values, including
timings, remain in the external read-only captures; selected values are cited
in the results report.

These are normalized evidence files. The existing comparison in
`tests/orbis/run.py` substitutes only `{commit}` for `hello601.expected`; it
does not consume S22 `.app.expected` or implement generic wildcard matching.
An S22 comparison must apply the normalization above and ignore `#` comments;
literal comparison after replacing only `{commit}` is insufficient. No
comparison code is changed by this results recording.

Offline checks use syntax-only compilation and local host/experiment doubles;
they do not execute experiment syscalls or certify PS4 ABI behavior.
