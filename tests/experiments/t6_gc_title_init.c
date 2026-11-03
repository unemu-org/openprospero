/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * op-q8o.11, PS4 11.00. Read-only title initialization observations.
 * Retail record 2026-11-03 in t6_gc_title_init.expected: 811f ENODEV with
 * unchanged output; 811b VA 0xfe0100000, prot 1, u32 0; CU masks confirmed.
 * READ: libSceGnmDriver+64a0/6130/59c0. See t6-gnm-title-init.md.
 * SAFETY LIMIT: One O_RDWR open of /dev/gc, three getter ioctls on that
 * owned fd (811f, 811b, 810b), one public mapping-protection query, at most
 * one aligned u32 read from its validated status VA, then close. One raw
 * 610(-1) process-type stamp. Stop on guard damage; no retries. Never write
 * through a returned address or unmap it (it may be library-shared).
 * 8110 and 8119 are SETTERS and are deliberately NOT issued. No submits,
 * rings, reports, GPU commands, mmap, module initialization/load, clocks,
 * privilege changes, Sony keys, foreign memory or retail kernel reads.
 * exp-host budget-us 10000000
 * ps4-abi table
 */
#include "dynlib_common.h"

#define TAG "t6_gc_title_init"
#define GUARD 0xa5a5a5a5a5a5a5a5UL

typedef int (*query_fn)(void *, void **, void **, int *);
struct guarded_reply { ps4abi_u64 before; unsigned words[4]; ps4abi_u64 after; };
struct guarded_mapping {
    ps4abi_u64 before;
    void *start, *end;
    int prot, padding;
    ps4abi_u64 after;
};
_Static_assert(sizeof(unsigned)==4 && sizeof(void *)==8, "LP64 query layout");
_Static_assert(__builtin_offsetof(struct guarded_reply,after)==24, "reply guard");

void ps4abi_main(void)
{
    int cf;
    long type=s04_sys4(610,-1,0,0,0,&cf);
    ps4abi_record(TAG,"context 610_type %ld cf %d read_only 1 gc_getters 3 setters 0",type,cf);
    ps4abi_record(TAG,"skip command c00c8110 reason setter_GS_ring_sizes");
    ps4abi_record(TAG,"skip command c0848119 reason setter_MipStats_disable");
    query_fn query=(query_fn)ps4abi_resolve("sceKernelQueryMemoryProtection");
    long fd=s04_sys4(5,(long)"/dev/gc",2,0,0,&cf);
    ps4abi_record(TAG,"open fd %ld cf %d errno %ld",cf?-1L:fd,cf,cf?fd:0L);
    if(cf) return;
    const unsigned commands[]={0xc004811fU,0xc008811bU,0xc010810bU};
    const unsigned sizes[]={4,8,16};
    for(unsigned i=0;i<3;i++) {
        struct guarded_reply g={.before=GUARD,.after=GUARD};
        unsigned initial[4];
        for(unsigned j=0;j<4;j++) g.words[j]=initial[j]=i==2?~0U:0;
        /* The unused inline words also guard the exact encoded output width. */
        for(unsigned j=sizes[i]/4;j<4;j++) g.words[j]=initial[j]=0xa5a5a5a5U;
        long rc=s04_sys4(54,fd,commands[i],(long)g.words,0,&cf);
        int intact=g.before==GUARD && g.after==GUARD,unchanged=1;
        for(unsigned j=0;j<4;j++) {
            unchanged &= g.words[j]==initial[j];
            if(j>=sizes[i]/4) intact &= g.words[j]==initial[j];
        }
        int valid=!cf && rc==0 && intact;
        ps4abi_record(TAG,"row command %08x bytes %u raw %ld cf %d errno %ld guards %d "
                      "valid %d unchanged %d",commands[i],sizes[i],rc,cf,cf?rc:0L,intact,valid,unchanged);
        if(!intact) break;
        if(!valid) continue;
        for(unsigned j=0;j<sizes[i]/4;j++)
            ps4abi_record(TAG,"out command %08x offset %u value %08x",commands[i],j*4,g.words[j]);
        if(i==1) {
            ps4abi_u64 address=(ps4abi_u64)g.words[0]|((ps4abi_u64)g.words[1]<<32);
            struct guarded_mapping m={.before=GUARD,.after=GUARD};
            int qrc=-1,readable=0;
            if(query && address && !(address&3) && address<0x800000000000UL && address<=~0UL-4)
                qrc=query((void *)address,&m.start,&m.end,&m.prot);
            intact=m.before==GUARD && m.after==GUARD;
            if(qrc==0 && intact && (m.prot&1) && (ps4abi_u64)m.start<=address &&
                (ps4abi_u64)m.end>address && (ps4abi_u64)m.end-address>=4) readable=1;
            ps4abi_record(TAG,"status address %016lx query_present %d query_rc %d guards %d "
                          "prot %x readable %d",address,query!=0,qrc,intact,m.prot,readable);
            if(!intact) break;
            if(readable) ps4abi_record(TAG,"status flag %08x",*(const volatile unsigned *)address);
        }
    }
    long rc=s04_sys4(6,fd,0,0,0,&cf);
    ps4abi_record(TAG,"close raw %ld cf %d errno %ld",rc,cf,cf?rc:0L);
    ps4abi_record(TAG,"done");
}
