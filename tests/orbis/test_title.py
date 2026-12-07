"""Host checks for the T1 title check (op-gf6.31): staging, SKIP, the step and the log oracle."""
import contextlib
import io
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib
from unittest.mock import patch
import unittest

import run
import title_guest

EXPECTED = Path(run.REPO, title_guest.EXPECTED).read_text()
# The shape of /data/opexp.log in VM run 16 (docs/research/s98-17-eboot-blockers.md section 21).
RUN16 = [
    "<118>run.begin hello601",
    "<118>ps4-abi: sceKernelDebugOutText is 0x0000000800022d80, linked symbol",
    "<118>stamp    commit e53bd78+op430fce5   package IV0000-TMPS10054_00-OPEXPHOST0000000.pkg"
    "   title TMPS10054",
    "<118>ps4-abi: sceKernelGetSystemSwVersion is 0x000000080001a850, handle 8193, asked by name",
    "<118>stamp    firmware 11.008.001 (0x11008001), rc 0",
    "<118>sce.hello mdbg_service op 7 reached the log",
    "<118>sce.hello nid sceKernelDebugOutText 9JYNqN6jAKI",
    "<118>run.end hello601",
    "<118>ps4-abi: host: done; close the title with the PS button",
]


class GuestMemory(unittest.TestCase):
    def test_gate_float_policy_overrides_inherited_fast(self):
        self.assertEqual(run.vm_environment({}, False, "result")["OPGPU_FLOAT"], "exact")
        self.assertEqual(run.vm_environment({"OPGPU_FLOAT": "fast"}, False, "result")["OPGPU_FLOAT"], "exact")

    def test_title_gate_defaults_to_8g_and_keeps_explicit_memory(self):
        self.assertEqual(run.vm_environment({},True,"result")["MEM"],"8G")
        self.assertEqual(run.vm_environment({},False,"result")["MEM"],"4G")
        self.assertEqual(run.vm_environment({"MEM":"12G"},True,"result")["MEM"],"12G")


class GuestCpu(unittest.TestCase):
    def test_every_orbis_vm_gets_the_reference_cpu_and_keeps_explicit_overrides(self):
        o6 = Path(run.REPO, "tools/qemu/amd64-cpu.txt").read_text().strip()
        for title in (True, False):
            env = run.vm_environment({}, title, "result")
            self.assertEqual(env["CPU"], o6 + ",family=22,model=19,stepping=1")
            self.assertEqual(env["SMP"], "8,sockets=1,cores=8,threads=1")
        explicit = run.vm_environment({"CPU": "max", "SMP": "16"}, False, "result")
        self.assertEqual((explicit["CPU"], explicit["SMP"]), ("max", "16"))


class LogOracle(unittest.TestCase):
    def test_run16_log_passes_and_yields_the_commit(self):
        self.assertEqual(title_guest.log_problems(RUN16, EXPECTED), ([], "e53bd78+op430fce5"))
        dirty = [x.replace("e53bd78+op430fce5", "e53bd78-dirty+op430fce5-dirty") for x in RUN16]
        self.assertEqual(title_guest.log_problems(dirty, EXPECTED)[0], [])
        # The current host writes the done line just before the file's final run.end.
        current = RUN16[:-2] + [RUN16[-1], RUN16[-2]]
        self.assertEqual(title_guest.log_problems(current, EXPECTED)[0], [])

    def test_every_deviation_fails(self):
        cases = {
            "missing done": RUN16[:-1],
            "line missing": RUN16[:5] + RUN16[6:],
            "extra line": RUN16[:-2] + ["<118>sce.hello again"] + RUN16[-2:],
            "order": [RUN16[0], RUN16[4], RUN16[2]] + RUN16[5:],
            "bad commit": [x.replace("e53bd78+op430fce5", "{commit}") for x in RUN16],
            "run.end twice": RUN16 + ["<118>run.end hello601"],
            "done twice": RUN16[:-2] + [RUN16[-1], RUN16[-2], RUN16[-1]],
            "done early": RUN16[:1] + RUN16[-1:] + RUN16[1:-1],
            "line after done": RUN16 + ["<118>sce.hello nid sceKernelDebugOutText 9JYNqN6jAKI"],
            "foreign note": RUN16[:-1] + ["<118>ps4-abi: foo is 0x1, unresolved"] + RUN16[-1:],
            "empty": [],
        }
        for name, log in cases.items():
            with self.subTest(name):
                self.assertNotEqual(title_guest.log_problems(log, EXPECTED)[0], [])

    def test_diagnostics_need_their_exact_form(self):
        self.assertTrue(title_guest.DIAGNOSTIC.match(RUN16[1]))
        self.assertTrue(title_guest.DIAGNOSTIC.match(RUN16[3]))
        self.assertFalse(title_guest.DIAGNOSTIC.match(RUN16[3] + " "))
        self.assertFalse(title_guest.DIAGNOSTIC.match("<118>ps4-abi: host: done"))


