/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Copyright (c) 2026 Mikołaj Mikołajczyk
 *
 * opgpu(4): guest side of the OpenProspero GPU transport (chapter 09, op-5ry.33).
 *
 * Attaches to the virtio device with type OPGPU_VIRTIO_ID, which QEMU exposes through
 * vhost-user-test-device-pci,virtio-id=6 and the opgpu-vhost back end serves
 * (graphics/transport/vhost, --opgpu). One virtqueue. For now the only request is PING
 * (graphics/protocol/SPEC.md): a readable 24-byte request, a writable 24-byte PONG.
 *
 * Userland triggers N pings with sysctl and reads the latency distribution back:
 *   sysctl dev.opgpu.0.wait=0|1          0: sleep until the interrupt, 1: spin on the used ring
 *   sysctl dev.opgpu.0.ping=10000        runs 10000 pings, returns when done
 *   sysctl dev.opgpu.0.result            "n=… err=… min=… median=… p99=… max=… mean=… ns"
 * Latency is TSC cycles converted with tsc_freq (the timecounter has 1 us steps in TCG).
 * EVENT_IDX is negotiated when the back end offers it and hw.opgpu.event_idx=1 (default), read
 * at attach: kenv hw.opgpu.event_idx=0; kldunload opgpu; kldload opgpu.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/module.h>
#include <sys/mutex.h>
#include <sys/sglist.h>
#include <sys/sx.h>
#include <sys/sysctl.h>
#include <sys/time.h>

#include <machine/bus.h>
#include <machine/clock.h>
#include <machine/cpufunc.h>
#include <machine/resource.h>
#include <sys/bus.h>

#include <dev/virtio/virtio.h>
#include <dev/virtio/virtqueue.h>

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
#define	OPGPU_MAX_PINGS		1000000

struct opgpu_msg {
	uint32_t	magic;
	uint16_t	version;
	uint16_t	type;
	uint32_t	length;		/* bytes after the header */
	uint32_t	seq;
	uint64_t	payload;
} __packed;
CTASSERT(sizeof(struct opgpu_msg) == 24);

