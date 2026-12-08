/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Copyright (c) 2026 Mikołaj Mikołajczyk
 *
 * opgpu(4): guest side of the OpenProspero GPU transport (chapter 09, op-5ry.33, op-5ry.34).
 *
 * Attaches to the virtio device with type OPGPU_VIRTIO_ID, which QEMU exposes through
 * vhost-user-test-device-pci,virtio-id=6 and the opgpu-vhost back end serves
 * (graphics/transport/vhost, --opgpu). One virtqueue; requests and replies are 32-byte messages
 * with the graphics/protocol/SPEC.md header: PING/PONG, and the transport checks SUM_SHM and
 * SUM_RAM (the back end sums a range of the shared-memory BAR or of guest RAM).
 *
 *   sysctl dev.opgpu.0.wait=0|1          0: sleep until the interrupt, 1: spin on the used ring
 *   sysctl dev.opgpu.0.timeout_ms=1000   control timeout
 *   sysctl dev.opgpu.0.submit_timeout_ms=60000   execution/scanout/bulk-read timeout
 *   sysctl dev.opgpu.0.ping=10000        runs 10000 pings, returns when done
 *   sysctl dev.opgpu.0.result            "n=… err=… timeouts=… min=… median=… p99=… max=… mean=… ns"
 *   sysctl dev.opgpu.0.reset=1           re-initialise the device (virtio reset, fresh rings)
 *   sysctl dev.opgpu.0.shm_bench=MB      write MB into the BAR 4 region, have the back end sum it
 *   sysctl dev.opgpu.0.ram_bench=MB      the same with a contiguous guest-RAM buffer (by address)
 *   sysctl dev.opgpu.0.bench_result
 *
 * A request that times out stays in the ring. The back end may still answer it (after a restart
 * QEMU hands the ring back with last_avail = used, so the request is served again): before each
 * request the driver drains such stale replies, matching them by cookie, and counts them.
 *
 * Latency uses the cycle counter (TSC on amd64, CNTVCT on arm64), converted with
 * OPGPU_CYCLE_FREQ (the timecounter has 1 us steps in TCG).
 * EVENT_IDX is negotiated when the back end offers it and hw.opgpu.event_idx=1 (default), read
 * at attach: kenv hw.opgpu.event_idx=0; kldunload opgpu; kldload opgpu.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/bus.h>
#include <sys/kernel.h>
#include <sys/jail.h>
#include <sys/kthread.h>
#include <sys/proc.h>
#include <compat/sce/sce_hid.h>
#include "../../../../../graphics/protocol/input.h"
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/module.h>
#include <sys/mutex.h>
#include <sys/rman.h>
#include <sys/sglist.h>
#include <sys/sx.h>
#include <sys/sysctl.h>
#include <sys/time.h>

#include <vm/vm.h>
#include <vm/pmap.h>

#include <machine/bus.h>
#include <machine/clock.h>
#include <machine/cpu.h>
#include <machine/cpufunc.h>
#include <machine/resource.h>

#include <dev/pci/pcireg.h>
#include <dev/virtio/virtio.h>
#include <dev/virtio/virtqueue.h>
#include <dev/virtio/opgpu/opgpu.h>
#include "virtio_if.h"

/* Latency counter (see the header comment): the TSC on amd64, the generic
 * timer's virtual count on arm64. get_cyclecount() is rdtsc() on amd64. */
#if defined(__amd64__)
#define	OPGPU_CYCLE_FREQ	tsc_freq
#elif defined(__aarch64__)
#define	OPGPU_CYCLE_FREQ	READ_SPECIALREG(cntfrq_el0)
#else
#error "opgpu.c: unsupported architecture"
#endif

/*
 * Device type 6 ("ioMemory"). It has to be a type QEMU knows by name: virtio_init() asserts that
 * the ID is in virtio_device_names[] (hw/virtio/virtio.c), so any ID the spec has not allocated
 * (14, 15, 46-63) aborts QEMU with vhost-user-test-device-pci. Among the named ones, 6 is listed as
 * reserved in the virtio spec's device table, has never had a specification, and has no driver in
 * FreeBSD or Linux, so nothing else in the guest claims it. Overridable with the loader tunable
 * hw.opgpu.virtio_id (the QEMU side is virtio-id=6 in tests/vhost/run_ping.py).
 */
#define	OPGPU_VIRTIO_ID		6

#define	OPGPU_MAGIC		0x5047504fu	/* 'OPGP' */
#define	OPGPU_MSG_PING		0x03
#define	OPGPU_MSG_PONG		0x04
#define	OPGPU_MSG_SUM_SHM	0x05		/* payload = offset in the shmem region, arg = len */
#define	OPGPU_MSG_SUM_SHM_ACK	0x06		/* payload = sum of the u64 words */
#define	OPGPU_MSG_SUM_RAM	0x07		/* payload = guest-physical address, arg = len */
#define	OPGPU_MSG_SUM_RAM_ACK	0x08
#define	OPGPU_MAX_PINGS		1000000
#define	OPGPU_VERSION		1		/* graphics/protocol/SPEC.md v1 */
#define	OPGPU_TIMEOUT_MAX_MS	60000
#define	OPGPU_SHM_BAR		4		/* VIRTIO_DEVICE_PCI_SHMEM_BAR in QEMU */

struct opgpu_msg {
	uint32_t	magic;
	uint16_t	version;
	uint16_t	type;
	uint32_t	length;		/* bytes after the header */
	uint32_t	seq;
	uint64_t	payload;
	uint64_t	arg;
} __packed;
CTASSERT(sizeof(struct opgpu_msg) == 32);
CTASSERT(OPGPU_PAD_BUTTONS == SCE_HID_PAD_BUTTONS);

/* One in-flight slot: the cookie the ring hands back. */
struct opgpu_req {
	uint32_t cookie_kind;
	struct opgpu_msg	req;
	uint64_t		gap;	/* sglist_append() merges adjacent ranges into one segment */
	struct opgpu_msg	rsp;
	struct sglist		*sg;
	int			 busy;	/* still in the ring (e.g. after a timeout) */
};

#define	OPGPU_NREQ	8
#define OPGPU_NRX 64
#define OPGPU_NLIVE 16
enum opgpu_watchdog_class {
	OPGPU_WATCHDOG_CONTROL,
	OPGPU_WATCHDOG_FLIP,
	OPGPU_WATCHDOG_EXECUTION
};
/* Caller ownership ends only on synchronous return; descriptor storage is separate. */
struct opgpu_outstanding {
	struct opgpu_transfer *transfer;
	uint32_t first_seq;
	unsigned pending;
	uint64_t order, published_order;
	bool published, publishing, completed;
	enum opgpu_watchdog_class watchdog_class;
};
struct opgpu_live_slot {
	uint32_t cookie_kind;
	void *buffer;
	struct sglist *sg;
	bool busy;
	struct opgpu_outstanding *owner;
};

struct opgpu_softc {
	/* Input has its own queue, serialization and sleeping producer thread. */
	/* Lock order: run -> pad_run -> mtx, omitting locks not needed.
	 * Queue-0 callers retain run while dropping mtx during waits. The
	 * producer never takes run; HID calls run outside mtx. pad_run
	 * serializes the producer with reset. */
	struct virtqueue *pad_vq;
	struct sx pad_run;
	struct prison *pad_prison;
	struct thread *pad_thread;
	struct sglist *pad_sg;
	void *pad_buffer;
	bool pad_ready, pad_stop, pad_busy, pad_failed, pad_late, pad_bound, pad_neutral, pad_active;
	uint64_t pad_epoch, pad_sample, pad_deadline;
	uint32_t pad_seq;
	uint64_t pad_updates, pad_timeouts, pad_stale, pad_errors;

