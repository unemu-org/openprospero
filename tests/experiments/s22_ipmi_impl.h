/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * Experiment-owned raw 622 traffic. ABI hypotheses: docs/research/s22-ipmi.md.
 * No libSceIpmi objects, constructors, callbacks, imports, or code patches.
 */
#ifndef S22_IPMI_IMPL_H
#define S22_IPMI_IMPL_H
#include "s22_common.h"
enum s22_mode { S22_ABI, S22_LNC, S22_CONNECT, S22_SYNC, S22_ASYNC,
    S22_REJECT, S22_QUEUE, S22_FLAGS, S22_RECREATE, S22_WAKE,
    S22_BAD_SIZE, S22_BAD_NAME, S22_STALE };
#define S22_COOKIE 0xdeadbadecafebeafUL
#define S22_SCRATCH 1024
struct s22_data { const void *data; u64 size; };
struct s22_buffer { void *data; u64 capacity, actual; };
_Static_assert(sizeof(struct s22_data) == 16, "DataInfo");
_Static_assert(sizeof(struct s22_buffer) == 24, "BufferInfo");
struct s22_g32 { u32 pre; int value; u32 post; };
#define S22_G32(v) { 0x12345678, (v), 0x87654321 }
#define S22_OK32(g) ((g).pre == 0x12345678 && (g).post == 0x87654321)
struct s22_status { long rax; int carry, result, guards; };
struct s22_control { unsigned char pre[16], data[256], post[16]; };
struct s22_bytes { unsigned char pre[16], data[S22_SCRATCH], post[16]; };
static struct {
    enum s22_mode mode;
    int client, server, session, connected;
    unsigned stop, dispatcher_done, fixture_ready, context_ready, fixture_done;
    unsigned count, length;
    u32 context;
    u64 deadline;
    unsigned char client_object[0x1000], server_object[0x1000], session_object[0x1000] __attribute__((aligned(32)));
    struct s22_control control;
    struct s22_bytes scratch;
    /* Single-flight fixtures are local to this experiment. They are never
     * interpreted as pointers received from the kernel. The dispatcher records
     * the actual input payload separately; this is not a payload decoder. */
    unsigned char reply[2][49];
    unsigned connects, disconnects, syncs, asyncs, receives;
} s22;

static const char *s22_op_name(u32 op)
{
    switch (op) {
    case 0: return "raw622 0 create-server"; case 1: return "raw622 1 destroy-server";
    case 2: return "raw622 2 create-client"; case 3: return "raw622 3 destroy-client";
    case 4: return "raw622 4 create-session"; case 5: return "raw622 5 destroy-session";
    case 0x201: return "raw622 201 receive"; case 0x202: return "raw622 202 wake";
    case 0x212: return "raw622 212 connect-reply"; case 0x222: return "raw622 222 disconnect-reply";
    case 0x232: return "raw622 232 sync-reply"; case 0x241: return "raw622 241 async-invoke";
    case 0x242: return "raw622 242 async-reply"; case 0x243: return "raw622 243 async-result";
    case 0x251: return "raw622 251 queue-wait"; case 0x252: return "raw622 252 queue-poll";
    case 0x254: return "raw622 254 queue-send"; case 0x255: return "raw622 255 queue-empty";
    case 0x310: return "raw622 310 disconnect"; case 0x320: return "raw622 320 sync-invoke";
    case 0x400: return "raw622 400 connect"; case 0x467: return "raw622 467 userdata";
    case 0x490: return "raw622 490 flags-wait"; case 0x491: return "raw622 491 flags-poll";
    case 0x493: return "raw622 493 flags-set"; case 0x520: return "raw622 520 terminate-owned-client";
    default: return "raw622 metadata";
    }
}
static struct s22_status s22_ipmi_call(u32 op, int kid, void *args, u64 size, u64 cookie, int dispatcher)
{
    struct s22_g32 result = S22_G32(-1);
    struct s22_status status;
    u64 start;
    unsigned seq = __atomic_add_fetch(&s22_call_serial, 1, __ATOMIC_RELAXED);
    if (dispatcher) __atomic_store_n(&s22_dispatch_op, s22_op_name(op), __ATOMIC_RELEASE);
    else s22_operation(s22_op_name(op));
    ps4abi_record("s22", "before raw622 seq %u tid %d role %s op 0x%x kid %d result %p args %p size %lu cookie 0x%lx",
        seq, s22_thread_id(), dispatcher ? "dispatcher" : "client", op, kid, (void *)&result.value, args, size, cookie);
    if (args && size <= 64) s22_hex("args.before", args, (unsigned)size);
    start = s22_clock();
    status.rax = s22_raw(op, kid, &result.value, args, size, cookie, &status.carry);
    status.result = result.value; status.guards = S22_OK32(result);
    ps4abi_record("s22", "raw622 seq %u op 0x%x rax %ld carry %d errno %ld result 0x%x guards %d us %lu",
        seq, op, status.rax, status.carry, status.carry ? status.rax : 0,
        (unsigned)status.result, status.guards, s22_clock()-start);
    if (args && size <= 64) s22_hex("args.after", args, (unsigned)size);
    s22_guards(status.guards);
    return status;
}
static int s22_success(struct s22_status r)
{ return r.guards && !r.carry && r.rax == 0 && r.result >= 0; }
/* Only this precise, documented EAGAIN channel is a poll-empty candidate.
 * No outcome is coalesced: in particular every EINTR/permission/error survives. */
