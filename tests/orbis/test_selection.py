"""Host checks for packed commands, dependency closure and honest partial coverage."""
import contextlib
import io
from pathlib import Path
import subprocess
import re
from unittest.mock import Mock
import tempfile
import tomllib
import unittest

import run


MANIFEST = {"self": {"refused": {"self-bad/magic": None, "self-bad/encrypted": "encrypted"}}}


class Selection(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.plan = run.make_plan(MANIFEST)
        cls.records = tomllib.loads(Path(run.REPO, "contracts/orbis/syscalls.toml").read_text())["syscall"]

    def test_group_image_and_record_select_dependencies(self):
        for selector in ("ipmi", "ipmi_client", "ipmi_client.c", "tests/orbis/images/ipmi_client.c"):
            self.assertEqual(run.select_groups([selector], self.plan, self.records), {"setup", "ipmi"})
        self.assertEqual(run.select_groups(["594"], self.plan, self.records), {"setup", "dynlib"})
        for selector in ("cpusets", "cpusets_native", "484", "485", "488"):
            self.assertEqual(run.select_groups([selector], self.plan, self.records), {"setup", "cpusets"})
        groups = run.select_groups(["trace"], self.plan, self.records)
        self.assertTrue({"setup", "syscalls", "events", "parallel", "dynlib", "experiments", "trace"} <= groups)
        self.assertEqual(run.select_groups(["hardening"], self.plan, self.records),
                         {"setup", "dynlib", "hardening"})
        self.assertEqual(run.select_groups(["modules"], self.plan, self.records),
                         {"setup", "netcheck", "modules"})
        self.assertIsNone(run.select_groups([], self.plan, self.records))
        with self.assertRaisesRegex(ValueError, "unknown or unrunnable"):
            run.select_groups(["ipmii"], self.plan, self.records)

    def test_images_without_guest_anchors_and_all_their_callers(self):
        for image, group in (("pages_mprotect", "pages"), ("crash.c", "dynlib")):
            self.assertEqual(run.select_groups([image], self.plan, self.records), {"setup", group})
        groups = run.select_groups(["spin.c"], self.plan, self.records)
        self.assertTrue({"pages", "modules", "sysctl", "authinfo"} <= groups)
        groups = run.select_groups(["syscalls.c"], self.plan, self.records)
        self.assertTrue({"syscalls", "self", "pages", "jail", "hardening", "modules"} <= groups)

    def test_xlate_image_aliases_select_exact_payloads_and_hard_dependencies(self):
        manifest = dict(MANIFEST, title={'staged': True})
        plan = run.make_plan(manifest)
        for alias in ('xlate_regs', 'xlate_regs.S', 'tests/orbis/images/xlate_regs.S'):
            selected = run.select_groups([alias], plan, [])
            self.assertEqual(selected, {'setup', 'xlate'})
            self.assertEqual(selected.xlate_images, {'xlate_regs'})
            partial = run.make_plan(manifest, selected)
            commands = [cmd for cmd, *_, group in partial.commands if group == 'xlate']
            self.assertEqual(len(commands), 2)
            script = commands[1]
            self.assertIn('for xl_fixture in xlate_regs; do', script)
            self.assertNotIn('xl_run xlate_min', script)
            self.assertNotIn('xl_run xlate_bench', script)
            anchors = {name for (src, name) in partial.anchors}
            self.assertIn('S32 XI v5: xlate_regs differential', anchors)
            self.assertNotIn('S32 XI v5: xlate_min differential', anchors)
            self.assertNotIn('S32 M3t-1: complete raw/public exact-state matrix', anchors)
            self.assertFalse(run.needs_title(selected))
        selected = run.select_groups(['xlate_min', 'xlate_regs'], plan, [])
        self.assertEqual(selected.xlate_images, {'xlate_min', 'xlate_regs'})
        selected = run.select_groups(['xlate_lk_thr'], plan, [])
        self.assertEqual(selected.xlate_images, {'xlate_lk_thr', 'xlate_lk_empty'})
        self.assertTrue(run.needs_title(selected))
        selected = run.select_groups(['xlate_lk_lazy.c'], plan, [])
        self.assertEqual(selected.xlate_images,
                         {'xlate_lk_lazy_observe', 'xlate_lk_lazy_forged', 'xlate_lk_lazy_real'})
        for selectors in (['xlate'], ['xlate_min', 'xlate'], ['orbis-xlate']):
            self.assertIsNone(run.select_groups(selectors, plan, []).xlate_images)

    def test_focused_xlate_build_selection_excludes_unrelated_recipes(self):
        import build
        for image in ('xlate_min', 'xlate_regs', 'xlate_sig_async', 'xlate_lk_thr'):
            selected = build.BuildSelection([image])
            wanted = {image, 'orbis-xlate'}
            if image == 'xlate_lk_thr':
                wanted.add('xlate_lk_empty')
            self.assertTrue(all(selected.wanted(name) for name in wanted))
            for name in (*run.xlate_trace.FIXTURES, 'xlate_bench',
                         *run.xlate_trace.SONY_BINARIES, *run.xlate_trace.M3_IMAGES):
                if name not in wanted:
                    self.assertFalse(selected.wanted(name), (image, name))

    def test_focused_raw_bench_and_m3_scripts_all_parse(self):
        manifest = dict(MANIFEST, title={'staged': True})
        plan = run.make_plan(manifest)
        with tempfile.TemporaryDirectory() as directory:
            for selectors in (['xlate_min'], ['xlate_regs'], ['xlate_bench'],
                              ['xlate_min', 'xlate_regs'], ['xlate_lk_thr'],
                              ['xlate_sig_async'], ['xlate_sig_async_public']):
                selected = run.select_groups(selectors, plan, [])
                focused = run.make_plan(manifest, selected)
                subprocess.run(['sh', '-n', str(focused.pack(directory))], check=True)

    def test_every_live_named_record_can_be_selected(self):
        for record in self.records:
            if record.get("status") not in ("partial", "implemented") or "#" not in record.get("test", ""):
                continue
            with self.subTest(nr=record["nr"]):
                groups = run.select_groups([str(record["nr"])], self.plan, self.records)
                anchor = tuple(record["test"].split("#", 1))
                self.assertTrue(groups & self.plan.anchors[anchor])

    def test_partial_plan_does_not_manufacture_passes(self):
        groups = run.select_groups(["ipmi"], self.plan, self.records)
        partial = run.make_plan(MANIFEST, groups)
        self.assertLess(len(partial.commands), len(self.plan.commands))
        self.assertEqual({x[3] for x in partial.commands}, {"setup", "ipmi"})
        self.assertEqual(partial.commands[-1][0], "kill %1; wait")
        # All host oracles can be traversed with empty output, but no real runner is marked passed.
        r = run.Run(None)
        with contextlib.redirect_stdout(io.StringIO()):
            report = run.contract_coverage(r, self.records, groups, self.plan)
        self.assertFalse(report["full"])
        self.assertTrue(report["not_evaluated"])
        self.assertTrue(report["unmet"])
        self.assertFalse(r.results[-1][1])
        self.assertIn("full coverage NOT evaluated", r.results[-1][0])
        self.assertEqual(r.passed, set())

    def test_full_coverage_needs_every_anchor_partial_reports_only_actual_coverage(self):
        r = run.Run(None)
        anchored = [x for x in self.records if x.get("status") in ("partial", "implemented")
                    and "#" in x.get("test", "")]
        r.passed.update(tuple(x["test"].split("#", 1)) for x in anchored)
        with contextlib.redirect_stdout(io.StringIO()):
            full = run.contract_coverage(r, self.records, None, self.plan)
            self.assertEqual(full["unmet"], [])
            self.assertEqual(full["not_evaluated"], [])
            r.passed.discard(tuple(anchored[-1]["test"].split("#", 1)))
            self.assertTrue(run.contract_coverage(r, self.records, None, self.plan)["unmet"])
            groups = {"setup", "ipmi"}
            report = run.contract_coverage(r, self.records, groups, self.plan)
            self.assertTrue(report["evaluated"])
            self.assertFalse(report["full"])
            self.assertLess(len(report["evaluated"]), len(anchored))

    def test_packed_shell_preserves_state_pid_nonce_and_frames(self):
        plan = run.Plan()
        plan.sh('f3_saved=$$; cd /tmp; sleep 30 & f3_pid=$!')
        plan.sh('echo saved=$f3_saved; echo current=$$; pwd; kill %1; wait')
        with tempfile.TemporaryDirectory() as d:
            packed = plan.pack(d)
            subprocess.run(["sh", "-n", str(packed)], check=True)
            # A sourced function keeps the login shell's state and job table. Nonce replacement
            # happens once at session setup, not by quoting arbitrary commands at dispatch time.
            text = packed.read_text().replace("@NONCE@", "0123456789abcdef")
            # Host /bin/sh may not support job specs without interactive job control.
            text = text.replace("kill %1", "kill $f3_pid")
            result = subprocess.run(["sh"], input=text + "\nf3 0\nf3 1\n", text=True,
                                    capture_output=True, check=True, timeout=5)
        out = run.step_frame(result.stdout.encode(), 1, "0123456789abcdef")
        vals = run.rc_of(out)
        self.assertEqual(vals["saved"], vals["current"])
        self.assertIn("/tmp", out)
        self.assertIn(f"PLAN-{plan.digest}", result.stdout)
        self.assertNotIn("@NONCE@", result.stdout)

    def test_stale_image_plan_is_rejected_at_session_start(self):
        channel = Mock()
        channel.expect.side_effect = [None, None, re.search(rb"PLAN-([0-9a-f]+)", b"PLAN-deadbeef")]
        r = run.Run(Mock(), channel, plan=self.plan)
        with self.assertRaisesRegex(RuntimeError, "different command plan"):
            r.start_session()
        self.assertEqual(r.passed, set())

    def test_subset_binds_to_full_image_without_repacking(self):
        partial = run.make_plan(MANIFEST, {"setup", "ipmi"})
        original_digest = self.plan.digest
        partial.bind(self.plan)
        self.assertEqual(partial.digest, original_digest)
        self.assertEqual(self.plan.digest, original_digest)
        self.assertEqual(len(set(partial.ids)), len(partial.commands))
        for command, n in zip(partial.commands, partial.ids):
            self.assertEqual(command, self.plan.packed_commands[n])
        # The cleanup command has a full-image dispatch entry even though the full traversal
        # uses the trace group's own stop-and-read command instead.
        self.assertEqual(partial.ids[-1], len(self.plan.commands))

    def test_every_packed_plan_parses_and_fingerprints_change_with_selection(self):
        partial = run.make_plan(MANIFEST, {"setup", "ipmi"})
        self.assertNotEqual(partial.digest, self.plan.digest)
        with tempfile.TemporaryDirectory() as d:
            subprocess.run(["sh", "-n", str(self.plan.pack(d))], check=True)
            subprocess.run(["sh", "-n", str(partial.pack(d))], check=True)
        r = run.Run(None, plan=partial)
        r.ch = type("Channel", (), {"buf": b""})()
        with self.assertRaisesRegex(RuntimeError, "differs from packed"):
            r.sh("a different command")


if __name__ == "__main__":
    unittest.main()
