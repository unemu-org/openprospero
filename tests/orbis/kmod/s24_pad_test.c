/* SPDX-License-Identifier: BSD-2-Clause
 * S24 ONLY. Never linked into orbis.ko or installed in the target kernel.
 * Pin the existing exact sony prison once; do not follow jail-name reuse.
 * Native prison0 root controls authored state via debug.s24_pad.control:
 * decimal jid:attached:hex-buttons. Read: same fields plus uptime milliseconds.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/module.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/sx.h>
#include <sys/priv.h>
#include <sys/proc.h>
#include <sys/sysctl.h>
#include <sys/time.h>
#include <compat/sce/sce_hid.h>

static struct prison *pad_prison;
static struct sysctl_ctx_list pad_ctx;
static struct sx pad_lock;
static bool attached;
static uint32_t buttons;

static int
s24_pad_control(SYSCTL_HANDLER_ARGS)
{
    char buffer[96], tail;
    unsigned int jid, present, mask;
    int error;

    (void)oidp;
    (void)arg1;
    (void)arg2;
    if (req->td->td_ucred->cr_prison != &prison0)
        return (EPERM);
    error = priv_check(req->td, PRIV_DRIVER);
    if (error != 0)
        return (error);
    sx_xlock(&pad_lock);
    snprintf(buffer, sizeof(buffer), "%u:%u:%08x:%ju",
        pad_prison->pr_id, attached, buttons,
        (uintmax_t)(sbinuptime() / SBT_1MS));
    error = sysctl_handle_string(oidp, buffer, sizeof(buffer), req);
    if (error == 0 && req->newptr != NULL) {
        if (sscanf(buffer, "%u:%u:%x%c", &jid, &present, &mask, &tail) != 3 ||
            jid != (unsigned int)pad_prison->pr_id || present > 1 ||
            (mask & ~SCE_HID_PAD_BUTTONS) != 0 || (!present && mask != 0))
            error = EINVAL;
        else {
            error = sce_hid_pad_set(pad_prison, present != 0, mask);
            if (error == 0) {
                attached = present != 0;
                buttons = mask;
            }
        }
    }
    sx_xunlock(&pad_lock);
    return (error);
}

static int
s24_pad_event(module_t module __unused, int event, void *arg __unused)
{
    struct sysctl_oid *node;
    int error;

    if (event == MOD_UNLOAD) {
        /* FreeBSD deregistration drains in-flight handlers before freeing pr. */
        error = sysctl_ctx_free(&pad_ctx);
        if (error != 0)
            return (error);
        (void)sce_hid_pad_set(pad_prison, false, 0);
        prison_free(pad_prison);
        pad_prison = NULL;
        sx_destroy(&pad_lock);
        return (0);
    }
    if (event != MOD_LOAD)
        return (EOPNOTSUPP);
    sx_slock(&allprison_lock);
    pad_prison = prison_find_name(&prison0, "sony");
    if (pad_prison != NULL) {
        prison_hold_locked(pad_prison);
        mtx_unlock(&pad_prison->pr_mtx);
    }
    sx_sunlock(&allprison_lock);
    if (pad_prison == NULL)
        return (ENOENT);
    error = sce_hid_pad_set(pad_prison, false, 0);
    if (error != 0) {
        prison_free(pad_prison);
        pad_prison = NULL;
        return (error);
    }
    attached = false;
    buttons = 0;
    sx_init(&pad_lock, "s24 pad test");
    sysctl_ctx_init(&pad_ctx);
    node = SYSCTL_ADD_NODE(&pad_ctx, SYSCTL_STATIC_CHILDREN(_debug), OID_AUTO,
        "s24_pad", CTLFLAG_RD | CTLFLAG_MPSAFE, NULL, "S24 test-only pad");
    if (node == NULL || SYSCTL_ADD_PROC(&pad_ctx, SYSCTL_CHILDREN(node),
        OID_AUTO, "control", CTLTYPE_STRING | CTLFLAG_RW | CTLFLAG_MPSAFE,
        NULL, 0, s24_pad_control, "A", "jid:attached:hex-buttons[:uptime-ms]") == NULL) {
        (void)sysctl_ctx_free(&pad_ctx);
        prison_free(pad_prison);
        pad_prison = NULL;
        sx_destroy(&pad_lock);
        return (ENOMEM);
    }
    return (0);
}

static moduledata_t s24_pad_module = {
    "s24_pad_test", s24_pad_event, NULL
};
DECLARE_MODULE(s24_pad_test, s24_pad_module, SI_SUB_DRIVERS, SI_ORDER_ANY);
MODULE_DEPEND(s24_pad_test, orbis, 1, 1, 1);
MODULE_VERSION(s24_pad_test, 1);