static int s22_again(struct s22_status r)
{
    return r.guards && ((r.carry && r.rax == 35) ||
        (!r.carry && !r.rax && (u32)r.result == 0x80020023U));
}
static int s22_require(struct s22_status r)
{
    if (!s22_success(r)) s22_fail("unexpected raw622 failure");
    return s22_success(r);
}
static int s22_bytes_ok(const struct s22_bytes *b)
{
    unsigned i;
    for (i = 0; i < 16; ++i) if (b->pre[i] != 0xa5 || b->post[i] != 0xa5) return 0;
    return 1;
}
static int s22_control_ok(void)
{
    for (unsigned i = 0; i < 16; ++i) if (s22.control.pre[i] != 0xa5 || s22.control.post[i] != 0xa5) return 0;
    return 1;
}
static int s22_create(int server, const char *name, unsigned size)
{
    unsigned char config[0x150] = { 0 };
    u64 args[3];
    struct s22_status r;
    s22_put64(config, 0, server ? 0x38 : 0x150);
    if (server) {
        s22_put64(config, 8, 256); s22_put64(config, 16, 256);
        s22_put32(config, 28, 1); s22_put64(config, 40, 0x22554455UL);
    } else {
        s22_put32(config, 8, 1); s22_put64(config, 16, 256); s22_put64(config, 24, 256);
        s22_put32(config, 0x20, 1); s22_put64(config, 0x28, 256); s22_put64(config, 0x30, 256);
        s22_put32(config, 0x38, 1); s22_put64(config, 0x40, 64);
        s22_put64(config, 0x148, 0x22552255UL);
    }
    args[0] = (u64)(server ? s22.server_object : s22.client_object);
    args[1] = (u64)name; args[2] = (u64)config;
    ps4abi_record("s22", "create endpoint %s raw-only; object identity %p; no public library ownership", name, (void *)args[0]);
    s22_hex("kernel.config", config, server ? 0x38 : 0x150);
    r = s22_ipmi_call(server ? 0 : 2, -1, args, size, S22_COOKIE, 0);
    /* Record a successful allocation even if its result canary changed: cleanup
     * still owns that returned KID. The outer watchdog bounds every cleanup. */
    if (!r.carry && !r.rax && r.result >= 0) {
        if (server) s22.server = r.result; else s22.client = r.result;
    }
    return s22_success(r);
}
static void s22_destroy(u32 op, int *kid)
{
    if (*kid < 0) return;
    if (!s22_success(s22_ipmi_call(op, *kid, 0, 0, S22_COOKIE, 0)))
        s22_halt("raw object destroy failed; process exit owns teardown");
    *kid = -1;
}
static int s22_wait_ready(unsigned *flag)
{
    u64 deadline = s22_clock()+500000;
    while (!__atomic_load_n(flag, __ATOMIC_ACQUIRE) && s22_clock() < deadline &&
        !__atomic_load_n(&s22.stop, __ATOMIC_ACQUIRE)) s22_pause(1000);
    if (!__atomic_load_n(flag, __ATOMIC_ACQUIRE)) { s22_fail("single-flight fixture readiness deadline"); return 0; }
    return 1;
}
static int s22_fixture_reply(int async, int dispatch_kid)
{
    /* Independent response fixture: no assumption about kernel payload packing
     * or correlation beyond one request in flight in our own endpoint. */
    struct s22_data data[2];
    unsigned char args[32] = { 0 };
    unsigned i, j;
    if (!s22_wait_ready(&s22.fixture_ready)) return 0;
    if (s22.session < 0 || __atomic_load_n(&s22.fixture_done, __ATOMIC_ACQUIRE)) {
        s22_fail("reply without owned session or new fixture"); return 0;
    }
    if (async && !s22_wait_ready(&s22.context_ready)) return 0;
    for (i = 0; i < s22.count; ++i) {
        data[i].data = s22.reply[i]+16; data[i].size = s22.length;
    }
    struct { u64 pre; struct s22_buffer value[2]; u64 post; } contiguous = { .pre = S22_GUARD, .post = S22_GUARD };
    for (i = 0; i < 2; ++i) {
        contiguous.value[i].data = s22.reply[i]+16;
        contiguous.value[i].capacity = s22.length;
        contiguous.value[i].actual = s22.length;
    }
    if (async) {
        s22_put32(args, 0, 0x22550002); s22_put32(args, 4, s22.context);
        s22_put32(args, 8, 0x2256); s22_put32(args, 12, s22.count); s22_put64(args, 16, (u64)data);
        /* 242 descriptor reply mode at +24. Firmware builder Ipmi+0x3ac0 (+0x3ad1
         * movl $1,(%rsp)) -> wrapper Ipmi+0x4920 block+0x18. Mode 0 is the
         * single-buffer builder Ipmi+0x3bb0 (kind 0x53, handler +0x3220, 1in/1out). */
        s22_put32(args, 24, 1);
    } else {
        /* 11.00 descriptor reply: Ipmi+0x3a60 -> +0x4790. */
        s22_put32(args, 0, 0x2255); s22_put32(args, 4, s22.count);
        s22_put64(args, 8, (u64)contiguous.value); s22_put32(args, 16, 1);
    }
    /* Sixth argument: 232 uses the fixed library cookie (Ipmi+0x47e5); 242 passes
     * its block +0 value, here the method id (Ipmi+0x494b/+0x4984). */
    if (!s22_require(s22_ipmi_call(async ? 0x242 : 0x232, s22.session, args, async ? 32 : 24,
        async ? 0x22550002 : S22_COOKIE, 1))) return 0;
    int guards = contiguous.pre == S22_GUARD && contiguous.post == S22_GUARD;
    for (i = 0; i < s22.count; ++i) {
        guards &= contiguous.value[i].data == s22.reply[i]+16 && contiguous.value[i].capacity == s22.length && contiguous.value[i].actual == s22.length;
        for (j = 0; j < 49; ++j) if (j < 16 || j >= 16+s22.length) guards &= s22.reply[i][j] == 0xa5;
    }
    if (!s22_guards(guards)) return 0;
    if (async) {
        u32 context = s22.context;
        /* 444 sixth argument is the method id (Ipmi+0x2be2-0x2bed -> +0x49f0/+0x4a02). */
        if (!s22_require(s22_ipmi_call(0x444, dispatch_kid, &context, 4, 0x22550002, 1))) return 0;
    }
    __atomic_store_n(&s22.fixture_done, 1, __ATOMIC_RELEASE);
    return 1;
}
static void *s22_dispatcher(void *unused)
{
    (void)unused;
    while (!__atomic_load_n(&s22.stop, __ATOMIC_ACQUIRE) && s22.receives < 128 && s22_clock() < s22.deadline) {
        u64 receive[4] = { (u64)s22.scratch.data, S22_SCRATCH, (u64)s22.control.data, 0 };
        struct s22_status r;
        u32 kind;
        int dispatch_kid;
        s22_fill(&s22.scratch, 0xa5, sizeof(s22.scratch)); s22_fill(&s22.control, 0xa5, sizeof(s22.control));
        ++s22.receives;
        r = s22_ipmi_call(0x201, s22.server, receive, 32, S22_COOKIE, 1);
        if (!s22_guards(s22_bytes_ok(&s22.scratch) && s22_control_ok())) break;
        if (s22_again(r)) { s22_pause(1000); continue; }
        if (!s22_require(r)) break;
        s22_hex("201.control.capacity256", s22.control.data, 256);
        s22_hex("201.payload.capacity1024", s22.scratch.data, S22_SCRATCH);
        kind = s22_u32(s22.control.data, 8); dispatch_kid = (int)s22_u32(s22.control.data, 12);
        ps4abi_record("s22", "201 kind 0x%x dispatchKid %d object 0x%lx; no received pointer dereferenced", kind, dispatch_kid, s22_u64(s22.control.data, 16));
        if (kind != 0xb0 && dispatch_kid < 0) {
            s22_fail("invalid dispatch KID in 201; no reply attempted"); break;
        }
        if (kind == 1) {
            if (s22.connects) { s22_fail("second connect violates single-flight ownership"); break; }
            int handshake = s22.mode == S22_REJECT ? -7 : 0;
            ++s22.connects;
            if (handshake == 0) {
                u64 config[2] = { 16, 0x22553355UL };
                u64 args[2] = { (u64)s22.session_object, (u64)config };
                r = s22_ipmi_call(4, -1, args, 16, S22_COOKIE, 1);
                if (!r.carry && !r.rax && r.result >= 0) __atomic_store_n(&s22.session, r.result, __ATOMIC_RELEASE);
                if (!s22_require(r)) break;
            }
            if (!s22_require(s22_ipmi_call(0x212, dispatch_kid, &handshake, 4, S22_COOKIE, 1))) break;
        } else if (kind == 3) {
            if (!s22.connects || s22.disconnects) { s22_fail("unexpected disconnect record"); break; }
            int reply = 0;
            ++s22.disconnects;
            if (!s22_require(s22_ipmi_call(0x222, dispatch_kid, &reply, 4, S22_COOKIE, 1))) break;
        } else if ((kind == 0x41 || kind == 0x8041) && s22.mode == S22_SYNC) {
            ++s22.syncs;
            if (!s22_fixture_reply(0, dispatch_kid)) break;
        } else if (kind == 0x43 && s22.mode == S22_ASYNC) {
            ++s22.asyncs;
            if (!s22_fixture_reply(1, dispatch_kid)) break;
        } else if (kind != 0xb0) {
            s22_fail("unexpected 201 kind; no callback or pointer guessed"); break;
        }
    }
    if (!__atomic_load_n(&s22.stop, __ATOMIC_ACQUIRE) && !s22_failed)
        s22_fail("dispatcher iteration/time budget exhausted");
    __atomic_store_n(&s22_dispatch_op, "finished", __ATOMIC_RELEASE);
    __atomic_store_n(&s22.dispatcher_done, 1, __ATOMIC_RELEASE);
    return 0;
}

