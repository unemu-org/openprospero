# OpenProspero GPU device protocol — draft 0 (S11)

One protocol between the kernel's GPU driver (`sys/compat/orbis/dev/gc`, chapter 09) and the GPU
runtime (`opgpu`). The same messages travel over virtio/vhost-user in QEMU (M5), a local channel on
bare metal (M8), and a **dump file** for the replayer (F4, `opgpu-replay`). One specification, three
transports. Status: draft 0, written in S11 from what unemups4's GPU code consumes; nothing here is
measured on a console.

## Model

- A **context** is one Sony process using the GPU. It owns an address space (the process's virtual
  addresses — GPU and CPU see the same VAs on PS4, chapter 09) and a set of queues.
- **Memory** reaches the runtime as **mappings**: a VA range of the process, backed by pages the
  runtime can access (shared memory in QEMU, the same physical pages on bare metal, page images in a
  dump). The kernel decides what is mapped; the runtime never sees memory that is not GPU-visible.
- **Work** is a **submit**: a list of indirect buffers (VA + size in dwords) on one queue, plus the
  flip that may follow it. The kernel does not parse PM4 (chapter 09).
- **Completion** flows back as **fence** messages (a label write the PM4 asked for, and a
  submit-done boundary). The runtime writes labels into process memory itself (it has the mapping)
  and *also* reports them, so the kernel can raise the equeue event (chapter 06).
- **Display**: VideoOut buffers are registered once; a **flip** names one of them.

All integers little-endian. Every message starts with the same header.

```
struct Header {          // 16 bytes
    u32 magic;           // 'OPGP' = 0x5047504f
    u16 version;         // protocol version, 0 for this draft
    u16 type;            // MessageType
    u32 length;          // bytes after the header
    u32 seq;             // sender's sequence number (replies echo it in `ref`)
}
```

## Messages: kernel → runtime

| type | name | body | notes |
|---|---|---|---|
| 0x01 | `HELLO` | `u16 min_version, u16 max_version, u32 features` | first message; runtime answers `HELLO_ACK` |
| 0x03 | `PING` | `u64 payload` | transport check and latency probe (op-5ry.33); the runtime answers `PONG` with the same `seq` and `payload`. On virtio: one readable descriptor with the request, one writable descriptor of at least 24 bytes for the reply |
| 0x05 | `SUM_SHM` | `u64 offset, u64 len` | transport check (op-5ry.34): the runtime sums `len` bytes as u64 words at `offset` of the shared-memory region (virtio BAR 4) and answers `SUM_SHM_ACK`. Requests and replies on virtio are 32 bytes (header + two u64) |
| 0x07 | `SUM_RAM` | `u64 gpa, u64 len` | the same over guest RAM by guest-physical address; answers `SUM_RAM_ACK` |
| 0x10 | `CONTEXT_CREATE` | `u32 ctx, u32 pid, u32 platform (0 = Orbis/GNM, 1 = Prospero/AGC)` | one per process that opens the GPU device |
| 0x11 | `CONTEXT_DESTROY` | `u32 ctx` | after this the runtime drops every mapping and resource of `ctx` |
| 0x20 | `MAP` | `u32 ctx, u64 va, u64 size, u32 attr, u32 backing, u64 backing_offset` | `attr`: bit 0 CPU-R, 1 CPU-W, 2 CPU-X, 4 GPU-R, 5 GPU-W (Sony prot 0x10/0x20), 8–11 memory type (WB_ONION, WC_GARLIC, …). `backing` names the shared region (transport-specific; in a dump: the page-image section) |
| 0x21 | `UNMAP` | `u32 ctx, u64 va, u64 size` | the runtime stops using the range; cached resources over it are invalid |
| 0x22 | `ATTR` | `u32 ctx, u64 va, u64 size, u32 attr` | protection or memory-type change (mprotect/mtypeprotect) |
| 0x23 | `DIRTY` | `u32 ctx, u32 count, {u64 va, u64 size}[count]` | CPU writes since the last submit (S10 decides whether the kernel or the runtime detects them) |
| 0x30 | `SUBMIT` | `u32 ctx, u32 queue, u64 submit_id, u32 flags, u32 ib_count, {u64 va, u32 dwords, u32 kind}[ib_count]` | `kind`: 0 DCB, 1 CCB; `queue`: 0 graphics, 1+ compute rings; `flags` bit 0: a flip follows |
| 0x31 | `FLIP` | `u32 ctx, u32 videoout, u32 buffer_index, u64 flip_arg, u64 submit_id` | present `buffer_index` after `submit_id` completes |
| 0x40 | `VIDEOOUT_REGISTER` | `u32 ctx, u32 videoout, u32 index, u64 va, u32 width, u32 height, u32 pitch, u32 format, u32 tiling` | `sceVideoOutRegisterBuffers` |

