# T5: synchronization-only opgpu executor — design note

2026-10-25. Task `op-xe1.1`, step 1. Design only, against `b58b6b1`
on `t5/nodraw-executor`; no implementation or architecture/ADR change.

The owner's decision of 2026-10-25 is the constraint: `gc`/`dce` forward
work over the [opgpu protocol v1](../../graphics/protocol/SPEC.md), and the
opgpu runtime decodes and executes it. No-draw is an execution mode of the
future full renderer. The kernel validates the submitted IB descriptors,
exports memory and delivers completion events; it never walks PM4 streams
or writes GPU labels. This follows [chapter 09](../architecture/09-graphics.md),
read in full for this note.

Evidence markers throughout:

- **MEASURED**: saved experiment/run output, or an explicitly identified
  observation made while preparing this note. Historical results are not
  claimed as newly rerun tests.
- **READ**: repository source, protocol, or documented disassembly reading.
- **ASSUMED**: proposed implementation policy or behavior still requiring
  a test or owner decision. All future implementation steps have this status.

## 1. What exists today

### Transport and binaries on this Mac

**MEASURED (inspection for this note):** both installed binaries report
QEMU 11.1.2. Running `-device help` gives:

| Binary | `vhost-user-test-device-pci` available? |
|---|---|
| `~/src/orbkit-dev/qemu-vhost/bin/qemu-system-x86_64` (`v11.1.2-dirty`) | Yes; also `vhost-user-test-device` |
| `/opt/homebrew/bin/qemu-system-x86_64` | No |

**READ:** the custom build is the existing S09 transport, not a planned
new GPU device. `tests/vhost/run_ping.py` already launches
`vhost-user-test-device-pci,chardev=vhu0,virtio-id=6,num_vqs=1,config_size=8`
with a socket to `opgpu-vhost --opgpu` and
`memory-backend-shm,id=mem0,size=...,share=on`. `opgpu(4)` claims virtio
type 6, overridable by `hw.opgpu.virtio_id`. This is a project protocol on
the test device; ordinary `virtio-gpu` does not carry it. A dedicated
future device is unnecessary for the first end-to-end submit.

**READ:** `tools/qemu/run.sh` selects that binary with `QEMU_VHOST=1`
(unless `QEMU` is set). This only selects the executable: the caller must
also start the backend, supply the shared-memory/socket/device arguments
and load `opgpu.ko`. Default invocation adds block/network devices, not
opgpu. Existing inert S24 graphics behavior does not establish an attached
opgpu device. Future S24 runs must record the binary, arguments, driver
attachment and a successful PING explicitly.

**MEASURED (file existence only):**
`~/src/orbkit-dev/obj/opgpu-vhost-target/release/opgpu-vhost` exists.
**READ:** its source in `graphics/transport/vhost` is a transport/check
binary, with only `libc` as a dependency. It has no dependency on
`opgpu-pm4`, and is not an executing renderer. No target `graphics/runtime`
or `graphics/transport/local` crate exists at this revision.

**READ:** `graphics/tools/replay` provides an older S11 `opgpu-replay`
prototype (`run`, `exec`, `render`). It uses external unemups4 crates
through `graphics/third_party/unemups4`, and its private protocol module
still declares **draft 0**. Its listing path constructs LABEL records from
immediate EOP words without writing memory or interpreting `data_sel`;
its executor path uses identity-mapped guest VAs. It is useful prior work,
but cannot serve as the v1 no-draw executor unchanged. See
`graphics/tools/replay/src/{main,protocol,guest,run_exec}.rs` and
[the third-party note](../../graphics/third_party/README.md).

### Implemented interfaces versus specified interfaces

**READ:** this table describes current code, not just declarations in SPEC.

