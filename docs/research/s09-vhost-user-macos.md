# S09: vhost-user in QEMU on macOS

Spike `op-5ry.13`. Data: 2026-10-17. Mac (M5 Pro, macOS 27). QEMU v11.1.2 (`4fc49f4`), built
locally. Branch `spike/s09` from `9f2e980`.

Labels:

- **MEASURED**: run here;
- **READ**: read in the QEMU or FreeBSD code, with references `file:line`;
- **ASSUMED**: a conclusion.

## Conflict with the architecture (first)

Chapter 09 ("What we do not do": "We do not fork QEMU") and ADR-003 assume QEMU from the distribution.
**On macOS this is not enough today:**

1. QEMU from Homebrew has no vhost-user device at all. It must be built from source with
   `--enable-vhost-user`.
2. Even with our own build, starting a vhost-user device fails. The cause is a bug in QEMU (it is
   also in `master`): the injected "kick" is written to a descriptor that on macOS is the read end of
   a pipe. A 3-line patch is needed (`tools/qemu/patches/vhost-user-kick-pipe.patch`).

This is not a fork in the sense of maintaining a branch. It is, however, a modified QEMU until the patch
reaches upstream. Proposal: send the patch to qemu-devel and, until then, keep the build recipe
(`--enable-vhost-user --disable-vhost-net` + patch) in the repo. The decision belongs to the architect.

A second, smaller discrepancy: QEMU on macOS has no `vhost-user-blk-pci` or other ready-made vhost-user
devices that depend on Linux. Only the generic `vhost-user-test-device-pci` works. Chapter 09 does not
assume this, but does not rule it out either. For opgpu this device is enough, because we need our own
virtio ID anyway.

## Summary

**vhost-user on macOS works, with caveats: our own QEMU build, a patch for the kick through the pipe,
only the generic `vhost-user-test-device-pci` device.**

- **Guest memory goes to an external backend** through `memory-backend-shm,share=on` (MEASURED). The
  backend maps the regions from `SET_MEM_TABLE` and reads the whole guest RAM (4 GiB) at
  **11.8–13.6 GB/s** (MEASURED, four runs: 11.84, 12.65, 13.60, 13.34 GB/s).
- **Full end-to-end proof with OPENPROSPERO in TCG** (MEASURED, `tests/vhost/run_s09.py`, exit 0):
  stock `vtblk(4)` sees `vtbd1`, the guest reads a magic sector from the host file, the host sees the
  guest's write, the backend finds the guest page by its content.
- **Latency: 72 µs per 512 B read** through the queue (MEASURED, `dd` 20000 times). This is an upper
  bound for an empty request: it includes the syscall, GEOM and the guest driver in TCG.
- **Our own backend is about 640 lines of Rust** in `graphics/transport/vhost` (BSD-2-Clause, only
  `libc`).

## 1. What QEMU on macOS needs

### QEMU from Homebrew (MEASURED, READ)

- `qemu-system-x86_64 -device help` from Homebrew does not show any `vhost-user-*` device.
- Reason: `meson.build:227` sets vhost-user to `disable_auto_if(host_os != 'linux')`. The Homebrew
  formula does not enable it explicitly.
- `qemu-storage-daemon` from Homebrew rejects `--export type=vhost-user-blk`. The
  `vhost_user_blk_server` is built only on Linux.

### Our own build (MEASURED)

Sources in `~/src/orbkit-dev/qemu-src` (tag v11.1.2), installation in `~/src/orbkit-dev/qemu-vhost`.

```
./configure --prefix=$HOME/src/orbkit-dev/qemu-vhost --target-list=x86_64-softmmu \
  --enable-vhost-user --disable-vhost-net --enable-slirp --disable-docs --disable-werror
make -j && make install
```

- `--disable-vhost-net` is required: without it `hw/net/vhost_net.c` does not compile
  (`linux-headers/linux/vhost.h: 'linux/vhost_types.h' not found`).
- Rebuilding after changing one file takes about 18.5 s.
- In this build `vhost-user-test-device` and `vhost-user-test-device-pci` are available
  (`hw/virtio/Kconfig:140`, `depends on VIRTIO && VHOST_USER`).
- `vhost-user-blk-pci` does not exist: its Kconfig has `depends on VIRTIO && VHOST_USER && LINUX`.

### Guest memory shared with the backend (MEASURED)

```
-object memory-backend-shm,id=mem0,size=4G,share=on -machine memory-backend=mem0
```

- `memory-backend-memfd` does not exist on macOS: `hostmem-memfd.c` is built only for
  `host_os == 'linux'` (READ, `backends/meson.build:20-21`). `memory-backend-shm` (POSIX shm) works.
- `share=on` and `-machine memory-backend=` are needed so that guest RAM has a descriptor. QEMU
  sends in `SET_MEM_TABLE` only the regions with `fd > 0` (READ, `hw/virtio/vhost-user.c:632-633`).
  I did not run the variant without `share=on`.
