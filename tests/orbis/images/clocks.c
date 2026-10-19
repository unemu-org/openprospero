/* op-5xv.7: Sony clock ids on 232 clock_gettime and 234 clock_getres (docs/research/
 * m1-clocks.md). The values asserted are the PS4's (tests/experiments/s06_edge.expected and
 * m1_clocks.expected); a check that rests on an assumption says so in its name.
 * Records: contracts/orbis/syscalls.toml (232, 234).
 */
#include "sce_test.h"

#define NR_CLOCK_GETTIME 232
#define NR_CLOCK_GETRES 234
#define EIO 5

static int fails;

static void check(int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL ");
    out(what);
    out("\n");
    if (!ok)
        fails = 1;
}

struct ts {
    i64 sec, nsec;
};

static int get(i64 id, struct ts *t)
{
    int f;
    i64 r = sc6(NR_CLOCK_GETTIME, id, (i64)t, 0, 0, 0, 0, &f);
    return f ? (int)r : 0;
}

static int res(i64 id, struct ts *t)
{
    int f;
    i64 r = sc6(NR_CLOCK_GETRES, id, (i64)t, 0, 0, 0, 0, &f);
    return f ? (int)r : 0;
}

static i64 ns(const struct ts *t)
{
    return t->sec * 1000000000 + t->nsec;
}

static int all_fail(const i64 *ids, int n, int err, int getres)
{
    struct ts t;
    int i, ok = 1;
    for (i = 0; i < n; i++)
        ok &= (getres ? res(ids[i], &t) : get(ids[i], &t)) == err;
    return ok;
}

static int res_is(i64 id, i64 sec, i64 nsec)
{
    struct ts t = { -1, -1 };
    return res(id, &t) == 0 && t.sec == sec && t.nsec == nsec;
}

int main(void)
{
    static const i64 work[] = { 1, 2, 5, 7, 8, 11, 12, 14 };
    static const i64 bad36[] = { 3, 6 };
    static const i64 rtc[] = { 16, 17, 18, 19 };
    static const i64 unknown[] = { 20, 21, 22, 23, 24, -2 };
    static const i64 res_bad[] = { 3, 6, 15, 16, 17, 18, 19, 20 };
    static const i64 res81[] = { 0, 4, 5, 7, 8, 9, 10, 11, 12 };
    struct ts a, b, c, d, w0, w9, w10, s13, t;
    int i, ok;

    ok = get(0, &w0) == 0 && get(9, &w9) == 0 && get(10, &w10) == 0;
    check(ok && w0.sec > 1700000000 && w9.sec > 1700000000 && w10.sec > 1700000000,
          "232 clock_gettime: ids 0, 9, 10 read the wall clock");
    ok = get(13, &s13) == 0;
    check(ok && s13.nsec == 0 && s13.sec - w0.sec >= -1 && s13.sec - w0.sec <= 1,
          "232 clock_gettime: id 13 is whole seconds of the wall clock");
    ok = get(4, &a) == 0 && get(4, &b) == 0;
    check(ok && ns(&b) >= ns(&a), "232 clock_gettime: id 4 does not go back");
    for (ok = 1, i = 0; i < 8; i++)
        ok &= get(work[i], &t) == 0;
    check(ok, "232 clock_gettime: ids 1, 2, 5, 7, 8, 11, 12, 14 work");

    /* 15: uptime minus the process's start, so 0 <= 15 <= 4 and small in a fresh process. With
     * the reads in the order 4, 15, 15, 4, a - b can only be <= d - c (time passes between
     * reads; both are the start offset plus elapsed time of opposite sign), and under TCG the
     * two stay within a loose 50 ms (the PS4: constant to well under a microsecond). */
    ok = get(4, &a) == 0 && get(15, &b) == 0 && get(15, &c) == 0 && get(4, &d) == 0;
    check(ok && ns(&b) >= 0 && ns(&b) <= ns(&a) && ns(&c) >= ns(&b) && b.sec < 60 &&
              ns(&a) - ns(&b) <= ns(&d) - ns(&c) &&
              (ns(&d) - ns(&c)) - (ns(&a) - ns(&b)) < 50000000,
          "232 clock_gettime: id 15 is the time since the process started (ASSUMED start event: fork)");

    check(all_fail(bad36, 2, EINVAL, 0), "232 clock_gettime: ids 3 and 6 fail EINVAL");
    check(all_fail(rtc, 4, EIO, 0), "232 clock_gettime: ids 16-19 fail EIO");
    check(all_fail(unknown, 6, EINVAL, 0),
          "232 clock_gettime: ids 20-24 and -2 fail EINVAL (20 works on the PS4; unused, not emulated)");

    for (ok = 1, i = 0; i < 9; i++)
        ok &= res_is(res81[i], 0, 81);
    ok &= res_is(1, 0, 1000000) && res_is(2, 0, 1000000) && res_is(13, 1, 0) &&
          res_is(14, 0, 1000) && all_fail(res_bad, 8, EINVAL, 1);
    check(ok, "234 clock_getres: the PS4's resolutions (81 ns, 1 ms, 1 s, 1000 ns) and EINVAL for 15-20");
    check(res(20, 0) == 0 && res(0, 0) == 0,
          "234 clock_getres: NULL tp succeeds before checking ids 20 and 0");
    return fails;
}
