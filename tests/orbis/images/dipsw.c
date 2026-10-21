/* op-gf6.12: /dev/dipsw as a title's start path reads it, inside the jail.
 * Raw calls only, no Sony code. Commands and payloads as the 11.00 callers
 * build them (READ); the values are a retail console's, ASSUMED until
 * measured: docs/research/t1-dipsw.md.
 */
#include "sce_test.h"

#define NR_OPEN 5
#define NR_CLOSE 6
#define NR_IOCTL 54
#define O_RDONLY 0
#define O_RDWR 2
#define EFAULT 14
#define ENOTTY 25

#define CHECK 0xc0088803UL
#define DEVMODE 0x40048806UL
#define VALUE7 0x40048807UL
#define VALUE8 0x40088808UL
#define VALUE9 0x40088809UL
#define SWITCHES 0x8010880aUL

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

static i64 ioctl(i64 fd, u64 cmd, void *arg, int *f)
{
    return sc6(NR_IOCTL, fd, cmd, (i64)arg, 0, 0, 0, f);
}

static i64 dev_open(int flags, int *f)
{
    return sc6(NR_OPEN, (i64)"/dev/dipsw", flags, 0, 0, 0, 0, f);
}

static void dev_close(i64 fd)
{
    int f;
    sc6(NR_CLOSE, fd, 0, 0, 0, 0, 0, &f);
}

/* One switch through 0xc0088803 the way libSceDipsw 0x43d-0x46c builds it:
 * qword 0, then the index as a word; the answer is the dword at +4. */
static int switch_off(i64 fd, unsigned index)
{
    u64 arg = 0xa5a5a5a500000000UL | index;
    int f;
    i64 r = ioctl(fd, CHECK, &arg, &f);
    if (f || r != 0 || (arg & 0xffffffffUL) != index || (arg >> 32) != 0) {
        out("dipsw check "); hex(index); out(": rax="); hex(r); out(" arg="); hex(arg);
        out("\n");
        return 0;
    }
    return 1;
}

int main(void)
{
    unsigned char bitmap[48];
    unsigned i, index[] = {0, 2, 0x18, 0x1e, 0x61, 0xff};
    u64 arg[2], value;
    unsigned syscore[] = {0x20008800, 0x80028801, 0x80028802, 0x80108804, 0x80108805};
    i64 fd, rd, r;
    int f, ok;

    fd = dev_open(O_RDWR, &f);
    ok = !f;
    rd = dev_open(O_RDONLY, &f);
    out("dipsw open: rdwr="); hex(fd); out(" rdonly="); hex(rd); out("\n");
    check(ok && !f, "dipsw opens O_RDWR (libSceDipsw) and O_RDONLY (libkernel)");
    if (fails)
        return 1;

    value = 0xa5a5a5a5a5a5a5a5UL;
    r = ioctl(rd, DEVMODE, &value, &f);
    ok = !f && r == 0 && value == 0xa5a5a5a500000000UL;
    value = 0xa5a5a5a5a5a5a5a5UL;
    r = ioctl(rd, VALUE7, &value, &f);
    ok &= !f && r == 0 && value == 0xa5a5a5a500000000UL;
    check(ok, "dipsw 0x40048806 development mode and 0x40048807 read 0 (retail ASSUMED)");

    ok = 1;
    for (i = 0; i < 2; i++) {
        arg[0] = 0xa5a5a5a5a5a5a5a5UL;
        arg[1] = 0xa5a5a5a5a5a5a5a5UL;
        r = ioctl(rd, i ? VALUE9 : VALUE8, arg, &f);
        ok &= !f && r == 0 && arg[0] == 0 && arg[1] == 0xa5a5a5a5a5a5a5a5UL;
    }
    check(ok, "dipsw 0x40088808 and 0x40088809 read two zero dwords (retail ASSUMED)");

    ok = 1;
    for (i = 0; i < sizeof(index) / sizeof(index[0]); i++)
        ok &= switch_off(fd, index[i]);
    check(ok, "dipsw 0xc0088803 reports switches 0, 2, 0x18, 0x1e, 0x61 and 0xff off"
              " (retail ASSUMED)");
    arg[0] = 0x100;
    r = ioctl(fd, CHECK, arg, &f);
    check(f && r == EINVAL && arg[0] == 0x100,
          "dipsw 0xc0088803 rejects switch 0x100 with EINVAL (ASSUMED)");

    for (i = 0; i < sizeof(bitmap); i++)
        bitmap[i] = 0xa5;
    arg[0] = (u64)bitmap;
    arg[1] = 32;
    r = ioctl(fd, SWITCHES, arg, &f);
    ok = !f && r == 0;
    for (i = 0; i < sizeof(bitmap); i++)
        ok &= bitmap[i] == (i < 32 ? 0 : 0xa5);
    check(ok, "dipsw 0x8010880a copies out a 32-byte bitmap of zeros (retail ASSUMED)");
    for (i = 0; i < sizeof(bitmap); i++)
        bitmap[i] = 0xa5;
    arg[1] = 16;
    r = ioctl(fd, SWITCHES, arg, &f);
    ok = f && r == EINVAL && bitmap[0] == 0xa5;
    arg[0] = 1;
    arg[1] = 32;
    r = ioctl(fd, SWITCHES, arg, &f);
    check(ok && f && r == EFAULT,
          "dipsw 0x8010880a rejects other sizes with EINVAL and a bad buffer with EFAULT");

    ok = 1;
    for (i = 0; i < sizeof(syscore) / sizeof(syscore[0]); i++) {
        arg[0] = arg[1] = 0;
        r = ioctl(fd, syscore[i], arg, &f);
        ok &= f && r == ENOTTY;
    }
    value = 0;
    r = ioctl(fd, 0x4004ff01UL, &value, &f);
    check(ok && f && r == ENOTTY,
          "dipsw SysCore-only and unknown commands fail ENOTTY");

    dev_close(fd);
    dev_close(rd);
    return fails;
}
