"""Host checks of ABI boundaries and guest evidence parsing; never boot a VM."""
from pathlib import Path
import os
import shutil
import shlex
import subprocess
import tempfile
import unittest
import tomllib
from unittest.mock import Mock

import build
import run

REPO = Path(__file__).resolve().parents[2]
IMAGES = ("freebsd_files", "freebsd_sockets", "freebsd_state", "freebsd_ipc")


class GuestEvidence(unittest.TestCase):
    def output(self, image):
        path = REPO / "tests/orbis/images" / (image + ".c")
        names = run.contracts.check_names(str(path), path.read_text())
        return "".join("ok   " + name + "\n" for name in sorted(names)) + \
            "freebsd-pre=0\nfreebsd-post=0\nfreebsd-rc=0\n" + \
            ("state-driver: reaped stopped target and observer\n" if image == "freebsd_state" else "")

    def test_complete_invocation_passes(self):
        for image in IMAGES:
            self.assertTrue(run.freebsd_class_ok(self.output(image), image), image)

    def test_music_core_vm_calls_reach_native_handlers(self):
        # READ 11.00 NPXS21007: a failed 203 skips mspace creation, then
        # cleanup uses 75/MADV_FREE and malloc receives the NULL mspace.
        records = {r['nr']: r for r in tomllib.loads(
            (REPO / 'contracts/orbis/syscalls.toml').read_text())['syscall']}
        table = (REPO / 'kernel/sys/compat/orbis/orbis_sysent.c').read_text()
        for nr, name in ((75, 'madvise'), (203, 'mlock'), (204, 'munlock'),
                         (324, 'mlockall'), (325, 'munlockall')):
            with self.subTest(nr=nr):
                self.assertEqual(records[nr]['class'], 'freebsd')
                self.assertIn(records[nr]['status'], ('partial', 'implemented'))
                entry = next(line for line in table.splitlines()
                             if line.endswith(f'/* {nr} = {name} */'))
                self.assertIn(f'(sy_call_t *)sys_{name}', entry)
                self.assertIn('.sy_narg = 0' if nr == 325 else f'AS({name}_args)', entry)

    def test_priority_queries_use_generated_orbis_overrides(self):
        records = {r['nr']: r for r in tomllib.loads(
            (REPO / 'contracts/orbis/syscalls.toml').read_text())['syscall']}
        table = (REPO / 'kernel/sys/compat/orbis/orbis_sysent.c').read_text()
        for nr, suffix in ((332, 'max'), (333, 'min')):
            with self.subTest(nr=nr):
                record = records[nr]
                self.assertEqual(record['class'], 'adapter')
                self.assertEqual(record['status'], 'implemented')
                self.assertTrue(record['overrides_freebsd'])
                self.assertIn('MEASURED', record['override_reason'])
                self.assertIn('t6_sched_priority.expected', record['override_reason'])
                name = f'orbis_sched_get_priority_{suffix}'
                entry = next(line for line in table.splitlines()
                             if line.endswith(f'/* {nr} = {name} */'))
                self.assertIn(f'(sy_call_t *)sys_{name}', entry)
                self.assertIn(f'AS({name}_args)', entry)

    def test_state_gate_requires_range_lock_and_cleanup_evidence(self):
        out = self.output('freebsd_state')
        for label in ('203 mlock wires the 32 KiB Music Core range in jail',
                      '204 munlock releases the 32 KiB wired range',
                      '75 madvise frees flexible memory and rejects invalid advice',
                      'munmap releases the relocked 32 KiB allocation',
                      '324 mlockall rejects zero flags without wiring the process',
                      '325 munlockall succeeds with no wired ranges'):
            with self.subTest(label=label):
                self.assertIn('ok   ' + label + '\n', out)
                self.assertFalse(run.freebsd_class_ok(
                    out.replace('ok   ' + label + '\n', ''), 'freebsd_state'))
                for err in ('ENOSYS', 'EPERM'):
                    self.assertFalse(run.freebsd_class_ok(
                        out.replace('ok   ' + label, 'FAIL ' + label + ' ' + err), 'freebsd_state'))

    def test_sony_jail_allows_native_memory_wiring(self):
        conf = (REPO / 'tools/build/jail.conf').read_text()
        self.assertRegex(conf, r'(?m)^\s*allow\.mlock\s*=\s*"true";')
        self.assertIn('allow.mlock', run.JAIL_PARAMS)
        self.assertNotIn('allow.nomlock', run.JAIL_PARAMS)

    def test_missing_anchor_exit_or_cleanup_cannot_pass(self):
        for image in IMAGES:
            out = self.output(image)
            for broken in (out.split("\n", 1)[1],
                           out.replace("freebsd-rc=0", "freebsd-rc=124"),
                           out.replace("freebsd-rc=0", ""), out + "FAIL late failure\n",
                           out.replace("freebsd-pre=0", "freebsd-pre=1"),
                           out.replace("freebsd-post=0", "freebsd-post=1")):
                # The first variant drops the first successful guest assertion.
                self.assertFalse(run.freebsd_class_ok(broken, image), image)
        self.assertFalse(run.freebsd_class_ok("freebsd-rc=0\n", "unknown"))
        self.assertFalse(run.freebsd_class_ok(self.output("freebsd_state").replace(
            "state-driver: reaped stopped target and observer\n", ""), "freebsd_state"))

    def test_group_and_images_select_the_complete_planned_traversal(self):
        manifest = {"self": {"refused": {}}}
        full = run.make_plan(manifest)
        records = tomllib.loads((REPO / "contracts/orbis/syscalls.toml").read_text())["syscall"]
        for selector in ("freebsd", *IMAGES, *(x + ".c" for x in IMAGES),
                         "tests/orbis/images/freebsd_files.c", "freebsd_cleanup.c",
                         "freebsd_cleanup_guest.c", "75", "203", "204", "346", "429"):
            with self.subTest(selector=selector):
                groups = run.select_groups([selector], full, records)
                self.assertIn("freebsd", groups)
                if not selector.isdecimal():
                    self.assertEqual(groups, {"setup", "freebsd"})
        selected = run.make_plan(manifest, {"freebsd"})
        selected.bind(full)
        self.assertEqual(len(selected.commands), 5)  # four images and DTrace shutdown
        self.assertEqual([x[3] for x in selected.commands], ["freebsd"] * 4 + ["setup"])
        for cmd, n in zip(selected.commands, selected.ids):
            self.assertEqual(cmd, full.packed_commands[n])
        # Replay the actual guest_checks traversal through Run.sh, including its
        # command-plan check and result framing. No guest process is started.
        console, channel = Mock(), Mock(buf=b"", receipts=[])
        runner = run.Run(console, channel, plan=selected, selected={"freebsd"})
        def send(command, **kwargs):
            n = int(command.split()[1])
            self.assertEqual(command, f"f3 {n}\r")
            channel.buf += (f"\nF3-{runner.nonce}-STEP-{n}-BEGIN\n"
                            f"\nF3-{runner.nonce}-STEP-{n}-END\n").encode()
        console.send.side_effect = send
        import contextlib
        import io
        with contextlib.redirect_stdout(io.StringIO()):
            run.guest_checks(runner, manifest)
        self.assertEqual(runner.n, len(selected.commands))
        self.assertEqual(runner.passed, set())  # empty evidence cannot pass

    def test_sigsuspend_selects_state_image_outside_exact_marker_matrix(self):
        records = tomllib.loads((REPO / "contracts/orbis/syscalls.toml").read_text())["syscall"]
        record = next(r for r in records if r['nr'] == 341)
        anchor = "341 sigsuspend returns EINTR after a handled signal and restores the mask"
        self.assertEqual(record['test'], "tests/orbis/images/freebsd_state.c#" + anchor)
        full = run.make_plan({"self": {"refused": {}}})
        self.assertEqual(run.select_groups(["341"], full, records), {"setup", "freebsd"})
        out = self.output('freebsd_state')
        self.assertIn('ok   ' + anchor + '\n', out)
        self.assertFalse(run.freebsd_class_ok(out.replace('ok   ' + anchor + '\n', ''),
                                            'freebsd_state'))

    def test_zero_statuses_cannot_hide_any_missing_state_check(self):
        out = self.output('freebsd_state')
        checks = [line for line in out.splitlines(keepends=True) if line.startswith('ok   ')]
        # Order is immaterial: the gate requires every source-derived name.
        trailer = ''.join(line for line in out.splitlines(keepends=True)
                          if not line.startswith('ok   '))
        self.assertTrue(run.freebsd_class_ok(''.join(reversed(checks)) + trailer, 'freebsd_state'))
        for line in checks:
            with self.subTest(check=line.strip()):
                # The full1 image lacked 341 after its source moved during the
                # run. Zero statuses/cleanup cannot stand in for a rebuilt image.
                old_image = out.replace(line, '')
                self.assertEqual(run.rc_of(old_image), run.rc_of(out))
                self.assertNotIn('FAIL', old_image)
                self.assertFalse(run.freebsd_class_ok(old_image, 'freebsd_state'))
                # Keeping the line count with a duplicate cannot hide it either.
                duplicate = next(other for other in checks if other != line)
                self.assertFalse(run.freebsd_class_ok(old_image + duplicate, 'freebsd_state'))

    def test_shell_keeps_native_helpers_outside_and_cleans_after_child_failure(self):
        # Execute each real command with a host jail stand-in. It verifies Sony
        # placement and the shared cwd, then simulates a failed image and cleanup.
        import sys
        plan = run.make_plan({"self": {"refused": {}}}, {"freebsd"})
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            launcher = root / "jexec"
            launcher.write_text(f"#!{sys.executable}\n" + r'''
import os, sys
from pathlib import Path
assert sys.argv[1] == "-d" and Path(sys.argv[2]).resolve() == Path.cwd() and sys.argv[3] == "sony"
args = sys.argv[4:]
if args[0] == "timeout":
    assert args[1:5] == ["-f", "-k", "2", "30"]
    args = args[5:]
os.environ["TEST_JAILED"] = "1"
os.execv(args[0], args)
''')
            launcher.chmod(0o700)
            for image in (*IMAGES, "freebsd_cleanup", "freebsd_cleanup_guest", "freebsd_state_driver"):
                path = root / image
                path.write_text(f"#!{sys.executable}\n" + r'''
import os, sys
from pathlib import Path
name = Path(sys.argv[0]).name
assert (os.environ.get("TEST_JAILED") == "1") == (name != "freebsd_cleanup")
if name == "freebsd_state_driver":
    assert sys.argv[2:] == [str(os.getuid()), str(os.getgid())]
    os.execv(sys.argv[1], sys.argv[1:])
if name.startswith("freebsd_cleanup"):
    raise SystemExit(int(os.environ.get("TEST_CLEANUP_RC", "0")))
assert Path.cwd().name.startswith("orbis-freebsd.")
Path("fixture").touch()
Path(os.environ["TEST_WORK_LOG"]).write_text(str(Path.cwd()))
if name == "freebsd_state":
    assert sys.argv[1:] == [str(os.getuid()), str(os.getgid())]
raise SystemExit(23)
''')
                path.chmod(0o700)
            env = dict(os.environ, TEST_WORK_LOG=str(root / "work-log"))
            env.pop("TEST_JAILED", None)
            for cleanup_rc in (0, 17):
                env["TEST_CLEANUP_RC"] = str(cleanup_rc)
                for cmd, _, _, group in plan.commands:
                    if group != "freebsd":
                        continue
                    cmd = cmd.replace(run.J, shlex.quote(str(launcher)) + ' -d "$PWD" sony')
                    cmd = cmd.replace("/root/orbis/", str(root) + "/")
                    subprocess.run(["sh", "-n"], input=cmd, text=True, check=True)
                    result = subprocess.run(["sh", "-c", cmd], env=env, text=True,
                                            capture_output=True, check=True, timeout=10)
                    self.assertEqual(run.rc_of(result.stdout), {
                        "freebsd-pre": int(cleanup_rc != 0),
                        "freebsd-post": int(cleanup_rc != 0), "freebsd-rc": 23}, result.stderr)
                    self.assertFalse(Path((root / "work-log").read_text()).exists())

    def test_live_jail_probes_require_exact_denials(self):
        records = tomllib.loads((REPO / "contracts/orbis/syscalls.toml").read_text())["syscall"]
        expected = run.jail_expected(records)
        for key, err in {"cpuset-irq": run.EPERM, "cpuset-base": 0,
                         "sched-init": run.EPERM, "nice-lower": run.EACCES,
                         "nice-other": run.ESRCH, "route-delete": run.ESRCH,
                         "raw-socket": 0, "bind-80": run.EACCES}.items():
            self.assertEqual(expected[key], (err, run.ESRCH if key == "route-delete" else 0))
        # These probes must switch back to ENOSYS if a dependency becomes missing.
        for nr in (96, 97, 104, 329, 488):
            changed = [dict(r, status="missing") if r["nr"] == nr else r for r in records]
            for key, (nrs, _, native) in run.JAIL_PROBES.items():
                if nr in nrs:
                    self.assertEqual(run.jail_expected(changed)[key], (run.ENOSYS, native))


