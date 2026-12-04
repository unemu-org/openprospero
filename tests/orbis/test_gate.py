"""Run the real gate shell against temporary command stubs; no kernel, QEMU, git or bd."""
import contextlib
import io
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import run


class Gate(unittest.TestCase):
    def execute(self, *args, orbis_status=None, pin_override="0", image_in_use=False,
                gate_signal=None, orbis_print="", cold_world=False):
        with tempfile.TemporaryDirectory() as d:
            repo = Path(d)
            for name in ("tools/build", "tools/contracts", "tools/qemu", "tests/orbis"):
                (repo / name).mkdir(parents=True)
            (repo / "tools/check.sh").write_text(Path(run.REPO, "tools/check.sh").read_text())
            (repo / "tools/pins").write_text('''FREEBSD_COMMIT=x
FREEBSD_BRANCH=stable/15
FREEBSD_PATCHES=x
QEMU_TAG=v1.0
QEMU_KVM_TAG=v2.0
qemu_tag() { echo "${TEST_QEMU_TAG:-$QEMU_TAG}"; }
freebsd_prepare() { return 0; }
pin_check() { return 0; }
freebsd_tree_check() { return 0; }
pin_fail() { return 1; }
''')
            (repo / "tools/test_no_sony_keys.py").write_text("pass\n")
            build = repo / "tools/build/build.sh"
            build.write_text('''#!/bin/sh
echo "build $*" >> "$CALLS"
if [ "$1" = preflight ] && [ "$TEST_COLD" = 1 ] && [ "${OP_ALLOW_COLD:-0}" != 1 ]; then
    echo 'OP_COLD_WORLD: no matching completed world; budget about 75 minutes' >&2
    exit 1
fi
''')
            build.chmod(0o755)
            qemu = repo / "qemu"
            qemu.write_text('#!/bin/sh\necho "QEMU emulator version 1.0"\n')
            qemu.chmod(0o755)
            for script, name in (("tools/contracts/contracts.py", "contracts"),
                                 ("tools/qemu/smoke.py", "smoke"),
                                 ("tests/orbis/run.py", "orbis")):
                (repo / script).write_text(
                    'import os,sys\n'
                    f'with open(os.environ["CALLS"],"a") as f: f.write({name!r}+" "+" ".join(sys.argv[1:])+"\\n")\n'
                    + ('import signal\n'
                       f'os.kill(os.getppid(), {gate_signal!r})\n'
                       'signal.pause()\n'
                       if name == "contracts" and gate_signal is not None else '')
                    + (f'print({orbis_print!r})\n' if name == "orbis" else '')
                    + (f'status = {orbis_status!r}\n'
                       'if "--prepare-only" not in sys.argv: '
                       'sys.exit(status if status is not None else (5 if "--only" in sys.argv else 0))\n'
                       if name == "orbis" else ''))
            env = dict(os.environ, MAKEOBJDIRPREFIX=str(repo / "obj"), QEMU=str(qemu),
                       FREEBSD_SRC=str(repo / "src"), CALLS=str(repo / "calls"),
                       OP_PIN_OVERRIDE=pin_override, TEST_COLD=str(int(cold_world)), OP_ALLOW_COLD='0')
            lock = repo / "obj/image.lock"
            if image_in_use:
                lock.parent.mkdir()
                # Keep process-start identity deterministic even on hosts that restrict ps.
                ps = repo / "ps"
                ps.write_text('#!/bin/sh\necho host-fixture-start\n')
                ps.chmod(0o755)
                env["PATH"] = str(repo) + os.pathsep + env["PATH"]
                owner = f"{os.getpid()} host-fixture-start"
                lock.symlink_to(owner)
            result = subprocess.run(["sh", str(repo / "tools/check.sh"), *args], env=env,
                                    text=True, capture_output=True, timeout=15)
            calls = (repo / "calls").read_text().splitlines() if (repo / "calls").exists() else []
            timings = list((repo / "obj/check").glob("*/timings.tsv"))
            rows = timings[0].read_text().splitlines() if timings else []
            if image_in_use:
                self.assertEqual(os.readlink(lock), owner)
            else:
                self.assertFalse(os.path.lexists(lock))
            self.assertFalse((repo / "obj/image.lock.step").exists())
            return result, calls, rows

    def test_full_gate_prepares_one_image_then_smoke_and_existing_image(self):
        result, calls, rows = self.execute("all")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(calls), 6)
        self.assertEqual(calls[0], "build preflight")
        self.assertEqual(calls[1], "contracts check")
        self.assertEqual(calls[2], "build all")
        self.assertIn("orbis --prepare-only", calls[3])
        self.assertTrue(calls[4].startswith("smoke "))
        self.assertIn("orbis --no-build --no-image", calls[5])
        self.assertIn("check (all): PASS", result.stdout)
        self.assertEqual(len(rows), 9)  # header + eight gate steps

    def test_cold_preflight_refuses_before_contracts_build_or_payloads(self):
        result, calls, rows = self.execute('all', cold_world=True)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(calls, ['build preflight'])
        self.assertIn('OP_COLD_WORLD', result.stderr)
        self.assertIn('75 minutes', result.stderr)
        self.assertTrue(rows[-1].endswith('\tFAIL'))

    def test_explicit_cold_flag_reaches_preflight_and_gate(self):
        result, calls, _ = self.execute('all', '--allow-cold', cold_world=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(calls[:3], ['build preflight', 'contracts check', 'build all'])

    def test_full_run_with_skip_returns_5_and_names_the_skips(self):
        skip = "SKIP  T1 title: fixture (OP_PS4_FW is not set)"
        # run.py returns 5 for a full run with a SKIP; a 0 with a SKIP line is held to 5 too.
        for status in (5, 0):
            with self.subTest(status=status):
                result, _, rows = self.execute("all", orbis_print=skip, orbis_status=status)
                self.assertEqual(result.returncode, 5, result.stdout + result.stderr)
                self.assertIn("check (all): PASS, 1 orbis check(s) SKIPPED (not a full pass)",
                              result.stdout)
                self.assertIn(skip, result.stdout.splitlines())
                self.assertTrue(rows[-1].endswith("\tPASS"))

    def test_full_run_without_skip_returns_0(self):
        result, _, _ = self.execute("all")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("SKIPPED", result.stdout)

    def test_full_run_with_skip_unpinned_returns_4(self):
        skip = "SKIP  T1 title: fixture (OP_PS4_FW is not set)"
        result, _, _ = self.execute("all", orbis_print=skip, orbis_status=5, pin_override="1")
        self.assertEqual(result.returncode, 4, result.stdout + result.stderr)

    def test_partial_mode_passes_selection_to_both_runs_and_skips_smoke(self):
        result, calls, _ = self.execute("orbis", "--only", "594", "--only", "ipmi")
        self.assertEqual(result.returncode, 5, result.stdout + result.stderr)
        self.assertEqual(len(calls), 5)
        self.assertTrue(all("--only 594 --only ipmi" in c for c in calls[3:]))
        self.assertIn("PARTIAL PASS", result.stdout)
        self.assertIn("full gate required before every merge", result.stdout)

    def test_kernel_success_is_partial_and_skips_image_smoke_and_orbis(self):
        result, calls, rows = self.execute("kernel")
        self.assertEqual(result.returncode, 5, result.stdout + result.stderr)
        self.assertEqual(calls, ["contracts check", "build kernel"])
        self.assertEqual(len(rows), 5)  # header + pins, keys, contracts, kernel build
        self.assertIn("check (kernel): PARTIAL PASS", result.stdout)
        self.assertIn("full gate required before every merge", result.stdout)

    def test_image_in_use_preserves_status_and_owner_before_any_steps(self):
        for args in (("all",), ("kernel",), ("orbis", "--only", "ipmi")):
            with self.subTest(args=args):
                result, calls, rows = self.execute(*args, image_in_use=True, pin_override="1")
                self.assertEqual(result.returncode, 3, result.stdout + result.stderr)
                self.assertIn("is in use by check pid", result.stderr)
                self.assertEqual(calls, [])
                self.assertEqual(rows, [])

    def test_signals_preserve_status_and_release_lock_during_partial_step(self):
        for sig in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
            with self.subTest(signal=sig):
                result, calls, _ = self.execute("kernel", gate_signal=int(sig), pin_override="1")
                self.assertEqual(result.returncode, 128 + sig, result.stdout + result.stderr)
                self.assertIn(f"{sig.name.removeprefix('SIG')}, stopped", result.stderr)
                self.assertEqual(calls, ["contracts check"])

    def test_partial_failure_keeps_failure_status(self):
        result, _, rows = self.execute("orbis", "--only", "ipmi", orbis_status=1)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("PARTIAL FAIL", result.stdout)
        self.assertTrue(rows[-1].endswith("\tFAIL"))

    def test_partial_status_is_not_accepted_for_full_gate(self):
        result, _, _ = self.execute("all", orbis_status=5)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("check (all): FAIL", result.stdout)

    def test_partial_unpinned_preserves_override_and_failure_statuses(self):
        for status, expected in ((5, 4), (1, 1)):
            with self.subTest(status=status):
                result, _, _ = self.execute("orbis", "--only", "ipmi",
                                            orbis_status=status, pin_override="1")
                self.assertEqual(result.returncode, expected, result.stdout + result.stderr)

    def test_kernel_unpinned_preserves_override_status(self):
        result, _, _ = self.execute("kernel", pin_override="1")
        self.assertEqual(result.returncode, 4, result.stdout + result.stderr)
        self.assertIn("check (kernel): PARTIAL UNPINNED", result.stdout)

    def test_empty_selector_fails_before_any_steps(self):
        result, calls, rows = self.execute("orbis", "--only", "")
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertEqual(calls, [])
        self.assertEqual(rows, [])

    def test_invalid_arguments_are_rejected_before_build(self):
        for args in (("all", "--only", "ipmi"), ("orbis",), ("orbis", "--only")):
            with self.subTest(args=args):
                result, calls, _ = self.execute(*args)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(calls, [])


class RunnerExitStatus(unittest.TestCase):
    def test_full_and_partial_exit_statuses(self):
        # Status belongs to finish_run; image-binding tests cover run.main's preparation.
        for partial, passed, skipped, expected in (
                (False, True, False, 0), (False, False, False, 1),
                (True, True, False, 5), (True, False, False, 1),
                (False, True, True, 5), (False, False, True, 1)):
            with self.subTest(partial=partial, passed=passed, skipped=skipped), \
                    tempfile.TemporaryDirectory() as d:
                manifest = {"payloads": {"hello601": {"commit": "host-fixture"}}}
                hello = Path(run.REPO, "tests/experiments/hello601.expected").read_text()
                hello = hello.replace("{commit}", "host-fixture").splitlines()
                r = run.Run(None, selected={"ipmi"} if partial else None)
                r.check('host fixture', passed, '')
                if skipped:
                    r.skip('host fixture skipped', 'input absent')
                with patch.object(run, "contract_coverage", return_value={}), \
                        patch.object(run.klog, "text_of", return_value=hello), \
                        patch("dynlib_oracle.expected", return_value=[]), \
                        contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(run.finish_run(r, manifest, [], None, d, d), expected)


if __name__ == "__main__":
    unittest.main()
