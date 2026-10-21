# Hardening: opgpu transport and SPEC v1 (op-bmr.25)

Line-by-line review of the code from `main` @ `3bbc86f`. Date: 2026-10-18. Branch `harden/opgpu`.

Scope:

- `kernel/sys/dev/virtio/opgpu/opgpu.c` (the opgpu(4) driver) and its module;
- `graphics/transport/vhost` (back end `opgpu-vhost`): `main.rs`, `mem.rs`, `virtq.rs`,
  `blk.rs`, `ping.rs`; new `proto.rs`;
- `graphics/protocol/SPEC.md`: rewritten as v1;
- `tests/vhost/run_ping.py`, `tests/vhost/run_robust.py`;
- the opgpu part of `tools/qemu`: `build-qemu-macos.sh`, `patches/vhost-user-kick-pipe.patch`,
  `patches/vhost-user-base-reconnect.patch`.

Rules: ADR-010 (remove unused code) and the S11 rules from chapter 09.

## Summary

- **44 findings** (31 from the first review and 13 from the second, independent review, point 1a):
  23 bug (1 in the test runner), 9 ABI risk, 1 test gap, 2 style, 2 diagnostic-only code,
  2 unsafe, 4 design, 1 not applicable.
- **34 fixed, 10 unchanged:** 6 won't fix with a justification, 3 reviewed with no remarks, 1 not
  applicable.
- **Tests (MEASURED):** `cargo test` 22/22; `cargo clippy --all-targets -- -D warnings` clean
  (it was not clean on `main`). VM on our own QEMU 11.1.2 (TCG): the `harden` scenario in
  `run_robust.py` all checks PASS; scenarios `fds` and `shm` OK; `run_ping.py`
  see point 4.
- **SPEC v1:** SUBMIT with an ordered list of CCB/DCB and `flip_token`; FLIP with `flip_mode` and
  index −1; the `/dev/dce` label area in MAP; QUEUE_MAP/QUEUE_UNMAP and the doorbell page; LABEL with
  `int_sel`; 0x51 = SUBMIT_COMPLETE; deduplication by `seq`; dead transport. In code: v1 header,
  parsing and validation of the new messages, stubs that answer ERROR NOT_IMPLEMENTED.

## 1. Findings

Line numbers from `main` @ `3bbc86f`. `K` is the kernel, `R` the Rust back end, `T` the tests, `Q`
`tools/qemu`.

