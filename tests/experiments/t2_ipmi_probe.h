/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * C1/C2 own-endpoint transport helpers. All mutable storage belongs to the
 * invocation's stack. No import hooks, synthetic vtables or callback execution.
 */
#ifndef T2_IPMI_PROBE_H
#define T2_IPMI_PROBE_H
#include "dynlib_common.h"

typedef ps4abi_u64 ip_q;
typedef ps4abi_u32 ip_w;
#define IP_COOKIE 0xdeadbadecafebeafUL
#define IP_GUARD 0x725149504d493231UL
#define IP_RECEIVE_LIMIT 4 /* One connect, one disconnect, own wake, one spare. */
#define IP_LOAD(p) __atomic_load_n(&(p), __ATOMIC_ACQUIRE)
#define IP_STORE(p, v) __atomic_store_n(&(p), (v), __ATOMIC_RELEASE)

struct ip_word { ip_w pre; int value; ip_w post; };
struct ip_quad { ip_q pre, value, post; };
struct ip_window { ip_q pre[2]; unsigned char data[1024]; ip_q post[2]; };
struct ip_control { ip_q pre[2]; unsigned char data[256]; ip_q post[2]; };
struct ip_identity { ip_q pre; unsigned char data[256]; ip_q post; };
struct ip_time { long sec, nsec; };
struct ip_status { long rax; int carry, result; };
struct ip_snapshot {
    ip_q time;
    unsigned char control[256], payload[1024];
};
struct ip_runtime {
    const char *tag;
    ip_q (*clock)(void);
    int (*pause)(unsigned);
    int (*create)(void **, const void *, void *(*)(void *), void *, const char *);
    int (*timedjoin)(void *, void **, const struct ip_time *);
    int (*wall)(int, struct ip_time *);
    void (*exit_process)(int);
    int *(*error)(void);
    void (*ctor)(void *);
    void (*dtor)(void *);
    int (*connect_default)(void *, const void *, ip_q, int *);
    ip_q deadline, main_deadline, client_deadline, server_deadline;
    unsigned stop_watch, fatal, seq, incomplete;
};
struct ip_case {
    struct ip_runtime *rt;
    unsigned id, state, mode, verbose;
    ip_w parameter, flag;
    int server, client, session, peer_client;
    unsigned stop, release_receive, server_ready, server_done, client_done;
    unsigned received, replied, accepted, connected, bad, client_entered, constructed;
    unsigned snapshots;
    ip_w connect_budget;
    struct ip_word handshake, timeout;
    struct ip_status connect_status;
    int public_rc, public_errno;
    ip_q begin, client_start, client_end, receive_time, reply_time;
    char name[24];
    struct ip_identity server_object, client_object, session_object, handler;
    struct ip_window payload;
    struct ip_control control;
    struct ip_snapshot records[IP_RECEIVE_LIMIT];
};
_Static_assert(sizeof(ip_w) == 4 && sizeof(ip_q) == 8, "622 scalar widths");
_Static_assert(__builtin_offsetof(struct ip_word, value) == 4, "guarded i32");

static void ip_fill(void *p, unsigned char value, ip_q n)
{
    unsigned char *b = p;
    while (n--) *b++ = value;
}
static void ip_copy(void *p, const void *s, ip_q n)
{
    unsigned char *b = p;
    const unsigned char *a = s;
    while (n--) *b++ = *a++;
}
static ip_q ip_qat(const void *p, unsigned off)
{
    ip_q v;
    ip_copy(&v, (const unsigned char *)p + off, 8);
    return v;
}
static ip_w ip_wat(const void *p, unsigned off)
{
    ip_w v;
    ip_copy(&v, (const unsigned char *)p + off, 4);
    return v;
}
static void ip_putq(void *p, unsigned off, ip_q v)
{ ip_copy((unsigned char *)p + off, &v, 8); }
static void ip_putw(void *p, unsigned off, ip_w v)
{ ip_copy((unsigned char *)p + off, &v, 4); }
static struct ip_word ip_word(int v)
{
    struct ip_word g = { 0x12345678, v, 0x87654321 };
    return g;
}
static int ip_word_ok(const struct ip_word *g)
{ return g->pre == 0x12345678 && g->post == 0x87654321; }

