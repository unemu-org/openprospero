/* Own native fixture for the optional S24 observer, never original firmware.
 * Build with build.build_native + images/native_crt.S; run in a private VM.
 * The real compositor is never started in this probe test. */
#include "freebsd_test.h"
struct local_addr { unsigned char len, family; char path[104]; };
struct message {
    void *name; unsigned int namelen; unsigned int pad;
    struct fb_iovec *iov; int iovlen; unsigned int pad2;
    void *control; unsigned int controllen; int flags;
};
static struct local_addr target = {sizeof(struct local_addr), 1, "/system_tmp/GnmCompositor"};
static struct local_addr other = {sizeof(struct local_addr), 1, "/system_tmp/OtherProbe"};
static unsigned char payload[96];
static unsigned char buffer[128];
static int exercise(struct local_addr *addr, int repeat) {
    S(10,addr->path,0,0);
    i64 listener=S(97,1,1,0),client=S(97,1,1,0);
    if(!success(S(104,listener,addr,sizeof(*addr))) ||
       !success(S(106,listener,4,0)) ||
       !success(S(98,client,addr,sizeof(*addr)))) return 1;
    i64 server=S(30,listener,0,0);
    if(!success(server)) return 1;
    i64 alias=S(41,client,0,0);close_fd(client);client=alias;
    /* Empty and short vectors exercise saving the original uio, which the
     * kernel advances, and embedded NULs must survive the hex output. */
    struct fb_iovec vec[3]={{payload,0},{payload,3},{payload+3,9}};
    struct message msg={0,0,0,vec,3,0,0,0,0};
    if(!success(S(28,client,&msg,0)) || !success(S(3,server,buffer,12))) return 1;
    if(!success(S(4,server,payload,5))) return 1;
    struct fb_iovec receive[2]={{buffer,2},{buffer+2,10}};
    msg.iov=receive;msg.iovlen=2;
    if(!success(S(27,client,&msg,0))) return 1;
    /* Both endpoints and both directions share a connection quota. */
    for(int i=0;i<repeat;i++)
        if(!success(S(4,client,payload,sizeof(payload))) ||
           !success(S(3,server,buffer,sizeof(payload)))) return 1;
    close_fd(client);
    if(!success(S(3,server,buffer,1))) return 1; /* EOF, no payload. */
    close_fd(server);close_fd(listener);S(10,addr->path,0,0);
    return 0;
}
int main(long *ap) {
    (void)ap;(void)error;(void)same;(void)check;(void)failures;
    for(unsigned i=0;i<sizeof(payload);i++) payload[i]=(unsigned char)i;
    if(exercise(&other,1)) return 1;
    for(int i=0;i<4;i++) if(exercise(&target,40)) return 2;
    out("gnm-ipc-probe-ok\n");return 0;
}
