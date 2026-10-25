/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Inert UVD boot admission. Never accepts a decode submission.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <compat/orbis/dev/uvd/codec.h>

int
orbis_uvd_ioctl(struct orbis_codec_file *file, u_long command, void *data)
{
	switch (command) {
	case ORBIS_UVD_VERSION:
		*(uint32_t *)data = 0x20000; /* READ required protocol version. */
		return (0);
	case ORBIS_UVD_BASE:
		*(uint64_t *)data = ORBIS_UVD_HEAP; /* ASSUMED direct-map hint. */
		return (0);
	case ORBIS_UVD_START:
		file->active = true;
		return (0);
	case ORBIS_UVD_STOP:
		file->active = false;
		return (0);
	default:
		return (ENOTTY);
	}
}
