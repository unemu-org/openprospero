/* S03 equeue checks (chapter 06): kqueue (362) and kevent (363) with the
 * changes libkernel 11.00 builds (docs/research/s03-equeue.md), one bit per
 * failed check in the exit status. Sony's kernel-raised filters are raised
 * through debug.sce_event_post, the stand-in for gc and dce.
 * Records: contracts/orbis/syscalls.toml.
 */
#include "sce_test.h"

#define NR_CLOSE 6
#define NR_SYSCTL 202
#define NR_KQUEUE 362
#define NR_KEVENT 363

#define EV_ADD 0x0001
#define EV_DELETE 0x0002
#define EV_ONESHOT 0x0010
#define EV_CLEAR 0x0020
#define EV_ERROR 0x4000
#define NOTE_TRIGGER 0x01000000

#define F_TIMER (-7)
#define F_USER (-11)
#define F_DISPLAY (-13)
#define F_GRAPHICS (-14)
#define F_HRTIMER (-15)

#define ENOENT 2

struct kev {
    u64 ident;
    short filter;
    unsigned short flags;
    unsigned int fflags;
    i64 data;
    u64 udata;
};

struct ts {
    i64 sec, nsec;
};

static int fails, bit;

static void check(int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL ");
    out(what);
    out("\n");
    if (!ok)
        fails |= 1 << (bit < 30 ? bit : 30);
    bit++;
}

static void set(struct kev *k, u64 ident, short filter, unsigned short flags, unsigned int fflags,
                i64 data, u64 udata)
{
    k->ident = ident;
    k->filter = filter;
    k->flags = flags;
    k->fflags = fflags;
    k->data = data;
    k->udata = udata;
}

static i64 change(int kq, struct kev *k, int *f)
{
    return sc6(NR_KEVENT, kq, (i64)k, 1, 0, 0, 0, f);
}

static i64 wait(int kq, struct kev *out_, int n, i64 nsec, int *f)
{
    struct ts t = { nsec / 1000000000, nsec % 1000000000 };
    return sc6(NR_KEVENT, kq, 0, 0, (i64)out_, n, (i64)&t, f);
}

static int oid[8];
static u64 oidlen;

static i64 post(short filter, u64 ident, i64 data, int *f)
{
    struct {
        int filter, pad;
        u64 ident;
        i64 data;
    } r = { filter, 0, ident, data };
    return sc6(NR_SYSCTL, (i64)oid, (i64)(oidlen / sizeof(int)), 0, 0, (i64)&r, sizeof(r), f);
}

/* op-mol.74: real socket readiness behind the AvSetting five-change batch.
 * -19's input is data=16/udata=123, not fflags=16/data=123.
 * Its notification source is intentionally absent in this headless model. */
