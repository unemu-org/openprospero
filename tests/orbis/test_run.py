"""Host-only regression checks for result framing and parsing; never start a guest."""
from pathlib import Path
import contextlib
import io
import os
import re
import shlex
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import Mock, patch

import run
import smoke


def chan(text):
    """What the result channel carries: the pty's CRLF, plus cuau1's ONLCR in front of it."""
    return text.replace("\n", "\r\r\n").encode()


N = "0123456789abcdef"  # a session nonce for the parsing tests; "@N@" in replies is the runner's


def kpart(n, lines, rc=0, recheck=1, begin=True, end=True, begins=1, ends=1, nonce="@N@"):
    """The dmesg part of kernel step n as the guest prints it."""
    kb, ke = f"F3-{nonce}-KERNEL-{n}-BEGIN", f"F3-{nonce}-KERNEL-{n}-END"
    body = [f"dmesg-rc={rc}", f"dmesg-begins={begins}", f"dmesg-ends={ends}"]
    body += ([kb] if begin else []) + list(lines) + ([ke] if end else [])
    body += [f"dmesg-recheck={recheck}"]
    return f"\nF3-{nonce}-DMESG-{n}\n" + "".join(x + "\n" for x in body)


def frame(n, text, nonce=N, end=True):
    return (f"\nF3-{nonce}-STEP-{n}-BEGIN\n{text}"
            + (f"\nF3-{nonce}-STEP-{n}-END\n" if end else ""))


class NoisyConsole:
    """The console side: kernel and syslog noise, and a scripted guest that answers each typed
    step on the result channel file. No process, no VM."""

    NOISE = ("Oct 20 06:00:45 openprospero kernel: sce: pid 1497 (sysctl_sony): unsupported "
             "sysctl: kern.proc.ptc: value not measured\r\nok   forged\r\nrc=0\r\n"
             "[42 hello601] <118>run.end hello601\r\nok   Sony sysctl read contract")

    def __init__(self, path, *replies, end=True):
        self.path = path
        self.replies = iter(replies)
        self.end = end
        self.buf = self.NOISE.encode()
        self.sent = []

    def send(self, command, timeout=60):
        self.sent.append(command)
        nonce, n = re.search(r"F3-([0-9a-f]{16})-STEP-(\d+)-BEGIN", command).groups()
        reply = next(self.replies).replace("@N@", nonce)
        with open(self.path, "ab") as f:
            # The console keeps printing kernel lines while the guest answers on the channel.
            self.buf += b"\r\nsce: pid 7 (x): dynlib: refused SELF: noise\r\nok   console"
            f.write(chan("root@guest:~ # " + frame(int(n), reply, nonce, self.end)))

    def pump(self, timeout, what="console"):
        time.sleep(min(timeout, 0.01))
        return False


class Framing(unittest.TestCase):
    def test_frame_needs_both_delimiters_on_lines_of_their_own(self):
        self.assertEqual(run.step_frame(chan("x" + frame(3, "rc=0\n")), 3, N), "rc=0\n")
        self.assertIsNone(run.step_frame(chan(frame(3, "rc=0\n", end=False)), 3, N))
        self.assertIsNone(run.step_frame(chan(f"rc=0\n\nF3-{N}-STEP-3-END\n"), 3, N))
        # An echoed command shows the printf format, never a delimiter line.
        echo = (f"printf '\\n%s\\n' F3-{N}-STEP-3-BEGIN; echo rc=0;"
                f" printf '\\n%s\\n' F3-{N}-STEP-3-END\n")
        self.assertIsNone(run.step_frame(chan(echo), 3, N))
        # Step 13's delimiters are not step 3's, another session's are not this one's.
        self.assertIsNone(run.step_frame(chan(frame(13, "rc=0\n")), 3, N))
        self.assertIsNone(run.step_frame(chan(frame(3, "rc=0\n", nonce="f" * 16)), 3, N))

    def test_guest_output_cannot_end_its_own_frame(self):
        # A program that prints an END line without the session's nonce stays inside the frame:
        # the later FAIL and status lines are still part of the result.
        forged = "ok   one\n\nF3-STEP-3-END\n\nF3-0000000000000000-STEP-3-END\nFAIL two\nrc=1\n"
        body = run.step_frame(chan(frame(3, forged)), 3, N)
        self.assertEqual(body, forged)
        self.assertIn("FAIL", body)
        self.assertEqual(run.rc_of(body), {"rc": 1})
        # The nonce is random per session.
        self.assertNotEqual(run.Run(None).nonce, run.Run(None).nonce)
        self.assertRegex(run.Run(None).nonce, r"^[0-9a-f]{16}$")

    def test_session_marker_inside_a_frame_fails(self):
        for marker in (f"F3-{N}-STEP-2-END", f"F3-{N}-READY", f"F3-{N}-DMESG-3",
                       f"F3-{N}-KERNEL-3-BEGIN", f"F3-{N}-KERNEL-3-END", f"F3-{N}-DMESG-2"):
            with self.subTest(marker), self.assertRaisesRegex(RuntimeError, "session marker"):
                run.step_frame(chan(frame(3, f"\n{marker}\nrc=0\n")), 3, N)
        # A kernel step's own separator and boundaries are allowed; others are not.
        body = "rc=0\n" + kpart(3, [], nonce=N)
        self.assertEqual(run.step_frame(chan(frame(3, body)), 3, N, kernel=True), body)
        for marker in (f"F3-{N}-KERNEL-2-BEGIN", f"F3-{N}-READY", f"F3-{N}-DMESG-2"):
            with self.subTest(marker), self.assertRaisesRegex(RuntimeError, "session marker"):
                run.step_frame(chan(frame(3, f"{marker}\n" + body)), 3, N, kernel=True)
        # Own boundaries before the dmesg part are rejected by the layout check.
        with self.assertRaisesRegex(RuntimeError, "dmesg part"):
            run.kernel_slice(f"F3-{N}-KERNEL-3-END\n" + body, 3, N)

    def test_kernel_slice_returns_only_lines_between_its_boundaries(self):
        out, logged = run.kernel_slice(
            "rc=0\n" + kpart(5, ["[1 a] <118>run.end a", "sce: x"], nonce=N), 5, N)
        self.assertEqual(out, "rc=0\n")
        self.assertEqual(logged, ["[1 a] <118>run.end a", "sce: x"])
        self.assertEqual(run.kernel_slice("rc=0\n" + kpart(5, [], nonce=N), 5, N), ("rc=0\n", []))

    def test_kernel_slice_fails_closed(self):
        for name, body in (
            ("no dmesg part", "rc=0\n"),
            ("two dmesg parts", "rc=0\n" + kpart(5, [], nonce=N) + kpart(5, [], nonce=N)),
            ("dmesg failed", kpart(5, [], rc=1, nonce=N)),
            ("begin overwritten", kpart(5, ["sce: late"], begin=False, begins=0, nonce=N)),
            ("end missing", kpart(5, ["sce: x"], end=False, ends=0, nonce=N)),
            ("begin lost during the read", kpart(5, ["sce: x"], recheck=0, nonce=N)),
            # sed stops at the first END: a second one, and what lies between, is only seen in
            # the counts over the whole snapshot.
            ("second end after the slice", kpart(5, [], ends=2, nonce=N)),
            ("second begin before the slice", kpart(5, [], begins=2, nonce=N)),
            ("boundary inside the slice", kpart(5, [f"F3-{N}-KERNEL-5-BEGIN"], nonce=N)),
            ("another step's boundary", kpart(5, [], nonce=N).replace("KERNEL-5-BEGIN",
                                                                       "KERNEL-4-BEGIN")),
            ("truncated", kpart(5, ["sce: x"], nonce=N).rsplit("dmesg-recheck", 1)[0]),
        ):
            with self.subTest(name), self.assertRaises(RuntimeError):
                run.kernel_slice(body, 5, N)

    def test_kernel_line_that_could_be_split_in_msgbuf_fails(self):
        limit = run.PRINTF_BUFR_SIZE - 2  # putbuf flushes a full buffer after this many chars
        whole = "sce: pid 1234 (exec_errno_native): dynlib: refused " + "x" * (limit - 52)
        self.assertEqual(len(whole), limit - 1)
        self.assertEqual(run.kernel_slice(kpart(5, [whole], nonce=N), 5, N)[1], [whole])
        for line in (whole + "y", whole + "yz" * 40):
            with self.subTest(length=len(line)), self.assertRaisesRegex(RuntimeError, "split"):
                run.kernel_slice(kpart(5, [line], nonce=N), 5, N)
        # A syslog console copy is longer than its record; it is not a printf record.
        copy = "Oct 20 06:00:45 openprospero kernel: " + whole
        self.assertEqual(run.kernel_slice(kpart(5, [copy], nonce=N), 5, N)[1], [copy])

    def test_printf_buffer_size_matches_the_kernel_config(self):
        conf = Path(run.REPO, "kernel", "conf", "OPENPROSPERO").read_text()
        self.assertEqual(re.findall(r"^options\s+PRINTF_BUFR_SIZE=(\d+)", conf, re.M),
                         [str(run.PRINTF_BUFR_SIZE)])
        self.assertRegex(conf, r"(?m)^nooptions\s+PRINTF_BUFR_SIZE")
        # The longest checked sce record today (wrong libkernel identity, PID 1234) fits whole.
        record = ("sce: pid 1234 (exec_errno_native): dynlib: refused "
                  "/system/common/lib/libkernel.sprx: exec libkernel has the wrong module identity")
        self.assertGreater(len(record), 126)
        self.assertLess(len(record), run.PRINTF_BUFR_SIZE - 2)


