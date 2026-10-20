/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * Owned EVF/semaphore objects only. No raw FreeBSD-number aliases.
 */
#ifndef S22_EVF_SEMA_IMPL_H
#define S22_EVF_SEMA_IMPL_H
#include "s22_common.h"

enum s22_sync_mode { S22_EVF, S22_EVF_WAIT, S22_EVF_PRIO,
    S22_SEMA, S22_SEMA_WAIT, S22_SEMA_PRIO, S22_SEMA_MAX,
    S22_EVF_DELETE, S22_SEMA_DELETE };
struct s22_waiter {
    void *handle;                 /* Immutable until joined, including delete tests. */
    ps4abi_fn wait;
    int sema, rc, error;
    unsigned done;
    u64 elapsed;
    S22_GUARDED(u64) bits;
    struct { u32 pre, value, post; } timeout;
};
static struct {
    void *handle, *opened;
    int sema;
    int *(*error_ptr)(void);
    s22_thread_fn create;
    struct s22_waiter waiters[2];
} s22_sync;

static void s22_sync_result(const char *name, int rc, int error, u64 elapsed)
{
    ps4abi_record("s22", "%s result 0x%x errno_snapshot %d sce_errno %u us %lu",
        name, (unsigned)rc, error,
        ((unsigned)rc & 0xffff0000U) == 0x80020000U ? (unsigned)rc & 0xffffU : 0, elapsed);
}
static ps4abi_fn s22_sync_call(const char *tag, const char *name)
{
    ps4abi_fn f = s22_call(tag, name);
    s22_operation(name);
    ps4abi_record("s22", "before %s owned_handle %p", name, s22_sync.handle);
    if (!f) s22_fail("public sync export unavailable");
    return f;
}
/* Expected errors are compared exactly; an arbitrary failure is not evidence
 * for an empty poll or a timeout. The logs retain both status channels. */