## Messages: runtime → kernel

| type | name | body | notes |
|---|---|---|---|
| 0x02 | `HELLO_ACK` | `u16 version, u32 features` | chosen version |
| 0x04 | `PONG` | `u64 payload` | reply to `PING`: same `seq`, same `payload` |
| 0x06 | `SUM_SHM_ACK` | `u64 sum` | reply to `SUM_SHM` (op-5ry.34) |
| 0x08 | `SUM_RAM_ACK` | `u64 sum` | reply to `SUM_RAM` (op-5ry.34) |
| 0x50 | `LABEL` | `u32 ctx, u64 va, u64 value, u32 width` | a PM4 label/fence write (EOP 8 bytes, EOS 4 bytes) — already written to memory by the runtime |
| 0x51 | `SUBMIT_DONE` | `u32 ctx, u64 submit_id` | the submit's work is complete (`sceGnmSubmitDone` boundary, equeue GPU event) |
| 0x52 | `FLIP_DONE` | `u32 ctx, u32 videoout, u32 buffer_index, u64 flip_arg` | VideoOut flip event (equeue) |
| 0x5f | `ERROR` | `u32 ctx, u64 submit_id, u32 code, char text[]` | a submit the runtime could not execute (bad packet, unmapped VA) — the kernel logs it (chapter 10) |

## Dump files (F4)

A dump is the message stream as the runtime would receive it, plus the page images `MAP` refers to.

```
DumpHeader { char magic[8] = "OPGPDUMP"; u32 version = 0; u32 flags; }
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
- The exact submit ioctl and what it carries (S01), the direct-memory mapping export (S02), equeue
  delivery (S03).
- **Identity mapping (S11).** unemups4's executor and Vulkan backend read process memory at the
  process's own VAs. In a separate runtime process that means mirroring every `MAP` at the same VA.
  That is impossible in general: on macOS arm64 everything below 4 GiB is `__PAGEZERO` (Sony
  executables load at 0x400000), and the host's own libraries sit at randomised addresses that can
  collide with Sony VAs. The runtime must read through a translation interface (`MAP` VA → backing
  offset); the replayer prototype mirrors only because it chooses a dump base that is free.
- **SUBMIT shape (S11).** The executor consumes one DCB and one CCB range per submit; it follows
  `INDIRECT_BUFFER` only on compute rings today. `SUBMIT.ibs` therefore carries at most one `kind 0`
  and one `kind 1` IB in draft 0. A list of chained graphics IBs needs the runtime to follow
  `IT_INDIRECT_BUFFER` on the graphics ring (mesa-ps4 flattens chains, chapter 09).
- **Labels (S11).** The runtime writes the label itself (it has the mapping) and reports `LABEL`.
  unemups4 today withholds labels by default behind a per-game policy; the runtime must write them
  at completion.
- **Display (S11).** `VIDEOOUT_REGISTER` is required before a flip can present: the backend recognises
  a render target as scan-out by its base address matching a registered buffer.
