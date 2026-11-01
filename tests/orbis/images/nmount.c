/* Own Sony fixture: READ call shapes, ASSUMED refusal policy; t2-nmount.md. */
#include "freebsd_test.h"
#include <stdint.h>
#include <compat/sce/sce_file.h>
#include <compat/sce/sce_pfsctl.h>
#include <compat/sce/sce_lvd.h>

static u64 length(const char *s) { u64 n = 0; while (s[n]) n++; return n; }
static int equal(const char *a, const char *b)
{ while (*a && *a == *b) { a++; b++; } return *a == *b; }
static struct fb_iovec opts[20];
static void pair(int i, const char *key, const char *value)
{
    opts[i] = (struct fb_iovec){(void *)key,length(key)+1};
    opts[i+1] = (struct fb_iovec){(void *)value,length(value)+1};
}
static void options(const char *type, const char *dest, const char *key, const char *source)
{ pair(0,"fstype",type); pair(2,"fspath",dest); pair(4,key,source); }
static const char *devpath = "/mnt/sandbox/NPXS20001_000/dev";
static void devices(const char *dest)
{ pair(0,"fstype","devfs"); pair(2,"fspath",dest); }
static int content(const char *path)
{
    char buf[8] = {0};
    i64 fd = S(5,path,0,0);
    if (!success(fd)) return 0;
    i64 n = S(3,fd,buf,7);
    int ok = !failed && n == 7 && same(buf,"nmount\n",7);
    close_fd(fd);
    return ok;
}
/* S29.5: original save options; prison0 can mark a fresh image unclean. */
static char pfs_device[32], pfs_errmsg[255], pfs_statfs[472];
static const char *pfs_path="/mnt/pfs/s29-nmount";
static const char *pfs_alias="/mnt/sandbox/NPXS20001_000/savedata0";
static void pfs_options(void)
{
    pair(0,"fstype","pfs"); pair(2,"from",pfs_device); pair(4,"fspath",pfs_path);
    pair(6,"sigverify","0");
    pair(8,"ekpfs","0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
    pair(10,"mkeymode","SD"); pair(12,"budgetid","game");
    pair(14,"playgo","0"); pair(16,"disc","0");
    pair(18,"errmsg",""); opts[19]=(struct fb_iovec){pfs_errmsg,sizeof(pfs_errmsg)};
}
static void pfs_name(unsigned unit)
{
    const char *prefix="/dev/lvd";unsigned n=0,count=0;char digits[10];
    while(prefix[n]){pfs_device[n]=prefix[n];n++;}
    do{digits[count++]=(char)('0'+unit%10);unit/=10;}while(unit);
    while(count)pfs_device[n++]=digits[--count];pfs_device[n]=0;
}
static int pfs_mkdir(const char *path)
{
    i64 r=S(136,path,0700,0);return success(r)||error(r,17);
}
/* S29.6 / op-hdt.43: both retail create matrices, direct and via LNC nullfs.
 * Mask zero separates the table from the additional post-umask probe. */
static void pfs_create_case(const char *path, unsigned flags, unsigned mode)
{
    i64 fd=S(5,path,flags,mode);
    int created=success(fd), rejected=error(fd,22);
    close_fd(created?fd:-1);
    check((mode&0004)?created:rejected,"PFS retail create mode result");
    if(created) {
        check(success(S(10,path,0,0)),"PFS successful create unlinks");
    } else {
        /* Unlink distinguishes absence from an unreadable leftover file. */
        check(error(S(10,path,0,0),2),"PFS EINVAL leaves no file behind");
    }
}
static void pfs_create_test(const char *self,const char *path)
{
    static const unsigned modes[]={0400,0444,0600,0604,0606,0640,0644,
        0660,0664,0666,0700,0755,0777,0000};
    static const char * const names[]={"0400","0444","0600","0604","0606",
        "0640","0644","0660","0664","0666","0700","0755","0777","0000"};
    static const unsigned flags[]={0x601,0x201,0x602,0x202};
    static const unsigned first_modes[]={0600,0666,0777};
    /* 607 refuses a title its own visible regular file with EPERM before
     * the output pointer; a system process would copy out to 0 (EFAULT). */
    check(error(S(607,self,0,0),1),"PFS create probe uses title class");
    if(failures)return;
    out("PFS create matrix path ");out(path);out("\n");
    i64 mask=S(60,0,0,0);
    check(success(mask),"PFS create matrix clears umask");
    if(failures)return;
    for(unsigned i=0;i<sizeof(modes)/sizeof(modes[0]);i++) {
        out("PFS retail 0x202 mode ");out(names[i]);out("\n");
        pfs_create_case(path,0x202,modes[i]);
    }
    for(unsigned f=0;f<4;f++)for(unsigned m=0;m<3;m++)
        pfs_create_case(path,flags[f],first_modes[m]);
    /* New-file O_EXCL still goes through create; existing O_EXCL is EEXIST. */
    pfs_create_case(path,0xa02,0600);
    pfs_create_case(path,0xa02,0604);
    i64 fd=S(5,path,0x202,0666);int created=success(fd);
    check(created,"PFS existing-open fixture");close_fd(created?fd:-1);
    if(created) {
        static const unsigned opens[]={0,1,2,0x401,0x402,0x201,0x202,0x601,0x602};
        for(unsigned i=0;i<sizeof(opens)/sizeof(opens[0]);i++) {
            fd=S(5,path,opens[i],0000);int ok=success(fd);close_fd(ok?fd:-1);
            check(ok,"PFS existing open ignores create mode");
        }
        fd=S(5,path,0xa02,0000);int exclusive=error(fd,17);
        close_fd(success(fd)?fd:-1);
        check(exclusive,"PFS existing O_EXCL remains EEXIST");
        check(success(S(10,path,0,0)),"PFS existing file unlinks");
    }
    S(60,0004,0,0);
    fd=S(5,path,0x202,0666);int rejected=error(fd,22),created_masked=success(fd);
    close_fd(created_masked?fd:-1);
    check(rejected,"PFS create checks mode after umask (ASSUMED)");
    check(error(S(10,path,0,0),2),"PFS masked EINVAL leaves no file");
    S(60,mask,0,0);
}
static void pfs_title_create(const char *path)
{
    /* The mount owner runs at the ShellCore policy path. Exec the unlisted
     * probe path to assign the default title profile, as other title probes
     * do; fork alone would retain ShellCore's system class. */
    i64 pid=S(2,0,0,0);
    int forked=success(pid);
    check(forked,"PFS forks title create probe");
    if(!forked)return;
    if(pid==0) {
        const char *args[]={"/root/orbis/nmount","pfs-create",path,0};
        S(59,args[0],args,0);
        sys_exit(90);
    }
    int status=-1;
    check(S(7,pid,&status,0)==pid && !failed && status==0,
        "PFS title create matrix exits successfully");
}
/* phase 0: complete test; 1: format only; 2: mount prison0-patched image. */
static int pfs_test(int phase)
{
    const char *image="/user/.s29-nmount-image";
    const char *file_path="/mnt/pfs/s29-nmount/persist";
    const char *alias_file="/mnt/sandbox/NPXS20001_000/savedata0/persist";
    const u64 size=96*32768+32*1024*1024;
    i64 file=-1,ctl=-1,format=-1;int attached=0,mounted=0,aliased=0;
    struct sce_lvd_request detach={0};
    check(pfs_mkdir("/mnt/pfs") && pfs_mkdir(pfs_path) && pfs_mkdir(pfs_alias),
        "PFS caller creates mountpoints before nmount");
    if(failures)return 1;
    if(phase!=2) {
        file=S(5,image,0xa02,0600);
        check(success(file),"PFS creates its own image");
        if(failures)return 1;
        struct sce_file_allocate_args allocate={size,0,0x80,-2};
        check(success(S(54,file,SCE_FILE_ALLOCATE,&allocate)),"PFS preallocates image");
        close_fd(file);file=-1;if(failures)goto cleanup;
        format=S(5,"/dev/pfsctldev",0,0);
        check(success(format),"PFS opens formatter");if(failures){format=-1;goto cleanup;}
        struct sce_pfs_format f={.length=size,.field400=0x400,.blocksize=0x8000,
            .one3c=1,.three40=3,.one44=1,.options={1,0,1,1,1,0,0,0},.path=(u64)image};
        check(success(S(54,format,SCE_PFS_FORMAT,&f)),"PFS formats through pfsctldev");
        close_fd(format);format=-1;if(failures)goto cleanup;
        if(phase==1)return 0; /* Leave the unattached image for prison0. */
    }
    ctl=S(5,"/dev/lvdctl",2,0);
    check(success(ctl),"PFS opens LVD control");if(failures){ctl=-1;goto cleanup;}
    struct sce_lvd_descriptor d={.type=1,.count=1,.path=(u64)image,.length=size};
    /* Second attach is a fresh unit lookup over the same persistent file.
     * Third attach verifies the read-only mount flag separately. */
    for(unsigned pass=0;pass<3;pass++) {
        struct sce_lvd_request a={.blocksize=4096,.blocksize2=4096,
            .flags=pass==2?0x1c:0x14,.type=5,.count=1,.length=size,.descriptor=(u64)&d};
        check(success(S(54,ctl,SCE_LVD_ATTACH,&a)),"PFS attaches formatted save image");
        if(failures)goto cleanup;
        attached=1;detach.unit=a.unit;pfs_name(a.unit);pfs_options();
        i64 r=S(378,opts,20,pass==2?1:0);
        int ok=success(r);if(ok)mounted=1;
        if(!ok){out("PFS errmsg: ");out(pfs_errmsg);out("\n");}
        check(ok,phase==2 && pass==0?"PFS unclean image nmount flags zero succeeds":"PFS nmount accepts the ten READ pairs");if(failures)goto cleanup;
        check(success(S(396,pfs_path,pfs_statfs,0)) &&
            equal(pfs_statfs+296,pfs_device) && equal(pfs_statfs+280,"ufs"),
            "PFS statfs preserves /dev/lvdN and native ufs type");
        if(failures)goto cleanup;
        if(pass==0) {
            pfs_title_create("/mnt/pfs/s29-nmount/create-matrix");
            if(failures)goto cleanup;
            file=S(5,file_path,0x601,0604);ok=success(file);
            if(!ok)file=-1;
            if(ok)ok=S(4,file,"nmount\n",7)==7 && !failed;
            close_fd(file);file=-1;
            check(ok && content(file_path),"PFS writable mount file roundtrip");
        } else {
            check(content(file_path),"PFS file persists after unmount detach and second attach");
        }
        if(failures)goto cleanup;
        options("nullfs",pfs_alias,"target",pfs_path);
        r=S(378,opts,6,0);ok=success(r);if(ok)aliased=1;
        check(ok && content(alias_file),"PFS LNC nullfs savedata0 alias reads save file");
        if(failures)goto cleanup;
        if(pass==0) {
            /* ShellCore's own metadata creates must accept mode 0600. */
            const char *system_file="/mnt/sandbox/NPXS20001_000/savedata0/system-create";
            file=S(5,system_file,0x602,0600);ok=success(file);
            close_fd(ok?file:-1);file=-1;
            check(ok,"PFS ShellCore alias create without S_IROTH succeeds");
            if(ok)check(success(S(10,system_file,0,0)),"PFS ShellCore file unlinks");
            if(failures)goto cleanup;
            pfs_title_create("/mnt/sandbox/NPXS20001_000/savedata0/create-matrix");
            if(failures)goto cleanup;
        }
        ok=success(S(22,pfs_alias,0,0));if(ok)aliased=0;
        check(ok,"PFS unmounts LNC savedata0 alias first");if(failures)goto cleanup;
        if(pass==2) {
            file=S(5,"/mnt/pfs/s29-nmount/ro-probe",0x601,0604);
            ok=error(file,30);if(!failed)close_fd(file);file=-1;
            check(ok,"PFS MNT_RDONLY refuses writes");if(failures)goto cleanup;
        }
        ok=success(S(22,pfs_path,pass==1?0x80000:0,0));if(ok)mounted=0;
        check(ok,pass==1?"PFS force unmount 0x80000 succeeds":"PFS unmount flags zero succeeds");
        if(failures)goto cleanup;
        check(error(S(22,pfs_path,0x80000,0),1),"PFS removed mount record cannot be reused");
        if(failures)goto cleanup;
        ok=success(S(54,ctl,SCE_LVD_DETACH,&detach));if(ok)attached=0;
        check(ok,"PFS detaches after unmount");if(failures)goto cleanup;
    }
cleanup:
    close_fd(file);close_fd(format);
    if(aliased && success(S(22,pfs_alias,0,0)))aliased=0;
    if(mounted && !aliased && success(S(22,pfs_path,0,0)))mounted=0;
    if(attached && !mounted && success(S(54,ctl,SCE_LVD_DETACH,&detach)))attached=0;
    close_fd(ctl);
    if(!attached && !mounted && !aliased) {
        S(10,image,0,0);S(137,pfs_path,0,0);S(137,pfs_alias,0,0);
    }
    if(!failures)out("nmount: PFS persistence, native statfs, LNC alias and force PASS\n");
    return failures;
}

int main(u64 *stack)
{
    char **argv = (char **)(stack+1);
    const char *mode = stack[0] > 1 ? argv[1] : "title";
    if (equal(mode,"pfs-create")) {
        if(stack[0]!=3)return 1;
        pfs_create_test(argv[0],argv[2]);return failures;
    }
    if (equal(mode,"pfs")) return pfs_test(0);
    if (equal(mode,"pfs-prepare")) return pfs_test(1);
    if (equal(mode,"pfs-unclean")) return pfs_test(2);
    if (equal(mode,"firmware")) {
        /* Run from /mini-syscore.elf: /system is mounted and removed here.
         * Private clean providers only; no original firmware is launched. */
        const char *dest = argv[2], *source = argv[3];
        char created[1024];
        u64 n = length(dest);
        for (u64 i=0; i<n; i++) created[i]=dest[i];
        const char *tail="/firmware-write-probe";
        for (u64 i=0; i<=length(tail); i++) created[n+i]=tail[i];
        for (int flags=0; flags<=0x10000000; flags+=0x10000000) {
            options("ufs",dest,"from",source);
            check(success(S(378,opts,6,flags)), "nmount UFS firmware request without dry_run succeeds read-only");
            i64 fd=S(5,created,0x601,0600);
            check(error(fd,30), "nmount UFS cannot produce a writable firmware mount");
            close_fd(failed ? -1 : fd);
            if (equal(dest,"/system")) {
                fd=S(5,"/system/sys/SceSysCore.elf",0x401,0);
                check(error(fd,30), "nmount firmware refuses replacing trusted SysCore executable");
                close_fd(failed ? -1 : fd);
            }
            check(error(S(378,opts,6,flags|0x10000),22), "nmount firmware refuses MNT_UPDATE to rw");
            pair(6,"rw",""); opts[7]=(struct fb_iovec){0,0};
            check(error(S(378,opts,8,flags),22), "nmount firmware refuses explicit rw option");
            check(success(S(22,dest,0,0)), "unmount read-only firmware succeeds");
            check(error(S(378,opts,6,flags|0x10000),22), "nmount firmware refuses rw update after unmount");
        }
        /* Mini's P request still validates UFS and unmounts before F. */
        options("ufs",dest,"from",source);
        pair(6,"alloc_policy","zone");
        pair(8,"nocrypt","yes"); pair(10,"compressedfile","yes");
        pair(12,"inhibit_rebuild",""); opts[13]=(struct fb_iovec){0,0};
        pair(14,"dry_run",""); opts[15]=(struct fb_iovec){0,0};
        check(success(S(378,opts,16,0x10000000)), "nmount mini UFS dry_run request still succeeds");
        check(error(S(5,created,0x601,0600),30), "nmount mini UFS validation mount stays read-only");
        check(success(S(22,dest,0,0)), "unmount mini UFS validation succeeds");
        for (int count=14; count<=18; count+=4) {
            options("exfatfs",dest,"from",source);
            pair(6,"large","yes"); pair(8,"timezone","static");
            pair(10,"async",""); pair(12,"ignoreacl","");
            pair(14,"dirmask","511"); pair(16,"mask","511");
            check(success(S(378,opts,count,count==18 ? 1 : 0)), "nmount mini exfatfs firmware request still succeeds");
            check(error(S(5,created,0x601,0600),30), "nmount mini exfatfs firmware mount stays read-only");
            check(success(S(22,dest,0,0)), "unmount mini exfatfs firmware succeeds");
        }
        return failures;
    }
    if (equal(mode,"title")) {
        options("nullfs","/tmp/nmount-target","from","/data");
        check(error(S(378,opts,6,0),1), "nmount title Sony process is refused with EPERM");
        check(error(S(378,1,6,0),1), "nmount title is refused before copying options");
        check(error(S(22,1,0,0),1), "unmount title is refused before copying path");
        devices(devpath);
        check(error(S(378,opts,4,0),1), "nmount title cannot publish sandbox devices");
        options("nullfs","/mnt/sandbox/NPXS20001_000/yqDfRmVrtg/common/cert",
                "target","/system/common/cert");
        pair(6,"ro",""); opts[7] = (struct fb_iovec){0,0};
        check(error(S(378,opts,8,0),1), "nmount title cannot publish LNC views");
        return failures;
    }
    if (equal(mode,"ordinary-root")) {
        options("nullfs","/user/data","target","/data");
        check(error(S(378,opts,6,0),1), "nmount requires a distinct mounted jail root");
        check(error(S(22,"/user/data",0,0),1), "unmount requires a distinct mounted jail root");
        return failures;
    }
    if (equal(mode,"confined")) {
        const char *view = "/mnt/sandbox/NPXS20001_000/view";
        i64 dir = S(5,view,0x20000,0); /* O_DIRECTORY: fixture must exist. */
        check(success(dir), "nmount source-confinement destination exists");
        close_fd(dir);
        options("nullfs","/mnt/sandbox/NPXS20001_000/view","from","/tmp/orbis-nmount-outside");
        check(error(S(378,opts,6,0),2), "nmount host absolute source stays inside the smaller jail");
        check(content("/mnt/sandbox/NPXS20001_000/view/underlay") &&
              error(S(22,view,0,0),1), "nmount refused absolute source leaves destination unmounted");
        options("nullfs","/tmp/orbis-nmount-outside","from","/data");
        check(error(S(378,opts,6,0),1), "nmount host absolute destination stays inside the smaller jail");
        options("nullfs","/mnt/sandbox/NPXS20001_000/view","from","/escape");
        check(error(S(378,opts,6,0),2), "nmount absolute symlink cannot escape the smaller jail");
        check(content("/mnt/sandbox/NPXS20001_000/view/underlay") &&
              error(S(22,view,0,0),1), "nmount refused symlink source leaves destination unmounted");
        options("nullfs","/mnt/sandbox/NPXS20001_000/root-alias","from","/data");
        check(error(S(378,opts,6,0),62), "nmount symlink to jail root cannot cover it");
        check(error(S(22,"/escape",0,0),2), "unmount absolute symlink stays inside the smaller jail");
        check(error(S(22,"/mnt/sandbox/NPXS20001_000/root-alias",0,0),1), "unmount symlink cannot remove the jail root");
        check(!content("/tmp/orbis-nmount-outside/marker"), "nmount outside sentinel remains invisible");
        devices(devpath);
        check(error(S(378,opts,4,0),1), "nmount devfs refuses jail without a filtering ruleset");
        return failures;
    }
    if (equal(mode,"confined-devfs")) {
        devices(devpath);
        check(success(S(378,opts,4,0)), "nmount native devfs stays inside smaller jail");
        i64 fd = S(5,"/mnt/sandbox/NPXS20001_000/dev/null",2,0);
        check(success(fd) && success(S(4,fd,"x",1)), "nmount confined devfs device I/O works");
        close_fd(fd);
        check(success(S(22,devpath,0,0)), "unmount confined native devfs succeeds");
        devices("/mnt/sandbox/escape/dev");
        check(error(S(378,opts,4,0),62), "nmount native devfs destination symlink stays jailed");
        devices("/mnt/sandbox/root/dev");
        check(error(S(378,opts,4,0),62), "nmount native devfs symlink cannot cover jail root");
        return failures;
    }
    if (equal(mode,"devfs")) {
        const char *underlay = "/mnt/sandbox/NPXS20001_000/dev/underlay";
        devices(devpath);
        check(success(S(378,opts,4,0)) && !content(underlay),
              "nmount LNC devfs request publishes jailed devices");
        check(error(S(378,opts,4,0),16), "nmount devfs refuses stacking");
        i64 fd = S(5,"/mnt/sandbox/NPXS20001_000/dev/null",2,0);
        check(success(fd) && success(S(4,fd,"x",1)), "nmount devfs null device works");
        check(error(S(22,devpath,0,0),16), "unmount busy devfs stays tracked");
        close_fd(fd);
        fd = S(5,"/mnt/sandbox/NPXS20001_000/dev/dipsw",0,0);
        check(success(fd), "nmount devfs retains Sony device visibility");
        close_fd(fd);
        const char *hidden[] = {"/mnt/sandbox/NPXS20001_000/dev/mem",
            "/mnt/sandbox/NPXS20001_000/dev/kmem", "/mnt/sandbox/NPXS20001_000/dev/io",
            "/mnt/sandbox/NPXS20001_000/dev/vtbd0"};
        for (int i = 0; i < 4; i++)
            check(error(S(5,hidden[i],0,0),2), "nmount devfs preserves hidden host devices");
        check(success(S(22,devpath,0,0)) && content(underlay),
              "unmount devfs restores underlying directory");
        check(error(S(22,devpath,0,0),1), "unmount devfs identity cannot be reused");
        check(success(S(378,opts,4,0)), "nmount devfs remount is tracked for lifecycle cleanup");
        int hostname[] = {1,10};
        check(error(C(202,hostname,2,0,0,"openprospero",12),1),
              "nmount devfs restores calling thread jail privileges");
        check(error(S(378,opts,4,1),22) && error(S(378,opts,4,8),22),
              "nmount devfs refuses flags");
        pair(4,"target","/dev");
        check(error(S(378,opts,6,0),22), "nmount devfs refuses source options");
        pair(4,"ruleset","0");
        check(error(S(378,opts,6,0),22), "nmount devfs refuses ruleset control");
        pair(4,"ro",""); opts[5] = (struct fb_iovec){0,0};
        check(error(S(378,opts,6,0),22), "nmount devfs refuses nullfs ro option");
        pair(4,"export","host");
        check(error(S(378,opts,6,0),22), "nmount devfs refuses extra options");
        devices(devpath); pair(2,"fstype","devfs");
        check(error(S(378,opts,4,0),22), "nmount devfs refuses duplicate fields");
        devices(devpath); opts[3].len--;
        check(error(S(378,opts,4,0),22), "nmount devfs refuses unterminated path");
        devices(devpath);
        check(error(S(378,1,4,0),14), "nmount devfs bad iov pointer gives EFAULT");
        const char *bad[] = {"/dev", "/tmp/nmount-target", "/mnt/sandbox/a/b/dev",
            "/mnt/sandbox/../dev", "/jails/sony/mnt/sandbox/a/dev"};
        for (int i = 0; i < 5; i++) {
            devices(bad[i]);
            check(error(S(378,opts,4,0),1), "nmount devfs refuses other destinations");
        }
        pair(0,"fstype","nullfs");
        check(error(S(378,opts,4,0),22), "nmount four iovecs do not relax nullfs requirements");
        pair(0,"fstype","tmpfs");
        check(error(S(378,opts,4,0),22), "nmount source-less tmpfs remains refused");
        return failures;
    }
    if (equal(mode,"view")) {
        const char *source = argv[2], *dest = argv[3];
        int ro = equal(argv[4],"ro");
        int flags = stack[0] > 6 && equal(argv[6],"1") ? 1 : 0;
        int ro_option = ro && !flags;
        char marker[1024], created[1024];
        u64 n = length(dest);
        for (u64 i = 0; i < n; i++) marker[i] = created[i] = dest[i];
        const char *tail = "/view-marker";
        for (u64 i = 0; i <= length(tail); i++) marker[n+i] = tail[i];
        tail = "/view-created";
        for (u64 i = 0; i <= length(tail); i++) created[n+i] = tail[i];
        options("nullfs",dest,"target",source);
        if (ro_option) { pair(6,"ro",""); opts[7] = (struct fb_iovec){0,0}; }
        int count = ro_option ? 8 : 6;
        check(success(S(378,opts,count,flags)) && content(marker),
              "nmount LNC view exposes its jailed source");
        check(error(S(378,opts,count,flags),16), "nmount LNC view cannot cover an existing mount");
        i64 fd = S(5,created,0x601,0600);
        check(ro ? error(fd,30) : success(fd), "nmount LNC view honours requested read-only option");
        if (!ro && !failed) { close_fd(fd); S(10,created,0,0); }
        check(success(S(22,dest,0,0)), "unmount LNC view removes tracked mount");
        if (stack[0] < 6 || !equal(argv[5],"remove"))
            check(success(S(378,opts,count,flags)), "nmount LNC view remains tracked for jail stop");
        return failures;
    }
    if (equal(mode,"view-refusals")) {
        const char *dest = "/mnt/sandbox/NPXS20001_000/yqDfRmVrtg/common/cert";
        const char *bad[] = {"/tmp/nmount-target", "/mnt/sandbox", "/mnt/sandbox/a_00/x",
            "/mnt/sandbox/a_0000/x", "/mnt/sandbox/a_00x/x", "/mnt/sandbox/_000/x",
            "/mnt/sandbox/a_000", "/mnt/sandbox/NPXS20001_000/../x", "/user/data"};
        for (int i = 0; i < 9; i++) {
            options("nullfs",bad[i],"target","/system/common/cert");
            check(error(S(378,opts,6,0),1), "nmount view refuses destinations outside launch subtree");
        }
        options("nullfs",dest,"target","/system/common/cert");
        pair(6,"rw",""); opts[7] = (struct fb_iovec){0,0};
        check(error(S(378,opts,8,0),22), "nmount view refuses unknown flag option");
        pair(6,"ro","1");
        check(error(S(378,opts,8,0),22), "nmount view refuses valued ro option");
        pair(6,"budgetid","bigapp");
        check(error(S(378,opts,8,0),22), "nmount view refuses budget controls");
        options("nullfs",dest,"target","/data/marker");
        check(error(S(378,opts,6,0),20), "nmount view requires an existing source directory");
        options("nullfs","/mnt/sandbox/NPXS20001_000/no-mkdir","target","/data");
        check(error(S(378,opts,6,0),2), "nmount view requires caller-created destination");
        return failures;
    }
    if (equal(mode,"diagnostics")) {
        options("unmeasuredfs","/tmp/nmount-target","from","/data");
        check(error(S(378,opts,6,0),45), "nmount low-rate unknown type diagnostic is refused");
        options("nullfs","/tmp/nmount-target","from","/../../tmp/orbis-nmount-outside");
        check(error(S(378,opts,6,0),1), "nmount low-rate traversal diagnostic is refused");
        return failures;
    }
    if (equal(mode,"nonroot")) {
        check(success(S(23,1,0,0)), "nmount nonroot fixture drops uid");
        check(error(S(378,1,6,0),1) && error(S(22,1,0,0),1),
              "nmount and unmount refuse nonroot system Sony before copying arguments");
        return failures;
    }
    if (equal(mode,"foreign")) {
        check(error(S(22,"/user/data",0,0),1), "unmount refuses a foreign replacement at a formerly owned path");
        return failures;
    }
    if (equal(mode,"hostile-alias")) {
        options("nullfs",argv[2],"from","/data");
        check(error(S(378,opts,6,0),62), "nmount refuses symlinked destination component");
        return failures;
    }
    int shell = equal(mode,"shellcore");
    const char *dest = shell ? "/mnt/sandbox/NPXS20001_000/app0" : "/user/data";
    const char *from = shell ? "/system_ex/app/NPXS20001" : "/data";
    const char *marker = shell ? "/mnt/sandbox/NPXS20001_000/app0/marker" : "/user/data/marker";
    options("nullfs",dest,"target",from);
    i64 result = S(378,opts,6,0);
    check(!failed && result == 0 && content(marker),
          "nmount system Sony measured aliases expose content");
    check(error(S(378,opts,6,0),16), "nmount repeated mount refuses stacking with EBUSY");
    i64 held = S(5,marker,0,0);
    check(success(held) && error(S(22,dest,0,0),16) && content(marker),
          "unmount busy alias stays mounted and tracked");
    close_fd(held);
    check(error(S(22,dest,0x80000,0),22) && error(S(22,dest,0x08000000,0),22),
          "unmount force and by-fsid flags are refused");
    check(error(S(22,1,0,0),14), "unmount bad path pointer gives EFAULT");
    check(error(S(22,marker,0,0),1), "unmount non-root leaf cannot remove its containing mount");
    check(error(S(22,"/dev",0,0),1) && error(S(22,"/",0,0),1)
          && error(S(22,"/tmp",0,0),1), "unmount refuses devfs root and foreign filesystem");
    check(error(S(22,"/../../tmp/orbis-nmount-outside",0,0),1)
          && error(S(22,"/jails/sony/user/data",0,0),1),
          "unmount refuses traversal and recursive jail paths");
    check(success(S(22,dest,0,0)) && !content(marker),
          "unmount system Sony removes its tracked alias");
    check(error(S(22,dest,0,0),1), "unmount removed identity cannot be reused");
    check(success(S(378,opts,6,0)) && content(marker), "unmount allows a fresh measured alias after removal");
    int hostname[] = {1,10};
    check(error(C(202,hostname,2,0,0,"openprospero",12),1),
          "nmount and unmount restore calling thread jail privileges after success and failure");
    options("unmeasuredfs","/tmp/nmount-target","from","/data");
    check(error(S(378,opts,6,0),45), "nmount unknown fstype is refused with EOPNOTSUPP");
    options("nullfs","/tmp/nmount-target","from","/../../tmp/orbis-nmount-outside");
    check(error(S(378,opts,6,0),1), "nmount outside source traversal is refused");
    options("nullfs","/../../tmp/orbis-nmount-outside","from","/data");
    check(error(S(378,opts,6,0),1), "nmount outside destination traversal is refused");
    options("nullfs","/tmp/nmount-target","from","/data");
    check(error(S(378,1,6,0),14), "nmount bad iovec pointer gives EFAULT");
    check(error(S(378,opts,5,0),22) && error(S(378,opts,100,0),22),
          "nmount rejects odd and oversized iovec counts");
    opts[1].len = 6;
    check(error(S(378,opts,6,0),22), "nmount unterminated option value is refused");
    options("nullfs","/tmp/nmount-target","from","/data");
    pair(6,"export","host");
    check(error(S(378,opts,8,0),22), "nmount unknown options are refused");
    pair(6,"target","/data");
    check(error(S(378,opts,8,0),22), "nmount duplicate source aliases are refused");
    options("nullfs","/tmp/nmount-target","from","/data");
    check(error(S(378,opts,6,0x10000),22), "nmount update flags are refused");
    options("nullfs","/jails/sony/tmp/nmount-target","from","/data");
    check(error(S(378,opts,6,0),1), "nmount host jail prefix is refused");
    options("nullfs","/dev/new-mount","from","/data");
    check(error(S(378,opts,6,0),1), "nmount device namespace is refused");
    const char *hostile[] = {"/tmp/alias\\057", "/tmp/white space",
                             "/tmp/line\nname", "/tmp/tab\tname"};
    for (int i = 0; i < 4; i++) {
        options("nullfs",hostile[i],"from","/data");
        check(error(S(378,opts,6,0),1), "nmount hostile destination spelling is refused");
    }
    options("nullfs","/mnt/sandbox/NPXS20001_000/missing","from","/data");
    check(error(S(378,opts,6,0),2), "nmount native lookup errors propagate");
    options("nullfs","/mnt/sandbox/NPXS20001_000/readonly","from","/data");
    result = S(378,opts,6,1);
    int ok = !failed && result == 0;
    check(ok && error(S(5,"/mnt/sandbox/NPXS20001_000/readonly/new",0x601,0600),30),
          "nmount read-only flag reaches native nullfs");
    return failures;
}