| Component | Works/exists now | Missing for execution |
|---|---|---|
| `kernel/sys/compat/orbis/dev/gc/{graphics.c,graphics.h,gc.c,gbase.c}` | Sony/aspace admission, per-open shared RAM, GPU-range snapshot validation; `c0108102` accepts queue **3**, 0..256 descriptors, masks undefined bits, records sanitized IBs/counters/probes. Gbase replies with an **assumed 27 MHz** scale at +16. | No transport call, context/MAP export, page pinning, queued submission or completion callback. Submit-and-flip `c020810c` and compute remain unsupported. |
| `kernel/sys/compat/orbis/dev/dce/dce.c` | Ports, attributes/buffer admission, label/event-page RAM, ordinary flips accepted with status `{0x58,0}`, pending counter and inspectable inert status. | Does not retain the buffer/attribute/label information needed by execution. EOP flips return ENOTTY; pending flips never complete; no FLIP/VIDEOOUT_REGISTER or event producer. |
| `kernel/sys/dev/virtio/opgpu/opgpu.c` | One virtqueue, eight fixed 32-byte request/reply slots; PING/PONG `03/04`, SUM_SHM/ACK `05/06`, SUM_RAM/ACK `07/08`; interrupts/polling, timeout/dead state, sequence/reset and stale-reply handling. | No public gc/dce send interface, variable-sized messages or asynchronous runtime-event receive path. A 44-byte LABEL cannot fit its 32-byte response. |
| `graphics/transport/vhost/src/{main,mem,virtq,ping,proto}.rs` | vhost-user memory-table mappings and split rings; executes PING/SUM checks. v1 parses/validates SUBMIT `30`, FLIP `31`, QUEUE_MAP `32`, QUEUE_UNMAP `34`, and deduplicates their **stub** replies. | Those four handlers return ERROR/NOT_IMPLEMENTED. CONTEXT `10/11`, MAP/UNMAP/ATTR/DIRTY `20..23`, VIDEOOUT_REGISTER `40`, HELLO `01` are not implemented. LABEL `50` and SUBMIT_COMPLETE `51` encoders have tests only; no FLIP_DONE `52` producer. |
| `kernel/sys/compat/sce/sce_event.c` | `sce_event_post(p, filter, ident, data)` finds per-process knotes, preserves registration udata and clears delivered events. Personality copy paths translate Sony filters via native slot -12. | gc/dce never call it for actual GPU completion. GPU-loss delivery on transport death is still an M5 specification requirement. |

**READ:** v1 has no HELLO exchange yet. It is not valid to send HELLO and
expect successful startup from today's backend. Codes 1..6 are specified;
today's backend principally emits BAD_MESSAGE (1), NOT_IMPLEMENTED (2),
STALE (3), BAD_ADDRESS (4). BAD_PACKET (5) and NO_CONTEXT (6) need the
executor/context handlers.

### Runtime building blocks and tests

**READ:** `graphics/pm4` already provides `Walker`, typed
`Op::EndOfPipe` for EOP/RELEASE_MEM, `WriteData`, `ShadowRegs`, and bounded
IB call/chain resolution through a caller-supplied `Memory::read`. It
decodes only; it neither writes labels nor signals completion. The
resolver's default skips constant-engine jumps, so a runtime must choose
its CCB handling explicitly. Its visitor cannot directly return an
execution error: a caller must stop side effects after its first fault or
provide a fallible execution walk. Decoder success alone is insufficient
to declare a submit successful.

**READ:** the ported runtime libraries also include `opgpu-tiling`
(Liverpool tables; linear/1D/2D thin address and tile/detile operations),
`opgpu-drawstate` (PM4 state/descriptors/launch state), `opgpu-surface`
(ranges/formats/mips), `opgpu-gcn` (decode/CFG/interpreter) and
`opgpu-gcn-spirv` (recompiler). Their manifests and library interfaces are
present; the Vulkan compute runner in gcn-spirv is test-only. These pieces
are not connected to live v1 submissions or a target Vulkan renderer.
Tiling/shaders are not dependencies of the first synchronization executor.

**MEASURED (historical, with source tests READ):**

- [opgpu-ping](opgpu-ping.md): Mac TCG PING median 45 microseconds,
  p99 81 with interrupts; 3–4 microseconds with guest polling.
  [Transport hardening](harden-opgpu.md) records 22/22 Rust tests and
  passing `tests/vhost/run_robust.py` harden/fds/shm scenarios. Unit tests
  cover parsing, lengths/counts, hostile addresses, rings and deduplication;
  they do not execute a successful SUBMIT.
- [PM4 port](port-pm4.md): 67 default tests plus 3 capture tests ignored
  by default; all 70 with external capture data. Mesa known-answer cases
  include EOP/RELEASE_MEM, and resolver tests cover call/chain/budget/faults.
  Tiling has AddrLib known-answer and independent tests in
  `graphics/tiling/tests`. These validate decoding/addressing, not execution.
- [S03](s03-equeue.md): historical VM 34/34, with synthetic event posting
  in `tests/orbis/images/events.c`. Current `tests/orbis/run.py` has
  `events` and `gc_boot` groups. Boot graphics fixtures exercise inert
  admission/isolation and deliberately do not establish real completions.
- [S01](s01-gpu-videoout.md), `tests/experiments/s01_gc_submit.app.expected`:
  real PS4 WRITE_DATA moved labels to 1, 2 (undefined descriptor bits set)
  and 3 (submit-and-flip token 0); CCB-only did not move the label to 4;
  an unmapped IB fault killed the title, not the console. S01/S03 experiment
  sources/expected outputs were read; the original notes' “expected results
  empty” text is older than the saved outputs.

