# opgpu-vhost: back end robustness and BAR 4 as shared memory

Task `op-5ry.34`. Date: 2026-10-17. Mac (M5 Pro), QEMU 11.1.2 (`tools/qemu/build-qemu-macos.sh`,
kick-pipe patch), TCG, `-cpu EPYC-Rome`, 4 vCPU. Branch `spike/vhost-robust` from `417210a`.

Markers:

- **MEASURED**: run here (`tests/vhost/run_robust.py`, `tests/vhost/run_s09.py`);
- **READ**: read in the QEMU code;
- **ASSUMED**: a conclusion.

## Contradictions and changes in QEMU (first)

1. **Restarting the back end is not supported by `vhost-user-test-device-pci` in QEMU 11.1.2** (READ,
   MEASURED). Chapter 09 does not assume this, but does not say it either.
   - `vhost-user-base` has no reconnect. `vub_connect()` does not call `vhost_dev_init()` a second time,
     realize does not wait for the connection (no `qemu_chr_fe_wait_connected`), and `vub->connected` is
     `false` after realize, so `vub_disconnect()` cleans up nothing
     (`hw/virtio/vhost-user-base.c`). `vhost-user-blk` has all of this.
   - I wrote the patch `tools/qemu/patches/vhost-user-base-reconnect.patch` (modelled on
     `vhost-user-blk`). It is optional in the build script (`QEMU_EXTRA`) and is not part of ADR-011.
     On macOS it did not help: QEMU did not notice the death of the back end at all (section 1). On
     Linux it still has to be checked.
   - Without the patch, `reconnect-ms=` on the chardev breaks device start:
     `vhost_backend_init failed: Protocol error`, because realize does not wait for the socket.
2. **A device reset by the guest after the back end dies ends QEMU** (MEASURED, with and without the patch):
   - `Failed to write msg`, `vhost VQ 0 ring restore failed: -22`;
   - then `Assertion failed: (i != mr->ioeventfd_nb), function memory_region_del_eventfd`;
   - so opgpu(4) cannot use a reset as a way of repair, at least on macOS.
3. **BAR 4 works on macOS without changes in QEMU**, with two workarounds in the back end (section 2):
   - the region must be a plain file, not an `shm_open` object;
   - `SHMEM_MAP` can be sent only after the queue has started.
   Both avoid QEMU errors that are worth reporting upstream (bead proposal).

## Summary of results

**Back end restart: unsupported (on macOS QEMU does not notice a dead back end, and a guest reset
ends QEMU). BAR 4: works on macOS.**

- **Back end robustness:**
  - replaced call descriptors are closed safely: the number of open fds stays at 8 over 11
    queue starts (MEASURED);
  - SEG_MAX for blk: sequential read about 3.2 GB/s instead of 291 MB/s (MEASURED; `dd` timing has
    10 ms resolution);
  - INFLIGHT_SHMFD is useless for this device: QEMU does not use it (READ).
- **BAR 4** (256 MB, MEASURED):
  - the guest writes to it at the same speed as to ordinary RAM (1.8–2.2 GB/s, a TCG limit);
  - the back end reads without copying, about 70 GB/s;
  - guest RAM read by address (as through the `MAP` table) gives 13–19 GB/s on first touch and
    about 70–85 GB/s once the mapping is warm;
  - the difference is the cost of the first touch of pages in the back end's mapping, not the kind of memory.
- **Recommendation for the opgpu channel: queue + direct read of guest RAM through `MAP`, no BAR.**
  BAR gives no throughput (the bottleneck is TCG on the guest side), and it requires workarounds.
  - Get resilience another way: a small, stable process holds the vhost-user connection and the
    memory, and the GPU runtime restarts behind it (bead proposal).

## 1. Back end resilience

### Safe closing of call descriptors (MEASURED)

- Until now the old fd after `SET_VRING_CALL` was deliberately leaked (the queue thread could be
  writing to it at that moment).
- Now the old fd goes to the `retired` list of the queue. The queue thread closes it at the start of
  the next loop, that is after every write to the old fd. Without a running thread the fd is closed
  at once, and `stop_worker` closes the rest.
- An old kick after a new `SET_VRING_KICK` is closed after the thread has stopped.
- Test `fds`: 10 cycles of `kldunload`/`kldload` (each one is a device reset plus a new kick and call)
  with 200 pings. At each queue start the back end logs the number of open fds: `8` in all 11 starts.

### INFLIGHT_SHMFD (READ)

- `hw/virtio/vhost-user-base.c` does not call `vhost_dev_get_inflight()` or `vhost_dev_set_inflight()`;
  only `vhost-user-blk` and `vhost-user-scsi` do. QEMU will therefore not send `GET_INFLIGHT_FD` to our
  device, and the back end has no reason to implement it.
- Without it, when `GET_VRING_BASE` fails (a dead back end), QEMU rolls `last_avail` back to `used`
  (`hw/virtio/vhost.c:1516-1531`). So when starting with a new back end, the queue would re-submit
  requests that were in flight: "at least once" semantics for a split queue.
