/* op-mol.12: our own raw ABI probes, no Sony code. All threads stay alive
 * until the runner snapshots procstat -t and releases stdin. */
#include "sce_test.h"

struct rtprio { unsigned short type, prio; };
struct thr_param {
    void (*entry)(void *);
    void *arg, *stack;
    u64 stack_size;
    void *tls;
    u64 tls_size;
    volatile i64 *child_tid, *parent_tid;
    int flags;
    struct rtprio *rtp;
    void *spare[3];
};
struct timespec { i64 sec, nsec; };
_Static_assert(sizeof(struct thr_param) == 104, "Orbis thr_param size");
_Static_assert(__builtin_offsetof(struct thr_param, spare) == 80, "name in spare[0]");

static unsigned char stacks[12][32768] __attribute__((aligned(16384)));
static const unsigned short priorities[] = {256, 500, 680, 700, 767};
static char names[][12] = {
    "OpFIFO256", "OpFIFO500", "OpFIFO680", "OpFIFO700", "OpFIFO767",
    "OpRR256", "OpRR500", "OpRR680", "OpRR700", "OpRR767",
    "OpInherit", "OpNoTID"
};
static struct child_state {
    volatile i64 tid, parent_tid, done;
    struct rtprio expected;
    int ready, release, ok, returned;
} children[12];
static int failures;

static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) failures++;
}

static int call_ok(i64 nr, i64 a, i64 b, i64 c)
{
    int f;
    i64 r = sc6(nr, a, b, c, 0, 0, 0, &f);
    return !f && r == 0;
}

static int call_error(i64 nr, i64 a, i64 b, i64 c, int error)
{
    int f;
    i64 r = sc6(nr, a, b, c, 0, 0, 0, &f);
    return f && r == error;
}

static void pause_ms(void)
{
    struct timespec ts = {0, 1000000};
    call_ok(240, (i64)&ts, 0, 0);
}

static int ready(struct child_state *s)
{
    for (int i = 0; i < 3000; i++) {
        if (__atomic_load_n(&s->ready, __ATOMIC_ACQUIRE)) return 1;
        pause_ms();
    }
    return 0;
}

static void child(void *arg)
{
    struct child_state *s = arg;
    struct rtprio got = {0};
    i64 self = 0;
    /* Let ULE adjust native priority before checking Sony policy readback. */
    for (int i = 0; i < 4; i++) pause_ms();
    s->ok = call_ok(432, (i64)&self, 0, 0) && self > 0 &&
        call_ok(466, 0, 0, (i64)&got) &&
        got.type == s->expected.type && got.prio == s->expected.prio;
    s->tid = self;
    __atomic_store_n(&s->ready, 1, __ATOMIC_RELEASE);
    while (!__atomic_load_n(&s->release, __ATOMIC_ACQUIRE)) pause_ms();
    call_ok(431, (i64)&s->done, 0, 0);
    __atomic_store_n(&s->returned, 1, __ATOMIC_RELEASE);
    for (;;) pause_ms();
}

static int create(int index, struct rtprio *rtp, int tids)
{
    struct child_state *s = &children[index];
    struct thr_param param = {
        .entry = child, .arg = s, .stack = stacks[index],
        .stack_size = sizeof(stacks[index]), .rtp = rtp,
        .spare = {names[index], 0, 0}
    };
    if (tids) {
        param.child_tid = &s->tid;
        param.parent_tid = &s->parent_tid;
    }
    if (!call_ok(455, (i64)&param, sizeof(param), 0)) return 0;
    return ready(s) && s->ok && (!tids || s->parent_tid == s->tid);
}

