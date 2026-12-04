"""Signal adapter checks; SCE_SIGNAL_SYNTAX_ONLY=1 forbids linking/running C.

Supervisor mode also executes the authored C harnesses and builds guest fixtures.
Neither mode boots a VM or uses console artifacts.
"""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import build
import run
from test_xi_skeleton import function, amd64_md

REPO = Path(__file__).resolve().parents[2]
FREEBSD = Path(os.environ.get("FREEBSD_SRC", Path.home() / "src/orbkit-dev/freebsd-src"))
SYNTAX_ONLY = os.environ.get("SCE_SIGNAL_SYNTAX_ONLY") == "1"
SCRATCH = os.environ.get("TMPDIR")


def check_c(cc, source, name, defines=(), *, arch="amd64"):
    md = amd64_md()
    if arch == "arm64":
        md = md.replace("#define SCE_HOST_AMD64 1", "#define SCE_HOST_ARM64 1")
    with tempfile.TemporaryDirectory(dir=SCRATCH) as tmp:
        c = Path(tmp, name + ".c")
        exe = Path(tmp, name)
        c.write_text(md + source)
        command = [cc, "-std=c11", "-Wall", "-Wextra", "-Werror",
                   "-I" + str(REPO / "kernel/sys"), *defines]
        if SYNTAX_ONLY:
            command += ["-fsyntax-only", str(c)]
        else:
            command += ["-fsanitize=address,undefined", str(c), "-o", str(exe)]
        result = subprocess.run(command, capture_output=True, text=True)
        if result.returncode:
            raise AssertionError(result.stderr)
        if not SYNTAX_ONLY:
            result = subprocess.run([str(exe)], capture_output=True, text=True)
            if result.returncode:
                raise AssertionError(result.stdout + result.stderr)



