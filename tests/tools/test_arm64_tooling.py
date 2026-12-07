"""Host-only S32 tooling tests. Execute temporary script copies with mocked tools.

No real build, firmware read, QEMU invocation, FreeBSD write or git mutation.
Run: python3 -m unittest discover -s tests/tools -p 'test_arm64_tooling.py' -v
"""
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest


REPO = Path(__file__).resolve().parents[2]
# Fixed S32 parent: keep the amd64 regression meaningful after supervisor commit.
BASELINE_COMMIT = "4d25b48f48ab79366ad4ef724c422691113c7fd6"
SCRIPTS = ("tools/build/build.sh", "tools/build/mkimage.sh", "tools/qemu/run.sh",
           "tools/qemu/build-qemu-aarch64.sh")
FREEBSD_PIN = "03d26200a599dfab5dfe4a1b5f1d2356d6210ef7"
QEMU_PIN = "4fc49f46dc95d4a27de2509e7fceb2931e91faeb"
EPOCH = "1793750400"

# A single dispatcher makes every external operation observable. Absolute
# Python shebang avoids recursion through the mocked python3 on PATH.
MOCK = r'''
import json, os, subprocess, sys
from pathlib import Path
name = Path(sys.argv[0]).name
a = sys.argv[1:]
# This suite inspects make argv; the state driver's real execution/refusal is
# covered by test_world_state.py. Forward its requested targets to the mock make.
if name == 'python3' and a[:1] == ['-B'] and a[1].endswith('/world-state.py'):
    what = a[a.index('--what') + 1]
    command = a[a.index('--') + 1:]
    targets = {'all': ['buildworld', 'buildkernel'], 'world': ['buildworld'],
               'kernel': ['buildkernel'], 'kernel-toolchain': ['kernel-toolchain'], 'preflight': []}[what]
    for target in targets:
        subprocess.run([*command, target], check=True)
    sys.exit(0)
with open(os.environ["MOCK_LOG"], "a") as f:
    f.write(json.dumps({"tool": name, "args": a,
                        "epoch": os.getenv("SOURCE_DATE_EPOCH"),
                        "tz": os.getenv("TZ"), "path": os.getenv("PATH")}) + "\n")
if name == "uname":
    print(os.getenv("MOCK_HOST", "Darwin") if a == ["-s"] else "arm64")
elif name in ("sysctl", "nproc"):
    print(4)
elif name == "git":
    if a[:1] == ["-C"]:
        src, a = a[1], a[2:]
    if a == ["rev-parse", "HEAD"]:
        print(os.getenv("MOCK_PIN", os.environ["MOCK_QEMU_PIN"] if "qemu" in src else os.environ["MOCK_FREEBSD_PIN"]))
    elif a[:1] == ["show"]:
        print("pinned" if a[-1].startswith(":") else os.environ["MOCK_EPOCH"])
    elif a[:1] == ["status"]:
        if os.getenv("MOCK_DIRTY"): print(" M unexpected.c")
    elif a[:1] == ["apply"]:
        if "--numstat" in a: print("1\t1\tknown.c")
        elif "--check" in a and ("--reverse" in a or "-R" in a):
            sys.exit(0 if os.getenv("MOCK_APPLIED") else 1)
        elif "--cached" in a and os.getenv("MOCK_PATCH_FAIL"): sys.exit(1)
    elif a[:2] == ["diff", "--quiet"]:
        sys.exit(int(os.getenv("MOCK_DIFF", "0")))
    elif a[:1] == ["ls-files"]:
        if os.getenv("MOCK_UNTRACKED"): print(os.environ["MOCK_UNTRACKED"])
elif name == "python3" and a[0].endswith("make.py"):
    kv = dict(s.split("=", 1) for s in a if "=" in s and not s.startswith("--"))
    if "DESTDIR" in kv:
        stage = Path(kv["DESTDIR"])
        for d in ("etc/rc.conf.d", "etc/rc.d", "boot", "root"):
            (stage / d).mkdir(parents=True, exist_ok=True)
        for n in ("pmbr", "gptboot", "loader.efi"):
            (stage / "boot" / n).write_text("boot fixture\n")
        metalog = stage / "METALOG"
        if not metalog.exists():
            metalog.write_text("./boot type=dir uname=root gname=wheel mode=0755\n"
                               "./etc type=dir uname=root gname=wheel mode=0755\n")
elif name == "makefs":
    if os.getenv('MOCK_IMAGE_FAIL'): sys.exit(9)
    Path(a[-2]).write_bytes(b"filesystem fixture")
elif name == "mkimg":
    Path(a[a.index("-o") + 1]).write_bytes(b"GPT fixture")
elif name == "qemu-img":
    Path(a[-1]).write_bytes(b"qcow2 fixture")
elif name == "cc":
    sys.stdin.read()
    sys.exit(int(os.getenv("MOCK_SDK_FAIL", "0")))
'''


class ToolingTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="op-s32-tools-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.repo = self.root / "repo"
        for name in (*SCRIPTS, "tools/qemu/amd64-cpu.txt", "tools/pins", "tools/build/jail.conf",
                     "tools/build/orbis-console.sh", "tools/build/orbis-jail.sh",
                     "tools/build/orbis-identity.sh", "tools/build/sony-tree.sh", "tools/build/guest-clock.sh",
                     "config/devfs.orbis.rules", "config/sony-tree.mtree"):
            dest = self.repo / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(REPO / name, dest)
        shutil.copytree(REPO / "tools/build/patches", self.repo / "tools/build/patches")
        shutil.copytree(REPO / "tools/qemu/patches", self.repo / "tools/qemu/patches")
        for module in ("orbis", "systrace_orbis", "opgpu"):
            d = self.repo / "kernel/sys/modules" / module
            d.mkdir(parents=True)
            (d / "Makefile").touch()
        self.bin = self.root / "bin"
        self.bin.mkdir()
        dispatcher = self.bin / "mock"
        dispatcher.write_text(f"#!{sys.executable}\n" + MOCK)
        dispatcher.chmod(0o755)
        for name in ("git", "python3", "makefs", "mkimg", "qemu-img", "qemu",
                     "qemu-system-aarch64", "qemu-system-x86_64", "cc", "sysctl",
                     "uname", "nproc", "ninja", "meson", "pkg-config", "make", "configure"):
            (self.bin / name).symlink_to(dispatcher)
        self.src = self.root / "freebsd-src"
        self.src.mkdir()
        (self.src / "known.c").write_text("pinned\n")
        self.qemu_src = self.root / "qemu-src"
        (self.qemu_src / ".git").mkdir(parents=True)
        (self.qemu_src / "configure").symlink_to(dispatcher)
        self.log = self.root / "calls.jsonl"
        (self.root / 'image-arm64').mkdir()
        (self.root / 'efi-code.fd').write_bytes(b'authored code stand-in')
        (self.root / 'efi-vars.fd').write_bytes(b'authored vars stand-in')
        # Do not inherit developer build/VM settings into a fixture.
        self.env = {k: v for k, v in os.environ.items() if k in ("HOME", "TMPDIR", "LANG")}
        self.env.update(PATH=f"{self.bin}:/usr/bin:/bin", JOBS="4",
                        FREEBSD_SRC=str(self.src), MAKEOBJDIRPREFIX=str(self.root / "obj"),
                        QEMU_SRC=str(self.qemu_src), QEMU_PREFIX=str(self.root / "qemu-prefix"),
                        QEMU=str(self.bin / "qemu"), MOCK_LOG=str(self.log),
                        EFI_CODE=str(self.root / 'efi-code.fd'), EFI_VARS=str(self.root / 'efi-vars.fd'),
                        MOCK_FREEBSD_PIN=FREEBSD_PIN, MOCK_QEMU_PIN=QEMU_PIN, MOCK_EPOCH=EPOCH)

    def run_script(self, name, *args, ok=True, **env):
        self.log.write_text("")
        if name == SCRIPTS[2] and args[:2] == ('--arch', 'arm64'):
            env.setdefault('IMAGE', str(self.root / 'image-arm64/disk.qcow2'))
        result = subprocess.run(["/bin/sh", str(self.repo / name), *args],
                                env=self.env | env, text=True, capture_output=True, timeout=15)
        if ok:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.calls = [json.loads(s) for s in self.log.read_text().splitlines()]
        return result

    def calls_to(self, tool):
        return [c for c in self.calls if c["tool"] == tool]

    def build_calls(self):
        return [c for c in self.calls_to("python3") if c["args"][0].endswith("make.py")]

    def baseline(self, name, *args, **env):
        """Same fixture paths: compare argv and staged bytes with the S32 parent."""
        path = self.repo / name
        current = path.read_bytes()
        original = subprocess.check_output(["git", "show", f"{BASELINE_COMMIT}:{name}"], cwd=REPO)
        path.write_bytes(original)
        try:
            self.run_script(name, *args, **env)
            return self.observed()
        finally:
            path.write_bytes(current)

    def observed(self):
        commands = [c for c in self.calls if c["tool"] in
                    ("python3", "makefs", "mkimg", "qemu-img", "qemu")]
        # Default-off ccache is an explicit new make knob; ignore it only in
        # the historical command comparison (the new suite asserts this knob).
        for call in commands:
            call['args'] = [x for x in call['args'] if x != '-DWITHOUT_CCACHE_BUILD']
        image = self.root / "obj/image"
        files = {str(p.relative_to(image)): p.read_bytes() for p in image.rglob("*") if p.is_file()}
        return commands, files

    def test_amd64_build_unchanged(self):
        expected = self.baseline(SCRIPTS[0])
        self.run_script(SCRIPTS[0])
        self.assertEqual(self.observed(), expected)
        self.run_script(SCRIPTS[0], "--arch", "amd64")
        self.assertEqual(self.observed(), expected)

    def test_amd64_image_changes_only_host_clock_configuration(self):
        extra = self.root / "extra"
        (extra / "root").mkdir(parents=True)
        (extra / "root/test").write_text("fixture\n")
        expected = self.baseline(SCRIPTS[1], IMAGE_EXTRA=str(extra))
        # S37 adds a product-selected loader profile and one native rc hook;
        # retain the historical comparison for all other staged bytes/tools.
        files = expected[1]
        files['stage/boot/loader.conf'] += b'product_vars="smbios.system.product"\n'
        files['stage/boot/loader.conf.d/OpenProspero-KVM-TSC/clock.conf'] = (
            b'kern.timecounter.invariant_tsc="1"\nkern.timecounter.smp_tsc="1"\n')
        files['stage/etc/rc.d/op_clock'] = (REPO / 'tools/build/guest-clock.sh').read_bytes()
        additions = (
            './boot/loader.conf.d type=dir uname=root gname=wheel mode=0755',
            './boot/loader.conf.d/OpenProspero-KVM-TSC type=dir uname=root gname=wheel mode=0755',
            './boot/loader.conf.d/OpenProspero-KVM-TSC/clock.conf type=file uname=root gname=wheel mode=0644',
            './etc/rc.d/op_clock type=file uname=root gname=wheel mode=0555')
        files['stage/METALOG'] = ('\n'.join(sorted(set(
            files['stage/METALOG'].decode().splitlines()) | set(additions)))+'\n').encode()
        self.run_script(SCRIPTS[1], IMAGE_EXTRA=str(extra))
        self.assertEqual(self.observed(), expected)
        self.run_script(SCRIPTS[1], "--arch", "amd64", IMAGE_EXTRA=str(extra))
        self.assertEqual(self.observed(), expected)

    def test_amd64_runner_unchanged(self):
        for env in ({}, {"RESULTS": "/tmp/results", "RESULTS_CONTROL": "/tmp/control",
                         "PERSIST": "1", "IMAGE": "/tmp/test.raw"}):
            with self.subTest(env=env):
                args = ("-s", "-audiodev", "driver=none,id=test") if env else ()
                # Compare against the task's starting runner, not the older
                # S32 parent whose CPU/machine/audio defaults have since changed.
                path = self.repo / SCRIPTS[2]
                current = path.read_bytes()
                path.write_bytes(subprocess.check_output(['git', 'show', 'da633c63:' + SCRIPTS[2]], cwd=REPO))
                try:
                    self.run_script(SCRIPTS[2], *args, **env)
                    expected = self.observed()
                finally:
                    path.write_bytes(current)
                self.run_script(SCRIPTS[2], *args, **env)
                self.assertEqual(self.observed(), expected)
                self.run_script(SCRIPTS[2], "--arch", "amd64", *args, **env)
                self.assertEqual(self.observed(), expected)

    def test_arm64_build_steps_and_flags(self):
        for step, targets in (("all", ["buildworld", "buildkernel"]),
                              ("world", ["buildworld"]), ("kernel", ["buildkernel"]),
                              ("kernel-toolchain", ["kernel-toolchain"])):
            with self.subTest(step=step):
                self.run_script(SCRIPTS[0], "--arch", "arm64", step)
                calls = self.build_calls()
                self.assertEqual([c["args"][-1] for c in calls], targets)
                for c in calls:
                    for arg in ("TARGET=arm64", "TARGET_ARCH=aarch64", "KERNCONF=OPENPROSPERO_ARM64",
                                "--no-clean", "-DWITHOUT_LOCAL_MODULES", "LOCAL_MODULES=",
                                "-DWITH_REPRODUCIBLE_BUILD", "-DWITH_DISK_IMAGE_TOOLS_BOOTSTRAP"):
                        self.assertIn(arg, c["args"])
                    self.assertEqual(c["epoch"], EPOCH)
                    self.assertNotIn("-DWITH_LOCAL_MODULES", c["args"])

    def test_arm64_build_overrides_and_linux(self):
        self.run_script(SCRIPTS[0], "--arch", "arm64", "kernel", MOCK_HOST="Linux",
                        CLEAN="1", REPRODUCIBLE="0", SOURCE_DATE_EPOCH="1234")
        call = self.build_calls()[0]
        for arg in ("--cross-bindir=/usr/lib/llvm-21/bin", "--clean", "-DWITHOUT_REPRODUCIBLE_BUILD"):
            self.assertIn(arg, call["args"])
        self.assertEqual(call["epoch"], "1234")

    def test_bad_options_fail_before_external_work(self):
        for script in SCRIPTS[:3]:
            for args in (("--arch",), ("--arch", "mips")):
                with self.subTest(script=script, args=args):
                    self.run_script(script, *args, ok=False)
                    self.assertEqual(self.calls, [])
        for script in SCRIPTS[:2]:
            self.run_script(script, "--arch", "arm64", LOCAL_MODULES="orbis", ok=False)
            self.assertEqual(self.calls, [])
        self.run_script(SCRIPTS[0], "--arch", "arm64", "invalid", ok=False)
        self.assertEqual(self.calls, [])
        self.run_script(SCRIPTS[1], "--arch", "arm64", RETAIL_FIRMWARE="/not/read", ok=False)
        self.assertEqual(self.calls, [])

    def test_pin_and_tree_checks_still_fail_closed(self):
        for script in SCRIPTS[:2]:
            for env in ({"MOCK_PIN": "bad"}, {"MOCK_DIRTY": "1"}):
                with self.subTest(script=script, env=env):
                    self.run_script(script, "--arch", "arm64", ok=False, **env)
                    self.assertFalse(self.build_calls())
            self.run_script(script, "--arch", "arm64", MOCK_PIN="bad", OP_PIN_OVERRIDE="1")
            self.assertTrue(self.build_calls())

    def test_arm64_image_uefi_metadata_and_extra(self):
        extra = self.root / "extra"
        (extra / "root").mkdir(parents=True)
        (extra / "root/probe").write_text("probe\n")
        (extra / "root/probe").chmod(0o755)
        self.run_script(SCRIPTS[1], "--arch", "arm64", IMAGE_EXTRA=str(extra))
        self.assertEqual([c["args"][-1] for c in self.build_calls()],
                         ["installworld", "installkernel", "distribution"])
        for c in self.build_calls():
            for arg in ("TARGET=arm64", "TARGET_ARCH=aarch64", "KERNCONF=OPENPROSPERO_ARM64",
                        "-DWITHOUT_LOCAL_MODULES", "-DNO_ROOT"):
                self.assertIn(arg, c["args"])
        out = self.root / "obj/image-arm64"
        self.assertEqual((out / "esp/EFI/BOOT/BOOTAA64.EFI").read_text(), "boot fixture\n")
        self.assertNotIn("orbis_load", (out / "stage/boot/loader.conf").read_text())
        self.assertNotIn("jail_enable", (out / "stage/etc/rc.conf").read_text())
        self.assertFalse((out / "stage/jails").exists())
        self.assertIn("./root/probe type=file uname=root gname=wheel mode=0755",
                      (out / "stage/METALOG").read_text())
        fs = self.calls_to("makefs")
        self.assertEqual(len(fs), 2)
        esp = fs[1]
        self.assertIn("volume_id=1", esp["args"])
        self.assertLess(esp["args"].index("-T"), esp["args"].index("-o"))
        self.assertEqual(esp["args"][esp["args"].index("-T") + 1], EPOCH)
        self.assertEqual(esp["tz"], "UTC")
        self.assertIn(f"{self.src}/arm64.aarch64/tmp/legacy", fs[0]["path"])
        mkimg = self.calls_to("mkimg")[0]["args"]
        self.assertIn(f"efi/efiboot0:={out}/esp.img", mkimg)
        self.assertNotIn("-b", mkimg)
        self.assertFalse((out / "esp.img").exists())
        self.assertFalse((out / "rootfs.ufs").exists())

    def test_arm64_image_custom_output_size_epoch(self):
        out = self.root / "custom image"
        self.run_script(SCRIPTS[1], "--arch", "arm64", str(out),
                        IMAGE_SIZE="2g", SOURCE_DATE_EPOCH="1234", MOCK_HOST="Linux")
        self.assertTrue((out / "openprospero.raw").exists())
        for call in self.calls_to("makefs"):
            self.assertIn("1234", call["args"])
        self.assertIn("2g", self.calls_to("makefs")[0]["args"])

    def test_arm64_runner_defaults_and_console_only(self):
        for env in ({}, {"ACCEL": "tcg", "CPU": "max"}):
            self.run_script(SCRIPTS[2], "--arch", "arm64", **env)
            a = self.calls_to("qemu")[0]["args"]
            for flag, value in (("-M", "virt,highmem=on"), ("-cpu", env.get('CPU', 'host')), ("-smp", "8"),
                                ("-accel", env.get('ACCEL', 'hvf'))):
                self.assertEqual(a[a.index(flag) + 1], value)
            self.assertNotIn('-serial', a)  # -nographic owns PL011's default mux
            self.assertNotIn('-chardev', a)
            self.assertFalse(any('virtserial' in s or 'virtio-serial' in s for s in a))
            self.assertIn(f'if=pflash,format=raw,readonly=on,file={self.root}/efi-code.fd', a)
            self.assertIn("virtio-blk-pci,drive=root,bootindex=0", a)
            self.assertIn("-snapshot", a)
            self.assertFalse(any("vhost-user" in s or "intel-hda" in s for s in a))
            self.assertIn(f'file={self.root}/image-arm64/disk.qcow2,format=qcow2,if=none,id=root', a)

    def test_arm64_runner_serial_overrides_and_validation(self):
        self.run_script(SCRIPTS[2], "--arch", "arm64", "-s", RESULTS="/tmp/results",
                        RESULTS_CONTROL="/tmp/control",
                        IMAGE=str(self.root / 'image-arm64/disk.raw'), PERSIST="1", MEM="8G", SMP="4")
        a = self.calls_to("qemu")[0]["args"]
        self.assertEqual(a.count("-serial"), 1)
        self.assertIn('mon:stdio', a)
        self.assertIn('virtio-serial-pci,id=resultbus', a)
        self.assertIn('virtserialport,bus=resultbus.0,nr=1,chardev=results,name=org.openprospero.results', a)
        self.assertNotIn("chardev:results", a)
        self.assertIn("socket,id=results,path=/tmp/control,server=on,wait=off,logfile=/tmp/results", a)
        self.assertNotIn("-snapshot", a)
        self.assertIn(f"file={self.root}/image-arm64/disk.raw,format=raw,if=none,id=root", a)
        self.assertIn("-s", a)
        for env in ({"RESULTS_CONTROL": "/tmp/control"}, {"RESULTS": "bad,path"},
                    {"RESULTS": "ok", "RESULTS_CONTROL": "bad,path"}):
            self.run_script(SCRIPTS[2], "--arch", "arm64", ok=False, **env)
            self.assertFalse(self.calls_to("qemu"))

    def test_arm64_results_file_backend(self):
        self.run_script(SCRIPTS[2], '--arch', 'arm64', RESULTS='/tmp/results file')
        a = self.calls_to('qemu')[0]['args']
        self.assertIn('file,id=results,path=/tmp/results file', a)
        self.assertIn('virtserialport,bus=resultbus.0,nr=1,chardev=results,name=org.openprospero.results', a)
        self.assertEqual(a.count('-serial'), 1)

    def test_arm64_runner_default_binary(self):
        (self.root / "qemu-prefix/bin").mkdir(parents=True)
        (self.root / "qemu-prefix/bin/qemu-system-aarch64").symlink_to(self.bin / "mock")
        self.run_script(SCRIPTS[2], "--arch", "arm64", QEMU="")
        self.assertEqual(len(self.calls_to("qemu-system-aarch64")), 1)

    def test_qemu_builder_configure_and_idempotence(self):
        for applied in ("", "1"):
            self.run_script(SCRIPTS[3], QEMU_EXTRA="vhost-user-base-reconnect", MOCK_APPLIED=applied)
            args = self.calls_to("configure")[0]["args"]
            for arg in ("--target-list=aarch64-softmmu", "--disable-pvg", "--enable-vhost-user"):
                self.assertIn(arg, args)
            self.assertEqual([c["args"] for c in self.calls_to("make")], [["-j4"], ["install"]])
            self.assertFalse(self.calls_to("qemu"))
            applies = [c for c in self.calls_to("git") if c["args"][2:3] == ["apply"]
                       and len(c["args"]) == 4]
            self.assertEqual(len(applies), 0 if applied else 3)

    def test_qemu_builder_refuses_unsafe_sources_before_applying(self):
        for env in ({"MOCK_DIFF": "1"}, {"MOCK_UNTRACKED": "rogue.h"},
                    {"MOCK_PIN": "bad"}, {"MOCK_PATCH_FAIL": "1"},
                    {"QEMU_EXTRA": "invented"}, {"MOCK_SDK_FAIL": "1"}, {"MOCK_HOST": "Linux"}):
            with self.subTest(env=env):
                self.run_script(SCRIPTS[3], ok=False, **env)
                self.assertFalse(self.calls_to("configure"))
                actual_applies = [c for c in self.calls_to("git") if c["args"][2:3] == ["apply"]
                                  and len(c["args"]) == 4]
                self.assertFalse(actual_applies)


