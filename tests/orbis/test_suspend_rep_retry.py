"""Execute the production REP fixture's retry path with host syscall doubles."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_xi_skeleton import function

ROOT = Path(__file__).resolve().parents[2]


class RepRetry(unittest.TestCase):
    def test_non_rep_freeze_also_reads_634_twice_and_rejects_changed_snapshot(self):
        owner = (ROOT / 'tests/orbis/images/xlate_suspend_rep.c').read_text()
        owner = owner.replace('int sf_rep_context(', 'int\nsf_rep_context(')
        owner = owner.replace('static int run_rep(', 'static int\nrun_rep(')
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <string.h>
typedef uint64_t u64;
#define COPY_SIZE (8UL*1024*1024)
static unsigned char source[COPY_SIZE],destination[COPY_SIZE];
static volatile u64 copies,stop,ready;
static char sf_rep_copy[1];
struct sce_thread_context { u64 rip,rcx,rsi,rdi,rdx,rflags; };
static unsigned attempt,reads,misses,accepted;
static int frozen,corrupt;
static u64 sf_load(volatile u64 *p) {return *p;}
static void sf_store(volatile u64 *p,u64 v) {*p=v;}
static void target(void *p) {(void)p;}
static int sf_equal(const void *a,const void *b,u64 n) {return !memcmp(a,b,n);}
static void sf_event(const char *a,const char *b) {(void)a;(void)b;}
static int sf_spawn(void (*entry)(void *)) {
 assert(entry==target);memcpy(destination,source,COPY_SIZE);ready=1;copies=1;return 1;
}
static void sf_require(int ok) {assert(ok);}
static int sf_await(volatile u64 *p,u64 v) {return *p==v;}
static int sf_suspend(void) {assert(!frozen);frozen=1;reads=0;attempt++;return 0;}
static int sf_get(struct sce_thread_context *c) {
 assert(frozen);reads++;
 *c=(struct sce_thread_context){.rip=(u64)sf_rep_copy,.rcx=COPY_SIZE-16,
  .rsi=(u64)source+16,.rdi=(u64)destination+16,.rdx=COPY_SIZE};
 if(attempt==1)c->rcx=0; /* successful freeze outside a partial REP */
 if(corrupt && attempt==1 && reads==2)c->rdx++;
 return 0;
}
static void sf_tick(void) {}
static int sf_resume(void) {
 assert(frozen && reads>=2);
 if(attempt==1) {assert(reads==2);misses++;}
 else {assert(reads==3);accepted++;}
 frozen=0;return 0;
}
static void sf_join(void) {assert(!frozen && stop);}
static int sf_result(const char *name,int ok) {(void)name;return !ok;}
''' + function(owner, 'sf_rep_context') + function(owner, 'run_rep') + r'''
int main(void) {
 assert(run_rep(0,0)==0 && misses==1 && accepted==30);
 attempt=reads=misses=accepted=0;corrupt=1;stop=0;
 assert(run_rep(0,0)==1 && misses==1 && !accepted);
 return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='rep-retry-') as tmp:
            src, exe = Path(tmp, 'rep.c'), Path(tmp, 'rep')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-O1', '-Wall', '-Wextra', '-Werror',
                            '-fsanitize=address,undefined', str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)


if __name__ == '__main__':
    unittest.main()
