/* op-mol.5: raw ABI from 11.00 libSceNet, our own code (ADR-000).
 * Provisional P2P init only; no P2P data-plane test or implementation. */
#include "freebsd_test.h"
#include <stdint.h>
#define __offsetof __builtin_offsetof
#include <compat/sce/sce_net.h>
/* Independent 32-byte userspace layout read at libSceNet+8227. */
struct net_event { u64 ident; short filter; unsigned short flags;
    unsigned int fflags; i64 data; void *udata; };
_Static_assert(sizeof(struct net_event)==32, "11.00 kevent stride");

struct addr4 { unsigned char len, family; unsigned short port;
    unsigned int addr; char zero[8]; };

int main(long *ap)
{
    (void)ap;
    struct { unsigned int before, seed, after; } seed={0x12345678,0,0x87654321};
    int ok=success(C(99,-1,0x14,&seed.seed,4,0,0));
    ok &= seed.before==0x12345678 && seed.after==0x87654321;
    unsigned int snapshot=seed.seed;
    ok &= error(C(99,-1,0x9999,&seed.seed,4,0,0),78) && seed.seed==snapshot;
    ok &= error(C(99,3,0x14,&seed.seed,4,0,0),78) && seed.seed==snapshot;
    check(ok && error(C(99,-1,0x14,1,4,0,0),14)
          && error(C(99,-1,0x14,&seed.seed,3,0,0),22),
          "99 netcontrol init seed writes four bytes and rejects unknown operations");

    i64 tcp=C(113,"net-tcp",2,1,0,0,0);
    i64 udp=C(113,"net-udp",2,2,0,0,0);
    i64 scratch=C(113,"SceNetInit",2,6,0,0,0);
    check(tcp>=3 && udp>=3 && scratch>=3 && !failed
          && error(C(113,1,2,1,0,0,0),14)
          && error(C(113,"x",-1,1,0,0,0),47)
          && error(C(113,"other-p2p",2,6,0,0,0),78),
          "113 socketex creates named TCP and UDP sockets and the init scratch socket");
    if (tcp<3 || udp<3 || scratch<3) return 1;
    unsigned char init[36]={0}, saved[36]={0};
    for (int i=16;i<32;i++) init[i]=saved[i]=(unsigned char)i;
    ok=success(S(54,scratch,SCE_NET_P2P_INIT,init)) && same(init,saved,sizeof(init));
    init[0]=1;
    check(ok && error(S(54,scratch,SCE_NET_P2P_INIT,init),22)
          && error(S(54,scratch,SCE_NET_P2P_INIT,1),14)
          && error(S(54,-1,SCE_NET_P2P_INIT,init),9)
          && error(S(54,tcp,SCE_NET_P2P_INIT,init),45),
          "54 P2P init accepts only the READ input layout (provisional)");
    check(success(S(114,scratch,0,0)) && error(S(114,scratch,0,0),9),
          "114 socketclose closes the init socket and rejects a stale descriptor");

    i64 queue=S(141,"net-epoll",0,0);
    struct net_event change={.ident=(u64)udp,.filter=-1,.flags=1,
                              .udata=(void *)0x12345678};
    struct { struct net_event event; u64 guard; } result={.guard=0xfeedface};
    struct fb_time zero={0};
    struct addr4 addr={16,2,0,0x0100007f,{0}};
    unsigned int len=sizeof(addr);
    ok=queue>=3 && !failed && success(S(104,udp,&addr,sizeof(addr)))
       && success(S(32,udp,&addr,&len));
    ok &= success(C(363,queue,&change,1,0,0,0));
    ok &= C(363,queue,0,0,&result.event,1,&zero)==0 && !failed;
    ok &= C(133,udp,"q",1,0,&addr,sizeof(addr))==1 && !failed;
    struct fb_time limit={1,0};
    ok &= C(363,queue,0,0,&result.event,1,&limit)==1 && !failed;
    ok &= result.event.ident==(u64)udp && result.event.filter==-1
          && result.event.udata==change.udata && result.guard==0xfeedface;
    char byte=0;
    ok &= C(29,udp,&byte,1,0x80,0,0)==1 && !failed && byte=='q'; /* DONTWAIT */
    change.flags=2;
    ok &= success(C(363,queue,&change,1,0,0,0));
    ok &= C(363,queue,0,0,&result.event,1,&zero)==0 && !failed;
    check(ok && error(S(141,1,0,0),14)
          && error(S(141,"01234567890123456789012345678901",0,0),63),
          "141 kqueueex creates the epoll queue and 363 delivers socket readiness");
    close_fd(queue); close_fd(tcp); close_fd(udp);
    check(error(S(54,-1,SCE_NET_P2P_INIT,init),9), "54 P2P init validates the descriptor");
    return failures;
}