class RetailTitleContracts(unittest.TestCase):
    def record(self, experiment):
        return Path(run.REPO, 'tests/experiments', experiment + '.expected').read_text().splitlines() + [title_guest.DONE]

    def test_auth607_all_rows_and_namespace_content(self):
        name = 't3_auth607_order'
        good = self.record(name)
        self.assertEqual(title_guest.retail_title_problems(good, name), [])
        # VM content may expose these regular files. The same decision order
        # must then return EPERM, rather than hardcoding their retail ENOENT.
        for path in ('/app0/sce_sys/param.sfo', '/system/common/lib/libkernel.sprx'):
            visible = [line.replace(f'{path} open-readonly rc -1 errno 2',
                                    f'{path} open-readonly rc 33 errno 0')
                       .replace(f'607 {path} rc -1 errno 2 raw 0x2',
                                f'607 {path} rc -1 errno 1 raw 0x1') for line in good]
            idx = next(i for i, line in enumerate(visible) if f'{path} open-readonly' in line)
            visible.insert(idx + 1, f'<118>sce.auth607 lookup {path} close rc 0 errno 0')
            self.assertEqual(title_guest.retail_title_problems(visible, name), [])
            wrong = [line.replace(f'607 {path} rc -1 errno 1 raw 0x1',
                                  f'607 {path} rc -1 errno 2 raw 0x2') for line in visible]
            self.assertTrue(title_guest.retail_title_problems(wrong, name))
        for i, line in enumerate(good):
            if line.startswith(('<118>sce.auth607 lookup ', '<118>sce.auth607 607 ')):
                with self.subTest(row=line):
                    self.assertTrue(title_guest.retail_title_problems(good[:i] + good[i+1:], name))
                    if ' 607 ' in line:
                        self.assertTrue(title_guest.retail_title_problems(
                            good[:i] + [line.replace('guards-ok 1', 'guards-ok 0')] + good[i+1:], name))

    def test_dce_rc_only_and_guards(self):
        name = 't3_dce_port_owner'
        good = self.record(name)
        self.assertEqual(title_guest.retail_title_problems(good, name), [])
        # Handle semantics remain undecidable; any printed handle is accepted.
        self.assertEqual(title_guest.retail_title_problems(
            [line.replace('output-handle 0xa5a5', 'output-handle 0x1') for line in good], name), [])
        for before, after in (('port-open rc 0', 'port-open rc -1'),
                              ('raw 0x0 carry 0', 'raw 0x10 carry 1'),
                              ('close first rc 0', 'close first rc -1'),
                              ('guards before a5a5a5a5a5a5a5a5', 'guards before 0000000000000000')):
            with self.subTest(change=before):
                self.assertTrue(title_guest.retail_title_problems(
                    [line.replace(before, after) for line in good], name))
        for marker in (title_guest.DONE, title_guest.end_line(name)):
            self.assertTrue(title_guest.retail_title_problems([line for line in good if line != marker], name))

    def test_both_title_experiments_are_executed_and_asserted_by_gate(self):
        for name in ('t3_auth607_order', 't3_dce_port_owner'):
            self.assertIn(name, title_guest.EXPERIMENTS)
            log = self.record(name)
            r = run.Run(None)
            r.sh = lambda cmd, timeout=600: Step().guest(log)
            with contextlib.redirect_stdout(io.StringIO()):
                title_guest.check_experiment(r, {'staged': True}, run.rc_of, run.J, name)
            self.assertEqual([ok for _, ok, _ in r.results], [True, True])


