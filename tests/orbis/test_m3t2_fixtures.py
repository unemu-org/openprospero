"""Packet F host tests: real fixture predicates and dispatch, no guest/VM run."""
from pathlib import Path
import ast
import re
import shutil
import subprocess
import tempfile
import unittest

import m3t2_fixtures as fixtures

ROOT = Path(__file__).resolve().parents[2]
IMAGES = Path(__file__).with_name("images")


def host_program(source, *defines):
    if not shutil.which("clang"):
        raise unittest.SkipTest("clang unavailable")
    with tempfile.TemporaryDirectory(prefix="m3t2-fixture-") as tmp:
        src, exe = Path(tmp, "case.c"), Path(tmp, "case")
        src.write_text(source)
        result = subprocess.run(["clang", "-std=c11", "-Wall", "-Wextra", "-Werror",
                        "-Wno-unused-variable", "-Wno-unused-function",
                        "-fno-builtin", "-fsanitize=address,undefined", *defines,
                        "-I", str(ROOT / "kernel/sys"), "-I", str(IMAGES),
                        str(src), "-o", str(exe)], capture_output=True, text=True)
        if result.returncode:
            raise AssertionError(result.stderr)
        result = subprocess.run([str(exe)], capture_output=True, text=True)
        if result.returncode:
            raise AssertionError(result.stdout + result.stderr)


