"""Source/reference/manifest checks only; never invoke a compiler or guest."""
import contextlib
import io
import json
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import patch

import build
import c1_fixtures as c1
from c1_source import execute


SCRATCH = Path("/private/tmp/m2t2/V3FIX")
IMAGES = Path(build.IMAGES)


def source_result(workload, n, source=None, **kwargs):
    return execute(source if source is not None else (IMAGES / "xlate_c1_kernels.S").read_text(),
                   (IMAGES / "xlate_c1_protocol.h").read_text(), workload, n, **kwargs)


def instructions(text):
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return [line.strip().split()[0] for line in text.splitlines()
            if re.match(r"^\s+[a-z][a-z0-9]*(?:\s|$)", line)]


class Reference(unittest.TestCase):
    def test_checksums_and_counts_against_source_at_boundaries(self):
        for workload in c1.WORKLOADS:
            for n in (1, 2, 3, 17, 255, 256, 257, 511, 512, 1025):
                with self.subTest(workload=workload, n=n):
                    spec = c1.fixture_spec(workload, n)
                    checksum, count = source_result(workload, n)
                    self.assertEqual(spec["expected_checksum"], checksum)
                    self.assertEqual(spec["payload_guest_instructions"], count)
                    self.assertEqual(spec["expected_checksum"],
                                     c1.fixture_spec(workload, n, 0)["expected_checksum"])

    def test_both_contention_chains_execute_source_arithmetic(self):
        source = (IMAGES / "xlate_c1_kernels.S").read_text()
        template = source.split(".macro COLD_CHAIN name\n")[1].split(".endm")[0]
        body = template.split("\\name:\n")[1].split(".size")[0]
        payload = "xlate_c1_payload:\n" + body + ".size xlate_c1_payload,.-xlate_c1_payload\n"
        for n in (1, 2, 17):
            spec = c1.fixture_spec("contention", n, 0)
            for symbol in ("xlate_c1_payload", "xlate_c1_payload_second"):
                self.assertIn("COLD_CHAIN " + symbol + "\n", source)
                self.assertEqual(source_result("contention", n, payload),
                                 (spec["expected_checksum"], spec["payload_guest_instructions"]))
            changed = payload.replace("add $1, %rax", "add $2, %rax")
            self.assertNotEqual(source_result("contention", n, changed)[0], spec["expected_checksum"])

    def test_limits_and_exact_double_range(self):
        for workload in c1.WORKLOADS:
            for n in (1, 2147483647):
                spec = c1.fixture_spec(workload, n)
                for field in ("expected_checksum", "payload_guest_instructions", "work_items"):
                    self.assertLess(spec[field], 2**64)
        n = 2147483647
        # Largest possible lane in the recurrence is below 2+2N; only
        # per-iteration lanes use binary64, while the fold uses u64.
        self.assertLess(2 + 2 * n, 2**53)
        self.assertEqual(float(2 + 2 * n), 2 + 2 * n)
        for n in (0, -1, 2147483648, True, 1.5, "2"):
            with self.assertRaises(ValueError):
                c1.fixture_spec("integer", n)
        for warmup in (-1, 2, True, "warm"):
            with self.assertRaises(ValueError):
                c1.fixture_spec("integer", warmup=warmup)

    def test_sse_shuffle_mutations_at_default_even_n(self):
        source = (IMAGES / "xlate_c1_kernels.S").read_text()
        spec = c1.fixture_spec("sse2")
        n, expected = spec["iterations"], spec["expected_checksum"]
        self.assertEqual(n, 1048576)
        self.assertEqual(source_result("sse2", n), (expected, spec["payload_guest_instructions"]))
        # SHUFPD has two lanes: reversing the intended selectors [1,0]
        # gives identity [0,1] (imm=2); its inverse is the original swap.
        # Test every other selector, including both off-by-one immediates.
        for imm, selectors in ((0, (0, 0)), (2, (0, 1)), (3, (1, 1))):
            with self.subTest(imm=imm, selectors=selectors):
                mutated = source.replace("shufpd $1, %xmm0, %xmm0",
                                         f"shufpd ${imm}, %xmm0, %xmm0")
                self.assertNotEqual(mutated, source)
                self.assertNotEqual(source_result("sse2", n, mutated)[0], expected)

    def test_source_operand_and_loop_mutations_change_verdict(self):
        source = (IMAGES / "xlate_c1_kernels.S").read_text()
        mutations = (
            ("integer", "add $3, %rax", "add $4, %rax"),
            ("integer", "test $1, %al", "test $0, %al"),
            ("integer", "jnz .Lint", "jz .Lint"),
            ("memory", "add $3, %rdx", "add $4, %rdx"),
            ("memory", "(%rdi,%r8,8), %rdx", "(%rdi,%rax,8), %rdx"),
            ("sse2", "c1_fp_seed: .double 1.0, 2.0", "c1_fp_seed: .double 2.0, 1.0"),
            ("sse2", "c1_fp_step: .double 1.0, 2.0", "c1_fp_step: .double 2.0, 1.0"),
            ("sse2", "imul $3, %rdx, %rdx", "imul $4, %rdx, %rdx"),
            ("chain_tiny", "add $1, %rax", "add $2, %rax"),
            ("chain_large", ".rept C1_LARGE_BLOCKS", ".rept C1_TINY_BLOCKS"),
        )
        for workload, old, new in mutations:
            with self.subTest(workload=workload, mutation=new):
                mutated = source.replace(old, new)
                self.assertNotEqual(mutated, source)
                spec = c1.fixture_spec(workload, 17)
                try:
                    result = source_result(workload, 17, mutated)
                except ValueError:
                    # Invalid source execution also rejects the fixture.
                    continue
                self.assertNotEqual(result, (spec["expected_checksum"], spec["payload_guest_instructions"]))

    def test_interpreter_rejects_unsupported_and_unbounded_work(self):
        source = (IMAGES / "xlate_c1_kernels.S").read_text()
        with self.assertRaisesRegex(ValueError, "unsupported C1 instruction"):
            source_result("integer", 2, source.replace("add $3, %rax", "adc $3, %rax"))
        with self.assertRaisesRegex(ValueError, "instruction limit"):
            source_result("integer", 2, source.replace("jnz .Lint", "jmp .Lint"), max_steps=100)