- The backend got 3 regions (descriptors via `SCM_RIGHTS`):
  - GPA `0x0`, size `0xa0000`;
  - GPA `0xc0000`, size `0x7ff40000`;
  - GPA `0x100000000`, size `0x80000000`.
- QEMU sends `SET_MEM_TABLE` again when the guest changes its memory map (e.g. BIOS and then the kernel).
  The backend must then stop the queue threads, remap the memory and resume the queues.

### Device

```
-chardev socket,id=vhu0,path=<sock>
-device vhost-user-test-device-pci,chardev=vhu0,virtio-id=2,num_vqs=1,config_size=60
```

- `virtio-id=2` is virtio-blk. The configuration space (60 bytes) goes through
  `VHOST_USER_GET_CONFIG`, so the backend must announce the CONFIG protocol feature (bit 9).
- The root disk got `bootindex=0` in `tools/qemu/run.sh`. Without it SeaBIOS tried to boot from the
  vhost disk and ended with "No bootable device".

### QEMU bug: kick through the pipe (MEASURED, READ)

`hw/virtio/vhost-user.c`, `vhost_user_set_vring_kick` (line 1490 in v11.1.2):

- after `SET_VRING_KICK` QEMU "injects" one kick by writing 8 bytes to `file->fd`;
- on Linux this is an eventfd, so the write and the read go through the same descriptor;
- on macOS `EventNotifier` is a pipe, and `file->fd` is its read end;
- `write()` returns `EBADF`, the function returns an error, and QEMU prints
  `Error starting vhost-user-base: 9` and the device does not start.

The patch ignores `EBADF` at this point. The injected kick is only a compatibility aid (the comment in
the code says "The spec suggests this to improve compatibility"). A better fix for upstream: write
to `event_notifier_get_wfd()` instead of `file->fd`. I checked only the variant with `EBADF`.

Before the patch SeaBIOS managed to handle 33 requests, and FreeBSD printed
`vtblk1: 64MB (131072 512 byte sectors)`. Then the device start in the kernel failed on this bug.

## 2. End-to-end proof (MEASURED)

Script: `tests/vhost/run_s09.py`. Backend: `graphics/transport/vhost` (`opgpu-vhost`). Image:
OPENPROSPERO from S08 (`tools/qemu/run.sh`), TCG.

```
python3 tests/vhost/run_s09.py \
  --qemu ~/src/orbkit-dev/qemu-vhost/bin/qemu-system-x86_64 \
  --backend ~/src/orbkit-dev/obj/opgpu-vhost-target/release/opgpu-vhost
```

Scenario:

1. The host creates a 64 MiB disk file; sector 0 contains `OPGPU-S09-DISK-MAGIC`.
2. The guest sees `vtbd1` (stock `vtblk(4)`).
3. The guest reads sector 0 with `dd` and finds the magic string.
4. The guest writes `written-by-guest-…` to sector 1. The host checks the file after it finishes.
5. The guest measures with `dd` (latency and throughput).
6. The guest writes a marker to a file in its memory. The backend searches all of guest RAM for it and
   prints the GPA.

Result (MEASURED, `~/src/orbkit-dev/obj/s09/run-full2.log`):

```
{'attach': True, 'read_magic': True, 'lat_us_per_512B_read': 72.0, 'seq_read_MBps': 290.9,
 'host_sees_guest_write': True}
opgpu-vhost: scan: "OPGPU-S09-GUEST-PAGE-MARKER" at guest-physical 0xd232000 (found in 0.239 s)
opgpu-vhost: front end disconnected; 36504 requests served
```

- The guest reached `login:` with the vhost-user device attached throughout the boot.
- The backend served 36504 requests: 33 from SeaBIOS, about 43 at kernel start, the rest from `dd`.
- QEMU sent `SET_MEM_TABLE` three times (start, SeaBIOS, kernel).

## 3. Our own backend (MEASURED)

`graphics/transport/vhost` (Rust, BSD-2-Clause, only our code, dependency `libc`). About 640 lines:

- `mem.rs`: maps the regions from `SET_MEM_TABLE` (`mmap` `MAP_SHARED` on the shm descriptor, with
  `mmap_offset`), translates GPA and the frontend's VA addresses;
- `virtq.rs`: split queue: taking descriptor chains from avail, writing to used, barriers;
- `blk.rs`: minimal virtio-blk on a host file (IN, OUT, FLUSH, GET_ID);
- `main.rs`: vhost-user protocol on a UNIX socket, one thread per queue (poll for the kick, write to
  call), `--bench` modes (reading all guest RAM) and `--scan TEXT` (searching the guest page).

Supported messages: GET/SET_FEATURES, GET/SET_PROTOCOL_FEATURES, SET_OWNER, GET_QUEUE_NUM,
SET_MEM_TABLE, SET_VRING_NUM/ADDR/BASE/KICK/CALL/ERR, GET_VRING_BASE, SET_VRING_ENABLE, GET_CONFIG,
SET_CONFIG.

Two traps from the tests (MEASURED). Both apply to any backend, including the future opgpu:

