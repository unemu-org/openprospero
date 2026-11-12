/* Script syscalls, not scheduler behavior. Compile the actual debugger's
 * event/pipe helpers below this shim so every injected result is consumed. */
#include <assert.h>
#include <stdio.h>
#include <string.h>
typedef long i64;
typedef unsigned long u64;
static i64 last_nr,last_rc,clock_ms;
struct step { int nr; i64 rc; int value,signal; };
static struct step steps[64];
static int count,at,interrupt_forever;
static void add(int nr,i64 rc,int value,int signal)
{ steps[count++]=(struct step){nr,rc,value,signal}; }
static i64 C(i64 nr,i64 a,i64 b,i64 c,i64 d)
{
    (void)a;
    last_nr=nr;
    if(nr==232) {
        i64 *ts=(void *)b;ts[0]=clock_ms/1000;ts[1]=(clock_ms%1000)*1000000;
        clock_ms++;return last_rc=0;
    }
    if(interrupt_forever)return last_rc=nr==7 || interrupt_forever==2 ? 0 : -4;
    assert(at<count);
    struct step s=steps[at++];assert(s.nr==nr);
    if(nr==7 && s.rc>0)*(int *)b=s.value;
    if(nr==209) {
        struct pollfd {int fd;short events,revents;} *p=(void *)a;
        if(p)p->revents=s.value;
    }
    if(nr==3 && s.rc>0) {assert(s.rc<=c);memset((void *)b,s.value,(size_t)s.rc);}
    if(nr==4)assert(*(char *)b==s.value && c==1);
    if(nr==26 && a==13 && !s.rc) {
        int *info=(void *)c;assert(d==12);info[0]=42;info[1]=1;info[2]=s.value;
    }
    if(nr==26 && a==7)assert(b==42 && c==1 && d==s.signal);
    return last_rc=s.rc;
}
static void out(const char *s) { fputs(s,stdout); }
