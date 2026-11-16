"""Production standard/compact PLT recognition and owned RX thunk publication."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]

class PltLayouts(unittest.TestCase):
    def test_layouts_context_bytes_and_failed_copy_rollback(self):
        source = (ROOT / 'kernel/sys/compat/sce/sce_dynlib_plt.c').read_text()
        source = source[source.index('static bool\nplt_writable'):]
        shim = r'''
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <string.h>
#include <stdlib.h>
#include <assert.h>
#include <errno.h>
#include <stdio.h>
#include <compat/sce/sce_xi_dynlib.h>
#ifndef __unused
#define __unused __attribute__((unused))
#endif
#define VM_MAXUSER_ADDRESS UINTPTR_MAX
#define SCE_PAGE_SIZE 16384
#define SCE_PAGE_SHIFT 14
#define VM_PROT_READ 1
#define VM_PROT_WRITE 2
#define VM_PROT_EXECUTE 4
#define VM_PROT_ALL 7
#define VM_MAP_PROTECT_SET_PROT 1
#define VM_MAP_PROTECT_SET_MAXPROT 2
#define VMFS_ALIGNED_SPACE(x) (x)
#define KERN_SUCCESS 0
#define roundup2(x,a) (((x)+(a)-1)&~((a)-1))
typedef uintptr_t vm_offset_t;
typedef void *vm_map_t;
typedef struct {uint64_t r_offset;} Elf64_Rela;
struct sce_obj {uintptr_t base,text_start,text_end,pltgot,plt_cont[8],plt_thunks,plt_thunks_end;bool plt_ready,plt_compact[8];size_t njmprel,nplt_rela;int nwsegs,handle;struct {uintptr_t start,end;} wsegs[1];};
struct sce_aspace {uintptr_t resolver_stub;};
struct sce_proc {struct sce_aspace *aspace;};
struct vmspace {void *vm_map;};
struct proc {struct vmspace *p_vmspace;};
struct thread {struct proc *td_proc;};
static int allocations,removed,sealed,copies,fail_copy,fail_write;
static struct xi_dynlib_record record={.sequence=1};
static void sce_xi_dynlib_range(struct thread *t,uint64_t a,uint64_t n,uint32_t f){(void)t;xi_dynlib_add(&record,a,n,f);}
static void covered(uintptr_t a,size_t n){
 for(unsigned i=0;i<record.count;i++)if(record.ranges[i].start<=a && record.ranges[i].end>=a+n)return;
 assert(0 && "mutation must be recorded first");
}
static unsigned char maps[4][16384] __attribute__((aligned(16384)));
static int copyin(const void *p,void *d,size_t n){memcpy(d,p,n);return 0;}
static int copyout(const void *p,void *d,size_t n){covered((uintptr_t)d,n);if(++copies==fail_copy)return EFAULT;memcpy(d,p,n);return 0;}
static int vm_map_find(vm_map_t m,void *o,int x,uintptr_t *a,size_t n,int y,int z,int p,int max,int f){(void)m;(void)o;(void)x;(void)y;(void)z;(void)p;(void)max;(void)f;assert(n<=16384 && allocations<4);*a=(uintptr_t)maps[allocations++];return 0;}
static int vm_map_remove(vm_map_t m,uintptr_t s,uintptr_t e){(void)m;assert(e>s);covered(s,e-s);removed++;return 0;}
static int vm_map_protect(vm_map_t m,uintptr_t s,uintptr_t e,int p,int max,int f){(void)m;covered(s,e-s);assert(e>s && p==5 && max==5 && f==3);sealed++;return 0;}
static size_t proc_writemem(struct thread *t,struct proc *p,uintptr_t a,const void *b,size_t n){(void)t;(void)p;covered(a,n);memcpy((void *)a,b,fail_write?n/2:n);return fail_write?n/2:n;}
'''
        body = r'''
static unsigned char image[1024] __attribute__((aligned(16)));
static void displacement(unsigned char *at,uintptr_t end,uintptr_t target){int32_t d=target-end;memcpy(at,&d,4);}
int main(void){
 struct sce_obj o={.base=(uintptr_t)image,.text_start=(uintptr_t)image,.text_end=(uintptr_t)image+512,.pltgot=(uintptr_t)image+512,.nwsegs=1,.njmprel=2,.handle=7};
 struct sce_aspace a={0};struct sce_proc sp={&a};struct vmspace vm={0};struct proc p={&vm};struct thread td={&p};
 o.wsegs[0].start=o.pltgot;o.wsegs[0].end=(uintptr_t)image+1024;
 Elf64_Rela r={544};uint64_t raw=70;memcpy(image+544,&raw,8);
 image[64]=0xff;image[65]=0x25;displacement(image+66,(uintptr_t)image+70,o.base+544);
 image[70]=0x68;image[75]=0xe9;displacement(image+76,(uintptr_t)image+80,(uintptr_t)image+32);
 image[32]=0xff;image[33]=0x35;displacement(image+34,(uintptr_t)image+38,o.pltgot+8);
 image[38]=0xff;image[39]=0x25;displacement(image+40,(uintptr_t)image+44,o.pltgot+16);
 sce_dynlib_plt_record(&td,&o,&r,0);assert(o.plt_cont[0]==(uintptr_t)image+70 && !o.plt_compact[0]);
 /* Relative address overlaps relocated text: only target validation disambiguates. */
 o.base=16;r.r_offset=(uintptr_t)image+552-o.base;raw=(uintptr_t)image+96-o.base;memcpy(image+552,&raw,8);image[96]=0xff;image[97]=0x25;
 displacement(image+98,(uintptr_t)image+102,(uintptr_t)image+552);
 sce_dynlib_plt_record(&td,&o,&r,1);assert(o.plt_compact[1] && !o.plt_cont[1]);
 fail_copy=2;assert(sce_dynlib_plt_setup(&td,&sp,&o)==EFAULT);
 assert(removed==1 && !o.plt_ready && !o.plt_thunks && !o.plt_cont[1]);
 fail_copy=0;assert(sce_dynlib_plt_setup(&td,&sp,&o)==0 && o.plt_ready && o.plt_thunks);
 assert(o.plt_cont[0]==(uintptr_t)image+70 && o.plt_cont[1]==o.plt_thunks+32);
 unsigned char *v=(void *)o.plt_cont[1];uint32_t index,handle;uintptr_t target;
 memcpy(&index,v+1,4);memcpy(&handle,v+6,4);memcpy(&target,v+12,8);
 assert(v[0]==0x68 && v[5]==0x68 && index==1 && handle==7 && target==a.resolver_stub && v[20]==0xff && v[21]==0xe0);
 uint64_t *got=(void *)o.pltgot;assert(got[1]==7 && got[2]==a.resolver_stub && sealed==2);
 struct sce_obj rela={.nplt_rela=1,.handle=9};rela.plt_compact[0]=true;
 assert(sce_dynlib_plt_setup(&td,&sp,&rela)==0 && rela.plt_ready);
 v=(void *)rela.plt_cont[0];memcpy(&index,v+1,4);memcpy(&handle,v+6,4);
 assert(index==0 && handle==9 && sealed==3); /* no native GOT required */
 /* A failed reserved-GOT write can deliver a prefix before error. */
 o.plt_ready=false;fail_write=1;
 assert(sce_dynlib_plt_setup(&td,&sp,&o)==EFAULT && !o.plt_ready);
 covered(o.pltgot+8,16);
 assert(!(record.flags & XI_DYNLIB_FULL));
 puts("PLT layouts, RX context and rollback PASS");
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp)
            (p/'test.c').write_text(shim + source + body)
            subprocess.run([shutil.which('clang'), '-std=c11', '-Wall', '-Wextra', '-Werror',
                            '-I', str(ROOT/'kernel/sys'), '-fsanitize=address,undefined', str(p/'test.c'), '-o', str(p/'test')], check=True)
            result = subprocess.run([str(p/'test')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('PASS', result.stdout)
