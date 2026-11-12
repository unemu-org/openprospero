/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Virtual VideoOut admission. An attached runtime owns display completion;
 * without one, preserve the inert boot contract. Label/event pages remain RAM.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <vm/vm.h>
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/orbis/dev/uvd/codec.h>

/* READ: 11.00 VideoOut +4ca0 and SysAvControl +423327..42341e.
 * The latter constructs the same record for FLIP_CONTROL start (op 0xf).
 * ASSUMED values: disconnected 1080P_5994 RGB444, matching av_control's
 * supported timing row. AV state is private to its opening fd; there is no
 * published display snapshot to read. See t2-dce-vomode.md for opaque fields.
 * Every designated index is a byte offset / 4, NOT a public VideoOut enum. */
static const uint32_t dce_current_mode[0x54 / 4] = {
	[0x00 / 4] = 0,          /* display selector: SysAvControl state & 7 */
	[0x04 / 4] = 0,          /* opaque mode parameter */
	[0x08 / 4] = 0,          /* opaque timing byte, widened to u32 */
	[0x0c / 4] = 8,          /* READ timing table index: 1080P_5994 */
	[0x10 / 4] = 14836,      /* pixel PLL in 10 kHz units */
	[0x14 / 4] = 2199,       /* horizontal total minus one */
	[0x18 / 4] = 1124,       /* vertical total minus one */
	[0x1c / 4] = 1920,       /* active width: timing[2] - timing[3] */
	[0x20 / 4] = 1080,       /* active height: timing[7] - timing[8] */
	[0x24 / 4] = 0,          /* progressive (interlace/stereo selector) */
	[0x28 / 4] = 0,          /* opaque boolean mode parameter */
	[0x2c / 4] = 0,          /* RGB444 encoding; public encoding byte = 1 */
	[0x30 / 4] = 0,          /* 24bpp depth selector */
	[0x34 / 4] = 0,          /* READ caller writes zero */
	[0x38 / 4] = 0x426fc28f, /* refresh IEEE754 float 59.94 */
	[0x3c / 4] = 0,          /* opaque boolean colour parameter */
	[0x40 / 4] = 0,          /* opaque mode parameter */
	[0x44 / 4] = (2997U << 16) | 41, /* u16 v-active start, rounded Hz * 50 */
	[0x48 / 4] = 0,          /* mode flags; PSM computes mode value 1 */
	[0x4c / 4] = 0,          /* READ caller writes zero */
	[0x50 / 4] = 0,          /* READ caller writes zero */
};
_Static_assert(sizeof(dce_current_mode) == 0x54, "current mode reply");

/* READ VideoOut +19e5..1a0a (port), +92d4..9302 (Sys/bus):
 * identical 0x2c-byte record. ASSUMED same virtual timing as current mode,
 * progressive, no sink dimensions or additional capabilities. */
static const uint32_t dce_resolution[0x2c / 4] = {
	1920, 1080, 1920, 1080, 0x426fc28f
};

static int
dce_out(uint64_t address, const void *value, size_t size)
{
	return (copyout(value, (void *)(uintptr_t)address, size));
}

int
orbis_dce_ioctl(struct orbis_graphics_file *file, u_long command, void *data,
    struct thread *td)
{
	struct orbis_dce_request *request = data;
	struct orbis_dce_event_page *event = data;
	const struct orbis_dce_buffer *buffer = data;
	const struct orbis_dce_flip *flip = data;
	struct orbis_graphics_port *port;
	uint64_t handle, offset, length = ORBIS_GPU_PAGE;
	uint64_t accepted[2] = {0x58, 0}; /* ASSUMED accepted, no completion. */
	unsigned index, slot;
	int error;

