static int focus_call(struct sce_hid_focus *f,unsigned selector,unsigned app) {
 struct sce_hid_focus_request r;
 memset(&r,0xa5,sizeof(r));r.selector=selector;r.application=app;r.address=(uintptr_t)f;
 return sce_hid_ioctl(&node,SCE_HID_FOCUS,(void *)&r,0,&td);
}
static void close_handle(struct handle *h) { drop_cdevpriv(h); }
static struct handle *registration_peer;
static void update_during_registration(void) {
 /* A sibling updates while the new open awaits devfs registration.
  * The new open must inherit that update when it publishes its owner. */
 struct handle *pending=current_file;
 struct sce_hid_privilege_request r={3,0};
 assert(pending && !pending->data && registration_peer->data);
 before_priv_registration=NULL;current_file=registration_peer;
 assert(!sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&r,0,&td));
 assert(!((struct sce_hid_file *)registration_peer->data)->privilege[3]);
 current_file=pending;
}
static void open_during_publication(void) {
 /* Registered files with NULL owners must not supply privileges to another
  * open. A ready sibling still supplies the current image's privileges. */
 struct handle *pending=current_file, third={0};
 struct sce_hid_privilege_request r={3,1};
 assert(pending->data && !((struct sce_hid_file *)pending->data)->owner);
 after_priv_registration=NULL;current_file=registration_peer;
 assert(!sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&r,0,&td));
 current_file=&third;assert(!sce_hid_open(&node,0,0,&td));
 assert(((struct sce_hid_file *)third.data)->privilege[3]==1);
 r.level=0;assert(!sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&r,0,&td));
 close_handle(&third);current_file=pending;
}
static void detach_during_close(void) {
 /* Devfs already unlinked the closing file. Image teardown visits the
  * remaining entries; the pending destructor must still release its client. */
 before_priv_destruction=NULL;sce_hid_detach(&image);
}
#include "hid_state_cases.h"
static int producer_done;
static void *produce(void *arg) {
 struct prison *pr=arg;
 for(unsigned i=0;i<2000;i++)
  assert(!sce_hid_pad_set(pr,true,i%2 ? 0 : SCE_HID_PAD_PS));
 __atomic_store_n(&producer_done,1,__ATOMIC_RELEASE);return NULL;
}
static void *consume(void *arg) {
 struct prison *pr=arg;uint64_t handle,previous=0;
 struct sce_hid_pad_sample sample;
 assert(!sce_hid_pad_client_open(pr,&handle));
 for(;;) {
  int error=sce_hid_pad_read(pr,handle,true,&sample);
  if(!error) {
   assert(sample.sequence>previous && sample.attached);
   assert(sample.buttons==0 || sample.buttons==SCE_HID_PAD_PS);
   previous=sample.sequence;
  } else if(error==EAGAIN) {
   if(__atomic_load_n(&producer_done,__ATOMIC_ACQUIRE)) break;
  } else assert(error==EOVERFLOW);
 }
 assert(!sce_hid_pad_client_close(pr,handle));return NULL;
}
int main(void) {
 struct handle a={0},b={0};
 current_file=&a;curthread=&td;
 fail_make=1;assert(sce_hid_load()==EEXIST && !mutexes && !osd_dtor);
 sce_hid_unload();fail_make=0;assert(sce_hid_load()==0 && mutexes==1);
 assert(sce_hid_open(&node,0,0,&native_td)==EPERM);
 assert(sce_hid_open(&node,0,0,&prospero_td)==EPERM);
 fail_priv=1;assert(sce_hid_open(&node,0,0,&td)==ENOMEM && !sce_hid_busy() && !jail_a.refs);
 fail_priv=0;assert(!sce_hid_open(&node,0,0,&td) && sce_hid_busy());
 struct sce_hid_focus f={1,{1079,99,99,99}}, expected={1,{1079,0,0,0}};
 assert(!focus_call(&f,3,1));struct sce_hid_domain *da=jail_a.osd;
 assert(!memcmp(&da->focus[1][3],&expected,sizeof(expected)));
 for (unsigned app=0;app<2;app++) for (unsigned sel=0;sel<4;sel++) {
  if(sel==2) continue;
  f.count=4;for (unsigned i=0;i<4;i++) f.pids[i]=100+app*10+sel+i;
  assert(!focus_call(&f,sel,app));assert(!memcmp(&da->focus[app][sel],&f,sizeof(f)));
 }
 struct sce_hid_focus saved=da->focus[1][3];
 f.count=5;assert(focus_call(&f,3,1)==EINVAL);
 f.count=-1;assert(focus_call(&f,3,1)==EINVAL);
 f.count=1;f.pids[0]=0;assert(focus_call(&f,3,1)==EINVAL);
 assert(focus_call(&f,2,1)==EINVAL && focus_call(&f,3,2)==EINVAL);
 assert(focus_call((void *)1,3,1)==EFAULT);
 assert(!memcmp(&saved,&da->focus[1][3],sizeof(saved)));
 /* Privilege is state with validation and system authorization, never a
  * credential grant. Idle is absence until the kernel attaches a pad. */
 struct sce_hid_privilege_request privilege={3,1};
 struct sce_hid_idle_request idle={0,3,0xa5a5a5a5};
 uint64_t idle_output[3]={0xa5,0xa5,0xa5};idle.address=(uintptr_t)&idle_output[1];
 struct sce_hid_file *fa=a.data;
 assert(sce_hid_ioctl(&node,SCE_HID_IDLE,(void *)&idle,0,&td)==ENODEV);
 assert(idle_output[1]==0xa5);
 image.title=true;
 struct sce_hid_device_request battery={0,1,1};
 assert(sce_hid_ioctl(&node,SCE_HID_BATTERY,(void *)&battery,0,&td)==EPERM);
 assert(focus_call(&saved,3,1)==EPERM);
 assert(sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&privilege,0,&td)==EPERM);
 image.title=false;
 assert(!sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&privilege,0,&td));
 assert(fa->privilege[3]==1);
 privilege.level=256;
 assert(sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&privilege,0,&td)==EINVAL);
 privilege.level=1;privilege.selector=2;
 assert(sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&privilege,0,&td)==EINVAL);
 assert(fa->privilege[3]==1);
 privilege.level=0;privilege.selector=3;
 assert(!sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&privilege,0,&td));
 assert(fa->privilege[3]==0);
 privilege.level=1;
 assert(!sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&privilege,0,&td));
 assert(!sce_hid_pad_set(&jail_a,true,0));test_time_us+=123456;
 assert(!sce_hid_ioctl(&node,SCE_HID_IDLE,(void *)&idle,0,&td));
 assert(idle_output[0]==0xa5 && idle_output[1]==123456 && idle_output[2]==0xa5);
 assert(!sce_hid_pad_set(&jail_a,true,SCE_HID_PAD_PS));
 assert(!sce_hid_ioctl(&node,SCE_HID_IDLE,(void *)&idle,0,&td) && idle_output[1]==0);
 test_time_us+=12;assert(!sce_hid_pad_set(&jail_a,true,0));
 test_time_us+=42;assert(!sce_hid_pad_set(&jail_a,true,0)); /* no reset */
 assert(!sce_hid_ioctl(&node,SCE_HID_IDLE,(void *)&idle,0,&td) && idle_output[1]==42);
 idle.address=1;
 assert(sce_hid_ioctl(&node,SCE_HID_IDLE,(void *)&idle,0,&td)==EFAULT);
 idle.selector=1;
 assert(sce_hid_ioctl(&node,SCE_HID_IDLE,(void *)&idle,0,&td)==EINVAL);
 assert(!sce_hid_pad_set(&jail_a,false,0));
 /* Second open shares jail state; close does not clear it. */
 registration_peer=&a;before_priv_registration=update_during_registration;
 after_priv_registration=open_during_publication;
 current_file=&b;assert(!sce_hid_open(&node,0,0,&td));
 assert(!before_priv_registration && !after_priv_registration && !fa->privilege[3]);
 assert(!((struct sce_hid_file *)b.data)->privilege[3]);
 assert(!sce_hid_ioctl(&node,SCE_HID_PRIVILEGE,(void *)&privilege,0,&td));
 assert(fa->privilege[3]==1);
 assert(((struct sce_hid_file *)b.data)->privilege[3]==1);
 struct sce_proc child_image={0};
 struct proc child={&vector,2,"hid child",&child_image};
 struct thread child_td={&child,&cred};
 assert(sce_hid_ioctl(&node,FIONBIO,NULL,0,&child_td)==EBADF);
 sce_hid_detach(&child_image); /* child's exec cannot invalidate parent */
 assert(!sce_hid_ioctl(&node,FIONBIO,NULL,0,&td));
 assert(sce_hid_domain(cred.cr_prison)==da);close_handle(&a);assert(sce_hid_busy());
 /* Current credential gate after native exec, or a passed cross-jail fd. */
 assert(sce_hid_ioctl(&node,SCE_HID_FOCUS,NULL,0,&native_td)==EPERM);
 cred.cr_prison=&jail_b;
 assert(focus_call(&f,3,1)==EXDEV && sce_hid_poll(&node,1,&td)==POLLERR);
 current_file=&a;assert(!sce_hid_open(&node,0,0,&td));
 assert(!((struct sce_hid_file *)a.data)->privilege[3]); /* exact-jail isolation */
 struct sce_hid_domain *db=sce_hid_domain(cred.cr_prison);
 struct sce_hid_domain empty;memset(&empty,0,sizeof(empty));
 assert(db!=da && !memcmp(db->focus,empty.focus,sizeof(db->focus)));
 f.count=0;assert(!focus_call(&f,3,1));
 assert(!memcmp(&saved,&da->focus[1][3],sizeof(saved)));
 struct uio u={&td,16};assert(sce_hid_read(&node,&u,O_NONBLOCK)==EAGAIN && u.uio_resid==16);
 assert(sce_hid_read(&node,&u,0)==EINTR && sleeps==2 && u.uio_resid==16);
 u.uio_resid=0;assert(!sce_hid_read(&node,&u,0));assert(!sce_hid_poll(&node,~0,&td));
 assert(sce_hid_read(&node,&(struct uio){&native_td,16},4)==EPERM);
 unsigned char out[40];memset(out,0xa5,sizeof(out));
 unsigned long queries[]={SCE_HID_DEVICE_INFO,SCE_HID_BATTERY,SCE_HID_SPARK,SCE_HID_NAME};
 for(unsigned i=0;i<4;i++) assert(sce_hid_ioctl(&node,queries[i],(void *)out,0,&td)==ENODEV);
 for(unsigned i=0;i<sizeof(out);i++) assert(out[i]==0xa5);
 /* Same group/ordinal with different size/direction remains distinct. */
 unsigned long variants[]={0xc0184808UL,0x80104808UL,0x80084808UL};
 for(unsigned i=0;i<3;i++) {
  assert(sce_hid_ioctl(&node,variants[i],NULL,0,&td)==ENOTTY);
  assert(sce_hid_ioctl(&node,variants[i],NULL,0,&td)==ENOTTY);
 }
 assert(logs==3 && sce_hid_nlogged==3);
 while(sce_unsupported(&td,"other","exhaust shared budget")) {}
 int before=logs;
 assert(sce_hid_ioctl(&node,0x200048ffUL,NULL,0,&td)==ENOTTY && logs==before);
 ticks+=1000;
 assert(sce_hid_ioctl(&node,0x200048ffUL,NULL,0,&td)==ENOTTY && logs==before+1);
 for(unsigned i=0;i<4096;i++) {
  ticks+=1000;assert(sce_hid_ioctl(&node,0x20004800UL+i,NULL,0,&td)==ENOTTY);
 }
 assert(logs==before+14 && sce_hid_nlogged==16 && sce_hid_saturation_logged);
 assert(!sce_hid_ioctl(&node,FIONBIO,NULL,0,&td));
 assert(!sce_hid_ioctl(&node,FIOASYNC,NULL,0,&td));
 close_handle(&a);cred.cr_prison=&jail_a;current_file=&b;close_handle(&b);
 assert(!sce_hid_busy() && !jail_a.refs && !jail_b.refs);
 current_file=&a;assert(!sce_hid_open(&node,0,0,&td));
 assert(!((struct sce_hid_file *)a.data)->privilege[3]); /* last close cleared it */
 assert(sce_hid_domain(cred.cr_prison)==da && !memcmp(&saved,&da->focus[1][3],sizeof(saved)));
 before_priv_destruction=detach_during_close;
 close_handle(&a);
 assert(!before_priv_destruction && !sce_hid_busy() && !jail_a.refs);
 /* Exec/exit invalidates even an inherited open descriptor. It cannot
  * recover its client's cursor or privilege through a new image/PID. */
 current_file=&a;assert(!sce_hid_open(&node,0,0,&td));
 uint64_t stale=((struct sce_hid_file *)a.data)->handle;
 sce_hid_detach(&image);sce_hid_detach(&image);
 assert(!((struct sce_hid_file *)a.data)->handle);
 assert(!((struct sce_hid_file *)a.data)->privilege[3]);
 assert(sce_hid_ioctl(&node,FIONBIO,NULL,0,&td)==EBADF);
 struct sce_hid_pad_sample sample;
 assert(sce_hid_pad_read(&jail_a,stale,false,&sample)==EBADF);
 close_handle(&a);
 /* A new jail lifetime cannot recover the previous lists. */
 osd_dtor(jail_b.osd);jail_b.osd=NULL;cred.cr_prison=&jail_b;
 db=sce_hid_domain(cred.cr_prison);assert(!memcmp(db->focus,empty.focus,sizeof(db->focus)));
 /* Fresh exact-jail lifetimes for the shared host/guest API cases. */
 osd_dtor(jail_a.osd);jail_a.osd=NULL;
 osd_dtor(jail_b.osd);jail_b.osd=NULL;
 assert(!hid_state_cases(&jail_a,&jail_b));
 assert(!sce_hid_pad_set(&jail_a,true,0));
 pthread_t writer,readers[2];
 for(unsigned i=0;i<2;i++) assert(!pthread_create(&readers[i],NULL,consume,&jail_a));
 assert(!pthread_create(&writer,NULL,produce,&jail_a));
 assert(!pthread_join(writer,NULL));
 for(unsigned i=0;i<2;i++) assert(!pthread_join(readers[i],NULL));
 assert(!sce_hid_pad_set(&jail_a,false,0));
 uint64_t handle;
 assert(!sce_hid_pad_client_open(&jail_a,&handle));
 da=sce_hid_domain(&jail_a);
 da->current.sequence=UINT64_MAX;
 assert(sce_hid_pad_set(&jail_a,true,0)==EOVERFLOW && !da->current.attached);
 da->current.sequence=0;da->current.generation=UINT64_MAX;
 assert(sce_hid_pad_set(&jail_a,true,0)==EOVERFLOW && !da->current.attached);
 assert(!sce_hid_pad_client_close(&jail_a,handle));
 assert(!sce_hid_busy());
 sce_hid_unload();assert(!mutexes && !osd_dtor && destroyed==1);
 puts("hid focus jails faults waits lifetime diagnostics PASS");return 0;
}
