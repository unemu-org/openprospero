/* op-gf6.21: raw pre-ino64 file ABI, scalar flags and shm SIGBUS regression.
 * Run in an empty directory owned by the invoking shell (run.py).
 * No host headers: the layout below is the old ABI, not today's struct stat. */
#include "freebsd_test.h"
/* UF_NODUMP is owner-settable and supported by UFS (the guest /tmp filesystem). */
#define UF_NODUMP 0x00000001U
struct oldstat {
    unsigned int dev, ino;
    unsigned short mode, nlink;
    unsigned int uid, gid, rdev;
    struct fb_time atim, mtim, ctim;
    i64 size, blocks;
    int blksize;
    unsigned int flags, gen;
    int spare;
    struct fb_time birth;
};
struct oldstatfs {
    unsigned int version, type;
    u64 flags, bsize, iosize, blocks, bfree;
    i64 bavail, files, ffree, syncwrites, asyncwrites, syncreads, asyncreads;
    u64 spare[10]; unsigned int namemax, owner; int fsid[2];
    char charspare[80], fstypename[16], mntfrom[88], mnton[88];
};
struct flock9 { i64 start, len; int pid; short type, whence; int sysid; };
struct rlimit9 { u64 cur, max; };
_Static_assert(sizeof(struct oldstat) == 120, "old stat stride");
_Static_assert(__builtin_offsetof(struct oldstat, size) == 72, "old st_size");
_Static_assert(sizeof(struct oldstatfs) == 472, "old statfs stride");
_Static_assert(sizeof(struct flock9) == 32, "flock stride");
static struct { struct oldstat st; u64 guard; } st;
static char data[4096];
static int stat_ok(i64 result, int type, i64 size)
{
    return success(result) && (st.st.mode & 0170000) == type && st.st.size == size
        && st.guard == 0x123456789abcdef0UL;
}
/* Use the same name as the existing fixture so the runner's crash/timeout
 * cleanup covers this regression too. 480's rounded extent stays in force. */
