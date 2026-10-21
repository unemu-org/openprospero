# opgpu ping: virtio ID, the opgpu(4) driver and an empty message over vhost-user

Tasks `op-5ry.33` (virtio ID, guest driver, measurement) and `op-bmr.8` (QEMU build recipe on
macOS, patch for upstream). Date: 2026-10-17. Mac (M5 Pro, macOS 27), QEMU 11.1.2 built by
`tools/qemu/build-qemu-macos.sh`, TCG, `-cpu EPYC-Rome`, 4 vCPU. Branch `spike/opgpu-ping` from
`5d0bc39`.

Markers:

- **MEASURED**: run here;
- **READ**: read in the QEMU or FreeBSD code, or in the virtio specification;
- **ASSUMED**: a conclusion.

## Contradictions with the architecture (first)

1. **Chapter 09 speaks of "its own virtio device ID ≤ 63". However, stock QEMU accepts only IDs that it
   knows by name** (READ, MEASURED):
   - `virtio_init()` calls `virtio_id_to_name()` (`hw/virtio/virtio.c:204-209`, 3796). This function
     has an `assert` on the index into the `virtio_device_names[]` table and on a non-empty name.
   - `vhost-user-test-device-pci,virtio-id=63` ends QEMU at once:
     `Assertion failed: (device_id < G_N_ELEMENTS(virtio_device_names)), function virtio_id_to_name`.
   - The table ends at 45 (SPI). IDs 14, 15 and 42–44 also have no name in it. Free IDs
     46–63 therefore cannot be used without a second change in QEMU.
   - I am not making this change (ADR-011: one patch). I chose an ID from the QEMU table that no
     driver supports (section 2).
   - If the architect prefers a "real" free ID (e.g. 63), a second, 1–2-line QEMU patch is needed.
     Upstream would probably not accept it in this form (ASSUMED).
2. **There were no other changes in QEMU.** The measurement ran on the same
   `vhost-user-kick-pipe.patch` patch. I also tested the patch proposed for upstream (section 1).

## Summary

**opgpu ping works. In TCG, an empty message with an interrupt has a median of 45 µs (p99 81 µs). The
trip through the queue alone, without an interrupt, takes 3–4 µs.**

10 000 pings per configuration, after 1000 warm-up pings (MEASURED, `tests/vhost/run_ping.py`,
`~/src/orbkit-dev/obj/png/results-10k-upstreampatch.json`):

| Back end | EVENT_IDX | Guest waits | median µs | p99 µs | min | max | errors |
|---|---|---|---|---|---|---|---|
| kick (waits for kick) | yes | interrupt | **45** | **81** | 5 | 175 | 0 |
| kick | yes | spin on used | 3 | 6 | 1 | 92 | 0 |
| kick | no | interrupt | 47 | 88 | 1 | 337 | 0 |
| kick | no | spin on used | 4 | 11 | 2 | 115 | 0 |
| poll (busy-poll avail) | yes | interrupt | 1 | 55 | 0 | 178 | 0 |
| poll | yes | spin on used | 1 | 9 | 0 | 174 | 0 |
| poll | no | interrupt | 35 | 73 | 0 | 175 | 0 |
| poll | no | spin on used | ≤1 | 3 | 0 | 47 | 0 |

A repeat with the `kick-pipe` patch (the default) for the kick back end gives the same numbers: 45/84, 4/10,
43/81, 4/11 µs (`~/src/orbkit-dev/obj/pngk`).

Resolution: the guest TSC in TCG has 1 µs steps (MEASURED: all results are multiples of
1000 ns). Medians "1" and "≤1" therefore mean "below resolution".

Conclusions (ASSUMED from the table):

- **The cost is the interrupt, not the queue.** A guest kick (MMIO write, pipe, `poll` in the back end)
  plus the response costs about 3–4 µs. An interrupt to the guest costs about 40 µs: a write to the
  call pipe, the QEMU main loop, MSI-X, the interrupt in TCG, the interrupt thread and `wakeup`.
- **EVENT_IDX alone does not help when there is one message in flight** (45 against 47 µs). It helps
  with a polling back end: the response arrives before the guest sleeps. `virtqueue_enable_intr`
  then returns "already pending" and no interrupt is needed (median 1 µs, the guest received 4877
  interrupts for 22 000 requests).
- **For opgpu:** a submit loop with a spin on the guest side, or with a polling back end, drops to
  single-digit µs. The interrupt path (fence → equeue) costs about 45 µs per event in TCG.
  On KVM I expect much less (irqfd); the steps on the Legion will show it.

## 1. QEMU build on macOS and the patch for upstream (`op-bmr.8`)

`tools/qemu/build-qemu-macos.sh` (MEASURED, both variants built and run):

