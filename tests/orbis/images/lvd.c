/* S29.3: own preallocated image, raw Orbis syscalls, no Sony image bytes. */
#include "freebsd_test.h"
#include <stdint.h>
#include <compat/sce/sce_file.h>
#include <compat/sce/sce_lvd.h>

static const char *path="/user/.s29-lvd-image";
static const char *unitpath="/user/.s29-lvd-unit";
static unsigned char bytes[512], readback[512];
static char devpath[32];
/* Orbis 188 returns the 120-byte, pre-ino64 stat layout. */
struct node_stat {
    unsigned dev, ino;
    unsigned short mode, nlink;
    unsigned uid, gid, rdev;
    unsigned char rest[96];
};
_Static_assert(sizeof(struct node_stat)==120, "Orbis stat size");
static void number(u64 value,unsigned base)
{
    char buf[24];unsigned n=0;
    do{buf[n++]="0123456789abcdef"[value%base];value/=base;}while(value);
    while(n){char digit[2]={buf[--n],0};out(digit);}
}
static void open_diagnostic(i64 raw,int carry,unsigned flags)
{
    out("lvd open ");out(devpath);out(" flags=");number(flags,10);
    out(" raw=");if(raw<0)out("-");number(raw<0?0-(u64)raw:(u64)raw,10);
    out(" errno=");number(carry?(u64)raw:0,10);out("\n");
    struct node_stat st={0};
    i64 result=S(188,devpath,&st,0);int stat_failed=failed;
    out("lvd stat raw=");number((u64)result,10);
    out(" errno=");number(stat_failed?(u64)result:0,10);
    if(!stat_failed) {
        out(" mode=0");number(st.mode,8);
        out(" type=0");number(st.mode&0170000,8);
        out(" rdev=");number(st.rdev,10);
    }
    out("\n");
}
void *memcpy(void *dst,const void *src,u64 n)
{
    unsigned char *d=dst;const unsigned char *s=src;
    while(n--)*d++=*s++;
    return dst;
}
static int equal(const char *a,const char *b)
{ while(*a && *a==*b){a++;b++;}return *a==*b; }
static void device(unsigned unit)
{
    const char *prefix="/dev/lvd";unsigned n=0;
    while(prefix[n]){devpath[n]=prefix[n];n++;}
    char digits[10];unsigned count=0;
    do{digits[count++]=(char)('0'+unit%10);unit/=10;}while(unit);
    while(count)devpath[n++]=digits[--count];
    devpath[n]=0;
}
static int getunit(unsigned *unit)
{
    i64 f=S(5,unitpath,0,0);
    if(!success(f))return 0;
    int ok=S(3,f,unit,4)==4 && !failed;close_fd(f);return ok;
}
static int saveunit(unsigned unit)
{
    i64 f=S(5,unitpath,0x601,0600); /* O_CREAT|O_TRUNC|O_WRONLY */
    if(!success(f))return 0;
    int ok=S(4,f,&unit,4)==4 && !failed;close_fd(f);return ok;
}
int main(u64 *stack)
{
    char **argv=(char **)(stack+1);
    const char *mode=stack[0]>1?argv[1]:"title";
    if(equal(mode,"title")) {
        check(error(S(5,"/dev/lvdctl",2,0),1), "LVD title control open is refused with EPERM");
        return failures;
    }
    i64 ctl=S(5,"/dev/lvdctl",2,0);
    check(success(ctl), "LVD admitted system O_RDWR control open succeeds");
    if(failures)return 1;
    if(equal(mode,"foreign") || equal(mode,"cleanup")) {
        unsigned unit;
        if(!getunit(&unit)){close_fd(ctl);return 1;}
        struct sce_lvd_request a={.unit=unit};
        if(equal(mode,"foreign")) {
            check(error(S(54,ctl,SCE_LVD_DETACH,&a),1), "LVD wrong prison detach returns EPERM");
        } else {
            check(success(S(54,ctl,SCE_LVD_DETACH,&a)), "LVD owner detaches retained read-only unit");
            device(unit);
            check(error(S(5,devpath,0,0),2), "LVD read-only node is gone after detach");
            S(10,unitpath,0,0);S(10,path,0,0);
        }
        close_fd(ctl);return failures;
    }
    int live=0,second_live=0;unsigned unit=0,second_unit=0;
    i64 dev=-1;
    i64 file=S(5,path,0xa02,0600); /* O_CREAT|O_EXCL|O_RDWR */
    check(success(file), "LVD creates image in writable Sony jail tree");
    if(failures){close_fd(ctl);return 1;}
    struct sce_file_allocate_args alloc={65536,0,0x80,-2};
    check(success(S(54,file,SCE_FILE_ALLOCATE,&alloc)), "LVD preallocates image with file allocation ioctl");
    if(failures){close_fd(file);goto cleanup;}
    for(unsigned i=0;i<512;i++)bytes[i]=(unsigned char)i;
    check(S(4,file,bytes,512)==512 && !failed, "LVD writes initial bytes to backing file");
    close_fd(file);
    if(failures)goto cleanup;
    struct sce_lvd_descriptor d={.type=1,.count=1,.path=(u64)path,.length=65536};
    struct sce_lvd_request a={.blocksize=512,.blocksize2=512,.flags=0x14,
        .type=5,.count=1,.length=65536,.descriptor=(u64)&d};
    check(success(S(54,ctl,SCE_LVD_ATTACH,&a)), "LVD attaches preallocated image and returns unit");
    if(failures)goto cleanup;
    live=1;unit=a.unit;
    check(saveunit(a.unit), "LVD records first live unit for cleanup on probe failure");
    if(failures)goto cleanup;
    struct sce_lvd_request duplicate=a;
    duplicate.unit=0;duplicate.flags=0x1c;
    i64 duplicate_result=S(54,ctl,SCE_LVD_ATTACH,&duplicate);
    if(success(duplicate_result)){second_live=1;second_unit=duplicate.unit;}
    check(error(duplicate_result,16),
        "LVD read-only attach beside writable image returns EBUSY");
    if(failures)goto cleanup;
    device(a.unit);
    /* GEOM DEV denies raw disk writes at the Sony jail's securelevel 3. */
    i64 writefd=S(5,devpath,2,0);int write_failed=failed;
    int denied=error(writefd,1);
    if(write_failed)open_diagnostic(writefd,write_failed,2);
    else close_fd(writefd);
    check(denied, "LVD raw O_RDWR provider open is refused at jail securelevel 3");
    if(failures)goto cleanup;
    dev=S(5,devpath,0,0);int open_failed=failed;
    int opened=success(dev);
    if(!opened){open_diagnostic(dev,open_failed,0);dev=-1;}
    check(opened, "LVD provider opens O_RDONLY on attach return");
    if(failures)goto cleanup;
    check(S(3,dev,readback,512)==512 && !failed && same(bytes,readback,512),
        "LVD provider reads backing file bytes");
    if(failures)goto cleanup;
    struct sce_lvd_request detach={.unit=a.unit};
    check(error(S(54,ctl,SCE_LVD_DETACH,&detach),16), "LVD detach while provider is open returns EBUSY");
    if(failures)goto cleanup;
    close_fd(dev);dev=-1;
    i64 detached=S(54,ctl,SCE_LVD_DETACH,&detach);
    int detached_ok=success(detached);
    if(detached_ok)live=0;
    check(detached_ok, "LVD immediate detach after provider close succeeds");
    if(failures)goto cleanup;
    S(10,unitpath,0,0);
    check(error(S(5,devpath,0,0),2), "LVD node is gone after detach");
    check(error(S(54,ctl,SCE_LVD_DETACH,&detach),2), "LVD missing unit detach returns ENOENT");
    if(failures)goto cleanup;
    a.unit=0;a.flags=0x1c;
    check(success(S(54,ctl,SCE_LVD_ATTACH,&a)), "LVD read-only attachment succeeds");
    if(failures)goto cleanup;
    live=1;unit=a.unit;
    check(saveunit(a.unit), "LVD saves live unit for cross-prison ownership probe");
    if(failures)goto cleanup;
    duplicate=a;duplicate.unit=0;duplicate.flags=0x14;
    duplicate_result=S(54,ctl,SCE_LVD_ATTACH,&duplicate);
    if(success(duplicate_result)){second_live=1;second_unit=duplicate.unit;}
    check(error(duplicate_result,16),
        "LVD writable attach beside read-only image returns EBUSY");
    if(failures)goto cleanup;
    duplicate.flags=0x1c;
    int second=success(S(54,ctl,SCE_LVD_ATTACH,&duplicate));
    check(second, "LVD two read-only attachments of one image succeed");
    if(second) {
        second_live=1;second_unit=duplicate.unit;
        struct sce_lvd_request drop={.unit=duplicate.unit};
        int dropped=success(S(54,ctl,SCE_LVD_DETACH,&drop));
        if(dropped)second_live=0;
        check(dropped, "LVD detaches second read-only view");
    }
    if(failures)goto cleanup;
    close_fd(ctl);return failures;
cleanup:
    /* Never use a raw errno as an fd or leave an attached unit on failure. */
    close_fd(dev);
    if(second_live) {
        struct sce_lvd_request drop={.unit=second_unit};
        int dropped=success(S(54,ctl,SCE_LVD_DETACH,&drop));
        /* Failure path only: not a gate anchor, but a leak still fails. */
        if(!dropped)out("FAIL LVD failure cleanup leaves the second unit attached\n");
        if(dropped)second_live=0;
    }
    if(live) {
        struct sce_lvd_request drop={.unit=unit};
        int dropped=success(S(54,ctl,SCE_LVD_DETACH,&drop));
        if(!dropped)out("FAIL LVD failure cleanup leaves the unit attached\n");
        if(dropped)live=0;
    }
    if(!live && !second_live){S(10,unitpath,0,0);S(10,path,0,0);}
    close_fd(ctl);return 1;
}
