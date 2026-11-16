"""Execute the guest stack writer against public FreeBSD amd64's writer.

Only host C tests; no kernel, guest image, obj tree, or VM is used.
"""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import unittest

from test_xi_skeleton import function

ROOT = Path(__file__).resolve().parents[2]
FREEBSD = Path(os.environ.get('FREEBSD_SRC', '~/src/orbkit-dev/freebsd-src')).expanduser()


class ExecStack(unittest.TestCase):
    def test_arm64_exec_stack_equals_amd64_for_identical_inputs(self):
        native = function((FREEBSD / 'sys/kern/kern_exec.c').read_text(),
                          'exec_copyout_strings')
        guest = (ROOT / 'kernel/sys/compat/orbis/orbis_exec_stack.h').read_text()
        shim = r'''
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <compat/orbis/orbis_exec.h>
#define SCE_HOST_ARM64 1
#define SCE_PAGE_SIZE 16384UL
#define SCE_SUPERPAGE_SIZE (2UL << 20)
#define ARG_MAX 8192
#define AT_COUNT 40
#define MAXPAGESIZES 3 /* native amd64 baseline, not the ARM host's four */
#define rounddown2(a,b) ((a)&~((b)-1UL))
typedef unsigned long u_long;
typedef struct { uint64_t type, value; } Elf_Auxinfo;
struct ps_strings { char **ps_argvstr; int ps_nargvstr; char **ps_envstr; int ps_nenvstr; };
struct image_params;
struct sysentvec {
 uintptr_t sv_shared_page_base;
 int *sv_szsigcode;
 void *sv_sigcode;
 int (*sv_copyout_auxargs)(struct image_params *, uintptr_t);
};
struct proc { struct sysentvec *p_sysent; };
struct args { int argc, envc, stringspace; char *begin_argv; };
struct image_params {
 struct proc *proc;
 struct sysentvec *sysent;
 struct ps_strings *ps_strings;
 char *execpath;
 void *auxargs, *execpathp, *canary, *pagesizes;
 size_t canarylen, pagesizeslen;
 char **argv, **envv;
 struct args *args;
};
static _Alignas(64) unsigned char memory[16384], baseline[16384];
#define PROC_PS_STRINGS(p) ((uintptr_t)(memory+sizeof(memory)-sizeof(struct ps_strings)))
static u_long pagesizes[MAXPAGESIZES] = { SCE_PAGE_SIZE, SCE_SUPERPAGE_SIZE };
static unsigned calls, fail_at;
static int copyout(const void *in, void *out, size_t size) {
 calls++; if(fail_at && calls==fail_at)return EFAULT;
 assert((uintptr_t)out>=(uintptr_t)memory);
 assert((uintptr_t)out+size<=(uintptr_t)memory+sizeof(memory));
 memcpy(out,in,size);return 0;
}
static int suword(void *out, long word) {return copyout(&word,out,sizeof(word))?-1:0;}
static int suword32(void *out, int word) {return copyout(&word,out,sizeof(word))?-1:0;}
static void arc4rand(void *p, size_t n, int flag) { assert(!flag); memset(p,0x5a,n); }
/* Serialize every pointer/length the real ELF aux writer receives. Tags and
 * values independent of stack placement are deliberately fixed in this double.
 * This isolates the copyout algorithm, including the complete aux reservation. */
static int aux(struct image_params *i, uintptr_t base) {
 Elf_Auxinfo a[AT_COUNT] = {
  {15,(uintptr_t)i->execpathp}, {16,(uintptr_t)i->canary}, {17,i->canarylen},
  {20,(uintptr_t)i->pagesizes}, {21,i->pagesizeslen},
  {28,i->args->argc}, {29,(uintptr_t)i->argv},
  {30,i->args->envc}, {31,(uintptr_t)i->envv}, {32,(uintptr_t)i->ps_strings}
 };
 return copyout(a,(void *)base,sizeof(a));
}
'''
        checks = r'''
int main(void) {
 struct sysentvec sv={.sv_shared_page_base=1,.sv_copyout_auxargs=aux};
 struct proc p={&sv};
 char strings[4096];
 unsigned total=0;
 for(int argc=0;argc<=5;argc++)for(int envc=0;envc<=16;envc++)
 for(int extra=0;extra<16;extra++)for(int has_aux=0;has_aux<2;has_aux++)
 for(int has_path=0;has_path<2;has_path++) {
  char *s=strings;
  for(int n=0;n<argc+envc;n++) {memset(s,'A'+n%26,extra+n+1);s+=extra+n+1;*s++=0;}
  struct args a={argc,envc,ARG_MAX-(int)(s-strings),strings};
  struct image_params initial={.proc=&p,.sysent=&sv,.args=&a,
   .auxargs=has_aux?&a:NULL,.execpath=has_path?"/authored/program":NULL};
  struct image_params n=initial,g=initial;
  uintptr_t ns,gs;
  memset(memory,0xa5,sizeof(memory)); calls=0;
  assert(!exec_copyout_strings(&n,&ns));
  memcpy(baseline,memory,sizeof(memory));
  memset(memory,0xa5,sizeof(memory)); calls=0;
  assert(!orbis_arm64_copyout_strings(&g,&gs));
  assert(ns==gs && !memcmp(baseline,memory,sizeof(memory)));
  assert(n.execpathp==g.execpathp && n.canary==g.canary && n.canarylen==g.canarylen);
  assert(n.pagesizes==g.pagesizes && n.pagesizeslen==g.pagesizeslen && g.pagesizeslen==24);
  assert(n.argv==g.argv && n.envv==g.envv && n.ps_strings==g.ps_strings);
  assert(g.canarylen==64);
  /* Every copyout/suword failure must propagate before successful exec. */
  unsigned good_calls=calls;
  for(fail_at=1;fail_at<=good_calls;fail_at++) {
   g=initial;calls=0;assert(orbis_arm64_copyout_strings(&g,&gs)==EFAULT);
  }
  fail_at=0;total++;
 }
 printf("%u identical exec layouts and copyout rollback paths\n",total);
 return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='orbis-exec-') as tmp:
            src, exe = Path(tmp, 'exec.c'), Path(tmp, 'exec')
            # Simulate the actual host's MAXPAGESIZES=4 while compiling the
            # production routine; baseline keeps amd64's original definition.
            src.write_text(shim + native + '\n#undef MAXPAGESIZES\n#define MAXPAGESIZES 4\n'
                           + guest + checks)
            subprocess.run([shutil.which('clang'), '-std=gnu17', '-O1', '-Wall', '-Wextra',
                            '-Werror', '-fsanitize=address,undefined', '-I', str(ROOT / 'kernel/sys'),
                            str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, check=True)
            self.assertIn('6528 identical exec layouts', result.stdout)


if __name__ == '__main__':
    unittest.main()
