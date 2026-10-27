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
    return r'''
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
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
struct sce_proc {unsigned refs;uint32_t gpu_context;uint64_t gpu_epoch;};
struct proc {struct sce_proc *state;};
struct thread {struct proc *td_proc;};
#define PROC_LOCK(p) ((void)(p))
#define PROC_UNLOCK(p) ((void)(p))
static struct sce_proc *sce_proc_get(struct proc *p) {return p->state;}
static struct sce_proc *sce_proc_hold(struct proc *p) {p->state->refs++;return p->state;}
static void sce_proc_release(struct sce_proc *p) {assert(p->refs>1);p->refs--;}
static int copy_fault;
static int copyout(const void *s,void *d,size_t n) {if(copy_fault||d==NULL)return EFAULT;memcpy(d,s,n);return 0;}
static uint64_t cpu_ticks(void) {static uint64_t t;return ++t;}
static void microuptime(struct timeval *v) {v->tv_sec=20;v->tv_usec=100;}
static int posts,filter;static uint64_t ident,payload;static struct sce_proc *posted;
static int sce_event_post_table(struct sce_proc *p,int f,uint64_t i,int64_t d) {
 posted=p;filter=f;ident=i;payload=d;posts++;return 1;
}
struct opgpu_transfer {bool present;};
static bool attached=true;
static int opgpu_transfer(struct opgpu_transfer *x) {x->present=attached;return attached?0:ENXIO;}
int orbis_gpu_context(struct thread *td) {(void)td;return 0;}
int orbis_codec_scanin(struct thread *td,struct orbis_codec_scanin *p) {(void)td;(void)p;return ENOTTY;}
int orbis_graphics_range(struct thread *td,uint64_t a,uint64_t n,int prot,bool mask) {
 (void)td;(void)a;(void)n;(void)prot;(void)mask;return 0;
}
static void host_free(void *p) {free(p);}
#define malloc(n,t,f) calloc(1,n)
#define free(p,t) host_free(p)
''' +source+r'''
static bool reply=true,duplicate,wrong;static int sends,transport_error=EIO;
int orbis_gpu_send(uint64_t epoch,uint32_t ctx,uint16_t type,const void *body,size_t size,
 uint64_t submit,void (*receive)(void *,const void *,size_t),void *arg) {
 (void)epoch;(void)submit;sends++;
 if(type==0x40) {
  assert(size==40);uint32_t value;uint64_t va;
  memcpy(&value,(const char *)body+20,4);assert(value==1920);
  memcpy(&value,(const char *)body+24,4);assert(value==1080);
  memcpy(&value,(const char *)body+28,4);assert(value==2048);
  memcpy(&value,(const char *)body+32,4);assert(value==0x80000000);
  memcpy(&value,(const char *)body+36,4);assert(value==2);
  memcpy(&va,(const char *)body+12,8);assert(va==0x200000000ULL);return 0;
 }
 assert(type==0x31&&size==32);if(!reply)return transport_error;
 unsigned char frame[36]={0};uint32_t number,index;uint64_t argument;
 memcpy(&number,(const char *)body+4,4);memcpy(&index,(const char *)body+8,4);
 memcpy(&argument,(const char *)body+16,8);
 memcpy(frame+16,&ctx,4);memcpy(frame+20,&number,4);memcpy(frame+24,&index,4);memcpy(frame+28,&argument,8);
 if(wrong)frame[20]^=1;
 receive(arg,frame,35);receive(arg,frame,36);if(duplicate)receive(arg,frame,36);return 0;
}
int main(void) {
 struct sce_proc a={1,17,9},b={1,18,9};struct proc pa={&a},pb={&b};struct thread ta={&pa},tb={&pb};
 struct orbis_graphics_file file={0};struct orbis_graphics_port *p=&file.port[1];
 attached=false;assert(!orbis_dce_live_open(&file,&ta,1)&&p->live==NULL&&posts==0);attached=true;
 assert(!orbis_dce_live_open(&file,&ta,1)&&a.refs==2&&schedules==1);
 p->open=true;
 uint32_t attr[12]={2,0,0,0x80000000,2,2048,1920,1080,0,0,0,0};
 memcpy(p->attribute_data[0],attr,48);
 struct orbis_dce_buffer buffer={.index=0,.attribute=0,.address=0x200000000ULL};
 assert(!orbis_dce_register(p,&ta,&buffer)&&sends==1);
 p->labels=true;p->label_base=0x12340;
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
 orbis_dce_destroy(&file);assert(p->live==NULL&&a.refs==1&&drains==1);
 assert(!orbis_dce_live_open(&file,&tb,1));f.index=UINT32_MAX;f.argument=5;
 assert(!orbis_dce_flip(p,&tb,&f)&&posted==&b);
 reply=false;transport_error=ENXIO;before=posts;
 assert(orbis_dce_flip(p,&tb,&f)==ENXIO&&p->pending==0&&!p->live->active);
 assert(posts==before+1&&posted==&b&&filter==-20&&ident==0);
 now=p->live->next;dce_vblank(p->live);assert(posts==before+1);
 orbis_dce_destroy(&file);assert(b.refs==1);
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
