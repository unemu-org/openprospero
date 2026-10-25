"""Run production PLT budgeting, fork copy and destruction with ASan/UBSan."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import unittest

import test_sce_unresolved as R


class Allocation(unittest.TestCase):
    def test_bounded_allocation_private_fork_and_all_owner_cleanup(self):
        header = (R.SCE/'sce_dynlib.h').read_text()
        structures = header[header.index('struct sce_module_segment {'):header.index('/* The layout asserts')]
        structures += header[header.index('struct sce_libref {'):header.index('struct sce_proc\t*sce_proc_get')]
        defines = '\n'.join(l for l in header.splitlines() if l.startswith('#define\tSCE_'))
        source = (R.SCE/'sce_dynlib.c').read_text()
        allocation = source[source.index('\tslots = obj->njmprel;'):source.index('\tobj->nplt_rela = 0;')]
        destructor = source[source.index('void\nsce_dynlib_obj_free('):source.index('struct sce_aspace *\nsce_aspace_alloc')]
        fork = (R.SCE/'sce_fork.c').read_text()
        copy = fork[fork.index('#define COPY_PLT'):fork.index('#undef COPY_PLT')+len('#undef COPY_PLT')]
        shim = R.SHIM.split('static int writes')[0]
        # Use real allocation tracking plus sanitizer checks, including rejected
        # budgets and bitmap words past the first 64 slots.
        shim += r'''
#include <stdlib.h>
#include <assert.h>
static int live;
static void *alloc(size_t n,size_t s) { void *p=calloc(n,s);assert(p);live++;return p; }
static void release(void *p) { if(p)live--;free(p); }
#undef mallocarray
#define mallocarray(n,s,t,f) alloc(n,s)
#define free(p,t) release(p)
'''
        code = shim+defines+'\n'+structures+destructor
        code += 'static bool sce_dynlib_function_reloc(void *sp,struct sce_obj *obj,const Elf64_Rela *r) { (void)sp;(void)obj;return ELF64_R_TYPE(r->r_info)==R_X86_64_JMP_SLOT; }\n'
        code += 'static int budget(struct sce_obj *obj) { void *sp=NULL; size_t slots, i;\n'+allocation+'return 0; }\n'
        code += 'static struct sce_obj *clone(struct sce_obj *o) { struct sce_obj *n=alloc(1,sizeof(*n)); *n=*o;\n'+copy+'\nreturn n; }\n'
        code += r'''
int main(void) {
 assert(sizeof(struct sce_obj)<20*1024);
 printf("sizeof(sce_obj)=%zu\n",sizeof(struct sce_obj));
 struct sce_obj *o=alloc(1,sizeof(*o));
 assert(budget(o)==0 && !o->plt_cont && !o->lazy_miss_logged);
 struct sce_obj *n=clone(o);
 sce_dynlib_obj_free(n);sce_dynlib_obj_free(o);assert(live==0);
 o=alloc(1,sizeof(*o));o->njmprel=128;
 Elf64_Rela rela={.r_info=R_X86_64_JMP_SLOT};o->rela=&rela;o->nrela=1;
 assert(budget(o)==0 && o->nplt_slots==129);
 o->plt_cont[128]=123;o->plt_rela[128]=7;o->plt_compact[128]=true;
 o->lazy_miss_logged[2]=1;
 n=clone(o);
 assert(n->plt_cont!=o->plt_cont && n->plt_rela!=o->plt_rela);
 assert(n->plt_compact!=o->plt_compact && n->lazy_miss_logged!=o->lazy_miss_logged);
 assert(n->plt_cont[128]==123 && n->plt_rela[128]==7 && n->plt_compact[128]);
 n->plt_cont[128]=456;n->lazy_miss_logged[2]=0;
 assert(o->plt_cont[128]==123 && o->lazy_miss_logged[2]==1);
 assert(budget(o)==0); /* no reallocation on a retry */
 struct sce_obj *first=clone(o);
 sce_dynlib_obj_free(first); /* child first, then parent remains usable */
 assert(o->plt_cont[128]==123 && o->lazy_miss_logged[2]==1);
 sce_dynlib_obj_free(o);assert(n->plt_cont[128]==456);
 sce_dynlib_obj_free(n);assert(live==0);
 o=alloc(1,sizeof(*o));o->njmprel=SCE_DYNLIB_MAX_JMPREL;
 assert(budget(o)==0 && o->nplt_slots==SCE_DYNLIB_MAX_JMPREL);
 sce_dynlib_obj_free(o);assert(live==0);
 o=alloc(1,sizeof(*o));o->njmprel=SCE_DYNLIB_MAX_JMPREL;o->rela=&rela;o->nrela=1;
 assert(budget(o)==ENOEXEC && !o->plt_cont && live==1);
 sce_dynlib_obj_free(o);assert(live==0);
 o=alloc(1,sizeof(*o));o->njmprel=SCE_DYNLIB_MAX_JMPREL+1;
 assert(budget(o)==ENOEXEC && !o->plt_cont && live==1);
 sce_dynlib_obj_free(o);sce_dynlib_obj_free(NULL);assert(live==0);
 return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='dynlib-alloc-') as tmp:
            cfile = Path(tmp)/'alloc.c'
            cfile.write_text(code)
            exe = cfile.with_suffix('')
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                            '-fsanitize=address,undefined', '-fno-omit-frame-pointer',
                            '-I', str(R.ROOT/'kernel/sys'), str(cfile), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True)


if __name__ == '__main__':
    unittest.main()