class SourceContract(unittest.TestCase):
    def test_shared_payload_has_no_hidden_timing_calls(self):
        source = (IMAGES / "xlate_c1_kernels.S").read_text()
        payload = source.split("xlate_c1_payload:\n")[1].split(".size xlate_c1_payload")[0]
        self.assertFalse(set(instructions(payload)) & {"call", "syscall", "cpuid", "rdtsc", "rdtscp"})
        run = source.rsplit("xlate_c1_run:\n", 1)[1].split(".size xlate_c1_run")[0]
        self.assertEqual(re.findall(r"^\s+MARK (\d+)$", run, re.M), ["1", "2", "3"])
        start, end = run.index("MARK 2"), run.index("MARK 3")
        self.assertEqual(instructions(run[start:end]), ["call", "mov"])
        self.assertLess(end, run.index("setne"))
        self.assertLess(end, run.index("mov $4, %eax"))
        self.assertIn("call xlate_c1_run", (IMAGES / "xlate_c1_static.S").read_text())
        self.assertIn("return xlate_c1_run();", (IMAGES / "xlate_c1_cpu.c").read_text())
        self.assertIn("sub $8, %rsp", run)
        self.assertIn("jc .Lwrite_failed", run)
        self.assertIn("cmp $80, %rax", run)

    def test_header_and_record_match_manifest(self):
        source = (IMAGES / "xlate_c1_protocol.h").read_text()
        self.assertIn('"+d"(workload)', source)
        for variable in ("a3", "a4", "a5"):
            self.assertIn(f'"+r"({variable})', source)
        definitions = dict(re.findall(r"^#define (C1_\w+) (\w+)$", source, re.M))
        self.assertEqual(int(definitions["C1_MAGIC"], 0), c1.MAGIC)
        self.assertEqual(int(definitions["C1_VERSION"]), c1.VERSION)
        self.assertEqual(int(definitions["C1_INTEGER_SEED"], 0), c1.SEED)
        self.assertEqual(int(definitions["C1_ARRAY_WORDS"]), c1.ARRAY_WORDS)
        for workload, (ident, _) in c1.WORKLOADS.items():
            self.assertEqual(int(definitions["C1_" + workload.upper()]), ident)
        source = (IMAGES / "xlate_c1_kernels.S").read_text()
        record = source.split("c1_record:\n")[1].split("#if")[0]
        fields = re.findall(r"\.quad (.*)", record)
        self.assertEqual(", ".join(fields).split(", "), ["C1_MAGIC", "C1_VERSION", "C1_WORKLOAD",
                         "C1_ITERATIONS", "C1_WARMUP", "0", "C1_EXPECTED", "0", "C1_WORK_ITEMS", "0"])
        self.assertEqual(len(c1.RECORD_FIELDS) * 8, 80)
        self.assertEqual(c1.MARKERS["registers"], ["rdi", "rsi", "rdx", "r10", "r8", "r9"])

    def test_old_init_markers_remain_in_default_branch(self):
        for name, ident in (("empty", "EMPTY"), ("thr", "THREAD")):
            source = (IMAGES / f"xlate_lk_{name}.c").read_text()
            self.assertIn("#else\n    static const char marker;", source)
            self.assertIn('"d"(0x4f50UL)', source)
            self.assertIn(f"xlate_c1_marker(1, C1_INIT_{ident})", source)
            self.assertIn(f"xlate_c1_marker(2, C1_INIT_{ident})", source)
            self.assertIn(f"xlate_c1_marker(3, C1_INIT_{ident})", source)
            self.assertIn("return 7;" if name == "empty" else "return 0;", source)

    def test_default_assembly_selection_and_lints_remain_separate(self):
        sources = build.xlate_static_sources()
        self.assertEqual(len(sources), 44)
        self.assertFalse(any(source.stem.startswith("xlate_c1_") for source in sources))
        build.lint_xlate("xlate_c1_static_sse2_warm", "400123: callq 0x400150\n400124: addpd %xmm1, %xmm0")
        with self.assertRaisesRegex(ValueError, "fence-free"):
            build.lint_xlate("xlate_c1_static_sse2_warm", "400123: mfence")
        with self.assertRaisesRegex(ValueError, "stackless"):
            build.lint_xlate("xlate_min", "400123: callq 0x400150")
        with self.assertRaisesRegex(ValueError, "integer-only"):
            build.lint_xlate("xlate_c1_static_integer_warm", "400123: addpd %xmm1, %xmm0")


