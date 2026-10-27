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
  doorbell page, which the runtime watches (no message per dispatch).
- **Completion** flows back as **fence** messages: a label write the PM4 asked for (`LABEL`, with
  the end-of-pipe interrupt selector) and the end of a submit (`SUBMIT_COMPLETE`). The runtime writes
  labels into process memory itself and *also* reports them, so the kernel can raise the equeue
  event (chapter 06) when the PM4 asked for an interrupt.
- **Display**: VideoOut buffers are registered once; a **flip** names one of them, or −1 (blank).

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
| 0x30 | `SUBMIT` | `u32 ctx, u32 queue, u64 submit_id, u64 flip_token, u32 flags, u32 count, {u64 va, u32 dwords, u32 kind}[count]` | the IB packets in the order libSceGnmDriver gave them (CCB before its DCB); `kind` 0 DCB (`IT_INDIRECT_BUFFER`), 1 CCB (`IT_INDIRECT_BUFFER_CONST`); `dwords` 1…2^20−1; `count` 1…128; `queue` must be 0 (the graphics queue; compute work goes through `QUEUE_MAP` rings, any other value is `BAD_MESSAGE`); `flip_token` 0 = no flip, otherwise the token `/dev/dce` issued for the EOP flip this submit ends with; `flags` reserved, 0. `length` = 32 + 16 × `count` |
| 0x31 | `FLIP` | `u32 ctx, u32 videoout, u32 buffer_index, u32 flip_mode, u64 flip_arg, u64 submit_id` | present `buffer_index` once `submit_id` completes (0 = now, a plain `sceVideoOutSubmitFlip`); `buffer_index` 0xffffffff blanks the output; `flip_mode` 1…6 as `sceVideoOutSubmitFlip` passes it (vsync, hsync, immediate, …) |
| 0x32 | `QUEUE_MAP` | `u32 ctx, u32 queue, u32 pipe, u32 slot, u32 priority, u32 ring_log2, u64 ring_va, u64 rptr_va, u64 doorbell_offset` | a compute ring (`sceGnmMapComputeQueue[WithPriority]`, S01): `ring_va` is `2^ring_log2` bytes in a GPU-RW mapping, `rptr_va` the read pointer the runtime updates, `doorbell_offset` the word in the doorbell page the process writes the new write pointer to; `queue` 1…63; `ring_log2` 4…40 (at least one 16-byte packet, at most the 40-bit GPU address space); values outside are `BAD_MESSAGE` |
| 0x34 | `QUEUE_UNMAP` | `u32 ctx, u32 queue` | the runtime stops watching the ring; work in it is abandoned |
| 0x40 | `VIDEOOUT_REGISTER` | `u32 ctx, u32 videoout, u32 index, u64 va, u32 width, u32 height, u32 pitch, u32 format, u32 tiling` | `sceVideoOutRegisterBuffers` |

0x33 is reserved for `DOORBELL {u32 ctx, u32 queue, u32 wptr}`, should the kernel ever have to
trap doorbell writes instead of sharing the page (S01 §6, ASSUMED unnecessary).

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
- New `QUEUE_MAP` (0x32) and `QUEUE_UNMAP` (0x34); 0x33 reserved for a trapped `DOORBELL`.
- `LABEL`: `u32 int_sel`.
- 0x51 renamed `SUBMIT_COMPLETE`.
- `ERROR`: code table.