class SignalFrame(unittest.TestCase):
    def test_altstack_wrapper_keeps_native_and_xi_routes(self):
        body = function((REPO / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text(),
                        'orbis_sigaltstack')
        source = '''#include <assert.h>
struct thread { void *td_proc; };
static int sce_xi_translated(void *p) { return p != 0; }
static int sys_sigaltstack(struct thread *td,void *a) {
 assert(!td->td_proc && a==td);return 17;
}
static int sce_xi_sigaltstack(struct thread *td,void *a) {
 assert(td->td_proc && a==td);return 23;
}
''' + body + '''int main(void) {
 struct thread td={0};assert(orbis_sigaltstack(&td,&td)==17);
 td.td_proc=&td;assert(orbis_sigaltstack(&td,&td)==23);return 0;
}'''
        check_c(shutil.which('clang'), source, 'altstack_wrapper')
        fetch = (REPO / 'kernel/sys/compat/sce/sce_xi.c').read_text()
        self.assertNotIn('xi_guest_sigreturn_sysent', fetch)
        self.assertNotIn('xi_guest_sigaltstack_sysent', fetch)
        self.assertIn('orbis_sysent[53].sy_call = orbis_sigaltstack;',
                      (REPO / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text())

    def test_xi_guest_adapter_and_completion(self):
        cc = shutil.which("clang")
        if not cc:
            self.skipTest("host clang unavailable")
        source = r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <string.h>
#include "compat/sce/sce_xi.h"
#define SCE_SIGNAL_XI_ADAPTER 1
#include "compat/sce/sce_signal_context.h"
static const struct sce_signal_xi_policy policy = {
 .maxuser=0x800000000000ULL, .user_flags=0x202, .userchange=0x254dd5,
 .mxcsr_mask=0xffbf, .cs=0x43, .ss=0x3b, .fs=0x13, .gs=0x1b
};
static struct xi_ctx good(void) {
 struct xi_ctx c={.xc_size=sizeof(c),.xc_flags=XI_CTX_FP,
 .xc_rip=0x100020002ULL,.xc_rflags=0x202,.xc_state_kind=XI_STATE_SYSCALL,
 .xc_mc_flags=3,.xc_cs=0x43,.xc_ss=0x3b,.xc_ds=0x3b,.xc_es=0x3b,
 .xc_fs=0x13,.xc_gs=0x1b,.xc_event_seq=9,
 .xc_fsbase=0x12345000,.xc_gsbase=0x23456000};
 for(unsigned i=0;i<16;i++)c.xc_gpr[i]=0x110000000ULL+i*0x100;
 c.xc_gpr[0]=417;c.xc_gpr[1]=c.xc_gpr[10];c.xc_gpr[11]=c.xc_rflags;
 sce_signal_xi_fp_init(&c,0x9fc0,&policy);
 for(unsigned i=0;i<16;i++) {
  c.xc_fx[160+i*16]=i+17;c.xc_ymmh[i*16]=i+65;
 }
 c.xc_fx[32]=0xa7;c.xc_trapno=12;c.xc_err=7;c.xc_fault_addr=0x12340000;
 return c;
}
static void invalid(const struct sce_signal_context *u,const struct xi_ctx *c) {
 struct xi_ctx out,before;memset(&out,0xa5,sizeof(out));before=out;
 assert(sce_signal_xi_in(&out,u,c,&policy)==EINVAL);
 assert(!memcmp(&out,&before,sizeof(out)));
}
int main(void) {
 struct xi_ctx c=good(),out;
 struct sce_signal_context u,bad;
 assert(!sce_signal_xi_validate(&c,&policy));
 sce_signal_xi_out(&u,&c);
 assert(u.len==0x480 && u.fpformat==0x10002 && u.ownedfp==0x20002);
 assert(u.rax==c.xc_gpr[0] && u.rcx==c.xc_gpr[1] && u.rdx==c.xc_gpr[2]);
 assert(u.rbx==c.xc_gpr[3] && u.rsp==c.xc_gpr[4] && u.rbp==c.xc_gpr[5]);
 assert(u.rsi==c.xc_gpr[6] && u.rdi==c.xc_gpr[7]);
 assert(u.r8==c.xc_gpr[8] && u.r9==c.xc_gpr[9] && u.r10==c.xc_gpr[10]);
 assert(u.r11==c.xc_gpr[11] && u.r12==c.xc_gpr[12] && u.r13==c.xc_gpr[13]);
 assert(u.r14==c.xc_gpr[14] && u.r15==c.xc_gpr[15]);
 assert(u.fsbase==c.xc_fsbase && u.gsbase==c.xc_gsbase);
 assert(u.cs==c.xc_cs && u.ss==c.xc_ss && u.fs==c.xc_fs && u.gs==c.xc_gs);
 assert(u.ds==c.xc_ds && u.es==c.xc_es && u.trapno==12 && u.err==7);
 assert(u.addr==c.xc_fault_addr && !memcmp(u.fpstate,c.xc_fx,512));
 assert(!memcmp(u.ymm_hi128,c.xc_ymmh,256));
 u.rip+=0x100;u.rsp-=0x80;u.r13^=0xff;u.rflags|=0x400; /* legal DF */
 u.fsbase+=0x100;u.gsbase+=0x200;u.fpstate[400]^=0xff;u.ymm_hi128[240]^=0xff;
 assert(!sce_signal_xi_in(&out,&u,&c,&policy));
 assert(out.xc_rip==u.rip && out.xc_gpr[4]==u.rsp && out.xc_gpr[13]==u.r13);
 assert(out.xc_rflags==u.rflags && out.xc_fsbase==u.fsbase && out.xc_gsbase==u.gsbase);
 assert(out.xc_fx[400]==u.fpstate[400] && out.xc_ymmh[240]==u.ymm_hi128[240]);
 assert(out.xc_state_kind==XI_STATE_ASYNC && out.xc_event_seq==9 && !out.xc_ret);
#define BAD(field,value) do {bad=u;bad.field=(value);invalid(&bad,&c);} while(0)
 BAD(len,0);BAD(flags,0x10);BAD(cs,0x10043);BAD(ss,0x1003b);
 BAD(cs,0x23); /* unsupported compatibility execution mode */
 BAD(ds,0x53);BAD(fs,0x53);BAD(gs,0x53);
 BAD(rflags,u.rflags^0x3000);BAD(rip,1ULL<<63);BAD(rsp,XI_AMD64_BAND_LO);
 BAD(fsbase,policy.maxuser);BAD(gsbase,policy.maxuser);
 BAD(xstate_bv,0x8000000000000007ULL);BAD(xstate_reserved[0],1);
 BAD(fpformat,0x10001);BAD(ownedfp,0x20003);
#undef BAD
 bad=u;bad.fpformat=0x10000;bad.ownedfp=0xffff;
 assert(!sce_signal_xi_in(&out,&bad,&c,&policy));
 assert(!memcmp(out.xc_fx,c.xc_fx,512) && !memcmp(out.xc_ymmh,c.xc_ymmh,256));
 bad=u;bad.ownedfp=0x20000;
 assert(!sce_signal_xi_in(&out,&bad,&c,&policy));
 uint32_t mx;memcpy(&mx,out.xc_fx+24,4);assert(mx==0x1f80);
 assert(out.xc_fx[0]==0x7f && out.xc_fx[1]==3 && !out.xc_fx[400]);
 assert(!out.xc_ymmh[240]);
 for(unsigned bv=0;bv<8;bv++) {
  bad=u;bad.xstate_bv=bv;memset(bad.fpstate+24,0xff,4);
  assert(!sce_signal_xi_in(&out,&bad,&c,&policy));
  memcpy(&mx,out.xc_fx+24,4);assert(mx==policy.mxcsr_mask);
  if(!(bv&1))assert(!out.xc_fx[32]);
  if(!(bv&2))assert(!out.xc_fx[400]);
  if(!(bv&4))assert(!out.xc_ymmh[240]);
 }
 /* AVX without SSE still restores the supplied legacy MXCSR controls. */
 bad=u;bad.xstate_bv=5;mx=0x9fc0;memcpy(bad.fpstate+24,&mx,4);
 assert(!sce_signal_xi_in(&out,&bad,&c,&policy));
 memcpy(&mx,out.xc_fx+24,4);assert(mx==(0x9fc0 & policy.mxcsr_mask));
 for(unsigned i=160;i<416;i++)assert(!out.xc_fx[i]);
 assert(!memcmp(out.xc_ymmh,bad.ymm_hi128,sizeof(out.xc_ymmh)));
 /* Mandatory current FP, versions/sizes, flags/reserved and mode validation. */
#define INVALID(field,value) do {out=c;out.field=(value); \
 assert(sce_signal_xi_validate(&out,&policy)==EINVAL);} while(0)
 INVALID(xc_size,960);INVALID(xc_flags,0);INVALID(xc_ret,4);
 INVALID(xc_pad0,1);INVALID(xc_reserved,1);INVALID(xc_aux[1],1);
 INVALID(xc_state_kind,4);INVALID(xc_mc_flags,4);INVALID(xc_xstate_bv,8);
#undef INVALID
 /* Native IRET scratch convention survives ordinary and failed calls. */
 out=c;sce_signal_xi_complete(&out,0,123,456,-1);
 assert(out.xc_gpr[0]==123 && out.xc_gpr[2]==456 && !(out.xc_rflags&1));
 assert(out.xc_gpr[1]==c.xc_gpr[10] && out.xc_gpr[11]==c.xc_rflags);
 out=c;sce_signal_xi_complete(&out,EINTR,0,0,-1);
 assert(out.xc_gpr[0]==EINTR && out.xc_gpr[2]==c.xc_gpr[2]);
 assert(out.xc_rip==c.xc_rip && (out.xc_rflags&1) && out.xc_ret==4);
 out=c;sce_signal_xi_complete(&out,-1,0,0,-1);
 assert(out.xc_rip==c.xc_rip-2 && out.xc_ret==12);
 assert(!memcmp(out.xc_gpr,c.xc_gpr,sizeof(c.xc_gpr)));
 assert(!memcmp(out.xc_fx,c.xc_fx,sizeof(c.xc_fx)));
 return 0;
}
'''
        check_c(cc, source, "xi_guest_adapter")

    def test_xi_sigreturn_and_altstack_transactions(self):
        cc = shutil.which("clang")
        if not cc:
            self.skipTest("host clang unavailable")
        body = (REPO / "kernel/sys/compat/sce/sce_xi_signal.c").read_text()
        envelope = function(body, "sce_xi_signal_snapshot")
        body = body[body.index("static struct sce_signal_xi_policy\nxi_guest_policy"):
                    body.index("static int\nxi_sigaction")]
        body = body[:body.index("int\nsce_xi_sig_deliver")] + body[body.index("int\nsce_xi_sigreturn"):]
        shim = r'''
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include "compat/sce/sce_xi.h"
#define SCE_SIGNAL_XI_ADAPTER 1
#include "compat/sce/sce_signal_context.h"
#define PSL_USER 0x202
#define PSL_USERCHANGE 0x254dd5
#define _ucodesel 0x43
#define _udatasel 0x3b
#define _ufssel 0x13
#define _ugssel 0x1b
#define SS_ONSTACK 1
#define SS_DISABLE 4
#define SIG_SETMASK 3
#define KASSERT(c,m) assert(c)
#define SDT_PROBES_ENABLED() 0
#define xi_m3_context(...) ((void)0)
enum { cpu_mxcsr_mask=0x2ffff }; /* host AMD mask, not the XI policy */
typedef uint64_t syscallarg_t;
typedef struct {uint32_t bits[4];} sigset_t;
typedef struct {void *ss_sp;uint64_t ss_size;int ss_flags;} stack_t;
struct sysentvec {uint64_t sv_maxuser,sv_minsigstksz;};
struct proc {struct sysentvec *p_sysent;};
/* Deliberately NO host frame/PCB/TLS/FP fields. */
struct thread {struct proc *td_proc;struct {unsigned code;} td_sa;};
struct sigaltstack_args {const stack_t *ss;stack_t *oss;};
struct sce_xi_signal_event {int unused;};
static struct xi_ctx user,image;
static stack_t stack;
static sigset_t mask;
struct sce_xi_sigstate {bool ready;struct xi_registration reg;};
static void PROC_LOCK(struct proc *p) {assert(p);}
static void PROC_UNLOCK(struct proc *p) {assert(p);}
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) {
 static struct sce_xi_sigstate s;assert(td);s.ready=true;s.reg.xr_ctx=(uintptr_t)&user;return &s;
}
static int input_calls,output_calls,mask_calls,stage_calls,stack_calls,frame_calls;
static int output_fail,ret_fail;
static uint64_t sce_thread_xi_ctx(struct thread *td) {assert(td);return (uintptr_t)&user;}
static int copyin(const void *p,void *out,size_t n) {
 input_calls++;if(!p)return EFAULT;memcpy(out,p,n);return 0;
}
static int copyout(const void *p,void *out,size_t n) {
 output_calls++;if(output_fail || !out)return EFAULT;memcpy(out,p,n);return 0;
}
static int suword32(uint32_t *p,uint32_t n) {if(ret_fail)return -1;*p=n;return 0;}
static int sce_thread_xi_peek(struct thread *td,struct xi_ctx *out) {
 assert(td);*out=image;return 0;
}
static int sce_thread_xi_stage(struct thread *td,const struct xi_ctx *c,bool ready) {
 assert(td && ready);stage_calls++;image=*c;return 0;
}
static int sce_thread_xi_altstack(struct thread *td,const stack_t *ss,stack_t *out) {
 assert(td);if(out)*out=stack;if(ss){stack_calls++;stack=*ss;}return 0;
}
static int kern_sigprocmask(struct thread *td,int how,sigset_t *m,void *o,int f) {
 assert(td && how==SIG_SETMASK && !o && !f);mask=*m;
 mask.bits[0]&=~((1U<<8)|(1U<<16));mask_calls++;return 0;
}
static int sce_xi_guest_va(struct thread *td,uint64_t lo,uint64_t hi) {
 assert(td);return (hi<lo ||
 (lo<XI_AMD64_HOLE_HI && hi>XI_AMD64_HOLE_LO) ||
 (lo<XI_AMD64_BAND_HI && hi>XI_AMD64_BAND_LO))?ENOMEM:0;
}
static int orbis_xi_sendsig(struct thread *td,struct xi_ctx *c,
 const struct sce_xi_signal_event *e,const stack_t *ss) {
 assert(td && c && e && ss);frame_calls++;return 0;
}
'''
        cases = r'''