	eventhandler_tag transport_tag;
	uint64_t epoch;
	struct opgpu_live_slot command[OPGPU_MAP_BATCH], rx[OPGPU_NRX];
	uint64_t live_commands, live_batches, live_max_batch, next_order, next_published;
	uint64_t completion_gen;
	unsigned nrx;
	struct opgpu_outstanding outstanding[OPGPU_NLIVE];
	bool event_seen, resetting;
	uint32_t event_seq;
	device_t		 dev;
	struct mtx		 mtx;		/* virtqueue and wakeups */
	struct sx		 run;		/* live readers; exclusive benchmarks/reset */
	struct virtqueue	*vq;
	uint64_t		 features;
	struct opgpu_req	*reqs;		/* OPGPU_NREQ slots */
	int			 wait_poll;
	int			 timeout_ms;
	int			 submit_timeout_ms;
	int			 event_idx;
	uint32_t		 seq;
	uint64_t		 intrs;
	uint64_t		 stale;		/* late replies drained */
	uint64_t		 resets;
	int			 dead;		/* SPEC v1 dead transport: requests fail ENXIO */
	int			 detaching;	/* detach waits: runs stop at the next request */
	uint64_t		 bench_leaked;	/* ram_bench buffers left to a back end still in them */
	struct sysctl_ctx_list	 sysctl;	/* freed first in detach */
	struct opgpu_msg	 bad;		/* last reply that did not match (diagnostics) */
	char			 result[200];
	char			 bench_result[200];
	/* BAR 4: the device's shared-memory region (QEMU VIRTIO shared memory, SHMEM_MAP). */
	struct resource		*shm;
	int			 shm_rid;
	struct resource_map	 shm_map;
	bool			 shm_mapped;
	uint64_t		 shm_size;
};

static int opgpu_virtio_id = OPGPU_VIRTIO_ID;
static int opgpu_event_idx = 1;
SYSCTL_NODE(_hw, OID_AUTO, opgpu, CTLFLAG_RD | CTLFLAG_MPSAFE, 0, "opgpu transport");
SYSCTL_INT(_hw_opgpu, OID_AUTO, virtio_id, CTLFLAG_RDTUN, &opgpu_virtio_id, 0,
    "virtio device type opgpu attaches to");
SYSCTL_INT(_hw_opgpu, OID_AUTO, event_idx, CTLFLAG_RDTUN, &opgpu_event_idx, 0,
    "negotiate VIRTIO_RING_F_EVENT_IDX when offered");

static MALLOC_DEFINE(M_OPGPU, "opgpu", "opgpu transport");

static struct virtio_feature_desc opgpu_feature_desc[] = {
	{ 0, NULL }
};

/* Input production handler. No active GPU context or host-selected jail. The
 * caller owns pad_run, holds this exact prison and a dependency on orbis. */
static int
opgpu_pad_deliver(struct opgpu_softc *sc, const void *buffer, uint32_t size)
{
	struct opgpu_pad_frame f;
	int error;

	if (size != sizeof(f))
		return (EPROTO);
	memcpy(&f, buffer, sizeof(f));
	if (f.magic != OPGPU_MAGIC || f.version != 1 || f.type != OPGPU_PAD_STATE ||
	    f.length != 24 ||
	    f.revision != OPGPU_PAD_REVISION || f.slot != 0 || f.attached > 1 ||
	    (f.buttons & ~OPGPU_PAD_BUTTONS) != 0 || (!f.attached && f.buttons != 0) ||
	    f.epoch == 0 || f.sample == 0)
		return (EPROTO);
	/* A returned old descriptor is safe to retire, but must never update HID
	 * or acknowledge a sample in the current session. Sequences wrap. */
	if (f.epoch != sc->pad_epoch || (int32_t)(f.seq - sc->pad_seq) < 0)
		return (ESTALE);
	if (f.seq != sc->pad_seq || f.sample < sc->pad_sample)
		return (EPROTO);
	if (sc->pad_prison == NULL)
		return (EAGAIN);
	if (f.sample == sc->pad_sample && !sc->pad_neutral)
		return (0);
	/* The authored boot/login producer shares this exact pad slot. Acknowledge
	 * detached host samples without touching HID until the first host attach.
	 * Once active, this producer owns releases too, until the epoch ends. */
	if (!sc->pad_active && !f.attached) {
		sc->pad_sample = f.sample;
		return (0);
	}
	error = sce_hid_pad_set(sc->pad_prison, f.attached != 0, f.buttons);
	if (error == 0) {
		sc->pad_active = true;
		sc->pad_sample = f.sample;
		sc->pad_neutral = false;
		sc->pad_updates++;
	} else {
		sc->pad_errors++;
		if (sc->pad_errors <= 8)
			device_printf(sc->dev, "pad HID delivery error %d; retrying sample\n", error);
	}
	/* Do not acknowledge a failed application. The next poll asks for this
	 * same sample, even when the producer itself returned EPROTO/EINVAL. */
	return (error == 0 ? 0 : EAGAIN);
}

static void
opgpu_pad_release(struct opgpu_softc *sc)
{
	if (sc->pad_prison != NULL) {
		if (sc->pad_active)
			(void)sce_hid_pad_set(sc->pad_prison, false, 0);
		prison_free(sc->pad_prison);
		sc->pad_prison = NULL;
	}
	sc->pad_active = false;
}

static void
opgpu_pad_step(struct opgpu_softc *sc)
{
	struct opgpu_pad_frame response, request;
	struct prison *pr;
	bool stopped, alive;
	uint64_t epoch;
	uint32_t size;
	void *cookie;
	int error;

	mtx_lock(&sc->mtx);
	/* A refused detach must leave the input binding usable. Only an
	 * actual producer stop (after sysctl removal succeeds) tears it down. */
	stopped = sc->dead || sc->pad_stop;
	epoch = sc->epoch;
	mtx_unlock(&sc->mtx);
	if (stopped) {
		opgpu_pad_release(sc);
		return;
	}
	if (sc->pad_epoch != epoch) {
		opgpu_pad_release(sc);
		sc->pad_epoch = epoch;
		sc->pad_sample = sc->pad_seq = 0;
		sc->pad_deadline = get_cyclecount() + OPGPU_CYCLE_FREQ;
		sc->pad_failed = sc->pad_late = sc->pad_bound = sc->pad_neutral = false;
		/* Keep any old descriptor/buffer owned by the host until dequeue.
		 * Its epoch will be rejected before the new session starts polling. */
	}
	if (sc->pad_failed)
		return;
	if (sc->pad_prison == NULL) {
		if (sc->pad_bound)
			return; /* never bind a replacement jail in this epoch */
		/* Same administrator-selected exact name as imgact_sce and the
		 * original-service launcher. Never broaden to a parent jail. */
		sx_slock(&allprison_lock);
		pr = prison_find_name(&prison0, "sony");
		if (pr != NULL) {
			if (prison_isalive(pr)) {
				prison_hold_locked(pr);
				prison_unlock(pr);
			} else {
				prison_unlock(pr);
				pr = NULL;
			}
		}
		sx_sunlock(&allprison_lock);
		if (pr == NULL)
			return;
		sc->pad_prison = pr;
		sc->pad_bound = true;
	}
	prison_lock(sc->pad_prison);
	alive = prison_isalive(sc->pad_prison);
	prison_unlock(sc->pad_prison);
	if (!alive) {
		opgpu_pad_release(sc);
		return;
	}
	mtx_lock(&sc->mtx);
	cookie = virtqueue_dequeue(sc->pad_vq, &size);
	if (cookie != NULL) {
		error = cookie != sc || !sc->pad_busy ? EPROTO : 0;
		sc->pad_busy = false;
		memcpy(&response, (char *)sc->pad_buffer + 128, sizeof(response));
		mtx_unlock(&sc->mtx);
		if (error == 0)
			error = opgpu_pad_deliver(sc, &response, size);
		mtx_lock(&sc->mtx);
		if (error == 0) {
			/* Only validated current-session progress renews the lease.
			 * Stale frames and enqueue retries cannot keep input held. */
			sc->pad_deadline = get_cyclecount() + OPGPU_CYCLE_FREQ;
			sc->pad_late = false;
		} else if (error == EPROTO)
			sc->pad_failed = true;
		else if (error == ESTALE)
			sc->pad_stale++;
	}
	if (!sc->pad_busy && !sc->pad_failed) {
		request = (struct opgpu_pad_frame){ .magic = OPGPU_MAGIC,
		    .version = 1, .type = OPGPU_PAD_POLL, .length = 24,
		    .seq = ++sc->pad_seq, .epoch = sc->pad_epoch,
		    .sample = sc->pad_sample, .revision = OPGPU_PAD_REVISION };
		memcpy(sc->pad_buffer, &request, sizeof(request));
		memset((char *)sc->pad_buffer + 128, 0, sizeof(request));
		error = virtqueue_enqueue(sc->pad_vq, sc, sc->pad_sg, 1, 1);
		if (error == 0) {
			sc->pad_busy = true;
			virtqueue_notify(sc->pad_vq);
		} else {
			sc->pad_errors++;
			if (sc->pad_errors <= 8)
				device_printf(sc->dev, "pad enqueue error %d; retrying\n", error);
		}
	}
	if (!sc->pad_failed && (sc->pad_busy || sc->pad_sample != 0) && !sc->pad_late &&
	    get_cyclecount() > sc->pad_deadline) {
		sc->pad_late = true;
		sc->pad_timeouts++;
		if (sc->pad_timeouts <= 8)
			device_printf(sc->dev,
			    "pad response deadline; releasing input, retaining outstanding request\n");
	}
	if (sc->pad_active && sc->pad_late && !sc->pad_neutral) {
		/* A missed reply deadline releases held input. Keep the
		 * exact prison, ACK and host-owned buffer for late recovery. Even
		 * an unchanged sample must then be applied again to restore HID. */
		mtx_unlock(&sc->mtx);
		error = sce_hid_pad_set(sc->pad_prison, false, 0);
		if (error == 0)
			sc->pad_neutral = true;
		else if (++sc->pad_errors <= 8)
			device_printf(sc->dev, "pad neutral release error %d; retrying\n", error);
		mtx_lock(&sc->mtx);
	}
	virtqueue_enable_intr(sc->pad_vq);
	mtx_unlock(&sc->mtx);
	if (sc->pad_failed) {
		device_printf(sc->dev, "pad protocol violation; disconnected until next epoch\n");
		opgpu_pad_release(sc);
	}
}

