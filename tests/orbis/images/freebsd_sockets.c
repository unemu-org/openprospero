/* op-gf6.21: BSD sockaddr/msghdr, IPv4 loopback and local socketpairs.
 * The guest never needs an external network; run.py bounds the whole image. */
#include "freebsd_test.h"
struct addr4 { unsigned char len, family; unsigned short port; unsigned int addr; char zero[8]; };
struct msg9 {
    void *name; unsigned int namelen;
    struct fb_iovec *iov; int iovlen;
    void *control; unsigned int controllen; int flags;
};
struct poll9 { int fd; short events, revents; };
_Static_assert(sizeof(struct addr4)==16, "sockaddr_in");
_Static_assert(sizeof(struct msg9)==48, "msghdr");
_Static_assert(__builtin_offsetof(struct msg9, iov)==16, "msg_iov");
_Static_assert(__builtin_offsetof(struct msg9, control)==32, "msg_control");
_Static_assert(sizeof(struct poll9)==8, "pollfd");
static int pipe10(i64 *writefd)
{
    i64 nr=42, second=0;
    unsigned char carry;
    __asm__ volatile("syscall\n\tsetc %1" : "+a"(nr), "=qm"(carry), "+d"(second)
                     : : "rcx","r11","r8","r9","r10","memory","cc");
    *writefd=second;
    return carry ? -1 : (int)nr;
}
int main(long *ap)
{
    (void)ap;
    int pair[2]={-1,-1}; char buf[8]={0}; int ok;
    i64 server=S(97,2,1,0); /* AF_INET SOCK_STREAM */
    check(success(server) && server>=3 && error(S(97,-1,1,0),47),
          "97 socket creates an IPv4 TCP descriptor and rejects an unknown family");
    if (server<3) return 1;
    struct addr4 addr={16,2,0,0x0100007f,{0}}; /* 127.0.0.1, ephemeral port */
    check(success(S(104,server,&addr,sizeof(addr))) && error(S(104,-1,&addr,sizeof(addr)),9),
          "104 bind accepts BSD length and family bytes on loopback");
    unsigned int len=sizeof(addr);
    check(success(S(32,server,&addr,&len)) && len==16 && addr.family==2 && addr.port!=0
          && error(S(32,-1,&addr,&len),9), "32 getsockname returns the bound ephemeral port");
    check(success(S(106,server,1,0)) && error(S(106,-1,1,0),9), "106 listen enables a local TCP listener");
    i64 client=S(97,2,1,0);
    check(success(S(98,client,&addr,sizeof(addr))) && error(S(98,-1,&addr,sizeof(addr)),9),
          "98 connect completes a loopback TCP handshake");
    struct addr4 peer={0}; len=sizeof(peer);
    i64 accepted=S(30,server,&peer,&len);
    check(success(accepted) && accepted>=3 && len==16 && peer.family==2
          && error(S(30,-1,&peer,&len),9), "30 accept returns a connected socket and BSD peer address");
    len=sizeof(peer);
    check(success(S(31,client,&peer,&len)) && len==16 && peer.port==addr.port
          && error(S(31,-1,&peer,&len),9), "31 getpeername returns the connected server port");
    int yes=1, got=0;
    check(success(C(105,client,0xffff,8,&yes,sizeof(yes),0))
          && error(C(105,-1,0xffff,8,&yes,sizeof(yes),0),9), "105 setsockopt accepts BSD SOL_SOCKET SO_KEEPALIVE");
    len=sizeof(got);
    check(success(C(118,client,0xffff,8,&got,&len,0)) && len==4 && got!=0
          && error(C(118,-1,0xffff,8,&got,&len,0),9), "118 getsockopt returns the enabled BSD option");
    check(success(C(133,client,"tcp",3,0,0,0))
          && error(C(133,-1,"x",1,0,0,0),9), "133 sendto writes connected stream bytes");
    check(C(29,accepted,buf,3,0x40,0,0)==3 && !failed && same(buf,"tcp",3)
          && error(C(29,-1,buf,1,0,0,0),9), "29 recvfrom reads connected stream bytes with MSG_WAITALL");
    struct fb_iovec tx[2]={{"ab",2},{"cd",2}}, rx[2]={{buf,2},{buf+2,2}};
    struct msg9 msg={.iov=tx,.iovlen=2};
    check(S(28,client,&msg,0)==4 && !failed && error(S(28,-1,&msg,0),9),
          "28 sendmsg reads the old msghdr and both iovecs");
    msg.iov=rx;
    check(S(27,accepted,&msg,0x40)==4 && !failed && same(buf,"abcd",4) && msg.flags==0x40
          && msg.iov==rx && msg.iovlen==2 && msg.namelen==0 && msg.controllen==0
          && rx[0].base==buf && rx[0].len==2 && rx[1].base==buf+2 && rx[1].len==2
          && error(S(27,-1,&msg,0),9), "27 recvmsg writes the old msghdr and both iovecs");
    check(success(S(134,client,1,0)) && S(3,accepted,buf,1)==0 && !failed
          && error(S(134,-1,1,0),9), "134 shutdown produces peer EOF");
    check(success(C(135,1,1,0,pair,0,0)) && pair[0]>=3 && pair[1]>=3 && pair[0]!=pair[1]
          && error(C(135,-1,1,0,pair,0,0),47), "135 socketpair creates two connected local descriptors");
    if (pair[0]<3 || pair[1]<3) return 1;
    struct poll9 polls[3]={{pair[1],1,0},{-1,1,99},{999999,1,0}};
    ok=S(209,polls,3,0)==1 && !failed && polls[0].revents==0 && polls[1].revents==0
        && polls[2].revents==0x20; /* POLLNVAL */
    ok &= S(4,pair[0],"p",1)==1 && !failed;
    check(S(209,polls,1,0)==1 && !failed && (polls[0].revents&1) && ok
          && error(S(209,1,1,0),14), "209 poll reports readiness and POLLNVAL and ignores negative fds");
    u64 readset[16]={0}, mask[16]={0}; struct fb_time zero={0};
    int bit=pair[1];
    if (bit>=1024) return 1;
    mask[bit/64]=1UL<<(bit%64);
    for (int i=0;i<16;i++) readset[i]=mask[i];
    check(C(93,bit+1,readset,0,0,&zero,0)==1 && !failed && same(readset,mask,sizeof(mask))
          && error(C(93,-1,0,0,0,&zero,0),22), "93 select uses BSD fd_set words and timeval timeout");
    for (int i=0;i<16;i++) readset[i]=mask[i];
    struct fb_sigset signals={{0}};
    check(C(522,bit+1,readset,0,0,&zero,&signals)==1 && !failed && same(readset,mask,sizeof(mask))
          && error(C(522,-1,0,0,0,&zero,&signals),22), "522 pselect uses timespec and the old sigset mask");
    i64 writer=-1; int reader=pipe10(&writer);
    ok=reader>=3 && writer>=3 && reader!=writer;
    if (ok) ok=S(4,writer,"pipe",4)==4 && !failed && S(3,reader,buf,4)==4 && !failed && same(buf,"pipe",4);
    check(ok, "42 COMPAT10 pipe returns two registers and transfers bytes");
    close_fd(reader); close_fd(writer); close_fd(pair[0]); close_fd(pair[1]);
    close_fd(accepted); close_fd(client); close_fd(server);
    return failures;
}
