"""Execute production SBL handlers; compile real headers and guest probes."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest

import build
import run
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / "kernel/sys/compat/sce"
SOURCE = SCE / "sce_sbl_srv.c"
FREEBSD = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()


class SblSrv(unittest.TestCase):
    def test_production_layouts_records_status_refusals_isolation_and_lifetime(self):
        text = SOURCE.read_text()
        handlers = text[text.index("/* Start of the handlers"):text.index("/* End of the handlers")]
        text = (SCE / "imgact_sce.c").read_text()
        inuse = text[text.index("static bool\nsce_inuse("):text.index("/*\n * EXEC_SET")]
        # Other devices and allproc are empty; use the real SBL reference count
        # and the real module busy predicate, including after a native exec.
        doubles = """
#define sce_av_busy() false
#define sce_scanin_busy() false
#define sce_npdrm_busy() false
#define sce_rng_busy() false
#define sce_lvd_busy() false
#define sce_pfsctl_busy() false
#define sce_icc_busy() false
#define sce_devact_busy() false
#define sce_hid_busy() false
#define sce_mbus_busy() false
#define sce_sshot_busy() false
#define sce_hmd_busy() false
#define orbis_graphics_busy() false
#define orbis_codec_busy() false
#define sx_slock(p) ((void)0)
#define sx_sunlock(p) ((void)0)
#define FOREACH_PROC_IN_SYSTEM(p) for ((p)=NULL; (p)!=NULL; (p)=NULL)
"""
        with tempfile.TemporaryDirectory(prefix="orbis-sbl-srv-") as tmp:
            source, exe = Path(tmp, "test.c"), Path(tmp, "test")
            source.write_text((REPO / "tests/orbis/host/sbl_srv_shim.h").read_text()
                              + '#include <compat/sce/sce_sbl_srv.h>\n' + handlers
                              + doubles + inuse
                              + (REPO / "tests/orbis/host/sbl_srv.c").read_text())
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-O1", "-g",
                            *KERNEL_WARNINGS, "-fsanitize=address,undefined",
                            "-I", str(REPO / "kernel/sys"), str(source), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("rollback PASS", result.stdout)

    def test_real_kernel_headers(self):
        with tempfile.TemporaryDirectory(prefix="orbis-sbl-srv-headers-") as tmp:
            Path(tmp, "machine").symlink_to(FREEBSD / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(FREEBSD / "sys/x86/include")
            result = subprocess.run([
                os.environ.get("CC") or shutil.which("clang"), "-target", "x86_64-unknown-freebsd15",
                "-ffreestanding", "-fsyntax-only", "-std=gnu17", "-nostdinc", *KERNEL_WARNINGS,
                "-I", tmp, "-I", str(FREEBSD / "sys"), "-I", str(FREEBSD / "include"),
                "-I", str(REPO / "kernel/sys"), "-D_KERNEL", "-DKLD_MODULE", "-DWITNESS", "-DINVARIANTS",
                "-D__printf__=__freebsd_kprintf__", str(SOURCE)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_probes_compile(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-sbl-srv-images-") as tmp:
            build.build_image(cc, lld, "sbl_srv", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "sbl_srv.c")], tmp)
            build.build_native(cc, lld, "sbl_srv_native", [str(Path(build.IMAGES, name)) for name in
                               ("native_crt.S", "sbl_srv_native.c")], tmp)

    def test_jail_unhides_only_named_sbl_node(self):
        rules = (REPO / "config/devfs.orbis.rules").read_text()
        self.assertIn("add path sbl_srv unhide", rules.splitlines())
        self.assertNotIn("add path 'sbl*' unhide", rules)

    def test_contract_is_runnable(self):
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        record = next(r for r in records if r["name"] == "sbl_srv")
        self.assertEqual(record["status"], "partial")
        self.assertEqual({(r["command"], r["direction"], r["size"]) for r in record["ioctl"]}, {
            (0x40845303, "out", 132), (0xc0845302, "inout", 132),
            (0xc0a84b01, "inout", 168), (0xc0a84b02, "inout", 168)})
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        for selector in ("sbl_srv", "sbl_srv.c", "sbl_srv_native.c"):
            self.assertEqual(run.select_groups([selector], plan, []), {"setup", "sbl_srv"})


if __name__ == "__main__":
    unittest.main()