static void
opgpu_pad_worker(void *arg)
{
	struct opgpu_softc *sc = arg;

	mtx_lock(&sc->mtx);
	while (!sc->pad_stop) {
		/* A completion interrupt must not immediately start another poll.
		 * Attach completion and teardown can wake this timer channel early. */
		(void)msleep(&sc->pad_stop, &sc->mtx, 0, "opgpad", MAX(1, hz / 125));
		/* READ pci/virtio_pci_modern.c:1148: DRIVER_OK follows attach, before
		 * virtio_attach_completed. A runnable thread cannot poll earlier. */
		if (!sc->pad_ready)
			continue;
		mtx_unlock(&sc->mtx);
		sx_xlock(&sc->pad_run);
		opgpu_pad_step(sc);
		sx_xunlock(&sc->pad_run);
		mtx_lock(&sc->mtx);
	}
	mtx_unlock(&sc->mtx);
	opgpu_pad_release(sc);
	kthread_exit();
}

static void
opgpu_pad_stop(struct opgpu_softc *sc)
{

	mtx_lock(&sc->mtx);
	if (sc->pad_thread != NULL) {
		sc->pad_stop = true;
		wakeup(&sc->pad_stop);
		/* READ kern_kthread.c:kthread_exit(): the thread-address wakeup
		 * occurs after leaving module code (FreeBSD 17c0d2d43a28).
		 * The mutex interlocks the stop request with the worker's sleep. */
		msleep(sc->pad_thread, &sc->mtx, 0, "opgstop", 0);
		sc->pad_thread = NULL;
	}
	mtx_unlock(&sc->mtx);
}

static int
opgpu_attach_completed(device_t dev)
{
	struct opgpu_softc *sc = device_get_softc(dev);

	mtx_lock(&sc->mtx);
	if (sc->pad_vq != NULL) {
		sc->pad_deadline = get_cyclecount() + OPGPU_CYCLE_FREQ;
		sc->pad_ready = true;
		wakeup(&sc->pad_stop);
	}
	mtx_unlock(&sc->mtx);
	return (0);
}

static int
opgpu_probe(device_t dev)
{
	if (virtio_get_device_type(dev) != (uint16_t)opgpu_virtio_id)
		return (ENXIO);
	device_set_desc(dev, "OpenProspero GPU transport");
	return (BUS_PROBE_DEFAULT);
}

static void
opgpu_vq_intr(void *arg)
{
	struct opgpu_softc *sc = arg;

	mtx_lock(&sc->mtx);
	sc->intrs++;
	wakeup(sc);
	mtx_unlock(&sc->mtx);
}

static int
cmp_u64(const void *a, const void *b)
{
	uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;

	return (x < y ? -1 : x > y);
}

/* Cycles to ns without overflowing cycles * 10^9 (that wraps after a few seconds). */
static uint64_t
tsc_ns(uint64_t cycles)
{
	return (cycles / OPGPU_CYCLE_FREQ * 1000000000ULL +
	    cycles % OPGPU_CYCLE_FREQ * 1000000000ULL / OPGPU_CYCLE_FREQ);
}

/*
 * SPEC v1 "dead transport": no slot is free (every request timed out and is still in the ring)
 * or the device could not be reinitialised. Until a reset succeeds every request fails ENXIO at
 * once, and that is logged once.
 */
static void
opgpu_set_dead(struct opgpu_softc *sc, const char *why)
{
	mtx_assert(&sc->mtx, MA_OWNED);
	if (!sc->dead)
		device_printf(sc->dev, "transport dead (%s); requests fail ENXIO until "
		    "dev.%s.%d.reset=1\n", why, device_get_name(sc->dev),
		    device_get_unit(sc->dev));
	sc->dead = 1;
	wakeup(sc);
}

static void
opgpu_receive(struct opgpu_softc *sc, const void *buffer, uint32_t size)
{
	struct opgpu_header h;
	struct opgpu_outstanding *r = NULL, *candidate;
	struct opgpu_transfer *x;
	uint64_t id = 0;
	uint32_t ctx, code, port = 0, index = 0;
	unsigned i;

	if (size < sizeof(h) || size > OPGPU_FRAME_MAX)
		return;
	memcpy(&h, buffer, sizeof(h));
	if (h.magic != OPGPU_MAGIC || h.version != 1 || h.length != size - sizeof(h))
		return;
	if (h.type != 0x50 && h.type != 0x51 && h.type != 0x52 && h.type != 0x5f)
		return;
	if ((h.type == 0x50 && size != 44) || (h.type == 0x51 && size != 28) ||
	    (h.type == 0x52 && size != 36) || (h.type == 0x5f && size < 32))
		return;
	/* ERROR echoes the command seq, not the runtime event sequence. */
	if (h.type != 0x5f) {
		if (sc->event_seen && (int32_t)(h.seq - sc->event_seq) <= 0) {
			sc->stale++;
			return;
		}
		if (sc->event_seen && h.seq - sc->event_seq > 64)
			return;
		sc->event_seen = true;
		sc->event_seq = h.seq;
	}
	memcpy(&ctx, (const char *)buffer + 16, 4);
	if (h.type == 0x51 || h.type == 0x5f)
		memcpy(&id, (const char *)buffer + 20, 8);
	if (h.type == 0x52) {
		memcpy(&port, (const char *)buffer + 20, 4);
		memcpy(&index, (const char *)buffer + 24, 4);
		memcpy(&id, (const char *)buffer + 28, 8);
	}
	/* SUBMITs remain serialized per context. Producer MAP/DOORBELL updates
	 * have no submit identity, so LABEL still has exactly one possible owner;
	 * each port's FLIP waiter is its FIFO head. Epoch is ring-local in v1:
	 * reset drains the old ring before changing it. */
	for (i = 0; i < OPGPU_NLIVE; i++) {
		candidate = &sc->outstanding[i];
		x = candidate->transfer;
		if (x == NULL || !candidate->published || candidate->completed || x->ctx != ctx ||
		    x->epoch != sc->epoch || sc->dead || sc->detaching || sc->resetting)
			continue;
		if (h.type == 0x5f &&
		    ((uint32_t)(h.seq - candidate->first_seq) >= MAX(1U, x->count) ||
		    (id != 0 && id != x->submit_id)))
			continue;
		if (h.type == 0x51 && (x->submit_id == 0 || id != x->submit_id))
			continue;
		if (h.type == 0x50 && x->submit_id == 0)
			continue;
		if (h.type == 0x52 && (!x->wait_flip || port != x->videoout ||
		    index != x->buffer_index || id != x->flip_arg))
			continue;
		/* Ambiguous LABEL/identity must never reach either owner. */
		if (r != NULL) { sc->stale++; return; }
		r = candidate;
	}
	if (r == NULL) { sc->stale++; return; }
	x = r->transfer;
	sc->completion_gen++;
	atomic_thread_fence_acq();
	if (h.type == 0x5f) {
		memcpy(&code, (const char *)buffer + 28, 4);
		x->error = code == OPGPU_E_BAD_ADDRESS ? EFAULT :
		    code == OPGPU_E_BAD_PACKET ? EINVAL : EIO;
		/* Admission errors retain errno semantics, without a GC fault. */
		if (id != 0 && x->receive != NULL)
			x->receive(x->arg, buffer, size);
	} else if ((h.type == 0x50 || h.type == 0x52) && x->receive != NULL)
		x->receive(x->arg, buffer, size);
	if (h.type != 0x50)
		r->completed = true;
}