/* A watchdog does no I/O. An unresponsive kernel call/join or a broken guard
 * requests host exit. Retail C1 did not establish that this exit completes
 * with a pending NULL connect; no code relies on that as bounded cancellation.
 * The experiment never signals, exits or opens any other process/service.
 */
static void ip_fatal(struct ip_runtime *r)
{
    IP_STORE(r->fatal, 1);
    r->exit_process(1);
    __builtin_trap();
}
static void *ip_watch(void *arg)
{
    struct ip_runtime *r = arg;
    while (!IP_LOAD(r->stop_watch)) {
        ip_q now = r->clock();
        ip_q a = IP_LOAD(r->main_deadline), b = IP_LOAD(r->client_deadline);
        ip_q c = IP_LOAD(r->server_deadline);
        if (now >= r->deadline || IP_LOAD(r->fatal) ||
            (a && now >= a) || (b && now >= b) || (c && now >= c))
            ip_fatal(r);
        r->pause(1000);
    }
    return 0;
}
static void ip_guard(struct ip_runtime *r, int ok)
{
    if (!ok) {
        /* Arm before logging: even a stalled logger cannot retain bad storage. */
        IP_STORE(r->fatal, 1);
        ps4abi_record(r->tag, "FATAL changed canary; process teardown owns remaining objects");
        ip_fatal(r);
    }
}
static void ip_hex(struct ip_case *c, const char *name, const void *p, unsigned n)
{
    const unsigned char *b = p;
    const char hex[] = "0123456789abcdef";
    for (unsigned off = 0; off < n; off += 32) {
        char line[65];
        unsigned len = n - off < 32 ? n - off : 32;
        for (unsigned j = 0; j < len; ++j) {
            line[j * 2] = hex[b[off + j] >> 4];
            line[j * 2 + 1] = hex[b[off + j] & 15];
        }
        line[len * 2] = 0;
        ps4abi_record(c->rt->tag, "case %u %s off 0x%x %s", c->id, name, off, line);
    }
}
static long ip_raw(ip_w op, int kid, int *result, void *args, ip_q size, int *carry)
{
    long nr = 622;
    register long r10 __asm__("r10") = (long)args;
    register ip_q r8 __asm__("r8") = size;
    register ip_q r9 __asm__("r9") = IP_COOKIE;
    unsigned char cf;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr), "=r"(cf), "+r"(r10), "+r"(r8), "+r"(r9)
        : "D"((ip_q)op), "S"((long)kid), "d"(result)
        : "rcx", "r11", "memory", "cc");
    *carry = cf != 0;
    return nr;
}
/* role 0 controller, 1 client, 2 receiver. Deadlines also cover logging. */
static struct ip_status ip_call(struct ip_case *c, unsigned role, ip_w op,
                                int kid, void *args, ip_q size)
{
    struct ip_runtime *r = c->rt;
    ip_q *deadline = role == 1 ? &r->client_deadline :
                     role == 2 ? &r->server_deadline : &r->main_deadline;
    struct ip_word out = ip_word(-1);
    struct ip_status s;
    unsigned seq = __atomic_add_fetch(&r->seq, 1, __ATOMIC_RELAXED);
    IP_STORE(*deadline, r->clock() + 2000000);
    ps4abi_record(r->tag, "case %u raw.begin seq %u role %u op 0x%x kid %d args %p size %lu result_ptr %p cookie 0x%lx t %lu",
        c->id, seq, role, op, kid, args, size, (void *)&out.value, IP_COOKIE, r->clock() - c->begin);
    ip_q start = r->clock();
    s.rax = ip_raw(op, kid, &out.value, args, size, &s.carry);
    s.result = out.value;
    ps4abi_record(r->tag,
        "case %u raw.end seq %u op 0x%x rax %ld carry %d errno %ld result32 0x%x us %lu guards %d",
        c->id, seq, op, s.rax, s.carry, s.carry ? s.rax : 0,
        (unsigned)s.result, r->clock() - start, ip_word_ok(&out));
    ip_guard(r, ip_word_ok(&out));
    IP_STORE(*deadline, 0);
    return s;
}
static int ip_success(struct ip_status s)
{ return !s.carry && s.rax == 0 && s.result >= 0; }

