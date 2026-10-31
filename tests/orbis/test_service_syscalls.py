"""Replay saved retail observations through production handlers; compile guest/ABI."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import build
import run
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
SCE = REPO / "kernel/sys/compat/sce"


def retail_oracle():
    """Only expectations read from the saved text logs; no firmware dependency.

    mode 5 uses the public wrapper in the probe; replay its observed syscall
    boundary too. Missing raw lines stay missing. Info checks are attached only
    to the immediately preceding logged query, never invented for other cases.
    """
    lines = (REPO / "tests/experiments/t3_service_time.expected").read_text().splitlines()
    cases = []
    query = re.compile(r"sce.svc (638|639) seconds (-?\d+) isdst (-?\d+) mode (\d+) "
                       r"rc (\d+) carry (-?\d+) guards (\d+) converted ([0-9a-f]+) dst ([0-9a-f]+)")
    info = re.compile(r"sce.svc (638|639) info words ([0-9a-f]+) ([0-9a-f]+) tail ([0-9a-f]+) ([0-9a-f]+)")
    for line in lines:
        match = query.fullmatch(line)
        if match:
            nr, seconds, hint, mode, rc, carry, guards = map(int, match.groups()[:7])
            assert rc == 0 and carry in (0, -1) and guards == 1, line
            cases.append([nr, seconds, hint, mode, rc, int(match[8], 16), int(match[9], 16), None])
        elif match := info.fullmatch(line):
            assert cases and cases[-1][0] == int(match[1])
            assert int(match[4], 16) == int(match[5], 16) == 0xa5a5a5a5a5a5a5a5
            cases[-1][-1] = [int(match[2], 16), int(match[3], 16)]
    assert len(cases) == 35, "saved time record unexpectedly changed"
    text = "struct retail_case { int nr; int64_t seconds; int hint,mode,error; uint64_t converted,offset; int has_info; uint64_t info[2]; };\n"
    text += "static const struct retail_case retail_cases[]={\n"
    for nr, seconds, hint, mode, rc, converted, offset, words in cases:
        text += (f"{{{nr},{seconds},{hint},{mode},{rc},UINT64_C({converted}),UINT64_C({offset}),"
                 f"{int(words is not None)},{{" + ",".join(f"UINT64_C({w})" for w in (words or [0, 0])) + "}},\n")
    text += "};\n"
    # Name observations include the exact decoded first 16 bytes and changed
    # boundaries. Own IDs are remapped to the native process/thread doubles.
    names = (REPO / "tests/experiments/t3_service_names.expected").read_text()
    snapshots = re.findall(r"sce.svc 616 off 0 words ([0-9a-f]+) ([0-9a-f]+)", names)
    expected_names = []
    for first, second in (snapshots[0], snapshots[-1]):
        raw = int(first, 16).to_bytes(8, "little") + int(second, 16).to_bytes(8, "little")
        expected_names.append(raw.split(b"\0", 1)[0].decode("ascii"))
    assert expected_names == ["ScePartyDaemon", "GoldHENLoader"]
    text += "static const char *retail_names[]={" + ",".join('"' + n + '"' for n in expected_names) + "};\n"
    text += "struct retail_name_case { int thread,mode,error,nul,end; };\nstatic const struct retail_name_case retail_name_cases[]={\n"
    for thread, mode, rc, carry, guards, nul, end in re.findall(
            r"sce.svc 616 thread (\d+) mode (\d+) rc (\d+) carry (-?\d+) guards (\d+) nul (\d+) changed-end (\d+)", names):
        assert int(guards) == 1 and int(carry) in (0, 1, -1)
        text += "{" + ",".join((thread, mode, rc, nul, end)) + "},\n"
    text += "};\n"
    memory = (REPO / "tests/experiments/t3_service_fmem.expected").read_text()
    text += "struct retail_memory_case { int mode,error; uint64_t a,b; };\nstatic const struct retail_memory_case retail_memory_cases[]={\n"
    for mode, rc, carry, guards, first, first_tail, second, second_tail in re.findall(
            r"sce.svc 615 mode (\d+) rc (\d+) carry (-?\d+) guards (\d+) a ([0-9a-f]+) ([0-9a-f]+) b ([0-9a-f]+) ([0-9a-f]+)", memory):
        assert int(guards) == 1 and int(carry) in (0, 1, -1)
        assert int(first_tail, 16) == int(second_tail, 16) == 0xa5a5a5a5a5a5a5a5
        text += f"{{{mode},{rc},UINT64_C({int(first, 16)}),UINT64_C({int(second, 16)})}},\n"
    return text + "};\n"


class ServiceSyscalls(unittest.TestCase):
    def test_production_handlers_and_retail_records_sanitizers(self):
        def source(name):
            return re.sub(r"^#include[^\n]*\n", "", (SCE / name).read_text(), flags=re.M)
        clock = source("sce_clock.c")
        text = ((REPO / "tests/orbis/host/service_syscalls.c").read_text() +
                source("sce_proc_info.c") + source("sce_timezone.c") +
                clock[clock.index("/* Start timezone handlers."):])
        text += retail_oracle()
        text += (REPO / "tests/orbis/host/service_syscalls_cases.c").read_text()
        with tempfile.TemporaryDirectory(prefix="service-host-") as tmp:
            src, exe = Path(tmp, "test.c"), Path(tmp, "test")
            src.write_text(text)
            subprocess.run([shutil.which("clang"), "-pthread", "-O1", "-g", *KERNEL_WARNINGS,
                            "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined",
                            "-I", str(REPO / "kernel/sys"), str(src), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], text=True, capture_output=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("service handlers jail state atomic copies retail replay PASS", result.stdout)

    def test_actual_kernel_headers(self):
        fb = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()
        with tempfile.TemporaryDirectory(prefix="service-kernel-headers-") as tmp:
            Path(tmp, "machine").symlink_to(fb / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(fb / "sys/x86/include")
            subprocess.run(["awk", "-f", str(fb / "sys/tools/vnode_if.awk"),
                            str(fb / "sys/kern/vnode_if.src"), "-h", "-p", "-q"],
                           cwd=tmp, check=True)
            flags = [shutil.which("clang"), "-target", "x86_64-unknown-freebsd15",
                     "-ffreestanding", "-fsyntax-only", "-std=gnu17", "-nostdinc", *KERNEL_WARNINGS,
                     "-I", tmp, "-I", str(fb / "sys"), "-I", str(fb / "include"),
                     "-I", str(REPO / "kernel/sys"), "-D_KERNEL", "-DKLD_MODULE",
                     "-DWITNESS", "-DINVARIANTS", "-D__printf__=__freebsd_kprintf__"]
            for name in ("sce_proc_info.c", "sce_timezone.c", "sce_clock.c", "sce_regmgr.c",
                         "sce_regmgr_store.c"):
                result = subprocess.run([*flags, str(SCE / name)], capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_build_and_selection(self):
        with tempfile.TemporaryDirectory(prefix="service-guest-") as tmp:
            llvm = build.llvm_bin()
            build.build_image(llvm + "/clang", llvm + "/ld.lld", "service_syscalls",
                              [str(REPO / "tests/orbis/images" / n) for n in
                               ("sce_crt.S", "service_syscalls.c")], tmp)
            build.build_image(llvm + "/clang", llvm + "/ld.lld", "regmgr",
                              [str(REPO / "tests/orbis/images" / n) for n in
                               ("sce_crt.S", "regmgr.c")], tmp)
        plan = run.make_plan({"self": {"refused": {}}})
        records = run.contracts.load_toml(str(REPO / "contracts/orbis/syscalls.toml"), "syscall")
        for nr in (615, 616, 636, 638, 639):
            record = next(r for r in records if r["nr"] == nr)
            self.assertIn(tuple(record["test"].split("#")), plan.anchors)
            self.assertEqual(run.select_groups([str(nr)], plan, records), {"setup", "service_syscalls"})


if __name__ == "__main__":
    unittest.main()