class MissingForwarders(unittest.TestCase):
    def test_unsafe_forwarders_remain_missing(self):
        records = tomllib.loads((REPO / "contracts/orbis/syscalls.toml").read_text())["syscall"]
        records = {r["nr"]: r for r in records}
        for nr in (36, 37, 80, 456, 461):
            self.assertEqual(records[nr]["status"], "missing", nr)


class LayoutAndImages(unittest.TestCase):
    def test_native_abi_boundaries_compile(self):
        src = Path(os.environ.get("FREEBSD_SRC", Path.home() / "src/orbkit-dev/freebsd-src")) / "sys"
        cc = os.environ.get("CC") or shutil.which("clang")
        if not cc or not src.is_dir():
            self.skipTest("requires clang and the pinned FreeBSD source")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "machine").symlink_to(src / "amd64/include", target_is_directory=True)
            (root / "x86").symlink_to(src / "x86/include", target_is_directory=True)
            test = root / "layout.c"
            test.write_text("#include <compat/orbis/orbis_freebsd_class_layout.h>\n")
            cmd = [cc, "-target", "x86_64-unknown-freebsd15", "-ffreestanding", "-fsyntax-only",
                   "-std=gnu11", "-nostdinc", "-I", tmp, "-I", str(src),
                   "-I", str(src.parent / "include"), "-I", str(REPO / "kernel/sys"), str(test)]
            result = subprocess.run(cmd, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_images_link_without_libc(self):
        try:
            llvm = Path(build.llvm_bin())
        except SystemExit as e:
            self.skipTest(str(e))
        with tempfile.TemporaryDirectory() as tmp:
            for image in (*IMAGES, "freebsd_cleanup_guest", "jail_priv"):
                path = build.build_image(str(llvm / "clang"), str(llvm / "ld.lld"), image,
                                         [build.IMAGES + "/sce_crt.S", build.IMAGES + "/" + image + ".c"], tmp)
                # The same builder used by the VM sets e_type and checks the image envelope.
                self.assertEqual(Path(path).read_bytes()[16:18], b"\x10\xfe")
            for image in ("freebsd_cleanup", "freebsd_signal", "jail_priv_native", "freebsd_state_driver"):
                build.build_native(str(llvm / "clang"), str(llvm / "ld.lld"), image,
                                   [build.IMAGES + "/native_crt.S", build.IMAGES + "/" + image + ".c"], tmp)


if __name__ == "__main__":
    unittest.main()
