/* Retail boundaries + explicit native accounting/timezone policies; T3. */
#include "sce_test.h"
#include "memory_expect.h"
#define P 0xa5a5a5a5a5a5a5a5UL
static int fails;
static void check(int ok, const char *what)
{ out(ok ? "ok   " : "FAIL "); out(what); out("\n"); fails += !ok; }
static int call(i64 nr, i64 a, i64 b, i64 c, i64 d, i64 e)
{ int f; i64 r=sc6(nr,a,b,c,d,e,0,&f);return f ? (int)r : 0; }
static int same(const char *a,const char *b)
{ while (*a && *a==*b) { a++; b++; }return *a==*b; }
struct slot { u64 pre, value, tail, post; };
static struct slot slot(void) { return (struct slot){P,P,P,P}; }
static int intact(struct slot *s) { return s->pre==P && s->tail==P && s->post==P; }
struct timeinfo { u64 pre; i64 transition; int base, dst; u64 tail[2], post; };
static int convert(int nr, i64 s, int hint, struct slot *v, struct timeinfo *i, struct slot *o)
{
    *v=slot();*o=slot();
    *i=(struct timeinfo){P,-1,0x5a5a5a5a,0x5a5a5a5a,{P,P},P};
    return nr==638 ? call(nr,s,(i64)&v->value,(i64)&i->transition,(i64)&o->value,0) :
        call(nr,s,hint,(i64)&v->value,(i64)&i->transition,(i64)&o->value);
}
/* Run under the existing system-profile fixture path for native chroot
 * authorization. The installer child execs first, then moves its root; its
 * jail stays the same and publishes a new table for the waiting parent. */
static int lifetime(char *mode)
{
    const char *source="/system/sys/SceSysCore.elf";
    struct { i64 transition; int standard,daylight; } record={0,7200,0};
    struct slot v,o;
    struct timeinfo i;
    int f;
    if(mode[0]=='c') {
        if(convert(638,0,-1,&v,&i,&o) || v.value!=7200) return 70;
        if(call(600,(i64)source,0,0,0,0) || call(61,(i64)"/tmp",0,0,0,0)) return 71;
        if(convert(638,0,-1,&v,&i,&o) || v.value!=7200) return 72;
        record.standard=1234;record.daylight=56;
        return call(636,(i64)&record,1,0,0,0)!=0;
    }
    int ok=!call(636,(i64)&record,1,0,0,0);
    i64 child=sc6(2,0,0,0,0,0,0,&f);
    ok &= !f;
    if(!f && !child) {
        const char *args[]={source,"chroot",0};
        const char *env[]={0};
        sc6(59,(i64)source,(i64)args,(i64)env,0,0,0,&f);
        sys_exit(73);
    }
    if(!f && child>0) {
        int status=-1;
        i64 waited=sc6(7,child,(i64)&status,0,0,0,0,&f);
        ok &= !f && waited==child && !status &&
            !convert(638,0,-1,&v,&i,&o) && v.value==1290 && i.base==1234 && i.dst==56;
    }
    check(ok,"timezone jail state survives exec inner chroot and installer exit");
    return fails!=0;
}
int main(long *stack)

