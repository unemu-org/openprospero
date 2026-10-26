/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * ASSUMED idle audio-job admission. No instances, batches or audio decoding.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <compat/orbis/dev/uvd/codec.h>
#include <compat/orbis/dev/ajm/ajm.h>

int
orbis_ajm_ioctl(struct orbis_codec_file *file, u_long command, void *data)
{
	struct orbis_ajm_request *request = data;
	struct orbis_ajm_instance *instance = data;
	uint32_t bit;

	/* Reject work and malformed full identities even after finalize, without
	 * interpreting an envelope or following a nested userspace address. */
	if (command != ORBIS_AJM_FINALIZE && command != ORBIS_AJM_REGISTER &&
	    command != ORBIS_AJM_UNREGISTER && command != ORBIS_AJM_INSTANCE_CREATE)
		return (ENOTTY);
	if (!file->active)
		return (EINVAL);
	if (command == ORBIS_AJM_INSTANCE_CREATE) {
		if (instance->module > 22)
			return (EINVAL);
		/* READ libSce{Ac3,Dts}Enc tolerate a negative create result.
		 * ASSUMED no codec backend: never allocate an ID or accept work.
		 * Report the library error, not a false "context does not exist". */
		instance->result = (file->ajm_modules & (1U << instance->module)) ?
		    ORBIS_AJM_UNSUPPORTED : ORBIS_AJM_ABSENT;
		instance->id = UINT32_MAX;
		return (0);
	}
	if (command == ORBIS_AJM_FINALIZE) {
		file->ajm_modules = 0;
		file->active = false;
		request->result = 0;
		return (0);
	}
	/* READ Psm requires modules 1/0; audiod loads Ac3Enc/DtsEnc (7/10).
	 * Other envelope bytes are undefined stack contents in libSceAjm. */
	if (request->module > 22)
		return (EINVAL);
	if (request->module != 0 && request->module != 1 &&
	    request->module != 7 && request->module != 10) {
		request->result = ORBIS_AJM_UNSUPPORTED;
		return (0);
	}
	bit = 1U << request->module;
	if (command == ORBIS_AJM_REGISTER) {
		request->result = (file->ajm_modules & bit) != 0 ?
		    ORBIS_AJM_REGISTERED : 0;
		file->ajm_modules |= bit;
	} else {
		request->result = (file->ajm_modules & bit) != 0 ?
		    0 : ORBIS_AJM_ABSENT;
		file->ajm_modules &= ~bit;
	}
	return (0);
}