class Staging(unittest.TestCase):
    def fixture(self, d):
        fw = Path(d, "fw")
        for f in ("system/common/lib/libkernel.sprx", "system/common/lib/libc.sprx",
                  "system/priv/lib/libSceSdma.sprx"):
            Path(fw, f).parent.mkdir(parents=True, exist_ok=True)
            Path(fw, f).write_text(f)
        app = Path(d, "pkg-stage")
        (app / "sce_module").mkdir(parents=True)
        (app / "eboot.bin").write_text("eboot")
        (app / "sce_module/libc.prx").write_text("libc")
        out = Path(d, "out")
        (out / "extra/system/common/lib").mkdir(parents=True)  # build.py's doubles stay
        return fw, app, out

    def test_absent_inputs_are_a_skip_and_clear_a_previous_stage(self):
        with tempfile.TemporaryDirectory() as d:
            fw, app, out = self.fixture(d)
            env = {"OP_PS4_FW": str(fw), "OP_TITLE_APP": str(app)}
            self.assertTrue(title_guest.stage(out, env, d)["staged"])
            for env, reason in (({}, "OP_PS4_FW is not set"),
                                ({"OP_PS4_FW": str(fw)}, "neither OP_TITLE_APP nor ORBIS_KIT_DIR")):
                with self.subTest(reason):
                    got = title_guest.stage(out, env, d)
                    self.assertFalse(got["staged"])
                    self.assertIn(reason, got["reason"])
                    for sub in title_guest.STAGED:
                        self.assertFalse((out / "extra" / sub).exists())
                    self.assertTrue((out / "extra/system/common/lib").is_dir())

    def test_set_but_unusable_input_is_an_error(self):
        with tempfile.TemporaryDirectory() as d:
            fw, app, out = self.fixture(d)
            for env in ({"OP_PS4_FW": str(app)},
                        {"OP_PS4_FW": str(fw), "OP_TITLE_APP": str(fw)}):
                with self.subTest(env=env), self.assertRaises(SystemExit):
                    title_guest.stage(out, env, d)

    def test_stage_layout(self):
        with tempfile.TemporaryDirectory() as d:
            fw, app, out = self.fixture(d)
            got = title_guest.stage(out, {"OP_PS4_FW": str(fw), "OP_TITLE_APP": str(app)}, d)
            self.assertEqual(got["source"], "OP_TITLE_APP")
            extra = out / "extra"
            self.assertEqual((extra / "data/opexp.cfg").read_text(), "hello601\n")
            self.assertEqual((extra / "app0/eboot.bin").read_text(), "eboot")
            self.assertTrue(os.access(extra / "app0/eboot.bin", os.X_OK))
            self.assertTrue((extra / "app0/sce_module/libc.prx").is_file())
            for f in ("common/lib/libkernel.sprx", "common/lib/libc.sprx", "priv/lib/libSceSdma.sprx"):
                self.assertTrue((extra / "root/title/system" / f).is_file(), f)
            self.assertFalse((extra / "system/common/lib/libkernel.sprx").exists())

    def test_copy_inputs_isolates_firmware_and_kit_modules(self):
        with tempfile.TemporaryDirectory() as d:
            fw, app, out = self.fixture(d)
            with patch.object(title_guest, "build_app", return_value=app) as build:
                title_guest.stage(out, {"OP_PS4_FW": str(fw), "ORBIS_KIT_DIR": "/kit"},
                                  "/abi", copy_inputs=True)
            build.assert_called_once_with(out, {"OP_PS4_FW": str(fw),
                                               "ORBIS_KIT_DIR": "/kit"}, "/abi")
            for source, staged in (
                    (fw / "system/common/lib/libkernel.sprx",
                     out / "extra/root/title/system/common/lib/libkernel.sprx"),
                    (app / "sce_module/libc.prx", out / "extra/app0/sce_module/libc.prx")):
                original = source.read_text()
                self.assertNotEqual(source.stat().st_ino, staged.stat().st_ino)
                staged.write_text("changed private staging")
                self.assertEqual(source.read_text(), original)

    def test_stage_preserves_a_contrary_vsh_input(self):
        with tempfile.TemporaryDirectory() as d:
            fw, app, out = self.fixture(d)
            contrary = fw / "system/vsh/sce_module/libScePlayGoDev.prx"
            contrary.parent.mkdir(parents=True)
            contrary.write_text("test fixture")
            title_guest.stage(out, {"OP_PS4_FW": str(fw), "OP_TITLE_APP": str(app)}, d)
            self.assertTrue((out / "extra/root/title/system/vsh/sce_module/libScePlayGoDev.prx").is_file())

    def test_kit_build_uses_the_readme_steps_outside_the_repository(self):
        with tempfile.TemporaryDirectory() as d:
            fw, app, out = self.fixture(d)
            calls = []

            def fake(args, **kw):
                calls.append((args, kw["env"]))
                return subprocess.CompletedProcess(args, 0)

            with patch.object(title_guest.subprocess, "run", side_effect=fake), \
                    self.assertRaises(SystemExit):  # the fake built nothing
                title_guest.stage(out, {"OP_PS4_FW": str(fw), "ORBIS_KIT_DIR": "/kit"}, "/abi")
            (args, env), = calls
            self.assertNotIn("PS4_BUILD_PKG", args[2])
            self.assertIn("orbis-env.sh", args[2])
            self.assertEqual(args[5], str(out / "title-host"))
            self.assertEqual(env["PS4ABI_CONSOLE_RUN"], "/abi")


