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
static void control_cases(void) {
 struct sce_hid_domain *domain=jail_a.osd;
 /* Independent numeric oracle from S+0x46ba0/+0x6b8c4..+0x6b8d9. */
 struct sce_hid_port_request port={SCE_HID_PAD_KEY,0x10020000};
 struct sce_hid_vibration_request vibration={SCE_HID_PAD_KEY,1};
 uint64_t sequence=domain->current.sequence;
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
 assert(domain->pad_ports[SCE_HID_PAD_PORTS]);
 for(unsigned i=0;i<SCE_HID_PAD_PORTS;i++) {
  port.port=SCE_HID_PAD_PORT_BASE+i;
  struct sce_hid_port_request saved=port;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
  assert(domain->pad_ports[SCE_HID_PAD_PORTS+i] && !memcmp(&port,&saved,8));
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
 }
 for(unsigned i=0;i<SCE_HID_PAD_PORTS;i++) {
  struct sce_hid_port_request standard={SCE_HID_PAD_KEY,0x10000000+i};
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&standard,0,&td));
  assert(domain->pad_ports[i] && domain->pad_ports[SCE_HID_PAD_PORTS+i]);
 }
 struct sce_hid_port_request out_of_range={SCE_HID_PAD_KEY,0x10000018};
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&out_of_range,0,&td)==EINVAL);
 assert(!sce_hid_ioctl(&node,SCE_HID_DISABLE_VIBRATION,(void *)&vibration,0,&td));
 assert(domain->vibration_disabled && domain->current.sequence==sequence);
 image.title=true;
 const unsigned long commands[]={SCE_HID_CONNECT_PORT,SCE_HID_DISCONNECT_PORT,SCE_HID_DISABLE_VIBRATION};
 for(unsigned i=0;i<3;i++) assert(sce_hid_ioctl(&node,commands[i],(void *)&port,0,&td)==EPERM);
 image.title=false;
 port.port=3;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td)==EINVAL);
 port.port=0x10010000; /* Move remains a different, unadmitted family. */
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td)==EINVAL);
 port.port=SCE_HID_PAD_PORT_BASE+SCE_HID_PAD_PORTS;
 assert(sce_hid_ioctl(&node,SCE_HID_DISCONNECT_PORT,(void *)&port,0,&td)==EINVAL);
 port.port=SCE_HID_PAD_PORT_BASE;port.device_id=1;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td)==ENODEV);
 vibration.disabled=2;
 assert(sce_hid_ioctl(&node,SCE_HID_DISABLE_VIBRATION,(void *)&vibration,0,&td)==EINVAL);
 assert(domain->vibration_disabled && domain->pad_ports[SCE_HID_PAD_PORTS]);
 /* Shared across independent system fds; closing one does not unbind. */
 struct handle *original=current_file,peer={0},foreign={0};current_file=&peer;
 assert(!sce_hid_open(&node,0,0,&td));port.device_id=SCE_HID_PAD_KEY;
 assert(!sce_hid_ioctl(&node,SCE_HID_DISCONNECT_PORT,(void *)&port,0,&td));
 assert(!domain->pad_ports[SCE_HID_PAD_PORTS] && domain->pad_ports[SCE_HID_PAD_PORTS+1] && domain->pad_ports[0]);
 close_handle(&peer);current_file=original;
 cred.cr_prison=&jail_b;
 assert(sce_hid_ioctl(&node,SCE_HID_DISCONNECT_PORT,(void *)&port,0,&td)==EXDEV);
 current_file=&foreign;assert(!sce_hid_open(&node,0,0,&td));
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td)==ENODEV);
 assert(!sce_hid_ioctl(&node,SCE_HID_DISCONNECT_PORT,(void *)&port,0,&td));
 close_handle(&foreign);cred.cr_prison=&jail_a;current_file=original;
 assert(domain->pad_ports[SCE_HID_PAD_PORTS+1] && domain->vibration_disabled);
 unsigned char battery[8];memset(battery,0xa5,8);
 struct sce_hid_device_request query={SCE_HID_PAD_KEY,1,(uintptr_t)battery};
 assert(sce_hid_ioctl(&node,SCE_HID_BATTERY,(void *)&query,0,&td)==ENODEV);
 for(unsigned i=0;i<8;i++) assert(battery[i]==0xa5);
 assert(!sce_hid_pad_set(&jail_a,true,SCE_HID_PAD_PS));
 assert(domain->pad_ports[SCE_HID_PAD_PORTS+1] && domain->vibration_disabled);
 assert(!sce_hid_pad_set(&jail_a,false,0));
 for(unsigned i=0;i<SCE_HID_PAD_ROUTES;i++) assert(!domain->pad_ports[i]);
 assert(!domain->vibration_disabled);
 assert(!sce_hid_ioctl(&node,SCE_HID_DISCONNECT_PORT,(void *)&port,0,&td));
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td)==ENODEV);
 vibration.disabled=1;
 assert(sce_hid_ioctl(&node,SCE_HID_DISABLE_VIBRATION,(void *)&vibration,0,&td)==ENODEV);
 assert(!sce_hid_pad_set(&jail_a,true,0));
 for(unsigned i=0;i<SCE_HID_PAD_ROUTES;i++) assert(!domain->pad_ports[i]);
}
static void handle_cases(void) {
 struct handle *original=current_file,target={0},foreign={0};
 struct sce_proc target_image={.title=true};
 struct proc target_proc={&vector,42,"target",&target_image};
 struct thread target_td={.td_proc=&target_proc,.td_ucred=&cred};
 struct sce_hid_registration registration={UINT32_MAX,3,0};
 struct sce_hid_port_request port={SCE_HID_PAD_KEY,0x10020000};
 struct sce_hid_domain *domain=sce_hid_domain(&jail_a);
 current_file=&target;assert(!sce_hid_open(&node,0,0,&target_td));
 assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&registration,0,&target_td));
 uint32_t handle=(uint32_t)target_td.td_retval[0];
 struct sce_hid_file *file=target.data;
 struct sce_hid_handle_request request={42,handle,0x10020000},saved=request;
 current_file=original;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==ENODEV);
 assert(!file->registrations[0].port);
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td));
 assert(!memcmp(&request,&saved,12) && file->registrations[0].port==0x10020000);
 assert(file->registrations[0].generation==domain->current.generation);
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td));
 request.pid=1;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==EBADF);
 request.pid=42;request.handle++;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==EBADF);
 request=saved;request.pid=0;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==EINVAL);
 request=saved;request.value=0x10010000;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==EINVAL);
 request.value=0x10020018;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==EINVAL);
 request.value=2;
 assert(sce_hid_ioctl(&node,SCE_HID_SET_HANDLE_STATE,(void *)&request,0,&td)==EINVAL);
 assert(sce_hid_ioctl(&node,SCE_HID_DISCONNECT_HANDLE,(void *)&request,0,&td)==EINVAL);
 for(unsigned state=0;state<2;state++) {
  request.value=state;
  assert(!sce_hid_ioctl(&node,SCE_HID_SET_HANDLE_STATE,(void *)&request,0,&td));
  assert(file->registrations[0].state==state && file->registrations[0].port==saved.value);
 }
 image.title=true;
 const unsigned long commands[]={SCE_HID_CONNECT_HANDLE,SCE_HID_DISCONNECT_HANDLE,SCE_HID_SET_HANDLE_STATE};
 for(unsigned i=0;i<3;i++) assert(sce_hid_ioctl(&node,commands[i],(void *)&request,0,&td)==EPERM);
 image.title=false;
 /* Even a live registration with the same numeric PID in another exact jail
  * cannot be controlled. The target image is a title, the caller is system. */
 cred.cr_prison=&jail_b;current_file=&foreign;
 assert(!sce_hid_open(&node,0,0,&td));request=saved;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==EBADF);
 close_handle(&foreign);cred.cr_prison=&jail_a;current_file=original;
 uint64_t generation=file->registrations[0].generation;
 assert(!sce_hid_pad_set(&jail_a,false,0));request.value=UINT32_MAX;
 assert(!sce_hid_ioctl(&node,SCE_HID_DISCONNECT_HANDLE,(void *)&request,0,&td));
 assert(!file->registrations[0].port && !file->registrations[0].generation);
 assert(!sce_hid_ioctl(&node,SCE_HID_DISCONNECT_HANDLE,(void *)&request,0,&td));
 request.value=0;assert(!sce_hid_ioctl(&node,SCE_HID_SET_HANDLE_STATE,(void *)&request,0,&td));
 request=saved;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==ENODEV);
 assert(!sce_hid_pad_set(&jail_a,true,0));
 assert(domain->current.generation>generation && !file->registrations[0].port);
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td));
 assert(file->registrations[0].generation>generation);
 /* Unregister, close and image detach revoke both metadata and binding. */
 current_file=&target;struct sce_hid_unregistration unregistration={3,handle};
 assert(!sce_hid_ioctl(&node,SCE_HID_UNREGISTER,(void *)&unregistration,0,&target_td));
 current_file=original;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==EBADF);
 current_file=&target;
 assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&registration,0,&target_td));
 request.handle=(uint32_t)target_td.td_retval[0];current_file=original;
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td));
 sce_hid_detach(&target_image);
 assert(!file->registrations[0].handle && !file->registrations[0].port);
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==EBADF);
 current_file=&target;close_handle(&target);current_file=original;
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&request,0,&td)==EBADF);
}
struct restart_topology {
 unsigned notifications;
 struct sce_hid_pad_sample sample;
};
static void restart_notify(void *arg,const struct sce_hid_pad_sample *sample) {
 struct restart_topology *topology=arg;
 topology->notifications++;topology->sample=*sample;
}
static void restart_cases(void) {
 struct handle *system_file=current_file;
 struct sce_hid_registration add={UINT32_MAX,3,0};
 struct sce_hid_port_request port={SCE_HID_PAD_KEY,0x10020000};
 assert(!sce_hid_pad_set(&jail_a,true,0));
 struct sce_hid_domain *domain=sce_hid_domain(&jail_a);
 uint64_t generation=domain->current.generation,observer;
 struct restart_topology topology={0};
 assert(!sce_hid_pad_client_open(&jail_a,&observer));
 assert(!sce_hid_pad_subscribe(&jail_a,observer,restart_notify,&topology));
 assert(topology.notifications==1 && topology.sample.attached);
 /* Final close, image detach before final close, and explicit unregister.
  * Reuse the numeric PID with a different image to check stale authority. */
 for(unsigned teardown=0;teardown<3;teardown++) {
  struct sce_proc old_image={0},new_image={0};
  struct proc old_proc={&vector,42,"old ShellUI",&old_image};
  struct proc new_proc={&vector,42,"new ShellUI",&new_image};
  struct thread old_td={.td_proc=&old_proc,.td_ucred=&cred};
  struct thread new_td={.td_proc=&new_proc,.td_ucred=&cred};
  struct handle old={0},replacement={0};
  current_file=&old;assert(!sce_hid_open(&node,0,0,&old_td));
  assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&add,0,&old_td));
  uint32_t old_handle=(uint32_t)old_td.td_retval[0];
  struct sce_hid_handle_request bind={42,old_handle,port.port};
  current_file=system_file;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
  if(teardown==0) close_handle(&old);
  else if(teardown==1) {
   sce_hid_detach(&old_image);
   current_file=&old;
   assert(sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&add,0,&new_td)==EBADF);
  } else {
   struct sce_hid_unregistration remove={3,old_handle};
   current_file=&old;
   assert(!sce_hid_ioctl(&node,SCE_HID_UNREGISTER,(void *)&remove,0,&old_td));
  }
  current_file=system_file;
  bind.value=UINT32_MAX;
  assert(sce_hid_ioctl(&node,SCE_HID_DISCONNECT_HANDLE,(void *)&bind,0,&td)==EBADF);
  /* title9's SysCore cleanup is DISCONNECT_PORT, not physical detach. */
  assert(!sce_hid_ioctl(&node,SCE_HID_DISCONNECT_PORT,(void *)&port,0,&td));
  assert(domain->current.attached && domain->current.generation==generation);
  assert(!domain->pad_ports[SCE_HID_PAD_PORTS] && topology.notifications==1);
  current_file=&replacement;assert(!sce_hid_open(&node,0,0,&new_td));
  assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&add,0,&new_td));
  uint32_t new_handle=(uint32_t)new_td.td_retval[0];assert(new_handle>old_handle);
  bind=(struct sce_hid_handle_request){42,new_handle,port.port};
  current_file=system_file;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
  bind.handle=old_handle;
  assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td)==EBADF);
  /* A delayed old-fd destructor must leave the replacement bound. */
  if(teardown!=0) close_handle(&old);
  current_file=&replacement;
  struct sce_hid_raw_sample samples[3];uint32_t key=0,conversion=0;
  struct sce_hid_read_request read={.handle=new_handle,.samples=(uintptr_t)samples,
   .count=3,.device_key=(uintptr_t)&key,.conversion=(uintptr_t)&conversion};
  assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&new_td));
  assert(new_td.td_retval[0]==1 && key==SCE_HID_PAD_KEY && !samples[0].buttons);
  test_time_us++;assert(!sce_hid_pad_set(&jail_a,true,0x4000));
  test_time_us++;assert(!sce_hid_pad_set(&jail_a,true,0));
  assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&new_td));
  assert(new_td.td_retval[0]==2 && samples[0].buttons==0x4000 && !samples[1].buttons);
  assert(samples[1].timestamp>samples[0].timestamp && topology.notifications==1);
  close_handle(&replacement);
  assert(domain->current.attached && domain->current.generation==generation);
 }
 /* Only an authored physical detach notifies topology subscribers. */
 assert(!sce_hid_pad_set(&jail_a,false,0));
 assert(topology.notifications==2 && !topology.sample.attached);
 assert(!sce_hid_pad_client_close(&jail_a,observer));
 current_file=system_file;
 puts("hid process restart isolation PASS");
}
static void raw_cases(uint32_t base) {
 struct handle *original=current_file,other={0};
 struct sce_hid_registration add={UINT32_MAX,3,0};
 struct sce_hid_port_request port={SCE_HID_PAD_KEY,base};
 assert(!sce_hid_pad_set(&jail_a,true,0));
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
 uint32_t handles[2];
 for(unsigned i=0;i<2;i++) {
  assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&add,0,&td));
  handles[i]=(uint32_t)td.td_retval[0];
  struct sce_hid_handle_request bind={1,handles[i],base};
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
 }
 struct { uint64_t before;struct sce_hid_raw_sample sample[64];uint64_t after; } arena;
 memset(&arena,0xa5,sizeof(arena));
 uint32_t keys[3]={0xa5a5a5a5,0,0xa5a5a5a5},modes[3]={0xa5a5a5a5,0,0xa5a5a5a5};
 struct sce_hid_read_request read={handles[0],0xa5a5a5a5,(uintptr_t)arena.sample,
  64,0xa5a5a5a5,(uintptr_t)&keys[1],(uintptr_t)&modes[1],0,0xa5a5a5a5},saved=read;
 image.title=true; /* A title can read its own system-bound registration. */
 assert(!sce_hid_ioctl(&node,0x8030482e,(void *)&read,0,&td));
 assert(td.td_retval[0]==1 && keys[1]==SCE_HID_PAD_KEY && modes[1]==1);
 assert(!memcmp(&read,&saved,48) && arena.sample[0].timestamp>0 && !arena.sample[0].buttons);
 for(unsigned i=0;i<4;i++) assert(arena.sample[0].sticks[i]==128);
 const unsigned char *bytes=(const void *)&arena.sample[0];
 for(unsigned i=20;i<168;i++) assert(!bytes[i]);
 assert(!arena.sample[0].opaque8 && arena.before==0xa5a5a5a5a5a5a5a5ULL && arena.after==arena.before);
 assert(keys[0]==0xa5a5a5a5 && keys[2]==keys[0] && modes[0]==keys[0] && modes[2]==keys[0]);
 for(unsigned i=168;i<sizeof(arena.sample);i++) assert(((unsigned char *)arena.sample)[i]==0xa5);
 assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td) && td.td_retval[0]==0 && keys[1]==2);
 /* A second registration has an independent initial snapshot and cursor. */
 read.handle=handles[1];
 assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td) && td.td_retval[0]==1);
 read.handle=handles[0];
 const uint32_t masks[]={0x80000000,0x80004000,0x4000,0,0x2000,0x10,0x20,0x40,0x80,0};
 /* Independent consumer oracle: libScePsm tests public bit16 for PS;
  * bit31 is Intercepted, not a PS press. P+0x11b3 preserves the raw word. */
 const uint32_t reported[]={0x10000,0x14000,0x4000,0,0x2000,0x10,0x20,0x40,0x80,0};
 uint64_t internal_reader;struct sce_hid_pad_sample internal;
 assert(!sce_hid_pad_client_open(&jail_a,&internal_reader));
 assert(!sce_hid_pad_read(&jail_a,internal_reader,true,&internal));
 for(unsigned i=0;i<10;i++) {test_time_us++;assert(!sce_hid_pad_set(&jail_a,true,masks[i]));}
 for(unsigned fault=0;fault<3;fault++) {
  struct sce_hid_read_request bad=read;
  if(!fault) bad.samples=1;else if(fault==1) bad.device_key=1;else bad.conversion=1;
  assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&bad,0,&td)==EFAULT);
 }
 read.flags=2;read.count=4;
 assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td) && td.td_retval[0]==4);
 for(unsigned i=0;i<4;i++) {assert(arena.sample[i].buttons==reported[i]);if(i) assert(arena.sample[i].timestamp>arena.sample[i-1].timestamp);}
 /* A connected GamePad with these first two frames has SystemButtons.Ps;
  * cross/release have none. This was false with the sp5 high-bit payload. */
 assert((arena.sample[0].buttons & 0x10000) && (arena.sample[1].buttons & 0x10000));
 assert(!(arena.sample[0].buttons & 0x80000000) && !(arena.sample[1].buttons & 0x80000000));
 assert(!(arena.sample[2].buttons & 0x10000) && !(arena.sample[3].buttons & 0x10000));
 assert(!sce_hid_pad_read(&jail_a,internal_reader,true,&internal) && internal.buttons==0x80000000);
 assert(!sce_hid_pad_read(&jail_a,internal_reader,true,&internal) && internal.buttons==0x80004000);
 assert(!sce_hid_pad_client_close(&jail_a,internal_reader));
 read.flags=4;read.count=64;
 assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td) && td.td_retval[0]==6);
 for(unsigned i=0;i<6;i++) assert(arena.sample[i].buttons==reported[i+4]);
 read.count=0;assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td)==EINVAL);
 read.count=65;assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td)==EINVAL);
 read.count=1;read.flags=3;assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td)==EINVAL);
 read.flags=0;
 current_file=&other;assert(!sce_hid_open(&node,0,0,&td));
 assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td)==EBADF);
 close_handle(&other);current_file=original;
 cred.cr_prison=&jail_b;
 assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td)==EXDEV);
 cred.cr_prison=&jail_a;
 for(unsigned i=0;i<70;i++) {test_time_us++;assert(!sce_hid_pad_set(&jail_a,true,i%2 ? 0 : 0x80000000));}
 assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td)==EOVERFLOW);
 assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td) && td.td_retval[0]==1 && !arena.sample[0].buttons);
 assert(!sce_hid_pad_set(&jail_a,false,0));
 assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td) && td.td_retval[0]==0 && !keys[1]);
 assert(!sce_hid_pad_set(&jail_a,true,0x4000));
 assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td) && td.td_retval[0]==0 && !keys[1]);
 image.title=false;
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
 struct sce_hid_handle_request bind={1,handles[0],base};
 assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
 assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td) && td.td_retval[0]==1 && arena.sample[0].buttons==0x4000 && keys[1]==2);
 for(unsigned i=0;i<2;i++) {struct sce_hid_unregistration close={3,handles[i]};assert(!sce_hid_ioctl(&node,SCE_HID_UNREGISTER,(void *)&close,0,&td));}
 assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&td)==EBADF);
 assert(!sce_hid_pad_set(&jail_a,true,0));
}
enum raw_control { RAW_RECONNECT, RAW_DISCONNECT, RAW_MOVE, RAW_REATTACH,
 RAW_UNREGISTER, RAW_DETACH, RAW_IDEMPOTENT };
