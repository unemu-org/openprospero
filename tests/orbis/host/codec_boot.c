static int codec_request(unsigned fd, u_long cmd, void *data) {
 current_fd=fd;return codec_ioctl(NULL,cmd,data,0,&td);
}
int main(void) {
 dreset();
 for(int i=0;i<3;i++) {fail_node=i;assert(orbis_codec_load()==ENOMEM && nodes==0);}
 fail_node=-1;assert(!orbis_codec_load() && nodes==3);
 current_fd=0;fail_priv=1;
 assert(codec_open(codec_nodes[0],0,0,&td)==ENOMEM && !codec_refs && !domain_holds);
 fail_priv=0;
 for(unsigned i=0;i<2;i++) { current_fd=i;assert(!codec_open(codec_nodes[i],0,0,&td)); }
 assert(orbis_codec_busy() && domain_holds==2);
 uint64_t output[13];memset(output,0xa5,sizeof(output));
 assert(!codec_request(0,ORBIS_UVD_VERSION,output) && *(uint32_t *)output==0x20000);
 assert(((uint32_t *)output)[1]==0xa5a5a5a5);
 assert(!codec_request(0,ORBIS_UVD_BASE,output) && output[0]==ORBIS_UVD_HEAP && output[1]==0xa5a5a5a5a5a5a5a5ULL);
 assert(!codec_request(0,ORBIS_UVD_START,NULL));
 assert(((struct orbis_codec_file *)descriptors[0].data)->active);
 assert(!codec_request(0,ORBIS_UVD_STOP,NULL));
 assert(!((struct orbis_codec_file *)descriptors[0].data)->active);
 const u_long cmds[]={ORBIS_UVD_VERSION,ORBIS_UVD_BASE,ORBIS_UVD_START,ORBIS_UVD_STOP,
  ORBIS_VCE_VERSION,ORBIS_VCE_CONFIG,ORBIS_VCE_EVENT,ORBIS_VCE_UNEVENT,ORBIS_VCE_STOP,ORBIS_VCE_SCANIN};
 for(unsigned i=0;i<nitems(cmds);i++) {
  unsigned fd=i<4?0:1;
  assert(codec_request(fd,cmds[i]^0x10000,output)==ENOTTY);
  assert(codec_request(fd,cmds[i]^0x40000000,output)==ENOTTY);
 }
 assert(!codec_request(1,ORBIS_VCE_VERSION,output) && *(uint32_t *)output==0x700);
 struct orbis_vce_event event={.handle=-1};
 assert(codec_request(1,ORBIS_VCE_EVENT,&event)==EINVAL && event.handle==-1);
 struct orbis_vce_config config={.address=0x300000000ULL};
 config.word[4]=0x1000;config.word[5]=0x101000;config.word[6]=64;
 config.word[7]=8;config.word[8]=0xca58;config.word[14]=2;
 assert(codec_request(1,ORBIS_VCE_CONFIG,&config)==EACCES);
 assert(!probe(config.address,0x108000,0x33,MAP_SHARED|MAP_ANON,-1,0,config.address,0));
 assert(!codec_request(1,ORBIS_VCE_CONFIG,&config));
 assert(!codec_request(1,ORBIS_VCE_EVENT,&event) && event.handle==0);
 event.selector=1;assert(codec_request(1,ORBIS_VCE_EVENT,&event)==EINVAL);event.selector=0;
 config.word[8]=0x100001;assert(codec_request(1,ORBIS_VCE_CONFIG,&config)==EINVAL);config.word[8]=0xca58;
 config.address++;assert(codec_request(1,ORBIS_VCE_CONFIG,&config)==EINVAL);config.address--;
 memset(output,0xa5,sizeof(output));assert(!codec_request(1,ORBIS_VCE_SCANIN,output));
 for(unsigned i=0;i<12;i++) assert(output[i]==0);
 assert(output[12]==0xa5a5a5a5a5a5a5a5ULL);
 output[0]=0;assert(!codec_request(1,ORBIS_VCE_UNEVENT,output));
 assert(codec_request(1,ORBIS_VCE_UNEVENT,output)==EINVAL);
 assert(!codec_request(1,ORBIS_VCE_STOP,output));
 assert(codec_request(1,ORBIS_VCE_SCANIN,output)==EINVAL);
 /* Unknown submit envelopes with poison nested pointers are never accessed. */
 memset(output,0xff,sizeof(output));
 assert(codec_request(0,0x80188308,output)==ENOTTY);
 assert(codec_request(1,0xc0308403,output)==ENOTTY);
 for(unsigned i=0;i<2;i++) {
  unsigned logged=logs;
  for(unsigned j=0;j<100;j++) assert(codec_request(i,0xc0048500+j,output)==ENOTTY);
  assert(logs-logged<=17 && codec_nunknown[i]==16 && codec_saturated[i]>0);
 }
 /* Interrupt both codec-lock waits; preserve lock, output and state. */
 sx_xlock(&codec_lock);
 for(unsigned i=0;i<2;i++) for(unsigned j=0;j<2;j++) {
  graphics_lock_error=j?ERESTART:EINTR;
  assert(codec_request(i,i?ORBIS_VCE_VERSION:ORBIS_UVD_VERSION,output)==graphics_lock_error);
  assert(codec_lock.locked && output[0]==UINT64_MAX);
 }
 graphics_lock_error=0;sx_xunlock(&codec_lock);
 void *sysvec=process.p_sysent;process.p_sysent=NULL;
 assert(codec_open(codec_nodes[0],0,0,&td)==EPERM);
 for(unsigned i=0;i<2;i++) assert(codec_request(i,cmds[i],output)==EPERM);
 process.p_sysent=sysvec;
 struct sce_aspace other={0};struct sce_aspace *saved=state.aspace;state.aspace=&other;
 for(unsigned i=0;i<2;i++) assert(codec_request(i,cmds[i],output)==EPERM);
 state.aspace=saved;
 vm_ooffset_t off=0;vm_object_t obj=NULL;
 assert(codec_mmap(NULL,&off,0x4000,&obj,1)==EINVAL && !obj);
 /* One owned scanin page across repeated DCE queries, no arbitrary token. */
 struct orbis_codec_scanin scan,again;
 assert(!orbis_codec_scanin(&td,&scan) && scan.size==0x4000);
 for(unsigned i=0;i<100;i++) assert(!orbis_codec_scanin(&td,&again) && !memcmp(&scan,&again,sizeof(scan)));
 assert(allocation_count()==1);
 struct sce_dmem_release_args release={scan.token,scan.size};
 sx_xlock(&state.aspace->lock);
 assert(sce_dmem_release(&td,&state,&state.aspace->dmem[0],&release)==EBUSY);
 sx_xunlock(&state.aspace->lock);
 release_fd(0);release_fd(1);assert(!orbis_codec_busy() && !domain_holds);
 current_fd=0;assert(!codec_open(codec_nodes[1],0,0,&td));
 assert(codec_request(0,ORBIS_VCE_SCANIN,output)==EINVAL);
 release_fd(0);orbis_codec_unload();assert(nodes==0);
 dreset();select_profile(1);
 assert(!orbis_codec_scanin(&td,&scan) && scan.size==0x4000);
 assert(TAILQ_EMPTY(&state.aspace->dmem[0].allocations));
 assert(!TAILQ_EMPTY(&state.aspace->dmem[1].allocations));
 dreset();assert(!objects && !domain_holds);
 assert(graphics_lock_waits>0);(void)observations;
 puts("codec boot host PASS");return 0;
}
