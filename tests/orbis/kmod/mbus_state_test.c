/* SPDX-License-Identifier: BSD-2-Clause
 * Test-only neutral attach on load, detach on unload, one isolated jail.
 * No endpoint, input injector or reference to the live Sony session. */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/module.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/sx.h>
#include <compat/sce/sce_hid.h>
static struct prison *test_prison;

static int
mbus_state_event(module_t module __unused, int event, void *arg __unused)
{
    int error;

    if (event == MOD_UNLOAD) {
        if (test_prison != NULL) {
            (void)sce_hid_pad_set(test_prison, false, 0);
            prison_free(test_prison);
            test_prison = NULL;
        }
        return (0);
    }
    if (event != MOD_LOAD)
        return (EOPNOTSUPP);
    sx_slock(&allprison_lock);
    test_prison = prison_find_name(&prison0, "mbus-state-test");
    if (test_prison != NULL) {
        prison_hold_locked(test_prison);
        mtx_unlock(&test_prison->pr_mtx);
    }
    sx_sunlock(&allprison_lock);
    if (test_prison == NULL)
        return (ENOENT);
    error = sce_hid_pad_set(test_prison, true, 0);
    if (error != 0) {
        prison_free(test_prison);
        test_prison = NULL;
    }
    return (error);
}
static moduledata_t mbus_state_module = {
    "mbus_state_test", mbus_state_event, NULL
};
DECLARE_MODULE(mbus_state_test, mbus_state_module, SI_SUB_DRIVERS, SI_ORDER_ANY);
MODULE_DEPEND(mbus_state_test, orbis, 1, 1, 1);
MODULE_VERSION(mbus_state_test, 1);