- pinned version: `v11.1.2`, commit `4fc49f46dc95…`; the script checks HEAD and does not reset the tree;
- clones into `~/src/orbkit-dev/qemu-src` if it is not there;
- applies the patch idempotently: `QEMU_PATCH=kick-pipe` (default, patch from the ADR-011 register) or
  `QEMU_PATCH=upstream`; it switches between them and refuses when the tree has other changes;
- configure: `--enable-vhost-user --disable-vhost-net --enable-slirp --disable-docs
  --disable-werror --target-list=x86_64-softmmu`;
- installs into `~/src/orbkit-dev/qemu-vhost` and checks that `vhost-user-test-device-pci` is there;
- a rebuild after a patch change takes about 20 s.

`tools/qemu/run.sh`: `QEMU_VHOST=1` selects `$QEMU_PREFIX/bin/qemu-system-x86_64`
(default `~/src/orbkit-dev/qemu-vhost`), as long as `QEMU` is not set.

**Patch for upstream**: `tools/qemu/patches/upstream/0001-vhost-user-inject-kick-through-the-notifier.patch`.

- Instead of ignoring `EBADF`, `vhost_user_set_vring_kick()` sets the queue's host notifier
  (`event_notifier_set(virtio_queue_get_host_notifier(virtio_get_queue(dev->vdev, file->index)))`).
  `event_notifier_set()` writes until the write completes, retries on `EINTR` and treats `EAGAIN` as success.
- On Linux it is the same write to the same eventfd.
- `file->index` is the absolute queue index: `vhost_user_get_vq_index()` returns `idx` unchanged
  (READ, `hw/virtio/vhost-user.c:2699`). The only caller is `vhost_virtqueue_start()`
  (`hw/virtio/vhost.c:1461`), where `dev->vdev` is already set.
- `scripts/checkpatch.pl`: 0 errors, 0 warnings.
- Test (MEASURED): with this patch instead of `kick-pipe`, `tests/vhost/run_s09.py`
  passes (vhost-user-blk, exit 0), and so does the full measurement of 10 000 pings (table above).
- Nothing has been sent. Before sending, the address must be entered in `From:` and `Signed-off-by:`.
- Note (READ): the injected kick is in practice redundant. QEMU sets the host notifier at the start of
  the ioeventfd anyway (`hw/virtio/virtio.c:4378`), so the back end sees a kick at the start with both
  patches (MEASURED: "kick pending at start: true"). This is an argument in the mail that the fix is
  safe, not a rescue for the back ends.

## 2. virtio device ID

Choice: **6** ("ioMemory").

- Registry (READ, `oasis-tcs/virtio-spec` `content.tex`, table "Device Types", state 2026-10):
  - assigned: 1–13, 16–36 and 38–50;
  - not assigned: 14, 15, 37 and 51–63;
  - the spec says some IDs are "reserved for devices which are not currently defined in this
    standard";
  - there is no experimental or private range.
- FreeBSD limitation (READ): modern virtio PCI is PCI ID `0x1040`–`0x107F`, that is virtio
  ID 0–63 (`virtio_pci_var.h:43-44`).
- QEMU limitation (contradiction 1): the ID must have a name in `virtio_device_names[]`, that is 1–13,
  16–41 or 45.
- Among these, 6 is safe for a device outside the tree:
  - ID 6 is in the spec table as a name without a specification (no chapter on the device was ever written);
  - there is no driver for it in FreeBSD (`sys/dev/virtio/*`, list `VIRTIO_SIMPLE_PNPINFO`) or in
    Linux (ASSUMED: I know the lack of a Linux driver from memory, I did not check the tree);
  - QEMU has no device for it, and in `virtio-qmp.c` it is on the "No features" list, so
    `x-query-virtio-status` does not hit `g_assert_not_reached`;
  - ID 6 does not need legacy mode.
- Backup candidate: 10 ("mac80211 wlan"), for the same reasons.
- The driver takes the ID from the tunable `hw.opgpu.virtio_id`, and the runner from a constant, so a
  change is one number on each side.

## 3. Guest driver `opgpu(4)` (`kernel/sys/dev/virtio/opgpu/opgpu.c`)

- Module `LOCAL_MODULES` (`kernel/sys/modules/opgpu`). Added to the default list in
  `tools/build/build.sh` and `tools/build/mkimage.sh`. It compiles in the kernel build with `-Werror`
  (MEASURED).
- `probe`: `virtio_get_device_type(dev) == hw.opgpu.virtio_id`. The FreeBSD virtio core is unchanged.
- `attach`:
  - negotiates `VIRTIO_RING_F_EVENT_IDX` if the back end offers it and `hw.opgpu.event_idx=1`;
  - allocates one queue with an interrupt handler and `virtio_setup_intr`.
- Ping:
  - request 24 B (`SPEC.md` header + `u64 payload`, type `PING` 0x03) in a read-only descriptor;
  - response 24 B (`PONG` 0x04) in a write descriptor;
  - the driver checks the magic, the type, `seq` and the payload.
