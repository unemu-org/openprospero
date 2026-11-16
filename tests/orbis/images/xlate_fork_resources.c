/* SPDX-License-Identifier: BSD-2-Clause */
#include "xlate_fork_common.h"
#include "dmem_select.h"
extern i64 ff_refuse(i64,int);
__asm__(".text\n.globl ff_refuse\n.type ff_refuse,@function\nff_refuse:\n"
    "mov %rdi,%rax\nmov %esi,%edi\nsyscall\njc 1f\ntest %rax,%rax\njnz 2f\n"
    /* Never return onto the shared parent stack if refusal is broken. */
    "mov $84,%edi\nmov $1,%eax\nsyscall\nud2\n1: neg %rax\n2: ret\n");
static int copying(i64 nr,int flags,const char *cell)
{
    volatile u64 *shared=ff_map(1),*private=ff_map(0);
    int pipefd[2]; ff_require(ff_pipe(pipefd));
    shared[0]=shared[1]=0; private[0]=0x37;
    char bytes[2]={'A','B'},byte=0;
    ff_require(ff_call(4,pipefd[1],(i64)bytes,2)==2);
    ff_event(cell,"begin");
    i64 pid=nr==2 ? ff_fork() : ff_call(nr,flags,0,0);
    if(pid==0) {
        int empty=(flags&FF_RFCFDG)!=0;
        int ok=private[0]==0x37 && !shared[0];
        private[0]=0x99;
        if(empty)ok &= ff_call(3,pipefd[0],(i64)&byte,1)==-9;
        else {
            ok &= ff_call(3,pipefd[0],(i64)&byte,1)==1 && byte=='A';
            ok &= !ff_call(6,pipefd[0],0,0); /* independent table */
        }
        shared[1]=ok; ff_store(shared,1); sys_exit(ok ? 23 : 82);
    }
    int ok=pid>0 && ff_wait(pid,23<<8) && ff_load(shared)==1 && shared[1]==1 && private[0]==0x37;
    /* Same open pipe description, independent descriptor table. The empty
     * table child consumed nothing; the copied table child consumed A. */
    ok &= ff_call(3,pipefd[0],(i64)&byte,1)==1 && byte==((flags&FF_RFCFDG) ? 'A' : 'B');
    ok &= !ff_call(6,pipefd[0],0,0) && !ff_call(6,pipefd[1],0,0) && ff_nochild();
    ok &= !ff_call(73,(i64)shared,FF_PAGE,0) && !ff_call(73,(i64)private,FF_PAGE,0);
    return ff_result(cell,ok);
}
static int invalid(void)
{
    const int bad[]={0,FF_RFPROC,FF_RFMEM,FF_RFPROC|FF_RFFDG|FF_RFCFDG,FF_RFPROC|0x4000};
    const char *cells[]={"rfork-invalid-0","rfork-invalid-10","rfork-invalid-20",
                         "rfork-invalid-1014","rfork-invalid-4010"};
    int ok=1; ff_event("rfork-invalid","begin");
    for(unsigned i=0;i<sizeof bad/sizeof *bad;i++) {
        ff_event(cells[i],"begin");
        i64 r=ff_call(251,bad[i],0,0);
        if(!r)sys_exit(83); /* Never continue an unexpectedly created child. */
        int refused=r==-22 && ff_nochild();
        ok &= !ff_result(cells[i],refused);
    }
    return ff_result("rfork-invalid",ok);
}
static int refused(void)
{
    ff_event("shared-vm-refused","begin");
    /* Keep the legacy cell/argument identity, but test only deferred vfork.
     * M3t-4 implements valid RFMEM rfork; xlate_rfork_mem owns its positive
     * proof. Never launch those children on this refusal wrapper's stack. */
    i64 r=ff_refuse(66,0);
    return ff_result("shared-vm-refused",r==-ENOSYS && ff_nochild());
}
static int busy_calls(void)
{
    int ok=1;
    const int flags[]={0,FF_RFPROC|FF_RFFDG,FF_RFPROC|FF_RFCFDG};
    for(unsigned i=0;i<3;i++) {
        i64 r=ff_call(i ? 251 : 2,flags[i],0,0);
        if(!r)sys_exit(96);
        ok &= r==-16 && ff_nochild();
    }
    return ok;
}
static int busy(void)
{
    ff_event("resource-busy","begin");
    struct dmem_selection selected; int f=0;
    i64 fd=dmem_select(&selected,&f); ff_require(!f);
    struct { u64 start,end,len,align; unsigned type,pad; } alloc={0,selected.capacity,FF_PAGE,FF_PAGE,0,0};
    sc6(54,fd,0xc0288001UL,(i64)&alloc,0,0,0,&f); ff_require(!f);
    int ok=busy_calls();
    struct { u64 start,len; } release={alloc.start,alloc.len};
    sc6(54,fd,0x80108002UL,(i64)&release,0,0,0,&f);
    ok &= !f && !ff_call(6,fd,0,0);
    fd=ff_call(653,0,0,0); ff_require(fd>=0);
    i64 p=sc6(477,0,0x10000,0x33,1,fd,0,&f); ff_require(!f);
    ok &= busy_calls();
    ok &= !ff_call(73,p,0x10000,0) && !ff_call(6,fd,0,0);
    return ff_result("resource-busy",ok);
}
static int run(int argc,char **argv)
{
    if(argc==2 && ff_selected(argv[1],"refusals"))return refused();
    if(argc==2 && ff_selected(argv[1],"busy"))return busy();
    ff_require(argc==1);
    int fails=copying(2,0,"resources");
    fails+=copying(251,FF_RFPROC|FF_RFFDG,"rfork-copy-fds");
    fails+=copying(251,FF_RFPROC|FF_RFCFDG,"rfork-empty-fds");
    return fails+invalid();
}
FF_MAIN(run)