| # | File:line | Weight | Finding | Fix |
|---|---|---|---|---|
| K1 | `opgpu.c:558–590`, `604–622` | bug | The sysctls sit in the device context, which FreeBSD frees only after `detach` returns. `detach` destroys `sc->run` and `sc->mtx` earlier. A `kldunload` during `ping=300000` or a parallel `sysctl` could enter the handler on destroyed locks (READ: `sysctl_ctx_free` waits for `oid_running`, but only after detach) | **fixed**: own `sysctl_ctx_list` in the softc; `sysctl_ctx_free` at the start of `detach` waits for running handlers and returns an error (`EBUSY`) before anything is destroyed. Test: `harden` (kldunload during `ping=300000`, then `kldload`) |
| K2 | `opgpu.c:221`, `574` | bug | `timeout_ms` is a plain `SYSCTL_ADD_INT` RW: 0 or a negative value gives a deadline in the past or a wrapped `uint64_t`, that is an immediate timeout or an endless wait | **fixed**: own handler, range 1–60000, write under `sc->run`. Test: `harden` (0, −5, 70000 rejected) |
| K3 | `opgpu.c:169–174` | bug | `tsc_ns` multiplies `cycles * 1000000000` before dividing: `uint64_t` overflow after ~6 s at 3 GHz (READ) | **fixed**: integer and fractional part separately. Test: ping with a long time in `harden` (values monotonic) |
| K4 | `opgpu.c:176–190` | ABI risk | `opgpu_reap` does not check the length of the reply from the used ring: a shorter reply is read as a full one (leftovers from the previous use of the buffer) | **fixed**: a reply shorter than `sizeof(rsp)` counts as stale |
| K5 | `opgpu.c:194`, `213`, `298` | ABI risk | The dead transport has no defined behaviour: each call waits the full timeout, `ENOSPC` means "no slot" once and "back end gone" another time | **fixed** per SPEC v1: no free slot or a failed reinit sets `dead`; then `ENXIO` at once, one log entry, cleared only by `reset`. New sysctl `dev.opgpu.N.dead`. Test: `harden` (kill the back end, `dead=1`, fast `ENXIO`, one line in `dmesg`) |
| K6 | `opgpu.c:216` | ABI risk | Requests have `version = 0`, SPEC did not version the header | **fixed**: `OPGPU_VERSION 1`; the back end accepts 0 and 1 for PING/SUM, v1 types only with version 1 |
| K7 | `tests/vhost/run_robust.py` | test gap | No test of `kldunload` during requests and no test of sysctl limits | **fixed**: `harden` scenario with PASS/FAIL and exit code 1 |
| K8 | `opgpu.c:551`, `604–622` | design | An interrupt after `virtio_stop` in detach: the handler may still run | **won't fix**: the standard FreeBSD virtio driver pattern (READ: `virtio_blk`, `virtio_console`); `virtio_stop` resets the device under `sc->mtx`, and the handler takes the same mutex |
| K9 | `opgpu.c:560–571` | diagnostic code | The sysctls `ping`, `shm_bench`, `ram_bench`, `wait` are S09 tools, not API | **won't fix** until M5: the only source of numbers for `run_ping.py` and `run_robust.py`; ADR-010 says to remove unused code, and these are used by tests. Remove when a real SUBMIT appears |
| K10 | `opgpu.c` (76 lines > 80 columns) | style | style(9) wants 80 columns | **won't fix**: the file keeps to 100 columns like the rest of the repo code; the change would only move the diff |
| R1 | `mem.rs:56–66` | bug | `gpa()`/`uva()` compute `addr + len` without a check: a range from the guest that wraps past 2^64 passes the bounds test and gives a pointer outside the region | **fixed**: `checked_add`. Test: `ranges_that_wrap_are_refused` |
| R2 | `mem.rs:34–54` | bug | `add()` accepts a region of size 0 and a region whose end overflows `u64`; on refusal the fd is not closed | **fixed**: refusal and `close(fd)`; `Drop` skips `munmap` when `map_len == 0`. Test: `regions_whose_end_overflows_are_refused` |
| R3 | `virtq.rs:36` | bug | `Queue::new` accepts size 0 (division by zero in `% num`) and a size that is not a power of 2 | **fixed**: 1–32768, power of 2. Size tests |
| R4 | `virtq.rs:89–115` | bug | A descriptor with `VIRTQ_DESC_F_INDIRECT` is read as data: the back end wrote into the guest's descriptor table | **fixed**: `pop` returns an error for indirect (the feature is not negotiated). Tests: bad head, loop, indirect, good chain |
| R5 | `main.rs:177–178` | bug | `u32_at`/`u64_at` call `unwrap()` on a slice: a payload from the front end that is too short panics the process | **fixed**: they return `Option`; `handle_request` gives `InvalidData`. Test: `short_payloads_and_bad_rings_are_none` |
| R6 | `main.rs:501–550` | bug | Ring index `% 8`: ring 9 silently lands in ring 1 | **fixed**: `ring_of()` rejects ≥ 8 |
| R7 | `main.rs:163`, `447`, `558–560` | bug | `vec![0u8; size]` with a size from the front end (up to 4 GiB), GET_CONFIG with any `size` | **fixed**: `MAX_PAYLOAD` 64 KiB, `MAX_CONFIG` 256; SET_MEM_TABLE checks the number of regions against the length |
| R8 | `main.rs:386`, `459` | bug | Fds from messages that do not use them stay open; a replaced `backend_fd` too | **fixed**: `close_fds()` for unused ones, closing of the old `backend_fd`. VM test: `fds` scenario (8 stale fds) |
| R9 | `main.rs:209` | bug | A panic of the worker thread gives `join().unwrap_or(0)`: the ring silently rewinds to 0 and repeats all requests | **fixed**: the panic is logged, `last_avail` stays at the last known value |
| R10 | `blk.rs:53`, `62`, `83` | bug | `sector * 512` and `written +=` without a check: a sector > 2^55 wraps the offset | **fixed**: `checked_mul`/`checked_add`, status `IOERR`. Test: `a_sector_past_2_64_is_an_io_error` |
| R11 | `ping.rs:97`, `103` | ABI risk | Unknown type: no reply, the kernel waits the full timeout | **fixed**: ERROR NOT_IMPLEMENTED |
| R12 | `ping.rs:85–90` | ABI risk | The header version is not checked | **fixed**: wrong version = ERROR BAD_MESSAGE; wrong magic = no reply (not our traffic) |
| R13 | `ping.rs` (whole) | ABI risk | No deduplication: a back end restart repeats requests (`last_avail = used`), so delivery is at-least-once, and a repeated SUBMIT would run twice | **fixed**: `proto::Dedup`, a window of 64 replies, older `seq` = STALE. Tests in `proto.rs` and `ping.rs` |
| R14 | `blk.rs:59`, `ping.rs` | unsafe | `&mut [u8]` via `from_raw_parts_mut` on guest memory: the guest can change it in parallel, so formally this is aliasing UB | **won't fix** for now: the code only copies bytes (`copy_from_slice`), with no decision based on a double read. Proposal 2 below |
| R15 | `mem.rs:19–20` | unsafe | `unsafe impl Send/Sync for Region` | reviewed: the region is a fixed mapping living longer than the threads (`Arc`), with no mutable state. Unchanged |
| R16 | all of `src/` | style | `clippy -D warnings` did not pass on `main` (among others `type_complexity` in `recv`) | **fixed**: alias `Received`, `#[allow(dead_code)]` with a comment for the LABEL/SUBMIT_COMPLETE encoders (M5) |
| R17 | `main.rs:7–11`, `180–200` | diagnostic code | `--bench`, `--scan` are S09 diagnostics | **won't fix**: used for the measurements in chapter 09; remove together with K9 |
| R18 | `main.rs` (listener) | design | The listener serves one connection at a time | **won't fix**: one front end per socket by design (QEMU); the second client waits |
| R19 | — | not applicable | The S11 rule on the MAP table | the transport itself does not translate addresses; the rule comes with MAP in M5 |
| T1 | `tests/vhost/run_ping.py:97` | bug (test) | The result regex does not know the `timeouts=` and `stale=` fields that `opgpu.c` already prints on `main`: no row matches, the runner always ends with code 1 and an empty table | **fixed**: optional fields in the regex |
| Q1 | `patches/vhost-user-base-reconnect.patch` | design | Does the reconnect lose the `vqs` table (memset in `vhost_dev_cleanup`)? | reviewed: `vub_disconnect` frees `vqs` before cleanup (READ, QEMU 11.1.2 `hw/virtio/vhost-user-base.c:253–266`). Unchanged |

