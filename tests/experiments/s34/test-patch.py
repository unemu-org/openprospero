#!/usr/bin/env python3
"""Host regression: regenerated S34 patch retains scalar writer leases."""
import importlib.util
from pathlib import Path
import tempfile

spec = importlib.util.spec_from_file_location("save_patch", Path(__file__).with_name("save-qemu-patch.py"))
generator = importlib.util.module_from_spec(spec)
spec.loader.exec_module(generator)
with tempfile.TemporaryDirectory(prefix="s34-patch-") as tmp:
    base, source = Path(tmp) / "base", Path(tmp) / "source"
    scalar = "system/memory_ldst.c.inc"
    for name in set(generator.files) | {scalar}:
        for root in [base, source]:
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_text("original\n")
    (source / scalar).write_text("s34_ram_write_lease(mr, addr1, size, true);\nstore();\ns34_ram_write_lease(mr, addr1, size, false);\n")
    patch = generator.make_patch(base, source)
    assert "b/" + scalar in patch, "scalar template omitted from regenerated patch"
    assert "+s34_ram_write_lease(mr, addr1, size, true);" in patch
    assert "+s34_ram_write_lease(mr, addr1, size, false);" in patch
print("S34 patch generator scalar coverage: passed")
