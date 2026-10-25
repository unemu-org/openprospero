/* Native root is refused on all four AV devices, including in the jail. */
#include "sce_test.h"
int main(long *ap)
{
    if (ap[0]==4) {
        const char *text=(const char *)ap[3];int fd=0,f,ok=1;
        if (!*text) return 1;
        for (;*text;text++) {
            if (*text<'0' || *text>'9' || fd>(0x7fffffff-(*text-'0'))/10) return 1;
            fd=fd*10+*text-'0';
        }
        unsigned result=0xa5a5a5a5;unsigned long ptr=(unsigned long)&result;
        i64 r=sc6(54,fd,0xc0089a29,(i64)&ptr,0,0,0,&f);ok &= f && r==1 && result==0xa5a5a5a5;
        char byte;r=sc6(3,fd,(i64)&byte,1,0,0,0,&f);ok &= f && r==1;
        r=sc6(4,fd,(i64)&byte,1,0,0,0,&f);ok &= f && r==1;
        r=sc6(477,0,4096,1,1,fd,0,&f);ok &= f && r==1;
        i64 q=sc6(362,0,0,0,0,0,0,&f);
        struct {unsigned long ident;short filter;unsigned short flags;unsigned fflags;i64 data;unsigned long udata;unsigned long ext[4];}
            change={(unsigned long)fd,-1,1,0,0,0,{0}};
        r=sc6(363,q,(i64)&change,1,0,0,0,&f);ok &= f && r==1;
        sc6(6,q,0,0,0,0,0,&f);sc6(6,fd,0,0,0,0,0,&f);
        out(ok?"ok   AV native exec refuses inherited control operations\n":"FAIL AV native inherited fd\n");
        return !ok;
    }
    const char *paths[] = {"/dev/hdmi","/dev/av_control","/dev/mbus_av","/dev/scanin"};
    int f, ok = 1, expected = ap[0] == 2 ? 2 : 1;
    for (unsigned i = 0; i < 4; i++) {
        for (unsigned mode = 0; mode < 3; mode++) {
            i64 fd = sc6(5,(i64)paths[i],mode,0,0,0,0,&f);
            ok &= f && fd == expected;
            if (!f) sc6(6,fd,0,0,0,0,0,&f);
        }
    }
    out(ok ? "ok   native AV access refused\n" : "FAIL native AV access\n");
    /* A ready/ack socket handshake keeps the native image alive during hold
     * checks. The Sony parent cannot resume a stopped child via kill. */
    if (ap[0] == 3 && ok) {
        const char *text=(const char *)ap[3];
        int fd=0;
        if (!*text) return 1;
        for (;*text;text++) {
            if (*text<'0' || *text>'9' || fd>(0x7fffffff-(*text-'0'))/10) return 1;
            fd=fd*10+*text-'0';
        }
        if (sc6(4,fd,(i64)"R",1,0,0,0,&f)!=1 || f) return 1;
        struct {int fd;short events,revents;} p={fd,1,0};
        if (sc6(209,(i64)&p,1,5000,0,0,0,&f)!=1 || f || !(p.revents&1)) return 1;
        char byte=0;
        if (sc6(3,fd,(i64)&byte,1,0,0,0,&f)!=1 || f || byte!='G') return 1;
    }
    return !ok;
}
