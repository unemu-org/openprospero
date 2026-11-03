/* Own SysCore fixture launches the same probe with listed and title profiles. */
#include "trophy_diag.h"

static u64 length(const char *s) { u64 n=0; while (s[n]) n++; return n; }
static int view(const char *step,const char *from,const char *to)
{
    const char *v[]={"fstype","nullfs","fspath",to,"target",from};
    struct fb_iovec iov[6];
    for (int i=0;i<6;i++) iov[i]=(struct fb_iovec){(void *)v[i],length(v[i])+1};
    if (!require_ok(step,"nmount(378)",S(378,iov,6,0))) {
        out("mount source="); out(from); out(" target="); out(to); out("\n");
        return 0;
    }
    out("trophy-owned-mount: "); out(to); out("\n");
    return 1;
}

int main(void)
{
    /* nmount admits launch roots ending in '_' and exactly three digits. */
    const char *root="/mnt/sandbox/trophy-subst_000";
    const char *app="/mnt/sandbox/trophy-subst_000/app0";
    const char *lib="/mnt/sandbox/trophy-subst_000/yqDfRmVrtg/common/lib";
    char word[16]; u64 capacity=sizeof(word);
    i64 rc=S(602,0,word,&capacity);
    if (!require_ok("launcher","get word(602)",rc)) return 1;
    if (!same(word,"\0",1)) return fail("launcher","initial word empty",word[0],0);
    rc=S(61,root,0,0);
    if (!error(rc,1)) return fail("launcher","unprepared chroot(61), expected EPERM",rc,failed ? (int)rc : 0);
    check(1,"trophy substitution launcher starts without word or preparation");
    if (!view("lib-view","/system/common/trophy-subst-lib",lib)) return 1;
    for (int system=1;system>=0;system--) {
        const char *step=system ? "system" : "title";
        const char *source=system ? "/system_ex/app/NPXS20001/eboot.bin" :
                                   "/system_ex/app/NPXS20002/eboot.bin";
        if (!view(step,system ? "/system_ex/app/NPXS20001" : "/system_ex/app/NPXS20002",app)) return 1;
        i64 pid=S(2,0,0,0);
        if (!require_ok(step,"fork(2)",pid)) return 1;
        if (pid==0) {
            if (!require_ok(step,"set word(602)",S(602,"yqDfRmVrtg",0,0))) return 1;
            if (!require_ok(step,"prepare source(600)",S(600,source,0,0))) return 1;
            if (!require_ok(step,"chroot(61)",S(61,root,0,0))) return 1;
            if (!require_ok(step,"chdir(12)",S(12,"/",0,0))) return 1;
            char *args[]={"/app0/eboot.bin",system ? "system" : "title",0};
            rc=S(59,args[0],args,0);
            return fail(step,"execve(59) returned",rc,failed ? (int)rc : 0);
        }
        int status=-1;
        rc=S(7,pid,&status,0);
        if (!require_ok(step,"wait4(7)",rc)) return 1;
        if (rc!=pid) return fail(step,"wait4(7) child pid",rc,0);
        if (status!=0) return fail(step,"wait4(7) child status",status,0);
        check(1,"trophy substitution sandbox child passes and is reaped");
        if (!require_ok(step,"unmount app0(22)",S(22,app,0,0))) return 1;
    }
    if (!require_ok("lib-view","unmount lib(22)",S(22,lib,0,0))) return 1;
    return failures;
}
