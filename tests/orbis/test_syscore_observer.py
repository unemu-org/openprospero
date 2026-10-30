"""S24 observer staging/lifecycle/export with authored doubles; no VM or probes."""
import argparse
import os
from pathlib import Path
import subprocess
import shlex
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import syscore_explore as s24


class ObserverConfig(unittest.TestCase):
    def test_defaults_and_staging(self):
        self.assertIsNone(s24.observer_config(argparse.Namespace()))
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(s24.stage_observer(None, Path(tmp)), "")
            self.assertEqual(list(Path(tmp).iterdir()), [])
            p = Path(tmp, "own ' observer.d")
            p.write_bytes(b"BEGIN { exit(0); }\n")
            argv = ["s24", "--out", tmp, "run", "--label", "test", "--observer", str(p),
                    "--observer-at", "800", "--observer-target", "eboot.bin", "--observer-duration", "300"]
            with patch.object(s24.sys, "argv", argv), patch.object(s24, "run", return_value=0) as run:
                self.assertEqual(s24.main(), 0)
            config = s24.observer_config(run.call_args.args[0])
            p.write_bytes(b"changed after validation")
            conf = s24.stage_observer(config, Path(tmp))
            self.assertEqual(Path(tmp, "observer.d").read_bytes(), b"BEGIN { exit(0); }\n")
            self.assertIn("OBSERVER_AT=800\nOBSERVER_TARGET=eboot.bin\nOBSERVER_DURATION=300", conf)

    def test_invalid_options_and_source_bounds(self):
        for key, value in (("observer_at", 1), ("observer_target", "a"), ("observer_duration", 1)):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "require --observer"):
                s24.observer_config(argparse.Namespace(**{key: value}))
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp, "probe.d")
            p.write_text("BEGIN { exit(0); }\n")
            good = dict(observer=p, observer_at=0, observer_target="eboot.bin")
            self.assertEqual(s24.observer_config(argparse.Namespace(**good))["duration"], 90)
            for change in (dict(observer_at=None), dict(observer_at=-1), dict(observer_at=86401),
                           dict(observer_duration=0), dict(observer_duration=601),
                           dict(observer_target=None), dict(observer_target="a b"),
                           dict(observer_target="$(echo bad)"), dict(observer_target="/bin/app"),
                           dict(observer_target="a"*64), dict(observer=Path(tmp, "absent")),
                           dict(observer=Path(tmp))):
                with self.subTest(change=change), self.assertRaises(ValueError):
                    s24.observer_config(argparse.Namespace(**(good | change)))
            for data in (b"", b"a\0b", b"a"*(256*1024+1)):
                p.write_bytes(data)
                with self.subTest(size=len(data)), self.assertRaises(ValueError):
                    s24.observer_config(argparse.Namespace(**good))
            fifo = Path(tmp, "pipe.d")
            os.mkfifo(fifo)
            with self.assertRaisesRegex(ValueError, "regular file"):
                s24.observer_config(argparse.Namespace(**(good | dict(observer=fifo))))

    def test_early_export_survives_later_corrupt_bulk_trace(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            wire = d/"results.log"
            wire.write_text("=== setup ===\nsetup\n=== observer ===\nown-record\n"
                            "observer-worker-status=0 phase=complete\nS24-OBSERVER-EXPORT-END\n")
            channel = s24.Channel(str(wire), None)
            try:
                s24.receive_observer(channel, d, time.monotonic()+1)
                saved = (d/"observer.txt").read_text()
                self.assertIn("own-record", saved)
                self.assertNotIn("=== setup", saved)
                with wire.open("a") as f:
                    f.write("=== final ===\nfinal\n=== trace_gzip_base64 ===\nnot base64\n")
                channel._read()
                with self.assertRaises(ValueError):
                    s24.result_sections(channel.buf.decode())
                self.assertEqual((d/"observer.txt").read_text(), saved)
            finally:
                channel.close()

    def test_status_is_separate_and_required_when_requested(self):
        prefix = "=== teardown ===\nteardown-left=0\nteardown-status=0\n"
        self.assertEqual(s24.guest_status(0, prefix), "ok")
        self.assertIn("additional observer", s24.guest_status(0, prefix, observer_required=True))
        obs = "=== observer ===\nobserver-worker-status=0 phase=complete\nS24-OBSERVER-EXPORT-END\n"
        self.assertEqual(s24.guest_status(0, prefix+obs, observer_required=True), "ok")
        for bad in (obs.replace("status=0", "status=1"), obs.replace("phase=complete", "phase=resolve"),
                    obs.replace("S24-OBSERVER-EXPORT-END\n", ""),
                    obs+"dtrace: 1 drop on CPU 0\n", obs+"dtrace: failed to compile script\n"):
            with self.subTest(bad=bad):
                self.assertIn("additional observer", s24.guest_status(0, prefix+bad))


class ObserverShell(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.bin = self.root/"bin"
        self.bin.mkdir()
        guest = Path(s24.HERE, "syscore_guest.sh").read_text()
        self.helpers = guest.split("# Begin optional observer helpers.", 1)[1].split("\n", 1)[1].split(
            "# End optional observer helpers.", 1)[0]
        # A larger PID/TID is oldest. Exclude wrong jail, zombie and partial name.
        (self.root/"rows").write_text("2 1 1 900 S eboot.bin\n1 2 2 100 S eboot.bin\n"
            "1 900 700000 200 S eboot.bin\n1 3 3 800 Z eboot.bin\n1 4 4 800 S eboot.bin.other\n")
        self.command("timeout", '''while :; do
case "$1" in -k|-s) shift 2 ;; *) break ;; esac
done
echo "timeout $*" >> "$TEST_ROOT/commands"
shift
exec "$@"
''')
        self.command("cat", '''if [ "$1" = /mnt/observer.d ]; then echo 'authored-program'; exit 0; fi
exec /bin/cat "$@"
''')
        self.command("sleep", '''echo "sleep $*" >> "$TEST_ROOT/commands"
[ "$1" != 0.1 ] || /bin/sleep 0.01
exit 0
''')
        self.command("ps", '''n=0; [ ! -f "$TEST_ROOT/ps-count" ] || read n < "$TEST_ROOT/ps-count"
n=$((n+1)); echo "$n" > "$TEST_ROOT/ps-count"
[ "$n" -gt "$EMPTY" ] || exit 0
if [ "$REPLACED" = 1 ] && [ "$n" -gt 1 ]; then
    echo '1 900 700001 200 S eboot.bin'
else cat "$TEST_ROOT/rows"; fi
''')
        self.command("dtrace", '''case "$1" in
-qn) echo "$CLOCK"; exit "$CLOCK_RC" ;;
-e) echo preflight; exit "$PREFLIGHT_RC" ;;
-s)
    printf '%s\\n' "armed $*"
    echo "$$" > "$TEST_ROOT/child-pid"
    if [ "$LONG" = 1 ]; then exec /bin/sleep 60; fi
    echo own-observation
    [ "$RUN_END" = 0 ] || echo S24-OBSERVER-DTRACE-END
    echo "$DIAGNOSTIC" >&2
    exit "$RUN_RC" ;;
*) exit 99 ;;
esac
''')

    def command(self, name, body):
        p = self.bin/name
        p.write_text("#!/bin/sh\n"+body)
        p.chmod(0o755)

    def execute(self, body=None, **env):
        for path in self.root.glob("observer*"):
            path.unlink()
        script = ('set -u\nR=$TEST_ROOT\nJID=1\nOBSERVER_AT=12\nOBSERVER_TARGET=eboot.bin\n'
                  'OBSERVER_DURATION=90\n'+self.helpers+'\n'+(body or
                  'observer_worker > "$R/observer-worker.txt" 2>&1 & OBSERVER_PID=$!\n'
                  'wait "$OBSERVER_PID" || :\nOBSERVER_PID=\nobserver_export\n'))
        defaults = dict(CLOCK="10", CLOCK_RC="0", PREFLIGHT_RC="0", RUN_RC="0",
                        RUN_END="1", EMPTY="0", REPLACED="0", LONG="0", DIAGNOSTIC="normal diagnostic")
        return subprocess.run(["sh", "-c", script], capture_output=True, text=True, timeout=8,
            env=dict(os.environ, PATH=str(self.bin)+os.pathsep+os.environ["PATH"],
                     TEST_ROOT=str(self.root), **(defaults | env)))

    def test_schedule_exact_jail_oldest_process_initial_thread_and_diagnostics(self):
        result = self.execute()
        self.assertEqual(result.returncode, 0, result.stderr)
        for record in ("observer-target pid=900 tid=700000 name=eboot.bin",
                       'observer-run.d 900 700000',
                       "observer-worker-status=0 phase=complete", "normal diagnostic",
                       "S24-OBSERVER-EXPORT-END"):
            self.assertIn(record, result.stdout)
        commands = (self.root/"commands").read_text()
        self.assertEqual(commands.count("sleep 1\n"), 2)
        self.assertIn("timeout 15 dtrace -e -s /mnt/observer.d 900 700000", commands)
        self.assertIn("timeout 90 dtrace -s "+str(self.root/"observer-run.d")+" 900 700000", commands)
        # The END marker is part of the one D program, so DTrace accepts $1/$2.
        self.assertEqual((self.root/"observer-run.d").read_text(),
                         'authored-program\n\nEND { printf("S24-OBSERVER-DTRACE-END\\n"); }\n')

    def test_late_activation_and_expected_timeout_exit(self):
        result = self.execute(CLOCK="50", RUN_RC="124")
        self.assertNotIn("sleep 1\n", (self.root/"commands").read_text())
        self.assertIn("observer-dtrace-status=124", result.stdout)
        self.assertIn("observer-worker-status=0 phase=complete", result.stdout)

    def test_absent_target_has_bounded_retries(self):
        result = self.execute(EMPTY="100")
        self.assertIn("observer-target-unavailable", result.stdout)
        self.assertIn("observer-worker-status=1 phase=resolve", result.stdout)
        self.assertEqual((self.root/"ps-count").read_text().strip(), "30")
        self.assertNotIn("armed -s", result.stdout)

    def test_process_arrival_and_stopped_live_target(self):
        result = self.execute(EMPTY="2")
        self.assertIn("observer-worker-status=0 phase=complete", result.stdout)
        self.assertEqual((self.root/"ps-count").read_text().strip(), "4")
        (self.root/"rows").write_text("1 10 500 100 T eboot.bin\n")
        self.assertIn("observer-target pid=10 tid=500", self.execute().stdout)

    def test_clock_preflight_enable_kill_and_replacement_failures(self):
        for env, phase in ((dict(CLOCK_RC="1"), "clock"), (dict(CLOCK="bad"), "clock"),
                           (dict(PREFLIGHT_RC="1"), "preflight"), (dict(RUN_RC="1"), "observing"),
                           (dict(RUN_RC="137"), "killed"), (dict(REPLACED="1"), "preflight")):
            with self.subTest(env=env):
                (self.root/"ps-count").unlink(missing_ok=True)
                result = self.execute(**env)
                self.assertIn(f"observer-worker-status=1 phase={phase}", result.stdout)
                if phase not in ("observing", "killed"):
                    self.assertNotIn("armed -s", result.stdout)

    def test_sigkill_escalation_keeps_partial_output_and_is_not_complete(self):
        # FreeBSD timeout returns 124 on escalation too; DTrace cannot run END.
        for status in ("124", "137"):
            with self.subTest(status=status):
                result = self.execute(RUN_RC=status, RUN_END="0")
                self.assertIn(f"observer-dtrace-status={status}", result.stdout)
                self.assertIn("observer-worker-status=1 phase=killed", result.stdout)
                self.assertIn("own-observation", result.stdout)
                self.assertIn("own-observation", (self.root/"observer-out.txt").read_text())
                self.assertNotIn("S24-OBSERVER-DTRACE-END\n", (self.root/"observer-out.txt").read_text())
                self.assertNotIn("phase=complete", result.stdout)

    def test_cleanup_interrupts_and_reaps_active_child(self):
        result = self.execute('''observer_worker > "$R/observer-worker.txt" 2>&1 & OBSERVER_PID=$!
i=0
while [ ! -f "$R/child-pid" ] && [ "$i" -lt 100 ]; do /bin/sleep 0.01; i=$((i+1)); done
[ -f "$R/child-pid" ] || exit 3
observer_cleanup
observer_export
if kill -0 "$(cat "$R/child-pid")" 2>/dev/null; then exit 4; fi
''', LONG="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("observer-interrupted", result.stdout)
        self.assertIn("observer-worker-status=1 phase=observing", result.stdout)

    def test_completed_worker_pid_is_never_signalled_again(self):
        result = self.execute('''observer_worker > "$R/observer-worker.txt" 2>&1 & OBSERVER_PID=$!
wait "$OBSERVER_PID" || :
kill() { echo UNEXPECTED-SIGNAL; return 0; }
observer_cleanup
observer_export
''')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("UNEXPECTED-SIGNAL", result.stdout)
        self.assertIn("observer-worker-status=0 phase=complete", result.stdout)

    def test_output_file_limit_is_enforced_and_reported(self):
        # Exercise the real shell RLIMIT_FSIZE, not a textual assertion.
        self.command("dtrace", '''case "$1" in
-qn) echo 50 ;;
-e) exit 0 ;;
-s) exec '''+shlex.quote(sys.executable)+''' -c 'import os
for _ in range(512): os.write(1, b"x"*65536)' ;;
esac
''')
        result = self.execute('''observer_worker > "$R/observer-worker.txt" 2>&1 & OBSERVER_PID=$!
wait "$OBSERVER_PID" || :
cat "$R/observer-worker.txt"
''')
        self.assertIn("observer-worker-status=1 phase=observing", result.stdout)
        size = (self.root/"observer-out.txt").stat().st_size
        # FreeBSD sh uses 512-byte units; Darwin's sh uses 1024.
        self.assertGreater(size, 0)
        self.assertLessEqual(size, 8*1024*1024)

    def test_export_precedes_bulk_diagnostics_and_host_exit_wait(self):
        guest = Path(s24.HERE, "syscore_guest.sh").read_text()
        export = guest.index("    observer_export\n", guest.index("waited=$t"))
        self.assertLess(export, guest.index('echo "=== final ==="'))
        self.assertLess(export, guest.index('echo "=== terminal ==="'))
        source = Path(s24.__file__).read_text()
        self.assertLess(source.index("receive_observer(ch, d, deadline)"),
                        source.index('exited = c.expect(r"S24-GUEST-EXIT='))


if __name__ == "__main__":
    unittest.main()
