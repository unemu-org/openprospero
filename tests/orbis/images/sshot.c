/* Owned descriptor tests for ShellUI's screenshot boot interface. */
#include "freebsd_test.h"
int main(void)
{
    i64 fd=S(5,"/dev/sshot",2,0);
    check(success(fd),"sshot Sony RDWR initializer open succeeds");
    if(failures) return 1;
    unsigned char envelope[112],saved[112];
    for(unsigned i=0;i<sizeof(envelope);i++) envelope[i]=saved[i]=(unsigned char)(i+1);
    const u64 commands[]={0xc0709d01,0xc0709d01^0x10000,0xc0709d01^0x40000000,0x20009dff};
    int ok=1;
    for(unsigned i=0;i<sizeof(commands)/sizeof(commands[0]);i++)
        ok &= error(S(54,fd,commands[i],envelope),25) && same(envelope,saved,sizeof(envelope));
    check(ok,"sshot unsupported capture and malformed commands preserve output");
    check(error(S(54,fd,0xc0709d01,1),14),"sshot invalid inline pointer faults before driver");
    check(error(S(3,fd,envelope,1),19) && error(S(4,fd,envelope,1),19) &&
          same(envelope,saved,sizeof(envelope)),"sshot refuses streams without touching bytes");
    check(error(C(477,0,0x4000,1,1,fd,0),22),"sshot refuses mapping");
    i64 duplicate=S(41,fd,0,0);close_fd(fd);
    check(success(duplicate) && error(S(54,duplicate,0xc0709d01,envelope),25),
          "sshot duplicate survives original close without admitting capture");
    close_fd(duplicate);
    fd=S(5,"/dev/sshot",2,0);
    check(success(fd),"sshot reopens after last close");close_fd(fd);
    return failures;
}
