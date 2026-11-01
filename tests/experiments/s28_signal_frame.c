/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 10000000
 * UNRUN retail 11.00 experiment. Own payload process only: temporarily install
 * SIGSEGV through real libkernel, fault at NULL, inspect its context and edit
 * RIP to our recovery label. Restore the old handler and mask before logging.
 * No other processes, services, devices or kernel images. A failed recovery
 * terminates this process; the host budget bounds a repeated-fault loop.
 * READ module offsets and unresolved layout: docs/research/s28-signal-frame.md.
 * No expected-output oracle exists until the supervisor runs this experiment.
 * ps4-abi table
 */
#include "ps4abi.h"
typedef ps4abi_u64 Q;
typedef ps4abi_u32 W;
struct action { void (*handler)(int,void *,void *); int flags; W mask[4]; };
struct trial {
    Q recovery, fault, rsp;       /* own assembly writes these exact slots */
    Q returned_vector[2];
    unsigned seen, signo, info_code, info_null, rip_ok, rsp_ok;
    unsigned char context[0x500];
    Q returned_ymm[4];            /* own assembly writes this exact slot */
    Q uc_addr, info_addr, tcb;
};
_Static_assert(__builtin_offsetof(struct trial,context)==64,"own capture");
_Static_assert(__builtin_offsetof(struct trial,returned_ymm)==0x540,"own ymm");
/* Run 2 (2026-11-01): run 1 showed nonzero opaque words at +0x340 and a
 * pointer at +0x480. A known YMM15 upper half locates any inline extended
 * state; the context address relativizes pointers. */
static const Q ymm_pattern[4]={0x13579bdf2468ace0UL,0x0123456789abcdefUL,
                               0x5a5a5a5a11223344UL,0xa5a5a5a555667788UL};