/* Take every reply that is already in the used ring; mark its slot free. */
static struct opgpu_req *
opgpu_reap(struct opgpu_softc *sc, struct opgpu_req *want)
{
	struct opgpu_req *r, *got;
	struct opgpu_live_slot *slot;
	uint32_t len;

	got = NULL;
	while ((r = virtqueue_dequeue(sc->vq, &len)) != NULL) {
		if (r->cookie_kind != 0) {
			slot = (struct opgpu_live_slot *)r;
			slot->busy = false;
			if (slot->owner != NULL) {
				slot->owner->pending--;
				sc->completion_gen++;
				slot->owner = NULL;
			}
			if (slot->cookie_kind == 1) {
				opgpu_receive(sc, slot->buffer, len);
				memset(slot->buffer, 0, OPGPU_FRAME_MAX);
				if (virtqueue_enqueue(sc->vq, slot, slot->sg, 0, 1) == 0)
					slot->busy = true;
			}
			continue;
		}
		r->busy = 0;
		/* A reply shorter than a message cannot be checked: treat it as none. */
		if (r == want && len >= sizeof(r->rsp))
			got = r;
		else
			sc->stale++;
	}
	return (got);
}

static int
opgpu_live_prepare(struct opgpu_softc *sc)
{
	struct opgpu_live_slot *slot;
	unsigned i;
	int error;

	for (i = 0; i < sc->nrx + OPGPU_MAP_BATCH; i++) {
		slot = i >= sc->nrx ? &sc->command[i - sc->nrx] : &sc->rx[i];
		if (slot->buffer == NULL) {
			/* One physical page/descriptor each, including the 2096-byte SUBMIT. */
			slot->buffer = contigmalloc(PAGE_SIZE, M_OPGPU, M_WAITOK | M_ZERO,
			    0, ~(vm_paddr_t)0, PAGE_SIZE, 0);
			slot->sg = sglist_alloc(1, M_WAITOK);
			error = sglist_append(slot->sg, slot->buffer, OPGPU_FRAME_MAX);
			if (error != 0)
				return (error);
			slot->cookie_kind = i >= sc->nrx ? 2 : 1;
		}
	}
	return (0);
}

/* All storage was allocated at attach, before callers can enter. */
static int
opgpu_live_post(struct opgpu_softc *sc)
{
	struct opgpu_live_slot *slot;
	unsigned i;
	int error;

	for (i = 0; i < sc->nrx; i++) {
		slot = &sc->rx[i];
		if (!slot->busy) {
			error = virtqueue_enqueue(sc->vq, slot, slot->sg, 0, 1);
			if (error != 0)
				return (error);
			slot->busy = true;
		}
	}
	return (0);
}

static void
opgpu_transport_call(void *arg, struct opgpu_transfer *x)
{
	struct opgpu_softc *sc = arg;
	struct opgpu_header *h;
	struct opgpu_live_slot *slot;
	struct opgpu_outstanding *r = NULL;
	unsigned slots[OPGPU_MAP_BATCH];
	uint64_t deadline, budget, progress;
	unsigned i, count = MAX(1U, x->count), free_slots, queued = 0;
	bool admission_busy, producer_update;
	int error;

	x->present = true;
	x->published = false;
	if (x->frame == NULL) {
		mtx_lock(&sc->mtx);
		x->epoch = sc->epoch;
		x->error = sc->dead || sc->detaching || sc->resetting ? ENXIO : 0;
		mtx_unlock(&sc->mtx);
		return;
	}
	/* Validate the entire batch before publishing any descriptor. Batching is
	 * a transport optimization for MAP only, with unchanged v1 wire frames. */
	if (count > OPGPU_MAP_BATCH || x->size < sizeof(*h) || x->size > OPGPU_FRAME_MAX) {
		x->error = EINVAL;
		return;
	}
	if (count > 1) for (i = 0; i < count; i++) {
		uint32_t ctx;
		h = (struct opgpu_header *)((char *)x->frame + i * x->size);
		if (x->size != 52 || h->type != 0x20 || x->submit_id != 0 || x->wait_flip) {
			x->error = EINVAL;
			return;
		}
		memcpy(&ctx, (char *)h + sizeof(*h), sizeof(ctx));
		if (ctx != x->ctx) { x->error = EINVAL; return; }
	}
	/* Shared lifetime lock permits other callers to wait independently. */
	error = sx_slock_sig(&sc->run);
	if (error != 0) { x->error = error; return; }
	mtx_lock(&sc->mtx);
	if (sc->dead || sc->detaching || sc->resetting || sc->epoch != x->epoch) {
		error = ENXIO;
		goto out;
	}
	deadline = get_cyclecount() + OPGPU_CYCLE_FREQ / 1000 * (uint64_t)sc->timeout_ms;
	/* Reserve bounded admission order before waiting for descriptors. */
	for (i = 0; i < OPGPU_NLIVE; i++)
		if (sc->outstanding[i].transfer == NULL) r = &sc->outstanding[i];
	if (r == NULL) { error = EBUSY; goto out; }
	memset(r, 0, sizeof(*r));
	r->transfer = x;
	r->order = ++sc->next_order;
	r->publishing = true;
	/* Resident-mode destroy/mapping changes and FLIP can synchronously drain
	 * GPU work on the same host worker as SUBMIT (dump.rs, display.rs).
	 * VideoOut changes can wait for the scanout RAM reader (vhost.rs). */
	h = x->frame;
	producer_update = h->type == 0x20 || h->type == 0x33;
	r->watchdog_class = h->type == 0x31 ? OPGPU_WATCHDOG_FLIP :
	    h->type == 0x11 || h->type == 0x20 || h->type == 0x21 ||
	    h->type == 0x22 || h->type == 0x30 || h->type == 0x40 ||
	    h->type == 0x41 || h->type == 0x42 ? OPGPU_WATCHDOG_EXECUTION :
	    OPGPU_WATCHDOG_CONTROL;
	x->error = 0;
	while (queued < count) {
		for (;;) {
			if (sc->dead || sc->detaching || sc->resetting || sc->epoch != x->epoch) {
				error = ENXIO;
				goto out;
			}
			(void)opgpu_reap(sc, NULL);
			error = opgpu_live_post(sc);
			if (error != 0) goto out;
			if (count > virtqueue_size(sc->vq) - sc->nrx) { error = E2BIG; goto out; }
			/* A published SUBMIT owns completion, not producer ingress.
			 * MAP/DOORBELL may pass it. Unfinished publication reserves
			 * admission order, including across chunks of a MAP batch. */
			admission_busy = false;
			for (i = 0; i < OPGPU_NLIVE; i++)
				if (sc->outstanding[i].transfer != NULL &&
				    sc->outstanding[i].order < r->order &&
				    (sc->outstanding[i].publishing ||
				    (sc->outstanding[i].transfer->ctx == x->ctx &&
				    !(producer_update && ((struct opgpu_header *)
				    sc->outstanding[i].transfer->frame)->type == 0x30))))
					admission_busy = true;
			for (i = free_slots = 0; i < OPGPU_MAP_BATCH && free_slots < count - queued; i++)
				if (!sc->command[i].busy) slots[free_slots++] = i;
			if (!admission_busy && free_slots != 0) break;
			/* Before publication a capacity timeout is retryable. After a
			 * partial batch it must fail closed, like an enqueue failure. */
			if (get_cyclecount() > deadline) { error = EBUSY; goto out; }
			virtqueue_notify(sc->vq);
			if (virtqueue_enable_intr(sc->vq) != 0) continue;
			(void)msleep(sc, &sc->mtx, 0, "opgslot", MAX(1, hz / 100));
		}
		/* Use available slots rather than requiring an entire batch beside
		 * retained SUBMIT heads. All frames were validated before admission;
		 * publishing keeps their sequences/order contiguous across drains. */
		for (i = 0; i < free_slots; i++) {
			slot = &sc->command[slots[i]];
			memcpy(slot->buffer, (char *)x->frame + (queued + i) * x->size, x->size);
			h = slot->buffer;
			h->magic = OPGPU_MAGIC; h->version = 1; h->length = x->size - sizeof(*h);
			h->seq = ++sc->seq;
			if (queued + i == 0) r->first_seq = h->seq;
			sglist_reset(slot->sg);
			error = sglist_append(slot->sg, slot->buffer, x->size);
			if (error != 0) goto out;
		}
		if (!r->published) {
			r->published = true;
			r->published_order = ++sc->next_published;
			/* Draining a published MAP chunk can join real GPU work.
			 * Keep its owner for the execution budget, as below. */
			budget = OPGPU_CYCLE_FREQ / 1000 * (uint64_t)
			    (r->watchdog_class != OPGPU_WATCHDOG_CONTROL ?
			    sc->submit_timeout_ms : sc->timeout_ms);
			deadline = get_cyclecount() + budget;
		}
		for (i = 0; i < free_slots; i++) {
			slot = &sc->command[slots[i]];
			error = virtqueue_enqueue(sc->vq, slot, slot->sg, 1, 0);
			if (error != 0) goto out;
			x->published = true;
			slot->busy = true;
			slot->owner = r;
			r->pending++;
			queued++;
			sc->live_commands++;
		}
		virtqueue_notify(sc->vq);
	}
	r->publishing = false;
	sc->live_batches++;
	sc->live_max_batch = MAX(sc->live_max_batch, count);
	/* SUBMIT retires only after GPU work, retile/writeback and all EOP events.
	 * GPU drains and scanout reader waits can also exceed the short control
	 * deadline. Keep the synchronous owner/callback alive for the execution budget;
	 * never ACK early or synthesize labels to satisfy the control-traffic timeout. */
	budget = OPGPU_CYCLE_FREQ / 1000 * (uint64_t)
	    (r->watchdog_class != OPGPU_WATCHDOG_CONTROL ? sc->submit_timeout_ms : sc->timeout_ms);
	deadline = get_cyclecount() + budget;
	progress = sc->completion_gen;
	for (;;) {
		(void)opgpu_reap(sc, NULL);
		virtqueue_notify(sc->vq); /* replenish receive capacity */
		if (sc->dead || sc->detaching || sc->resetting || sc->epoch != x->epoch) {
			/* A refused detach can reopen this same ring. Do not admit a new
			 * owner while the canceled request could still emit LABELs. */
			if (sc->detaching) opgpu_set_dead(sc, "detached outstanding request");
			error = ENXIO;
			break;
		}
		if (r->pending == 0 && ((x->submit_id == 0 && !x->wait_flip) || r->completed)) {
			error = x->error;
			break;
		}
		/* Other callers can reap and retire predecessors while we sleep.
		 * Count only matched events and owned command completions as progress. */
		if (progress != sc->completion_gen) {
			progress = sc->completion_gen;
			deadline = get_cyclecount() + budget;
		}
		/* The single publisher can be blocked by younger GPU work too.
		 * Controls defer to FLIPs and execution; FLIPs defer to execution.
		 * Within each class only older requests defer the watchdog. The oldest
		 * request in the highest outstanding class always has a bounded wait,
		 * even if an older FLIP awaits delivery during a younger SUBMIT. */
		for (i = 0; i < OPGPU_NLIVE; i++)
			if (sc->outstanding[i].transfer != NULL && sc->outstanding[i].published &&
			    (sc->outstanding[i].watchdog_class > r->watchdog_class ||
			    (sc->outstanding[i].watchdog_class == r->watchdog_class &&
			    sc->outstanding[i].published_order < r->published_order))) {
				deadline = get_cyclecount() + budget;
				break;
			}
		if (get_cyclecount() > deadline) {
			error = ETIMEDOUT;
			opgpu_set_dead(sc, "runtime completion timeout");
			break;
		}
		if (virtqueue_enable_intr(sc->vq) != 0) continue;
		(void)msleep(sc, &sc->mtx, 0, "opgexec", MAX(1, hz / 100));
	}
out:
	if (queued != 0 && queued < count)
		opgpu_set_dead(sc, "partial MAP batch");
	/* Published storage survives timeout; no descriptor retains a caller pointer. */
	for (i = 0; i < OPGPU_MAP_BATCH; i++)
		if (sc->command[i].owner == r) sc->command[i].owner = NULL;
	if (r != NULL) r->transfer = NULL;
	wakeup(sc);
	mtx_unlock(&sc->mtx);
	sx_sunlock(&sc->run);
	x->error = error;
}

