"""Actual census/slot safety, categorical summaries and single-stage payload identity."""
import hashlib
import importlib.util
import json
import os
import struct
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import npdeps_calibration_guest as guest
import title_guest

SRC = Path(__file__).resolve().parents[1]/'experiments/npdeps-calibration'
spec = importlib.util.spec_from_file_location('npdeps_verify',SRC/'verify.py')
verify = importlib.util.module_from_spec(spec); spec.loader.exec_module(verify)

class NpdepsCalibration(unittest.TestCase):
    def records(self):
        bodies = ['name spc','procparam valid','proc612 success','census begin',
                  'module eboot.bin','module libkernel.sprx','census end complete']
        bodies += ['target '+t+' loaded yes slot provider' for t in guest.summary.TARGETS]
        bodies += ['data nputility loaded yes slot provider']
        bodies += ['capture complete','completed; no loads or tested import calls']
        return [guest.summary.PREFIX+b for b in bodies]+[title_guest.DONE,title_guest.end_line('t2_npdeps_calibration')]

    def test_summary_categories_order_duplicates_and_private_values(self):
        rows = self.records()
        self.assertTrue(guest.completed(rows,'spc'))
        self.assertFalse(guest.completed(rows,'control'))
        self.assertEqual(guest.summary.extract(rows+['<118>sce.npdeps_private address 123']),rows[:-2])
        # A syscall error is an observed outcome, not an incomplete query.
        self.assertTrue(guest.completed([r.replace('proc612 success','proc612 error') for r in rows]))
        for broken in [rows[1:],rows+[rows[0]],rows[:-1],
                       [r.replace('loaded yes','loaded unknown') for r in rows],
                       [r.replace('slot provider','slot unavailable') if 'target ' in r else r for r in rows],
                       [r.replace('loaded yes','loaded no') for r in rows],
                       [r.replace('module eboot.bin','module unavailable') for r in rows],
                       [r for r in rows if 'data nputility' not in r],
                       [r.replace('data nputility loaded yes slot provider','data nputility loaded no slot provider') for r in rows],
                       [r.replace('procparam valid','procparam invalid') for r in rows]]:
            self.assertFalse(guest.completed(broken))
        for body in ['target rtc loaded yes slot provider handle 99','module /system/libkernel.sprx',
                     'proc612 success rc 0','module x\t123','value 0xffffdeadbeef']:
            with self.assertRaises(ValueError):guest.summary.extract([guest.summary.PREFIX+body])

    def test_absent_transport_log_is_an_outcome_without_census(self):
        for lines in ([], [''], ['   ']):
            self.assertTrue(guest.observation(lines,False).startswith('ABSENT'))
        self.assertTrue(guest.observation(self.records(),False).startswith('INCOMPLETE'))
        self.assertTrue(guest.observation(self.records(),True).startswith('COMPLETE'))
        self.assertFalse(guest.completed([]))

    def test_kernel_diagnostics_keep_exact_title_pid_and_all_sources(self):
        serial = ('title-pid=1035\r\n'
                  'npdeps-dmesg: sce: pid 1035: dynlib: refused title: reason\r\n'
                  'npdeps-dmesg: sce: pid 10350: dynlib: unrelated\n'
                  'npdeps-dmesg: [1035 eboot.bin] unresolved-data message\n'
                  'npdeps-syslog: kernel: sce: pid 1035: dynlib missing-module\n')
        console = 'sce: pid 1035: dynlib: eager by data import\n[103 eboot.bin] unrelated\n'
        pid, sources, rows = guest.kernel_messages(serial,console)
        self.assertEqual(pid,'1035')
        self.assertEqual(len(sources['dmesg']),3)
        self.assertEqual(len(rows),4)
        self.assertFalse(any('unrelated' in row for row in rows))
        with self.assertRaises(ValueError): guest.kernel_messages('',console)
        with self.assertRaises(ValueError): guest.kernel_messages(serial+'title-pid=1036\n',console)
        command = guest.diagnostic_command()
        subprocess.run(['sh','-n'],input=command,text=True,check=True)
        self.assertIn('title-pid=$P',command)
        self.assertIn('dmesg -a',command)
        self.assertIn('sce_load_candidate:return',command)
        self.assertIn('sce_load_graph:return',command)

    def test_staged_identity_extra_files_and_variant(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp); (p/'sce_module').mkdir()
            files = {'eboot.bin':b'own title','sce_module/libc.prx':b'own libc',
                     'sce_module/libSceFios2.prx':b'own fios'}
            for rel,data in files.items():(p/rel).write_bytes(data)
            meta = dict(schema=1,experiment='t2_npdeps_calibration',variant='spc',title_id='TMPS10059',
                        capture='main-entry-only',phases=['main'],
                        eboot_sha256=hashlib.sha256(files['eboot.bin']).hexdigest(),
                        modules_sha256={Path(r).name:hashlib.sha256(d).hexdigest() for r,d in files.items() if r!='eboot.bin'})
            manifest = p/'npdeps-calibration.json'; manifest.write_text(json.dumps(meta))
            self.assertEqual(guest.validate(p),meta)
            (p/'sce_sys').mkdir(); (p/'sce_sys/param.sfo').write_bytes(b'package metadata')
            self.assertEqual(guest.validate(p),meta)
            extra = p/'sce_module/observer.prx';extra.write_bytes(b'extra')
            with self.assertRaises(ValueError):guest.validate(p)
            extra.unlink();meta['title_id']='TMPS10057';manifest.write_text(json.dumps(meta))
            with self.assertRaises(ValueError):guest.validate(p)
            meta['title_id']='TMPS10059';manifest.write_text(json.dumps(meta));(p/'eboot.bin').write_bytes(b'changed')
            with self.assertRaises(ValueError):guest.validate(p)

    @unittest.skipUnless(os.environ.get('NPDEPS_BUILD'), 'set NPDEPS_BUILD for final image mutation checks')
    def test_final_image_rejects_wrong_needed_data_type_addend_and_weak_import(self):
        build = Path(os.environ['NPDEPS_BUILD'])
        verify.verify_build(build)
        image = verify.Image(build/'spc/npdeps-calibration.oelf')
        tags = dict(image.tags)
        dl = next(p for p in image.ph if p[0] == 0x61000000)[2]
        data_rel = next(r for r in verify.relocations(image) if r[2] == image.elf_symbol('op_np_data_slot'))
        _, ordinal, _, si, _, _ = data_rel
        reloc = dl+tags[0x6100002f]+24*ordinal
        wrong_type = bytearray(image.d); struct.pack_into('<Q',wrong_type,reloc+8,(si<<32)|7)
        wrong_target = bytearray(image.d); struct.pack_into('<Q',wrong_target,reloc,0x1000)
        wrong_addend = bytearray(image.d); struct.pack_into('<q',wrong_addend,reloc+16,1)
        weak = bytearray(image.d); weak[dl+tags[0x61000039]+24*si+4] = (weak[dl+tags[0x61000039]+24*si+4]&15)|0x20
        wrong_ssl = image.d.replace(b'libSceSsl2.prx\0',b'libSceSslX.prx\0')
        duplicate = bytearray(image.d)
        other = next(r for r in verify.relocations(image) if not r[0] and r[4] == 8)
        struct.pack_into('<Q',duplicate,dl+tags[0x6100002f]+24*other[1]+8,(si<<32)|1)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/'bad.oelf'
            for data in (wrong_type,wrong_target,wrong_addend,weak,wrong_ssl,duplicate):
                path.write_bytes(data)
                with self.assertRaises(ValueError): verify.inspect(path,'spc')
        binary = bytearray((build/'spc/eboot.bin').read_bytes())
        # Tamper a verified mapped payload byte rather than optional trailer padding.
        entry = next(struct.unpack_from('<QQQQ',binary,0x20+i*32) for i in range(struct.unpack_from('<H',binary,0x18)[0])
                     if struct.unpack_from('<Q',binary,0x20+i*32)[0]&0xffff == 0x2804)
        binary[entry[1]] ^= 1
        with self.assertRaises(ValueError): verify.self_layout(binary,image)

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
static unsigned char own[512] __attribute__((aligned(8))), providers[8][64];
static int scenario, list_calls, info_calls;
void sceNpTitleMetadataIntCreateRequest(void) { assert(!"DATA function must never be called"); }
unsigned long test_plt(unsigned k) { return (unsigned long)own+k*32; }
static void setup(unsigned k,unsigned long value) {
 unsigned char *p=own+k*32;int disp=400+k*8-(k*32+6);unsigned ordinal=37+k;
 p[0]=0xff;p[1]=0x25;memcpy(p+2,&disp,4);p[6]=0x68;memcpy(p+7,&ordinal,4);p[11]=0xe9;
 memcpy(own+400+k*8,&value,8);
}
long s04_sys4(long nr,long a,long b,long c,long d,int *failed) {
 (void)b;(void)d;*failed=0;
 if(nr==592) {
  list_calls++;int *h=(void*)a;for(int i=0;i<10;i++)h[i]=i;
  *(unsigned long*)c=scenario==1?129:scenario==5?8:scenario==13?9:10;
  if(scenario==2){*failed=1;return 1;}
  if(scenario==3)h[9]=1;
  return 0;
 }
 if(nr==608) {
  info_calls++;struct s04_info_ex *ie=(void*)c;
  if(scenario==4 && a==1){*failed=1;return 3;}
  const char *names[]={"eboot.bin","libSceNet.sprx","libSceNetCtl.sprx","libSceHttp.sprx",
   "libSceSsl2.sprx","libSceRtc.sprx","libkernel.sprx","libSceLibcInternal.sprx","libSceSysmodule.sprx",
   "libSceNpUtility.sprx"};
  strcpy(ie->name,names[a]);ie->segment_count=1;
  if(scenario==6 && a==1)memset(ie->name,'x',256);
  if(scenario==7 && a==1)strcpy(ie->name,"/private/secret");
  if(scenario==8 && a==1)ie->segment_count=5;
  if(scenario==12 && a==1)strcpy(ie->name,"libSceNpUtility.sprx");
  if(a==9) {
   ie->segments[0].addr=scenario==11?1:(unsigned long)sceNpTitleMetadataIntCreateRequest;
   ie->segments[0].size=1;ie->segments[0].prot=5;return 0;
  }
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
 for(unsigned k=0;k<8;k++)setup(k,(unsigned long)providers[k]);
 pp_capture(&s);assert(s.complete && s.name_ok && !s.proc_failed && s.count==10 && list_calls==1);
 for(unsigned k=0;k<8;k++)assert(s.targets[k].loaded==PP_YES && s.targets[k].binding==PP_PROVIDER);
 assert(s.nputility.loaded==PP_YES && s.nputility.binding==PP_PROVIDER);
 scenario=11;pp_capture(&s);assert(s.complete && s.nputility.binding==PP_OTHER);
 scenario=12;pp_capture(&s);assert(!s.complete && s.nputility.loaded==PP_UNKNOWN);
 scenario=13;pp_capture(&s);assert(s.complete && s.nputility.loaded==PP_NO && s.nputility.binding==PP_OTHER);
 scenario=0;pp_capture(&s);
 assert(strcmp(s.names[1],"libSceNet.sprx")==0);
 setup(1,0xeffffffe00000000UL|38);pp_capture(&s);assert(s.targets[1].binding==PP_RESOLVER);
 setup(1,0xeffffffe00000000UL|39);pp_capture(&s);assert(s.targets[1].binding==PP_OTHER);
 setup(1,test_plt(1)+6);pp_capture(&s);assert(s.targets[1].binding==PP_RESOLVER);
 for(int n=1;n<=4;n++){scenario=n;info_calls=0;pp_capture(&s);assert(!s.complete && (n==3?s.nputility.loaded:s.targets[n==4?0:7].loaded)==PP_UNKNOWN);
  if(n<=2)assert(info_calls==0);
 }
 scenario=5;pp_capture(&s);assert(s.complete && s.targets[7].loaded==PP_NO && s.nputility.loaded==PP_NO);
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
            r = subprocess.run([str(p/'test')],text=True,capture_output=True,timeout=20)
            self.assertEqual(r.returncode,0,r.stdout+r.stderr)
            self.assertIn('guards passed',r.stdout)
