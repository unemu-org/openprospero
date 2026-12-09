# OpenProspero GPU device protocol — v1

One protocol between the kernel's GPU driver (`sys/compat/orbis/dev/gc`, chapter 09) and the GPU
runtime (`opgpu`). The same messages travel over virtio/vhost-user in QEMU (M5), a local channel on
bare metal (M8), and a **dump file** for the replayer (F4, `opgpu-replay`). One specification, three
transports.

Status: **v1** (op-bmr.25). Draft 0 (S11) was written from what unemups4's GPU code consumes; v1
applies what S01 (`docs/research/s01-gpu-videoout.md`) read from libSceGnmDriver and libSceVideoOut
11.00 and the transport rules the opgpu prototypes established (op-5ry.33/34, S09). Nothing here is
measured on a console. Changes from draft 0 are listed at the end.

## Model

- A **context** is one Sony process using the GPU. It owns an address space (the process's virtual
  addresses — GPU and CPU see the same VAs on PS4, chapter 09) and a set of queues.
- **Memory** reaches the runtime as **mappings**: a VA range of the process, backed by pages the
  runtime can access (shared memory in QEMU, the same physical pages on bare metal, page images in a
  dump). The kernel decides what is mapped; the runtime never sees memory that is not GPU-visible.
  Two special mappings exist besides process memory: the `/dev/dce` label area (flip labels live
  there) and the compute doorbell page.
- **Work** is a **submit**: the ordered list of `INDIRECT_BUFFER` / `INDIRECT_BUFFER_CONST`
  packets libSceGnmDriver handed the kernel (S01), on one queue, optionally tied to a flip by a
  token. The kernel decodes those packets and nothing else (chapter 09); the runtime executes the
  buffers in list order.
- **Compute queues** are user rings: the kernel tells the runtime where a ring and its read pointer
  live (`QUEUE_MAP`); new work is announced by the process writing the queue's doorbell word in the
  doorbell page, which the runtime reads at defined service points (no message per dispatch; see
  "Compute queues" below).
- **Completion** flows back as **fence** messages: a label write the PM4 asked for (`LABEL`, with
  the end-of-pipe interrupt selector) and the end of a submit (`SUBMIT_COMPLETE`). The runtime writes
  labels into process memory itself and *also* reports them, so the kernel can raise the equeue
  event (chapter 06) when the PM4 asked for an interrupt.
- **Display**: VideoOut buffers are registered once; a **flip** names one of them, or −1 (blank).

### Guest acceptance and ordered execution (ADR-019 decision 1)

A successful submit or ordinary-flip ioctl means durable **kernel acceptance**:
local validation, bounded capacity reservation, descriptor copying, retained image
and memory authority, and commitment to that context's guest FIFO. It is separate
from wire descriptor retirement and from GPU/display completion. It is neither a
host admission ACK nor a snapshot of command/resource contents. Command roots are
acquired at ordered execution; other resource reads retain their existing live
read semantics. Acceptance alone never authorizes memory reuse.

The kernel publishes at most one wire SUBMIT per context. A v1 LABEL belongs to
that sole published submit and retains its original ioctl queue's event identity.
A submit-associated flip occupies the same FIFO operation: successful terminal
SUBMIT, then POLICY and FLIP, then actual FLIP_DONE, before younger same-context
work or authority-changing controls. A failed submit cancels its dependent flip;
completed prefix effects remain, without fabricated success or display events.
Other contexts can progress during display pacing.

Queued ownership participates in VM revocation, exec/exit and close. Mutations
close new admission, drain accepted work without holding locks needed by workers,
and confirm UNMAP retirement before releasing backing. Uncertain publication or
revocation retains/quarantines pins. The adapter bounds requests to 64 per context
and 256 globally (with separate DCE node bounds of 64 per image and 256 globally,
including unclaimed EOP tokens), plans to 4096 cached extents per request, and page holds to both
the context's profile/physical guard and half the guest's managed pages globally
(conservatively counting aliases). Saturation is EAGAIN before commitment; plan
or page limits are E2BIG. Accepted work is never dropped for lack of continuation
capacity.

**ASSUMED adapter error policy:** copyin, local validation, token and capacity
failures remain ioctl errors. Recoverable BAD_PACKET preserves its prefix, cancels
the dependent flip and keeps the context available. Deferred MAP/address/transport
failures diagnose the exact context/request and notify its held image through the
existing provisional GPU-exception convention; that image refuses younger work.
Protocol error numbers are diagnostic values, not measured Sony exception payloads.
Queue delay is measured separately from the unchanged 60-second submit execution
transport budget. No message, field, version or HELLO negotiation changes.

All integers little-endian. Every message starts with the same header.

```
struct Header {          // 16 bytes
    u32 magic;           // 'OPGP' = 0x5047504f
    u16 version;         // 1 for this specification (0: draft 0, accepted for PING/SUM_* only)
    u16 type;            // MessageType
    u32 length;          // bytes after the header
    u32 seq;             // sender's sequence number; a reply carries the seq of its request
}
```

## Header rules

- `magic` other than `OPGP`, an unknown `version`, or a `length` that does not match the type's
  body (exactly, or for the variable-length messages the length their count implies) is a
  **malformed** message. The runtime answers `ERROR` with code `BAD_MESSAGE` when it can tell the
  request's `seq`, and never executes it.
- **Sequence numbers.** Each side numbers its own requests: `seq` starts at 1 when the driver
  initialises the device (attach, and every reset) and increases by 1 per request, every type
  counted (u32, wrapping after 2^32). A reply (`PONG`, `*_ACK`, `ERROR`) carries the request's
  `seq`. Events (`LABEL`, `SUBMIT_COMPLETE`, `FLIP_DONE`) are requests of the runtime and carry its
  own sequence. Because numbering is consecutive, a request whose `seq` is more than 64 ahead of
  the latest one received is malformed (`BAD_MESSAGE`, not executed and not counted as the latest);
  otherwise one bad `seq` would make every later request look stale. In M5 a `HELLO` exchange will
  also start the sequence (below); v1 has no `HELLO` yet.
- **Display scheduling (amendment 2026-11-11, ADR-019 step (c), C5).** Live
  FLIPs validate their successful submit dependency before scheduling the existing
  display deadline. A dedicated display thread waits, releases rotated buffer
  labels, hands RAM scanout to the observer and produces `FLIP_DONE`. Mode 3 has
  no pacing wait; the other modes retain the next ordered 60000/1001 Hz tick.
  The context stays suspended through `FLIP_DONE` delivery; its later submits,
  controls and display commands cannot overtake it. Independent contexts may
  execute during pacing. Request admission remains in ingress sequence order;
  one publisher assigns event sequences and delivers events. A command head is
  returned only after all its events, including errors, reach the used ring.
  Display jobs are bounded to 64, at most one per context; additional flips wait
  in the bounded command queue. Stop pauses jobs and drains display RAM access;
  memory-table replacement releases old RAM ownership and resumes with the new
  table. Reset/disconnect cancels outstanding jobs with the connection epoch.
  The v1 wire format, exact `FLIP_DONE` tuple and submit dependency rule do not change.