/*
 * One request/response round trip on a free slot. Returns 0 with the latency in ns and the reply
 * in *rspp, ETIMEDOUT (the slot stays busy in the ring), ECANCELED (the same, abandoned for
 * detach), ENXIO (dead transport or detaching) or EIO.
 */
static int
opgpu_call(struct opgpu_softc *sc, uint16_t type, uint64_t payload, uint64_t arg, uint64_t *ns,
    struct opgpu_msg *rspp)
{
	struct opgpu_req *r;
	uint64_t t0, deadline;
	int error, i;

	mtx_assert(&sc->mtx, MA_OWNED);
	if (sc->dead || sc->detaching)
		return (ENXIO);
	(void)opgpu_reap(sc, NULL);
	r = NULL;
	for (i = 0; i < OPGPU_NREQ; i++)
		if (!sc->reqs[i].busy) {
			r = &sc->reqs[i];
			break;
		}
	if (r == NULL) {
		opgpu_set_dead(sc, "no free request slot");
		return (ENXIO);
	}

	sc->seq++;
	r->req = (struct opgpu_msg){ .magic = OPGPU_MAGIC, .version = OPGPU_VERSION, .type = type,
	    .length = 16, .seq = sc->seq, .payload = payload, .arg = arg };
	memset(&r->rsp, 0, sizeof(r->rsp));

	t0 = get_cyclecount();
	/* Bulk transport checks read up to an entire shared region or 64 MiB RAM. */
	deadline = t0 + OPGPU_CYCLE_FREQ / 1000 * (uint64_t)
	    (type == OPGPU_MSG_SUM_SHM || type == OPGPU_MSG_SUM_RAM ?
	    sc->submit_timeout_ms : sc->timeout_ms);
	error = virtqueue_enqueue(sc->vq, r, r->sg, 1, 1);
	if (error != 0)
		return (error);
	r->busy = 1;
	virtqueue_notify(sc->vq);
	for (;;) {
		if (opgpu_reap(sc, r) == r)
			break;
		if (get_cyclecount() > deadline)
			return (ETIMEDOUT);
		/* Detach is waiting for us; the request stays in the ring like a timed-out one. */
		if (sc->detaching)
			return (ECANCELED);
		if (sc->wait_poll) {
			/* run still owns queue 0 and this request. Let the input
			 * producer, interrupts and teardown acquire mtx between polls. */
			mtx_unlock(&sc->mtx);
			cpu_spinwait();
			mtx_lock(&sc->mtx);
			continue;
		}
		/*
		 * Re-arm before sleeping: with EVENT_IDX this moves used_event to what we have
		 * consumed, otherwise the device sees an old used_event and never interrupts.
		 * Nonzero means a reply is already there.
		 */
		if (virtqueue_enable_intr(sc->vq) != 0)
			continue;
		(void)msleep(sc, &sc->mtx, 0, "opgping", MAX(1, hz / 100));
	}
	*ns = tsc_ns(get_cyclecount() - t0);

	if (r->rsp.magic != OPGPU_MAGIC || r->rsp.seq != r->req.seq ||
	    r->rsp.type != type + 1 ||
	    (type == OPGPU_MSG_PING && r->rsp.payload != r->req.payload)) {
		sc->bad = r->rsp;
		return (EIO);
	}
	if (rspp != NULL)
		*rspp = r->rsp;
	return (0);
}

static void
opgpu_wait_mode(struct opgpu_softc *sc)
{
	if (sc->wait_poll)
		virtqueue_disable_intr(sc->vq);
	else
		virtqueue_enable_intr(sc->vq);
}