int main(void) {
 struct sysentvec sv={.sv_maxuser=0x800000000000ULL,.sv_minsigstksz=2048};
 struct proc p={&sv};struct thread td={.td_proc=&p,.td_sa={417}};
 struct sce_signal_xi_policy policy=xi_guest_policy(&td);
 assert(policy.mxcsr_mask==0xffff && policy.mxcsr_mask!=cpu_mxcsr_mask);
 image=(struct xi_ctx){.xc_size=1024,.xc_flags=1,.xc_rip=0x100020002ULL,
 .xc_rflags=0x202,.xc_state_kind=1,.xc_mc_flags=3,.xc_cs=0x43,.xc_ss=0x3b};
 image.xc_gpr[4]=0x12345000;image.xc_gpr[0]=417;
 sce_signal_xi_fp_init(&image,0x9fc0,&policy);user=image;
 struct xi_ctx snapshot;assert(!sce_xi_snapshot(&td,&snapshot,1));
 assert(input_calls==1);user.xc_flags=0;
 assert(sce_xi_snapshot(&td,&snapshot,1)==EINVAL);user=image;
 assert(sce_xi_snapshot(&td,&snapshot,2)==EINVAL);
 struct sce_signal_context uc;sce_signal_xi_out(&uc,&image);
 /* Neither a saved host mask nor its extra control bit survives 417. */
 uint32_t host_mxcsr=0x29fc0,host_mask=cpu_mxcsr_mask;
 memcpy(uc.fpstate+24,&host_mxcsr,4);memcpy(uc.fpstate+28,&host_mask,4);
 uc.rip+=0x100;uc.r13=0x1122334455667788ULL;uc.sigmask[0]=0xffffffff;
 syscallarg_t args[1]={(uintptr_t)&uc};
 int copies=input_calls;
 assert(!sce_xi_sigreturn(&td,args));assert(input_calls==copies+1);
 assert(mask_calls==1 && stage_calls==1 && user.xc_ret==XI_RET_CONTEXT);
 assert(user.xc_aux[1]==XI_SIGRETURN_COMMITTED);
 assert(image.xc_rip==uc.rip && image.xc_gpr[13]==uc.r13);
 uint32_t mx;memcpy(&mx,image.xc_fx+24,4);assert(mx==0x9fc0);
 memcpy(&mx,image.xc_fx+28,4);assert(mx==0xffff);
 assert(!(mask.bits[0] & ((1U<<8)|(1U<<16))));
 struct xi_ctx saved=image;sigset_t savedmask=mask;
 for(unsigned i=0;i<5;i++) {
  struct sce_signal_context bad=uc;
  args[0]=(uintptr_t)&bad;
  if(i==0)args[0]=0;
  if(i==1)bad.len=0;
  if(i==2)bad.cs=0x10043;
  output_fail=(i==3);ret_fail=(i==4);
  assert(sce_xi_sigreturn(&td,args)==(i==0||i>=3?EFAULT:EINVAL));
  assert(mask_calls==1 && stage_calls==1);
  assert(!memcmp(&image,&saved,sizeof(image)) && !memcmp(&mask,&savedmask,sizeof(mask)));
  assert(user.xc_ret==0 || i<3); /* no CONTEXT after failed copy/commit */
  output_fail=ret_fail=0;user=image;user.xc_ret=0;
 }
 stack=(stack_t){.ss_flags=SS_DISABLE};stack_t ss={.ss_sp=(void *)0x20000000,
 .ss_size=8192},old;
 struct sigaltstack_args a={&ss,&old};
 assert(!sce_xi_sigaltstack(&td,&a));assert(old.ss_flags==SS_DISABLE && stack_calls==1);
 image.xc_gpr[4]=0x20001000;a.ss=0;
 assert(!sce_xi_sigaltstack(&td,&a) && old.ss_flags==SS_ONSTACK);
 ss.ss_flags=SS_DISABLE;a.ss=&ss;
 assert(sce_xi_sigaltstack(&td,&a)==EPERM && stack_calls==1);
 image.xc_gpr[4]=0x12345000;ss.ss_flags=8;
 assert(sce_xi_sigaltstack(&td,&a)==EINVAL);
 ss.ss_flags=0;ss.ss_size=1;assert(sce_xi_sigaltstack(&td,&a)==ENOMEM);
 ss.ss_size=8192;ss.ss_sp=(void *)XI_AMD64_BAND_LO;
 assert(sce_xi_sigaltstack(&td,&a)==EINVAL);
 ss.ss_sp=(void *)0x20000000;output_fail=1;
 assert(sce_xi_sigaltstack(&td,&a)==EFAULT && stack_calls==1);output_fail=0;
 ss.ss_flags=SS_DISABLE;assert(!sce_xi_sigaltstack(&td,&a));
 assert(stack.ss_flags==SS_DISABLE && stack_calls==2);
 struct sce_xi_signal_event e={0};
 assert(!sce_xi_signal_frame(&td,&image,&e) && frame_calls==1);
 assert(output_calls>0);return 0;
}
'''
        check_c(cc, shim + envelope + body + cases, "xi_return_transactions")

    def test_xi_frame_trampoline_nesting_and_initial_fp(self):
        cc = shutil.which("clang")
        if not cc:
            self.skipTest("host clang unavailable")
        source = (REPO / "kernel/sys/compat/orbis/orbis_signal.c").read_text()
        frame = source[source.index("struct orbis_sigframe {"):
                       source.index("#if defined(__amd64__)", source.index("struct orbis_sigframe {"))]
        shared = "".join(function(source, name) for name in
                         ("orbis_signal_onstack", "orbis_signal_frame_address", "orbis_signal_frame_payload"))
        translated = function(source, "orbis_xi_sendsig")
        signal = (REPO / "kernel/sys/compat/sce/sce_xi_signal.c").read_text()
        transport = "".join(function(signal, name) for name in (
            "sce_xi_signal_peek", "sce_xi_signal_commit", "sce_xi_signal_snapshot",
            "xi_guest_policy", "sce_xi_snapshot", "sce_xi_publish",
            "sce_xi_signal_frame", "sce_xi_sig_deliver"))
        header = (REPO / "kernel/sys/compat/sce/sce.h").read_text()
        private = header[header.index("struct sce_xi_event {"):
                         header.index("struct sce_xi_sigstate *sce_thread_xi_signal_locked")]
        shim = r'''
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <setjmp.h>
#include <string.h>
#include "compat/sce/sce_xi.h"
#define SCE_PAGE_SIZE 16384UL
#include "compat/sce/sce_xi_trap.h"
#define SCE_SIGNAL_XI_ADAPTER 1
#include "compat/sce/sce_signal_context.h"
#define SDT_PROBE5(...) ((void)0)
#define __aligned(n) __attribute__((aligned(n)))
#define rounddown2(x,n) ((x)&~((n)-1ULL))
#define PROC_LOCK_ASSERT(p,l) assert(p)
#define MA_NOTOWNED 0
#define PSL_USER 0x202
#define PSL_USERCHANGE 0x254dd5
#define PSL_T 0x100
#define PSL_D 0x400
#define TF_HASSEGS 1
#define SA_ONSTACK 1
#define SA_SIGINFO 4
#define SS_ONSTACK 1
#define SS_DISABLE 4
#define SIGILL 4
#define _ucodesel 0x43
#define _udatasel 0x3b
#define _ufssel 0x13
#define _ugssel 0x1b
#define PROC_SIGCODE(p) ((p)->sigcode)
typedef void (*sig_t)(int);
typedef struct {uint32_t bits[4];} sigset_t;
typedef struct {int si_signo,si_errno,si_code,si_pid;uint64_t pad;
 void *si_addr;uint8_t tail[48];} siginfo_t;
