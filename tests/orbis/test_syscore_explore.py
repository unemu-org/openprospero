"""S24 defaults to the original mini-syscore boot and keeps direct launch for comparison."""
import argparse
import base64
import gzip
import hashlib
import io
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import syscore_explore as s24

subprocess_run = subprocess.run


class MiniSyscoreLaunch(unittest.TestCase):
    def setUp(self):
        # Launch tests mock Popen. Keep check_output's independent subprocess
        # out of that mock; the capability probe is covered in test_s24_nodraw.
        self.enterContext(patch.object(s24.NoDrawBackend, 'supports_dma_buf_ram', return_value=False))
        self.enterContext(patch.dict(os.environ))
        os.environ.pop('OP_OPGPU_RAM', None)

    def test_guest_iso_builder_matches_each_supported_host(self):
        for platform, binary in (('darwin', 'hdiutil'), ('linux', 'xorriso')):
            with self.subTest(platform=platform), patch.object(s24.sys, 'platform', platform), \
                    patch.object(s24.subprocess, 'run') as command:
                s24.make_guest_iso(Path('/authored/iso'), Path('/authored/guest.iso'))
                self.assertEqual(command.call_args.args[0][0], binary)
                self.assertIn(str(Path('/authored/guest.iso')), command.call_args.args[0])

    def args(self, **kwargs):
        return argparse.Namespace(**dict(dict(launch="direct", prog=None, pre=[]), **kwargs))

    def test_title_runs_default_to_8g_and_keep_explicit_memory(self):
        for options, expected in (({},"4G"),({"title_app":["/app"]},"8G"),
                                  ({"launch_title":"CUSA00001"},"8G")):
            args=self.args(**options)
            self.assertEqual(s24.vm_environment({},args)["MEM"],expected)
            self.assertEqual(s24.vm_environment({"MEM":"12G"},args)["MEM"],"12G")

    def test_direct_explicit_and_mini_without_launch_attribute(self):
        self.assertEqual(s24.launch_config(self.args()),
                         ("direct", "/system/sys/SceSysCore.elf", ()))
        args=self.args()
        del args.launch
        self.assertEqual(s24.launch_config(args),
                         ("mini", "/mini-syscore.elf", ("/mini-syscore.elf", "/SceSysAvControl.elf")))

    def test_cli_defaults_to_mini_and_accepts_explicit_direct(self):
        with tempfile.TemporaryDirectory() as tmp:
            for option, expected in (([], "mini"), (["--launch", "direct"], "direct")):
                argv = ["syscore_explore.py", "--out", tmp, "run", "--label", "test"] + option
                with patch.object(s24.sys, "argv", argv), patch.object(s24, "run", return_value=0) as run:
                    self.assertEqual(s24.main(), 0)
                self.assertEqual(run.call_args.args[0].launch, expected)
                for name in ("observer", "observer_at", "observer_target", "observer_duration"):
                    self.assertIsNone(getattr(run.call_args.args[0], name))

    def test_rectangle_capture_selector_reaches_run_configuration(self):
        argv = ["syscore_explore.py", "run", "--label", "rectangles",
                "--opgpu-draws", "--opgpu-capture-draw-class", "rectangles"]
        with patch.object(s24.sys, "argv", argv), patch.object(s24, "run", return_value=0) as run, patch.object(s24, "nodraw_config", return_value=True):
            self.assertEqual(s24.main(), 0)
        self.assertEqual(run.call_args.args[0].opgpu_capture_draw_class, "rectangles")
        self.assertTrue(run.call_args.args[0].opgpu_draws)

    def test_texture_capture_selector_reaches_run_configuration(self):
        argv = ["syscore_explore.py", "run", "--label", "textures",
                "--opgpu-draws", "--opgpu-capture-draw-class", "textures"]
        with patch.object(s24.sys, "argv", argv), patch.object(s24, "run", return_value=0) as run, patch.object(s24, "nodraw_config", return_value=True):
            self.assertEqual(s24.main(), 0)
        self.assertEqual(run.call_args.args[0].opgpu_capture_draw_class, "textures")
        self.assertTrue(run.call_args.args[0].opgpu_draws)

    def test_delayed_texture_capture_threshold_reaches_backend_configuration(self):
        argv = ["syscore_explore.py", "run", "--label", "setup",
                "--opgpu-draws", "--opgpu-capture-draw-class", "textures",
                "--opgpu-capture-after-submit", "640"]
        with patch.object(s24.sys, "argv", argv), patch.object(s24, "run", return_value=0) as run, patch.object(s24, "nodraw_config", return_value=True):
            self.assertEqual(s24.main(), 0)
        self.assertEqual(run.call_args.args[0].opgpu_capture_after_submit, 640)
        backend = s24.NoDrawBackend("/private/tmp/unused", "/private/tmp/unused/opgpu", "4G",
                                   capture_draw_class="textures", capture_after_submit=640)
        self.assertEqual(backend.capture_after_submit, 640)
        self.assertFalse(s24.nodraw_config(self.args()))
        with self.assertRaisesRegex(ValueError, "require"):
            s24.nodraw_config(self.args(opgpu_capture_after_submit=640))

    def test_keyboard_pad_validation_and_backend_queue_configuration(self):
        for platform, draws in ((platform, draws) for platform in ('darwin', 'linux')
                                for draws in (False, True)):
            with self.subTest(platform=platform, draws=draws), \
                    patch.object(s24.sys, 'platform', platform), tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                module = directory / "iso/opgpu.ko"
                module.parent.mkdir()
                module.write_text("authored module fixture")
                executable = directory / "opgpu"
                executable.write_text("#!/bin/sh\n")
                executable.chmod(0o700)
                args = self.args(opgpu_draws=draws, opgpu_no_draw=not draws,
                                 opgpu_module=module, opgpu_backend=executable,
                                 opgpu_pad_input="keyboard", opgpu_window=True)
                self.assertTrue(s24.nodraw_config(args))
                args.opgpu_frame_interval_ms = 0
                self.assertTrue(s24.nodraw_config(args))
                args.opgpu_window = False
                with self.assertRaisesRegex(ValueError, "requires --opgpu-window"):
                    s24.nodraw_config(args)
                args.opgpu_window = True
                args.opgpu_pad_input = "unsupported"
                with self.assertRaisesRegex(ValueError, "requires keyboard"):
                    s24.nodraw_config(args)
                for pad in (None, "keyboard"):
                    with patch.object(s24.subprocess, "Popen") as popen:
                        popen.return_value.poll.return_value = None
                        with s24.NoDrawBackend(directory, executable, "4G", draws=draws,
                                               window=True, pad_input=pad, frame_interval_ms=0) as backend:
                            command = popen.call_args.args[0]
                            self.assertIn("--window", command)
                            self.assertEqual(command[command.index("--frame-interval-ms") + 1], "0")
                            self.assertIn(f"num_vqs={2 if pad else 1}", backend.args[-1])
                            if pad:
                                self.assertEqual(command[command.index("--pad-input") + 1], pad)
                            else:
                                self.assertNotIn("--pad-input", command)

    def test_window_help_advertises_macos_and_linux(self):
        output = io.StringIO()
        with patch.object(s24.sys, 'argv', ['syscore_explore.py', 'run', '--help']), \
                patch('sys.stdout', output), self.assertRaises(SystemExit) as result:
            s24.main()
        self.assertEqual(result.exception.code, 0)
        help_text = ' '.join(output.getvalue().split())
        self.assertIn('macOS (MoltenVK) or Linux (X11/Wayland)', help_text)

    def test_original_supervisor_is_opt_in_and_owns_both_services(self):
        self.assertEqual(s24.launch_config(self.args(launch="mini")), (
            "mini", "/mini-syscore.elf", ("/mini-syscore.elf", "/SceSysAvControl.elf")))
        for args in (self.args(launch="mini", pre=["/SceSysAvControl.elf:3"]),
                     self.args(launch="mini", prog="/system/sys/SceSysCore.elf")):
            with self.assertRaisesRegex(ValueError, "require --launch direct"):
                s24.launch_config(args)

    def test_consecutive_capture_window_reaches_runtime_and_rejects_invalid_modes(self):
        argv = ["syscore_explore.py", "run", "--label", "capture-r26", "--opgpu-draws",
                "--opgpu-capture-window", "1200:12", "--opgpu-capture-window-bytes", "4294967296"]
        with patch.object(s24.sys, "argv", argv), patch.object(s24, "run", return_value=0) as run, patch.object(s24, "nodraw_config", return_value=True):
            self.assertEqual(s24.main(), 0)
        self.assertEqual(run.call_args.args[0].opgpu_capture_window, "1200:12")
        self.assertEqual(run.call_args.args[0].opgpu_capture_window_bytes, 4294967296)
        for window in ["1200", "1200:0", "1200:65", "-1:12", "18446744073709551615:2"]:
            with self.assertRaisesRegex(ValueError, "START:COUNT"):
                s24.nodraw_config(self.args(opgpu_draws=True, opgpu_capture_window=window))
        with self.assertRaisesRegex(ValueError, "requires --opgpu-draws"):
            s24.nodraw_config(self.args(opgpu_no_draw=True, opgpu_capture_window="1200:12"))
        with self.assertRaisesRegex(ValueError, "positive byte budget"):
            s24.nodraw_config(self.args(opgpu_draws=True, opgpu_capture_window_bytes=1))
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            (directory / "iso").mkdir()
            (directory / "iso/opgpu.ko").write_bytes(b"authored module fixture")
            with patch.object(s24.subprocess, "Popen") as popen:
                popen.return_value.poll.return_value = None
                with s24.NoDrawBackend(directory, "/synthetic/opgpu", "4G", draws=True,
                                       capture_window="1200:12", capture_window_bytes=4294967296):
                    command = popen.call_args.args[0]
                    self.assertEqual(command[command.index("--capture-window") + 1], "1200:12")
                    self.assertEqual(command[command.index("--capture-window-bytes") + 1], "4294967296")

    def test_scoped_capture_window_grammar_and_forwarding(self):
        for window in ["200:64@3", "200:64@3,600:30@2"]:
            with self.subTest(window=window), tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                module = directory / "iso/opgpu.ko"
                module.parent.mkdir()
                module.write_bytes(b"authored module fixture")
                backend = directory / "opgpu"
                backend.write_text("authored backend fixture")
                backend.chmod(0o700)
                args = self.args(opgpu_draws=True, opgpu_capture_window=window,
                                 opgpu_module=module, opgpu_backend=backend)
                self.assertTrue(s24.nodraw_config(args))
                with patch.object(s24.subprocess, "Popen") as popen:
                    popen.return_value.poll.return_value = None
                    with s24.NoDrawBackend(directory, backend, "4G", draws=True,
                                           capture_window=window):
                        command = popen.call_args.args[0]
                        self.assertEqual(command[command.index("--capture-window") + 1], window)
        for window in ["200:64@3,600:30@3", "1:1@1,2:2@2,3:3@3",
                       "200:65@3", "200:64@3,600:30", "200:64,600:30@2",
                       "200:64@4294967296", "200:64@-1"]:
            with self.subTest(window=window), self.assertRaisesRegex(ValueError, "START:COUNT"):
                s24.nodraw_config(self.args(opgpu_draws=True, opgpu_capture_window=window))

    def test_direct_comparison_retains_prelaunch_and_custom_program(self):
        self.assertEqual(s24.launch_config(self.args(launch="direct", pre=["/SceSysAvControl.elf:3"])),
                         ("direct", "/system/sys/SceSysCore.elf", ("/SceSysAvControl.elf",)))
        self.assertEqual(s24.launch_config(self.args(launch="direct", prog="/own.elf"))[1], "/own.elf")

    def test_staging_preserves_original_bytes_and_requires_mini_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            fw, iso = Path(tmp, "fw"), Path(tmp, "iso")
            fw.mkdir(); iso.mkdir()
            for name in ("mini-syscore.elf", "SceSysAvControl.elf"):
                (fw / name).write_bytes(b"original-" + name.encode())
            paths=s24.launch_config(self.args(launch="mini"))[2]
            files=s24.stage_launch_files(fw,iso,paths+paths)
            self.assertEqual(files,["/mnt/launch-0.elf:/mini-syscore.elf",
                                    "/mnt/launch-1.elf:/SceSysAvControl.elf"])
            for index,path in enumerate(paths):
                self.assertEqual((iso/f"launch-{index}.elf").read_bytes(),
                                 (fw/path.lstrip("/")).read_bytes())
            with self.assertRaisesRegex(ValueError,"missing original firmware"):
                s24.stage_launch_files(fw,iso,("/absent.elf",))
            self.assertEqual(s24.stage_launch_files(fw,iso,("/in-image.elf",),required=False),[])

    def test_guest_shell_syntax(self):
        subprocess.run(["sh","-n",str(Path(s24.HERE,"syscore_guest.sh"))],check=True)

    def test_module_is_installed_in_a_private_overlay_before_boot(self):
        with tempfile.TemporaryDirectory() as tmp:
            d=Path(tmp)
            img=d/"source.raw"
            module=d/"orbis.ko"
            module.write_bytes(b"new built module")
            digest=hashlib.sha256(module.read_bytes()).hexdigest()
            with patch.object(s24.subprocess,"run") as run, patch.object(s24,"Console") as console:
                console.return_value.expect.return_value = re.search(
                    rb"([0-9a-f]{64})", digest.encode())
                result=s24.prepare_module(img,d/"guest.iso",d,module)
            self.assertEqual(result,d/"boot.qcow2")
            self.assertEqual(run.call_args.args[0], ["qemu-img","create","-f","qcow2","-F",
                             "raw","-b",str(img.resolve()),str(result)])
            env=console.call_args.kwargs["env"]
            self.assertEqual(env["IMAGE"],str(result))
            self.assertEqual(env["PERSIST"],"1")
            sent="".join(call.args[0] for call in console.return_value.send.call_args_list)
            self.assertIn("cp -f /mnt/orbis.ko /boot/kernel/orbis.ko",sent)
            self.assertIn("poweroff",sent)
            console.return_value.quit.assert_called_once()

    def test_module_install_rejects_echo_failures_and_stale_hash(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            module = d / "orbis.ko"
            module.write_bytes(b"built module")
            digest = hashlib.sha256(module.read_bytes()).hexdigest()
            bindir = d / "bin"
            bindir.mkdir()
            for name in ("mount", "cp", "umount", "sync", "sha256"):
                script = bindir / name
                script.write_text('#!/bin/sh\n[ "$FAIL" != "' + name + '" ] || exit 1\n' +
                                  ('printf "%s\\n" "$DIGEST"\n' if name == "sha256" else 'exit 0\n'))
                script.chmod(0o755)
            for fail, actual in (("mount", digest), ("cp", digest), ("umount", digest),
                                 ("sync", digest), ("sha256", digest), ("", "0" * 64), ("", digest)):
                with self.subTest(fail=fail, actual=actual), patch.object(
                        s24.subprocess, "run"), patch.object(s24, "Console") as console, patch.object(
                        s24, "ISO_MOUNT", "mount /config /mnt"):
                    c = console.return_value
                    def expect(pattern, timeout):
                        if "MODULE-INSTALLED" not in pattern:
                            return None
                        command = c.send.call_args.args[0].rstrip("\r")
                        # Run the actual install chain with harmless host commands.
                        result = subprocess_run(["/bin/sh", "-c", command], capture_output=True, env=dict(
                            os.environ, PATH=str(bindir), FAIL=fail, DIGEST=actual))
                        transcript = command.encode() + b"\r\n" + result.stdout
                        match = re.search(pattern.encode(), transcript)
                        if match is None:
                            raise TimeoutError("no successful module installation output")
                        return match
                    c.expect.side_effect = expect
                    if fail:
                        with self.assertRaises(TimeoutError):
                            s24.prepare_module(d/"base.raw", d/"guest.iso", d, module)
                    elif actual != digest:
                        with self.assertRaisesRegex(RuntimeError, "SHA-256"):
                            s24.prepare_module(d/"base.raw", d/"guest.iso", d, module)
                    else:
                        self.assertEqual(s24.prepare_module(d/"base.raw", d/"guest.iso", d, module),
                                         d/"boot.qcow2")
                    sent = "".join(call.args[0] for call in c.send.call_args_list)
                    self.assertEqual("poweroff" in sent, not fail and actual == digest)
                    c.quit.assert_called_once()

    def test_private_module_overlay_installs_matching_devfs_rules(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            module = d / 'orbis.ko'
            module.write_bytes(b'private module')
            digest = hashlib.sha256(module.read_bytes()).hexdigest().encode()
            with patch.object(s24.subprocess, 'run'), patch.object(s24, 'Console') as console:
                console.return_value.expect.return_value = re.search(rb'([0-9a-f]{64})', digest)
                s24.prepare_module(d/'base.raw', d/'config.iso', d, module, devfs_rules=True)
            sent = ''.join(call.args[0] for call in console.return_value.send.call_args_list)
            self.assertIn('cp -f /mnt/devfs.rules /etc/devfs.rules && umount /mnt', sent)


class Teardown(unittest.TestCase):
    def test_observation_precedes_cleanup_and_supervisor_cannot_restart_clients(self):
        guest = Path(s24.HERE, "syscore_guest.sh").read_text()
        begin = guest.index('# Begin bounded teardown.')
        end = guest.index('# End bounded teardown.')
        self.assertLess(guest.index('snap final'), guest.index('kill $D; wait $D'))
        self.assertLess(guest.index('kill $D; wait $D'), guest.index('echo "=== trace_gzip_base64 ==="'))
        self.assertLess(guest.index('echo "=== files ==="'), begin)
        self.assertLess(end, guest.index('echo "=== trace_gzip_base64 ==="'))
        block = guest[begin:end]
        fake = r'''P=1001
supervisor=1
child=1
frozen=0
jpids() {
    [ "$child" = 0 ] || echo 1002
    [ "$supervisor" = 0 ] || echo 1001
    return 0
}
jexec() {
    echo "signal $3 $4"
    if [ "$3:$4" = -STOP:1001 ]; then frozen=1; fi
    if [ "$3" = -KILL ] && [ "$STUCK" = 0 ]; then
        case "$4" in
        1001) supervisor=0 ;;
        1002) child=0; [ "$frozen" = 1 ] || { echo RESTART; child=1; } ;;
        *) echo WRONG-PID; exit 2 ;;
        esac
    fi
}
kill() { [ "$supervisor" = 1 ]; }
wait() { echo REAP; return 137; }
sleep() { :; }
'''
        for stuck in (0, 1):
            with self.subTest(stuck=stuck):
                result = subprocess_run(['sh', '-c', fake + block], capture_output=True, text=True,
                                        env=dict(os.environ, STUCK=str(stuck)), timeout=5)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertNotIn('RESTART', result.stdout)
                self.assertNotIn('WRONG-PID', result.stdout)
                self.assertLess(result.stdout.index('signal -STOP 1001'),
                                result.stdout.index('signal -KILL'))
                self.assertLess(result.stdout.index('signal -STOP 1002'),
                                result.stdout.index('signal -KILL'))
                self.assertIn(f'teardown-status={stuck}', result.stdout)
                self.assertEqual('REAP' in result.stdout, not stuck)
                if stuck:
                    self.assertEqual(result.stdout.count('signal -KILL 1002'), 10)
                else:
                    self.assertIn('teardown-left=0', result.stdout)

    def test_lossless_large_trace_export_and_corruption(self):
        trace = "335954 thread-context enter caller 100189 target 100611\n" * 100000
        wire = base64.encodebytes(gzip.compress(trace.encode())).decode()
        text = ("=== teardown ===\nteardown-left=0\nteardown-status=0\n"
                "=== trace_gzip_base64 ===\n" + wire +
                "=== trace_stderr ===\nobserver-error\n=== end ===\n")
        sections = s24.result_sections(text)
        self.assertEqual(sections["trace"], trace + "observer-error\n")
        self.assertEqual(s24.guest_status(0, text), "ok")
        self.assertLess(len(wire), len(trace) // 100)
        for broken in ("", wire[:-20], "not base64", base64.b64encode(b"not gzip").decode(),
                       base64.b64encode(bytes.fromhex("1f8b0800000000000000") + b"\xff" * 16).decode()):
            with self.subTest(broken=broken[:16]):
                with self.assertRaisesRegex(ValueError, "compressed trace"):
                    s24.result_sections("=== trace_gzip_base64 ===\n" + broken)
                saved = s24.result_sections("=== stacks ===\nowned-thread\n=== trace_gzip_base64 ===\n" + broken,
                                            decode_trace=False)
                self.assertEqual(saved["stacks"], "owned-thread\n")
        self.assertEqual(s24.result_sections("=== trace ===\nold\n"), {"trace": "old\n"})

    def test_driver_requires_successful_teardown(self):
        observed = '=== trace ===\nteardown-status=0\n=== files ===\n'
        self.assertNotEqual(s24.guest_status(0, observed), 'ok')
        for left, status in ((1, 0), (0, 1), (1, 1)):
            text = observed + f'=== teardown ===\nteardown-left={left}\nteardown-status={status}\n'
            self.assertNotEqual(s24.guest_status(0, text), 'ok')
        text = observed + '=== teardown ===\nteardown-left=0\nteardown-status=0\n=== end ===\n'
        self.assertEqual(s24.guest_status(0, text), 'ok')
        self.assertIn('exit 1', s24.guest_status(1, text))
        self.assertIn('teardown', s24.SECTIONS)

    def test_successful_cleanup_cannot_hide_lost_or_aborted_observation(self):
        text = ('=== terminal ===\ndtrace: error mentioned by firmware\n'
                '=== teardown ===\nteardown-left=0\nteardown-status=0\n'
                '=== trace_stderr ===\n')
        self.assertEqual(s24.guest_status(0, text +
                         'dtrace: buffer size lowered to 2m\n'), 'ok')
        for diagnostic in ('dtrace: 1936715 drops on CPU 0',
                           'dtrace: processing aborted: Abort due to systemic unresponsiveness',
                           'dtrace: error on enabled probe ID 1: out of scratch space',
                           'dtrace: failed to enable probe'):
            with self.subTest(diagnostic=diagnostic):
                self.assertIn('DTrace observation incomplete',
                              s24.guest_status(0, text + diagnostic + '\n'))


if __name__ == "__main__":
    unittest.main()


class RetailCpu(unittest.TestCase):
    def test_retail_cpuid_leaf1(self):
        family, model, stepping = 22, 19, 1
        eax = ((family - 0xf) << 20) | ((model >> 4) << 16) | (0xf << 8) | ((model & 0xf) << 4) | stepping
        self.assertEqual(eax, 0x00710f31)
        self.assertEqual(s24.RETAIL_CPU,
                         "EPYC-Rome-v1,-fxsr-opt,-misalignsse,-osvw,-topoext,-perfctr-core,"
                         "-clzero,-ibpb,-amd-stibp,-nrip-save,-xsavec,-xsaves,"
                         "-rdseed,-monitor,-x2apic,-vme,-svm,kvm=off,tcg-cpuid=off,guest-phys-bits=0,level=0xe"
                         f",family={family},model={model},stepping={stepping}")
