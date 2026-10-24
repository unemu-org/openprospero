/* SPDX-License-Identifier: BSD-2-Clause
 * Read-only 11.00 file authinfo observation. DO NOT RUN AUTOMATICALLY.
 * Query only syscall 607 for NPXS20001; no mount, exec, write, patch,
 * process attach, credential change or network operation.
 * ps4-abi table
 */
#include "dynlib_common.h"
void ps4abi_main(void)
{
    const char *path="/system_ex/app/NPXS20001/eboot.bin";
    struct {
        ps4abi_u64 before;
        unsigned char reply[0x88];
        ps4abi_u64 after;
    } b;
    b.before=0x123456789abcdef0UL; b.after=0xfedcba9876543210UL;
    for (unsigned i=0;i<sizeof(b.reply);i++) b.reply[i]=0xa5;
    int cf;
    long rc=s04_sys4(607,(long)path,(long)b.reply,0,0,&cf);
    ps4abi_record("fs-sandbox-type","607 path %s rc %ld cf %d guards %016lx %016lx",
        path,rc,cf,b.before,b.after);
    for (unsigned i=0;i<sizeof(b.reply);i+=8) {
        ps4abi_u64 word=0;
        for (unsigned j=0;j<8;j++) word|=(ps4abi_u64)b.reply[i+j]<<(j*8);
        ps4abi_record("fs-sandbox-type","reply +%02x %016lx",i,word);
    }
    if (!cf && rc==0)
        ps4abi_record("fs-sandbox-type","READ wrapper result (unsigned byte +0x38) %u",b.reply[0x38]);
    else
        ps4abi_record("fs-sandbox-type","query failed; poisoned byte is not a sandbox type");
    ps4abi_record("fs-sandbox-type","payload-host permissions do not establish ShellCore permissions");
}
