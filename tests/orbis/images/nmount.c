/* Own Sony fixture: READ call shapes, ASSUMED refusal policy; t2-nmount.md. */
#include "freebsd_test.h"

static u64 length(const char *s) { u64 n = 0; while (s[n]) n++; return n; }
static int equal(const char *a, const char *b)
{ while (*a && *a == *b) { a++; b++; } return *a == *b; }
static struct fb_iovec opts[8];
static void pair(int i, const char *key, const char *value)
{
    opts[i] = (struct fb_iovec){(void *)key,length(key)+1};
    opts[i+1] = (struct fb_iovec){(void *)value,length(value)+1};
}
static void options(const char *type, const char *dest, const char *key, const char *source)
{ pair(0,"fstype",type); pair(2,"fspath",dest); pair(4,key,source); }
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
int main(u64 *stack)
{
    char **argv = (char **)(stack+1);
    const char *mode = stack[0] > 1 ? argv[1] : "title";
    if (equal(mode,"title")) {
        options("nullfs","/tmp/nmount-target","from","/data");
        check(error(S(378,opts,6,0),1), "nmount title Sony process is refused with EPERM");
        check(error(S(378,1,6,0),1), "nmount title is refused before copying options");
        check(error(S(22,1,0,0),1), "unmount title is refused before copying path");
        return failures;
    }
    if (equal(mode,"ordinary-root")) {
        options("nullfs","/user/data","target","/data");
        check(error(S(378,opts,6,0),1), "nmount requires a distinct mounted jail root");
        check(error(S(22,"/user/data",0,0),1), "unmount requires a distinct mounted jail root");
        return failures;
    }
    if (equal(mode,"confined")) {
        options("nullfs","/user/data","from","/tmp/orbis-nmount-outside");
        check(error(S(378,opts,6,0),2), "nmount host absolute source stays inside the smaller jail");
        options("nullfs","/tmp/orbis-nmount-outside","from","/data");
        check(error(S(378,opts,6,0),2), "nmount host absolute destination stays inside the smaller jail");
        options("nullfs","/user/data","from","/escape");
        check(error(S(378,opts,6,0),2), "nmount absolute symlink cannot escape the smaller jail");
        options("nullfs","/root-alias","from","/data");
        check(error(S(378,opts,6,0),16), "nmount symlink to jail root cannot cover it");
        check(error(S(22,"/escape",0,0),2), "unmount absolute symlink stays inside the smaller jail");
        check(error(S(22,"/root-alias",0,0),1), "unmount symlink cannot remove the jail root");
        check(!content("/tmp/orbis-nmount-outside/marker"), "nmount outside sentinel remains invisible");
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
        check(success(S(378,opts,6,0)), "nmount safe symlink to hostile destination succeeds");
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
    options("nullfs","/tmp/nmount-missing","from","/data");
    check(error(S(378,opts,6,0),2), "nmount native lookup errors propagate");
    options("nullfs","/tmp/nmount-readonly","from","/data");
    result = S(378,opts,6,1);
    int ok = !failed && result == 0;
    check(ok && error(S(5,"/tmp/nmount-readonly/new",0x601,0600),30),
          "nmount read-only flag reaches native nullfs");
    return failures;
}
