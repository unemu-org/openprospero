/* Raw Orbis sandbox ABI and local policy, no Sony library required.
 * READ: 11.00 libkernel wrappers; assumptions: m3-sandbox-path.md.
 */
#include "sce_test.h"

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

static i64 word(i64 input, void *buf, u64 *len, int *f)
{
    return sc6(602, input, (i64)buf, (i64)len, 0, 0, 0, f);
}

static int filled(const unsigned char *buf, u64 begin, u64 end)
{
    u64 i;
    for (i = begin; i < end; i++)
        if (buf[i] != 0xa5)
            return 0;
    return 1;
}

int main(void)
{
    unsigned char buf[272];
    u64 lengths[3] = { 0xfeedface12345678UL, 64, 0xabcdef9876543210UL };
    static const u64 capacities[] = { 1, 64, 255, ~0UL };
    static const u64 bad[] = { 0, 1, ~0UL };
    u64 i, n;
    i64 r, page;
    int f, ok;

    /* Poison all argument registers: 585 must not dereference any of them. */
    r = sc6(585, 1, 1, 1, 1, 1, 1, &f);
    out("sandbox raw 585: rax="); hex(r); out(" carry="); hex(f); out("\n");
    check(!f && r == 0, "585 returns the unsandboxed flag in rax");

    for (i = 0; i < sizeof(buf); i++)
        buf[i] = 0xa5;
    r = word(0, buf, &lengths[1], &f);
    out("sandbox raw 602: rax="); hex(r); out(" carry="); hex(f);
    out(" len="); hex(lengths[1]); out(" first-eight=");
    for (i = 0; i < 8; i++) hex(buf[i]);
    out("\n");
    check(!f && r == 0 && lengths[1] == 64 && buf[0] == 0,
          "602 NULL word returns an empty terminated word and preserves capacity (ASSUMED)");
    check(filled(buf, 1, sizeof(buf)) && lengths[0] == 0xfeedface12345678UL &&
          lengths[2] == 0xabcdef9876543210UL,
          "602 writes one NUL and leaves buffer tail and size_t guards untouched (ASSUMED)");

    ok = 1;
    for (n = 0; n < sizeof(capacities) / sizeof(capacities[0]); n++) {
        for (i = 0; i < sizeof(buf); i++) buf[i] = 0xa5;
        lengths[1] = capacities[n];
        r = word(0, buf, &lengths[1], &f);
        ok &= !f && r == 0 && lengths[1] == capacities[n] && buf[0] == 0 &&
              filled(buf, 1, sizeof(buf));
    }
    check(ok, "602 capacities 1, 64, 255 and SIZE_MAX need only one output byte (ASSUMED)");

    for (i = 0; i < sizeof(buf); i++) buf[i] = 0xa5;
    lengths[1] = 0;
    r = word(0, buf, &lengths[1], &f);
    check(f && r == EINVAL && lengths[1] == 0 && filled(buf, 0, sizeof(buf)),
          "602 zero capacity returns EINVAL without output (ASSUMED)");
    lengths[1] = 64;
    r = word(1, buf, &lengths[1], &f);
    ok = f && r == EINVAL;
    r = word(-1, buf, &lengths[1], &f);
    check(ok && f && r == EINVAL && lengths[1] == 64 && filled(buf, 0, sizeof(buf)),
          "602 mixed setter and getter arguments return EINVAL without output (ASSUMED)");

    ok = 1;
    for (i = 0; i < sizeof(bad) / sizeof(bad[0]); i++) {
        r = word(0, buf, (u64 *)bad[i], &f);
        ok &= f && r == EFAULT && filled(buf, 0, sizeof(buf));
        r = word(0, (void *)bad[i], &lengths[1], &f);
        ok &= f && r == EFAULT && lengths[1] == 64;
    }
    check(ok, "602 invalid buffer and length pointers return EFAULT (ASSUMED)");

    page = sc6(NR_MMAP, 0, 32768, PROT_READ | PROT_WRITE,
               MAP_PRIVATE | MAP_ANON, -1, 0, &f);
    if (f) {
        check(0, "602 protected and boundary pointers (ASSUMED)");
        return fails;
    }
    ok = 1;
    r = sc6(NR_MPROTECT, page + 16384, 16384, 0, 0, 0, 0, &f);
    ok &= !f && r == 0;
    *(unsigned char *)(page + 16383) = 0xa5;
    r = word(0, (void *)(page + 16383), &lengths[1], &f);
    ok &= !f && r == 0 && *(unsigned char *)(page + 16383) == 0;
    *(u64 *)(page + 16376) = 64;
    r = word(0, buf, (u64 *)(page + 16376), &f);
    ok &= !f && r == 0 && *(u64 *)(page + 16376) == 64;
    r = word(0, buf, (u64 *)(page + 16380), &f);
    ok &= f && r == EFAULT;
    r = word(0, (void *)(page + 16384), &lengths[1], &f);
    ok &= f && r == EFAULT;
    *(u64 *)page = 64;
    r = sc6(NR_MPROTECT, page, 16384, PROT_READ, 0, 0, 0, &f);
    ok &= !f && r == 0;
    r = word(0, (void *)page, &lengths[1], &f);
    ok &= f && r == EFAULT;
    r = word(0, buf, (u64 *)page, &f);
    ok &= f && r == EFAULT && *(u64 *)page == 64;
    r = sc6(NR_MUNMAP, page, 32768, 0, 0, 0, 0, &f);
    check(ok && !f && r == 0, "602 protected and boundary pointers (ASSUMED)");
    return fails;
}
