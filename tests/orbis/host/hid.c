static int focus_call(struct sce_hid_focus *f,unsigned selector,unsigned app) {
 struct sce_hid_focus_request r;
 memset(&r,0xa5,sizeof(r));r.selector=selector;r.application=app;r.address=(uintptr_t)f;
 return sce_hid_ioctl(&node,SCE_HID_FOCUS,(void *)&r,0,&td);
}
static void close_handle(struct handle *h) { h->dtor(h->data);memset(h,0,sizeof(*h)); }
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
 /* Second open shares jail state; close does not clear it. */
 current_file=&b;assert(!sce_hid_open(&node,0,0,&td));
 assert(sce_hid_domain(&td)==da);close_handle(&a);assert(sce_hid_busy());
 /* Current credential gate after native exec, or a passed cross-jail fd. */
 assert(sce_hid_ioctl(&node,SCE_HID_FOCUS,NULL,0,&native_td)==EPERM);
 cred.cr_prison=&jail_b;
 assert(focus_call(&f,3,1)==EXDEV && sce_hid_poll(&node,1,&td)==POLLERR);
 current_file=&a;assert(!sce_hid_open(&node,0,0,&td));
 struct sce_hid_domain *db=sce_hid_domain(&td);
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
 assert(sce_hid_domain(&td)==da && !memcmp(&saved,&da->focus[1][3],sizeof(saved)));
 close_handle(&a);
 /* A new jail lifetime cannot recover the previous lists. */
 osd_dtor(jail_b.osd);jail_b.osd=NULL;cred.cr_prison=&jail_b;
 db=sce_hid_domain(&td);assert(!memcmp(db->focus,empty.focus,sizeof(db->focus)));
 sce_hid_unload();assert(!mutexes && !osd_dtor && destroyed==1);
 puts("hid focus jails faults waits lifetime diagnostics PASS");return 0;
}