class HVFPatchTests(unittest.TestCase):
    """Read pinned QEMU; apply/compile only copies in a temporary directory."""

    @classmethod
    def setUpClass(cls):
        cls.src = Path(os.environ.get("QEMU_SRC", Path.home() / "src/orbkit-dev/qemu-src"))
        if not (cls.src / ".git").exists():
            raise unittest.SkipTest("set QEMU_SRC to the pinned checkout for patch tests")
        cls.temp = tempfile.TemporaryDirectory(prefix="op-s32-hvf-")
        cls.addClassCleanup(cls.temp.cleanup)
        cls.overlay = Path(cls.temp.name)
        for name in ("include/system/hvf_int.h", "accel/hvf/hvf-all.c", "target/arm/hvf/hvf.c"):
            dest = cls.overlay / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(subprocess.check_output(["git", "-C", str(cls.src), "show", f"{QEMU_PIN}:{name}"]))
        subprocess.run(["git", "apply", str(REPO / "tools/qemu/patches/arm64/hvf-tso.patch")],
                       cwd=cls.overlay, check=True, capture_output=True)
        cls.patched = (cls.overlay / "target/arm/hvf/hvf.c").read_text()

    def test_patch_applies_and_restores_policy(self):
        # Both owning-thread call sites must remain: vCPU init and register sync.
        self.assertIn("hvf_apply_tso(cpu);", self.patched.split("int hvf_arch_init_vcpu(")[1])
        sync = self.patched.split("int hvf_arch_put_registers(")[1].split("/* Must be called")[0]
        self.assertIn("hvf_apply_tso(cpu);", sync)

    def test_patched_translation_units_compile(self):
        database = self.src / "build-qemu-aarch64/compile_commands.json"
        if sys.platform != "darwin" or not database.exists():
            self.skipTest("needs the supervisor's configured macOS aarch64 QEMU build")
        checked = 0
        for entry in json.loads(database.read_text()):
            if not entry["file"].endswith(("/hvf/hvf.c", "/hvf/hvf-all.c")):
                continue
            args = shlex.split(entry["command"])
            cmd = [args[0], "-iquote", str(self.overlay / "include")]
            i = 1
            while i < len(args):
                if args[i] in ("-o", "-MF", "-MQ"):
                    i += 2
                elif args[i] in ("-MD", "-c", entry["file"]):
                    i += 1
                else:
                    cmd.append(args[i])
                    i += 1
            original = (Path(entry["directory"]) / entry["file"]).resolve()
            cmd += ["-iquote", str(original.parent), "-Werror", "-fsyntax-only",
                    str(self.overlay / original.relative_to(self.src))]
            result = subprocess.run(cmd, cwd=entry["directory"], text=True, capture_output=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            checked += 1
        self.assertEqual(checked, 2)

    @staticmethod
    def function(source, signature):
        """Extract a complete QEMU function, retaining its actual control flow."""
        return signature + source.split(signature, 1)[1].split("\n}", 1)[0] + "\n}\n"

    def tso_harness(self):
        if not shutil.which("cc"):
            self.skipTest("needs a host C compiler")
        helper = self.patched.split("#define HVF_ACTLR_ENTSO", 1)[1].split("int hvf_arch_put_registers", 1)[0]
        helper = "#define HVF_ACTLR_ENTSO" + helper
        helper = helper.replace("__builtin_available(macOS 15.0, *)", "available")
        read_case = self.patched.split("static int hvf_sysreg_read(", 1)[1]
        read_case = "    case SYSREG_ACTLR_EL1:" + read_case.split("    case SYSREG_ACTLR_EL1:", 1)[1].split("    case SYSREG_CNTPCT_EL0:", 1)[0]
        read_probe = ("static int hvf_sysreg_read(CPUState *cpu, uint32_t reg, uint64_t *val) {\n"
                      "    switch (reg) {\n" + read_case + "    default: abort();\n    }\n}\n")
        read_probe = read_probe.replace("__builtin_available(macOS 15.0, *)", "available")
        write_case = self.patched.split("static int hvf_sysreg_write(", 1)[1]
        write_case = "    case SYSREG_ACTLR_EL1:" + write_case.split("    case SYSREG_ACTLR_EL1:", 1)[1].split("    case SYSREG_OSLAR_EL1:", 1)[0]
        write_probe = ("static int hvf_sysreg_write(CPUState *cpu, uint32_t reg, uint64_t val) {\n"
                       "    (void)cpu; (void)val;\n    switch (reg) {\n" + write_case
                       + "    default: abort();\n    }\n}\n")
        # READ: pinned target/arm/hvf/hvf.c:2466-2492,2548-2568 (trap and PC).
        # Execute both verbatim: helper-only tests miss a return that retries MRS.
        dispatcher = self.patched.split("static int hvf_handle_exception(", 1)[1]
        trap = "    case EC_SYSTEMREGISTERTRAP:" + dispatcher.split("    case EC_SYSTEMREGISTERTRAP:", 1)[1].split("    case EC_WFX_TRAP:", 1)[0]
        epilogue = dispatcher.split("    /* flush any changed cpu state back to HVF */", 1)[1].split("\n}", 1)[0]
        dispatcher = ("static int dispatch(CPUState *cpu, uint64_t syndrome) {\n"
                      "    bool advance_pc = false; hv_return_t r; int ret = 0;\n"
                      "    switch (syndrome >> 26) {\n" + trap
                      + "    default: abort();\n    }\n" + epilogue + "\n}\n")
        before = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef int hv_return_t;
enum { HV_SUCCESS, HV_ERROR, HV_SYS_REG_ACTLR_EL1 };
static struct { bool tso; } state, *hvf_state = &state;
typedef struct {
    int cpu_index, halted, exception_index, power_state;
    bool vcpu_dirty;
    struct { int fd; } *accel;
    struct { uint64_t xregs[32], regs[16], pc; uint32_t el; } env;
} CPUState;
typedef CPUState ARMCPU;
#define ARM_CPU(cpu) (cpu)
static bool available = true;
static int mode, set_calls, get_calls;
static int owner = -1;
static uint64_t regs[8], pc[8], gprs[8][32];
static int writes[8];
static int hv_vcpu_set_sys_reg(int fd, int reg, uint64_t val) {
    assert(owner == -1 || owner == fd);
    assert(reg == HV_SYS_REG_ACTLR_EL1); set_calls++;
    if (mode == 2) return HV_ERROR;
    regs[fd] = val; writes[fd]++; return HV_SUCCESS;
}
static int hv_vcpu_get_sys_reg(int fd, int reg, uint64_t *val) {
    assert(owner == -1 || owner == fd);
    assert(reg == HV_SYS_REG_ACTLR_EL1); get_calls++;
    if (mode == 3) return HV_ERROR;
    *val = mode == 4 ? 0 : regs[fd]; return HV_SUCCESS;
}
static const char *hvf_return_string(int ret) { return ret ? "HV_ERROR" : "HV_SUCCESS"; }
#define error_report(...) fprintf(stderr, __VA_ARGS__)
#define EC_SYSTEMREGISTERTRAP 0x18
#define HV_REG_PC 32
#define EXCP_DEBUG 1
#define assert_hvf_ok(ret) assert((ret) == HV_SUCCESS)
#define trace_hvf_sysreg_read(...) ((void)0)
static int hv_vcpu_get_reg(int fd, int reg, uint64_t *val) {
    assert(reg == HV_REG_PC); *val = pc[fd]; return HV_SUCCESS;
}
static int hv_vcpu_set_reg(int fd, int reg, uint64_t val) {
    assert(reg == HV_REG_PC); pc[fd] = val; return HV_SUCCESS;
}
static bool cpu_single_stepping(CPUState *cpu) { (void)cpu; return false; }
static void hvf_arch_put_registers(CPUState *cpu);
static void flush_cpu_state(CPUState *cpu);
static void hvf_set_reg(CPUState *cpu, int rt, uint64_t val) {
    flush_cpu_state(cpu);
    if (rt < 31) gprs[cpu->cpu_index][rt] = val;
}
static uint64_t hvf_get_reg(CPUState *cpu, int rt) {
    return rt < 31 ? gprs[cpu->cpu_index][rt] : 0;
}
'''
        # Only the EnTSO policy in register upload is under test; the unrelated
        # architectural register uploads and the HVF API are mocked here.
        sync = self.function(self.patched, "int hvf_arch_put_registers(")
        policy = "    hvf_apply_tso(cpu);" + sync.split("    hvf_apply_tso(cpu);", 1)[1].split("    ret = hv_vcpu_set_vtimer_offset", 1)[0]
        sync = ("static void hvf_arch_put_registers(CPUState *cpu) {\n"
                "    assert(cpu->vcpu_dirty);\n" + policy + "}\n")
        flush = self.function(self.patched, "static void flush_cpu_state(")
        definitions = "#define SYSREG_OP0_SHIFT" + self.patched.split("#define SYSREG_OP0_SHIFT", 1)[1].split("#define SYSREG_OSLAR_EL1", 1)[0]
        return before + definitions + helper + sync + flush + read_probe + write_probe + dispatcher

    def run_harness(self, source_text, modes, failures):
        source = self.overlay / "tso-test.c"
        binary = self.overlay / "tso-test"
        source.write_text(source_text)
        compiled = subprocess.run(["cc", "-Wall", "-Wextra", "-Werror", str(source), "-o", str(binary)],
                                  text=True, capture_output=True, timeout=30)
        self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
        for mode in modes:
            with self.subTest(mode=mode):
                result = subprocess.run([str(binary), str(mode)], text=True, capture_output=True, timeout=5)
                self.assertEqual(result.returncode, 1 if mode in failures else 0, result.stderr)
                if mode in failures:
                    self.assertIn(failures[mode], result.stderr)

    def test_tso_trap_dispatcher_and_failures(self):
        after = r'''
int main(int argc, char **argv) {
    assert(argc == 2); mode = atoi(argv[1]);
    if (mode >= 6) {
        CPUState cpu = { .cpu_index = 0 };
        cpu.accel = calloc(1, sizeof(*cpu.accel)); cpu.accel->fd = 0;
        /* Read the actual API value even when the requested flag is false. */
        uint64_t syndrome = (0x18ULL << 26) | SYSREG_ACTLR_EL1 | (5 << 5) | 1;
        pc[0] = 0x1000;
        if (mode == 6) {
            regs[0] = 2;
            assert(dispatch(&cpu, syndrome) == 0 && gprs[0][5] == 2);
            /* Guest MSR cannot clear the host's TSO policy. */
            gprs[0][5] = 0;
            assert(dispatch(&cpu, syndrome & ~1ULL) == 0 && regs[0] == 2);
            assert(set_calls == 0 && pc[0] == 0x1008);
        } else if (mode == 7 || mode == 9) {
            state.tso = mode == 9;
            mode = 3;
            dispatch(&cpu, syndrome);
            /* Reaching this point would repeat MRS at the same PC forever. */
            abort();
        } else {
            available = false;
            assert(dispatch(&cpu, syndrome) == 0 && gprs[0][5] == 0);
            assert(pc[0] == 0x1004);
            assert(get_calls == 0);
        }
        free(cpu.accel); return 0;
    }
    state.tso = mode != 0; available = mode != 5;
    for (int reset = 0; reset < 2; reset++) {
        memset(regs, 0, sizeof(regs));
        for (int i = 0; i < 8; i++) {
            CPUState cpu = { .cpu_index = i };
            cpu.accel = calloc(1, sizeof(*cpu.accel)); cpu.accel->fd = i;
            hvf_apply_tso(&cpu);
            assert(regs[i] == (state.tso ? 2 : 0));
            free(cpu.accel);
        }
    }
    assert(set_calls == (state.tso ? 16 : 0));
    assert(get_calls == set_calls);
    return 0;
}
'''
        failures = {n: "HVF:" for n in range(2, 6)}
        failures[7] = "HVF: vCPU 0 ACTLR_EL1 read failed (HV_ERROR)"
        failures[9] = failures[7]
        self.run_harness(self.tso_harness() + after, range(10), failures)

    def test_tso_secondary_cpu_lifecycle(self):
        def pinned(name):
            return subprocess.check_output(["git", "-C", str(self.src), "show",
                                            f"{QEMU_PIN}:{name}"], text=True)

        power = pinned("target/arm/arm-powerctl.c")
        ops = pinned("accel/hvf/hvf-accel-ops.c")
        # READ: target/arm/arm-powerctl.c:49-81,236-273 queues target CPU work.
        # Run the real callbacks and dirty/flush functions with mocked handles.
        self.assertIn("arm_set_cpu_on(mpidr, entry, context_id,", self.patched)
        self.assertIn("hvf_psci_cpu_off(arm_cpu);", self.patched)
        self.assertIn("ops->synchronize_post_reset = hvf_cpu_synchronize_post_reset;", ops)
        execution = self.function(self.patched, "int hvf_arch_vcpu_exec(")
        self.assertLess(execution.index("flush_cpu_state(cpu);"), execution.index("hv_vcpu_run("))
        info = "struct CpuOnInfo {" + power.split("struct CpuOnInfo {", 1)[1].split("\n};", 1)[0] + "\n};\n"
        before = r'''
#include <inttypes.h>
enum { PSCI_ON, PSCI_OFF, PSCI_ON_PENDING, EXCP_HLT,
       QEMU_ARM_POWERCTL_RET_SUCCESS, QEMU_ARM_POWERCTL_INVALID_PARAM,
       QEMU_ARM_POWERCTL_ALREADY_ON, QEMU_ARM_POWERCTL_ON_PENDING,
       QEMU_ARM_POWERCTL_IS_OFF, ARM_FEATURE_EL3, ARM_FEATURE_EL2,
       ARM_FEATURE_AARCH64 };
typedef struct { void *host_ptr; } run_on_cpu_data;
#define RUN_ON_CPU_NULL ((run_on_cpu_data){0})
#define RUN_ON_CPU_HOST_PTR(p) ((run_on_cpu_data){ .host_ptr = (p) })
#define g_new(type, n) ((type *)calloc((n), sizeof(type)))
#define g_free free
#define qemu_log_mask(...) ((void)0)
#define trace_arm_powerctl_set_cpu_on(...) ((void)0)
#define trace_arm_powerctl_set_cpu_off(...) ((void)0)
static CPUState cpus[8];
static void (*queued)(CPUState *, run_on_cpu_data);
static CPUState *queued_cpu;
static run_on_cpu_data queued_data;
static void run_on_cpu(CPUState *cpu, void (*fn)(CPUState *, run_on_cpu_data),
                       run_on_cpu_data data) {
    int previous = owner; owner = cpu->cpu_index;
    fn(cpu, data); owner = previous;
}
static void async_run_on_cpu(CPUState *cpu, void (*fn)(CPUState *, run_on_cpu_data),
                             run_on_cpu_data data) {
    assert(!queued); queued = fn; queued_cpu = cpu; queued_data = data;
}
static void drain_work(void) {
    assert(queued);
    void (*fn)(CPUState *, run_on_cpu_data) = queued; queued = NULL;
    run_on_cpu(queued_cpu, fn, queued_data);
}
static bool bql_locked(void) { return true; }
static CPUState *arm_get_cpu_by_id(uint64_t id) { return id < 8 ? &cpus[id] : NULL; }
static uint64_t arm_cpu_mp_affinity(ARMCPU *cpu) { return cpu->cpu_index; }
static void arm_set_cpu_power_state(ARMCPU *cpu, int state) { cpu->power_state = state; }
#define arm_feature(env, feature) ((feature) == ARM_FEATURE_AARCH64)
#define arm_current_el(env) ((env)->el)
#define tcg_enabled() false
#define arm_rebuild_hflags(env) abort()
/* CPU/firmware reset is mocked; QEMU's software reset leaves HVF handles live. */
static void cpu_reset(CPUState *cpu) { memset(&cpu->env, 0, sizeof(cpu->env)); }
static void arm_emulate_firmware_reset(CPUState *cpu, int el) { cpu->env.el = el; }
static void cpu_set_pc(CPUState *cpu, uint64_t entry) { cpu->env.pc = entry; }
'''
        callbacks = "".join(self.function(power, signature) for signature in (
            "static void arm_set_cpu_on_async_work(", "int arm_set_cpu_on(",
            "static void arm_set_cpu_off_async_work(", "int arm_set_cpu_off("))
        off = self.function(self.patched, "static void hvf_psci_cpu_off(")
        dirty = "".join(self.function(ops, signature) for signature in (
            "static void do_hvf_cpu_synchronize_set_dirty(",
            "static void hvf_cpu_synchronize_post_reset("))
        # QEMU callback arguments can intentionally be unused. Mark only these
        # in the extracted source, keeping -Werror on for the harness itself.
        callbacks = callbacks.replace("run_on_cpu_data data)",
                                      "run_on_cpu_data data __attribute__((unused)))")
        dirty = dirty.replace("run_on_cpu_data arg)",
                              "run_on_cpu_data arg __attribute__((unused)))")
        after = r'''
static void probe(CPUState *cpu) {
    uint64_t syndrome = (0x18ULL << 26) | SYSREG_ACTLR_EL1 | (5 << 5) | 1;
    owner = cpu->cpu_index;
    assert(dispatch(cpu, syndrome) == 0);
    assert((gprs[owner][5] & 2) == (state.tso ? 2 : 0));
}
static void power_on(int i) {
    int previous_writes = set_calls;
    owner = 0;
    assert(arm_set_cpu_on(i, 0x80000, i + 100, 1, true) == QEMU_ARM_POWERCTL_RET_SUCCESS);
    assert(set_calls == previous_writes); /* No API call on the requesting CPU. */
    drain_work();
    assert(cpus[i].env.pc == 0x80000 && cpus[i].env.xregs[0] == (uint64_t)i + 100);
    assert(cpus[i].power_state == PSCI_ON && !cpus[i].halted);
    owner = i;
    flush_cpu_state(&cpus[i]); /* Same pre-entry flush as hvf_arch_vcpu_exec. */
    assert(!cpus[i].vcpu_dirty);
    probe(&cpus[i]);
}
int main(int argc, char **argv) {
    assert(argc == 2);
    int scenario = atoi(argv[1]);
    state.tso = scenario != 0;
    for (int i = 0; i < 8; i++) {
        CPUState *cpu = &cpus[i]; cpu->cpu_index = i;
        cpu->accel = calloc(1, sizeof(*cpu->accel)); cpu->accel->fd = i;
        cpu->power_state = i ? PSCI_OFF : PSCI_ON; cpu->halted = i != 0;
        cpu->vcpu_dirty = true; owner = i;
        hvf_apply_tso(cpu); /* Init hook, checked separately in patched source. */
        assert(regs[i] == (state.tso ? 2 : 0)); /* Includes powered-off APs. */
    }
    owner = 0; flush_cpu_state(&cpus[0]); probe(&cpus[0]);
    for (int i = 1; i < 8; i++) {
        power_on(i); /* First PSCI CPU_ON of a secondary CPU. */
        int old_writes[8]; memcpy(old_writes, writes, sizeof(writes));
        for (int cycle = 0; cycle < 2; cycle++) {
            owner = i; hvf_psci_cpu_off(&cpus[i]); drain_work();
            assert(cpus[i].power_state == PSCI_OFF && cpus[i].halted);
            assert(cpus[i].exception_index == EXCP_HLT);
            if (cycle) {
                /* Also cover CPU_ON when a register restore is pending. */
                hvf_cpu_synchronize_post_reset(&cpus[i]);
                regs[i] = 0; /* Pessimistic mock: lose the bit before restore. */
            }
            power_on(i);
            for (int j = 0; j < 8; j++) {
                assert(writes[j] == old_writes[j] +
                       ((cycle && i == j && state.tso) ? 1 : 0));
            }
        }
    }
    /* Machine reset: all CPUs retain handles; restore before their next entry. */
    for (int i = 0; i < 8; i++) {
        cpu_reset(&cpus[i]); regs[i] = 0;
        hvf_cpu_synchronize_post_reset(&cpus[i]);
        assert(cpus[i].vcpu_dirty);
    }
    for (int i = 0; i < 8; i++) {
        owner = i;
        if (i == 7 && scenario >= 2) mode = scenario; /* AP restore API failure. */
        int count = writes[i];
        flush_cpu_state(&cpus[i]);
        assert(writes[i] == count + (state.tso ? 1 : 0));
        probe(&cpus[i]);
        flush_cpu_state(&cpus[i]); /* Clean entry must not reapply the policy. */
        assert(writes[i] == count + (state.tso ? 1 : 0));
    }
    if (!state.tso) assert(set_calls == 0);
    for (int i = 0; i < 8; i++) free(cpus[i].accel);
    return 0;
}
'''
        self.run_harness(self.tso_harness() + before + info + callbacks + off + dirty + after,
                         range(4), {2: "HVF: vCPU 7 EnTSO set/readback failed (HV_ERROR)",
                                    3: "HVF: vCPU 7 EnTSO set/readback failed (HV_ERROR)"})


class RealHostToolsTests(unittest.TestCase):
    def test_real_arm64_kernel_configuration(self):
        config = os.environ.get("OP_TEST_CONFIG")
        if not config:
            self.skipTest("set OP_TEST_CONFIG to bootstrapped config (no kernel build)")
        src = Path(os.environ.get("FREEBSD_SRC", Path.home() / "src/orbkit-dev/freebsd-src"))
        with tempfile.TemporaryDirectory(prefix="op-s32-kernconf-") as name:
            result = subprocess.run([config, "-d", name, "-s", str(src / "sys"),
                                     "-I", str(REPO / "kernel/conf"),
                                     "-I", str(src / "sys/arm64/conf"),
                                     str(REPO / "kernel/conf/OPENPROSPERO_ARM64")],
                                    cwd=src / "sys/arm64/conf", text=True, capture_output=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("#define COMPAT_FREEBSD10 1", (Path(name) / "opt_global.h").read_text())

    def test_real_msdos_makefs_reproducible(self):
        makefs = os.environ.get("OP_TEST_MAKEFS")
        if not makefs:
            self.skipTest("set OP_TEST_MAKEFS to bootstrapped makefs (no build or VM)")
        with tempfile.TemporaryDirectory(prefix="op-s32-esp-") as name:
            root = Path(name)
            esp = root / "esp"
            (esp / "EFI/BOOT").mkdir(parents=True)
            # Deliberately text: never read a real firmware or loader image.
            (esp / "EFI/BOOT/BOOTAA64.EFI").write_text("reproducibility fixture\n")
            images = []
            for n in range(2):
                for path in (esp, *esp.rglob("*")):
                    os.utime(path, (int(EPOCH) + 100 * n, int(EPOCH) + 100 * n))
                image = root / f"esp{n}.img"
                args = [makefs, "-t", "msdos", "-T", EPOCH, "-s", "64m", "-o", "fat_type=32",
                        "-o", "sectors_per_cluster=1", "-o", "volume_label=EFISYS",
                        "-o", "volume_id=1", str(image), str(esp)]
                result = subprocess.run(args, env=os.environ | {"TZ": "UTC"},
                                        text=True, capture_output=True, timeout=30)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                images.append(image.read_bytes())
            self.assertEqual(images[0], images[1])


if __name__ == "__main__":
    unittest.main()
