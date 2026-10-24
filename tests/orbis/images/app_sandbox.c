/* Own kernel fixture, not a title environment (ADR-014). */
#include "freebsd_test.h"
#include "../dynlib/sandbox_path.c"

#ifdef APP_SANDBOX_DYNAMIC
extern int bootdep_value(void);
__attribute__((section(".data.sce_process_param"), aligned(16), used))
static struct { u64 size; unsigned magic, entries; u64 sdk, rest[7]; }
process_param = { 0x50, 0x4942524f, 1, 0x01000051, {0} };
#endif

static const char source[] = "/system_ex/app/NPXS20001/eboot.bin";
static const char root[] = "/mnt/sandbox/NPXS20001_000";
static int equal(const char *a, const char *b)
{ while (*a && *a == *b) { a++; b++; } return *a == *b; }
static u64 length(const char *s) { u64 n=0; while (s[n]) n++; return n; }
static int mount_view(const char *from, const char *to)
{
    const char *v[] = {"fstype",from ? "nullfs" : "devfs","fspath",to,"target",from};
    int count=from ? 6 : 4;
    struct fb_iovec iov[6];
    for (int i=0; i<count; i++) iov[i]=(struct fb_iovec){(void *)v[i],length(v[i])+1};
    int ok=success(S(378,iov,count,0));
    if (ok) {
        /* Journal each successful mount, including partial setup failures. */
        out("sandbox-owned-mount: "); out(to); out("\n");
    }
    return ok;
}
static int exists(const char *name)
{
    i64 fd=S(5,name,0,0);
    int ok=success(fd);
    if (ok) close_fd(fd);
    return ok;
}
static void terminals(void)
{
    const char *paths[]={"/dev/console","/dev/deci_stdin",
                         "/dev/deci_stdout","/dev/deci_stderr"};
    const char *markers[]={"OP-SANDBOX-CONSOLE\n",0,
                          "OP-SANDBOX-STDOUT\n","OP-SANDBOX-STDERR\n"};
    int modes[]={2,0,1,1}, ok=1;
    for (unsigned i=0; i<4; i++) {
        i64 fd=S(5,paths[i],modes[i],0);
        if (!success(fd)) { ok=0; continue; }
        if (markers[i]) {
            i64 n=S(4,fd,markers[i],length(markers[i]));
            ok &= success(n) && n==(i64)length(markers[i]);
        }
        close_fd(fd);
    }
    check(ok,"sandbox Sony process opens console and deci nodes and writes markers");
    check(error(S(5,"/dev/nmdm-orbis-sony-consoleB",0,0),2) &&
          error(S(5,"/dev/nmdm-orbis-sony-deciB",0,0),2) &&
          error(S(5,"/dev/mem",0,0),2) && error(S(5,"/dev/vtbd0",0,0),2),
          "sandbox devfs keeps B sides and host memory and disk hidden");
}
int main(u64 *stack)
{
    char **argv=(char **)(stack+1);
    const char *mode=stack[0]>1 ? argv[1] : "title";
    if (equal(mode,"after") || equal(mode,"after-shellui")) {
        int shellui=equal(mode,"after-shellui");
        terminals();
#ifdef APP_SANDBOX_DYNAMIC
        check(bootdep_value()==(shellui ? 0x53595354 : 0x53454c46),
              "sandbox dynamic runtime bootstrap and executable import binding succeed");
#endif
        /* Independent retail +0x00..+0x40 expectations; never copy the opaque tail. */
        u64 info[18];
        for (unsigned i=0;i<18;i++) info[i]=0xa5a5a5a5a5a5a5a5UL;
        const u64 measured[9]={0x380000000000000fUL,0x40001c0000000000UL,
            0x850000000000ff00UL,0,0,0x4000400080000000UL,
            0x8000000000000000UL,0x0400000000000001UL,0xf0000000ffff4000UL};
        int identity=success(S(587,0,info,0));
        for (unsigned i=0;i<17;i++) {
            u64 want=shellui && i<9 ? measured[i] : (!shellui && i==1 ? 1UL<<61 : 0);
            identity &= info[i]==want;
        }
        check(identity && info[17]==0xa5a5a5a5a5a5a5a5UL &&
              S(610,-1,0,0)==(shellui ? 2 : 0) && !failed,
              "sandbox backing vnode selects measured authinfo ptype and zero policy tail");
        check(exists("/app0/eboot.bin") && !exists(source) &&
              !exists("/../../tmp/app-sandbox-outside"),
              "59 synthetic Sony ELF runs with confined application paths");
        char word[16]={'x','x'}; u64 capacity=16;
        check(S(585,0,0,0)==1 && !failed &&
              success(S(602,0,word,&capacity)) && same(word,"yqDfRmVrtg",11) &&
              capacity==16 && exists("/yqDfRmVrtg/common/lib/sandbox-marker"),
              "585 and 602 retain firmware launch identity after chroot and exec");
        check(shellui ? error(S(602,(void *)1,0,0),14) :
              error(S(602,"012345azAZ",0,0),1),
              "602 execed profile controls setter admission");
        int handle=testkernel_load_system_module();
        check(handle>0 && success(S(595,handle,0,0)),
              "594 loads and unloads a module through the queried word common lib view");
        check(error(S(600,source,0,0),shellui ? 2 : 1) && error(S(61,"/",0,0),1),
              "sandbox exec clears preparation and recomputes system or title admission");
        if (!failures) out(shellui ?
            "sandbox: ShellUI backing identity and libkernel_sys PASS\n" :
            "sandbox: other eboot backing identity and libkernel PASS\n");
        return failures;
    }
    if (equal(mode,"title")) {
        char word[2]={'x','x'}; u64 capacity=2;
        check(S(585,0,0,0)==0 && !failed && success(S(602,0,word,&capacity)) &&
              same(word,"\0x",2) && error(S(602,(void *)1,0,0),1),
              "585 and 602 direct title keeps empty word and refuses setter");
        check(error(S(600,1,0,0),1) && error(S(61,1,0,0),1),
              "600 and 61 refuse title callers before accessing paths");
        return failures;
    }
    check(mount_view("/system_ex/app/NPXS20001",
                    "/mnt/sandbox/NPXS20001_000/app0") &&
          mount_view("/system/common/sandbox-fixture-lib",
                    "/mnt/sandbox/NPXS20001_000/yqDfRmVrtg/common/lib") &&
          mount_view(0,"/mnt/sandbox/NPXS20001_000/dev"),
          "sandbox fixture publishes app0 and system libraries and devfs through nmount");
    check(error(S(61,root,0,0),1),"61 requires process-local 600 preparation");
    for (int shellui=1;shellui>=0;shellui--) {
        if (!shellui) {
            check(success(S(22,"/mnt/sandbox/NPXS20001_000/app0",0,0)) &&
                  mount_view("/system_ex/app/NPXS20002", "/mnt/sandbox/NPXS20001_000/app0"),
                  "sandbox same app0 view remounts a different backing eboot for negative control");
        }
        i64 pid=S(2,0,0,0);
        check(success(pid),"sandbox Sony copying fork succeeds");
        if (failed || pid<0) return 1;
        if (pid==0) {
            check(success(S(602,"yqDfRmVrtg",0,0)) && S(585,0,0,0)==1 && !failed,
                  "602 system child installs the firmware word before chroot and exec");
            const char *badwords[]={"", "short", "12345678901", "../abcdefg",
                "12345/7890", "123456789_", "123456789-", "123456789 ", "123456789\n"};
            int valid=1;
            for (unsigned i=0; i<sizeof(badwords)/sizeof(*badwords); i++)
                valid &= error(S(602,badwords[i],0,0),22);
            check(valid && error(S(602,(void *)1,0,0),14),
                  "602 refuses invalid word length charset and pointer");
            char word[16]; u64 capacity=10;
            check(error(S(602,0,word,&capacity),22) && capacity==10,
                  "602 short getter capacity fails without changing capacity");
            capacity=16;
            check(success(S(602,0,word,&capacity)) && same(word,"yqDfRmVrtg",11),
                  "602 failed setters preserve the installed word");
            i64 grandchild=S(2,0,0,0);
            if (!failed && grandchild==0) {
                capacity=16;
                return !(success(S(602,0,word,&capacity)) && same(word,"yqDfRmVrtg",11) &&
                    success(S(602,"012345azAZ",0,0)));
            }
            int grandstatus=-1;
            check(grandchild>0 && S(7,grandchild,&grandstatus,0)==grandchild && !failed &&
                  grandstatus==0 && success(S(602,0,word,&capacity)) &&
                  same(word,"yqDfRmVrtg",11),
                  "602 copying fork inherits word and child replacement leaves parent unchanged");
            char *missing[]={"/no-sandbox-exec",0};
            check(error(S(59,missing[0],missing,0),2) &&
                  success(S(602,0,word,&capacity)) && same(word,"yqDfRmVrtg",11),
                  "602 failed exec preserves firmware launch identity");
            check(error(S(600,1,0,0),14) && error(S(600,0,0,0),14),
                  "600 invalid input pointers are EFAULT");
            const char *bad[]={"relative","/","/system_ex//app/eboot.bin",
                "/system_ex/../system/sys/SceSysCore.elf","/jails/sony/file",
                "/system_ex/app/NPXS20001/eboot.bin/","/tmp/white space"};
            int ok=1;
            for (unsigned i=0; i<sizeof(bad)/sizeof(*bad); i++)
                ok &= error(S(600,bad[i],0,0),22);
            check(ok,"600 refuses ambiguous and unsafe source paths");
            check(error(S(600,"/no-sandbox-source",0,0),2) &&
                  error(S(600,"/system_ex",0,0),22) &&
                  error(S(600,"/dev/null",0,0),22) &&
                  error(S(600,"/tmp/app-sandbox-outside",0,0),8),
                  "600 refuses missing nonregular and nonimage sources");
            static char too_long[1025];
            for (unsigned i=0; i<sizeof(too_long)-1; i++) too_long[i]='a';
            check(error(S(600,too_long,0,0),63),"600 bounded copy rejects an overlong source");
            check(success(S(600,source,0,0)) && exists(source) &&
                  exists("/tmp/app-sandbox-outside"),
                  "600 prepares the source executable without changing root");
            check(error(S(600,1,0,0),14),"600 failed replacement preserves preparation");
            check(error(S(61,1,0,0),14) &&
                  error(S(61,"/no-sandbox-root",0,0),2) &&
                  error(S(61,source,0,0),20),
                  "61 native lookup refuses invalid missing and nondirectory roots");
            check(success(S(61,root,0,0)) && success(S(12,"/",0,0)),
                  "61 native chroot and chdir enter the application root");
            if (failures) return 1;
            terminals();
            if (failures) return 1;
            char *args[]={"/app0/eboot.bin",shellui ? "after-shellui" : "after",0};
            S(59,args[0],args,0);
            out("FAIL 59 sandbox exec returned\n");
            return 1;
        }
        int status=-1;
        check(S(7,pid,&status,0)==pid && !failed && status==0,
              "sandbox child exec exits successfully and is reaped");
    }
    check(error(S(61,root,0,0),1) && exists(source) &&
          exists("/tmp/app-sandbox-outside"),
          "child preparation and chroot leave parent state and root unchanged");
    check(success(S(22,"/mnt/sandbox/NPXS20001_000/yqDfRmVrtg/common/lib",0,0)) &&
          success(S(22,"/mnt/sandbox/NPXS20001_000/app0",0,0)),
          "sandbox fixture unmounts adapter-owned views after child exit");
    return failures;
}
