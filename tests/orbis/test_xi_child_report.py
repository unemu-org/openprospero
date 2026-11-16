"""Private child-fault reporting against native metadata/copy/SDT doubles."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_xi_skeleton import function

ROOT = Path(__file__).resolve().parents[2]
SCE = ROOT / 'kernel/sys/compat/sce'


class ChildReport(unittest.TestCase):
    def test_fault_report_mapping_metadata_and_numeric_payload_on_both_hosts(self):
        source = r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include <sys/time.h>
#include <compat/sce/sce_xi.h>
typedef uint64_t syscallarg_t;
struct entry { uint64_t start,end,protection,eflags; };
typedef struct entry *vm_map_entry_t;
struct map { bool locked; struct entry entry; };
typedef struct map *vm_map_t;
struct vmspace { struct map vm_map; };
struct sce_proc { struct { struct xi_start start; } xi; };
struct proc { int p_pid; const char *p_comm; struct vmspace *p_vmspace; struct sce_proc *p_emuldata; };
struct thread { struct proc *td_proc; };
static unsigned copies, lookups, probes, ratechecks;
static bool copy_fail;
static void vm_map_lock_read(vm_map_t m) {assert(!m->locked);m->locked=true;}
static void vm_map_unlock_read(vm_map_t m) {assert(m->locked);m->locked=false;}
static bool vm_map_lookup_entry(vm_map_t m,uint64_t address,vm_map_entry_t *out) {
 assert(m->locked);lookups++;*out=&m->entry;
 return address>=m->entry.start && address<m->entry.end;
}
static int copyin(const void *src,void *dst,size_t size) {
 assert(size==sizeof(struct xi_child_fault));copies++;
 if(copy_fail)return EFAULT;
 memcpy(dst,src,size);return 0;
}
static int xi_m3t3_report(struct thread *t,void *a) {(void)t;(void)a;assert(0);return 99;}
static int xi_m3_report(struct thread *t,void *a) {(void)t;(void)a;assert(0);return 99;}
static int ppsratecheck(struct timeval *t,int *p,int n) {
 (void)t;(void)p;(void)n;ratechecks++;return 0;
}
static void probe(uint32_t kind,uint64_t reason,uint64_t rip,uint64_t detail) {
 assert(kind==XI_REPORT_CHILD_FAILURE && rip==0x1000);
 assert((reason==256 && !detail) || (reason>=0x110 && reason<=0x117 && detail==45));probes++;
}
#define SDT_PROBE4(p,m,f,n,k,a,b,c) probe(k,a,b,c)
#define LOG_WARNING 4
static char diagnostic[8192];
static void capture(int level,const char *fmt,...) __attribute__((format(printf,2,3)));
static void capture(int level,const char *fmt,...) {
 assert(level==LOG_WARNING);
 va_list args;va_start(args,fmt);
 int n=vsnprintf(diagnostic,sizeof(diagnostic),fmt,args);va_end(args);
 assert(n>0 && (size_t)n<sizeof(diagnostic));
}
#define log capture
'''
        source += (SCE / 'sce_xi_child_report.c').read_text()
        source += function((SCE / 'sce_xi.c').read_text(), 'xi_report')
        source += r'''
static void contains(const char *text) {assert(strstr(diagnostic,text));}
int main(void) {
 struct vmspace vm={.vm_map.entry={0x8000,0xa000,3,0}};
 struct proc p={.p_pid=17,.p_comm="authored",.p_vmspace=&vm};struct thread td={&p};
 struct xi_child_fault d={.size=sizeof d,.version=XI_CHILD_FAULT_VERSION,
  .known=0xfc,.not_applicable=3,.address=0x9000,.space=1,.access=1,
  .fs_base=0x8000,.gs_base=0x8200,.rsp=0x9800,.raw=1,.raw_known=8,.raw_esr=0x96000004,
  .rep=1,.rep_remaining=7,.syscall_count=3,.last_syscall=340};
 uint64_t a[]={XI_REPORT_CHILD_FAILURE,256,0x1000,(uintptr_t)&d};
 assert(!xi_report(&td,a));
 contains("XI_CHILD_FAILURE reason=guest-fault code=256 guest_rip=0x1000 detail=0");
 contains("syscall_count=3 last_syscall=340");
 contains("known=252 not_applicable=3");contains("address=36864");contains("access=1");
 contains("fs_base=32768 gs_base=33280 rsp=38912");
 contains("parent_mapping=1 map_lo=32768 map_hi=40960 map_prot=3 map_flags=0");
 contains("raw_esr=2516582404");contains("rep_remaining=7");
 assert(copies==1 && lookups==1 && probes==1 && !ratechecks && !vm.vm_map.locked);
 d.address=0xa000;d.access=2;assert(!xi_report(&td,a));
 contains("parent_mapping=0 map_lo=0 map_hi=0 map_prot=0 map_flags=0");contains("access=2");
 /* A no-access/guard mapping still exists; report its permissions explicitly. */
 d.address=0x8000;d.access=4;vm.vm_map.entry.protection=0;vm.vm_map.entry.eflags=2;
 assert(!xi_report(&td,a));contains("parent_mapping=1");contains("map_prot=0 map_flags=2");
 contains("access=4");
 d.syscall_count=0;d.last_syscall=0;
 /* Address unknown (not known zero): do not perform a lookup or invent absence. */
 unsigned before=lookups;d.known&=~4ULL;d.address=0;
 assert(!xi_report(&td,a));contains("syscall_count=0 last_syscall=0");contains("parent_mapping=2");assert(lookups==before);
 /* Every malformed payload still emits the named failure and report probe. */
 d.version=1;assert(xi_report(&td,a)==EINVAL);contains("fault_report_error=");d.version=XI_CHILD_FAULT_VERSION;
 d.size=440;assert(xi_report(&td,a)==EINVAL);d.size=sizeof d;
 d.known|=d.not_applicable;assert(xi_report(&td,a)==EINVAL);d.known=0xfc;
 d.known|=256;assert(xi_report(&td,a)==EINVAL);d.known=0xfc;
 copy_fail=true;assert(xi_report(&td,a)==EFAULT);copy_fail=false;
 assert(probes==9 && !ratechecks && !vm.vm_map.locked);
 /* Legacy reason/RIP/detail reporting still works with no descriptor. */
 a[3]=0;assert(!xi_report(&td,a));contains("detail=0\n");assert(copies==9);
 /* Preparation fails before a child exists: stage and errno must survive the
  * production REPORT route, without copying a guest-fault descriptor. */
 const char *stages[]={"prepare-flags","prepare-map-query","prepare-map-layout",
  "prepare-metadata","prepare-stack","prepare-upcall","prepare-create","prepare-poll"};
 for(unsigned i=0;i<8;i++) {
  a[1]=0x110+i;a[3]=45;assert(!xi_report(&td,a));
  contains(stages[i]);contains("detail=45\n");
 }
 assert(copies==9 && probes==18 && !ratechecks);
 return 0;
}
'''
        for arch in ('SCE_HOST_AMD64', 'SCE_HOST_ARM64'):
            with self.subTest(arch=arch), tempfile.TemporaryDirectory(prefix='xi-child-report-') as tmp:
                src, exe = Path(tmp, 'report.c'), Path(tmp, 'report')
                src.write_text(source)
                subprocess.run([shutil.which('clang'), '-std=gnu17', '-Wall', '-Wextra',
                                '-Werror', '-fsanitize=address,undefined',
                                '-fno-sanitize-recover=all', '-D' + arch,
                                '-I', str(ROOT / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
                subprocess.run([str(exe)], check=True, timeout=20)


if __name__ == '__main__':
    unittest.main()