Fixed: K1–K7, R1–R13, R16, T1. Won't fix: K8, K9, K10, R14, R17, R18. No remarks: R15, Q1.
Not applicable: R19.

## 1a. Second review

Independent review of branch `harden/opgpu` @ `17ce1f9` (line numbers from this commit). S1 and S2
were confirmed by the coordinator.

| # | File:line | Weight | Finding | Fix |
|---|---|---|---|---|
| S1 | `ping.rs:37` | bug | `sum_once` reads with `read_volatile` through a `*const u64` at an offset or gpa from the guest, without an alignment check: UB, a debug build panics | **fixed**: byte-wise read (`[u8; 8]`, alignment 1). Test: `sums_at_unaligned_addresses` (gpa 0x2001) |
| S2 | `virtq.rs:40` | bug | `Queue::new` accepts unaligned ring addresses; every u16/u32/u64 read and write on them is UB | **fixed**: virtio 1.x, desc % 16, avail % 2, used % 4, also after translation to a back end pointer. Test: `unaligned_rings_are_refused` |
| S3 | `ping.rs:123` | bug | SUM_RAM without a length limit: the guest stalls the thread over the whole RAM | **fixed**: limit 64 MiB, above it ERROR `BAD_ADDRESS`; `ram_bench` in the kernel is also limited to 64 MB. Tests: `transport_checks_answer_bad_requests_with_errors`, VM (`ram_bench=65` rejected, 64 sums) |
| S4 | `ping.rs:118` | bug | SUM_SHM/SUM_RAM out of range: no reply; 8 such requests take all slots and kill the transport | **fixed**: ERROR `BAD_ADDRESS` with the `seq` of the request. Test as S3 |
| S5 | `ping.rs:111`, `opgpu.c:244` | ABI risk | PING/SUM_* without a length check (SPEC header rule); SPEC said the PING body is 8 bytes, while the kernel always sent 16 | **fixed**: the body must be 16 bytes, otherwise `BAD_MESSAGE`; SPEC describes PING/PONG and `*_ACK` as `u64, u64`, the reply buffer ≥ 32 bytes |
| S6 | `main.rs:157`, `185` | bug | Fds from SCM_RIGHTS leak on a too-short header and on an error of `read_exact` | **fixed**: every error path closes the fds. Test: `fds_of_a_broken_message_are_closed` (number of entries in `/dev/fd`) |
| S7 | `proto.rs:259`, `263` | bug | A `seq` far ahead (newest + 0x7fffffff) becomes the newest, so every later real `seq` is STALE | **fixed**: `Dedup::admit` for each request with a valid header; more than 64 before the last = `BAD_MESSAGE`, without changing state. Tests: `a_seq_far_ahead_is_refused_and_does_not_poison_the_window`, `a_seq_far_ahead_gets_bad_message_and_later_requests_still_work` |
| S8 | `blk.rs:59`, `73` | bug | virtio-blk does not check the buffer direction (`write`) against T_IN/T_OUT | **fixed**: wrong direction or a writable header = `S_IOERR`. Test: `buffers_in_the_wrong_direction_are_io_errors` |
| S9 | `opgpu.c:667` | bug | Detach waits in `sysctl_ctx_free` until a running ping or bench ends (minutes) | **fixed**: a `detaching` flag (under `sc->mtx`, with `wakeup`); a run ends at the next request, a request in flight gets `ECANCELED`. Question ❓: `sysctl_ctx_free` does not leave half a context (READ, `kern_sysctl.c:618–664`): `EBUSY` comes only from a dry run, after which all oids are registered again; the real removal does not fail (panic on a broken tree). Returning `EBUSY` from detach is therefore safe, and the flag is then cleared. VM test: `kldunload` during `ping=300000` takes 0 s (≤ 3 s) |
| S10 | `opgpu.c:496` | bug | `ram_bench` frees the buffer after `ETIMEDOUT`, while the back end may still read it by physical address | **fixed**: after `ETIMEDOUT`/`ECANCELED` the buffer is not freed, counter `dev.opgpu.N.bench_leaked`, one log line. VM test: stopped back end (`SIGSTOP`), `ram_bench=1` → `error=60`, `bench_leaked=1`; after `SIGCONT` the late reply is collected as stale, pings continue |
| S11 | `opgpu.c:601` | design | The attach error path after `virtio_alloc_virtqueues`/`virtio_setup_intr`: does the bus free the vq? | reviewed (READ): `device_attach` calls `BUS_CHILD_DETACHED` after an error (`subr_bus.c:2633`), and `vtpci_child_detached` → `vtpci_release_child_resources` frees the interrupts and queues (`virtio_pci.c:203`). After `virtio_setup_intr` there is no error path left. Unchanged |
| S12 | `SPEC.md` (header), `ping.rs`, `opgpu.c` | ABI risk | SPEC: the connection starts with `HELLO`, `seq` from 1 after a reset. Code: HELLO = NOT_IMPLEMENTED, the kernel counts `seq` across resets, the dedup window survives a reset | **fixed** minimally: the kernel starts `seq` at 1 on each device initialization (attach, reset); the back end clears the window when a ring starts at index 0 (a fresh ring after a driver reset; a resumed ring keeps it). SPEC describes v1 as it works; `HELLO`/`HELLO_ACK` and the GPU exception event are marked as M5. Test: `a_seq_far_ahead_is_refused_and_does_not_poison_the_window` (after `clear` seq 1 is new) |
| S13 | `proto.rs`, `SPEC.md` | ABI risk | `ring_log2` 4…40 is in the code, not in SPEC; SUBMIT does not check `queue`, although SPEC says 0 is graphics | **fixed**: both ranges in SPEC; SUBMIT with `queue` ≠ 0 = `BAD_MESSAGE` (compute work goes through the `QUEUE_MAP` rings). Test in `submit_counts_and_lengths_from_the_guest_are_checked` |

