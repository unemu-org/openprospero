/* Own Sony fixture for gpu_capture_probe.py. No original firmware or S24. */
#include "freebsd_test.h"
#include "dmem_select.h"
typedef unsigned int uint32_t;
typedef int int32_t;
#define __offsetof(s,f) __builtin_offsetof(s,f)
typedef u64 uint64_t;
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/sce/sce_dmem.h>
struct thr_param {
    void (*entry)(void *);
    void *arg, *stack;
    u64 stack_size;
    void *tls;
    u64 tls_size;
    volatile i64 *child_tid, *parent_tid;
    int flags;
    void *rtp, *spare[3];
};
static unsigned char stack[32768] __attribute__((aligned(16384)));
static void sleeper(void *arg) {
    (void)arg;
    for (;;) { struct fb_time delay={0,10000000};S(240,&delay,0,0); }
}
int main(long *ap) {
    (void)ap;(void)same;
    struct dmem_selection selected;
    i64 gc=S(5,"/dev/gc",2,0),dce=S(5,"/dev/dce",2,0),dm=dmem_select(&selected,&failed);
    struct sce_dmem_alloc_args allocation={0,selected.capacity,0x20000,0x4000,3,0};
    check(success(S(54,dm,SCE_DMEM_ALLOCATE,&allocation)),"capture direct allocation");
    i64 address=C(477,0x200000000,0x20000,0x33,0x11,dm,allocation.start);
    check(success(address),"capture direct mapping");
    if(failures) return 1;
    uint32_t *memory=(void *)address;
    for(unsigned i=0;i<0x20000/4;i++) memory[i]=0x80000000; /* TYPE2 filler */
    const uint32_t packets[]={
        0xc0044700,0x514,0x1234,0x40000002,0xaabbccdd,0x11223344,
        0xc0054900,0x514,0x40000000,0x5678,2,0x89abcdef,0x12345678,
        0xc0033700,0x500,0x9000,3,0xdeadbeef,
        0xc0053c00,0x13,0xabcc,4,0x55,0xff,4};
    for(unsigned i=0;i<sizeof(packets)/4;i++) memory[i]=packets[i];
    u64 handle=0,token=0xfeedface,status[2]={0};
    struct orbis_dce_request request={.op=0,.a=1,.c=(u64)&handle};
    check(success(S(54,dce,ORBIS_DCE_REQUEST,&request)),"capture DCE payload");
    struct orbis_dce_flip flip={.handle=handle,.index=~0UL,.mode=1,
        .argument=0xcafebabe,.token_out=(u64)&token,.status_out=(u64)status};
    check(success(S(54,dce,ORBIS_DCE_FLIP,&flip)),"capture ordinary flip");
    flip.eop=1;
    check(error(S(54,dce,ORBIS_DCE_FLIP,&flip),25),"capture unsupported EOP token stays unavailable");
    struct orbis_gc_ib ib[10];
    for(unsigned i=0;i<10;i++) ib[i]=(struct orbis_gc_ib){0xc0023f00,(uint32_t)address,
        (uint32_t)((u64)address>>32)|0x7000,0xa0008000}; /* Poison ignored padding. */
    struct orbis_gc_submit submit={3,10,(u64)ib};
    check(success(S(54,gc,ORBIS_GC_SUBMIT,&submit)),"capture ten 128 KiB IBs");
    i64 q=S(362,0,0,0);
    struct {u64 ident;short filter;unsigned short flags;unsigned fflags;i64 data;u64 udata;} k[2]={
        {0x41,-14,1,0,0,0xabcdef},
        {0x12345600000042,-14,1,0,0,0xfedcba9876543210}};
    check(success(C(363,q,k,2,0,0,0)),"capture two 32-byte kevent registrations");
    struct thr_param thread={.entry=sleeper,.stack=stack,.stack_size=sizeof(stack)};
    check(success(S(455,&thread,sizeof(thread),0)),"capture second userspace thread");
    if(failures) return 1;
    out("capture-probe-ready\n");
    sleeper(0);
    return 0;
}
