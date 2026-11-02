/* Raw Orbis headless registration, real VM backing; no Sony library inputs. */
#include "freebsd_test.h"
#include "dmem_select.h"
typedef u64 uint64_t;
typedef unsigned int uint32_t;
typedef int int32_t;
#define __offsetof(s,f) __builtin_offsetof(s,f)
#include <compat/sce/sce_dmem.h>
#include <compat/sce/sce_scanin.h>

static i64 memory, child_fd;
static int exec_socket[2]={-1,-1};
static struct sce_scanin_buffers buffers;
static volatile int stage, go, exec_child;
static unsigned char child_stack[65536] __attribute__((aligned(16384)));
extern i64 fork_child(i64, i64, void *, int (*)(void *), void *);

static void checksum(struct sce_scanin_buffers *b)
{
    b->checksum=0;
    const unsigned char *bytes=(const void *)b;
    unsigned value=0x811c9dc5;
    for (unsigned i=0;i<sizeof(*b);i++) value=value*0x1000193U ^ bytes[i];
    b->checksum=value;
}
static i64 call(i64 fd,u64 word,void *arg) { return S(54,fd,word,arg); }
static int exec_ready(i64 pid)
{
    struct {int fd;short events,revents;} p={exec_socket[0],1,0};
    char byte=0;
    if (S(209,&p,1,5000)!=1 || failed || !(p.revents&1)) return 0;
    if (S(3,exec_socket[0],&byte,1)!=1 || failed || byte!='R') return 0;
    int status=-1;
    return C(7,pid,&status,1,0,0,0)==0 && !failed; /* WNOHANG: still alive. */
}
static int finish_exec(i64 pid)
{
    /* Native poll is bounded, so even a failed acknowledgement cannot strand
     * the child. Sony syscall 37 is nosys; never use kill for test cleanup. */
    int sent=S(4,exec_socket[0],"G",1)==1 && !failed;
    int status=-1;
    i64 waited=C(7,pid,&status,0,0,0,0);
    int ok=sent && success(waited) && waited==pid && status==0;
    close_fd(exec_socket[0]);close_fd(exec_socket[1]);
    return ok;
}
static int child(void *arg)
{
    (void)arg;
    child_fd=S(5,"/dev/scanin",2,0);
    int ok=success(child_fd) && success(call(child_fd,SCE_SCANIN_REGISTER,&buffers));
    __atomic_store_n(&stage,ok ? 1 : -1,__ATOMIC_RELEASE);
    while (!__atomic_load_n(&go,__ATOMIC_ACQUIRE)) S(331,0,0,0);
    if (!ok) return 1;
    if (exec_child) {
        char number[24], *text=number+sizeof(number);
        unsigned value=exec_socket[1];
        *--text=0;
        do { *--text='0'+value%10;value/=10; } while (value);
        char *argv[]={"av_devices_native","scanin-exec",text,0}, *env[]={0};
        S(59,"/root/orbis/av_devices_native",argv,env);
        return 2;
    }
    return 0; /* fd table is shared: parent keeps this open file after exit. */
}
int main(void)
{
    for (unsigned modifiers=0;modifiers<4;modifiers++) {
        unsigned flags=(modifiers&1 ? 4 : 0)|(modifiers&2 ? 0x100000 : 0);
        check(error(S(5,"/dev/scanin",flags,0),13) &&
              error(S(5,"/dev/scanin",flags|1,0),13),
              "scanin rejects O_RDONLY and O_WRONLY with EACCES including NONBLOCK CLOEXEC");
        i64 probe=S(5,"/dev/scanin",flags|2,0);
        check(success(probe),"scanin accepts O_RDWR including NONBLOCK CLOEXEC");
        close_fd(probe);
    }
    check(error(S(5,"/dev/scanin",3,0),22),"scanin invalid access mode gives EINVAL");
    check(error(S(5,"/dev/scanin",0x20002,0),20),"scanin O_DIRECTORY gives ENOTDIR");
    struct dmem_selection selected;
    memory=dmem_select(&selected,&failed);
    i64 fd=S(5,"/dev/scanin",2,0);
    check(success(memory) && success(fd),"scanin and dmem open O_RDWR");
    if (failures) return 1;
    struct sce_dmem_alloc_args a={0,selected.capacity,0x600000,0x200000,3,0};
    check(success(call(memory,SCE_DMEM_ALLOCATE,&a)),"scanin direct allocation succeeds");
    i64 va=C(477,0,a.len,1,1|(21<<24),memory,a.start);
    check(success(va) && !((u64)va&0x1fffff),"scanin shared CPU read alias is two MiB aligned");
    if (failures) return 1;
    buffers=(struct sce_scanin_buffers){.token=a.start,.len=a.len,.align=0x200000,
        .width=1280,.height=720,.pitch=1280,.width_duplicate=1280};
    u64 stride=1280*720;
    for (unsigned i=0;i<4;i++) {
        buffers.primary[i]=(u64)va+i*stride;
        buffers.secondary[i]=(u64)va+4*stride+i*stride/2;
    }
    checksum(&buffers);
    check(error(call(fd,SCE_SCANIN_REGISTER,&buffers),13),"scanin requires explicit direct range device access");
    struct sce_dmem_protect_args p={a.start,a.len,0,0x10};
    check(success(call(memory,SCE_DMEM_PROTECT,&p)) && *(volatile unsigned char *)va==0,
          "dmem grants device read without changing CPU read mapping");
    p.pid=(int)S(20,0,0,0);
    check(success(call(memory,SCE_DMEM_PROTECT,&p)),"dmem self PID uses default protection (ASSUMED)");
    p.pid=(int)S(39,0,0,0); /* The harness parent is a native shell. */
    check(error(call(memory,SCE_DMEM_PROTECT,&p),3),"dmem refuses native grant target (ASSUMED)");
    p.pid=0;
    buffers.checksum++;
    check(error(call(fd,SCE_SCANIN_REGISTER,&buffers),22),"scanin rejects wrong checksum without registration");
    checksum(&buffers);
    check(error(call(fd,SCE_SCANIN_REGISTER,(void *)1),14),"scanin unreadable descriptor fails EFAULT");
    check(success(call(fd,SCE_SCANIN_REGISTER,&buffers)),"scanin registers validated direct backing");
    check(error(call(fd,SCE_SCANIN_REGISTER,&buffers),16),"scanin duplicate registration fails EBUSY");
    struct sce_scanin_control ctl={{0}};
    struct sce_scanin_control initial=ctl;
    check(success(call(fd,SCE_SCANIN_INITIALIZE,&ctl)) && same(&ctl,&initial,sizeof(ctl)),
          "scanin ASSUMED zero initializer accepts retained registration");
    struct sce_dmem_release_args release={a.start,a.len};
    check(error(call(memory,SCE_DMEM_RELEASE,&release),16),"scanin registration prevents dmem reclaim");
    p.prot=0;
    check(error(call(memory,SCE_DMEM_PROTECT,&p),16),"scanin registration prevents access revocation");
    struct {int fd;short events,revents;} pollfd={(int)fd,5,0};
    check(S(209,&pollfd,1,0)==0 && !failed && pollfd.revents==0,"scanin never reports frame readiness");
    unsigned char byte=0xa5;
    check(error(S(3,fd,&byte,1),19) && byte==0xa5,"scanin has no frame read stream");
    check(error(C(477,0,0x4000,1,1,fd,0),22),"scanin creates no device mapping");
    ctl.word[0]=4;
    check(error(call(fd,SCE_SCANIN_CONTROL,&ctl),19),"scanin capture start reports no engine");
    ctl.word[0]=1;
    check(success(call(fd,SCE_SCANIN_CONTROL,&ctl)),"scanin idle stop succeeds without completion events");
    unsigned zero=0;
    check(error(call(fd,0x40049e05,&zero),25),"scanin wrong ioctl direction gives ENOTTY");
    check(success(call(fd,SCE_SCANIN_UNREGISTER,&zero)),"scanin unregister drops its backing hold");
    check(success(call(fd,SCE_SCANIN_REGISTER,&buffers)),"scanin can register again after unregister");
    close_fd(fd);
    /* Owner exits or execs while parent retains its descriptor and address space. */
    for (int mode=0;mode<2;mode++) {
        stage=go=0;exec_child=mode;child_fd=-1;
        if (mode) {
            check(success(C(135,1,1,0,exec_socket,0,0)),
                  "scanin creates native exec handshake socket pair");
            if (failures) return 1;
        }
        i64 pid=fork_child(251,0x10|0x20,child_stack+sizeof(child_stack),child,0);
        int ready=0;
        if (pid>0) {
            for (unsigned i=0;i<200000;i++) {
                if (__atomic_load_n(&stage,__ATOMIC_ACQUIRE)) { ready=stage==1;break; }
                S(331,0,0,0);
            }
        }
        check(pid>0 && ready,"scanin child registers with shared address and fd tables");
        if (ready) {
            p.prot=0;
            check(error(call(memory,SCE_DMEM_PROTECT,&p),16) &&
                  error(call(memory,SCE_DMEM_RELEASE,&release),16),
                  "scanin live child registration holds grant and allocation");
        }
        __atomic_store_n(&go,1,__ATOMIC_RELEASE);
        if (pid<=0) {
            if (mode) { close_fd(exec_socket[0]);close_fd(exec_socket[1]); }
            return 1;
        }
        int status=-1;
        int detached;
        if (mode) {
            detached=ready && exec_ready(pid);
            check(detached,"scanin native exec handshake confirms live child before owner-exit cleanup");
        } else {
            i64 waited=C(7,pid,&status,0,0,0,0);
            detached=success(waited) && waited==pid && status==0;
            check(detached,"scanin registering child exits cleanly with its fd retained");
        }
        if (!detached) {
            if (mode) finish_exec(pid);
            return 1;
        }
        ctl=(struct sce_scanin_control){{0}};
        check(error(call(child_fd,SCE_SCANIN_INITIALIZE,&ctl),1),"scanin retained descriptor cannot adopt another image owner");
        check(success(S(92,child_fd,1,0)),"scanin detached descriptor remains open before hold checks");
        p.prot=0;
        check(success(call(memory,SCE_DMEM_PROTECT,&p)),
              "scanin owner detach permits grant revocation before retained fd close");
        i64 probe=S(5,"/dev/scanin",2,0);
        check(success(probe) && error(call(probe,SCE_SCANIN_REGISTER,&buffers),13),
              "scanin revoked direct-range grant denies a fresh registration");
        close_fd(probe);
        check(success(S(73,va,a.len,0)),"scanin CPU alias unmaps while detached fd remains open");
        check(success(call(memory,SCE_DMEM_RELEASE,&release)),
              "scanin owner detach permits dmem release before retained fd close");
        /* Exact-range reuse proves RELEASE reclaimed the allocation. Keep the
         * detached file open through reuse, and re-arm for the exec case. */
        a.start=release.start;a.end=a.start+a.len;
        check(success(call(memory,SCE_DMEM_ALLOCATE,&a)) && a.start==release.start,
              "scanin released token is reusable while detached fd remains open");
        va=C(477,0,a.len,1,1|(21<<24),memory,a.start);
        check(success(va),"scanin reused direct allocation maps successfully");
        if (failures) {
            if (mode) finish_exec(pid);
            return 1;
        }
        for (unsigned i=0;i<4;i++) {
            buffers.primary[i]=(u64)va+i*stride;
            buffers.secondary[i]=(u64)va+4*stride+i*stride/2;
        }
        checksum(&buffers);
        probe=S(5,"/dev/scanin",2,0);
        check(success(probe) && error(call(probe,SCE_SCANIN_REGISTER,&buffers),13),
              "scanin reused allocation inherits no device-read grant");
        close_fd(probe);
        check(success(S(92,child_fd,1,0)),"scanin detached descriptor is still open after dmem release and reuse");
        if (mode) {
            check(finish_exec(pid),"scanin native child exits after exec hold checks");
        }
        close_fd(child_fd);
        p.prot=0x10;
        check(success(call(memory,SCE_DMEM_PROTECT,&p)),"scanin grants reused allocation for next registration");
    }
    check(success(S(73,va,a.len,0)),"scanin CPU mapping can be unmapped after owner detach");
    check(success(call(memory,SCE_DMEM_RELEASE,&release)),"scanin close exit and exec release all dmem holds");
    close_fd(memory);
    return failures;
}
