/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * READ 11.00 libSceAjm envelopes; t2-ajm-boot.md labels assumed replies.
 */
#ifndef _ORBIS_AJM_H_
#define _ORBIS_AJM_H_
#define ORBIS_AJM_FINALIZE 0xc0288900UL
#define ORBIS_AJM_REGISTER 0xc0288903UL
#define ORBIS_AJM_UNREGISTER 0xc0288904UL
#define ORBIS_AJM_INSTANCE_CREATE 0xc0288905UL
#define ORBIS_AJM_UNSUPPORTED 0x80930008U
#define ORBIS_AJM_REGISTERED 0x80930009U
#define ORBIS_AJM_ABSENT 0x8093000aU
struct orbis_ajm_request {
	uint32_t result, undefined;
	uint32_t module, unused[7];
};
struct orbis_ajm_instance {
	uint32_t result, undefined;
	uint64_t flags;
	uint32_t module, id, unused[4];
};
_Static_assert(sizeof(struct orbis_ajm_request) == 40, "AJM envelope");
_Static_assert(sizeof(struct orbis_ajm_instance) == 40, "AJM instance envelope");
#endif