static int s22_connect(void)
{
    struct s22_g32 handshake = S22_G32((int)0xa5a5a5a5), timeout = S22_G32(1000000);
    u64 args[4] = { 0, 0, (u64)&handshake.value, (u64)&timeout.value };
    struct s22_status r = s22_ipmi_call(0x400, s22.client, args, 32, S22_COOKIE, 0);
    ps4abi_record("s22", "connect handshake %d timeout_remaining %u", handshake.value, (unsigned)timeout.value);
    if (!s22_guards(S22_OK32(handshake) && S22_OK32(timeout)) || !s22_require(r)) return 0;
    if (handshake.value != (s22.mode == S22_REJECT ? -7 : 0)) {
        s22_fail("unexpected handshake result"); return 0;
    }
    s22.connected = handshake.value == 0;
    return 1;
}
static void s22_matrix(int lnc)
{
    const unsigned sizes[5] = { 0, 1, 15, 16, 17 };
    unsigned count, n, i, j;
    for (count = 1; count <= (lnc ? 1U : 2U); ++count) for (n = 0; n < (lnc ? 1U : 5U); ++n) {
        unsigned length = lnc ? 12 : sizes[n];
        unsigned char input[2][49], output[2][49], args[48] = { 0 };
        struct { u64 pre; struct s22_data value[2]; u64 post; } in = { .pre = S22_GUARD, .post = S22_GUARD };
        struct { u64 pre; struct s22_buffer value[2]; u64 post; } out = { .pre = S22_GUARD, .post = S22_GUARD };
        struct s22_g32 method = S22_G32((int)0xa5a5a5a5), context = S22_G32((int)0xa5a5a5a5);
        struct s22_status r;
        int guards, match = 1;
        s22_fill(input, 0x5a, sizeof(input)); s22_fill(output, 0xa5, sizeof(output));
        __atomic_store_n(&s22.fixture_ready, 0, __ATOMIC_RELEASE);
        __atomic_store_n(&s22.context_ready, 0, __ATOMIC_RELEASE);
        __atomic_store_n(&s22.fixture_done, 0, __ATOMIC_RELEASE);
        s22.count = count; s22.length = length;
        s22_fill(s22.reply, 0xa5, sizeof(s22.reply));
        for (i = 0; i < 2; ++i) {
            for (j = 0; j < length; ++j) {
                input[i][16+j] = (unsigned char)(j+31*i+n);
                s22.reply[i][16+j] = (unsigned char)(0xc0+j+7*i+n);
            }
            in.value[i].data = input[i]+16; in.value[i].size = length;
            out.value[i].data = output[i]+16; out.value[i].capacity = length; out.value[i].actual = ~0UL;
        }
        /* No payload decoder is invented. This fixed, distinct reply pattern
         * proves the return path; raw 201 bytes are the input-path evidence. */
        __atomic_store_n(&s22.fixture_ready, 1, __ATOMIC_RELEASE);
        ps4abi_record("s22", "matrix count %u length %u; controlled response fixture, not decoded echo", count, length);
        s22_put32(args, 0, lnc ? 0x30013 : s22.mode == S22_SYNC ? 0x22550001 : 0x22550002);
        if (s22.mode == S22_ASYNC) {
            s22_put32(args, 16, count); s22_put64(args, 24, (u64)in.value); s22_put64(args, 32, (u64)&context.value);
            /* 241 descriptor invoke mode at +40. Firmware builder Ipmi+0xcd0
             * (+0xd06 pushq $1) -> wrapper Ipmi+0x4850 block+0x28. Mode 0 is the
             * single-buffer overload the server traps on (Ipmi+0x2e03-0x2e1c). */
            s22_put32(args, 40, 1);
            r = s22_ipmi_call(0x241, s22.client, args, 48, 0x22550002, 0);
            if (!s22_guards(S22_OK32(context)) || !s22_require(r)) return;
            s22.context = (u32)context.value;
            __atomic_store_n(&s22.context_ready, 1, __ATOMIC_RELEASE);
            unsigned char get[40] = { 0 };
            s22_put32(get, 0, s22.context); s22_put64(get, 8, (u64)&method.value);
            s22_put32(get, 16, count); s22_put64(get, 24, (u64)out.value);
            /* 243 descriptor result mode at +32. Firmware builder Ipmi+0xdb0
             * (+0xdc7 movl $1,(%rsp)) -> wrapper Ipmi+0x4a60 block+0x20. */
            s22_put32(get, 32, 1);
            unsigned tries;
            for (tries = 0; tries < 100; ++tries) {
                r = s22_ipmi_call(0x243, s22.client, get, 40, s22.context, 0);
                int intact = S22_OK32(method) && S22_OK32(context) && out.pre == S22_GUARD && out.post == S22_GUARD;
                for (i = 0; i < 2; ++i) {
                    intact &= out.value[i].data == output[i]+16 && out.value[i].capacity == length;
                    for (j = 0; j < 49; ++j)
                        if (j < 16 || j >= 16+length || i >= count) intact &= output[i][j] == 0xa5;
                }
                s22_guards(intact);
                if (!s22_again(r)) break;
                s22_pause(1000);
            }
            if (tries == 100) { s22_fail("async result poll budget exhausted"); return; }
        } else {
            s22_put32(args, 4, lnc ? 0 : count); s22_put32(args, 8, count);
            s22_put64(args, 16, lnc ? 0 : (u64)in.value); s22_put64(args, 24, (u64)out.value);
            s22_put64(args, 32, (u64)&method.value);
            /* Descriptor overload, Ipmi+0xb94 -> +0x473f. E2 matches
             * SystemService GetAppStatus (+0x5890/+0x6210/+0x622e).
             * Mode 0 requires exactly 1 in/1 out and can trap the server. */
            s22_put32(args, 40, 1);
            r = s22_ipmi_call(0x320, s22.client, args, 48, lnc ? 0x30013 : 0x22550001, 0);
        }
        guards = S22_OK32(method) && S22_OK32(context) && in.pre == S22_GUARD && in.post == S22_GUARD && out.pre == S22_GUARD && out.post == S22_GUARD;
        /* Capacity and the following descriptor pointer bound each actual-size
         * destination; they are immutable sentinels in addition to array guards. */
        for (i = 0; i < 2; ++i) {
            guards &= in.value[i].data == input[i]+16 && in.value[i].size == length;
            guards &= out.value[i].data == output[i]+16 && out.value[i].capacity == length;
            for (j = 0; j < 49; ++j) if (j < 16 || j >= 16+length || i >= count) {
                guards &= output[i][j] == 0xa5;
                if (j < 16 || j >= 16+length) guards &= input[i][j] == 0x5a;
            }
            if (i < count) {
                if (out.value[i].actual != length) match = 0;
                if (!lnc) for (j = 0; j < length; ++j) match &= output[i][16+j] == (unsigned char)(0xc0+j+7*i+n);
                ps4abi_record("s22", "reply descriptor %u actual %lu capacity %lu", i, out.value[i].actual, out.value[i].capacity);
                s22_hex(lnc ? "GetAppStatus.12bytes" : "fixture.reply", output[i]+16, length);
            } else guards &= out.value[i].actual == ~0UL;
        }
        ps4abi_record("s22", "reply transport result 0x%x server_result 0x%x guards %d match %d", (unsigned)r.result, (unsigned)method.value, guards, match);
        if (!s22_guards(guards) || !s22_require(r)) return;
        if (lnc && method.value < 0) { s22_fail("GetAppStatus server failure"); return; }
        if (!lnc && (!match || method.value != (s22.mode == S22_SYNC ? 0x2255 : 0x2256))) {
            s22_fail("controlled response mismatch"); return;
        }
        if (!lnc && !s22_wait_ready(&s22.fixture_done)) return;
    }
}
static void s22_e4(void)
{
    int session = __atomic_load_n(&s22.session, __ATOMIC_ACQUIRE);
    if (session < 0) { s22_fail("no owned session"); return; }
    if (s22.mode == S22_WAKE) {
        u64 wake[3] = { 1, 0, 0 };
        s22_require(s22_ipmi_call(0x202, s22.server, wake, 24, S22_COOKIE, 0));
        s22_pause(20000);
    } else if (s22.mode == S22_QUEUE) {
        struct { unsigned char pre[16], data[17], post[16]; } received;
        S22_GUARDED(u64) actual = S22_INIT(~0UL);
        struct s22_g32 timeout = S22_G32(50000);
        unsigned char data[17];
        u64 get[5] = { 0, (u64)received.data, (u64)&actual.value, 17, 0 };
        u64 send[3] = { 0, (u64)data, 17 };
        unsigned accepted = 0, i, j;
        struct s22_status r;
        s22_fill(data, 0x42, 17); s22_fill(&received, 0xa5, sizeof(received));
        r = s22_ipmi_call(0x252, s22.client, get, 32, S22_COOKIE, 0);
        int initial_guards = S22_OK(actual);
        for (j = 0; j < 16; ++j) initial_guards &= received.pre[j] == 0xa5 && received.post[j] == 0xa5;
        if (!s22_guards(initial_guards)) return;
        if (!s22_again(r)) { s22_fail("queue empty poll was not verified EAGAIN"); return; }
        for (i = 0; i < 16; ++i) {
            r = s22_ipmi_call(0x254, session, send, 24, S22_COOKIE, 0);
            if (s22_again(r)) break;
            if (!s22_require(r)) return;
            ++accepted;
        }
        ps4abi_record("s22", "queue accepted %u; cap hit %d is not proof of fullness", accepted, accepted == 16);
        for (i = 0; i < accepted; ++i) {
            actual.value = ~0UL; s22_fill(&received, 0xa5, sizeof(received));
            r = s22_ipmi_call(0x252, s22.client, get, 32, S22_COOKIE, 0);
            int guards = S22_OK(actual);
            for (j = 0; j < 16; ++j) guards &= received.pre[j] == 0xa5 && received.post[j] == 0xa5;
            ps4abi_record("s22", "queue actual %lu", actual.value);
            s22_hex("queue.with-canaries", &received, sizeof(received));
            if (!s22_guards(guards) || !s22_require(r) || actual.value != 17) { s22_fail("queue output mismatch"); return; }
        }
        actual.value = ~0UL; s22_fill(&received, 0xa5, sizeof(received)); get[4] = (u64)&timeout.value;
        r = s22_ipmi_call(0x251, s22.client, get, 40, S22_COOKIE, 0);
        ps4abi_record("s22", "queue finite wait actual %lu timeout_remaining %u", actual.value, (unsigned)timeout.value);
        int guards = S22_OK(actual) && S22_OK32(timeout);
        for (j = 0; j < 16; ++j) guards &= received.pre[j] == 0xa5 && received.post[j] == 0xa5;
        if (!s22_guards(guards)) return;
        if (!((r.carry && r.rax == 60) || (!r.carry && !r.rax && (u32)r.result == 0x8002003cU))) { s22_fail("unexpected queue timeout result"); return; }
        u32 queue = 0;
        s22_require(s22_ipmi_call(0x255, session, &queue, 4, S22_COOKIE, 0));
    } else {
        S22_GUARDED(u64) bits = S22_INIT(~0UL);
        struct s22_g32 timeout = S22_G32(50000);
        u64 poll[5] = { 0, 3, 1, (u64)&bits.value, (u64)&timeout.value }, set[2] = { 0, 3 };
        struct s22_status r = s22_ipmi_call(0x491, s22.client, poll, 32, S22_COOKIE, 0);
        if (!s22_guards(S22_OK(bits) && S22_OK32(timeout))) return;
        if (!s22_again(r)) { s22_fail("flags empty poll was not verified EAGAIN"); return; }
        if (!s22_require(s22_ipmi_call(0x493, session, set, 16, S22_COOKIE, 0))) return;
        r = s22_ipmi_call(0x491, s22.client, poll, 32, S22_COOKIE, 0);
        ps4abi_record("s22", "flags AND bits 0x%lx", bits.value);
        if (!s22_guards(S22_OK(bits) && S22_OK32(timeout)) || !s22_require(r)) return;
        poll[2] = 0x22;
        r = s22_ipmi_call(0x490, s22.client, poll, 40, S22_COOKIE, 0);
        ps4abi_record("s22", "flags OR-clear bits 0x%lx remaining %u", bits.value, (unsigned)timeout.value);
        if (!s22_guards(S22_OK(bits) && S22_OK32(timeout)) || !s22_require(r)) return;
        poll[1] = 8; poll[2] = 1; timeout.value = 50000;
        r = s22_ipmi_call(0x490, s22.client, poll, 40, S22_COOKIE, 0);
        ps4abi_record("s22", "flags unmatched bits 0x%lx remaining %u", bits.value, (unsigned)timeout.value);
        s22_guards(S22_OK(bits) && S22_OK32(timeout));
        if (!((r.carry && r.rax == 60) || (!r.carry && !r.rax && (u32)r.result == 0x8002003cU))) s22_fail("unexpected flags timeout result");
    }
}
static void s22_getter(int kid, int compare_stub)
{
    S22_GUARDED(u64) value = S22_INIT(~0UL);
    u64 args[1] = { (u64)&value.value };
    struct s22_status r = s22_ipmi_call(0x467, kid, args, 8, S22_COOKIE, 0);
    ps4abi_record("s22", "raw getter userData 0x%lx", value.value);
    if (!s22_guards(S22_OK(value)) || !s22_require(r)) return;
    if (compare_stub) {
        u64 raw_value = value.value;
        struct s22_g32 result = S22_G32(-1);
        int *(*error_ptr)(void) = (int *(*)(void))ps4abi_resolve("__error");
        s22_stub_fn stub = (s22_stub_fn)s22_call("ipmi.getter", "ipmimgr_call");
        int rc;
        if (!stub || !error_ptr) { s22_fail("getter comparison exports unavailable"); return; }
        value.value = ~0UL; *error_ptr() = 0;
        s22_operation("resolved ipmimgr_call 467");
        ps4abi_record("s22", "before resolved stub op 467 kid %d result %p args %p cookie 0x%lx", kid, (void *)&result.value, (void *)args, S22_COOKIE);
        rc = stub(0x467, kid, &result.value, args, 8, S22_COOKIE);
        ps4abi_record("s22", "stub getter rc %d errno %d result 0x%x userData 0x%lx", rc, *error_ptr(), (unsigned)result.value, value.value);
        if (!s22_guards(S22_OK(value) && S22_OK32(result)) || rc || result.value != r.result || value.value != raw_value)
            s22_fail("raw/stub getter disagreement");
    }
}
static void s22_abi_or_error(void)
{
    if (s22.mode == S22_BAD_SIZE) {
        ps4abi_record("s22", "controlled-error 1/1 raw client create outer size 23, expected 24");
        int accepted = s22_create(0, "OpS22Echo", 23);
        if (accepted) s22_fail("wrong size unexpectedly accepted");
        s22_destroy(3, &s22.client);
        return;
    }
    if (!s22_create(0, s22.mode == S22_BAD_NAME ? "OpS22Missing" : "OpS22Echo", 24)) {
        s22_fail("raw client registration failed; no public library cleanup"); goto cleanup;
    }
    if (s22.mode == S22_ABI) s22_getter(s22.client, 1);
    else if (s22.mode == S22_BAD_NAME) {
        struct s22_g32 handshake = S22_G32((int)0xa5a5a5a5), timeout = S22_G32(100000);
        u64 args[4] = { 0, 0, (u64)&handshake.value, (u64)&timeout.value };
        struct s22_status r;
        ps4abi_record("s22", "controlled-error 1/1 missing own endpoint finite connect 100000us");
        r = s22_ipmi_call(0x400, s22.client, args, 32, S22_COOKIE, 0);
        ps4abi_record("s22", "missing-name handshake 0x%x timeout_remaining %u", (unsigned)handshake.value, (unsigned)timeout.value);
        s22_guards(S22_OK32(handshake) && S22_OK32(timeout));
        if (s22_success(r)) s22_fail("missing endpoint connect unexpectedly succeeded");
    } else {
        int old = s22.client;
        S22_GUARDED(u64) value = S22_INIT(~0UL);
        u64 args[1] = { (u64)&value.value };
        s22_destroy(3, &s22.client);
        ps4abi_record("s22", "controlled-error 1/1 stale owned KID %d (opaque)", old);
        struct s22_status r = s22_ipmi_call(0x467, old, args, 8, S22_COOKIE, 0);
        ps4abi_record("s22", "stale getter userData 0x%lx", value.value);
        s22_guards(S22_OK(value));
        if (s22_success(r)) s22_fail("stale getter unexpectedly succeeded");
        if (!s22_failed && s22_create(0, "OpS22Echo", 24))
            ps4abi_record("s22", "recreated client old %d new %d; no inferred bit layout", old, s22.client);
        else s22_fail("stale-KID recreation failed or probe aborted");
    }
cleanup:
    s22_destroy(3, &s22.client);
}
static void s22_peer_metadata(void)
{
    struct s22_g32 pid = S22_G32(-1);
    S22_GUARDED(u64) server = S22_INIT(~0UL);
    int session = __atomic_load_n(&s22.session, __ATOMIC_ACQUIRE);
    u64 args[1] = { (u64)&pid.value };
    struct s22_status r = s22_ipmi_call(0x302, session, args, 8, S22_COOKIE, 0);
    if (!s22_guards(S22_OK32(pid)) || !s22_require(r)) return;
    args[0] = (u64)&server.value;
    r = s22_ipmi_call(0x465, session, args, 8, S22_COOKIE, 0);
    ps4abi_record("s22", "peer pid %d server identity 0x%lx local server object %p; same-image only",
        pid.value, server.value, (void *)s22.server_object);
    s22_guards(S22_OK(server)); s22_require(r);
}
static void s22_cycle(void)
{
    S22_GUARDED(void *) dispatcher = S22_INIT(0);
    int rc;
    if (s22.mode != S22_LNC) {
        if (!s22_create(1, "OpS22Echo", 24)) { s22_fail("owned server registration failed; no privilege retry"); goto cleanup; }
        s22.deadline = s22_clock()+12000000;
        rc = s22_create_thread(&dispatcher.value, 0, s22_dispatcher, 0, "OpS22RawDispatch");
        ps4abi_record("s22", "dispatcher create rc 0x%x", (unsigned)rc);
        if (!S22_OK(dispatcher)) s22_halt("dispatcher thread output canary changed");
        if (!rc && !dispatcher.value) s22_halt("successful dispatcher create returned no handle");
        if (rc) { if (dispatcher.value) s22_halt("failed dispatcher create returned handle"); dispatcher.value = 0; s22_fail("dispatcher creation failed"); goto cleanup; }
    }
    if (!s22_create(0, s22.mode == S22_LNC ? "SceLncService" : "OpS22Echo", 24)) {
        s22_fail("client registration failed"); goto stop;
    }
    if (!s22_connect() || s22_failed) goto stop;
    if (s22.connected) {
        if (s22.mode != S22_LNC) s22_peer_metadata();
        if (s22_failed) goto stop;
        if (s22.mode == S22_SYNC || s22.mode == S22_ASYNC || s22.mode == S22_LNC) s22_matrix(s22.mode == S22_LNC);
        else if (s22.mode == S22_QUEUE || s22.mode == S22_FLAGS || s22.mode == S22_WAKE) s22_e4();
        if (!s22_failed) {
            /* The 8-byte block's timeout pointer is a hypothesis, bounded by
             * the process watchdog even if the kernel ignores it. */
            struct s22_g32 timeout = S22_G32(200000);
            u64 disconnect[1] = { (u64)&timeout.value };
            s22_require(s22_ipmi_call(0x310, s22.client, disconnect, 8, S22_COOKIE, 0));
            ps4abi_record("s22", "disconnect remaining %u", (unsigned)timeout.value);
            s22_guards(S22_OK32(timeout));
        }
    }
stop:
    if (s22_failed && s22.client >= 0) {
        /* No library destructor runs on any failure. This operation also has
         * the outer process deadline; failure ends the title, not the run. */
        if (!s22_success(s22_ipmi_call(0x520, s22.client, 0, 0, S22_COOKIE, 0)))
            s22_halt("owned connection termination failed");
    }
    __atomic_store_n(&s22.stop, 1, __ATOMIC_RELEASE);
    if (dispatcher.value) {
        u64 wake[3] = { 1, 0, 0 };
        if (!__atomic_load_n(&s22.dispatcher_done, __ATOMIC_ACQUIRE) &&
            !s22_success(s22_ipmi_call(0x202, s22.server, wake, 24, S22_COOKIE, 0)))
            s22_halt("dispatcher wake failed");
        s22_join(dispatcher.value);
    }
cleanup:
    ps4abi_record("s22", "raw lifecycle connects %u disconnects %u sync %u async %u receives %u KIDs client %d session %d server %d",
        s22.connects, s22.disconnects, s22.syncs, s22.asyncs, s22.receives, s22.client, s22.session, s22.server);
    /* Join precedes ALL object teardown. No live receiver can reuse handles. */
    s22_destroy(5, &s22.session); s22_destroy(3, &s22.client); s22_destroy(1, &s22.server);
}
static void s22_reset(enum s22_mode mode)
{
    s22_fill(&s22, 0, sizeof(s22));
    s22.mode = mode; s22.client = s22.server = s22.session = -1;
    __atomic_store_n(&s22_dispatch_op, "not running", __ATOMIC_RELEASE);
}
static void s22_measure(void *arg)
{
    enum s22_mode mode = (enum s22_mode)(u64)arg;
    s22_reset(mode);
    if (!s22_firmware()) { s22_fail("IPMI requires PS4 11.00"); return; }
    ps4abi_record("s22", "raw-only IPMI: no loaded Ipmi module, no hook, no public fatal create/cleanup paths; process watchdog owns unbounded calls");
    if (mode == S22_ABI || mode == S22_BAD_SIZE || mode == S22_BAD_NAME || mode == S22_STALE) s22_abi_or_error();
    else {
        s22_cycle();
        if (mode == S22_RECREATE && !s22_failed) {
            s22_flush_evidence();
            if (s22_failed) return; /* No cycle two after a failed checkpoint. */
            ps4abi_record("s22", "recreate cycle 2; prior dispatcher joined and every owned KID destroyed");
            s22_reset(mode); s22_cycle();
        }
    }
}
static int s22_run(enum s22_mode mode)
{
    const char *names[] = { "s22_ipmi", "s22_ipmi_lnc", "s22_ipmi_connect", "s22_ipmi_sync", "s22_ipmi_async",
        "s22_ipmi_handshake", "s22_ipmi_queue", "s22_ipmi_flags", "s22_ipmi_recreate", "s22_ipmi_wake",
        "s22_ipmi_err_size", "s22_ipmi_err_name", "s22_ipmi_err_kid" };
    return s22_watchdog(names[mode], s22_measure, (void *)(u64)mode);
}
#endif
