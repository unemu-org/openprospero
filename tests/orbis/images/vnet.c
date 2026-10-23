/* op-mol.34: real IPv6 configuration on the jail's preconfigured lo0.
 * Both native and Orbis images use syscall 54; no Sony code or runtime.
 * FreeBSD in6_var.h defines the old/current request layouts and ioctl numbers.
 * The canaries make overwriting the 128-byte legacy request observable. */
#include "freebsd_test.h"
/* Freestanding aggregate copies may lower to a library call. */
void *memcpy(void *dst, const void *src, u64 len)
{
    unsigned char *d=dst;
    const unsigned char *s=src;
    for (u64 i=0;i<len;i++) d[i]=s[i];
    return dst;
}
struct addr6 {
    unsigned char len, family;
    unsigned short port;
    unsigned int flow;
    unsigned char addr[16];
    unsigned int scope;
};
struct alias6_old {
    char name[16];
    struct addr6 addr, dst, mask;
    int flags;
    struct { i64 expire, preferred; unsigned int valid, pref; } lifetime;
};
struct alias6 { struct alias6_old old; int vhid; };
struct ifreq6 {
    char name[16];
    union { struct addr6 addr; u64 storage[34]; } data;
};
_Static_assert(sizeof(struct addr6)==28, "sockaddr_in6");
_Static_assert(sizeof(struct alias6_old)==128, "oin6_aliasreq");
_Static_assert(sizeof(struct alias6)==136, "in6_aliasreq");
_Static_assert(__builtin_offsetof(struct alias6, vhid)==128, "ifra_vhid");
_Static_assert(sizeof(struct ifreq6)==288, "in6_ifreq");

static int temporary_address(i64 fd, u64 add, void *request, struct addr6 addr)
{
    struct ifreq6 query={.name="lo0",.data={.addr=addr}};
    int ok=error(S(54,fd,0xc1206921UL,&query),49); /* SIOCGIFADDR_IN6, EADDRNOTAVAIL */
    ok &= success(S(54,fd,add,request));
    query.data.addr=addr;
    ok &= success(S(54,fd,0xc1206921UL,&query))
        && same(&query.data.addr,&addr,sizeof(addr));
    query.data.addr=addr;
    ok &= success(S(54,fd,0x81206919UL,&query)); /* SIOCDIFADDR_IN6 */
    query.data.addr=addr;
    ok &= error(S(54,fd,0xc1206921UL,&query),49);
    return ok;
}

int main(long *ap)
{
    (void)ap;
    struct alias6 request={.old={.name="lo0",
        .addr={.len=28,.family=28,.addr={[15]=1}},
        .mask={.len=28,.family=28},
        .lifetime={.valid=0xffffffff,.pref=0xffffffff}}};
    for (int i=0;i<16;i++) request.old.mask.addr[i]=255;
    struct { u64 before; struct alias6_old req; u64 after; } legacy={
        .before=0x12345678abcdef01UL,.req=request.old,.after=0xfedcba9876543210UL};
    struct alias6_old saved=legacy.req;
    i64 fd=S(97,28,2,0); /* AF_INET6, SOCK_DGRAM */
    check(success(fd) && fd>=3, "VNET IPv6 socket opens inside sony");
    if (failed || fd<3) return 1;
    int ok=success(S(54,fd,0x8080691aUL,&legacy.req)); /* OSIOCAIFADDR_IN6 */
    ok &= success(S(54,fd,0x8080691aUL,&legacy.req));
    check(ok && same(&legacy.req,&saved,sizeof(saved))
          && legacy.before==0x12345678abcdef01UL && legacy.after==0xfedcba9876543210UL,
          "VNET OSIOCAIFADDR_IN6 updates existing ::1/128 twice without overwriting input");
    ok=success(S(54,fd,0x8088691bUL,&request)); /* SIOCAIFADDR_IN6 */
    ok &= success(S(54,fd,0x8088691bUL,&request));
    check(ok && same(&request.old,&saved,sizeof(saved)) && request.vhid==0,
          "VNET SIOCAIFADDR_IN6 updates existing ::1/128 twice");
    check(error(S(54,-1,0x8080691aUL,&legacy.req),9)
          && error(S(54,-1,0x8088691bUL,&request),9),
          "VNET IPv6 configuration rejects invalid descriptors");

    /* Query absence, add, query presence, delete and query absence for each
     * layout. Reapplying ::1 alone cannot detect a success-only ioctl stub. */
    struct alias6 temporary=request;
    temporary.old.addr=(struct addr6){.len=28,.family=28,
        .addr={0x20,0x01,0x0d,0xb8,[15]=0x34}}; /* 2001:db8::34/128 */
    legacy.req=temporary.old;
    saved=legacy.req;
    check(temporary_address(fd,0x8080691aUL,&legacy.req,legacy.req.addr)
          && same(&legacy.req,&saved,sizeof(saved))
          && legacy.before==0x12345678abcdef01UL && legacy.after==0xfedcba9876543210UL,
          "VNET OSIOCAIFADDR_IN6 adds queries and removes a temporary address");
    temporary.old.addr.addr[15]=0x35;
    saved=temporary.old;
    check(temporary_address(fd,0x8088691bUL,&temporary,temporary.old.addr)
          && same(&temporary.old,&saved,sizeof(saved)) && temporary.vhid==0,
          "VNET SIOCAIFADDR_IN6 adds queries and removes a temporary address");

    /* Send real bytes through ::1, with a bounded nonblocking receive. */
    struct addr6 addr={.len=28,.family=28,.addr={[15]=1}};
    unsigned int len=sizeof(addr);
    ok=success(S(104,fd,&addr,sizeof(addr))) && success(S(32,fd,&addr,&len))
       && len==sizeof(addr) && addr.port!=0;
    ok &= C(133,fd,"v",1,0,&addr,sizeof(addr))==1 && !failed;
    struct { int fd; short events, revents; } pollfd={(int)fd,1,0};
    ok &= S(209,&pollfd,1,1000)==1 && !failed && (pollfd.revents&1);
    char byte=0;
    ok &= C(29,fd,&byte,1,0x80,0,0)==1 && !failed && byte=='v'; /* MSG_DONTWAIT */
    check(ok, "VNET IPv6 loopback transfers actual UDP bytes");
    close_fd(fd);
    return failures;
}
