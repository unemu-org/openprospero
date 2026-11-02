static void release_fd(unsigned fd) {
 current_fd=fd;descriptors[fd].destroy(descriptors[fd].data);descriptors[fd].data=NULL;
}
static int gfx_request(unsigned fd,u_long cmd,void *data) {
 current_fd=fd;return graphics_ioctl(NULL,cmd,data,0,&td);
}
int main(void) {
 dreset();
 for(int i=0;i<3;i++) { fail_node=i;assert(orbis_graphics_load()==ENOMEM && nodes==0); }
 fail_node=-1;assert(!orbis_graphics_load() && nodes==3);
 fail_pager=1;assert(graphics_open(graphics_nodes[0],0,0,&td)==ENOMEM && !graphics_refs && !objects && !domain_holds);fail_pager=0;
 fail_priv=1;assert(graphics_open(graphics_nodes[0],0,0,&td)==ENOMEM && !graphics_refs && !objects && !domain_holds);fail_priv=0;
 for(unsigned i=0;i<3;i++) { current_fd=i;assert(!graphics_open(graphics_nodes[i],0,0,&td)); }
 assert(orbis_graphics_busy() && objects==3 && domain_holds==3);
 uint32_t data[13];memset(data,0xff,sizeof(data));
 /* Deterministic SINGLE_BOUNDARY escape: an RFMEM peer owns graphics
  * while waiting at fork_copies. The sibling must propagate either sleep
  * errno without dispatch, mutation, diagnostics, tracing or unlocking. */
 const unsigned long interrupted[]={ORBIS_GC_CLIENT,ORBIS_GBASE_SET_PSTATE,ORBIS_DCE_EVENT_PAGE};
 const int interruptions[]={EINTR,ERESTART};
 sx_xlock(&graphics_lock);
 for(unsigned i=0;i<3;i++) for(unsigned j=0;j<nitems(interruptions);j++) {
  unsigned traced=observations, logged=logs, waits=graphics_lock_waits;
  graphics_lock_error=interruptions[j];
  assert(gfx_request(i,interrupted[i],data)==interruptions[j]);
  assert(graphics_lock.locked && observations==traced && logs==logged);
  assert(graphics_lock_waits==waits+1 && data[0]==UINT32_MAX);
 }
 graphics_lock_error=0;sx_xunlock(&graphics_lock);
 /* The userspace closed-status wrapper requires a written u32. An unknown
  * ioctl leaves its caller output stale and triggers compositor resets. */
 data[0]=UINT32_MAX;data[1]=0x12345678;
 assert(!gfx_request(0,ORBIS_GC_IS_GAME_CLOSED,data) && data[0]==0 && data[1]==0x12345678);
 state.aspace->gpu_failed=true;data[0]=UINT32_MAX;
 assert(!gfx_request(0,ORBIS_GC_IS_GAME_CLOSED,data) && data[0]==1);
 state.aspace->gpu_failed=false;
 for(unsigned j=0;j<nitems(interruptions);j++) {
  gate_error=interruptions[j];data[0]=UINT32_MAX;
  assert(gfx_request(0,ORBIS_GC_IS_GAME_CLOSED,data)==interruptions[j] && data[0]==UINT32_MAX);
 }
 gate_error=0;
 data[0]=UINT32_MAX;
 assert(!gfx_request(0,ORBIS_GC_IS_GAME_CLOSED,data) && data[0]==0);
 assert(gfx_request(0,ORBIS_GC_IS_GAME_CLOSED^0x10000,data)==ENOTTY);
 assert(gfx_request(0,ORBIS_GC_IS_GAME_CLOSED^0x80000000,data)==ENOTTY);
 assert(!gfx_request(1,ORBIS_GBASE_CLOCK,data) && data[4]==27000000 && data[12]==UINT32_MAX);
 assert(!gfx_request(1,ORBIS_GBASE_GET_PSTATE,data) && data[0]==0 && data[1]==0);
 data[0]=255;assert(!gfx_request(1,ORBIS_GBASE_SET_PSTATE,data) && data[0]==255);
 release_fd(1);assert(!graphics_open(graphics_nodes[1],0,0,&td));
 assert(!gfx_request(1,ORBIS_GBASE_GET_PSTATE,data) && data[0]==255);
 /* Preflight caps graphics before insertion. Reusing a formerly ordinary
  * fd for graphics must fail on kern_mmap's actual held file, before FIXED
  * replacement. Other files retain their native executable ceiling. */
 struct vnode graphic_vnode={VCHR,3};
 mmap_file=(struct file){DTYPE_VNODE,&graphic_vnode};
 assert(!probe(0,0x4000,3,MAP_SHARED,13,0,0x300000000,0));
 assert(seen.mr_prot==(3|PROT_MAX(3)) && mmap_file_refs==0 && dev_refs==0);
 assert(probe(0,0x4000,5,MAP_SHARED,13,0,0x300000000,0)==EINVAL && mmap_file_refs==0);
 mmap_file=(struct file){0};
 assert(probe(0x300000000,0x4000,3,MAP_SHARED|MAP_FIXED,13,0,0x300000000,0)==EACCES);
 sx_xlock(&state.aspace->lock);vm_map_lock_read(&space.vm_map);
 vm_map_entry_t preserved;
 assert(vm_map_lookup_entry(&space.vm_map,0x300000000,&preserved));
 vm_map_unlock_read(&space.vm_map);sx_xunlock(&state.aspace->lock);
 assert(!probe(0,0x4000,5,MAP_SHARED,99,0,0x300004000,0) && seen.mr_prot==5);
 assert(!unmap_probe(0x300000000,0x8000,0));
 data[0]=256;assert(gfx_request(1,ORBIS_GBASE_SET_PSTATE,data)==EINVAL);
 assert(!gfx_request(1,ORBIS_GBASE_GET_PSTATE,data) && data[0]==255);
 /* Altered identities cannot touch state or leak inline bytes. */
 const unsigned long cmds[]={ORBIS_GC_PREPARE,ORBIS_GC_SUBMIT,ORBIS_GC_CLIENT,ORBIS_GC_EXCEPTION,
  ORBIS_GBASE_CLOCK,ORBIS_GBASE_GET_PSTATE,ORBIS_GBASE_SET_PSTATE,
  ORBIS_DCE_REQUEST,ORBIS_DCE_ATTRIBUTE,ORBIS_DCE_BUFFER,ORBIS_DCE_FLIP,ORBIS_DCE_EVENT_PAGE};
 for(unsigned i=0;i<nitems(cmds);i++) {
  unsigned fd=i<4?0:i<7?1:2;
  assert(gfx_request(fd,cmds[i]^0x10000,data)==ENOTTY);
  assert(gfx_request(fd,cmds[i]^0x80000000,data)==ENOTTY);
 }
 /* Diagnostic saturation never changes a known reply or ENOTTY. */
 for(unsigned i=0;i<64;i++) assert(gfx_request(1,0xc0044600+i,data)==ENOTTY);
 assert(graphics_nunknown[1]==GRAPHICS_LOG_MAX && graphics_saturated[1]>0);
 assert(!gfx_request(1,ORBIS_GBASE_GET_PSTATE,data) && data[0]==255);
 current_fd=0;vm_ooffset_t offset=0;vm_object_t object=NULL;
 assert(graphics_mmap(NULL,&offset,0x4000,&object,3)==EINVAL);
 state.aspace->dmem_mapper=&td;state.aspace->dmem_map_flags=MAP_SHARED;
 assert(!graphics_mmap(NULL,&offset,0x4000,&object,3) && object->refs==2);
 assert(graphics_mmap(NULL,&offset,0x4000,&object,4)==EINVAL);
 offset=0x4000;assert(graphics_mmap(NULL,&offset,0x4000,&object,3)==EINVAL);offset=0;
 state.aspace->dmem_map_flags=MAP_PRIVATE;
 assert(graphics_mmap(NULL,&offset,0x4000,&object,1)==EINVAL);
 state.aspace->dmem_mapper=NULL;
 process.p_sysent=NULL;
 assert(gfx_request(0,ORBIS_GC_CLIENT,data)==EPERM);
 assert(gfx_request(0,ORBIS_GC_IS_GAME_CLOSED,data)==EPERM);
 assert(graphics_mmap(NULL,&offset,0x4000,&object,1)==EPERM);
 assert(graphics_open(graphics_nodes[0],0,0,&td)==EPERM);
 process.p_sysent=sce_exec_sysvec;
 struct sce_aspace other={0},*owner=state.aspace;state.aspace=&other;
 assert(gfx_request(0,ORBIS_GC_CLIENT,data)==EPERM);
 assert(gfx_request(0,ORBIS_GC_IS_GAME_CLOSED,data)==EPERM);
 assert(graphics_mmap(NULL,&offset,0x4000,&object,1)==EPERM);state.aspace=owner;
 /* Direct backing, live VM coverage and split metadata are production code. */
 struct sce_dmem_alloc_args a={0,0x30000000,0x8000,0x4000,3,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&a));
 assert(!probe(0x200000000,0x8000,0x33,MAP_SHARED|MAP_FIXED,10,a.start,0x200000000,0));
 struct orbis_gc_ib ib[2]={{0xc0023f00,0,0xffffff02,0xfff00004},{0xc0023300,16,2,4}};
 struct orbis_gc_submit submit={3,2,(uintptr_t)ib};
 assert(!gfx_request(0,ORBIS_GC_SUBMIT,&submit));
 struct orbis_graphics_file *gc=descriptors[0].data;
 assert(gc->last_count==2 && gc->last[0].high==2 && gc->last[0].words==4 && gc->bytes==32 && gc->ibs==2);
 assert(ib[0].high==0xffffff02 && ib[0].words==0xfff00004);
 for(unsigned i=0;i<140;i++) assert(!gfx_request(0,ORBIS_GC_SUBMIT,&submit)); /* No spike budget. */
 uint64_t submits=gc->submits;
 for(unsigned j=0;j<nitems(interruptions);j++) {
  gate_error=interruptions[j];
  assert(gfx_request(0,ORBIS_GC_SUBMIT,&submit)==interruptions[j]);
  assert(!graphics_lock.locked && !state.aspace->lock.locked && gc->submits==submits);
 }
 gate_error=0;
 ib[1].header=0;assert(gfx_request(0,ORBIS_GC_SUBMIT,&submit)==EINVAL && gc->submits==submits);
 ib[1].header=0xc0023300;fail_copyin=1;
 assert(gfx_request(0,ORBIS_GC_SUBMIT,&submit)==EFAULT && gc->submits==submits);fail_copyin=0;
 ib[1].low=0x7ff8;assert(gfx_request(0,ORBIS_GC_SUBMIT,&submit)==EACCES && gc->submits==submits);
 ib[1].low=16;
 vm_map_entry_t e;
 sx_xlock(&state.aspace->lock);vm_map_lock_read(&space.vm_map);
 assert(vm_map_lookup_entry(&space.vm_map,0x200000000,&e));
 vm_map_unlock_read(&space.vm_map);sx_xunlock(&state.aspace->lock);
 e->eflags|=MAP_ENTRY_GUARD;assert(gfx_request(0,ORBIS_GC_SUBMIT,&submit)==EFAULT);e->eflags=0;
 e->protection=3;
 struct sce_vm_query q;
 struct orbis_virtual_query_args query={(void *)0x200000001,0,&q,72};
 assert(!sys_orbis_virtual_query(&td,&query) && q.start==0x200000000 && q.end==0x200008000 && q.offset==a.start && q.mtype==3 && q.flags==0x12 && q.prot==0x33);
 query.flags=1;assert(!sys_orbis_virtual_query(&td,&query));
 query.flags=2;assert(sys_orbis_virtual_query(&td,&query)==EINVAL);query.flags=0;
 query.size=71;assert(sys_orbis_virtual_query(&td,&query)==EINVAL);query.size=72;
 fail_copyout=1;assert(sys_orbis_virtual_query(&td,&query)==EFAULT);fail_copyout=0;
 /* Global bus mode queries work before any per-file port is open. */
 uint32_t mode[23];memset(mode,0xa5,sizeof(mode));
 struct orbis_dce_request global={.op=0x1e,.pad=0xa5a5a5a5,
  .a=(uintptr_t)&mode[1],.b=84,.d=UINT64_MAX}, saved=global;
 assert(!gfx_request(2,ORBIS_DCE_REQUEST,&global));
 assert(!memcmp(&global,&saved,sizeof(global)) && mode[0]==0xa5a5a5a5 && mode[22]==0xa5a5a5a5);
 assert(mode[1]==0 && mode[4]==8 && mode[8]==1920 && mode[9]==1080 &&
  mode[10]==0 && mode[12]==0 && mode[13]==0 && mode[15]==0x426fc28f &&
  mode[18]==((2997U<<16)|41) && mode[19]==0 && mode[20]==0 && mode[21]==0);
 uint32_t first[21];memcpy(first,&mode[1],84);global.c=1;
 assert(!gfx_request(2,ORBIS_DCE_REQUEST,&global) && !memcmp(first,&mode[1],84));
 global.c=2;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.c=0;
 global.handle=1;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.handle=0;
 global.b=83;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.b=85;
 assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.b=84;
 fail_copyout=1;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EFAULT);fail_copyout=0;
 process.p_sysent=NULL;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EPERM);process.p_sysent=sce_exec_sysvec;
 state.aspace=&other;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EPERM);state.aspace=owner;
 global=(struct orbis_dce_request){.op=0x10};
 assert(!gfx_request(2,ORBIS_DCE_REQUEST,&global) && !gfx_request(2,ORBIS_DCE_REQUEST,&global));
 for(unsigned i=0;i<4;i++) {
  global=(struct orbis_dce_request){.op=0x10,.handle=i==0,.a=i==1,.b=i==2,.c=i==3};
  assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);
 }
 /* PSM's Sys query has handle ZERO; an unopened handle 2 is not equivalent.
  * Both buses, exact nested extents, envelope preservation and fault paths. */
 uint32_t resolution[13], resolution_first[11];
 for(unsigned bus=0;bus<2;bus++) {
  memset(resolution,0xa5,sizeof(resolution));
  global=(struct orbis_dce_request){.op=0x13,.pad=0xa5a5a5a5,
   .a=(uintptr_t)&resolution[1],.b=44,.c=bus,.d=UINT64_MAX};saved=global;
  assert(!gfx_request(2,ORBIS_DCE_REQUEST,&global) && !memcmp(&global,&saved,sizeof(global)));
  assert(resolution[0]==0xa5a5a5a5 && resolution[12]==0xa5a5a5a5 &&
   resolution[1]==1920 && resolution[2]==1080 && resolution[3]==1920 &&
   resolution[4]==1080 && resolution[5]==0x426fc28f);
  for(unsigned i=6;i<12;i++) assert(resolution[i]==0);
  memcpy(resolution_first,&resolution[1],44);
  global.b=43;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.b=45;
  assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.b=44;
  global.c=2;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.c=bus;
  global.handle=2;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.handle=0;
  fail_copyout=1;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EFAULT);fail_copyout=0;
  process.p_sysent=NULL;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EPERM);process.p_sysent=sce_exec_sysvec;
  state.aspace=&other;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EPERM);state.aspace=owner;
 }
 unsigned char status[80];
 for(unsigned bus=0;bus<2;bus++) {
  for(unsigned kind=0;kind<2;kind++) {
   unsigned size=kind?40:72;memset(status,0xa5,sizeof(status));
   global=(struct orbis_dce_request){.op=kind?0x12:0xa,.pad=0xa5a5a5a5,
    .a=kind?bus:(uintptr_t)&status[4],.b=kind?(uintptr_t)&status[4]:size,
    .c=kind?size:bus,.d=UINT64_MAX};saved=global;
   assert(!gfx_request(2,ORBIS_DCE_REQUEST,&global) && !memcmp(&global,&saved,sizeof(global)));
   for(unsigned i=0;i<80;i++) assert(status[i]==
    (i<4 || i>=size+4?0xa5:!kind && i>=44 && i<48?0xff:0));
   if(kind) {global.c--;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.c+=2;}
   else {global.b--;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global.b+=2;}
   assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global=saved;
   if(kind) global.a=2;else global.c=2;
   assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EINVAL);global=saved;
   fail_copyout=1;assert(gfx_request(2,ORBIS_DCE_REQUEST,&global)==EFAULT);fail_copyout=0;
  }
 }
 uint64_t handle=0;
 struct orbis_dce_request r={.op=0,.a=1,.c=(uintptr_t)&handle};
 fail_copyout=1;assert(gfx_request(2,ORBIS_DCE_REQUEST,&r)==EFAULT);fail_copyout=0;
 assert(!gfx_request(2,ORBIS_DCE_REQUEST,&r) && handle==2);
 struct orbis_graphics_file *dce=descriptors[2].data;
 r=(struct orbis_dce_request){.op=0x13,.handle=handle,.a=(uintptr_t)&resolution[1],.b=44};
 assert(!gfx_request(2,ORBIS_DCE_REQUEST,&r) && !memcmp(resolution_first,&resolution[1],44));
 r=(struct orbis_dce_request){.op=0xb,.handle=handle,.a=(uintptr_t)status,.b=40};
 memset(status,0xa5,sizeof(status));assert(!gfx_request(2,ORBIS_DCE_REQUEST,&r));
 for(unsigned i=0;i<80;i++) assert(status[i]==(i<40?0:0xa5));
 r.b=39;assert(gfx_request(2,ORBIS_DCE_REQUEST,&r)==EINVAL);r.b=41;
 assert(gfx_request(2,ORBIS_DCE_REQUEST,&r)==EINVAL);r.b=40;
 fail_copyout=1;assert(gfx_request(2,ORBIS_DCE_REQUEST,&r)==EFAULT);fail_copyout=0;
 r.op=0x12;assert(gfx_request(2,ORBIS_DCE_REQUEST,&r)==EINVAL);
 uint64_t attribute[6]={2,0x8000000000000000ULL};
 assert(!gfx_request(2,ORBIS_DCE_ATTRIBUTE,attribute));
 struct orbis_dce_buffer buffer={.handle=2,.index=8,.address=0x200000000};
 assert(!gfx_request(2,ORBIS_DCE_BUFFER,&buffer) && dce->port[1].buffers==(1U<<8));
 uint64_t flipstatus[3]={0,0,0x1234};
 struct orbis_dce_flip flip={.handle=2,.index=8,.mode=1,.status_out=(uintptr_t)flipstatus};
 fail_copyout=1;assert(gfx_request(2,ORBIS_DCE_FLIP,&flip)==EFAULT && dce->port[1].pending==0);fail_copyout=0;
 assert(!gfx_request(2,ORBIS_DCE_FLIP,&flip) && flipstatus[0]==0x58 && flipstatus[1]==0 && flipstatus[2]==0x1234 && dce->port[1].pending==1);
 global=(struct orbis_dce_request){.op=0xa,.a=(uintptr_t)status,.b=72,.c=1};
 assert(!gfx_request(2,ORBIS_DCE_REQUEST,&global) && *(uint32_t *)(status+44)==1);
 global.c=0;assert(!gfx_request(2,ORBIS_DCE_REQUEST,&global) && *(uint32_t *)(status+44)==0);
 flip.eop=1;assert(gfx_request(2,ORBIS_DCE_FLIP,&flip)==ENOTTY && dce->port[1].pending==1);
 global=(struct orbis_dce_request){.op=0x10};
 assert(!gfx_request(2,ORBIS_DCE_REQUEST,&global) && dce->port[1].pending==1);
 global=(struct orbis_dce_request){.op=0x1e,.a=(uintptr_t)&mode[1],.b=84};
 assert(!gfx_request(2,ORBIS_DCE_REQUEST,&global) && !memcmp(first,&mode[1],84) && dce->port[1].pending==1);
 const unsigned refused[]={0xf,0x14,0x15,0x24,0x25,0xff};
 for(unsigned i=0;i<nitems(refused);i++) {
  r.op=refused[i];r.handle=UINT64_MAX;
  assert(gfx_request(2,ORBIS_DCE_REQUEST,&r)==ENOTTY);
 }
 struct orbis_dce_event_page event={.port=1};
 assert(!gfx_request(2,ORBIS_DCE_EVENT_PAGE,&event) && event.offset==0x14000 && event.size==0x4000);
 assert(gfx_request(2,ORBIS_DCE_EVENT_PAGE,&event)==EBUSY);
 event.op=1;assert(!gfx_request(2,ORBIS_DCE_EVENT_PAGE,&event));
 assert(!unmap_probe(0x200000000,0x8000,0));assert(sys_orbis_virtual_query(&td,&query)==EACCES);
 release_fd(0);assert(object->refs==1);vm_object_deallocate(object);
 release_fd(1);release_fd(2);
 assert(!orbis_graphics_busy() && domain_holds==0);orbis_graphics_unload();assert(nodes==0);
 drop_domain();assert(objects==0);assert(observations>0);
 puts("graphics boot host PASS");return 0;
}