typedef struct {siginfo_t ksi_info;int ksi_signo,ksi_code,ksi_trapno;
 void *ksi_addr;} ksiginfo_t;
typedef struct {void *ss_sp;uint64_t ss_size;int ss_flags;} stack_t;
struct sysentvec {uint64_t sv_maxuser;};
struct proc {struct sysentvec *p_sysent;uint64_t sigcode;bool locked;};
struct thread {struct proc *td_proc;struct {unsigned code;} td_sa;}; /* no host machine state */
#include "compat/orbis/orbis_signal.h"
/* Zen 2 exposes a host-only MXCSR bit; XI must keep the engine's mask. */
static const uint32_t cpu_mxcsr_mask=0x2ffff;
static _Alignas(16) unsigned char captured[2048];
static uint64_t written;
static bool fail_copy,has_tls;
static struct xi_ctx user;
static bool output_fail,ret_fail;
static int writes;
#define KASSERT(c,m) assert(c)
#define bzero(p,n) memset((p),0,(n))
#define explicit_bzero(p,n) memset((p),0,(n))
#define ksiginfo_copy(src,dst) (*(dst)=*(src))
typedef uint64_t syscallarg_t;
static int copyin(const void *p,void *out,size_t n) {
 assert(p);memcpy(out,p,n);return 0;
}
static int suword32(uint32_t *p,uint32_t value) {
 if(ret_fail)return -1;*p=value;return 0;
}
uint64_t sce_thread_xi_ctx(struct thread *td) {assert(td);return (uintptr_t)&user;}
static stack_t gueststack={.ss_flags=SS_DISABLE};
int sce_thread_xi_altstack(struct thread *td,const stack_t *ss,stack_t *out) {
 assert(td && !ss && out);*out=gueststack;return 0;
}
static jmp_buf death;
static int copyout(const void *p,void *out,size_t n) {
 writes++;
 if(out==&user) {
  if(output_fail)return EFAULT;assert(n==sizeof(user));memcpy(out,p,n);return 0;
 }
 assert(n<=sizeof(captured));written=(uintptr_t)out;
 if(fail_copy)return EFAULT;memcpy(captured,p,n);return 0;
}
static int sce_xi_guest_va(struct thread *td,uint64_t lo,uint64_t hi) {
 assert(td);return hi<lo?ENOMEM:0;
}
static bool sce_thread_xi_tlsbase(struct thread *td,uint64_t *base) {
 assert(td);*base=0x45678000;return has_tls;
}
static void PROC_LOCK(struct proc *p) {assert(p && !p->locked);p->locked=true;}
static void PROC_UNLOCK(struct proc *p) {assert(p && p->locked);p->locked=false;}
static void sigexit(struct thread *td,int sig) {assert(td && sig==SIGILL);longjmp(death,1);}
'''
        # The accessor has an external declaration in the actual packet header.
        shim = shim.replace("static bool sce_thread_xi_tlsbase", "bool sce_thread_xi_tlsbase")
        queue = r'''
static bool lifecycle_gate;
static bool sce_xi_signal_lifecycle_blocked_locked(struct proc *p) {
 assert(p->locked);return lifecycle_gate;
}
static struct sce_xi_sigstate admission;
static struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *td) {
 assert(td->td_proc->locked);return &admission;
}
'''
        cases = r'''
