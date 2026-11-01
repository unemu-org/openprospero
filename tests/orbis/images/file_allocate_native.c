/* Native FreeBSD caller in the same Sony jail: ioctl remains ENOTTY. */
#include "freebsd_test.h"
#include <stdint.h>
#include <compat/sce/sce_file.h>
int main(void)
{
    const char *path = "/user/.s29-allocate-native-test";
    i64 fd = S(5,path,0xa02,0600);
    check(success(fd), "native image allocation fixture opens in Sony user tree");
    if (failures) return 1;
    struct sce_file_allocate_args arg = {32768,0,0x80,-2}, saved = arg;
    check(error(S(54,fd,SCE_FILE_ALLOCATE,&arg),25) && same(&arg,&saved,32),
        "native file ioctl remains ENOTTY with unchanged argument");
    /* SEEK_END observes length using the native ABI, independent of stat layout. */
    check(S(478,fd,0,2) == 0 && !failed,
        "native unsupported allocation ioctl leaves file length zero");
    close_fd(fd);
    check(success(S(10,path,0,0)), "native image allocation removes its fixture");
    return failures;
}