- **At-least-once delivery and deduplication.** A transport may deliver a request twice: after a
  vhost-user back-end restart QEMU hands the ring back with `last_avail = used`, so requests in
  flight are served again (op-5ry.34, S09). The receiver therefore deduplicates by `seq`, over one
  connection and one ring: a ring that starts from index 0 (the driver reset the device, so its
  requests in flight are gone and its `seq` starts at 1 again) starts an empty window:
  - requests with side effects (`CONTEXT_*`, `MAP`, `UNMAP`, `ATTR`, `DIRTY`, `SUBMIT`, `FLIP`,
    `QUEUE_*`, `VIDEOOUT_REGISTER`) are executed once. The runtime remembers the replies of the last
    **64** such requests per connection; a request whose `seq` it has already executed is answered
    from that memory and not executed again. A `seq` older than the window is answered `ERROR`
    `STALE` and not executed;
  - `PING`, `SUM_SHM`, `SUM_RAM` and `HELLO` are idempotent and simply served again;
  - the kernel deduplicates the runtime's events the same way (the event that raises an equeue
    event is acted on once).
- **Dead transport.** The kernel gives every request a timeout (default 1 s, `dev.opgpu.N.timeout_ms`,
  1–60000 ms). A request that times out keeps its slot (the reply may still come and is then
  discarded as stale). When no slot is free, or a reinitialisation of the device fails, the kernel
  declares the transport **dead**:
  - every new request fails at once with `ENXIO` (no waiting), and the kernel logs it once;
  - (**M5**, with contexts) every context gets a GPU exception event (equeue filter −20, chapter 06)
    and is destroyed on the kernel side; Sony processes see the GPU as lost, as on a console after a
    GPU fault;
  - recovery is a device reset (virtio reset, fresh rings; `sysctl dev.opgpu.N.reset=1` in v1):
    the runtime forgets its remembered replies, the kernel starts the sequence again at 1 and
    re-creates nothing (the contexts are gone). From M5 the reset is followed by `HELLO`, and the
    runtime also discards every context and mapping of the old connection.

## Messages: kernel → runtime

| type | name | body | notes |
|---|---|---|---|
| 0x01 | `HELLO` | `u16 min_version, u16 max_version, u32 features` | **M5**: first message after a reset; runtime answers `HELLO_ACK`. In v1 the runtime answers `ERROR` `NOT_IMPLEMENTED` and the kernel does not send it |
| 0x03 | `PING` | `u64 payload, u64 arg` | transport check and latency probe (op-5ry.33); `arg` is 0 and ignored; the runtime answers `PONG` with the same `seq` and body. On virtio: one readable descriptor with the 32-byte request, one writable descriptor of at least 32 bytes for the reply (an `ERROR` is 32 bytes too) |
| 0x05 | `SUM_SHM` | `u64 offset, u64 len` | transport check (op-5ry.34): the runtime sums the `len / 8` u64 words at `offset` of the shared-memory region (virtio BAR 4; any alignment) and answers `SUM_SHM_ACK`. A range outside the region is `ERROR` `BAD_ADDRESS` |
| 0x07 | `SUM_RAM` | `u64 gpa, u64 len` | the same over guest RAM by guest-physical address; answers `SUM_RAM_ACK`. A range outside guest RAM or longer than 64 MiB is `ERROR` `BAD_ADDRESS` |
| 0x10 | `CONTEXT_CREATE` | `u32 ctx, u32 pid, u32 platform (0 = Orbis/GNM, 1 = Prospero/AGC)` | one per process that opens the GPU device |
| 0x11 | `CONTEXT_DESTROY` | `u32 ctx` | after this the runtime drops every mapping and resource of `ctx` |
| 0x20 | `MAP` | `u32 ctx, u64 va, u64 size, u32 attr, u32 backing, u64 backing_offset` | `attr`: bit 0 CPU-R, 1 CPU-W, 2 CPU-X, 4 GPU-R, 5 GPU-W (Sony prot 0x10/0x20), 8–11 memory type (WB_ONION, WC_GARLIC, …), **12–15 region kind**: 0 process memory, 1 the `/dev/dce` label area of a VideoOut port (flip labels; prot 0x33), 2 the compute doorbell page. `backing` names the shared region (transport-specific; in a dump: the page-image section) |
| 0x21 | `UNMAP` | `u32 ctx, u64 va, u64 size` | the runtime stops using the range; cached resources over it are invalid |
| 0x22 | `ATTR` | `u32 ctx, u64 va, u64 size, u32 attr` | protection or memory-type change (mprotect/mtypeprotect) |
| 0x23 | `DIRTY` | `u32 ctx, u32 count, {u64 va, u64 size}[count]` | CPU writes since the last submit (S10 decides whether the kernel or the runtime detects them) |
| 0x30 | `SUBMIT` | `u32 ctx, u32 queue, u64 submit_id, u64 flip_token, u32 flags, u32 count, {u64 va, u32 dwords, u32 kind}[count]` | the IB packets in the order libSceGnmDriver gave them (CCB before its DCB); `kind` 0 DCB (`IT_INDIRECT_BUFFER`), 1 CCB (`IT_INDIRECT_BUFFER_CONST`); `dwords` 1…2^20−1; `count` 0…128 (0 with `flip_token` 0 is a compute-queue kick with no graphics IB); `queue` must be 0 (the graphics queue; compute work goes through `QUEUE_MAP` rings, any other value is `BAD_MESSAGE`); `flip_token` 0 = no flip, otherwise the token `/dev/dce` issued for the EOP flip this submit ends with; `flags` reserved, 0. `length` = 32 + 16 × `count` |
| 0x31 | `FLIP` | `u32 ctx, u32 videoout, u32 buffer_index, u32 flip_mode, u64 flip_arg, u64 submit_id, [u64 label_base, u32 label_slots, u32 reserved]` | present `buffer_index` once `submit_id` completes (0 = now, a plain `sceVideoOutSubmitFlip`); `buffer_index` 0xffffffff blanks the output; `flip_mode` 1…6 as `sceVideoOutSubmitFlip` passes it (vsync, hsync, immediate, …) |
| 0x32 | `QUEUE_MAP` | `u32 ctx, u32 queue, u32 pipe, u32 slot, u32 priority, u32 ring_log2, u64 ring_va, u64 rptr_va, u64 doorbell_va` | a compute ring (`sceGnmMapComputeQueue[WithPriority]`, S01): `ring_va` is `2^ring_log2` bytes, 256-byte aligned, in a GPU-R mapping; `rptr_va` the 4-byte read pointer (dwords into the ring) the runtime stores, GPU-W, outside the ring; `doorbell_va` the process VA of the queue's 4-byte doorbell word in the `/dev/gc` doorbell page, into which the process stores its write pointer (dwords into the ring); `queue` 1…63 (the kernel sends Gnm's virtual queue id), `pipe` 0…7 (Gnm global compute pipe), `slot` 0…7 (queue in the pipe); a `(queue)` or `(pipe, slot)` already mapped in `ctx` is `BAD_MESSAGE`; `priority` is recorded only; `ring_log2` 4…40 on the wire, and a runtime may refuse rings larger than it can snapshot (`BAD_MESSAGE`; this runtime: 24). Other values are `BAD_MESSAGE`; an unknown `ctx` is `NO_CONTEXT`. Amended 2026-12-08 (S35, before any implementation): the last field was `u64 doorbell_offset` |
| 0x33 | `DOORBELL` | `u32 ctx, u32 queue, u32 wptr` | write pointer (ring dwords) acquired by the kernel **before** its mapping scan; MAP publication then DOORBELL then SUBMIT share the context FIFO. Announces work for the next SUBMIT or resumes a graphics SUBMIT blocked on a memory wait after its MAP synchronization. A new queue starts at write pointer 0. Unknown context/queue is NO_CONTEXT/BAD_MESSAGE. Later shared doorbell stores are deferred until another synchronized kick |
| 0x34 | `QUEUE_UNMAP` | `u32 ctx, u32 queue` | the runtime stops watching the ring; work in it, including a packet stream blocked at a wait, is abandoned; an unmapped `queue` is `BAD_MESSAGE`. `CONTEXT_DESTROY` unmaps every queue of the context |
| 0x40 | `VIDEOOUT_REGISTER` | `u32 ctx, u32 videoout, u32 index, u64 va, u32 width, u32 height, u32 pitch, u32 format, u32 tiling` | `sceVideoOutRegisterBuffers` |
| 0x41 | `VIDEOOUT_UNREGISTER` | `u32 ctx, u32 videoout, u32 index` | retire one registration, cancel observations before acknowledging; idempotent |
| 0x42 | `VIDEOOUT_POLICY` | `u32 ctx, u32 videoout, u32 title, u32 selected_ctx, u32 selected_port` | kernel-provided presentation policy; title 0/1, selected_ctx 0 selects the existing system path (selected_port must be 0); otherwise only the selected pair is observed; never suppress FLIP_DONE |

