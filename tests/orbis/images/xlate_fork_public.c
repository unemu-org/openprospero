/* SPDX-License-Identifier: BSD-2-Clause
 * Authored public-library rung. Links SDK stubs; original libraries are
 * provided only by the established private staging, never read here.
 * These are GUEST callbacks. Host libthr/jemalloc require separate evidence.
 */
#include "xlate_fork_common.h"
/* There is no public title fork export. V supplies a private, image-bound
 * delta from pthread_atfork to the measured libkernel syscall-2 stub. */
extern i64 ff_public_stub(void *);
extern int sceKernelGetModuleList(int *,u64,u64 *);
extern int sceKernelDlsym(int,const char *,void **);
extern int pthread_atfork(void (*)(void),void (*)(void),void (*)(void));
extern void *malloc(u64);
extern void free(void *);
typedef void *Pthread;
extern int scePthreadCreate(Pthread *,const void *,void *(*)(void *),void *,const char *);
extern int scePthreadJoin(Pthread,void **);
static volatile __thread u64 tls=0x1234;
static unsigned order[8],count,callback_errors;
static void append(unsigned n)
{
    if(count>=8) { callback_errors++; return; }
    order[count++]=n;
    /* Public allocator reentry is deliberate, independently in all callbacks. */
    volatile u64 *p=malloc(128);
    if(!p)callback_errors++;
    else { *p=n; if(*p!=n)callback_errors++; free((void *)p); }
}
static void prepare1(void) { append(1); }
static void prepare2(void) { append(2); }
static void parent1(void) { append(3); }
static void parent2(void) { append(4); }
static void child1(void) { append(5); }
static void child2(void) { append(6); }
static void *worker(void *arg)
{
    (void)arg; if(tls!=0x1234)return (void *)1;
    tls=0x5678; volatile u64 *p=malloc(4096);
    if(!p)return (void *)2;
    p[511]=0xfeed; int ok=p[511]==0xfeed; free((void *)p);
    return ok ? (void *)0x5678 : (void *)3;
}
static int renew(void)
{
    Pthread thread; void *value=0;
    return !scePthreadCreate(&thread,0,worker,0,"m3t3-guest") &&
        !scePthreadJoin(thread,&value) && value==(void *)0x5678;
}
static void *fork_stub(const char *text)
{
    i64 delta=0,sign=1;
    if(*text=='-') { sign=-1; text++; }
    ff_require(*text!=0);
    for(;*text;text++) {
        ff_require(*text>='0' && *text<='9' && delta<0x1000000);
        delta=delta*10+*text-'0';
    }
    int modules[256]; u64 count=0; void *anchor=0;
    ff_require(!sceKernelGetModuleList(modules,256,&count) && count<=256);
    for(u64 i=0;i<count;i++) {
        void *candidate=0;
        if(!sceKernelDlsym(modules[i],"pthread_atfork",&candidate) && candidate) {
            ff_require(!anchor); anchor=candidate;
        }
    }
    ff_require(anchor!=0);
    return (char *)anchor+sign*delta;
}
int main(int argc,char **argv)
{
    ff_event("public-entry","begin");
    ff_require(argc==2);
    void *stub=fork_stub(argv[1]);
    ff_event("guest-atfork","begin");
    ff_require(!pthread_atfork(prepare1,parent1,child1) &&
        !pthread_atfork(prepare2,parent2,child2) && renew());
    tls=0xabcd;
    for(unsigned i=0;i<FF_REPEAT;i++) {
        count=callback_errors=0;
        volatile u64 *p=malloc(8192); ff_require(p!=0); p[1023]=0x37;
        i64 pid=ff_public_stub(stub);
        if(pid<0) {
            ff_event(pid==-16 ? "public-resource-busy" : "public-fork-error","fail");
            free((void *)p); return ff_result("guest-atfork",0);
        }
        /* Registration uses the real library, but raw syscall entry cannot
         * claim public wrapper callback dispatch. Never invoke it by hand. */
        int ok=count==0 && !callback_errors && tls==0xabcd && p[1023]==0x37;
        if(pid==0) {
            p[1023]=0x99; free((void *)p); ok &= renew() && tls==0xabcd;
            ff_event("guest-atfork","child-continuation"); sys_exit(ok ? 23 : 95);
        }
        ok &= pid>0 && ff_wait(pid,23<<8) && p[1023]==0x37 && renew() && tls==0xabcd;
        free((void *)p);
        if(!ok)return ff_result("guest-atfork",0);
    }
    return ff_result("guest-atfork",ff_nochild());
}