static int
opgpu_sysctl_ping(SYSCTL_HANDLER_ARGS)
{
	struct opgpu_softc *sc = arg1;
	uint64_t *lat, sum, ns;
	int n, i, ok, err, timeouts, error;

	n = 0;
	error = sysctl_handle_int(oidp, &n, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	if (n <= 0 || n > OPGPU_MAX_PINGS)
		return (EINVAL);

	lat = malloc(sizeof(*lat) * n, M_OPGPU, M_WAITOK);
	sx_xlock(&sc->run);
	mtx_lock(&sc->mtx);
	opgpu_wait_mode(sc);
	ok = err = timeouts = 0;
	sum = 0;
	for (i = 0; i < n; i++) {
		error = opgpu_call(sc, OPGPU_MSG_PING, 0x0123456789abcdefULL ^ (sc->seq + 1), 0, &ns,
		    NULL);
		if (error == 0) {
			lat[ok++] = ns;
			sum += ns;
			continue;
		}
		err++;
		if (error == ETIMEDOUT)
			timeouts++;
		/* The transport is dead (SPEC v1), or the device is detaching. */
		if (error == ENXIO || error == ECANCELED)
			break;
	}
	virtqueue_enable_intr(sc->vq);
	mtx_unlock(&sc->mtx);

	if (ok > 0) {
		qsort(lat, ok, sizeof(*lat), cmp_u64);
		snprintf(sc->result, sizeof(sc->result),
		    "n=%d err=%d timeouts=%d stale=%ju min=%ju median=%ju p99=%ju max=%ju mean=%ju ns "
		    "wait=%s event_idx=%d", ok, err, timeouts, (uintmax_t)sc->stale,
		    (uintmax_t)lat[0], (uintmax_t)lat[ok / 2],
		    (uintmax_t)lat[(ok * 99) / 100 < ok ? (ok * 99) / 100 : ok - 1],
		    (uintmax_t)lat[ok - 1], (uintmax_t)(sum / ok),
		    sc->wait_poll ? "poll" : "intr", sc->event_idx);
	} else {
		snprintf(sc->result, sizeof(sc->result),
		    "n=0 err=%d timeouts=%d stale=%ju (last error %d; last bad reply magic %#x type %u "
		    "seq %u want %u)", err, timeouts, (uintmax_t)sc->stale, error, sc->bad.magic,
		    sc->bad.type, sc->bad.seq, sc->seq);
	}
	sx_xunlock(&sc->run);
	free(lat, M_OPGPU);
	return (err != 0 && ok == 0 ? EIO : 0);
}

/* Virtio reset and fresh rings: the way out when replies stopped (back end gone for good). */
static int
opgpu_reinit(struct opgpu_softc *sc)
{
	int error, last, i;

	sx_xlock(&sc->pad_run);
	mtx_lock(&sc->mtx);
	if (sc->detaching) {
		mtx_unlock(&sc->mtx);
		sx_xunlock(&sc->pad_run);
		return (ENXIO);
	}
	mtx_unlock(&sc->mtx);
	opgpu_pad_release(sc);
	mtx_lock(&sc->mtx);
	virtio_stop(sc->dev);
	last = 0;
	while (virtqueue_drain(sc->vq, &last) != NULL)
		;
	for (i = 0; i < OPGPU_NREQ; i++)
		sc->reqs[i].busy = 0;
	for (i = 0; i < OPGPU_NRX; i++) sc->rx[i].busy = false;
	for (i = 0; i < OPGPU_MAP_BATCH; i++) sc->command[i].busy = false;
	if (sc->pad_vq != NULL) {
		last = 0;
		while (virtqueue_drain(sc->pad_vq, &last) != NULL)
			;
	}
	sc->pad_busy = sc->pad_failed = sc->pad_late = sc->pad_bound = sc->pad_neutral = false;
	sc->pad_sample = sc->pad_seq = 0;
	sc->event_seen = false;
	sc->epoch = MAX(sc->epoch + 1, (uint64_t)sbinuptime());
	sc->pad_epoch = sc->epoch;
	sc->pad_deadline = get_cyclecount() + OPGPU_CYCLE_FREQ;
	error = virtio_reinit(sc->dev, sc->features);
	if (error == 0) {
		virtio_reinit_complete(sc->dev);
		virtqueue_enable_intr(sc->vq);
		sc->resets++;
		sc->dead = 0;
		sc->seq = 0;		/* SPEC v1: a fresh ring numbers from 1 */
	} else
		opgpu_set_dead(sc, "reinit failed");
	mtx_unlock(&sc->mtx);
	sx_xunlock(&sc->pad_run);
	return (error);
}

static int
opgpu_sysctl_timeout(SYSCTL_HANDLER_ARGS)
{
	struct opgpu_softc *sc = arg1;
	int *timeout = arg2 != 0 ? &sc->submit_timeout_ms : &sc->timeout_ms;
	int v, error;

	v = *timeout;
	error = sysctl_handle_int(oidp, &v, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	/* The cycle counter (TSC on amd64, CNTVCT on arm64) deadline uses
	 * OPGPU_CYCLE_FREQ / 1000 * v: negative or huge values wrap. */
	if (v < 1 || v > OPGPU_TIMEOUT_MAX_MS)
		return (EINVAL);
	sx_xlock(&sc->run);
	*timeout = v;
	sx_xunlock(&sc->run);
	return (0);
}

static int
opgpu_sysctl_reset(SYSCTL_HANDLER_ARGS)
{
	struct opgpu_softc *sc = arg1;
	int v, error;

	v = 0;
	error = sysctl_handle_int(oidp, &v, 0, req);
	if (error != 0 || req->newptr == NULL || v == 0)
		return (error);
	mtx_lock(&sc->mtx);
	if (sc->resetting) { mtx_unlock(&sc->mtx); return (EBUSY); }
	sc->resetting = true;
	wakeup(sc);
	mtx_unlock(&sc->mtx);
	sx_xlock(&sc->run);
	error = opgpu_reinit(sc);
	mtx_lock(&sc->mtx);
	sc->resetting = false;
	wakeup(sc);
	mtx_unlock(&sc->mtx);
	sx_xunlock(&sc->run);
	return (error);
}

static uint64_t
sum_words(const volatile uint64_t *p, size_t n)
{
	uint64_t s = 0;
	size_t i;

	for (i = 0; i < n; i++)
		s += p[i];
	return (s);
}

/*
 * Write `len` bytes into `dst` (8-byte stores, a pattern from seq), then have the back end sum
 * the same range. Reports the guest write rate and the round trip of the check.
 */
static int
opgpu_bench(struct opgpu_softc *sc, const char *what, volatile uint64_t *dst, uint16_t type,
    uint64_t where, size_t len)
{
	struct opgpu_msg rsp;
	uint64_t t0, wns, rns, want;
	size_t i, n;
	int error;

	n = len / 8;
	t0 = get_cyclecount();
	for (i = 0; i < n; i++)
		dst[i] = (uint64_t)i * 0x9e3779b97f4a7c15ULL + sc->seq;
	wns = tsc_ns(get_cyclecount() - t0);
	want = sum_words(dst, n);

	sx_xlock(&sc->run);
	mtx_lock(&sc->mtx);
	opgpu_wait_mode(sc);
	rns = 0;
	memset(&rsp, 0, sizeof(rsp));
	error = opgpu_call(sc, type, where, len, &rns, &rsp);
	mtx_unlock(&sc->mtx);
	sx_xunlock(&sc->run);

	snprintf(sc->bench_result, sizeof(sc->bench_result),
	    "%s len=%zu guest_write=%ju ns (%ju MB/s) backend_sum_round_trip=%ju ns (%ju MB/s) "
	    "sum_ok=%d error=%d", what, len, (uintmax_t)wns,
	    (uintmax_t)(wns ? (uint64_t)len * 1000 / wns : 0), (uintmax_t)rns,
	    (uintmax_t)(error == 0 && rns ? (uint64_t)len * 1000 / rns : 0),
	    error == 0 && rsp.payload == want, error);
	return (error);
}

static int
opgpu_sysctl_shm_bench(SYSCTL_HANDLER_ARGS)
{
	struct opgpu_softc *sc = arg1;
	int mb, error;

	mb = 0;
	error = sysctl_handle_int(oidp, &mb, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	if (!sc->shm_mapped)
		return (ENXIO);
	if (mb <= 0 || (uint64_t)mb << 20 > sc->shm_size)
		return (EINVAL);
	(void)opgpu_bench(sc, "shm", (volatile uint64_t *)sc->shm_map.r_vaddr,
	    OPGPU_MSG_SUM_SHM, 0, (size_t)mb << 20);
	return (0);
}

static int
opgpu_sysctl_ram_bench(SYSCTL_HANDLER_ARGS)
{
	struct opgpu_softc *sc = arg1;
	void *buf;
	int mb, error;

	mb = 0;
	error = sysctl_handle_int(oidp, &mb, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	/* The back end sums at most 64 MiB per SUM_RAM (SPEC v1). */
	if (mb <= 0 || mb > 64)
		return (EINVAL);
	/* Physically contiguous, so one guest-physical range is the whole buffer. */
	buf = contigmalloc((size_t)mb << 20, M_OPGPU, M_WAITOK, 0, ~(vm_paddr_t)0, PAGE_SIZE, 0);
	if (buf == NULL)
		return (ENOMEM);
	error = opgpu_bench(sc, "ram", buf, OPGPU_MSG_SUM_RAM, vtophys(buf), (size_t)mb << 20);
	/*
	 * A request that timed out or was abandoned stays in the ring: the back end may still be
	 * reading the buffer by its guest-physical address, so it is never freed (counted instead).
	 */
	if (error == ETIMEDOUT || error == ECANCELED) {
		mtx_lock(&sc->mtx);
		sc->bench_leaked++;
		mtx_unlock(&sc->mtx);
		device_printf(sc->dev, "ram_bench: %d MB left to the back end (request %s)\n", mb,
		    error == ETIMEDOUT ? "timed out" : "abandoned");
	} else
		free(buf, M_OPGPU);
	return (0);
}

/* Map BAR 4 of the virtio_pci parent write-combining, if the device has one. */
static void
opgpu_map_shm(struct opgpu_softc *sc)
{
	struct resource_map_request mr;
	device_t pdev = device_get_parent(sc->dev);
	int error;

	sc->shm_rid = PCIR_BAR(OPGPU_SHM_BAR);
	sc->shm = bus_alloc_resource_any(pdev, SYS_RES_MEMORY, &sc->shm_rid,
	    RF_ACTIVE | RF_UNMAPPED);
	if (sc->shm == NULL)
		return;
	sc->shm_size = rman_get_size(sc->shm);
	resource_init_map_request(&mr);
	mr.memattr = VM_MEMATTR_WRITE_COMBINING;
	error = bus_map_resource(pdev, sc->shm, &mr, &sc->shm_map);
	if (error != 0) {
		device_printf(sc->dev, "cannot map BAR %d: %d\n", OPGPU_SHM_BAR, error);
		return;
	}
	sc->shm_mapped = true;
	device_printf(sc->dev, "shared memory: BAR %d, %ju MB at %#jx\n", OPGPU_SHM_BAR,
	    (uintmax_t)(sc->shm_size >> 20), (uintmax_t)rman_get_start(sc->shm));
}

static void
opgpu_unmap_shm(struct opgpu_softc *sc)
{
	device_t pdev = device_get_parent(sc->dev);

	if (sc->shm_mapped)
		bus_unmap_resource(pdev, sc->shm, &sc->shm_map);
	if (sc->shm != NULL)
		bus_release_resource(pdev, SYS_RES_MEMORY, sc->shm_rid, sc->shm);
	sc->shm_mapped = false;
	sc->shm = NULL;
}

static void
opgpu_free(struct opgpu_softc *sc)
{
	int i;
	struct opgpu_live_slot *slot;
	if (sc->pad_sg != NULL) sglist_free(sc->pad_sg);
	if (sc->pad_buffer != NULL) contigfree(sc->pad_buffer, PAGE_SIZE, M_OPGPU);
	for (i = 0; i < OPGPU_NRX + OPGPU_MAP_BATCH; i++) {
		slot = i >= OPGPU_NRX ? &sc->command[i - OPGPU_NRX] : &sc->rx[i];
		if (slot->sg != NULL) sglist_free(slot->sg);
		if (slot->buffer != NULL) contigfree(slot->buffer, PAGE_SIZE, M_OPGPU);
	}

	if (sc->reqs != NULL) {
		for (i = 0; i < OPGPU_NREQ; i++)
			if (sc->reqs[i].sg != NULL)
				sglist_free(sc->reqs[i].sg);
		free(sc->reqs, M_OPGPU);
		sc->reqs = NULL;
	}
}

static int
opgpu_attach(device_t dev)
{
	struct opgpu_softc *sc = device_get_softc(dev);
	struct sysctl_ctx_list *ctx;
	struct sysctl_oid *tree;
	struct vq_alloc_info vqi[2];
	uint64_t want;
	int error, i;

	sysctl_ctx_init(&sc->sysctl);
	sc->dev = dev;
	sc->timeout_ms = OPGPU_CONTROL_TIMEOUT_DEFAULT_MS;
	sc->submit_timeout_ms = OPGPU_SUBMIT_TIMEOUT_DEFAULT_MS;
	mtx_init(&sc->mtx, device_get_nameunit(dev), NULL, MTX_DEF);
	sx_init(&sc->run, "opgpu run");
	sx_init(&sc->pad_run, "opgpu pad");
	virtio_set_feature_desc(dev, opgpu_feature_desc);

	want = (opgpu_event_idx ? VIRTIO_RING_F_EVENT_IDX : 0) | OPGPU_PAD_FEATURE;
	sc->features = virtio_negotiate_features(dev, want);
	error = virtio_finalize_features(dev);
	if (error != 0) {
		device_printf(dev, "cannot finalize features: %d\n", error);
		goto fail;
	}
	sc->event_idx = virtio_with_feature(dev, VIRTIO_RING_F_EVENT_IDX);

	sc->reqs = malloc(sizeof(*sc->reqs) * OPGPU_NREQ, M_OPGPU, M_WAITOK | M_ZERO);
	for (i = 0; i < OPGPU_NREQ; i++) {
		sc->reqs[i].sg = sglist_alloc(2, M_WAITOK);
		if (sglist_append(sc->reqs[i].sg, &sc->reqs[i].req, sizeof(sc->reqs[i].req)) != 0 ||
		    sglist_append(sc->reqs[i].sg, &sc->reqs[i].rsp, sizeof(sc->reqs[i].rsp)) != 0 ||
		    sc->reqs[i].sg->sg_nseg != 2) {
			/* A message crossing a page would need a third segment. */
			device_printf(dev, "request slot %d does not fit two segments\n", i);
			error = ENOMEM;
			goto fail;
		}
	}

	VQ_ALLOC_INFO_INIT(&vqi[0], 0, opgpu_vq_intr, sc, &sc->vq, "%s ping",
	    device_get_nameunit(dev));
	if (sc->features & OPGPU_PAD_FEATURE)
		VQ_ALLOC_INFO_INIT(&vqi[1], 0, opgpu_vq_intr, sc, &sc->pad_vq, "%s input",
		    device_get_nameunit(dev));
	error = virtio_alloc_virtqueues(dev, (sc->features & OPGPU_PAD_FEATURE) ? 2 : 1, vqi);
	if (error != 0) {
		device_printf(dev, "cannot allocate the virtqueue: %d\n", error);
		goto fail;
	}
	sc->nrx = MIN(OPGPU_NRX, virtqueue_size(sc->vq) / 2);
	error = opgpu_live_prepare(sc);
	if (error != 0)
		goto fail;
	error = virtio_setup_intr(dev, INTR_TYPE_MISC | INTR_MPSAFE);
	if (error != 0) {
		device_printf(dev, "cannot set up interrupts: %d\n", error);
		goto fail;
	}
	opgpu_map_shm(sc);

	/* Finish fallible input setup before publishing control sysctls. */
	sc->epoch = sbinuptime();
	if (sc->pad_vq != NULL) {
		sc->pad_epoch = sc->epoch;
		sc->pad_deadline = get_cyclecount() + OPGPU_CYCLE_FREQ;
		sc->pad_buffer = contigmalloc(PAGE_SIZE, M_OPGPU, M_WAITOK | M_ZERO,
		    0, ~(vm_paddr_t)0, PAGE_SIZE, 0);
		if (sc->pad_buffer == NULL) {
			error = ENOMEM;
			goto fail;
		}
		sc->pad_sg = sglist_alloc(2, M_WAITOK);
		if (sglist_append(sc->pad_sg, sc->pad_buffer, OPGPU_PAD_SIZE) != 0 ||
		    sglist_append(sc->pad_sg, (char *)sc->pad_buffer + 128, OPGPU_PAD_SIZE) != 0) {
			error = ENOMEM;
			goto fail;
		}
		error = kthread_add(opgpu_pad_worker, sc, NULL, &sc->pad_thread,
		    0, 0, "opgpu-pad");
		if (error != 0)
			goto fail;
		device_printf(dev, "input revision 1 negotiated on queue 1 (exact jail sony)\n");
	}


	/*
	 * Our own context under the device's node, freed first in detach: sysctl_ctx_free() waits
	 * for handlers still running and keeps new ones out before the locks they take are
	 * destroyed (the device's own context is only freed after detach returns).
	 */
	ctx = &sc->sysctl;

	tree = device_get_sysctl_tree(dev);
	SYSCTL_ADD_PROC(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "ping",
	    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, sc, 0, opgpu_sysctl_ping, "I",
	    "write N: run N pings and store the latency distribution in result");
	SYSCTL_ADD_PROC(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "reset",
	    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, sc, 0, opgpu_sysctl_reset, "I",
	    "write 1: virtio reset and fresh rings");
	SYSCTL_ADD_PROC(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "shm_bench",
	    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, sc, 0, opgpu_sysctl_shm_bench, "I",
	    "write MB: fill the BAR 4 region and have the back end sum it");
	SYSCTL_ADD_PROC(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "ram_bench",
	    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, sc, 0, opgpu_sysctl_ram_bench, "I",
	    "write MB: fill a guest-RAM buffer and have the back end sum it by address");
	SYSCTL_ADD_INT(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "wait", CTLFLAG_RW, &sc->wait_poll, 0,
	    "0: sleep until the interrupt, 1: spin on the used ring");
	SYSCTL_ADD_PROC(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "timeout_ms",
	    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, sc, 0, opgpu_sysctl_timeout, "I",
	    "control timeout, 1-60000 ms");
	SYSCTL_ADD_PROC(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "submit_timeout_ms",
	    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, sc, 1, opgpu_sysctl_timeout, "I",
	    "execution/scanout/bulk-read timeout, 1-60000 ms (host compilation included)");
	SYSCTL_ADD_INT(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "dead", CTLFLAG_RD, &sc->dead, 0,
	    "transport dead (SPEC v1): requests fail ENXIO until reset");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "bench_leaked", CTLFLAG_RD,
	    &sc->bench_leaked, 0, "ram_bench buffers never freed: the back end may still read them");
	SYSCTL_ADD_INT(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "event_idx", CTLFLAG_RD,
	    &sc->event_idx, 0, "VIRTIO_RING_F_EVENT_IDX negotiated");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "intrs", CTLFLAG_RD, &sc->intrs, 0,
	    "virtqueue interrupts");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "stale", CTLFLAG_RD, &sc->stale, 0,
	    "late replies to timed-out requests");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "resets", CTLFLAG_RD, &sc->resets, 0,
	    "device re-initialisations");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "shm_size", CTLFLAG_RD, &sc->shm_size,
	    0, "BAR 4 shared-memory size (0: none)");
	SYSCTL_ADD_STRING(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "result", CTLFLAG_RD, sc->result,
	    0, "last ping run");
	SYSCTL_ADD_STRING(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "bench_result", CTLFLAG_RD,
	    sc->bench_result, 0, "last shm_bench or ram_bench");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "live_commands", CTLFLAG_RD,
	    &sc->live_commands, 0, "live command descriptors published");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "live_batches", CTLFLAG_RD,
	    &sc->live_batches, 0, "live publication batches");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "live_max_batch", CTLFLAG_RD,
	    &sc->live_max_batch, 0, "maximum commands in one publication batch");
	strlcpy(sc->result, "no run yet", sizeof(sc->result));
	strlcpy(sc->bench_result, "no run yet", sizeof(sc->bench_result));
	device_printf(dev, "virtio id %d, queue size %d, event_idx %d\n", opgpu_virtio_id,
	    virtqueue_size(sc->vq), sc->event_idx);
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "pad_updates", CTLFLAG_RD,
	    &sc->pad_updates, 0, "accepted pad state applications");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "pad_timeouts", CTLFLAG_RD,
	    &sc->pad_timeouts, 0, "input response deadline misses (requests retained)");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "pad_stale", CTLFLAG_RD,
	    &sc->pad_stale, 0, "discarded old input responses");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "pad_errors", CTLFLAG_RD,
	    &sc->pad_errors, 0, "retried input delivery or enqueue errors");
	sc->transport_tag = EVENTHANDLER_REGISTER(opgpu_transport, opgpu_transport_call, sc,
	    EVENTHANDLER_PRI_ANY);
	return (0);

