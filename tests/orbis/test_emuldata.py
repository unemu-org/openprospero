"""Host execution of the production p_emuldata ownership rule at a Sony exec.

FreeBSD never initialises p_emuldata; it belongs to the ABI of the current
sysvec (sce_dynlib.h). Runs sce_proc_exec/get/hold/free from sce_dynlib.c with
kernel primitives doubled, under ASan/UBSan. imgact_sce's refusal of
non-FreeBSD ABIs needs exec itself and is not exercised here.
Run: python3 -m unittest discover -s tests/orbis -p test_emuldata.py -v
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import test_namedobj

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / 'kernel/sys/compat/sce'


def source():
    header = (SCE / 'sce_dynlib.h').read_text()
    state = header[header.index('struct sce_mmap_attr {'):header.index('struct sce_proc\t*')]
    dynlib = (SCE / 'sce_dynlib.c').read_text()
    lifecycle = dynlib[dynlib.index('void\nsce_dynlib_obj_free('):
                       dynlib.index('struct sce_obj *\nsce_dynlib_find_handle(')]
    dmem = (SCE / 'sce_dmem.c').read_text()
    pool = dmem[dmem.index('void\nsce_dmem_init('):dmem.index('/* No fd owns a domain:')]
    named = re.sub(r'^#include[^\n]*\n', '', (SCE / 'sce_namedobj.c').read_text(), flags=re.M)
    budget = (SCE / 'sce_budget.c').read_text()
    transfer = budget[budget.index('struct sce_budget *\nsce_budget_exec_hold('):
                      budget.index('/* As with EVF/IPMI')]
    return (test_namedobj.SHIM + state + pool + lifecycle +
            '#define sx_slock sx_xlock\n#define sx_sunlock sx_xunlock\n' + transfer + named +
            'int allocations(int kind) { return live[kind]; }\n' +
            (REPO / 'tests/orbis/host/emuldata.c').read_text())


class EmulDataOwnership(unittest.TestCase):
    def test_sony_exec_owns_emuldata_by_previous_sysvec_with_sanitizers(self):
        cc = os.environ.get('CC') or shutil.which('clang')
        self.assertIsNotNone(cc, 'host clang required')
        with tempfile.TemporaryDirectory(prefix='orbis-emuldata-') as directory:
            src = Path(directory, 'emuldata.c')
            exe = Path(directory, 'emuldata')
            src.write_text(source())
            subprocess.run([cc, '-pthread', '-O1', '-g', '-Wall', '-Wextra', '-Werror',
                            '-Wno-unused-function', '-fsanitize=address,undefined',
                            '-fno-sanitize-recover=undefined',
                            '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('emuldata host: native foreign garbage failure sony-to-sony '
                          'lazy assert PASS', result.stdout)

    def test_imgact_installs_state_through_the_ownership_rule(self):
        imgact = (SCE / 'imgact_sce.c').read_text()
        self.assertIn('sp = sce_proc_exec(imgp->proc);', imgact)
        self.assertNotIn('sce_proc_get(imgp->proc)', imgact)
        self.assertLess(imgact.index('budget = sce_budget_exec_hold(imgp->proc);'),
                        imgact.index('exec_new_vmspace(imgp, sv)'))
        self.assertIn('sp->budget = budget;', imgact)
        self.assertLess(imgact.index('sce_appinfo_exec_copy(imgp->proc, appinfo);'),
                        imgact.index('exec_new_vmspace(imgp, sv)'))
        self.assertIn('memcpy(sp->appinfo, appinfo, sizeof(sp->appinfo));', imgact)
        self.assertIn('sce_budget_drop(budget);', imgact)
        refusal = imgact.index('SV_PROC_ABI(imgp->proc) != SV_ABI_FREEBSD')
        self.assertLess(refusal, imgact.index('exec_new_vmspace(imgp, sv)'))


if __name__ == '__main__':
    unittest.main()
