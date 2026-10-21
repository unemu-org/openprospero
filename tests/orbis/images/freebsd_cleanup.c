/* IPC cleanup before/after an image, including timeout/crash. Built natively
 * for prison0 and as freebsd_cleanup_guest for the Sony jail namespace. */
#include "sce_test.h"
int main(long *ap)
{
    (void)ap;
    int f, bad=0; i64 r;
    r=sc6(483,(i64)"/op-gf6.21",0,0,0,0,0,&f); bad |= f && r!=2;
    r=sc6(406,(i64)"/op-gf6.21-sem",0,0,0,0,0,&f); bad |= f && r!=2;
    r=sc6(462,(i64)"/op-gf6.21-mq",0,0,0,0,0,&f); bad |= f && r!=2;
    return bad;
}
