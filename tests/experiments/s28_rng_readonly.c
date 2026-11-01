/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * exp-host budget-us 10000000
 * 11.00 /dev/rng observation, op-hdt.33; retail result 2026-11-01 in
 * s28_rng_readonly.expected. Own payload process only.
 * READ path/O_RDONLY/OUT 68-byte request: docs/research/s28-dev-rng.md.
 * Two guarded output buffers, no stream writes, persistent change, service
 * control, kernel access or network. Log status and comparisons, not entropy.
 * One NULL-output trial uses the same known read-only command: the kernel
 * must copy out to userspace and reject NULL; no changed command/short object.
 * A failed transport is an observation, never a successful random result.
 * ps4-abi table
 */
#include "dynlib_common.h"
struct reply { ps4abi_u32 status; unsigned char bytes[64]; };
_Static_assert(sizeof(struct reply)==68,"READ inline reply");
void ps4abi_main(void)
{
    int cf;
    long fd=s04_sys4(5,(long)"/dev/rng",0,0,0,&cf);
    ps4abi_record("rng","open O_RDONLY rc %ld carry %d",fd,cf);
    if(cf || fd<0) return;
    struct { ps4abi_u32 before; struct reply value; ps4abi_u32 after; } b[2];
    int valid[2]={0,0};
    for(unsigned i=0;i<2;i++) {
        b[i].before=0x12345678;b[i].after=0x87654321;
        for(unsigned j=0;j<sizeof(b[i].value);j++)
            ((unsigned char *)&b[i].value)[j]=0xa5;
        long rc=s04_sys4(54,fd,0x40445302,(long)&b[i].value,0,&cf);
        valid[i]=!cf && rc==0;
        ps4abi_record("rng","call %u rc %ld carry %d status-bytes %02x %02x %02x %02x guards %d",
            i,rc,cf,((unsigned char *)&b[i].value)[0],((unsigned char *)&b[i].value)[1],
            ((unsigned char *)&b[i].value)[2],((unsigned char *)&b[i].value)[3],
            b[i].before==0x12345678 && b[i].after==0x87654321);
    }
    int differ=-1,varied0=-1,varied1=-1;
    if(valid[0] && valid[1]) {
        differ=varied0=varied1=0;
        for(unsigned j=0;j<64;j++) {
            differ |= b[0].value.bytes[j]!=b[1].value.bytes[j];
            varied0 |= b[0].value.bytes[j]!=b[0].value.bytes[0];
            varied1 |= b[1].value.bytes[j]!=b[1].value.bytes[0];
        }
    }
    ps4abi_record("rng","outputs-differ %d nonconstant0 %d nonconstant1 %d",differ,varied0,varied1);
    if(valid[0] && valid[1]) {
        long rc=s04_sys4(54,fd,0x40445302,0,0,&cf);
        ps4abi_record("rng","NULL-output known OUT command rc %ld carry %d",rc,cf);
    }
    long rc=s04_sys4(6,fd,0,0,0,&cf);
    ps4abi_record("rng","close rc %ld carry %d",rc,cf);
    for(unsigned i=0;i<sizeof(b);i++) ((volatile unsigned char *)b)[i]=0;
}