fail:
	/* Input allocations/thread creation can fail after interrupt setup.
	 * Quiesce the device before releasing any descriptor storage. */
	mtx_lock(&sc->mtx);
	virtio_stop(dev);
	mtx_unlock(&sc->mtx);
	opgpu_unmap_shm(sc);
	sysctl_ctx_free(&sc->sysctl);
	opgpu_free(sc);
	sx_destroy(&sc->pad_run);
	sx_destroy(&sc->run);
	mtx_destroy(&sc->mtx);
	return (error);
}

static int
opgpu_detach(device_t dev)
{
	struct opgpu_softc *sc = device_get_softc(dev);
	int error, last;

	/*
	 * No handler may be running or start once the locks below are gone. sysctl_ctx_free()
	 * waits for running handlers, so first tell a ping or bench run to stop at its next
	 * request instead of finishing (minutes for a long run). It is all or nothing: EBUSY comes
	 * only from its dry run, after which every oid is registered again (kern_sysctl.c), so the
	 * device stays usable when we refuse.
	 */
	mtx_lock(&sc->mtx);
	sc->detaching = 1;
	wakeup(sc);
	mtx_unlock(&sc->mtx);
	EVENTHANDLER_DEREGISTER(opgpu_transport, sc->transport_tag);
	error = sysctl_ctx_free(&sc->sysctl);
	if (error != 0) {
		mtx_lock(&sc->mtx);
		sc->detaching = 0;
		mtx_unlock(&sc->mtx);
		sc->transport_tag = EVENTHANDLER_REGISTER(opgpu_transport, opgpu_transport_call,
		    sc, EVENTHANDLER_PRI_ANY);
		return (error);
	}
	opgpu_pad_stop(sc);
	sx_xlock(&sc->run);
	mtx_lock(&sc->mtx);
	virtio_stop(dev);
	last = 0;
	while (virtqueue_drain(sc->vq, &last) != NULL)
		;
	if (sc->pad_vq != NULL) {
		last = 0;
		while (virtqueue_drain(sc->pad_vq, &last) != NULL)
			;
	}
	mtx_unlock(&sc->mtx);
	sx_xunlock(&sc->run);
	opgpu_unmap_shm(sc);
	opgpu_free(sc);
	sx_destroy(&sc->pad_run);
	sx_destroy(&sc->run);
	mtx_destroy(&sc->mtx);
	return (0);
}