class Step(unittest.TestCase):
    def test_command_is_complete_shell(self):
        cmd = title_guest.command(run.J)
        self.assertIn("jexec -d /app0 sony /app0/eboot.bin", cmd)
        self.assertIn("trap restore EXIT", cmd)
        self.assertIn(f"grep -qxF '{title_guest.DONE}'", cmd)
        self.assertIn(f"grep -qxF '{title_guest.END}'", cmd)
        for word in ("JEXEC", "WAIT ", "'END'", "'DONE'"):
            self.assertNotIn(word, cmd)
        subprocess.run(["sh", "-n", "-c", cmd], check=True)

    def test_plan_has_the_title_step_only_when_staged(self):
        records = tomllib.loads(Path(run.REPO, "contracts/orbis/syscalls.toml").read_text())["syscall"]
        manifest = {"self": {"refused": {}}}
        staged = run.make_plan(dict(manifest, title={"staged": True}))
        absent = run.make_plan(dict(manifest, title={"staged": False, "reason": "x"}))
        self.assertEqual([c[3] for c in staged.commands].count("title"),
                         len(title_guest.EXPERIMENTS))
        # Title is the final Sony client; terminal module checks then unload
        # orbis and verify that late loading cannot bypass activator order.
        groups = [c[3] for c in staged.commands]
        last_title = max(i for i, group in enumerate(groups) if group == "title")
        self.assertTrue(groups[last_title + 1:])
        self.assertEqual(set(groups[last_title + 1:]), {"modules"})
        self.assertNotIn("title", [c[3] for c in absent.commands])
        self.assertNotEqual(staged.digest, absent.digest)
        for plan in (staged, absent):
            self.assertEqual(run.select_groups(["title"], plan, records), {"setup", "title"})

    def guest(self, log, alive=1, done=1, listing=None):
        if listing is None:
            listing = Path(run.REPO, title_guest.FIRMWARE_EXPECTED).read_text().splitlines()
        return "\n".join(["title-swap-rc=0", "title-dtrace-waited=1", "title-waited=12",
                          f"title-done={done}", f"title-alive={alive}", "title-status=143",
                          "title-left=0"] + [f"title-log: {x}" for x in log]
                         + [f"title-libs: {x}" for x in listing]
                         + ["title-dt: #532 = -1 errno 78", "title-restore-rc=0", ""])

    def checks(self, out, title=None, experiments=(title_guest.EXPERIMENT,)):
        r = run.Run(None)
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()):
            r.out = d
            r.sh = lambda cmd, timeout=600: out
            title_guest.check_title(r, title or {"staged": True}, run.rc_of, run.J, experiments)
            if title is None or title.get("staged"):
                self.assertEqual(Path(d, "runs/title/opexp.log").read_text().splitlines(),
                                 title_guest.lines(out, "log"))
                self.assertIn("#532", Path(d, "runs/title/failures.txt").read_text())
        return r

    def test_check_passes_on_run16_and_fails_closed(self):
        r = self.checks(self.guest(RUN16))
        self.assertEqual([ok for _, ok, _ in r.results], [True, True, True])
        for out in (self.guest(RUN16, alive=0), self.guest(RUN16, done=0),
                    self.guest(RUN16).replace("title-restore-rc=0", "title-restore-rc=1")):
            self.assertFalse(self.checks(out).results[0][1])
        self.assertFalse(self.checks(self.guest(RUN16[1:])).results[1][1])

    def test_absent_inputs_skip_visibly_and_pass_nothing(self):
        r = self.checks("", {"staged": False, "reason": "OP_PS4_FW is not set"},
                        title_guest.EXPERIMENTS)
        self.assertEqual(r.results, [])
        self.assertEqual([x[1] for x in r.skipped],
                         ["OP_PS4_FW is not set"] * (2 * len(title_guest.EXPERIMENTS) + 1))
        self.assertNotIn(("tests/orbis/run.py", title_guest.RUN_CHECK), r.passed)

    def test_firmware_oracle_fails_on_missing_extra_or_changed_listing(self):
        expected = Path(run.REPO, title_guest.FIRMWARE_EXPECTED).read_text().splitlines()
        for listing in ([], expected[1:], expected + [expected[0]],
                        [x.replace("errno 2", "exists") for x in expected],
                        [x.replace("entries 440", "entries 441") for x in expected]):
            r = self.checks(self.guest(RUN16, listing=listing))
            self.assertEqual(r.results[2][:2], (title_guest.FIRMWARE_CHECK, False))
        self.assertFalse(title_guest.firmware_problems(list(reversed(expected))))

    def test_firmware_command_reads_the_staged_names_and_counts(self):
        with tempfile.TemporaryDirectory() as d:
            system = Path(d, "system")
            common, private = system / "common/lib", system / "priv/lib"
            for directory, count in ((common, 438), (private, 23)):
                directory.mkdir(parents=True)
                for n in range(count):
                    (directory / f"module{n}.sprx").touch()
            for n, name in enumerate(("libScePlayGo.sprx", "libScePlayGoDialog.sprx")):
                (common / f"module{n}.sprx").rename(common / name)
            script = title_guest.firmware_command().replace("/system/", str(system) + "/")

            def problems():
                out = subprocess.run(["sh", "-c", script], check=True,
                                     capture_output=True, text=True).stdout
                listing = title_guest.lines(out.replace(str(system), "/system"), "libs")
                return title_guest.firmware_problems(listing)

            self.assertFalse(problems())
            missing = common / "libScePerf.sprx"
            missing.touch()
            self.assertTrue(problems())
            missing.unlink()
            (common / "module2.sprx").rename(common / "libScePerf.sprx")
            self.assertTrue(problems())  # same entry count, contrary filtered name
            (common / "libScePerf.sprx").rename(common / "module2.sprx")
            (system / "vsh/sce_module").mkdir(parents=True)
            self.assertTrue(problems())

    def test_every_experiment_has_its_own_step_and_checks(self):
        cmds = []
        r = run.Run(None)
        r.sh = lambda cmd, timeout=600: cmds.append(cmd) or ""
        with contextlib.redirect_stdout(io.StringIO()):
            title_guest.check_title(r, {"staged": True}, run.rc_of, run.J)
        self.assertEqual(len(cmds), len(title_guest.EXPERIMENTS))
        for cmd, name in zip(cmds, title_guest.EXPERIMENTS):
            self.assertIn(f"printf '%s\\n' '{name}' > /data/opexp.cfg", cmd)
            self.assertIn(f"grep -qxF '<118>run.end {name}'", cmd)
        names = [n for n, _, _ in r.results] + [n for n, _ in r.skipped]
        for name in title_guest.EXPERIMENTS:
            self.assertIn(title_guest.run_check(name), names)
            self.assertIn(title_guest.log_check(name), names)

    def test_s22_ipmi_requires_retail_stub_result_and_completed_run(self):
        good = Path(run.REPO, title_guest.expected_path("s22_ipmi")).read_text().splitlines()
        good.insert(len(good)-1, title_guest.DONE)
        cases = [(good, True)]
        for before, after in (("stub getter rc 0", "stub getter rc -1"),
                              ("errno 0 result 0x0 userData", "errno 2 result 0x0 userData"),
                              ("result 0x0 userData", "result 0x1 userData"),
                              ("userData 0x22552255", "userData 0xffffffffffffffff"),
                              ("complete 1; worker joined", "complete 0; worker joined")):
            cases.append(([line.replace(before, after) for line in good], False))
        for required in ("<118>run.begin s22_ipmi", "<118>run.end s22_ipmi", title_guest.DONE,
                         "<118>run.call ipmi.getter.00000003 ipmimgr_call",
                         "<118>sce.s22 stub getter rc 0 errno 0 result 0x0 userData 0x22552255"):
            cases.extend([([line for line in good if line != required], False),
                          (good[:-1]+[required]+good[-1:], False)])
        cases.extend([(good[:-1]+["<118>sce.s22 INCOMPLETE failed"]+good[-1:], False),
                      ([line.replace("guards 1", "guards 0") for line in good], False)])
        for log, want in cases:
            r = run.Run(None)
            r.sh = lambda cmd, timeout=600: self.guest(log)
            with contextlib.redirect_stdout(io.StringIO()):
                title_guest.check_experiment(r, {"staged": True}, run.rc_of, run.J, "s22_ipmi")
            self.assertEqual(r.results[1][1], want, log)

    def test_regmgr_policy_oracle_requires_complete_unique_success(self):
        with open(Path(run.REPO, "runtime/policies/regmgr.toml"), "rb") as policy_file:
            calls = 2 * sum(key.get("slots", 1) for key in tomllib.load(policy_file)["key"])
        good = ["<118>run.begin regmgr_library",
                f"<118>sce.regpolicy_summary completed {calls} edges 8 overlay 7 users 2 failures 0 ok 1",
                title_guest.DONE, "<118>run.end regmgr_library"]
        for log, want in ((good, True), (good[1:], False), (good[:-1], False),
                          (good[:2] + good[1:], False),
                          ([x.replace("edges 8", "edges 7") for x in good], False),
                          ([x.replace("overlay 7", "overlay 0") for x in good], False),
                          ([x.replace("overlay 7 ", "") for x in good], False),
                          ([x.replace("users 2 ", "") for x in good], False),
                          ([x.replace("users 2", "users 1") for x in good], False),
                          ([x.replace(f"completed {calls}", f"completed {calls - 1}") for x in good], False),
                          ([x.replace("ok 1", "ok 0") for x in good], False)):
            r = run.Run(None)
            r.sh = lambda cmd, timeout=600: self.guest(log)
            with contextlib.redirect_stdout(io.StringIO()):
                title_guest.check_experiment(r, {"staged": True}, run.rc_of, run.J, "regmgr_library")
            self.assertEqual(r.results[1][1], want)

    def test_missing_console_record_is_a_skip_and_keeps_the_vm_log(self):
        log = [x.replace("hello601", "t1_nothing") for x in RUN16]
        r = run.Run(None)
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()):
            r.out = d
            r.sh = lambda cmd, timeout=600: self.guest(log)
            title_guest.check_title(r, {"staged": True}, run.rc_of, run.J, ("t1_nothing",))
            self.assertEqual(Path(d, "runs/title-t1_nothing/opexp.log").read_text().splitlines(),
                             log)
        self.assertEqual(r.results[0][:2], (title_guest.run_check("t1_nothing"), True))
        self.assertEqual(r.skipped, [(title_guest.log_check("t1_nothing"), title_guest.MISSING)])


