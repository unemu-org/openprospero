/* op-5xv.8: the privileged-call policy for Sony processes (docs/research/m1-privileged.md).
 * The withheld numbers fail ENOSYS (they are UNIMPL, so nothing reaches FreeBSD's code); reboot
 * (55) is an adapter that refuses every option word with EPERM and has no path to sys_reboot
 * (b28ae4c3, docs/research/s32-m3t4-child.md), so it is safe to call here too; sysarch passes
 * only the fsbase operations. One line per
 * check. Sysctl writes through 202 are limited by the jail (op-gf6.24, jail_priv.c). Records:
 * contracts/orbis/syscalls.toml (withheld, 165, 22, 378). System mode runs at
 * the SysCore policy path in nmount_guest.sh; the privileged group runs title mode.
 */
#include "sce_test.h"

#define NR_SYSARCH 165
#define EPERM 1
#define I386_SET_IOPERM 4
#define AMD64_GET_FSBASE 128

static int fails;

static void check(int ok, const char *what)
{
    out(ok ? "ok   " : "FAIL ");
    out(what);
    out("\n");
    if (!ok)
        fails = 1;
}

/* Every number in the list fails ENOSYS with harmless arguments. */
static int all_enosys(const int *nrs, int n)
{
    int f, i, ok = 1;
    i64 r;
    for (i = 0; i < n; i++) {
        r = sc6(nrs[i], 0, 0, 0, 0, 0, 0, &f);
        ok &= f && r == ENOSYS;
    }
    return ok;
}

int main(u64 *stack)
{
    static const int kld[] = { 304, 305, 306, 307, 308, 309, 337, 444 };
    static const int mnt[] = { 21 };
    static const int sys[] = { 85, 45 };
    static const int other[] = { 390, 50, 26 };
    char **argv = (char **)(stack + 1);
    int system = stack[0] > 1 && argv[1][0] == 's';
    int f, f2;
    u64 fsbase = 0;
    struct { unsigned int start, length; int enable; } io = { 0x80, 1, 1 };
    i64 r;

    check(all_enosys(kld, 8), "withheld kld* (304-309, 337, 444) fail ENOSYS");
    check(all_enosys(mnt, 1), "withheld mount (21) fails ENOSYS");
    r = sc6(378, 0, 6, 0, 0, 0, 0, &f);
    if (system)
        check(f && r == 14, "378 nmount system profile validates the iovec pointer (EFAULT)");
    else
        check(f && r == EPERM, "378 nmount title profile fails EPERM before copying options");
    r = sc6(378, 0, 0, 0, 0, 0, 0, &f);
    if (system)
        check(f && r == EINVAL, "378 nmount system profile validates the iovec count (EINVAL)");
    else
        check(f && r == EPERM, "378 nmount title profile fails EPERM before validating count");
    r = sc6(22, 0, 0, 0, 0, 0, 0, &f);
    if (system)
        check(f && r == 14, "22 unmount system profile validates the path pointer (EFAULT)");
    else
        check(f && r == EPERM, "22 unmount title profile fails EPERM before copying path");
    r = sc6(61, 0, 0, 0, 0, 0, 0, &f);
    if (system) {
        check(f && r == EPERM, "61 chroot system profile requires process-local 600 preparation");
        r = sc6(600, (i64)"/system/sys/SceSysCore.elf", 0, 0, 0, 0, 0, &f);
        check(!f && r == 0, "600 system jail root prepares its executable for chroot");
        r = sc6(61, 0, 0, 0, 0, 0, 0, &f);
        check(f && r == 14, "61 prepared system profile delegates path validation to native chroot (EFAULT)");
    } else {
        check(f && r == EPERM, "61 chroot title profile fails EPERM before copying path");
        r = sc6(600, 1, 0, 0, 0, 0, 0, &f);
        check(f && r == EPERM, "600 title profile cannot prepare for chroot");
    }
    check(all_enosys(sys, 2), "withheld swapon, ktrace (85, 45) fail ENOSYS");
    /* RB_AUTOBOOT, then RB_HALT|RB_POWEROFF: the adapter refuses every option word. */
    r = sc6(55, 0, 0, 0, 0, 0, 0, &f);
    i64 r2 = sc6(55, 0x4008, 0, 0, 0, 0, 0, &f2);
    check(f && r == EPERM && f2 && r2 == EPERM, "55 reboot is refused EPERM for every option word");
    check(all_enosys(other, 3), "withheld kenv, setlogin, ptrace (390, 50, 26) fail ENOSYS");

    r = sc6(NR_SYSARCH, I386_SET_IOPERM, (i64)&io, 0, 0, 0, 0, &f);
    check(f && r == EPERM, "165 sysarch(I386_SET_IOPERM) fails EPERM");
    r = sc6(NR_SYSARCH, AMD64_GET_FSBASE, (i64)&fsbase, 0, 0, 0, 0, &f);
    check(!f && r == 0, "165 sysarch(AMD64_GET_FSBASE) works");
    r = sc6(NR_SYSARCH, 999, (i64)&fsbase, 0, 0, 0, 0, &f);
    check(f && r == EINVAL, "165 sysarch with an unknown operation fails EINVAL");
    return fails;
}