- For opgpu this means messages must be idempotent or carry a sequence number that the runtime
  remembers. The `seq` from the header of `SPEC.md` fits this.

### Restart during work (MEASURED, `run_robust.py --scenarios restart,restart-rc`)

Scenario:

1. 1000 pings;
2. `timeout_ms=5000`, then a run of 150 000 pings;
3. after 3 s the host kills the back end, and after 1 s a new one starts on the same socket;
4. 500 pings with a 1 s timeout;
5. `reset=1`;
6. 500 pings.

| | QEMU default | QEMU + `vhost-user-base-reconnect`, `reconnect-ms=500` |
|---|---|---|
| before | 1000/1000, median 44 µs | the same |
| run with kill | 69 597 ok, then 8 timeouts (all slots) and ENOSPC | 64 562 ok, 8 timeouts, ENOSPC |
| new back end | nobody connects | nobody connects |
| after restart | ENOSPC (slots taken by requests without a reply) | the same |
| `reset=1` | QEMU: `Failed to write msg` …, then **assert in `memory_region_del_eventfd`, QEMU exits** | the same |

- QEMU on macOS does not notice the socket closing: there is no `CHR_EVENT_CLOSED` event and no
  reconnect attempt. It learns only on the first write.
- I did not establish the cause. `poll()` on macOS reports `POLLHUP` for a closed AF_UNIX socket (MEASURED,
  `socketpair` in Python: events 0x10 and 0x11), so it is not a lack of HUP in the kernel.
- An earlier test with QEMU as server (`server=on`, back end `--connect`) also did not work:
  the new back end got a connection, which QEMU closed at once.
- On Linux (Legion) this has to be checked separately (steps below).

### What opgpu(4) must do (done in the driver)

- **Timeout per request** (`dev.opgpu.0.timeout_ms`, default 1 s), also in spin mode.
  Before, spin waited forever.
- **Request slots** (8) with a cookie. A request after a timeout stays in the ring as an occupied slot.
  Before each new request the driver removes late replies (`stale`), so a reply after a restart
  cannot confuse the order.
- **ENOSPC when all slots hang**: this is the signal "transport dead". The driver returns an error to
  the caller but resets nothing.
- **`dev.opgpu.0.reset`** (virtio reset and fresh rings) exists, but **on macOS it must not be used after
  the back end dies**, because it ends QEMU. It works with a live back end (each `kldunload`/`kldload`
  is the same reset; 11/11 OK).
- Conclusion: on a Mac the only repair of a dead back end is a VM restart. The kernel should report an
  error to GPU processes (equeue/ERROR) and wait, instead of trying.

### SEG_MAX for blk (MEASURED)

- The back end advertises `VIRTIO_BLK_F_SEG_MAX` (60 segments: the chain must fit in a 64-entry ring
  without indirect descriptors) and `F_SIZE_MAX` (1 MiB).
- `run_s09.py`:
  - sequential read `dd bs=1m count=64` takes 0.02 s, about 3.2 GB/s (before 0.22 s, 291 MB/s);
  - about 350 requests for 64 MiB, that is about 190 KB per request;
  - 512 B read: 67 µs (before 72).
- The other checks of `run_s09.py` pass.

## 2. BAR 4: shared memory (MEASURED, READ)

### What QEMU 11.1.2 offers (READ)

- `vhost-user-test-device-pci` creates BAR 4 from the virtio shared memory regions
  (`hw/virtio/vhost-user-test-device-pci.c`, `VIRTIO_DEVICE_PCI_SHMEM_BAR 4`).
- The regions come from the back end:
  - protocol feature `VHOST_USER_PROTOCOL_F_SHMEM` (22);
  - `VHOST_USER_GET_SHMEM_CONFIG` (44): number of regions and their sizes, read in realize;
  - the back end request channel (`F_BACKEND_REQ`, `SET_BACKEND_REQ_FD`);
  - on this channel `VHOST_USER_BACKEND_SHMEM_MAP` (9) with an fd, an offset and a length
    (`hw/virtio/vhost-user.c:1939`).
- QEMU turns the fd into `memory_region_init_ram_from_fd`, that is ordinary guest RAM. The POSIX
  version is built on macOS (`system/memory.c:1626`).
- `VHOST_USER_GET_SHARED_OBJECT` (sharing objects by UUID, for dmabuf) is a different mechanism and
  does not give the guest a mapping.

### Two QEMU errors that the back end works around (MEASURED)

1. **An fd from `shm_open` is rejected.** QEMU sets every received fd to blocking through
   `fcntl(F_SETFL)` (`io/channel-socket.c`, `qio_channel_handle_fds`). macOS refuses this for POSIX
   shm objects:
   `qemu-system-x86_64: Can't set file descriptor 23 blocking: Inappropriate ioctl for device`.
   The mapping is lost and the BAR stays without memory: guest writes go through the MMIO path, 77 MB/s.
   - Workaround: the region is a plain file (`mkstemp` in `$TMPDIR`, `unlink`, `ftruncate`, `mmap`).
   - ASSUMED: the system can write dirty pages of such a file to disk; at 256 MB I saw no effect.
