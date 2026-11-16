"""Host checks for deterministic join admission; no guest build or execution."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_xi_skeleton import function

REPO = Path(__file__).resolve().parents[2]
IMAGES = REPO / 'tests/orbis/images'


class JoinExit(unittest.TestCase):
    def test_kernel_retirement_is_required_and_failed_boundaries_stop(self):
        header = (IMAGES / 'xlate_join_exit.h').read_text()
        boundary = function(header, 'xlate_join_raw')
        # Replace only the native syscall boundary; execute production preconditions.
        source = '''#include <assert.h>
#include <pthread.h>
static unsigned calls;
static long self_result, sleep_result, kill_result;
static unsigned char self_failed, sleep_failed, kill_failed;
static long xlate_join_raw(long nr,long a,long b,unsigned char *failed) {
 calls++; assert(!b);
 if(nr==432) { *(long *)a=123; *failed=self_failed; return self_result; }
 if(nr==240) { assert(((long *)a)[0]==1 && !((long *)a)[1]);
  *failed=sleep_failed; return sleep_result; }
 assert(nr==433 && a==123); *failed=kill_failed; return kill_result;
}
'''
        source += header.replace(boundary, '')
        source += '''static unsigned child_returned;
static void *child_complete(void *arg) {
 (void)arg; xlate_join_complete(0);
 __atomic_store_n(&child_returned,1,__ATOMIC_RELEASE); return 0;
}
int main(void) {
 assert(!xlate_join_identity() && calls==1);
 self_failed=1; assert(xlate_join_identity()); self_failed=0;
 self_result=1; assert(xlate_join_identity()); self_result=0;
 calls=0; xlate_join_complete(1); assert(xlate_join_retired() && !calls);
 /* A successful child cannot return before the authored create boundary. */
 pthread_t child; assert(!pthread_create(&child,0,child_complete,0));
 unsigned done; do { done=__atomic_load_n(&xlate_join_done,__ATOMIC_ACQUIRE); } while(done!=1);
 assert(!__atomic_load_n(&child_returned,__ATOMIC_ACQUIRE));
 kill_failed=1;kill_result=3;assert(!xlate_join_retired());
 assert(!pthread_join(child,0) && child_returned);
 kill_failed=0;kill_result=0;calls=0;
 sleep_failed=1; assert(xlate_join_retired() && calls==1);
 sleep_failed=0; sleep_result=1; calls=0;
 assert(xlate_join_retired() && calls==1); sleep_result=0;
 for(int failed=0;failed<2;failed++) for(int result=0;result<5;result++) {
  kill_failed=failed; kill_result=result; calls=0;
  assert(xlate_join_retired()==!(failed && result==3) && calls==2);
 }
 return 0;
}'''
        with tempfile.TemporaryDirectory(prefix='xlate-join-') as tmp:
            src, exe = Path(tmp, 'join.c'), Path(tmp, 'join')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra',
                            '-Werror', '-pthread', '-fsanitize=address,undefined', str(src),
                            '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True, timeout=10)

    def test_changed_fixtures_pass_freebsd_syntax_and_gate_join(self):
        for name in ('xlate_lk_thr', 'xlate_lk_mxcsr'):
            src = IMAGES / (name + '.c')
            text = src.read_text()
            self.assertIn('xlate_join_identity()', text)
            self.assertIn('xlate_join_complete(0)', text)
            self.assertLess(text.index('xlate_join_retired()'),
                            text.index('scePthreadJoin(thread,'))
            subprocess.run([shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                            '-fsyntax-only', '-ffreestanding', '-std=gnu17',
                            '-Wall', '-Wextra', '-Werror', '-I', str(REPO / 'kernel/sys'),
                            str(src)], check=True)


if __name__ == '__main__':
    unittest.main()
