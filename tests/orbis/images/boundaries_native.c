/* op-s98.14, the FreeBSD side: what the Sony-only changes must leave alone. A plain FreeBSD
 * process (tests/orbis/build.py build_native), run as
 * `sh -c 'ulimit -s 200; exec proccontrol -m aslr -s disable ./boundaries_native $$ grow'`
 * (ASLR off, so the shared page sits where the native sysvec puts it), checks that:
 *   - MAP_STACK still makes FreeBSD's grow-down region, a 4 KiB guard below the stack;
 *   - the stack grows to RLIMIT_STACK exactly (200 KiB, not rounded to 16 KiB);
 *   - the shared page is the native one: 4 KiB, its top 4 KiB below the end of user space.
 * The helpers are boundaries.c's. */
#define NATIVE 1
#include "boundaries.c"

int main(long *ap)
{
    long argc = ap[0];
    long *p = ap + 1 + argc + 1;
    struct ent e[MAXENT];
    u64 timekeep = 0, top = 0, lo;
    int n, i, j, grow = 0, f;
    i64 ms;
    const char *d;

    if (argc >= 2)
        for (d = (const char *)ap[2]; *d >= '0' && *d <= '9'; d++)
            pid = pid * 10 + (*d - '0');
    if (argc >= 3) {
        d = (const char *)ap[3];
        grow = d[0] == 'g' && d[1] == 'r' && d[2] == 'o' && d[3] == 'w' && d[4] == 0;
    }
    while (*p)
        p++;
    for (p++; p[0] != 0; p += 2) {
        if (p[0] == AT_TIMEKEEP)
            timekeep = (u64)p[1];
        if (p[0] == AT_USRSTACKBASE)
            top = (u64)p[1];
    }
    check(top != 0 && top > 0x40000000UL, "native: AT_USRSTACKBASE gives the stack top");
    if (top == 0 || top <= 0x40000000UL)
        return fails;
    if (grow)
        *(volatile char *)(top - GROW) = 1;
    ms = sc6(NR_MMAP, 0, (i64)MSLEN, PROT_READ | PROT_WRITE, MAP_STACK, -1, 0, &f);
    check(!f, "native: mmap(0x20000, RW, MAP_STACK, fd -1) succeeds");
    n = vmmap(e);
    check(n > 0, "native: kern.proc.vmmap lists the mappings");
    dump("  native map ", e, n);

    i = n > 0 && !f ? find(e, n, (u64)ms) : -1;
    check(i >= 0 && i + 1 < n && e[i].start == (u64)ms && e[i].end == (u64)ms + 0x1000 &&
          PROT(e[i]) == 0 && e[i + 1].start == (u64)ms + 0x1000 &&
          e[i + 1].end == (u64)ms + MSLEN && PROT(e[i + 1]) == 3,
          "native: MAP_STACK is FreeBSD's: a 4 KiB guard, then 124 KiB of stack");

    i = n > 0 ? find(e, n, top - 1) : -1;
    lo = i >= 0 ? e[i].start : 0;
    for (j = i; i >= 0 && j > 0 && PROT(e[j - 1]) == PROT(e[i]) && e[j - 1].end == e[j].start; j--)
        lo = e[j - 1].start;
    if (grow)
        check(i >= 0 && e[i].end == top && lo == top - 0x32000,
              "native: the stack grows to RLIMIT_STACK exactly, 200 KiB (not rounded to 16 KiB)");

    i = n > 0 && timekeep ? find(e, n, timekeep) : -1;
    check(i >= 0 && e[i].end - e[i].start == 0x1000 && e[i].start == top &&
          (e[i].start == 0x7fffffffe000UL || e[i].start == 0x7ffffffff000UL),
          "native: the shared page is FreeBSD's, 4 KiB at the top of user space, the stack below it");
    return fails;
}
