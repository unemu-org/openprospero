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
		case 0: case 1: case 6: case 9: case 0xa: case 0xc: case 0x13:
			break;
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
		if (port->open)
			return (EBUSY);
		handle = request->a + 1; /* ASSUMED per-file handles 1..4. */
		error = dce_out(request->c, &handle, sizeof(handle));
		if (error == 0) error = orbis_dce_live_open(file, td, request->a);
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
		case 0x13: {
			/* ASSUMED progressive 1080p, refresh float 59.94, no sink size.
			 * READ exact 44-byte output; no hardware/sink claim. */
			uint32_t resolution[11] = {1920, 1080, 1920, 1080, 0x426fc28f};
			if (request->b != sizeof(resolution))
				return (EINVAL);
			return (dce_out(request->a, resolution, sizeof(resolution)));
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
				if ((request->b & 7) != 0)
					return (EINVAL);
				/* Full-width CPU VA, not a 40-bit IB. Validate 12 labels,
				 * then retain admission only, never a writable pointer. */
				error = orbis_graphics_range(td, request->b, 12 * 8, 0x30, false);
				if (error == 0) {
					port->labels = true; port->label_base = request->b;
				}
				return (error);
			}
		}
		return (ENOTTY);
	}
	if (command == ORBIS_DCE_ATTRIBUTE) {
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
		error = orbis_graphics_range(td, buffer->address, 4, 0x10, false);
		if (error == 0 && buffer->stereo)
			error = orbis_graphics_range(td, buffer->right, 4, 0x10, false);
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
