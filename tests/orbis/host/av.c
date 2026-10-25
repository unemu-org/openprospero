/* Real production handlers, pthread-backed waits, isolated syscall doubles. */
static void wakeup(void *data) {
 struct sce_av_file *file=data;assert(!pthread_cond_broadcast(&file->lock.cv));
}
static void allow(void *a, size_t an, void *b, size_t bn) {
 regions[0]=(uintptr_t)a;lengths[0]=an;regions[1]=(uintptr_t)b;lengths[1]=bn;
}
static void open_file(struct handle *h, enum sce_av_kind kind) {
 current_file=h;assert(!sce_av_open(&nodes[kind],O_RDONLY,0,&td));
}
static void close_file(struct handle *h) {
 h->dtor(h->priv);h->priv=0;h->dtor=0;
}
static int read_file(struct handle *h, void *buf, long n, int flags, long *resid) {
 struct uio u={&td,n,buf};current_file=h;
 int error=sce_av_read(&nodes[SCE_AV_MBUS],&u,flags);*resid=u.uio_resid;return error;
}
static int ready(struct knote *kn) {
 struct sce_av_file *file=kn->kn_hook;mtx_lock(&file->lock);
 int result=kn->kn_fop->f_event(kn,0);mtx_unlock(&file->lock);return result;
}
struct reader { struct handle *h; pthread_t thread; int error; long resid; unsigned char buf[48]; };
static void *reader_main(void *data) {
 struct reader *r=data;curthread=&td;
 r->error=read_file(r->h,r->buf,sizeof(r->buf),0,&r->resid);return 0;
}
static void start(struct reader *r, struct handle *h) {
 r->h=h;memset(r->buf,0xa5,sizeof(r->buf));assert(!pthread_create(&r->thread,0,reader_main,r));
}
static void await_waits(int n, int count) {
 struct timespec limit;clock_gettime(CLOCK_REALTIME,&limit);limit.tv_sec+=3;
 pthread_mutex_lock(&observer);
 while (sleepers!=n || waits<count) assert(!pthread_cond_timedwait(&changed,&observer,&limit));
 pthread_mutex_unlock(&observer);
}
static void interrupt(struct handle *h, int code) {
 struct sce_av_file *file=h->priv;mtx_lock(&file->lock);file->lock.injected=code;
 wakeup(file);mtx_unlock(&file->lock);
}