class BuildManifest(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)

    def test_mocked_build_links_common_unit_and_installs_hashed_manifest(self):
        # No compiler, real ELF or SDK is involved in this test.
        static_calls, dynamic_calls = [], []
        with tempfile.TemporaryDirectory(dir=SCRATCH, prefix="manifest-") as tmp:
            def static(cc, lld, name, sources, out, defines=()):
                static_calls.append((name, sources, defines))
                path = Path(out, name)
                path.write_text("own mocked static " + name)
                return str(path)

            def dynamic(cc, lld, sdk, out, source, output, defines=(), extra_sources=()):
                dynamic_calls.append((source, output, defines, extra_sources))
                path = Path(out, output)
                path.write_text("own mocked dynamic " + output)
                return str(path)

            with patch.object(build, "build_image", side_effect=static), \
                    patch.object(build, "build_orbsdk_image", side_effect=dynamic):
                manifest = build.build_c1("clang", "lld", "sdk", tmp)
            self.assertEqual(len(static_calls), 12)
            self.assertEqual(len(dynamic_calls), 14)
            self.assertEqual(len(manifest["fixtures"]), 12)
            self.assertEqual(manifest["artifact_state"], "BUILT_NOT_RUN")
            for name, sources, defines in static_calls:
                self.assertEqual([Path(s).name for s in sources], ["xlate_c1_static.S", "xlate_c1_kernels.S"])
                peer = next(call for call in dynamic_calls if call[1] == name.replace("_static_", "_cpu_"))
                self.assertEqual(peer[0], "xlate_c1_cpu.c")
                self.assertEqual(peer[2], defines)
                self.assertEqual(peer[3], ("xlate_c1_kernels.S",))
            self.assertEqual(manifest["init_images"]["xlate_lk_empty_timing"]["success_exit_status"], 7)
            self.assertEqual(manifest["init_images"]["xlate_lk_thr_timing"]["success_exit_status"], 0)
            self.assertTrue(all(call[2] == ("-DXLATE_C1_TIMING=1",) for call in dynamic_calls[-2:]))
            saved = Path(tmp, "c1-fixtures.json")
            self.assertEqual(json.loads(saved.read_text()), manifest)
            self.assertEqual(saved.read_bytes(), Path(tmp, "extra/root/orbis/c1-fixtures.json").read_bytes())
            for spec in manifest["fixtures"]:
                for image in spec["images"].values():
                    self.assertEqual(image["sha256"], build.sha256(Path(tmp, image["path"])))
            for source, digest in manifest["sources"].items():
                self.assertEqual(digest, build.sha256(IMAGES / source))

    def test_contention_is_explicit_and_records_shared_vm_barrier_and_per_thread_work(self):
        spec = c1.fixture_spec("contention", 17, 0)
        self.assertNotIn("contention", c1.WORKLOADS)
        self.assertEqual(spec["threads"], 2)
        self.assertEqual(spec["work_items"], 1024 * 17)
        self.assertEqual(spec["expected_checksum"], c1.SEED + 1024 * 17)
        self.assertEqual(spec["payload_guest_instructions"], 3 + 2050 * 17)
        self.assertEqual(spec["protocol"], "c1-f2")
        self.assertEqual(spec["thread_ids"], [0, 1])
        source = (IMAGES / "xlate_c1_kernels.S").read_text()
        self.assertIn("COLD_CHAIN xlate_c1_payload_second", source)
        self.assertIn("COLD_CHAIN xlate_c1_payload", source)
        self.assertLess(source.index("call xlate_c1_barrier"), source.index("TMARK 2"))
        self.assertIn("scePthreadBarrierWait(&barrier)", (IMAGES / "xlate_c1_cpu.c").read_text())
        with tempfile.TemporaryDirectory(dir=SCRATCH) as tmp:
            def image(*args, **kwargs):
                output = Path(tmp, "owned")
                output.write_bytes(b"owned mocked image")
                return str(output)
            with patch.object(build, "build_image", side_effect=image), \
                    patch.object(build, "build_orbsdk_image", side_effect=image):
                manifest = build.build_c1("cc", "lld", "sdk", tmp, ["contention"], 17)
            self.assertEqual([s["warmup"] for s in manifest["fixtures"]], [1, 0])
            self.assertTrue(all(s["shared_vm"] for s in manifest["fixtures"]))

    def test_bad_build_plan_never_starts_a_build(self):
        with patch.object(build, "build_image") as compiler:
            for kwargs in ({"iterations": 0}, {"modes": ("invalid",)}, {"modes": ()},
                           {"workloads": []}, {"workloads": ["integer", "integer"]},
                           {"modes": ("warm", "warm")}):
                with self.subTest(kwargs=kwargs), self.assertRaises(ValueError):
                    build.build_c1("cc", "lld", "sdk", str(SCRATCH / "unused"), **kwargs)
            compiler.assert_not_called()

    def test_c1_cli_bypasses_normal_build_and_keeps_explicit_work(self):
        args = ["build.py", "--c1-only", "--out", str(SCRATCH), "--orbsdk", "own-sdk",
                "--c1-workload", "sse2", "--c1-iterations", "17", "--c1-mode", "cold"]
        with patch.object(build.sys, "argv", args), patch.object(build, "llvm_bin", return_value="llvm"), \
                patch.object(build, "build_c1") as compile_c1, patch.object(build, "run") as normal:
            build.main()
        compile_c1.assert_called_once_with("llvm/clang", "llvm/ld.lld", "own-sdk", str(SCRATCH),
                                           ["sse2"], 17, ("cold",))
        normal.assert_not_called()

    def test_bad_cli_options_fail_before_toolchain_lookup(self):
        for flags in (["--c1-iterations", "1"], ["--c1-only", "--vmlib-only"],
                      ["--c1-only", "--c1-iterations", "0"]):
            with patch.object(build.sys, "argv", ["build.py", *flags]), \
                    patch.object(build, "llvm_bin") as toolchain, contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as error:
                    build.main()
                self.assertEqual(error.exception.code, 2)
                toolchain.assert_not_called()

    def test_orbsdk_helper_adds_shared_unit_without_changing_default_inputs(self):
        for extra in ((), ("xlate_c1_kernels.S",)):
            with patch.object(build, "run", return_value="") as command, patch.object(build.os, "chmod"):
                build.build_orbsdk_image("cc", "lld", "sdk", str(SCRATCH), "own.c", "own",
                                         defines=("-DC1_ITERATIONS=17",), extra_sources=extra)
            commands = [call.args[0] for call in command.call_args_list]
            self.assertEqual(len(commands), 3 + len(extra))
            self.assertTrue(all("-DC1_ITERATIONS=17" in cmd for cmd in commands if cmd[0] == "cc"))
            link = next(cmd for cmd in commands if cmd[0] == "lld")
            self.assertIn(str(SCRATCH / "public.own.c.o"), link)
            self.assertTrue(link[-4].endswith("libSceLibcInternal.so"))
            self.assertTrue(link[-3].endswith("libkernel.so"))
            if extra:
                self.assertTrue(any(item.endswith(".xlate_c1_kernels.S.o") for item in link))


if __name__ == "__main__":
    unittest.main()
