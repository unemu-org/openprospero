/* Native FFS doubles: real scratch admission before generic publication. */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#define MNT_RDONLY 1
#define MNT_UPDATE 0x10000
#define KASSERT(x,msg) assert(x)
struct cdev { int unused; } scratch, persistent;
struct ufsmount { struct cdev *um_dev; };
struct mount { uint64_t mnt_flag; struct ufsmount ufs; int locked; };
#define VFSTOUFS(mp) (&(mp)->ufs)
#define MNT_ILOCK(mp) do { assert(!(mp)->locked);(mp)->locked=1; } while(0)
#define MNT_IUNLOCK(mp) do { assert((mp)->locked);(mp)->locked=0; } while(0)
static struct cdev *initial_lookup, *update_lookup;
static int writes, calls, initial_error, update_error;
static int VFS_MOUNT(struct mount *mp)
{
    assert(!mp->locked);calls++;
    if(!(mp->mnt_flag&MNT_UPDATE)){
        /* Native FFS can resolve a replaced pathname. It must start ro. */
        assert(mp->mnt_flag&MNT_RDONLY);
        if(initial_error)return initial_error;
        mp->ufs.um_dev=initial_lookup;
    }else{
        /* Native ffs_mount compares ndp.ni_vp->v_rdev with um_odevvp's
         * cdev before the rw g_access; model that independently here. */
        assert(mp->ufs.um_dev==&scratch);
        if(update_lookup!=mp->ufs.um_dev)return EINVAL;
        if(update_error)return update_error;
        mp->mnt_flag&=~MNT_RDONLY;
        writes++;
    }
    return 0;
}
/* PRODUCTION */
static void check(bool readonly,int first,int second,int fail,int expected)
{
    struct mount mp={.mnt_flag=readonly?MNT_RDONLY:0};
    int post=-1;
    calls=writes=0;initial_error=0;update_error=fail;
    initial_lookup=first?&persistent:&scratch;
    update_lookup=second?&persistent:&scratch;
    int error=sce_mount_native(&mp,&scratch,mp.mnt_flag,&post);
    assert(!error && post==expected && !(mp.mnt_flag&MNT_UPDATE));
    assert(writes==(!readonly && !expected));
    if(expected || readonly)assert(mp.mnt_flag&MNT_RDONLY);
    assert(calls==(!readonly && !first?2:1));
    /* The caller receives a post-mount error, so it unmounts the ro probe
     * instead of publishing it. No writable persistent access ever occurred. */
}
int main(void)
{
    for(int ro=0;ro<=1;ro++){
        check(ro,0,0,0,0);
        check(ro,1,0,0,EPERM); /* Replacement before native initial lookup. */
        check(ro,1,1,0,EPERM);
        check(ro,0,1,0,ro?0:EINVAL); /* Replacement during rw promotion. */
        check(ro,0,0,EBUSY,ro?0:EBUSY);
    }
    struct mount mp={0};int post;
    initial_error=EINVAL;
    assert(sce_mount_native(&mp,&scratch,0,&post)==EINVAL && !post);
    return 0;
}
