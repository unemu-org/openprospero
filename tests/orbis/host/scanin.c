/* Synthetic descriptors and VM backing; no firmware fixtures. */
static void scan_open(int slot) {
 scan_current=slot;
 assert(sce_scanin_open(sce_scanin_dev,3,0,&td)==0);
}
static void scan_close(int slot) {
 scan_current=slot;
 scan_handles[slot].destroy(scan_handles[slot].data);
 scan_handles[slot].data=NULL;
}
static int scan_ioctl(unsigned long cmd, void *arg) {
 return sce_scanin_ioctl(sce_scanin_dev,cmd,arg,3,&td);
}
static void checksum(struct sce_scanin_buffers *b) {
 b->checksum=0;
 const unsigned char *bytes=(const void *)b;
 unsigned value=0x811c9dc5;
 for(size_t i=0;i<sizeof(*b);i++) value=value*0x1000193 ^ bytes[i];
 b->checksum=value;
}
static struct sce_scanin_buffers descriptor(int mode, uint64_t token) {
 struct sce_scanin_buffers b={0};
 unsigned count=mode==1 ? 8 : 4;
 b.token=token;b.align=0x200000;
 b.len=mode==0 ? 0x600000 : mode==1 ? 0x1800000 : 0x2000000;
 b.width=b.width_duplicate=mode==0 ? 1280 : 1920;
 b.height=mode==0 ? 720 : 1080;
 b.pitch=mode==2 ? 7680 : b.width;
 uint64_t stride=(uint64_t)b.height*b.pitch, plane=(uint64_t)b.height*b.width;
 for(unsigned i=0;i<count;i++) {
  b.primary[i]=0x880000000ULL+i*stride;
  b.secondary[i]=mode==2 ? b.primary[i]+plane : 0x880000000ULL+count*stride+i*plane/2;
 }
 checksum(&b);return b;
}
static void backing(struct sce_scanin_buffers *b) {
 struct sce_dmem_alloc_args a={0,0x30000000,b->len,b->align,3,0};
 assert(dio(profile_unit(),SCE_DMEM_ALLOCATE,&a)==0 && a.start==b->token);
 assert(probe(b->primary[0],b->len,1,1|(21<<24),10+profile_unit(),b->token,b->primary[0],0)==0);
 struct sce_dmem_protect_args p={b->token,b->len,0,SCE_DMEM_DEVICE_READ};
 assert(dio(profile_unit(),SCE_DMEM_PROTECT,&p)==0);
}
static void allocation_holds(unsigned expected) {
 struct sce_dmem_allocation *a;
 unsigned count=0;
 TAILQ_FOREACH(a,&state.aspace->dmem[profile_unit()].allocations,link) {
  assert(a->holds==expected);count++;
 }
 assert(count==1);
}
int main(void) {
 process.p_sysent=sce_exec_sysvec;
 fail_node=0;assert(sce_scanin_load()==ENOMEM && !sce_scanin_busy());
 fail_node=-1;assert(sce_scanin_load()==0);
 scan_current=0;
 process.p_sysent=NULL;assert(sce_scanin_open(sce_scanin_dev,3,0,&td)==EPERM);
 process.p_sysent=sce_exec_sysvec;
 /* d_open receives FREAD/FWRITE, not the userspace O_ACCMODE encoding. */
 for(unsigned modifiers=0;modifiers<4;modifiers++) {
  int flags=(modifiers&1 ? 4 : 0)|(modifiers&2 ? 0x100000 : 0);
  assert(sce_scanin_open(sce_scanin_dev,FREAD|flags,0,&td)==EACCES);
  assert(sce_scanin_open(sce_scanin_dev,FWRITE|flags,0,&td)==EACCES);
  assert(!sce_scanin_busy() && !scan_handles[0].data && TAILQ_EMPTY(&sce_scanin_files));
  assert(sce_scanin_open(sce_scanin_dev,FREAD|FWRITE|flags,0,&td)==0);
  scan_close(0);assert(!sce_scanin_busy());
 }
 scan_fail_priv=1;assert(sce_scanin_open(sce_scanin_dev,3,0,&td)==ENOMEM);
 assert(!sce_scanin_busy() && TAILQ_EMPTY(&sce_scanin_files));scan_fail_priv=0;
 for(int mode=0;mode<3;mode++) {
  dreset();scan_open(0);
  struct sce_scanin_buffers b=descriptor(mode,0), bad;
  struct sce_scanin_control ctl={{0}};
  uint32_t zero=0;
  assert(scan_ioctl(SCE_SCANIN_INITIALIZE,&ctl)==EINVAL);
  assert(scan_ioctl(SCE_SCANIN_REGISTER,&b)==EACCES);
  backing(&b);
  for(int fault=0;fault<9;fault++) {
   bad=b;
   switch(fault) {
    case 0: bad.checksum++;break;
    case 1: bad.primary[1]++;break;
    case 2: bad.secondary[1]++;break;
    case 3: bad.width_duplicate++;break;
    case 4: bad.zero=1;break;
    case 5: bad.align=0x10000;break;
    case 6: bad.height=0xffffffff;break;
    case 7: bad.token=0x4000;break;
    case 8: bad.len++;break;
   }
   if(fault) checksum(&bad);
   assert(scan_ioctl(SCE_SCANIN_REGISTER,&bad)==EINVAL);
   assert(domain_refs()==0);
  }
  assert(scan_ioctl(SCE_SCANIN_REGISTER,&b)==0 && domain_refs()==1 && object_refs(3)==3);
  assert(scan_ioctl(SCE_SCANIN_REGISTER,&b)==EBUSY && domain_refs()==1);
  struct sce_dmem_release_args release={0,b.len};
  assert(dio(0,SCE_DMEM_RELEASE,&release)==EBUSY);
  ctl.word[7]=1;assert(scan_ioctl(SCE_SCANIN_INITIALIZE,&ctl)==EINVAL);
  ctl.word[7]=0;
  assert(scan_ioctl(SCE_SCANIN_INITIALIZE,&ctl)==0);
  assert(scan_ioctl(SCE_SCANIN_INITIALIZE,&ctl)==0 && domain_refs()==1);
  struct uio u={&td};struct knote kn={0};
  assert(sce_scanin_stream(sce_scanin_dev,&u,0)==ENODEV);
  assert(sce_scanin_poll(sce_scanin_dev,POLLIN|POLLOUT,&td)==0);
  assert(sce_scanin_kqfilter(sce_scanin_dev,&kn)==ENODEV);
  assert(sce_scanin_mmap(sce_scanin_dev,0,0x4000,0,1)==EINVAL);
  for(unsigned i=0;i<3;i++) {
   ctl.word[0]=i==0 ? 0 : i==1 ? 4 : 7;
   assert(scan_ioctl(SCE_SCANIN_CONTROL,&ctl)==ENODEV);
   ctl.word[0]=i==0 ? 1 : i==1 ? 5 : 8;
   assert(scan_ioctl(SCE_SCANIN_CONTROL,&ctl)==0);
  }
  ctl.word[0]=99;assert(scan_ioctl(SCE_SCANIN_CONTROL,&ctl)==ENOTTY);
  assert(scan_ioctl(0x40049e05,&zero)==ENOTTY);
  assert(scan_ioctl(0x4004ff01,&zero)==ENOTTY);
  assert(scan_ioctl(FIONBIO,&zero)==0);
  /* No VA dependence after registration: backing remains held across unmap. */
  assert(unmap_probe(b.primary[0],b.len,0)==0 && object_refs(3)==2);
  assert(dio(0,SCE_DMEM_RELEASE,&release)==EBUSY);
  zero=1;assert(scan_ioctl(SCE_SCANIN_UNREGISTER,&zero)==EINVAL && domain_refs()==1);
  zero=0;assert(scan_ioctl(SCE_SCANIN_UNREGISTER,&zero)==0);
  assert(scan_ioctl(SCE_SCANIN_UNREGISTER,&zero)==0 && domain_refs()==0);
  assert(dio(0,SCE_DMEM_RELEASE,&release)==0);
  scan_close(0);assert(!sce_scanin_busy());
 }
 /* Two registrations hold the same allocation independently. */
 dreset();scan_open(0);struct sce_scanin_buffers b=descriptor(0,0);backing(&b);
 assert(scan_ioctl(SCE_SCANIN_REGISTER,&b)==0);scan_open(1);
 assert(scan_ioctl(SCE_SCANIN_REGISTER,&b)==0 && domain_refs()==2);
 scan_close(0);scan_current=1;assert(domain_refs()==1 && object_refs(3)==3);
 allocation_holds(1);
 struct sce_dmem_release_args release={0,b.len};
 struct sce_dmem_protect_args protect={0,b.len,0,0};
 assert(dio(0,SCE_DMEM_RELEASE,&release)==EBUSY);
 assert(dio(0,SCE_DMEM_PROTECT,&protect)==EBUSY && device_prot(0)==SCE_DMEM_DEVICE_READ);
 /* A different Sony image cannot operate a passed descriptor, even with the
  * same address space. Native callers cannot use it either. */
 struct sce_proc foreign={.aspace=state.aspace};struct proc other=process;other.sp=&foreign;
 struct thread other_td=td;other_td.td_proc=&other;
 struct sce_scanin_control ctl={{0}};
 assert(sce_scanin_ioctl(sce_scanin_dev,SCE_SCANIN_INITIALIZE,(char *)&ctl,3,&other_td)==EPERM);
 process.p_sysent=NULL;
 assert(scan_ioctl(SCE_SCANIN_INITIALIZE,&ctl)==EPERM);
 struct uio u={&td};assert(sce_scanin_stream(sce_scanin_dev,&u,0)==EPERM);
 assert(sce_scanin_poll(sce_scanin_dev,POLLIN,&td)==POLLERR);
 process.p_sysent=sce_exec_sysvec;
 /* Exit/exec release backing even if a passed or inherited fd survives. */
 void *retained=scan_handles[1].data;
 sce_scanin_detach(&state);
 assert(scan_handles[1].data==retained && sce_scanin_busy());
 assert(!((struct sce_scanin_file *)retained)->owner &&
        !((struct sce_scanin_file *)retained)->registration);
 assert(domain_refs()==0 && object_refs(3)==2); /* pool + live CPU alias */
 allocation_holds(0);
 /* Detach drops the registration hold, not the caller's allocation/grant.
  * Revoke explicitly through #15 while the detached file remains open. */
 assert(dio(0,SCE_DMEM_PROTECT,&protect)==0 && device_prot(0)==0);
 scan_open(0);
 assert(scan_ioctl(SCE_SCANIN_REGISTER,&b)==EACCES);
 assert(domain_refs()==0 && object_refs(3)==2);
 scan_close(0);scan_current=1;
 assert(dio(0,SCE_DMEM_RELEASE,&release)==0);
 assert(!allocation_count() && object_refs(3)==1 && domain_refs()==0);
 assert(scan_handles[1].data==retained && sce_scanin_busy());
 struct sce_dmem_alloc_args reused={release.start,release.start+b.len,b.len,b.align,3,0};
 assert(!dio(0,SCE_DMEM_ALLOCATE,&reused) && reused.start==release.start);
 assert(!device_prot(0));
 assert(!probe(b.primary[0],b.len,1,1|(21<<24),10,reused.start,b.primary[0],0));
 assert(scan_ioctl(SCE_SCANIN_REGISTER,&b)==EPERM); /* detached fd stays detached */
 assert(!unmap_probe(b.primary[0],b.len,0));
 assert(!dio(0,SCE_DMEM_RELEASE,&release));
 sce_scanin_detach(&state); /* repeated exit/exec cleanup remains harmless */
 assert(domain_refs()==0 && object_refs(3)==1);
 assert(scan_ioctl(SCE_SCANIN_INITIALIZE,&ctl)==EPERM);
 scan_close(1);assert(!sce_scanin_busy() && object_refs(3)==1 && domain_refs()==0);
 dreset();select_profile(1);scan_open(0);
 struct sce_scanin_buffers title_buffers=descriptor(0,0);backing(&title_buffers);
 assert(!scan_ioctl(SCE_SCANIN_REGISTER,&title_buffers));allocation_holds(1);
 scan_close(0);allocation_holds(0);
 sce_scanin_unload();sce_scanin_unload();dreset();
 assert(!domain_refs() && !live_objects());
 puts("scanin host: backing checksum permissions cleanup isolation PASS");return 0;
}
