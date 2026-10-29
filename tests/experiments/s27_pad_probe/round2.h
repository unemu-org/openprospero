/* SPDX-License-Identifier: BSD-2-Clause
 * Only original userspace ABI metadata is encoded here. See README provenance.
 * This file is included by the title and its offline doubles, never standalone.
 */
#include <stdatomic.h>
#include <sys/mman.h>
static ps4abi_fn mb_init, mb_enum, mb_info, mb_convert2, mb_convert,
    mb_create, mb_destroy, mb_recv, pad_device;
static int mbus = -1, raw_handle = -1, subscription = -1, mb_ready;
static uint32_t logical_key;
static int logical_valid;
static unsigned long trial;
static _Atomic unsigned callback_count;
/* The library copies these callbacks. The second callback observes enqueue
 * order; it never calls back into Mbus or touches the evidence logger. */
static void queue_ready(int event, void *arg)
{
    (void)event; (void)arg;
    atomic_fetch_add_explicit(&callback_count, 1, memory_order_relaxed);
}
struct callbacks { void (*direct)(int, void *, const void *); void (*ready)(int, void *); };
_Static_assert(sizeof(struct callbacks) == 16, "Mbus callback ABI requires two pointers");
_Static_assert(ATOMIC_INT_LOCK_FREE == 2, "Callback counter must be lock-free");
enum { REPORT_BYTES = 64 * 168, PAGE_CAP = 16384 };
struct report_arena { unsigned char pre[PAGE_CAP], data[PAGE_CAP], post[PAGE_CAP]; };
static struct report_arena *reports;
static unsigned long active_trial;
static void put32(void *p, size_t at, uint32_t v) { memcpy((char *)p + at, &v, 4); }
static void put64(void *p, size_t at, uint64_t v) { memcpy((char *)p + at, &v, 8); }
static uint32_t get32(const void *p, size_t at) { uint32_t v; memcpy(&v, (const char *)p + at, 4); return v; }
static uint64_t get64(const void *p, size_t at) { uint64_t v; memcpy(&v, (const char *)p + at, 8); return v; }
static int key_valid(uint64_t key)
{
    /* No zero, all-ones, fill residue or out-of-range local words. Raw info
     * uses the signed low word as the original SysCore caller does. */
    return key && key != UINT64_MAX && (uint32_t)key != UINT32_MAX && (uint32_t)key != 0xa5a5a5a5 && (uint32_t)key != 0x5a5a5a5a;
}
/* Every blob is chunked below the shared logger's 1024-byte cap. A trial is
 * one invocation, not a claim that adjacent fills repeat the same event. */
