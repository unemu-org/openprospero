"""Exercise both probe threads with raw-call doubles only; never run a payload.

No Sony binary or probe syscall number is executed. A local pthread models
scePthreadCreate/Join; a condition variable transports only our fake exchanges.
The production IPMI copy behavior is tested separately in test_ipmi.py.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

SOURCE = Path(__file__).resolve().parents[1] / 's27_ipmi_output_extent.c'
RUNTIME = Path(os.environ.get('PS4ABI_CONSOLE_RUN',
    Path.home() / 'src/orbis-ports/ps4-abi-console-run')) / 'abi-core/runtime'

DOUBLES = r'''
#include <stdio.h>
#include <stdlib.h>
#include <stdarg.h>
#include <string.h>
#include <assert.h>
#include <pthread.h>
#include <time.h>
static int calls, receives, replies, joins, creates, polls, server_dead;
static int server_created, session_created, server_destroyed, session_destroyed, client_destroyed;
static pthread_t worker;
static struct context *active_context;
static pthread_mutex_t mutex=PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed=PTHREAD_COND_INITIALIZER;
static unsigned request, delivered, answered;
static unsigned cleanup_pauses;
static int worker_waiting, release_worker, delayed_finished;
static void *client_args;
static unsigned char *receive_payload;
static int mode(const char *s) { const char *m=getenv("CASE");return m && !strcmp(m,s); }
static int delayed_thread(void) {
    return mode("never_ready") || mode("never_done") || mode("delayed_ready") ||
        mode("delayed_done") || mode("late_done");
}
static int failing_step(void) {
    const char *m=getenv("CASE");return m && !strncmp(m,"server_fail_",12)?atoi(m+12):0;
}
void ps4abi_record(const char *tag,const char *fmt,...) {
    assert(!strcmp(tag,"s27extent"));va_list ap;va_start(ap,fmt);vprintf(fmt,ap);puts("");va_end(ap);
}
static int version(void *p) { assert(q(p,0)==40);put32(p,36,0x11008001);return mode("runtime_error"); }
static int pause_us(W us) {
    assert(us==PAUSE_US);
    if(delayed_thread()) {
        /* Advance virtual time deterministically while a real worker waits. */
        assert(!pthread_mutex_lock(&mutex));
        if(LOAD(active_context->stop)) {
            cleanup_pauses++;
            unsigned delay=mode("late_done")?WAIT_ATTEMPTS+5:WAIT_ATTEMPTS/2;
            if(!mode("never_ready") && !mode("never_done") && cleanup_pauses==delay) {
                release_worker=1;assert(!pthread_cond_broadcast(&changed));
                while(!delayed_finished)assert(!pthread_cond_wait(&changed,&mutex));
            }
        }
        assert(!pthread_mutex_unlock(&mutex));return 0;
    }
    struct timespec t={0,1000000}; /* Shorten polling only in this host model. */
    return nanosleep(&t,0);
}
static void *delayed_server(void *arg) {
    struct context *c=arg;
    assert(!pthread_mutex_lock(&mutex));
    if(!mode("never_ready") && !mode("delayed_ready"))STORE(c->ready,1);
    worker_waiting=1;assert(!pthread_cond_broadcast(&changed));
    while(!release_worker)assert(!pthread_cond_wait(&changed,&mutex));
    assert(LOAD(c->stop));
    /* Access the actual context only when the delayed worker finishes. */
    c->summary.clean=1;STORE(c->done,1);
    delayed_finished=1;assert(!pthread_cond_broadcast(&changed));
    assert(!pthread_mutex_unlock(&mutex));return 0;
}
static int create_thread(void *handle,const void *attr,void *(*fn)(void *),void *arg,const char *name) {
    assert(!attr && fn==server_main && arg && !strcmp(name,"S27ExtentServer"));
    active_context=arg;
    assert(!creates++);
    if(mode("thread_error"))return 11;
    *(Q *)handle=123;
    if(delayed_thread()) {
        assert(!pthread_create(&worker,0,delayed_server,arg));
        assert(!pthread_mutex_lock(&mutex));
        while(!worker_waiting)assert(!pthread_cond_wait(&changed,&mutex));
        assert(!pthread_mutex_unlock(&mutex));return 0;
    }
    return pthread_create(&worker,0,fn,arg);
}
static int join_thread(Q handle,void **value) {
    assert(handle==123 && !value && LOAD(active_context->done) && !joins++);
    assert(!mode("never_ready") && !mode("never_done"));
    assert(!pthread_join(worker,0));return mode("join_error")?22:0;
}
ps4abi_fn ps4abi_resolve(const char *name) {
    if(!strcmp(name,"sceKernelGetSystemSwVersion"))return (ps4abi_fn)version;
    if(!strcmp(name,"scePthreadCreate"))return mode("missing_create")?0:(ps4abi_fn)create_thread;
    if(!strcmp(name,"scePthreadJoin"))return mode("missing_join")?0:(ps4abi_fn)join_thread;
    if(!strcmp(name,"sceKernelUsleep"))return mode("missing_sleep")?0:(ps4abi_fn)pause_us;
    abort();
}
/* Called under mutex. The waiting client wakes on either reply or owned teardown. */
static long exchange(unsigned kind,void *args,int *cf) {
    assert(!request);request=kind;delivered=answered=0;client_args=args;
    while(!answered && !server_dead)assert(!pthread_cond_wait(&changed,&mutex));
    request=0;
    if(!answered) {*cf=1;return 54;}return 0;
}
static long model_ipmi(long a,long b,long c,long d,long e,long f,int *cf) {
    assert(e<=48);*(int *)c=0;
    if(a==0 || a==2) {
        Q *args=(void *)d;assert(e==24 && b==-1);
        assert(!strncmp((char *)args[1],"SceOpS27",8) && strlen((char *)args[1])==20);
        assert(q((void *)args[2],0)==(a==0?56:336));
        if(a==0) {
            assert(q((void *)args[2],8)==1024 && q((void *)args[2],16)==1024);
            assert(w((void *)args[2],28)==1 && q((void *)args[2],48)==(Q)active_context->peer.handler.data);
            if(failing_step()==1) {*cf=1;return 22;}
            server_created++;*(int *)c=11;return 0;
        }
        assert(server_created || delayed_thread());
        assert(w((void *)args[2],8)==1 && q((void *)args[2],16)==256 && q((void *)args[2],24)==256);
        if(mode("create_error") || delayed_thread()) {*cf=1;*(int *)c=-17;return 22;}
        if(mode("create_result")) {*(int *)c=-17;return 0;}
        if(mode("create_rax")) {*(int *)c=12;return 27;}
        *(int *)c=12;return 0;
    }
    if(a==4) {
        assert(b==-1 && e==16);Q *args=(void *)d;
        assert(args[0]==(Q)active_context->peer.session.data && q((void *)args[1],0)==16);
        if(failing_step()==3) {*cf=1;return 22;}
        session_created++;*(int *)c=13;return 0;
    }
    if(a==0x400) {
        Q *v=(void *)d;assert(b==12 && e==32 && !v[0] && !v[1]);
        assert(*(int *)v[3]==500000); /* Explicit finite acceptance timeout. */
        *(int *)v[2]=mode("handshake_error")?7:0;*(int *)v[3]=400000;
        if(mode("handshake_guard"))put32((void *)v[2],4,0);
        if(mode("timeout_guard"))put32((void *)v[3],4,0);
        if(mode("connect_error")) {*cf=1;*(int *)c=-23;return 60;}
        if(mode("connect_result")) {*(int *)c=-23;return 0;}
        if(mode("connect_rax"))return 27;
        return exchange(1,(void *)d,cf);
    }
    if(a==0x320) {
        unsigned char *v=(void *)d;calls++;
        assert(b==12 && e==48 && f==0x30022 && w(v,0)==0x30022);
        assert(w(v,4)==1 && w(v,8)==2 && w(v,40)==1);
        Q *in=(void *)q(v,16);assert(in[1]==16 && q((void *)in[0],0)==16 && q((void *)in[0],8)==4);
        struct buffer *out=(void *)q(v,24);assert(out[0].capacity==64 && out[1].capacity==4);
        assert(out[0].actual==0x8899aabbccddeeffUL && out[1].actual==0xffeeddccbbaa9988UL);
        for(unsigned j=0;j<64;j++) {
            unsigned char expected=j<32?(calls>8?0x11+j:0xa5):j<40?0x3e:0xe3;
            assert(((unsigned char *)out[0].data)[j]==expected);
        }
        assert(*(W *)out[1].data==(calls>8?0x5c5c5c5cU:0xa5a5a5a5U));
        return exchange(0x8041,(void *)d,cf);
    }
    if(a==0x201) {
        assert(b==11 && e==32);Q *args=(void *)d;
        /* libSceIpmi +0x1410: max(1024,1024)+0x100 receive envelope. */
        assert(args[1]==1280 && args[3] && *(int *)args[3]==0);
        polls++;
        if(mode("poll_guard"))put32((void *)args[3],4,0);
        if(mode("receive_empty") || mode("receive_eintr") || !request || delivered) {
            *cf=1;return mode("receive_eintr")?4:35;
        }
        unsigned kind=request;delivered=1;receives++;
        if(failing_step()==(kind==1?2:kind==0x8041?5:7)) {*cf=1;return 22;}
        unsigned char *p=(void *)args[0],*ctl=(void *)args[2];
        receive_payload=p;
        for(unsigned j=0;j<1280;j++)assert(p[j]==0xa5);
        memset(p+1024,0x5a,256); /* Exercise the whole enlarged allocation. */
        putq(ctl,0,kind==1?340:kind==0x8041?120:8);
        put32(ctl,8,kind);put32(ctl,12,kind==0x8041?13:12);
        putq(ctl,16,(Q)active_context->peer.handler.data);
        if(kind==1)put32(p,0,mode("wrong_pid")?999:101);
        else if(kind==0x8041) {
            putq(p,0,(Q)active_context->peer.session.data);put32(p,8,101);put32(p,12,0x30022);
            put32(p,16,1);put32(p,20,2);put32(p,24,16);putq(p,28,16);put32(p,36,4);
            put32(p,44,64);put32(p,48,4);
            if(calls>8) {
                struct buffer *out=(void *)q(client_args,24);
                if(mode("inout") || mode("inout_partial")) {
                    copy(p+52,(void *)out[0].data,mode("inout_partial")?16:64);
                    copy(p+116,(void *)out[1].data,mode("inout_partial")?2:4);
                }
                if(mode("inout_zero"))memset(p+52,0,68);
                if(mode("inout_size"))putq(ctl,0,121);
            }
        } else putq(p,0,(Q)active_context->peer.session.data);
        if(mode("receive_guard"))p[1280]=0;
        return 0;
    }
    if(a==0x232) {
        unsigned char *v=(void *)d;assert(b==13 && e==24 && f==(long)COOKIE);
        const unsigned lengths[10]={0,16,32,40,64,64,64,64,64,64};
        const W results[10]={0,0,0,0,0,0xffffffffU,0x80020003U,1,0,0};
        unsigned i=(unsigned)replies++;assert(i<10);
        assert(w(v,0)==results[i] && w(v,4)==2 && w(v,16)==1);
        struct buffer *out=(void *)q(v,8);
        assert(out[0].capacity==64 && out[0].actual==lengths[i]);
        assert(out[1].capacity==4 && out[1].actual==4);
        if(i<8) {
            assert(*(W *)out[1].data==0);
            for(unsigned j=0;j<64;j++)assert(((unsigned char *)out[0].data)[j]==0x40+j);
        } else {
            /* Reply must alias the live receive allocation, with no out0 write. */
            assert(out[0].data==(Q)(receive_payload+52));
            assert(out[1].data==(Q)(receive_payload+116));
            for(unsigned j=0;j<64;j++) {
                unsigned char expected=mode("inout") || (mode("inout_partial") && j<16)?
                    (j<32?0x11+j:j<40?0x3e:0xe3):mode("inout_zero")?0:0xa5;
                assert(receive_payload[52+j]==expected);
            }
            W expected=i==9 || mode("inout_zero")?0:mode("inout")?0x5c5c5c5cU:
                mode("inout_partial")?0xa5a55c5cU:0xa5a5a5a5U;
            assert(w(receive_payload,116)==expected);
        }
        if(failing_step()==6) {*cf=1;return 22;}
        struct buffer *dst=(void *)q(client_args,24);
        unsigned amount=lengths[i];if(mode("clamp") && amount>32)amount=32;
        /* Alternative transport behavior only: retail error-path copy is unknown. */
        if(!mode("negative_no_copy") || !(results[i]&0x80000000U)) {
            copy((void *)dst[0].data,(void *)out[0].data,amount);
            copy((void *)dst[1].data,(void *)out[1].data,4);
        }
        dst[0].actual=lengths[i];dst[1].actual=4;
        put32((void *)q(client_args,32),0,results[i]);
        if(mode("reply_guard"))out[0].actual=99;
        answered=1;assert(!pthread_cond_signal(&changed));return 0;
    }
    if(a==0x212 || a==0x222) {
        assert(b==12 && e==4 && *(int *)d==0);
        if(failing_step()==(a==0x212?4:8)) {*cf=1;return 22;}
        answered=1;assert(!pthread_cond_signal(&changed));return 0;
    }
    if(a==0x310) {
        assert(b==12 && e==8 && *(int *)*(Q *)d==500000);
        if(mode("disconnect_error")) {*cf=1;return 60;}
        *(int *)*(Q *)d=400000;return exchange(3,(void *)d,cf);
    }
    if(a==1) {
        assert(b==11 && server_created && !server_destroyed++);
        server_dead=1;assert(!pthread_cond_signal(&changed));return 0;
    }
    if(a==5) {
        assert(b==13 && session_created && !session_destroyed++);
        if(mode("session_enoent")) {*cf=1;return 2;}
        return 0;
    }
    assert(a==3 && b==12 && !client_destroyed++);return 0;
}
static long raw(long nr,long a,long b,long c,long d,long e,long f,int *cf) {
    *cf=0;
    if(nr==20) {if(mode("pid_error")) {*cf=1;return 3;}return 101;}
    assert(nr==622); /* No process, signal, timer, pipe or wait syscalls. */
    assert(!pthread_mutex_lock(&mutex));
    long result=model_ipmi(a,b,c,d,e,f,cf);
    assert(!pthread_mutex_unlock(&mutex));return result;
}
int main(void) {
    ps4abi_main();
    if(mode("runtime_error") || mode("missing_create") || mode("missing_join") || mode("missing_sleep") || mode("pid_error")) {
        assert(!creates && !server_created && !calls);return 0;
    }
    assert(creates==1);
    if(mode("thread_error")) { assert(!joins && !server_created);return 0; }
    if(mode("never_ready") || mode("never_done")) {
        assert(!joins && !server_created && worker_waiting && !delayed_finished);
        assert(cleanup_pauses==WAIT_ATTEMPTS+30000000/PAUSE_US);
        printf("watchdog hold_us %u\n",(cleanup_pauses-WAIT_ATTEMPTS)*PAUSE_US);return 0;
    }
    assert(joins==1 && server_destroyed==server_created && session_destroyed==session_created);
    if(delayed_thread()) {
        assert(delayed_finished && cleanup_pauses==(mode("late_done")?WAIT_ATTEMPTS+5:WAIT_ATTEMPTS/2));
        printf("delayed completion polls %u joined %d\n",cleanup_pauses,joins);
    }
    if(mode("client") || mode("clamp") || mode("negative_no_copy") || mode("join_error") || mode("session_enoent") ||
        mode("inout") || mode("inout_partial") || mode("inout_zero"))
        assert(calls==CASES && receives==CASES+2 && replies==CASES && client_destroyed==1);
    if(mode("receive_empty") || mode("receive_eintr"))assert(polls==RECEIVE_ATTEMPTS && !session_created);
    return 0;
}
'''


class ExtentCollector(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        source = SOURCE.read_text()
        start = source.index('static long raw(')
        end = source.index('static struct obs call(', start)
        source = (source[:start] +
            'static long raw(long,long,long,long,long,long,long,int *);\n' + source[end:])
        path = Path(cls.tmp.name, 'probe.c')
        path.write_text(source + DOUBLES)
        cls.program = Path(cls.tmp.name, 'probe')
        subprocess.run([shutil.which('clang'), '-std=c11', '-Wall', '-Wextra', '-Werror',
                        '-pthread', '-I', str(RUNTIME), str(path), '-o', str(cls.program)], check=True)

    def execute(self, mode='client'):
        r = subprocess.run([str(self.program)], env=dict(os.environ, CASE=mode),
                           text=True, capture_output=True, timeout=5)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r.stdout

    def test_full_copy_and_each_extent_are_reported(self):
        out = self.execute()
        cases = ((0, 0), (16, 0), (32, 0), (40, 0), (64, 0),
                 (64, 0xffffffff), (64, 0x80020003), (64, 1))
        for seq, (extent, method) in enumerate(cases, 1):
            mask = (1 << extent) - 1
            marker_same, saved_same = int(extent <= 32), int(extent <= 40)
            self.assertRegex(out, rf'(?m)^seq {seq} actual_req {extent} cf 0 errno 0 result32 0x0 method 0x{method:x} actual0 {extent} actual1 4 count 0 changed 0x{mask:x} marker_same {marker_same} saved_same {saved_same} guards 1$')
            self.assertIn(f'server seq {seq} cf 0 errno 0 result32 0x0 guards 1', out)
        self.assertIn('final client_records 10 server_records 10 protocol_ok 1 server_clean 1', out)
        self.assertIn('client_destroy cf 0 errno 0 result32 0x0', out)
        self.assertIn('cleanup server_done 1 joined 1', out)
        self.assertNotIn('INCOMPLETE', out)

    def test_negative_results_can_leave_output_data_untouched(self):
        out = self.execute('negative_no_copy')
        for seq, method in ((6, 0xffffffff), (7, 0x80020003)):
            self.assertRegex(out, rf'(?m)^seq {seq} actual_req 64 cf 0 errno 0 result32 0x0 method 0x{method:x} actual0 64 actual1 4 count 2779096485 changed 0x0 marker_same 1 saved_same 1 guards 1$')
        self.assertRegex(out, r'(?m)^seq 8 actual_req 64 .*method 0x1 actual0 64 actual1 4 count 0 changed 0xffffffffffffffff marker_same 0 saved_same 0 guards 1$')
        self.assertIn('final client_records 10 server_records 10 protocol_ok 1 server_clean 1', out)
        self.assertIn('cleanup server_done 1 joined 1', out)
        self.assertNotIn('INCOMPLETE', out)

    def test_collector_does_not_assume_the_unknown_retail_extent(self):
        out = self.execute('clamp')
        self.assertRegex(out, r'seq 5 actual_req 64 .*actual0 64 .*changed 0xffffffff marker_same 1 saved_same 1 guards 1')

    def test_receive_area_and_aliased_replies_report_each_possible_seed(self):
        # These are transport doubles, not claims about retail copy semantics.
        cases = (
            ('client', 0, 0xffffffffffffffff, 0, 0xf, 0xffffffffffffffff, 0, 0xa5a5a5a5),
            ('inout', 0xffffffffffffffff, 0, 0xf, 0, 0, 1, 0x5c5c5c5c),
            ('inout_partial', 0xffff, 0xffffffffffff0000, 0x3, 0xc,
             0xffffffffffff0000, 0, 0xa5a55c5c),
            ('inout_zero', 0, 0, 0, 0, 0xffffffffffffffff, 0, 0),
        )
        for mode, client0, fill0, client1, fill1, changed, same, count in cases:
            with self.subTest(mode=mode):
                out = self.execute(mode)
                for seq in (9, 10):
                    self.assertRegex(out, rf'(?m)^server_input seq {seq} control_size 120 out0_client 0x{client0:x} out0_fill 0x{fill0:x} out1_client 0x{client1:x} out1_fill 0x{fill1:x}$')
                    self.assertRegex(out, rf'(?m)^seq {seq} actual_req 64 cf 0 errno 0 result32 0x0 method 0x0 actual0 64 actual1 4 count {count if seq == 9 else 0} changed 0x{changed:x} marker_same {same} saved_same {same} guards 1$')
                    self.assertIn(f'server seq {seq} cf 0 errno 0 result32 0x0 guards 1', out)
                self.assertIn('final client_records 10 server_records 10 protocol_ok 1 server_clean 1', out)
                self.assertIn('cleanup server_done 1 joined 1', out)
                self.assertNotIn('INCOMPLETE', out)

    def test_unexpected_control_size_is_recorded_before_protocol_rejection(self):
        out = self.execute('inout_size')
        self.assertIn('server_input seq 9 control_size 121 ', out)
        self.assertIn('INCOMPLETE server receive_method step 5 completed 8 ', out)
        self.assertNotIn('server_input seq 10 ', out)
        self.assertIn('cleanup server_done 1 joined 1', out)

    def test_thread_refuses_a_request_from_another_pid(self):
        out = self.execute('wrong_pid')
        self.assertIn('INCOMPLETE server receive_connect step 2 completed 0', out)
        self.assertNotIn('seq 1 actual_req', out)
        self.assertIn('cleanup server_done 1 joined 1', out)

    def test_thread_reports_each_server_step_and_cleans_owned_objects(self):
        steps = ('server_create', 'receive_connect', 'session_create', 'connect_reply',
                 'receive_method', 'method_reply', 'receive_disconnect', 'disconnect_reply')
        for step, name in enumerate(steps, 1):
            with self.subTest(step=step):
                out = self.execute(f'server_fail_{step}')
                self.assertIn(f'INCOMPLETE server {name} step {step} ', out)
                self.assertIn('cleanup server_done 1 joined 1', out)

    def test_main_records_each_early_failure(self):
        cases = {
            'runtime_error': 'INCOMPLETE runtime/11.00/thread gate; no objects',
            'missing_create': 'INCOMPLETE runtime/11.00/thread gate; no objects',
            'missing_join': 'INCOMPLETE runtime/11.00/thread gate; no objects',
            'missing_sleep': 'INCOMPLETE runtime/11.00/thread gate; no objects',
            'pid_error': 'INCOMPLETE runtime getpid cf 1 rax 3',
            'thread_error': 'INCOMPLETE thread_create rc 0xb',
            'create_error': 'INCOMPLETE client_create cf 1 rax 22 result32 0xffffffef',
            'create_result': 'INCOMPLETE client_create cf 0 rax 0 result32 0xffffffef',
            'create_rax': 'INCOMPLETE client_create cf 0 rax 27 result32 0xc',
            'connect_error': 'INCOMPLETE connect_0x400 cf 1 rax 60 result32 0xffffffe9',
            'connect_result': 'INCOMPLETE connect_0x400 cf 0 rax 0 result32 0xffffffe9',
            'connect_rax': 'INCOMPLETE connect_0x400 cf 0 rax 27 result32 0x0',
            'handshake_error': 'handshake 7 handshake_word_ok 1 timeout_word_ok 1',
            'handshake_guard': 'handshake 0 handshake_word_ok 0 timeout_word_ok 1',
            'timeout_guard': 'handshake 0 handshake_word_ok 1 timeout_word_ok 0',
        }
        for mode, line in cases.items():
            with self.subTest(mode=mode):
                out = self.execute(mode)
                self.assertIn(line, out)
                self.assertIn('INCOMPLETE', out)
                self.assertNotIn('seq 1 actual_req', out)

    def test_receive_polling_exhausts_a_fixed_budget(self):
        for mode in ('receive_empty', 'receive_eintr'):
            with self.subTest(mode=mode):
                out = self.execute(mode)
                self.assertIn('INCOMPLETE server receive_connect step 2 completed 0', out)
                self.assertIn('cleanup server_done 1 joined 1', out)

    def test_receive_and_reply_guards_stop_the_exchange(self):
        for mode, step in (('poll_guard', 2), ('receive_guard', 2), ('reply_guard', 6)):
            with self.subTest(mode=mode):
                out = self.execute(mode)
                self.assertRegex(out, rf'INCOMPLETE server \w+ step {step} ')
                self.assertIn('cleanup server_done 1 joined 1', out)

    def test_disconnect_and_join_failures_are_recorded(self):
        out = self.execute('disconnect_error')
        self.assertIn('INCOMPLETE disconnect_0x310 cf 1 rax 60', out)
        out = self.execute('join_error')
        self.assertIn('INCOMPLETE thread_join rc 0x16', out)
        self.assertIn('cleanup server_done 1 joined 0', out)

    def test_unfinished_thread_retains_context_for_the_watchdog(self):
        for mode in ('never_ready', 'never_done'):
            with self.subTest(mode=mode):
                out = self.execute(mode)
                self.assertIn('INCOMPLETE server_thread stuck', out)
                self.assertIn('watchdog hold_us 30000000', out)
                self.assertNotIn('cleanup server_done', out)
        self.assertIn('INCOMPLETE server_ready attempts 100', self.execute('never_ready'))

    def test_delayed_worker_finishes_before_context_is_released(self):
        for mode, polls in (('delayed_ready', 50), ('delayed_done', 50), ('late_done', 105)):
            with self.subTest(mode=mode):
                out = self.execute(mode)
                self.assertIn(f'delayed completion polls {polls} joined 1', out)
                self.assertIn('cleanup server_done 1 joined 1', out)
                if mode == 'late_done':
                    self.assertIn('INCOMPLETE server_thread stuck', out)
                else:
                    self.assertNotIn('INCOMPLETE server_thread stuck', out)

    def test_session_enoent_after_disconnect_is_allowed(self):
        out = self.execute('session_enoent')
        self.assertIn('protocol_ok 1 server_clean 1', out)

    def test_source_has_only_owned_ipmi_and_getpid_raw_calls(self):
        source = SOURCE.read_text()
        self.assertEqual(re.findall(r'\braw\((\d+),', source), ['622', '20'])
        self.assertNotRegex(source, r'\b(fork|pipe|wait4|kill|setitimer|sigaction)\s*\(')
        self.assertIn('ps4abi_resolve("scePthreadCreate")', source)
        self.assertIn('ps4abi_resolve("scePthreadJoin")', source)


if __name__ == '__main__':
    unittest.main()