	if (command == ORBIS_DCE_SCANIN)
		return (orbis_codec_scanin(td, data));
	/* Global requests precede per-file port-handle lookup. The shared cdev
	 * has already checked Sony personality and opening-aspace ownership. */
	if (command == ORBIS_DCE_REQUEST && request->handle == 0 &&
	    (request->op == 0x13 || request->op == 0xa || request->op == 0x12)) {
		/* READ Sys resolution/flip: a=out, b=size, c=bus index.
		 * Sys vblank +93e7..942e instead uses a=index, b=out, c=0x28.
		 * These are bus queries, legal before opening any port. */
		uint8_t status[72] = {0};
		uint64_t bus = request->op == 0x12 ? request->a : request->c;
		if (bus > 1)
			return (EINVAL);
		if (request->op == 0x13) {
			if (request->b != sizeof(dce_resolution))
				return (EINVAL);
			return (dce_out(request->a, dce_resolution, sizeof(dce_resolution)));
		}
		/* ASSUMED global status observes this fd's bus-matching port,
		 * never another process's display. Closed ports have no activity.
		 * Reuse live snapshots so queries cannot invent completions. */
		port = &file->port[bus];
		error = orbis_dce_access(port, td);
		if (error != 0)
			return (error);
		if (request->op == 0x12) {
			if (request->c != 40)
				return (EINVAL);
			orbis_dce_vblank_status(port, status);
			return (dce_out(request->b, status, 40));
		}
		if (request->b != sizeof(status))
			return (EINVAL);
		memset(status + 40, 0xff, 4);
		memcpy(status + 44, &port->pending, 4);
		orbis_dce_status(port, status);
		return (dce_out(request->a, status, sizeof(status)));
	}
	if (command == ORBIS_DCE_REQUEST && request->op == 0x1e) {
		/* READ +4cb7..4cdf: handle=0, a=out, b=0x54, c=bus index.
		 * Public bus 0/2 maps to index 0/1; neither is a DCE handle.
		 * ASSUMED both virtual buses expose the same disconnected mode. */
		if (request->handle != 0 || request->b != sizeof(dce_current_mode) ||
		    request->c > 1)
			return (EINVAL);
		return (dce_out(request->a, dce_current_mode, sizeof(dce_current_mode)));
	}
	if (command == ORBIS_DCE_REQUEST && request->op == 0x10) {
		/* READ SysAvControl +4221c9..4221eb: global FLIP_CONTROL
		 * finish, all arguments zero. ASSUMED idempotent admission for
		 * the virtual display; no flip completion, event or mode change.
		 * Start (0xf) remains ENOTTY: mode publication is not established. */
		if (request->handle != 0 || request->a != 0 || request->b != 0 ||
		    request->c != 0)
			return (EINVAL);
		return (0);
	}
	if (command == ORBIS_DCE_EVENT_PAGE) {
		/* READ conditional external provider, required RAM contract.
		 * ASSUMED page assignment; no events or event-data operations. */
		if (event->op > 1)
			return (ENOTTY);
		if (event->port < 1 || event->port > 3)
			return (EINVAL);
		index = 1U << event->port;
		if (event->op == 0) {
			if (file->event_pages & index)
				return (EBUSY);
			event->offset = (4 + event->port) * ORBIS_GPU_PAGE;
			event->size = ORBIS_GPU_PAGE;
			bzero(event->reserved, sizeof(event->reserved)); /* ASSUMED */
			file->event_pages |= index;
		} else {
			if (!(file->event_pages & index))
				return (EINVAL);
			file->event_pages &= ~index;
		}
		return (0);
	}
	/* Refuse unknown identities and suboperations before handle validation. */
	if (command == ORBIS_DCE_REQUEST) {
		switch (request->op) {
		case 0: case 1: case 4: case 5: case 6: case 9: case 0xa: case 0xb: case 0xc: case 0x13:
			break;
		case 0x12:
			return (EINVAL); /* READ Sys-only; handle must be zero. */
		case 0x1f:
			if (request->a != 2 && request->a != 9 && request->a != 12)
				return (ENOTTY);
			break;
		default:
			return (ENOTTY);
		}
	} else if (command != ORBIS_DCE_ATTRIBUTE && command != ORBIS_DCE_BUFFER &&
	    command != ORBIS_DCE_FLIP)
		return (ENOTTY);
	if (command == ORBIS_DCE_REQUEST && request->op == 0) {
		if (request->handle != 0 || request->a > 3)
			return (EINVAL);
		port = &file->port[request->a];
		if (port->open || port->retiring)
			return (EBUSY);
		handle = request->a + 1; /* ASSUMED per-file handles 1..4. */
		error = dce_out(request->c, &handle, sizeof(handle));
		if (error == 0) {
			port->retiring = true;
			error = orbis_dce_live_open(file, td, request->a);
			port->retiring = false;
		}
		if (error == 0) port->open = true;
		return (error);
	}
	handle = command == ORBIS_DCE_REQUEST ? request->handle : *(uint64_t *)data;
	if (handle < 1 || handle > 4)
		return (EINVAL);
	index = handle - 1;
	port = &file->port[index];
	if (!port->open)
		return (EINVAL);
	error = orbis_dce_access(port, td);
	if (error != 0) return (error);
	if (command == ORBIS_DCE_REQUEST) {
		switch (request->op) {
		case 1:
			if (port->pending != 0)
				return (EBUSY);
			orbis_dce_live_close(port);
			bzero(port, sizeof(*port));
			return (0);
		case 4:
			/* READ VideoOut +23ea..2417 and +6e4c..6ebc:
			 * op 4, a is a buffer index (0..15), not an attribute slot. */
			if (request->a >= 16 || !(port->buffers & (1U << request->a))) return (EINVAL);
			if (port->pending != 0) return (EBUSY);
			error = orbis_dce_unregister(port, request->a);
			if (error != 0) return (error);
			port->buffers &= ~(1U << request->a);
			bzero(&port->buffer_data[request->a], sizeof(port->buffer_data[0]));
			return (0);
		case 5:
			/* READ +121b..1264: attribute set retirement follows its
			 * per-buffer op-4 loop. Do not remove an in-use attribute. */
			if (request->a >= 4 || !(port->attributes & (1U << request->a))) return (EINVAL);
			for (slot = 0; slot < 16; slot++)
				if ((port->buffers & (1U << slot)) && port->buffer_data[slot].attribute == request->a) return (EBUSY);
			port->attributes &= ~(1U << request->a);
			bzero(port->attribute_data[request->a], sizeof(port->attribute_data[0]));
			return (0);
		case 6:
			if ((int64_t)request->a < -1 || (int64_t)request->a > 2)
				return (EINVAL);
			port->rate = (int64_t)request->a; /* ASSUMED virtual rate. */
			return (0);
		case 9:
			offset = index * ORBIS_GPU_PAGE; /* ASSUMED label-page layout. */
			error = dce_out(request->a, &offset, sizeof(offset));
			return (error != 0 ? error : dce_out(request->b, &length, sizeof(length)));
		case 0xa: {
			uint8_t status[72] = {0}; /* ASSUMED no completed flips. */
			if (request->b != sizeof(status))
				return (EINVAL);
			memset(status + 40, 0xff, 4); /* ASSUMED current buffer -1. */
			memcpy(status + 44, &port->pending, 4);
			orbis_dce_status(port, status);
			return (dce_out(request->a, status, sizeof(status)));
		}
		case 0xc: {
			uint8_t configuration[64] = {0}; /* ASSUMED no pending update. */
			if (request->b != sizeof(configuration))
				return (EINVAL);
			return (dce_out(request->a, configuration, sizeof(configuration)));
		}
		case 0xb: {
			/* READ +18bc..18dd: count, process time, TSC (u64),
			 * flags byte +24, then reserved through +39. */
			uint8_t status[40] = {0};
			if (request->b != sizeof(status))
				return (EINVAL);
			orbis_dce_vblank_status(port, status);
			return (dce_out(request->a, status, sizeof(status)));
		}
		case 0x13: {
			if (request->b != sizeof(dce_resolution))
				return (EINVAL);
			return (dce_out(request->a, dce_resolution, sizeof(dce_resolution)));
		}
		case 0x1f:
			switch (request->a) {
			case 2:
				if (request->b != 1)
					return (EINVAL);
				port->blank = true; /* ASSUMED virtual blank-after-resume. */
				return (0);
			case 9:
				if (request->b != index || request->c < 1 || request->c > 3)
					return (EINVAL);
				port->pipe = request->c; /* ASSUMED virtual pipe mode. */
				return (0);
			case 12:
				if (port->pending != 0) return (EBUSY);
				if ((request->b & 7) != 0)
					return (EINVAL);
				/* READ libSceVideoOut +0xbbd4: 16 eight-byte slots.
				 * Full-width CPU VA, not a 40-bit IB; retain admission
				 * only, never a writable pointer. */
				return (orbis_dce_bind(port, td, request->b));
			}
		}
		return (ENOTTY);
	}
	if (command == ORBIS_DCE_ATTRIBUTE) {
		if (port->pending != 0) return (EBUSY);
		/* READ slot is byte +8, NOT the full word (caller uses its high
		 * bit). Format payload is recorded admission, not interpreted. */
		slot = ((const uint8_t *)data)[8];
		if (slot > 3)
			return (EINVAL);
		memcpy(port->attribute_data[slot], data, 48);
		port->attributes |= 1U << slot;
		return (0);
	}
	if (command == ORBIS_DCE_BUFFER) {
		if (buffer->index >= 16 || buffer->attribute >= 4 || buffer->stereo > 1 ||
		    !(port->attributes & (1U << buffer->attribute)))
			return (EINVAL);
		/* READ one address per ioctl. Admission validates the first word;
		 * complete surface extent/format validation belongs to execution. */
		error = orbis_graphics_range(td, buffer->address, 4, port->live == NULL ? 0x10 : 0, false);
		if (error == 0 && buffer->stereo)
			error = orbis_graphics_range(td, buffer->right, 4, port->live == NULL ? 0x10 : 0, false);
		if (error == 0) error = orbis_dce_register(port, td, buffer);
		if (error == 0) {
			port->buffer_data[buffer->index] = *buffer;
			port->buffers |= 1U << buffer->index;
		}
		return (error);
	}
	/* The historical device-absent contract admits ordinary flips only. */
	if (flip->eop != 0 && port->live == NULL)
		return (ENOTTY);
	if (flip->mode < 1 || flip->mode > 6 ||
	    (flip->index != UINT64_MAX && (flip->index >= 16 ||
	    !(port->buffers & (1U << flip->index)))))
		return (EINVAL);
	if (port->live != NULL) return (orbis_dce_flip(port, td, flip));
	if (port->pending == UINT32_MAX)
		return (EAGAIN);
	error = dce_out(flip->status_out, accepted, sizeof(accepted));
	if (error == 0)
		port->pending++;
	return (error);
}
