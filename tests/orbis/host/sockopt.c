/* SPDX-License-Identifier: BSD-2-Clause */
#define OPT 0x04000000
struct guarded_int { unsigned before; int value; unsigned after; };
static const unsigned guard=0xa5a5a5a5u;
static int create_socket(int index) {
 assert(index>=0 && index<2 && !files[index].refs);
 memset(&sockets[index],0,sizeof(sockets[index]));
 sockets[index].so_proto=&tcp;sockets[index].so_type=1;
 files[index]=(struct file){DTYPE_SOCKET,1,&sockets[index]};return 23+index;
}
static int close_socket(int fd) {
 struct file *f=&files[fd-23];assert(f->refs==1 && !f->f_data->locked);f->refs=0;return 0;
}
static int set(int fd,int level,int option,const void *p,unsigned n) {
 struct orbis_setsockopt_args a={fd,level,option,p,n};
 return orbis_setsockopt(&td,&a);
}
static int get(int fd,int level,int option,void *p,unsigned *n) {
 struct orbis_getsockopt_args a={fd,level,option,p,n};
 return orbis_getsockopt(&td,&a);
}
static void value_is(int fd,int value) {
 int v=-1;unsigned n=4;nregions=0;allow(&v,4,true);allow(&n,4,true);
 assert(!get(fd,SOL_SOCKET,OPT,&v,&n) && v==value && n==4);
 assert(files[fd-23].refs==1);
}
static void record_get(const char *when,int fd,int expected) {
 struct guarded_int g={guard,0x5a5a5a5a,guard};unsigned n=4;
 nregions=0;allow(&g.value,4,true);allow(&n,4,true);
 int e=get(fd,SOL_SOCKET,OPT,&g.value,&n);
 assert(!e && n==4 && g.value==expected && g.before==guard && g.after==guard);
 printf("sce.t8_rpd_sockopt get %s rc 0 errno 0 carry 0 len %u value %08x guards 1\n",when,n,(unsigned)g.value);
}
static void record_set(const char *when,int fd,int value,unsigned n,int expected) {
 struct guarded_int g={guard,value,guard};nregions=0;allow(&g.value,n,false);
 int calls=ctloutput_calls;
 int e=set(fd,SOL_SOCKET,OPT,&g.value,n);
 assert(e==expected && ctloutput_calls==calls && g.value==value && g.before==guard && g.after==guard);
 printf("sce.t8_rpd_sockopt set %s value %d size %u rc %d errno %d carry %d guards 1\n",when,value,n,e?-1:0,e,e!=0);
}
static void retail(void) {
 puts("sce.t8_rpd_sockopt begin level ffff option 04000000 sockets 2 loopback_bind 1 traffic 0");
 int s=create_socket(0);
 printf("sce.t8_rpd_sockopt socket rc %d errno 0 carry 0\n",s);
 record_get("fresh",s,0);
 int one=1;nregions=0;allow(&one,4,false);
 assert(!set(s,SOL_SOCKET,SO_REUSEADDR,&one,4));
 assert(sockets[0].so_options==SO_REUSEADDR);
 puts("sce.t8_rpd_sockopt reuseaddr rc 0 errno 0 carry 0");
 /* Match the loopback/ephemeral bind setup without exercising traffic. */
 sockets[0].bound=true;
 puts("sce.t8_rpd_sockopt bind rc 0 errno 0 carry 0");
 record_set("bound",s,1,4,0);record_get("after_set_1",s,OPT);
 assert(sockets[0].so_options==(OPT|SO_REUSEADDR));
 record_set("bound",s,0,4,0);record_get("after_set_0",s,0);
 assert(sockets[0].so_options==SO_REUSEADDR);
 record_set("bound_short",s,1,2,EINVAL);value_is(s,0);
 record_set("bound_again",s,1,4,0);record_get("final",s,OPT);
 assert(!close_socket(s));puts("sce.t8_rpd_sockopt close rc 0 errno 0 carry 0");
 int t=create_socket(0);assert(!sockets[0].bound && !sockets[0].so_options);
 printf("sce.t8_rpd_sockopt socket2 rc %d errno 0 carry 0\n",t);
 record_set("unbound",t,1,4,0);record_get("unbound_after",t,OPT);
 assert(!close_socket(t));puts("sce.t8_rpd_sockopt close2 rc 0 errno 0 carry 0");
 puts("sce.t8_rpd_sockopt done");
}
static void native(void) {
 int s=create_socket(0),one=1,v=-1;unsigned n=4;
 nregions=0;allow(&one,4,false);allow(&v,4,true);allow(&n,4,true);
 struct setsockopt_args a={s,SOL_SOCKET,OPT,&one,4};
 struct getsockopt_args b={s,SOL_SOCKET,OPT,&v,&n};
 assert(native_setsockopt(&td,&a)==ENOPROTOOPT);
 assert(native_getsockopt(&td,&b)==ENOPROTOOPT && v==-1 && n==4);
 assert(!sockets[0].so_options && !ctloutput_calls);
 assert(!set(s,SOL_SOCKET,OPT,&one,4));
 /* Even a shared Orbis socket does not admit the option to native calls. */
 assert(native_setsockopt(&td,&a)==ENOPROTOOPT);
 assert(native_getsockopt(&td,&b)==ENOPROTOOPT && v==-1 && n==4);
 assert(sockets[0].so_options==OPT);
 for(int i=0;i<2;i++) {
  int option=i?OPT^0x100000:OPT,level=i?SOL_SOCKET:6;
  a.level=b.level=level;a.name=b.name=option;
  assert(set(s,level,option,&one,4)==native_setsockopt(&td,&a));
  assert(get(s,level,option,&v,&n)==native_getsockopt(&td,&b));
 }
 a.level=b.level=SOL_SOCKET;a.name=b.name=SO_REUSEADDR;
 assert(!native_setsockopt(&td,&a));assert(!native_getsockopt(&td,&b) && v==SO_REUSEADDR);
 one=0;assert(!set(s,SOL_SOCKET,SO_REUSEADDR,&one,4));
 assert(!get(s,SOL_SOCKET,SO_REUSEADDR,&v,&n) && !v);
 assert(sockets[0].so_options==OPT && files[0].refs==1);
 close_socket(s);puts("native PASS");
}
static void errors(void) {
 int s=create_socket(0),t=create_socket(1),v=1,out=-1;unsigned n=4;
 nregions=0;allow(&v,4,false);
 assert(!set(s,SOL_SOCKET,OPT,&v,4));value_is(t,0);value_is(s,OPT);
 /* Descriptor aliases naturally use the same socket storage. */
 files[1].f_data=files[0].f_data;value_is(t,OPT);
 files[1].f_data=&sockets[1];value_is(t,0);
 for(int value=-1;value<=2;value++) {
  v=value;nregions=0;allow(&v,4,false);
  assert(!set(s,SOL_SOCKET,OPT,&v,4));value_is(s,value?OPT:0);
 }
 for(unsigned size=0;size<4;size++) {
  nregions=0;allow(&v,4,false);assert(set(s,SOL_SOCKET,OPT,&v,size)==EINVAL);
  n=size;allow(&n,4,true);allow(&out,4,true);
  assert(get(s,SOL_SOCKET,OPT,&out,&n)==EINVAL && out==-1 && n==size);
  value_is(s,OPT);
 }
 struct guarded_int g={guard,0,guard};nregions=0;allow(&g, sizeof(g),true);
 assert(!set(s,SOL_SOCKET,OPT,&g.value,8));
 n=8;allow(&n,4,true);assert(!get(s,SOL_SOCKET,OPT,&g.value,&n) && n==4);
 assert(g.before==guard && g.after==guard);value_is(s,0);
 nregions=0;allow(&v,4,false);allow(&n,4,true);allow(&out,4,true);
 assert(set(s,SOL_SOCKET,OPT,NULL,4)==EFAULT);
 assert(set(s,SOL_SOCKET,OPT,NULL,0)==EINVAL);
 assert(set(s,SOL_SOCKET,OPT,(void *)1,4)==EFAULT);
 assert(set(s,SOL_SOCKET,OPT,&v,0xffffffffu)==EINVAL);
 assert(get(s,SOL_SOCKET,OPT,&out,(void *)1)==EFAULT);
 n=4;assert(get(s,SOL_SOCKET,OPT,(void *)1,&n)==EFAULT && n==4);
 assert(get(s,SOL_SOCKET,OPT,NULL,&n)==EINVAL);
 n=0xffffffffu;assert(get(s,SOL_SOCKET,OPT,&out,&n)==EINVAL && out==-1);
 n=4;nregions=0;allow(&out,4,true);allow(&n,4,false);
 assert(get(s,SOL_SOCKET,OPT,&out,&n)==EFAULT && out==0 && n==4);
 nregions=0;allow(&v,4,false);allow(&out,4,true);allow(&n,4,true);
 cap_error=ENOTCAPABLE;
 assert(set(s,SOL_SOCKET,OPT,&v,4)==ENOTCAPABLE);
 assert(get(s,SOL_SOCKET,OPT,&out,&n)==ENOTCAPABLE);cap_error=0;
 files[0].f_type=0;
 assert(set(s,SOL_SOCKET,OPT,&v,4)==ENOTSOCK);
 assert(get(s,SOL_SOCKET,OPT,&out,&n)==ENOTSOCK);files[0].f_type=DTYPE_SOCKET;
 assert(set(-1,SOL_SOCKET,OPT,&v,4)==EBADF);
 assert(get(-1,SOL_SOCKET,OPT,&out,&n)==EBADF);
 assert(files[0].refs==1 && files[1].refs==1);value_is(s,0);
 close_socket(s);close_socket(t);s=create_socket(0);value_is(s,0);close_socket(s);
 puts("errors PASS");
}
int main(int argc,char **argv) {
 assert(argc==2);
 if(!strcmp(argv[1],"retail"))retail();
 else if(!strcmp(argv[1],"native"))native();
 else if(!strcmp(argv[1],"errors"))errors();
 else assert(0);
 for(int i=0;i<2;i++)assert(!files[i].refs && !sockets[i].locked);
 return 0;
}
