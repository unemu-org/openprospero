/* Authored S27 client of the original NetCtl server, not a service mock.
 * C+770 submits method 0x2000d with zero descriptors (kind 0x8041).
 * S+2d5879..2d5880 publishes bank 0, mask 2 on Disconnect completion.
 * The observer verifies publication to the real ShellUI connection;
 * this authored connection is only a request stimulus. C+27c3/2bef maps
 * notification mask 2 to private event 3.
 * IPMI syscall layouts are the existing S22/S23 contracts. */
#include "ipmi_test.h"
static void hex(unsigned n)
{
    char b[9];
    for(unsigned i=0;i<8;i++) b[i]="0123456789abcdef"[(n>>(28-4*i))&15];
    b[8]=0;out(b);
}
static void report(const char *name,int rc)
{ out("netctl-probe ");out(name);out(" 0x");hex((unsigned)rc);out("\n"); }
int main(u64 *initial)
{
    (void)initial;
    /* READ C+1a93: seven banks. I+11b0..1223 defaults: zero flag and
     * queues, one sync/async slot, capacities 3840 (I+7540). Match these
     * connection semantics rather than reusing another fixture's flags. */
    struct sce_ipmi_client_config cfg=client_config();
    cfg.parameter=7;cfg.flags=0;cfg.queues=0;cfg.queue_size[0]=0;cfg.user_data=0;
    cfg.sync_input=cfg.sync_output=cfg.async_input=cfg.async_output=3840;
    unsigned char object[256]={0};
    struct sce_ipmi_create create={PTR(object),PTR("SceNetCtl"),PTR(&cfg)};
    int kid=-1,e=call(2,-1,&create,24,&kid);
    report("create",e);if(e)return 91;
    int result=SENTINEL,handshake=SENTINEL;unsigned timeout=2000000;
    struct sce_ipmi_connect connect={0,0,PTR(&handshake),PTR(&timeout)};
    e=call(0x400,kid,&connect,32,&result);
    report("connect",e);report("handshake",handshake);
    if(e || handshake)return 92;
    int method=SENTINEL;
    struct sce_ipmi_invoke invoke={.method=0x2000d,.result=PTR(&method),.mode=1};
    result=SENTINEL;
    e=call(0x320,kid,&invoke,sizeof(invoke),&result);
    report("disconnect-transport",e);report("disconnect-method",method);
    if(e || method)return 94;
    report("requested",1);
    check(1,"original NetCtl server accepts the sourced Disconnect request");
    pause_ms(1000); /* observe completion separately on the real UI connection */
    check(!simple(3,kid),"NetCtl diagnostic client releases its connection");
    return fails;
}