`FLIP` accepts exactly 32 bytes (legacy v1) or 48 bytes (optional label binding,
op-q8o.28). The tail binds labels to the message's `ctx, videoout`, never to a
MAP kind or another port. `reserved` is zero; `label_slots` is 1…16 with a nonzero,
8-byte-aligned base and a non-overflowing extent, or both base and slots are zero
(no binding). DCE supplies 16 slots (READ libSceVideoOut +0xbbd4). A legacy FLIP
also has no binding. No message type, version or completion layout changes; new
runtimes accept old producers/dumps. Older runtimes reject the extended length,
so update the runtime before using a kernel that sends labeled FLIPs (there is
no HELLO feature negotiation yet). Unlabeled DCE FLIPs retain the 32-byte layout.

ASSUMED release policy (proper path op-q8o.29): immediately before `FLIP_DONE`
for buffer B, the runtime publishes an eight-byte zero to every other slot
previously published by a completed buffer flip on that context/port. Unflipped
slots and B stay untouched. A blank flip does not publish or release a buffer
label. A changed/absent binding clears publication history; buffer unregister
retires that slot's history, and context destroy retires all of its bindings.
Stores resolve the current writable MAP and checked backing with the same release
semantics and synchronous revocation as executor labels. Unmapped, protected or
unavailable labels are skipped and counted, without an ERROR or synthetic LABEL
event. Runtime `flip_label_stats` exposes released/skipped counts; verbose vhost
logs include them. No saved userspace VA is used for a kernel copyout.

0x33 carries `DOORBELL {u32 ctx, u32 queue, u32 wptr}`. The kernel acquires the shared word;
the runtime uses only this announcement, never a newer live word (Review 3, 2026-12-08).

### Compute queues (amendment 2026-12-08, S35)

The doorbell page is ordinary process memory to the transport: the kernel exports it with the other
GPU-visible memory (Sony prot 0x22, so `attr` GPU-W; region kind 0 in this revision). The runtime
acquires work from DOORBELL announcements. The kernel reads the shared word from retained
GPU-W pages with an atomic acquire, because the command processor, not a shader, consumes it.
It never polls from a side thread. It services a context's queues, in `queue` order, at three points
on that context's serial lane: before a `SUBMIT` executes, after it completed, and while a graphics
`WAIT_REG_MEM` is unsatisfied. An empty `SUBMIT` (`count` 0, `flip_token` 0) uses the
same service points and completion/event bound. The kernel exports queue memory on map and on the
doorbell ioctl, and enqueues these kicks through its existing per-context FIFO. While queues are
mapped, a timeout task also acquires write pointers, refreshes GPU-visible exports in the retained
owner VM, and enqueues a kick at most once per 10 ms (rounded up to a kernel tick).
A dedicated taskqueue worker services these timers so a full pool of synchronous SUBMIT waiters
cannot prevent their producers from being published.
When a FIFO head is awaiting SUBMIT completion, the timer instead publishes fresh MAPs and
DOORBELLs beside that waiter, without another SUBMIT. Transport admission allows these ordered
producer updates past an already published same-context SUBMIT; its outstanding completion and
callbacks remain owned by that SUBMIT. Unpublished requests still reserve capacity, and other
same-context commands wait for retirement. A MAP batch may publish in ordered chunks through
available command slots; unfinished publication reserves admission order, and any partial-batch
failure fails the transport closed. Thus a maximum batch can drain beside a retained command head
without requiring that head's slot. The timer serializes publication against the
worker's MAP/DOORBELL phase and retirement; queued older pointer snapshots are superseded so they
cannot rewind a ring. Full FIFO capacity does not prevent servicing the accepted head. Initial
publication and VM/fork gates defer the timer; controls draining an accepted head still allow its
producer updates. This services plain doorbell stores and blocked compute rings even without
graphics submissions. No new runtime thread or execution path is involved; the previously reserved DOORBELL message bounds acquired
work. Last unmap/close disables the watch; image exit drains it before context destruction. This polling interval is an adapter policy, not a
measured hardware scheduling contract.

- **Acquisition.** The kernel captures each write pointer before the same pin/plan path used by
  graphics submissions, retaining it with the immutable plan. The doorbell ioctl supplies its
  pointer to this capture before publishing the shared word. The FIFO worker publishes MAPs,
  then each DOORBELL, then SUBMIT. The runtime copies only the dwords from its read pointer to
  the announced write pointer, joined across the ring end, before executing any of them. Every
  reacquisition, resumed queue and graphics-wait service round retains that bound. Later direct
  stores wait for the next synchronized kick, which can resume an already blocked graphics submit. A write
  pointer at or past the ring size faults the queue; it is never masked. A packet crossing the write
  pointer faults the queue.
- **Execution.** Each queue has its own register state. Accepted: `NOP`, `SET_SH_REG` of the
  `COMPUTE_*` window (0x2e00…0x2e7f), `DISPATCH_DIRECT`, `DISPATCH_INDIRECT` with its 64-bit argument
  address, `WRITE_DATA` (ME), `WAIT_REG_MEM` (ME, memory), `RELEASE_MEM` (its interrupt: see Fences),
  `ACQUIRE_MEM`, `DMA_DATA` (ME), `EVENT_WRITE`, and `INDIRECT_BUFFER` (not `CHAIN` out of the ring).
  Each keeps the validation the graphics queue applies. Every other packet faults the queue by name.
- **Read pointer.** It moves past a packet only after the packet executed and its stores were
  released; an `INDIRECT_BUFFER` counts as consumed once it is entered. It is stored to `rptr_va`
  (4 bytes, release) whenever it changes.
- **Waits.** A compute-ring `WAIT_REG_MEM` that does not hold stops the queue there; the queue
  re-executes it at the next service point. Graphics retains its configured CPU acquire-poll
  budget, then services announced compute producers and rechecks the same condition. If a live
  wait still does not hold, it retains its acquired root/nested frames, precise
  packet position, work/event budgets and original command head, releasing the lane. Later MAP and
  DOORBELL commands may pass that head; other same-context commands remain ordered behind it.
  An acquired DOORBELL resumes producer service and the saved graphics wait. A suspended wait also
  schedules a wake every 1 ms to observe CPU release stores without ingress, even without any
  mapped compute queue. No live doorbell read or sleeping executor loop is involved. Prefix labels are delivered once;
  SUBMIT_COMPLETE and the original head are retained until all graphics commands retire. Duplicate
  requests share the original terminal result, including its prefix events. One absolute one-second
  deadline starts at the first blocked memory wait; repeated updates and stop/resume never renew it.
  On expiry, the saved wait is tested once more and an unsatisfied wait fails with `BAD_PACKET`;
  ERROR delivery precedes returning its head. The text names the address, last value, reference,
  mask, function and every queue's state (idle, blocked, faulted). Synchronous replay keeps its
  bounded service-round policy after the CPU poll budget. Queue presence or a queue fault never
  causes an earlier live graphics timeout: a memory wait has no exclusive producer identity.
  A wait is never skipped.