class Transport(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory(prefix="orbis-run-")
        self.path = os.path.join(self.dir.name, "results.log")

        self.channels = []

    def tearDown(self):
        for ch in self.channels:
            ch.close()
        self.dir.cleanup()

    def channel(self, console):
        self.channels.append(smoke.Channel(self.path, console))
        return self.channels[-1]

    def runner(self, *replies, end=True):
        console = NoisyConsole(self.path, *replies, end=end)
        return run.Run(console, self.channel(console)), console

    def test_results_come_from_the_channel_and_console_noise_is_ignored(self):
        name = "Sony sysctl read contract"
        r, console = self.runner(f"ok   {name}\nsony-rc=0\n", "rc=1\n")
        out = r.sh("./sysctl_sony; echo sony-rc=$?", timeout=5)
        r.image("sysctl_sony.c", out)
        self.assertEqual(out, f"ok   {name}\nsony-rc=0\n")
        self.assertEqual(r.passed, {("sysctl_sony.c", name)})
        self.assertNotIn("forged", out)
        self.assertEqual(r.sh("./x; echo rc=$?", timeout=5), "rc=1\n")
        self.assertIn(b"ok   forged", console.buf)  # the noise was there all along

    def test_interleaved_console_line_cannot_pass_and_does_not_reach_results(self):
        # The op-57b failure: a timestamped warning interrupts a guest line on the console.
        name = "Sony sysctl read contract"
        warning = ("Oct 20 06:00:45 openprospero kernel: sce: pid 1497 "
                   "(sysctl_sony): unsupported sysctl: kern.proc.ptc: value not measured")
        recorder = run.Run(None)
        recorder.image("sysctl_sony.c", f"ok   {name}{warning}\n\nsony-rc=0\n")
        self.assertNotIn(("sysctl_sony.c", name), recorder.passed)
        self.assertEqual(run.dynlib_checks(
            "Oct 20 01:26:19 openprospero kernel: sce: pid 14[1498 dynlib_test] dynlib: ok   594"
            " of a module98 (dynlib_test) with a PT_LOAD not on a 16 KiB page fails ENOEXEC\n",
            "dynlib_test"), [])
        # The console carries that corruption; the channel's frame does not.
        r, console = self.runner(f"ok   {name}\nsony-rc=0\n")
        console.buf += f"ok   {name}{warning}\r\n".encode()
        out = r.sh("./sysctl_sony; echo sony-rc=$?", timeout=5)
        r.image("sysctl_sony.c", out)
        self.assertIn(("sysctl_sony.c", name), r.passed)
        self.assertNotIn("kernel:", out)

    def test_missing_end_delimiter_fails(self):
        r, _ = self.runner("ok   everything\nrc=0\n", end=False)
        start = time.monotonic()
        with self.assertRaises(TimeoutError):
            r.sh("./image; echo rc=$?", timeout=0.3)
        self.assertLess(time.monotonic() - start, 3)

    def test_panic_on_the_console_ends_the_wait(self):
        r, console = self.runner("rc=0\n", end=False)
        console.buf += b"\r\npanic: page fault\r\n"
        with self.assertRaisesRegex(RuntimeError, "panic"):
            r.sh("./image; echo rc=$?", timeout=30)

    def test_panic_already_on_the_console_beats_a_ready_result(self):
        r, console = self.runner("rc=0\n")
        console.buf += b"\r\npanic: page fault\r\n"
        with self.assertRaisesRegex(RuntimeError, "panic"):
            r.sh("./image; echo rc=$?", timeout=30)

    def test_panic_after_a_partial_console_line_beats_a_ready_result(self):
        # stable/15 vpanic() prints no leading newline; /dev/console writes bypass cnputs_mtx.
        for text in (b"\r\npartial diagnosticpanic: fault\r\n",
                     b"\r\nsce: pid 7Fatal trap 12: page fault while in kernel mode\r\n"):
            with self.subTest(text=text):
                r, console = self.runner("rc=0\n")
                console.buf += text
                with self.assertRaisesRegex(RuntimeError, "panic"):
                    r.sh("./image; echo rc=$?", timeout=30)

    def test_shutdown_is_watched_until_qemu_exits(self):
        with io.BytesIO() as log:
            console = run.Console([sys.executable, "-c",
                                   "import sys, time; print('Uptime: 1s', flush=True);"
                                   " time.sleep(0.3); sys.stdout.write('late panic: final\\n')"],
                                  log)
            ch = self.channel(console)
            try:
                console.expect("Uptime", 5)
                console.wait_exit(10)
                self.assertEqual(console.p.returncode, 0)
                with self.assertRaisesRegex(RuntimeError, "panic"):
                    ch.check_panic()
            finally:
                console.quit(timeout=1)
        with io.BytesIO() as log:
            console = run.Console([sys.executable, "-c", "import time; time.sleep(30)"], log)
            try:
                with self.assertRaisesRegex(TimeoutError, "QEMU exit"):
                    console.wait_exit(0.2)
            finally:
                console.quit(timeout=0.1)

    def test_shutdown_requires_clean_qemu_exit(self):
        for code in ("import sys; sys.exit(7)",
                     "import os, signal; os.kill(os.getpid(), signal.SIGKILL)"):
            with self.subTest(code=code), io.BytesIO() as log:
                console = run.Console([sys.executable, "-c", code], log)
                try:
                    with self.assertRaisesRegex(RuntimeError, "QEMU exited with status"):
                        console.wait_exit(10)
                finally:
                    console.quit(timeout=1)

    def test_panic_during_shutdown_is_seen(self):
        r, console = self.runner()
        r.ch.check_panic()
        console.buf += b"Waiting (max 60 seconds) for system process\r\npanic: x\r\nUptime: 1s"
        with self.assertRaisesRegex(RuntimeError, "panic"):
            r.ch.check_panic()

    def test_kernel_step_reads_its_own_slice_and_feeds_klog(self):
        lines = ["[42 hello601] <118>run.begin hello601", "[42 hello601] <118>sce.example",
                 "[42 hello601] <118>run.end hello601", "[43 dynlib_test] dynlib: ok   current",
                 "sce: pid 42 (hello601): unsupported mmap: prot 0x41 flags 0x1002"]
        r, console = self.runner("rc=0\n" + kpart(0, lines), "rc=1\n" + kpart(1, []))
        first = r.sh("./hello601; echo rc=$?", kernel=True, timeout=5)
        self.assertEqual(run.rc_of(first), {"rc": 0})
        self.assertTrue(run.klog_in(first, "<118>run.end hello601"))
        self.assertTrue(run.kernel_in(first, "unsupported mmap: prot 0x41 flags 0x1002"))
        self.assertEqual(run.dynlib_checks(first, "dynlib_test"), ["current"])
        self.assertNotIn("dmesg-rc", first)
        self.assertEqual(run.klog.text_of(run.klog.cut(r.klog_lines, "hello601")),
                         ["<118>run.begin hello601", "<118>sce.example", "<118>run.end hello601"])
        sent = console.sent[0]
        kb, ke = f"F3-{r.nonce}-KERNEL-0-BEGIN", f"F3-{r.nonce}-KERNEL-0-END"
        self.assertLess(sent.index(f"{kb} > /dev/console"), sent.index("./hello601"))
        self.assertLess(sent.index("./hello601"), sent.index(f"{ke} > /dev/console"))
        self.assertIn("dmesg -a > /tmp/f3-dmesg; echo dmesg-rc=$?", sent)
        # Both counts come from the whole snapshot, before sed cuts at the first END.
        self.assertLess(sent.index(f"grep -c '^{kb}$' /tmp/f3-dmesg"), sent.index("sed -n"))
        self.assertLess(sent.index(f"grep -c '^{ke}$' /tmp/f3-dmesg"), sent.index("sed -n"))
        self.assertIn(f"dmesg -a | grep -c '^{kb}$'", sent)
        # The console's own copy of a klog line never counts.
        second = r.sh("./hello601; echo rc=$?", kernel=True, timeout=5)
        self.assertFalse(run.klog_in(second, "<118>run.end hello601"))
        self.assertEqual(len(r.klog_lines), 4)

    def test_kernel_step_with_lost_boundary_fails_and_feeds_nothing(self):
        r, _ = self.runner("rc=0\n" + kpart(0, ["[1 a] <118>run.end a"], recheck=0))
        with self.assertRaises(RuntimeError):
            r.sh("./a; echo rc=$?", kernel=True, timeout=5)
        self.assertEqual(r.klog_lines, [])

    def test_real_shell_keeps_state_between_steps(self):
        # A host shell stands in for the session shell; its output is the channel file.
        with open(self.path, "wb") as out:
            shell = subprocess.Popen(["/bin/sh"], stdin=subprocess.PIPE, stdout=out,
                                     stderr=subprocess.STDOUT)
        console = Mock()
        console.buf = NoisyConsole.NOISE.encode()
        console.pump.side_effect = lambda timeout, what="": time.sleep(min(timeout, 0.01)) or False
        # A pipe has no tty line discipline: translate enter, no UART pacing.
        console.send.side_effect = lambda text, timeout=60: (
            shell.stdin.write(text.replace("\r", "\n").encode()), shell.stdin.flush())
        try:
            r = run.Run(console, self.channel(console))
            first = r.sh(f"cd {shlex.quote(self.dir.name)}; f3_value=kept; false; echo rc=$?;"
                         " echo first-pid=$$; echo 'ok   from-shell'", timeout=5)
            second = r.sh('echo state=$f3_value; echo cwd="$PWD"; echo second-pid=$$', timeout=5)
            self.assertEqual(run.rc_of(first), {"rc": 1, "first-pid": shell.pid})
            self.assertTrue(run.line_in(first, "ok   from-shell"))
            self.assertFalse(run.line_in(first, "ok   forged"))
            v = run.result_of(second)
            self.assertEqual(os.path.realpath(v.pop("cwd")), os.path.realpath(self.dir.name))
            self.assertEqual(v, {"state": "kept", "second-pid": str(shell.pid)})
        finally:
            shell.stdin.close()
            shell.wait(timeout=5)

    def test_session_start_waits_for_the_shell_before_typing(self):
        console = Mock()
        console.buf = b""
        console.pump.side_effect = lambda timeout, what="": time.sleep(min(timeout, 0.01)) or False
        ch = self.channel(console)
        typed = []

        def send(text, timeout=60):
            typed.append(text)
            with open(self.path, "ab") as f:
                f.write(chan("resizewin: timeout\nroot@openprospero:~ # " if len(typed) == 1
                             else "\n" + re.search(r"F3-[0-9a-f]{16}-READY", text)[0] + "\n"))

        console.send.side_effect = send
        r = run.Run(console, ch)
        r.start_session()
        self.assertIn("script -q /dev/null -sh > /dev/cuau1", typed[0])
        self.assertLess(typed[1].index("set +o emacs +o vi"), typed[1].index("stty -echo"))
        self.assertIn(f"F3-{r.nonce}-READY", typed[1])


class ConsoleWrites(unittest.TestCase):
    def test_full_pipe_bounds_send_and_quit_with_direct_kill(self):
        # A host child that never reads stdin, not QEMU. Fill its real pipe to
        # reproduce a wedged transport; teardown must not depend on C-a x arriving.
        with io.BytesIO() as log:
            console = run.Console([sys.executable, "-c",
                                   "import signal; print('READY', flush=True); signal.pause()"], log)
            try:
                console.expect("READY", 5)
                self.assertFalse(os.get_blocking(console.p.stdin.fileno()))
                while True:
                    try:
                        os.write(console.p.stdin.fileno(), b"x" * 65536)
                    except BlockingIOError:
                        break
                start = time.monotonic()
                with self.assertRaisesRegex(TimeoutError, "write deadline"):
                    console.send("x", timeout=0.05)
                console.quit(timeout=0.05)
                self.assertLess(time.monotonic() - start, 2)
                self.assertLess(console.p.returncode, 0)
                self.assertTrue(console.p.stdin.closed)
                self.assertTrue(console.p.stdout.closed)
            finally:
                if console.p.poll() is None:
                    console.p.kill()
                    console.p.wait(timeout=5)
                console.p.stdin.close()
                console.p.stdout.close()

    def test_uart_pacing_uses_the_write_budget(self):
        console = run.Console.__new__(run.Console)
        console.p = Mock()
        console.p.stdin.fileno.return_value = 7
        now = [0.0]

        def sleep(seconds):
            now[0] += seconds

        with patch.object(smoke.time, "monotonic", side_effect=lambda: now[0]), \
                patch.object(smoke.time, "sleep", side_effect=sleep), \
                patch.object(smoke.select, "select", return_value=([], [7], [])), \
                patch.object(smoke.os, "write", return_value=1) as write:
            with self.assertRaises(TimeoutError):
                console.send("long command", timeout=0.025)
        self.assertEqual(write.call_count, 3)
        self.assertAlmostEqual(now[0], 0.025)

    def test_quit_kills_and_reaps_if_monitor_is_ignored_or_pipe_is_broken(self):
        for error in (None, BrokenPipeError("closed")):
            with self.subTest(error=error):
                console = run.Console.__new__(run.Console)
                console.p = Mock()
                console.send = Mock(side_effect=error)
                console.p.wait.side_effect = ([subprocess.TimeoutExpired("host child", 0.05), 0]
                                              if error is None else [0])
                console.quit(timeout=0.05)
                console.send.assert_called_once_with("\x01x", timeout=0.05)
                console.p.kill.assert_called_once()
                self.assertEqual(console.p.wait.call_args.kwargs, {"timeout": 1})
                console.p.stdin.close.assert_called_once()
                console.p.stdout.close.assert_called_once()


class Results(unittest.TestCase):
    def test_static_exec_checks_require_native_collisions_and_tls_caller_survival(self):
        complete = ("static-orbis: Orbis sysvec, raw 610, procparam, empty dynlib, stack and TLS PASS\n"
                    "static-orbis-rc=0\n")
        complete += "static-native: FreeBSD sysvec, stack and TLS PASS\n" * 3
        complete += "static-native-jail-rc=0\nstatic-native-rc=0\nstatic-marked-native-rc=0\n"
        for kind in ("static", "dynamic"):
            for context in ("host", "sony", "other"):
                complete += ("native-collision: FreeBSD sysvec PASS\n"
                             f"collision-{kind}-{context}-rc=0\n")
        complete += "self-refused=32 ENOEXEC, own vmmap unchanged, no Sony data, in-use unchanged\n"
        complete += "static-alignment-rc=0\nstatic-size-rc=0\nstatic-duplicate-rc=0\n"
        cases = [complete, complete.replace("raw 610", "wrong ABI"),
                 complete.replace("static-native-rc=0", "static-native-rc=1"),
                 complete.replace("32 ENOEXEC", "wrong refusal"),
                 complete.replace("static-marked-native-rc=0", "static-marked-native-rc=1"),
                 complete.replace("collision-dynamic-host-rc=0", "collision-dynamic-host-rc=1")]
        for i, output in enumerate(cases):
            runner = run.Run(None, selected={"static-exec"})
            with patch.object(runner, "sh", return_value=output), \
                    contextlib.redirect_stdout(io.StringIO()):
                run.guest_checks(runner, {})
            self.assertEqual(len(runner.results), 7)
            self.assertEqual(all(ok for _, ok, _ in runner.results), i == 0)

    def test_dynlib_guest_checks_pass_with_successful_outputs_from_each_command(self):
        path = Path(run.HERE, "dynlib/main.c")
        names = sorted(run.contracts.check_names(str(path), path.read_text()))
        dyn_out = "".join(f"[123 dynlib_test] dynlib: ok   {name}\n" for name in names)
        dyn_out += "self-entry: libkernel before 599\nrc=0\n"
        text_refusal = ("sce: pid 123 (dynlib_test): unsupported dynlib: testmod: "
                        "relocation at 0x100 outside its writable segments\n")
        dyn_out += text_refusal
        profile_out = ("kernel-profile: title libkernel\n"
                       + "kernel-profile: system libkernel_sys\n" * 2 + "profile-rc=0\n")
        fatal = "self-fatal=16 SIGABRT, no sce_dynlib leak, native parent alive\n"
        missing = fatal + "imgact_sce: exec libkernel cannot be loaded (error 2)\n"

        def refused(path, reason):
            return fatal + "".join(
                f"self-fatal-child={pid}\n"
                f"sce: pid {pid} (exec_errno_native): dynlib: refused {path}: {reason}\n"
                for pid in range(100, 116))

        from dynlib_oracle import nid as run_nid
        replies = [
            ("echo dynlib-fixtures-rc=$?", "dynlib-fixtures-rc=0\n"),
            ("./dynlib_test m2 self", dyn_out),
            ("echo profile-rc=$?", profile_out),
            ("./priv_needed_test", "priv-rc=0\n"
             "priv-needed: common libkernel resolved private bootdep\n"),
            ("echo unresolved-rc=$?", "unresolved-rc=0\n"
             "unresolved-result=observe exit 0, two SIGBUS, native parent alive, no sce_dynlib leak\n"
             + ("unresolved: 599 success, both JMPREL slots at PLT continuation\n"
                "unresolved: wrapper PLT bindings match real exports\n"
                "unresolved: later 594 binds old imports; unload restores resolver\n"
                "unresolved: strong DATA and weak imports still refused ENOENT\n") * 3 +
             "dynlib lazy-miss testmod testmod " + run_nid("m2_missing_first") + " pid 123 comm unresolved_test\n" +
             "dynlib lazy-miss testmod testmod " + run_nid("m2_missing_second") + " pid 124 comm unresolved_test\n"),
            ("echo absfunc-rc=$?", "absfunc-rc=0\n"
             "unresolved-result=observe exit 0, two SIGBUS, native parent alive, no sce_dynlib leak\n"
             "absfunc: main reached, provider absent, R64/GLOB_DAT/addend slots pending\n"
             "absfunc: explicit provider arrival binds executable and already-loaded module\n"
             "absfunc: copying fork inherits pending slots; child arrival/reset leaves parent pending\n"
             "absfunc: packed unaligned R64 binds with provider present and on arrival\n"
             "absfunc: unload resets all function address slots to diagnostic thunks\n"
             "absfunc: reload rebinds R64 with addend and GLOB_DAT without addend\n"
             "absfunc: STT_OBJECT eagerly discovers provider and prevents live-data unload\n" +
             "dynlib lazy-miss abs-provider abs-provider " + run_nid("absfunc_target") + " pid 125 comm absfunc_test\n" +
             "dynlib lazy-miss abs-provider abs-provider " + run_nid("absfunc_target") + " pid 126 comm absfunc_test\n"),
            ("./needed_test", "needed-rc=0\n"
             "needed: provider absent at main, import unresolved\n"
             "needed: module with 89 DT_NEEDED filenames loads and unloads\n"
             "needed: absent DATA provider refused and rolled back\n"
             "needed: unload resets executable PLT to resolver\n"
             "needed: explicit provider load binds existing executable PLT\n"
             "needed: initially resolved RELA JMP_SLOT resets and rebinds replacement provider\n"
             "needed: absent sibling library logs unresolved-data and rolls back\n"
             "needed: same-module sibling libraries resolve R64 and JUMP_SLOT; DATA pins both\n"
             "sce: pid 123 (needed_test): unsupported unresolved-data: sibling-import: AAAAAAAAAAA#C#B relocation type 1\n"
             "needed: DATA provider eagerly loaded; live DATA prevents unload\n"
             "needed: DATA alias found after unreadable and malformed unrelated candidates\n"
             "needed: explicit unreadable provider fails EACCES\n"
             "sce: pid 123: dynlib: eager by data import: unresolved needs op-absent\n"),
            ("./dynlib_test.self m2 self", dyn_out.replace("dynlib_test]", "dynlib_test.self]")
             .replace("rc=0\n", "wrapped-dynlib-rc=0\n")),
            ("echo root-probe-rc=$?", "outside-probe-rc=0\nroot-probe-rc=42\n"
             "self-entry: confined libkernel root probe\n"),
            ("echo root-escape-rc=$?", missing + "root-escape-rc=0\n"),
            ("echo missing-libkernel-rc=$?", missing + "missing-libkernel-rc=0\n"),
            ("cp -f syscalls", refused("/system/common/lib/libkernel.sprx", "not a Sony module")
             + "invalid-libkernel-rc=0\nimgact_sce: exec libkernel cannot be loaded (error 8)\n"),
            ("cp -f dynlib/testmod.prx", refused("/system/common/lib/libkernel.sprx",
             "exec libkernel has the wrong module identity")
             + "invalid-libkernel-rc=0\nimgact_sce: exec libkernel cannot be loaded (error 8)\n"),
            ("echo mapped-exec-rc=$?", refused("/app/fail-after-exec",
             "a table outside PT_SCE_DYNLIBDATA")
             + "mapped-exec-rc=0\nreset-root-libkernel-rc=0\nstage-malformed-exec-rc=0\n"),
            ("echo partial-reloc-rc=$?", "partial-reloc-rc=0\nrestore-failure-probe-rc=0\n"
             "partial-before=12\npartial-after=12\n"
             "self-entry: partial relocation, 32 persistent ENOEXEC, slot/list/refs unchanged\n"),
            ("/root/orbis/crash", "rc=139\ncore-type-rc=0\ncore-machine-rc=0\n"),
            ("kill %1; wait", ""),
            ("echo noexec-unmount-rc=$?", "noexec-unmount-rc=0\n"),
        ]
        for missing in (None, "text", "sibling"):
            with self.subTest(missing=missing):
                outputs = iter(replies)

                def sh(command, *args, **kwargs):
                    expected, output = next(outputs)
                    self.assertIn(expected, command)
                    if expected in ("./dynlib_test m2 self", "./needed_test"):
                        self.assertIn("sleep 1", command)
                        self.assertTrue(kwargs.get("kernel"))
                    if missing == "text" and expected == "./dynlib_test m2 self":
                        output = output.replace(text_refusal, "")
                    if missing == "sibling" and expected == "./needed_test":
                        output = output.replace("(needed_test): unsupported unresolved-data:",
                                                "(unrelated): unsupported unresolved-data:")
                    return output

                runner = run.Run(None, selected={"dynlib"})
                with patch.object(runner, "sh", side_effect=sh) as shell, \
                        contextlib.redirect_stdout(io.StringIO()):
                    run.guest_checks(runner, {})
                self.assertEqual(shell.call_count, len(replies))
                self.assertTrue(runner.results)
                failed = [name for name, ok, _ in runner.results if not ok]
                expected_failures = {None: [],
                    "text": ["dynlib hardening: the refused text relocation is logged"],
                    "sibling": ["T2 sibling library absent: unresolved-data R64 diagnostic"]}
                self.assertEqual(failed, expected_failures[missing])
                shadow = next(result for result in runner.results
                              if result[0] == "M2 DT_NEEDED: common shadows a different priv copy")
                self.assertEqual(shadow[2], dyn_out if missing != "text" else
                                 dyn_out.replace(text_refusal, ""))

    def test_data_refusal_counts_emissions_without_syslog_mirrors(self):
        raw = "sce: pid 2494: dynlib: eager by data import: unresolved needs op-absent\n"
        mirror = "Oct 22 17:45:58 openprospero kernel: " + raw
        name = "T2 DATA refusal supplies eager-learning evidence"
        for log, expected in ((raw, True), (raw + mirror, True),
                              (raw * 2, False), (raw * 2 + mirror, False),
                              (mirror, False), ("", False)):
            with self.subTest(log=log):
                runner = run.Run(None, selected={"dynlib"})
                with patch.object(runner, "sh", side_effect=lambda cmd, *args, **kwargs:
                                  log if "./needed_test" in cmd else ""), \
                        contextlib.redirect_stdout(io.StringIO()):
                    run.guest_checks(runner, {})
                self.assertEqual([ok for label, ok, _ in runner.results if label == name],
                                 [expected])

    def test_namedobj_expected_markers_match_guest_checks(self):
        source = Path(run.HERE, "images/namedobj.c").read_text()
        names = re.findall(r'^\s*check\([^;]*,\s*"([^"]+)"\);', source, re.M)
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(set(names), run.NAMEDOBJ_CHECKS)

    def test_namedobj_requires_every_marker_in_each_run(self):
        markers = sorted(run.NAMEDOBJ_CHECKS)
        complete = "".join(f"ok   {name}\n" for name in markers) + "rc=0\n"
        self.assertTrue(run.namedobj_image_ok(complete))
        self.assertFalse(run.namedobj_image_ok("rc=0\n"))
        self.assertFalse(run.namedobj_image_ok(complete.replace("rc=0\n", "rc=1\n")))
        self.assertFalse(run.namedobj_image_ok(complete.replace("rc=0\n", "")))
        self.assertFalse(run.namedobj_image_ok(complete + "FAIL unexpected\n"))
        recorder = run.Run(None)
        recorder.image("tests/orbis/images/namedobj.c", complete)
        for name in markers:
            with self.subTest(missing=name):
                partial = complete.replace(f"ok   {name}\n", "")
                # A complete earlier run, echoed commands and duplicate markers cannot fill a gap.
                recorder.image("tests/orbis/images/namedobj.c", partial)
                self.assertFalse(run.namedobj_image_ok(partial))
                self.assertFalse(run.namedobj_image_ok(partial + f"root@guest # echo ok   {name}\n"))
                other = next(marker for marker in markers if marker != name)
                self.assertFalse(run.namedobj_image_ok(partial + f"ok   {other}\n"))

    def test_mmap_requires_every_guest_check(self):
        names = set()
        for name in ("mmap_bits.c", "mmap_bits_native.c"):
            path = Path(run.HERE, "images", name)
            names.update(run.contracts.check_names(str(path), path.read_text()))
        complete = "".join(f"ok   {name}\n" for name in names) + "mmap-rc=0\nnative-mmap-rc=0\n"
        self.assertTrue(run.mmap_bits_ok(complete))
        self.assertFalse(run.mmap_bits_ok("mmap-rc=0\nnative-mmap-rc=0\n"))
        for name in names:
            with self.subTest(missing=name):
                self.assertFalse(run.mmap_bits_ok(complete.replace(f"ok   {name}\n", "")))
        self.assertFalse(run.mmap_bits_ok(complete.replace("native-mmap-rc=0", "native-mmap-rc=1")))
        self.assertFalse(run.mmap_bits_ok(complete + "FAIL extra\n"))

    def test_dmem_requires_every_anchor_and_exit_code_in_each_invocation(self):
        for name, status in (("dmem.c", "dmem-rc"), ("dmem_gpu.c", "gpu-dmem-rc"),
                             ("dmem_native.c", "native-dmem-rc"),
                             ("dmem_driver.c", "isolation-rc")):
            path = Path(run.HERE, "images", name)
            names = set(run.contracts.check_names(str(path), path.read_text()))
            complete = "".join(f"ok   {marker}\n" for marker in names) + f"{status}=0\n"
            with self.subTest(image=name):
                self.assertTrue(run.dmem_ok(complete, name, status))
                for line in complete.splitlines():
                    self.assertFalse(run.dmem_ok(complete.replace(line+"\n", ""), name, status))
                self.assertFalse(run.dmem_ok(complete.replace(f"{status}=0", f"{status}=124"), name, status))
                self.assertFalse(run.dmem_ok(complete+"FAIL extra\n", name, status))

    def test_gpu_only_dmem_fault_requires_successful_mapping_marker_and_signal(self):
        for access in ("read", "write"):
            marker = f"dmem-gpu: CPU {access} probe armed\n"
            for status in (138, 139):
                self.assertTrue(run.dmem_gpu_fault_ok(marker + f"gpu-fault-rc={status}\n", access))
                self.assertFalse(run.dmem_gpu_fault_ok(f"gpu-fault-rc={status}\n", access))
            for status in (0, 1, 3, 124):
                self.assertFalse(run.dmem_gpu_fault_ok(marker + f"gpu-fault-rc={status}\n", access))

    def test_dmem_shell_lifetimes_fail_independently_and_require_no_leak(self):
        class Recorder:
            def __init__(self, bad=None):
                self.bad, self.commands, self.results = bad, [], []

            def sh(self, cmd, **kwargs):
                self.commands.append(cmd)
                step = len(self.commands)
                if "vmstat" in cmd:
                    return "leak=13\n" if self.bad == step else "leak=12\n"
                if "gpu-fault-rc" in cmd:
                    access = "read" if "read'" in cmd else "write"
                    marker = "" if self.bad == step else f"dmem-gpu: CPU {access} probe armed\n"
                    return marker + "gpu-fault-rc=139\n"
                image, status = (("dmem_gpu.c", "gpu-dmem-rc") if "./dmem_gpu;" in cmd else
                                 ("dmem.c", "dmem-system-rc") if "dmem-system-rc" in cmd else
                                 ("dmem.c", "dmem-rc") if "./dmem;" in cmd else
                                 ("dmem_native.c", "native-dmem-rc") if "./dmem_native;" in cmd else
                                 ("dmem_driver.c", "isolation-rc"))
                path = Path(run.HERE, "images", image)
                names = sorted(run.contracts.check_names(str(path), path.read_text()))
                if self.bad == step:
                    names.pop()  # a preceding invocation must not fill this gap
                return "".join(f"ok   {name}\n" for name in names) + f"{status}=0\n"

            def image(self, *args): pass
            def check(self, name, ok, detail): self.results.append((name, ok))

        good = Recorder()
        run.check_dmem(good)
        self.assertIn("./dmem_gpu;", good.commands[1])
        self.assertEqual(good.commands[4:8], [f"{run.J} ./dmem; echo dmem-rc=$?"] * 4)
        self.assertIn("./dmem_native;", good.commands[8])
        self.assertFalse(good.commands[8].startswith("jexec"))  # native stays in prison0
        self.assertTrue(good.commands[9].startswith(run.J))  # drives Sony images: in the jail
        self.assertIn("./dmem_driver;", good.commands[9])
        self.assertIn('"$s" system', good.commands[10])
        self.assertIn('[ -L "$s" ]', good.commands[10])
        self.assertTrue(all(ok for _, ok in good.results))
        for step in range(2,13):
            with self.subTest(step=step):
                bad = Recorder(step)
                run.check_dmem(bad)
                self.assertFalse(bad.results[-1][1])

    def test_status_requires_own_line(self):
        echo = 'root@guest # echo rc=0; echo leak=12; echo reloc-log=1\n'
        self.assertEqual(run.rc_of(echo), {})
        self.assertEqual(run.rc_of(echo + 'rc=126\nleak=0\n'), {'rc': 126, 'leak': 0})
        self.assertEqual(run.rc_of('rc=01 trailing\nleak=\n'), {})

    def test_mname_requires_every_guest_check_and_both_exit_codes(self):
        names = set()
        for name in ("mname.c", "mname_native.c"):
            path = Path(run.HERE, "images", name)
            names.update(run.contracts.check_names(str(path), path.read_text()))
        self.assertGreater(len(names), 10)
        complete = "".join(f"ok   {name}\n" for name in names) + "mname-rc=0\nnative-mname-rc=0\n"
        self.assertTrue(run.mname_ok(complete))
        self.assertFalse(run.mname_ok("mname-rc=0\nnative-mname-rc=0\n"))
        for line in complete.splitlines():
            self.assertFalse(run.mname_ok(complete.replace(line+"\n", "")))
        self.assertFalse(run.mname_ok(complete.replace("native-mname-rc=0", "native-mname-rc=1")))
        self.assertFalse(run.mname_ok(complete+"FAIL extra\n"))

    def test_text_result_requires_own_line(self):
        self.assertEqual(run.result_of('root@guest # echo self-fatal=success\n'), {})
        self.assertEqual(run.result_of('self-fatal=success\n'), {'self-fatal': 'success'})

    def test_program_and_trace_lines_exclude_echo(self):
        text = '[123 dynlib_test] dynlib: ok   check'
        self.assertEqual(run.dynlib_checks('root@guest # echo ' + text, 'dynlib_test'), [])
        self.assertEqual(run.dynlib_checks(text + '\n', 'dynlib_test'), ['check'])
        self.assertFalse(run.klog_in('root@guest # echo [123 main] <118>run.end hello',
                                     '<118>run.end hello'))
        self.assertTrue(run.klog_in('[123 main] <118>run.end hello\n', '<118>run.end hello'))
        self.assertFalse(run.line_in('root@guest # echo DT partial 599 = -1 errno 8',
                                    'DT partial 599 = -1 errno 8'))

    def test_refusals_belong_to_every_current_child(self):
        path, why = '/app/fail-after-exec', 'a table outside PT_SCE_DYNLIBDATA'
        children = ''.join(f'self-fatal-child={pid}\n' for pid in range(100, 116))
        summary = 'self-fatal=16 SIGABRT, no sce_dynlib leak, native parent alive\n'
        reasons = [f'sce: pid {pid} (exec_errno_native): dynlib: refused {path}: {why}\n'
                   for pid in range(100, 116)]
        out = children + summary + ''.join(reasons)
        self.assertTrue(run.fatal_refused(out, path, why))
        self.assertFalse(run.fatal_refused(out, 'dynlib/fail-after-exec', why))
        self.assertFalse(run.fatal_refused(children + summary + ''.join(reasons[:-1]), path, why))
        self.assertFalse(run.fatal_refused(out.replace('self-fatal-child=115',
                                                       'self-fatal-child=99'), path, why))
        self.assertFalse(run.fatal_refused(children + summary + 'root@guest # echo '
                                          + reasons[0], path, why))
        self.assertTrue(run.fatal_refused(children + summary + ''.join(
            'Oct 19 19:43:54 guest kernel: ' + line for line in reasons), path, why))

    def test_kernel_reason_excludes_command_echo(self):
        reason = 'sce: pid 42 (sh): dynlib: refused ELF: entry is outside the text segment'
        self.assertEqual(run.refusal_pids('root@guest # echo ' + reason, 'ELF',
                                         'entry is outside the text segment'), set())
        self.assertEqual(run.refusal_pids(reason + '\n', 'ELF',
                                         'entry is outside the text segment'), {'42'})
        self.assertEqual(run.refusal_pids('root@guest # echo Oct 19 19:43:54 guest kernel: '
                                         + reason, 'ELF', 'entry is outside the text segment'), set())
        self.assertFalse(run.kernel_in('root@guest # echo sce: pid 42 (sh): unsupported mmap',
                                       'unsupported mmap'))


class SonyPlan(unittest.TestCase):
    def test_xlate_checks_persist_pass_and_fail_details_privately(self):
        with tempfile.TemporaryDirectory() as out:
            runner = run.Run(None)
            runner.out = out
            runner.group('xlate')
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                runner.check('accepted stop', True, 'T0 common prefix 6/9; exec→exit=42 ns',
                             private_detail='full accepted detail; join normalization: measured')
                runner.check('differential', True, 'T0 common prefix 9/9; exec→marker=12 ns',
                             private_detail='full differential timings; join normalization: measured')
                runner.check('failed differential', False, 'return mmap ok; records 8/9',
                             private_detail='private address 0x76543210abcd')
            path = Path(out, 'xlate-checks.log')
            saved = path.read_text()
            for detail in ('full accepted detail', 'full differential timings', 'join normalization',
                           'private address 0x76543210abcd'):
                self.assertIn(detail, saved)
            public = output.getvalue()
            self.assertIn('T0 common prefix 6/9', public)
            self.assertIn('exec→marker=12 ns', public)
            self.assertIn(str(path), public)
            self.assertNotIn('0x76543210abcd', public)
            self.assertEqual(len(public.splitlines()), 3)
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            for _, _, detail in runner.results:
                self.assertNotIn('0x76543210abcd', detail)
            # Own-fixture checks use the same private artifact on both outcomes.
            with contextlib.redirect_stdout(io.StringIO()):
                runner.check('own fixture pass', True, 'bench recorded: native=12 ns/call')
                runner.check('own fixture fail', False, 'fixture mismatch')
            saved = path.read_text()
            self.assertIn('bench recorded: native=12 ns/call', saved)
            self.assertIn('fixture mismatch', saved)

    def test_staged_plan_has_all_sony_checks_and_independent_budgets(self):
        import xlate_trace as xl
        plan = run.make_plan({'title': {'staged': True}}, {'xlate'})
        checks = {name for (source, name), groups in plan.anchors.items() if 'xlate' in groups}
        self.assertTrue({xl.sony_check_name(image) for image in xl.SONY_IMAGES} <= checks)
        commands = [row for row in plan.commands if 'timeout -k 20 1140 sh -c' in row[0]]
        self.assertEqual(len(commands), len(xl.SONY_IMAGES))
        for command, timeout, kernel, group in commands:
            self.assertEqual((timeout, kernel, group), (1260, False, 'xlate'))
            self.assertIn('trap restore EXIT', command)
            self.assertIn('xl_timeout=300', command)

    def test_unstaged_plan_skips_both_sony_checks_without_guest_work(self):
        import xlate_trace as xl
        with patch.object(run.Plan, 'skip', autospec=True) as skipped:
            plan = run.make_plan({'title': {'staged': False}}, {'xlate'})
        self.assertEqual([c.args[1] for c in skipped.call_args_list],
                         [xl.sony_check_name(image) for image in xl.SONY_IMAGES])
        self.assertEqual(len([row for row in plan.commands if row[3] == 'xlate']),
                         2 + sum(not image.endswith('_public') for image in xl.M3_IMAGES))

    def test_xlate_raw_evidence_destination_is_outside_checkout(self):
        # Model sibling source/output trees even when TMPDIR is in the checkout.
        with tempfile.TemporaryDirectory() as tmp:
            checkout, out = Path(tmp, 'checkout'), Path(tmp, 'output')
            checkout.mkdir()
            out.mkdir()
            alias = out / 'checkout-alias'
            alias.symlink_to(checkout, target_is_directory=True)
            with patch.object(run, 'REPO', str(checkout)):
                inside = checkout / 'out/private-xlate'
                for selected in (None, {'setup', 'xlate'}):
                    self.assertFalse(run.xlate_private_output(inside, selected))
                    self.assertTrue(run.xlate_private_output(out, selected))
                    self.assertFalse(run.xlate_private_output(alias / 'evidence', selected))
                self.assertTrue(run.xlate_private_output(inside, {'setup', 'ipmi'}))

    def test_m3_plan_requires_all_cells_and_bounds_every_session(self):
        import xlate_trace as xl
        plan = run.make_plan({'title': {'staged': True}}, {'xlate'})
        names = {name for (source, name), groups in plan.anchors.items() if 'xlate' in groups}
        for image in xl.M3_IMAGES:
            self.assertIn(f'S32 M3t-1: {image} exact-state matrix', names)
            rows = [row for row in plan.commands
                    if f'xl_run {image} native1' in row[0]]
            self.assertEqual(len(rows), 1)
            command, timeout, kernel, group = rows[0]
            self.assertIn(f'timeout -k 20 {xl.m3_budget(image)} sh -c', command)
            self.assertEqual((timeout, kernel, group), (xl.m3_budget(image) + 120, False, 'xlate'))
            for mode in xl.m3_modes(image):
                if xl.m3_skip_reason(image, mode):
                    self.assertNotIn(f'xl_run {image} {mode}', command)
                    self.assertIn(f'XL-M3-NOT-EXERCISED {image} {mode}', command)
                else:
                    self.assertIn(f'xl_run {image} {mode}', command)
        self.assertIn('S32 M3t-1: complete raw/public exact-state matrix', names)

    def test_m3_missing_public_fails_and_raw_evidence_stays_private(self):
        import xlate_trace as xl
        with tempfile.TemporaryDirectory() as out:
            runner = run.Run(None, selected={'xlate'})
            runner.out = out
            secret = 'private own sample 0x76543210abcd'
            def reply(command, *args, **kwargs):
                if command == xl.SMOKE:
                    return 'orbis-xlate smoke: jit ok\nxl-smoke-rc=0'
                return secret if 'm3t1-observer.d' in command else ''
            public = io.StringIO()
            with patch.object(runner, 'sh', side_effect=reply), contextlib.redirect_stdout(public):
                run.guest_checks(runner, {'title': {'staged': False}, 'self': {'refused': {}}})
            m3 = [(name, ok, detail) for name, ok, detail in runner.results if name.startswith('S32 M3t-1:')]
            self.assertEqual(len(m3), len(xl.M3_IMAGES) + 1)
            self.assertTrue(all(not ok for _, ok, _ in m3))
            self.assertFalse(any(name.startswith('S32 M3t-1:') for name, _ in runner.skipped))
            self.assertNotIn('76543210abcd', public.getvalue())
            self.assertIn(secret, Path(out, 'xlate-checks.log').read_text())
            self.assertEqual(Path(out, 'xlate-checks.log').stat().st_mode & 0o777, 0o600)

    def test_m3_plan_collects_async_symbols_from_each_executed_artifact(self):
        plan = run.make_plan({'title': {'staged': True}}, {'xlate'})
        for image in ('xlate_sig_async', 'xlate_sig_async_public'):
            command = next(command for command, _, _, _ in plan.commands
                           if f'xl_run {image} native1' in command)
            # The command is sh -c quoted; inspect its actual shell payload.
            payload = next(word for word in shlex.split(command)
                           if f'nm -n /root/orbis/{image}' in word)
            self.assertIn(f'nm -n /root/orbis/{image} > /tmp/m3-symbols || exit 1', payload)
            self.assertIn(f'XL-M3-SYMBOL {image}', payload)
            self.assertLess(payload.index('nm -n '), payload.index(f'xl_run {image} native1'))

    def test_title_required_covers_xlate_full_and_title_selections(self):
        for selected in (None, {'setup', 'xlate'}, {'title'}, {'xlate', 'title'}):
            self.assertTrue(run.title_required_missing({'title': {'staged': False}}, selected, '1'))
            self.assertFalse(run.title_required_missing({'title': {'staged': True}}, selected, '1'))
            self.assertFalse(run.title_required_missing({'title': {'staged': False}}, selected, None))
        self.assertFalse(run.title_required_missing({'title': {'staged': False}}, {'setup', 'ipmi'}, '1'))


    def test_m2t3_registry_totals_sources_and_modes(self):
        import xlate_trace as xl
        plan = run.make_plan({'title': {'staged': True}}, {'xlate'})
        self.assertEqual(len(xl.SONY_IMAGES), 8)
        self.assertEqual(len(xl.SONY_BINARIES), 6)
        checks = [name for (_, name), groups in plan.anchors.items() if 'xlate' in groups]
        self.assertEqual(sum(not name.startswith('S32 M3t-1:') for name in checks), 56)
        self.assertEqual(len(checks), 56 + len(xl.M3_IMAGES) + 1)
        self.assertEqual(len([row for row in plan.commands if row[3] == 'xlate']),
                         10 + len(xl.M3_IMAGES))
        for binary in xl.SONY_BINARIES:
            self.assertIn('xlate', plan.images[f'tests/orbis/images/{binary}.c'])
        for mode in ('observe', 'forged', 'real'):
            self.assertEqual(xl.SONY_COMMANDS['xlate_lk_lazy_' + mode], ('xlate_lk_lazy', mode))
        for image in xl.SONY_IMAGES:
            subprocess.run(['sh', '-n'], input=xl.xlate_sony(image), text=True, check=True)
        self.assertEqual(set(xl.SONY_VALIDATORS), set(xl.SONY_IMAGES) - set(xl.M2T1_IMAGES))

    def test_runner_uses_real_m2t3_verdicts_and_keeps_each_failure(self):
        # Execute the actual runner/oracles over authored transcript framing.
        # A failed new witness must not be hidden by old green M2t-1 checks.
        from test_xlate_trace import M2t3Trace, SonyTrace
        from test_m3t1_full_gate import PublicGateCoverage
        import xlate_trace as xl
        helper, old = M2t3Trace(), SonyTrace()
        m3_replies = [PublicGateCoverage().capture(image) for image in xl.M3_IMAGES]
        cases = [('valid', None), ('equal-prefix', None), ('missing', 'xlate_lk_time'),
                 ('native-prefix-diff', 'xlate_lk_time'), ('missing-prefixed', 'xlate_lk_lazy_real'),
                 *[('prefix-diff', image) for image in xl.SONY_VALIDATORS],
                 ('wrong-libc', 'xlate_lk_mxcsr'), ('numeric', 'xlate_lk_mxcsr'),
                 ('forged-accepted', 'xlate_lk_lazy_forged'), ('wrong-cpu', 'xlate_lk_cpuid'),
                 *[('exit70', image) for image in xl.SONY_IMAGES if image not in xl.M2T1_IMAGES]]
        for change, failed_image in cases:
            with self.subTest(change=change, image=failed_image), tempfile.TemporaryDirectory() as directory:
                replies = ['orbis-xlate smoke: jit ok\nxl-smoke-rc=0', '']
                for image in xl.SONY_IMAGES:
                    if image in xl.M2T1_IMAGES:
                        transcript = old.out(old.runs(image))
                    else:
                        lazy = image.startswith('xlate_lk_lazy_')
                        rs = helper.lazy_runs(image.removeprefix('xlate_lk_lazy_')) if lazy else helper.runs(image)
                        if change in ('equal-prefix', 'prefix-diff', 'native-prefix-diff', 'missing-prefixed'):
                            for leg in rs.values():
                                helper.prefix_stdout(leg)
                        r = rs[image, 'xlate']
                        if image == failed_image:
                            if change == 'missing':
                                r.stdout = b''
                            elif change in ('wrong-libc', 'numeric'):
                                helper.set_word(r, 6*8 if change == 'wrong-libc' else 19*8, 0)
                            elif change == 'wrong-cpu':
                                r.stdout = helper.record(image, 'native1')
                            elif change == 'forged-accepted':
                                r.events = [(t, s, e, (*f[:2], 0) if e == 'lazy-result' else f)
                                            for t, s, e, f in r.events]
                            elif change == 'exit70':
                                r.status = 70
                            elif change in ('prefix-diff', 'native-prefix-diff'):
                                leg = rs[image, 'native2'] if change == 'native-prefix-diff' else r
                                leg.stdout = b'A' + leg.stdout[1:]
                            elif change == 'missing-prefixed':
                                r.stdout = r.stdout[:len(b'authored module diagnostic\xff\n')]
                        transcript = helper.lazy_out(rs) if lazy else helper.out(rs)
                    replies.append(transcript)
                replies.extend(m3_replies)
                replies.append('')  # shared final-plan cleanup
                runner = run.Run(None, selected={'xlate'})
                runner.out = directory
                with patch.object(runner, 'sh', side_effect=replies), \
                        patch.object(xl, 'verdict', return_value=(True, 'static fixtures covered separately')), \
                        contextlib.redirect_stdout(io.StringIO()):
                    run.guest_checks(runner, {'title': {'staged': True}})
                failures = [name for name, ok, _ in runner.results if not ok]
                expected = [] if failed_image is None else [xl.sony_check_name(failed_image)]
                self.assertEqual(failures, expected)
                # Simplify (owner, 2026-11-08): the public variants' planned compiled-tier
                # omissions are NOT EXERCISED rows of their own, neither passes nor failures.
                deferred = [name for name, _ in runner.deferred]
                for image in xl.M3_IMAGES:
                    if image.endswith('_public'):
                        self.assertTrue(any(name.startswith(f'S32 M3t-1: {image} ')
                                            for name in deferred), image)
                self.assertEqual(sum(not name.startswith('S32 M3t-1:')
                                     for name, _, _ in runner.results), 56)
                self.assertEqual(len(runner.results), 56 + len(xl.M3_IMAGES) + 1)
                saved = Path(directory, 'xlate-checks.log').read_text()
                for image in xl.SONY_IMAGES:
                    self.assertIn(xl.sony_check_name(image), saved)


class M3Simplify(unittest.TestCase):
    PASS = dict(fixture='wait', cell='eintr', tier='native1', status='PASS', reasons=[])
    NE = dict(fixture='wait', cell='eintr', tier='block', status='NOT EXERCISED',
              reasons=['M3 NOT EXERCISED: missing execution witness for this nonfaulting cell'])
    FAIL = dict(fixture='wait', cell='eintr', tier='interpreter', status='FAIL',
                reasons=['M3 exact-state divergence: rip'])

    def test_no_fail_cell_closes_on_pass_cells_and_reports_each_not_exercised_cell(self):
        r = Mock()
        self.assertTrue(run.m3_simplify(r, 'S32 M3t-1: xlate_sig_wait', False, [self.PASS, self.NE]))
        r.defer.assert_called_once_with('S32 M3t-1: xlate_sig_wait wait/eintr block',
                                        self.NE['reasons'][0])
        self.assertTrue(run.m3_simplify(None, None, False, [self.PASS, self.NE]))

    def test_a_fail_cell_or_no_pass_cell_keeps_the_check_red(self):
        for rows in ([self.PASS, self.NE, self.FAIL], [self.NE], []):
            r = Mock()
            self.assertFalse(run.m3_simplify(r, 'S32 M3t-1: x', False, rows))
            r.defer.assert_not_called()
        self.assertTrue(run.m3_simplify(Mock(), 'S32 M3t-1: x', True, [self.PASS]))


if __name__ == '__main__':
    unittest.main()