No builds, VM boots or execution tests were run for this design-only step.

## 2. Minimal end-to-end path for this boot

### The captured dependency

**MEASURED:** [r86 EOP evidence](t2-compositor-eop.md) and local
`~/src/orbkit-dev/obj/s24/runs/r86/{gpu-captures.json,gpu-ib-decoded.txt,gpu-ibs/}`
contain one GnmCompositor submit, ioctl queue 3, with three complete IBs:

| IB | VA | Bytes | EOP targets, in execution order |
|---|---|---:|---|
| `ib-0143.bin` | `0xff2ff801c` | 144 | `0xff8000600` |
| `ib-0144.bin` | `0xff8000000` | 1024 | none |
| `ib-0145.bin` | `0xff2ff80ac` | 880 | `0xff8000500`, `0xff8000610`, `0xff8000618`, `0xff8000508`, `0xff8000608` |

All six use `data_sel=4`, immediate data zero; the first five have
`int_sel=0`, the last has `int_sel=2`. There is one DRAW_INDEX_AUTO,
two ACQUIRE_MEM and state/NOP packets. The final main-thread state is
`kqread`; its IPC worker waits for client state 6 and ShellUI waits for
compositor command 0's reply. These are VM observations, not measurements
of completed GPU work on PS4.

**READ:** [the compositor analysis](t2-compositor-gpu.md) identifies
`SceCompositorGcEop`, registered under Sony filter **-14, ident `0x41`**
at compositor +`0xad1c`; +`0xa715` waits with a 2-second timeout. The
last EOP builder uses event type `0x14`, index 5, and timestamp-area
offset +`0x208`. That area is separate from DCE's flip-label page.
`r86/kevents.txt` is empty: the saved r86 artifact does not dynamically
confirm the subscription; the ident is READ evidence from the prior analysis.

### Admission, mapping and dispatch

**ASSUMED (proposed):** implement a transport-independent executor library,
for example `graphics/runtime`, linked into the existing `opgpu-vhost`
binary. An explicit `--no-draw` mode selects a synchronization backend.
Future Vulkan execution replaces the draw/present backend behind the same
context, mapping, PM4-state and completion interfaces. A v1 replay frontend
must call this same library. Do not extend the draft-0 replay into a second
live runtime or put a special compositor executor in the kernel.

1. **Context:** associate gc/dce opens with one GPU context for the submitting
   process/address-space lifetime, not one isolated context per fd. Retain a
   safe process/aspace reference for callbacks; never use the receive thread's
   `curproc` or look up an unprotected PID that can be reused. Create with
   CONTEXT_CREATE and destroy/quiesce on exit/exec. Track the connection epoch
   so late events cannot reach a replacement process/context.
2. **Memory:** export all relevant live GPU-visible mappings, including
   flexible/direct IB and timestamp allocations and DCE shared label RAM,
   before SUBMIT. Today's `orbis_graphics_range` is only a snapshot. Resolve,
   fault in and hold backing pages for runtime access; serialize mapping
   mutation against work, and revoke/drain access before releasing pages on
   UNMAP/ATTR/destroy. Support adjacent pages/aliases and CPU-PROT_NONE with
   valid Sony GPU permissions. Never assume GPU memory is only direct memory.
3. **MAP:** use v1 fields `(ctx, va, size, attr, backing, backing_offset)`.
   Proposed vhost backing 0 is the logical guest-RAM aperture, with
   `backing_offset = GPA`; split/coalesce MAP records along actual physical
   runs. This is an explicit proposed choice for SPEC's open backing point,
   not an existing implementation. `GuestRam::gpa` then resolves the aperture
   through SET_MEM_TABLE regions. It must be revalidated after region remaps;
   transient host pointers/fd ordering are not stable backing identities.
   Region kind 1 marks DCE labels, 2 the doorbell when needed. Every runtime
   read/write checks ctx, GPU-R/GPU-W, extent and overflow, including ranges
   crossing mappings. No host mapping at a Sony VA is required.
4. **Submit:** copy/sanitize only the 16-byte descriptor array as gc does
   now; preserve ordered CCB/DCB entries. Encode SUBMIT with a per-context
   `submit_id`, `flip_token=0` for r86, flags 0 and the IB list. Protocol
   queue **must be 0**. Proposed adapter mapping is ioctl queue 3 → protocol
   graphics queue 0, retaining the original selector for event routing.
   This mapping needs owner confirmation; sending 3 verbatim is BAD_MESSAGE
   in today's v1 parser. Keep v1's count 1..128: the inert driver currently
   permits zero and up to 256. Zero-work admission must produce no malformed
   wire SUBMIT; initially refuse >128 rather than silently split a fence/token
   domain. Other queue selectors remain explicitly unsupported.