class Required(unittest.TestCase):
    def main(self, *extra, prepare=True):
        with tempfile.TemporaryDirectory() as d:
            Path(d, "payloads.json").write_text('{"self": {"refused": {}}}')
            Path(d, "title.json").write_text('{"staged": false, "reason": "OP_PS4_FW is not set"}')
            args = ["run.py", "--no-build", "--no-image", "--out", d, *extra]
            if prepare:
                args.append("--prepare-only")
            with patch.object(run.sys, "argv", args), \
                    patch.dict(os.environ, {"OP_TITLE_REQUIRED": "1"}), \
                    patch.object(run, "Console") as console, \
                    contextlib.redirect_stdout(io.StringIO()), \
                    contextlib.redirect_stderr(io.StringIO()) as err:
                try:
                    status = run.main()
                except SystemExit as e:
                    status = ("exit", e.code)
            return status, err.getvalue(), console

    def test_required_title_without_inputs_is_an_error(self):
        for prepare in (True, False):  # the mkimage step and the full VM run
            with self.subTest(prepare=prepare):
                status, err, console = self.main(prepare=prepare)
                self.assertEqual(status, ("exit", 2))
                self.assertIn("OP_TITLE_REQUIRED=1", err)
                self.assertIn("OP_PS4_FW is not set", err)
                console.assert_not_called()  # fails before any VM boots

    def test_required_title_applies_only_when_the_title_group_is_selected(self):
        status, err, _ = self.main("--only", "ipmi")
        self.assertEqual(status, 0, err)
        status, err, _ = self.main("--only", "title")
        self.assertEqual(status, ("exit", 2))
        self.assertIn("OP_TITLE_REQUIRED=1", err)


if __name__ == "__main__":
    unittest.main()
