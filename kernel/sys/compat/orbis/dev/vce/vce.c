/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * VCE configuration only. Firmware is caller data, never read or executed.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <vm/vm.h>
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/orbis/dev/uvd/codec.h>

int
orbis_vce_ioctl(struct orbis_codec_file *file, u_long command, void *data,
    struct thread *td)
{
	struct orbis_vce_config *config = data;
	struct orbis_vce_event *event = data;
	int error;

	switch (command) {
	case ORBIS_VCE_VERSION:
		*(uint32_t *)data = 0x700; /* READ required protocol version. */
		return (0);
	case ORBIS_VCE_CONFIG:
		/* READ base-console startup: +20 forced zero; firmware offset
		 * +24, scanin offset +28, firmware length +40. Ignore undefined
		 * padding/unused words. ASSUMED bounds, no firmware byte access. */
		if ((config->address & 0x3fff) != 0 || config->address == 0 ||
		    config->word[3] != 0 || config->word[4] != 0x1000 ||
		    config->word[5] != 0x101000 || config->word[6] != 64 ||
		    config->word[7] != 8 || config->word[8] == 0 ||
		    config->word[8] > 0x100000 || config->word[14] != 2)
			return (EINVAL);
		error = orbis_graphics_range(td, config->address, 0x105000, 0x10, false);
		if (error == 0)
			file->active = true;
		return (error);
	case ORBIS_VCE_EVENT:
		if (event->reserved != 0 || event->selector != 0)
			return (EINVAL);
		if (!file->active)
			return (EINVAL);
		event->handle = 0; /* ASSUMED per-file idle event identity. */
		file->event = true;
		return (0);
	case ORBIS_VCE_UNEVENT:
		if (*(uint32_t *)data != 0 || !file->event)
			return (EINVAL);
		file->event = false;
		return (0);
	case ORBIS_VCE_STOP:
		if (*(uint32_t *)data != 0)
			return (EINVAL);
		file->active = false;
		return (0);
	case ORBIS_VCE_SCANIN:
		if (!file->active)
			return (EINVAL);
		/* ASSUMED empty region descriptors, no captured frames. */
		bzero(data, 96);
		return (0);
	default:
		/* Includes c0308403: no encoding submission is admitted. */
		return (ENOTTY);
	}
}