5. **Execute:** runtime obtains each IB through MAP-backed `Memory`, walks
   with `graphics/pm4`, applies state updates and follows supported IB
   calls/chains with depth/dword budgets. Preserve submission order and CCB
   ordering; do not mistake `kind=1` for a DCB or silently skip CE work.
   Cross-engine counter/CE dependencies need execution support or a named
   BAD_PACKET, not an assumption that every CCB behaves like a graphics IB.
   No PM4 content is fetched/decoded by gc.

**ASSUMED (transport extension, same v1 messages):** expose a bounded send
KPI and a receive callback from opgpu(4). Keep the existing virtqueue and
add preposted device-writable receive chains for individual runtime frames,
plus variable-size readable command chains. Runtime frames include LABEL
(44 bytes), SUBMIT_COMPLETE (28), FLIP_DONE (36) and bounded ERROR text.
A consumed command descriptor means accepted transport delivery, not GPU
completion; v1 defines no successful SUBMIT_ACK. Errors retain the command's
seq; events use the runtime's own seq. Keep the existing paired PING/SUM
check form working. This requires modifying both queue consumers; today's
`ping::handle` requires a readable and writable buffer in the same chain.

Bound both queued work and pending events; reserve receive capacity so
ordinary command traffic cannot starve completions. On replay, remember
in-flight/executed requests before their side effects and retain their
original event sequences; never execute the submit twice or reissue its
events with fresh sequences. Kernel event deduplication must suppress a
duplicate LABEL/FLIP_DONE. No new protocol opcode or renderer-specific
transport is required. The exact queue framing is an implementation review
item; the existing eight 32-byte slots cannot be reused unchanged.

### EOP, RELEASE_MEM and memory visibility

**READ:** `graphics/pm4/src/packet.rs::EndOfPipe` distinguishes EOP's
five-word body from RELEASE_MEM's six-word body; use its typed fields,
not identical raw offsets for both. EOP control bits must be masked out
of address-high. `data_sel` is independent of interrupt selection:

| DATA_SEL | Decoder meaning (READ) | Proposed no-draw action (ASSUMED) |
|---:|---|---|
| 0 | discard | No memory write. Do not invent an address/value write or width; interrupt-only combinations need the separate decision below. |
| 1 | immediate 32-bit | Write low 32 bits, width 4; preserve the adjacent word. |
| 2 | immediate 64-bit | Write both words little-endian, width 8. |
| 3 | GPU clock | Width 8 from an injected virtual GPU-clock provider; enable only with an explicit documented frequency/epoch policy. Not needed by r86; initially BAD_PACKET if that provider is absent. |
| 4 | system clock | Width 8 from the runtime's virtual system-clock provider, not the packet's zero immediate words. Required by r86. |
| 5..7 | unsupported here | BAD_PACKET with selector and packet VA; no guessed value/completion. |

**ASSUMED (concrete initial clock policy):** use a connection-wide monotonic
host clock, Rust `Instant` elapsed from runtime connection creation, scaled
with u128 arithmetic as `1 + floor(elapsed_ns * 27_000_000 / 1_000_000_000)`
and written as u64. One clock serves all contexts. It matches the current
gbase reply's assumed 27 MHz denominator, produces a nonzero initial
timestamp, and is injectable for replay tests. Nondecreasing values are
sufficient; equal samples are possible. Log epoch, frequency and the
synthetic clock policy at startup. This is **not** a measured Liverpool
clock, a Vulkan device timestamp, Unix wall time or the transport's guest
TSC latency counter. The existing gbase scale is an assumption too; clock
calibration against the guest/retail remains an owner question.

**READ:** the decoder calls selector 4 **system clock** and selector 3
**GPU clock**. Earlier boot notes use “GPU timestamp” generically for 4;
the raw captured selector is measured, its physical clock is not. Preserve
the distinction so the full renderer can replace the providers without
changing protocol or PM4 execution boundaries.

**ASSUMED:** for the required `int_sel=0/2` cases, retire preceding
synchronization operations in queue order, perform the mapped write,
publish it to shared guest RAM, then enqueue
`LABEL {ctx, va, value, width, int_sel}`. A release barrier must precede
publishing the receive descriptor/interrupt; verify visibility through
guest CPU loads after kevent wakes. This is the CPU implementation of the
same completion boundary where Vulkan later waits on its fence and makes
GPU writes host-visible.

