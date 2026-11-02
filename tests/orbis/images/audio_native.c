/* Native callers never resolve the personality's aout alias. */
#include "freebsd_test.h"
int main(void)
{
    (void)same;
    i64 fd=S(5,"/dev/dsp0",1,0);
    check(success(fd), "Audio native caller can open the real sink");
    close_fd(fd);
    check(error(S(5,"/dev/aout0",1,0),2), "Audio native aout0 lookup returns ENOENT");
    return failures;
}
