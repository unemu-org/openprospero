/* READ 11.00 ShellCore +0x6825e0, ASSUMED file profiles; t2-fs-sandbox-type.md. */
#include "sce_test.h"
static _Alignas(8) unsigned char b[0x98];
static int fails;
static void check(int ok, const char *s) {
    out(ok ? "ok   " : "FAIL "); out(s); out("\n"); fails += !ok;
}
static int query(const char *path, void *buf) {
    int f; i64 r=sc6(607,(i64)path,(i64)buf,0,0,0,0,&f);
    return f ? (int)r : 0;
}
static void poison(void) { for (unsigned i=0;i<sizeof(b);i++) b[i]=0xa5; }
static int guard(unsigned start) {
    for (unsigned i=start;i<sizeof(b);i++) if (b[i]!=0xa5) return 0;
    return 1;
}
static int denied(const char *path, int err) {
    poison(); return query(path,b)==err && guard(0);
}
int main(long *ap) {
    if (ap[0]==1) {
        check(denied("/system_ex/app/NPXS20001/eboot.bin",2),
              "607 title resolves missing path before refusal without changing reply");
        return fails!=0;
    }
    poison();
    int r=query("/system/sys/SceSysCore.elf",b);
    /* Independent measured SysCore profile, not the generated table. */
    const u64 expected[17]={0x3800000000000007UL,0x40001c0000000000UL,
        0x800000000000ff00UL,0,0,0x4000400080000000UL,
        0x8000000000000000UL,0x0800000000000000UL,0xf0000000ffff4000UL};
    int ok=!r && guard(0x88);
    for (unsigned i=0;i<17;i++) ok &= ((u64 *)b)[i]==expected[i];
    check(ok,"607 system caller receives file policy and exact 0x88-byte reply");
    poison();r=query("/system_ex/app/NPXS20001/eboot.bin",b);
    const u64 shellui[17]={0x380000000000000fUL,0x40001c0000000000UL,
        0x850000000000ff00UL,0,0,0x4000400080000000UL,
        0x8000000000000000UL,0x0400000000000001UL,0xf0000000ffff4000UL};
    ok=!r && guard(0x88);
    for (unsigned i=0;i<17;i++) ok &= ((u64 *)b)[i]==shellui[i];
    check(ok,"607 ShellUI uses ASSUMED exec file profile with measured sandbox byte one");
    poison();r=query("/tmp/fs-sandbox-link",b);
    check(!r && b[0x38]==0 && guard(0x88),"607 symlink resolves to target policy");
    check(denied("/no-fs-sandbox-file",2),"607 missing path fails without output");
    check(denied((const char *)1,14),"607 bad input pointer fails without output");
    check(query("/system/sys/SceSysCore.elf",(void *)1)==14,"607 bad output pointer is EFAULT");
    check(denied("/system",22) && denied("/dev/null",22),"607 directories and devices are refused");
    check(denied("/tmp/fs-sandbox-text",8),"607 unrelated regular files are refused");
    return fails!=0;
}
