/* op-hdt.33: READ 11.00 ioctl, ASSUMED refusal policy. Run in Sony jail. */
#include "freebsd_test.h"
#include <stdint.h>
#include <compat/sce/sce_rng.h>
int main(void)
{
    i64 fd=S(5,"/dev/rng",0,0);
    check(success(fd), "RNG Sony O_RDONLY open succeeds");
    if (failures) return 1;
    struct { unsigned before; struct sce_rng_reply reply; unsigned after; } b;
    b.before=0x12345678;b.after=0x87654321;
    for(unsigned i=0;i<sizeof(b.reply);i++) ((unsigned char *)&b.reply)[i]=0xa5;
    i64 ret=S(54,fd,SCE_RNG_GET_RANDOM,&b.reply);
    check(!failed && ret==0 && b.reply.status==0 && b.before==0x12345678 &&
        b.after==0x87654321, "RNG 68-byte reply has zero status and intact guards");
    unsigned varied=0;
    for(unsigned i=1;i<SCE_RNG_BYTES;i++) varied |= b.reply.bytes[i]!=b.reply.bytes[0];
    struct sce_rng_reply first=b.reply;
    ret=S(54,fd,SCE_RNG_GET_RANDOM,&b.reply);
    unsigned varied2=0;
    for(unsigned i=1;i<SCE_RNG_BYTES;i++) varied2 |= b.reply.bytes[i]!=b.reply.bytes[0];
    check(!failed && ret==0 && !b.reply.status && varied && varied2 &&
        !same(first.bytes,b.reply.bytes,64), "RNG two 64-byte random outputs differ and are nonconstant");
    struct sce_rng_reply saved=b.reply;
    /* Full command fixes length at 68; pointers to inaccessible memory fault
     * in native ioctl copyout. No driver-side user pointer access. */
    check(error(S(54,fd,SCE_RNG_GET_RANDOM,0),14) &&
        error(S(54,fd,SCE_RNG_GET_RANDOM,1),14), "RNG bad output returns EFAULT");
    const u64 bad[]={0x40005302,0x40045302,0x40405302,0x40435302,0x40455302,
        0xc0445302,0x80445302,0x40445303};
    int ok=1;
    for(unsigned i=0;i<sizeof(bad)/sizeof(bad[0]);i++)
        ok &= error(S(54,fd,bad[i],&b.reply),25) && same(&saved,&b.reply,68);
    check(ok, "RNG altered sizes directions and unknown command return ENOTTY");
    check(error(S(3,fd,&b.reply,68),19), "RNG stream read refuses with ENODEV");
    close_fd(fd);
    fd=S(5,"/dev/rng",0,0);
    ret=success(fd) ? S(54,fd,SCE_RNG_GET_RANDOM,&b.reply) : -1;
    check(!failed && ret==0 && !b.reply.status, "RNG close and reopen preserve stateless query");
    close_fd(fd);
    return failures;
}
