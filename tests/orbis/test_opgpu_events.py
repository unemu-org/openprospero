"""Execute production transport RX and GC event callback with host primitives.

This supplements the real-vhost guest probe with deterministic duplicate,
late-frame, reset-epoch, context-owner and completion/error ordering cases.
"""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]


def function(path, name, next_marker):
    source = path.read_text()
    start = source.index('static void\n' + name)
    return source[start:source.index(next_marker, start)]


def program():
    header = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.h').read_text()
    wire = header[header.index('struct opgpu_header {'):header.index('/* Optional-device')]
    transfer = header[header.index('struct opgpu_transfer {'):header.index('typedef void')]
    driver = (REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.c').read_text()
    records = driver[driver.index('#define OPGPU_NRX'):driver.index('struct opgpu_softc {')]
    rx = function(REPO / 'kernel/sys/dev/virtio/opgpu/opgpu.c', 'opgpu_receive(',
                  '/* Take every reply')
    callback = function(REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c', 'gc_event(', 'static int\ngc_send(')
    gc = (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
    result = gc[gc.index('static int\ngc_submit_result('):gc.index('static int\ngc_send(')]
    target = gc[gc.index('struct gc_target {'):gc.index('/* S01 admits')]
    sender = gc[gc.index('static int\ngc_transfer_owned('):gc.index('/* GPU-W and CPU-writable')]
    return r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <inttypes.h>
#include <stddef.h>
#include <string.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/time.h>
#define __packed __attribute__((packed))
#define OPGPU_FRAME_MAX 4096
#define MAX(a,b) ((a)>(b)?(a):(b))
#define OPGPU_MAGIC 0x5047504f
#define atomic_load_acq_int(p) (*(p))
#define atomic_thread_fence_acq() ((void)0)
struct sce_proc {int image;unsigned gpu_retired;};
struct proc {void *p_sysent;struct sce_proc *p_emuldata;};


static struct sce_proc *posted;
static uint64_t posted_data,posted_ident;
static int posts, flips;
static void flip_callback(void *arg,const void *frame,size_t size) {
 (void)arg;(void)frame;assert(size==36);flips++;
}
static void microuptime(struct timeval *tv){tv->tv_sec=123;tv->tv_usec=456;}
static int sce_event_post_table(struct sce_proc *p,int filter,uint64_t ident,int64_t data){
 assert(filter==-14);posted=p;posted_ident=ident;posted_data=data;posts++;return 1;
}
''' + (REPO / 'graphics/protocol/errors.h').read_text() + wire + transfer + records + r'''
struct opgpu_softc {
 struct opgpu_outstanding outstanding[OPGPU_NLIVE];uint64_t epoch,stale,completion_gen;
 bool event_seen,dead,detaching,resetting;uint32_t event_seq;
};
''' + target + result + callback + rx + r'''
static int opgpu_transfer(struct opgpu_transfer *x);
#define hz 100
static unsigned capacity_pauses;
static struct sce_proc *retire_on_pause;
static void pause(const char *why,int ticks){assert(!strcmp(why,"gcpcredit")&&ticks>0);capacity_pauses++;if(retire_on_pause)retire_on_pause->gpu_retired=1;}
int orbis_gpu_send_owned(struct sce_proc *,uint64_t,uint32_t,uint16_t,const void *,size_t,uint64_t,void (*)(void *,const void *,size_t),void *);
#define malloc(n,t,f) calloc(1,n)
#define free(p,t) free(p)
''' + sender + r'''
#undef malloc
#undef free

static void frame(unsigned char *b,uint16_t type,uint32_t seq,uint32_t ctx,uint64_t id){
 memset(b,0,44);struct opgpu_header h={OPGPU_MAGIC,1,type,type==0x50?28u:type==0x51?12u:16u,seq};
 memcpy(b,&h,16);memcpy(b+16,&ctx,4);memcpy(b+20,&id,8);
 uint32_t width=8,sel=2;memcpy(b+36,&width,4);memcpy(b+40,&sel,4);
}
/* Exercise production request packaging and RX together. The former DCE
 * mock delivered callbacks regardless of wait_flip, hiding the 48-byte bug. */
static const void *expected_body;
static size_t expected_size;
static bool drop_flip_done,retry_published;static unsigned capacity_refusals;
static int opgpu_transfer(struct opgpu_transfer *x) {
 if(capacity_refusals){capacity_refusals--;x->published=retry_published;return EBUSY;}
 const struct opgpu_header *h=x->frame;
 assert(x->epoch==5&&x->ctx==17&&x->submit_id==0);
 assert(x->size==sizeof(*h)+expected_size);
 const char *body=(const char *)x->frame+sizeof(*h);
 assert(memcmp(body,expected_body,expected_size)==0);
 if(h->type!=0x31) {assert(!x->wait_flip);return 0;}
 assert(expected_size==32||expected_size==48);
 assert(x->wait_flip); /* TX acknowledgement must not retire either layout. */
 uint32_t port,index;uint64_t argument;
 memcpy(&port,body+4,4);memcpy(&index,body+8,4);memcpy(&argument,body+16,8);
 assert(x->videoout==port&&x->buffer_index==index&&x->flip_arg==argument);
 struct opgpu_softc sc={.outstanding={{.transfer=x,.published=true}},.epoch=5};
 int before=flips;
 if(drop_flip_done) return ETIMEDOUT;
 unsigned char b[44];frame(b,0x52,1,17,0);
 struct opgpu_header *reply=(void *)b;reply->length=20;
 memcpy(b+20,&port,4);memcpy(b+24,&index,4);memcpy(b+28,&argument,8);
 opgpu_receive(&sc,b,35);assert(!sc.outstanding[0].completed&&flips==before);
 /* An unrelated buffer cannot satisfy the retained waiter. */
 uint32_t other=index^1;memcpy(b+24,&other,4);
 opgpu_receive(&sc,b,36);assert(!sc.outstanding[0].completed&&flips==before);
 reply->seq++;memcpy(b+24,&index,4);
 opgpu_receive(&sc,b,36);assert(sc.outstanding[0].completed&&flips==before+1);
 opgpu_receive(&sc,b,36);assert(flips==before+1);
 x->present=true;
 return 0;
}
static void check_flip_send_layouts(void) {
 /* Identical 36-byte completions for legacy, labeled, blank, plain and
  * submit-dependent FLIPs, including slot 15 and full-width arguments. */
 for(unsigned labeled=0;labeled<2;labeled++) for(unsigned scenario=0;scenario<3;scenario++) {
  struct {
   uint32_t ctx,port,index,mode;uint64_t argument,submit,base;
   uint32_t slots,reserved;
  } body={17,scenario,scenario==2?UINT32_MAX:scenario==1?15U:0U,3,
          UINT64_MAX-scenario,scenario==1?91U:0U,0x2100040a0ULL,16,0};
  expected_body=&body;expected_size=labeled?48:32;
  int before=flips;
  assert(!orbis_gpu_send(5,17,0x31,&body,expected_size,0,flip_callback,NULL));
  assert(flips==before+1);
  drop_flip_done=true;
  assert(orbis_gpu_send(5,17,0x31,&body,expected_size,0,flip_callback,NULL)==ETIMEDOUT);
  assert(flips==before+1);drop_flip_done=false;
 }
 uint32_t policy[5]={17,1,0,0,0};expected_body=policy;expected_size=sizeof(policy);
 assert(!orbis_gpu_send(5,17,0x42,policy,sizeof(policy),0,NULL,NULL));
}
int main(void){
 struct sce_proc a={.image=1},replacement={.image=2};struct proc owner={NULL,&a};(void)owner;
 struct gc_target target={.state=&a,.eop_ident=0x41};
 struct sce_proc retained={0};
 for(unsigned i=0;i<4;i++) {
  static unsigned char payload[48];uint16_t type=i==0?0x20:i==1?0x30:i==2?0x42:0x31;
  expected_body=payload;expected_size=i==0?36:i==1?48:i==2?20:32;
  capacity_refusals=2;unsigned before=capacity_pauses;
  assert(!orbis_gpu_send_owned(&retained,5,17,type,payload,expected_size,0,i==3?flip_callback:NULL,NULL));
  assert(capacity_pauses==before+2&&!capacity_refusals);
  retry_published=true;capacity_refusals=1;
  assert(orbis_gpu_send_owned(&retained,5,17,type,payload,expected_size,0,i==3?flip_callback:NULL,NULL)==EBUSY);
  assert(capacity_pauses==before+2&&!capacity_refusals);retry_published=false;
 }
 capacity_refusals=2;retire_on_pause=&retained;
 assert(orbis_gpu_send_owned(&retained,5,17,0x20,expected_body,expected_size,0,NULL,NULL)==ECANCELED);
 assert(capacity_refusals==1&&retained.gpu_retired);retire_on_pause=NULL;
 struct opgpu_transfer cancelled={.published=true};
 assert(gc_transfer_owned(&retained,&cancelled)==ECANCELED&&!cancelled.published);
 retained.gpu_retired=1;capacity_refusals=2;
 assert(orbis_gpu_send_owned(&retained,5,17,0x20,expected_body,expected_size,0,NULL,NULL)==ECANCELED);
 assert(capacity_refusals==2);capacity_refusals=0;flips=0;
 struct opgpu_transfer x={.ctx=17,.submit_id=91,.epoch=5,.receive=gc_event,.arg=&target};
 struct opgpu_softc sc={.outstanding={{.transfer=&x,.first_seq=50,.published=true}},.epoch=5};unsigned char b[44];
 frame(b,0x50,1,17,0);opgpu_receive(&sc,b,43);assert(posts==0&&sc.completion_gen==0);
 opgpu_receive(&sc,b,44);assert(posts==1&&posted==&a&&sc.completion_gen==1);
 assert(posted_ident==0x41 && posted_data==((123000456ULL<<16)|0x41));
 opgpu_receive(&sc,b,44);assert(posts==1&&sc.stale==1&&sc.completion_gen==1); /* duplicate */
 frame(b,0x50,2,99,0);opgpu_receive(&sc,b,44);assert(posts==1&&sc.completion_gen==1); /* other context */
 frame(b,0x50,3,17,0);uint32_t silent=0;memcpy(b+40,&silent,4);
 opgpu_receive(&sc,b,44);assert(posts==1); /* no interrupt requested */
 frame(b,0x50,4,17,0);owner.p_emuldata=&replacement;a.gpu_retired=1;
 opgpu_receive(&sc,b,44);assert(posts==1); /* exec changed image */
 owner.p_emuldata=&a;a.gpu_retired=0;sc.epoch=6;frame(b,0x50,5,17,0);
 opgpu_receive(&sc,b,44);assert(posts==1); /* old connection */
 sc.epoch=5;sc.outstanding[0].transfer=NULL;frame(b,0x50,6,17,0);
 opgpu_receive(&sc,b,44);assert(posts==1); /* retired/exit */
 sc.outstanding[0].transfer=&x;frame(b,0x51,7,17,90);opgpu_receive(&sc,b,28);assert(!sc.outstanding[0].completed);
 frame(b,0x51,8,17,91);opgpu_receive(&sc,b,28);assert(sc.outstanding[0].completed&&posts==1);
 sc.outstanding[0].completed=false;frame(b,0x5f,49,17,91);uint32_t code=OPGPU_E_BAD_ADDRESS;memcpy(b+28,&code,4);
 opgpu_receive(&sc,b,32);assert(!sc.outstanding[0].completed); /* old request error */
 frame(b,0x5f,50,17,91);memcpy(b+28,&code,4);opgpu_receive(&sc,b,32);
 assert(sc.outstanding[0].completed&&x.error==EFAULT&&posts==1&&target.execution_fault==OPGPU_E_BAD_ADDRESS);
 assert(gc_submit_result(x.error,target.execution_fault)==EFAULT);
 target.execution_fault=0;opgpu_receive(&sc,b,32);
 assert(target.execution_fault==0); /* terminal error is delivered once */
 /* A packet execution fault is admission success, without an EOP/kevent.
  * Later work on the same context completes normally. */
 x.error=0;sc.outstanding[0].completed=false;code=OPGPU_E_BAD_PACKET;memcpy(b+28,&code,4);
 opgpu_receive(&sc,b,32);
 assert(sc.outstanding[0].completed&&x.error==EINVAL&&target.execution_fault==OPGPU_E_BAD_PACKET&&posts==1);
 assert(gc_submit_result(x.error,target.execution_fault)==0);
 assert(gc_submit_result(ETIMEDOUT,OPGPU_E_BAD_PACKET)==ETIMEDOUT);
 assert(gc_submit_result(EIO,OPGPU_E_BAD_PACKET)==EIO);
 assert(gc_submit_result(EFAULT,0)==EFAULT);
 assert(gc_submit_result(EINVAL,0)==EINVAL);
 assert(gc_submit_result(EINVAL,OPGPU_E_BAD_MESSAGE)==EINVAL);
 target.execution_fault=0;x.error=0;sc.outstanding[0].completed=false;
 frame(b,0x5f,50,17,90);memcpy(b+28,&code,4);opgpu_receive(&sc,b,32);
 assert(!sc.outstanding[0].completed&&target.execution_fault==0); /* different submit */
 frame(b,0x5f,50,17,0);memcpy(b+28,&code,4);opgpu_receive(&sc,b,32);
 assert(sc.outstanding[0].completed&&target.execution_fault==0&&gc_submit_result(x.error,0)==EINVAL);
 sc.outstanding[0].completed=false;frame(b,0x5f,50,17,91);code=OPGPU_E_BAD_MESSAGE;memcpy(b+28,&code,4);
 opgpu_receive(&sc,b,32);assert(sc.outstanding[0].completed&&target.execution_fault==0&&x.error==EIO);
 owner.p_emuldata=&replacement;a.gpu_retired=1;sc.outstanding[0].completed=false;code=OPGPU_E_BAD_PACKET;memcpy(b+28,&code,4);
 opgpu_receive(&sc,b,32);assert(sc.outstanding[0].completed&&target.execution_fault==0);
 owner.p_emuldata=&a;a.gpu_retired=0;
 target.execution_fault=0;x.error=0;x.submit_id=92;sc.outstanding[0].completed=false;
 frame(b,0x51,9,17,92);opgpu_receive(&sc,b,28);
 assert(sc.outstanding[0].completed&&x.error==0&&target.execution_fault==0&&posts==1);
 x.submit_id=91;code=OPGPU_E_BAD_ADDRESS;
 /* Every MAP error in a batch belongs to the caller, including seq wrap. */
 x.count=16;x.submit_id=0;sc.outstanding[0].first_seq=UINT32_MAX-7;
 for(unsigned i=0;i<16;i++) {
  x.error=0;sc.outstanding[0].completed=false;frame(b,0x5f,sc.outstanding[0].first_seq+i,17,0);
  memcpy(b+28,&code,4);opgpu_receive(&sc,b,32);
  assert(sc.outstanding[0].completed&&x.error==EFAULT);
  assert(target.execution_fault==0); /* MAP failures never become admitted submits */
 }
 x.error=0;sc.outstanding[0].completed=false;frame(b,0x5f,sc.outstanding[0].first_seq+16,17,0);
 memcpy(b+28,&code,4);opgpu_receive(&sc,b,32);assert(!sc.outstanding[0].completed&&x.error==0);
 x.count=0;x.submit_id=91;
 sc.outstanding[0].completed=false;sc.event_seen=true;sc.event_seq=UINT32_MAX;
 frame(b,0x50,0,17,0);opgpu_receive(&sc,b,44);assert(posts==2);
 frame(b,0x50,UINT32_MAX,17,0);opgpu_receive(&sc,b,44);assert(posts==2);
 /* FLIP_DONE is exactly 36 bytes; match tuple and complete once. */
 x.submit_id=0;x.wait_flip=true;x.videoout=1;x.buffer_index=UINT32_MAX;x.flip_arg=UINT64_MAX;
 x.receive=flip_callback;sc.outstanding[0].completed=false;sc.event_seen=false;
 frame(b,0x52,10,17,0);struct opgpu_header *h=(void *)b;h->length=20;
 uint32_t port=2,index=UINT32_MAX;uint64_t argument=UINT64_MAX;
 memcpy(b+20,&port,4);memcpy(b+24,&index,4);memcpy(b+28,&argument,8);
 opgpu_receive(&sc,b,35);assert(!sc.outstanding[0].completed&&flips==0);
 opgpu_receive(&sc,b,36);assert(!sc.outstanding[0].completed&&flips==0); /* other port */
 h->seq=11;port=1;memcpy(b+20,&port,4);argument=0;memcpy(b+28,&argument,8);
 opgpu_receive(&sc,b,36);assert(!sc.outstanding[0].completed&&flips==0); /* wrong argument */
 h->seq=12;argument=UINT64_MAX;memcpy(b+28,&argument,8);
 opgpu_receive(&sc,b,36);assert(sc.outstanding[0].completed&&flips==1);
 opgpu_receive(&sc,b,36);assert(flips==1);h->seq=13;opgpu_receive(&sc,b,36);assert(flips==1);
 /* All six EOP frames reach the production GC callback, but only the last
  * selector 2 posts the owning process's 0x41 kevent, before completion. */
 x.submit_id=91;x.wait_flip=false;x.receive=gc_event;x.arg=&target;
 sc.outstanding[0].completed=false;sc.event_seen=false;int before=posts;
 for(unsigned i=0;i<6;i++) {
  frame(b,0x50,100+i,17,0);uint32_t selector=i==5?2:0;
  memcpy(b+40,&selector,4);opgpu_receive(&sc,b,44);
  assert(!sc.outstanding[0].completed&&posts==before+(i==5));
 }
 frame(b,0x51,106,17,91);opgpu_receive(&sc,b,28);
 assert(sc.outstanding[0].completed&&posts==before+1&&posted==&a);
 /* The title queue's EOP must reach 0x40, never the compositor's 0x41.
  * Keep the same owner and transport context to exclude PID/profile heuristics. */
 target.eop_ident=0x40;sc.outstanding[0].completed=false;sc.event_seen=false;before=posts;
 frame(b,0x50,107,17,0);opgpu_receive(&sc,b,44);
 assert(posts==before+1 && posted==&a && posted_ident==0x40 &&
  posted_data==((123000456ULL<<16)|0x40) && !sc.outstanding[0].completed);
 opgpu_receive(&sc,b,44);assert(posts==before+1); /* duplicate stays silent */
 frame(b,0x51,108,17,91);opgpu_receive(&sc,b,28);assert(sc.outstanding[0].completed);
 /* Two live contexts retire independently; fresh-sequence terminal duplicates
  * and labels after retirement cannot reach the previous callback. */
 memset(&sc,0,sizeof(sc));sc.epoch=5;
 x.submit_id=91;x.wait_flip=false;x.error=0;
 struct gc_target target2=target;target2.eop_ident=0x41;
 struct opgpu_transfer y=x;y.ctx=18;y.submit_id=92;y.arg=&target2;
 sc.outstanding[0]=(struct opgpu_outstanding){.transfer=&x,.first_seq=70,.published=true};
 sc.outstanding[1]=(struct opgpu_outstanding){.transfer=&y,.first_seq=71,.published=true};
 before=posts;
 frame(b,0x50,1,18,0);opgpu_receive(&sc,b,44);
 assert(posts==before+1&&posted_ident==0x41);
 frame(b,0x51,2,18,91);opgpu_receive(&sc,b,28);
 assert(!sc.outstanding[0].completed&&!sc.outstanding[1].completed);
 frame(b,0x51,3,18,92);opgpu_receive(&sc,b,28);
 assert(!sc.outstanding[0].completed&&sc.outstanding[1].completed);
 frame(b,0x50,4,18,0);opgpu_receive(&sc,b,44);assert(posts==before+1);
 frame(b,0x50,5,17,0);opgpu_receive(&sc,b,44);assert(posts==before+2);
 frame(b,0x5f,71,17,91);memcpy(b+28,&code,4);opgpu_receive(&sc,b,32);
 assert(!sc.outstanding[0].completed); /* request sequence from other context */
 frame(b,0x5f,70,17,92);memcpy(b+28,&code,4);opgpu_receive(&sc,b,32);
 assert(!sc.outstanding[0].completed); /* wrong submit */
 frame(b,0x51,6,17,91);opgpu_receive(&sc,b,28);assert(sc.outstanding[0].completed);
 /* FLIP_DONE routes by context and exact port/index/argument, even when
  * different contexts have identical ports and buffer tuples. Waiting FIFO
  * entries are not executable and cannot consume the published head's event. */
 struct opgpu_transfer flip_a={.ctx=17,.epoch=5,.wait_flip=true,
  .videoout=1,.buffer_index=3,.flip_arg=UINT64_MAX,.receive=flip_callback};
 struct opgpu_transfer flip_b=flip_a;flip_b.ctx=18;
 sc.outstanding[2]=(struct opgpu_outstanding){.transfer=&flip_a,.published=true};
 sc.outstanding[3]=(struct opgpu_outstanding){.transfer=&flip_b,.published=true};
 struct opgpu_transfer queued=flip_a;
 sc.outstanding[4]=(struct opgpu_outstanding){.transfer=&queued};
 int old_flips=flips;
 frame(b,0x52,7,18,0);((struct opgpu_header *)b)->length=20;
 uint32_t fp=1,fi=3;uint64_t fa=UINT64_MAX;
 memcpy(b+20,&fp,4);memcpy(b+24,&fi,4);memcpy(b+28,&fa,8);
 opgpu_receive(&sc,b,36);
 assert(flips==old_flips+1&&sc.outstanding[3].completed&&!sc.outstanding[2].completed);
 ((struct opgpu_header *)b)->seq=8;opgpu_receive(&sc,b,36);assert(flips==old_flips+1);
 ((struct opgpu_header *)b)->seq=9;uint32_t fc=17;memcpy(b+16,&fc,4);fi=4;memcpy(b+24,&fi,4);
 opgpu_receive(&sc,b,36);assert(flips==old_flips+1&&!sc.outstanding[2].completed);
 ((struct opgpu_header *)b)->seq=10;fi=3;memcpy(b+24,&fi,4);opgpu_receive(&sc,b,36);
 assert(flips==old_flips+2&&sc.outstanding[2].completed&&!sc.outstanding[4].completed);
 /* Old connection identity, detach/reset/timeout poison all event routes. */
 for(unsigned state=0;state<4;state++) {
  sc.outstanding[0].completed=false;sc.event_seen=false;
  sc.epoch=state==0?6:5;sc.detaching=state==1;sc.resetting=state==2;sc.dead=state==3;
  frame(b,0x50,7,17,0);opgpu_receive(&sc,b,44);assert(posts==before+2);
  frame(b,0x51,8,17,91);opgpu_receive(&sc,b,28);assert(!sc.outstanding[0].completed);
 }
 check_flip_send_layouts();
 puts("opgpu FLIP send legacy/labeled RX completion PASS");
 puts("opgpu RX duplicate late epoch context callback PASS");return 0;
}
'''


class OpgpuEvents(unittest.TestCase):
    def test_production_rx_and_owner_callback_with_sanitizers(self):
        with tempfile.TemporaryDirectory(prefix='opgpu-rx-') as directory:
            source, exe = Path(directory) / 'test.c', Path(directory) / 'test'
            source.write_text(program())
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=c11', '-Wall', '-Wextra',
                            '-Werror', '-fsanitize=address,undefined', str(source), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('callback PASS', result.stdout)
            self.assertIn('FLIP send legacy/labeled RX completion PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