2. **`SHMEM_MAP` before the device starts ends QEMU (SIGSEGV).**
   `vhost_user_backend_handle_shmem_map` reads `dev->vdev->shmem_list`, and `dev->vdev` is set only in
   `vhost_dev_start` (`hw/virtio/vhost.c:2203`; READ). Sending the map right after `SET_BACKEND_REQ_FD`
   gives status 139.
   - Workaround: the back end sends `SHMEM_MAP` at the first `SET_VRING_KICK`.

### Guest

- opgpu(4) allocates BAR 4 of the `virtio_pci` parent as a memory resource and maps it with
  `VM_MEMATTR_WRITE_COMBINING` (`bus_map_resource`). WC matters for KVM; TCG does not model caches.
- `dmesg`: `opgpu0: shared memory: BAR 4, 256 MB at 0xc000000000`.
- The size must be a power of two (PCI BAR); the back end takes `--shmem MB`.

### Throughput (MEASURED, 2 runs per size, after warm-up)

Test: the guest writes `len` bytes as 8-byte words, then sends `SUM_SHM` or `SUM_RAM`. The back
end sums the range and returns the sum; correctness is checked (`sum_ok=1` in all).

| Path | Guest write (256 MB) | Sum round trip in the back end (256 MB) |
|---|---|---|
| BAR 4 | 125–150 ms, 1.8–2.2 GB/s | 3.7–3.8 ms, about 70 GB/s |
| guest RAM by address (`contigmalloc`, `vtophys`) | 121–135 ms, 2.0–2.2 GB/s | 15.7–18.2 ms, 15–17 GB/s |

`OPGPU_SUM_TWICE=1` (the back end reads a second time and logs both runs):

- RAM: first run 12.5–19.5 GB/s, second 58–87 GB/s;
- BAR: both about 68–77 GB/s, because the same pages are already mapped from the warm-up;
- RAM in the test is freshly allocated each time, so it always pays the first touch.

Conclusion: the memory is the same; only the cost of the first touch in the back end's mapping differs.
The GPU heap lives long, so after the first touch RAM read through `MAP` behaves like BAR
(ASSUMED from these numbers).

## 3. opgpu message channel: recommendation

| Variant | Data throughput (TCG) | Cost | Notes |
|---|---|---|---|
| queue only (data in descriptors) | limited to the chunks in descriptors; still guest RAM | simplest | the data still has to be copied into the request buffer |
| queue + BAR 4 | guest write about 2 GB/s, back end read about 70 GB/s | two QEMU error workarounds, a file on the host disk, the kernel must allocate memory from BAR | makes sense only if the kernel put Sony's direct memory into BAR |
| **queue + guest RAM through the `MAP` table** | guest write about 2 GB/s, read 13–19 GB/s cold, about 70 GB/s warm | no changes; works since S09 | Sony's process memory is already in guest RAM, nothing has to be moved |

**Recommendation: queue + guest RAM through `MAP`.**

- The bottleneck in TCG is the guest write (about 2 GB/s), not the back end read.
- BAR does not shorten any path, and it adds two workarounds.
- BAR stays an option for later, e.g. for a ring of large image frames under KVM. Then WC versus WB
  on the guest side has to be measured.

## Steps on Legion (KVM)

1. Stock QEMU: `tests/vhost/run_robust.py --qemu /usr/bin/qemu-system-x86_64 --backend …
   --scenarios shm,fds,restart --out /tmp/rb`. On Linux `shm_open` should pass, so the shm version
   can be checked as well (ASSUMED).
2. QEMU with the reconnect patch (built from source with `tools/qemu/patches/vhost-user-base-reconnect.patch`):
   `--qemu-rc … --scenarios restart-rc`. Question: does Linux see the socket close, and does a request
   in flight survive the 1 s pause with `timeout_ms=5000` (expected `err=0`).
3. `shm` on KVM: guest write to BAR with WC versus RAM (WB). Here the WC mapping has a real effect.

## Files

- `graphics/transport/vhost/src/{main,ping,blk}.rs`:
  - closing of fds (`retired`);
  - `--shmem MB` (`F_SHMEM`, `GET_SHMEM_CONFIG`, `SET_BACKEND_REQ_FD`, `SHMEM_MAP`);
  - `--connect`;
  - `SUM_SHM` and `SUM_RAM`;
  - SEG_MAX and SIZE_MAX;
  - `OPGPU_SUM_TWICE` and `OPGPU_DEBUG`.
- `kernel/sys/dev/virtio/opgpu/opgpu.c`: slots and timeouts, `stale`, `reset`, BAR 4 with WC,
  `shm_bench`, `ram_bench`, 32 B messages.
- `graphics/protocol/SPEC.md`: `SUM_SHM` / `SUM_RAM` (0x05–0x08).
- `tools/qemu/build-qemu-macos.sh`: `QEMU_EXTRA` and the build directory per prefix.
- `tools/qemu/patches/vhost-user-base-reconnect.patch` (optional, outside ADR-011).
- `tests/vhost/run_robust.py`.
