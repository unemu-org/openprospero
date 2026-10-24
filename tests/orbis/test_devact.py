"""Execute production handlers; compile real kernel headers and guest probes."""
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
SOURCE = REPO / "kernel/sys/compat/sce/sce_devact.c"
FREEBSD = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()


class DevAct(unittest.TestCase):
    def test_production_status_isolation_lifetime_failures_and_log_identity(self):
        text = SOURCE.read_text()
        handlers = text[text.index("/* Start of the handlers"):text.index("/* End of the handlers")]
        with tempfile.TemporaryDirectory(prefix="orbis-devact-") as tmp:
            # Exercise the shared logger and FreeBSD limiter, with only ticks
            # and the final kernel log sink supplied by the host shim.
            timing = (FREEBSD / "sys/kern/kern_time.c").read_text()
            limiter = timing[timing.index("int\neventratecheck("):timing.index(
                "\nstatic void\nitimer_start", timing.index("int\neventratecheck("))]
            logging = (REPO / "kernel/sys/compat/sce/sce_mdbg.c").read_text()
            logger = logging[logging.index("bool\nsce_unsupported("):logging.index(
                "\nint\nsce_mdbg_service(", logging.index("bool\nsce_unsupported("))]
            source, exe = Path(tmp, "test.c"), Path(tmp, "test")
            source.write_text((REPO / "tests/orbis/host/devact_shim.h").read_text()
                              + limiter + logger + '#include <compat/sce/sce_devact.h>\n'
                              + handlers + (REPO / "tests/orbis/host/devact.c").read_text())
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-pthread", "-O1", "-g",
                            *KERNEL_WARNINGS, "-fsanitize=address,undefined",
                            "-I", tmp, "-I", str(REPO / "kernel/sys"), str(source), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("diagnostics PASS", result.stdout)

    def test_read_predicate_consumes_full_first_word_and_status_only(self):
        source = (REPO / "tests/orbis/images/devact.c").read_text()
        predicate = source[source.index("static int is_expired2("):source.index("int main(void)")]
        shim = r'''#include <assert.h>
#include <stdint.h>
#include <stddef.h>
#include <string.h>
typedef long long i64;
static int failed, transport, opens, reads;
static uint32_t reply[4], header[4];
static i64 call(int nr, i64 a, i64 b, i64 c) {
    failed=0;
    if (nr==5) { opens++; return opens==1 ? 10 : 11; }
    if (nr==54) {
        assert(a==10 && b==0x40105303);
        memcpy((void *)c,reply,sizeof(reply)); return transport;
    }
    assert(nr==3 && a==11 && c==16);
    reads++; memcpy((void *)b,header,sizeof(header)); return 16;
}
#define S(n,a,b,c) call(n,(i64)(a),(i64)(b),(i64)(c))
#define SCE_DEVACT_NOT_EXPIRED 0x40105303
static int success(i64 n) { return !failed && n>=0; }
static void close_fd(i64 n) { assert(n==10 || n==11); }
'''
        exercise = r'''
static void check_reply(uint32_t a,uint32_t b,uint32_t c,uint32_t d,int result,int fallback) {
    reply[0]=a;reply[1]=b;reply[2]=c;reply[3]=d;
    opens=reads=0;
    assert(is_expired2("/system_ex/app/NPXS20001/eboot.bin")==result);
    assert(opens==1+fallback && reads==fallback);
}
int main(void) {
    header[0]=0x464c457f; /* ELF makes unintended fallback visible. */
    /* Supervisor's raw retail words and our consumed-field projection. */
    check_reply(0x00000001U,0,1,0,0,0);
    check_reply(0x00000001U,0,0,0,0,0);
    check_reply(0x80000000U,0,0,0,0,0); /* High bit isn't an error. */
    check_reply(0x100U,0,0,0,0,0); /* Test all 32 bits, not just byte 0. */
    check_reply(1,~0U,~0U,0,0,0); /* Unconsumed words cannot affect it. */
    check_reply(0,~0U,1,0,1,1); /* Word +8 isn't the shortcut flag. */
    check_reply(0x00000001U,0,1,1,1,1); /* Status must be zero. */
    check_reply(0x00000001U,0,1,0x100U,1,1);
    check_reply(0x00000001U,0,1,0x80000000U,1,1);
    transport=-1;check_reply(0x00000001U,0,1,0,1,1);
    transport=0;header[0]=0x1d3d154f;header[2]=8U<<8;
    check_reply(0,0,1,0,0,1); /* MEASURED retail SELF type is exempt. */
    header[2]=1U<<8;check_reply(0,0,1,0,1,1);
    header[2]=4U<<8;check_reply(0,0,1,0,1,1);
    opens=reads=0;assert(is_expired2(NULL)==0 && opens==1 && !reads);
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix="orbis-devact-predicate-") as tmp:
            src, exe = Path(tmp, "predicate.c"), Path(tmp, "predicate")
            src.write_text(shim + predicate + exercise)
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-O1", "-g",
                            "-Wall", "-Wextra", "-Werror", "-fsanitize=address,undefined",
                            str(src), "-o", str(exe)], check=True)
            subprocess.run([str(exe)], check=True)

    def test_real_kernel_headers(self):
        with tempfile.TemporaryDirectory(prefix="orbis-devact-headers-") as tmp:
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
        with tempfile.TemporaryDirectory(prefix="orbis-devact-images-") as tmp:
            build.build_image(cc, lld, "devact", [str(Path(build.IMAGES, name)) for name in
                              ("sce_crt.S", "devact.c")], tmp)
            build.build_native(cc, lld, "devact_native", [str(Path(build.IMAGES, name)) for name in
                               ("native_crt.S", "devact_native.c")], tmp)

    def test_readonly_console_probe_compiles(self):
        runtime = Path.home() / "src/orbis-ports/ps4-abi-console-run/abi-core/runtime"
        with tempfile.TemporaryDirectory(prefix="orbis-devact-console-") as tmp:
            build.build_payload(build.llvm_bin()+"/clang", build.llvm_bin()+"/ld.lld",
                                "t2_devact_readonly", str(REPO / "tests/experiments/t2_devact_readonly.c"),
                                str(runtime), "uncommitted", tmp)

    def test_contract_is_runnable(self):
        records = tomllib.loads((REPO / "contracts/orbis/devices.toml").read_text())["device"]
        record = next(r for r in records if r["name"] == "devact")
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["devact.c"], plan, []), {"setup", "devact"})


if __name__ == "__main__":
    unittest.main()