int main(void) {
 struct sysentvec sv={.sv_maxuser=0x800000000000ULL};struct proc p={&sv,0x100000100,false};
 #if defined(SCE_HOST_ARM64)
 p.sigcode=XI_GUEST_MAXUSER-SCE_PAGE_SIZE+XI_X86_SIGCODE_OFFSET;
#endif
 struct thread td={.td_proc=&p};struct xi_ctx c={.xc_size=1024,.xc_flags=1,
 .xc_rip=0x100003000,.xc_rflags=0x702,.xc_cs=0x43,.xc_ss=0x3b,
 .xc_state_kind=3,.xc_mc_flags=3,.xc_fsbase=0x12345000};
 struct sce_signal_xi_policy policy={.maxuser=sv.sv_maxuser,.user_flags=0x202,
 .userchange=PSL_USERCHANGE,.mxcsr_mask=XI_X86_MXCSR_MASK,.cs=0x43,.ss=0x3b,.fs=0x13,.gs=0x1b};
 assert(policy.mxcsr_mask==0xffff && policy.mxcsr_mask!=cpu_mxcsr_mask);
 c.xc_gpr[4]=0x20010000;c.xc_gpr[13]=0x12345678;
 c.xc_fault_addr=0x76543000; /* distinct from signal-specific si_addr */
 sce_signal_xi_fp_init(&c,0x1f80,&policy);c.xc_fx[400]=0xab;c.xc_ymmh[240]=0xcd;
 struct xi_ctx original=c;
 struct sce_xi_signal_event e={.ksi={.ksi_signo=11,.ksi_code=2,.ksi_trapno=12,
 .ksi_addr=(void *)0x34567000},.catcher=(sig_t)0x100004000,
 .action_flags=SA_SIGINFO,.guest_trap=true,.err=7,.fault_addr=0x76543000,.sequence=1};
 e.returnmask.bits[0]=0x11223344;
 stack_t ss={.ss_flags=SS_DISABLE};
 assert(!orbis_xi_sendsig(&td,&c,&e,&ss));
 const struct orbis_sigframe *sf=(const void *)captured;
 assert(written==((original.xc_gpr[4]-128-sizeof(*sf))&~63ULL));
 assert(sf->handler==e.catcher && c.xc_rip==p.sigcode && c.xc_rip!=(uintptr_t)e.catcher);
 assert(sf->uc.rip==original.xc_rip && sf->uc.r13==original.xc_gpr[13]);
 assert(sf->uc.fpstate[400]==0xab && sf->uc.ymm_hi128[240]==0xcd);
 assert(sf->uc.err==7 && sf->uc.trapno==12 && sf->uc.addr==original.xc_fault_addr);
#if defined(SCE_HOST_ARM64)
 assert(sf->uc.rflags==(original.xc_rflags|0x10000));
 /* A second admission may precede the trampoline's first instruction.
  * Preserve RF until execution; the frame builder must not retire it. */
 assert(c.xc_rflags&0x10000);
#else
 assert(sf->uc.rflags==original.xc_rflags);
#endif
 assert(sf->uc.sigmask[0]==0x11223344 && sf->uc.uc_stack.flags==SS_DISABLE);
 assert(c.xc_gpr[2]==written+offsetof(struct orbis_sigframe,uc));
 assert(c.xc_gpr[6]==written+offsetof(struct orbis_sigframe,si));
 assert(c.xc_gpr[1]==0x34567000 && c.xc_gpr[7]==11);
 assert(!c.xc_fx[400] && !c.xc_ymmh[240] && !(c.xc_rflags&0x500));
 /* Orbis installs its own handler FP state after native fpstate_drop. */
 uint32_t mx;memcpy(&mx,c.xc_fx+24,4);assert(mx==0x9fc0);
 memcpy(&mx,c.xc_fx+28,4);assert(mx==0xffff);
 memcpy(&mx,sf->uc.fpstate+28,4);assert(mx==0xffff);
 assert(c.xc_fsbase==original.xc_fsbase && c.xc_event_seq==1);
 struct xi_ctx first=c;e.sequence=2;e.returnmask.bits[0]=0x55667788;
 assert(!orbis_xi_sendsig(&td,&c,&e,&ss));
 assert(sf->uc.rip==first.xc_rip && sf->uc.rsp==first.xc_gpr[4]);
 memcpy(&mx,sf->uc.fpstate+24,4);assert(mx==0x9fc0);
 memcpy(&mx,c.xc_fx+24,4);assert(mx==0x9fc0);
 assert(sf->uc.sigmask[0]==0x55667788 && c.xc_event_seq==2);
 /* Rejected int 0x41 publishes #GP at the INT instruction. The Sony
  * frame must preserve that RIP for either BUS or SEGV native policy. */
 for(int sig=10;sig<=11;sig++) {
  struct xi_ctx at_int=original;at_int.xc_rip=0x100008000;
  struct sce_xi_signal_event rejected=e;
  rejected.ksi.ksi_signo=sig;rejected.ksi.ksi_trapno=9;
  rejected.ksi.ksi_addr=(void *)(uintptr_t)at_int.xc_rip;
  rejected.err=0x20a;rejected.fault_addr=at_int.xc_rip;
  assert(!orbis_xi_sendsig(&td,&at_int,&rejected,&ss));
  assert(sf->uc.rip==0x100008000 && sf->uc.trapno==9 && sf->uc.err==0x20a);
  assert(sf->uc.addr==sf->uc.rip && at_int.xc_gpr[1]==sf->uc.rip);
 }
 /* Altstack selection and nested reuse preserve the red zone. */
 c=original;ss=(stack_t){.ss_sp=(void *)0x30000000,.ss_size=8192};
 e.action_flags=SA_ONSTACK;e.sequence=3;has_tls=true;
 assert(!orbis_xi_sendsig(&td,&c,&e,&ss));
 assert(written==((0x30002000-sizeof(*sf))&~63ULL));
 assert(sf->uc.uc_stack.flags==0 && !sf->uc.onstack && sf->uc.fsbase==original.xc_fsbase);
 assert(c.xc_fsbase==0x45678000 && c.xc_gpr[6]==2); /* legacy RSI=code */
 first=c;e.sequence=4;assert(!orbis_xi_sendsig(&td,&c,&e,&ss));
 assert(written==((first.xc_gpr[4]-128-sizeof(*sf))&~63ULL));
 assert(sf->uc.uc_stack.flags==SS_ONSTACK && sf->uc.onstack==1);
 #if defined(SCE_HOST_ARM64)
 /* Fault RF belongs only to the saved image; traps and async signals
  * preserve flags, including an RF explicitly present in an input image. */
 for(unsigned t=0;t<3;t++) {
  static const unsigned traps[]={3,10,20};
  c=original;e.ksi.ksi_trapno=traps[t];e.guest_trap=true;e.sequence=5;
  assert(!orbis_xi_sendsig(&td,&c,&e,&ss));
  assert(sf->uc.rflags==original.xc_rflags);
 }
 c=original;e.guest_trap=false;
 assert(!orbis_xi_sendsig(&td,&c,&e,&ss));
 assert(sf->uc.rflags==original.xc_rflags);
 e.guest_trap=true;e.ksi.ksi_trapno=12;
#endif
 c=original;e.sequence=0;assert(orbis_xi_sendsig(&td,&c,&e,&ss)==EINVAL);
 assert(!memcmp(&c,&original,sizeof(c)));
 e.sequence=5;fail_copy=true;
 if(!setjmp(death)) {orbis_xi_sendsig(&td,&c,&e,&ss);assert(0);}
 assert(!memcmp(&c,&original,sizeof(c)));
 fail_copy=false;p.locked=false; /* caught stack-failure path exits with lock */
 /* CTL6 runs K's actual queue helpers and S's actual frame/publication.
  * Two records nest in admission order; dequeue is independent of 417. */
 admission.ready=true;admission.reg.xr_ctx=(uintptr_t)&user;
 admission.head=XI_ADMISSION_LIMIT-1;admission.count=2;
 for(unsigned i=0;i<2;i++) {
  struct sce_xi_event *a=&admission.events[(admission.head+i)%XI_ADMISSION_LIMIT];
  a->ksi=e.ksi;a->action.sa_handler=e.catcher;
  a->action.sa_flags=SA_ONSTACK|SA_SIGINFO;a->sequence=7+i;
  a->guest_trap=(i==0);a->err=5;a->fault_addr=0xabcdef00;
  a->returnmask.bits[0]=0x1111+i;
 }
 gueststack=ss;user=original;syscallarg_t arg[1]={8};
 int oldwrites=writes;
 assert(sce_xi_sig_deliver(&td,arg)==EINVAL && admission.count==2);
 assert(writes==oldwrites && !user.xc_ret);
 arg[0]=0;lifecycle_gate=true;
 assert(sce_xi_sig_deliver(&td,arg)==EBUSY && admission.count==2);
 assert(writes==oldwrites && !user.xc_ret);
 lifecycle_gate=false;assert(!sce_xi_sig_deliver(&td,arg));
 assert(admission.count==1 && admission.head==0 && !p.locked);
 assert(user.xc_ret==XI_RET_CONTEXT && user.xc_event_seq==7);
 assert(sf->uc.rip==original.xc_rip && sf->uc.sigmask[0]==0x1111);
 assert(sf->uc.err==5 && sf->uc.addr==0xabcdef00); /* owned admission, not new image */
 first=user;user.xc_ret=0;arg[0]=8;
 assert(!sce_xi_sig_deliver(&td,arg) && !admission.count);
 assert(user.xc_event_seq==8 && sf->uc.rip==first.xc_rip);
 assert(sf->uc.rsp==first.xc_gpr[4] && sf->uc.sigmask[0]==0x1112);
 user.xc_ret=0;oldwrites=writes;
 assert(sce_xi_sig_deliver(&td,arg)==EINVAL);
 arg[0]=0;assert(!sce_xi_sig_deliver(&td,arg));
 assert(writes==oldwrites && !user.xc_ret);
 /* Missing FP and failed XI publication keep admission ownership.
  * Successful retry consumes it exactly once, with the original mask. */
 admission.head=0;admission.count=1;
 admission.events[0]=(struct sce_xi_event){.ksi=e.ksi,
  .action={.sa_handler=e.catcher,.sa_flags=SA_SIGINFO},.sequence=9};
 admission.events[0].returnmask.bits[0]=0x9999;
 user=original;user.xc_flags=0;
 assert(sce_xi_sig_deliver(&td,arg)==EINVAL && admission.count==1);
 user=original;output_fail=true;
 assert(sce_xi_sig_deliver(&td,arg)==EFAULT && admission.count==1 && !user.xc_ret);
 output_fail=false;ret_fail=true;
 assert(sce_xi_sig_deliver(&td,arg)==EFAULT && admission.count==1 && !user.xc_ret);
 ret_fail=false;user=original;
 assert(!sce_xi_sig_deliver(&td,arg) && !admission.count);
 assert(user.xc_event_seq==9 && sf->uc.sigmask[0]==0x9999);
 return 0;
}
'''
        # The kernel-private queue owns a native action snapshot.
        private = "struct sigaction {sig_t sa_handler;sigset_t sa_mask;int sa_flags;};\n" + private
        for arch in ("amd64", "arm64"):
            with self.subTest(arch=arch):
                check_c(cc, shim + private + queue + frame + shared + translated + transport + cases,
                        "xi_frame_" + arch, arch=arch)

    def test_xi_final_retval_and_sigsuspend_boundary(self):
        cc = shutil.which("clang")
        if not cc:
            self.skipTest("host clang unavailable")
        source = (REPO / "kernel/sys/compat/sce/sce_xi.c").read_text()
        body = source[source.index("void\nsce_xi_set_syscall_retval"):
                      source.index("uint64_t\nsce_xi_guest_rip")]
        native_path = FREEBSD / "sys/kern/kern_sig.c"
        if not native_path.exists():
            self.skipTest("pinned native signal implementation unavailable")
        native = function(native_path.read_text(), "kern_sigsuspend")
        shim = r'''
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include "compat/sce/sce_xi.h"
#define SCE_SIGNAL_XI_ADAPTER 1
#include "compat/sce/sce_signal_context.h"
#undef ERESTART
#define ERESTART -1
#define EJUSTRETURN -2
#define SYS_mmap 1
#define MAP_FIXED 16
#define TDP2_UEXTERR 1
#define LOG_WARNING 1
#define SIGILL 4
#define sigset_t unsigned
#define TDP_OLDMASK 1
#define TDP_NERRNO 2
#define TDA_SIGSUSPEND 1
#define SIG_SETMASK 3
#define SIGPROCMASK_PROC_LOCKED 1
#define PPAUSE 1
#define PCATCH 2
#define PTRACE_SYSCALL 1
#define KASSERT(test,msg) assert(test)
#define trunc_page(n) ((n)&~4095ULL)
#define round_page(n) (((n)+4095)&~4095ULL)
#define PAGE_MASK 4095ULL
#define EXTERROR(e,s) (e)
struct sysent {int unused;};static struct sysent sysent[2];
struct thread;
struct sysentvec {void (*sv_set_syscall_retval)(struct thread *,int);};
struct sigacts {int ps_mtx;};
struct proc {bool locked;int p_pid,p_mtx,p_ptevents;
 struct sysentvec *p_sysent;struct sigacts *p_sigacts;};
