"""Offline sequence and safety checks; model answers are not retail evidence."""
import os
import importlib.util
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
RUNTIME = Path(os.environ.get("PS4ABI_CONSOLE_RUN", Path.home() / "src/orbis-ports/ps4-abi-console-run")) / "abi-core/runtime"


class DmemShareProbe(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.work = tempfile.TemporaryDirectory(prefix="dmem-share-")
        cls.addClassCleanup(cls.work.cleanup)
        cls.binary = Path(cls.work.name) / "probe"
        subprocess.run([*shlex.split(os.environ.get("CC", "clang")), "-std=c11", "-Wall", "-Wextra", "-Werror",
                        "-fsanitize=address,undefined", "-I" + str(RUNTIME),
                        str(HERE / "dmem_share_doubles.c"), "-o", str(cls.binary)], check=True)

    def run_case(self, mode):
        p = subprocess.run([str(self.binary), mode], capture_output=True, text=True, timeout=12)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertEqual(p.stderr, "")
        self.assertIn("MODEL cleanup no_children 1 unrelated_fd_preserved 1", p.stdout)
        rows = [s for s in p.stdout.splitlines() if s.startswith("sce.")]
        self.assertLessEqual(len(rows), 191)
        self.assertTrue(all(len(s) < 1024 and s.startswith("sce.dmem_share ") for s in rows))
        self.assertIn("cut 0 records " + str(len(rows)), rows[-1])
        self.assertNotRegex(p.stdout, r"\b(pid|authid|service)\b")
        return p.stdout

    def test_approved_sequence_independent_views_and_coherence(self):
        log = self.run_case("model")
        self.assertIn("done sequence_complete 1 reaped 1 allocation_retained 0", log)
        self.assertIn("transfers 2 protects 4 batches 3 released 1", log)
        self.assertIn("child phase 2 fatal 0 done 1 done_guard 1 checked 1 matched 1 ack 1", log)
        self.assertIn("sentinel stage owner_ack checked 1 matched 1", log)
        self.assertIn("call stage downgrade op promote rc 13 cf 1 guards 1", log)
        self.assertIn("transfer stage transfer1 selector 2 echo_same 1", log)
        self.assertLess(log.index("op transfer"), log.index("stage deny op protect"))
        self.assertLess(log.index("stage deny op protect"), log.index("child phase 1"))
        self.assertLess(log.index("stage grant op protect_child"), log.index("child phase 2"))
        self.assertLess(log.index("op child_unmap", log.index("child phase 5")), log.index("op release"))
        self.assertLess(log.index("reaped 1 status"), log.index("op release"))

    def test_refused_fork_or_pipe_setup_never_allocates(self):
        for mode in ("fork_refused", "pipe_fail"):
            with self.subTest(mode=mode):
                log = self.run_case(mode)
                self.assertNotIn("op allocate", log)
                self.assertIn("sequence_complete 0 reaped 1 allocation_retained 0", log)

    def test_transfer_and_grant_refusals_are_recorded_without_elevation(self):
        log = self.run_case("transfer_denied")
        self.assertEqual(log.count("op transfer rc 1 cf 1 guards 1"), 2)
        self.assertIn("sequence_complete 1 reaped 1 allocation_retained 0", log)
        log = self.run_case("grant_denied")
        self.assertIn("stage grant op protect_child rc 1 cf 1", log)
        self.assertIn("checked 0 matched 0 ack 0", log)
        self.assertNotIn("owner_ack checked 1", log)

    def test_failed_queries_never_dereference(self):
        for mode in ("query_fail", "short_vq", "nondirect"):
            with self.subTest(mode=mode):
                log = self.run_case(mode)
                self.assertIn("owner_initialized checked 0 matched 0", log)
                self.assertNotIn("checked 1", log)
                self.assertIn("sequence_complete 1 reaped 1 allocation_retained 0", log)

    def test_query_canaries_abort_followup_and_cleanup_owned_allocation(self):
        for mode in ("vq_guard", "direct_guard"):
            with self.subTest(mode=mode):
                log = self.run_case(mode)
                self.assertIn("guards 0", log)
                self.assertNotIn("op transfer", log)
                self.assertNotIn("checked 1", log)
                self.assertIn("sequence_complete 0 reaped 1 allocation_retained 0", log)

    def test_four_byte_progress_overwrite_is_not_hidden_by_padding(self):
        log = self.run_case("count_guard")
        self.assertIn("child phase 2 fatal 1 done 1 done_guard 0", log)
        self.assertNotIn("owner_ack checked 1", log)
        self.assertNotIn("stage downgrade op protect_child", log)
        self.assertIn("sequence_complete 0 reaped 1 allocation_retained 0", log)

    def test_eof_and_fragmented_interrupted_messages(self):
        log = self.run_case("early_eof")
        self.assertIn("sequence_complete 0 reaped 1 allocation_retained 0", log)
        log = self.run_case("short_io")
        self.assertIn("sequence_complete 1 reaped 1 allocation_retained 0", log)

    def test_blocked_child_has_bounded_parent_timeout_and_is_reaped(self):
        log = self.run_case("child_stall")
        self.assertIn("channel phase 2 complete 0", log)
        self.assertIn("op kill_child rc 0 cf 0", log)
        self.assertIn("killed 1", log)
        self.assertIn("sequence_complete 0 reaped 1 allocation_retained 0", log)

    def test_release_failure_reports_retained_owned_allocation(self):
        log = self.run_case("release_denied")
        self.assertEqual(log.count("op release rc 16 cf 1"), 1)
        self.assertIn("sequence_complete 0 reaped 1 allocation_retained 1", log)

    def test_corrupt_allocation_reply_is_never_used_as_a_release_token(self):
        log = self.run_case("alloc_guard")
        self.assertIn("op allocate rc 0 cf 0 guards 0", log)
        self.assertNotIn("op release", log)
        self.assertNotIn("op transfer", log)
        self.assertIn("allocation_retained 1 allocation_unknown 1", log)

    def test_repo_payload_builder_and_static_checks(self):
        spec = importlib.util.spec_from_file_location("dmem_share_payload_build", HERE.parents[2] / "tests/orbis/build.py")
        build = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(build)
        pinned = Path.home() / ".cache/ps4-abi-llvm/22.1.8/macos-arm64/bin"
        cc = str(pinned / "clang") if (pinned / "clang").exists() else shutil.which("clang")
        lld = str(pinned / "ld.lld") if (pinned / "ld.lld").exists() else shutil.which("ld.lld")
        if not cc or not lld:
            self.skipTest("payload clang/lld unavailable")
        build.build_payload(cc, lld, "t2_dmem_share", str(HERE.parent / "t2_dmem_share.c"),
                            str(RUNTIME), "offline-model", str(Path(self.work.name) / "payload"))


if __name__ == "__main__":
    unittest.main()
