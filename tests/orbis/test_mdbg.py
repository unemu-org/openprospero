"""Production 601 wait/cancel and diagnostics with deterministic kernel doubles.

No retail kernel simulation. The scripted sleep checks lock dropping, spurious
wakes and interruptions. C execution is deliberately disabled on Darwin.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCE = ROOT / "kernel/sys/compat/sce"


def program():
    source = (SCE / "sce_mdbg.c").read_text()
    source = re.sub(r"^#include[^\n]*\n", "", source, flags=re.M)
    thread = (SCE / "sce_thread.c").read_text()
    helpers = thread[thread.index("bool\nsce_thread_mdbg_cancelled_locked("):
                     thread.index("int\nsys_orbis_thr_new(")]
    return ((ROOT / "tests/orbis/host/mdbg_shim.h").read_text() + helpers + source
            + (ROOT / "tests/orbis/host/mdbg.c").read_text())


class Mdbg(unittest.TestCase):
    @unittest.skipIf(sys.platform == "darwin", "no C compilation on the Mac")
    def test_production_wait_cancel_lifetime_and_logging(self):
        with tempfile.TemporaryDirectory(prefix="sce-mdbg-") as tmp:
            src, exe = Path(tmp, "test.c"), Path(tmp, "test")
            src.write_text(program())
            subprocess.run([os.environ.get("CC") or shutil.which("clang"),
                            "-std=c11", "-Wall", "-Wextra", "-Werror",
                            "-fsanitize=address,undefined", "-g", str(src),
                            "-o", str(exe)], check=True)
            p = subprocess.run([str(exe)], capture_output=True, text=True, timeout=10)
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
            self.assertIn("mdbg production wait/cancel/logging PASS", p.stdout)

    def test_host_translation_unit_can_be_assembled_without_running_a_compiler(self):
        text = program()
        self.assertNotIn("#include <compat/", text)
        self.assertEqual(text.count("\nsce_mdbg_service(struct thread *td, int op,"), 1)
        for case in ("test_waits", "test_registration", "test_single_waiter",
                     "test_reregistration_races", "test_lifecycle", "test_logging"):
            self.assertIn(case + "();", text)

    def test_exit_exec_share_detach_before_process_state_release(self):
        source = (SCE / "sce_dynlib.c").read_text()
        detach = source[source.index("void\nsce_proc_free("):]
        self.assertLess(detach.index("sce_mdbg_detach(p, sp)"),
                        detach.index("p->p_emuldata = NULL"))
        self.assertLess(detach.index("sce_mdbg_detach(p, sp)"),
                        detach.index("sce_proc_release(sp)"))
        sysvec = (ROOT / "kernel/sys/compat/orbis/orbis_sysvec.c").read_text()
        for hook in ("orbis_onexit", "orbis_onexec_old"):
            body = sysvec[sysvec.index("\n" + hook + "("):].split("\n}", 1)[0]
            self.assertIn("sce_proc_free(", body)


if __name__ == "__main__":
    unittest.main()