static int s22_sync_expect(int rc, unsigned expected)
{
    if ((unsigned)rc != expected) s22_fail("unexpected EVF/sema status");
    return !s22_failed;
}
static int s22_sync_one(const char *tag, const char *name, void *handle)
{
    ps4abi_fn f = s22_sync_call(tag, name);
    int rc;
    u64 start;
    if (!f) return -1;
    *s22_sync.error_ptr() = 0; start = s22_clock();
    rc = ((int (*)(void *))f)(handle);
    s22_sync_result(name, rc, *s22_sync.error_ptr(), s22_clock()-start);
    return rc;
}
static void s22_sync_destroy(void)
{
    if (s22_sync.opened) {
        if (s22_sync_one("close", s22_sync.sema ? "sceKernelCloseSema" : "sceKernelCloseEventFlag", s22_sync.opened))
            s22_halt("owned opened handle could not be closed");
        s22_sync.opened = 0;
    }
    if (s22_sync.handle) {
        if (s22_sync_one("delete", s22_sync.sema ? "sceKernelDeleteSema" : "sceKernelDeleteEventFlag", s22_sync.handle))
            s22_halt("owned sync object could not be destroyed");
        s22_sync.handle = 0;
    }
}
static int s22_ev_set(u64 bits, int clear)
{
    const char *name = clear ? "sceKernelClearEventFlag" : "sceKernelSetEventFlag";
    ps4abi_fn f = s22_sync_call(clear ? "ev.clear" : "ev.set", name);
    int rc;
    u64 start;
    if (!f) return 0;
    ps4abi_record("s22", "bits/mask input 0x%lx", bits);
    *s22_sync.error_ptr() = 0; start = s22_clock();
    rc = ((int (*)(void *, u64))f)(s22_sync.handle, bits);
    s22_sync_result(name, rc, *s22_sync.error_ptr(), s22_clock()-start);
    return s22_sync_expect(rc, 0);
}
static int s22_ev_wait(u64 bits, unsigned mode, int poll, unsigned expected)
{
    const char *name = poll ? "sceKernelPollEventFlag" : "sceKernelWaitEventFlag";
    ps4abi_fn f = s22_sync_call(poll ? "ev.poll" : "ev.wait", name);
    S22_GUARDED(u64) out = S22_INIT(~0UL);
    struct { u32 pre, value, post; } timeout = { 0x12345678, 50000, 0x87654321 };
    int rc;
    u64 start;
    if (!f) return 0;
    ps4abi_record("s22", "wait bits 0x%lx mode 0x%x timeout_input %u", bits, mode, timeout.value);
    *s22_sync.error_ptr() = 0; start = s22_clock();
    rc = poll ? ((int (*)(void *, u64, unsigned, u64 *))f)(s22_sync.handle, bits, mode, &out.value) :
        ((int (*)(void *, u64, unsigned, u64 *, u32 *))f)(s22_sync.handle, bits, mode, &out.value, &timeout.value);
    s22_sync_result(name, rc, *s22_sync.error_ptr(), s22_clock()-start);
    ps4abi_record("s22", "event result_bits 0x%lx timeout_remaining %u", out.value, timeout.value);
    return s22_guards(S22_OK(out) && timeout.pre == 0x12345678 && timeout.post == 0x87654321) && s22_sync_expect(rc, expected);
}
static int s22_sem_op(const char *name, const char *tag, int count, int timed, unsigned expected)
{
    ps4abi_fn f = s22_sync_call(tag, name);
    struct { u32 pre, value, post; } timeout = { 0x12345678, 50000, 0x87654321 };
    int rc;
    u64 start;
    if (!f) return 0;
    ps4abi_record("s22", "sema count %d timeout_input %u timed %d", count, timeout.value, timed);
    *s22_sync.error_ptr() = 0; start = s22_clock();
    rc = timed ? ((int (*)(void *, int, u32 *))f)(s22_sync.handle, count, &timeout.value) :
        ((int (*)(void *, int))f)(s22_sync.handle, count);
    s22_sync_result(name, rc, *s22_sync.error_ptr(), s22_clock()-start);
    ps4abi_record("s22", "sema timeout_remaining %u", timeout.value);
    return s22_guards(timeout.pre == 0x12345678 && timeout.post == 0x87654321) && s22_sync_expect(rc, expected);
}
static int s22_sync_cancel(void)
{
    const char *name = s22_sync.sema ? "sceKernelCancelSema" : "sceKernelCancelEventFlag";
    ps4abi_fn f = s22_sync_call("cancel", name);
    struct { u32 pre; int value; u32 post; } out = { 0x12345678, -12345, 0x87654321 };
    int rc;
    if (!f) return 0;
    *s22_sync.error_ptr() = 0;
    rc = s22_sync.sema ? ((int (*)(void *, int, int *))f)(s22_sync.handle, 0, &out.value) :
        ((int (*)(void *, u64, int *))f)(s22_sync.handle, 0, &out.value);
    s22_sync_result(name, rc, *s22_sync.error_ptr(), 0);
    ps4abi_record("s22", "cancel waiters %d (only kernel-reported count establishes queued waiters)", out.value);
    return s22_guards(out.pre == 0x12345678 && out.post == 0x87654321) && s22_sync_expect(rc, 0);
}
static void *s22_sync_waiter(void *arg)
{
    struct s22_waiter *w = arg;
    u64 start;
    ps4abi_record("s22", "before finite waiter handle %p bits %p timeout %p input %u", w->handle,
        (void *)&w->bits.value, (void *)&w->timeout.value, w->timeout.value);
    *s22_sync.error_ptr() = 0; start = s22_clock();
    w->rc = w->sema ? ((int (*)(void *, int, u32 *))w->wait)(w->handle, 1, &w->timeout.value) :
        ((int (*)(void *, u64, unsigned, u64 *, u32 *))w->wait)(w->handle, 8, 2, &w->bits.value, &w->timeout.value);
    w->error = *s22_sync.error_ptr(); w->elapsed = s22_clock()-start;
    __atomic_store_n(&w->done, 1, __ATOMIC_RELEASE);
    return 0;
}
static void s22_sync_waiters(int deleting)
{
    S22_GUARDED(void *) threads[2] = { S22_INIT(0), S22_INIT(0) };
    unsigned i;
    for (i = 0; i < 2; ++i) {
        struct s22_waiter *w = &s22_sync.waiters[i];
        int rc;
        s22_fill(w, 0, sizeof(*w));
        w->handle = s22_sync.handle; w->sema = s22_sync.sema;
        w->bits.pre = w->bits.post = S22_GUARD; w->bits.value = ~0UL;
        w->timeout.pre = 0x12345678; w->timeout.value = 200000; w->timeout.post = 0x87654321;
        w->wait = s22_sync_call("waiter", w->sema ? "sceKernelWaitSema" : "sceKernelWaitEventFlag");
        if (!w->wait) break;
        ps4abi_record("s22", "before waiter %u create; immutable handle %p finite wait 200000us; no kernel-entry claim", i, w->handle);
        rc = s22_sync.create(&threads[i].value, 0, s22_sync_waiter, w, "OpS22Wait");
        if (!S22_OK(threads[i])) s22_halt("waiter thread output canary changed");
        if (!rc && !threads[i].value) s22_halt("successful waiter create returned no handle");
        if (rc) { if (threads[i].value) s22_halt("failed waiter create returned handle"); threads[i].value = 0; s22_fail("waiter creation failed"); break; }
    }
    if (!deleting && !s22_failed) {
        s22_pause(20000); /* Scheduling opportunity only; not proof of entry. */
        s22_sync_cancel();
    }
    if (deleting) ps4abi_record("s22", "delete-waiter attribution DROPPED: join finite waiters before delete; no delete-wakes-waiter claim");
    for (i = 0; i < 2; ++i) if (threads[i].value) {
        struct s22_waiter *w = &s22_sync.waiters[i];
        s22_join(threads[i].value);
        s22_sync_result("waiter", w->rc, w->error, w->elapsed);
        ps4abi_record("s22", "waiter %u bits 0x%lx timeout_remaining %u", i, w->bits.value, w->timeout.value);
        s22_guards(S22_OK(w->bits) && w->timeout.pre == 0x12345678 && w->timeout.post == 0x87654321);
        if ((unsigned)w->rc != 0x8002003cU && (deleting || (unsigned)w->rc != 0x80020055U))
            s22_fail("unexpected finite waiter status"); /* ETIMEDOUT or ECANCELED */
    }
}
static int s22_sync_measure(enum s22_sync_mode mode)
{
    S22_GUARDED(void *) handle = S22_INIT(0), opened = S22_INIT(0);
    ps4abi_fn f;
    int rc, deleting = mode == S22_EVF_DELETE || mode == S22_SEMA_DELETE;
    unsigned attr = mode == S22_EVF_PRIO || mode == S22_SEMA_PRIO ? 2 : 1;
    const char *name;
    ps4abi_record("s22", "subcase.begin E+ mode %u", (unsigned)mode);
    if (s22_failed) return 0;
    if (!s22_firmware()) { s22_fail("E+ prerequisites failed"); return 0; }
    s22_fill(&s22_sync, 0, sizeof(s22_sync));
    s22_sync.sema = mode == S22_SEMA || mode == S22_SEMA_WAIT || mode == S22_SEMA_PRIO || mode == S22_SEMA_MAX || mode == S22_SEMA_DELETE;
    s22_sync.error_ptr = (int *(*)(void))ps4abi_resolve("__error");
    s22_sync.create = (s22_thread_fn)ps4abi_resolve("scePthreadCreate");
    if (!s22_sync.error_ptr || !s22_sync.create) { s22_fail("E+ exports missing"); return 0; }
    name = s22_sync.sema ? "OpS22Sema" : "OpS22Evf";
    if (!s22_sync.sema) attr |= 0x20;
    f = s22_sync_call("create", s22_sync.sema ? "sceKernelCreateSema" : "sceKernelCreateEventFlag");
    if (!f) return 0;
    ps4abi_record("s22", "create name %s attr 0x%x sema initial 2 max 3 / evf initial 0", name, attr);
    *s22_sync.error_ptr() = 0;
    rc = s22_sync.sema ? ((int (*)(void **, const char *, unsigned, int, int, const void *))f)(&handle.value, name, attr, 2, 3, 0) :
        ((int (*)(void **, const char *, unsigned, u64, const void *))f)(&handle.value, name, attr, 0, 0);
    s22_sync_result("create", rc, *s22_sync.error_ptr(), 0);
    if (rc && handle.value) s22_halt("failed sync create returned handle");
    if (!rc) s22_sync.handle = handle.value;
    s22_guards(S22_OK(handle));
    if (!s22_sync_expect(rc, 0) || !s22_sync.handle) goto cleanup;
    f = s22_sync_call("open", s22_sync.sema ? "sceKernelOpenSema" : "sceKernelOpenEventFlag");
    if (!f) goto cleanup;
    *s22_sync.error_ptr() = 0;
    rc = ((int (*)(void **, const char *))f)(&opened.value, name);
    s22_sync_result("open", rc, *s22_sync.error_ptr(), 0);
    if (rc && opened.value) s22_halt("failed sync open returned handle");
    if (!rc && !opened.value) s22_fail("successful open returned no handle");
    if (!rc) s22_sync.opened = opened.value;
    s22_guards(S22_OK(opened));
    if (!s22_sync_expect(rc, 0) || !s22_sync.opened) goto cleanup;
    if (s22_sync_one("close", s22_sync.sema ? "sceKernelCloseSema" : "sceKernelCloseEventFlag", s22_sync.opened)) {
        s22_fail("close failed"); goto cleanup;
    }
    s22_sync.opened = 0;
    if (s22_sync.sema) {
        if (!s22_sem_op("sceKernelPollSema", "sem.poll", 2, 0, 0)) goto cleanup;
        if (mode == S22_SEMA_MAX) {
            ps4abi_record("s22", "controlled-error 1/1 signal 4 into empty semaphore max 3");
            s22_sem_op("sceKernelSignalSema", "sem.post", 4, 0, 0x80020054U); /* EOVERFLOW */
        } else if (mode == S22_SEMA_WAIT || deleting) s22_sync_waiters(deleting);
        else {
            if (!s22_sem_op("sceKernelPollSema", "sem.poll", 1, 0, 0x80020010U) || /* EBUSY */
                !s22_sem_op("sceKernelWaitSema", "sem.wait", 1, 1, 0x8002003cU) ||
                !s22_sem_op("sceKernelSignalSema", "sem.post", 3, 0, 0) ||
                !s22_sem_op("sceKernelWaitSema", "sem.wait", 2, 1, 0) ||
                !s22_sem_op("sceKernelPollSema", "sem.poll", 1, 0, 0)) goto cleanup;
            s22_sync_cancel();
        }
    } else if (mode == S22_EVF_WAIT || deleting) s22_sync_waiters(deleting);
    else {
        if (!s22_ev_wait(1, 1, 1, 0x80020010U) || !s22_ev_set(0xd, 0) ||
            !s22_ev_wait(5, 1, 1, 0) || !s22_ev_wait(6, 2, 1, 0) ||
            !s22_ev_set(5, 1) || !s22_ev_wait(~0UL, 2, 1, 0) ||
            !s22_ev_set(0xd, 0) || !s22_ev_wait(5, 0x21, 0, 0) ||
            !s22_ev_wait(~0UL, 2, 1, 0) || !s22_ev_set(0xd, 0) ||
            !s22_ev_wait(1, 0x12, 0, 0) || !s22_ev_wait(~0UL, 2, 1, 0x80020010U) ||
            !s22_ev_wait(0x80, 1, 0, 0x8002003cU)) goto cleanup;
        s22_sync_cancel();
    }
cleanup:
    if (!rc && !handle.value) s22_fail("create returned no handle");
    s22_sync_destroy();
    ps4abi_record("s22", "subcase.end E+ mode %u complete %d; all waiters joined and handles destroyed", (unsigned)mode, !s22_failed);
    return !s22_failed;
}
static void s22_sync_body(void *arg)
{ (void)s22_sync_measure((enum s22_sync_mode)(u64)arg); }
static int s22_sync_run(enum s22_sync_mode mode)
{
    const char *names[] = { "s22_evf_sema", "s22_evf_wait", "s22_evf_prio",
        "s22_sema", "s22_sema_wait", "s22_sema_prio", "s22_sema_max",
        "s22_evf_delete", "s22_sema_delete" };
    return s22_watchdog(names[mode], s22_sync_body, (void *)(u64)mode);
}
#endif
