"""Actual capture safety, categorical privacy/completeness and matched-image identity."""
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import preload_param_guest as guest
import title_guest

SRC = Path(__file__).resolve().parents[1]/'experiments/preload-param'
spec = importlib.util.spec_from_file_location('pp_verify',SRC/'verify.py')
verify = importlib.util.module_from_spec(spec); spec.loader.exec_module(verify)

class PreloadParam(unittest.TestCase):
    def records(self):
        bodies = ['name spc','procparam valid','proc612 success','census begin',
                  'module eboot.bin','module libkernel.sprx','census end complete']
        bodies += ['target '+t+' loaded yes slot provider' for t in guest.summary.TARGETS]
        bodies += ['capture complete','completed; no loads or tested import calls']
        return [guest.summary.PREFIX+b for b in bodies]+[title_guest.DONE,title_guest.end_line('t2_preload_param')]

    def test_summary_categories_order_duplicates_and_private_values(self):
        rows = self.records()
        self.assertTrue(guest.completed(rows,'spc'))
        self.assertFalse(guest.completed(rows,'control'))
        self.assertEqual(guest.summary.extract(rows+['<118>sce.preload_private address 123']),rows[:-2])
        # A syscall error is an observed outcome, not an incomplete query.
        self.assertTrue(guest.completed([r.replace('proc612 success','proc612 error') for r in rows]))
        for broken in [rows[1:],rows+[rows[0]],rows[:-1],
                       [r.replace('loaded yes','loaded unknown') for r in rows],
                       [r.replace('slot provider','slot unavailable') for r in rows],
                       [r.replace('loaded yes','loaded no') for r in rows],
                       [r.replace('module eboot.bin','module unavailable') for r in rows],
                       [r.replace('procparam valid','procparam invalid') for r in rows]]:
            self.assertFalse(guest.completed(broken))
        for body in ['target rtc loaded yes slot provider handle 99','module /system/libkernel.sprx',
                     'proc612 success rc 0','module x\t123','value 0xffffdeadbeef']:
            with self.assertRaises(ValueError):guest.summary.extract([guest.summary.PREFIX+body])

    def test_staged_identity_extra_files_and_variant(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp); (p/'sce_module').mkdir()
            files = {'eboot.bin':b'own title','sce_module/libc.prx':b'own libc',
                     'sce_module/libSceFios2.prx':b'own fios'}
            for rel,data in files.items():(p/rel).write_bytes(data)
            meta = dict(schema=1,experiment='t2_preload_param',variant='spc',title_id='TMPS10058',
                        capture='main-entry-only',phases=['main'],
                        eboot_sha256=hashlib.sha256(files['eboot.bin']).hexdigest(),
                        modules_sha256={Path(r).name:hashlib.sha256(d).hexdigest() for r,d in files.items() if r!='eboot.bin'})
            manifest = p/'preload-param.json'; manifest.write_text(json.dumps(meta))
            self.assertEqual(guest.validate(p),meta)
            (p/'sce_sys').mkdir(); (p/'sce_sys/param.sfo').write_bytes(b'package metadata')
            self.assertEqual(guest.validate(p),meta)
            extra = p/'sce_module/observer.prx';extra.write_bytes(b'extra')
            with self.assertRaises(ValueError):guest.validate(p)
            extra.unlink();meta['title_id']='TMPS10057';manifest.write_text(json.dumps(meta))
            with self.assertRaises(ValueError):guest.validate(p)
            meta['title_id']='TMPS10058';manifest.write_text(json.dumps(meta));(p/'eboot.bin').write_bytes(b'changed')
            with self.assertRaises(ValueError):guest.validate(p)

    def test_pair_rejects_non_name_changes(self):
        a = b'prefix'+verify.NAMES['control']+b'suffix'
        b = b'prefix'+verify.NAMES['spc']+b'suffix'
        verify.pair(a,b,6)
        for other in [b[:-1]+b'X',b+b'X',a]:
            with self.assertRaises(ValueError):verify.pair(a,other,6)

    def test_actual_capture_safe_slots_names_failures_and_no_loads(self):
        common = (SRC.parent/'dynlib_common.h').read_text()
        common = common[common.index('struct s04_info_ex'):common.rindex('#endif')]
        header = ('typedef unsigned long ps4abi_u64,ps4abi_size;typedef unsigned ps4abi_u32;\n'
                  '#define S04_DYNLIB_COMMON_H\n'+common+
                  '\nlong s04_sys4(long,long,long,long,long,int*);\nunsigned long test_plt(unsigned);\n')
        capture = (SRC/'snapshot.c').read_text()
        start = capture.index('static ps4abi_u64 plt(')
        end = capture.index('static unsigned binding(',start)
        capture = capture[:start]+('#define plt(k) test_plt(k)\n'
            'static int got_range(ps4abi_u64 at) { return at>=test_plt(0)+400 && at<=test_plt(0)+512-8; }\n')+capture[end:]
        adapter = r'''
#include "snapshot.h"
#include "params.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>
const char op_preload_name[]="SceSpcPlayerCore";
const struct pp_proc_param op_preload_param = { .size=80, .sdk=0x01000051, .name=op_preload_name };
static unsigned char own[512] __attribute__((aligned(8))), providers[7][64];
static int scenario, list_calls, info_calls;
unsigned long test_plt(unsigned k) { return (unsigned long)own+k*32; }
static void setup(unsigned k,unsigned long value) {
 unsigned char *p=own+k*32;int disp=400+k*8-(k*32+6);unsigned ordinal=37+k;
 p[0]=0xff;p[1]=0x25;memcpy(p+2,&disp,4);p[6]=0x68;memcpy(p+7,&ordinal,4);p[11]=0xe9;
 memcpy(own+400+k*8,&value,8);
}
long s04_sys4(long nr,long a,long b,long c,long d,int *failed) {
 (void)b;(void)d;*failed=0;
 if(nr==592) {
  list_calls++;int *h=(void*)a;for(int i=0;i<8;i++)h[i]=i;
  *(unsigned long*)c=scenario==1?129:scenario==5?7:8;
  if(scenario==2){*failed=1;return 1;}
  if(scenario==3)h[7]=1;
  return 0;
 }
 if(nr==608) {
  info_calls++;struct s04_info_ex *ie=(void*)c;
  if(scenario==4 && a==1){*failed=1;return 3;}
  const char *names[]={"eboot.bin","libSceRandom.sprx","libSceRtc.sprx","libSceNpManager.sprx",
   "libSceNpCommon.sprx","libkernel.sprx","libSceLibcInternal.sprx","libSceSysmodule.sprx"};
  strcpy(ie->name,names[a]);ie->segment_count=1;
  if(scenario==6 && a==1)memset(ie->name,'x',256);
  if(scenario==7 && a==1)strcpy(ie->name,"/private/secret");
  if(scenario==8 && a==1)ie->segment_count=5;
  ie->segments[0].addr=(unsigned long)(a?providers[a-1]:own);
  ie->segments[0].size=a?64:512;ie->segments[0].prot=5;return 0;
 }
 if(nr==612){if(scenario==9){*failed=1;return 22;}return 0;}
 assert(nr==598); /* Any load, dlsym or other syscall is an error. */
 *(unsigned long*)a=scenario==10?1:(unsigned long)&op_preload_param;
 *(unsigned long*)b=80;return 0;
}
int main(void) {
 struct pp_snapshot s;
 for(unsigned k=0;k<7;k++)setup(k,(unsigned long)providers[k]);
 pp_capture(&s);assert(s.complete && s.name_ok && !s.proc_failed && s.count==8 && list_calls==1);
 for(unsigned k=0;k<7;k++)assert(s.targets[k].loaded==PP_YES && s.targets[k].binding==PP_PROVIDER);
 assert(strcmp(s.names[1],"libSceRandom.sprx")==0);
 setup(1,0xeffffffe00000000UL|38);pp_capture(&s);assert(s.targets[1].binding==PP_RESOLVER);
 setup(1,0xeffffffe00000000UL|39);pp_capture(&s);assert(s.targets[1].binding==PP_OTHER);
 setup(1,test_plt(1)+6);pp_capture(&s);assert(s.targets[1].binding==PP_RESOLVER);
 for(int n=1;n<=4;n++){scenario=n;info_calls=0;pp_capture(&s);assert(!s.complete && s.targets[n==4?0:6].loaded==PP_UNKNOWN);
  if(n<=2)assert(info_calls==0);
 }
 scenario=5;pp_capture(&s);assert(s.complete && s.targets[6].loaded==PP_NO);
 for(int n=6;n<=8;n++){scenario=n;pp_capture(&s);assert(!s.complete && s.targets[0].loaded==PP_UNKNOWN);}
 scenario=9;pp_capture(&s);assert(s.complete && s.name_ok && s.proc_failed);
 scenario=10;pp_capture(&s);assert(s.complete && !s.name_ok); /* no dereference of address 1 */
 scenario=0;int bad=0x7ffffff0;memcpy(own+2,&bad,4);pp_capture(&s);assert(!s.complete && s.targets[0].binding==PP_UNAVAILABLE);
 setup(0,(unsigned long)providers[0]);own[0]=0;pp_capture(&s);assert(!s.complete);
 assert(!pp_name("x\nsecret") && !pp_name("/path") && !pp_name("0x123") && pp_name("libc.prx"));
 puts("capture guards passed; no target executed and no load issued");
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp)
            for name,text in [('mock.h',header),('snapshot.c',capture),('adapter.c',adapter)]: (p/name).write_text(text)
            subprocess.run([shutil.which('clang'),'-std=c11','-Wall','-Wextra','-Werror','-fsanitize=address,undefined',
                            '-include',str(p/'mock.h'),'-I',str(SRC),str(p/'snapshot.c'),str(p/'adapter.c'),'-o',str(p/'test')],check=True)
            r = subprocess.run([str(p/'test')],text=True,capture_output=True,check=True,timeout=20)
            self.assertIn('guards passed',r.stdout)