static int control_call(struct handle *h, u_long cmd, void *arg) {
 current_file=h;return sce_av_ioctl(&nodes[SCE_AV_CONTROL],cmd,arg,0,&td);
}
static void test_control(void) {
 struct handle h={0};open_file(&h,SCE_AV_CONTROL);
 struct sce_av_file *f=h.priv;
 uint32_t row[22]={14836,2199,2112,192,0,44,1124,1121,41,0,5,1114620559,
  0,0,0,0,0,0,0,0,1,148500};
 uint32_t out[24];uint64_t update[12]={0};
 update[0]=(uintptr_t)row;update[2]=(uintptr_t)&out[1];update[5]=(uintptr_t)&out[5];
 update[7]=(uintptr_t)&out[9];update[8]=(uintptr_t)&out[13];update[10]=(uintptr_t)&out[17];
 uint64_t clock[2]={UINT64_C(0xa5a5a5a500011170),(uintptr_t)&out[21]};
 uint64_t ptr=(uintptr_t)&out[21], timing[3]={UINT64_C(0xa5a5a5a500000000),(uintptr_t)row,0};
 uint32_t bit[2]={0,0xa5a5a500},ppll[4]={0,2,14836,0xa5a5a501};
 allow(row,sizeof(row),out,sizeof(out));
 assert(!control_call(&h,SCE_AV_CHECK_READY_FLAG,&ptr) && !out[21]);
 assert(!control_call(&h,SCE_AV_CANCEL_VGA,0) && !control_call(&h,SCE_AV_MPCT_SETUP,0));
 memset(out,0xa5,sizeof(out));
 assert(!control_call(&h,SCE_AV_PLL_SET_DISPCLK,clock) && out[21]==1 && out[20]==0xa5a5a5a5 && out[22]==0xa5a5a5a5);
 bit[1]|=1;assert(!control_call(&h,SCE_AV_ENABLE_DCFE_CLOCK,bit));
 for (int pass=0;pass<2;pass++) {
  memset(out,0xa5,sizeof(out));
  assert(!control_call(&h,SCE_AV_UPDATE_VMODE_PARAMS,update));
  assert(out[1]==0 && out[5]==1 && out[9]==1 && out[10]==0 && out[13]==2 && out[17]==0);
  for (int i=0;i<24;i++)
   if(i!=1 && i!=5 && i!=9 && i!=10 && i!=13 && i!=17) assert(out[i]==0xa5a5a5a5);
  bit[1]=0xa5a5a500;assert(!control_call(&h,SCE_AV_ENABLE_CRTC,bit));
  bit[1]|=1;assert(!control_call(&h,SCE_AV_MASTER_UPDATE_LOCK,bit));
  struct sce_av_mode before=f->active;
  assert(!control_call(&h,SCE_AV_PLL_SET_PPLL,ppll));
  assert(!control_call(&h,SCE_AV_CHECK_READY_FLAG,&ptr) && out[21]==0);
  assert(!control_call(&h,SCE_AV_SET_TIMING,timing));
  row[21]++; /* copied timing is independent of the user's storage */
  assert(f->staged.timing[21]+1==row[21]);row[21]--;
  assert(!control_call(&h,SCE_AV_ENABLE_CRTC,bit));
  assert(!control_call(&h,SCE_AV_CHECK_READY_FLAG,&ptr) && out[21]==1);
  assert(!memcmp(&before,&f->active,sizeof(before)) && f->locked);
  assert(f->staged.timing_valid && f->staged.crtc && f->staged.pll==2 && f->staged.ppll_flag==1);
  bit[1]=0xa5a5a500;assert(!control_call(&h,SCE_AV_MASTER_UPDATE_LOCK,bit));
  assert(!f->locked && !memcmp(f->active.timing,row,sizeof(row)) && f->active.crtc);
  /* Fault and injected failure at all fatal queue gates leave state untouched. */
  const u_long commands[]={SCE_AV_UPDATE_VMODE_PARAMS,SCE_AV_PLL_SET_PPLL,SCE_AV_SET_TIMING};
  void *args[]={update,ppll,timing};
  for (int i=0;i<3;i++) {
   struct sce_av_file snapshot=*f;
   memset(out,0xa5,sizeof(out));test_sp.av_fail_cmd=commands[i];
   assert(control_call(&h,commands[i],args[i])==EIO && !test_sp.av_fail_cmd);
   assert(!memcmp(&snapshot.active,&f->active,sizeof(f->active)) && !memcmp(&snapshot.staged,&f->staged,sizeof(f->staged)));
   assert(!memcmp(snapshot.requested_timing,f->requested_timing,sizeof(row)));
   for (int j=0;j<24;j++) assert(out[j]==0xa5a5a5a5);
  }
  struct sce_av_mode snapshot=f->active;
  for(int i=0;i<5;i++) {
   int index=(int[]){2,5,7,8,10}[i];uint64_t saved=update[index];update[index]=1;
   assert(control_call(&h,SCE_AV_UPDATE_VMODE_PARAMS,update)==EFAULT);
   assert(!memcmp(&snapshot,&f->active,sizeof(snapshot)));update[index]=saved;
  }
 }
 uint32_t fmt[2]={2,1};assert(!control_call(&h,SCE_AV_FMT_SET_SRC,fmt));
 assert(!control_call(&h,SCE_AV_FMT_PIXEL_ENCODING,fmt));
 assert(!control_call(&h,SCE_AV_FMT_ENABLE_TRUNC,fmt));assert(f->active.fmt[2].trunc_depth==1);
 assert(!control_call(&h,SCE_AV_FMT_DISABLE_TRUNC,fmt));assert(!f->active.fmt[2].trunc_depth);
 uint8_t config[0x9c];memset(config,0xa5,sizeof(config));allow(config,sizeof(config),out,sizeof(out));
 uint64_t arg[3]={UINT64_C(0x00000002a5a5a501),(uintptr_t)config,0};
 assert(!control_call(&h,SCE_AV_FMT_SPATIAL_DITHER,arg));assert(f->active.fmt[2].dither);
 assert(!memcmp(f->active.fmt[2].dither_config,config,0x1c));
 assert(!control_call(&h,SCE_AV_FMT_CLAMP,arg));assert(f->active.fmt[2].clamp);
 assert(!memcmp(f->active.fmt[2].clamp_config,config,0x14));
 arg[0]=UINT64_C(0xa5a5221100000000);
 assert(!control_call(&h,SCE_AV_DP_SET_MSA,arg));assert(f->active.msa_selectors[0]==0x11 && f->active.msa_selectors[1]==0x22);
 arg[0]=0;arg[2]=UINT64_C(0xa5a5a5a5a5a5a501);
 assert(!control_call(&h,SCE_AV_DP_ON,arg) && f->active.dp_on);
 arg[2]&=~UINT64_C(1);assert(!control_call(&h,SCE_AV_DP_OFF,arg) && !f->active.dp_on);
 for(int j=0;j<9;j++) {
  const u_long commands[]={SCE_AV_ENABLE_CRTC,SCE_AV_BLANK,SCE_AV_ENABLE_DATA_REQ,SCE_AV_SET_DBUFF,
   SCE_AV_ENABLE_DCFE_CLOCK,SCE_AV_ENABLE_PREFETCH,SCE_AV_BLND_ENABLE_PTI,SCE_AV_PRE_BLANK,SCE_AV_MASTER_UPDATE_LOCK};
  assert(control_call(&h,commands[j]^0x40000,bit)==EINVAL);
  assert(control_call(&h,commands[j]^0x40000000,bit)==EINVAL);
 }
 struct knote idle={.kn_filter=EVFILT_READ};current_file=&h;
 assert(!sce_av_kqfilter(&nodes[1],&idle) && !ready(&idle) && !idle.kn_data);
 assert(!sce_av_poll(&nodes[1],POLLIN|POLLOUT,&td));
 assert(sce_av_ioctl(&nodes[1],SCE_AV_CANCEL_VGA,0,0,&native_td)==EPERM);
 curthread=&native_td;assert(ready(&idle) && (idle.kn_flags&EV_ERROR));curthread=&td;
 idle.kn_fop->f_detach(&idle);close_file(&h);
}

