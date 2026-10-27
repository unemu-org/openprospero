/*- SPDX-License-Identifier: BSD-2-Clause */
#ifndef _DEV_VIRTIO_OPGPU_H_
#define _DEV_VIRTIO_OPGPU_H_
#ifdef _KERNEL
#include <sys/eventhandler.h>
#include "../../../../../graphics/protocol/errors.h"

#define OPGPU_FRAME_MAX 4096
#define OPGPU_MAP_BATCH 16
/* Host-runtime deadlines, not emulated hardware timing. Cold shader/device
 * compilation may outlast control traffic; both waits remain bounded. */
#define OPGPU_CONTROL_TIMEOUT_DEFAULT_MS 1000
#define OPGPU_SUBMIT_TIMEOUT_DEFAULT_MS 60000
struct opgpu_header {
	uint32_t magic;
	uint16_t version, type;
	uint32_t length, seq;
} __packed;

/* Optional-device KPI: no linker dependency from the Sony personality on the
 * transport module. Deregistration drains calls before device memory is freed.
 * A NULL frame probes attachment; epoch rejects a replaced/reset device.
 * The callback runs synchronously during this call, never after it returns. */
struct opgpu_transfer {
	void *frame;
	size_t size;
	/* Zero means one frame. Otherwise contiguous equal-sized MAP frames only.
	 * All commands retire before return; callbacks retain synchronous ownership. */
	unsigned count;
	uint64_t epoch;
	uint32_t ctx;
	uint64_t submit_id;
	bool wait_flip;
	uint32_t videoout, buffer_index;
	uint64_t flip_arg;
	void (*receive)(void *, const void *, size_t);
	void *arg;
	int error;
	bool present;
};
typedef void (*opgpu_transport_fn)(void *, struct opgpu_transfer *);
EVENTHANDLER_DECLARE(opgpu_transport, opgpu_transport_fn);

static __inline int
opgpu_transfer(struct opgpu_transfer *x)
{
	x->error = ENXIO;
	x->present = false;
	EVENTHANDLER_INVOKE(opgpu_transport, x);
	return (x->error);
}
#endif
#endif