static void capture(const char *op, const char *role, const char *when, unsigned long t,
    long rc, int e, const void *data, size_t n, size_t capacity, unsigned fill, int ok)
{
    const unsigned char *b = data;
    for (size_t off = 0; off < n; off += 192) {
        size_t size = n - off < 192 ? n - off : 192;
        char hex[385]; unsigned changed = 0, first = (unsigned)size, end = 0;
        static const char digits[] = "0123456789abcdef";
        for (size_t i = 0; i < size; ++i) {
            unsigned v = b[off+i]; hex[i*2] = digits[v >> 4]; hex[i*2+1] = digits[v & 15];
            if (v != fill) { changed++; if (first == size) first = (unsigned)i; end = (unsigned)i+1; }
        }
        hex[size*2] = 0;
        ps4abi_record("s27", "t_us %lu start_us %lu phase %s stage %s seq %lu op capture rc %ld errno %d cf na generation %u trial %lu target %s role %s when %s address %lu capacity %u offset %u total %u fill %u size %u changed %u first %u end %u guard %u data %s",
            now_us(), t, phase, stage, ++sequence, rc, e, generation, active_trial, op, role, when,
            (unsigned long)data, (unsigned)capacity, (unsigned)off, (unsigned)n, fill, (unsigned)size,
            changed, first, end, ok, hex);
    }
}
static unsigned long begin_trial(const char *op)
{
    active_trial = ++trial;
    return enter(op);
}
static void blob(const char *op, const char *role, const char *when, unsigned long t,
    long rc, int e, const struct guarded *g, size_t n, unsigned fill)
{
    capture(op, role, when, t, rc, e, g->data, n, S27_CAP, fill, guard_ok(g, n, fill));
}
static void checked(const struct guarded *g, size_t n, unsigned fill)
{
    if (!guard_ok(g, n, fill)) stop("guard_corruption");
}
static void report_fill(unsigned fill)
{
    memset(reports->pre, 0xd3, PAGE_CAP); memset(reports->data, (int)fill, PAGE_CAP);
    memset(reports->post, 0x7b, PAGE_CAP);
}
static int report_ok(unsigned fill)
{
    for (size_t i = 0; i < PAGE_CAP; ++i)
        if (reports->pre[i] != 0xd3 || reports->post[i] != 0x7b ||
            (i >= REPORT_BYTES && reports->data[i] != fill)) return 0;
    return 1;
}
static void raw_unregister(void)
{
    if (raw_handle < 0 || failed) return;
    struct guarded q; guard_fill(&q, 0); put32(q.data, 0, 3); put32(q.data, 4, (uint32_t)raw_handle);
    unsigned long t = begin_trial("hid_unregister");
    blob("hid_unregister", "outer", "before", t, 0, 0, &q, 8, 0);
    struct raw r = timed_raw3(54, hid, 0x80084803, (long)q.data);
    raw_result("hid_unregister", t, r);
    blob("hid_unregister", "outer", "after", t, r.rc, r.cf ? (int)r.rc : 0, &q, 8, 0);
    raw_handle = -1; checked(&q, 8, 0);
    if (r.cf || r.rc < 0) stop("raw_unregister_failed");
}
static void raw_register(void)
{
    if (raw_handle >= 0 || failed) return;
    if (hid < 0) { mark("skip", "hid_fd_unavailable"); return; }
    struct guarded q; guard_fill(&q, 0); put32(q.data, 0, 3); put32(q.data, 4, UINT32_MAX);
    unsigned long t = begin_trial("hid_register");
    blob("hid_register", "outer", "before", t, 0, 0, &q, 12, 0);
    struct raw r = timed_raw3(54, hid, 0x800c4802, (long)q.data);
    raw_result("hid_register", t, r);
    blob("hid_register", "outer", "after", t, r.rc, r.cf ? (int)r.rc : 0, &q, 12, 0);
    checked(&q, 12, 0);
    if (!failed && !r.cf && r.rc >= 0) {
        if (r.rc > INT32_MAX) stop("raw_handle_out_of_range");
        else raw_handle = (int)r.rc;
    }
}
static void raw_samples(void)
{
    if (failed) return;
    if (hid < 0) { mark("skip", "hid_fd_unavailable"); return; }
    if (raw_handle < 0 || !reports) { mark("skip", "raw_handle_unavailable"); return; }
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165;
        struct guarded q, a, b; guard_fill(&q, 0); guard_fill(&a, fill); guard_fill(&b, fill); report_fill(fill);
        put32(q.data, 0, (uint32_t)raw_handle); put64(q.data, 8, (uintptr_t)reports->data);
        put32(q.data, 16, 1); put64(q.data, 24, (uintptr_t)a.data); put64(q.data, 32, (uintptr_t)b.data);
        unsigned long t = begin_trial("hid_samples");
        blob("hid_samples", "outer", "before", t, 0, 0, &q, 48, 0);
        blob("hid_samples", "scalar_a", "before", t, 0, 0, &a, 4, fill);
        blob("hid_samples", "scalar_b", "before", t, 0, 0, &b, 4, fill);
        capture("hid_samples", "samples", "before", t, 0, 0, reports->data, REPORT_BYTES, PAGE_CAP, fill, 1);
        struct raw r = timed_raw3(54, hid, 0x8030482e, (long)q.data); int e = r.cf ? (int)r.rc : 0;
        raw_result("hid_samples", t, r);
        blob("hid_samples", "outer", "after", t, r.rc, e, &q, 48, 0);
        blob("hid_samples", "scalar_a", "after", t, r.rc, e, &a, 4, fill);
        blob("hid_samples", "scalar_b", "after", t, r.rc, e, &b, 4, fill);
        capture("hid_samples", "samples", "after", t, r.rc, e, reports->data, REPORT_BYTES, PAGE_CAP, fill, report_ok(fill));
        checked(&q, 48, 0); checked(&a, 4, fill); checked(&b, 4, fill);
        if (!report_ok(fill)) stop("guard_corruption");
        /* No unsourced byte in a raw sample is promoted into a device key. */
    }
}
static void hid_query(const char *op, long command, size_t n, unsigned kind)
{
    if (failed) return;
    if (hid < 0) { mark("skip", "hid_fd_unavailable"); return; }
    if (kind == 0 && !logical_valid) { mark("skip", "same_controller_key_unavailable"); return; }
    if (kind == 1 && pad < 0) { mark("skip", "pad_handle_unavailable"); return; }
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165;
        struct guarded q, g; guard_fill(&q, 0); guard_fill(&g, fill);
        if (kind == 2) { put64(q.data, 0, (uintptr_t)g.data); put32(q.data, 8, 3); }
        else { put32(q.data, 0, kind == 1 ? (uint32_t)pad : logical_key); put64(q.data, 8, (uintptr_t)g.data); }
        unsigned long t = begin_trial(op);
        blob(op, "outer", "before", t, 0, 0, &q, 16, 0); blob(op, "nested", "before", t, 0, 0, &g, n, fill);
        struct raw r = timed_raw3(54, hid, command, (long)q.data); int e = r.cf ? (int)r.rc : 0;
        raw_result(op, t, r);
        blob(op, "outer", "after", t, r.rc, e, &q, 16, 0); blob(op, "nested", "after", t, r.rc, e, &g, n, fill);
        checked(&q, 16, 0); checked(&g, n, fill);
    }
}
static void mbus_receive(void)
{
    if (failed || subscription < 0) return;
    /* One nonblocking receive per trial, bounded to 32 queued notifications per
     * tick. Adjacent fills consume different notifications, not extent replays. */
    for (unsigned i = 0; i < 32 && !failed; ++i) {
        unsigned fill = i & 1 ? 90 : 165;
        struct guarded g; guard_fill(&g, fill);
        unsigned long t = begin_trial("sceMbusEventReceive");
        unsigned cb_before = atomic_load_explicit(&callback_count, memory_order_relaxed);
        blob("sceMbusEventReceive", "notification", "before", t, 0, 0, &g, 48, fill);
        errno = 0; int rc = ((int (*)(int, void *, int, int))mb_recv)(subscription, g.data, 1, 0), e = errno;
        result("sceMbusEventReceive", t, rc, e);
        blob("sceMbusEventReceive", "notification", "after", t, rc, e, &g, 48, fill); checked(&g, 48, fill);
        ps4abi_record("s27", "t_us %lu phase %s stage %s event callback_order detail queue_ready trial %lu before %u after %u",
            now_us(), phase, stage, active_trial, cb_before, atomic_load_explicit(&callback_count, memory_order_relaxed));
        if (rc > 1) stop("mbus_receive_count_exceeded");
        if (rc <= 0) return;
    }
    if (!failed) mark("skip", "mbus_receive_tick_cap");
}
static void device_key(void)
{
    logical_valid = 0;
    if (failed) return;
    if (pad < 0) { mark("skip", "pad_handle_unavailable"); return; }
    /* ReadState establishes the library's current slot key before its getter. */
    read_state();
    if (failed) return;
    if (!pad_device) { mark("skip", "pad_device_export_absent"); return; }
    uint32_t key = 0; int valid = 1;
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165; struct guarded g; guard_fill(&g, fill);
        unsigned long t = begin_trial("scePadGetDeviceId");
        blob("scePadGetDeviceId", "key", "before", t, 0, 0, &g, 4, fill);
        errno = 0; int rc = ((int (*)(int, void *))pad_device)(pad, g.data), e = errno;
        result("scePadGetDeviceId", t, rc, e);
        blob("scePadGetDeviceId", "key", "after", t, rc, e, &g, 4, fill); checked(&g, 4, fill);
        uint32_t observed = get32(g.data, 0);
        if (rc < 0 || !key_valid(observed) || (f && key != observed)) valid = 0;
        key = observed;
    }
    if (!failed && valid) { logical_key = key; logical_valid = 1; }
    else if (!failed) mark("skip", "same_controller_key_unavailable");
}
static int convert_id(uint64_t id, unsigned bus, uint64_t *out)
{
    int valid = 1; uint64_t key = 0;
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165; struct guarded g; guard_fill(&g, fill);
        unsigned long t = begin_trial("sceMbusConvertToLocalDeviceId2");
        ps4abi_record("s27", "t_us %lu phase %s stage %s event conversion detail public_to_local trial %lu public_id %lu bus %u", now_us(), phase, stage, active_trial, (unsigned long)id, bus);
        blob("sceMbusConvertToLocalDeviceId2", "key64", "before", t, 0, 0, &g, 8, fill);
        errno = 0; int rc = ((int (*)(uint64_t, unsigned, void *))mb_convert2)(id, bus, g.data), e = errno;
        result("sceMbusConvertToLocalDeviceId2", t, rc, e);
        blob("sceMbusConvertToLocalDeviceId2", "key64", "after", t, rc, e, &g, 8, fill); checked(&g, 8, fill);
        uint64_t observed = get64(g.data, 0);
        if (rc < 0 || !key_valid(observed) || (f && key != observed)) valid = 0;
        key = observed;
    }
    *out = key; return valid && !failed;
}
static void mbus_raw_info(uint64_t id, unsigned bus, uint64_t key)
{
    if (failed) return;
    if (mbus < 0) { mark("skip", "mbus_fd_unavailable"); return; }
    /* Independently converted key per bus. Sign extend the converted low word
     * only when representable; never substitute a default key on failure. */
    if (!key_valid(key)) { mark("skip", "mbus_conversion_invalid"); return; }
    struct guarded q; guard_fill(&q, 0);
    put64(q.data, 0, key >> 32 == 0 ? (uint64_t)(int64_t)(int32_t)key : key); put32(q.data, 12, bus);
    unsigned long t = begin_trial("mbus_info");
    ps4abi_record("s27", "t_us %lu phase %s stage %s event relation detail same_controller trial %lu public_id %lu local_key %lu logical_key %u pad_handle %d raw_handle %d hid_fd %d mbus_fd %d bus %u", now_us(), phase, stage, active_trial, (unsigned long)id, (unsigned long)key, logical_key, pad, raw_handle, hid, mbus, bus);
    blob("mbus_info", "outer", "before", t, 0, 0, &q, 40, 0);
    struct raw r = timed_raw3(54, mbus, 0xc0288c01, (long)q.data);
    raw_result("mbus_info", t, r);
    blob("mbus_info", "outer", "after", t, r.rc, r.cf ? (int)r.rc : 0, &q, 40, 0); checked(&q, 40, 0);
}
static void mbus_snapshot(void)
{
    if (failed) return;
    if (!mb_ready || !mb_enum) { mark("skip", "mbus_snapshot_exports_or_init_unavailable"); return; }
    /* Original condition initializer M+0x4170: wildcard first four words,
     * zero body, user=-1 at +200. Enumerate at most 16 public records. */
    struct guarded condition, count, aux;
    guard_fill(&condition, 0); memset(condition.data, 0xff, 16); put32(condition.data, 200, UINT32_MAX);
    static _Alignas(16) unsigned char listing[4096 + 64];
    uint64_t selected = 0; int ambiguous = 0;
    for (unsigned f = 0; f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165;
        memset(listing, 0xd3, 32); memset(listing + 32, (int)fill, 4096); memset(listing + 4128, 0x7b, 32);
        guard_fill(&count, fill); guard_fill(&aux, fill);
        unsigned long t = begin_trial("sceMbusGetDeviceInfoByCondition_");
        blob("sceMbusGetDeviceInfoByCondition_", "condition", "before", t, 0, 0, &condition, 256, 0);
        capture("sceMbusGetDeviceInfoByCondition_", "listing", "before", t, 0, 0, listing+32, 4096, 4096, fill, 1);
        blob("sceMbusGetDeviceInfoByCondition_", "count", "before", t, 0, 0, &count, 4, fill);
        blob("sceMbusGetDeviceInfoByCondition_", "aux", "before", t, 0, 0, &aux, 4, fill);
        errno = 0;
        int rc = ((int (*)(const void *, int, void *, int, void *, void *, int))mb_enum)(condition.data, 0, listing+32, 16, count.data, aux.data, 256), e = errno;
        result("sceMbusGetDeviceInfoByCondition_", t, rc, e);
        int ok = 1; for (unsigned i = 0; i < 32; ++i) if (listing[i] != 0xd3 || listing[4128+i] != 0x7b) ok = 0;
        blob("sceMbusGetDeviceInfoByCondition_", "condition", "after", t, rc, e, &condition, 256, 0);
        capture("sceMbusGetDeviceInfoByCondition_", "listing", "after", t, rc, e, listing+32, 4096, 4096, fill, ok);
        blob("sceMbusGetDeviceInfoByCondition_", "count", "after", t, rc, e, &count, 4, fill);
        blob("sceMbusGetDeviceInfoByCondition_", "aux", "after", t, rc, e, &aux, 4, fill);
        checked(&condition, 256, 0); checked(&count, 4, fill); checked(&aux, 4, fill);
        if (!ok) stop("guard_corruption");
        if (failed || rc < 0) { ambiguous = 1; continue; }
        uint32_t n = (uint32_t)rc;
        if (n > 16) { stop("mbus_enumeration_count_exceeded"); break; }
        if (n == 16) mark("skip", "mbus_enumeration_cap");
        uint64_t this_selected = 0;
        for (unsigned i = 0; i < n && !failed; ++i) {
            uint64_t id = get64(listing+32+i*256, 0), local = 0;
            if (!id || id == UINT64_MAX) continue;
            if (mb_convert2 && convert_id(id, 0, &local) && logical_valid && (uint32_t)local == logical_key) {
                if (this_selected && this_selected != id) ambiguous = 1;
                this_selected = id;
            }
        }
        if (f && selected != this_selected) ambiguous = 1;
        selected = this_selected;
    }
    if (failed) return;
    if (!selected || ambiguous) { mark("skip", "mbus_same_controller_unresolved"); return; }
    if (!mb_info) mark("skip", "mbus_info_export_absent");
    for (unsigned f = 0; mb_info && f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165; struct guarded g; guard_fill(&g, fill);
        unsigned long t = begin_trial("sceMbusGetDeviceInfo_");
        blob("sceMbusGetDeviceInfo_", "info", "before", t, 0, 0, &g, 256, fill);
        errno = 0; int rc = ((int (*)(uint64_t, void *, int))mb_info)(selected, g.data, 256), e = errno;
        result("sceMbusGetDeviceInfo_", t, rc, e);
        blob("sceMbusGetDeviceInfo_", "info", "after", t, rc, e, &g, 256, fill); checked(&g, 256, fill);
    }
    for (unsigned bus = 0; bus <= 1 && !failed; ++bus) {
        uint64_t local = 0;
        if (convert_id(selected, bus, &local)) mbus_raw_info(selected, bus, local);
        else if (!failed) mark("skip", "mbus_conversion_invalid");
    }
    if (!mb_convert) mark("skip", "mbus_legacy_conversion_export_absent");
    for (unsigned f = 0; mb_convert && f < 2 && !failed; ++f) {
        unsigned fill = f ? 90 : 165; struct guarded key, bus; guard_fill(&key, fill); guard_fill(&bus, fill);
        unsigned long t = begin_trial("sceMbusConvertToLocalDeviceId");
        blob("sceMbusConvertToLocalDeviceId", "key32", "before", t, 0, 0, &key, 4, fill);
        blob("sceMbusConvertToLocalDeviceId", "bus", "before", t, 0, 0, &bus, 4, fill);
        errno = 0; int rc = ((int (*)(uint64_t, void *, void *))mb_convert)(selected, key.data, bus.data), e = errno;
        result("sceMbusConvertToLocalDeviceId", t, rc, e);
        blob("sceMbusConvertToLocalDeviceId", "key32", "after", t, rc, e, &key, 4, fill);
        blob("sceMbusConvertToLocalDeviceId", "bus", "after", t, rc, e, &bus, 4, fill);
        checked(&key, 4, fill); checked(&bus, 4, fill);
    }
}
static void round2_snapshot(void)
{
    device_key();
    if (!failed) mbus_snapshot();
    if (!failed) raw_samples();
    hid_query("hid_info", 0x80104801, 512, 0);
    hid_query("hid_calibration", 0x80104823, 512, 0);
    hid_query("hid_controller_info", 0x8010480e, 64, 1);
    hid_query("hid_idle", 0x8010480f, 8, 2);
    mbus_receive();
}
static ps4abi_fn lookup(const char *name)
{
    ps4abi_fn f = ps4abi_resolve(name);
    ps4abi_record("s27", "t_us %lu phase %s stage %s event availability name %s present %u", now_us(), phase, stage, name, f != 0);
    return f;
}
static void round2_setup(void)
{
    mb_init = lookup("sceMbusInit"); mb_enum = lookup("sceMbusGetDeviceInfoByCondition_");
    mb_info = lookup("sceMbusGetDeviceInfo_"); mb_convert2 = lookup("sceMbusConvertToLocalDeviceId2");
    mb_convert = lookup("sceMbusConvertToLocalDeviceId"); mb_create = lookup("sceMbusEventCreate_");
    mb_destroy = lookup("sceMbusEventDestroy"); mb_recv = lookup("sceMbusEventReceive");
    pad_device = lookup("scePadGetDeviceId");
    unsigned long t = enter("mbus_open"); struct raw r = timed_raw3(5, (long)"/dev/mbus", O_RDWR, 0);
    raw_result("mbus_open", t, r); if (!r.cf && r.rc >= 0) mbus = (int)r.rc;
    if (mb_init) {
        t = enter("sceMbusInit"); errno = 0; int rc = ((int (*)(void))mb_init)(), e = errno;
        result("sceMbusInit", t, rc, e); mb_ready = rc == 0;
    } else mark("skip", "mbus_init_export_absent");
    if (mb_ready && mb_create && mb_destroy && mb_recv) {
        /* Queue allocated by libSceMbus for OUR returned slot only. Event mask
         * 0x5fffff is the original ShellUI observer mask, not a driver selector.
         * No direct callback: preserve full 48-byte envelopes in the queue. */
        struct callbacks cb = { 0, queue_ready };
        t = enter("sceMbusEventCreate_"); errno = 0;
        int rc = ((int (*)(unsigned, void *, int, const void *, void *))mb_create)(0x5fffff, 0, 32, &cb, 0), e = errno;
        result("sceMbusEventCreate_", t, rc, e);
        if (rc >= 0 && rc <= 7) subscription = rc;
        else if (rc >= 0) stop("mbus_subscription_out_of_range");
    } else mark("skip", "mbus_subscription_exports_or_init_unavailable");
    reports = mmap(0, sizeof *reports, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (reports == MAP_FAILED) { reports = 0; stop("report_allocation_failed"); return; }
    raw_register(); mbus_receive();
}
static void round2_cleanup(void)
{
    /* Error paths still close owned library resources unless a guard failed.
     * raw_unregister refuses retries: a failed close is an incomplete run. */
    int was_failed = failed;
    failed = 0; raw_unregister(); failed |= was_failed;
    if (subscription >= 0 && !unsafe) {
        unsigned long t = enter("sceMbusEventDestroy"); errno = 0;
        int rc = ((int (*)(int))mb_destroy)(subscription), e = errno;
        result("sceMbusEventDestroy", t, rc, e); subscription = -1;
        if (rc < 0) stop("mbus_destroy_failed");
    }
    /* Init is idempotent and shared by Pad within THIS process. Term is a
     * no-op in M+0x3570; do not tear down or claim ownership of Pad's client. */
    if (mbus >= 0 && !unsafe) {
        unsigned long t = enter("mbus_close"); struct raw r = timed_raw3(6, mbus, 0, 0);
        raw_result("mbus_close", t, r); mbus = -1; if (r.cf) stop("mbus_close_failed");
    }
    if (reports && !unsafe) { munmap(reports, sizeof *reports); reports = 0; }
}