- **Faults.** A fault stops only that queue: no `ERROR` message (there is no request to answer), the
  read pointer stays on the faulting packet and no later fence of the queue is written. The runtime
  logs the fault; a graphics wait on that queue's fence then fails as above.
- **Fences.** Labels from a ring are written and reported as `LABEL` with `int_sel` 0. A
  `RELEASE_MEM` that asks for an interrupt (`INT_SEL` != 0) still performs its data write and is
  reported with `int_sel` 0; only the interrupt is not delivered, because `LABEL` carries no queue
  identity and the kernel would raise the graphics queue's event. The runtime records that as the
  named gap `compute_release_mem_interrupt` (amended 2026-12-08, S35 ln17: refusing the whole
  packet dropped the label a ring then waited on). Compute and graphics labels share one response's
  label-event budget across all queues, acquisitions and service rounds. Exhaustion precedes the
  store, including on an empty-submit kick.

## Messages: runtime → kernel

| type | name | body | notes |
|---|---|---|---|
| 0x02 | `HELLO_ACK` | `u16 version, u32 features` | chosen version (**M5**) |
| 0x04 | `PONG` | `u64 payload, u64 arg` | reply to `PING`: same `seq`, same body |
| 0x06 | `SUM_SHM_ACK` | `u64 sum, u64 len` | reply to `SUM_SHM` (op-5ry.34); `len` echoed |
| 0x08 | `SUM_RAM_ACK` | `u64 sum, u64 len` | reply to `SUM_RAM` (op-5ry.34); `len` echoed |
| 0x50 | `LABEL` | `u32 ctx, u64 va, u64 value, u32 width, u32 int_sel` | a PM4 label/fence write (EOP 8 bytes, EOS 4 bytes) — already written to memory by the runtime; `int_sel` is the `INT_SEL` of the `EVENT_WRITE_EOP` (0 none, 2 after the write is confirmed, …): the kernel raises the GPU equeue event (filter −14) only when it is non-zero |
| 0x51 | `SUBMIT_COMPLETE` | `u32 ctx, u64 submit_id` | the submit's work is complete (all its buffers executed); triggers the flip whose token the submit carried. Not `sceGnmSubmitDone`, which is a suspend point the kernel answers itself (draft 0 called this `SUBMIT_DONE`) |
| 0x52 | `FLIP_DONE` | `u32 ctx, u32 videoout, u32 buffer_index, u64 flip_arg` | VideoOut flip event (equeue) |
| 0x5f | `ERROR` | `u32 ctx, u64 submit_id, u32 code, char text[]` | a request the runtime could not execute; `submit_id` is 0 when the request was not a submit. Codes below. The kernel logs it (chapter 10) |

`ERROR` codes (canonical definitions in [errors.h](errors.h), included by the
guest modules and used to generate the host Rust constants):

| code | name | meaning |
|---|---|---|
| 1 | `BAD_MESSAGE` | malformed header or body (magic, version, length, count, reserved field) |
| 2 | `NOT_IMPLEMENTED` | a valid message the runtime does not execute yet |
| 3 | `STALE` | `seq` older than the deduplication window; not executed |
| 4 | `BAD_ADDRESS` | an address or range outside every mapping of the context (for `SUM_*`: outside the region or guest RAM, or too long) |
| 5 | `BAD_PACKET` | PM4 the runtime cannot execute |
| 6 | `NO_CONTEXT` | `ctx` unknown |

## Optional host input revision 1

This is a feature-negotiated extension of this protocol; it does not implement
`HELLO` or change the graphics header version. Canonical C constants and the
packed wire frame are in [input.h](input.h), also used to generate Rust constants.

For the opgpu virtio device, device-specific feature **bit 0** (`OPGPU_PAD_FEATURE`)
means **input revision 1 on queue 1**. Queue 0 retains its existing graphics and
transport-check contract. A backend offers this bit only when a host source is
explicitly enabled. Both sides must negotiate it before using queue 1. An old
backend does not offer it; an old guest does not select it. Neither sees input
messages. A launcher enabling input must expose two queues on the same device
(`num_vqs=2`); the vhost backend advertises multi-queue protocol support and two
queues. This adds no socket, VM device or process. A future local transport must
negotiate an equivalent capability before using these messages.

Queue 1 uses one readable 40-byte request and one writable descriptor of at
least 40 bytes, like the paired PING transport check. Both messages use header
version 1, body length 24, and the same body layout:

| Offset in frame | Type | Field |
|---|---|---|
| 16 | u64 | guest-selected nonzero transport/session epoch |
| 24 | u64 | sample sequence: acknowledgement in POLL, state sequence in STATE |
| 32 | u32 | admitted button mask/state |
| 36 | u8 | attached: 0 or 1 |
| 37 | u8 | pad slot: 0 |
| 38 | u16 | input revision: 1 |

`PAD_POLL` (0x60), guest to host, carries the current epoch and the last accepted
sample (0 before the first); button and attachment fields must be zero.
`PAD_STATE` (0x61), host to guest, echoes the request's header sequence and epoch
and carries one complete snapshot. State sample sequences are nonzero u64s;
only changed states advance them. Detached state must have zero buttons. Only
`OPGPU_PAD_BUTTONS` is admitted; no raw HID report, timestamp, jail/PID/user ID,
physical identity, guest pointer or graphics context crosses this boundary.
The guest maps these already-public button bits directly to its HID producer;
it generates HID timestamps and connection generations itself.

Input requests have their own wrapping u32 header sequence, independent of
queue 0. A repeated byte-identical last request receives the identical reply;
a changed request with a stale/duplicate header sequence is refused with a
zero-length used descriptor. Acknowledgement removes the FIFO head only if it
matches that head's sample sequence. Until acknowledged, that sample remains
available; an unchanged current snapshot can be returned repeatedly. The guest
validates the entire frame, request sequence and epoch before applying a newer
sample. A repeated sample does not append another HID transition. Invalid
frames disconnect input with a diagnostic until a new epoch. A one-second
response deadline releases host-owned HID to detached neutral but retains the outstanding
descriptor, epoch and acknowledgement. Its buffer and sequence must not be
reused until dequeue (or device reset). A late valid reply can restore input,
including reapplying an unchanged sample after the neutral release. HID
application errors leave the sample unacknowledged for retry.

Before the first successfully applied attached host sample in an epoch, the
exact-jail producer acknowledges detached snapshots without changing HID. It
also leaves HID untouched on timeout or teardown during that interval. This
allows the authored boot/login producer to use the same jail-local pad slot.
The first host attach takes ownership for the epoch; subsequent host detaches,
timeouts and teardown release that state normally. Complete scripted login
before using the keyboard; concurrent scripted and keyboard control is outside
this source policy. There is no wire change or additional arbitration API.

