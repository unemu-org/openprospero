/* Orbis 557/558 contract checks. No Sony library or libc is needed.
 * Policy assumptions and PS4 evidence: docs/research/m3-namedobj.md.
 */
#include "sce_test.h"
#include "../../../kernel/sys/compat/sce/sce_namedobj.h"

#define NR_CREATE 557
#define NR_DELETE 558
#define NR_KQUEUE 362
#define NR_KEVENT 363
#define NR_CLOSE 6
#define ESRCH 3
#define EBADF 9
#define EFAULT 14
#define EAGAIN 35
#define ENAMETOOLONG 63
#define TYPE_MUTEX 0x101
#define TYPE_COND 0x102
#define TYPE_EQUEUE 0x107

static int fails;

static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL ");
    out(name);
    out("\n");
    if (!ok)
        fails = 1;
}

static i64 create(const char *name, u64 object, int type, int *f)
{
    return sc6(NR_CREATE, (i64)name, (i64)object, type, 0, 0, 0, f);
}

static i64 destroy(i64 id, int type, int *f)
{
    return sc6(NR_DELETE, id, type, 0, 0, 0, 0, f);
}

/* A zero-timeout wait also proves 558 did not close the descriptor. */
static i64 poll_queue(int fd, int *f)
{
    i64 timeout[2] = { 0, 0 };
    return sc6(NR_KEVENT, fd, 0, 0, 0, 0, (i64)timeout, f);
}