## 2. SPEC v1 (`graphics/protocol/SPEC.md`)

Changes against draft 0 (the list is also in SPEC itself, section "Changes from draft 0"):

- **Header:** magic `OPGP`, version 1, type, length, `seq`. A reply carries the `seq` of the request.
  Wrong length or fields = ERROR BAD_MESSAGE.
- **Dedup:** at-least-once delivery (a back end restart repeats the ring). The back end remembers the
  last 64 replies; a repeated `seq` gets the same reply, an older one than the window gets STALE.
- **Dead transport:** all slots taken after a timeout, or a failed reinit = `ENXIO` at once for
  each call, one log entry, cleared by `reset`.
- **SUBMIT:** `ctx, queue, submit_id, flip_token, flags(0), count(1–128)` and an ordered list of
  `{va, dwords, kind}` (CCB/DCB); length = 32 + 16 × count.
- **FLIP:** `buffer_index = 0xffffffff` means blank; `flip_mode` 1–6; `flip_arg`; `submit_id`.
- **MAP:** bits 12–15 of `attr`: 0 process memory, 1 the `/dev/dce` label area, 2 doorbell page.
- **QUEUE_MAP 0x32 / QUEUE_UNMAP 0x34;** 0x33 reserved for DOORBELL.
- **LABEL 0x50:** `ctx, va, value, width, int_sel`.
- **0x51 = SUBMIT_COMPLETE.**
- **ERROR codes:** 1 BAD_MESSAGE, 2 NOT_IMPLEMENTED, 3 STALE, 4 BAD_ADDRESS, 5 BAD_PACKET,
  6 NO_CONTEXT.