int main(void) {
 curthread=&td;
 /* Rollback at every creation boundary, including a repeated unload. */
 for (int n=1;n<=3;n++) {
  made=destroyed=0;fail_make=n;assert(sce_av_load()==EEXIST);
  assert(destroyed==n-1 && !sce_av_busy());sce_av_unload();assert(destroyed==n-1);
 }
 fail_make=0;made=destroyed=0;assert(!sce_av_load());
 for (int n=0;n<3;n++) {
  assert(sce_av_open(&nodes[n],0,0,&native_td)==EPERM);
  assert(sce_av_open(&nodes[n],0,0,&prospero_td)==EPERM);
  for (int mode=1;mode<=3;mode++) {
   for (unsigned modifiers=0;modifiers<4;modifiers++) {
    struct handle opened={0};current_file=&opened;
    int flags=mode|(modifiers&1 ? 4 : 0)|(modifiers&2 ? 0x100000 : 0);
    /* FreeBSD d_open access bits are FREAD=1 / FWRITE=2. */
    assert(sce_av_open(&nodes[n],flags,0,&td)==0);
    close_file(&opened);
    assert(!sce_av_busy() && !allocated && !mutexes);
   }
  }
 }
 struct handle hdmi={0},bus={0},second={0};current_file=&hdmi;
 fail_priv=1;assert(sce_av_open(&nodes[0],0,0,&td)==ENOMEM);
 assert(!allocated && !mutexes && !sce_av_busy());fail_priv=0;
 test_control();
 open_file(&hdmi,SCE_AV_HDMI);open_file(&bus,SCE_AV_MBUS);open_file(&second,SCE_AV_MBUS);
 assert(sce_av_busy() && allocated==3 && mutexes==3);
 unsigned char a[3]={0xa5,0xa5,0xa5},b[3]={0xa5,0xa5,0xa5};
 struct sce_av_pair pair={(uintptr_t)(a+1),(uintptr_t)(b+1)};
 struct sce_av_pointer ptr={pair.first};allow(a,3,b,3);
 assert(!sce_av_ioctl(&nodes[0],SCE_HDMI_GET_CONFIG,(char *)&pair,0,&td));
 assert(a[1]==1 && b[1]==2 && a[0]==0xa5 && a[2]==0xa5 && b[0]==0xa5 && b[2]==0xa5);
 assert(pair.first==(uintptr_t)(a+1) && pair.second==(uintptr_t)(b+1));
 assert(!sce_av_ioctl(&nodes[0],SCE_HDMI_GET_STATE,(char *)&ptr,0,&td) && a[1]==0);
 pair.first=UINTPTR_MAX;
 unsigned char saved=b[1];
 assert(sce_av_ioctl(&nodes[0],SCE_HDMI_GET_EDID,(char *)&pair,0,&td)==SCE_HDMI_NO_SINK && b[1]==saved);
 pair.first=(uintptr_t)(a+1);
 assert(!sce_av_ioctl(&nodes[0],SCE_HDMI_GET_DP_STATE,(char *)&pair,0,&td));
 assert(a[1]==0xff && b[1]==0x1b);
 pair.first=UINTPTR_MAX;
 assert(pair.first==UINTPTR_MAX && pair.second==(uintptr_t)(b+1));
 assert(sce_av_ioctl(&nodes[0],SCE_HDMI_GET_CONFIG,(char *)&pair,0,&td)==EFAULT);
 pair.first=(uintptr_t)(a+1);pair.second=UINTPTR_MAX;a[1]=0xa5;
 assert(sce_av_ioctl(&nodes[0],SCE_HDMI_GET_CONFIG,(char *)&pair,0,&td)==EFAULT && a[1]==1);
 ptr.address=0;
 assert(sce_av_ioctl(&nodes[0],SCE_HDMI_GET_STATE,(char *)&ptr,0,&td)==EFAULT);
 logs=0;u_int word=0xa5a5a5a5;
 for (int n=0;n<3;n++) {
  assert(sce_av_ioctl(&nodes[n],0x4004ff01,(char *)&word,0,&td)==ENOTTY);
  assert(sce_av_ioctl(&nodes[n],0x8008ff01,(char *)&word,0,&td)==ENOTTY);
  assert(sce_av_ioctl(&nodes[n],FIONBIO,(char *)&word,0,&td)==0);
  assert(sce_av_ioctl(&nodes[n],FIOASYNC,(char *)&word,0,&td)==0);
  assert(sce_av_ioctl(&nodes[n],SCE_HDMI_GET_CONFIG,(char *)&pair,0,&native_td)==EPERM);
 }
 assert(logs==3 && strstr(last_log,"size 4") && word==0xa5a5a5a5);
 assert(sce_av_ioctl(&nodes[0],0x40088d0c,(char *)&ptr,0,&td)==ENOTTY);
 assert(sce_av_ioctl(&nodes[0],0x40108d1a,(char *)&pair,0,&td)==ENOTTY);
 /* Supported controls require their own cdevpriv below. */
 assert(sce_av_ioctl(&nodes[2],SCE_HDMI_GET_STATE,(char *)&ptr,0,&td)==ENOTTY);
 current_file=&bus;
 struct knote kn={.kn_filter=EVFILT_READ};assert(!sce_av_kqfilter(&nodes[2],&kn));
 assert(ready(&kn) && kn.kn_data==48);
 assert(sce_av_poll(&nodes[2],POLLIN|POLLOUT,&td)==POLLIN);
 unsigned char buf[64];memset(buf,0xa5,sizeof(buf));long resid;
 assert(read_file(&bus,buf,0,0,&resid)==0 && ready(&kn));
 assert(read_file(&bus,buf,47,0,&resid)==EINVAL && resid==47 && ready(&kn));
 assert(read_file(&bus,0,48,0,&resid)==EFAULT && resid==48 && ready(&kn));
 assert(!read_file(&bus,buf,64,0,&resid) && resid==16);
 struct sce_av_event snapshot={.system=9};assert(!memcmp(buf,&snapshot,48));
 for (int n=48;n<64;n++) assert(buf[n]==0xa5);
 assert(!ready(&kn) && kn.kn_data==0);
 assert(sce_av_poll(&nodes[2],POLLIN|POLLOUT,&td)==0);
 assert(read_file(&bus,buf,48,O_NONBLOCK,&resid)==EAGAIN && resid==48);
 assert(!read_file(&second,buf,48,0,&resid) && resid==0);
 current_file=&hdmi;struct uio u={&td,48,buf};
 assert(sce_av_read(&nodes[0],&u,0)==ENODEV && sce_av_write(&nodes[0],&u,0)==ENODEV);
 assert(sce_av_poll(&nodes[0],POLLIN|POLLOUT,&td)==0);
 struct knote unsupported={.kn_filter=EVFILT_READ};assert(sce_av_kqfilter(&nodes[0],&unsupported)==ENODEV);
 assert(sce_av_mmap(&nodes[0],0,4096,0,3)==EINVAL);
 /* Existing descriptors remain protected after a native exec/transfer. */
 u.uio_td=&native_td;assert(sce_av_read(&nodes[2],&u,0)==EPERM);
 assert(sce_av_write(&nodes[0],&u,0)==EPERM);
 assert(sce_av_poll(&nodes[2],POLLIN,&native_td)==POLLERR);
 curthread=&native_td;assert(sce_av_kqfilter(&nodes[2],&unsupported)==EPERM);
 assert(ready(&kn) && kn.kn_data==EPERM && (kn.kn_flags&EV_ERROR));
 assert(sce_av_mmap(&nodes[0],0,4096,0,3)==EPERM);assert(sce_av_busy());curthread=&td;
 assert(!ready(&kn) && !kn.kn_flags);
 /* Competing readers of the SAME initial snapshot: exactly one transfer. */
 struct handle shared={0};open_file(&shared,SCE_AV_MBUS);
 struct reader first={0},other={0};int initial_waits=waits;
 start(&first,&shared);start(&other,&shared);await_waits(1,initial_waits+1);
 interrupt(&shared,EINTR);
 assert(!pthread_join(first.thread,0) && !pthread_join(other.thread,0));
 assert((first.error==0 && first.resid==0 && other.error==EINTR && other.resid==48) ||
        (other.error==0 && other.resid==0 && first.error==EINTR && first.resid==48));
 assert(!memcmp(first.error==0?first.buf:other.buf,&snapshot,48));close_file(&shared);
 /* True sleeps, spurious wake/requeue, signal errors, and two shared-fd readers. */
 struct reader r={0},s={0};int before=waits;
 start(&r,&bus);await_waits(1,before+1);interrupt(&bus,0);await_waits(1,before+2);
 interrupt(&bus,EINTR);assert(!pthread_join(r.thread,0) && r.error==EINTR && r.resid==48);
 for (int n=0;n<48;n++) assert(r.buf[n]==0xa5);
 interrupt(&bus,0);before=waits;start(&r,&bus);start(&s,&bus);await_waits(2,before+2);
 interrupt(&bus,ERESTART);assert(!pthread_join(r.thread,0) && !pthread_join(s.thread,0));
 assert(r.error==ERESTART && s.error==ERESTART && r.resid==48 && s.resid==48);
 kn.kn_fop->f_detach(&kn);close_file(&hdmi);close_file(&bus);close_file(&second);
 assert(!sce_av_busy() && !allocated && !mutexes);
 /* Adversarial unknown commands cannot turn diagnostics into a stream. */
 struct handle diagnostic={0};open_file(&diagnostic,SCE_AV_CONTROL);
 int prior_logs=logs;
 for (int repeat=0;repeat<2;repeat++)
  for (unsigned i=0;i<80;i++)
   assert(control_call(&diagnostic,0xc004e000UL+i,&word)==ENOTTY);
 assert(logs-prior_logs<=17 && sce_av_log_count[SCE_AV_CONTROL]<=81);
 close_file(&diagnostic);
 sce_av_unload();sce_av_unload();assert(destroyed==3);
 assert(!sce_av_load());sce_av_unload();
 puts("av host: pointers events waits isolation rollback PASS");return 0;
}
