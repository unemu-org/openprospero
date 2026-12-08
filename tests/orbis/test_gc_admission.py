"""Execute production guest admission/FIFO/worker with deferred host tasks."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]


def graphics_pieces(graphics=None):
    """Production graphics.c: last close, ioctl entry, aspace helper and range.

    graphics overrides the graphics.c text (an older revision for a negative
    control; before round 1 there is no helper and the piece starts at the
    range check).
    """
    text = graphics if graphics is not None else \
        (REPO / 'kernel/sys/compat/orbis/dev/gc/graphics.c').read_text()
    starts = [i for i in (text.find('/* Exclusive aspace sx for graphics code'),
                          text.find('/* A snapshot validation')) if i >= 0]
    return {
        'GRAPHICS_DESTROY': text[text.index('static void\ngraphics_destroy('):
                                 text.index('static int\ngraphics_open(')],
        'GRAPHICS_IOCTL': text[text.index('static int\ngraphics_ioctl('):
                               text.index('static int\ngraphics_mmap(')],
        'GRAPHICS_RANGE': text[min(starts):text.index('static struct cdevsw graphics_cdevsw')],
    }


def concurrent_source(real_dce=False, dce_exec=None, fork_gate=False, graphics=None,
                      gc_exec=None, sce_fork=None):
    """host/gc_concurrent.c with production gc_exec.c pieces spliced in.

    real_dce also splices production dce_exec.c and dce.c (dce_exec overrides
    the dce_exec.c text, e.g. for a negative control) and selects that main.
    fork_gate splices those DCE sources and production graphics.c entry points
    (graphics, gc_exec and sce_fork override the texts) and selects the
    copying-fork SINGLE_BOUNDARY schedules.
    """
    gc = gc_exec if gc_exec is not None else \
        (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
    fork = sce_fork if sce_fork is not None else \
        (REPO / 'kernel/sys/compat/sce/sce_fork.c').read_text()
    pieces = {
        'EXPORT': gc[gc.index('struct gc_export {'):gc.index('SDT_PROVIDER_DECLARE')],
        'GATE': fork[fork.index('int\nsce_aspace_fork_wait('):fork.index('/* All non-NULL')],
        'UNPIN': gc[gc.index('static void\ngc_unpin('):gc.index('static uint64_t\ngc_page_limit(')],
        'SPLIT_REVOKE': gc[gc.index('static struct gc_export *\ngc_split('):gc.index('int\nsce_gpu_revoke(')],
        'RESULT': gc[gc.index('static int\ngc_submit_result('):gc.index('static int\ngc_send(')],
        'RETIRE': gc[gc.index('static int\ngc_retire_submit('):gc.index('/* gpu_busy reserves')],
        'CREDIT': gc[gc.index('static int\ngc_transfer_owned('):gc.index('int\norbis_gpu_send(')],
        'PLAN_PUBLISH': gc[gc.index('static int\ngc_publish_plan('):gc.index('/* Called without graphics sx or a preparation')],
        'UPGRADE': gc[gc.index('/* Called without graphics sx or a preparation'):gc.index('/* Bounded CPU scanout')],
        'QUEUE': gc[gc.index('#define GC_CONTEXT_REQUESTS'):],
    }
    if real_dce or fork_gate:
        display = ((dce_exec if dce_exec is not None else
                    (REPO / 'kernel/sys/compat/orbis/dev/dce/dce_exec.c').read_text()) +
                   (REPO / 'kernel/sys/compat/orbis/dev/dce/dce.c').read_text())
        display = re.sub(r'^#include .*\n', '', display, flags=re.M)
        pieces['DCE_REAL'] = re.sub(r'^static MALLOC_DEFINE.*\n', '', display, flags=re.M)
    if fork_gate:
        pieces.update(graphics_pieces(graphics))
    source = ((REPO / 'graphics/protocol/errors.h').read_text() +
              (REPO / 'tests/orbis/host/gc_concurrent.c').read_text())
    if real_dce:
        source = '#define GC_CONCURRENT_REAL_DCE 1\n' + source
    if fork_gate:
        source = '#define GC_CONCURRENT_FORK_GATE 1\n' + source
    for name, body in pieces.items():
        source = source.replace('/* ' + name + ' */', body)
    return source


def admission_source(gc_text=None):
    """host/gc_admission.c with production gc_exec.c, the fork gate and the
    graphics.c aspace helper. gc_text overrides gc_exec.c (negative control)."""
    gc = gc_text if gc_text is not None else \
        (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_exec.c').read_text()
    fork = (REPO / 'kernel/sys/compat/sce/sce_fork.c').read_text()
    gate = fork[fork.index('int\nsce_aspace_fork_wait('):fork.index('/* All non-NULL')]
    plan = gc[gc.index('#define GC_PLAN_MAX'):gc.index('static int\ngc_publish(')]
    scanout = gc[gc.index('/* Called without graphics sx or a preparation'):gc.index('/* The caller has retired its port')]
    queue = gc[gc.index('#define GC_CONTEXT_REQUESTS'):]
    shim = (REPO / 'tests/orbis/host/gc_admission.c').read_text()
    graphics = (REPO / 'kernel/sys/compat/orbis/dev/gc/graphics.c').read_text()
    helper = graphics[graphics.index('/* Exclusive aspace sx for graphics code'):
                      graphics.index('/* A snapshot validation')]
    return ((REPO / 'graphics/protocol/errors.h').read_text() + shim
            .replace('/* GATE */', gate).replace('/* GRAPHICS_LOCK */', helper)
            .replace('/* PLAN */', plan)
            .replace('/* SCANOUT */', scanout).replace('/* QUEUE */', queue))


def run_concurrent(source, runs=10):
    """Compile with GC_CONCURRENT_SANITIZERS (default ASan/UBSan) and run
    separately launched schedules. Returns (compile result, run results)."""
    with tempfile.TemporaryDirectory(prefix='gc-pthread-') as tmp:
        path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
        path.write_text(source)
        compiled = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
            '-std=c11', '-pthread', '-Wall', '-Wextra', '-Werror', '-Wno-unused-function',
            '-O1', '-g', '-fsanitize=' + os.environ.get('GC_CONCURRENT_SANITIZERS', 'address,undefined'),
            '-I', str(REPO / 'kernel/sys'),
            str(path), '-o', str(exe)], capture_output=True, text=True)
        if compiled.returncode:
            return compiled, []
        return compiled, [subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
                          for _ in range(runs)]


class GraphicsAdmission(unittest.TestCase):
    def test_initial_flip_order_with_descheduled_coalescing_reader(self):
        guest = (REPO / 'tests/orbis/images/gc_exec.c').read_text()
        helpers = guest[guest.index('static struct orbis_gc_ib early_order_barrier('):
                        guest.index('/* Run only with the lifetime backend')]
        source = r'''
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
typedef int64_t i64;typedef uint64_t u64;
#include <compat/orbis/dev/gc/graphics.h>
struct kev {u64 ident;short filter;unsigned short flags;uint32_t fflags;i64 data;u64 udata;};
struct ts {i64 sec,nsec;};
static uint32_t storage[128],*commands=storage;
static volatile u64 gates[6],*labels=gates;
static int failed,failures;
static unsigned produced,consumed,occurrences;
static u64 latest;
/* Before scheduling the reader, execute every eligible display tick. This
 * models EV_CLEAR: one knote keeps the latest argument and accumulated count. */
static void display_ticks(void) {
 if(!produced) {produced=1;latest=901;occurrences++;}
 labels[4]=1; /* the intervening submit reached its WAIT */
 if(labels[5]&&produced==1) {produced=2;latest=902;occurrences++;}
}
static i64 event_wait(i64 fd,struct kev *event,const struct ts *timeout) {
 assert(fd==7&&timeout->nsec==0);display_ticks();
 if(!occurrences)return 0;
 event->data=(latest<<16)|(occurrences<<12);
 consumed+=occurrences;occurrences=0;return 1;
}
#define C(n,fd,ch,nch,e,nev,t) event_wait(fd,e,t)
static void pause_ms(int ms) {(void)ms;display_ticks();}
static void check(int condition,const char *message) {
 if(!condition){fprintf(stderr,"%s\n",message);failures++;}
}
/* HELPERS */
int main(void) {
 for(unsigned delayed=0;delayed<2;delayed++) {
  produced=consumed=occurrences=0;
  struct orbis_gc_ib ib=early_order_barrier();
  uint32_t *w=commands+64;
  assert(ib.words==12&&(((u64)ib.high<<32)|ib.low)==(u64)w);
  assert(w[0]==0xc0033700&&w[4]==1&&w[5]==0xc0053c00&&w[6]==0x13);
  assert((((u64)w[8]<<32)|w[7])==(u64)&labels[5]&&w[9]==1&&w[10]==0xffffffff);
  if(delayed)for(unsigned tick=0;tick<120;tick++)display_ticks();
  early_complete_flips(7);
  assert(!failures&&produced==2&&consumed==2&&labels[5]==1);
 }
 /* Without the barrier the same delayed reader really coalesces both. */
 produced=consumed=occurrences=0;labels[5]=1;display_ticks();
 struct kev event={0};assert(event_wait(7,&event,&(struct ts){0,0})==1);
 assert((u64)event.data==(902UL<<16|0x2000));
 puts("GC early flip order survives descheduled EV_CLEAR reader PASS");return 0;
}
'''.replace('/* HELPERS */', helpers)
        with tempfile.TemporaryDirectory(prefix='gc-early-order-') as tmp:
            path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(source)
            result = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                '-Wall', '-Wextra', '-Werror', '-O1', '-g', '-fsanitize=address,undefined',
                '-I', str(REPO / 'kernel/sys'), str(path), '-o', str(exe)],
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('GC early flip order survives descheduled EV_CLEAR reader PASS', result.stdout)

    def test_pthread_workers_revoke_and_contended_teardown(self):
        compiled, runs = run_concurrent(concurrent_source())
        self.assertEqual(compiled.returncode, 0, compiled.stderr)
        for result in runs:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('GC pthread two workers revoke contended control teardown PASS', result.stdout)
            self.assertIn('GC concurrent scanout rechecks competing write-only admission PASS', result.stdout)

    def test_pthread_copying_fork_single_boundary_reacquisition(self):
        # Review 5: a submitter reacquires graphics sx before reserving
        # gpu_busy while a copying fork closes its gate and an RFMEM peer
        # validates a range under graphics sx. fork1's SINGLE_BOUNDARY must
        # still suspend the submitter (no graphics sx holder sleeps on the gate).
        compiled, runs = run_concurrent(concurrent_source(fork_gate=True))
        self.assertEqual(compiled.returncode, 0, compiled.stderr)
        for result in runs:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('GC copying fork SINGLE_BOUNDARY suspends a submitter reacquiring graphics sx PASS',
                          result.stdout)
            self.assertIn('GC copying fork SINGLE_BOUNDARY suspends a last close waiting for another '
                          "process's control PASS", result.stdout)

    def test_pthread_real_dce_failed_flip_concurrent_close(self):
        # Review 4: production DCE ioctl admission plus production GC
        # admission/worker/retirement, no DCE or retirement stubs. A sibling
        # closes the port while the failed flip's retirement has dropped sx.
        compiled, runs = run_concurrent(concurrent_source(real_dce=True))
        self.assertEqual(compiled.returncode, 0, compiled.stderr)
        for result in runs:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('GC pthread real DCE failed ordinary flip survives concurrent port close PASS',
                          result.stdout)

    def test_owned_admission_fifo_capacity_fork_and_teardown(self):
        source = admission_source()
        with tempfile.TemporaryDirectory(prefix='gc-admission-') as tmp:
            path, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            path.write_text(source)
            compiled = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                '-Wall', '-Wextra', '-Werror', '-O1', '-g', '-fsanitize=address,undefined',
                '-I', str(REPO / 'kernel/sys'), str(path), '-o', str(exe)],
                capture_output=True, text=True)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('GC owned admission FIFO plans capacity fork controls detach PASS', result.stdout)
            self.assertIn('GC direct doorbell refreshes post-ioctl mappings before SUBMIT PASS', result.stdout)
            self.assertIn('GC doorbell work cannot outrun its acquired mapping plan PASS', result.stdout)
            self.assertIn('GC late compute producer passes occupied graphics FIFO without stale bell replay PASS', result.stdout)
