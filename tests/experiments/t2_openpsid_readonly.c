/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 10000000
 * Selections 0..2 measured by supervisor; selection 3 awaits supervisor run.
 * op-mol.77: READ libkernel +1c3c0/+1c420 requests exactly 16 bytes from
 * machdep.openpsid_for_sys / machdep.openpsid, no new value. The
 * title privilege remains unmeasured; cross-name equality measured (case 3).
 *
 * Own guarded user buffers only. No sysctl writes, devices, files, mappings,
 * process/service control, network or kernel image. name2oid's new argument
 * is the input NAME to the metadata operation, never a sysctl setter.
 * Default: name2oid and size queries only. Optional value cases are a
 * separate supervisor build: T2_OPENPSID_VALUES=1 (public), =2 (system), =3 (same-process cross-name comparison).
 * Unknown permission behavior may terminate a title; no retry/rescue or
 * completion claim after termination. No privilege changes are attempted.
 * Never print identifiers, their bytes, pointers, hashes or UUID strings.
 * Value cases report only return/carry/length, canaries and equality.
 */
#include "ps4abi.h"
#ifndef T2_OPENPSID_VALUES
#define T2_OPENPSID_VALUES 0
#endif
#if T2_OPENPSID_VALUES < 0 || T2_OPENPSID_VALUES > 3
#error T2_OPENPSID_VALUES must be 0, 1, 2 or 3
#endif
#define GUARD 0x724f505349444752UL
static long query(int *oid,unsigned n,void *out,ps4abi_size *len,
                  const char *name,ps4abi_size name_len,int *failed)
{
    register long r10 __asm__("r10")=(long)len;
    register long r8 __asm__("r8")=(long)name;
    register long r9 __asm__("r9")=(long)name_len;
    long nr=202;unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1"
        : "+a"(nr),"=qm"(carry),"+r"(r10),"+r"(r8),"+r"(r9)
        : "D"(oid),"S"((long)n),"d"(out) : "rcx","r11","memory","cc");
    *failed=carry!=0;return nr;
}
#if T2_OPENPSID_VALUES
static void wipe(void *p,ps4abi_size n)
{ volatile unsigned char *q=p;while(n--)*q++=0; }
#if T2_OPENPSID_VALUES != 3
static void values(int *oid,unsigned n,const char *name)
{
    const unsigned sizes[]={0,1,15,16,17,32,16};
    struct { ps4abi_u64 pre;unsigned char bytes[32];ps4abi_u64 post; } g;
    unsigned char baseline[16]={0};int have_baseline=0;
    for(unsigned test=0;test<sizeof(sizes)/sizeof(sizes[0]);test++) {
        g.pre=g.post=GUARD;
        for(unsigned j=0;j<32;j++)g.bytes[j]=0xa5;
        ps4abi_size len=sizes[test];int failed;
        ps4abi_record("openpsid","value-enter name %s case %u capacity %u",name,test,sizes[test]);
        long rc=query(oid,n,g.bytes,&len,0,0,&failed);
        int beyond=1;
        for(unsigned j=sizes[test];j<32;j++)beyond &= g.bytes[j]==0xa5;
        int equal=-1;
        if(!failed && rc==0 && len==16 && sizes[test]>=16) {
            if(have_baseline) {
                equal=1;for(unsigned j=0;j<16;j++)equal &= baseline[j]==g.bytes[j];
            } else {
                for(unsigned j=0;j<16;j++)baseline[j]=g.bytes[j];
                have_baseline=1;
            }
        }
        ps4abi_record("openpsid","value-return name %s case %u rc %ld carry %d len %lu guards %d beyond-unchanged %d equal-baseline %d",
            name,test,rc,failed,len,g.pre==GUARD && g.post==GUARD,beyond,equal);
        wipe(&g,sizeof(g));
    }
    wipe(baseline,sizeof(baseline));
}
#endif
#endif
#if T2_OPENPSID_VALUES == 3
static void compare_names(void)
{
    int public_oid[2]={7,1076}, system_oid[2]={7,1075};
    struct { ps4abi_u64 pre; unsigned char bytes[16]; ps4abi_u64 post; } a,b;
    a.pre=a.post=b.pre=b.post=GUARD;
    for(unsigned i=0;i<16;i++)a.bytes[i]=b.bytes[i]=0xa5;
    ps4abi_size an=16,bn=16; int af,bf;
    ps4abi_record("openpsid","compare-enter own-buffers 1");
    long ar=query(public_oid,2,a.bytes,&an,0,0,&af);
    long br=query(system_oid,2,b.bytes,&bn,0,0,&bf);
    int equal=-1;
    if(!af && !bf && ar==0 && br==0 && an==16 && bn==16) {
        equal=1;for(unsigned i=0;i<16;i++)equal &= a.bytes[i]==b.bytes[i];
    }
    ps4abi_record("openpsid","compare-return public-rc %ld public-carry %d public-len %lu system-rc %ld system-carry %d system-len %lu guards %d equal %d",
        ar,af,an,br,bf,bn,a.pre==GUARD && a.post==GUARD && b.pre==GUARD && b.post==GUARD,equal);
    wipe(&a,sizeof(a));wipe(&b,sizeof(b));
}
#endif
void ps4abi_main(void)
{
    /* Inline arrays, not pointers: a pointer table would need .data. */
    const char names[2][32]={"machdep.openpsid","machdep.openpsid_for_sys"};
    ps4abi_record("openpsid","begin value-selection %d read-only 1 identifiers-redacted 1",T2_OPENPSID_VALUES);
    for(unsigned test=0;test<2;test++) {
        struct { ps4abi_u64 pre;int oid[24];ps4abi_u64 post; } g;
        int meta[2]={0,3},failed;ps4abi_size len=sizeof(g.oid),name_len=0;
        while(names[test][name_len])name_len++;
        g.pre=g.post=GUARD;for(unsigned i=0;i<24;i++)g.oid[i]=-1;
        ps4abi_record("openpsid","lookup-enter name %s",names[test]);
        long rc=query(meta,2,g.oid,&len,names[test],name_len,&failed);
        ps4abi_record("openpsid","lookup-return name %s rc %ld carry %d len %lu guards %d oid0 %d oid1 %d",
            names[test],rc,failed,len,g.pre==GUARD && g.post==GUARD,g.oid[0],g.oid[1]);
        if(failed || rc || len<sizeof(int) || len>sizeof(g.oid) || len%sizeof(int) ||
           g.pre!=GUARD || g.post!=GUARD)continue;
        unsigned n=(unsigned)(len/sizeof(int));len=0;
        ps4abi_record("openpsid","size-enter name %s",names[test]);
        rc=query(g.oid,n,0,&len,0,0,&failed);
        ps4abi_record("openpsid","size-return name %s rc %ld carry %d len %lu",names[test],rc,failed,len);
#if T2_OPENPSID_VALUES == 1 || T2_OPENPSID_VALUES == 2
        if(test+1==T2_OPENPSID_VALUES)values(g.oid,n,names[test]);
#endif
    }
#if T2_OPENPSID_VALUES == 3
    compare_names();
#endif
    ps4abi_record("openpsid","end sequence-complete 1 value-selection %d",T2_OPENPSID_VALUES);
}