struct opgpu_softc {
	device_t		 dev;
	struct mtx		 mtx;		/* virtqueue and wakeups */
	struct sx		 run;		/* one ping run at a time */
	struct virtqueue	*vq;
	uint64_t		 features;
	struct opgpu_msg	*req;
	struct opgpu_msg	*rsp;
	struct sglist		*sg;
	int			 wait_poll;
	int			 event_idx;
	uint32_t		 seq;
	uint64_t		 intrs;
	char			 result[160];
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

/* One request/response round trip; returns 0 and the latency in ns, or an errno. */
static int
opgpu_ping_one(struct opgpu_softc *sc, uint64_t *ns)
{
	uint64_t t0, t1;
	uint32_t len;
	void *cookie;
	int error;

	mtx_assert(&sc->mtx, MA_OWNED);
	sc->seq++;
	*sc->req = (struct opgpu_msg){ .magic = OPGPU_MAGIC, .version = 0, .type = OPGPU_MSG_PING,
	    .length = 8, .seq = sc->seq, .payload = 0x0123456789abcdefULL ^ sc->seq };
	memset(sc->rsp, 0, sizeof(*sc->rsp));

	t0 = rdtsc();
	error = virtqueue_enqueue(sc->vq, sc, sc->sg, 1, 1);
	if (error != 0)
		return (error);
	virtqueue_notify(sc->vq);
	if (sc->wait_poll) {
		cookie = virtqueue_poll(sc->vq, &len);
	} else {
		while ((cookie = virtqueue_dequeue(sc->vq, &len)) == NULL) {
			/*
			 * Re-arm before sleeping: with EVENT_IDX this moves used_event to what we
			 * have consumed, otherwise the device sees an old used_event and never
			 * interrupts. Nonzero means the reply is already there.
			 */
			if (virtqueue_enable_intr(sc->vq) != 0)
				continue;
			if (msleep(sc, &sc->mtx, 0, "opgping", hz) == EWOULDBLOCK &&
			    (cookie = virtqueue_dequeue(sc->vq, &len)) == NULL)
				return (ETIMEDOUT);
		}
	}
	t1 = rdtsc();
	*ns = (t1 - t0) * 1000000000ULL / tsc_freq;

	if (cookie != sc || len < sizeof(*sc->rsp) || sc->rsp->magic != OPGPU_MAGIC ||
	    sc->rsp->type != OPGPU_MSG_PONG || sc->rsp->seq != sc->seq ||
	    sc->rsp->payload != sc->req->payload)
		return (EIO);
	return (0);
}

static int
opgpu_sysctl_ping(SYSCTL_HANDLER_ARGS)
{
	struct opgpu_softc *sc = arg1;
	uint64_t *lat, sum;
	int n, i, ok, err, error;

	n = 0;
	error = sysctl_handle_int(oidp, &n, 0, req);
	if (error != 0 || req->newptr == NULL)
		return (error);
	if (n <= 0 || n > OPGPU_MAX_PINGS)
		return (EINVAL);

	lat = malloc(sizeof(*lat) * n, M_OPGPU, M_WAITOK);
	sx_xlock(&sc->run);
	mtx_lock(&sc->mtx);
	if (sc->wait_poll)
		virtqueue_disable_intr(sc->vq);
	else
		virtqueue_enable_intr(sc->vq);
	ok = err = 0;
	sum = 0;
	for (i = 0; i < n; i++) {
		error = opgpu_ping_one(sc, &lat[ok]);
		if (error == ETIMEDOUT || error == ENOSPC) {
			err++;
			break;
		}
		if (error != 0) {
			err++;
			continue;
		}
		sum += lat[ok++];
	}
	virtqueue_enable_intr(sc->vq);
	mtx_unlock(&sc->mtx);

	if (ok > 0) {
		qsort(lat, ok, sizeof(*lat), cmp_u64);
		snprintf(sc->result, sizeof(sc->result),
		    "n=%d err=%d min=%ju median=%ju p99=%ju max=%ju mean=%ju ns wait=%s event_idx=%d",
		    ok, err, (uintmax_t)lat[0], (uintmax_t)lat[ok / 2],
		    (uintmax_t)lat[(ok * 99) / 100 < ok ? (ok * 99) / 100 : ok - 1],
		    (uintmax_t)lat[ok - 1], (uintmax_t)(sum / ok),
		    sc->wait_poll ? "poll" : "intr", sc->event_idx);
	} else {
		snprintf(sc->result, sizeof(sc->result), "n=0 err=%d (last error %d)", err, error);
	}
	sx_xunlock(&sc->run);
	free(lat, M_OPGPU);
	return (err != 0 && ok == 0 ? EIO : 0);
}

static int
opgpu_attach(device_t dev)
{
	struct opgpu_softc *sc = device_get_softc(dev);
	struct sysctl_ctx_list *ctx;
	struct sysctl_oid *tree;
	struct vq_alloc_info vqi;
	uint64_t want;
	int error;

	sc->dev = dev;
	mtx_init(&sc->mtx, device_get_nameunit(dev), NULL, MTX_DEF);
	sx_init(&sc->run, "opgpu run");
	virtio_set_feature_desc(dev, opgpu_feature_desc);

	want = opgpu_event_idx ? VIRTIO_RING_F_EVENT_IDX : 0;
	sc->features = virtio_negotiate_features(dev, want);
	error = virtio_finalize_features(dev);
	if (error != 0) {
		device_printf(dev, "cannot finalize features: %d\n", error);
		goto fail;
	}
	sc->event_idx = virtio_with_feature(dev, VIRTIO_RING_F_EVENT_IDX);

	sc->req = malloc(sizeof(*sc->req), M_OPGPU, M_WAITOK | M_ZERO);
	sc->rsp = malloc(sizeof(*sc->rsp), M_OPGPU, M_WAITOK | M_ZERO);
	sc->sg = sglist_alloc(2, M_WAITOK);
	sglist_append(sc->sg, sc->req, sizeof(*sc->req));
	sglist_append(sc->sg, sc->rsp, sizeof(*sc->rsp));

	VQ_ALLOC_INFO_INIT(&vqi, 0, opgpu_vq_intr, sc, &sc->vq, "%s ping",
	    device_get_nameunit(dev));
	error = virtio_alloc_virtqueues(dev, 1, &vqi);
	if (error != 0) {
		device_printf(dev, "cannot allocate the virtqueue: %d\n", error);
		goto fail;
	}
	error = virtio_setup_intr(dev, INTR_TYPE_MISC | INTR_MPSAFE);
	if (error != 0) {
		device_printf(dev, "cannot set up interrupts: %d\n", error);
		goto fail;
	}

	ctx = device_get_sysctl_ctx(dev);
	tree = device_get_sysctl_tree(dev);
	SYSCTL_ADD_PROC(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "ping",
	    CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_MPSAFE, sc, 0, opgpu_sysctl_ping, "I",
	    "write N: run N pings and store the latency distribution in result");
	SYSCTL_ADD_INT(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "wait", CTLFLAG_RW, &sc->wait_poll, 0,
	    "0: sleep until the interrupt, 1: spin on the used ring");
	SYSCTL_ADD_INT(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "event_idx", CTLFLAG_RD,
	    &sc->event_idx, 0, "VIRTIO_RING_F_EVENT_IDX negotiated");
	SYSCTL_ADD_U64(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "intrs", CTLFLAG_RD, &sc->intrs, 0,
	    "virtqueue interrupts");
	SYSCTL_ADD_STRING(ctx, SYSCTL_CHILDREN(tree), OID_AUTO, "result", CTLFLAG_RD, sc->result,
	    0, "last ping run");
	strlcpy(sc->result, "no run yet", sizeof(sc->result));
	device_printf(dev, "virtio id %d, queue size %d, event_idx %d\n", opgpu_virtio_id,
	    virtqueue_size(sc->vq), sc->event_idx);
	return (0);

fail:
	if (sc->sg != NULL)
		sglist_free(sc->sg);
	free(sc->req, M_OPGPU);
	free(sc->rsp, M_OPGPU);
	sx_destroy(&sc->run);
	mtx_destroy(&sc->mtx);
	return (error);
}

static int
opgpu_detach(device_t dev)
{
	struct opgpu_softc *sc = device_get_softc(dev);
	int last;

	sx_xlock(&sc->run);
	mtx_lock(&sc->mtx);
	virtio_stop(dev);
	last = 0;
	while (virtqueue_drain(sc->vq, &last) != NULL)
		;
	mtx_unlock(&sc->mtx);
	sx_xunlock(&sc->run);
	sglist_free(sc->sg);
	free(sc->req, M_OPGPU);
	free(sc->rsp, M_OPGPU);
	sx_destroy(&sc->run);
	mtx_destroy(&sc->mtx);
	return (0);
}

static device_method_t opgpu_methods[] = {
	DEVMETHOD(device_probe,		opgpu_probe),
	DEVMETHOD(device_attach,	opgpu_attach),
	DEVMETHOD(device_detach,	opgpu_detach),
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
