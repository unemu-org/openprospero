"""Production HMD handlers with checked VM/descriptor doubles, plus guest builds."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import build

REPO = Path(__file__).resolve().parents[2]


def program():
    shim = (REPO/'tests/orbis/host/npdrm_shim.h').read_text()
    shim = shim.replace('struct cdev { int unused; };','struct cdev { int unit; };')
    shim = shim.replace('int mda_flags, mda_uid, mda_gid, mda_mode;',
                        'int mda_flags, mda_uid, mda_gid, mda_mode, mda_unit;')
    shim = shim.replace('struct thread { struct proc *td_proc; };',
                        'struct thread { struct proc *td_proc; void *td_ucred; };')
    shim = shim[:shim.index('static int make_dev_s(')]
    shim += r'''
#include <sys/mman.h>
#define SCE_HMD_STATUS_SIZE 0x4000
#define PAGE_SIZE 4096
#define nitems(a) (sizeof(a)/sizeof((a)[0]))
#define VM_PROT_READ 1
#define VM_ALLOC_NORMAL 1
#define VM_ALLOC_ZERO 2
#define OBJT_PHYS 1
#define DTYPE_VNODE 1
#define VCHR 1
#define dev2unit(d) ((d)->unit)
typedef uintptr_t vm_offset_t;
struct sce_aspace { struct thread *dmem_mapper; int dmem_map_flags;
 uint64_t dmem_map_offset, dmem_map_len; };
static struct sce_aspace space;
struct sce_proc { struct sce_aspace *aspace; };
static struct sce_proc state={&space};
static struct sce_proc *sce_proc_get(struct proc *p) { assert(p==&sony);return &state; }
struct vnode { int v_type; struct cdev *dev; struct cdevsw *sw; };
struct file { int f_type; struct vnode *f_vnode; };
static struct cdev *held_dev;
static struct cdevsw *devvn_refthread(struct vnode *vn,struct cdev **d,int *ref) {
 assert(!held_dev);held_dev=*d=vn->dev;*ref=1;return vn->sw;
}
static void dev_relthread(struct cdev *d,int ref) { assert(d==held_dev && ref==1);held_dev=NULL; }
struct page { unsigned char bytes[PAGE_SIZE]; int busy,valid; };
typedef struct page *vm_page_t;
struct object { int refs,locked; struct page pages[4]; };
static int fail_pager, objects, made;
static struct cdev nodes[4];
static void *vm_pager_allocate(int kind,void *handle,size_t bytes,int prot,int offset,void *cred) {
 assert(kind==OBJT_PHYS && !handle && bytes==0x4000 && prot==1 && !offset);(void)cred;
 if(fail_pager)return NULL;
 struct object *o=calloc(1,sizeof(*o));assert(o);o->refs=1;objects++;return o;
}
static void vm_object_reference(void *v) { struct object *o=v;assert(o->refs>0);o->refs++; }
static void vm_object_deallocate(void *v) {
 struct object *o=v;assert(o && o->refs>0 && !o->locked);
 if(!--o->refs){objects--;free(o);}
}
static void wlock(void *v) {struct object *o=v;assert(!o->locked);o->locked=1;}
static void wunlock(void *v) {struct object *o=v;assert(o->locked);o->locked=0;}
#define VM_OBJECT_WLOCK(v) wlock(v)
#define VM_OBJECT_WUNLOCK(v) wunlock(v)
static vm_page_t vm_page_grab(void *v,unsigned i,int flags) {
 struct object *o=v;assert(o->locked && i<4 && flags==3 && !o->pages[i].busy);
 o->pages[i].busy=1;return &o->pages[i];
}
static vm_offset_t pmap_quick_enter_page(vm_page_t p) {assert(p->busy);return (uintptr_t)p->bytes;}
static void pmap_quick_remove_page(vm_offset_t va) {(void)va;}
static void vm_page_valid(vm_page_t p) {assert(p->busy);p->valid=1;}
static void vm_page_xunbusy(vm_page_t p) {assert(p->busy && p->valid);p->busy=0;}
static int make_dev_s(struct make_dev_args *a,struct cdev **d,const char *fmt,const char *name) {
 assert(!strcmp(fmt,"%s") && !strncmp(name,"hmd_",4) && a->mda_mode==0666);
 assert(!a->mda_uid && !a->mda_gid && a->mda_flags==3 && a->mda_unit<4);
 if(fail_make==a->mda_unit+1)return EEXIST;
 nodes[a->mda_unit].unit=a->mda_unit;*d=&nodes[a->mda_unit];made++;return 0;
}
static void destroy_dev(struct cdev *d) {assert(d>=nodes && d<nodes+4);destroyed++;made--;}
static int log_allowed=1;
bool sce_unsupported(struct thread *t,const char *name,const char *fmt,...) {
 (void)t;(void)name;(void)fmt;if(!log_allowed)return false;logs++;return true;
}
/* Only a registered caller buffer is writable. Model inaccessible, read-only,
 * kernel and short ranges without dereferencing hostile host addresses. */
static void *user_output;
static size_t user_output_size;
static int user_output_writable, copyouts;
static const void *last_copyout_source;
static int copyout(const void *src,void *dst,size_t len) {
 assert(len==16);copyouts++;last_copyout_source=src;
 if(dst!=user_output || !user_output_writable)return EFAULT;
 size_t count=user_output_size<len?user_output_size:len;
 memcpy(dst,src,count);return count==len?0:EFAULT;
}
int sce_hmd_load(void);void sce_hmd_unload(void);bool sce_hmd_busy(void);
'''
    source = (REPO/'kernel/sys/compat/sce/sce_hmd.c').read_text()
    source = source[source.index('/* Start of the handlers'):source.index('/* End of the handlers')]
    # The supervisor's retail record is the oracle, not a copy of the driver.
    record = (REPO/'tests/experiments/t2_hmd_ioctl_readonly.expected').read_text()
    measured = [(int(off, 16), int(value, 16)) for off, value in
                re.findall(r'buffer-byte offset 0x([0-9a-f]+) value 0x([0-9a-f]+)', record)]
    assert [off for off, _ in measured] == list(range(16)), measured
    oracle = 'static const unsigned char measured_menu[16]={' + ','.join(
        hex(value) for _, value in measured) + '};\n'
    cases = r'''
static void menu_checks(struct handle *a,struct handle *b) {
 struct { unsigned char pre[16],bytes[16],post[16]; } result;
 unsigned char argument[10],saved[10];
 memset(&result,0xa5,sizeof(result));memset(argument,0x5a,sizeof(argument));
 uint64_t address=(uintptr_t)result.bytes;
 /* The driver's kernel argument buffer need not be naturally aligned. */
 memcpy(argument+1,&address,8);memcpy(saved,argument,sizeof(argument));
 user_output=result.bytes;user_output_size=16;user_output_writable=1;
 int before_logs=logs;
 current_file=a;
 assert(!sce_hmd_ioctl(&nodes[0],0x8008a018,(char *)argument+1,0,&td));
 assert(!memcmp(result.bytes,measured_menu,16) && !memcmp(argument,saved,10));
 const void *shared_source=last_copyout_source;
 memset(result.bytes,0xff,16);current_file=b;
 struct proc other_sony={&vector,2,"hmd-other"};struct thread other_td={&other_sony};
 assert(!sce_hmd_ioctl(&nodes[0],0x8008a018,(char *)argument+1,0,&other_td));
 assert(last_copyout_source==shared_source && !memcmp(result.bytes,measured_menu,16));
 assert(logs==before_logs);
 for(unsigned i=0;i<16;i++)assert(result.pre[i]==0xa5 && result.post[i]==0xa5);
 /* Failed nested copies must propagate EFAULT and preserve kernel settings. */
 uint64_t bad[]={0,1,UINT64_MAX};
 for(unsigned i=0;i<nitems(bad);i++) {
  memcpy(argument+1,&bad[i],8);
  assert(sce_hmd_ioctl(&nodes[0],0x8008a018,(char *)argument+1,0,&td)==EFAULT);
  assert(!memcmp(argument+1,&bad[i],8) && !memcmp(result.bytes,measured_menu,16));
 }
 memcpy(argument+1,&address,8);user_output_writable=0;
 assert(sce_hmd_ioctl(&nodes[0],0x8008a018,(char *)argument+1,0,&td)==EFAULT);
 assert(!memcmp(result.bytes,measured_menu,16));
 user_output_writable=1;user_output_size=15;memset(result.bytes,0xa5,16);
 assert(sce_hmd_ioctl(&nodes[0],0x8008a018,(char *)argument+1,0,&td)==EFAULT);
 assert(!memcmp(result.bytes,measured_menu,15) && result.bytes[15]==0xa5);
 user_output_size=16;
 int before_copyouts=copyouts;
 assert(sce_hmd_ioctl(&nodes[0],0x8008a018,(char *)1,0,&native_td)==EPERM);
 assert(sce_hmd_ioctl(&nodes[0],0x8008a018,(char *)1,0,&prospero_td)==EPERM);
 for(unsigned i=1;i<4;i++)
  assert(sce_hmd_ioctl(&nodes[i],0x8008a018,(char *)1,0,&td)==ENOTTY);
 unsigned long refused[]={0x8010a019,0x8001a029,0x8008a02e,
  0x4008a018,0xc008a018,0x8004a018,0x8010a018};
 for(unsigned i=0;i<nitems(refused);i++)
  assert(sce_hmd_ioctl(&nodes[0],refused[i],(char *)argument+1,0,&td)==ENOTTY);
 assert(copyouts==before_copyouts && !memcmp(argument,saved,10));
 assert(!sce_hmd_ioctl(&nodes[0],0x8008a018,(char *)argument+1,0,&td));
 assert(!memcmp(result.bytes,measured_menu,16) && last_copyout_source==shared_source);
 for(unsigned i=0;i<16;i++)assert(result.pre[i]==0xa5 && result.post[i]==0xa5);
 assert(argument[0]==0x5a && argument[9]==0x5a);
 user_output=NULL;user_output_size=0;
}
int main(void) {
 curthread=&td;
 fail_pager=1;assert(sce_hmd_load()==ENOMEM && !objects && !made && !mutexes);fail_pager=0;
 for(int i=1;i<=4;i++) {fail_make=i;assert(sce_hmd_load()==EEXIST && !objects && !made && !mutexes);}
 fail_make=0;assert(!sce_hmd_load() && made==4 && objects==1);
 struct object *o=sce_hmd_status;
 for(unsigned p=0;p<4;p++)for(unsigned j=0;j<PAGE_SIZE/4;j++) {
  unsigned offset=p*PAGE_SIZE+j*4, expected=offset==0x17c?1:offset==0x19c?0xffff:0;
  assert(((uint32_t *)o->pages[p].bytes)[j]==expected && o->pages[p].valid && !o->pages[p].busy);
 }
 struct handle a={0},b={0};current_file=&a;
 assert(sce_hmd_open(&nodes[0],2,0,&native_td)==EPERM && !sce_hmd_busy());
 fail_priv=1;assert(sce_hmd_open(&nodes[0],2,0,&td)==ENOMEM && !sce_hmd_busy());fail_priv=0;
 assert(!sce_hmd_open(&nodes[0],2,0,&td));current_file=&b;
 assert(!sce_hmd_open(&nodes[0],2,0,&td) && sce_hmd_refs==2);
 unsigned char data[8],saved[8];memset(data,0xa5,8);memcpy(saved,data,8);
 log_allowed=0;assert(sce_hmd_ioctl(&nodes[0],0x8008a02e,(char *)data,0,&td)==ENOTTY && !logs);
 log_allowed=1;assert(sce_hmd_ioctl(&nodes[0],0x8008a02e,(char *)data,0,&td)==ENOTTY && logs==1);
 assert(sce_hmd_ioctl(&nodes[0],0x8008a02e,(char *)data,0,&td)==ENOTTY && logs==1);
 assert(sce_hmd_ioctl(&nodes[1],0x8008a02e,(char *)data,0,&td)==ENOTTY && logs==2);
 assert(!memcmp(data,saved,8));
 menu_checks(&a,&b);
 struct uio u={&td,8};assert(sce_hmd_stream(&nodes[0],&u,0)==ENODEV && u.uio_resid==8);
 uint64_t off=0;void *alias=NULL;
 space=(struct sce_aspace){&td,MAP_SHARED,0,0x4000};
 assert(sce_hmd_mmap(&nodes[3],&off,0x4000,&alias,3)==EACCES && !alias);
 assert(sce_hmd_mmap(&nodes[0],&off,0x4000,&alias,1)==EINVAL);
 space.dmem_map_flags=MAP_PRIVATE;assert(sce_hmd_mmap(&nodes[3],&off,0x4000,&alias,1)==EINVAL);
 space.dmem_map_flags=MAP_SHARED;space.dmem_map_len=1;
 assert(sce_hmd_mmap(&nodes[3],&off,0x4000,&alias,1)==EINVAL);space.dmem_map_len=0x4000;
 off=0x4000;assert(sce_hmd_mmap(&nodes[3],&off,0x4000,&alias,1)==EINVAL);off=0;
 assert(!sce_hmd_mmap(&nodes[3],&off,0x4000,&alias,1) && alias==o && o->refs==2);
 void *alias2=NULL;assert(!sce_hmd_mmap(&nodes[3],&off,0x4000,&alias2,1) && alias2==alias && o->refs==3);
 struct vnode vn={VCHR,&nodes[3],&sce_hmd_cdevsw};struct file fp={DTYPE_VNODE,&vn};
 assert(sce_hmd_device(&fp));vn.sw=NULL; /* no devsw is not our file; no ref retained */
 held_dev=NULL;fp.f_type=0;assert(!sce_hmd_device(&fp));
 curthread=&native_td;assert(sce_hmd_mmap(&nodes[3],&off,0x4000,&alias,1)==EPERM);
 assert(sce_hmd_ioctl(&nodes[0],0x8008a02e,(char *)data,0,&native_td)==EPERM);
 a.dtor(a.data);b.dtor(b.data);assert(!sce_hmd_busy());
 sce_hmd_unload();assert(objects==1 && o->refs==2 && !made && !mutexes);
 assert(((uint32_t *)o->pages[0].bytes)[1]==0 && ((uint32_t *)o->pages[0].bytes)[0x17c/4]==1);
 vm_object_deallocate(alias);vm_object_deallocate(alias2);assert(!objects);
 curthread=&td;assert(!sce_hmd_load());sce_hmd_unload();assert(!objects && !made && !mutexes);
 assert(destroyed>0);puts("hmd production handlers PASS");return 0;
}
'''
    return shim + source + oracle + cases


class HMD(unittest.TestCase):
    def test_shared_status_menu_admission_rollback_and_map_lifetime(self):
        with tempfile.TemporaryDirectory(prefix='orbis-hmd-') as tmp:
            src, exe = Path(tmp,'test.c'), Path(tmp,'test')
            src.write_text(program())
            result = subprocess.run([os.environ.get('CC') or shutil.which('clang'),
                '-std=gnu17','-Wall','-Wextra','-Werror','-Wno-unused-function',
                '-Wno-unused-variable','-Wno-missing-field-initializers',
                '-fsanitize=address,undefined','-pthread',str(src),'-o',str(exe)],
                capture_output=True,text=True)
            self.assertEqual(result.returncode,0,result.stderr)
            result = subprocess.run([str(exe)],capture_output=True,text=True,timeout=10)
            self.assertEqual(result.returncode,0,result.stdout+result.stderr)

    def test_guest_builds(self):
        with tempfile.TemporaryDirectory(prefix='orbis-hmd-images-') as tmp:
            llvm = build.llvm_bin()
            for name, crt, builder in (('hmd','sce_crt.S',build.build_image),
                                       ('hmd_native','native_crt.S',build.build_native)):
                builder(llvm+'/clang',llvm+'/ld.lld',name,
                        [str(REPO/'tests/orbis/images'/n) for n in (crt,name+'.c')],tmp)


if __name__ == '__main__':
    unittest.main()