int main(long *ap)
{
    (void)ap;
    int created = 1, readback = 1, bad = 1;
    struct rtprio rtp = {10, 700}, got;
    struct thr_param invalid = {.entry = child, .stack = stacks[0],
        .stack_size = sizeof(stacks[0]), .rtp = &rtp};

    /* Raw out-of-domain realtime requests keep native privilege errors in
     * a jail. libkernel's attribute setter rejects 255/768 with EINVAL
     * before syscall 455; this raw probe does not pretend to test that API. */
    for (int type = 2; type <= 10; type += 8) {
        static const unsigned short outside[] = {0, 31, 255, 768, 1000, 65535};
        for (unsigned i = 0; i < sizeof(outside)/sizeof(outside[0]); i++) {
            rtp.type = type; rtp.prio = outside[i];
            bad &= call_error(455, (i64)&invalid, sizeof(invalid), 0, 1);
            bad &= call_error(466, 1, 0, (i64)&rtp, 1);
        }
    }
    rtp.type = 4; rtp.prio = 0;
    bad &= call_error(455, (i64)&invalid, sizeof(invalid), 0, EINVAL);
    rtp.type = 123;
    bad &= call_error(455, (i64)&invalid, sizeof(invalid), 0, EINVAL);
    bad &= call_error(466, 1, 0, (i64)&rtp, EINVAL);
    invalid.rtp = (struct rtprio *)1;
    bad &= call_error(455, (i64)&invalid, sizeof(invalid), 0, 14);
    bad &= call_error(466, 1, 0, 1, 14) && call_error(466, 0, 0, 1, 14);
    bad &= call_error(455, (i64)&invalid, -1, 0, EINVAL);
    bad &= call_error(455, (i64)&invalid, sizeof(invalid)+1, 0, EINVAL);
    bad &= call_error(455, 1, sizeof(invalid), 0, 14);
    bad &= call_error(466, 99, 0, 0, EINVAL);
    bad &= call_error(466, 0, -1, (i64)&got, 3);
    check(bad, "Sony priority boundaries retain native raw ABI errors in the jail");

    for (int i = 0; i < 10; i++) {
        rtp.type = i < 5 ? 10 : 2;
        rtp.prio = priorities[i % 5];
        children[i].expected = rtp;
        created &= create(i, &rtp, 1);
        got.type = got.prio = 0;
        readback &= children[i].ready && children[i].ok &&
            call_ok(466, 0, children[i].tid, (i64)&got) &&
            got.type == rtp.type && got.prio == rtp.prio;
        rtp.type = i < 5 ? 2 : 10; rtp.prio = 300;
        readback &= children[i].ready &&
            call_ok(466, 1, children[i].tid, (i64)&rtp) &&
            call_ok(466, 0, children[i].tid, (i64)&got) &&
            got.type == rtp.type && got.prio == 300;
    }
    check(created, "455 Sony FIFO and RR threads run at all requested priorities");
    check(readback, "466 set and lookup round trip Sony class and priority");

    rtp.type = 10; rtp.prio = 700;
    int inherit = call_ok(466, 1, 0, (i64)&rtp);
    for (int i = 0; i < 4; i++) pause_ms();
    children[10].expected = children[11].expected = rtp;
    inherit &= create(10, 0, 1);
    inherit &= create(11, 0, 0);
    check(inherit, "Sony scheduling readback is inherited without requiring user TID pointers");
    rtp.type = 3; rtp.prio = 0;
    int normal = call_ok(466, 1, 0, (i64)&rtp) &&
        call_ok(466, 0, 0, (i64)&got) && got.type == 3;
    rtp.prio = 768;
    normal &= call_error(466, 1, 0, (i64)&rtp, EINVAL);
    check(normal, "normal priority resets Sony readback and retains native range checks");

    out("thr-prio: ready\n");
    char release = 0;
    int f;
    i64 n = sc6(3, 0, (i64)&release, 1, 0, 0, 0, &f);
    check(!f && n == 1 && release == 'G', "runner releases threads after procstat snapshot");
    int exited = 1;
    for (int i = 0; i < 12; i++) {
        struct child_state *s = &children[i];
        if (!s->ready) { exited = 0; continue; }
        __atomic_store_n(&s->release, 1, __ATOMIC_RELEASE);
        int gone = 0;
        for (int j = 0; j < 3000; j++) {
            if (call_error(433, s->tid, 0, 0, 3)) { gone = 1; break; }
            pause_ms();
        }
        exited &= gone && s->done == 1 && !s->returned;
    }
    check(exited, "Sony priority threads exit and release their TIDs");
    out("thr-prio: done\n");
    return failures != 0;
}
