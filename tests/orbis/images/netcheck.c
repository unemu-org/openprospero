/* Authored S27 cable-less ABI probe; no Sony bytes. Run inside sony VNET. */
#include "freebsd_test.h"
#include <stdint.h>
#define __offsetof __builtin_offsetof
#include <compat/sce/sce_net.h>
struct net_event { u64 ident; short filter; unsigned short flags;
    unsigned int fflags; i64 data; void *udata; };
struct driver { char name[16]; u64 command, length; void *data; };
struct ifreq32 { char name[16]; unsigned short flags, high; char rest[12]; };
struct addr4 { unsigned char len, family; unsigned short port;
    unsigned int addr; char zero[8]; };
struct alias4 { char name[16]; struct addr4 addr, broadcast, mask; };
void *memset(void *p, int c, u64 n)
{
    unsigned char *b=p;
    while (n--) *b++=(unsigned char)c;
    return p;
}

int main(long *ap)
{
    /* Retain a callback across exec into a native image: no Sony process
     * may mask the network lifetime guard in this regression. */
    char **argv=(char **)(ap+1);
    if (*ap==3 && same(argv[1],"hold",5)) {
        i64 fd=C(113,"net-lifetime",2,12,241,0,0);
        if (fd<0 || failed) return 1;
        char number[24], *p=number+sizeof(number)-1;
        *p=0;
        do { *--p='0'+fd%10; fd/=10; } while(fd);
        char *args[]={"netcheck_lifetime_native","hold",p,argv[2],0};
        S(59,"/root/orbis/netcheck_lifetime_native",args,0);
        return 1;
    }
    struct { struct sce_net_ifinfo row; u64 guard; } list={.guard=0xfeedface};
    int ok=C(125,0,0,0,0,0,0)==1 && !failed;
    ok &= C(125,&list.row,1,0,0,0,0)==1 && !failed;
    ok &= same(list.row.name,"eth0",5) && list.row.index>0 && list.row.mtu==1500
        && list.guard==0xfeedface;
    ok &= error(C(125,1,1,0,0,0,0),14) && error(C(125,&list.row,1,1,0,0,0),45);
    check(ok,"125 enumerates one wired interface");
    check(error(C(113,"net-zero",2,12,0,0,0),41),
          "113 protocol zero retains EPROTOTYPE despite native wildcard lookup");
    i64 query=C(113,"ether-query",2,2,0,0,0);
    unsigned int mode=0xdeadbeef;
    struct driver d={.name="eth0",.command=0x40200001,.length=4,.data=&mode};
    ok=query>=3 && success(S(54,query,0xc028697b,&d)) && mode==0;
    d.command++;
    ok &= error(S(54,query,0xc028697b,&d),45);
    d.command--;d.data=(void *)1;
    check(ok && error(S(54,query,0xc028697b,&d),14),"54 Ethernet reports no carrier and validates nested output");

    struct { struct sce_net_dns_info info; u64 guard; } dns;
    memset(&dns,0xa5,sizeof(dns));
    dns.guard=0xfeedface;
    ok=success(C(99,-1,2,&dns.info,40,0,0));
    struct sce_net_dns_info empty={0};
    ok &= same(&dns.info,&empty,40) && dns.guard==0xfeedface;
    ok &= error(C(99,-1,2,1,40,0,0),14);
    ok &= error(C(99,-1,2,&dns.info,39,0,0),22);
    ok &= error(C(99,list.row.index,2,&dns.info,40,0,0),22);
    ok &= success(C(99,-1,0x20000002,&dns.info,40,0,0));
    dns.info.address[0]=1;
    ok &= error(C(99,-1,0x20000002,&dns.info,40,0,0),45);
    check(ok,"99 DNS getter returns no servers on the carrier-less ifnet");

    i64 cb=C(113,"net-callback",2,12,241,0,0), q=S(141,"net-callback",0,0);
    check(cb>=3 && q>=3,"113 creates the event socket and native queue");
    char byte=0;
    check(error(S(3,cb,&byte,1),45) && error(S(4,cb,&byte,1),45),
          "113 event sockets reject unsourced data-plane operations");
    struct sce_net_registration reg={.socket=(int)cb};
    ok=cb>=3 && q>=3 && success(C(99,list.row.index,0x20000003,&reg,8,0,0));
    check(ok,"99 registers the enumerated native interface index");
    i64 global=C(113,"net-global",2,12,241,0,0);
    struct sce_net_registration global_reg={.socket=(int)global};
    ok &= global>=3 && success(C(99,-1,0x20000003,&global_reg,8,0,0));
    struct net_event ev={.ident=(u64)cb,.filter=-1,.flags=1};
    struct fb_time zero={0}, limit={2,0};
    ok &= success(C(363,q,&ev,1,0,0,0));
    check(ok,"363 attaches EVFILT_READ to the callback descriptor");
    ok &= C(363,q,0,0,&ev,1,&zero)==0 && !failed;
    struct ifreq32 flags={.name="eth0"};
    ok &= success(S(54,query,0xc0206911,&flags));
    flags.flags|=1;
    flags.high|=0x100; /* READ N+1255f: wired UP requests 0x01000001. */
    ok &= success(S(54,query,0x80206910,&flags));
    ok &= C(125,&list.row,1,0,0,0,0)==1 && !failed && (list.row.flags&0x41)==0x41;
    check(ok,"54 brings the wired interface administratively up");
    ok &= C(363,q,0,0,&ev,1,&limit)==1 && !failed;
    check(ok,"363 observes an actual interface transition");
    struct sce_net_callback b={.registration=reg};
    ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0)) && (b.events&0x20000000);
    check(ok,"99 UP supplies the original worker's configuration-completion bit");
    ok &= success(C(99,list.row.index,0x20000003,&reg,8,0,0));
    ok &= error(C(99,-1,0x20000003,&reg,8,0,0),22);
    ok &= error(C(99,list.row.index,0x20000003,&global_reg,8,0,0),22);
    check(ok,"99 registration is idempotent and cannot move between wired and global indices");
    struct sce_net_callback gb={.registration=global_reg};
    ok &= success(C(99,-1,0x10000002,&gb,32,0,0)) && gb.events==0;
    check(ok,"99 interface completion does not become a global network event");
    u64 bits=b.events;
    b.events=0;
    ok &= success(C(99,list.row.index,0x20000005,&b,32,0,0));
    ok &= C(363,q,0,0,&ev,1,&zero)==0 && !failed;
    check(ok,"99 callbacks deliver actual ifnet changes through native kqueue");
    unsigned int snapshot=0;
    /* X=link snapshot is delivered to the first descriptor; Y=DOWN arrives
     * before a duplicate queries through a readable but unwritable envelope.
     * Acknowledging X must leave Y ready and available to a fresh query. */
    i64 fault_dup=S(41,cb,0,0);
    i64 page=C(477,0,16384,3,MAP_PRIVATE|MAP_ANON,-1,0);
    int mapped=page>0 && !failed;
    ok=fault_dup>=3 && mapped;
    if (mapped && fault_dup>=3) {
        struct sce_net_callback *ro=(void *)page;
        memset(ro,0,32);ro->registration.socket=(int)fault_dup;
        ok &= success(S(74,page,16384,1));
        ok &= success(C(99,list.row.index,0x20000010,&snapshot,4,0,0));
        ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0)) && b.events==4;
        flags.flags&=~1;
        ok &= success(S(54,query,0x80206910,&flags));
        ok &= error(C(99,list.row.index,0x10000002,ro,32,0,0),14);
        b.events=0;
        ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0)) && b.events==4;
        b.events=0;
        ok &= success(C(99,list.row.index,0x20000005,&b,32,0,0));
        ok &= C(363,q,0,0,&ev,1,&zero)==1 && !failed;
        ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0)) &&
            (b.events&0x40000000);
        b.events=0;
        ok &= success(C(99,list.row.index,0x20000005,&b,32,0,0));
        /* Restore UP and consume that transition for the existing cases. */
        flags.flags|=1;
        ok &= success(S(54,query,0x80206910,&flags));
        ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0));
        b.events=0;
        ok &= success(C(99,list.row.index,0x20000005,&b,32,0,0));
    }
    if (mapped) S(73,page,16384,0);
    close_fd(fault_dup);
    check(ok,"99 faulted duplicate query and older acknowledgement preserve the next event");
    ok &= success(C(99,list.row.index,0x20000010,&snapshot,4,0,0));
    ok &= C(363,q,0,0,&ev,1,&limit)==1 && !failed;
    ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0)) && (b.events&4);
    d.data=&mode;
    ok &= success(S(54,query,0xc028697b,&d)) && mode==0;
    b.events=0;
    ok &= success(C(99,list.row.index,0x20000005,&b,32,0,0));
    check(ok,"99 explicit link snapshot wakes the callback and still reports no carrier");
    flags.flags&=~1;
    ok=success(S(54,query,0x80206910,&flags));
    ok &= C(363,q,0,0,&ev,1,&limit)==1 && !failed;
    b.events=0;
    ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0));
    ok &= (b.events&0x40000000) && bits!=0;
    b.events=0;
    ok &= success(C(99,list.row.index,0x20000005,&b,32,0,0));
    reg.socket=(int)query;
    ok &= error(C(99,list.row.index,0x20000003,&reg,8,0,0),22);
    ok &= error(C(99,list.row.index,0x20000003,1,8,0,0),14);
    check(ok,"99 callback admission rejects unrelated sockets and bad pointers");

    struct alias4 address={.name="eth0",.addr={16,2,0,0x1b0200c0,{0}},
        .broadcast={16,2,0,0xff0200c0,{0}},.mask={16,2,0,0x00ffffff,{0}}};
    ok=success(S(54,query,0x8040691a,&address));
    b.events=0;
    ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0)) && (b.events&0x20000000);
    ok &= C(125,&list.row,1,0,0,0,0)==1 && !failed;
    ok &= same(list.row.inet,&address.addr.addr,4);
    memset(&dns.info,0xa5,sizeof(dns.info));
    ok &= success(C(99,-1,2,&dns.info,40,0,0)) && same(&dns.info,&empty,40);
    b.events=0;
    ok &= success(C(99,list.row.index,0x20000005,&b,32,0,0));
    struct { char name[16]; struct addr4 addr; } del={.name="eth0",.addr=address.addr};
    ok &= success(S(54,query,0x80206919,&del));
    ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0)) && (b.events&0x40000000);
    b.events=0;
    ok &= success(C(99,list.row.index,0x20000005,&b,32,0,0));
    check(ok,"99 actual IPv4 address addition and deletion reach callbacks and enumeration");

    i64 duplicate=S(41,cb,0,0);
    ok=duplicate>=3 && success(S(114,cb,0,0));
    b.registration.socket=(int)duplicate;
    ok &= success(C(99,list.row.index,0x10000002,&b,32,0,0));
    check(ok,"114 dup retains callback state until the last descriptor closes");
    cb=duplicate;

    unsigned int policy[40]={0};
    policy[1]=0x100;policy[2]=16;policy[9]=0x10000;policy[25]=0x40000;
    ok=success(C(99,-1,0x20000012,policy,160,0,0));
    unsigned int defaults[8]={16,4};
    ok &= success(C(99,-1,0x20000025,defaults,32,0,0));
    u64 traffic[8]={0xffff00};
    ok &= success(C(99,-1,0x10000028,traffic,64,0,0)) && !traffic[2] && !traffic[3];
    policy[3]=1;
    ok &= error(C(99,-1,0x20000012,policy,160,0,0),45);
    ok &= error(C(99,-1,0x20000012,policy,159,0,0),22);
    check(ok,"99 reached bandwidth controls preserve cable-less counters and reject unknown layouts");
    close_fd(global);close_fd(q);close_fd(cb);close_fd(query);
    check(error(C(99,list.row.index,0x10000002,&b,32,0,0),9),"114 final close releases callback state");
    return failures;
}