static struct raw_interleave {
 enum raw_control control;
 void *pause_at;
 struct handle *system_file;
 struct thread *reader_td;
 struct sce_proc *owner;
 struct sce_hid_file *file;
 struct sce_hid_read_request *read;
 uint64_t cursor,revision;
} *raw_interleave;

static void control_during_copyout(void *dst,size_t size) {
 struct raw_interleave *test=raw_interleave;
 if(dst!=test->pause_at) return;
 assert(size==sizeof(uint32_t) || size%sizeof(struct sce_hid_raw_sample)==0);
 during_copyout=NULL;
 struct handle *reader=current_file;
 struct sce_hid_registration_state *registration=&test->file->registrations[0];
 assert(registration->reading);
 assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)test->read,0,test->reader_td)==EBUSY);
 /* Publish the reviewer's PS press/release while the old copy is paused.
  * Reconnect must retain only the latest neutral snapshot, never this PS. */
 assert(!sce_hid_pad_set(&jail_a,true,SCE_HID_PAD_PS));
 assert(!sce_hid_pad_set(&jail_a,true,0));
 struct sce_hid_handle_request bind={42,test->read->handle,0x10020000};
 current_file=test->system_file;
 switch(test->control) {
 case RAW_RECONNECT:
 case RAW_DISCONNECT:
  bind.value=UINT32_MAX;
  assert(!sce_hid_ioctl(&node,SCE_HID_DISCONNECT_HANDLE,(void *)&bind,0,&td));
  if(test->control==RAW_DISCONNECT) break;
  bind.value=0x10020000;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
  break;
 case RAW_MOVE:
  bind.value=0x10020001;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
  bind.value=0x10020000;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
  break;
 case RAW_REATTACH: {
  assert(!sce_hid_pad_set(&jail_a,false,0));
  assert(!sce_hid_pad_set(&jail_a,true,0));
  struct sce_hid_port_request port={SCE_HID_PAD_KEY,bind.value};
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
  break;
 }
 case RAW_UNREGISTER: {
  current_file=reader;
  struct sce_hid_unregistration close={3,bind.handle};
  assert(!sce_hid_ioctl(&node,SCE_HID_UNREGISTER,(void *)&close,0,test->reader_td));
  struct sce_hid_registration add={UINT32_MAX,3,0};
  assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&add,0,test->reader_td));
  bind.handle=(uint32_t)test->reader_td->td_retval[0];
  assert(bind.handle!=test->read->handle);
  current_file=test->system_file;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
  break;
 }
 case RAW_DETACH:
  sce_hid_detach(test->owner);
  break;
 case RAW_IDEMPOTENT:
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
  bind.value=1;
  assert(!sce_hid_ioctl(&node,SCE_HID_SET_HANDLE_STATE,(void *)&bind,0,&td));
  break;
 }
 current_file=reader;
 if(registration->handle==test->read->handle) {
  /* Controls must not release the outstanding read reservation. */
  assert(registration->reading);
  assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)test->read,0,test->reader_td)==EBUSY);
 }
 test->cursor=registration->cursor;
 test->revision=registration->binding_revision;
}

