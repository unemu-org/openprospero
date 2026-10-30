/* op-gf6.11: 532 regmgr_call, 605 workaround8849 and 612 get_proc_type_info,
 * the Sony calls a title's start path issues. 532's read-only policy is tested
 * separately in regmgr.c. Raw calls only, no Sony code. Arguments as the 11.00 callers pass
 * them (READ); measured and assumed results: docs/research/t1-start-stubs.md.
 */
#include "sce_test.h"

#define ENOENT 2
#define EFAULT 14

static int fails;

static void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL ");
    out(name);
    out("\n");
    fails |= !ok;
}

static void hex(u64 value)
{
    char text[17];
    int i;
    for (i = 0; i < 16; i++)
        text[i] = "0123456789abcdef"[(value >> (60 - 4 * i)) & 15];
    text[16] = 0;
    out(text);
}

static int poisoned(const unsigned char *p, u64 n)
{
    u64 i;
    for (i = 0; i < n; i++)
        if (p[i] != 0xa5)
            return 0;
    return 1;
}

static void poison(unsigned char *p, u64 n)
{
    u64 i;
    for (i = 0; i < n; i++)
        p[i] = 0xa5;
}

int main(void)
{
    unsigned char value[32], word[4];
    u64 info[4];
    i64 r;
    int f, ok;

    /* libkernel 0x360e0: op 0x19, id 0, value {name hash, 0, 0} of 0x10 bytes. */
    poison(value, sizeof(value));
    poison(word, sizeof(word));
    *(u64 *)value = 0x1be26343c3d71f40UL;
    r = sc6(532, 0x19, 0, (i64)word, (i64)value, 0x10, 0, &f);
    out("start_stubs raw 532: rax="); hex(r); out(" carry="); hex(f); out("\n");
    ok = !f && r == 0 && word[0] == 3 && word[1] == 2 && word[2] == 0x0d && word[3] == 0x80 && poisoned(value + 8, 24);
    poison(word, sizeof(word));
    /* libkernel 0x34e50 (sceKernelSetBackupRestoreMode): op 1, id 0x20c0000, 4 bytes. */
    poison(value, sizeof(value));
    /* Since the volatile overlay (op-hdt.8) op 1 is a real setter: a known
     * key outside the admitted overlay set answers NOTSUPPORTED 0x800d0219
     * in the result word and never touches the value buffer. */
    r = sc6(532, 1, 0x20c0000, (i64)word, (i64)value, 4, 0, &f);
    ok &= !f && r == 0 && word[0] == 0x19 && word[1] == 2 && word[2] == 0x0d && word[3] == 0x80 &&
        poisoned(value, sizeof(value));
    poison(word, sizeof(word));
    /* libkernel 0x34d80: op 0 with no buffer. */
    r = sc6(532, 0, 0, (i64)word, 0, 0, 0, &f);
    ok &= f && r == ENOENT && poisoned(word, sizeof(word));
    check(ok, "532 startup token returns PRM_REGID; an unadmitted set answers NOTSUPPORTED; op 0 retains ENOENT");
    r = sc6(532, 0x19, 0, 0, 1, 0x10, 0, &f);
    check(f && r == EFAULT, "532 invalid result pointer fails EFAULT (ASSUMED)");

    r = sc6(605, 0, 0, 0, 0, 0, 0, &f);
    ok = f && r == EINVAL;
    r = sc6(605, 0x78028a00, 0, 0, 0, 0, 0, &f);
    out("start_stubs raw 605: rax="); hex(r); out(" carry="); hex(f); out("\n");
    check(ok && f && r == EINVAL,
          "605 fails EINVAL for zero (measured) and for the start id (ASSUMED)");

    info[0] = 0x10;
    info[1] = 0xa5a5a5a5a5a5a5a5UL;
    info[2] = 0xa5a5a5a5a5a5a5a5UL;
    info[3] = 0xa5a5a5a5a5a5a5a5UL;
    r = sc6(612, (i64)info, 0, 0, 0, 0, 0, &f);
    out("start_stubs raw 612: rax="); hex(r); out(" carry="); hex(f);
    out(" info="); hex(info[0]); out(" "); hex(info[1]); out(" "); hex(info[2]); out("\n");
    ok = !f && r == 0 && info[0] == 0x10 && info[1] == 0 &&
         info[2] == 0xa5a5a5a5a5a5a5a5UL;
    info[0] = 0x40;
    info[1] = 0;
    info[2] = 0;
    r = sc6(612, (i64)info, 0, 0, 0, 0, 0, &f);
    check(ok && f && r == EINVAL && info[0] == 0x40 && info[1] == 0 && info[2] == 0,
          "612 answers size 0x10 with no flags and rejects size 0x40 (measured)");
    ok = 1;
    info[0] = 0;
    r = sc6(612, (i64)info, 0, 0, 0, 0, 0, &f);
    ok &= f && r == EINVAL && info[0] == 0;
    info[0] = 0x11;
    r = sc6(612, (i64)info, 0, 0, 0, 0, 0, &f);
    ok &= f && r == EINVAL && info[0] == 0x11;
    r = sc6(612, 0, 0, 0, 0, 0, 0, &f);
    ok &= f && r == EFAULT;
    check(ok, "612 rejects sizes 0 and 0x11 with EINVAL and NULL with EFAULT (ASSUMED)");
    return fails;
}
