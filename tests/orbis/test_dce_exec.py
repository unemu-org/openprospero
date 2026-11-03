"""Production display completion/timer/token code with checked host primitives."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
from test_metadbg import KERNEL_WARNINGS

REPO=Path(__file__).resolve().parents[2]


def program():
    source=(REPO/'kernel/sys/compat/orbis/dev/dce/dce_exec.c').read_text()
    source=re.sub(r'^#include .*\n','',source,flags=re.M)
    source=re.sub(r'^static MALLOC_DEFINE.*\n','',source,flags=re.M)
    source+=re.sub(r'^#include .*\n','',
        (REPO/'kernel/sys/compat/orbis/dev/dce/dce.c').read_text(),flags=re.M)
    gc=(REPO/'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
    context=gc[gc.index('int\norbis_gpu_context('):gc.index('int\norbis_gc_forward(')]
    hid=(REPO/'kernel/sys/compat/sce/sce_hid.c').read_text()
    snapshot=hid[hid.index('void\nsce_hid_app_focus('):hid.index('static uint64_t\nsce_hid_time_us(')]
    setter=hid[hid.index('\n\tif (cmd == SCE_HID_FOCUS) {'):hid.index('\n\t/* MEASURED installed title') ]
    timing=(Path.home()/'src/orbkit-dev/freebsd-src/sys/kern/kern_time.c').read_text()
    limiter=timing[timing.index('int\neventratecheck('):timing.index('\nstatic void\nitimer_start',timing.index('int\neventratecheck('))]
    return r'''
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdarg.h>
#include <stdlib.h>
#include <string.h>
#include <sys/queue.h>
#include <sys/time.h>
typedef unsigned long u_long;
struct thread;
typedef void *vm_object_t;
typedef int64_t sbintime_t;
#define _KERNEL
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/orbis/dev/uvd/codec.h>
#define __packed __attribute__((packed))
#define SBT_1S (1LL<<32)
#define C_ABSOLUTE 1
#define M_DCE_EXEC 0
#define M_WAITOK 0
#define M_ZERO 0
#define MTX_DEF 0
#define MTX_SYSINIT(a,b,c,d)
#define KASSERT(a,b) assert(a)
#define MAX(a,b) ((a)>(b)?(a):(b))
struct mtx {int locked;};
static void mtx_lock(struct mtx *m) {assert(!m->locked);m->locked=1;}
static void mtx_unlock(struct mtx *m) {assert(m->locked);m->locked=0;}
struct callout {bool active;};
static int schedules,drains;
static sbintime_t now;
static sbintime_t sbinuptime(void) {return now;}
static void callout_init(struct callout *c,int m) {(void)m;c->active=false;}
static void callout_reset_sbt(struct callout *c,sbintime_t next,int p,void (*f)(void *),void *a,int flag) {
 (void)p;(void)f;(void)a;assert(flag==C_ABSOLUTE&&next>now);c->active=true;schedules++;
}
static void callout_drain(struct callout *c) {c->active=false;drains++;}
''' .replace('','') + r'''
struct sx {int unused;};
static void sx_slock(struct sx *s) {(void)s;}
static void sx_sunlock(struct sx *s) {(void)s;}
struct prison {int refs;int pr_id;};
static struct prison jail={.pr_id=7},other_jail={.pr_id=8};
static void prison_hold(struct prison *p) {p->refs++;}
static void prison_free(struct prison *p) {assert(p->refs>0);p->refs--;}
#include <compat/sce/sce_hid.h>
struct sce_hid_domain {struct mtx lock;struct sce_hid_focus focus[2][4];};
static struct sce_hid_domain jail_focus,foreign_focus;
static struct sce_hid_domain *sce_hid_domain(struct prison *p) {return p==&jail?&jail_focus:&foreign_focus;}
/* SNAPSHOT */
struct sce_proc {unsigned refs;uint32_t gpu_context;uint64_t gpu_epoch, gpu_submit;struct sx lock;bool title;};
struct proc {struct sce_proc *state;int p_pid;};
struct ucred {struct prison *cr_prison;};
static struct ucred cred={&jail},other_cred={&other_jail};
struct thread {struct proc *td_proc;struct ucred *td_ucred;};
#define PROC_LOCK(p) ((void)(p))
#define PROC_UNLOCK(p) ((void)(p))
static struct sce_proc *sce_proc_get(struct proc *p) {return p->state;}
static struct sce_proc *sce_proc_hold(struct proc *p) {p->state->refs++;return p->state;}
static void sce_proc_release(struct sce_proc *p) {assert(p->refs>1);p->refs--;}
struct sce_hid_file {struct prison *prison;};
static bool sce_hid_system(struct thread *td) {return !td->td_proc->state->title;}
static void sce_hid_focus_log(struct thread *td,const struct sce_hid_focus_request *r,
 const struct sce_hid_focus *f,int error) {(void)td;(void)r;(void)f;(void)error;}
static int copyin(const void *s,void *d,size_t n) {memcpy(d,s,n);return 0;}
static int focus_ioctl(struct thread *td,unsigned selector,unsigned application,
 const struct sce_hid_focus *input) {
 struct sce_hid_focus_request r={.selector=selector,.application=application,.address=(uintptr_t)input};
 const struct sce_hid_focus_request *request;
 struct sce_hid_focus focus;struct sce_hid_domain *domain;
 struct sce_hid_file fd={td->td_ucred->cr_prison},*file=&fd;
 const void *data=&r;u_long cmd=SCE_HID_FOCUS;
 bool focus_copied=false;int error=0,i;
 /* SETTER */
 return ENOTTY;
}
static int copy_fault;
static int copyout(const void *s,void *d,size_t n) {if(copy_fault||d==NULL)return EFAULT;memcpy(d,s,n);return 0;}
static uint64_t cpu_ticks(void) {static uint64_t t;return ++t;}
static void microuptime(struct timeval *v) {v->tv_sec=20;v->tv_usec=100;}
static int posts,filter;static uint64_t ident,payload;static struct sce_proc *posted;
static int sce_event_post_table(struct sce_proc *p,int f,uint64_t i,int64_t d) {
 posted=p;filter=f;ident=i;payload=d;posts++;return 1;
}
static struct proc *curproc;
struct opgpu_transfer {bool present;uint64_t epoch;};
static bool attached=true;
static int opgpu_transfer(struct opgpu_transfer *x) {x->present=attached;x->epoch=9;return attached?0:ENXIO;}
static uint64_t next_context=15;
static int create_error,creates;
static int gc_send(uint64_t epoch,uint32_t ctx,uint16_t type,const void *body,size_t size,
 uint64_t submit,void *target) {
 (void)body;assert(epoch==9&&ctx&&type==0x10&&size==12&&!submit&&!target);
 creates++;return create_error;
}
/* CONTEXT */
static int ticks=1;static unsigned int hz=1000;
typedef unsigned int u_int;
#define ppsratecheck eventratecheck
/* LIMITER */
static void getmicrouptime(struct timeval *tv) {microuptime(tv);}
static char last_policy_log[512];static unsigned policy_logs;
static int policy_printf(const char *fmt, ...) {
 va_list ap;va_start(ap,fmt);int n=vsnprintf(last_policy_log,sizeof(last_policy_log),fmt,ap);va_end(ap);
 policy_logs++;return n;
}
#define printf policy_printf
int orbis_codec_scanin(struct thread *td,struct orbis_codec_scanin *p) {(void)td;(void)p;return ENOTTY;}
static uint64_t range_va,range_size,range_limit=UINT64_MAX;
int orbis_graphics_range(struct thread *td,uint64_t a,uint64_t n,int prot,bool mask) {
 (void)td;(void)mask;assert(prot==0x30);range_va=a;range_size=n;
 return n>range_limit?EFAULT:0;
}
static unsigned exports,revokes;static uint64_t export_va,export_size;
static int export_error;
int orbis_gpu_scanout(struct thread *td,uint64_t va,uint64_t size) {
 (void)td;exports++;export_va=va;export_size=size;return export_error;
}
int orbis_gpu_scanout_revoke(struct sce_proc *sp,uint64_t va,uint64_t size) {
 (void)sp;assert(va==export_va&&size==export_size);revokes++;return 0;
}
static void host_free(void *p) {free(p);}
#define malloc(n,t,f) calloc(1,n)
#define free(p,t) host_free(p)
'''.replace('/* CONTEXT */',context).replace('/* LIMITER */',limiter).replace('/* SNAPSHOT */',snapshot).replace('/* SETTER */',setter) +source+r'''
static uint32_t policy[5];
static bool reply=true,duplicate,wrong;static int sends,transport_error=EIO,policy_error;
int orbis_gpu_send(uint64_t epoch,uint32_t ctx,uint16_t type,const void *body,size_t size,
 uint64_t submit,void (*receive)(void *,const void *,size_t),void *arg) {
 (void)epoch;(void)submit;sends++;
 if(type==0x42) {assert(size==20);memcpy(policy,body,20);return policy_error;}
 if(type==0x41) {assert(size==12);return 0;}
 if(type==0x40) {
  assert(size==40);uint32_t value;uint64_t va;
  memcpy(&value,(const char *)body+20,4);assert(value==1920);
  memcpy(&value,(const char *)body+24,4);assert(value==1080);
  memcpy(&value,(const char *)body+28,4);assert(value==2048);
  memcpy(&value,(const char *)body+32,4);assert(value==0x80000000);
  memcpy(&value,(const char *)body+36,4);assert(value==2);
  memcpy(&va,(const char *)body+12,8);assert(va==0x200000000ULL);return 0;
 }
 assert(type==0x31);
 struct orbis_dce_live *live=arg;
 assert(size==(live->port->labels?48U:32U));
 if(live->port->labels) {
  uint64_t base;uint32_t slots,reserved;
  memcpy(&base,(const char *)body+32,8);memcpy(&slots,(const char *)body+40,4);
  memcpy(&reserved,(const char *)body+44,4);
  assert(base==live->port->label_base&&slots==16&&reserved==0);
 }
 if(!reply)return transport_error;
 unsigned char frame[36]={0};uint32_t number,index;uint64_t argument;
 memcpy(&number,(const char *)body+4,4);memcpy(&index,(const char *)body+8,4);
 memcpy(&argument,(const char *)body+16,8);
 memcpy(frame+16,&ctx,4);memcpy(frame+20,&number,4);memcpy(frame+24,&index,4);memcpy(frame+28,&argument,8);
 if(wrong)frame[20]^=1;
 receive(arg,frame,35);receive(arg,frame,36);if(duplicate)receive(arg,frame,36);return 0;
}
int main(void) {
 struct sce_proc a={.refs=1},b={.refs=1};struct proc pa={&a,100},pb={&b,200};struct thread ta={&pa,&cred},tb={&pb,&cred};
 curproc=&pa;
 struct orbis_graphics_file file={0};struct orbis_graphics_port *p=&file.port[1];
 attached=false;assert(!orbis_dce_live_open(&file,&ta,1)&&p->live==NULL&&posts==0);attached=true;
 /* CPU-only VideoOut starts without a GC file, context or submit. */
 create_error=EIO;assert(orbis_dce_live_open(&file,&ta,1)==EIO&&!a.gpu_context&&!p->live&&a.refs==1);
 create_error=0;
 assert(!orbis_dce_live_open(&file,&ta,1)&&a.refs==2&&schedules==1);
 assert(a.gpu_context==17&&a.gpu_epoch==9&&creates==2);
 assert(!orbis_gpu_context(&ta)&&creates==2); /* later GC shares this context */
 assert(!a.gpu_submit);
 p->open=true;
 uint32_t attr[12]={2,0,0,0x80000000,2,2048,1920,1080,0,0,0,0};
 memcpy(p->attribute_data[0],attr,48);
 struct orbis_dce_buffer buffer={.index=0,.attribute=0,.address=0x200000000ULL};
 assert(!orbis_dce_register(p,&ta,&buffer)&&sends==1);
 assert(exports==1&&export_va==buffer.address&&export_size==2048ULL*1152*4);
 uint64_t extent;
 assert(!dce_extent(0x200000000ULL,1280,720,1280,0x80000000,0,&extent)&&extent==1280ULL*720*4);
 assert(!dce_extent(0x200000000ULL,1920,1080,1920,0x80000000,1,&extent)&&extent==1920ULL*1088*4);
 assert(dce_extent(UINT64_MAX-255,1,1,64,0x80000000,0,&extent)==E2BIG);
 assert(dce_extent(256,8192,8192,0xffffffc0,0x80000000,0,&extent)==E2BIG);
 assert(dce_extent(256,65,1,64,0x80000000,0,&extent)==EINVAL);
 assert(dce_extent(4,64,1,64,0x80000000,0,&extent)==EINVAL);
 assert(!dce_extent(4,0,0,0,123,0,&extent)&&extent==0);
 /* READ VideoOut +0xbbd4: admission covers all 16 slots, not 12. */
 struct orbis_dce_request labels={.op=0x1f,.handle=2,.a=12,.b=0x12340};
 range_limit=12*8;
 assert(orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&labels,&ta)==EFAULT&&!p->labels);
 assert(range_va==labels.b&&range_size==16*8);
 range_limit=16*8;
 assert(!orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&labels,&ta)&&p->labels&&p->label_base==labels.b);
 labels.b++;
 assert(orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&labels,&ta)==EINVAL&&p->label_base==0x12340);
 range_limit=UINT64_MAX;
 assert(orbis_dce_label_map(&a,0x10000,0x4000)==0x1000&&orbis_dce_label_map(&b,0x10000,0x4000)==0);
 uint64_t result[2],token;
 struct orbis_dce_flip f={.handle=2,.index=0,.mode=1,.argument=UINT64_MAX,.token_out=(uint64_t)&token,.status_out=(uint64_t)result};
 duplicate=true;assert(!orbis_dce_flip(p,&ta,&f)&&posts==1&&filter==-13&&posted==&a&&ident==((6ULL<<48)|(1ULL<<40)));
 assert(payload==(UINT64_MAX<<16|0x1000)&&p->pending==0);
 uint8_t status[72]={0};uint64_t count,arg;orbis_dce_status(p,status);memcpy(&arg,status,8);memcpy(&count,status+16,8);
 assert(arg==UINT64_MAX&&count==1);
 assert(orbis_dce_flip(p,&tb,&f)==EPERM&&posts==1); /* RFMEM's same fd cannot steal image routing */
 f.eop=1;assert(!orbis_dce_flip(p,&ta,&f)&&token!=0&&p->pending==1&&posts==1);uint64_t first=token;
 assert(!orbis_dce_flip(p,&ta,&f)&&token!=first&&p->pending==2);uint64_t second=token;
 assert(orbis_dce_take(&ta,second)==EINVAL&&orbis_dce_take(&tb,first)==EINVAL);
 assert(!orbis_dce_take(&ta,first)&&orbis_dce_take(&ta,first)==EINVAL);
 uint64_t surface_va,surface_size;
 assert(!orbis_dce_surface(&ta,first,&surface_va,&surface_size)&&surface_va==export_va&&surface_size==export_size);
 assert(orbis_dce_surface(&tb,first,&surface_va,&surface_size)==EINVAL);
 assert(!orbis_dce_finish(&ta,first,55,true)&&p->pending==1&&posts==2);
 assert(orbis_dce_take(&ta,first)==EINVAL&&orbis_dce_finish(&ta,first,55,true)==EINVAL);
 assert(!orbis_dce_take(&ta,second));int before=posts,sent_before=sends;
 assert(!orbis_dce_finish(&ta,second,56,false)&&p->pending==0&&posts==before&&sends==sent_before);
 assert(orbis_dce_finish(&ta,second,56,false)==EINVAL); /* retired once */
 assert(!orbis_dce_flip(p,&ta,&f)&&!orbis_dce_take(&ta,token));
 p->live->active=false;
 assert(orbis_dce_finish(&ta,token,57,true)==EIO&&p->pending==0&&posts==before&&sends==sent_before);
 p->live->active=true;
 /* No successful flip on wrong tuple, short frame or transport error. */
 f.eop=0;wrong=true;assert(orbis_dce_flip(p,&ta,&f)==EIO&&p->pending==0&&posts==before);wrong=false;
 reply=false;assert(orbis_dce_flip(p,&ta,&f)==EIO&&p->pending==0&&posts==before);reply=true;
 copy_fault=1;assert(orbis_dce_flip(p,&ta,&f)==EFAULT&&p->pending==0);copy_fault=0;
 now=p->live->next;dce_vblank(p->live);assert(posts==before+1&&filter==-13&&ident==((7ULL<<48)|(1ULL<<40)));
 /* Both ioctl status namespaces snapshot the actual timer/completion state. */
 struct {uint64_t guard,count,us,tsc,flags,reserved,tail;} vb;
 memset(&vb,0xa5,sizeof(vb));
 struct orbis_dce_request q={.op=0xb,.handle=2,.a=(uint64_t)&vb.count,.b=40};
 int posted_before=posts;uint32_t pending_before=p->pending;
 assert(!orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta));
 assert(vb.guard==0xa5a5a5a5a5a5a5a5ULL&&vb.tail==vb.guard&&vb.count==1&&vb.us==20000100&&vb.tsc&&vb.flags==0&&vb.reserved==0);
 q=(struct orbis_dce_request){.op=0x12,.a=1,.b=(uint64_t)&vb.count,.c=40};
 assert(!orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta)&&vb.count==1);
 assert(orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&tb)==EPERM);
 q=(struct orbis_dce_request){.op=0xa,.a=(uint64_t)status,.b=72,.c=1};
 assert(!orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta));memcpy(&count,status+16,8);
 assert(count==p->live->count&&posts==posted_before&&p->pending==pending_before);
 assert(orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&tb)==EPERM);
 q=(struct orbis_dce_request){.op=0x12,.a=1,.b=(uint64_t)&vb.count,.c=40};
 copy_fault=1;assert(orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta)==EFAULT);copy_fault=0;
 p->live->vblank_count=UINT64_MAX;now=p->live->next;dce_vblank(p->live);
 assert(!orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta)&&vb.count==UINT64_MAX);
 before++; /* the explicit saturation timer tick above */
 int scheduled=schedules;orbis_dce_detach(&a);now+=DCE_PERIOD;dce_vblank(p->live);
 assert(orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta)==ENXIO);
 assert(posts==before+1&&schedules==scheduled&&orbis_dce_flip(p,&ta,&f)==ENXIO);
 /* Image retirement destroys the runtime context before fd cleanup.
  * Last close must not send stale VIDEOOUT_UNREGISTER or revoke again. */
 a.gpu_context=0;sent_before=sends;unsigned old_revokes=revokes;
 orbis_dce_destroy(&file);assert(p->live==NULL&&a.refs==1&&drains==1);
 assert(sends==sent_before&&revokes==old_revokes);
 a.gpu_context=17;
 assert(!orbis_dce_live_open(&file,&tb,1));f.index=UINT32_MAX;f.argument=5;
 assert(!orbis_dce_flip(p,&tb,&f)&&posted==&b);
 reply=false;transport_error=ENXIO;before=posts;
 assert(orbis_dce_flip(p,&tb,&f)==ENXIO&&p->pending==0&&!p->live->active);
 assert(posts==before+1&&posted==&b&&filter==-20&&ident==0);
 now=p->live->next;dce_vblank(p->live);assert(posts==before+1);
 orbis_dce_destroy(&file);assert(b.refs==1);
 /* Policy is based on exact-jail focus, not last flip or registration. */
 reply=true;jail_focus.focus[1][3]=(struct sce_hid_focus){1,{200}};a.title=false;b.title=true;
 struct orbis_graphics_file shell={0},game={0},foreign={0};
 assert(!orbis_dce_live_open(&shell,&ta,1));
 shell.port[1].buffers=1;
 assert(!dce_policy(shell.port[1].live)&&policy[3]==17&&policy[4]==1);
 /* MEASURED TMPS10054: title port zero admits on its own fd with the
  * system display already live. Also hold the same port in the shell;
  * admission is independent of which output composition selects. */
 uint64_t shell_handle=0,game_handle=0xa5a5;
 struct orbis_dce_request open_port={.op=0,.c=(uint64_t)&shell_handle};
 assert(!orbis_dce_ioctl(&shell,ORBIS_DCE_REQUEST,&open_port,&ta));
 open_port.c=(uint64_t)&game_handle;
 assert(!orbis_dce_ioctl(&game,ORBIS_DCE_REQUEST,&open_port,&tb));
 assert(game.port[0].open&&shell.port[0].open&&game.port[0].live->image==&b);
 assert(policy[3]==17&&policy[4]==1); /* Admission does not switch scanout. */
 struct thread foreign_td={&pb,&other_cred};
 assert(!orbis_dce_live_open(&foreign,&foreign_td,0));
 shell.port[0].buffers=shell.port[1].buffers=game.port[0].buffers=foreign.port[0].buffers=1;
 ticks+=1000;
 assert(!dce_policy(shell.port[1].live)&&policy[2]==0&&policy[3]==18&&policy[4]==0);
 assert(strstr(last_policy_log,"caller_pid=100 jail=7 ctx=17 port=1 title=0") &&
  strstr(last_policy_log,"count=1 ids=[200,0,0,0]") && strstr(last_policy_log,"selected=(18,0) error=0"));
 for(unsigned i=0;i<20;i++) assert(!dce_policy(shell.port[1].live)&&policy[3]==18);
 unsigned logged=policy_logs;assert(shell.port[1].live->policy_suppressed>=17);
 ticks+=1000;assert(!dce_policy(shell.port[1].live)&&policy_logs==logged+1);
 assert(strstr(last_policy_log,"suppressed_total=17"));
 ticks+=1000;policy_error=EIO;
 assert(dce_policy(shell.port[1].live)==EIO&&strstr(last_policy_log,"error=5"));
 policy_error=0;
 assert(!dce_policy(game.port[0].live)&&policy[2]==1&&policy[3]==18);
 assert(!dce_policy(foreign.port[0].live)&&policy[2]==1&&policy[3]==0);
 jail_focus.focus[1][3].count=0;assert(!dce_policy(game.port[0].live)&&policy[3]==17&&policy[4]==1);
 a.title=true;jail_focus.focus[1][3]=(struct sce_hid_focus){2,{100,200}};
 assert(!dce_policy(game.port[0].live)&&policy[3]==17&&policy[4]==0);
 jail_focus.focus[1][3]=(struct sce_hid_focus){2,{200,100}};
 assert(!dce_policy(shell.port[1].live)&&policy[3]==18&&policy[4]==0);a.title=false;
 jail_focus.focus[1][3]=(struct sce_hid_focus){1,{200}};orbis_dce_detach(&b);
 assert(!dce_policy(shell.port[1].live)&&policy[3]==17);
 orbis_dce_destroy(&game);orbis_dce_destroy(&foreign);orbis_dce_destroy(&shell);
 /* Scan2 switching sequence: title PID 24106, compositor PID 2290;
  * focus later returns to a distinct ShellUI PID 24485 with no DCE port.
  * Exercise the actual HID setter and snapshot, not a policy-only mock. */
 pa.p_pid=2290;pb.p_pid=24106;
 struct orbis_graphics_file sequence_shell={0},sequence_game={0};
 struct sce_hid_focus shell_focus={1,{24485}},title_focus={1,{24106}},empty={0};
 assert(!focus_ioctl(&ta,3,1,&shell_focus));
 assert(!orbis_dce_live_open(&sequence_shell,&ta,1));
 assert(!orbis_dce_live_open(&sequence_game,&tb,0));
 struct orbis_graphics_port *sg=&sequence_game.port[0],*ss=&sequence_shell.port[1];
 memcpy(sg->attribute_data[0],attr,48);memcpy(ss->attribute_data[0],attr,48);
 assert(!orbis_dce_register(ss,&ta,&buffer));ss->buffers=1;
 assert(!orbis_dce_register(sg,&tb,&buffer));sg->buffers=1;
 f.index=0;f.mode=1;f.eop=0;duplicate=false;
 assert(!orbis_dce_flip(sg,&tb,&f)&&policy[3]==17&&policy[4]==1); /* registration alone */
 assert(!focus_ioctl(&ta,3,1,&title_focus));
 ticks+=1000;
 for(unsigned i=0;i<20;i++) {
  assert(!orbis_dce_flip(ss,&ta,&f)&&policy[3]==18&&policy[4]==0);
  if(i==0) assert(strstr(last_policy_log,"owner_pid=2290 selected_pid=24106 source=focused-title"));
  assert(!orbis_dce_flip(sg,&tb,&f)&&policy[3]==18&&policy[4]==0);
 }
 /* Process focus loss, selectors 1/0 and repeated ShellUI process updates
  * do not overwrite application selector 3 or reselect the compositor. */
 for(unsigned selector=0;selector<4;selector++) {
  if(selector==2) continue;
  assert(!focus_ioctl(&ta,selector,0,&empty));
  assert(!orbis_dce_flip(ss,&ta,&f)&&policy[3]==18);
  assert(!focus_ioctl(&ta,selector,0,&shell_focus));
  assert(!orbis_dce_flip(sg,&tb,&f)&&policy[3]==18);
 }
 assert(!focus_ioctl(&ta,1,1,&shell_focus));
 assert(!focus_ioctl(&ta,0,1,&shell_focus));
 assert(!orbis_dce_flip(ss,&ta,&f)&&policy[3]==18);
 /* A registration on the system port also cannot steal presentation. */
 assert(!orbis_dce_register(ss,&ta,&buffer));ss->buffers=1;
 assert(!orbis_dce_flip(ss,&ta,&f)&&policy[3]==18);
 assert(!focus_ioctl(&ta,3,1,&shell_focus));
 ticks+=1000;
 for(unsigned i=0;i<20;i++) {
  assert(!orbis_dce_flip(sg,&tb,&f)&&policy[3]==17&&policy[4]==1);
  if(i==0) assert(strstr(last_policy_log,"owner_pid=24106 selected_pid=2290 source=system-fallback"));
  assert(!orbis_dce_flip(ss,&ta,&f)&&policy[3]==17&&policy[4]==1);
 }
 assert(!focus_ioctl(&ta,3,1,&title_focus));
 assert(!orbis_dce_flip(ss,&ta,&f)&&policy[3]==18&&policy[4]==0);
 orbis_dce_destroy(&sequence_game);orbis_dce_destroy(&sequence_shell);
 pa.p_pid=100;pb.p_pid=200;
 /* Real unregister namespace: op4 removes one buffer; op5 retires its
  * now-unused attribute. Pending and retiring ports reject reuse. */
 assert(!orbis_dce_live_open(&file,&ta,1));p->open=true;p->attributes=1;
 memcpy(p->attribute_data[0],attr,48);
 assert(!orbis_dce_register(p,&ta,&buffer));p->buffers=1;p->buffer_data[0]=buffer;
 q=(struct orbis_dce_request){.op=5,.handle=2,.a=0};
 assert(orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta)==EBUSY);
 q.op=4;p->pending=1;assert(orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta)==EBUSY);p->pending=0;
 unsigned revoked_before=revokes;
 assert(!orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta)&&revokes==revoked_before+1&&!p->buffers);
 assert(orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta)==EINVAL);
 q.op=5;assert(!orbis_dce_ioctl(&file,ORBIS_DCE_REQUEST,&q,&ta)&&!p->attributes);
 /* An inactive port whose context has NOT retired still needs cleanup. */
 memcpy(p->attribute_data[0],attr,48);
 assert(!orbis_dce_register(p,&ta,&buffer));p->buffers=1;
 p->live->active=false;sent_before=sends;revoked_before=revokes;
 orbis_dce_destroy(&file);
 assert(sends==sent_before+1&&revokes==revoked_before+1);
 assert(jail.refs==0&&other_jail.refs==0);
 puts("DCE completion duplicate FIFO failure timer detach isolation PASS");return 0;
}
'''


class DisplayExecution(unittest.TestCase):
    def test_production_display_callbacks_tokens_and_lifetime(self):
        with tempfile.TemporaryDirectory(prefix='dce-live-host-') as tmp:
            source,exe=Path(tmp,'test.c'),Path(tmp,'test');source.write_text(program())
            result=subprocess.run([os.environ.get('CC') or shutil.which('clang'),'-O1','-g',
                *KERNEL_WARNINGS,'-Wno-unused-function','-Wno-missing-prototypes',
                '-fsanitize=address,undefined','-I',str(REPO/'kernel/sys'),str(source),'-o',str(exe)],
                text=True,capture_output=True)
            self.assertEqual(result.returncode,0,result.stderr)
            result=subprocess.run([str(exe)],text=True,capture_output=True,timeout=20)
            self.assertEqual(result.returncode,0,result.stdout+result.stderr)
            self.assertIn('DCE completion duplicate FIFO failure timer detach isolation PASS',result.stdout)