static void raw_copyout_control_cases(void) {
 struct handle *system_file=current_file;
 /* Empty scalar copy, populated report copy, final scalar copy, and a
  * scalar fault after the controls: all run the real 0x8030482e handler. */
 for(unsigned control=RAW_RECONNECT;control<=RAW_IDEMPOTENT;control++)
 for(unsigned phase=0;phase<4;phase++) {
  struct handle reader={0};
  struct sce_proc owner={.title=true};
  struct proc process={&vector,42,"raw reader",&owner};
  struct thread reader_td={.td_proc=&process,.td_ucred=&cred};
  struct sce_hid_registration add={UINT32_MAX,3,0};
  struct sce_hid_port_request port={SCE_HID_PAD_KEY,0x10020000};
  assert(!sce_hid_pad_set(&jail_a,true,0));
  current_file=system_file;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
  port.port++;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_PORT,(void *)&port,0,&td));
  current_file=&reader;assert(!sce_hid_open(&node,0,0,&reader_td));
  assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&add,0,&reader_td));
  uint32_t handle=(uint32_t)reader_td.td_retval[0];
  struct sce_hid_handle_request bind={42,handle,0x10020000};
  current_file=system_file;
  assert(!sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td));
  current_file=&reader;
  struct sce_hid_raw_sample samples[64];
  uint32_t key=0,conversion=0;
  struct sce_hid_read_request read={.handle=handle,.samples=(uintptr_t)samples,
   .count=64,.device_key=(uintptr_t)&key,.conversion=(uintptr_t)&conversion};
  assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&reader_td));
  assert(reader_td.td_retval[0]==1 && !samples[0].buttons);
  struct sce_hid_file *file=reader.data;
  uint64_t cursor=file->registrations[0].cursor;
  uint64_t revision=file->registrations[0].binding_revision;
  if(phase) {
   assert(!sce_hid_pad_set(&jail_a,true,0x4000));
   assert(!sce_hid_pad_set(&jail_a,true,0));
  }
  struct raw_interleave test={.control=control,.system_file=system_file,
   .reader_td=&reader_td,.owner=&owner,.file=file,.read=&read};
  test.pause_at=phase==1 ? (void *)samples : phase==2 ? (void *)&conversion : (void *)&key;
  if(phase==3) read.conversion=1;
  raw_interleave=&test;during_copyout=control_during_copyout;
  int error=sce_hid_ioctl(&node,0x8030482e,(void *)&read,0,&reader_td);
  assert(!during_copyout); /* The intended copyout was reached. */
  assert(error==(phase==3 ? EFAULT : 0));
  if(!error) {
   assert(reader_td.td_retval[0]==(phase ? 2 : 0));
   if(phase) assert(samples[0].buttons==0x4000 && !samples[1].buttons);
  }
  assert(!file->registrations[0].reading);
  if(control==RAW_IDEMPOTENT) {
   assert(test.revision==revision);
   assert(file->registrations[0].cursor==cursor+((phase && !error) ? 2 : 0));
  } else {
   assert(test.revision>revision);
   assert(file->registrations[0].cursor==test.cursor);
  }
  if(control==RAW_DETACH) {
   assert(!file->registrations[0].handle);
   assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&reader_td)==EBADF);
  } else if(control!=RAW_IDEMPOTENT) {
   read.handle=file->registrations[0].handle;
   read.conversion=(uintptr_t)&conversion;
   assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&reader_td));
   assert(reader_td.td_retval[0]==(control==RAW_DISCONNECT ? 0 : 1));
   if(control!=RAW_DISCONNECT) {
    assert(key==SCE_HID_PAD_KEY && !samples[0].buttons);
    assert(!sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&read,0,&reader_td));
    assert(!reader_td.td_retval[0]); /* No PS 0x10000 replay. */
   }
  }
  close_handle(&reader);current_file=system_file;
 }
 raw_interleave=NULL;
}

