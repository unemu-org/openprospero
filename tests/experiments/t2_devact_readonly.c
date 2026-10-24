/* SPDX-License-Identifier: BSD-2-Clause
 * Read-only 11.00 development-expiry observation. DO NOT run automatically.
 * No activate/set/remaining-time command, persistent write or network action.
 * An ordinary payload host cannot call ShellCore's private static function:
 * record that explicitly. If already executing inside matching ShellCore,
 * identify and fingerprint the exact routine before calling it; never attach,
 * load ShellCore, patch instructions or guess a function address.
 * ps4-abi table
 */
#include "dynlib_common.h"

static const char path[]="/system_ex/app/NPXS20001/eboot.bin";
static int equal(const char *a,const char *b)
{
    unsigned i=0;
    while (a[i] && a[i]==b[i]) i++;
    return a[i]==b[i];
}
static void exact_function(void)
{
    int handles[96],cf;
    ps4abi_u64 n=0;
    long rc=s04_sys4(592,(long)handles,96,(long)&n,0,&cf);
    ps4abi_record("devact","module list rc %ld cf %d count %lu",rc,cf,n);
    if (cf) return;
    for (unsigned i=0;i<n && i<96;i++) {
        struct s04_info_ex info;
        s04_zero(&info,sizeof(info));info.size=sizeof(info);
        rc=s04_sys4(608,handles[i],1,(long)&info,0,&cf);
        if (cf || !equal(info.name,"SceShellCore") || !info.segment_count) continue;
        if (!(info.segments[0].prot&4) || info.segments[0].size<0xb28978) continue;
        const unsigned char *code=(const unsigned char *)(info.segments[0].addr+0xb28870);
        ps4abi_u64 hash=0xcbf29ce484222325UL;
        for (unsigned j=0;j<264;j++) hash=(hash^code[j])*0x100000001b3UL;
        if (hash!=0x30c4e46b79b2c72dUL) {
            ps4abi_record("devact","ShellCore routine fingerprint mismatch; not called");
            return;
        }
        int result=((int (*)(const char *))code)(path);
        ps4abi_record("devact","exact 11.00 sceSblDevActIsExpired2 path %s result %d",path,result);
        return;
    }
    ps4abi_record("devact","exact function unavailable in this process; raw observations follow, not an API result");
}
void ps4abi_main(void)
{
    ps4abi_record("devact","read-only; payload-host permission is not ShellCore permission");
    exact_function();
    int cf;
    long fd=s04_sys4(5,(long)"/dev/devact",2,0,0,&cf);
    ps4abi_record("devact","open devact O_RDWR rc %ld cf %d",fd,cf);
    if (!cf) {
        struct { unsigned before,w[4],after; } b={0x12345678,{0xa5a5a5a5,0xa5a5a5a5,0xa5a5a5a5,0xa5a5a5a5},0x87654321};
        long rc=s04_sys4(54,fd,0x40105303,(long)b.w,0,&cf);
        ps4abi_record("devact","ioctl 0x40105303 rc %ld cf %d words %08x %08x %08x %08x guards %08x %08x",
            rc,cf,b.w[0],b.w[1],b.w[2],b.w[3],b.before,b.after);
        rc=s04_sys4(6,fd,0,0,0,&cf);
        ps4abi_record("devact","close devact rc %ld cf %d",rc,cf);
    }
    fd=s04_sys4(5,(long)path,0,0,0,&cf);
    ps4abi_record("devact","open path %s O_RDONLY rc %ld cf %d",path,fd,cf);
    if (!cf) {
        unsigned h[4]={0};
        long rc=s04_sys4(3,fd,(long)h,16,0,&cf);
        ps4abi_record("devact","header read rc %ld cf %d magic %08x SELF type nibble %u",
            rc,cf,h[0],(h[2]>>8)&15);
        rc=s04_sys4(6,fd,0,0,0,&cf);
        ps4abi_record("devact","close file rc %ld cf %d",rc,cf);
    }
}