The host stores 128 transitions separately from all graphics work. Overflow is
an explicit input failure: log it, replace pending input with detached neutral
state and disable that source until backend restart. Never silently coalesce a
pending PS edge. This bound is host policy, independent of the personality's
64-record HID history and its explicit consumer-overrun behavior.

On a new epoch after the first, discard transitions from the old session and
supply the current full snapshot. The guest releases its host-owned pad state and held exact prison
before reset/detach, clears its input cursor, and chooses a new epoch. A dead
transport disconnects within the one-second input deadline. Input progresses on
its own existing-vhost queue worker and guest sleeping kernel thread, including
when no GPU request exists or queue 0 is blocked compiling/executing work.
The implementation's exact-jail binding and source policy are documented in
[T8 host input review](../../docs/research/t8-host-input.md).

## PM4 submitted extents

The runtime reads exactly `dwords * 4` bytes for each submitted IB and starts
each root independently in list order. The PM4 walker reports truncation
without reading a body outside that extent.

**ASSUMED, owner accepted 2026-10-27 (op-xe1.12):** a type-3 ordinary NOP
(opcode `0x10`) whose complete header is inside the IB but whose body extends
past its end exhausts that IB. Ignore the available partial body and end this
IB there; a nested IB returns to its caller, and a subsequent root begins at
its own VA. Keep the submitted extent unchanged. Never read past it, grow it
from another descriptor or mapped content, or synthesize a label/interrupt.
Only actually executed completion packets produce `LABEL`; `SUBMIT_COMPLETE`
follows normal exhaustion of all roots. Existing predicate/reserved-header
validation still applies. The special header-only `PKT3_NOP_PAD` is unchanged.
Every other truncated packet is `BAD_PACKET`, and later roots do not execute.

Evidence: **MEASURED S24 r9 submit 541**, ShellUI's own submission: ioctl-entry,
admission and host descriptors all specify **670 dwords**, including the final
ordinary count-zero NOP header. This motivates the candidate; it does not
measure console execution semantics.

**OPEN console probe:** authored progress label followed by a terminal ordinary
count-zero NOP; compare complete NOP, type-2 and special header-only NOP controls.
Place a separate body word and sentinel `WRITE_DATA` in mapped storage outside
the advertised extent, then an independent next root with completion EOP/label
and interrupt. Use a bounded watchdog; record progress, sentinel, completion,
fault/reset and subsequent valid-submit/flip recovery. Repeat with larger NOP
counts, a truncated non-NOP negative control and declared length varied by one
dword. Record firmware and exact authored input/results. Console verification
remains OPEN. See [the research note](../../docs/research/t5-setup-page.md#nop-past-the-ib-end--open).

### Runtime resource limits

Work and event storage have separate host limits, not hardware size conventions.
The default execution budget is **4,194,304 dwords per submit**, charged for
every root/nested IB acquisition, including repeated addresses; the nested-call
depth limit is one, and chains still spend the work budget. The live vhost
session allows **16,383 LABEL events**, plus one final `SUBMIT_COMPLETE` or
`ERROR`, within its existing 16,384-event result/history bound. It checks a
label's event slot **before** writing guest memory; exhaustion is `BAD_PACKET`
with the completed prefix preserved and no unreported store or fabricated
completion. State/NOP dwords do not spend label slots. Transport reset restores
both limits. These limits do not change the submitted IB extents.

S24 r10 submit 564 measured 16,493 root dwords but only 81 labels. The former
live override of the dword budget with the event-slot count rejected this valid
stream before its final interrupt; offline replay used a different work limit.
All runtime replay paths must use the same live limits when testing that case.

## Dump files (F4)

A dump is the message stream as the runtime would receive it, plus the page images `MAP` refers to.

```
DumpHeader { char magic[8] = "OPGPDUMP"; u32 version = 1; u32 flags; }
then records, in order:
  Record { u32 kind; u32 length; bytes[length] }
    kind 1: a message (Header + body) kernel → runtime
    kind 2: a page image: u64 backing_id, u64 offset, bytes[...]  (the bytes a MAP's backing holds)
    kind 3: an expected reply (runtime → kernel), for regression checks
    kind 4: an expected image: u32 videoout, u32 index, PNG bytes (reference for comparison)
```

The replayer feeds kind 1 records to the runtime in order, serves kind 2 bytes as the backing of
`MAP`, compares the runtime's replies with kind 3, and writes each `FLIP` as a PNG (compared with
kind 4 when present). A dump of a real-console capture is produced by a converter
(`graphics/tools/replay`, `ps4-gnm-scrape` → dump); a dump of an OpenProspero run would be written
by the kernel driver or a tap on the transport, so both use this one format.

### Streamed context windows (flags 1, version 2; amendment 2026-11-11, op-1y2.15.5)

`opgpu vhost --capture-window START:COUNT@CTX[,START:COUNT@CTX]` records up to two drawing
contexts under one shared byte budget (`--capture-window-bytes`). For every admitted SUBMIT of a
selected context from `submit_id` START on, it writes one dump
`window-c<ctx>-<nnn>-submit-<id>.opgpdump`, and it logs window state, gaps and aborts to
`capture-window.jsonl`. A window stops on a non-consecutive submit, a pending admission or the
budget; it never skips a submit silently.

These dumps set `flags` to 1 (streamed) and `version` to 2. Version 2 is valid only with
flags 1. A version 1 file with flags 1 (S33 spike captures) is still read; it has no label
history. Files with flags 0 keep the rules above unchanged. In a streamed dump:

```
kind 1: a message, as above; length 16 … the transport's command limit
kind 2: a page image, as above; 1 … 16 KiB of bytes
kind 3: an expected reply, as above
kind 4: ZERO: u64 backing_id, u64 offset, u64 len   (len 1 … 16 KiB; the range holds zero bytes)
kind 5: SAME: u64 backing_id, u64 offset, u64 len   (len ≥ 1; the range equals the same range of
        the previous dump of this window)
kind 6: an ordered display message (FLIP, REGISTER, UNREGISTER, VIDEOOUT_POLICY) that ran live
        before this admission; replay runs it in this order with the recorded clock
kind 7 (version 2 only): label history: u32 ctx, u32 count (0 … 4), then per VideoOut port at most
        one entry { u32 videoout, u32 label_slots, u64 label_base, u32 published (16-bit mask) }
```

In a streamed dump kind 4 is ZERO; the flags 0 "expected image" kind 4 is not valid there.
`backing_id` is a u64 on the wire but must fit the u32 `backing` field of `MAP`. A dump starts
with its kind 6 records, then `CREATE` and the context's `MAP`s, then pages, ZERO and SAME
records covering every mapped span in 16 KiB chunks, then the registrations and the kind 7
record, and ends with the seed and the real SUBMIT. The first dump of a window, and every dump
whose MAP set differs from the previous one, carries complete page images and no SAME record.
The reader (`dump::RecordReader`) checks every kind, length, ID and range, and charges the
encoded bytes plus the expanded ZERO and SAME lengths against a byte budget, so a small file
cannot make replay allocate an unbounded image. Offline replay maps the captured spans as
shared, host-importable RAM with a region table, as a live run does.

## Bulk surface copies, freshness and draw telemetry

Whole-surface tile/detile resolves one base per 8x8 micro-tile plane and copies
precomputed contiguous runs, including split depth tiles and their bank/slice
rotations. Padding and exact MAP permissions are preserved. No address-mode
support or surface admission is broadened by the bulk path.