int main(void)
{
    static i64 ids[SCE_NAMEDOBJ_MAX];
    char name[SCE_NAMEDOBJ_NAME_MAX + 1];
    int f, ok, n, i, fd;
    i64 id, other, r;
    u64 eq, packed;

    /* An inaccessible object value must be stored without a copyin. */
    id = create("mutex", 0xffffffffffffffffUL, TYPE_MUTEX, &f);
    ok = !f && id > 0 && id <= 0xffff;
    r = destroy(id, TYPE_MUTEX, &f);
    check(ok && !f && r == 0, "namedobj create/delete round-trip");
    r = destroy(id, TYPE_MUTEX, &f);
    check(f && r == ESRCH, "namedobj double delete returns ESRCH (ASSUMED)");
    r = destroy(-1, TYPE_MUTEX, &f);
    check(f && r == ESRCH, "namedobj unknown id returns ESRCH (ASSUMED)");

    id = create("mutex", (u64)&ids, TYPE_MUTEX, &f);
    ok = !f && id > 0;
    r = destroy(id, TYPE_EQUEUE, &f);
    ok &= f && r == EINVAL;
    r = destroy(id, TYPE_MUTEX, &f);
    check(ok && !f && r == 0, "namedobj wrong type preserves the object");

    r = create((const char *)1, 0, TYPE_MUTEX, &f);
    check(f && r == EFAULT, "namedobj bad name pointer returns EFAULT");
    r = create(0, 0, TYPE_MUTEX, &f);
    check(f && r == EFAULT, "namedobj NULL name returns EFAULT");
    /* Lengths exclude NUL: exactly 32 rejected, exactly 31 accepted. */
    for (i = 0; i < 32; i++)
        name[i] = 'n';
    name[32] = 0;
    r = create(name, 0, TYPE_MUTEX, &f);
    check(f && r == ENAMETOOLONG, "namedobj 32-byte name returns ENAMETOOLONG (MEASURED)");
    name[31] = 0;
    id = create(name, 0, TYPE_MUTEX, &f);
    ok = !f && id > 0;
    r = destroy(id, TYPE_MUTEX, &f);
    check(ok && !f && r == 0, "namedobj 31-byte name fits (MEASURED)");

    id = create("same", 0, TYPE_MUTEX, &f);
    ok = !f && id > 0;
    other = create("same", 0, TYPE_MUTEX, &f);
    ok &= !f && other > 0 && other != id;
    r = destroy(id, TYPE_MUTEX, &f);
    ok &= !f && r == 0;
    r = destroy(other, TYPE_MUTEX, &f);
    check(ok && !f && r == 0, "namedobj duplicate names have independent ids (ASSUMED)");

    /* Keep an older same-type registration live across more than 65536 creates.
     * Pack/unpack as the 11.00 mutex path does, so truncation cannot hide aliasing. */
    other = create("guard", 0xfeed, TYPE_MUTEX, &f);
    ok = !f && other > 0 && other <= 0xffff;
    for (i = 0; i < 0x10001; i++) {
        id = create("churn", (u64)i, TYPE_MUTEX, &f);
        if (f || id <= 0 || id > 0xffff || id == other) {
            ok = 0;
            break;
        }
        packed = (u64)id | 0x1010000;
        r = destroy(packed & 0xffff, (int)(packed >> 16), &f);
        if (f || r != 0) {
            ok = 0;
            break;
        }
    }
    check(ok && i == 0x10001, "namedobj mutex ids survive more than 65536 creates");
    id = create("after churn", 0xbeef, TYPE_MUTEX, &f);
    ok &= !f && id > 0 && id <= 0xffff && id != other;
    packed = (u64)id | 0x1010000;
    r = destroy(packed & 0xffff, (int)(packed >> 16), &f);
    ok &= !f && r == 0;
    r = destroy(id, TYPE_MUTEX, &f);
    ok &= f && r == ESRCH;
    r = destroy(other, TYPE_MUTEX, &f);
    check(ok && !f && r == 0, "namedobj packed delete after churn preserves older object");

    n = 0;
    ok = 1;
    while (n < SCE_NAMEDOBJ_MAX) {
        r = create("many", (u64)&ids[n], n & 1 ? TYPE_COND : TYPE_MUTEX, &f);
        if (f || r <= 0 || r > 0xffff) {
            ok = 0;
            break;
        }
        /* Lowest-free policy makes this a linear uniqueness check. */
        ok &= r == n + 1;
        ids[n++] = r;
    }
    r = create("full", 0, TYPE_MUTEX, &f);
    check(ok && SCE_NAMEDOBJ_MAX == 4096 && n == 4096 && f && r == EAGAIN,
          "namedobj 4096-entry cap returns EAGAIN (MEASURED)");
    for (i = 0; i < n; i++) {
        r = destroy(ids[i], i & 1 ? TYPE_COND : TYPE_MUTEX, &f);
        ok &= !f && r == 0;
    }
    id = create("recovered", 0, TYPE_MUTEX, &f);
    ok &= !f && n > 0 && id == ids[0];
    r = destroy(id, TYPE_MUTEX, &f);
    ok &= !f && r == 0;
    r = destroy(id, TYPE_MUTEX, &f);
    check(ok && f && r == ESRCH, "namedobj freed capacity reuses lowest free id (ASSUMED)");

    fd = (int)sc6(NR_KQUEUE, 0, 0, 0, 0, 0, 0, &f);
    ok = !f && fd >= 0;
    id = create("equeue", (u64)fd, TYPE_EQUEUE, &f);
    ok &= !f && id > 0;
    eq = (u64)id << 32 | (unsigned int)fd;
    r = destroy((i64)(eq >> 32), TYPE_EQUEUE, &f);
    ok &= !f && r == 0;
    r = poll_queue((int)eq, &f);
    ok &= !f && r == 0;
    r = sc6(NR_CLOSE, (unsigned int)eq, 0, 0, 0, 0, 0, &f);
    ok &= !f && r == 0;
    r = poll_queue((int)eq, &f);
    check(ok && f && r == EBADF, "equeue kqueue plus 557 then 558 plus close");

    fd = (int)sc6(NR_KQUEUE, 0, 0, 0, 0, 0, 0, &f);
    ok = !f && fd >= 0;
    r = create((const char *)1, (u64)fd, TYPE_EQUEUE, &f);
    ok &= f && r == EFAULT;
    r = sc6(NR_CLOSE, fd, 0, 0, 0, 0, 0, &f);
    ok &= !f && r == 0;
    r = poll_queue(fd, &f);
    check(ok && f && r == EBADF, "equeue failure path closes its kqueue");

    /* The runner repeats this image; leave a full table for exit cleanup. */
    ok = 1;
    for (i = 0; i < SCE_NAMEDOBJ_MAX; i++) {
        r = create("exit", (u64)i, TYPE_MUTEX, &f);
        ok &= !f && r > 0;
    }
    check(ok, "namedobj live entries left for process exit");
    return fails;
}
