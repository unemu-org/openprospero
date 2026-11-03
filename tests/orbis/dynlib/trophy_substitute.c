/* Exercise raw libkernel's load/start split inside a firmware-word chroot. */
#include "../images/trophy_diag.h"

extern int bootdep_value(void);
__attribute__((section(".data.sce_process_param"), aligned(16), used))
static struct { u64 size; unsigned magic, entries; u64 sdk, rest[7]; }
process_param = { 0x50, 0x4942524f, 1, 0x01000051, {0} };

struct segment { u64 addr; unsigned size, prot; };
struct info {
    u64 size; char name[256]; struct segment segments[4];
    unsigned segment_count; unsigned char fingerprint[20];
};
struct info_ex {
    u64 size; char name[256]; unsigned handle, tls_index; u64 tls_init;
    unsigned tls_init_size, tls_size, tls_offset, tls_align;
    u64 init, fini, reserved[2], eh_hdr, eh;
    unsigned eh_hdr_size, eh_size; struct segment segments[4];
    unsigned segment_count, ref_count;
};
_Static_assert(sizeof(struct info)==0x160,"593 layout");
_Static_assert(sizeof(struct info_ex)==0x1a8,"608 layout");
_Static_assert(__builtin_offsetof(struct info_ex,init)==0x128,"608 init");
_Static_assert(__builtin_offsetof(struct info_ex,fini)==0x130,"608 fini");
static int equal(const char *a,const char *b)
{ while (*a && *a==*b) { a++; b++; } return *a==*b; }
static int load(const char *path)
{
    int handle=-1;
    if (!require_ok("load", "dynlib_load_prx(594)", C(594,path,0,&handle,0,0,0))) {
        out("load path="); out(path); out("\n");
        return -1;
    }
    if (handle<=0) { fail("load","594 positive handle",handle,0); return -1; }
    return handle;
}
static u64 symbol(int handle,const char *name)
{
    u64 address=0;
    if (!require_ok("symbol","dynlib_dlsym(591)",S(591,handle,name,&address))) {
        out("symbol name="); out(name); out("\n");
        return 0;
    }
    if (!address) { fail("symbol","591 non-null address",0,0); return 0; }
    return address;
}
static int mapped(const struct info_ex *info,u64 address,unsigned prot)
{
    for (unsigned i=0;i<info->segment_count && i<4;i++)
        if (address>=info->segments[i].addr &&
            address-info->segments[i].addr<info->segments[i].size &&
            (info->segments[i].prot & prot)==prot) return 1;
    return 0;
}
static int exercise(int handle,int marker)
{
    struct info info;
    struct info_ex ex;
    info.size=sizeof(info); ex.size=sizeof(ex);
    u64 param=0;
    int ok=success(S(593,handle,&info,0)) &&
        success(S(608,handle,1,&ex)) &&
        equal(info.name,"libSceNpTrophy.sprx") &&
        equal(ex.name,"libSceNpTrophy.sprx") && ex.handle==(unsigned)handle;
    check(ok,"trophy substitution 593 and 608 retain requested basename");
    if (!ok) return 0;
    u64 entry=symbol(handle,"trophy_marker"), state=symbol(handle,"trophy_state");
    u64 init=symbol(handle,"_init"), fini=symbol(handle,"_fini");
    ok=entry && state && init && fini && mapped(&ex,entry,4) &&
        mapped(&ex,init,4) && mapped(&ex,fini,4) && ex.init==init && ex.fini==fini;
    check(ok,"trophy substitution 608 init and fini are replacement mapped exports");
    if (!ok) return 0;
    ok=success(S(649,handle,8,&param)) && param && mapped(&ex,param,1);
    if (ok) {
        const u64 *words=(const u64 *)param;
        ok=words[0]==0x18 && words[2]==0x11008001;
    }
    check(ok,"trophy substitution 649 member 8 is mapped module parameters");
    if (!ok) return 0;
    int (*value)(void)=(void *)entry, (*getstate)(void)=(void *)state;
    int (*start)(u64,void *,void *)=(void *)ex.init;
    int (*stop)(void)=(void *)ex.fini;
    check(value()==marker && getstate()==0 && start(0,0,0)==marker+1 &&
          getstate()==1 && stop()==marker+2 && getstate()==2,
          "trophy substitution marker and init fini execute selected image");
    return !failures;
}

int main(u64 *stack)
{
    char **argv=(char **)(stack+1);
    int system=stack[0]>1 && equal(argv[1],"system");
    if (!system) {
        i64 pid=S(20,0,0,0);
        if (!require_ok("title","getpid(20)",pid)) return 1;
        if (pid<=0) return fail("title","20 positive pid",pid,0);
        out("trophy-substitute: title pid "); number(pid); out(" comm eboot.bin\n");
    }
    check(S(610,-1,0,0)==(system ? 2 : 0) && !failed &&
          bootdep_value()==(system ? 0x53595354 : 0x53454c46),
          "trophy substitution exec uses expected system or title profile");
    char word[16]={0}; u64 len=sizeof(word);
    check(S(585,0,0,0)==1 && !failed && success(S(602,0,word,&len)) &&
          same(word,"yqDfRmVrtg",11),"trophy substitution inherits firmware word");
    /* This root deliberately has no /usr/lib/orbis or /system: the replacement
     * must come from the prison0 vnode cached before the jail/chroot existed. */
    check(error(S(5,"/usr/lib/orbis/libSceNpTrophy.prx",0,0),2),
          "trophy substitution replacement path is absent inside chroot");
    const char *path="/yqDfRmVrtg/common/lib/libSceNpTrophy.sprx";
    int handle=load(path), again=load(path), marker=system ? 101 : 202;
    check(handle>0 && again==handle,"trophy substitution second load reuses handle");
    if (handle<=0 || again!=handle) return 1;
    struct info_ex refs;
    refs.size=sizeof(refs);
    check(success(S(608,handle,1,&refs)) && refs.ref_count==2,
          "trophy substitution second load adds one reference");
    if (!exercise(handle,marker)) return 1;
    check(success(S(595,again,0,0)) && success(S(595,handle,0,0)),
          "trophy substitution unload releases both references");
    refs.size=sizeof(refs);
    check(error(S(608,handle,1,&refs),3),"trophy substitution retired handle disappears");
    int fresh=load(path);
    check(fresh>0 && fresh!=handle,"trophy substitution reload gets fresh handle");
    if (fresh<=0 || !exercise(fresh,marker)) return 1;
    check(success(S(595,fresh,0,0)),"trophy substitution reload unloads");
    int other=load("/yqDfRmVrtg/common/lib/negative/libSceNpTrophy.sprx");
    u64 entry=other>0 ? symbol(other,"trophy_marker") : 0;
    check(entry && ((int (*)(void))entry)()==303 && success(S(595,other,0,0)),
          "trophy substitution different identity under same basename stays original");
    if (!failures) out(system ? "trophy-substitute: system original PASS\n" :
                                      "trophy-substitute: title replacement PASS\n");
    return failures;
}