class Fixtures(unittest.TestCase):
    def test_strict_symbolic_marker_contract(self):
        for cell in fixtures.CELLS:
            for phase in ("begin", "pass", "fail"):
                self.assertEqual(fixtures.parse_marker(f"M3T2 1 suspend {cell.name} {phase}\n"),
                                 ("suspend", cell.name, phase))
        for bad in ("M3T1 1 suspend exact-es-clear pass", "M3T2 2 suspend exact-es-clear pass",
                    "M3T2 1 suspend features pass", "M3T2 1 original gc avx",
                    "M3T2 1 suspend unknown pass", "M3T2 1 suspend setup pass",
                    "M3T2 1 suspend exact-es-clear pass\nextra", " M3T2 1 original gc pass"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                fixtures.parse_marker(bad)

    def test_authored_units_typecheck_raw_and_public(self):
        if not shutil.which("clang"):
            self.skipTest("clang unavailable")
        for public in (False, True):
            for stem, _, _ in fixtures.IMAGES.values():
                for unit in (stem + ".c", *fixtures.SUPPORT):
                    command = ["clang", "--target=x86_64-unknown-freebsd", "-ffreestanding",
                               "-fsyntax-only", "-std=c11", "-Wall", "-Wextra", "-Werror",
                               "-I", str(ROOT / "kernel/sys"), str(IMAGES / unit)]
                    if public:
                        command.append(fixtures.PUBLIC_DEFINE)
                    with self.subTest(unit=unit, public=public):
                        result = subprocess.run(command, capture_output=True, text=True)
                        self.assertEqual(result.returncode, 0, result.stderr)
        if not shutil.which("llvm-mc"):
            self.skipTest("llvm-mc unavailable for assembly parser")
        for _, extras, _ in fixtures.IMAGES.values():
            for unit in extras:
                subprocess.run(["llvm-mc", "-triple=x86_64-unknown-freebsd", "-filetype=null",
                                str(IMAGES / unit)], check=True, capture_output=True)
        for unit in ("xlate_suspend_wait.c", "xlate_suspend_races.c", "xlate_suspend_compile.c"):
            text = (IMAGES / unit).read_text()
            block = text[text.index("__asm__("):text.index(");", text.index("__asm__("))]
            assembly = "".join(ast.literal_eval(s) for s in re.findall(r'"(?:[^"\\]|\\.)*"', block))
            subprocess.run(["llvm-mc", "-triple=x86_64-unknown-freebsd", "-filetype=null"],
                           input=assembly, text=True, check=True, capture_output=True)

    def test_cold_compile_context_rejects_wrong_boundary_and_retained_registers(self):
        text = (IMAGES / "xlate_suspend_compile.c").read_text()
        predicate = text[text.index('int sf_compile_context'):text.index('static int run_compile')]
        source = '''
#include <assert.h>
#define SCE_TEST_H
typedef unsigned long u64;
typedef long i64;
#include "xlate_suspend_common.h"
char sf_compile_enter[1],sf_compile_cold[1],sf_compile_branch[1];
''' + predicate + '''
int main(void) {
    struct sce_thread_context c={.rip=(u64)sf_compile_cold,.r12=0x121212,.r13=0x131313};
    assert(sf_compile_context(&c));
    c.rip=(u64)sf_compile_branch; assert(sf_compile_context(&c));
    c.rip=(u64)sf_compile_enter; assert(sf_compile_context(&c));
    c.rip=1; assert(!sf_compile_context(&c)); c.rip=(u64)sf_compile_cold;
    c.r12++; assert(!sf_compile_context(&c)); c.r12--;
    c.r13++; assert(!sf_compile_context(&c));
    return 0;
}
'''
        host_program(source)

    def test_exact_oracle_rejects_register_flags_selector_and_fp_corruption(self):
        text = (IMAGES / "xlate_suspend_exact.c").read_text()
        predicates = text[text.index("int sf_fp_equal"):text.index("static void bases")]
        globals_ = text[text.index("volatile u64"):text.index("static u64 fs_word")]
        source = r'''
#include <assert.h>
#include <stddef.h>
#include <string.h>
#define SCE_TEST_H
typedef unsigned long u64;
typedef long i64;
#include "xlate_suspend_common.h"
''' + globals_ + r'''
char sf_exact_inc[1],sf_exact_cmp[1],sf_exact_branch[1];
int sf_equal(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
''' + predicates + r'''
int main(void) {
    sf_exact_sp=0x200004000UL;
    unsigned short sel[6]={0x43,0x3b,0x3b,0x3b,0,0};
    memcpy(sf_selectors,sel,sizeof sel);
    struct sce_thread_context c={.sigmask={~((1U<<8)|(1U<<16)),~0U,~0U,~0U},
      .rax=0x101,.rbx=0x102,.rcx=0x103,.rdx=0x104,
      .rsi=0x105,.rdi=0x106,.r8=0x108,.r9=0x109,.r10=0x110,.r11=0x111,
      .r12=0x112,.r13=0x113,.r14=0x114,.r15=0x115,
      .rsp=sf_exact_sp,.rbp=sf_exact_sp,.rip=(u64)sf_exact_inc,.rflags=0x246,
      .len=0x480,.fpformat=0x10002,.ownedfp=0x20002,.cs=sel[0],.ss=sel[1],
      .ds=sel[2],.es=sel[3]};
    assert(sf_exact_context(&c,17));
    size_t offsets[]={offsetof(struct sce_thread_context,sigmask),
      offsetof(struct sce_thread_context,rax),offsetof(struct sce_thread_context,rbx),
      offsetof(struct sce_thread_context,rcx),offsetof(struct sce_thread_context,rdx),
      offsetof(struct sce_thread_context,rdi),offsetof(struct sce_thread_context,rsi),
      offsetof(struct sce_thread_context,r8),offsetof(struct sce_thread_context,r9),
      offsetof(struct sce_thread_context,r10),offsetof(struct sce_thread_context,r11),
      offsetof(struct sce_thread_context,r12),offsetof(struct sce_thread_context,r13),
      offsetof(struct sce_thread_context,r14),offsetof(struct sce_thread_context,r15),
      offsetof(struct sce_thread_context,rsp),offsetof(struct sce_thread_context,rbp),
      offsetof(struct sce_thread_context,cs),offsetof(struct sce_thread_context,ss),
      offsetof(struct sce_thread_context,ds),offsetof(struct sce_thread_context,es),
      offsetof(struct sce_thread_context,fs),offsetof(struct sce_thread_context,gs),
      offsetof(struct sce_thread_context,onstack),offsetof(struct sce_thread_context,len),
      offsetof(struct sce_thread_context,fpformat),offsetof(struct sce_thread_context,ownedfp),
      offsetof(struct sce_thread_context,trapno),offsetof(struct sce_thread_context,addr),
      offsetof(struct sce_thread_context,flags),offsetof(struct sce_thread_context,err)};
    for(unsigned i=0;i<sizeof offsets/sizeof *offsets;i++) {
        struct sce_thread_context bad=c; ((unsigned char *)&bad)[offsets[i]]^=0x10;
        assert(!sf_exact_context(&bad,17));
    }
    for(unsigned bit=0;bit<12;bit++)if((1UL<<bit)&0xcd5) {
        c.rflags^=1UL<<bit; assert(!sf_exact_context(&c,17)); c.rflags^=1UL<<bit;
    }
    for(unsigned i=0;i<416;i++) {
        int defined=i<5 || (i>=6 && i<28) || (i>=32 && i<160 && (i-32)%16<10) || i>=160;
        c.fpstate[i]^=1; assert(sf_exact_context(&c,17)==!defined); c.fpstate[i]^=1;
    }
    c.ownedfp=0x20001; assert(sf_exact_context(&c,17)); // native lazy ownership allowed
    c.rip=(u64)sf_exact_branch; assert(sf_exact_context(&c,17));
    c.rip=(u64)sf_exact_cmp;
    const u64 values[]={0,1,15,16,128,0x8000000000000000UL,~0UL};
    const u64 flags[]={0x54,0,4,0x10,0x10,0x894,0x84};
    for(unsigned i=0;i<sizeof values/sizeof *values;i++) {
        c.rflags=0x202|flags[i]; assert(sf_exact_context(&c,values[i]));
        c.rflags^=4; assert(!sf_exact_context(&c,values[i]));
    }
    sf_calibration_retained=1;
    sf_env_before[0]=sf_env_after[0]=1;
    assert(sf_exact_environment(0) && sf_exact_environment(1));
    for(unsigned i=0;i<sizeof sf_env_before;i++) {
        sf_env_after[i]^=1;
        assert(!sf_exact_environment(0) && !sf_exact_environment(1));
        sf_env_after[i]^=1;
    }
    sf_calibration_retained=0;
    assert(!sf_exact_environment(0) && sf_exact_environment(1));
    sf_calibration_failed=1;
    assert(!sf_exact_environment(0) && !sf_exact_environment(1));
    sf_calibration_failed=0; sf_calibration_retained=1; sf_exact_es=1;
    sf_env_before[0]=sf_env_after[0]=0;
    sf_env_before[4]=sf_env_after[4]=0x81;
    assert(sf_exact_environment(0) && sf_exact_environment(1));
    // Even native calibration must not turn ES-set into ES-clear.
    sf_env_before[4]=sf_env_after[4]=0;
    assert(!sf_exact_environment(0) && !sf_exact_environment(1));
    return 0;
}
'''
        host_program(source)

    def test_original_selection_preserves_failures_and_full_lifecycle(self):
        text = (IMAGES / "thread_suspend.c").read_text()
        dispatch = text[text.index("static int selected("):text.index("int main(long *ap)")]
        allocation = text[text.index("#define ORIGINAL_SAMPLE_N"):text.index("static void original_case(const char *name);")]
        source = r'''
#include <assert.h>
#include <string.h>
typedef unsigned long u64;
''' + allocation + r'''
static int fails,wait_entry_delay,seen,with_fork,inject,sample_runs,stress_runs;
static char **envp;
static int pending_child(char **argv) { (void)argv; return 0; }
static void original_case(const char *s) { (void)s; }
static u64 slen(const char *s) { return strlen(s); }
static int same(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
static void out(const char *s) { (void)s; }
static void check(int ok,const char *s) { (void)s; if(!ok)fails++; }
static void spin_read_signal_tests(void) { seen|=1; if(original_sample)sample_runs++; else stress_runs++; if(inject)fails++; }
static void lifecycle_tests(char **argv) { (void)argv; seen|=2; }
static void syscall_wait_tests(void) { seen|=4; }
static void gc_sequence_tests(void) { seen|=8; }
static void owner_exit_tests(int fork_) { seen|=16; with_fork=fork_; }
static void sleeping_owner_exit_tests(void) { seen|=32; }
static void evf_race_tests(void) { seen|=64; }
''' + dispatch + text[text.index('int main(long *ap)'):].replace('int main(', 'static int original_entry(') + r'''
int main(void) {
    assert(ORIGINAL_SAMPLE_N==4 && original_limit(1000)==1000);
    original_sample=1; assert(original_limit(1000)==4 && original_limit(30)==4); original_sample=0;
    assert(!original_run("full",0) && seen==127 && with_fork);
    seen=with_fork=0; assert(!original_run("core",0) && seen==125 && !with_fork);
    seen=0; assert(!original_run("wait-entry-race",0) && seen==4 && wait_entry_delay);
    seen=0; assert(!original_run("evf-races",0) && seen==64 && !wait_entry_delay);
    seen=0; assert(!original_run("lifecycle",0) && seen==50 && with_fork);
    seen=0; assert(original_run("typo",0)==1 && !seen);
    inject=1; assert(original_run("core",0)>0 && fails>0);
    inject=fails=sample_runs=stress_runs=0;
    long args[]={2,(long)"thread_suspend",(long)"core",0,0};
    assert(!original_entry(args) && sample_runs==1 && stress_runs==1 && !original_sample && envp);
    inject=1; fails=sample_runs=stress_runs=0;
    assert(original_entry(args)>0 && sample_runs==1 && stress_runs==0);
    return 0;
}
'''
        host_program(source)

    def test_exact_calibrates_each_es_mode_before_the_measured_loop(self):
        text = (IMAGES / 'xlate_suspend_exact.S').read_text()
        baseline = text[:text.index('    ldmxcsr')]
        self.assertLess(baseline.index('orw $0x8081'), baseline.index('    syscall'))
        after = baseline[baseline.index('    syscall'):]
        self.assertLess(after.index('fnstenv'), after.index('fnclex'))
        self.assertLess(after.index('fnclex'), after.index('fldenv'))
        # Calibrate both modes, then reload exactly what was observed. No
        # authored pointer or ES reinjection may invalidate the baseline.
        self.assertNotIn('movl $0x12345678', after)
        self.assertNotIn('orw $0x8081', after)

    def test_public_wrappers_receive_handle_not_tid(self):
        text = (IMAGES / "xlate_suspend_support.c").read_text()
        wrappers = text[text.index("int sf_suspend(void)"):text.index("int sf_avx(void)")]
        source = r'''
#include <assert.h>
#define SCE_TEST_H
typedef unsigned long u64;
typedef long i64;
#include "xlate_suspend_common.h"
static void *child_handle=(void *)0x12340000;
volatile i64 sf_target_tid=37;
static int suspends,resumes,gets;
int pthread_suspend_user_context_np(void *h) { assert(h==child_handle); suspends++; return 22; }
int pthread_resume_user_context_np(void *h) { assert(h==child_handle); resumes++; return 85; }
int pthread_get_user_context_np(void *h,void *p) { assert(h==child_handle && p); gets++; return 14; }
''' + wrappers + r'''
int main(void) {
    struct sce_thread_context c;
    assert(sf_suspend()==-22 && sf_resume()==-85 && sf_get(&c)==-14);
    assert(suspends==1 && resumes==1 && gets==1);
    return 0;
}
'''
        host_program(source, fixtures.PUBLIC_DEFINE)

    def test_wait_capture_retries_only_preconditions(self):
        text = (IMAGES / "xlate_suspend_wait.c").read_text()
        predicates = text[text.index("int sf_wait_entry("):text.index("static int make_pipe(")]
        source = r'''
#include <assert.h>
#include <string.h>
#define SCE_TEST_H
typedef unsigned long u64;
typedef long i64;
#include "xlate_suspend_common.h"
static int pipefd[2]={7,8};
static char byte;
static unsigned kind,mask_none[4];
static volatile u64 returned;
char sf_wait_after[1],sf_handler_loop[1],sf_handler_cmp[1],sf_handler_branch[1];
static unsigned scenario,suspends,gets,resumes;
int sf_equal(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
int sf_suspend(void) { suspends++; return scenario==1 ? -22 : 0; }
int sf_get(struct sce_thread_context *c) {
    gets++; memset(c,0,sizeof *c);
    c->rip=(u64)sf_wait_after;
    c->rax=3; c->rdi=7; c->rsi=(u64)&byte; c->rdx=1;
    if(kind==1) { c->rax=341; c->rdi=(u64)mask_none; }
    if(kind==2)c->rip=(u64)sf_handler_cmp;
    if(scenario==2 || (scenario==8 && gets==2))return -14;
    if((scenario>=3 && scenario<=5 && suspends==1) || scenario==6)c->rax=240;
    if(scenario==7)c->rsi++;
    if(scenario==9 && gets==2)c->rax++;
    return 0;
}
int sf_resume(void) { resumes++; return scenario==4 ? -85 : 0; }
void sf_tick(void) {}
''' + predicates + r'''
int main(void) {
    struct sce_thread_context c;
    for(scenario=0;scenario<10;scenario++) {
        suspends=gets=resumes=0; kind=0; returned=scenario==5;
        int ok=capture(&c);
        if(!scenario)assert(ok && suspends==1 && gets==2 && !resumes);
        if(scenario==1)assert(!ok && suspends==1 && !gets && !resumes);
        if(scenario==2)assert(!ok && suspends==1 && gets==1 && resumes==1);
        if(scenario==3)assert(ok && suspends==2 && gets==4 && resumes==1);
        if(scenario==4 || scenario==5)assert(!ok && suspends==1 && gets==2 && resumes==1);
        if(scenario==6 || scenario==7)assert(!ok && suspends==3000 && gets==6000 && resumes==3000);
        if(scenario>=8)assert(!ok && suspends==1 && gets==2 && resumes==1);
    }
    scenario=0; returned=0;
    for(kind=1;kind<=2;kind++)assert(capture(&c));
    return 0;
}
'''
        host_program(source)

    def test_rep_partial_progress_oracle_checks_registers_and_memory(self):
        text = (IMAGES / "xlate_suspend_rep.c").read_text()
        predicate = text[text.index("int sf_rep_context("):text.index("static int run_rep(")]
        source = r'''
#include <assert.h>
#include <string.h>
#define SCE_TEST_H
typedef unsigned long u64;
typedef long i64;
#include "xlate_suspend_common.h"
#define COPY_SIZE 64UL
static unsigned char source[COPY_SIZE],destination[COPY_SIZE];
char sf_rep_copy[1];
int sf_equal(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
''' + predicate + r'''
int main(void) {
    for(unsigned i=0;i<COPY_SIZE;i++)source[i]=destination[i]=(unsigned char)i;
    for(u64 n=1;n<COPY_SIZE;n++) {
        struct sce_thread_context c={.rip=(u64)sf_rep_copy,.rcx=COPY_SIZE-n,
          .rsi=(u64)source+n,.rdi=(u64)destination+n,.rdx=COPY_SIZE};
        assert(sf_rep_context(&c));
        c.rcx++; assert(!sf_rep_context(&c)); c.rcx--;
        c.rsi++; assert(!sf_rep_context(&c)); c.rsi--;
        c.rdi++; assert(!sf_rep_context(&c)); c.rdi--;
        c.rdx++; assert(!sf_rep_context(&c)); c.rdx--;
        c.rflags=0x400; assert(!sf_rep_context(&c)); c.rflags=0;
        destination[n-1]^=1; assert(!sf_rep_context(&c)); destination[n-1]^=1;
        c.rcx=0; assert(!sf_rep_context(&c));
        c.rcx=COPY_SIZE; assert(!sf_rep_context(&c));
    }
    return 0;
}
'''
        host_program(source)

    def test_private_driver_keeps_actual_results_and_internal_tid_calls(self):
        text = (IMAGES / "xlate_suspend_races.c").read_text()
        parser = text[text.index("static i64 decimal("):text.index("static int make_pipe(")]
        driver = text[text.index("static int run_races("):text.index("SF_MAIN(")]
        source = r'''
#include <assert.h>
#include <string.h>
#define SCE_TEST_H
typedef unsigned long u64;
typedef long i64;
static u64 slen(const char *s) { return strlen(s); }
static void sys_exit(int code) { (void)code; assert(0); }
#include "xlate_suspend_common.h"
static volatile u64 heartbeat,stop,owner_entered,owner_returned,wait_mode,completions,target_error;
static volatile i64 owner_tid,owner_done,owner_rc;
static unsigned char owner_stack[64];
static int pipefd[2]={7,8},at,written,joined,internal,calls[3];
static const char *commands="SGRBCNOJT";
static i64 results[16];
volatile i64 sf_target_tid=38;
static void target(void *p) { (void)p; }
static void owner(void *p) { (void)p; }
static int make_pipe(void) { return 1; }
int sf_equal(const void *a,const void *b,u64 n) { return !memcmp(a,b,n); }
i64 sf_tid(void) { return 37; }
void sf_require(int n) { assert(n); }
void sf_event(const char *a,const char *b) { (void)a;(void)b; }
int sf_result(const char *a,int ok) { (void)a; return !ok; }
int sf_spawn(void (*entry)(void *)) { assert(entry==target); return 1; }
void sf_join(void) { joined++; }
void sf_tick(void) {}
int sf_await(volatile u64 *p,u64 n) { return *p==n; }
int sf_suspend(void) { return -22; } // unexpected result must be returned intact
int sf_resume(void) { return -85; }
int sf_get(struct sce_thread_context *c) { memset(c,0,sizeof *c); return 0; }
i64 sf_call(i64 nr,i64 a,i64 b,i64 c) {
    if(nr==3) {
        assert(a==10);
        if(internal) { assert(c==8); *(i64 *)b=101; }
        else { assert(c==1 && commands[at]); *(char *)b=commands[at++]; }
        return c;
    }
    if(nr==4) {
        if(a==8) { assert(c==1 && *(char *)b=='G'); return 1; }
        assert(a==11);
        if(!written) {
            assert(*(i64 *)b==37 && c==(internal ? 8 : 16));
            if(!internal)assert(((i64 *)b)[1]==38);
        } else { assert(c==8); results[written-1]=*(i64 *)b; }
        written++; return c;
    }
    if(nr==455) {
        struct sf_thread *p=(void *)a; assert(p->entry==owner);
        *p->ctid=41; owner_entered=owner_returned=1; owner_rc=-85; return 0;
    }
    if(nr==433) { assert(a==41); return -3; }
    assert(internal && nr>=632 && nr<=634 && a==101);
    calls[nr-632]++; return -3;
}
''' + parser + driver + r'''
int main(void) {
    char *args[]={"fixture","victim","10","11",0};
    assert(!run_races(4,args) && joined==1 && stop==1 && wait_mode==1);
    assert(written==9 && results[0]==-22 && !results[1] && results[2]==-85);
    assert(results[6]==41 && results[7]==-85 && !owner_tid);
    internal=1; written=at=0; args[1]="internal-target";
    assert(!run_races(4,args) && calls[0]==1 && calls[1]==1 && calls[2]==1);
    assert(decimal("")==-1 && decimal("-1")==-1 && decimal("2147483648")==-1);
    assert(decimal("11x")==-1 && decimal("2147483647")==2147483647);
    args[1]="typo"; assert(run_races(4,args)==1);
    return 0;
}
'''
        host_program(source)


if __name__ == "__main__":
    unittest.main()
