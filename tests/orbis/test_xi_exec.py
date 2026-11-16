"""Packet E: production exec selection/commit adapters, with native boundaries doubled.

These host tests prove ordering and fail-closed routing, not live fork/exec/wait.
"""
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_xi_skeleton import function

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


def run_c(source):
    with tempfile.TemporaryDirectory(prefix='xi-exec-') as tmp:
        src, exe = Path(tmp, 'exec.c'), Path(tmp, 'exec')
        src.write_text(source)
        subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra',
                        '-Werror', '-Wno-unused-function', '-g', '-O1',
                        '-fsanitize=address,undefined', '-fno-sanitize-recover=all',
                        '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
        subprocess.run([str(exe)], check=True, timeout=20)


class XiExec(unittest.TestCase):
    def test_terminal_adapter_commit_is_independent_of_old_image(self):
        source = r'''
#include <sys/types.h>
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <errno.h>
#include <signal.h>
#include <setjmp.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define KASSERT(c,m) assert(c)
#define EJUSTRETURN (-2)
#define ERESTART (-1)
#define SI_SUB_EXEC 0
#define SI_ORDER_FIRST 0
#define SYSINIT(a,b,c,d,e)
#define SYSUNINIT(a,b,c,d,e)
struct proc { bool locked; bool old_image_freed; };
struct thread { struct proc *td_proc; void *marker; };
static char reserve_storage;
static int consumed, reserve_count, syscalls, releases, published, native_error;
static int enter_error, result;
static bool replace;
static jmp_buf fatal;
#define PROC_LOCK(p) ((p)->locked = true)
static void sigexit(struct thread *td, int sig) {
 assert(td->td_proc->locked && sig == SIGABRT); longjmp(fatal, 1);
}
static unsigned osd_thread_register(void *destructor) { assert(!destructor); return 1; }
static void osd_thread_deregister(unsigned slot) { assert(slot==1); }
static void **osd_reserve(unsigned slot) {
 assert(slot==1); reserve_count++; return (void **)&reserve_storage;
}
static void osd_free_reserved(void **r) { assert(r==(void **)&reserve_storage); reserve_count--; }
static void *osd_thread_get(struct thread *td,unsigned slot) { assert(slot==1); return td->marker; }
static int osd_thread_set_reserved(struct thread *td,unsigned slot,void **r,void *v) {
 assert(slot==1); if(r) osd_free_reserved(r); td->marker=v; return 0;
}
static void osd_thread_del(struct thread *td,unsigned slot) { assert(slot==1); td->marker=NULL; }
static int sce_xi_lifecycle_exec_enter(struct thread *td) {
 assert(!td->td_proc->locked && reserve_count==1);
 if (enter_error) return enter_error;
 consumed++; return 0;
}
static void sce_xi_lifecycle_exec_failed(struct thread *td,int error) {
 assert(!td->td_proc->locked && !td->td_proc->old_image_freed);
 assert(published==1 && !td->marker); releases++; native_error=error;
}
struct sce_xi_exec_lifecycle_ops {
 int (*enter)(struct thread *);
 void (*failed)(struct thread *,int);
 void (*revoke)(struct proc *);
};
static int revocations;
static void revoke(struct proc *p) { assert(!p->old_image_freed); revocations++; }
static const struct sce_xi_exec_lifecycle_ops lifecycle_ops={
 sce_xi_lifecycle_exec_enter,sce_xi_lifecycle_exec_failed,revoke};
static void sce_xi_exec_commit(struct thread *);
static int sys_execve(struct thread *td,void *args) {
 assert(!td->td_proc->locked && reserve_count==0 && args==(void *)42);
 syscalls++;
 if (replace) { sce_xi_exec_commit(td); td->td_proc->old_image_freed=true; }
 return result;
}
'''
        source += re.sub(r'^#include[^\n]*\n', '', (SCE / 'sce_xi_exec.c').read_text(), flags=re.M)
        source += r'''
int main(void) {
 xi_exec_init(NULL);
 struct proc p={0}; struct thread td={.td_proc=&p};
 assert(sce_xi_execve(&td,(void *)42)==ENOSYS);
 assert(!td.marker && !syscalls && !reserve_count && !consumed);
 sce_xi_exec_lifecycle_ops=&lifecycle_ops;
 // No intent -> no syscall, no marker and no release.
 enter_error=EPROTO;
 assert(sce_xi_execve(&td,(void *)42)==EPROTO);
 assert(!td.marker && !syscalls && !reserve_count && !consumed);
 enter_error=0;
 int errors[]={ENOENT,ENOEXEC,EFAULT,ERESTART,EINTR};
 for(unsigned i=0;i<sizeof(errors)/sizeof(errors[0]);i++) {
  published=0;result=errors[i];
  assert(sce_xi_execve(&td,(void *)42)==result);
  assert(!sce_xi_exec_replaced(&td,result));
  assert(!releases || releases==(int)i);
  // The real retval path must publish before this release hook.
  published=1;sce_xi_exec_failed(&td,result);
  assert(releases==(int)i+1 && native_error==result && !td.marker);
  sce_xi_exec_failed(&td,result); assert(releases==(int)i+1);
 }
 assert(syscalls==5 && consumed==5);
 // Same-sysvec/same-map replacement is detected even after all old state dies.
 result=EJUSTRETURN;replace=true;
 assert(sce_xi_execve(&td,(void *)42)==EJUSTRETURN);
 assert(p.old_image_freed && sce_xi_exec_replaced(&td,EJUSTRETURN));
 assert(!td.marker && !sce_xi_exec_replaced(&td,EJUSTRETURN));
 assert(releases==5 && syscalls==6 && consumed==6);
 // Postcommit error must never fall through to old-context publication.
 p.old_image_freed=false;result=ENOEXEC;
 assert(sce_xi_execve(&td,(void *)42)==ENOEXEC);
 if (!setjmp(fatal)) { sce_xi_exec_replaced(&td,ENOEXEC); assert(0); }
 assert(p.old_image_freed && releases==5 && revocations==2);
 p.old_image_freed=false; sce_xi_exec_proc_exit(&p); assert(revocations==3);
 xi_exec_uninit(NULL);
 return 0;
}
'''
        run_c(source)

    def test_manifest_atomicity_vnode_identity_and_selection_snapshot(self):
        xi = (SCE / 'sce_xi.c').read_text()
        source = r'''
#include <sys/types.h>
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <errno.h>
#define MAXPATHLEN 256
#define NAME_MAX 255
#define XI_EXEC_MANIFEST_MAX 32
#define XI_EXEC_MANIFEST_SIZE (XI_EXEC_MANIFEST_MAX * (MAXPATHLEN + 18) + 1)
#define XI_EXEC_TRANSLATED 1
#define XI_EXEC_NATIVE_ORACLE 2
#define M_TEMP 0
#define M_WAITOK 0
#define VREG 1
#define MNT_NOEXEC 4
#define LOOKUP 0
#define FOLLOW 1
#define LOCKLEAF 2
#define LOCKSHARED 4
#define UIO_SYSSPACE 0
#define NDINIT(nd,op,flags,seg,path) ((nd)->path=(path))
#define NDFREE_PNBUF(nd) ((void)(nd))
struct mount { int mnt_flag; };
struct vnode { int v_type, refs; struct mount *v_mount; };
static struct mount mount;
static struct vnode a={VREG,0,&mount},b={VREG,0,&mount},c={VREG,0,&mount},t={VREG,0,&mount},extra[33];
struct nameidata { const char *path; struct vnode *ni_vp; };
static int xi_lock;
static void sx_slock(int *p) { assert(!*p); *p=1; }
static void sx_sunlock(int *p) { assert(*p); *p=0; }
#define sx_xlock sx_slock
#define sx_xunlock sx_sunlock
static void vref(struct vnode *v) { v->refs++; }
static void vrele(struct vnode *v) { assert(!xi_lock && v->refs>0); v->refs--; }
static void vput(struct vnode *v) { vrele(v); }
static int namei(struct nameidata *n) {
 assert(!xi_lock);
 n->ni_vp=!strcmp(n->path,"/a")||!strcmp(n->path,"/alias")?&a:
   !strcmp(n->path,"/b")?&b:!strcmp(n->path,"/c")?&c:NULL;
 unsigned row;
 if (!n->ni_vp && sscanf(n->path,"/row/%u",&row)==1 && row<33) n->ni_vp=&extra[row];
 if(!n->ni_vp) return ENOENT; vref(n->ni_vp); return 0;
}
#define strlcpy test_strlcpy
static size_t strlcpy(char *d,const char *s,size_t n) {
 size_t len=strlen(s); if(n) { size_t l=len<n-1?len:n-1;memcpy(d,s,l);d[l]=0;} return len;
}
static void *kmalloc(size_t n,int type,int flags) { (void)type;(void)flags; return malloc(n); }
static char *kstrdup(const char *s,int type) { (void)type;return strdup(s); }
static void kfree(void *p,int type) { (void)type;free(p); }
#define malloc kmalloc
#define strdup kstrdup
#define free kfree
struct sysctl_req { void *newptr; int error; };
#define SYSCTL_HANDLER_ARGS void *oidp, struct sysctl_req *req
static int sysctl_handle_string(void *o,char *buf,size_t size,struct sysctl_req *r) {
 (void)o;assert(!xi_lock);if(r->newptr)strlcpy(buf,r->newptr,size);return r->error;
}
struct sysentvec { int unused; };
static struct sysentvec sony,native;
static struct sysentvec *sce_exec_sysvec = &sony;
struct sce_proc { struct { bool selected; } xi; };
struct proc { struct sysentvec *p_sysent; bool translated; struct sce_proc *p_emuldata; };
static bool sce_xi_translated(struct proc *p) { assert(p->p_sysent==&sony);return p->translated; }
struct image_args { const char *fname; };
struct image_params { struct proc *proc; struct vnode *vp; struct image_args *args; };
struct sce_xi_exec_selection { struct vnode *translator; uint32_t start_flags; bool selected; };
struct xi_exec_destination { struct vnode *vp; uint32_t mode; };
static struct xi_exec_destination xi_destinations[XI_EXEC_MANIFEST_MAX];
static unsigned xi_destination_count;
static char xi_manifest[XI_EXEC_MANIFEST_SIZE];
static struct vnode *xi_vp;
static int xi_start_flags;
static int xi_exec_strict;
static int xi_exec_translate_all;
static int sysctl_handle_int(void *o,int *value,int arg,struct sysctl_req *r) {
 (void)o;(void)arg;assert(!xi_lock);if(r->newptr)*value=*(int *)r->newptr;return r->error;
}
'''
        for name in ('xi_manifest_row', 'xi_sysctl_exec_manifest', 'xi_sysctl_exec_strict',
                     'xi_sysctl_exec_translate_all', 'sce_xi_exec_select_image'):
            source += function(xi, name)
        source += r'''
static int manifest(const char *s) {
 struct sysctl_req r={.newptr=(void *)s};return xi_sysctl_exec_manifest(NULL,&r);
}
int main(void) {
 struct sce_proc state={0};
 struct proc p={&sony,true,&state};struct image_args args={"/a"};
 struct image_params img={&p,&a,&args};struct sce_xi_exec_selection selected;
 // Translated sources stay strict even with the amd64 native default.
 xi_vp=&t;xi_start_flags=123;
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC);
 p.p_sysent=&native;p.translated=false;
 assert(!xi_exec_strict);
 assert(!sce_xi_exec_select_image(&img,&selected));
 assert(!selected.translator && t.refs==0);
 // Never-selected Sony chains retain the native default.
 p.p_sysent=&sony;
 assert(!sce_xi_exec_select_image(&img,&selected) && !selected.translator);
 p.p_sysent=&native;
 xi_vp=NULL;
 assert(!sce_xi_exec_select_image(&img,&selected) && !selected.translator);
 xi_vp=&t;
 int strict=1;struct sysctl_req req={.newptr=&strict};
 assert(!xi_sysctl_exec_strict(NULL,&req));
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC);
 strict=2;assert(xi_sysctl_exec_strict(NULL,&req)==EINVAL && xi_exec_strict==1);
 strict=0;req.error=EFAULT;
 assert(xi_sysctl_exec_strict(NULL,&req)==EFAULT && xi_exec_strict==1);
 req.error=0;
 // Strict native initial launch still requires its explicit oracle row.
 assert(!manifest("native-oracle\t/a\n"));
 assert(!sce_xi_exec_select_image(&img,&selected));
 assert(!selected.translator && selected.start_flags==123 && t.refs==0);
 // Authorizing one fixture cannot admit another helper or a replacement vnode.
 img.vp=&b;
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC);
 img.vp=&a;
 assert(!manifest(""));
 assert(a.refs==0 && !xi_destination_count);
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC);
 p.p_sysent=&sony;p.translated=true;
 assert(!manifest("translated\t/a\nnative-oracle\t/b\n"));
 assert(a.refs==1 && b.refs==1 && xi_destination_count==2);
 // Path spelling, rename and fd lookup cannot alter a vnode's decision.
 args.fname="/renamed";
 assert(!sce_xi_exec_select_image(&img,&selected));
 assert(selected.translator==&t && selected.start_flags==123);
 xi_vp=NULL;xi_start_flags=456; // selected reference/configuration survives changes
 assert(selected.translator==&t && selected.start_flags==123);vrele(selected.translator);
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC); // missing translator
 img.vp=&b;args.fname=NULL;
 assert(!sce_xi_exec_select_image(&img,&selected) && !selected.translator);
 img.vp=&c;args.fname="/a";
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC); // same name, wrong vnode
 // Malformed/unresolvable/duplicate aliases leave previous manifest and refs intact.
 const char *bad[]={"native\t/a", "translated a", "translated\trelative", "\n",
  "translated\t/a\n\n", "translated\t/a\tnative-oracle", "translated\t/missing",
  "translated\t/a\nnative-oracle\t/alias", "translated\t/c\ninvalid\t/a"};
 for(unsigned i=0;i<sizeof(bad)/sizeof(bad[0]);i++) {
  assert(manifest(bad[i])!=0);
  assert(xi_destination_count==2 && a.refs==1 && b.refs==1 && c.refs==0 && t.refs==0);
 }
 char many[XI_EXEC_MANIFEST_SIZE]={0};
 // The row limit is checked before resolving the 33rd distinct row.
 for(unsigned i=0;i<33;i++) {
  extra[i]=(struct vnode){VREG,0,&mount};
  char row[50];snprintf(row,sizeof(row),"translated\t/row/%u\n",i);strcat(many,row);
 }
 assert(manifest(many)==E2BIG && a.refs==1 && xi_destination_count==2);
 for(unsigned i=0;i<33;i++) assert(extra[i].refs==0);
 assert(!manifest("native-oracle\t/c"));
 assert(a.refs==0 && b.refs==0 && c.refs==1);
 assert(!manifest(""));assert(c.refs==0 && !xi_destination_count);
 // Clearing policy stays refused under strict mode and from a translated source.
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC);
 assert(!xi_sysctl_exec_strict(NULL,&req) && !xi_exec_strict);
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC);
 p.translated=false;
 assert(!sce_xi_exec_select_image(&img,&selected) && !selected.translator);
 // Explicit translated destinations never fall back, even in native-default mode.
 assert(!manifest("translated\t/c"));
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC);
 assert(!manifest(""));
 // System boot: unnamed images translate; manifest rows keep their decision.
 int all=2;struct sysctl_req treq={.newptr=&all};
 assert(xi_sysctl_exec_translate_all(NULL,&treq)==EINVAL && !xi_exec_translate_all);
 all=1;assert(!xi_sysctl_exec_translate_all(NULL,&treq) && xi_exec_translate_all==1);
 xi_vp=&t;p.translated=true;img.vp=&c;
 assert(!sce_xi_exec_select_image(&img,&selected) && selected.translator==&t && selected.selected);
 vrele(selected.translator);
 assert(!manifest("native-oracle\t/c"));
 assert(!sce_xi_exec_select_image(&img,&selected) && !selected.translator);
 assert(!manifest(""));
 xi_vp=NULL;
 assert(sce_xi_exec_select_image(&img,&selected)==ENOEXEC); // no translator
 all=0;assert(!xi_sysctl_exec_translate_all(NULL,&treq) && !xi_exec_translate_all);
 xi_vp=&t;p.translated=false;
 return 0;
}
'''
        activation = re.search(r'sp->xi.selected = selection.selected;',
                               (SCE / 'imgact_sce.c').read_text()).group()
        chain = r'''
 // Execute actual selector and activation assignment with exec_strict=0.
 assert(!xi_exec_strict);
 assert(!manifest("translated\t/a\nnative-oracle\t/b\n"));
 xi_vp=&t;
 struct sce_proc *sp=&state;
 struct sce_xi_exec_selection selection;
 for (int translated=0; translated<2; translated++) {
  p.p_sysent=&native;p.translated=false;state.xi.selected=false;
  if (translated) {
   img.vp=&a;
   assert(!sce_xi_exec_select_image(&img,&selection) && selection.translator==&t);
   vrele(selection.translator);
   memset(&state,0,sizeof(state));
   ACTIVATION
   p.p_sysent=&sony;p.translated=true;
  }
  img.vp=&b;
  assert(!sce_xi_exec_select_image(&img,&selection) && !selection.translator);
  memset(&state,0,sizeof(state)); // old emuldata dies at activation
  ACTIVATION
  p.p_sysent=&sony;p.translated=false;
  assert(state.xi.selected); // oracle identity survives activation
  img.vp=&c;
  assert(sce_xi_exec_select_image(&img,&selection)==ENOEXEC);
 }
 // Never selected -> unselected remains native, across repeated activation.
 state.xi.selected=false;
 for (int i=0;i<2;i++) {
  assert(!sce_xi_exec_select_image(&img,&selection) && !selection.translator);
  memset(&state,0,sizeof(state));
  ACTIVATION
  assert(!state.xi.selected);
 }
 assert(!manifest(""));
'''.replace('ACTIVATION', activation)
        prefix, suffix = source.rsplit(' return 0;\n}\n', 1)
        source = prefix + chain + ' return 0;\n}\n' + suffix
        # NDINIT's path argument must not replace the structure member token.
        source = source.replace('#define NDINIT(nd,op,flags,seg,path) ((nd)->path=(path))',
                                '#define NDINIT(nd,op,flags,seg,p) ((nd)->path=(p))')
        run_c(source)

    def test_arm64_exec_policy_is_always_strict(self):
        source = r"""
#define SCE_HOST_ARM64 1
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <errno.h>
#define XI_EXEC_TRANSLATED 1
#define XI_EXEC_NATIVE_ORACLE 2
#define MAXPATHLEN 1024
static int xi_lock, xi_exec_strict=1;
#define sx_slock(p) ((void)(p))
#define sx_sunlock(p) ((void)(p))
#define sx_xlock(p) ((void)(p))
#define sx_xunlock(p) ((void)(p))
struct request {void *newptr; int value;};
#define SYSCTL_HANDLER_ARGS void *oidp, struct request *req
static int sysctl_handle_int(void *oid, int *v, int n, struct request *req) {
 (void)oid; (void)n; if(req->newptr)*v=req->value; else req->value=*v;return 0;
}
"""
        production = (SCE / 'sce_xi.c').read_text()
        for name in ('xi_manifest_row', 'xi_sysctl_exec_strict'):
            source += function(production, name).replace('#define SCE_HOST_AMD64 1', '')
        source += r"""
int main(void) {
 struct request req={.newptr=&req,.value=0};
 assert(xi_sysctl_exec_strict(0,&req)==EPERM && xi_exec_strict==1);
 req.value=1;assert(!xi_sysctl_exec_strict(0,&req) && xi_exec_strict==1);
 req.newptr=0;req.value=0;assert(!xi_sysctl_exec_strict(0,&req) && req.value==1);
 char native[]="native-oracle\t/own-fixture", translated[]="translated\t/own-fixture";
 char *cursor=native,*path=0;uint32_t mode=0;
 assert(xi_manifest_row(&cursor,&mode,&path)==ENOEXEC);
 cursor=translated;assert(!xi_manifest_row(&cursor,&mode,&path));
 assert(mode==XI_EXEC_TRANSLATED && !strcmp(path,"/own-fixture"));
 return 0;
}
"""
        run_c(source)

    def test_terminal_transitions_on_shared_lifecycle_descriptor(self):
        run_c(r''' 
#include <sys/types.h>
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <errno.h>
#undef ERESTART
#define ERESTART (-1)
#define EJUSTRETURN (-2)
#include <compat/sce/sce_xi.h>
#include <compat/sce/sce_xi_exec_state.h>
int main(void) {
 struct xi_lifecycle v={.xl_size=256,.xl_version=5,
  .xl_kind=XI_LIFECYCLE_KIND_EXEC,.xl_guest_number=59,
  .xl_image_epoch=10,.xl_lifecycle_epoch=20,.xl_coordinator_tid=30,
  .xl_coordinator_generation=40,.xl_phase=XI_LIFECYCLE_PHASE_PREPARING,
  .xl_guest_args={1,2,3,4,5,6},.xl_participant_count=100,.xl_quiescent_count=0};
 struct xi_lifecycle q=v, old=v;
 q.xl_flags=XI_LIFECYCLE_F_EXEC_TERMINAL;
 q.xl_image_epoch++;
 assert(xi_exec_arm(&v,&q,30,40)==ESTALE && !memcmp(&v,&old,sizeof(v)));
 q.xl_image_epoch--;q.xl_flags=XI_LIFECYCLE_F_ENGINE_DISPOSED;
 assert(xi_exec_arm(&v,&q,30,40)==EINVAL && !memcmp(&v,&old,sizeof(v)));
 q.xl_flags=XI_LIFECYCLE_F_EXEC_TERMINAL;
 assert(xi_exec_arm(&v,&q,31,40)==EPROTO);
 assert(xi_exec_arm(&v,&q,30,41)==ESTALE);
 assert(!xi_exec_arm(&v,&q,30,40)); // no peer ACK barrier for terminal exec
 assert(v.xl_phase==XI_LIFECYCLE_PHASE_ARMED);
 assert(xi_exec_arm(&v,&q,30,40)==EALREADY);
 uint64_t changed[6]={1,2,3,4,5,7};old=v;
 assert(xi_exec_consume(&v,10,30,40,changed)==EPROTO && !memcmp(&v,&old,sizeof(v)));
 assert(xi_exec_consume(&v,11,30,40,v.xl_guest_args)==ESTALE);
 assert(!xi_exec_consume(&v,10,30,40,v.xl_guest_args));
 assert(xi_exec_consume(&v,10,30,40,v.xl_guest_args)==EALREADY);
 old=v;assert(xi_exec_failed(&v,EJUSTRETURN)==EPROTO && !memcmp(&v,&old,sizeof(v)));
 assert(xi_exec_failed(&v,0)==EPROTO && !memcmp(&v,&old,sizeof(v)));
 int errors[]={ENOENT,ENOEXEC,EFAULT,EINTR,ERESTART};
 for(unsigned i=0;i<sizeof(errors)/sizeof(errors[0]);i++) {
  v=old;assert(!xi_exec_failed(&v,errors[i]));
  assert(v.xl_phase==XI_LIFECYCLE_PHASE_RELEASED && !v.xl_child_pid);
  assert(v.xl_native_error==errors[i]);
  assert(v.xl_status==(errors[i]==ERESTART?0:(uint32_t)errors[i]));
  assert(xi_exec_consume(&v,10,30,40,v.xl_guest_args)==EALREADY);
  assert(xi_exec_failed(&v,errors[i])==EPROTO);
 }
 // Pre-consume abort does not release gates; FINISH_ROLLBACK asserts usability.
 v=old;v.xl_phase=XI_LIFECYCLE_PHASE_ABORTING;q=v;
 q.xl_command=XI_LIFECYCLE_FINISH_COMMIT;q.xl_flags=0;old=v;
 assert(xi_exec_rollback(&v,&q,30,40)==EINVAL && !memcmp(&v,&old,sizeof(v)));
 q.xl_command=XI_LIFECYCLE_FINISH_ROLLBACK;
 q.xl_flags=XI_LIFECYCLE_F_REBUILT|XI_LIFECYCLE_F_TOKENS_DRAINED;
 assert(!xi_exec_rollback(&v,&q,30,40));
 assert(v.xl_phase==XI_LIFECYCLE_PHASE_RELEASED && v.xl_quiescent_count==0);
 return 0;
}
''')

    def test_freebsd_header_syntax(self):
        from xi_kernel_headers import prepare_headers
        freebsd = REPO.parent.parent / 'freebsd-src'
        if not (freebsd / 'sys/sys/proc.h').exists():
            self.skipTest('FreeBSD headers unavailable')
        with tempfile.TemporaryDirectory(prefix='xi-exec-syntax-') as tmp:
            flags = [shutil.which('clang'), '-target', 'x86_64-unknown-freebsd15',
                     '-ffreestanding', '-fsyntax-only', '-std=gnu17', '-nostdinc',
                     '-Wall', '-Wextra', '-Werror', '-Wno-unused-parameter',
                     '-Wno-sign-compare', '-Wno-missing-field-initializers',
                     *prepare_headers(tmp, freebsd),
                     '-I', str(freebsd / 'sys'), '-I', str(freebsd / 'include'),
                     '-I', str(REPO / 'kernel/sys'), '-D_KERNEL', '-DKLD_MODULE',
                     '-DWITNESS', '-DINVARIANTS', '-D__printf__=__freebsd_kprintf__']
            for name in ('sce/sce_xi.c', 'sce/sce_xi_exec.c', 'sce/imgact_sce.c',
                         'orbis/orbis_sysvec.c'):
                with self.subTest(source=name):
                    result = subprocess.run([*flags, str(REPO / 'kernel/sys/compat' / name)],
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)

    def test_loader_and_retval_commit_order(self):
        xi = (SCE / 'sce_xi.c').read_text()
        loader = (SCE / 'imgact_sce.c').read_text()
        sysvec = (REPO / 'kernel/sys/compat/orbis/orbis_sysvec.c').read_text()
        self.assertLess(loader.index('sce_xi_exec_select_image('), loader.index('error = exec_new_vmspace('))
        commit = function(sysvec, 'orbis_onexec_old')
        self.assertLess(commit.index('sce_xi_exec_commit('), commit.index('sce_thread_exec('))
        self.assertLess(commit.index('sce_xi_exec_commit('), commit.index('sce_proc_free('))
        retval = function(xi, 'sce_xi_set_syscall_retval')
        self.assertLess(retval.index('sce_xi_exec_replaced('), retval.index('sce_thread_xi_leave('))
        self.assertLess(retval.index('sce_xi_publish('), retval.index('sce_xi_exec_failed('))
        self.assertLess(retval.index('sce_xi_exec_failed('), retval.index('sce_xi_signal_return('))
        self.assertIn('.sy_narg = 3, .sy_call = sce_xi_execve', xi)
        self.assertIn('.sy_auevent = AUE_EXECVE', xi)
        self.assertIn('d.code == 59', function(xi, 'sce_xi_fetch_syscall_args'))
        # No synthetic children/wait state or cooperative terminal barrier in E.
        terminal = (SCE / 'sce_xi_exec.c').read_text()
        for forbidden in ('pthread_join(', 'thread_single(', 'sce_xi_publish(', 'kern_wait(', 'wait4('):
            self.assertNotIn(forbidden, terminal)


if __name__ == '__main__':
    unittest.main()
