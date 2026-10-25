/*- SPDX-License-Identifier: BSD-2-Clause */
#include <sys/param.h>
#include <sys/systm.h>
#include <vm/vm.h>
#include <compat/orbis/dev/gc/graphics.h>

/* ASSUMED virtual platform state, shared by libkernel's open/ioctl/close
 * wrappers. Lifetime: module load, serialized by graphics sx. */
static uint32_t memory_pstate;

void
orbis_gbase_reset(void)
{
	memory_pstate = 0; /* ASSUMED initial state. */
}

int
orbis_gbase_ioctl(u_long command, void *data)
{
	uint32_t reply[12] = {0};

	switch (command) {
	case ORBIS_GBASE_CLOCK:
		/* READ compositor consumes +16 as denominator. ASSUMED 27 MHz
		 * scale and zero reserved words, not measured hardware clocks. */
		reply[4] = 27000000;
		memcpy(data, reply, sizeof(reply));
		return (0);
	case ORBIS_GBASE_GET_PSTATE:
		reply[0] = memory_pstate;
		/* ASSUMED reserved high word zero; READ wrapper copies low u32. */
		memcpy(data, reply, 8);
		return (0);
	case ORBIS_GBASE_SET_PSTATE:
		/* READ SysCore bounds states to 0..255. No hardware side effect. */
		if (*(uint32_t *)data > 255)
			return (EINVAL);
		memory_pstate = *(uint32_t *)data;
		return (0);
	default:
		return (ENOTTY);
	}
}