Resident draws perform no intermediate target tiling. Every existing feedback,
resize, label/EOP, flip and submit-end boundary still completes and publishes
before releasing the guest. Readback equal to the loaded linear attachment
proves that no target store or retiling is necessary; destination permissions
are still checked. Changed colour publication preserves guest edits observed
since LOAD and writes only coalesced changed 256-byte ranges. This reduces
stores, not publication boundaries; it does not assume the CPU cannot read a
target after a label. Native texture versions remain immutable and invalidate
on the actual backing changes as before.

Shared guest RAM is copied with aligned volatile 64-bit accesses and byte edges;
unchanged cache lines are compared exactly. Fragmented memory tables are fully
validated before a copy starts. Completion scalars retain their separate atomic
release-store path. Untracked RAM has no invented clean generation. Exact
backing generations may skip unchanged pages/resources. Repeated native sample
sites share one T# snapshot within a draw, with a fresh check on each later draw.

`--verbose` enables draw/MAP inventories and detailed refusal catalogues;
otherwise they are gated before formatting. Named refusal counters, errors,
compiler warnings and the S24 per-submit summary lines remain enabled.
`phase=draw_batch` retains its existing fields and adds `tiling_us`, `refresh_us`,
`log_us`, `writeback_us`, `other_us`, `execute_us`, `phase_overlap_us`,
`summary_log_us`, `target_written_bytes` and `unchanged_publications`.
Host conversion, refresh and publication timers exclude Vulkan calls. `other_us`
exposes the execution remainder, including CP/decoder/resource planning and
allocations; `phase_overlap_us` exposes any excess measured sum instead of
hiding it. `log_us` measures execution diagnostics; `summary_log_us` measures
the summary prefix outside execution, excluding the reporting line's own I/O.
Evidence, CPU benchmarks and exact GPU/S24 commands are in
[`t5-bulk-publication.md`](../../docs/research/t5-bulk-publication.md).

## Host compiler caches and runtime shader data

Compiler caches are host implementation details; they never authorize a guest
completion, replace admission checks, or alter label/interrupt ordering.

- Shader modules and complete fixed-function pipeline keys are cached within
  one Vulkan device. The translation key includes reachable code and ordered
  subroutine bodies, launch allocation/mode, active stage I/O and resource
  structural classes. Hashes are followed by equality checks.
- Guest code/fetch addresses, user SGPR values, admitted T#/S# words, texture
  dimensions/pitch, numeric LOD values and checked addressing plans are runtime
  data. Graphics supplies them through push constants/private buffer records
  retained with the draw's ordered uploads. Admission runs at every use; GPU
  descriptor equality, MAP permissions, feedback and fault guards remain active
  on translation/pipeline hits. Formats, coordinate dimensionality, mip expansion
  count and sampler modes that change emitted code remain structural key inputs.
  Addressing classes also key each level's tile footprint and sparse XOR support;
  zero basis terms, unused mip paths and point-filter taps are omitted. Numeric
  coefficients remain runtime data. The software texture unit emits only the
  admitted component conversion and shares exact arithmetic/lookup helpers;
  this does not relax format, fault, feedback or memory-ordering checks.
- **Persistent cache loading/saving is disabled on MoltenVK**, including when
  `OPGPU_PIPELINE_CACHE_DIR` is set. Apple hosts fail closed if driver identification
  is unavailable. The variable is ignored with a diagnostic before any cache
  directory or file access. In-process shader/module/pipeline and empty-initialized
  Vulkan driver caches remain enabled. Other Vulkan drivers may opt into a cache
  directory outside git, with driver/UUID validation as before.
- **MEASURED S24 r13 (2026-10-27):** loading 140,145,694 bytes of MoltenVK cache
  caused 258,033,580 microseconds of device preparation, exhausting the transport
  completion timeout on submit 1. This supersedes earlier persistent-cache
  recommendations for MoltenVK; its MSL cache is not a native pipeline archive.
- Cache diagnostics report field cardinalities and changes on creations;
  fingerprints are telemetry, never cache identities. A submit creating more
  than eight pipelines emits a warning with its context, submit ID and compiler
  time. The warning is not a work budget, refusal or completion condition.
  Each actual pipeline creation also reports stage/module IDs, SPIR-V byte
  sizes/fingerprints and wall time in `vkCreateGraphicsPipelines`. That time
  includes conversion/library/native compilation; it is not isolated Metal time.
  Private MoltenVK shader dumps can supply actual MSL sizes for the same modules.
- The private r10 submit-564 compiler gate distinguishes cold measurement from
  warm compilation. Pass 0 reports the initial cost and warms the system shader
  cache; pass 1 creates a fresh Vulkan device and must create one pipeline per
  distinct key within `OPGPU_MAX_SUBMIT_COMPILE_US` (2,000,000 in the Metal gate).
  Pass 2 reuses pass 1's device and requires zero new pipelines and all draw hits.
  All three passes retain fault, label, interrupt and publication checks. The
  warm timing gate is not replaced by timing an all-hit application-cache pass;
  it does not claim that shaders compile cold within two seconds.

Evidence, structural-key audit, validation limits and exact reruns are recorded
in `docs/research/t5-setup-page.md`, rounds 17–18. No wire-format version changes.

## Hybrid sampled textures (op-xe1.13)

**OWNER DECISION 2026-10-27:** graphics may replace the software texel walk with
native host images for admitted common 2D samples. This changes host execution,
not guest admission or completion. The candidate's Metal pixel and latency gates
remain OPEN; see `docs/research/t5-hybrid-textures.md` for evidence and exact tests.

- Native selection is per instruction/T#/S# pair. The profile supports
  non-array 1D/2D, level zero only, unpacked 8/16-bit UNORM/SNORM/integer and
  16/32-bit float or 32-bit integer formats with Vulkan counterparts, equal
  min/mag point or linear filters, and repeat/mirrored-repeat/edge/border modes.
  Device format features, image limits and at least eight subtexel precision bits
  for linear filtering are required. Float NaNs/infinities/subnormals, other
  number formats, mixed filters, multilevel LOD, loads/queries/comparisons and
  unsupported image/address types retain the software unit with named selection
  counters. Existing admission refusals remain named and are never skipped.
  A 1D resource uses a single-row native 2D image with a fixed host Y coordinate;
  it never consumes a fictitious guest Y or applies the guest sampler's Y mode.
- Native level-zero sampling uses explicit LOD (no implicit derivatives inside
  descriptor/EXEC control flow). Point samples preserve software coordinate
  arithmetic/address mapping and use native image fetch; linear samples use
  native image sampling. Operand/texel-domain finite guards, descriptor equality,
  active-lane guards and T# component selectors remain. Numeric addresses,
  dimensions, pitch, SGPRs and LOD remain runtime data. The pixel gate is the
  chapter-15 accepted maximum one-LSB filtering difference, not an unchecked
  equivalence claim.
- CPU upload uses the admitted opgpu-tiling layout. One/two-component formats
  expand to RGBA before upload so border replacement also covers missing
  components; image views use identity swizzles and T# selectors run afterward.
  An immutable image version is cached by context, complete T#, physical spans
  and backing generations. Unknown generations require byte comparison.
  Descriptor/sampler sets use one combined-image-sampler binding per distinct
  admitted pair, up to 16 per stage; the full pipeline key includes both stage
  layout counts and generated shader words. No guest bytes enter a disk cache.
- Discovery checks resident aliases before native snapshots. Feedback, aliasing
  samples, target replacement and guest-observable sync still complete and
  publish earlier work first. Guest writes and our own publication invalidate
  the same backing generations. Prepared draws retain immutable images,
  samplers, descriptor pools and staging through confirmed GPU completion;
  canceled work leaves its image upload pending. Pending texture bytes count
  once per image toward the existing batch limit. Nothing writes guest memory
  after its releasing label or interrupt.
