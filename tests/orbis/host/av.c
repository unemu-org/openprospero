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
 assert(sce_av_ioctl(&nodes[1],0x20009a12,0,0,&td)==ENOTTY);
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
 sce_av_unload();sce_av_unload();assert(destroyed==3);
 assert(!sce_av_load());sce_av_unload();
 puts("av host: pointers events waits isolation rollback PASS");return 0;
}