- **INT_SEL 0:** still write/report the label; kernel posts no GPU event.
- **INT_SEL 2:** write must be confirmed visible before LABEL delivery;
  kernel posts the routed EOP event exactly once. An interrupt is never
  substituted for the write.
- **READ/ASSUMED boundary:** decoder comments describe 1 as interrupt-only,
  and note Mesa's use of 3 for send-data-after-write-confirmation, while
  captured GNM uses 2. Initial support is explicitly 0 and 2 with supported
  writes. Refuse 1/3 until their routing is implemented/tested; do not treat
  every nonzero bit pattern as interchangeable. SPEC says to post for
  nonzero LABEL.int_sel, but the executor must first validate the packet.
  SPEC lacks a defined LABEL encoding for `data_sel=0` with interrupt-only
  action; initially reject that combination rather than add a width-0
  encoding privately.

**ASSUMED:** memory-target WRITE_DATA (dst_sel 1/2/5 as supported by the
typed decoder) uses the same checked write service. Implement incrementing
and `WR_ONE_ADDR` writes, width/WR_CONFIRM semantics and ordering; register
or GDS destinations require explicit support or BAD_PACKET. S01's flip
patch uses control `0x500`, one dword **1**, to `label + 8*index`.
It is a four-byte store, not an invented eight-byte EOP store. Report
actual memory label writes as LABEL with width 4 and int_sel 0 (one per
word for a multiword WRITE_DATA); no GPU event follows. Any EOS immediate
label support must use EOS's separate data_sel meanings; do not reuse
the EOP table for GDS/append-count EOS.

### Kernel EOP event and submit retirement

**READ:** event lookup is `(process, Sony filter, ident)`, not a device
fd. For this boot the callback must reach the retained GnmCompositor
process with `sce_event_post(p, -14, 0x41, data)`, using a driver route
bound to its original ioctl queue. Do not broadcast to all -14 idents:
the compositor also registers `0x84` for its process-event thread.
S03's `0x40` is the ordinary EOP experiment registration, not the ident
of `SceCompositorGcEop`. A general queue-to-event mapping beyond this
observed consumer is unresolved. LABEL carries neither Sony ident nor
submit_id; initially permit only one active graphics submit per context
and retain that submit's route until ordered LABELs and SUBMIT_COMPLETE
have drained. This avoids inventing a new field or inferring an ident
from the label address/value. Any later concurrent queue extension must
resolve this routing limit explicitly.

**MEASURED (S03 console outputs, important limit):**
`s03_equeue_gpu.app.expected` accepts -14/`0x40` registration but records
zero events in all three waits. Its display port-0 registrations return
EV_ERROR (`0x4000`) with data `0x16` (EINVAL); unknown display type gives
`0x9` (EBADF). The non-app `.expected` rejects -14 registration with
EV_ERROR/data `0xffffffff804c0005` and also has no completion events.
Thus S03 does **not** measure a successful EOP timestamp, flip payload
or clear-after-real-completion behavior. The VM S03 clear/udata checks
measure the adapter with synthetic posts, not Sony GPU completion.

**READ:** S03's library analysis places event time in `data >> 16`
and event type below it, and the kernel KPI forwards the driver's data
unchanged. **ASSUMED (provisional ABI policy):** encode
`data = ((completion_time_us & 0x0000ffffffffffff) << 16) | 0x41`
for this route, with `completion_time_us` sampled from kernel monotonic
uptime when the interrupt is handled; retain registration udata, fflags 0
and existing EV_CLEAR behavior. Low-16 type, timestamp units/epoch and
coalescing must be checked against retail before claiming compatibility.
The EOP memory timestamp and kevent timestamp are separate values; LABEL
does not say whether its value was a timestamp or an immediate fence
number, so the kernel must not blindly put LABEL.value into event data.

**ASSUMED:** after all three IBs and successful synchronization writes,
runtime sends SUBMIT_COMPLETE once, after the sixth LABEL. It retires
per-submit references and releases any associated flip dependency;
mapping-held pages remain held until mapping revocation. It does not
produce a second EOP event. `sceGnmSubmitDone` is a separate kernel
suspend/admission API, not this message. On bad PM4/mapping, send ERROR
with ctx/submit_id and stop that submit; report already executed writes,
but never report successful completion or dependent flip success. Quiesce
failed work and retire its kernel submission bookkeeping through the error
path, so the single-active-submit limit cannot leak a permanently busy slot.
Preserve per-process isolation. On a dead transport use bounded failure and
GPU-loss notification (Sony filter -20, ident 0), with no synthesized success;
macOS backend restart is not
assumed safe ([S09 robustness](opgpu-vhost-robust.md)).

### Four ordinary flips, and the later EOP-token path