static void metadata_cases(void) {
 unsigned char arena[512];
 struct sce_hid_device_request q={SCE_HID_PAD_KEY,0xa5a5a5a5,(uintptr_t)arena};
 struct sce_hid_pad_info expected;
 for(unsigned fill=0;fill<2;fill++) {
  memset(arena,fill ? 0x5a : 0xa5,sizeof(arena));
  assert(!sce_hid_ioctl(&node,SCE_HID_DEVICE_INFO,(void *)&q,0,&td));
  memcpy(&expected,arena,sizeof(expected));
  assert(expected.device_id==SCE_HID_PAD_KEY && expected.type==1 && expected.flags==0x1b7);
  assert(expected.vendor==0x054c && expected.product==0x05c4 && expected.identity!=0);
  assert(((expected.pair22<<8)|expected.pair23)==SCE_HID_PAD_PAIR);
  for(unsigned i=64;i<512;i++) assert(arena[i]==(fill ? 0x5a : 0xa5));
  memset(arena,fill ? 0x5a : 0xa5,sizeof(arena));
  assert(!sce_hid_ioctl(&node,SCE_HID_CALIBRATION,(void *)&q,0,&td));
  struct sce_hid_pad_calibration cal;memcpy(&cal,arena,sizeof(cal));
  assert(cal.speed_plus>0 && cal.speed_minus>0);
  for(unsigned i=0;i<3;i++) {
   assert(cal.gyro_plus[i]>cal.gyro_bias[i] && cal.gyro_minus[i]<cal.gyro_bias[i]);
   assert(cal.accel_plus[i]>0 && cal.accel_minus[i]<0);
  }
  for(unsigned i=42;i<512;i++) assert(arena[i]==(fill ? 0x5a : 0xa5));
 }
 q.device_id=0;memset(arena,0xa5,sizeof(arena));
 assert(sce_hid_ioctl(&node,SCE_HID_CALIBRATION_RATIOS,(void *)&q,0,&td)==ENODEV);
 assert(sce_hid_ioctl(&node,SCE_HID_DEVICE_INFO,(void *)&q,0,&td)==ENODEV);
 assert(sce_hid_ioctl(&node,SCE_HID_CALIBRATION,(void *)&q,0,&td)==ENODEV);
 assert(sce_hid_ioctl(&node,SCE_HID_CALIBRATION_RATIOS,(void *)&q,0,&td)==ENODEV);
 for(unsigned i=0;i<512;i++) assert(arena[i]==0xa5);
 q.device_id=SCE_HID_PAD_KEY;q.address=1;
 assert(sce_hid_ioctl(&node,SCE_HID_DEVICE_INFO,(void *)&q,0,&td)==EFAULT);
 assert(sce_hid_ioctl(&node,SCE_HID_CALIBRATION,(void *)&q,0,&td)==EFAULT);
 q.address=(uintptr_t)arena;
 assert(!sce_hid_ioctl(&node,SCE_HID_CALIBRATION_RATIOS,(void *)&q,0,&td));
 struct sce_hid_calibration_ratios ratios;memcpy(&ratios,arena,10);
 assert(!ratios.opaque0 && ratios.gyro_numerator==540 && ratios.gyro_denominator==8192);
 assert(ratios.accel_numerator==1 && ratios.accel_denominator==8192);
 for(unsigned i=10;i<512;i++) assert(arena[i]==0xa5);
 q.address=1;
 assert(sce_hid_ioctl(&node,SCE_HID_CALIBRATION_RATIOS,(void *)&q,0,&td)==EFAULT);
 struct sce_hid_registration r={3,UINT32_MAX,0};
 assert(sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&r,0,&td)==EINVAL);
 r=(struct sce_hid_registration){UINT32_MAX,3,0};
 uint32_t handles[16];
 for(unsigned i=0;i<16;i++) {
  assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&r,0,&td));
  handles[i]=(uint32_t)td.td_retval[0];assert(handles[i]>SCE_HID_PAD_KEY);
  if(i) assert(handles[i]>handles[i-1]);
 }
 assert(sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&r,0,&td)==EMFILE);
 q.device_id=handles[0];q.address=(uintptr_t)arena;
 assert(!sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&q,0,&td));
 assert(!memcmp(arena,&expected,64));
 struct handle *original=current_file,other={0};current_file=&other;
 assert(!sce_hid_open(&node,0,0,&td));
 assert(sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&q,0,&td)==EBADF);
 close_handle(&other);current_file=original;
 q.address=1;
 assert(sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&q,0,&td)==EFAULT);
 for(unsigned i=0;i<16;i++) {
  struct sce_hid_unregistration u={3,handles[i]};
  assert(!sce_hid_ioctl(&node,SCE_HID_UNREGISTER,(void *)&u,0,&td));
  assert(sce_hid_ioctl(&node,SCE_HID_UNREGISTER,(void *)&u,0,&td)==EBADF);
 }
 assert(sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&q,0,&td)==EBADF);
 assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&r,0,&td));
 assert(td.td_retval[0]>handles[15]);
 uint32_t retained=(uint32_t)td.td_retval[0];
 assert(!sce_hid_pad_set(&jail_a,false,0));q.device_id=SCE_HID_PAD_KEY;
 q.address=(uintptr_t)arena;memset(arena,0xa5,sizeof(arena));
 assert(sce_hid_ioctl(&node,SCE_HID_DEVICE_INFO,(void *)&q,0,&td)==ENODEV);
 assert(sce_hid_ioctl(&node,SCE_HID_CALIBRATION,(void *)&q,0,&td)==ENODEV);
 assert(sce_hid_ioctl(&node,SCE_HID_CALIBRATION_RATIOS,(void *)&q,0,&td)==ENODEV);
 for(unsigned i=0;i<512;i++) assert(arena[i]==0xa5);
 q.device_id=retained;
 assert(sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&q,0,&td)==ENODEV);
 assert(!sce_hid_pad_set(&jail_a,true,0));
 assert(!sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&q,0,&td));
 assert(!memcmp(arena,&expected,64));q.device_id=SCE_HID_PAD_KEY;
 assert(!sce_hid_ioctl(&node,SCE_HID_DEVICE_INFO,(void *)&q,0,&td));
 assert(!memcmp(arena,&expected,64));
}
static void keyboard_cases(void) {
 struct sce_proc keyboard_image={0};
 struct proc keyboard_proc={&vector,43,"IME",&keyboard_image};
 struct thread td={.td_proc=&keyboard_proc,.td_ucred=&cred};
 struct handle keyboard={0},foreign={0};
 struct handle *original=current_file;
 current_file=&keyboard;
 assert(!sce_hid_open(&node,0,0,&td));
 struct sce_hid_registration r={UINT32_MAX,1,0};
 uint32_t handles[2];
 for(unsigned i=0;i<2;i++) {
  assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&r,0,&td));
  handles[i]=(uint32_t)td.td_retval[0];
  assert(handles[i] && (i==0 || handles[0]!=handles[1]));
 }
 uint32_t device_key[3]={0xa5a5a5a5,0xa5a5a5a5,0xa5a5a5a5};
 unsigned char samples[96];memset(samples,0xa5,sizeof(samples));
 struct sce_hid_keyboard_read_request read={.handle=handles[0],
  .samples=(uintptr_t)samples,.device_key=(uintptr_t)&device_key[1]};
 for(unsigned state=0;state<2;state++) for(unsigned count=1;count<=16;count++) {
  read.count=count|(state ? 0x80000000U : 0);
  td.td_retval[0]=99;
  assert(!sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td));
  assert(td.td_retval[0]==0 && device_key[1]==0);
  assert(device_key[0]==0xa5a5a5a5 && device_key[2]==0xa5a5a5a5);
  for(unsigned i=0;i<sizeof(samples);i++) assert(samples[i]==0xa5);
 }
 read.count=0;assert(sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td)==EINVAL);
 read.count=17;assert(sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td)==EINVAL);
 read.count=1;read.device_key=1;
 assert(sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td)==EFAULT);
 read.device_key=(uintptr_t)&device_key[1];
 struct sce_hid_read_request pad_read={.handle=handles[0],.count=1};
 assert(sce_hid_ioctl(&node,SCE_HID_READ_PAD,(void *)&pad_read,0,&td)==EBADF);
 struct sce_hid_device_request info={.device_id=handles[0],.address=(uintptr_t)samples};
 /* GetConnection recognizes this CF0 subsystem result as disconnected.
  * A live Pad in the same jail must never supply Keyboard metadata. */
 for(unsigned attached=0;attached<2;attached++) {
  assert(!sce_hid_pad_set(&jail_a,attached,0));
  for(unsigned i=0;i<2;i++) {
   info.device_id=handles[i];td.td_retval[0]=99;
   assert(!sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&info,0,&td));
   assert(td.td_retval[0]==0x803b0003U);
   for(unsigned j=0;j<sizeof(samples);j++) assert(samples[j]==0xa5);
  }
 }
 info.device_id=handles[0];info.address=1;td.td_retval[0]=99;
 assert(!sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&info,0,&td));
 assert(td.td_retval[0]==0x803b0003U); /* No nested output while absent. */
 struct sce_hid_handle_request bind={43,handles[0],0x10020000};
 assert(sce_hid_ioctl(&node,SCE_HID_CONNECT_HANDLE,(void *)&bind,0,&td)==ENODEV);
 cred.cr_prison=&jail_b;
 assert(sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td)==EXDEV);
 assert(sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&info,0,&td)==EXDEV);
 cred.cr_prison=&jail_a;
 struct sce_proc other_image={0};keyboard_proc.image=&other_image;
 assert(sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&info,0,&td)==EBADF);
 keyboard_proc.image=&keyboard_image;
 struct sce_hid_unregistration u={3,handles[0]};
 assert(sce_hid_ioctl(&node,SCE_HID_UNREGISTER,(void *)&u,0,&td)==EBADF);
 current_file=&foreign;assert(!sce_hid_open(&node,0,0,&td));
 assert(sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td)==EBADF);
 assert(sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&info,0,&td)==EBADF);
 r.selector=3;assert(!sce_hid_ioctl(&node,SCE_HID_REGISTER,(void *)&r,0,&td));
 uint32_t pad_handle=td.td_retval[0];read.handle=pad_handle;
 assert(sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td)==EBADF);
 close_handle(&foreign);current_file=&keyboard;read.handle=handles[0];
 u.selector=1;
 assert(!sce_hid_ioctl(&node,SCE_HID_UNREGISTER,(void *)&u,0,&td));
 assert(sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td)==EBADF);
 assert(sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&info,0,&td)==EBADF);
 read.handle=handles[1];
 assert(!sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td));
 info.device_id=handles[1];td.td_retval[0]=99;
 assert(!sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&info,0,&td));
 assert(td.td_retval[0]==0x803b0003U);
 sce_hid_detach(&keyboard_image);
 assert(sce_hid_ioctl(&node,SCE_HID_READ_KEYBOARD,(void *)&read,0,&td)==EBADF);
 assert(sce_hid_ioctl(&node,SCE_HID_CONTROLLER_INFO,(void *)&info,0,&td)==EBADF);
 close_handle(&keyboard);current_file=original;
 puts("hid disconnected keyboard registrations, reads and connections PASS");
}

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
 assert(focus_logs==1 && strstr(last_focus_log,"time_us=1000000 caller_pid=1") &&
  strstr(last_focus_log,"selector=3 application=1 copied=1 count=1 ids=[1079,0,0,0] error=0"));
 assert(!memcmp(&da->focus[1][3],&expected,sizeof(expected)));
 struct sce_hid_focus snapshot;
 sce_hid_app_focus(&jail_a,&snapshot);assert(!memcmp(&snapshot,&expected,sizeof(expected)));
 sce_hid_app_focus(&jail_b,&snapshot);assert(snapshot.count==0);
 snapshot.count=4;sce_hid_app_focus(&jail_a,&snapshot);
 assert(snapshot.count==1 && snapshot.pids[0]==1079);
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
 /* Logging has no lifetime cap and never limits focus updates. The same
  * production FreeBSD limiter is used by the kernel and this harness. */
 ticks+=1000;
 for(unsigned i=0;i<40;i++) assert(!focus_call(&saved,3,1));
 unsigned printed=focus_logs;
 assert(sce_hid_focus_suppressed>=24 && sce_hid_focus_requests>printed);
 ticks+=1000;test_time_us++;
 assert(!focus_call(&saved,3,1) && focus_logs==printed+1);
 assert(strstr(last_focus_log,"count=4 ids=[113,114,115,116]") &&
  strstr(last_focus_log,"suppressed_total="));
 assert(focus_call((void *)1,3,1)==EFAULT && strstr(last_focus_log,"copied=0 count=0") &&
  strstr(last_focus_log,"error=14"));
 assert(focus_call(&saved,2,1)==EINVAL && strstr(last_focus_log,"selector=2") &&
  strstr(last_focus_log,"error=22"));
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
 metadata_cases();
 keyboard_cases();
 control_cases();
 handle_cases();
 raw_cases(0x10020000);
 raw_cases(0x10000000);
 raw_copyout_control_cases();
 restart_cases();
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
 for(unsigned i=0;i<16;i++) assert(!((struct sce_hid_file *)a.data)->registrations[i].handle);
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
