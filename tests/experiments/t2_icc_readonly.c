/* Copyright (c) 2026 Mikolaj Mikolajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 * Read-only ICC observation; supervisor retail run reported in t2-icc.md.
 * No setters, writes, indicators,
 * controls, identity changes or network operations. Keep capture private.
 * ps4-abi table
 */
#include "dynlib_common.h"

typedef int (*byname_fn)(const char *,void *,ps4abi_size *,const void *,ps4abi_size);
struct read_query { char path[32]; unsigned command, size, selector; };
/* Explicit allowlist of READ 11.00 queries, even where encoded IOC_INOUT.
 * Only CpuInfoBit's byte 1 and count/time's byte 0 are selectors. */
static const struct read_query queries[]={
    {"/dev/icc_power",0xc0099902,9,0},
    {"/dev/icc_power",0x40019907,1,0},
    {"/dev/icc_power",0xc1009903,256,0},
    {"/dev/icc_power",0xc00c9904,12,0},
    {"/dev/icc_power",0xc00c9904,12,1},
    {"/dev/icc_power",0xc00c9904,12,2},
    {"/dev/icc_power",0xc0109905,16,0},
    {"/dev/icc_power",0xc0109905,16,1},
    {"/dev/icc_power",0xc0109905,16,2},
    {"/dev/icc_configuration",0xc0029203,2,0},
    {"/dev/icc_configuration",0xc0029203,2,1},
    {"/dev/icc_device_power",0x40019c04,1,0},
};
static void report(const char *name,unsigned command,unsigned selector,
    const unsigned char *b,unsigned size)
{
    const char *digits="0123456789abcdef";
    char hex[33];
    for (unsigned offset=0;offset<size;offset+=16) {
        unsigned n=size-offset<16 ? size-offset : 16;
        for (unsigned i=0;i<n;i++) {
            unsigned v=b[offset+i];hex[2*i]=digits[v>>4];hex[2*i+1]=digits[v&15];
        }
        hex[2*n]=0;
        ps4abi_record("icc_private","name %s cmd 0x%x selector %u offset %u hex %s",
            name,command,selector,offset,hex);
    }
}
void ps4abi_main(void)
{
    ps4abi_record("icc","read-only allowlist; payload-host authorization is not ShellCore evidence");
    for (unsigned i=0;i<sizeof(queries)/sizeof(queries[0]);i++) {
        const struct read_query *q=&queries[i];
        unsigned char b[258];int cf;
        for (unsigned j=0;j<sizeof(b);j++) b[j]=0xa5;
        for (unsigned j=0;j<q->size;j++) b[j+1]=0;
        b[q->command==0xc0029203 ? 2 : 1]=q->selector;
        /* Read-only open; if the driver requires RDWR, record refusal without retry. */
        long fd=s04_sys4(5,(long)q->path,0,0,0,&cf);
        ps4abi_record("icc","path %s open O_RDONLY rc %ld cf %d",q->path,fd,cf);
        if (cf) continue;
        long rc=s04_sys4(54,fd,q->command,(long)(b+1),0,&cf);
        ps4abi_record("icc","cmd 0x%x size %u selector %u rc %ld cf %d guards %u %u",
            q->command,q->size,q->selector,rc,cf,b[0],b[q->size+1]);
        if (!cf && rc==0) report(q->path,q->command,q->selector,b+1,q->size);
        s04_sys4(6,fd,0,0,0,&cf);
    }
    byname_fn byname=(byname_fn)ps4abi_resolve("sysctlbyname");
    if (!byname) { ps4abi_record("icc","sysctlbyname unresolved");return; }
    for (unsigned i=0;i<4;i++) {
        const char *name=i==0 ? "machdep.aeolia.alert.thermal0" :
            i==1 ? "machdep.aeolia.alert.thermal1" :
            i==2 ? "machdep.aeolia.alert.thermal2" : "machdep.icc.err_log";
        unsigned char b[0x406];unsigned width=i<3 ? 4 : 0x404;
        for (unsigned j=0;j<sizeof(b);j++) b[j]=0xa5;
        ps4abi_size n=width;
        int rc=byname(name,b+1,&n,0,0);
        ps4abi_record("icc","name %s rc %d size %lu guards %u %u",name,rc,n,b[0],b[width+1]);
        if (rc==0 && n<=width) report(name,0,0,b+1,n);
    }
}
