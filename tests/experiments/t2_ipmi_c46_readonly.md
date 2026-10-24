# C4/C6 — minimal passive console observation proposal

2026-10-24; op-gf6.16. **SPECIFICATION ONLY. Never run by this worker.**
No console connection, payload deployment, IPMI operation, service mutation,
kernel read or new retail measurement is authorized by this document.
See [step 4/6 evidence gate](../../docs/research/t2-ipmi-step46.md).

**Historical scope:** the owner subsequently approved an active experiment
with payload-owned objects on 2026-10-24. See [t2_ipmi_c46.c](t2_ipmi_c46.c)
and the research note's active outcome table. This passive proposal remains
as the record of what a literally read-only observation could establish.

## Read-only scope and feasibility

Observe **already occurring userspace calls**, without invoking, replaying,
delaying, cancelling or changing them. Do not call `tryGetMsg` on a Sony
service: it dequeues messages. Do not call `pollEventFlag` as a purported
read-only getter: the unresolved mode can consume bits. Do not run the old
`s22_ipmi_flags`/`s22_ipmi_queue` experiments under this scope. Own-endpoint
set/send/receive experiments also change kernel objects, although they do
not mutate Sony services.

The supplied tooling does not establish a passive retail syscall observer.
Consequently this is a probe **specification**, not a runnable C payload or
a claim that PS4 provides DTrace. If the owner already has an approved
userspace-only observer, the following is its smallest useful capture.
Otherwise the observation mechanism itself is OPEN. No kernel inspection,
foreign-memory patching, privilege bypass or active replacement is proposed.

## Capture: bounded entry/return pairs

Use the same original 11.00 userspace hashes as the research note. Capture
at most 32 complete naturally occurring pairs per family, then stop observing.
Do not change the timing or outcome of the underlying calls to fill a row.
Correlate by process/image generation, PID, TID and call sequence; retain
missing return records as incomplete. Never infer a KID's endpoint by number
or proximity to a library load.

| Family | Record at entry | Record at return |
|---|---|---|
| Configuration and identity | Existing create's name and exact 336-byte client config; returned client KID; existing 4/212 session/peer relationship | Raw carry/errno/result32 and public return, if both observable; no extra create/connect/getter |
| 490/491 | Outer block 40/32 bytes; index, requested bits, mode; local result-bits value and optional u32 timeout before call | Same output values, syscall channels, public return and monotonic elapsed time; observe naturally repeated same-index polls and any intervening 493 |
| 493 | Existing session KID and exact 16-byte index/bits block | Raw result; match the existing session's client, never another process's guessed KID |
| 253/254 | Existing session KID; 32/24-byte block; queue index, length, timeout value if present; at most first 64 bytes of the actual producer's message | Raw channels/public result and remaining timeout |
| 251/252 | Existing client KID; 40/32-byte block; queue index, capacity, prior actual-size and timeout values; at most first 64 local output bytes | Actual-size, first min(actual, capacity, 64) bytes only on success, error channels and remaining timeout |

Keep application/device events that naturally precede the producer; do not
generate AV, Mbus, login, focus, reboot or storage events for this probe.
Record pointer values as opaque identifiers, never follow a pointer taken
from a peer's payload. All copied windows belong to the observed caller.
Absent permission to observe a caller, omit it.

The smallest useful target is a natural successful **session 254 → client
252** pair on one configured queue and a natural **493 → two same-index
491** sequence. Include request modes `0x21`/`0x22` only when naturally used.
This can establish particular successful shapes and distinguish some consume
policies, but does not guarantee enough events to settle them all.

## Irreducible gap under a strictly read-only restriction

Natural calls may never include partial predicates, saturation, undersized
buffers or copy faults. A passive empty-poll trace cannot establish whether
`0x22` clears the entire flag word or only requested bits. A public size
estimate cannot establish a queue's actual record admission or rollback.
No literal read-only probe can guarantee those discriminators.

The minimal **additional active own-endpoint experiment**, outside this
proposal and requiring a separate owner decision, would set bits 1 and 2,
consume only bit 1 with mode `0x21`/`0x22`, then inspect bit 2; distinguish
AND/OR with a partial match; and enqueue one numbered own message, attempt
a short/faulting receive, then retry with sufficient capacity. Separately
fill one small own queue with 1/15/16/17-byte messages to measure accounting.
Use two independently running own peers, public wrappers, guards and a
watchdog; the old system-host 201 fatal must first be avoided with the
READ scratch envelope. This is a description of missing evidence, **not
permission, executable code, an expected fixture or a scheduled console run**.

Until such evidence exists, retain ENOSYS and the explicit STOP in the
research note. Do not relabel the OpenProspero boundary checks as C4/C6
acceptance or a passive capture as proof of unobserved error/lifetime rules.