static void filter19(int kq)
{
    struct kev changes[5], e[5], k;
    struct ts zero = { 0, 0 };
    unsigned char bytes[108] = { 0 }, record[48];
    int pair[2] = { -1, -1 }, f, mbus;
    i64 r;

    r = sc6(135, 1, 1, 0, (i64)pair, 0, 0, &f);
    check(!f && r == 0, "filter19 socketpair (UMD readiness stand-in)");
    mbus = (int)sc6(5, (i64)"/dev/mbus_av", 0, 0, 0, 0, 0, &f);
    check(!f && mbus >= 0, "filter19 open disconnected mbus");
    set(&changes[0], 1, -19, EV_ADD, 0, 16, 123);
    set(&changes[1], 1, F_USER, EV_ADD | EV_CLEAR, 0, 77, 88);
    set(&changes[2], pair[0], -1, EV_ADD, 0, 0, 0);
    set(&changes[3], pair[1], -1, EV_ADD, 0, 0, 0);
    set(&changes[4], mbus, -1, EV_ADD, 0, 0, 0);
    r = sc6(NR_KEVENT, kq, (i64)changes, 5, 0, 0, 0, &f);
    check(!f && r == 0, "filter19 AvSetting five-change batch installs completely");
    r = wait(kq, e, 5, 0, &f);
    check(!f && r == 1 && e[0].filter == -1 && e[0].ident == (u64)mbus,
          "filter19 initial mbus readiness without synthetic -19 notification");
    r = sc6(3, mbus, (i64)record, sizeof(record), 0, 0, 0, &f);
    check(!f && r == 48, "filter19 drain initial disconnected mbus record");
    r = sc6(4, pair[1], (i64)bytes, sizeof(bytes), 0, 0, 0, &f);
    check(!f && r == 108, "filter19 queue 108 socket bytes like r79 unread fd");
    r = wait(kq, e, 5, 0, &f);
    check(!f && r == 1 && e[0].filter == -1 && e[0].ident == (u64)pair[0] && e[0].data == 108,
          "filter19 later batch socket subscription reports queued bytes");
    r = sc6(3, pair[0], (i64)bytes, sizeof(bytes), 0, 0, 0, &f);
    check(!f && r == 108, "filter19 drain socket");
    r = sc6(4, pair[0], (i64)bytes, 36, 0, 0, 0, &f);
    check(!f && r == 36, "filter19 queue opposite socket");
    r = wait(kq, e, 5, 0, &f);
    check(!f && r == 1 && e[0].filter == -1 && e[0].ident == (u64)pair[1],
          "filter19 both socket read subscriptions installed");
    sc6(3, pair[1], (i64)bytes, 36, 0, 0, 0, &f);
    set(&k, 1, F_USER, 0, NOTE_TRIGGER, 0, 88);
    r = change(kq, &k, &f);
    check(!f && r == 0, "filter19 trigger USER sharing ident 1");
    r = wait(kq, e, 5, 0, &f);
    check(!f && r == 1 && e[0].filter == F_USER && e[0].ident == 1,
          "filter19 USER identity does not collide");
    for (int i = 0; i < 100; i++) {
        r = wait(kq, e, 5, 0, &f);
        if (f || r != 0) break;
    }
    check(!f && r == 0, "filter19 idle polls have no wake storm");
    set(&k, 1, -19, 8, 0, 16, 123); /* EV_DISABLE, original 0x48cf20 */
    r = change(kq, &k, &f);
    check(!f && r == 0, "filter19 disable existing subscription");
    r = post(-19, 1, (7LL << 49) | (1LL << 48) | 16, &f);
    check(!f && r == 0, "filter19 explicit test post while disabled");
    r = wait(kq, e, 5, 0, &f);
    check(!f && r == 0, "filter19 disabled post is not delivered");
    set(&k, 1, -19, 4, 0, 16, 123); /* EV_ENABLE */
    r = sc6(NR_KEVENT, kq, (i64)&k, 1, (i64)e, 5, (i64)&zero, &f);
    check(!f && r == 1 && e[0].filter == -19 && e[0].ident == 1 && e[0].fflags == 0 &&
              e[0].data == ((7LL << 49) | (1LL << 48) | 16) && e[0].udata == 123,
          "filter19 enable delivers exact posted data and original udata");
    r = wait(kq, e, 5, 0, &f);
    check(!f && r == 0, "filter19 posted event clears after delivery");
    for (int i = 0; i < 5; i++) changes[i].flags = EV_DELETE;
    r = sc6(NR_KEVENT, kq, (i64)changes, 5, 0, 0, 0, &f);
    check(!f && r == 0, "filter19 delete all five subscriptions");
    r = post(-19, 1, 16, &f);
    check(f && r == ENOENT, "filter19 no post after detach");
    set(&k, 1ULL << 56, -19, EV_ADD, 0, 16, 123);
    r = sc6(NR_KEVENT, kq, (i64)&k, 1, (i64)e, 1, (i64)&zero, &f);
    check(!f && r == 1 && (e[0].flags & EV_ERROR) && e[0].filter == -19 &&
              e[0].ident == (1ULL << 56) && e[0].data == EINVAL && e[0].fflags == EINVAL,
          "filter19 rejects folded-ident collision with Sony error identity");
    for (int i = 0; i < 2; i++) sc6(NR_CLOSE, pair[i], 0, 0, 0, 0, 0, &f);
    sc6(NR_CLOSE, mbus, 0, 0, 0, 0, 0, &f);
}

