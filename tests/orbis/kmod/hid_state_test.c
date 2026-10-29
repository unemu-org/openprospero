/* SPDX-License-Identifier: BSD-2-Clause
 * Test-only guest module. No feed ioctl, sysctl, device or resident producer.
 * Exercises exported production APIs against two isolated test jails.
 * Never touches the Sony session. */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/module.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/sx.h>
#include <compat/sce/sce_hid.h>
#include "../host/hid_state_cases.h"
static struct prison *ioctl_prison;

static int
hid_state_event(module_t module __unused, int event, void *arg __unused)
{
    struct prison *pr, *other;
    int error;

    if (event == MOD_UNLOAD) {
        if (ioctl_prison != NULL) {
            (void)sce_hid_pad_set(ioctl_prison, false, 0);
            prison_free(ioctl_prison);
            ioctl_prison = NULL;
        }
        return (0);
    }
    if (event != MOD_LOAD)
        return (EOPNOTSUPP);
    sx_slock(&allprison_lock);
    pr = prison_find_name(&prison0, "hid-state-test-a");
    if (pr != NULL) {
        prison_hold_locked(pr);
        mtx_unlock(&pr->pr_mtx);
    }
    other = prison_find_name(&prison0, "hid-state-test-b");
    if (other != NULL) {
        prison_hold_locked(other);
        mtx_unlock(&other->pr_mtx);
    }
    sx_sunlock(&allprison_lock);
    if (pr == NULL || other == NULL) {
        if (pr != NULL) prison_free(pr);
        if (other != NULL) prison_free(other);
        return (ENOENT);
    }
    error = hid_state_cases(pr, other);
    prison_free(pr);
    prison_free(other);
    if (error == 0) {
        sx_slock(&allprison_lock);
        ioctl_prison = prison_find_name(&prison0, "hid-state-ioctl");
        if (ioctl_prison != NULL) {
            prison_hold_locked(ioctl_prison);
            mtx_unlock(&ioctl_prison->pr_mtx);
        }
        sx_sunlock(&allprison_lock);
        if (ioctl_prison == NULL)
            error = ENOENT;
        else {
            error = sce_hid_pad_set(ioctl_prison, true, 0);
            if (error != 0) {
                prison_free(ioctl_prison);
                ioctl_prison = NULL;
            }
        }
    }
    printf("hid state guest: %s\n", error == 0 ? "PASS" : "FAIL");
    return (error);
}
static moduledata_t hid_state_module = {
    "hid_state_test", hid_state_event, NULL
};
DECLARE_MODULE(hid_state_test, hid_state_module, SI_SUB_DRIVERS, SI_ORDER_ANY);
MODULE_DEPEND(hid_state_test, orbis, 1, 1, 1);
MODULE_VERSION(hid_state_test, 1);