**MEASURED:** `r83/gpu-ipc-summary.json` and `trace.txt` record four
successful flip admissions: SysAvControl handle 1, indices 0/1/2, mode 1;
GnmCompositor handle 2, index 0, mode 1. These are **admissions, not
completions**. r86 repeats four; its 64-byte captured flip prefixes have
EOP flag 0 for all four, arguments 1/2/3 and 0 respectively. The prefix
does not include the final status-out pointer. No measured token links
these flips to the first GC submit; a “latest observed flip” relation
from the tracing tools is not such a token.

**ASSUMED:** dce must retain validated per-port attributes and buffer
registrations (VA, format/tiling, width/height/pitch), port identity and
the queued `(index, mode, flip_arg)` instead of just admission bitmasks.
Emit VIDEOOUT_REGISTER before nonblank FLIP. Ordinary flips send
`FLIP(..., submit_id=0)` and complete on the runtime's ordered virtual
display tick for mode 1; immediate mode may complete immediately.
Use an explicit logged synthetic 59.94 Hz display scheduler initially,
matching the boot query's assumed rate. Other timing modes need a stated
policy/test, not an unlogged alias to immediate. The synchronization
backend acknowledges display progress without presenting pixels.

**READ:** S03 gives Sony display filter -13 and
`ident = (6ULL << 48) | (port_number << 40)` for flip, type 7 for vblank.
The VideoOut port number is not automatically the per-file driver handle:
the current virtual handles are `index+1`; retain the actual port index
on open and use it for event routing (handles 1/2 currently mean indices
0/1). **ASSUMED:** on FLIP_DONE match the oldest outstanding flip for
that ctx/videoout, validate index/arg, decrement pending exactly once,
advance current buffer and completion count/time/arg in the 72-byte
status, and post -13 to that port's owning process. Proposed event data
uses flip_arg in bits 63:16 and coalesced count in 15:12, with low 12
bits zero; argument truncation/sign and counter saturation need retail
validation. S03 reads getters for these fields but has no successful
display completion measurement. Registered vblank needs a separate timed
event producer; do not emit flip and vblank as one event. SPEC v1 has no
standalone vblank message: decide whether the virtual display uses a dce
timer (no PM4/label work) or needs a future protocol extension before
implementing it; do not invent a private runtime opcode. Fill conditional
external-provider event pages only when their layout is established; the
boot's built-in provider must not silently depend on an invented page ABI.

**READ/ASSUMED:** preserve the S01 EOP-flip path in the design even though
these four flips are ordinary. Dce issues a unique nonzero one-use token,
gc accepts `c020810c` with that process-owned token, and SUBMIT carries it.
The userspace-patched WRITE_DATA writes the shared DCE label in the
runtime. Associate FLIP with that submit_id; do not complete it before
SUBMIT_COMPLETE. Consume the token atomically; reject wrong-owner/reused
tokens. An unpaired ordinary flip is not retroactively attached to a GC
submit. Blank index -1 needs no surface. Any required flip-label reset
is a runtime display operation on the same MAP backing, never a kernel
copyout to a saved GPU-label VA; its reset semantics still need evidence.

## 3. What no-draw skips, and how it is visible

**ASSUMED:** no-draw is a global explicit runtime mode, never a title
policy. The executor still applies validated register state and handles
the synchronization/control operations it supports. It skips shader
execution, rasterization, render-target updates and real presentation;
every draw/dispatch produces a structured `skipped_no_draw` record.
The r86 summary should show exactly one skipped DRAW_INDEX_AUTO and no
executed draw. Draw/dispatch completion in this mode means only that its
omission and ordered synchronization were processed; pixels and
shader-produced memory are not valid output.

ACQUIRE_MEM/SURFACE_SYNC become ordered CPU/shared-memory barriers for
this backend, explicitly logged as such. NOP markers are counted; state
updates stay in the existing shadow/tracker. A WAIT_REG_MEM must evaluate
through MAP with bounded waiting or fail; it cannot be discarded just
because a draw was skipped. Unknown/reserved/truncated packets,
unsupported predication/conditional execution, CE dependencies, DMA/GDS
transfers or memory writes are named errors until supported. Do not
linear-scan past control flow to find EOPs and thereby execute labels
that hardware would not reach. A dependency on skipped shader output
fails/times out with context instead of manufacturing a value.

Log startup transport/version/mode/clock/display policies, then
ctx/pid/submit_id, request and event sequences, original/protocol queue,
IB index/kind, packet VA/opcode, selectors, label VA/width/value,
completion/event route and flip port/index/arg. Include per-submit
counts for applied state, barriers, written labels, skipped draws and
faults, plus durations and first fault. Rate-limit repetitive details
with exact counters; keep all boot-critical completion records and make
log truncation explicit. Dump taps/replay use v1 messages plus page
images and expected responses, not a new PM4-in-kernel trace format.

