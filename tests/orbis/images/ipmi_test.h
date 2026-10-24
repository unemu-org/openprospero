/* Shared own fixtures. All identities are local opaque tokens, never buffers. */
#include "sce_test.h"
typedef unsigned int uint32_t;
typedef int int32_t;
typedef unsigned long uint64_t;
#define __offsetof __builtin_offsetof
#include "../../../kernel/sys/compat/sce/sce_ipmi.h"
#define COOKIE 0xdeadbadecafebeafUL
#define PTR(x) ((u64)(x))
#define ENOENT 2
#define ESRCH 3
#define EINTR 4
#define EBUSY 16
#define EAGAIN 35
#define ECONNRESET 54
#define SENTINEL 0x76543210
static int fails;
static inline void check(int ok, const char *name)
{
    out(ok ? "ok   " : "FAIL "); out(name); out("\n");
    if (!ok) fails++;
}
static inline void fill(void *p, unsigned char b, u64 n)
{
    unsigned char *s=p; while (n--) *s++=b;
}
static inline int equal(const void *a, const void *b, u64 n)
{
    const unsigned char *x=a,*y=b; while(n--) if(*x++!=*y++)return 0; return 1;
}
static inline int is(const char *a, const char *b)
{
    while(*a && *a==*b) { a++; b++; } return *a==*b;
}
static inline int step2(const char *mode)
{
    return is(mode,"step2-zero") || is(mode,"step2-null") || is(mode,"step2-finite");
}
static inline int flag_lifecycle(const char *mode)
{
    return is(mode,"flag-signal") || is(mode,"flag-clientdeath") || is(mode,"flag-serverdeath");
}
static inline void put32(void *p, uint32_t v) { __builtin_memcpy(p,&v,4); }
static inline void put64(void *p, u64 v) { __builtin_memcpy(p,&v,8); }
static inline int call(unsigned op, int kid, void *args, u64 size, int *result)
{
    int f; i64 r=sc6(622,op,kid,PTR(result),PTR(args),size,COOKIE,&f);
    return f ? (int)r : 0;
}
static inline int simple(unsigned op, int kid)
{
    int r=SENTINEL; return call(op,kid,0,0,&r);
}
static inline struct sce_ipmi_client_config client_config(void)
{
    struct sce_ipmi_client_config c={.size=0x150,.sync_count=1,
        .sync_input=256,.sync_output=256,.async_count=1,.async_input=256,
        .async_output=256,.queues=1,.queue_size={64},.user_data=0x22552255};
    return c;
}
static inline int make_client(const char *name)
{
    struct sce_ipmi_client_config c=client_config();
    struct sce_ipmi_create a={0xffff100000000002UL,PTR(name),PTR(&c)};
    int kid=-1;
    return call(2,-1,&a,24,&kid) ? -1 : kid;
}
static inline int make_step2_client(void)
{
    struct sce_ipmi_client_config c=client_config();
    c.parameter=8;c.flags=1;
    struct sce_ipmi_create a={0xffff100000000002UL,PTR("SceOpStep2IPMI"),PTR(&c)};
    int kid=-1;
    return call(2,-1,&a,24,&kid) ? -1 : kid;
}
static inline void pause_ms(unsigned ms)
{
    i64 ts[2]={ms/1000,(ms%1000)*1000000}; int f;
    sc6(240,PTR(ts),0,0,0,0,0,&f);
}
static inline int input_byte(void)
{
    char c=0; int f;
    i64 r=sc6(3,0,PTR(&c),1,0,0,0,&f);
    return !f && r==1;
}
/* 417 is outside this slice. The invoke fixture uses a compiler-supported
 * nonlocal continuation to an active call frame, like siglongjmp without mask
 * restoration. It sends only one SIGUSR1; that signal remains masked until
 * process exit. Other signal fixtures exit directly from the handler. */
static void *signal_resume[5];
static volatile int signal_continue;
static inline void interrupted(int sig, void *info, void *context)
{
    const u64 *mc=(const u64 *)((char *)context+16);
    (void)sig; (void)info;
    check(mc[7]==EINTR && (mc[22]&1), "ipmi EINTR in signal mcontext");
    if(signal_continue) __builtin_longjmp(signal_resume,1);
    sys_exit(fails);
}
static __attribute__((noinline,unused)) int call_with_signal(unsigned op, int kid, void *a, u64 size, int *r)
{
    if(__builtin_setjmp(signal_resume)) {
        signal_continue=0;
        return EINTR;
    }
    signal_continue=1;
    int error=call(op,kid,a,size,r);
    signal_continue=0;
    return error;
}
static inline int invoke_with_signal(int kid, void *a, int *r)
{
    return call_with_signal(0x320,kid,a,48,r);
}
static inline void enable_signal(void)
{
    struct { u64 handler; int flags; unsigned mask[4]; } sa={PTR(interrupted),0x40,{0}};
    int f; sc6(416,30,PTR(&sa),0,0,0,0,&f);
    if(f)sys_exit(90);
}
/* Silence unused shared helpers in the two translation units. */

void *memcpy(void *d, const void *s, u64 n) { unsigned char *a=d; const unsigned char *b=s; while(n--)*a++=*b++;return d; }
void *memset(void *d, int c, u64 n) { unsigned char *a=d;while(n--)*a++=c;return d; }