- Texture phase counters report detiles, generation/byte hits, fallback reasons,
  host image creations/hits, descriptor sets and staged upload bytes. The existing
  statically addressed VGPRs/SGPRs remain independent scalars on every backend,
  including MoltenVK. Never dynamically index a whole register file to inhibit
  promotion, including as a compiler-error retry. Relative register addressing
  retains its explicit selection semantics. In-process compiler caches stay
  enabled and MoltenVK persistence stays disabled.

## Bounded mirror refresh

The shader mirror retains the existing readable-MAP layout, 256 MiB budget,
40-bit walk and exact byte permissions. Before each draw its host read plan
covers reachable code/fetch programs, scalar loads and descriptor tables, every
proven V# allocation and T# surface, active indices and colour/depth attachments.
Scalar facts propagate through forward CFG joins and known fetch calls. Adjacent
`s_add_u32`/`s_addc_u32` pairs preserve exact pointer carry; MOVK invalidates only
its actual destination width. Descriptor memory is reread at the ordered use
point, even when shader code and pipeline translations are cached.

Only MAP pieces intersecting a complete proven set are refreshed. Unknown
descriptors, scalar addresses/offsets, unbounded vector offsets, swizzles not
bounded by this analysis, relative addressing, loops or analysis/call limits
select a named, counted **full readable-MAP refresh**, and execution continues
through the existing fault/completion path. A read-plan limit never skips a
draw or synthesizes completion. GPU address and descriptor checks remain intact.
CP root IB acquisition, index reads, host target loads and descriptor discovery
retain their existing MAP reads and publication dependencies.

Selected pieces use exact backing generations when available. With untracked
live RAM, each selected piece is freshly compared using volatile cache-line
reads; equal bytes need no copy/upload. There is no inferred clean epoch from
an absent DIRTY event, submit number, fence or unchanged descriptor. Newly
selected pieces are loaded even at an unchanged global revision; partial
refresh cannot advance the revision claiming that every MAP piece is current.
Layout/permission changes rebuild metadata and retain launch-tail invalidation.
Own writeback and feedback publication invalidate/refresh the same data before
later sampling, and all writes remain before their releasing label/interrupt.

Draw-phase counters report actual mirror guest bytes refreshed/reused, pieces
checked/changed, bounded/full refresh attempts (including retries) and cumulative
named full-refresh reasons. Metadata construction is not guest data read traffic.
Evidence, correctness tests and deferred guest/QEMU dirty tracking proposals:
`docs/research/t5-bounded-mirror.md`. No dirty-tracking transport/kernel change
is implemented by this optimization.

## Resolved buffer reads and fault publication

Graphics may accelerate V#/SMRD reads using host-resolved contiguous readable
mirror spans. A fixed per-stage private table, indexed by base SGPR slot, contains
guest start, exclusive four-byte-access limit and mirror offset. CPU scalar facts
are best-effort hints; the actual GPU VA must pass the span check. Unknown bases,
holes, protected words, addresses outside that span and resident-target feedback
retain the exact shared 40-bit page walk and byte-coverage checks. No invalid
descriptor, resource OOB behavior, mapped-memory fault or named refusal changes.
Guest descriptor words, addresses, stride and swizzle remain runtime data.

Range tables are snapshotted with ordered draw uploads and loaded once per used
slot before guest shader execution. Spans are clipped around dirty target aliases;
accesses crossing those boundaries take the feedback path and publish/retry as
before. Table contents never specialize a pipeline or authorize guest completion.
Statically typed 32-bit component reads combine descriptor bounds, wrapped or
swizzled offset, resolved address/fallback, witness and guarded load in one shared
operation. An unmapped access returns a fault indication and the caller stops
before using its value. Dynamic and narrow formats retain their exact conversions,
two-word all-or-nothing checks and witnesses; SMRD retains its scalar OOB policy.

Dirty render-target aliases are resolved on the host into private sparse feedback
metadata, snapshotted with each draw's ordered heap uploads. Push bytes 48..55
hold its root (zero when clean); bytes 56..59 are reserved. L1 indexes VA[39:26],
L2 indexes VA[25:14]; an L2 entry is zero for clean, 1 for all aligned words dirty,
or a pointer to a 512-byte bitmap (one bit per aligned four-byte read). Any dirty
byte marks its word, preserving the exact former interval-overlap test. The shader
uses a fixed number of loads/comparisons, with no range scan or alias-count limit.
The normal MAP permissions/byte coverage and named feedback publish/retry remain
mandatory. Metadata is outside the guest mirror and never grants read permission.
Private uploads retain batch ownership until completion; nothing of earlier work
becomes guest-visible after its releasing label or interrupt.

Straight-line single-block fetch subroutines inline without a synthetic once-loop;
the runtime return-address and wave-fault checks remain. Conditional returns and
real guest loops retain their existing structured lowering.

Fault/refusal bits accumulate in invocation-private state. Fatal recording occurs
only on the stopping branch. All guest normal/fault returns converge on the host
invocation epilogue: one conditional publication after all VS coefficient-corner
executions, or before the PS return/discard selection. No successful invocation
performs a publication atomic; no invocation publishes more than once. Wave checks
retain atomic reads and include the local fatal mask so a subsequent corner cannot
loop before that invocation publishes. Marks become visible before invocation exit.
Guest writeback and releasing labels/interrupts retain their previous ordering.

Float helpers share complete operations, including MODE input/output and NaN
policy, rather than repeating these expressions around every call site. MODE 192
needs no integer denormal arithmetic, but S21 measured different Metal NaN payload
and signed-zero behavior: those repairs remain. Native FAdd/FMul retain
NoContraction; this is not permission to relax GCN arithmetic.
Denormal flushing tests the exponent alone: both signed zeros already equal
their sign bit. Native add/mul cores' signed-zero repair also flushes their
result, so complete native binary/mad helpers apply NaN selection without a
second output flush. Equal-magnitude addition uses the AND of operand signs
(opposite signs cancel to +0; -0 + -0 stays -0); unequal magnitudes use the
larger operand's sign. Other MODE/NaN policies retain their existing rules.

Flat buffer descriptor bounds use guarded u32 subtraction, equivalent to
`u64(off) + u64(len) <= saturating_sub(u64(records), u64(soffset))` even when
the sum would overflow u32 or the length is zero. Guest VA calculation, byte
coverage, resolved-span bounds, fallback walks and named faults are unchanged.
CPU regressions execute these emitted predicates/FP repairs against independent
wide-arithmetic oracles, including the S21 host zero/NaN deviations.

Shared SPIR-V memory/conversion/range helpers use `DontInline`, never `Inline`.
**OPEN driver constraint:** the installed SPIRV-Cross MSL backend nevertheless
emits `always_inline` for every helper; a non-inlined Metal fallback is not
established by the SPIR-V hint. The profiler reports actual MSL qualifiers and
one publication atomic site. Evidence, native timing gates and the supervisor's
possible vendor amendment are in `docs/research/t5-hybrid-textures.md`.
`tests/tools/metal_pipeline_timing.m` is a standalone host diagnostic outside
product builds: source/metallib library creation, function retrieval and linked
pipeline creation are timed separately. MoltenVK per-activity diagnosis uses
performance tracking, info logging and immediate activity style **1**; style 2
reports only at device teardown. These measurements do not alter runtime math,
cache policy or completion ordering.

