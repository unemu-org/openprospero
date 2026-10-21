# S01: GPU device and VideoOut on PS4 11.00

Spike `op-5ry.5`. Date: 2026-10-17. Mac (M5 Pro), no console. Branch `spike/s01` from `020b36a`.

Markers:

- **MEASURED**: counted on files (DCB dumps from the console, the ATL-88 summary) or a recorded
  run on the console;
- **READ**: read in the local disassembly of the 11.00 libraries or in the sources (mesa-ps4);
- **ASSUMED**: a conclusion that has not been checked.

Sources: `libSceGnmDriver.sprx`, `libSceVideoOut.sprx` and `libkernel.sprx` from
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`. I made the disassembly locally
(`llvm-objdump` on the text segment, file offset = address + 0x4000). The addresses below are virtual
addresses of the given library and serve only as references. There is no Sony code or bytes here, only a
description of the behavior in our own words. ATL-88 summary, stage 1:
`~/src/orbkit-dev/obj/atl88-summary` (orbdata `e003052`).

## Summary

**The kernel interprets PM4 partially.** It receives from userspace an array of 4-word
`INDIRECT_BUFFER` (0x3F, DCB) and `INDIRECT_BUFFER_CONST` (0x33, CCB) packets. The packets are built by
libSceGnmDriver on the stack, at every submit (READ). The kernel does not receive the contents of the DCB and
does not need to read them. Userspace finishes the stream:

- `EVENT_WRITE_EOP` with an interrupt is in the DCB from libSceGnm (MEASURED on console dumps);
- the flip and the flip label are written by libSceGnmDriver in place of a reserved `NOP` before the submit
  (READ, consistent with the dumps).

The compute queues of the kernel are bypassed altogether: userspace writes the ring and rings the doorbell
through a page mapped from `/dev/gc` (READ).

What follows for `gc`: it must decode and validate the IB packets (header, address, size, undefined bits),
not the stream. The sentence from chapter 09 "The kernel does not interpret PM4" is almost true. The
clarification is in point 7.

**Protocol change: yes, a small one for graphics, a new one for compute and VideoOut.**

- `SUBMIT` receives the list of CCB/DCB pairs in the order of userspace and a flip token.
- `FLIP` receives `flip_mode` and index −1 (blanking).
- `MAP` must cover the shared area of `/dev/dce`, because the flip labels live there.
- `QUEUE_MAP`/`QUEUE_UNMAP` are added for compute, and the doorbell page as shared memory.
- `LABEL` receives a field saying whether EOP requested an interrupt.

Details in point 6.

## 1. Devices

| Device | Who opens it | How | What for |
|---|---|---|---|
| `/dev/gc` | libSceGnmDriver, call sites 0x555e, 0x56ea, 0x578d, 0x63fc | `open("/dev/gc", O_RDWR)`, fd in global 0x100dc (READ) | submits, compute queues, doorbells, GPU state |
| `/dev/dce` | libSceVideoOut, sub_28f0 (call site 0x2906, via sub_2a70) | `O_RDWR`, once per process; fd in 0x1c034, copy in port +0x430 (READ) | output ports, buffers, flip, status, shared label area |
| `/dev/dipsw` | libSceVideoOut | ioctl 0x40048806…0x40088809 (READ) | configuration switches (debug), outside the image path |
| `/dev/dmem%d` | libkernel (`sceKernelAllocateDirectMemory` 0x175d0) | opened once, fd in 0x58038 (READ) | direct memory allocation, ioctl 0xc0288001 |

I give the paths as READ: they are strings at a `lea` before the `open` call. ATL-88 stage 3 (device paths,
op-5ry.41) does not have them yet.

Mappings from `/dev/gc` (READ):

- `mmap(0xfe0200000, 0x4000, prot 0x22, MAP_SHARED, gc, 0)`, name "SceGnmDingDong", address in
  0x10500. This is the doorbell page (point 4).
- Debug area 0x80000 through `sceKernelMapNamedSystemFlexibleMemory` ("SceGnmGpuInfo"/
  "SceGnmDumpArea", process property "Sce.Debug:Gnm"). This is not the image path.

Mapping from `/dev/dce` (READ, sub_580 and 0xae37):

- `mmap(0, size, prot 0x33, MAP_SHARED, dce, offset)`. `offset` and `size` are given by subcommand 9
  of request 0xc0308203 (or, for another kind of port, the ioctl 0xc0588212 reply at +0x8/+0x10).
- prot 0x33 is CPU RW and GPU RW. The base goes to port +0x428.
- The flip labels live there: `sceVideoOutGetBufferLabelAddress` returns an address in this area, and
  subcommand 0x1f registers the base + 0xa0 (ASSUMED: this is the address of the labels).

## 2. Ioctls by export

The ATL-88 summary assigns only one ioctl (0xc030811e) to libSceGnmDriver, and none to libSceVideoOut
(MEASURED in the summary). Both libraries call `ioctl` through the PLT, outside the reach of
stage 1. The tables below are therefore from the disassembly (READ): a constant in `%esi` before `call ioctl`, and
a wrapper that sends it. The direction follows from FreeBSD encoding (`sys/ioccom.h`): 0xc0 = IN/OUT, 0x40 = OUT
(`IOC_OUT`, kernel → userspace), 0x80 = IN (`IOC_IN`, userspace → kernel). Correction from S02; the first version
of this note had the directions reversed. The size is bits 16–28.

### 2.1 libSceGnmDriver → `/dev/gc` (group 0x81)

| Group | Export(s) | Ioctl | Size | Argument |
|---|---|---|---|---|
| submit | `sceGnmSubmitCommandBuffers[ForWorkload]` (0x11b0 → 0xf80 → sub_8b0) | 0xc0108102 | 16 | `{u32 queue, u32 count, u64 packets}`; `packets` is a userspace pointer to `count` × 16 B IB packets |
| submit + flip | `sceGnmSubmitAndFlipCommandBuffers[ForWorkload]` (0x1410 → sub_cb0, sub_8b0) | 0xc020810c | 32 | `{u32 queue, u32 count, u64 packets, u64 flip_token, u32 0, u32 pad}` |
| before submit | kinds 5 and 6 in sub_8b0, `sceGnmRequestFlipAndSubmitDone[ForWorkload]` | 0xc0088101 | 8 | `{u32 x, u32 0}`; `x` from sub_3860, which always returns 0 |
| done / wait | `sceGnmSubmitDone` (0x1720) | 0xc0048116, then 0xc004811d | 4 | `u32 0`; the second gets a flag byte |
| done / wait | every submit, when `*(*0x100e8) != 0` (`sceGnmAreSubmitsAllowed` reads the same word) | 0xc0048117 (sub_6250) | 4 | waits until submits are allowed |
| flush | `sceGnmFlushGarlic` | 0xc0048114 | 4 | `u32 0` |
| map compute queue | `sceGnmMapComputeQueue` | 0xc030810d (sub_5a30) | 48 | pipe, queue, VA of the ring, VA of the read pointer, doorbell base, log2 of the ring size |
| map compute queue | `sceGnmMapComputeQueueWithPriority` | 0xc030811a | 48 | as above + priority |
| map compute queue | `sceGnmUnmapComputeQueue` | 0xc00c810e | 12 | pipe, queue |
| ding-dong | `sceGnmDingDong` | none (write to the doorbell page); in debug mode 0xc010811c | 16 | point 4 |
| state | sub_59c0 (from sub_3c10) | 0xc010810b | 16 | output, 16 B (buffer pre-filled with 0xff) |
| other | `sceGnmSetWaveLimitMultipliers` | 0xc030811e | 48 | the only one in ATL-88 (MEASURED) |
| other | Tca units | 0xc004811f | 4 | |
| other | MipStats | 0xc0848119 | 132 | |
| other | only through tables of function pointers | 0xc0088109, 0xc104810f, 0xc00c8110, 0xc0088111, 0xc0048113, 0xc0048115, 0xc008811b, 0xc0048118, 0xc0108120, 0xc018810a | | not assigned to an export |
| events | `sceGnmAddEqEvent` / `DeleteEqEvent` | no ioctl, `kevent` on the process queue | | point 5 |

### 2.2 libSceVideoOut → `/dev/dce`

VideoOut calls port operations through a plugin table. The table is under port→+8, static base
0x17fc8, entries from 0x18000 (READ):

| Slot | Function | Export | Ioctl |
|---|---|---|---|
| +0x38 | 0x580 | `sceVideoOutOpen` | 0xc0308203 subcommands 0 (open), 9 (area), 0x1f (label registration) + `mmap` |
| +0x50 | 0x1040 | `sceVideoOutRegisterBuffers` | 0xc0308207, 0xc0308206, 0xc0308203 |
| +0x60 | 0x1330 | `sceVideoOutSubmitFlip` | 0xc0488204 (sub_7770), without EOP |
| +0x68 | 0x1430 | `sceVideoOutSubmitEopFlip` (called by GnmDriver) | 0xc0488204 with EOP |
| +0x70 | 0x1550 | `sceVideoOutGetFlipStatus` | 0xc0308203 subcommand 0xa |
| +0x90 | 0x1970 | `sceVideoOutGetResolutionStatus` | 0xc0308203 |
| — | 0xae37 and three other places | `sceVideoOutOpen` (another kind of port) | 0xc0588212, 88 B, then `mmap` |
| — | | `sceVideoOutAddFlipEvent` / `AddVblankEvent` | no ioctl, `kevent` |
| — | | color conversion state / event / CRC / coredump | 0xc0188213, 0x80088209, 0x80288208, 0x40808214 |

Layouts (READ):

**0xc0308203, DCE request (48 B):** `{u32 subcmd, u32 pad, u64 handle, u64 a, u64 b, u64 c,
u64 d}`.

- Subcommand 0: open the port. `handle` = 0, `a` = the argument from `sceVideoOutOpen` (port kind/index),
  `b` = 0, `c` = pointer to the output handle (port +0x438).
- Subcommand 9: `a` = &offset, `b` = &size of the shared area.
- Subcommand 0xa: flip status. `a` = buffer, `b` = 0x48. The buffer contains `flipArg` (+0x00),
  the process counter and time (+0x10), tsc (+0x20), the current buffer (+0x28), `gcQueueNum` (+0x30)
  and the tsc of the submit (+0x38). `flipPendingNum` is the sum of u32 from +0x2c, +0x30 and +0x34.
- Subcommand 0x1f: `a` = 0xc, `b` = base of the area + 0xa0.

**0xc0488204, flip (72 B, sub_7770):**

| Offset | Field |
|---|---|
| +0x00 | u64 port handle |
| +0x08 | u64 buffer index (sign-extended; −1 = blanking) |
| +0x10 | u32 `flipMode` (1…6) |
| +0x18 | u64 `flipArg` |
| +0x20 | u64 0 |
| +0x28 | u32 EOP flag (EOP pointer ≠ NULL) |
| +0x30 | u64 EOP pointer (the token for GnmDriver comes back here) |
| +0x38 | u64 0 |
| +0x40 | u64 pointer to the 16 B output status |

Status code: 0x58 = accepted, 0x23 = queue full (→ 0x80290012); 1 and 0xe are also compared.

**0xc0308206, buffer registration (48 B, 0x72c1):** `{u64 handle, u32 start_index, u32
count/attribute, u64 address array, u64 attribute pointer, u32 flag, u32 0}`.

**0xc0308207, buffer attribute (48 B, 0x6a71):** handle, then the bytes and fields of the attribute (format, tiling,
sizes) and a −1 field. The exact roles of the fields are open (point 8).

**0xc0588212 (88 B):** zeroed, +0x04 = u32 from `sceVideoOutOpen`. Reply: +0x08 is the `mmap`
offset, +0x10 the size.

### 2.3 libkernel (only the paths used above)

- `sceKernelAllocateDirectMemory` (0x175d0): ioctl 0xc0288001 on `/dev/dmem%d`, `{u64 start
  (output: physical address), u64 end, u64 len, u64 align, u32 memType}` (READ). 0xc0288011 is a
  variant next to it.
- `sceKernelMapNamedDirectMemory` reaches syscalls 588 and 601 (MEASURED in ATL-88).
- `open`/`ioctl`/`mmap`/`kevent` are the ordinary syscalls 5/54/477/363.

## 3. Submit: what the kernel receives exactly

sub_8b0 (READ):

1. For each buffer it builds on the stack (`alloca`, 16 B per packet, 2 packets per CCB pair)
   an IB packet:
   - word 0 is the header: `0xC0023300` for CCB, `0xC0023F00` for DCB;
   - word 1 is the address, bits 31:0;
   - word 2 bits 7:0 is the address, bits 39:32;
   - word 3 bits 19:0 is the size in bytes / 4.
   - **GnmDriver leaves bits 31:8 of word 2 and 31:20 of word 3 as they were on the stack** (mask
     `0xFFF00000_FFFFFF00` on the previous value). The kernel therefore cannot treat them as
     data: it must mask them or overwrite them (VMID, `VALID`, `CHAIN` in CIK nomenclature).
   - the CCB goes before its DCB, and only when the CCB size ≠ 0.
2. Sizes are checked by 0xf80: each DCB and CCB is < 0x3ffffd bytes, that is < 2^20 words. The message
   says "limited to (2*20)-1 DWORDS". A DCB cannot have size 0. The errors are 0x80d11000…
3. The kind of submit selects the ioctl: kinds {0, 2, 3, 5} go to 0xc0108102, kinds {1, 4, 6} to
   0xc020810c with a token. Kinds 5 and 6 first send 0xc0088101.
4. The first submit of a process (flag 0x10078) first sends the driver's initializing buffer from the globals
   0x100b8/0x100c0, as kind 0.
5. `queue` (the first field) = the second argument of sub_8b0. In the known calls it is 0 (graphics ring).

So the kernel receives the addresses and sizes in the form of PM4 packets, not fields of a structure. It does
not receive the buffer contents. Whether the Sony kernel reads the DCB (e.g. looking for privileged registers)
cannot be seen from userspace (ASSUMED: no, because nothing in GnmDriver prepares the stream for such a read).
Experiment E2 checks only the packets.

## 4. Flip, labels and compute: what userspace does

**Submit with flip (READ, sub_cb0).**

1. It checks that in the DCB at position `size − 64` words there is a `NOP` `0xC03E1000` (63 body words).
   The second word of this `NOP` must have a magic from the range 0x68750777…0x68750781. Otherwise it returns the
   error "Cannot find 'prepareFlip packet'".
2. It calls `sceVideoOutSubmitEopFlip(handle, index, flipMode, flipArg, &token)`. This is ioctl 0xc0488204
   with the EOP flag, which returns the token. A full queue gives 0x80290012.
3. It calls `sceVideoOutGetBufferLabelAddress`. In place of the reservation it writes a `WRITE_DATA`
   (`0xC0033700`, control 0x500 = write to memory) of value 1 to `label + index × 8`.
   The rest is filled by a `NOP` `0xC0391000` with the marker 0x68750776. Some variants add an
   `EVENT_WRITE_EOP` `0xC0044700` with a constant from rodata 0x6a70.
4. It sends the DCB through 0xc020810c with the token.

**The console dumps agree with this (MEASURED, `$UNEMUPS4/data/celeste-real-dcb`,
the script in the spike's scratchpad):**

- 600/600 flip DCBs (300 `flip`, 300 `flipwl`) have `0xC03E1000` + 0x68750777 at position
  `size − 64`.
- 590 of them have, inside this reservation, at `size − 59`, `0xC0391000` + 0x68750776. This is exactly the place after
  the 5-word `WRITE_DATA`. The fill is already prepared by libSceGnm, and GnmDriver overwrites only the first
  5 words.
- 600/600 have `EVENT_WRITE_EOP` in the 16 words before the reservation. Example: `0x504`, …, `0x22000002`,
  that is `INT_SEL = 2`, `DATA_SEL = 1`. So userspace requests the EOP interrupt.
- `dumps/scrape2`: 80/80 with the reservation, 76 with the fill. `dumps/yellow-sky-scrape`: 315/315 and 301.
  These are unemups4 dumps, but the buffers were built by the real libSceGnm.

The dumps come from before the GnmDriver patch (the reservation is intact), so they do not show what went
to the kernel. The order from the disassembly (the patch before the ioctl) is READ.

**mesa-ps4 (READ, `src/amd/common/ac_orbis_drm.c`).** mesa builds its own end-of-stream sequence: two
`EVENT_WRITE_EOP` on gfx7 (the first drains, the second writes the ticket to the ONION label). Then it calls
`sceGnmSubmitCommandBuffers` and polls the label from the CPU. On the console this works (the file describes it).
The kernel therefore does not need to add anything for the label to move.

**Compute (READ).**

- `sceGnmMapComputeQueue` passes the kernel the ring in userspace memory, the address of the read
  pointer and the doorbell offset (0xc030810d).
- `sceGnmDingDong` does `sfence` and writes the new write offset directly under
  `*(table 0x10100[vqueue])`. This pointer points to the "SceGnmDingDong" page from `/dev/gc`.
  There is no ioctl (except in debug mode: 0xc010811c).
- Compute packets therefore never pass through the kernel in any form.

## 5. Events

- `sceGnmAddEqEvent` and `sceVideoOutAddFlipEvent` register a filter through `kevent` on the process
  queue (READ). There is no separate registration ioctl.
- The kernel must bind the EOP interrupt to the process's DCB and the DCE flip to its kqueue (chapter 06).
- The event filter identifiers and the event data are in the scope of S03 (ASSUMED).

## 6. Protocol sketch against `graphics/protocol/SPEC.md` (proposal, SPEC not changed)

1. **`SUBMIT` 0x30** stays, with changes:
   - `ib_count` is the number of packets, in the order from userspace (CCB, DCB, CCB, DCB…);
   - `kind` follows from the opcode (0x3F → 0 DCB, 0x33 → 1 CCB);
   - `dwords` is bits 19:0 of word 3; undefined bits do not pass;
   - the limit "one DCB and one CCB" is a runtime restriction, not a kernel one. The kernel passes as many
     pairs as arrived, and the runtime must execute them in order.
   - `flags` bit 0 ("flip follows") replaces `u64 flip_token` after `submit_id` (0 = none).
     Proposed shape: `u32 ctx, u32 queue, u64 submit_id, u64 flip_token, u32 flags, u32
     ib_count, {u64 va, u32 dwords, u32 kind}[]`.
   - The first buffer of the process (initializing GnmDriver) is an ordinary submit; the runtime does not
     receive it separately.
2. **`FLIP` 0x31** receives `u32 flip_mode` and allows `buffer_index = 0xffffffff`
   (blanking). The kernel sends it:
   - for an EOP flip: only after the `SUBMIT` carrying the token, with the `submit_id` of that submit;
   - for an ordinary `sceVideoOutSubmitFlip`: with `submit_id = 0`.
   The flip label is written by `WRITE_DATA` in the DCB, so the runtime executes it like any other PM4.
3. **The `/dev/dce` area** goes to the runtime as an ordinary `MAP` (attr CPU-RW, GPU-RW). The flip labels
   live in it, and `WRITE_DATA` targets it. Without this the runtime has nowhere to write the label.
4. **New, for compute:**
   - `QUEUE_MAP 0x32`: `u32 ctx, u32 queue, u32 pipe, u32 slot, u32 priority, u32 ring_log2,
     u64 ring_va, u64 rptr_va, u64 doorbell_offset`;
   - `QUEUE_UNMAP 0x34`: `u32 ctx, u32 queue`.
   The doorbell page (16 KiB from `mmap` on `/dev/gc`) is shared memory of the kernel and runtime
   (`MAP.backing`). The runtime polls it or gets a notification from the transport.
   The alternative is that the kernel catches the writes (a fault on every ding-dong) and sends
   `DOORBELL 0x33 {u32 ctx, u32 queue, u32 wptr}`. The first variant is faster (ASSUMED).
   S10 (dirty tracking) and a cost measurement will decide.
5. **`LABEL` 0x50** receives `u32 int_sel` (the `INT_SEL` field of EOP). The kernel raises a kqueue
   event only when EOP requested an interrupt. Celeste always requests it (`INT_SEL = 2`).
6. **`SUBMIT_DONE` 0x51:** the name collides with `sceGnmSubmitDone`, which is ioctl 0xc0048116
   and marks a system suspension point, not the end of work. I propose renaming 0x51 to
   `SUBMIT_COMPLETE`. `sceGnmSubmitDone` (0xc0048116, 0xc004811d) and the "submits allowed" gate
   (0xc0048117) are handled by the kernel itself, without a message (ASSUMED).
7. **`VIDEOOUT_REGISTER` 0x40** stays. The kernel builds it from 0xc0308206 and 0xc0308207. The attribute
   fields still need to be matched (point 8).

The open SPEC point "The exact submit ioctl and what it carries (S01)" is closed by this:
the answer is points 2.1 and 3.

## 7. What `gc` must validate, and conflicts with the architecture

Validation in `sys/compat/orbis/dev/gc` (conclusion from points 3 and 4; error reply: `EINVAL` for the ioctl, not
`ERROR` from the runtime):

- `queue` within the range of queues the process has (0 = graphics);
- `count` > 0 and bounded. GnmDriver has a limit only through the stack, so an ASSUMED kernel limit,
  e.g. 2 × 64;
- the header of each packet: exactly `0xC0023F00` or `0xC0023300`;
- the address aligned to 4 B, 40 bits; the range `[va, va + 4 × dwords)` entirely inside the process mapping with GPU-R;
- `dwords` in 1…2^20 − 1;
- bits of word 2 [31:8] and word 3 [31:20] masked, not rejected (GnmDriver leaves garbage there);
- the flip token issued by `dce` to this process and not yet used;
- for `QUEUE_MAP`: the ring and `rptr` in the process mappings with GPU-RW, the size a power of two, the doorbell
  slot in the process page.

`gc` does not read the contents of the DCB. A bad stream comes back from the runtime as `ERROR` (as in SPEC).

Conflicts with chapter 09 (for the coordinator's decision; I did not change `docs/architecture/`):

1. "The kernel does not interpret PM4": I propose replacing it with: "The kernel decodes only the 4-word
   `INDIRECT_BUFFER(_CONST)` packets that libSceGnmDriver passes (address, size, kind; it masks undefined bits).
   It does not read the stream".
2. "libSceGnmDriver builds PM4 (DCB)": the stream is built by libSceGnm in the process. GnmDriver builds
   the IB packets, patches the flip reservation and sends the ioctls.
3. The diagram lacks `/dev/dce`. VideoOut is a separate device with its own ioctl, `mmap` and a token
   linked to the `gc` submit. The kernel needs a `dce` driver next to `gc`; both must jointly
   handle the EOP flip.
4. Compute queues bypass the submit ioctl. The "submit / flip ioctl" path does not cover compute:
   a doorbell page shared with the runtime is needed.

## 8. Open questions

1. Does the Sony kernel mask or reject the undefined bits of the IB packet (E2 S3).
2. Does it check the packet opcode and the address against the process (E1 G6, E2 S5, S6).
3. Full roles of the fields of 0xc0308207 and 0xc0308206 (format, tiling, pitch) against `VIDEOOUT_REGISTER`.
4. Meaning of 0xc0088101 (constant 0 from sub_3860) and the difference between submit kinds 2/3/5 and 0.
5. What 0xc010810b returns (16 B; E1 G2).
6. The layout of 0xc030810d byte by byte and the semantics of the doorbell (polling or interrupt) — a separate
   experiment with a compute ring is needed.
7. kqueue filter identifiers for EOP and flip (S03).
8. Ioctls available only through tables of function pointers (0xc0088109, 0xc104810f…): who calls them.

## 9. Console experiments (`tests/experiments/`, expected results empty)

All are built with the ps4-abi rules: the same `PAYLOAD_CFLAGS`, runtime, `payload.ld` and the checks "no relocations, no writable bytes".
I checked this with the function `build_payload` from `tests/orbis/build.py` (MEASURED: 11 504, 12 248 and 11 552 B). I did
not add them to the VM image list, because the VM has no `/dev/gc` or `/dev/dce`. These are console-only experiments.

- `s01_common.h`: the syscall with six arguments and the layouts from points 2 and 3.
- `s01_gc_probe.c` (E1): `open("/dev/gc")`, 0xc010810b (16 B output), 0xc0088101,
  `mmap` of the doorbell page, submit with `count` 0, submit of one `NOP` packet (opcode check),
  `queue` 7, an unknown command, `SubmitDone`. At most one `NOP` reaches the GPU.
- `s01_gc_submit.c` (E2): direct memory through the libkernel exports, a DCB with one `WRITE_DATA`
  and polling of the label:
  - S2: submit as GnmDriver does;
  - S3: with the undefined bits set;
  - S4: 0xc020810c with token 0;
  - S5: the CCB alone;
  - S6 (last): an IB from outside the process;
  ⚠ S2–S6 give the GPU work; S6 may hang the GPU.
- `s01_dce_probe.c` (E3): `open("/dev/dce")`, opening a port (subcommand 0), the shared area
  (subcommand 9 and `mmap`), flip status, a blanking flip (index −1, `flipArg` 0x5301) and the status
  after it.

Steps on the console: build with `build_payload` (or `ps4-abi run` after copying the file to
`hardware/experiments/`), send it, and save the result to `<name>.expected`. Order: E1, E3, and last
E2, on a console that can be restarted.

## Steps on the Legion

None. The spike does not change the kernel or the VM tests.

## Time

About 4 hours against a limit of 7 days.
