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

/* READ N+54fc..5527: public -1/global, 1/eth0, 4/wlan0. Only present
 * interfaces create a socket; missing WLAN stays at native index -2.
 * Public selector 4 is unrelated to an enumerated native index of 4. */
static i64 replay_register(int selector, int *index)
{
    *index=-1;
    if (selector!=-1) {
        struct sce_net_ifinfo rows[4];
        i64 count=C(125,rows,4,0,0,0,0);
        if (failed || count<0 || count>4) return -2;
        const char *name=selector==1 ? "eth0" : "wlan0";
        *index=-2;
        for (i64 i=0;i<count;i++)
            if (same(rows[i].name,name,5)) *index=(int)rows[i].index;
        if (*index==-2) return -1;
    }
    i64 fd=C(113,"net-replay",2,12,241,0,0);
    struct sce_net_registration reg={.socket=(int)fd};
    if (fd<0 || failed) return -2;
    if (!success(C(99,*index,0x20000003,&reg,8,0,0))) {
        close_fd(fd);
        return -2;
    }
    return fd;
}

/* Authored replay of N+55ee..568f: query every callback, invoke/ack only
 * nonzero masks. This deliberately does NOT acknowledge empty polls. */
static int replay_dispatch(i64 fd, int index, i64 query, u64 *events)
{
    *events=0;
    if (fd<0) return 1;
    struct sce_net_callback b={.registration.socket=(int)fd};
    if (!success(C(99,index,0x10000002,&b,32,0,0))) return 0;
    *events=b.events;
    if (!b.events) return 1; /* READ N+5624..5627. */
    if (b.events&15) {
        unsigned int mode=~0U;
        struct driver d={.name="eth0",.command=0x40200001,.length=4,.data=&mode};
        if (!success(S(54,query,0xc028697b,&d)) || mode!=0) return 0;
    }
    b.events=0; /* Original NetCtl consumes these completion groups. */
    return success(C(99,index,0x20000005,&b,32,0,0));
}