struct syscall_args {struct sysent *callp;uint64_t args[6];};
struct trapframe {uint64_t tf_rax, tf_rdi;};
static struct trapframe host_frame;
struct thread {struct proc *td_proc;struct syscall_args td_sa;
 struct trapframe *td_frame;uint64_t td_retval[2];int td_errno,td_pflags,td_pflags2;
 sigset_t td_oldsigmask;uint64_t host_rip;};
static struct xi_ctx entry,published;
static bool active,ready;
static int publications,native_error,leaves,log_calls,phase_returns,native_returns;
static bool sce_xi_exec_replaced(struct thread *td,int error) {
 assert(td);(void)error;return false;
}
static void sce_xi_exec_failed(struct thread *td,int error) {
 assert(td && !td->td_proc->locked);(void)error;
}
#define log(...) ((void)log_calls++)
static bool PROC_LOCKED(struct proc *p) {return p->locked;}
static void PROC_LOCK(struct proc *p) {p->locked=true;}
static bool sce_thread_xi_leave(struct thread *td,struct xi_ctx *c,bool *done) {
 assert(td);leaves++;if(!active)return false;active=false;*c=entry;*done=ready;return true;
}
static int sce_xi_publish(struct thread *td,const struct xi_ctx *c,uint32_t ret) {
 assert(td);publications++;published=*c;published.xc_ret=ret;return 0;
}
static void cpu_set_syscall_retval(struct thread *td,int error) {
 native_returns++;native_error=error;if(error==ERESTART)td->host_rip-=2;
}
static void sce_xi_signal_return(struct thread *td) {
 assert(td && !td->td_proc->locked);assert(native_returns>phase_returns);phase_returns++;
}
static void sigexit(struct thread *td,int sig) {assert(td && sig==SIGILL);assert(0);}
static int kern_munmap(struct thread *td,uint64_t start,uint64_t len) {
 assert(td && start && len);return 0;
}
static int sce_xi_refused(struct thread *td,int error,uint32_t reason) {
 assert(td && reason==XI_REFUSE_BAND_FULL);return error;
}
static void exterr_copyout(struct thread *td) {assert(td);}
static void sigfastblock_fetch(struct thread *td) {assert(!td->td_proc->locked);}
static void kern_sigprocmask(struct thread *td,int how,sigset_t *mask,
 sigset_t *old,int flags) {
 assert(td->td_proc->locked && how==SIG_SETMASK && flags==SIGPROCMASK_PROC_LOCKED);
 assert(mask && old);
}
static void ast_sched(struct thread *td,int ast) {
 assert(td->td_proc->locked && ast==TDA_SIGSUSPEND);
}
static int msleep(void *chan,int *mtx,int pri,const char *name,int timeout) {
 assert(chan && mtx && pri==(PPAUSE|PCATCH) && name && !timeout);return EINTR;
}
static void thread_suspend_check(int flags) {assert(!flags);}
static void mtx_lock(int *mtx) {assert(!*mtx);*mtx=1;}
static void mtx_unlock(int *mtx) {assert(*mtx);*mtx=0;}
static int cursig(struct thread *td) {
 static int pending=1;
 assert(td->td_proc->locked && td->td_proc->p_sigacts->ps_mtx);
 if(pending){pending=0;return 30;}return 0;
}
static int postsig(int sig) {
 /* Native delivery occurs before final completion, with the entry intact. */
 assert(sig==30 && active && publications==2 && native_error==EINTR);return 1;
}
static void PROC_UNLOCK(struct proc *p) {assert(p->locked);p->locked=false;}
'''
        cases = r'''
