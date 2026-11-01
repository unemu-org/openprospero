/* op-hdt.36: VM-local save records and keystone status; run in Sony jail. */
#include "freebsd_test.h"
#include <stdint.h>
#include <compat/sce/sce_sbl_srv.h>

/* The freestanding compiler lowers these larger structure copies to memcpy. */
void *memcpy(void *dst, const void *src, u64 len)
{
    unsigned char *d=dst;
    const unsigned char *s=src;
    while (len--) *d++=*s++;
    return dst;
}

static int zero(const void *v, unsigned len)
{
    const unsigned char *p=v;
    for (unsigned i=0;i<len;i++) if (p[i]) return 0;
    return 1;
}

int main(void)
{
    i64 fd=S(5,"/dev/sbl_srv",2,0);
    check(success(fd), "SBL Sony O_RDWR open succeeds");
    if (failures) return 1;
    struct { unsigned before; struct sce_sbl_save_request save; unsigned after; } b;
    b.before=0x12345678;b.after=0x87654321;
    for (unsigned i=0;i<sizeof(b.save);i++) ((unsigned char *)&b.save)[i]=0xa5;
    i64 ret=S(54,fd,SCE_SBL_SAVE_GENERATE,&b.save);
    check(!failed && ret==0 && same(b.save.record.tag,"OPSBLSK1",8) &&
        zero((unsigned char *)&b.save+0x28,132-0x28) &&
        b.before==0x12345678 && b.after==0x87654321,
        "SBL generate returns exact VM record and zero output/status");
    struct sce_sbl_save_record record=b.save.record;
    int ok=1;
    for (unsigned n=0;n<2;n++) {
        for (unsigned i=0;i<32;i++) b.save.key[i]=0x5a;
        b.save.status=-1;
        ret=S(54,fd,SCE_SBL_SAVE_CONVERT,&b.save);
        ok &= !failed && ret==0 && !b.save.status && same(&record,&b.save.record,96) &&
            same(record.key,b.save.key,32);
    }
    check(ok, "SBL two conversions of one record return the same key");
    ret=S(54,fd,SCE_SBL_SAVE_GENERATE,&b.save);
    check(!failed && ret==0 && !b.save.status && !same(record.key,b.save.record.key,32),
        "SBL two generations differ");
    b.save.record.tag[0]^=1;
    struct sce_sbl_save_request saved=b.save;
    check(error(S(54,fd,SCE_SBL_SAVE_CONVERT,&b.save),22) && same(&saved,&b.save,132),
        "SBL invalid record returns EINVAL without output changes");
    const u64 verify[]={SCE_SBL_KEYSTONE_VERIFY,SCE_SBL_KEYSTONE_VERIFY2};
    struct { unsigned before; struct sce_sbl_keystone_request k; unsigned after; } k;
    ok=1;
    for (unsigned n=0;n<2;n++) {
        k.before=0x12345678;k.after=0x87654321;
        for (unsigned i=0;i<sizeof(k.k);i++) ((unsigned char *)&k.k)[i]=(unsigned char)(i+1);
        struct sce_sbl_keystone_request original=k.k;
        ret=S(54,fd,verify[n],&k.k);
        ok &= !failed && ret==0 && !k.k.status && same(&k.k,&original,0xa4) &&
            k.before==0x12345678 && k.after==0x87654321;
    }
    check(ok, "SBL both keystone requests change only the status word");
    const u64 bad[]={0x40845301,0xc0845304,0xc0845305,0xc0207a77,
        0x40835303,0xc0835302,0xc0a74b01,0xc0a74b02,
        0xc0845303,0x40845302,0x40a84b01,0x40a84b02};
    ok=1;
    for (unsigned i=0;i<sizeof(bad)/sizeof(bad[0]);i++) {
        struct sce_sbl_keystone_request original=k.k;
        ok &= error(S(54,fd,bad[i],&k.k),25) && same(&original,&k.k,168);
    }
    check(ok, "SBL unsupported requests and altered sizes/directions return ENOTTY");
    check(error(S(3,fd,&b.save,132),19), "SBL stream read refuses with ENODEV");
    check(error(S(4,fd,&b.save,132),25), "SBL stream write refuses with ENOTTY");
    close_fd(fd);
    fd=S(5,"/dev/sbl_srv",2,0);
    b.save.record=record;
    ret=success(fd) ? S(54,fd,SCE_SBL_SAVE_CONVERT,&b.save) : -1;
    check(!failed && ret==0 && !b.save.status && same(record.key,b.save.key,32),
        "SBL original record converts after close and reopen");
    close_fd(fd);
    return failures;
}
