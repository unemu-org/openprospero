"""Compile both ABI probes; ensure the 607 contract selects its guest group."""
from pathlib import Path
import tempfile
import tomllib
import unittest
import build
import run

REPO = Path(__file__).resolve().parents[2]


class FsSandboxType(unittest.TestCase):
    def test_guest_and_readonly_console_probe_compile(self):
        cc = build.llvm_bin() + "/clang"
        lld = build.llvm_bin() + "/ld.lld"
        runtime = Path.home() / "src/orbis-ports/ps4-abi-console-run/abi-core/runtime"
        with tempfile.TemporaryDirectory(prefix="orbis-fs-sandbox-") as tmp:
            build.build_image(cc, lld, "fs_sandbox_type", [str(Path(build.IMAGES, n))
                              for n in ("sce_crt.S", "fs_sandbox_type.c")], tmp)
            build.build_payload(cc, lld, "t2_fs_sandbox_type_readonly",
                                str(REPO / "tests/experiments/t2_fs_sandbox_type_readonly.c"),
                                str(runtime), "uncommitted", tmp)

    def test_contract_selects_runnable_group(self):
        records = tomllib.loads((REPO / "contracts/orbis/syscalls.toml").read_text())["syscall"]
        record = next(r for r in records if r["nr"] == 607)
        plan = run.make_plan({"self": {"refused": {}}})
        self.assertIn(tuple(record["test"].split("#")), plan.anchors)
        self.assertEqual(run.select_groups(["fs_sandbox_type.c"], plan, []),
                         {"setup", "fs_sandbox_type"})


if __name__ == "__main__":
    unittest.main()