int main(void)
{
    static const char name[] = "debug.sce_event_post";
    int mib[2] = { 0, 3 };
    struct kev k, e[4];
    struct { i64 sec; u64 frac; } bt = { 0, 0x4189374BC6A7EFULL }; /* 1 ms as a bintime fraction */
    int f, kq;
    i64 r;

    oidlen = sizeof(oid);
    r = sc6(NR_SYSCTL, (i64)mib, 2, (i64)oid, (i64)&oidlen, (i64)name, sizeof(name) - 1, &f);
    check(!f && oidlen >= 2 * sizeof(int), "sysctl name2oid debug.sce_event_post");

    r = sc6(NR_KQUEUE, 0, 0, 0, 0, 0, 0, &f);
    kq = (int)r;
    check(!f && r >= 0, "362 kqueue (sceKernelCreateEqueue)");

    filter19(kq);

    /* User events: FreeBSD's EVFILT_USER, the changes of libkernel 0x1b470 / 0x1b5f0. */
    set(&k, 7, F_USER, EV_ADD, 0, 0, 0);
    r = change(kq, &k, &f);
    check(!f && r == 0, "363 add user event 7 (EV_ADD)");
    set(&k, 8, F_USER, EV_ADD | EV_CLEAR, 0, 0, 0);
    r = change(kq, &k, &f);
    check(!f && r == 0, "363 add edge user event 8 (EV_ADD|EV_CLEAR)");
    r = wait(kq, e, 4, 0, &f);
    check(!f && r == 0, "nothing pending before a trigger");
    set(&k, 7, F_USER, 0, NOTE_TRIGGER, 0, 0x1234);
    r = change(kq, &k, &f);
    set(&k, 8, F_USER, 0, NOTE_TRIGGER, 0, 0x5678);
    r |= change(kq, &k, &f);
    check(!f && r == 0, "trigger both with udata (sceKernelTriggerUserEvent)");
    /* Layout (op-5xv.3): the two events go into a buffer filled with 0xA5,
     * room for five; the console wrote the second at 32 and nothing past 64
     * (orbsdk abi/orbis_abi.h, kevent). */
    {
        u64 raw[20];
        unsigned char *b = (unsigned char *)raw;
        int j, clean = 1;
        for (j = 0; j < (int)sizeof(raw); j++)
            b[j] = 0xa5;
        r = wait(kq, (struct kev *)raw, 5, 0, &f);
        for (j = 64; j < (int)sizeof(raw); j++)
            clean &= b[j] == 0xa5;
        e[0] = ((struct kev *)raw)[0];
        e[1] = *(struct kev *)(b + 32);
        check(!f && r == 2 && clean && e[0].filter == F_USER && e[1].filter == F_USER &&
                  e[0].ident + e[1].ident == 15,
              "363 kevent: two events in a 160-byte buffer, the second at offset 32, nothing written from 64 on");
    }
    check(!f && r == 2 && e[0].filter == F_USER && e[1].filter == F_USER &&
              ((e[0].ident == 7 && e[0].udata == 0x1234) || (e[1].ident == 7 && e[1].udata == 0x1234)) &&
              ((e[0].ident == 8 && e[0].udata == 0x5678) || (e[1].ident == 8 && e[1].udata == 0x5678)),
          "both delivered with the trigger's udata");
    r = wait(kq, e, 4, 0, &f);
    check(!f && r == 1 && e[0].ident == 7, "level event 7 stays, edge event 8 cleared");
    set(&k, 7, F_USER, EV_DELETE, 0, 0, 0);
    r = change(kq, &k, &f);
    set(&k, 8, F_USER, EV_DELETE, 0, 0, 0);
    r |= change(kq, &k, &f);
    check(!f && r == 0, "delete user events");

    /* Timers: EVFILT_TIMER in ms (0x1af10) and Sony's -15 (0x1b020), same ident. */
    set(&k, 1, F_TIMER, EV_ADD | EV_ONESHOT, 0, 1, 0x71);
    r = change(kq, &k, &f);
    check(!f && r == 0, "add timer 1 ms, ident 1");
    set(&k, 1, F_HRTIMER, EV_ADD | EV_ONESHOT, 0, (i64)&bt, 0x72);
    r = change(kq, &k, &f);
    check(!f && r == 0, "add Sony high-resolution timer (-15, bintime), ident 1");
    e[0].filter = e[1].filter = 0;
    r = wait(kq, e, 4, 1000000000, &f);
    if (!f && r == 1) {
        i64 r2 = wait(kq, e + 1, 3, 1000000000, &f);
        r += r2;
    }
    check(!f && r == 2 &&
              ((e[0].filter == F_TIMER && e[1].filter == F_HRTIMER && e[1].udata == 0x72) ||
               (e[1].filter == F_TIMER && e[0].filter == F_HRTIMER && e[0].udata == 0x72)) &&
              e[0].ident == 1 && e[1].ident == 1,
          "both timers fire; -15 comes back as -15 with its ident and udata");

    /* Kernel-raised Sony filters: sceGnmAddEqEvent (-14, ident = data = id) and
     * sceVideoOutAddFlipEvent (-13, ident = 6 << 48 | port << 40). */
    set(&k, 0x40, F_GRAPHICS, EV_ADD, 0, 0x40, 0xabc);
    r = change(kq, &k, &f);
    check(!f && r == 0, "add graphics event 0x40 (-14)");
    set(&k, 0x6000000000000ULL, F_DISPLAY, EV_ADD, 0, 0, 0xdef);
    r = change(kq, &k, &f);
    check(!f && r == 0, "add display flip event (-13)");
    set(&k, 0x40, F_DISPLAY, EV_ADD, 0, 0, 0xd40);
    r = change(kq, &k, &f);
    check(!f && r == 0, "add display event with ident 0x40: a second knote, not the graphics one");
    r = wait(kq, e, 4, 0, &f);
    check(!f && r == 0, "nothing pending before a post");

    r = post(F_GRAPHICS, 0x40, 0x123450040LL, &f);
    check(!f && r == 0, "post graphics 0x40");
    r = wait(kq, e, 4, 0, &f);
    check(!f && r == 1 && e[0].filter == F_GRAPHICS && e[0].ident == 0x40 &&
              e[0].data == 0x123450040LL && e[0].udata == 0xabc && e[0].fflags == 0,
          "graphics event: filter -14, ident 0x40, posted data, udata");
    r = wait(kq, e, 4, 0, &f);
    check(!f && r == 0, "graphics event cleared on delivery");

    r = post(F_DISPLAY, 0x6000000000000ULL, 0x5301000 | 0x1000, &f);
    check(!f && r == 0, "post display flip");
    r = wait(kq, e, 4, 0, &f);
    check(!f && r == 1 && e[0].filter == F_DISPLAY && e[0].ident == 0x6000000000000ULL &&
              e[0].udata == 0xdef,
          "display event: filter -13, its ident and udata");

    r = post(F_GRAPHICS, 0x41, 1, &f);
    check(f && r == ENOENT, "post to an ident nobody registered fails ENOENT");

    /* Errors come back as EV_ERROR events with the Sony filter. */
    set(&k, 3, -30, EV_ADD, 0, 0, 0);
    r = sc6(NR_KEVENT, kq, (i64)&k, 1, (i64)e, 1, 0, &f);
    check(!f && r == 1 && (e[0].flags & EV_ERROR) && e[0].data == EINVAL && e[0].fflags == EINVAL &&
              e[0].filter == -30 && e[0].ident == 3,
          "unknown filter -30: EV_ERROR EINVAL, error also in fflags");
    set(&k, 3, -12, EV_ADD, 0, 0, 0);
    r = sc6(NR_KEVENT, kq, (i64)&k, 1, (i64)e, 1, 0, &f);
    check(!f && r == 1 && (e[0].flags & EV_ERROR) && e[0].data == EINVAL && e[0].filter == -12,
          "filter -12 (our host slot) is not reachable: EINVAL");

    set(&k, 0x40, F_GRAPHICS, EV_DELETE, 0, 0, 0);
    r = change(kq, &k, &f);
    check(!f && r == 0, "delete graphics event (sceGnmDeleteEqEvent)");
    r = post(F_GRAPHICS, 0x40, 1, &f);
    check(f && r == ENOENT, "post after delete fails ENOENT");

    /* Hardening (op-5xv.6): idents sce_fold() could not keep apart, and a
     * timer whose nanoseconds do not fit int64_t, fail EINVAL. */
    set(&k, 0x0100000000000040ULL, F_GRAPHICS, EV_ADD, 0, 0x40, 0);
    r = sc6(NR_KEVENT, kq, (i64)&k, 1, (i64)e, 1, 0, &f);
    check(!f && r == 1 && (e[0].flags & EV_ERROR) && e[0].data == EINVAL &&
              e[0].filter == F_GRAPHICS && e[0].ident == 0x0100000000000040ULL,
          "graphics ident with a non-zero top byte: EV_ERROR EINVAL");
    set(&k, 0x100000000ULL, F_HRTIMER, EV_ADD | EV_ONESHOT, 0, (i64)&bt, 0);
    r = sc6(NR_KEVENT, kq, (i64)&k, 1, (i64)e, 1, 0, &f);
    check(!f && r == 1 && (e[0].flags & EV_ERROR) && e[0].data == EINVAL && e[0].filter == F_HRTIMER,
          "high-resolution timer ident that is not a 32-bit int: EV_ERROR EINVAL");
    bt.sec = 0x7fffffffffffffffLL;
    set(&k, 2, F_HRTIMER, EV_ADD | EV_ONESHOT, 0, (i64)&bt, 0);
    r = sc6(NR_KEVENT, kq, (i64)&k, 1, (i64)e, 1, 0, &f);
    check(!f && r == 1 && (e[0].flags & EV_ERROR) && e[0].data == EINVAL,
          "high-resolution timer of 2^63-1 seconds: EV_ERROR EINVAL, not a wrapped value");
    bt.sec = 0;

    set(&k, 1, -19, EV_ADD, 0, 16, 123);
    r = change(kq, &k, &f);
    check(!f && r == 0, "filter19 leave a subscription for queue-close cleanup");
    r = sc6(NR_CLOSE, kq, 0, 0, 0, 0, 0, &f);
    check(!f && r == 0, "6 close (sceKernelDeleteEqueue) with knotes still on it");

    r = sc6(NR_KQUEUE, 0, 0, 0, 0, 0, 0, &f);
    kq = (int)r;
    set(&k, 0x40, F_GRAPHICS, EV_ADD, 0, 0x40, 0);
    r = change(kq, &k, &f);
    check(!f && r == 0, "a second queue; its knote is left for exit to clear");
    set(&k, 1, -19, EV_ADD, 0, 16, 123);
    r = change(kq, &k, &f);
    check(!f && r == 0, "filter19 leave a subscription for process-exit cleanup");
    return fails != 0;
}
