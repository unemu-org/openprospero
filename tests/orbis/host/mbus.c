static int read_record(struct handle *h,struct sce_mbus_event *event,long size,int flags) {
 current_file=h;
 struct uio uio={&td,size,(void *)event};
 int error=sce_mbus_read(&node,&uio,flags);
 assert(uio.uio_resid==(error ? size : size ? size-48 : 0));
 return error;
}
/* Every topology transition is one coherent USB/logical pair. */
static int read_pair(struct handle *h,struct sce_mbus_event *event,long size,int flags) {
 int error=read_record(h,event,size,flags);
 if(error) return error;
 struct sce_mbus_event parent=*event,logical;
 assert(parent.bus==1 && parent.device==1 && parent.selector==0 && parent.usage==1);
 assert(!read_record(h,&logical,48,flags));
 assert(logical.bus==0 && logical.device==SCE_HID_PAD_KEY && logical.selector==0 &&
        logical.usage==0 && logical.status==parent.status);
 for(unsigned i=0;i<24;i++) assert(!logical.reserved[i]);
 return 0;
}
static int readiness(struct knote *kn) {
 struct sce_mbus_file *file=kn->kn_hook;
 mtx_lock(&file->lock);int result=kn->kn_fop->f_event(kn,0);mtx_unlock(&file->lock);
 return result;
}
static void overflow_during_copy(void) {
 during_copy=NULL;
 for(unsigned i=0;i<66;i++) assert(!sce_hid_pad_set(&jail_a,i%2==0,0));
}
static void *topology_producer(void *arg) {
 struct prison *pr=arg;curthread=&native_td;
 for(unsigned i=0;i<2000;i++) assert(!sce_hid_pad_set(pr,i%2==0,0));
 return NULL;
}
int main(void) {
 struct handle a={0},b={0},late={0},other={0};
 struct sce_mbus_event event,saved;
 struct sce_mbus_info info;
 curthread=&td;current_file=&a;
 assert(!sce_hid_load());
 fail_make=1;assert(sce_mbus_load()==EEXIST);sce_mbus_unload();
 fail_make=0;assert(!sce_mbus_load());
 assert(sce_mbus_open(&node,2,0,&native_td)==EPERM);
 assert(sce_mbus_open(&node,2,0,&prospero_td)==EPERM);
 fail_priv=1;assert(sce_mbus_open(&node,2,0,&td)==ENOMEM);
 assert(!sce_mbus_busy() && !sce_hid_busy() && !jail_a.refs);
 fail_priv=0;assert(!sce_mbus_open(&node,2,0,&td));
 assert(sce_mbus_busy() && sce_hid_busy());
 memset(&event,0xa5,sizeof(event));saved=event;
 assert(!read_record(&a,&event,0,0));
 assert(read_record(&a,&event,47,0)==EINVAL);
 assert(read_record(&a,&event,48,O_NONBLOCK)==EAGAIN);
 assert(read_record(&a,&event,48,0)==EINTR && sleeps==2);
 assert(!memcmp(&event,&saved,48));
 assert(!sce_mbus_poll(&node,POLLIN|POLLRDNORM,&td));
 struct knote kn={.kn_filter=EVFILT_READ};
 assert(!sce_mbus_kqfilter(&node,&kn) && !readiness(&kn) && kn.kn_data==0);
 struct knote bad={.kn_filter=EVFILT_WRITE};
 assert(sce_mbus_kqfilter(&node,&bad)==ENODEV);
 memset(&info,0xa5,sizeof(info));info.device=1;info.selector=0;info.bus=1;
 struct sce_mbus_info original=info;
 assert(sce_mbus_ioctl(&node,SCE_MBUS_INFO,(void *)&info,0,&td)==ENODEV);
 assert(!memcmp(&info,&original,40));
 current_file=&b;assert(!sce_mbus_open(&node,2,0,&td));
 cred.cr_prison=&jail_b;current_file=&other;assert(!sce_mbus_open(&node,2,0,&td));
 cred.cr_prison=&jail_a;
 /* Native producer must notify Sony knotes without injecting EPERM. */
 curthread=&native_td;assert(!sce_hid_pad_set(&jail_a,true,0));curthread=&td;
 assert(readiness(&kn) && kn.kn_data==48 && !(kn.kn_flags&EV_ERROR));
 current_file=&a;assert(sce_mbus_poll(&node,POLLIN,&td)==POLLIN);
 assert(sce_mbus_ioctl(&node,SCE_MBUS_INFO,(void *)&info,0,&td)==0);
 assert(info.vendor==0x054c && info.product==0x05c4 && info.device==1 && info.bus==1 && info.detail28==SCE_HID_PAD_PAIR);
 original=info;info.device=2;
 assert(sce_mbus_ioctl(&node,SCE_MBUS_INFO,(void *)&info,0,&td)==ENODEV);
 info=original;info.selector=1;
 assert(sce_mbus_ioctl(&node,SCE_MBUS_INFO,(void *)&info,0,&td)==ENOTTY);
 info=original;info.bus=0;
 assert(sce_mbus_ioctl(&node,SCE_MBUS_INFO,(void *)&info,0,&td)==ENOTTY);
 info.device=SCE_HID_PAD_KEY;struct sce_mbus_info logical=info;
 assert(sce_mbus_ioctl(&node,SCE_MBUS_INFO,(void *)&info,0,&td)==ENOTTY);
 assert(!memcmp(&info,&logical,40));
 assert(read_record(&a,NULL,48,0)==EFAULT && readiness(&kn));
 assert(!read_pair(&a,&event,48,0));
 assert(event.bus==1 && event.status==1 && event.device==1 && event.selector==0 && event.usage==1);
 for(unsigned i=0;i<sizeof(event.reserved);i++) assert(!event.reserved[i]);
 assert(!readiness(&kn));
 assert(!read_pair(&b,&event,96,0) && event.status==1);
 assert(read_record(&other,&event,48,O_NONBLOCK)==EXDEV);
 cred.cr_prison=&jail_b;assert(read_record(&other,&event,48,O_NONBLOCK)==EAGAIN);
 current_file=&a;assert(sce_mbus_poll(&node,POLLIN,&td)==POLLERR);
 assert(readiness(&kn) && (kn.kn_flags&EV_ERROR) && kn.kn_data==EXDEV);
 cred.cr_prison=&jail_a;assert(!readiness(&kn) && !(kn.kn_flags&EV_ERROR));
 current_file=&late;assert(!sce_mbus_open(&node,2,0,&td));
 assert(!read_pair(&late,&event,48,0) && event.status==1);
 assert(!sce_hid_pad_set(&jail_a,true,SCE_HID_PAD_PS));
 assert(!sce_hid_pad_set(&jail_a,true,0));assert(!readiness(&kn));
 assert(!sce_hid_pad_set(&jail_a,false,0));
 assert(!read_pair(&a,&event,48,0) && event.status==0);
 assert(!read_pair(&b,&event,48,0) && event.status==0);
 assert(!read_pair(&late,&event,48,0) && event.status==0);
 current_file=&a;info=original;
 assert(sce_mbus_ioctl(&node,SCE_MBUS_INFO,(void *)&info,0,&td)==ENODEV);
 assert(!memcmp(&info,&original,40));
 /* Capacity boundary, loss signalled once, latest state retained. */
 for(unsigned i=0;i<32;i++) assert(!sce_hid_pad_set(&jail_a,i%2==0,0));
 for(unsigned i=0;i<32;i++) {
  assert(!read_pair(&a,&event,48,0));assert(event.status==(i%2==0));
 }
 assert(!readiness(&kn));
 for(unsigned i=0;i<33;i++) assert(!sce_hid_pad_set(&jail_a,i%2==0,0));
 assert(read_record(&a,&event,48,0)==EOVERFLOW);
 assert(!read_pair(&a,&event,48,0) && event.status==1);
 assert(!sce_hid_pad_set(&jail_a,false,0));
 during_copy=overflow_during_copy;
 assert(!read_record(&a,&event,48,0) && event.status==0);
 assert(read_record(&a,&event,48,0)==EOVERFLOW);
 assert(!read_pair(&a,&event,48,0) && event.status==0);
 assert(!read_pair(&a,&event,48,0) && event.status==1);
 assert(!read_pair(&a,&event,48,0) && event.status==0);
 assert(!readiness(&kn));
 const u_long refused[]={SCE_MBUS_SUSPEND,SCE_MBUS_PROPERTY,SCE_MBUS_USB_POWER,0x80288c01};
 current_file=&a;
 for(unsigned i=0;i<nitems(refused);i++) assert(sce_mbus_ioctl(&node,refused[i],(void *)&info,0,&td)==ENOTTY);
 for(unsigned i=0;i<1000;i++) {
  ticks+=hz;assert(sce_mbus_ioctl(&node,0x20008c00+i,NULL,0,&td)==ENOTTY);
 }
 assert(sce_mbus_nlogged==16 && sce_mbus_saturated);
 assert(!sce_mbus_ioctl(&node,FIONBIO,(void *)&info,0,&td));
 struct uio uio={&native_td,48,(void *)&event};
 assert(sce_mbus_read(&node,&uio,0)==EPERM && sce_mbus_write(&node,&uio,0)==EPERM);
 curthread=&native_td;assert(readiness(&kn) && kn.kn_data==EPERM);curthread=&td;
 uio.uio_td=&td;assert(sce_mbus_write(&node,&uio,0)==ENOTTY);
 assert(sce_mbus_mmap(&node,NULL,0,NULL,0)==EINVAL);
 kn.kn_fop->f_detach(&kn);
 /* Close synchronizes with a real concurrent producer callback. */
 pthread_t producer;assert(!pthread_create(&producer,NULL,topology_producer,&jail_a));
 drop_cdevpriv(&a);drop_cdevpriv(&b);drop_cdevpriv(&late);
 assert(!pthread_join(producer,NULL));
 drop_cdevpriv(&other);
 assert(!sce_mbus_busy() && !sce_hid_busy() && !jail_a.refs && !jail_b.refs);
 uint64_t handles[SCE_HID_PAD_CLIENTS];
 for(unsigned i=0;i<SCE_HID_PAD_CLIENTS;i++) assert(!sce_hid_pad_client_open(&jail_a,&handles[i]));
 current_file=&a;assert(sce_mbus_open(&node,2,0,&td)==EMFILE && !sce_mbus_busy());
 for(unsigned i=0;i<SCE_HID_PAD_CLIENTS;i++) assert(!sce_hid_pad_client_close(&jail_a,handles[i]));
 sce_mbus_unload();sce_hid_unload();assert(!mutexes && !osd_dtor);
 puts("mbus production handlers PASS");return 0;
}