static Q quad(const void *memory)
{
    const unsigned char *p=memory;Q n=0;
    for(unsigned i=0;i<8;i++)n|=(Q)p[i]<<(8*i);
    return n;
}
static void put_quad(void *memory,Q n)
{
    unsigned char *p=memory;
    for(unsigned i=0;i<8;i++)p[i]=(unsigned char)(n>>(8*i));
}
static void handler(int sig,void *info,void *context)
{
    unsigned char *uc=context;
    /* Our fault boundary deliberately puts its live stack-local trial in
     * R15, so the payload has no writable globals or persistent handler. */
    struct trial *t=(void *)quad(uc+0xb8);
    t->seen++;t->signo=(unsigned)sig;
    t->info_code=info ? *(W *)((unsigned char *)info+8) : ~0U;
    t->info_null=info && quad((unsigned char *)info+0x18)==0;
    t->rip_ok=quad(uc+0xe0)==t->fault;
    t->rsp_ok=quad(uc+0xf8)==t->rsp;
    t->uc_addr=(Q)context;t->info_addr=(Q)info;
    /* Run 3: the thread's TLS self pointer, to compare with opaque words. */
    __asm__ volatile("mov %%fs:0,%0" : "=r"(t->tcb));
    for(unsigned i=0;i<sizeof(t->context);i++)t->context[i]=uc[i];
    put_quad(uc+0xe0,t->recovery);
    /* VEX-128 clears the whole YMM15, upper half included. */
    __asm__ volatile("vpxor %%xmm15,%%xmm15,%%xmm15" ::: "xmm15");
}
static void fault(struct trial *t)
{
    const Q *vector=ymm_pattern;
    /* Keep the payload's possible red-zone locals intact. The saved R15 is
     * restored after recovery; all labels belong to this own payload. */
    __asm__ volatile(
        "sub $128,%%rsp\n push %%r15\n mov %[trial],%%r15\n"
        "lea 1f(%%rip),%%rax\n mov %%rax,(%%r15)\n"
        "lea 0f(%%rip),%%rax\n mov %%rax,8(%%r15)\n"
        "mov %%rsp,16(%%r15)\n vmovdqu (%[vector]),%%ymm15\n"
        "xor %%eax,%%eax\n 0: mov (%%rax),%%eax\n ud2\n"
        "1: movdqu %%xmm15,24(%%r15)\n vmovdqu %%ymm15,0x540(%%r15)\n"
        "pop %%r15\n add $128,%%rsp\n"
        : : [trial] "D"(t),[vector] "S"(vector) : "rax","memory","cc","xmm15");
}
void ps4abi_main(void)
{
    int (*action)(int,const struct action *,struct action *)=
        (void *)ps4abi_resolve("sigaction");
    int (*mask)(int,const W *,W *)=(void *)ps4abi_resolve("sigprocmask");
    struct trial t;struct action old,a;
    for(unsigned i=0;i<sizeof(t);i++)((volatile unsigned char *)&t)[i]=0;
    for(unsigned i=0;i<sizeof(a);i++)((volatile unsigned char *)&a)[i]=0;
    ((volatile struct action *)&a)->handler=handler;
    a.flags=0x40;
    W saved[4]={0},zero[4]={0},after[4]={0};
    if(!action || !mask) {
        ps4abi_record("sigframe","setup missing real libkernel symbols");return;
    }
    int m=mask(3,zero,saved);
    if(m) {ps4abi_record("sigframe","mask setup rc %d",m);return;}
    int r=action(11,&a,&old);
    if(r) {
        (void)mask(3,saved,0);
        ps4abi_record("sigframe","sigaction setup rc %d",r);return;
    }
    fault(&t);
    int query=mask(1,0,after);
    int restore_action=action(11,&old,0),restore_mask=mask(3,saved,0);
    ps4abi_record("sigframe","seen %u sig %u code %u addr-null %u rip-ok %u rsp-ok %u",
        t.seen,t.signo,t.info_code,t.info_null,t.rip_ok,t.rsp_ok);
    ps4abi_record("sigframe","ymm15 %d upper %d",
        t.returned_ymm[0]==ymm_pattern[0] && t.returned_ymm[1]==ymm_pattern[1],
        t.returned_ymm[2]==ymm_pattern[2] && t.returned_ymm[3]==ymm_pattern[3]);
    ps4abi_record("sigframe","info-minus-uc %s0x%lx",t.info_addr>=t.uc_addr ? "+" : "-",
        t.info_addr>=t.uc_addr ? t.info_addr-t.uc_addr : t.uc_addr-t.info_addr);
    for(unsigned off=0;off+8<=sizeof(t.context);off+=8) {
        Q value=quad(t.context+off);
        for(unsigned k=0;k<4;k++)
            if(value==ymm_pattern[k])
                ps4abi_record("sigframe","pattern %u at uc+0x%x",k,off);
    }
    ps4abi_record("sigframe","recovered %d xmm15 %d mask-query %d mask-zero %d restore-action %d restore-mask %d",
        t.seen==1,t.returned_vector[0]==0x13579bdf2468ace0UL &&
        t.returned_vector[1]==0x0123456789abcdefUL,query,
        !(after[0]|after[1]|after[2]|after[3]),restore_action,restore_mask);
    /* Values are from this process's own delivered user context. Every
     * nonzero word is logged; own instruction, stack, context and TLS
     * addresses are relativized. No semantics are assigned here. */
    for(unsigned off=0;off<sizeof(t.context);off+=8) {
        Q value=quad(t.context+off);
        if(!value) continue;
        if(off==0xe0) value-=t.fault;
        else if(off==0xf8) value-=t.rsp;
        if(value==t.tcb)
            ps4abi_record("sigframe","uc+0x%x tls-self",off);
        else if(value-t.uc_addr+0x10000<0x20000)
            ps4abi_record("sigframe","uc+0x%x uc-relative %s0x%lx",off,
                value>=t.uc_addr ? "+" : "-",
                value>=t.uc_addr ? value-t.uc_addr : t.uc_addr-value);
        else
            ps4abi_record("sigframe","uc+0x%x value 0x%lx",off,value);
    }
    ps4abi_record("sigframe","uc-mod-64 0x%lx tls-minus-uc %s0x%lx",t.uc_addr&63,
        t.tcb>=t.uc_addr ? "+" : "-",
        t.tcb>=t.uc_addr ? t.tcb-t.uc_addr : t.uc_addr-t.tcb);
    ps4abi_record("sigframe","complete unmeasured prefix/tail semantics; no retail expected file");
}