## 4. Fallback when the selected QEMU lacks the transport

**ASSUMED:** first select the already available custom QEMU and S09
launch configuration. If a different machine/build cannot expose it,
an opt-in **test-only in-guest userspace transport** may exercise the
same runtime library built for the guest CPU. A privileged test broker
exchanges the exact v1 frames with gc/dce through a local queue and maps
held guest pages into the userspace executor under transport backing IDs.
The same MAP translation, permissions, sequence/dedup rules, lifetime
and LABEL/FLIP_DONE delivery apply. The runtime writes directly through
those mapped aliases before returning LABEL. A “shim” that asks the
kernel to apply a list of interpreted label writes would violate the
owner's boundary and is excluded.

This local test transport does not exist yet and is not free: it needs
page export/revocation and an event path too. It changes only transport
and clock injection, not PM4 semantics or Sony ioctl handling. Document
it as a test fixture, disabled by default, not production bare-metal
transport. Offline v1 replay can validate the executor earlier, but
neither replay nor the guest shim proves the Mac vhost path. A shim S24
success must be labeled as such; primary acceptance includes a run over
the actual Mac opgpu transport.

## 5. Implementation sequence and acceptance

All steps below are **ASSUMED planned work**, not work completed here.

1. **Freeze the boundary with fixtures.** Convert the three private r86
   IBs and required writable label pages into a v1 replay fixture using
   their actual VAs; record provenance and complete-capture checks.
   Keep private artifacts outside git. Add synthetic equivalents for
   ordinary repository tests. Assert the six target addresses/order,
   five interrupt-free labels and final int_sel 2; never derive a timestamp
   from the zero immediate data.
2. **Build the shared executor/mapping core.** Use `opgpu-pm4` and injected
   read/write/clock/completion services. Test unrelated host/guest VAs,
   adjacent MAPs, aliases, GPU permission changes, overflow/unmapped writes,
   EOP data_sel 0/1/2/4, RELEASE_MEM's different layout, int_sel 0/2 and
   explicitly rejected combinations. Verify 32-bit neighboring bytes,
   memory-before-event order, monotonic 27 MHz clock scaling, CCB/DCB order,
   IB chains/loops and fault termination. Add WRITE_DATA/flip-label and
   draw-skip/barrier cases. Use a deterministic clock for exact values.
3. **Connect vhost commands and runtime events.** Implement context/MAP
   handlers, variable requests and preposted receive descriptors, wire
   error handling and bounded backpressure. Extend the existing vhost
   tests for 44-byte LABEL, multiple events per submit, sequence wrap,
   replay while in flight, duplicate event suppression, receive starvation,
   short buffers and SET_MEM_TABLE replacement. Re-run PING/SUM and robust
   scenarios with the actual custom QEMU; do not assume backend restart
   recovery on macOS.
4. **Wire gc/memory and real event posting.** Retain process/mappings and
   export them with the queue-3 adapter. A synthetic Sony guest submits
   WRITE_DATA plus a timestamp EOP and registers -14/0x41 through raw
   kevent. Assert the label is visible when it wakes, int_sel 0 stays
   silent, int_sel 2 posts once, udata survives and a second wait clears.
   Post to the submitting process even when callbacks run elsewhere; test
   another process, exit/exec, unmap-in-flight and late/duplicate events.
   Test queue/count mismatch rejection without transport side effects.
   Re-run the existing `events`/`gc_boot` isolation tests; retain inert-mode
   expectations separately from explicitly enabled execution expectations.
5. **Wire dce completion.** Retain attributes/buffers, send registration
   and ordinary FLIP, test pending-count/status/close behavior, port versus
   handle routing, blank -1, repeated args, negative args, per-process
   isolation, timed vblank and duplicate FLIP_DONE. Add the EOP-token
   association test: WRITE_DATA → LABEL → SUBMIT_COMPLETE → FLIP_DONE;
   no early display completion and no kernel label stores. Collect an
   actual successful console S03 EOP/flip experiment for ABI data/timing
   calibration; do not overwrite expected files with synthetic results.
6. **Run original S24 with no-draw over Mac vhost.** Save launch/driver
   evidence, v1 messages, mapped-write logs, returned kevents, thread
   stacks, flip status and IPC command/reply correlation. Compare to
   r83/r86 rather than to a synthetic service replacement. If a shim was
   used first, repeat this step over vhost before declaring transport done.