static int shm_flag_pair(unsigned create_flags, unsigned reopen_flags)
{
    const char *name = "/op-gf6.21";
    i64 result = S(483,name,0,0);
    int ok = success(result) || error(result,2);
    if (!ok) return 0;
    i64 fd = S(482,name,create_flags,0600);
    int created = success(fd);
    i64 again = -1, addr = -1;
    int reopened = 0, mapped = 0;
    ok = created;
    if (created) {
        ok &= stat_ok(S(189,fd,&st.st,0),0100000,0);
        result = S(92,fd,3,0); /* F_GETFL */
        ok &= success(result) && result == 2;
        ok &= success(S(480,fd,0x1000,0));
        again = S(482,name,reopen_flags,0600);
        reopened = success(again);
        ok &= reopened;
        if (reopened) {
            /* Retail t6_shm_flag reports 4096 here; the VM still reports its
             * 16 KiB extent (ASSUMED policy in sce_shm.c, bead op-q8o.13). */
            ok &= stat_ok(S(189,again,&st.st,0),0100000,0x4000);
            result = S(92,again,3,0);
            ok &= success(result) && result == 2;
            addr = C(477,0,0x1000,3,1,again,0); /* MAP_SHARED */
            mapped = success(addr);
            ok &= mapped;
        }
    }
    if (mapped) ok &= success(S(73,addr,0x1000,0));
    if (reopened) ok &= success(S(6,again,0,0));
    if (created) ok &= success(S(6,fd,0,0));
    result = S(483,name,0,0);
    ok &= success(result) || (!created && error(result,2));
    return ok;
}
static int entries_ok(i64 len)
{
    int found = 0;
    if (!success(len) || len <= 0 || len > (i64)sizeof(data)) return 0;
    for (i64 p = 0; p < len;) {
        if (len - p < 9) return 0;
        unsigned int rec = (unsigned char)data[p+4] | ((unsigned char)data[p+5] << 8);
        unsigned int namelen = (unsigned char)data[p+7];
        if (rec < 8 + namelen + 1 || rec % 4 || rec > len-p || data[p+8+namelen]) return 0;
        if (namelen == 4 && same(data+p+8,"file",4) && data[p+6] == 8) found = 1;
        p += rec;
    }
    return found;
}
int main(long *ap)
{
    (void)ap;
    i64 fd = S(5,"file",0x602,0600); /* O_CREAT|O_TRUNC|O_RDWR */
    int ok = success(fd) && fd >= 3;
    check(ok, "files fixture opens a new regular file");
    if (!ok) return 1;
    st.guard = 0x123456789abcdef0UL;
    check(success(S(480,fd,16384,0)) && stat_ok(S(189,fd,&st.st,0),0100000,16384)
          && error(S(480,-1,1,0),9), "480 ftruncate grows a file and rejects a bad fd");
    check(stat_ok(S(189,fd,&st.st,0),0100000,16384) && error(S(189,-1,&st.st,0),9),
          "189 COMPAT11 fstat writes the old layout with a size and canary");
    check(stat_ok(S(188,"file",&st.st,0),0100000,16384) && error(S(188,"absent",&st.st,0),2),
          "188 COMPAT11 stat writes the old layout and reports ENOENT");
    check(success(S(479,"file",32,0)) && stat_ok(S(189,fd,&st.st,0),0100000,32)
          && error(S(479,"absent",1,0),2), "479 truncate changes size by path");
    check(C(476,fd,"abcd",4,7,0,0)==4 && !failed && error(C(476,-1,"x",1,0,0,0),9),
          "476 pwrite writes at a byte offset");
    check(C(475,fd,data,4,7,0,0) == 4 && !failed && same(data,"abcd",4)
          && error(C(475,-1,data,1,0,0,0),9), "475 pread reads at a byte offset");
    char first[2] = {0}, second[2] = {0};
    struct fb_iovec iov[2] = { {first,2}, {second,2} };
    struct fb_iovec tx[2] = {{"xy",2},{"zw",2}};
    check(C(290,fd,tx,2,12,0,0)==4 && !failed
          && error(C(290,-1,iov,2,0,0,0),9), "290 pwritev writes both old ABI vectors");
    check(C(289,fd,iov,2,12,0,0) == 4 && !failed && same(first,"xy",2) && same(second,"zw",2)
          && error(C(289,-1,iov,2,0,0,0),9), "289 preadv reads both old ABI vectors");
    ok = success(S(478,fd,7,0));
    check(S(120,fd,iov,2) == 4 && !failed && ok && same(first,"ab",2) && same(second,"cd",2)
          && error(S(120,-1,iov,2),9), "120 readv advances the offset across vectors");
    i64 copy = S(41,fd,0,0);
    check(success(copy) && copy != fd && error(S(41,-1,0,0),9), "41 dup creates an independent descriptor");
    check(success(S(90,fd,copy,0)) && stat_ok(S(189,copy,&st.st,0),0100000,32)
          && error(S(90,-1,copy,0),9), "90 dup2 replaces the destination descriptor");
    struct flock9 lk = {.type=3}; /* F_WRLCK; F_SETLK=12 */
    ok = success(S(92,copy,2,1)) && S(92,copy,1,0) == 1 && !failed; /* FD_CLOEXEC */
    ok &= success(S(92,fd,12,&lk));
    lk.type=2; /* F_UNLCK */
    ok &= success(S(92,fd,12,&lk));
    check(ok && error(S(92,-1,1,0),9), "92 fcntl round trips descriptor flags and accepts old flock");
    check(success(S(131,fd,6,0)) && success(S(131,fd,8,0)) && error(S(131,-1,8,0),9),
          "131 flock acquires and releases a nonblocking exclusive lock");
    check(success(S(95,fd,0,0)) && error(S(95,-1,0,0),9), "95 fsync flushes a regular file");
    /* b28ae4c3 replaced the withheld-sync policy with native sync(2), global
     * mount traversal included (contracts/orbis/syscalls.toml nr 36;
     * docs/research/s32-m3t4-child.md). It returns 0 and takes no arguments. */
    i64 synced = S(36,0,0,0);
    check(success(synced) && synced == 0, "36 sync is native and returns zero");
    i64 oldmask = S(60,0077,0,0);
    check(success(oldmask) && S(60,oldmask,0,0) == 0077 && !failed, "60 umask round trips old permission bits");
    check(success(S(15,"file",0640,0)) && stat_ok(S(188,"file",&st.st,0),0100000,32)
          && (st.st.mode & 0777) == 0640 && error(S(15,"absent",0600,0),2), "15 chmod changes old mode bits");
    check(success(S(124,fd,0600,0)) && stat_ok(S(189,fd,&st.st,0),0100000,32)
          && (st.st.mode & 0777) == 0600 && error(S(124,-1,0600,0),9), "124 fchmod changes descriptor permissions");
    check(success(S(16,"file",1234,2345)) && stat_ok(S(188,"file",&st.st,0),0100000,32)
          && st.st.uid==1234 && st.st.gid==2345 && error(S(16,"absent",1234,2345),2),
          "16 chown changes distinct uid and gid in the old stat layout");
    check(success(S(123,fd,3456,4567)) && stat_ok(S(189,fd,&st.st,0),0100000,32)
          && st.st.uid==3456 && st.st.gid==4567 && error(S(123,-1,3456,4567),9),
          "123 fchown changes distinct uid and gid in the old fstat layout");
    check(success(S(34,"file",UF_NODUMP,0)) && stat_ok(S(188,"file",&st.st,0),0100000,32)
          && st.st.flags == UF_NODUMP, "34 chflags sets UF_NODUMP in old stat flags");
    check(success(S(34,"file",0,0)) && stat_ok(S(188,"file",&st.st,0),0100000,32)
          && st.st.flags == 0 && error(S(34,"absent",0,0),2), "34 chflags accepts the old zero flag mask");
    check(success(S(35,fd,UF_NODUMP,0)) && stat_ok(S(189,fd,&st.st,0),0100000,32)
          && st.st.flags == UF_NODUMP, "35 fchflags sets UF_NODUMP in old fstat flags");
    check(success(S(35,fd,0,0)) && stat_ok(S(189,fd,&st.st,0),0100000,32)
          && st.st.flags == 0 && error(S(35,-1,0,0),9), "35 fchflags accepts the old zero flag mask");
    /* Even root cannot execute a regular file with no execute bits (vaccess). */
    check(success(S(33,"file",6,0)) && error(S(33,"file",1,0),13)
          && error(S(33,"absent",0,0),2), "33 access permits read write and denies execute without execute bits");
    check(success(S(9,"file","hard",0)) && stat_ok(S(188,"hard",&st.st,0),0100000,32)
          && st.st.nlink == 2 && error(S(9,"absent","bad",0),2), "9 link creates a hard link");
    check(success(S(57,"file","sym",0)) && error(S(57,0,"bad",0),14), "57 symlink creates a symbolic link");
    check(C(58,"sym",data,sizeof(data),0,0,0) == 4 && !failed && same(data,"file",4)
          && error(C(58,"absent",data,sizeof(data),0,0,0),2), "58 readlink returns link bytes without a terminator");
    check(stat_ok(S(190,"sym",&st.st,0),0120000,4) && error(S(190,"absent",&st.st,0),2),
          "190 COMPAT11 lstat preserves symbolic link type");
    check(success(S(254,"sym",4567,5678)) && stat_ok(S(190,"sym",&st.st,0),0120000,4)
          && st.st.uid==4567 && st.st.gid==5678
          && stat_ok(S(188,"file",&st.st,0),0100000,32) && st.st.uid==3456 && st.st.gid==4567
          && error(S(254,"absent",4567,5678),2), "254 lchown changes link owners and preserves target owners");
    check(success(S(274,"sym",0700,0)) && stat_ok(S(190,"sym",&st.st,0),0120000,4)
          && (st.st.mode & 0777) == 0700
          && stat_ok(S(188,"file",&st.st,0),0100000,32) && (st.st.mode & 0777) == 0600
          && error(S(274,"absent",0700,0),2), "274 lchmod handles a symbolic link");
    check(success(S(391,"sym",UF_NODUMP,0)) && stat_ok(S(190,"sym",&st.st,0),0120000,4)
          && st.st.flags == UF_NODUMP
          && stat_ok(S(188,"file",&st.st,0),0100000,32) && st.st.flags == 0,
          "391 lchflags sets link flags and preserves target flags");
    check(success(S(391,"sym",0,0)) && stat_ok(S(190,"sym",&st.st,0),0120000,4)
          && st.st.flags == 0
          && stat_ok(S(188,"file",&st.st,0),0100000,32) && st.st.flags == 0
          && error(S(391,"absent",0,0),2), "391 lchflags handles a symbolic link");
    struct fb_time tv[2] = {{1234567890,123000},{1234567891,456000}};
    check(success(S(138,"file",tv,0)) && stat_ok(S(188,"file",&st.st,0),0100000,32)
          && st.st.mtim.sec == tv[1].sec && st.st.mtim.frac == 456000000,
          "138 utimes converts old timeval microseconds");
    tv[1].sec+=3; tv[1].frac=123456;
    check(success(S(206,fd,tv,0)) && stat_ok(S(189,fd,&st.st,0),0100000,32)
          && st.st.mtim.sec==tv[1].sec && st.st.mtim.frac==123456000
          && error(S(206,-1,tv,0),9), "206 futimes changes and reads back mtime seconds and microseconds");
    check(success(S(276,"sym",tv,0)) && stat_ok(S(190,"sym",&st.st,0),0120000,4)
          && st.st.mtim.sec == tv[1].sec, "276 lutimes changes link timestamps");
    check(success(S(128,"hard","renamed",0)) && error(S(128,"absent","bad",0),2), "128 rename moves a directory entry");
    check(success(S(10,"renamed",0,0)) && error(S(10,"renamed",0,0),2), "10 unlink removes a directory entry");
    check(success(S(136,"dir",0700,0)) && error(S(136,"dir",0700,0),17), "136 mkdir creates a directory");
    i64 dir = S(5,".",0,0);
    check(success(S(12,"dir",0,0)) && error(S(12,"absent",0,0),2), "12 chdir enters a directory");
    check(success(S(13,dir,0,0)) && error(S(13,-1,0,0),9), "13 fchdir returns through a descriptor");
    check(success(S(326,data,sizeof(data),0)) && data[0] == '/' && error(S(326,data,1,0),22),
          "326 __getcwd returns an absolute nul terminated path");
    check(success(S(137,"dir",0,0)) && error(S(137,"dir",0,0),2), "137 rmdir removes an empty directory");
    check(S(191,"file",4,0) >= 255 && !failed && error(S(191,"absent",4,0),2), "191 pathconf reads old PC_NAME_MAX");
    check(S(192,fd,4,0) >= 255 && !failed && error(S(192,-1,4,0),9), "192 fpathconf reads old PC_NAME_MAX");
    i64 base = -1;
    check(entries_ok(C(196,dir,data,sizeof(data),&base,0,0)) && base == 0
          && error(C(196,-1,data,sizeof(data),&base,0,0),9), "196 COMPAT11 getdirentries returns old dirent records and base");
    S(478,dir,0,0);
    check(entries_ok(S(272,dir,data,sizeof(data))) && error(S(272,-1,data,sizeof(data)),9),
          "272 COMPAT11 getdents returns old dirent records");
    struct oldstatfs fs;
    check(success(S(396,".",&fs,0)) && fs.version == 0x20030518 && fs.bsize > 0
          && error(S(396,"absent",&fs,0),2), "396 COMPAT11 statfs returns the old filesystem layout");
    check(success(S(397,fd,&fs,0)) && fs.version == 0x20030518 && error(S(397,-1,&fs,0),9),
          "397 COMPAT11 fstatfs returns the old filesystem layout");
    struct { struct oldstatfs fs; unsigned char guard[472]; } mounts;
    for (u64 i = 0; i < sizeof(mounts); i++) ((unsigned char *)&mounts)[i] = 0xa5;
    i64 mountcount = S(395,0,0,2);
    ok = success(mountcount) && mountcount > 0;
    ok &= S(395,&mounts,0,2) == 0 && !failed;
    ok &= S(395,&mounts,471,2) == 0 && !failed && ((unsigned char *)&mounts)[0] == 0xa5;
    ok &= S(395,&mounts,943,1) == 1 && !failed && mounts.fs.version == 0x20030518
        && mounts.fs.bsize > 0;
    for (u64 i = 0; i < sizeof(mounts.guard); i++) ok &= mounts.guard[i] == 0xa5;
    /* enforce_statfs=2: only the jail root, with its path rewritten to '/'. */
    ok &= mountcount == 1;
    ok &= mounts.fs.mnton[0] == '/' && mounts.fs.mnton[1] == 0;
    ok &= error(S(395,1,472,2),14) && error(S(395,0,-1,2),22)
        && error(S(395,0,0,99),22);
    check(ok, "395 getfsstat bounds old records and preserves jail visibility");
    struct rlimit9 limits, saved_limits, bounded, observed;
    check(success(S(194,8,&limits,0)) && limits.cur > 2 && limits.cur <= limits.max
          && error(S(194,999,&limits,0),22), "194 getrlimit reads old RLIMIT_NOFILE");
    saved_limits=limits;
    bounded=limits;
    if (bounded.cur>64) bounded.cur=64;
    ok=success(S(195,8,&bounded,0)) && success(S(194,8,&observed,0))
        && observed.cur==bounded.cur && observed.max==bounded.max;
    i64 tablesize=S(89,0,0,0);
    int tablesize_ok=!failed && tablesize==(i64)bounded.cur;
    ok &= success(S(195,8,&saved_limits,0));
    check(ok && error(S(195,999,&limits,0),22), "195 setrlimit round trips a bounded old rlimit");
    check(tablesize_ok, "89 getdtablesize agrees with RLIMIT_NOFILE");
    /* All *at calls use a real directory fd and old AT_* values. */
    i64 at = C(499,dir,"at",0x602,0600,0,0);
    check(success(at) && at >= 3 && error(C(499,-1,"at",0,0,0,0),9), "499 openat creates a file relative to a directory fd");
    check(success(C(490,dir,"at",0640,0,0,0)) && error(C(490,-1,"at",0600,0,0,0),9), "490 fchmodat accepts old mode bits");
    check(success(C(491,dir,"at",5678,6789,0,0))
          && stat_ok(C(493,dir,"at",&st.st,0,0,0),0100000,0) && st.st.uid==5678 && st.st.gid==6789
          && error(C(491,-1,"at",5678,6789,0,0),9), "491 fchownat changes distinct owners through old fstatat");
    check(stat_ok(C(493,dir,"at",&st.st,0,0,0),0100000,0) && (st.st.mode & 0777) == 0640
          && error(C(493,-1,"at",&st.st,0,0,0),9), "493 COMPAT11 fstatat returns old stat relative to a directory fd");
    check(success(C(494,dir,"at",tv,0,0,0))
          && stat_ok(C(493,dir,"at",&st.st,0,0,0),0100000,0)
          && st.st.mtim.sec==tv[1].sec && st.st.mtim.frac==123456000
          && error(C(494,-1,"at",tv,0,0,0),9), "494 futimesat changes and reads back relative file mtime");
    ok=success(C(495,dir,"at",dir,"atlink",0,0))
        && stat_ok(C(493,dir,"at",&st.st,0,0,0),0100000,0) && st.st.nlink==2;
    unsigned int atino=st.st.ino;
    check(ok && stat_ok(C(493,dir,"atlink",&st.st,0,0,0),0100000,0)
          && st.st.nlink==2 && st.st.ino==atino
          && error(C(495,-1,"at",dir,"bad",0,0),9), "495 linkat reads back two links to the same regular inode");
    check(success(C(496,dir,"atdir",0700,0,0,0)) && success(C(493,dir,"atdir",&st.st,0,0,0))
          && (st.st.mode&0177777)==0040700 && st.st.nlink==2 && st.guard==0x123456789abcdef0UL
          && error(C(496,-1,"bad",0700,0,0,0),9), "496 mkdirat reads back directory type mode and link count");
    check(success(C(501,dir,"atlink",dir,"atmoved",0,0)) && error(C(501,-1,"at",dir,"bad",0,0),9), "501 renameat moves a relative entry");
    check(success(S(502,"at",dir,"atsym")) && S(58,"atsym",data,sizeof(data))==2 && !failed
          && same(data,"at",2) && stat_ok(S(190,"atsym",&st.st,0),0120000,2)
          && error(S(502,"at",-1,"bad"),9), "502 symlinkat reads back target bytes and symbolic link type");
    check(success(S(503,dir,"atmoved",0)) && success(S(503,dir,"atdir",0x800))
          && error(S(503,-1,"at",0),9), "503 unlinkat removes files and old AT_REMOVEDIR directories");
    /* Decisive title regression: a zero-size shm object must become writable. */
    i64 shm = S(482,1,2,0600);
    ok = success(shm) && shm >= 3 && stat_ok(S(189,shm,&st.st,0),0100000,0)
        && success(S(480,shm,16384,0));
    i64 addr = -1;
    if (ok) addr = C(477,0,16384,3,1,shm,0); /* MAP_SHARED */
    ok &= addr != -1 && !failed;
    if (ok) {
        volatile unsigned char *p = (void *)addr;
        p[0]=0x31; p[16383]=0x72;
        ok = p[0]==0x31 && p[16383]==0x72 && stat_ok(S(189,shm,&st.st,0),0100000,16384);
        S(73,addr,16384,0);
    }
    check(ok, "480 shm growth permits shared mapping writes without SIGBUS");
    /* MEASURED: tests/experiments/t6_shm_flag.expected. F_GETFD's retail
     * EINVAL is recorded there only; it is not part of this flag adapter. */
    ok = shm_flag_pair(0x202,0x200202);
    ok &= shm_flag_pair(0x200202,0x202);
    check(ok, "482 shm_open creates and reopens identically with the measured flag");
    ok = error(S(482,"/op-gf6.21",0x200000,0600),2);
    ok &= error(S(482,"/op-gf6.21",0x200002,0600),2);
    check(ok, "482 shm_open measured flag without O_CREAT preserves missing-name ENOENT");
    /* Named shm paths occupy a separate namespace from files. */
    i64 named = S(482,"/op-gf6.21",0xa02,0600); /* O_CREAT|O_EXCL|O_RDWR */
    ok = success(named);
    int named_created = ok;
    i64 exclusive = S(482,"/op-gf6.21",0x200a00,0600);
    int exclusive_created = success(exclusive);
    check(named_created && error(exclusive,17),
          "482 shm_open measured flag with O_EXCL preserves existing-name EEXIST");
    if (exclusive_created) close_fd(exclusive);
    check(ok && success(S(483,"/op-gf6.21",0,0)) && error(S(483,"/op-gf6.21",0,0),2),
          "483 shm_unlink removes a named shared memory object");
    if (named_created) close_fd(named);
    close_fd(shm); close_fd(at); close_fd(dir); close_fd(copy); close_fd(fd);
    return failures;
}
