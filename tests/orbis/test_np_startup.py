"""Main-entry title import checks, capture bounds and staged-image identity."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch
from types import SimpleNamespace

import np_startup_guest
import title_guest
import run

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "tests/experiments/np-startup"
spec = importlib.util.spec_from_file_location("np_verify", SRC / "verify.py")
verify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify)

class ImportContract(unittest.TestCase):
    def fixture(self):
        strings={1:"libkernel.prx",2:"libSceNpManager.prx",3:"libSceNpCommon.prx",
                 4:"libSceSysmodule.prx",11:"libkernel",12:"libSceNpManager",
                 13:"libSceNpCommon",14:"libSceSysmodule",15:"libOpNpObserver.prx"}
        names=("unused_kernel_import","sceNpCheckNpAvailability","sceNpArchInit",
               "sceSysmoduleLoadModuleInternal")
        title=SimpleNamespace(tags=[(1,i) for i in range(1,5)],syms=[],cstr=strings.__getitem__)
        for i,name in enumerate(names):
            libid,modid=i+2,i+7
            title.tags += [(0x61000015,(libid<<48)|(11+i)),
                           (0x6100000f,(modid<<48)|(11+i))]
            title.syms.append((verify.nid(name)+"#"+verify.NID_ALPHA[libid]+"#"+
                               verify.NID_ALPHA[modid],0,0))
        return title

    def test_system_import_identities_allow_independent_nonordinal_ids(self):
        with patch.object(verify,"Image",return_value=self.fixture()):
            self.assertEqual(verify.inspect("own-title")[0],"libkernel.prx")

    def test_observer_dependency_or_symbol_and_wrong_import_identity_are_rejected(self):
        for case in ("dependency","symbol","library","module"):
            title=self.fixture()
            if case=="dependency":title.tags.append((1,15))
            elif case=="symbol":title.syms.append((verify.nid("opNpObserverRead")+"#A#A",0,0))
            else:
                old_tag=0x61000015 if case=="library" else 0x6100000f
                title.tags=[(t,(v & ~0xffffffff)|13) if t==old_tag and v & 0xffffffff==12 else (t,v)
                            for t,v in title.tags]
            with self.subTest(case=case),patch.object(verify,"Image",return_value=title):
                with self.assertRaises(ValueError):verify.inspect("own-title")

class Stage(unittest.TestCase):
    def test_gate_uses_completion_oracle_and_saves_only_safe_summary(self):
        log=["<118>sce.npstart_summary capture main_entry; phases main_before_after",
             *[f"<118>sce.npstart_summary phase {p} capture complete" for p in (2,4,3)],
             "<118>sce.npstart_summary completed; no queried address called",
             "<118>sce.npstart_private handle 99 base 12340000",
             title_guest.DONE,title_guest.end_line("t2_np_startup")]
        with tempfile.TemporaryDirectory() as tmp:
            class Runner:
                out=tmp
                def sh(self, *args): return "\n".join("title-log: "+x for x in log)
                def check(self, name, valid, detail): checks.append((name,valid))
                def skip(self, *args): raise AssertionError("calibration must be checked")
            checks=[]
            rc=lambda _:dict.fromkeys(("title-swap-rc","title-left","title-restore-rc"),0) | {
                "title-done":1,"title-alive":1}
            title_guest.check_title(Runner(),{"staged":True,"calibration":"t2_np_startup"},rc,"jexec sony")
            self.assertEqual(checks,[(title_guest.run_check("t2_np_startup"),True),
                                     (title_guest.log_check("t2_np_startup"),True)])
            saved=Path(tmp,"runs/title-t2_np_startup/summary.txt").read_text()
            self.assertNotIn("npstart_private",saved)
            self.assertIn("capture main_entry",saved)
            log[:]=[x for x in log if "phase 2 " not in x]
            checks.clear()
            title_guest.check_title(Runner(),{"staged":True,"calibration":"t2_np_startup"},rc,"jexec sony")
            self.assertFalse(checks[-1][1])

    def test_gate_plan_runs_only_the_dedicated_title(self):
        plan=run.make_plan({"self":{"refused":{}},"title":{"staged":True,"calibration":"t2_np_startup"}})
        commands=[c for c in plan.commands if c[3]=="title"]
        self.assertEqual(len(commands),1)
        self.assertIn("t2_np_startup",commands[0][0])

    def test_gate_builder_selects_this_title_without_requiring_pkg_signing(self):
        with tempfile.TemporaryDirectory() as tmp:
            def build(args, **kwargs):
                self.assertTrue(args[4].endswith("tests/experiments/np-startup"))
                self.assertIn("-DPS4_BUILD_PKG=OFF",args[2])
                self.assertNotIn("REGMGR_POLICY_GUEST",args[2])
                return type("Result",(),{"returncode":0})()
            with patch.object(title_guest.subprocess,"run",side_effect=build):
                got=title_guest.build_app(tmp,{"OP_NP_STARTUP_TITLE":"1"},"/own/runtime")
            self.assertEqual(got,Path(tmp)/"title-host/pkg-stage")

    def test_calibration_request_cannot_silently_use_normal_host(self):
        with tempfile.TemporaryDirectory() as tmp:
            p=Path(tmp);fw=p/"fw";app=p/"app"
            (fw/"system/common/lib").mkdir(parents=True)
            (fw/"system/common/lib/libkernel.sprx").write_bytes(b"own fake firmware")
            (fw/"system/priv/lib").mkdir(parents=True)
            (app/"sce_module").mkdir(parents=True)
            (app/"eboot.bin").write_bytes(b"normal host")
            with self.assertRaises(SystemExit):
                title_guest.stage(p/"out",{"OP_PS4_FW":str(fw),"OP_TITLE_APP":str(app),
                                          "OP_NP_STARTUP_TITLE":"1"},"/runtime")

    def test_completion_requires_main_before_after_and_rejects_old_design(self):
        lines=["<118>sce.npstart_summary capture main_entry; phases main_before_after",
               *[f"<118>sce.npstart_summary phase {p} capture complete" for p in (2,4,3)],
               "<118>sce.npstart_summary completed; no queried address called",
               title_guest.DONE,title_guest.end_line("t2_np_startup")]
        self.assertTrue(np_startup_guest.completed(lines))
        for phase in (2,4,3):
            self.assertFalse(np_startup_guest.completed([x for x in lines if f"phase {phase} " not in x]))
        self.assertFalse(np_startup_guest.completed(lines+[lines[1]]))
        with self.assertRaises(ValueError):
            np_startup_guest.completed(lines+["<118>sce.npstart_summary observer initializer once"])

    def test_summary_omits_private_values_and_refuses_new_value_fields(self):
        safe="<118>sce.npstart_summary phase 2 list 592 target common heap absent"
        self.assertEqual(np_startup_guest.extract_summary([safe,
                         "<118>sce.npstart_private handle 99 base 12340000"]),[safe])
        with self.assertRaises(ValueError):
            np_startup_guest.extract_summary(["<118>sce.npstart_summary common base 12340000"])

    def test_identity_refuses_old_design_stale_observer_or_changed_payload(self):
        with tempfile.TemporaryDirectory() as tmp:
            p=Path(tmp);(p/"sce_module").mkdir()
            files=("eboot.bin","sce_module/libc.prx","sce_module/libSceFios2.prx")
            for rel in files:(p/rel).write_bytes(b"own fixture")
            h=hashlib.sha256(b"own fixture").hexdigest()
            meta={"schema":2,"experiment":"t2_np_startup","capture":"main-entry","phases":[2,4,3],
                  "eboot_sha256":h,"modules_sha256":{"libc.prx":h,"libSceFios2.prx":h}}
            (p/"np-startup.json").write_text(json.dumps(meta))
            self.assertEqual(np_startup_guest.validate(p)["capture"],"main-entry")
            for rel in files:
                (p/rel).write_bytes(b"changed")
                with self.assertRaises(ValueError):np_startup_guest.validate(p)
                (p/rel).write_bytes(b"own fixture")
            old=p/"sce_module/libOpNpObserver.prx";old.write_bytes(b"obsolete own observer")
            with self.assertRaises(ValueError):np_startup_guest.validate(p)
            old.unlink()
            meta.pop("capture")
            (p/"np-startup.json").write_text(json.dumps(meta))
            with self.assertRaises(ValueError):np_startup_guest.validate(p)

    def test_ready_system_command_never_swaps_firmware_and_keeps_cleanup(self):
        cmd=title_guest.command("jexec sony","t2_np_startup",system_ready=True)
        self.assertNotIn("mv /system",cmd)
        self.assertNotIn("mv /root/title",cmd)
        self.assertIn("trap restore EXIT",cmd)
        self.assertIn("title-left=",cmd)
        subprocess.run(["sh","-n","-c",cmd],check=True)

class Snapshot(unittest.TestCase):
    def test_real_capture_handles_missing_anchors_bad_ranges_duplicates_and_oversize(self):
        common=(SRC.parent/"dynlib_common.h").read_text()
        common=common[common.index("struct s04_info_ex"):common.rindex("#endif")]
        header=('typedef unsigned long ps4abi_u64, ps4abi_size; typedef unsigned ps4abi_u32;\n'
                '#define S04_DYNLIB_COMMON_H\n'+common+
                '\nlong s04_sys4(long,long,long,long,long,int*);\n')
        adapter=r'''
#include "snapshot.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>
static unsigned char mem[2][0x60000];
static int scenario, queried;
long s04_sys4(long n,long a,long b,long c,long d,int *failed) {
 (void)d; *failed=0; queried++;
 if(n==592 || n==659) {
  int *h=(void*)a; h[0]=10;h[1]=11;h[2]=12;
  if(scenario==4)h[2]=11;
  *(unsigned long*)c=scenario==3?NP_CAP+1:3; return 0;
 }
 if(n==608) {
  struct s04_info_ex *i=(void*)c; unsigned k=a==12?1:0;
  strcpy(i->name,a==10?"libkernel.sprx":a==11?"libSceNpManager.sprx":"libSceNpCommon.sprx");
  i->segment_count=2;i->segments[0].addr=(unsigned long)mem[k];
  i->segments[0].size=0x40000;i->segments[0].prot=5;
  i->segments[1].addr=(unsigned long)mem[k]+0x40000;
  i->segments[1].size=0x20000;i->segments[1].prot=scenario==2?0:3;
  return 0;
 }
 if(n==649) { *(unsigned long*)c=0;return 0; }
 assert(n==591);
 if(scenario==1 || !strcmp((char*)b,"module_start") || !strcmp((char*)b,"BaOKcng8g88")) {
  *failed=1;return 3;
 }
 *(unsigned long*)c=(unsigned long)mem[a==12?1:0]+(a==12?0x5e10:0x19f10);return 0;
}
int main(void) {
 struct np_snapshot s;
 *(unsigned*)(mem[1]+0x480ac)=0xffffffff;
 *(unsigned long*)(mem[1]+0x480c0)=0x12340000;
 *(unsigned long*)(mem[1]+0x480c8)=0x12340020;
 np_capture(&s,2);
 assert(s.complete && s.list[0].target[NP_COMMON].state_valid);
 assert(s.list[0].target[NP_COMMON].state==0xffffffff && s.list[0].target[NP_COMMON].heap==0x12340020);
 scenario=1;np_capture(&s,2);assert(!s.list[0].target[NP_COMMON].state_valid);
 scenario=2;np_capture(&s,2);assert(!s.list[0].target[NP_COMMON].state_valid);
 scenario=3;queried=0;np_capture(&s,2);assert(!s.complete && queried==2);
 scenario=4;np_capture(&s,2);assert(!s.complete && s.list[0].target[NP_MANAGER].matches==2);
 puts("snapshot guards passed; queried addresses never executed");
}
'''
        with tempfile.TemporaryDirectory() as tmp:
            tmp=Path(tmp);(tmp/"mock.h").write_text(header);(tmp/"adapter.c").write_text(adapter)
            cc=shutil.which(os.environ.get("CC","cc"))
            subprocess.run([cc,"-std=c11","-Wall","-Wextra","-Werror","-include",str(tmp/"mock.h"),
                            "-I",str(SRC),str(SRC/"snapshot.c"),str(tmp/"adapter.c"),"-o",str(tmp/"test")],check=True)
            result=subprocess.run([str(tmp/"test")],check=True,capture_output=True,text=True,timeout=10)
            self.assertIn("snapshot guards passed",result.stdout)