static void *ip_start(struct ip_runtime *r, void *(*body)(void *), void *arg,
                      const char *name)
{
    struct { ip_q pre; void *value; ip_q post; } out = { IP_GUARD, 0, IP_GUARD };
    IP_STORE(r->main_deadline, r->clock() + 2000000);
    int rc = r->create(&out.value, 0, body, arg, name);
    ps4abi_record(r->tag, "thread.create name %s rc 0x%x handle %p", name, (unsigned)rc, out.value);
    ip_guard(r, out.pre == IP_GUARD && out.post == IP_GUARD);
    if ((rc && out.value) || (!rc && !out.value)) ip_fatal(r);
    IP_STORE(r->main_deadline, 0);
    return rc ? 0 : out.value;
}
static void ip_join(struct ip_runtime *r, void *thread)
{
    if (!thread) return;
    struct { ip_q pre; struct ip_time value; ip_q post; } until = {
        IP_GUARD, { 0, 0 }, IP_GUARD
    };
    IP_STORE(r->main_deadline, r->clock() + 1500000);
    if (r->wall(0, &until.value)) ip_fatal(r);
    ip_guard(r, until.pre == IP_GUARD && until.post == IP_GUARD);
    ++until.value.sec;
    int rc = r->timedjoin(thread, 0, &until.value);
    ps4abi_record(r->tag, "thread.join handle %p rc 0x%x", thread, (unsigned)rc);
    if (rc) ip_fatal(r);
    IP_STORE(r->main_deadline, 0);
}
static int ip_runtime(struct ip_runtime *r, const char *tag, unsigned budget)
{
    ip_fill(r, 0, sizeof(*r));
    r->tag = tag;
    r->exit_process = (void (*)(int))ps4abi_resolve("_exit");
    r->clock = (ip_q (*)(void))ps4abi_resolve("sceKernelGetProcessTime");
    r->pause = (int (*)(unsigned))ps4abi_resolve("sceKernelUsleep");
    r->create = (int (*)(void **, const void *, void *(*)(void *), void *, const char *))
        ps4abi_resolve("scePthreadCreate");
    r->timedjoin = (int (*)(void *, void **, const struct ip_time *))
        ps4abi_resolve("pthread_timedjoin_np");
    r->wall = (int (*)(int, struct ip_time *))ps4abi_resolve("clock_gettime");
    r->error = (int *(*)(void))ps4abi_resolve("__error");
    if (!r->exit_process || !r->clock || !r->pause || !r->create ||
        !r->timedjoin || !r->wall || !r->error) {
        ps4abi_record(tag, "INCOMPLETE bounded runtime unavailable; no IPMI objects created");
        return 0;
    }
    int (*version)(void *) = (int (*)(void *))ps4abi_resolve("sceKernelGetSystemSwVersion");
    struct { ip_q pre; unsigned char data[40]; ip_q post; } sw;
    sw.pre = sw.post = IP_GUARD;
    ip_fill(sw.data, 0, sizeof(sw.data));
    ip_putq(sw.data, 0, 40);
    int rc = version ? version(sw.data) : -1;
    ps4abi_record(tag, "firmware rc 0x%x version 0x%x; PS4 11.00 only", (unsigned)rc, ip_wat(sw.data, 36));
    if (sw.pre != IP_GUARD || sw.post != IP_GUARD || rc ||
        (ip_wat(sw.data, 36) & 0xffff0000U) != 0x11000000U) {
        ps4abi_record(tag, "INCOMPLETE firmware gate; no workers or IPMI objects created");
        return 0;
    }
    r->deadline = r->clock() + budget;
    return 1;
}
static void ip_identity(struct ip_identity *p, unsigned char value)
{
    p->pre = p->post = IP_GUARD;
    ip_fill(p->data, value, sizeof(p->data));
}
static void ip_case_init(struct ip_case *c, struct ip_runtime *r, unsigned id)
{
    ip_fill(c, 0, sizeof(*c));
    c->rt = r;
    c->id = id;
    c->server = c->client = c->session = c->peer_client = -1;
    c->handshake = ip_word((int)0xa5a5a5a5U);
    c->timeout = ip_word(0);
    c->begin = r->clock();
    /* Retail system-process registration requires "Sce" (C2 fatal capture).
     * SceOpT2 is exclusively this experiment's prefix, never a Sony service.
     * Run-local nonce plus case suffix keeps the whole name <=23 chars. */
    const char prefix[] = "SceOpT2";
    const char hex[] = "0123456789abcdef";
    for (unsigned i = 0; i < 7; ++i) c->name[i] = prefix[i];
    ip_q nonce = (ip_q)c ^ r->deadline;
    for (unsigned i = 0; i < 12; ++i)
        c->name[7 + i] = hex[(nonce >> (44 - i * 4)) & 15];
    c->name[19] = hex[(id >> 4) & 15];
    c->name[20] = hex[id & 15];
    c->name[21] = 0;
    ip_identity(&c->server_object, 0x53);
    ip_identity(&c->client_object, 0x43);
    ip_identity(&c->session_object, 0x73);
    ip_identity(&c->handler, 0x48);
}
static int ip_create(struct ip_case *c, int server)
{
    const char prefix[] = "SceOpT2";
    for (unsigned i = 0; i < 7; ++i) {
        if (c->name[i] != prefix[i]) {
            ps4abi_record(c->rt->tag, "case %u INCOMPLETE invalid own namespace; create refused before syscall", c->id);
            IP_STORE(c->bad, 1);
            return 0;
        }
    }
    unsigned char config[0x150];
    ip_fill(config, 0, sizeof(config));
    ip_putq(config, 0, server ? 0x38 : 0x150);
    if (server) {
        ip_putq(config, 8, 1024);
        ip_putq(config, 16, 1024);
        ip_putw(config, 28, 1);
        ip_putq(config, 40, 0x5352565553455231UL);
        if (c->verbose) ip_putq(config, 48, (ip_q)c->handler.data);
    } else {
        ip_putw(config, 8, 1);
        ip_putq(config, 16, 256);
        ip_putq(config, 24, 256);
        ip_putw(config, 0x140, c->parameter);
        ip_putw(config, 0x144, c->flag);
        ip_putq(config, 0x148, 0x434c495553455231UL);
    }
    ip_q args[3] = { (ip_q)(server ? c->server_object.data : c->client_object.data),
                        (ip_q)c->name, (ip_q)config };
    ps4abi_record(c->rt->tag, "case %u create kind %s name %s object %p userData 0x%lx handler %p",
        c->id, server ? "server" : "client", c->name, (void *)args[0],
        ip_qat(config, server ? 40 : 0x148), server ? (void *)ip_qat(config, 48) : 0);
    if (c->verbose) ip_hex(c, server ? "server.config.before" : "client.config.before",
                            config, server ? 0x38 : 0x150);
    struct ip_status s = ip_call(c, 0, server ? 0 : 2, -1, args, sizeof(args));
    if (c->verbose) ip_hex(c, server ? "server.config.after" : "client.config.after",
                            config, server ? 0x38 : 0x150);
    if (!ip_success(s)) return 0;
    if (server) c->server = s.result;
    else {
        c->client = s.result;
        c->peer_client = s.result; /* Immutable while either worker exists. */
        /* A real library-constructed ClientImpl (C1 public cases only).
         * Raw 2 owns this KID; raw 3 clears it before the D1 destructor. */
        if (c->mode == 0 && c->rt->ctor)
            ip_putw(c->client_object.data, 8, (ip_w)c->client);
    }
    return 1;
}
static int ip_destroy(struct ip_case *c, ip_w op, int *kid)
{
    if (*kid < 0) return 1;
    struct ip_status s = ip_call(c, 0, op, *kid, 0, 0);
    if (!ip_success(s)) return 0;
    *kid = -1;
    return 1;
}
static void ip_get(struct ip_case *c, unsigned role, ip_w op, int kid)
{
    struct ip_quad out = { IP_GUARD, 0xa5a5a5a5a5a5a5a5UL, IP_GUARD };
    ip_q arg = (ip_q)&out.value;
    ip_call(c, role, op, kid, &arg, sizeof(arg));
    ps4abi_record(c->rt->tag, "case %u getter op 0x%x value 0x%lx", c->id, op, out.value);
    ip_guard(c->rt, out.pre == IP_GUARD && out.post == IP_GUARD);
}
static void *ip_client(void *arg)
{
    struct ip_case *c = arg;
    struct ip_runtime *r = c->rt;
    int kid = c->peer_client;
    c->client_start = r->clock();
    IP_STORE(c->client_entered, 1);
    if (c->mode == 0) {
        IP_STORE(r->client_deadline, r->clock() + 2000000);
        *r->error() = 0x5a5a;
        ps4abi_record(r->tag, "case %u public.begin default-connect t %lu internal timeout pointer-to-zero; raw channels unobservable",
            c->id, r->clock() - c->begin);
        c->public_rc = r->connect_default(c->client_object.data, 0, 0, &c->handshake.value);
        c->public_errno = *r->error();
        ps4abi_record(r->tag, "case %u public.end rc 0x%x errno_snapshot %d raw_observable 0",
            c->id, (unsigned)c->public_rc, c->public_errno);
        c->connected = c->public_rc == 0 && c->handshake.value == 0;
        IP_STORE(r->client_deadline, 0);
    } else {
        /* NULL lookup has no measured cancellation path. Refuse it even if a
         * future caller accidentally bypasses C1's explicit defer records. */
        if (c->mode == 1) {
            ps4abi_record(r->tag, "case %u SKIP unbounded NULL connect refused", c->id);
            IP_STORE(c->bad, 1);
            IP_STORE(c->client_done, 1);
            return 0;
        }
        ip_q args[4] = { 0, 0, (ip_q)&c->handshake.value,
                            (ip_q)&c->timeout.value };
        ps4abi_record(r->tag, "case %u connect.before timeout_ptr %p timeout %u handshake 0x%x",
            c->id, (void *)args[3], (unsigned)c->timeout.value, (unsigned)c->handshake.value);
        c->connect_status = ip_call(c, 1, 0x400, kid, args, sizeof(args));
        c->connected = ip_success(c->connect_status) && c->handshake.value == 0;
    }
    c->client_end = r->clock();
    ip_guard(r, ip_word_ok(&c->handshake) && ip_word_ok(&c->timeout));
    ps4abi_record(r->tag, "case %u connect.after handshake 0x%x timeout %u connected %u us %lu t %lu",
        c->id, (unsigned)c->handshake.value, (unsigned)c->timeout.value,
        c->connected, c->client_end - c->client_start,
        c->client_end - c->begin);
    IP_STORE(c->client_done, 1);
    return 0;
}
static void *ip_server(void *arg)
{
    struct ip_case *c = arg;
    struct ip_runtime *r = c->rt;
    IP_STORE(c->server_ready, 1);
    ip_q gate = r->clock() + 1500000;
    while (!IP_LOAD(c->release_receive) && !IP_LOAD(c->stop) && r->clock() < gate)
        r->pause(1000);
    if (!IP_LOAD(c->release_receive) && !IP_LOAD(c->stop)) {
        IP_STORE(c->bad, 1);
        IP_STORE(c->server_done, 1);
        return 0;
    }
    for (unsigned count = 0; count < IP_RECEIVE_LIMIT && !IP_LOAD(c->stop); ++count) {
        ip_fill(&c->payload, 0xa5, sizeof(c->payload));
        ip_fill(&c->control, 0xa5, sizeof(c->control));
        ip_q args[4] = { (ip_q)c->payload.data, sizeof(c->payload.data), (ip_q)c->control.data, 0 };
        struct ip_status s = ip_call(c, 2, 0x201, c->server, args, sizeof(args));
        ip_guard(r, c->payload.pre[0] == 0xa5a5a5a5a5a5a5a5UL &&
            c->payload.pre[1] == 0xa5a5a5a5a5a5a5a5UL &&
            c->payload.post[0] == 0xa5a5a5a5a5a5a5a5UL &&
            c->payload.post[1] == 0xa5a5a5a5a5a5a5a5UL &&
            c->control.pre[0] == 0xa5a5a5a5a5a5a5a5UL &&
            c->control.pre[1] == 0xa5a5a5a5a5a5a5a5UL &&
            c->control.post[0] == 0xa5a5a5a5a5a5a5a5UL &&
            c->control.post[1] == 0xa5a5a5a5a5a5a5a5UL);
        if (!ip_success(s)) { IP_STORE(c->bad, 1); break; }
        ip_q received_at = r->clock();
        if (c->verbose) {
            struct ip_snapshot *record = &c->records[c->snapshots++];
            record->time = received_at;
            ip_copy(record->control, c->control.data, sizeof(record->control));
            ip_copy(record->payload, c->payload.data, sizeof(record->payload));
        }
        unsigned kind = ip_wat(c->control.data, 8);
        int kid = (int)ip_wat(c->control.data, 12);
        ps4abi_record(r->tag, "case %u receive kind 0x%x kid %d bytes %lu handler 0x%lx t %lu",
            c->id, kind, kid, ip_qat(c->control.data, 0), ip_qat(c->control.data, 16),
            received_at - c->begin);
        /* Never call through a received pointer or reply to an unknown KID. */
        if (kind == 0xb0) continue;
        if (kid != c->peer_client || (kind != 1 && kind != 3)) { IP_STORE(c->bad, 1); break; }
        if (kind == 1) {
            if (IP_LOAD(c->received)) { IP_STORE(c->bad, 1); break; }
            c->receive_time = received_at;
            IP_STORE(c->received, 1);
            if (c->state >= 2) r->pause(100000);
            int reply = c->state == 3 ? -7 : 0;
            if (reply == 0) {
                ip_q config[2] = { 16, 0x5345535553455231UL };
                ip_q create[2] = { (ip_q)c->session_object.data, (ip_q)config };
                ps4abi_record(r->tag, "case %u session.create object %p userData 0x%lx",
                    c->id, (void *)create[0], config[1]);
                if (c->verbose) ip_hex(c, "session.config.before", config, sizeof(config));
                s = ip_call(c, 2, 4, -1, create, sizeof(create));
                if (c->verbose) ip_hex(c, "session.config.after", config, sizeof(config));
                if (ip_success(s)) {
                    c->session = s.result;
                } else {
                    ps4abi_record(r->tag, "case %u session create failed; experiment substitutes rejection -7, not acceptance", c->id);
                    if (c->verbose) IP_STORE(c->bad, 1);
                    reply = -7;
                }
            }
            c->reply_time = r->clock();
            ps4abi_record(r->tag, "case %u reply.before answer %d t %lu after_receive_us %lu",
                c->id, reply, c->reply_time - c->begin, c->reply_time - c->receive_time);
            s = ip_call(c, 2, 0x212, kid, &reply, sizeof(reply));
            IP_STORE(c->accepted, reply == 0 && ip_success(s));
            IP_STORE(c->replied, 1);
        } else {
            int reply = 0;
            ip_call(c, 2, 0x222, kid, &reply, sizeof(reply));
        }
    }
    if (!IP_LOAD(c->stop)) IP_STORE(c->bad, 1); /* Receive limit, not orderly stop. */
    IP_STORE(c->server_done, 1);
    return 0;
}
static void ip_wake(struct ip_case *c)
{
    if (c->server >= 0) {
        ip_q args[3] = { 1, 0, 0 };
        if (!ip_success(ip_call(c, 0, 0x202, c->server, args, sizeof(args))))
            IP_STORE(c->bad, 1);
    }
}
static void ip_cleanup(struct ip_case *c, void *client_thread, void *server_thread)
{
    struct ip_runtime *r = c->rt;
    /* This also covers early setup/scheduling failures: release a gated
     * receiver, then let the finite connect expire or the owned peer reply.
     * Never inspect timeout writeback while the client may be changing it. */
    IP_STORE(c->release_receive, 1);
    if (client_thread) {
        ip_q until = r->clock() + c->connect_budget + 500000;
        if (c->connect_budget == 0) until = r->clock() + 1500000;
        while (!IP_LOAD(c->client_done) && r->clock() < until) r->pause(1000);
    }
    /* Retail op 3 returned EBUSY for a pending lookup. Destruction is only
     * allowed after completion AND join, never as a cancellation mechanism. */
    if (client_thread && !IP_LOAD(c->client_done)) {
        ps4abi_record(r->tag, "case %u INCOMPLETE pending beyond observation bound; destroy is not cancellation; host-exit fallback may remain blocked", c->id);
        ip_fatal(r);
    }
    ip_join(r, client_thread);
    if (client_thread && !IP_LOAD(c->client_done)) ip_fatal(r);
    /* A deadline return can race a late server accept. Allow its deliberately
     * delayed callback to finish, then ask for orderly disconnect even when
     * the connect did not report success. ENOTCONN is a recorded cleanup result.
     */
    if (server_thread && !IP_LOAD(c->server_done)) {
        ip_q settle = r->clock() + 200000;
        while (!IP_LOAD(c->replied) && !IP_LOAD(c->server_done) && r->clock() < settle)
            r->pause(1000);
    }
    /* The reply publication also publishes the receiver's session KID.
     * Read identity while connected, before 310 can invalidate the peer. */
    if (c->verbose && IP_LOAD(c->replied) && c->session >= 0) {
        ip_get(c, 0, 0x465, c->session);
        ip_get(c, 0, 0x468, c->session);
    }
    /* Keep receiver alive for the normal disconnect record and 222. */
    if (c->client >= 0 && server_thread && !IP_LOAD(c->server_done)) {
        struct ip_word timeout = ip_word(500000);
        ip_q args = (ip_q)&timeout.value;
        struct ip_status s = ip_call(c, 0, 0x310, c->client, &args, sizeof(args));
        if (!ip_success(s) && (c->connected || IP_LOAD(c->accepted)))
            IP_STORE(c->bad, 1);
        ps4abi_record(r->tag, "case %u disconnect.after timeout %u", c->id, (unsigned)timeout.value);
        ip_guard(r, ip_word_ok(&timeout));
    }
    /* Join receiver before reading/destroying its session, even on failure. */
    IP_STORE(c->stop, 1);
    IP_STORE(c->release_receive, 1);
    if (server_thread && !IP_LOAD(c->server_done)) ip_wake(c);
    ip_join(r, server_thread);
    if (c->verbose && (!IP_LOAD(c->received) || !IP_LOAD(c->accepted) || !c->connected))
        IP_STORE(c->bad, 1); /* C2 needs a completed handshake for config comparison. */
    int clean = ip_destroy(c, 5, &c->session);
    clean &= ip_destroy(c, 3, &c->client);
    clean &= ip_destroy(c, 1, &c->server);
    if (!clean) {
        ps4abi_record(r->tag, "case.end %u cleanup 0 anomaly 1", c->id);
        ps4abi_record(r->tag, "case %u INCOMPLETE destroy failed; process exit owns remaining objects", c->id);
        ip_fatal(r);
    }
    if (c->constructed) {
        ip_putw(c->client_object.data, 8, 0xffffffffU);
        r->dtor(c->client_object.data);
    }
    ip_guard(r, c->server_object.pre == IP_GUARD && c->server_object.post == IP_GUARD &&
        c->client_object.pre == IP_GUARD && c->client_object.post == IP_GUARD &&
        c->session_object.pre == IP_GUARD && c->session_object.post == IP_GUARD &&
        c->handler.pre == IP_GUARD && c->handler.post == IP_GUARD);
    /* Slow serial output must not consume the handshake/disconnect budget.
     * Snapshots were copied before acting on 201; print only after teardown. */
    for (unsigned i = 0; i < c->snapshots; ++i) {
        const struct ip_snapshot *record = &c->records[i];
        ps4abi_record(r->tag, "case %u receive.snapshot %u kind 0x%x kid %d t %lu",
            c->id, i + 1, ip_wat(record->control, 8),
            (int)ip_wat(record->control, 12), record->time - c->begin);
        ip_hex(c, "201.control.capacity256", record->control, sizeof(record->control));
        ip_hex(c, "201.payload.capacity1024", record->payload, sizeof(record->payload));
    }
    ps4abi_record(r->tag, "case.end %u cleanup 1 received %u accepted %u snapshots %u anomaly %u",
        c->id, IP_LOAD(c->received), IP_LOAD(c->accepted), c->snapshots, IP_LOAD(c->bad));
    r->incomplete += IP_LOAD(c->bad) != 0;
}
static void ip_run_case(struct ip_case *c)
{
    struct ip_runtime *r = c->rt;
    void *server_thread = 0, *client_thread = 0;
    c->connect_budget = (ip_w)c->timeout.value; /* Immutable across worker writes. */
    ps4abi_record(r->tag, "case.begin %u state %u mode %u parameter %u flag %u name %s",
        c->id, c->state, c->mode, c->parameter, c->flag, c->name);
    if (c->mode == 0) {
        if (!r->ctor || !r->connect_default || !r->dtor) {
            ps4abi_record(r->tag, "case %u SKIP public exports unavailable; raw cases remain independent", c->id);
            IP_STORE(c->bad, 1);
            goto cleanup;
        }
        r->ctor(c->client_object.data);
        c->constructed = 1;
    }
    if (!ip_create(c, 0)) { IP_STORE(c->bad, 1); goto cleanup; }
    if (c->state != 0) {
        if (!ip_create(c, 1)) { IP_STORE(c->bad, 1); goto cleanup; }
        if (c->verbose) {
            ip_get(c, 0, 0x466, c->server);
            ip_get(c, 0, 0x467, c->client);
        }
        c->release_receive = c->state != 1;
        server_thread = ip_start(r, ip_server, c, "OpT2IpcReceive");
        if (!server_thread) { IP_STORE(c->bad, 1); goto cleanup; }
        ip_q ready = r->clock() + 200000;
        while (!IP_LOAD(c->server_ready) && r->clock() < ready) r->pause(1000);
        if (!IP_LOAD(c->server_ready)) { IP_STORE(c->bad, 1); goto cleanup; }
    }
    client_thread = ip_start(r, ip_client, c, "OpT2IpcConnect");
    if (!client_thread) { IP_STORE(c->bad, 1); goto cleanup; }
    ip_q entered = r->clock() + 200000;
    while (!IP_LOAD(c->client_entered) && r->clock() < entered) r->pause(1000);
    if (!IP_LOAD(c->client_entered)) { IP_STORE(c->bad, 1); goto cleanup; }
    /* In state 1 the receiver thread exists but cannot enter 201 for 100ms.
     * This is an explicit userspace gate, not a claim about kernel sleep state. */
    if (c->state == 1) {
        ip_q gate = r->clock() + 100000;
        while (r->clock() < gate) r->pause(1000);
        ps4abi_record(r->tag, "case %u receive.release t %lu client_done %u", c->id,
            r->clock() - c->begin, IP_LOAD(c->client_done));
        IP_STORE(c->release_receive, 1);
    }
cleanup:
    ip_cleanup(c, client_thread, server_thread);
}
#endif
