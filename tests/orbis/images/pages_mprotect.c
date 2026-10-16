/* S07: mprotect of 16 bytes at +0x2000 of a 16 KiB page must cover the whole 16 KiB page: the
 * write to byte 0 afterwards faults (SIGBUS on FreeBSD, exit status 138). Exit 0 would mean the
 * protection stayed at 4 KiB granularity. */
#include "sce_test.h"

int main(void)
{
    int f;
    i64 a = sc6(NR_MMAP, 0, 0x4000, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0, &f);
    if (f)
        return 1;
    sc6(NR_MPROTECT, a + 0x2000, 0x10, PROT_READ, 0, 0, 0, &f);
    out("pages_mprotect: writing byte 0 of a page protected through +0x2000\n");
    ((volatile char *)a)[0] = 1;
    out("pages_mprotect: the write went through\n");
    return 0;
}