**S24 acceptance (ASSUMED, observable pass conditions):** GnmCompositor's
first captured three-IB submit executes all six timestamp writes, delivers
exactly the requested EOP notification to its -14/0x41 subscription and
retires once. Its main thread leaves that wait and its IPC worker completes
client creation (passes the former client-state-6 stall); ShellUI receives
the matching successful reply to compositor command 0 and continues.
Record the reply payload/result and subsequent activity, not merely a
changed stack or the already achieved `SCE_BOOT_STAT_GNM_COMPOSITOR` bit.
Admitted ordinary flips drain with consistent status and correct port
events; no pending-count leak or invented GC-token link is allowed.
No timeout/error is counted as completion. A black/unchanged image is
expected and the run report must state one skipped first-submit draw.
If another dependency appears after EOP, preserve its evidence and keep
acceptance open; the r86 diagnosis does not prove that EOP alone guarantees
client creation.

## 6. Open questions for the owner

1. Accept the proposed initial ioctl queue **3 → protocol queue 0**, with
   EOP route **-14/0x41**, single active graphics submit per context?
   What evidence should establish the general queue-to-event map before
   adding raw queue 0/0x40 or concurrent system/client queues?
2. Accept the explicit synthetic system clock at **27 MHz** (matching
   today's assumed gbase scale), its connection epoch and nonzero offset?
   Which retail/guest clock correlation is required before timing-sensitive
   clients, and what clock policy should eventually back data_sel 3?
3. What successful console experiment will settle EOP `data` type/units,
   int_sel 1/3, real interrupt coalescing/clearing, flip argument/count
   encoding and flip-label reset? The saved S03 outputs do not settle them.
   Are the provisional kevent payload policies acceptable for boot tests?
4. Accept the one-virtqueue command/receive-chain binding and logical
   guest-RAM backing 0, with no new v1 opcodes? These SPEC transport details
   and successful-command dedup/event replay behavior need review when
   implemented; this note does not amend SPEC or an ADR.
5. Prefer the existing `opgpu-vhost` binary linking the new runtime core
   with `--no-draw`, or name the eventual runtime executable `opgpu` now?
   Either must share the executor with v1 replay and the future Vulkan sink.
6. Is the proposed logged 59.94 Hz no-pixels display policy sufficient
   for this S24 milestone, including separately registered vblank, or must
   display timing/status be calibrated first? Is an in-guest shim run useful
   as preliminary evidence given that the custom Mac QEMU already exists?

The owner's renderer-growth constraint is fixed. These questions concern
unmeasured ABI/clock details and transport binding, not permission to move
execution or label writes into the kernel.

## Owner decisions (2026-10-25)

1. Start with ioctl queue 3 → protocol queue 0, the EOP event as Sony kevent filter -14 with ident 0x41
   (the compositor's registration), and one active graphics submit per context. A general queue/event map
   needs measured evidence first.
2. `data_sel=4` timestamps come from a synthetic 27 MHz clock with a nonzero offset (ASSUMED), matching
   the current gbase assumption; calibration with retail comes when something depends on timing.
3. The executor lives in a new runtime binary `opgpu`; `opgpu-vhost` stays the transport test tool. The
   same executor core serves replay and the future Vulkan sink.
4. Display: a logged 59.94 Hz output without pixels (flips complete, vblank paced) is enough for the S24
   milestone; timing calibration later.

## First S24 with the executor (r88-nodraw, 2026-10-26)

`obj/s24/runs/r88-nodraw`, opt-in mode (custom QEMU, opgpu vhost backend `--no-draw`). MEASURED: 20
GnmCompositor submits complete (96 label writes, 14 skipped draws, no unknown or faulting packets);
the compositor receives its EOP event; ShellUI creates its PGraphicsDevice ("Allocated compositor
index 0") and continues its initialisation. ShellUI then misses heartbeats ("SHELL UI FREEZE") and is
relaunched: its main thread waits in `mmap` on the address-space lock, then ~40 s on an IPMI invoke and
~44 s on a compositor reply. READ: each submit pins/exports and later revokes all of the submitting
process's GPU mappings while holding the address-space and graphics locks; ASSUMED cause of the
starvation. Also, the IB capture writes empty files in this mode. Next: incremental export of mappings
and a fixed capture (follow-up bead).

## S24 r89-nodraw (2026-10-26, incremental export)

MEASURED: GnmCompositor completes 51,812 submits in 300 s; ShellUI creates its PGraphicsDevice but still
misses heartbeats and is relaunched (22 deletions). Per-phase maxima for the compositor: execute 6.6 ms,
export 11.9 s, transport 32.4 s; the backend log is 85 MB. The bottleneck is now the transport path and
per-packet logging, not execution (follow-up bead).
