"""Execute production devfs mapping and compile native headers/guest probes."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest

import build
import run
import syscore_explore
from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]
SOURCE = REPO / "kernel/sys/compat/sce/sce_audio.c"
FREEBSD = Path(os.environ.get("FREEBSD_SRC", "~/src/orbkit-dev/freebsd-src")).expanduser()


class Audio(unittest.TestCase):
    def test_production_mapping(self):
        text = SOURCE.read_text()
        handlers = text[text.index("/* Start of the handlers"):text.index("/* End of the handlers")]
        with tempfile.TemporaryDirectory(prefix="orbis-audio-") as tmp:
            source, exe = Path(tmp, "test.c"), Path(tmp, "test")
            source.write_text((REPO / "tests/orbis/host/audio_shim.h").read_text()
                              + '#include <compat/sce/sce_audio.h>\n' + handlers
                              + (REPO / "tests/orbis/host/audio.c").read_text())
            subprocess.run([os.environ.get("CC") or shutil.which("clang"), "-O1", "-g",
                            *KERNEL_WARNINGS, "-fsanitize=address,undefined", "-D_KERNEL",
                            "-I", str(REPO / "kernel/sys"), str(source), "-o", str(exe)], check=True)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=15)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("lifetime PASS", result.stdout)

    def test_real_kernel_headers(self):
        with tempfile.TemporaryDirectory(prefix="orbis-audio-headers-") as tmp:
            Path(tmp, "machine").symlink_to(FREEBSD / "sys/amd64/include")
            Path(tmp, "x86").symlink_to(FREEBSD / "sys/x86/include")
            result = subprocess.run([
                os.environ.get("CC") or shutil.which("clang"), "-target", "x86_64-unknown-freebsd15",
                "-ffreestanding", "-fsyntax-only", "-std=gnu17", "-nostdinc", *KERNEL_WARNINGS,
                "-I", tmp, "-I", str(FREEBSD / "sys"), "-I", str(FREEBSD / "include"),
                "-I", str(REPO / "kernel/sys"), "-D_KERNEL", "-DKLD_MODULE", "-DWITNESS", "-DINVARIANTS",
                "-D__printf__=__freebsd_kprintf__", str(SOURCE)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_guest_probes_compile(self):
        cc = os.environ.get("CC") or shutil.which("clang")
        lld = shutil.which("ld.lld") or "/opt/homebrew/opt/lld/bin/ld.lld"
        with tempfile.TemporaryDirectory(prefix="orbis-audio-images-") as tmp:
            for name in ("audio_missing", "audio_sink"):
                build.build_image(cc, lld, name, [str(Path(build.IMAGES, source)) for source in
                                  ("sce_crt.S", name + ".c")], tmp)
            self.assertIn(b"/root/orbis/audio_sink_native\0", Path(tmp, "audio_sink").read_bytes())
            for name in ("audio_native", "audio_sink_native"):
                build.build_native(cc, lld, name, [str(Path(build.IMAGES, source)) for source in
                                   ("native_crt.S", name + ".c")], tmp)

    def test_guest_smoke_is_selectable(self):
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(("tests/orbis/run.py", "Orbis audio native descriptors, missing sink and isolation"), plan.anchors)
        for image in ("audio_sink.c", "audio_sink_native.c", "audio_native.c"):
            self.assertEqual(run.select_groups([image], plan, []), {"setup", "audio"})

    def test_gate_requires_sink_write_and_all_isolation_contexts(self):
        # Exercise the real gate predicate with successful probe output, then
        # remove each required condition. The old no-sink branch must fail.
        class Gate(run.Plan):
            def __init__(self, output):
                super().__init__({"audio"})
                self.output = output
                self.results = []

            def sh(self, cmd, *args, **kwargs):
                super().sh(cmd, *args, **kwargs)
                return self.output

            def check(self, name, ok, detail=""):
                self.results.append(ok)

        sources = ("audio_sink.c", "audio_sink_native.c", "audio_native.c")
        names = set().union(*(run.contracts.check_names(str(Path(build.IMAGES, name)),
                                Path(build.IMAGES, name).read_text()) for name in sources))
        output = "audio-has-sink\n" + "".join(f"ok   {name}\n" for name in sorted(names))
        for status in ("load", "sink", "host", "native", "other"):
            output += f"audio-{status}-rc=0\n"
        cases = [(output, True), ("audio-no-sink\naudio-missing-rc=0\n", False),
                 (output.replace("audio-has-sink\n", ""), False),
                 (output.replace("ok   Audio blocking PCM write returns full length\n", ""), False)]
        cases += [(output.replace(f"audio-{status}-rc=0", f"audio-{status}-rc=1"), False)
                  for status in ("load", "sink", "host", "native", "other")]
        for text, expected in cases:
            with self.subTest(expected=expected, output=text):
                gate = Gate(text)
                run.guest_checks(gate, {})
                self.assertEqual(gate.results, [expected])
                self.assertIn("name=audio_other path=/ command=/root/orbis/audio_native", gate.commands[0][0])
                self.assertNotIn("./audio_missing", gate.commands[0][0])

    def test_gate_launcher_has_silent_hda_without_duplicating_explicit_audio(self):
        # Run the production shell with only QEMU doubled: verify actual argv,
        # including the unchanged devices used by the gate's other checks.
        with tempfile.TemporaryDirectory(prefix="orbis-audio-launch-") as tmp:
            qemu = Path(tmp, "qemu")
            qemu.write_text(f"#!{sys.executable}\nimport json,sys\nprint(json.dumps(sys.argv[1:]))\n")
            qemu.chmod(0o755)
            env = dict(os.environ, QEMU=str(qemu), IMAGE="/unused.qcow2", RESULTS=str(Path(tmp, "results")))
            explicit = syscore_explore.audio_config(SimpleNamespace(audio="wav"), tmp)
            for extra in ([], explicit):
                result = subprocess.run(["sh", str(REPO / "tools/qemu/run.sh"), *extra],
                                        env=env, capture_output=True, text=True, check=True)
                args = json.loads(result.stdout)
                devices = [args[i+1] for i, arg in enumerate(args) if arg == "-device"]
                self.assertEqual(args.count("-audiodev"), 1)
                self.assertEqual(devices.count("intel-hda"), 1)
                self.assertIn("virtio-blk-pci,drive=root,bootindex=0", devices)
                self.assertIn("virtio-net-pci,netdev=net0", devices)
                self.assertIn("-serial", args)
                if extra:
                    self.assertEqual(args[args.index("-audiodev")+1], explicit[1])
                    self.assertIn("hda-output,audiodev=audioout", devices)
                else:
                    self.assertEqual(args[args.index("-audiodev")+1], "driver=none,id=gateaudio")
                    self.assertIn("hda-output,audiodev=gateaudio", devices)

    def test_runner_opt_in_backends(self):
        self.assertEqual(syscore_explore.audio_config(SimpleNamespace(), REPO), [])
        with tempfile.TemporaryDirectory(prefix="orbis-audio-config-") as tmp:
            for backend in ("wav", "coreaudio"):
                args = syscore_explore.audio_config(SimpleNamespace(audio=backend), tmp)
                sink = json.loads(args[1])
                self.assertEqual(sink["driver"], backend)
                self.assertEqual(sink["out"], {"fixed-settings": True, "frequency": 48000,
                                               "channels": 2, "format": "s16"})
                self.assertEqual(args[2:], ["-device", "intel-hda", "-device", "hda-output,audiodev=audioout"])
                if backend == "wav":
                    self.assertEqual(sink["path"], str(Path(tmp).resolve() / "audio.wav"))
                else:
                    self.assertNotIn("path", sink)
            link = Path(tmp, "repo-link")
            link.symlink_to(REPO, target_is_directory=True)
            for path in (REPO, link / "captures"):
                with self.assertRaisesRegex(ValueError, "outside"):
                    syscore_explore.audio_config(SimpleNamespace(audio="wav"), path)


if __name__ == "__main__":
    unittest.main()