1. QEMU sent a second `SET_MEM_TABLE` without `GET_VRING_BASE`. The old queue thread then read unmapped
   memory and the backend crashed (SIGSEGV). Fix: stop the threads before changing the map and start
   them again on the new map.
2. QEMU replaces the call descriptor (`SET_VRING_CALL`) while the queue is working. It does this when
   masking interrupts and configuring MSI-X (READ, `hw/virtio/vhost.c:1934-1936`). A thread that had
   remembered the old descriptor sent interrupts nowhere. The guest hung at boot after 35 requests,
   without `login:`. Fix: the call descriptor is shared (`AtomicI32`) and read at every notification.

Still left in the code: old call descriptors are deliberately not closed (race with a thread's write),
no `EVENT_IDX`, no `INFLIGHT`, no reconnect.

## 4. Measurements (MEASURED, TCG, this Mac)

| Measurement | Result | Method |
|---|---|---|
| Reading all guest RAM through the backend | 11.84–13.60 GB/s (4.29 GB in 0.32–0.36 s) | `--bench`, `volatile` reads of 8 B, 4 runs |
| 512 B read through the queue, round trip | 72 µs per request | `dd if=/dev/vtbd1 bs=512 count=20000`: 1.44 s |
| Sequential read | 291 MB/s | `dd bs=1m count=64`: 0.218 s |
| Finding the guest page by its content | 0.239 s for 4 GiB | `--scan` |

- Reading guest RAM is close to the host memory bandwidth, because it is a plain `mmap` of the same
  shm object. QEMU does no copying.
- 72 µs is an upper bound for an empty request. It includes: the `read` syscall in the guest, GEOM,
  `vtblk`, the write to the notify register (exit from TCG), the kick pipe, `poll` in the backend,
  `pread` from the file, the call pipe, the QEMU thread injecting MSI-X and the interrupt in the guest.
  I did not measure an empty request separately; that needs our own device (proposal for a bead).
- 291 MB/s is held down by the backend: the configuration does not announce `SEG_MAX` or `SIZE_MAX`, so
  `vtblk` splits 1 MiB into requests of about 4 KiB (64 MiB gave about 16400 requests, ASSUMED from the counter).
- In TCG the cost is on the guest side. The backend serves a request in microseconds (ASSUMED, I did
  not profile it).

## 5. Guest side

- **virtio-blk works without changes in FreeBSD** (MEASURED): stock `vtblk(4)` attaches to
  `vhost-user-test-device-pci` with `virtio-id=2`.
- **Our own device ID needs our own driver** (READ). `virtio_pci` attaches to every virtio PCI device.
  A child driver selects the device by type, however
  (`VIRTIO_SIMPLE_PNPINFO`/`VIRTIO_SIMPLE_PROBE`, `sys/dev/virtio/virtio.h:79-89`;
  example: `sys/dev/virtio/block/virtio_blk.c:284`). For the opgpu ID nothing would attach, so a small
  kernel module `opgpu(4)` on the `virtio_*` and `virtqueue_*` API is needed. The virtio core does not
  need to change.
- **ID limit** (READ): modern virtio PCI in FreeBSD accepts PCI device IDs
  `0x1040`–`0x107F` (`sys/dev/virtio/pci/virtio_pci_var.h:43-44`, `virtio_pci_modern.c:259-267`),
  that is virtio IDs 0–63. The opgpu ID must fall within this range.
- **Nothing on the QEMU side forces a fork**, apart from the patch from section 1. `vhost-user-test-device-pci`
  accepts any `virtio-id`, `num_vqs` and `config_size`. It also has BAR 4 for shared memory
  (`VIRTIO_DEVICE_PCI_SHMEM_BAR 4` in `hw/virtio/vhost-user-test-device-pci.c`), which I did not test.
- Note (READ): the name "test-device" suggests a test device. In v11.1.2 it is built by default
  (`default y`), but upstream may change this some day. This is a risk for ADR-003.

## Steps on the Legion

On Linux the distribution QEMU has vhost-user and memfd, and the kick goes through eventfd, so the patch
is not needed (ASSUMED, not checked).

1. `qemu-system-x86_64 -device help | grep vhost-user` (expected: `vhost-user-test-device-pci`,
   `vhost-user-blk-pci`).
2. Build the backend: `cd graphics/transport/vhost && cargo build --release`.
3. Run `tests/vhost/run_s09.py` with the stock QEMU and the path to the backend. In the script, change
   `memory-backend-shm` to `memory-backend-memfd,share=on` if shm does not work.
4. Compare latency and throughput with KVM (`-accel kvm`) and with TCG.

## Files

- `graphics/transport/vhost/`: backend `opgpu-vhost`.
- `tests/vhost/run_s09.py`: end-to-end scenario.
- `tools/qemu/run.sh`: variable `QEMU`, `bootindex=0` for the root disk.
- `tools/qemu/patches/vhost-user-kick-pipe.patch`: QEMU patch.
- Logs: `~/src/orbkit-dev/obj/s09/` (console.log, backend.log), `~/src/orbkit-dev/logs/s09-*`.
