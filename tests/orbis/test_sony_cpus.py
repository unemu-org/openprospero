"""Sony VM CPU policy: real harness guards and launcher with command doubles."""
import contextlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import run
import syscore_explore

REPO = Path(__file__).resolve().parents[2]


class CpuPolicy(unittest.TestCase):
    def launcher_args(self, extra=(), **overrides):
        with tempfile.TemporaryDirectory(prefix="oracle-cpu-launch-") as tmp:
            qemu = Path(tmp, "qemu")
            qemu.write_text(f"#!{sys.executable}\nimport json,sys\nprint(json.dumps(sys.argv[1:]))\n")
            qemu.chmod(0o755)
            env = {k: v for k, v in os.environ.items()
                   if k not in ("CPU", "ACCEL", "RESULTS", "RESULTS_CONTROL")}
            env.update(QEMU=str(qemu), IMAGE=str(Path(tmp, "unused.qcow2")), **overrides)
            result = subprocess.run(["sh", str(REPO / "tools/qemu/run.sh"), *extra], env=env,
                                    capture_output=True, text=True, check=True, timeout=5)
            return json.loads(result.stdout)

    def test_amd64_cpu_and_machine_pins_for_both_accelerators(self):
        expected = ("EPYC-Rome-v1,-fxsr-opt,-misalignsse,-osvw,-topoext,-perfctr-core,"
                    "-clzero,-ibpb,-amd-stibp,-nrip-save,-xsavec,-xsaves,"
                    "-rdseed,-monitor,-x2apic,-vme,-svm,kvm=off,tcg-cpuid=off,guest-phys-bits=0,level=0xe")
        for accel in ("tcg", "kvm"):
            for cpu in (None, "", "max,+sse4a", syscore_explore.RETAIL_CPU):
                with self.subTest(accel=accel, cpu=cpu):
                    overrides = dict(ACCEL=accel)
                    if cpu is not None:
                        overrides["CPU"] = cpu
                    args = self.launcher_args(**overrides)
                    self.assertEqual(args.count("-cpu"), 1)
                    self.assertEqual(args[args.index("-cpu") + 1], cpu or expected)
                    self.assertEqual(args[args.index("-accel") + 1], accel)
                    self.assertEqual(args.count("-machine"), 1)
                    self.assertEqual(args[args.index("-machine") + 1], "pc-q35-11.1")

    def test_vhost_machine_properties_preserve_the_pinned_type(self):
        args = self.launcher_args(("-machine", "memory-backend=opgpu_ram"), ACCEL="tcg")
        self.assertEqual([args[i + 1] for i, arg in enumerate(args) if arg == "-machine"],
                         ["pc-q35-11.1", "memory-backend=opgpu_ram"])

    def test_arm64_keeps_hvf_and_host_cpu(self):
        with tempfile.TemporaryDirectory(prefix="arm64-cpu-launch-") as tmp:
            vars_template = Path(tmp, "vars.fd")
            vars_template.write_bytes(b"authored EFI vars fixture")
            args = self.launcher_args(("--arch", "arm64"), EFI_VARS=str(vars_template))
        self.assertEqual(args[args.index("-cpu") + 1], "host")
        self.assertEqual(args[args.index("-accel") + 1], "hvf")
        self.assertEqual(args[args.index("-M") + 1], "virt,highmem=on")

    def test_launcher_defaults_to_eight_and_keeps_explicit_native_overrides(self):
        with tempfile.TemporaryDirectory(prefix="sony-cpu-launch-") as tmp:
            qemu = Path(tmp, "qemu")
            qemu.write_text(f"#!{sys.executable}\nimport json,sys\nprint(json.dumps(sys.argv[1:]))\n")
            qemu.chmod(0o755)
            for value, expected in ((None, "8"), ("4", "4")):
                env = dict(os.environ, QEMU=str(qemu), IMAGE="/unused.img")
                env.pop("SMP", None)
                if value is not None:
                    env["SMP"] = value
                result = subprocess.run(["sh", str(REPO / "tools/qemu/run.sh")], env=env,
                                        capture_output=True, text=True, check=True)
                args = json.loads(result.stdout)
                self.assertEqual(args[args.index("-smp") + 1], expected)

    def test_gate_rejects_fewer_cpus_or_bad_reads_before_other_steps(self):
        for output in ("hw.ncpu: 4\n", "hw.ncpu: 7\n", "", "hw.ncpu: bad\n",
                       "hw.ncpu: 8\nhw.ncpu: 4\n"):
            with self.subTest(output=output):
                runner = run.Run(None, selected={"setup"})
                runner.sh = Mock(return_value=output)
                with contextlib.redirect_stdout(io.StringIO()), \
                     self.assertRaisesRegex(RuntimeError, "at least 8 CPUs.*hw.ncpu=.*SMP=8"):
                    run.guest_checks(runner, {})
                runner.sh.assert_called_once_with("sysctl hw.ncpu")
                self.assertFalse(runner.results[-1][1])

    def test_gate_accepts_eight_or_more(self):
        for ncpu in (8, 16):
            runner = run.Run(None)
            runner.sh = Mock(return_value=f"hw.ncpu: {ncpu}\n")
            with contextlib.redirect_stdout(io.StringIO()):
                run.require_sony_cpus(runner)
            self.assertTrue(runner.results[-1][1])

    def test_planning_records_cpu_check_first_without_guest_io(self):
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertEqual(plan.commands[0][0], "sysctl hw.ncpu")

    def test_s24_guard_fails_before_configuration_or_workarounds(self):
        source = (REPO / "tests/orbis/syscore_guest.sh").read_text()
        with tempfile.TemporaryDirectory(prefix="s24-cpu-guard-") as tmp:
            sysctl = Path(tmp, "sysctl")
            sysctl.write_text('#!/bin/sh\nprintf "%s\\n" "$CPU_TEST_VALUE"\nexit "$CPU_TEST_STATUS"\n')
            sysctl.chmod(0o755)
            for value, status in (("4", "0"), ("7", "0"), ("", "1"), ("bad", "0")):
                env = dict(os.environ, PATH=tmp + os.pathsep + os.environ["PATH"],
                           CPU_TEST_VALUE=value, CPU_TEST_STATUS=status)
                result = subprocess.run(["sh"], input=source, env=env,
                                        capture_output=True, text=True, timeout=5)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Sony guests require at least 8 CPUs", result.stdout)
                self.assertIn("=== end ===", result.stdout)
                self.assertNotIn("s24.conf", result.stderr)
            # Stop immediately after the production guard on success: the
            # remaining script is for a real guest, not this host process.
            guard = source.split("LAUNCH=direct", 1)[0]
            env = dict(env, CPU_TEST_VALUE="8", CPU_TEST_STATUS="0")
            result = subprocess.run(["sh"], input=guard + "echo GUARD-PASSED\n", env=env,
                                    capture_output=True, text=True, check=True)
            self.assertIn("hw.ncpu=8", result.stdout)
            self.assertIn("GUARD-PASSED", result.stdout)

    def test_s24_driver_reports_a_nonzero_guest_exit_as_failure(self):
        with tempfile.TemporaryDirectory(prefix="s24-cpu-result-") as tmp:
            image = Path(tmp, "image/openprospero.qcow2")
            image.parent.mkdir(); image.touch()
            args = SimpleNamespace(out=tmp, label="small", prog="/system/sys/SceSysCore.elf",
                                   launch="direct", pre=[], firmware=tmp, module=None,
                                   wait=0, workaround=[])
            console = Mock()
            console.elapsed.return_value = 0.1
            console.expect.side_effect = [None, None,
                re.search(rb"S24-GUEST-EXIT=(\d+)", b"S24-GUEST-EXIT=1"), None]
            channel = Mock()
            channel.buf = b"=== setup ===\nERROR: Sony guests require at least 8 CPUs\n=== end ===\n"
            with patch.object(syscore_explore, "Console", return_value=console), \
                 patch.object(syscore_explore, "Channel", return_value=channel), \
                 patch.object(syscore_explore, "wait_free"), \
                 patch.object(syscore_explore, "Lock"), \
                 patch.object(syscore_explore.subprocess, "run"), \
                 contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(syscore_explore.run(args), 1)
            self.assertIn("guest script failed with exit 1", Path(tmp, "runs/small/status.txt").read_text())
            self.assertIn("at least 8 CPUs", Path(tmp, "runs/small/setup.txt").read_text())


if __name__ == "__main__":
    unittest.main()