- **Dump files:** version 1.

In code (as the task required): v1 header in the kernel and the back end, full parsing and validation of
SUBMIT, FLIP, QUEUE_MAP, QUEUE_UNMAP in `proto.rs`, dedup in `ping.rs`. The handlers are stubs
(reply ERROR NOT_IMPLEMENTED, remembered in the dedup window). LABEL and SUBMIT_COMPLETE have
encoders only.

## 3. Proposals (for beads, no changes in `docs/architecture/`)

1. Chapter 09 may name SPEC v1 as the source of the message layout instead of the draft 0 description
   (architect's decision).
2. Before M5: reading guest memory through `ptr::read_volatile`/a copy into a buffer instead of
   `&mut [u8]` (R14), before the back end starts parsing PM4 packets from guest memory (double read =
   TOCTOU).
3. Remove `ping`, `shm_bench`, `ram_bench`, `--bench`, `--scan` (K9, R17), once SUBMIT is real and
   `run_ping.py` moves to SUBMIT with NOP.

## 4. Tests (MEASURED)

- `cargo test` in `graphics/transport/vhost`: 22/22 after the second review (mem 2, virtq 3, main 2,
  blk 2, proto 7, ping 6). Each virtq test checks several cases.
- `cargo clippy --all-targets -- -D warnings`: clean, run at the end.
- `tests/vhost/run_robust.py --scenarios harden` on QEMU 11.1.2 with `kick-pipe` (TCG, macOS):
  `timeout_ms` 0, −5, 70000 rejected; ping 500 without errors; `kldunload` during
  `ping=300000` ends without a panic; `kldload` after it works; after killing the back end `dead=1`;
  the next call `ENXIO` at once, one line in `dmesg`. Exit code 0. After the second review
  (last kernel commit) also: `kldunload` during a run takes 0 s; `ram_bench=65`
  rejected, 64 MB sums correctly; `ram_bench` with a stopped back end → `error=60`,
  `bench_leaked=1`, late reply collected as stale (`stale=1`), 100 pings without errors.
  All 10 checks PASS, exit code 0.
- `run_robust.py --scenarios fds,shm`: back end fd count constant (8), SHM sums correct.
- `run_ping.py -n 2000` (after fix T1): 8/8 rows, 0 errors, exit code 0. TCG medians:
  back end kick 118–130 µs with interrupt, 8–9 µs with polling; back end `--poll` 1–76 µs.
  After the second review again 8/8, 0 errors, exit code 0 (medians 43–191 µs with interrupt,
  1–11 µs with polling; the host was loaded). TCG numbers are not target numbers (KVM on the
  Legion).

## Steps on the Legion

1. `run_robust.py --scenarios harden --recover` from QEMU with `QEMU_EXTRA=vhost-user-base-reconnect`
   on Linux: a back end restart and `sysctl dev.opgpu.0.reset=1` should clear `dead` and give
   ping without errors. On macOS QEMU 11.1.2 breaks off here ("ring restore failed: -22", known,
   `docs/research/opgpu-vhost-robust.md`), so recovery is unverified (ASSUMED).
2. `run_ping.py` on KVM for latency numbers without TCG.
