/* SPDX-License-Identifier: BSD-2-Clause
 * Read-only console observation. DO NOT run automatically. No focus setters,
 * port controls, privilege changes, rumble, LEDs, read stream or writes.
 * The payload host's authority is not SysCore authority. Physical device id 0
 * is a query key, not an invented connected device. Keep capture private.
 * ps4-abi table
 */
#include "dynlib_common.h"
void ps4abi_main(void)
{
    int cf;
    long fd=s04_sys4(5,(long)"/dev/hid",0,0,0,&cf);
    ps4abi_record("hid","open O_RDONLY rc %ld cf %d",fd,cf);
    if(cf) return;
    /* READ HidControlGetBatteryState: id at +0, subtype 1 at +4,
     * output pointer at +8. SysCore consumes a u32 and next byte;
     * reserve 64 bytes because the complete retail output width is OPEN.
     * Observe status/default absence only; do not assume field meanings. */
    struct { unsigned char pre[16],out[64],post[16]; } b;
    for(unsigned i=0;i<sizeof(b);i++) ((unsigned char *)&b)[i]=0xa5;
    struct { unsigned id,subtype; unsigned long address; } q={0,1,(unsigned long)b.out};
    long rc=s04_sys4(54,fd,0x8010480c,(long)&q,0,&cf);
    ps4abi_record("hid","battery id 0 subtype 1 rc %ld cf %d guards %u %u",rc,cf,b.pre[15],b.post[0]);
    for(unsigned i=0;i<64;i+=4)
        ps4abi_record("hid_private","offset %u bytes %u %u %u %u",i,
            b.out[i],b.out[i+1],b.out[i+2],b.out[i+3]);
    s04_sys4(6,fd,0,0,0,&cf);
}
