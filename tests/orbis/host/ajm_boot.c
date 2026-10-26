static int ajm_request(unsigned fd,u_long cmd,void *data) {
 current_fd=fd;return codec_ioctl(NULL,cmd,data,0,&td);
}
int main(void) {
 dreset();
 for(int i=0;i<3;i++) {fail_node=i;assert(orbis_codec_load()==ENOMEM && !nodes);}
 fail_node=-1;assert(!orbis_codec_load() && nodes==3);
 current_fd=0;fail_priv=1;
 assert(codec_open(codec_nodes[2],0,0,&td)==ENOMEM && !codec_refs && !domain_holds);
 fail_priv=0;
 for(unsigned i=0;i<2;i++) {current_fd=i;assert(!codec_open(codec_nodes[2],0,0,&td));}
 assert(codec_refs==2 && domain_holds==2 && orbis_codec_busy());
 struct orbis_ajm_request r,before;
 memset(&r,0xa5,sizeof(r));r.module=1;before=r;before.result=0;
 assert(!ajm_request(0,ORBIS_AJM_REGISTER,&r) && !memcmp(&r,&before,sizeof(r)));
 before.result=ORBIS_AJM_REGISTERED;
 assert(!ajm_request(0,ORBIS_AJM_REGISTER,&r) && !memcmp(&r,&before,sizeof(r)));
 assert(!ajm_request(1,ORBIS_AJM_REGISTER,&r) && r.result==0);
 r.module=0;assert(!ajm_request(0,ORBIS_AJM_REGISTER,&r) && !r.result);
 const u_long cmds[]={ORBIS_AJM_FINALIZE,ORBIS_AJM_REGISTER,ORBIS_AJM_UNREGISTER};
 for(unsigned i=0;i<3;i++) {
  memset(&r,0xff,sizeof(r));before=r;
  assert(ajm_request(0,cmds[i]^0x10000,&r)==ENOTTY && !memcmp(&r,&before,sizeof(r)));
  assert(ajm_request(0,cmds[i]^0x40000000,&r)==ENOTTY && !memcmp(&r,&before,sizeof(r)));
 }
 const uint32_t invalid[]={23,UINT32_MAX};
 for(unsigned i=0;i<nitems(invalid);i++) {
  r.module=invalid[i];before=r;
  assert(ajm_request(0,ORBIS_AJM_REGISTER,&r)==EINVAL && !memcmp(&r,&before,sizeof(r)));
  assert(ajm_request(0,ORBIS_AJM_UNREGISTER,&r)==EINVAL && !memcmp(&r,&before,sizeof(r)));
 }
 for(unsigned i=1;i<=11;i++) if(i!=3 && i!=4 && i!=5)
  assert(ajm_request(0,0xc0288900+i,(void *)(uintptr_t)1)==ENOTTY);
 for(uint32_t module=7;module<=10;module+=3) {
  r.module=module;assert(!ajm_request(0,ORBIS_AJM_REGISTER,&r) && !r.result);
  struct orbis_ajm_instance inst,prev;
  memset(&inst,0xa5,sizeof(inst));inst.module=module;prev=inst;
  prev.result=ORBIS_AJM_UNSUPPORTED;prev.id=UINT32_MAX;
  assert(!ajm_request(0,ORBIS_AJM_INSTANCE_CREATE,&inst) && !memcmp(&inst,&prev,sizeof(inst)));
  assert(!ajm_request(0,ORBIS_AJM_UNREGISTER,&r) && !r.result);
  prev.result=ORBIS_AJM_ABSENT;
  assert(!ajm_request(0,ORBIS_AJM_INSTANCE_CREATE,&inst) && !memcmp(&inst,&prev,sizeof(inst)));
  inst.module=23;prev=inst;
  assert(ajm_request(0,ORBIS_AJM_INSTANCE_CREATE,&inst)==EINVAL && !memcmp(&inst,&prev,sizeof(inst)));
  assert(ajm_request(0,ORBIS_AJM_INSTANCE_CREATE^0x10000,&inst)==ENOTTY);
  assert(ajm_request(0,ORBIS_AJM_INSTANCE_CREATE^0x40000000,&inst)==ENOTTY);
 }
 r.module=2;assert(!ajm_request(0,ORBIS_AJM_REGISTER,&r) && r.result==ORBIS_AJM_UNSUPPORTED);
 r.module=8;assert(!ajm_request(0,ORBIS_AJM_REGISTER,&r) && r.result==ORBIS_AJM_UNSUPPORTED);
 /* Interruptible lock errors leave output and registration untouched. */
 sx_xlock(&codec_lock);before=r;
 for(unsigned i=0;i<2;i++) {
  graphics_lock_error=i?ERESTART:EINTR;
  assert(ajm_request(0,ORBIS_AJM_REGISTER,&r)==graphics_lock_error &&
   !memcmp(&r,&before,sizeof(r)) && codec_lock.locked);
 }
 graphics_lock_error=0;sx_xunlock(&codec_lock);
 unsigned logged=logs;
 for(unsigned i=0;i<100;i++) assert(ajm_request(0,0xc0288a00+i,&r)==ENOTTY);
 assert(logs-logged<=17 && codec_nunknown[2]==16 && codec_saturated[2]>0);
 void *vec=process.p_sysent;process.p_sysent=NULL;
 assert(codec_open(codec_nodes[2],0,0,&td)==EPERM);
 assert(ajm_request(0,ORBIS_AJM_REGISTER,&r)==EPERM);
 vm_ooffset_t off=0;vm_object_t object=NULL;
 assert(codec_mmap(NULL,&off,0x4000,&object,1)==EPERM);
 process.p_sysent=vec;
 struct sce_aspace other={0};struct sce_aspace *saved=state.aspace;state.aspace=&other;
 assert(ajm_request(0,ORBIS_AJM_REGISTER,&r)==EPERM);
 assert(codec_mmap(NULL,&off,0x4000,&object,1)==EPERM);state.aspace=saved;
 assert(codec_mmap(NULL,&off,0x4000,&object,1)==EINVAL && !object);
 r.module=0;assert(!ajm_request(0,ORBIS_AJM_UNREGISTER,&r) && !r.result);
 assert(!ajm_request(0,ORBIS_AJM_UNREGISTER,&r) && r.result==ORBIS_AJM_ABSENT);
 r.module=1;assert(!ajm_request(0,ORBIS_AJM_UNREGISTER,&r) && !r.result);
 assert(!ajm_request(1,ORBIS_AJM_REGISTER,&r) && r.result==ORBIS_AJM_REGISTERED);
 memset(&r,0xff,sizeof(r));before=r;before.result=0;
 assert(!ajm_request(0,ORBIS_AJM_FINALIZE,&r) && !memcmp(&r,&before,sizeof(r)));
 struct orbis_codec_file *file=descriptors[0].data;
 assert(!file->active && !file->ajm_modules);
 for(unsigned i=0;i<3;i++) {before=r;assert(ajm_request(0,cmds[i],&r)==EINVAL && !memcmp(&r,&before,sizeof(r)));}
 assert(ajm_request(0,0xc0288907,(void *)(uintptr_t)1)==ENOTTY);
 release_fd(0);assert(codec_refs==1 && domain_holds==1);
 release_fd(1);assert(!orbis_codec_busy() && !domain_holds);
 current_fd=0;assert(!codec_open(codec_nodes[2],0,0,&td));r.module=1;
 assert(!ajm_request(0,ORBIS_AJM_REGISTER,&r) && !r.result);
 release_fd(0);orbis_codec_unload();assert(!nodes);
 dreset();assert(!objects && !domain_holds);(void)observations;
 assert(graphics_lock_waits>0);puts("ajm boot host PASS");return 0;
}
