"""Host layout/adapter checks and cross-builds; never boot a VM or a console."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import build
import run

REPO = Path(__file__).resolve().parents[2]
FREEBSD = Path(os.environ.get("FREEBSD_SRC", Path.home() / "src/orbkit-dev/freebsd-src"))


class SignalFrame(unittest.TestCase):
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
        with tempfile.TemporaryDirectory() as tmp:
            c = Path(tmp, "layout.c")
            exe = Path(tmp, "layout")
            c.write_text(source)
            subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror",
                            "-fsanitize=address,undefined", "-I" + str(REPO / "kernel/sys"),
                            '-DNATIVE_CONTEXT="' + str(native) + '"', str(c), "-o", str(exe)],
                           check=True, capture_output=True, text=True)
            subprocess.run([str(exe)], check=True, capture_output=True, text=True)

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
struct host_mask { uint32_t bits[4]; };
#define sigset_t struct host_mask
struct pcb { uint64_t pcb_fsbase,pcb_gsbase,pcb_tlsbase; };
struct thread { struct trapframe *td_frame;struct pcb *td_pcb;
 struct { unsigned ss_flags; } td_sigstk; };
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
        with tempfile.TemporaryDirectory() as tmp:
            c = Path(tmp, "sigreturn.c")
            exe = Path(tmp, "sigreturn")
            c.write_text(shim + body + cases)
            subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror",
                            "-fsanitize=address,undefined", "-I" + str(REPO / "kernel/sys"),
                            '-DNATIVE_CONTEXT="' + str(native) + '"',
                            '-DNATIVE_FRAME="' + str(frame) + '"',
                            '-DNATIVE_PSL="' + str(FREEBSD / "sys/x86/include/psl.h") + '"',
                            str(c), "-o", str(exe)], check=True, capture_output=True, text=True)
            subprocess.run([str(exe)], check=True, capture_output=True, text=True)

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
