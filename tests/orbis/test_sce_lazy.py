"""Execute the production late-write planner and private diagnostic with VM doubles."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]

class LazyBinding(unittest.TestCase):
    def test_pinning_transaction_unload_data_guard_and_once_per_import_fault(self):
        source = (ROOT / "kernel/sys/compat/sce/sce_dynlib_bind.c").read_text()
        source = source[source.index("struct sce_bind_write {"):]
        shim = r'''
#include <sys/queue.h>
#include <stdint.h>
#include <compat/sce/sce_xi_dynlib.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <stdarg.h>
#include <assert.h>
#include <errno.h>
#define VM_MAXUSER_ADDRESS UINTPTR_MAX
#define PAGE_MASK 4095
#define PAGE_SIZE 4096
#define MIN(a,b) ((a)<(b)?(a):(b))
#define trunc_page(x) ((x)&~(uintptr_t)PAGE_MASK)
#define VM_PROT_COPY 16
#define VM_PROT_READ 1
#define VM_FAULT_DIRTY 1
#define KERN_SUCCESS 0
#define KERN_RESOURCE_SHORTAGE 6
#define PQ_ACTIVE 0
#define SA_XLOCKED 1
#define SCE_DYNLIB_NAME_MAX 256
#define SCE_UNRESOLVED_JUMP_BASE UINT64_C(0xeffffffe00000000)
#define R_X86_64_64 1
#define R_X86_64_JMP_SLOT 7
#define R_X86_64_RELATIVE 8
#define R_X86_64_NONE 0
#define ELF64_R_SYM(x) ((x)>>32)
#define ELF64_R_TYPE(x) ((uint32_t)(x))
#define T_PROTFLT 9
#define SCE_HOST_AMD64 1
#define SCE_TRAP_PROTFLT 9
#define SCE_DYNLIB_MAX_JMPREL 8192
#define INT_MAX 2147483647
#define SIGBUS 10
#define BUS_OBJERR 3
typedef struct {int ksi_signo,ksi_code,ksi_trapno;void *ksi_addr;} ksiginfo_t;
static void ksiginfo_init_trap(ksiginfo_t *k) { memset(k,0,sizeof(*k)); }
static int signals;
#define sce_xi_guest_trapsignal(t,k,e,a) (assert((e)==0 && (a)==0), signals++)
#define MAXCOMLEN 19
#define LOG_WARNING 1
#define M_SCE_DYNLIB 0
#define M_WAITOK 0
#define M_ZERO 0
typedef uintptr_t vm_offset_t;
typedef uintptr_t vm_page_t;
typedef struct {uint64_t r_offset,r_info;int64_t r_addend;} Elf64_Rela;
typedef struct {uint32_t st_name;} Elf64_Sym;
struct ref {int id;const char *name;};
struct sce_obj {
 TAILQ_ENTRY(sce_obj) link;
 bool unloaded,relocated,plt_ready,plt_compact[8192];int handle;
 uintptr_t plt_cont[8192];
 vm_offset_t base,text_start,text_end;
 struct {vm_offset_t start,end;} wsegs[2]; int nwsegs;
 size_t nrela,njmprel,nplt_rela,nsyms,strsz;
 uint32_t plt_rela[8192];
 Elf64_Rela *rela,*jmprel;Elf64_Sym *symtab;char *strtab;
 uint64_t lazy_miss_logged[128];
 struct ref module,needed[2],imports[2],exports[2];int nneeded,nimports,nexports;
};
struct sx {int held;};
struct sce_aspace {uintptr_t resolver_stub;struct sx lock;TAILQ_HEAD(,sce_obj) objs;};
struct sce_proc {struct sce_aspace *aspace;};
struct vmspace {int vm_map;};
struct proc {struct vmspace *p_vmspace;int p_pid;char p_comm[20];bool translated;};
struct frame {uintptr_t tf_rip;int tf_trapno;};
struct mock_xi_ctx {uint64_t xc_rip;bool read_error;};
struct thread {struct proc *td_proc;struct frame *td_frame;struct mock_xi_ctx *xi_ctx;};
/* sce_xi.c: translated threads read xc_rip via fueword64; absent contexts
 * and native processes use the trapframe, and a failed read returns -1. */
static uint64_t sce_xi_guest_rip(struct thread *td) {
 if(td->td_proc->translated && td->xi_ctx != NULL)
  return td->xi_ctx->read_error ? UINT64_MAX : td->xi_ctx->xc_rip;
 return td->td_frame->tf_rip;
}
static struct xi_dynlib_record record={.sequence=1};
static void sce_xi_dynlib_range(struct thread *t,uint64_t a,uint64_t n,uint32_t f){(void)t;xi_dynlib_add(&record,a,n,f);}
static void covered(uintptr_t a,size_t n){
 for(unsigned i=0;i<record.count;i++)if(record.ranges[i].start<=a && record.ranges[i].end>=a+n)return;
 assert(0 && "publication must be recorded first");
}
static struct sce_obj provider;
static struct sce_aspace sa;
static struct sce_proc sp={&sa};
static int pins,unpins,fail_pin,stores,logs,resolutions;
static char message[1024];
static void sx_assert(struct sx *s,int k) {(void)k;assert(s->held);}
static void sx_xlock(struct sx *s) {assert(!s->held);s->held=1;}
static void sx_xunlock(struct sx *s) {assert(s->held);s->held=0;}
static struct sce_obj *sce_dynlib_find_handle(struct sce_proc *s,int h) {
 struct sce_obj *o;TAILQ_FOREACH(o,&s->aspace->objs,link) if(!o->unloaded && o->handle==h)return o;return NULL;
}
static int sce_dynlib_plt_setup(struct thread *t,struct sce_proc *s,struct sce_obj *o) {(void)t;(void)s;o->plt_ready=true;return 0;}
static struct sce_proc *sce_proc_get(struct proc *p) {(void)p;return &sp;}
static int copyin(const void *p,void *q,size_t n) {memcpy(q,p,n);return 0;}
static bool sce_dynlib_function_reloc(struct sce_proc *s,struct sce_obj *o,const Elf64_Rela *r) { (void)s;return ELF64_R_TYPE(r->r_info)==7 || (o->nplt_rela && r==o->rela); }
static int sce_dynlib_binding(struct sce_proc *s,struct sce_obj *o,uint32_t idx,struct sce_obj **d,vm_offset_t *v) {
 resolutions++;(void)s;(void)o;if(idx!=1)return ENOEXEC;
 if(provider.unloaded)return ENOENT;
 *d=&provider;*v=provider.base+0x40;return 0;
}
static int vm_fault(void *map,uintptr_t at,int prot,int flags,vm_page_t *p) {
 (void)map;assert(prot==(VM_PROT_COPY|VM_PROT_READ));assert(flags==VM_FAULT_DIRTY);
 pins++;if(pins==fail_pin)return KERN_RESOURCE_SHORTAGE;*p=at;return 0;
}
static uintptr_t pmap_quick_enter_page(vm_page_t p){return p;}
static void pmap_quick_remove_page(uintptr_t p){(void)p;}
static void vm_page_unwire(vm_page_t p,int q){(void)p;(void)q;unpins++;}
static int atomic_cmpset_rel_64(volatile uint64_t *p,uint64_t old,uint64_t val) {
 covered((uintptr_t)p,8);
 assert(!((uintptr_t)p&7));assert(!fail_pin || pins<fail_pin);stores++;
 return __atomic_compare_exchange_n(p,&old,val,0,__ATOMIC_RELEASE,__ATOMIC_RELAXED);
}
static int sce_dynlib_import_name(struct sce_obj *o,const char *s,char n[12],int *l,int *m) {
 (void)o;assert(strlen(s)==15);memcpy(n,s,11);n[11]=0;*l=0;*m=1;return 0;
}
static void sce_dynlib_escape(char *d,size_t n,const char *s,size_t limit){(void)limit;snprintf(d,n,"%s",s);}
static void test_log(int level,const char *f,...) {
 (void)level;logs++;va_list ap;va_start(ap,f);vsnprintf(message,sizeof(message),f,ap);va_end(ap);
}
#define log test_log
#define mallocarray(n,s,t,f) calloc(n,s)
#define free(p,t) free(p)
'''
        adapter = r'''
static unsigned char mem[8192] __attribute__((aligned(4096)));
int main(void) {
 struct sce_obj obj={.relocated=true,.base=(uintptr_t)mem,.nwsegs=1};
 obj.module.name="importer";
 Elf64_Rela jumps[2]={{128,((uint64_t)1<<32)|7,0},{136,((uint64_t)1<<32)|7,0}};
 Elf64_Sym syms[2]={{0},{1}};char strings[]="\0AAAAAAAAAAA#A#B";
 uint64_t *slots=(void*)(mem+128);
 obj.wsegs[0].start=(uintptr_t)mem+128;obj.wsegs[0].end=(uintptr_t)mem+144;
 obj.jmprel=jumps;obj.njmprel=2;obj.symtab=syms;obj.nsyms=2;obj.strtab=strings;obj.strsz=sizeof(strings);
 obj.text_start=(uintptr_t)mem;obj.text_end=(uintptr_t)mem+64;
 obj.needed[0]=(struct ref){1,"provider"};obj.nneeded=1;
 obj.imports[0]=(struct ref){0,"library"};obj.nimports=1;
 struct vmspace vm={0};struct proc proc={.p_vmspace=&vm,.p_pid=42,.p_comm="own"};
 struct frame frame={(uintptr_t)mem,T_PROTFLT};
 struct thread td={.td_proc=&proc,.td_frame=&frame};provider.base=0x10000;
 TAILQ_INIT(&sa.objs);TAILQ_INSERT_TAIL(&sa.objs,&obj,link);sa.lock.held=1;
 obj.plt_cont[0]=(uintptr_t)mem+6;obj.plt_cont[1]=(uintptr_t)mem+22;
 slots[0]=obj.plt_cont[0];slots[1]=obj.plt_cont[1];
 fail_pin=2;assert(sce_dynlib_bind_pending(&td,&sp,NULL)==ENOMEM);
 assert(stores==0 && pins==2 && unpins==1 && slots[0]==obj.plt_cont[0]);
 fail_pin=0;pins=unpins=0;assert(sce_dynlib_bind_pending(&td,&sp,NULL)==0);
 assert(stores==2 && pins==unpins && slots[0]==0x10040 && slots[1]==0x10040);
 int previous=resolutions;assert(sce_dynlib_bind_pending(&td,&sp,NULL)==0);
 assert(resolutions==previous && stores==2);
 assert(sce_dynlib_bind_pending(&td,&sp,&provider)==0);
 assert(slots[0]==obj.plt_cont[0] && slots[1]==obj.plt_cont[1]);
 slots[1]=0xabc;assert(sce_dynlib_bind_pending(&td,&sp,NULL)==0);
 assert(slots[0]==0x10040 && slots[1]==0xabc);
 Elf64_Rela data={144,((uint64_t)1<<32)|1,0};obj.rela=&data;obj.nrela=1;
 assert(sce_dynlib_bind_pending(&td,&sp,&provider)==EBUSY && slots[0]==0x10040);
 obj.nrela=0;jumps[0].r_offset=129;
 assert(sce_dynlib_bind_pending(&td,&sp,NULL)==ENOEXEC);jumps[0].r_offset=128;
 /* An initially resolved JMP_SLOT in RELA follows unload and reload too. */
 Elf64_Rela extra={136,((uint64_t)1<<32)|7,0};
 obj.njmprel=1;obj.rela=&extra;obj.nrela=1;obj.nplt_rela=1;obj.plt_rela[0]=0;
 slots[0]=slots[1]=provider.base+0x40;
 assert(sce_dynlib_bind_pending(&td,&sp,&provider)==0);
 assert(slots[0]==obj.plt_cont[0] && slots[1]==obj.plt_cont[1]);
 provider.base=0x30000;
 assert(sce_dynlib_bind_pending(&td,&sp,NULL)==0);
 assert(slots[0]==0x30040 && slots[1]==0x30040);
 /* Absolute FUNC uses the same transaction, with addend only when bound. */
 extra.r_info=((uint64_t)1<<32)|1;extra.r_addend=19;obj.plt_compact[1]=true;
 slots[1]=obj.plt_cont[1];
 assert(sce_dynlib_bind_pending(&td,&sp,NULL)==0 && slots[1]==0x30040+19);
 assert(sce_dynlib_bind_pending(&td,&sp,&provider)==0 && slots[1]==obj.plt_cont[1]);
 extra.r_info=((uint64_t)1<<32)|6;extra.r_addend=87;
 assert(sce_dynlib_bind_pending(&td,&sp,NULL)==0 && slots[1]==0x30040);
 assert(sce_dynlib_bind_pending(&td,&sp,&provider)==0 && slots[1]==obj.plt_cont[1]);
 /* Packed absolute slots, including a split-page pointer. A failure on the
  * second page must leave every slot untouched and release earlier pins. */
 extra.r_info=((uint64_t)1<<32)|1;extra.r_addend=19;
 obj.wsegs[0].end=(uintptr_t)mem+sizeof(mem);
 for(unsigned off=137;off<=4093;off+=3956) {
  extra.r_offset=off;uint64_t value=obj.plt_cont[1];
  memset(mem+off-1,0x5a,10);memcpy(mem+off,&value,8);
  if(off==4093) {
   pins=unpins=0;fail_pin=2;
   assert(sce_dynlib_bind_pending(&td,&sp,NULL)==ENOMEM);
   memcpy(&value,mem+off,8);
   assert(value==obj.plt_cont[1] && pins==2 && unpins==1);
   fail_pin=0;
  }
  pins=unpins=0;
  assert(sce_dynlib_bind_pending(&td,&sp,NULL)==0 && pins==unpins);
  covered((uintptr_t)mem+off,8);
  memcpy(&value,mem+off,8);assert(value==0x30040+19);
  assert(mem[off-1]==0x5a && mem[off+8]==0x5a);
  assert(sce_dynlib_bind_pending(&td,&sp,&provider)==0);
  memcpy(&value,mem+off,8);assert(value==obj.plt_cont[1]);
  value=0xabc;memcpy(mem+off,&value,8);
  assert(sce_dynlib_bind_pending(&td,&sp,NULL)==0);
  memcpy(&value,mem+off,8);assert(value==0xabc);
 }
 extra.r_offset=136;
 obj.plt_cont[0]=(uintptr_t)mem+6;obj.plt_ready=true;obj.handle=3;
 sa.resolver_stub=(uintptr_t)mem+256;frame.tf_rip=sa.resolver_stub+21;
 slots[0]=obj.plt_cont[0];sa.lock.held=0;
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && logs==1 && signals==1);
 assert(!strcmp(message,"dynlib lazy-miss provider library AAAAAAAAAAA pid 42 comm own\n"
  "dynlib lazy-context importer importer handle 3 ordinal 0 provider-state absent pid 42\n"));
 assert(slots[0]==obj.plt_cont[0]);
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && logs==1 && signals==2);
 assert(sce_dynlib_lazy_miss(&td,3,1)==0 && logs==2 && signals==3);
 assert(sce_dynlib_lazy_miss(&td,3,2)==EINVAL && logs==2);
 assert(sce_dynlib_lazy_miss(&td,3,8192)==EINVAL && logs==2);
 frame.tf_rip++;assert(sce_dynlib_lazy_miss(&td,3,0)==EINVAL && signals==3);
 /* Identical trap addresses distinguish prerequisite absence, a still-live
  * provider (e.g. a cached thunk), retirement and a replacement provider.
  * Diagnostics never publish a binding or suppress the synchronous fault. */
 frame.tf_rip--;
 provider.module.name="provider";provider.nexports=1;
 provider.exports[0]=(struct ref){0,"other-library"};provider.relocated=true;
 TAILQ_INSERT_TAIL(&sa.objs,&provider,link);
 obj.lazy_miss_logged[0]=0;
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && signals==4);
 assert(strstr(message,"provider-state absent"));
 provider.exports[0].name="library";obj.lazy_miss_logged[0]=0;
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && signals==5);
 assert(strstr(message,"provider-state active"));
 provider.unloaded=true;obj.lazy_miss_logged[0]=0;
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && signals==6);
 assert(strstr(message,"provider-state retired"));
 struct sce_obj replacement={.relocated=true,.module={0,"provider"},.nexports=1};
 replacement.exports[0]=(struct ref){0,"library"};
 TAILQ_INSERT_TAIL(&sa.objs,&replacement,link);obj.lazy_miss_logged[0]=0;
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && signals==7);
 assert(strstr(message,"provider-state active"));
 TAILQ_REMOVE(&sa.objs,&provider,link);replacement.relocated=false;
 obj.lazy_miss_logged[0]=0;
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && signals==8);
 assert(strstr(message,"provider-state unrelocated"));
 assert(slots[0]==obj.plt_cont[0]);
 int previous_logs=logs;
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && signals==9 && logs==previous_logs);
 /* A translated process traps at a host RIP outside the resolver; only
  * the XI block's guest RIP authorizes the lazy-miss diagnostic. */
 struct mock_xi_ctx ctx={.xc_rip=sa.resolver_stub+21};
 proc.translated=true;td.xi_ctx=&ctx;frame.tf_rip=0x1234;
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && signals==10 && logs==previous_logs);
 frame.tf_rip=sa.resolver_stub+21;ctx.xc_rip++;
 assert(sce_dynlib_lazy_miss(&td,3,0)==EINVAL && signals==10 && logs==previous_logs);
 ctx.xc_rip--;ctx.read_error=true;
 assert(sce_dynlib_lazy_miss(&td,3,0)==EINVAL && signals==10);
 td.xi_ctx=NULL; /* No XI context falls back to the trapframe. */
 assert(sce_dynlib_lazy_miss(&td,3,0)==0 && signals==11 && logs==previous_logs);
 puts("late binding transaction, unload and fault observer PASS");
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp)
            (p / "test.c").write_text(shim + source + adapter)
            subprocess.run([shutil.which("clang"), "-std=c11", "-Wall", "-Wextra", "-Werror",
                            "-I", str(ROOT/"kernel/sys"), "-fsanitize=address,undefined", str(p / "test.c"), "-o", str(p / "test")], check=True)
            result = subprocess.run([str(p / "test")], check=True, capture_output=True, text=True, timeout=20)
            self.assertIn("PASS", result.stdout)