{
    char **argv=(char **)(stack+1);
    int system=*stack>1;
    check(memory_profile_matches(system), "service syscalls memory profile matches invocation mode");
    if(system)return lifetime(argv[1]);
    int f, ok=1;
    i64 pid=sc6(20,0,0,0,0,0,0,&f),tid=0;
    char name[128];
    for (unsigned n=0;n<sizeof name;n++)name[n]=(char)0xa5;
    ok &= !call(616,pid,(i64)name,0,0,0) && same(name,"service_syscalls");
    u64 end=0;
    while (end<sizeof name && name[end])end++;
    ok &= end<sizeof name;
    end++;
    for (u64 n=end;n<sizeof name;n++)ok &= (unsigned char)name[n]==0xa5;
    ok &= !call(616,pid,(i64)name,1,0,0) && same(name,"service_syscalls");
    ok &= !call(432,(i64)&tid,0,0,0,0);
    ok &= !call(464,tid,(i64)"service-thread",0,0,0);
    for (unsigned n=0;n<sizeof name;n++)name[n]=(char)0xa5;
    ok &= !call(616,tid,(i64)name,1,0,0) && same(name,"service-thread");
    end=0;
    while (end<sizeof name && name[end])end++;
    ok &= end<sizeof name;
    end++;
    for (u64 n=end;n<sizeof name;n++)ok &= (unsigned char)name[n]==0xa5;
    check(ok,"616 names copy only the string and NUL and ignore the third register");
    check(call(616,pid,0,0,0,0)==14 && call(616,tid,0,0,0,0)==14,
          "616 NULL outputs are EFAULT for own process and thread");
    check(call(616,0,(i64)name,0,0,0)==3 && call(616,-1,(i64)name,0,0,0)==3,
          "616 special IDs are ESRCH ASSUMED");

    struct slot a=slot(),b=slot();
    ok=!call(615,pid,(i64)&a.value,(i64)&b.value,0,0) && intact(&a) && intact(&b) &&
        a.value>0 && b.value>=a.value;
    u64 total=b.value;
    b=slot();ok &= call(615,pid,0,(i64)&b.value,0,0)==14 && b.value==P;
    a=slot();ok &= call(615,pid,(i64)&a.value,0,0,0)==14 && a.value!=P && intact(&a);
    ok &= call(615,pid,0,0,0,0)==14;
    i64 map=sc6(477,0,65536,3,MAP_PRIVATE|MAP_ANON,-1,0,&f);
    if (!f) {
        volatile char *m=(void *)map;
        for (unsigned n=0;n<65536;n+=4096)m[n]=1;
        ok &= !call(615,pid,(i64)&a.value,(i64)&b.value,0,0) && b.value>=total+4;
        ok &= !call(73,map,65536,0,0,0);
    } else ok=0;
    check(ok,"615 counts use sequential 64-bit outputs in Sony frames");

    /* Hand-authored records cover only the intervals observed in the saved
     * zone-37 retail log. ShellCore supplies real history via 636 in service
     * boots; this fixture tests the existing record boundary directly. */
    struct record { i64 transition; int standard, daylight; };
    const struct record zone[]={
        {-37242000,3600,0},{1698541200,0,0},{1711846800,0,3600}
    };
    struct slot v,o;
    struct timeinfo i;
    ok=!call(636,(i64)zone,3,0,0,0);
    struct record bad[]={{100,0,0},{100,1,0}};
    ok &= call(636,(i64)bad,2,0,0,0)==22;
    ok &= call(636,(i64)zone,0,0,0,0)==22;
    ok &= call(636,(i64)zone,1025,0,0,0)==22;
    ok &= call(636,0,3,0,0,0)==14;
    ok &= call(636,1,3,0,0,0)==14;
    bad[1]=(struct record){0x7fffffffffffffffL,1,0};
    ok &= call(636,(i64)bad,2,0,0,0)==84; /* FreeBSD EOVERFLOW */
    ok &= !convert(638,1720051200,-1,&v,&i,&o) && v.value==1720054800;
    check(ok,"636 installs validated jail timezone state atomically");
    ok=!convert(638,1704067200,-1,&v,&i,&o) && v.value==1704067200 &&
        i.transition==1698541200 && i.base==0 && i.dst==0 &&
        i.tail[0]==P && i.tail[1]==P && i.pre==P && i.post==P &&
        intact(&v) && intact(&o) && (o.value>>32)==0xa5a5a5a5;
    ok &= !convert(638,1720051200,-1,&v,&i,&o) &&
        v.value==1720054800 && i.transition==1711846800 && i.base==0 && i.dst==3600 &&
        i.tail[0]==P && i.tail[1]==P;
    check(ok,"638 converts UTC using installed records and preserves output tails");
    ok=1;
    for(int hint=-1;hint<=1;hint++) {
        ok &= !convert(639,1704067200,hint,&v,&i,&o) && v.value==1704067200 &&
            i.transition==1698541200 && i.base==0 && i.dst==0;
        /* The separate word is current-total minus returned standard,
         * ASSUMED outside the measured summer-current record. */
        ok &= !convert(639,1720051200,hint,&v,&i,&o) && v.value==1720047600 &&
            i.transition==1711846800 && i.dst==3600 && i.tail[0]==P && i.tail[1]==P &&
            intact(&v) && intact(&o);
    }
    for (int mask=0;mask<8;mask++) {
        ok &= !call(638,0,mask&1?(i64)&v.value:0,mask&2?(i64)&i.transition:0,
                    mask&4?(i64)&o.value:0,0);
        ok &= !call(639,0,-1,mask&1?(i64)&v.value:0,mask&2?(i64)&i.transition:0,
                    mask&4?(i64)&o.value:0);
    }
    check(ok,"639 converts local seconds with optional outputs and DST transitions");
    check(call(638,0,1,0,0,0)==14 && call(639,0,-1,0,1,0)==14 &&
          call(638,0,0,0,1,0)==14,"time conversion invalid non-NULL outputs are EFAULT ASSUMED");
    check(call(639,0,-2,0,0,0)==22,"639 unsupported hints are EINVAL ASSUMED");
    const struct record fixed={(-0x7fffffffffffffffL-1),-18000,0};
    ok=!call(636,(i64)&fixed,1,0,0,0) &&
        !convert(638,0,-1,&v,&i,&o) && (i64)v.value==-18000 && i.base==-18000 && !i.dst &&
        !convert(639,0,-1,&v,&i,&o) && v.value==18000 && (unsigned)o.value==0;
    check(ok,"636 fixed offset accepts one baseline record without transitions");
    /* Install in a short-lived child. The parent's next query must see its
     * jail's replacement after the installer has exited. */
    i64 child=sc6(2,0,0,0,0,0,0,&f);
    ok=!f;
    if(!f && !child) {
        const struct record next={0,7200,0};
        sys_exit(call(636,(i64)&next,1,0,0,0)!=0);
    }
    if(!f && child>0) {
        int status=-1;
        i64 waited=sc6(7,child,(i64)&status,0,0,0,0,&f);
        ok &= !f && waited==child && !status &&
            !convert(638,0,-1,&v,&i,&o) && v.value==7200 && i.base==7200;
    }
    check(ok,"timezone installation survives the installing process exit");
    check(!fails,"service syscalls complete");
    return fails!=0;
}