static int
opgpu_shutdown(device_t dev)
{
	struct opgpu_softc *sc = device_get_softc(dev);

	mtx_lock(&sc->mtx);
	sc->detaching = 1;
	wakeup(sc);
	mtx_unlock(&sc->mtx);
	sx_xlock(&sc->run);
	/* Drain any reset which passed its detaching check before shutdown.
	 * The producer's final release must not race that reset's prison release. */
	opgpu_pad_stop(sc); /* joins after neutralization, before device power-down */
	mtx_lock(&sc->mtx);
	virtio_stop(dev);
	mtx_unlock(&sc->mtx);
	sx_xunlock(&sc->run);
	return (0);
}

static int
opgpu_suspend(device_t dev)
{

	/* No ring/device restore contract yet. Refuse before changing any state;
	 * a failed system suspend must leave both queues and input usable. */
	(void)dev;
	return (EBUSY);
}

static device_method_t opgpu_methods[] = {
	DEVMETHOD(device_probe,		opgpu_probe),
	DEVMETHOD(device_attach,	opgpu_attach),
	DEVMETHOD(virtio_attach_completed, opgpu_attach_completed),
	DEVMETHOD(device_detach,	opgpu_detach),
	DEVMETHOD(device_shutdown,	opgpu_shutdown),
	DEVMETHOD(device_suspend,	opgpu_suspend),
	DEVMETHOD_END
};

static driver_t opgpu_driver = {
	"opgpu",
	opgpu_methods,
	sizeof(struct opgpu_softc)
};

VIRTIO_DRIVER_MODULE(opgpu, opgpu_driver, NULL, NULL);
MODULE_VERSION(opgpu, 1);
MODULE_DEPEND(opgpu, virtio, 1, 1, 1);
MODULE_DEPEND(opgpu, orbis, 1, 1, 1);
