"""Real proc exec/free/release plus dmem ioctl; deterministic detach at lookup.

Only kernel primitives and unrelated handle cleanup are doubled. No test calls
dmem/aspace destruction directly: production process/device references do it.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import test_dmem

REPO = test_dmem.REPO


def source():
    s = test_dmem.program()
    s = s.replace('static void *kmalloc(', 'static int lifecycle_heap;\nstatic void *kmalloc(', 1)
    s = s.replace('(void)type; return flags & M_ZERO ? calloc(1,n) : malloc(n);',
                  '(void)type; void *p=flags & M_ZERO ? calloc(1,n) : malloc(n); '
                  'if(p) lifecycle_heap++; return p;')
    s = s.replace('(void)type; free(p);', '(void)type; if(p) lifecycle_heap--; free(p);')
    s = s.replace('struct sce_aspace {', '''struct sce_obj { TAILQ_ENTRY(sce_obj) link; };
struct knlist { int unused; };
struct handles { int unused; };
struct sce_budget;
struct sce_ipmi_owner;
struct sce_evf_owner;
struct sce_sema_owner;
struct sce_aspace { unsigned refs; int next_handle, next_tls_index;
size_t static_tls_align; struct sce_obj *static_exec;
TAILQ_HEAD(, sce_obj) objs;''', 1)
    s = s.replace('bool title, dmem_live;', '''bool title, dmem_live;
unsigned refs; struct knlist events; struct handles namedobjs;
struct sce_budget *budget; struct sce_ipmi_owner *ipmi;
struct sce_evf_owner *evf; struct sce_sema_owner *sema;
char sandbox_word[11]; unsigned char appinfo[0x48];''')
    s = s.replace('static struct sce_proc *sce_proc_get(struct proc *p) { return p->sp; }',
                  'struct sce_proc *sce_proc_get(struct proc *);')
    s = s.replace('static struct sce_proc *sce_proc_hold(struct proc *p) { return p->sp; }',
                  'struct sce_proc *sce_proc_hold(struct proc *);')
    s = s.replace('static void sce_proc_release(struct sce_proc *p) { (void)p; }',
                  'void sce_proc_release(struct sce_proc *);')
    s = s.replace('static void sce_aspace_hold(struct sce_aspace *sa) { assert(sa==state.aspace); domain_holds++; }',
                  'void sce_aspace_hold(struct sce_aspace *);')
    s = s.replace('static void sce_aspace_release(struct sce_aspace *sa) { assert(sa==state.aspace && domain_holds>0); domain_holds--; }',
                  'void sce_aspace_release(struct sce_aspace *);')
    s, hooks = re.subn(r'static struct thread \*curthread\s*=\s*&td;',
                      r'static void (*lookup_hook)(void);\n\g<0>', s)
    if hooks != 1:
        raise ValueError('expected exactly one curthread declaration for lookup_hook')
    # Insert only in the generated host translation unit, outside both locks.
    s = s.replace('*result = target; /* caller releases after publication/unlock */',
                  '*result = target; if(lookup_hook) lookup_hook();')
    s += r'''
#define p_emuldata sp
#define PROC_LOCK(p) ((void)(p))
#define PROC_LOCK_ASSERT(p,m) ((void)(p))
#define MA_OWNED 1
#define SCE_SANDBOX_WORD_LEN 10
#define SCE_APPINFO_SIZE 0x48
static void sx_init(struct sx *s,const char *name) { (void)name;s->locked=0; }
static void sx_destroy(struct sx *s) { assert(!s->locked); }
static void refcount_init(unsigned *r,int n) { *r=n; }
static void refcount_acquire(unsigned *r) { assert(*r);++*r; }
static bool refcount_release(unsigned *r) { assert(*r);return --*r==0; }
static void knlist_init_mtx(struct knlist *k,void *m) { (void)k;(void)m; }
static void knlist_destroy(struct knlist *k) { (void)k; }
static void knlist_clear(struct knlist *k,int v) { (void)k;(void)v; }
static void sce_namedobj_init(struct handles *h) { (void)h; }
static void sce_namedobj_destroy(struct handles *h) { (void)h; }
static void sce_budget_drop(struct sce_budget *b) { assert(!b); }
static void sce_evf_detach(struct sce_evf_owner *o) { assert(!o); }
static void sce_sema_detach(struct sce_sema_owner *o) { assert(!o); }
static void sce_ipmi_detach(struct sce_ipmi_owner *o) { assert(!o); }
static void sce_scanin_detach(struct sce_proc *p) { (void)p; }
static void sce_hid_detach(struct sce_proc *p) { (void)p; }
static void orbis_gc_detach(struct sce_proc *p) { (void)p; } /* transport absent */
static void sce_mdbg_detach(struct proc *p,struct sce_proc *sp) { (void)p;(void)sp; }
static void sce_dynlib_obj_free(struct sce_obj *o) { assert(!o); }
void sce_proc_free(struct proc *);
'''
    dynlib = (REPO / 'kernel/sys/compat/sce/sce_dynlib.c').read_text()
    s += dynlib[dynlib.index('struct sce_aspace *\nsce_aspace_alloc('):
                dynlib.index('struct sce_obj *\nsce_dynlib_find_handle(')]
    return s + (REPO / 'tests/orbis/host/dmem_lifecycle.c').read_text()


class DirectLifecycle(unittest.TestCase):
    def test_exec_exit_between_lookup_and_publication_and_retained_aspace(self):
        with tempfile.TemporaryDirectory(prefix='orbis-dmem-lifecycle-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(source())
            p = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                '-Wall', '-Wextra', '-Werror', '-Wno-unused-function', '-Wno-unused-variable',
                '-fsanitize=address,undefined', str(src), '-o', str(exe)], capture_output=True, text=True)
            self.assertEqual(p.returncode, 0, p.stderr)
            p = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
            self.assertIn('dmem real lifecycle PASS', p.stdout)


if __name__ == '__main__':
    unittest.main()
