/* SPDX-License-Identifier: BSD-2-Clause */
/* Test-only observer: input comes exclusively from the real opgpu transport. */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/module.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/sx.h>
#include <sys/jail.h>
#include <compat/sce/sce_hid.h>

static int
observe(const char *name, bool attached)
{
	struct prison *pr;
	struct sce_hid_pad_sample sample;
	uint64_t client;
	int error, i;

	sx_slock(&allprison_lock);
	pr = prison_find_name(&prison0, name);
	if (pr != NULL) {
		prison_hold_locked(pr);
		prison_unlock(pr);
	}
	sx_sunlock(&allprison_lock);
	if (pr == NULL)
		return (ESRCH);
	error = sce_hid_pad_client_open(pr, &client);
	if (error != 0) { prison_free(pr); return (error); }
	for (i = 0; i < 500; i++) {
		error = sce_hid_pad_read(pr, client, false, &sample);
		if (error != 0 || (sample.attached == attached &&
		    sample.buttons == (attached ? SCE_HID_PAD_BUTTONS : 0)))
			break;
		pause("padtest", MAX(1, hz / 100));
	}
	if (error == 0 && i == 500)
		error = ETIMEDOUT;
	(void)sce_hid_pad_client_close(pr, client);
	prison_free(pr);
	return (error);
}
static int
modevent(module_t mod, int type, void *arg)
{
	int error;
	(void)mod; (void)arg;
	if (type == MOD_UNLOAD) return (0);
	if (type != MOD_LOAD) return (EOPNOTSUPP);
	error = observe("sony", true);
	if (error == 0) error = observe("opgpu-pad-sibling", false);
	if (error == 0) printf("opgpu pad VM PASS: idle input, exact jail, admitted buttons\n");
	return (error);
}
static moduledata_t data = { "opgpu_pad_test", modevent, NULL };
DECLARE_MODULE(opgpu_pad_test, data, SI_SUB_DRIVERS, SI_ORDER_ANY);
MODULE_VERSION(opgpu_pad_test, 1);
MODULE_DEPEND(opgpu_pad_test, orbis, 1, 1, 1);