int main(void) {
 struct sigacts ps={0};struct sysentvec sv={sce_xi_set_syscall_retval};
 struct proc p={.p_pid=1,.p_sysent=&sv,.p_sigacts=&ps};
 struct thread td={.td_proc=&p,.td_frame=&host_frame,.host_rip=0x700001002};
 entry=(struct xi_ctx){.xc_size=1024,.xc_flags=1,.xc_rip=0x100020002,
 .xc_rflags=0x202,.xc_state_kind=1};
 entry.xc_gpr[0]=240;entry.xc_gpr[2]=0xabcd;entry.xc_gpr[10]=0x1234;
 entry.xc_gpr[1]=entry.xc_gpr[10];entry.xc_gpr[11]=entry.xc_rflags;
 active=true;td.td_retval[0]=77;td.td_retval[1]=88;
 sce_xi_set_syscall_retval(&td,0);
 assert(publications==1 && published.xc_ret==4 && published.xc_gpr[0]==77);
 assert(phase_returns==1);
 assert(published.xc_gpr[2]==88 && native_error==0 && td.host_rip==0x700001002);
 active=true;sce_xi_set_syscall_retval(&td,ERESTART);
 assert(publications==2 && published.xc_ret==12 && published.xc_rip==entry.xc_rip-2);
 assert(!memcmp(published.xc_gpr,entry.xc_gpr,sizeof(entry.xc_gpr)));
 assert(native_error==0 && td.host_rip==0x700001002);
 /* Execute pinned kern_sigsuspend, including its locked intermediate hook
  * and final EJUSTRETURN/TDP_NERRNO, rather than injecting final EINTR. */
 entry.xc_gpr[0]=341;struct xi_ctx saved_entry=entry;
 active=true;int oldleaves=leaves;
 int error=kern_sigsuspend(&td,0);
 assert(error==EJUSTRETURN && td.td_errno==EINTR && (td.td_pflags&TDP_NERRNO));
 assert(!p.locked && active && leaves==oldleaves && publications==2 && native_error==EINTR);
 assert(!memcmp(&entry,&saved_entry,sizeof(entry)));
 assert(phase_returns==2);
 /* subr_syscall.c preserves td_errno when clearing TDP_NERRNO. */
 if(td.td_pflags&TDP_NERRNO)td.td_pflags&=~TDP_NERRNO;else td.td_errno=error;
 sce_xi_set_syscall_retval(&td,error);
 assert(!active && publications==3 && published.xc_gpr[0]==EINTR);
 assert(phase_returns==3);
 assert(published.xc_gpr[2]==entry.xc_gpr[2] && published.xc_rip==entry.xc_rip);
 assert((published.xc_rflags&1) && published.xc_ret==XI_RET_CONTEXT && native_error==0);
 assert(td.host_rip==0x700001002);
 /* Already-published guest417 wins over ordinary host retval fixups. */
 active=ready=true;struct xi_ctx saved=published;
 sce_xi_set_syscall_retval(&td,0);
 assert(publications==3 && !memcmp(&published,&saved,sizeof(saved)));
 assert(phase_returns==4);
 assert(native_error==0 && td.host_rip==0x700001002);
 /* A native host wait retains native restart semantics. */
 ready=false;sce_xi_set_syscall_retval(&td,ERESTART);
 assert(native_error==ERESTART && td.host_rip==0x700001000 && publications==3);
 assert(!log_calls && phase_returns==5);
 /* Other EJUSTRETURN results cannot implicitly restore a host frame. */
 active=true;td.td_errno=EJUSTRETURN;sce_xi_set_syscall_retval(&td,EJUSTRETURN);
 assert(publications==4 && published.xc_gpr[0]==EINVAL && (published.xc_rflags&1));
 assert(native_error==0 && phase_returns==6);return 0;
}
'''
        check_c(cc, shim + body + native + cases, "xi_retval_boundary")

    def test_adapter_against_pinned_native_layout(self):
        native = FREEBSD / "sys/x86/include/ucontext.h"
        if not native.exists():
            self.skipTest("pinned native context header unavailable")
        cc = shutil.which("clang")
        if not cc:
            self.skipTest("host clang unavailable")
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <string.h>
#define __amd64__ 1
#define __register_t uint64_t
#define __uint32_t uint32_t
#define __uint16_t uint16_t
#define __aligned(n) __attribute__((aligned(n)))
#include NATIVE_CONTEXT
#define SCE_SIGNAL_CONTEXT_ADAPTER_TEST 1
#include "compat/sce/sce_signal_context.h"
_Static_assert(sizeof(mcontext_t)==0x320,"native size");
_Static_assert(sizeof(struct sce_signal_context)==0x500,"Sony size");
_Static_assert(__builtin_offsetof(struct sce_signal_context, onstack)==0x40,"prefix");
_Static_assert(__builtin_offsetof(struct sce_signal_context, rip)==0xe0,"RIP");
_Static_assert(__builtin_offsetof(struct sce_signal_context, rsp)==0xf8,"RSP");
_Static_assert(__builtin_offsetof(struct sce_signal_context, len)==0x108,"len");
_Static_assert(__builtin_offsetof(struct sce_signal_context, fpformat)==0x110,"FP format");
_Static_assert(__builtin_offsetof(struct sce_signal_context, ownedfp)==0x118,"FP owner");
_Static_assert(__builtin_offsetof(struct sce_signal_context, fpstate)==0x140,"XSAVE");
_Static_assert(__builtin_offsetof(struct sce_signal_context, ymm_hi128[240])==0x470,"YMM15 high");
_Static_assert(__builtin_offsetof(struct sce_signal_context, fsbase)==0x480,"fsbase");
_Static_assert(__builtin_offsetof(struct sce_signal_context, uc_stack.flags)==0x4d8,"stack flags");
static void zero(const void *p, unsigned n) {
 const unsigned char *c=p;for(unsigned i=0;i<n;i++)assert(!c[i]);
}
int main(void) {
 /* No XSAVE, header-only XSAVE, AVX, and a larger host (e.g. AVX-512). */
 const unsigned sizes[]={0,64,320,2048};
 for(unsigned seed=0;seed<256;seed++)for(unsigned j=0;j<4;j++) {
  mcontext_t in,out;struct sce_signal_context uc;
  unsigned char ext[2048];
  for(unsigned i=0;i<sizeof(ext);i++)ext[i]=(unsigned char)(i^seed);
  uint64_t bv=0x2e7;memcpy(ext,&bv,8);
  memset(&in,0,sizeof(in));
  unsigned char *p=(void *)&in;
  for(unsigned i=0;i<SCE_MC_REG_SIZE;i++)p[i]=(unsigned char)(i^seed);
  for(unsigned i=0;i<512;i++)((unsigned char *)in.mc_fpstate)[i]=(unsigned char)(i+seed);
  in.mc_len=sizeof(in);in.mc_flags=_MC_HASSEGS|(sizes[j]?_MC_HASFPXSTATE:0);
  in.mc_fpformat=_MC_FPFMT_XMM;
  in.mc_ownedfp=seed&1?_MC_FPOWNED_FPU:_MC_FPOWNED_PCB;
  in.mc_fsbase=0x12340000+seed;in.mc_gsbase=0x56780000+seed;
  /* Poison native pointers: neither direction may publish/use them. */
  in.mc_xfpustate=0xdeadbeef;in.mc_xfpustate_len=sizes[j];
  memset(&uc,0xa5,sizeof(uc));
  sce_signal_context_out(&uc,&in,sizes[j]?(const char *)ext:0,sizes[j]);
  assert(uc.rip==in.mc_rip && uc.rsp==in.mc_rsp && uc.len==0x480);
  assert(uc.flags==_MC_HASSEGS && uc.fpformat==(uint64_t)in.mc_fpformat);
  assert(uc.ownedfp==(uint64_t)in.mc_ownedfp);
  assert(!memcmp(uc.fpstate,in.mc_fpstate,512));
  zero(uc.sigmask,sizeof(uc.sigmask));zero(uc.prefix,sizeof(uc.prefix));
  zero(uc.unknown,sizeof(uc.unknown));zero(uc.spare,sizeof(uc.spare));
  zero(&uc.uc_link,0x40);zero(uc.xstate_reserved,sizeof(uc.xstate_reserved));
  assert(uc.fsbase==in.mc_fsbase && uc.gsbase==in.mc_gsbase);
  assert(uc.xstate_bv==(sizes[j]?7:0));
  if(sizes[j]>=320)assert(!memcmp(uc.ymm_hi128,ext+64,256));
  else zero(uc.ymm_hi128,256);
  /* Mono-style register and legacy/AVX edits stay inside the copied frame. */
  uc.rip+=0x123;uc.rsp-=0x88;uc.rdi=0xabcd;uc.fpstate[321]^=0xff;
  uc.ymm_hi128[240]^=0xff;
  sce_signal_context_in(&out,&uc);
  in.mc_rip=uc.rip;in.mc_rsp=uc.rsp;in.mc_rdi=uc.rdi;
  ((unsigned char *)in.mc_fpstate)[321]^=0xff;
  in.mc_flags=_MC_HASSEGS;in.mc_xfpustate=0;in.mc_xfpustate_len=0;
  assert(!memcmp(&out,&in,sizeof(in)));
 }
 return 0;
}
'''
        check_c(cc, source, "layout", ['-DNATIVE_CONTEXT="' + str(native) + '"'])

    def test_actual_sigreturn_preflight_and_restore(self):
        native = FREEBSD / "sys/x86/include/ucontext.h"
        frame = FREEBSD / "sys/x86/include/frame.h"
        cc = shutil.which("clang")
        if not cc or not native.exists():
            self.skipTest("native headers/host compiler unavailable")
        # Compile the actual syscall body. Native set_fpcontext is a controlled
        # boundary: test preflight before it and error propagation after it,
        # without pretending to emulate its hardware FPU implementation.
        body = (REPO / "kernel/sys/compat/orbis/orbis_signal.c").read_text()
        body = body[body.index("int\nsys_orbis_sigreturn"):]
        shim = r"""
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <string.h>
#define __amd64__ 1
#define __register_t int64_t
#define __uint32_t uint32_t
#define __uint16_t uint16_t
#define __aligned(n) __attribute__((aligned(n)))
#define register_t int64_t
#include NATIVE_CONTEXT
#include NATIVE_FRAME
#include NATIVE_PSL
#define SCE_SIGNAL_CONTEXT_ADAPTER_TEST 1
#include "compat/sce/sce_signal_context.h"
#define EFL_SECURE(ef,oef) ((((ef)^(oef)) & ~PSL_USERCHANGE)==0)
#define CS_SECURE(cs) (((cs)&3)==3)
#define COMPAT_43 1
#define SS_ONSTACK 1
#define SIGBUS 10
#define BUS_OBJERR 3
#define T_PROTFLT 9
#define SIG_SETMASK 3
#define EJUSTRETURN -2
#define SDT_PROBES_ENABLED() 0
#define orbis_signal_m3_return(...) ((void)0)
struct host_mask { uint32_t bits[4]; };
#define sigset_t struct host_mask
struct pcb { uint64_t pcb_fsbase,pcb_gsbase,pcb_tlsbase; };
struct thread { struct trapframe *td_frame;struct pcb *td_pcb;
 struct { unsigned ss_flags; } td_sigstk; void *td_proc; };
static int sce_xi_translated(void *p) { return p != 0; }
static int sce_xi_sigreturn(struct thread *td,void *a) {
 (void)td;(void)a;return 1234;
}
struct orbis_sigreturn_args { const void *context; };
typedef struct {int ksi_signo,ksi_code,ksi_trapno;void *ksi_addr;} ksiginfo_t;
static int called,helper_error,trapped,mask_calls,bases,copyins;
static int use_xsave=1;
static unsigned cpu_max_ext_state_size=832;
struct savefpu { unsigned char bytes[512]; };
#define MIN(a,b) ((a)<(b)?(a):(b))
static unsigned char extension[320];
static size_t extension_len;
static mcontext_t received;
static struct host_mask restored;
static int copyin(const void *p,void *out,size_t n) {
 assert(n==0x500);copyins++;if(!p)return EFAULT;memcpy(out,p,n);return 0;
}
static void ksiginfo_init_trap(ksiginfo_t *k) {memset(k,0,sizeof(*k));}
static void trapsignal(struct thread *td,ksiginfo_t *k) {
 assert(td && k->ksi_signo==SIGBUS && k->ksi_code==BUS_OBJERR &&
  k->ksi_trapno==T_PROTFLT && k->ksi_addr==(void *)td->td_frame->tf_rip);trapped++;
}
static int set_fpcontext(struct thread *td,mcontext_t *mc,char *ext,size_t len) {
 assert(td && !mc->mc_xfpustate && !mc->mc_xfpustate_len);
 assert(len<=sizeof(extension));extension_len=len;
 if(len) { assert(ext);memcpy(extension,ext,len); } else assert(!ext);
 called++;received=*mc;return helper_error;
}
static void update_pcb_bases(struct pcb *p) {assert(p);bases++;}
static void kern_sigprocmask(struct thread *td,int how,struct host_mask *m,void *o,int f) {
 assert(td && how==SIG_SETMASK && !o && !f);restored=*m;mask_calls++;
}
"""
        cases = r"""
static struct trapframe regs;
static struct pcb pcb;
static struct thread td={.td_frame=&regs,.td_pcb=&pcb};
static struct sce_signal_context good;
static int invocations;
static int invoke(struct sce_signal_context *uc) {
 struct orbis_sigreturn_args a={uc};invocations++;return sys_orbis_sigreturn(&td,&a);
}
static void rejected(struct sce_signal_context *uc,int expected,int enters) {
 struct trapframe before=regs;struct pcb p=pcb;int n=called,m=mask_calls,b=bases;
 assert(invoke(uc)==expected);assert(called==n+enters);
 assert(mask_calls==m && bases==b);
 assert(!memcmp(&regs,&before,sizeof(regs)) && !memcmp(&pcb,&p,sizeof(pcb)));
}
int main(void) {
 regs.tf_rflags=0x202;regs.tf_rip=0x12345;
 td.td_proc=&td;
 struct orbis_sigreturn_args xi={0};
 assert(sys_orbis_sigreturn(&td,&xi)==1234 && !copyins && !called && !mask_calls);
 td.td_proc=0;
 good.len=0x480;good.cs=0x43;good.ss=0x3b;good.rflags=0x202;
 good.rip=0x98765;good.rsp=0x12340000;good.flags=1;
 good.sigmask[0]=0x123456;good.onstack=1;
 good.fsbase=0x111111;good.gsbase=0x222222;
 good.fpformat=_MC_FPFMT_XMM;good.ownedfp=_MC_FPOWNED_FPU;
 good.xstate_bv=7;good.ymm_hi128[240]=0xab;good.fpstate[321]=0xcd;
 struct sce_signal_context bad;
 rejected(0,EFAULT,0);
 bad=good;bad.len=0;rejected(&bad,EINVAL,0);
 bad=good;bad.flags=0x80000000U;rejected(&bad,EINVAL,0);
 bad=good;bad.rflags^=0x3000;rejected(&bad,EINVAL,0);
 bad=good;bad.cs=0x10003;rejected(&bad,EINVAL,0);
 bad=good;bad.ss=0x10003;rejected(&bad,EINVAL,0);
 bad=good;bad.cs=0xffffffffffff0003UL;rejected(&bad,EINVAL,0);
 bad=good;bad.ss=0xffffffffffff0003UL;rejected(&bad,EINVAL,0);
 bad=good;bad.cs=8;rejected(&bad,EINVAL,0);assert(trapped==1);
 bad=good;bad.xstate_bv|=1ULL<<9;rejected(&bad,EINVAL,0);
 helper_error=EINVAL;rejected(&good,EINVAL,1);
 helper_error=EFAULT;rejected(&good,EFAULT,1);
 helper_error=0;pcb.pcb_tlsbase=0xabcdef;
 bad=good;bad.flags|=_MC_HASTLSBASE; /* native sigreturn does not set TLS base */
 assert(invoke(&bad)==EJUSTRETURN);
 assert(received.mc_len==sizeof(mcontext_t) && received.mc_flags==bad.flags);
 assert((uint64_t)received.mc_fpformat==good.fpformat);
 assert((uint64_t)received.mc_ownedfp==good.ownedfp);
 assert(((unsigned char *)received.mc_fpstate)[321]==0xcd);
 assert(extension_len==320 && extension[304]==0xab);
 uint64_t bv;memcpy(&bv,extension,8);assert(bv==7);
 assert((uint64_t)regs.tf_rip==good.rip && (uint64_t)regs.tf_rsp==good.rsp && regs.tf_cs==good.cs);
 assert((uint64_t)regs.tf_rflags==good.rflags && regs.tf_ss==good.ss);
 assert(pcb.pcb_fsbase==good.fsbase && pcb.pcb_gsbase==good.gsbase && pcb.pcb_tlsbase==0xabcdef);
 assert(mask_calls==1 && bases==1 && restored.bits[0]==good.sigmask[0]);
 assert(td.td_sigstk.ss_flags&SS_ONSTACK);
 good.onstack=0;assert(invoke(&good)==EJUSTRETURN);assert(!td.td_sigstk.ss_flags);
 /* Every invocation performs exactly one copyin, always of the whole uc.
  * Larger hosts get the short inline extension; smaller hosts get their size. */
 cpu_max_ext_state_size=4096;assert(invoke(&good)==EJUSTRETURN);assert(extension_len==320);
 cpu_max_ext_state_size=576;good.xstate_bv=3;
 assert(invoke(&good)==EJUSTRETURN);assert(extension_len==64);
 use_xsave=0;cpu_max_ext_state_size=512;
 assert(invoke(&good)==EJUSTRETURN);assert(!extension_len);
 assert(received.mc_fpformat==_MC_FPFMT_XMM);
 use_xsave=1;assert(invoke(&good)==EJUSTRETURN);assert(!extension_len);
 assert(copyins==invocations);
 return 0;
}
"""
        check_c(cc, shim + body + cases, "sigreturn", [
            '-DNATIVE_CONTEXT="' + str(native) + '"',
            '-DNATIVE_FRAME="' + str(frame) + '"',
            '-DNATIVE_PSL="' + str(FREEBSD / "sys/x86/include/psl.h") + '"'])

    @unittest.skipIf(SYNTAX_ONLY, "syntax-only worker: guest builds belong to supervisor")
    def test_guest_builds_raw_and_real_runtime_paths(self):
        try:
            llvm = build.llvm_bin()
        except SystemExit as error:
            self.skipTest(str(error))
        with tempfile.TemporaryDirectory() as tmp:
            build.build_image(llvm + "/clang", llvm + "/ld.lld", "signal_frame",
                              [str(REPO / "tests/orbis/images/sce_crt.S"),
                               str(REPO / "tests/orbis/images/signal_frame.c")], tmp)
            sdk = Path(os.environ.get("ORBSDK", Path.home() / "src/orbis-ports/orbsdk"))
            if not (sdk / "build/sysroot/usr/lib/libkernel.so").exists():
                self.skipTest("orbsdk real-runtime link stubs unavailable")
            build.build_ipmi_public(llvm + "/clang", llvm + "/ld.lld", str(sdk), tmp,
                                    "signal_frame")

    def test_plan_includes_raw_and_optional_firmware_path(self):
        for staged in (False, True):
            plan = run.make_plan({"title": {"staged": staged}}, {"signal_frame"})
            commands = [c for c, _, _, g in plan.commands if g == "signal_frame"]
            self.assertEqual(len(commands), 2 if staged else 1)
            self.assertIn("timeout -k 2 20 /root/orbis/signal_frame", commands[0])
            for command in commands:
                subprocess.run(["sh", "-n"], input=command, text=True, check=True)
            if staged:
                self.assertIn("signal_frame_public", commands[1])
                self.assertIn("trap restore EXIT", commands[1])
