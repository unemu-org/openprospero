/* F3 syscall checks for the Orbis personality, one bit per failed check in
 * the exit status (0 = all passed). Each line it writes says what it saw.
 * Records: contracts/orbis/syscalls.toml.
 */
#include "sce_test.h"

/* ENOSYS probes: numbers with no live record, called to see ENOSYS, the orbis_nosys log line
 * and orbis:::nosys. tools/contracts/contracts.py check refuses a live record on any
 * ENOSYS_PROBE_* number, and tests/orbis/run.py reads these lines for its nosys checks. */
#define ENOSYS_PROBE_INSIDE 1023
#define ENOSYS_PROBE_BEYOND 5000
#define STR_(x) #x
#define STR(x) STR_(x)

static int fails;

static void check(int bit, int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL ");
    out(what);
    out("\n");
    if (!ok)
        fails |= 1 << bit;
}

int main(void)
{
    int f;
    i64 r;
    volatile unsigned char *p;

    r = sc6(NR_WRITE, 1, (i64)"syscalls: write\n", 16, 0, 0, 0, &f);
    check(0, !f && r == 16, "write(1, 16 bytes) = 16");

    r = klog("<118>sce.f3 mdbg_service op 7 from the syscalls image\n", &f);
    check(1, !f && r == 0, "mdbg_service(7, text) = 0");

    r = sc6(NR_MDBG, 3, 0, 0, 0, 0, 0, &f);
    check(2, f && r == ENOSYS, "mdbg_service(3) fails ENOSYS");

    r = sc6(NR_MMAP, 0, 0x4000, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0, &f);
    check(3, !f && r != 0, "mmap(anon, 16 KiB, RW) succeeds");
    p = (volatile unsigned char *)r;
    if (!f) {
        p[0] = 0x5a;
        p[0x3fff] = 0xa5;
        check(4, p[0] == 0x5a && p[0x3fff] == 0xa5, "mapped memory reads back");
        r = sc6(NR_MPROTECT, (i64)p, 0x4000, PROT_READ, 0, 0, 0, &f);
        check(5, !f && r == 0, "mprotect(R) = 0");
        r = sc6(NR_MUNMAP, (i64)p, 0x4000, 0, 0, 0, 0, &f);
        check(6, !f && r == 0, "munmap = 0");
    }

    r = sc6(NR_MMAP, 0, 0x4000, PROT_READ | 0x40, MAP_ANON | MAP_PRIVATE, -1, 0, &f);
    check(7, f && r == EINVAL, "mmap(prot with unknown bit 0x40) fails EINVAL");

    r = sc6(NR_MUNMAP, 0x10000, 0, 0, 0, 0, 0, &f);
    check(8, f && r == EINVAL, "munmap(len 0) fails EINVAL");

    r = sc6(ENOSYS_PROBE_INSIDE, 0, 0, 0, 0, 0, 0, &f);
    check(9, f && r == ENOSYS,
          "syscall " STR(ENOSYS_PROBE_INSIDE) " (inside the table) fails ENOSYS");

    r = sc6(ENOSYS_PROBE_BEYOND, 0, 0, 0, 0, 0, 0, &f);
    check(10, f && r == ENOSYS,
          "syscall " STR(ENOSYS_PROBE_BEYOND) " (beyond the table) fails ENOSYS");

    return fails;
}