- Sysctl:
  - `dev.opgpu.0.ping=N` runs N pings and blocks until they finish;
  - `dev.opgpu.0.wait` = 0 (interrupt, `msleep`) or 1 (spin in `virtqueue_poll`, interrupts disabled);
  - the result is in `dev.opgpu.0.result` (n, errors, min, median, p99, max, average in ns);
  - `dev.opgpu.0.event_idx` and `dev.opgpu.0.intrs` for diagnostics.
- Time is measured by the TSC, converted through `tsc_freq`. The kernel timecounter in TCG also has
  1 µs steps.
- EVENT_IDX trap (MEASURED): with interrupts, `virtqueue_enable_intr()` must be retried before
  each sleep. After the first ping `used_event` stays in a different place, the back end stops
  interrupting and the driver waited 1 s (timeout). Now the loop calls `enable_intr` and, when it
  returns "already pending", does not sleep.

## 4. Back end (`graphics/transport/vhost`, `--opgpu`)

- `opgpu-vhost --socket S --opgpu [--poll]`:
  - serves PING → PONG (`src/ping.rs`);
  - offers `VERSION_1 | PROTOCOL_FEATURES | EVENT_IDX` and reads the confirmed features from
    `SET_FEATURES`.
- EVENT_IDX:
  - before waiting, the back end sets `avail_event` = `last_avail`;
  - it then sends an interrupt when `used_event` requires it (`vring_need_event`);
  - without EVENT_IDX it looks at `VRING_AVAIL_F_NO_INTERRUPT`.
- `--poll`:
  - the queue thread spins on `avail->idx`;
  - it tells the guest "do not kick" (`VRING_USED_F_NO_NOTIFY`, and with EVENT_IDX `avail_event` 0x8000 ahead);
  - it takes one host core per queue.
- Counter of requests, kicks (including idle ones) and interrupts, printed every 5 s and at the end.
- The virtio-blk mode from S09 still works: `run_s09.py` passes.

## 5. Runner

`tests/vhost/run_ping.py` (stdlib):

1. builds a disk image with `opgpu.ko` (it looks for it in `obj` or takes it from `--ko`);
2. starts the back end, then QEMU with `memory-backend-shm` and `vhost-user-test-device-pci,virtio-id=6`;
3. loads the module in the guest;
4. for EVENT_IDX 1/0 (`kenv` + `kldunload`/`kldload`) and for `wait` 0/1 it does a warm-up and N pings;
5. repeats everything for the `kick` and `poll` back ends.

Result: a table on stdout and `results.json` in `--out` (default `~/src/orbkit-dev/obj/png`; the path
must be short, because the socket lives there). Exit code 0 when every configuration has N pings and 0 errors.

```
tools/build/build.sh kernel     # opgpu.ko
tools/qemu/build-qemu-macos.sh
(cd graphics/transport/vhost && cargo build --release)
python3 tests/vhost/run_ping.py --qemu ~/src/orbkit-dev/qemu-vhost/bin/qemu-system-x86_64 \
  --backend <target>/release/opgpu-vhost -n 10000
```

A full run is 2 boots and 8 configurations of 10 000 pings each.

## Steps on the Legion (KVM)

1. Stock QEMU from the distribution: `qemu-system-x86_64 -device help | grep vhost-user-test-device`.
   The patch is not needed (eventfd), and neither is the build from the script.
2. `tools/build/build.sh kernel` (module `opgpu` is in `LOCAL_MODULES`).
3. `cd graphics/transport/vhost && cargo build --release`.
4. `ACCEL=kvm python3 tests/vhost/run_ping.py --qemu /usr/bin/qemu-system-x86_64 --backend …
   -n 10000 --out /tmp/png`. If `memory-backend-shm` does not work, replace it with
   `memory-backend-memfd,share=on`.
5. Expected (ASSUMED): the interrupt through irqfd instead of the QEMU main loop, so the median with
   an interrupt in single-digit µs. Kick through ioeventfd, so the spin under 2 µs.
6. Compare `results.json` with the Mac (`~/src/orbkit-dev/obj/png/results-10k-upstreampatch.json`).

## Files

- `tools/qemu/build-qemu-macos.sh`, `tools/qemu/run.sh` (`QEMU_VHOST=1`).
- `tools/qemu/patches/upstream/0001-vhost-user-inject-kick-through-the-notifier.patch`.
- `kernel/sys/dev/virtio/opgpu/opgpu.c`, `kernel/sys/modules/opgpu/Makefile`,
  `tools/build/build.sh` and `tools/build/mkimage.sh` (`opgpu` in `LOCAL_MODULES`).
- `graphics/transport/vhost/src/{main,ping,virtq,blk}.rs`.
- `graphics/protocol/SPEC.md`: `PING` 0x03 and `PONG` 0x04.
- `tests/vhost/run_ping.py`.
