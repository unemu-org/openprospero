"""Own-slot safety, conservative absence, summary privacy and staged identity."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import dynlib599_guest as guest
import title_guest

SRC = Path(__file__).resolve().parents[1] / "experiments/dynlib599"

class Probe(unittest.TestCase):
    def records(self):
        return [*(guest.summary.PREFIX + f"phase {p} capture complete" for p in ("main", "before", "after")),
                *(guest.summary.PREFIX + f"phase {p} target {t} loaded yes slot provider"
                  for p in ("main", "before", "after") for t in ("random", "rtc", "kernel")),
                guest.summary.PREFIX + "load random outcome skipped_present",
                guest.summary.PREFIX + "completed; tested imports never called",
                title_guest.end_line("t2_dynlib599"), title_guest.DONE]

    def test_summary_completeness_privacy_and_unknowns(self):
        rows = self.records()
        self.assertTrue(guest.completed(rows))
        self.assertEqual(guest.summary.extract(rows + ["<118>sce.dyn599_private value 123456"]), rows[:-2])
        for broken in (rows[1:], rows + [rows[0]], [s.replace("loaded yes", "loaded unknown") for s in rows],
                       [s.replace("slot provider", "slot unavailable") for s in rows]):
            self.assertFalse(guest.completed(broken))
        with self.assertRaises(ValueError):
            guest.summary.extract([guest.summary.PREFIX + "target random value 123456"])

    def test_staging_rejects_wrong_bytes_or_extra_modules(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp); (p / "sce_module").mkdir()
            mods = {n: hashlib.sha256(n.encode()).hexdigest() for n in ("libc.prx", "libSceFios2.prx")}
            for n in mods:
                (p / "sce_module" / n).write_bytes(n.encode())
            (p / "eboot.bin").write_bytes(b"own eboot")
            meta = dict(schema=1, experiment="t2_dynlib599", title_id="TMPS10056", capture="main-entry-slots",
                        phases=["main", "before", "after"], modules_sha256=mods,
                        eboot_sha256=hashlib.sha256(b"own eboot").hexdigest())
            (p / "dynlib599.json").write_text(json.dumps(meta))
            self.assertEqual(guest.validate(p), meta)
            (p / "pkg.gp4").write_text("own package metadata")
            (p / "sce_sys").mkdir()
            (p / "sce_sys/param.sfo").write_bytes(b"own SFO metadata")
            (p / "sce_sys/icon0.png").write_bytes(b"own icon metadata")
            self.assertEqual(guest.validate(p), meta)
            extra = p / "sce_module/observer.prx"; extra.write_bytes(b"stale")
            with self.assertRaises(ValueError): guest.validate(p)
            extra.unlink(); (p / "eboot.bin").write_bytes(b"changed")
            with self.assertRaises(ValueError): guest.validate(p)

    def test_real_capture_never_turns_failed_census_into_absence_or_dereferences_bad_slots(self):
        common = (SRC.parent / "dynlib_common.h").read_text()
        common = common[common.index("struct s04_info_ex"):common.rindex("#endif")]
        header = ('typedef unsigned long ps4abi_u64, ps4abi_size; typedef unsigned ps4abi_u32;\n'
                  '#define S04_DYNLIB_COMMON_H\n' + common +
                  '\nlong s04_sys4(long,long,long,long,long,int*);\n'
                  'unsigned long test_plt(unsigned);\n')
        capture = (SRC / "snapshot.c").read_text()
        start = capture.index("static ps4abi_u64 plt(")
        end = capture.index("static unsigned classify(", start)
        # Host is arm64: replace only x86 address acquisition; all runtime
        # range checks, decoding, syscalls and classifications stay unchanged.
        capture = capture[:start] + ('#define plt(k) test_plt(k)\n'
            'static int got_range(ps4abi_u64 at) { return at >= test_plt(0)+256 && '
            'at <= test_plt(0)+512-8; }\n') + capture[end:]
        adapter = r'''
#include "snapshot.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>
static unsigned char own[512] __attribute__((aligned(8))), provider[3][64];
static int scenario, calls;
unsigned long test_plt(unsigned k) { return (unsigned long)own + k*32; }
static void setup(unsigned k, unsigned long value) {
 unsigned char *p=own+k*32; int disp=(int)(256+k*8)-(int)(k*32+6);
 p[0]=0xff;p[1]=0x25;memcpy(p+2,&disp,4);p[6]=0x68;
 unsigned index=57+k;memcpy(p+7,&index,4);p[11]=0xe9;
 memcpy(own+256+k*8,&value,8);
}
long s04_sys4(long nr,long a,long b,long c,long d,int *failed) {
 (void)b;(void)d;*failed=0;calls++;
 if(nr==592) {
  int *h=(void*)a;h[0]=0;h[1]=1;h[2]=2;h[3]=3;
  *(unsigned long*)c=scenario==1?D599_CAP+1:scenario==5?3:4;
  if(scenario==2){*failed=1;return 1;}
  if(scenario==3)h[3]=1;
  return 0;
 }
 if(nr==608) {
  struct s04_info_ex *ie=(void*)c;
  if(scenario==4 && a==1){*failed=1;return 3;}
  strcpy(ie->name,a==0?"eboot.bin":a==1?"libSceRandom.sprx":a==2?"libSceRtc.sprx":"libkernel.sprx");
  ie->segment_count=1;ie->segments[0].addr=(unsigned long)(a?provider[a-1]:own);
  ie->segments[0].size=a?64:512;ie->segments[0].prot=5;
  return 0;
 }
 assert(nr==649 || nr==591);
 *(unsigned long*)c=nr==591?(unsigned long)provider[a-1]:0;
 return 0;
}
int main(void) {
 struct d599_snapshot s;
 setup(0,(unsigned long)provider[0]);setup(1,0xeffffffe00000000UL|58);
 setup(2,test_plt(2)+6);
 d599_capture(&s);assert(s.complete);
 assert(s.target[0].binding==D599_PROVIDER && s.target[1].binding==D599_RESOLVER && s.target[2].binding==D599_RESOLVER);
 setup(1,0xeffffffe00000000UL|59);d599_capture(&s);assert(s.target[1].binding==D599_OTHER);
 scenario=1;calls=0;d599_capture(&s);assert(!s.complete && calls==1 && s.target[0].loaded==D599_UNKNOWN);
 scenario=2;d599_capture(&s);assert(!s.complete && s.target[0].loaded==D599_UNKNOWN);
 scenario=3;d599_capture(&s);assert(!s.complete && s.target[0].loaded==D599_UNKNOWN);
 scenario=4;d599_capture(&s);assert(!s.complete && s.target[0].loaded==D599_UNKNOWN);
 scenario=5;d599_capture(&s);assert(s.complete && s.target[2].loaded==D599_NO);
 scenario=0;int bad=0x7ffffff0;memcpy(own+2,&bad,4);
 d599_capture(&s);assert(!s.complete && s.target[0].binding==D599_UNAVAILABLE);
 setup(0,(unsigned long)provider[0]);own[0]=0;
 d599_capture(&s);assert(!s.complete && !s.target[0].slot_valid);
 puts("slot and census guards passed; no import executed");
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp)
            for name, text in (("mock.h", header), ("snapshot.c", capture), ("adapter.c", adapter)):
                (p / name).write_text(text)
            cc = shutil.which("clang")
            subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror", "-fsanitize=address,undefined",
                            "-include", str(p / "mock.h"), "-I", str(SRC), str(p / "snapshot.c"),
                            str(p / "adapter.c"), "-o", str(p / "test")], check=True)
            r = subprocess.run([str(p / "test")], check=True, capture_output=True, text=True, timeout=20)
            self.assertIn("guards passed", r.stdout)