## Open points (S11 → S01, S02, S03, S10)

- `MAP.backing` per transport (vhost-user memory region + offset; bare metal: physical pages).
- Whether CPU-dirty tracking is kernel-side (`DIRTY`) or runtime-side (write protection on its
  view) — S10.
- The direct-memory mapping export (S02 settled the mechanism; the `MAP` stream from `gc` is M5).
  The submit ioctl (S01) and equeue delivery (S03) are settled and reflected above.
- **Identity mapping (S11).** unemups4's executor and Vulkan backend read process memory at the
  process's own VAs. In a separate runtime process that means mirroring every `MAP` at the same VA.
  That is impossible in general: on macOS arm64 everything below 4 GiB is `__PAGEZERO` (Sony
  executables load at 0x400000), and the host's own libraries sit at randomised addresses that can
  collide with Sony VAs. The runtime must read through a translation interface (`MAP` VA → backing
  offset); the replayer prototype mirrors only because it chooses a dump base that is free.
- **SUBMIT shape (S11 → v1).** v1 carries every IB pair in order; the executor ported from
  unemups4 consumes one DCB and one CCB range per submit and follows `INDIRECT_BUFFER` only on
  compute rings today, so the runtime must loop over the list and follow `IT_INDIRECT_BUFFER` on the
  graphics ring (mesa-ps4 flattens chains, chapter 09) before longer lists can execute.
- **Labels (S11).** The runtime writes the label itself (it has the mapping) and reports `LABEL`.
  unemups4 today withholds labels by default behind a per-game policy; the runtime must write them
  at completion.
- **Display (S11).** `VIDEOOUT_REGISTER` is required before a flip can present: the backend recognises
  a render target as scan-out by its base address matching a registered buffer.

## Changes from draft 0

- Header: `version` is 1; the "replies echo it in `ref`" of draft 0 is gone — a reply carries its
  request's `seq` in `seq` (what the opgpu transport always did).
- New header rules: malformed messages, sequence numbers, at-least-once delivery with a 64-entry
  deduplication window, and the dead-transport behaviour (`ENXIO`, reset; the GPU exception event
  and `HELLO` are M5).
- `SUBMIT`: the ordered list of IB packets (any number of CCB/DCB pairs, 1…128), a `u64 flip_token`
  in place of `flags` bit 0; `flags` reserved.
- `FLIP`: `u32 flip_mode`; `buffer_index` 0xffffffff blanks; `submit_id` 0 for an immediate flip.
- `MAP`: `attr` bits 12–15 name the region kind (process memory, `/dev/dce` label area, doorbell
  page).
- New `QUEUE_MAP` (0x32), `DOORBELL` (0x33) and `QUEUE_UNMAP` (0x34).
  (Review 3 amendment 2026-12-08: DOORBELL carries the acquired pointer paired with MAP sync.)
  (Amended 2026-12-08: `QUEUE_MAP` carries the doorbell word's VA, not a page offset.)
- `LABEL`: `u32 int_sel`.
- 0x51 renamed `SUBMIT_COMPLETE`.
- `ERROR`: code table.


## Imported shared RAM and private draw preparation (op-xe1.17)

The wire protocol and MAP permissions are unchanged. Host import is an optional
backend optimization admitted only by the documented macOS Apple Silicon MoltenVK
shared-MTLBuffer alias contract: macOS aarch64, driverID MOLTENVK, Apple vendor ID
0x106b, INTEGRATED_GPU, external-host import support and compatible HOST_VISIBLE |
HOST_COHERENT memory. Startup records the detected contract. Every supported
startup must pass a production two-MAP_SHARED-alias CPU/GPU read/write probe;
probe errors fail validation/startup, while unsupported hardware uses mirrors.
Vulkan HOST_COHERENT alone does not guarantee coherence of the original host
pointer or a separate guest mapping. See [the platform contract and Apple/MoltenVK
sources](../../docs/research/t5-host-import.md#supported-shared-alias-platform-contract).

Private attachment LOAD snapshots and results preserve valid-prefix recovery.
At an existing publication boundary, compute publication inside the draw command
buffer is predicated on clear GPU draw statuses. MAP/backing/publication permission
checks still apply. The runtime waits for completion before scalar label release,
interrupt, flip, readback or submit completion. A bad speculative suffix publishes
no invalid output; recovery restores the original LOAD/input snapshots and commits
only the valid prefix. Colour publication retains byte-wise CPU-wins merging;
depth retains unchanged-plane suppression. Held depth is a host-read dependency
even when a refused handoff consumer left no resident colour target.

**ASSUMED retail timing:** the intended retail obligation is visibility after the
releasing EOP/cache completion. No established retail guarantee here requires
render-target bytes to remain invisible before that label. A guest that reads only
after observing release cannot distinguish earlier bytes; behavior of a guest
polling those bytes before release has not been established. This is an explicit
unverified retail timing assumption, with the proposed authored PS4 console probe
in [the ordering note](../../docs/research/t5-host-import.md#ordering-and-publication).
It must not be promoted to a measured GCN guarantee.

Fragmented imported views are bounded to 1024 allocations and 16 MiB of logical
translation metadata between retirements. At completed submit boundaries, eligible
views and cached descriptors/keys are retired together after every GPU use and
recovery fence. Epoch checks reject stale view handles. Budget/allocation failure
uses the mirror path, including CPU publication from the original private baseline
when a destination import cannot be allocated after LOAD. Physical imported
windows retain device-lifetime ownership.

Large admitted draws can precompute private vertex exports once per expanded
vertex invocation and load their unchanged u32 bits in the existing graphics
coefficient wrapper. Compatible consecutive resident draws can share a render
pass while retaining graphics order, private status/launch storage and original
LOAD/upload snapshots. A real input write or attachment change ends a group;
valid-prefix recovery rebuilds groups for the actual prefix. Neither optimization
creates a visibility or release boundary. Graphics and compute pipeline cache hits
are counted separately; measured warm submits must create no pipelines of either
kind. Mechanism, exactness argument, fault handling and GPU validation limits:
[t5-vertex-prepass-render-pass.md](../../docs/research/t5-vertex-prepass-render-pass.md).

### CPU scanout and focus (op-hdt.16)

CPU-readable direct/flexible display surfaces may be exported read-only to
scanout even without Sony GPU-read protection. The kernel holds their pages
and VM object through MAP retirement, uses the existing VM mutation gate and
confirmed UNMAP before release, and quarantines unconfirmed revocations.
Surface extents are bounded to 128 MiB, aggregate context exports to 1 GiB.
UNREGISTER precedes UNMAP; shared aliases re-export before their next use.

`VIDEOOUT_POLICY` is an **ASSUMED** adapter policy derived from SysCore's HID
application focus (selector 3, primary PIDs). The first focused title-profile
image with registered buffers wins; lowest port, then context breaks ties.
Other flips still complete. Without a focused title port, the kernel selects
an active registered system port, preferring output 1 (the observed
GnmCompositor/ShellUI composition path) over auxiliary output 0, then the
lowest context. This preference and using the existing title-profile boundary
as the game-category proxy are ASSUMED. With no system port, selected_ctx 0
keeps title ports ineligible.
Clients which send no policy retain the prior observation behavior. A changed
policy cancels queued observations and drains RAM reads; context destruction,
last-buffer unregister, reset and queue stop discard the corresponding policy.
The kernel recomputes policy before every actual flip, including EOP flips.
This is not a claim about retail display composition or HID input arbitration.
