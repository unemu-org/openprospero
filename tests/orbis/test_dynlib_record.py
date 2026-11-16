"""Production XI loader-record ownership/merging and loader-return effects, host only."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_metadbg import KERNEL_WARNINGS
from xi_kernel_headers import prepare_headers

ROOT = Path(__file__).resolve().parents[2]
SCE = ROOT / 'kernel/sys/compat/sce'


def compile_run(source):
    with tempfile.TemporaryDirectory(prefix='dynrec-') as tmp:
        c, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
        c.write_text(source)
        subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra', '-Werror',
                        '-Wno-unused-function', '-fsanitize=address,undefined',
                        '-I', str(ROOT / 'kernel/sys'), str(c), '-o', str(exe)], check=True)
        subprocess.run([str(exe)], check=True, timeout=20)


OWNER_SHIM = r'''
#include <sys/types.h>
#include <sys/queue.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <stdlib.h>
#include <assert.h>
#include <errno.h>
#include <stdio.h>
#include <compat/sce/sce_xi_dynlib.h>
struct sce_thread { struct xi_dynlib_record xi_dynlib; uint64_t xi_dynlib_sequence; bool xi_call_active; };
struct sce_proc { struct {bool registered;} xi; uint64_t xi_image_epoch; };
struct proc { struct sce_proc *p_emuldata; int locked; };
struct thread { struct proc *td_proc; struct sce_thread *owner; uint64_t td_retval[2]; };
static unsigned sce_thread_slot;
#define PROC_LOCK(p) assert(!(p)->locked++)
#define PROC_UNLOCK(p) assert(!--(p)->locked)
#define osd_thread_get(t,s) ((void)(s),(t)->owner)
static uint64_t sce_thread_xi_ctx(struct thread *td) { return td->owner ? 0x1000 : 0; }
static int copy_error;
static int copyout(const void *from,void *to,size_t n) {
 if(copy_error) {memcpy(to,from,n/2);return EFAULT;} memcpy(to,from,n);return 0;
}
'''


def owner_source():
    source = (SCE / 'sce_thread.c').read_text()
    source = source[source.index('void\nsce_thread_xi_dynlib_begin('):
                    source.index('bool\nsce_thread_has_record_locked(')]
    ctl = (SCE / 'sce_xi.c').read_text()
    ctl = ctl[ctl.index('static int\nxi_dynlib_record('):
              ctl.index('static struct sysent xi_ctl_sysent')]
    return OWNER_SHIM + source + ctl


class DynlibRecord(unittest.TestCase):
    def test_bounded_merge_ownership_completion_generation_and_one_use(self):
        compile_run(owner_source() + r'''
int main(void) {
 struct sce_proc sp={.xi={true},.xi_image_epoch=100}; struct proc p={&sp,0};
 struct sce_thread a={.xi_call_active=true},b={.xi_call_active=true};
 struct thread td={.td_proc=&p,.owner=&a}, other={.td_proc=&p,.owner=&b};
 struct xi_dynlib_record out;
 sce_thread_xi_dynlib_begin(&td,100,594);
 sce_xi_dynlib_range(&td,0x1fff,8,0); /* unaligned publication touches two pages */
 assert(a.xi_dynlib.count==1 && a.xi_dynlib.ranges[0].start==0x1000 && a.xi_dynlib.ranges[0].end==0x3000);
 sce_xi_dynlib_range(&td,0x5000,1,0);
 sce_xi_dynlib_range(&td,0x3000,0x2000,0); /* bridge unsorted ranges */
 assert(a.xi_dynlib.count==1 && a.xi_dynlib.ranges[0].end==0x6000);
 sce_xi_dynlib_range(&td,0x1000,0x8000,XI_DYNLIB_FRESH);
 assert(a.xi_dynlib.count==2); /* fresh never launders an old write */
 sce_thread_xi_dynlib_begin(&other,100,595);
 sce_xi_dynlib_range(&other,0xc000,8,0);
 assert(b.xi_dynlib.count==1 && a.xi_dynlib.count==2);
 a.xi_call_active=false;
 assert(sce_thread_xi_dynlib_seal(&td)==1);
 /* Checkpoint/staging/leave never touch this independent slot. */
 assert(sce_thread_xi_dynlib_take(&td,101,1,&out)==ESTALE);
 assert(sce_thread_xi_dynlib_take(&td,100,2,&out)==ESTALE);
 register_t args[]={XI_DYNLIB_VERSION,(register_t)&out,sizeof(out),1};
 args[0]++;assert(xi_dynlib_record(&td,args)==EINVAL);args[0]--;
 assert(xi_dynlib_record(&td,args)==0 && out.count==2 && out.sequence==1 && td.td_retval[1]==100);
 assert(xi_dynlib_record(&td,args)==ESTALE);
 b.xi_call_active=false;assert(sce_thread_xi_dynlib_seal(&other)==1);
 assert(sce_thread_xi_dynlib_take(&other,100,1,&out)==0 && out.syscall==595);
 a.xi_call_active=true;sce_thread_xi_dynlib_begin(&td,100,594);
 for(unsigned i=0;i<XI_DYNLIB_CAPACITY;i++)sce_xi_dynlib_range(&td,0x10000+i*0x3000,1,0);
 assert(a.xi_dynlib.count==64 && !a.xi_dynlib.flags);
 sce_xi_dynlib_range(&td,0x1000000,1,0);
 assert(a.xi_dynlib.count==64 && (a.xi_dynlib.flags & XI_DYNLIB_FULL));
 a.xi_call_active=false;assert(sce_thread_xi_dynlib_seal(&td)==2);
 args[3]=2;copy_error=1;
 assert(xi_dynlib_record(&td,args)==EFAULT);copy_error=0;
 assert(xi_dynlib_record(&td,args)==ESTALE); /* partial read is consumed too */
 a.xi_call_active=true;sce_thread_xi_dynlib_begin(&td,100,594);
 sce_xi_dynlib_range(&td,UINT64_MAX-1,8,0);
 assert(a.xi_dynlib.flags & XI_DYNLIB_FULL);
 sce_thread_xi_dynlib_begin(&td,100,20);assert(a.xi_dynlib.sequence==0);
 /* Exec and copying-child repair allocate fresh zeroed OSD storage. */
 memset(&a,0,sizeof(a));a.xi_call_active=true;
 sce_thread_xi_dynlib_begin(&td,101,595);
 assert(a.xi_dynlib.sequence==1 && a.xi_dynlib.generation==101 && a.xi_dynlib.count==0);
 a.xi_call_active=false;sce_thread_xi_dynlib_seal(&td);
 assert(sce_thread_xi_dynlib_take(&td,100,1,&out)==ESTALE);
 assert(sce_thread_xi_dynlib_take(&td,101,1,&out)==0);
 puts("dynrec bounded ownership, stale, overflow and partial delivery PASS");
}
''')

    def test_load_duplicate_partial_copyout_rollback_and_unload_empty(self):
        source = (SCE / 'sce_dynlib_sys.c').read_text()
        load = source[source.index('int\nsys_dynlib_load_prx('):source.index('/* 591 dynlib_dlsym')]
        # Use production begin/add/seal/take with loader service doubles. The
        # return hook seals errors, including failures before the aspace lock.
        shim = owner_source().replace('struct sce_proc { struct {bool registered;} xi; uint64_t xi_image_epoch; };', r'''
struct sx {int held;};
struct sce_obj {TAILQ_ENTRY(sce_obj) link; int handle,refs;bool relocated,is_exec,is_libkernel,unloaded;};
TAILQ_HEAD(sce_obj_list,sce_obj);
struct sce_aspace {struct sx lock;struct sce_obj *static_exec;struct sce_obj_list objs;};
struct sce_proc {struct {bool registered;} xi;uint64_t xi_image_epoch;struct sx lock;char sandbox_word[8];bool title;struct sce_aspace *aspace;};
''')
        shim += r'''
#define SCE_SANDBOX_WORD_LEN 7
#define SCE_ROLE_MODULE 1
#define MAXPATHLEN 1024
#define M_TEMP 0
#define M_WAITOK 0
#define malloc(n,t,f) malloc(n)
#define free(p,t) free(p)
struct dynlib_load_prx_args {char *path;int flags;int *handle;};
struct dynlib_unload_prx_args {int handle,flags;};
static struct sce_proc *current;
static struct sce_obj object={.handle=7,.refs=1,.relocated=true};
static int path_error,lock_error,load_error,bind_error;
static bool duplicate;
static struct thread *calling;
static void sx_slock(struct sx *s){s->held++;}
static void sx_sunlock(struct sx *s){s->held--;}
static void sx_xunlock(struct sx *s){assert(s->held==1);s->held=0;}
static int sce_aspace_xlock(struct sce_aspace *s){if(lock_error)return lock_error;s->lock.held=1;return 0;}
static struct sce_proc *sce_proc_get(struct proc *p){(void)p;return current;}
static int copyinstr(const void *a,void *b,size_t n,void *x){(void)n;(void)x;if(path_error)return path_error;strcpy(b,a);return 0;}
static struct sce_obj *sce_find_path(struct sce_proc *s,char *p){(void)s;(void)p;return duplicate?&object:NULL;}
static int sce_dynlib_load_path(struct thread *t,struct sce_proc *s,char *p,bool title,int role,struct sce_obj **o){
 (void)s;(void)p;(void)title;(void)role;*o=&object;
 sce_xi_dynlib_range(t,0x10000,0x10000,XI_DYNLIB_FRESH);return load_error;
}
static int sce_load_graph(struct thread *t,struct sce_proc *s,char *w,bool title){(void)t;(void)s;(void)w;(void)title;return 0;}
static int sce_dynlib_relocate_pending(struct thread *t,struct sce_proc *s){(void)t;(void)s;return 0;}
static int sce_dynlib_bind_pending(struct thread *t,struct sce_proc *s,struct sce_obj *o){(void)s;(void)o;sce_xi_dynlib_range(t,0x2fff,8,0);return bind_error;}
static void sce_dynlib_unload_after(struct thread *t,struct sce_proc *s,struct sce_obj *o){(void)s;(void)o;sce_xi_dynlib_range(t,0x10000,0x10000,0);}
static void sce_dynlib_settle(struct sce_proc *s){(void)s;}
static struct sce_obj *sce_dynlib_find_handle(struct sce_proc *s,int h){(void)s;return h==7?&object:NULL;}
/* Handle user memory is writable test storage. Verify the attempted write was
 * recorded before invoking the potentially partial copyout, after unlocking. */
static int handle_copyout(const void *a,void *b,size_t n){
 assert(!current->aspace->lock.held && calling->owner->xi_call_active);
 bool found=false;for(unsigned i=0;i<calling->owner->xi_dynlib.count;i++){
  struct xi_dynlib_range *v=&calling->owner->xi_dynlib.ranges[i];
  if(v->start<=(uintptr_t)b && v->end>=(uintptr_t)b+n)found=true;
 }
 assert(found);return copyout(a,b,n);
}
#define copyout handle_copyout
'''
        compile_run(shim + load + r'''
int main(void){
 struct sce_aspace as={0};TAILQ_INIT(&as.objs);
 struct sce_proc sp={.xi={true},.xi_image_epoch=10,.aspace=&as};current=&sp;
 struct proc p={&sp,0};struct sce_thread owner={.xi_call_active=true};
 struct thread td={.td_proc=&p,.owner=&owner};calling=&td;
 int handle=0;struct dynlib_load_prx_args a={"module",0,&handle};
 duplicate=true;sce_thread_xi_dynlib_begin(&td,10,594);
 assert(sys_dynlib_load_prx(&td,&a)==0 && handle==7 && owner.xi_dynlib.count==1);
 copy_error=1;sce_thread_xi_dynlib_begin(&td,10,594);
 assert(sys_dynlib_load_prx(&td,&a)==EFAULT && owner.xi_dynlib.count==1);copy_error=0;
 duplicate=false;load_error=ENOEXEC;sce_thread_xi_dynlib_begin(&td,10,594);
 assert(sys_dynlib_load_prx(&td,&a)==ENOEXEC && owner.xi_dynlib.count==2);
 owner.xi_call_active=false;assert(sce_thread_xi_dynlib_seal(&td)>0);
 owner.xi_call_active=true;path_error=EFAULT;sce_thread_xi_dynlib_begin(&td,10,594);
 assert(sys_dynlib_load_prx(&td,&a)==EFAULT && !owner.xi_dynlib.count);
 owner.xi_call_active=false;assert(sce_thread_xi_dynlib_seal(&td)>0);
 owner.xi_call_active=true;path_error=0;lock_error=EINTR;sce_thread_xi_dynlib_begin(&td,10,595);
 struct dynlib_unload_prx_args u={7,0};assert(sys_dynlib_unload_prx(&td,&u)==EINTR);
 owner.xi_call_active=false;assert(sce_thread_xi_dynlib_seal(&td)>0);
 owner.xi_call_active=true;lock_error=0;object.refs=2;sce_thread_xi_dynlib_begin(&td,10,595);
 assert(sys_dynlib_unload_prx(&td,&u)==0 && object.refs==1 && !owner.xi_dynlib.count);
 sce_thread_xi_dynlib_begin(&td,10,595);
 assert(sys_dynlib_unload_prx(&td,&u)==0 && object.unloaded && owner.xi_dynlib.count==1);
 puts("dynrec duplicate output, partial error, rollback and unload PASS");
}
''')

    def test_reservation_whole_span_and_real_rollback_removals(self):
        source = (SCE / 'sce_dynlib.c').read_text()
        reserve = source[source.index('\t/* Reserve the span:'):source.index('\t/* Fill the segments')]
        rollback = source[source.index('void\nsce_dynlib_unload_after('):
                          source.index('int\nsce_dynlib_relocate_pending(')]
        compile_run(r'''
#include <sys/queue.h>
#include <stdint.h>
#include <stdbool.h>
#include <assert.h>
#include <errno.h>
#include <stdio.h>
#include <compat/sce/sce_xi_dynlib.h>
#define ET_EXEC 2
#define SCE_EXEC_BASE 0x400000
#define SCE_MODULE_HINT 0x1000000
#define SCE_PAGE_SHIFT 14
#define VM_MAXUSER_ADDRESS (1ULL << 47)
#define VM_PROT_READ 1
#define VM_PROT_WRITE 2
#define VM_PROT_ALL 7
#define MAP_CHECK_EXCL 1
#define VMFS_ALIGNED_SPACE(x) (x)
#define KERN_SUCCESS 0
#define SA_XLOCKED 1
struct sce_obj {TAILQ_ENTRY(sce_obj) link;uint64_t base,size,map_start,map_end,plt_thunks,plt_thunks_end;};
TAILQ_HEAD(sce_obj_list,sce_obj);
struct sce_aspace {int lock;struct sce_obj *static_exec;struct sce_obj_list objs;};
struct sce_proc {struct sce_aspace *aspace;};
struct vmspace {int vm_map;};struct proc {struct vmspace *p_vmspace;};struct thread {struct proc *td_proc;};
typedef int *vm_map_t;
static struct xi_dynlib_record record={.sequence=1};
static int fail_map,removals,frees;
static void sce_xi_dynlib_range(struct thread *t,uint64_t a,uint64_t n,uint32_t f){(void)t;xi_dynlib_add(&record,a,n,f);}
static void sx_assert(int *p,int kind){assert(*p && kind==SA_XLOCKED);}
static void sce_dynlib_obj_free(struct sce_obj *o){assert(o);frees++;}
static int vm_mmap_to_errno(int v){return v;}
static int vm_map_fixed(vm_map_t m,void *o,int offset,uint64_t a,uint64_t n,int p,int max,int flags){
 (void)m;(void)o;(void)offset;(void)a;(void)n;(void)p;(void)max;(void)flags;return fail_map;
}
static int vm_map_find(vm_map_t m,void *o,int off,uint64_t *a,uint64_t n,int limit,int align,int p,int max,int flags){
 (void)a;(void)limit;(void)align;return vm_map_fixed(m,o,off,0,n,p,max,flags);
}
static int vm_map_remove(vm_map_t m,uint64_t a,uint64_t end){
 (void)m;bool found=false;assert(end>a);
 for(unsigned i=0;i<record.count;i++)if(record.ranges[i].start<=a && record.ranges[i].end>=end)found=true;
 assert(found);removals++;return 0;
}
static int reserve(struct thread *td,struct sce_obj *obj,bool is_exec,uint64_t lo,uint64_t hi){
 (void)td;vm_map_t map=0;struct {int e_type;} ehdr={.e_type=3};
 uint64_t addr;int rv,error=0;const char *why=0;bool have_tls;
''' + reserve + r'''
 (void)have_tls;return 0;
out_free:(void)why;return error;
}
''' + rollback + r'''
int main(void){
 struct vmspace vm={0};struct proc p={&vm};struct thread td={&p};struct sce_obj o={0};
 assert(!reserve(&td,&o,false,0,0x18000));
 assert(record.count==1 && record.ranges[0].start==SCE_MODULE_HINT && record.ranges[0].end==SCE_MODULE_HINT+0x18000 && record.ranges[0].flags==XI_DYNLIB_FRESH);
 /* Entire span includes gaps/BSS, before any file fill or relocations. */
 struct sce_aspace as={.lock=1};TAILQ_INIT(&as.objs);struct sce_proc sp={&as};
 o.plt_thunks=0x2000000;o.plt_thunks_end=o.plt_thunks+0x4000;
 TAILQ_INSERT_TAIL(&as.objs,&o,link);
 sce_dynlib_unload_after(&td,&sp,NULL);
 assert(TAILQ_EMPTY(&as.objs) && removals==2 && frees==1 && record.count==3);
 record=(struct xi_dynlib_record){.sequence=2};fail_map=ENOMEM;
 assert(reserve(&td,&o,false,0,0x18000)==ENOMEM && record.count==0);
 puts("dynrec fresh whole image, thunk and rollback removals PASS");
}
''')

    def test_kernel_syntax_both_architectures(self):
        freebsd = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()
        for arch, target in (('amd64', 'x86_64'), ('arm64', 'aarch64')):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory(prefix='dynrec-headers-') as tmp:
                includes = prepare_headers(tmp, freebsd, arch=arch)
                flags = [shutil.which('clang'), '-target', target + '-unknown-freebsd15',
                         '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc',
                         *KERNEL_WARNINGS, *includes, '-I', str(freebsd / 'sys'),
                         '-I', str(freebsd / 'include'), '-I', str(ROOT / 'kernel/sys'),
                         '-D_KERNEL', '-DKLD_MODULE', '-DWITNESS', '-DINVARIANTS',
                         '-D__printf__=__freebsd_kprintf__']
                for name in ('sce_xi.c', 'sce_thread.c', 'sce_xi_signal.c', 'sce_xi_decode.c',
                             'sce_dynlib.c', 'sce_dynlib_sys.c', 'sce_dynlib_bind.c', 'sce_dynlib_plt.c'):
                    with self.subTest(source=name):
                        result = subprocess.run([*flags, str(SCE / name)], capture_output=True, text=True)
                        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == '__main__':
    unittest.main()