static void callback_replay(void)
{
    const int selectors[3]={-1,1,4};
    int index[3],ok=1;
    i64 fd[3];
    for (int i=0;i<3;i++) fd[i]=replay_register(selectors[i],&index[i]);
    i64 query=C(113,"net-replay-query",2,2,0,0,0), q=S(141,"net-replay",0,0);
    ok=fd[0]>=3 && fd[1]>=3 && fd[2]==-1 && index[0]==-1 &&
        index[1]>0 && index[2]==-2 && query>=3 && q>=3;
    check(ok,"99 original callback replay registers public -1 1 4 with absent WLAN skipped");
    if (!ok) goto done;
    struct net_event ev={.ident=(u64)fd[1],.filter=-1,.flags=1};
    struct fb_time zero={0}, limit={2,0};
    struct ifreq32 flags={.name="eth0"};
    u64 events=0, seen=0;
    unsigned int before=0;
    int bad=0; /* op-c1b.42 diagnostic: source line of the first failing step */
#define STEP(e) do { int step_=(e); if (!step_ && !bad) bad=__LINE__; ok &= step_; } while (0)
    STEP(success(C(363,q,&ev,1,0,0,0)));
    /* Source dispatcher polls empty lists before a state-machine request.
     * Both callbacks remain registered; there is no ack/reset workaround. */
    for (int poll=0;poll<3;poll++)
        for (int i=0;i<3;i++) {
            STEP(replay_dispatch(fd[i],index[i],query,&events));
            seen|=events;
            STEP(events==0);
        }
    STEP(success(S(54,query,0xc0206911,&flags)));
    before=flags.flags|(unsigned int)flags.high<<16;
    flags.flags|=1;flags.high|=0x100;
    STEP(success(S(54,query,0x80206910,&flags)));
    STEP(C(363,q,0,0,&ev,1,&limit)==1 && !failed);
    STEP(replay_dispatch(fd[1],index[1],query,&events) && (events&0x20000000));
    seen|=events;
    STEP(C(363,q,0,0,&ev,1,&zero)==0 && !failed);
#undef STEP
    if (bad) {
        /* Not a check: names the failing step for op-c1b.42. */
        char line[96], *p=line;
        const char *h="netcheck-diag up-block line ";
        while (*h) *p++=*h++;
        for (int d=1000;d;d/=10) *p++='0'+bad/d%10;
        h=" flags-before 0x";
        while (*h) *p++=*h++;
        for (int s=28;s>=0;s-=4) *p++="0123456789abcdef"[before>>s&15];
        h=" events 0x";
        while (*h) *p++=*h++;
        for (int s=60;s>=0;s-=4) *p++="0123456789abcdef"[seen>>s&15];
        *p++='\n';*p=0;
        out(line);
    }
    check(ok,"99 original empty-query sequence admits UP completion without an empty ack");
    for (int i=0;i<3;i++) {
        ok &= replay_dispatch(fd[i],index[i],query,&events);
        ok &= events==0;
    }
    unsigned int snapshot=0;
    ok &= success(C(99,index[1],0x20000010,&snapshot,4,0,0));
    ok &= C(363,q,0,0,&ev,1,&limit)==1 && !failed;
    ok &= replay_dispatch(fd[1],index[1],query,&events) && (events&4);
    ok &= C(363,q,0,0,&ev,1,&zero)==0 && !failed;
    check(ok,"99 original callback sequence queries link mode and acknowledges its snapshot");
    /* Replay the callback boundary used by Disconnect's stopped result.
     * The native ioctl is the producer; no NetCtl/IPMI result is faked. */
    for (int poll=0;poll<3;poll++)
        for (int i=0;i<3;i++) {
            ok &= replay_dispatch(fd[i],index[i],query,&events);
            ok &= events==0;
        }
    flags.flags&=~1;
    ok &= success(S(54,query,0x80206910,&flags));
    ok &= C(363,q,0,0,&ev,1,&limit)==1 && !failed;
    ok &= replay_dispatch(fd[1],index[1],query,&events) && (events&0x40000000);
    ok &= replay_dispatch(fd[0],index[0],query,&events) && events==0;
    ok &= C(363,q,0,0,&ev,1,&zero)==0 && !failed;
    check(ok,"99 original callback replay exposes Disconnect DOWN completion after empty polls");
done:
    for (int i=0;i<3;i++) close_fd(fd[i]);
    close_fd(q);close_fd(query);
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
    callback_replay();
    if (failures) return failures;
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
    /* READ NPXS21006+b993..b9da, input only (not an ioctl/query). */
    struct { unsigned int before[4], policy[40], after[4]; } rpd;
    memset(&rpd,0,sizeof(rpd));
    for (int i=0;i<4;i++) rpd.before[i]=rpd.after[i]=0xa5a5a5a5;
    rpd.policy[1]=0x100;rpd.policy[2]=1;rpd.policy[9]=0x00c00000;
    ok=success(C(99,-1,0x20000012,rpd.policy,160,0,0));
    ok &= success(C(99,-1,0x20000012,rpd.policy,160,0,0));
    for (int i=0;i<40;i++)
        ok &= rpd.policy[i]==(i==1 ? 0x100U : i==2 ? 1U : i==9 ? 0x00c00000U : 0U);
    for (int i=0;i<4;i++) ok &= rpd.before[i]==0xa5a5a5a5 && rpd.after[i]==0xa5a5a5a5;
    rpd.policy[25]=0x00c00000; /* An unsourced symmetric variant. */
    ok &= error(C(99,-1,0x20000012,rpd.policy,160,0,0),45);
    rpd.policy[25]=0;
    ok &= error(C(99,-1,0x20000012,rpd.policy,159,0,0),22);
    ok &= error(C(99,list.row.index,0x20000012,rpd.policy,160,0,0),22);
    ok &= error(C(99,-1,0x20000012,(void *)1,160,0,0),14);
    /* Restore the prior sourced selector-1 shape in this isolated guest. */
    rpd.policy[9]=rpd.policy[25]=0x40000000;
    ok &= success(C(99,-1,0x20000012,rpd.policy,160,0,0));
    check(ok,"99 Remote Play bandwidth policy accepts exact input and rejects unsourced variants");
    /* OBSERVED original NPXS21010 on OpenProspero, cn1/co1 (2026-12-07),
     * not a retail measurement. All 40 input words, no output. */
    const unsigned int cloud_policy[40]={
        0,0x100,1,0,0,0,0,0,0,0x100000,
        0,0,0,0,0,0,0,0,0,0,
        0,0,0,0,0,0xf00000,0,0,0,0,
        0,0,0,0,0,0,0,0,0,0
    };
    for (int i=0;i<40;i++) rpd.policy[i]=cloud_policy[i];
    ok=success(C(99,-1,0x20000012,rpd.policy,160,0,0));
    ok &= success(C(99,-1,0x20000012,rpd.policy,160,0,0));
    ok &= same(rpd.policy,cloud_policy,sizeof(cloud_policy));
    for (int i=0;i<4;i++) ok &= rpd.before[i]==0xa5a5a5a5 && rpd.after[i]==0xa5a5a5a5;
    for (int i=0;i<40;i++) {
        rpd.policy[i]^=1;
        ok &= error(C(99,-1,0x20000012,rpd.policy,160,0,0),45);
        rpd.policy[i]^=1;
    }
    rpd.policy[25]=0x100000; /* Unsourced symmetric/mixed layouts. */
    ok &= error(C(99,-1,0x20000012,rpd.policy,160,0,0),45);
    rpd.policy[25]=0;
    ok &= error(C(99,-1,0x20000012,rpd.policy,160,0,0),45);
    rpd.policy[25]=0xf00000;
    ok &= error(C(99,-1,0x20000012,rpd.policy,159,0,0),22);
    ok &= error(C(99,-1,0x20000012,rpd.policy,161,0,0),22);
    ok &= error(C(99,list.row.index,0x20000012,rpd.policy,160,0,0),22);
    ok &= error(C(99,-1,0x20000012,(void *)1,160,0,0),14);
    ok &= same(rpd.policy,cloud_policy,sizeof(cloud_policy));
    rpd.policy[9]=rpd.policy[25]=0x40000000;
    ok &= success(C(99,-1,0x20000012,rpd.policy,160,0,0));
    check(ok,"99 Cloud bandwidth policy accepts exact input and rejects unsourced variants");
    close_fd(global);close_fd(q);close_fd(cb);close_fd(query);
    check(error(C(99,list.row.index,0x10000002,&b,32,0,0),9),"114 final close releases callback state");
    return failures;
}
