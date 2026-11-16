"""U3 host-map query: compile the production lookup against a locked map double."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_xi_skeleton import function

REPO = Path(__file__).resolve().parents[2]


class XiFetch(unittest.TestCase):
    def test_query_uses_current_map_protection_and_presence(self):
        body = function((REPO / 'kernel/sys/compat/sce/sce_xi.c').read_text(), 'xi_query_fetch')
        source = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <errno.h>
#include <compat/sce/sce_xi.h>
typedef uint64_t syscallarg_t;
#define VM_PROT_EXECUTE 4
#define VM_PROT_NONE 0
#define MINCORE_INCORE 1
#define MAP_ENTRY_IS_SUB_MAP 2
#define MAP_ENTRY_GUARD 0x10000
struct entry { uint64_t start,end; unsigned protection,eflags; };
typedef struct entry *vm_map_entry_t;
struct pmap { bool valid; unsigned queries; };
struct map { struct entry entry; bool locked,mapped; struct pmap *pmap; };
typedef struct map *vm_map_t;
struct vmspace { struct map vm_map; };
struct proc { struct vmspace *p_vmspace; };
struct thread { struct proc *td_proc; uint64_t td_retval[2]; };
static void vm_map_lock_read(vm_map_t m) { assert(!m->locked);m->locked=true; }
static void vm_map_unlock_read(vm_map_t m) { assert(m->locked);m->locked=false; }
static bool vm_map_lookup_entry(vm_map_t m,uint64_t page,vm_map_entry_t *e) {
 assert(m->locked);*e=&m->entry;
 return m->mapped && m->entry.start<=page && page<m->entry.end;
}
typedef uint64_t vm_paddr_t;
static int pmap_mincore(struct pmap *p, uint64_t page, vm_paddr_t *pa) {
 (void)page; assert(*pa==0); ++p->queries;
 return p->valid ? MINCORE_INCORE : 0;
}
static bool sce_xi_va_conflict(uint64_t a,uint64_t b) {
 return (a<XI_AMD64_HOLE_HI && b>XI_AMD64_HOLE_LO) ||
        (a<XI_AMD64_BAND_HI && b>XI_AMD64_BAND_LO);
}
''' + body + r'''
int main(void) {
 struct pmap pm={0}; struct vmspace vm={.vm_map={.pmap=&pm}};
 struct proc p={&vm};struct thread td={.td_proc=&p};
 syscallarg_t arg[1]={0x10000000};struct map *m=&vm.vm_map;
 assert(!xi_query_fetch(&td,arg) && td.td_retval[0]==XI_FETCH_NOT_PRESENT);
 assert(td.td_retval[1]==0 && pm.queries==0);
 m->mapped=true;m->entry=(struct entry){arg[0],arg[0]+0x4000,1,0};
 // Untouched PROT_READ has no valid PTE: ACCERR, error 0x14.
 assert(!xi_query_fetch(&td,arg) && td.td_retval[0]==XI_FETCH_PROTECTION);
 assert(td.td_retval[1]==0 && pm.queries==1);
 // Resident PROT_READ with valid PTE: ACCERR, error 0x15.
 pm.valid=true;
 assert(!xi_query_fetch(&td,arg) && td.td_retval[0]==XI_FETCH_PROTECTION);
 assert(td.td_retval[1]==1 && pm.queries==2);
 m->entry.protection=0;
 assert(!xi_query_fetch(&td,arg) && td.td_retval[0]==XI_FETCH_PROTECTION);
 assert(td.td_retval[1]==0 && pm.queries==2); // Never infer P from residency alone.
 // Nonresident executable mappings must still be allowed.
 pm.valid=false;
 m->entry.protection=VM_PROT_EXECUTE;
 assert(!xi_query_fetch(&td,arg) && td.td_retval[0]==XI_FETCH_ALLOW);
 assert(td.td_retval[1]==0 && pm.queries==3);
 m->entry.eflags=MAP_ENTRY_GUARD;
 assert(!xi_query_fetch(&td,arg) && td.td_retval[0]==XI_FETCH_NOT_PRESENT);
 assert(td.td_retval[1]==0 && pm.queries==3);
 m->entry.eflags=0;m->mapped=false;
 assert(!xi_query_fetch(&td,arg) && td.td_retval[0]==XI_FETCH_NOT_PRESENT);
 uint64_t invalid[]={arg[0]+1,1ULL<<47,UINT64_MAX,XI_AMD64_HOLE_LO,XI_AMD64_BAND_LO};
 for(unsigned i=0;i<sizeof(invalid)/sizeof(invalid[0]);i++) {
  arg[0]=invalid[i];assert(xi_query_fetch(&td,arg)==EINVAL && !m->locked);
 }
 return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='xi-fetch-') as tmp:
            src, exe = Path(tmp, 'query.c'), Path(tmp, 'query')
            src.write_text(source)
            subprocess.run([shutil.which('clang'), '-std=c11', '-Wall', '-Wextra', '-Werror',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)
