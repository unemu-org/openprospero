# SPDX-License-Identifier: BSD-2-Clause
import hashlib
import unittest
import generate


class PackagingTests(unittest.TestCase):
    def fixture(self):
        # Entirely authored transport fixture, not a new measured capture.
        sig = generate.signature(generate.effective_cpu())
        rows = ["c1_cpuid=1", "profile=EPYC-Rome-v1", "xcr0=7",
                "out_of_range=highest-basic", "fallback=7,832,832,0"]
        for leaf in range(14):
            if leaf == 0xb:
                rows += ["indexed=11,0,0,1,256,0", "indexed=11,1,3,8,513,0",
                         "topology=11,2,0,0,2,0"]
            elif leaf == 0xd:
                rows += ["indexed=13,0,7,832,832,0", "invalid=13,0,0,0,0"]
            else:
                regs = {0: (13, 1, 2, 3), 1: (sig, 8 << 16, 3 << 26, 0)}.get(leaf, (0, 0, 0, 0))
                rows.append(f"constant={leaf}," + ",".join(map(str, regs)))
        rows += ["constant=0x80000000,0x80000000,1,2,3"]
        return ("\n".join(rows) + "\n").encode()

    def package(self, data, **changes):
        args = dict(cpu=generate.effective_cpu(), machine=generate.effective_machine(),
                    qemu_version="unit-test-QEMU-version", source="authored unit-test fixture")
        args.update(changes)
        return generate.metadata(data, **args)

    def test_binds_exact_bytes_and_provenance_without_patching(self):
        data = self.fixture()
        metadata = self.package(data)
        self.assertIn("status=effective\n", metadata)
        self.assertIn("sha256=" + hashlib.sha256(data).hexdigest(), metadata)
        changed = data + b"# own probe comment\n"
        self.assertNotEqual(self.package(changed), metadata)
        self.assertIn("out_of_range=highest-basic redirect (input ECX preserved)", metadata)

    def test_requires_explicit_qemu_redirect_and_subleaf_zero_evidence(self):
        data = self.fixture()
        for changed in (
            data.replace(b"out_of_range=highest-basic\n", b""),
            data.replace(b"out_of_range=highest-basic", b"out_of_range=fixed"),
            data.replace(b"fallback=7,832,832,0", b"fallback=0,0,0,0"),
        ):
            with self.assertRaises(ValueError):
                self.package(changed)

    def test_rejects_plain_epyc_and_wrong_or_incomplete_invocations(self):
        data = self.fixture()
        sig = str(generate.signature(generate.effective_cpu())).encode()
        with self.assertRaisesRegex(ValueError, "S24"):
            self.package(data.replace(b"constant=1," + sig, b"constant=1,0"))
        for changes in (dict(cpu="EPYC-Rome-v1"), dict(machine="pc"),
                        dict(qemu_version=""), dict(source="own\nforged=value")):
            with self.assertRaises(ValueError):
                self.package(data, **changes)

    def test_rejects_duplicate_truncated_and_inconsistent_data(self):
        data = self.fixture()
        for changed in (data + b"xcr0=7\n", data + b"constant=0,0,0,0,0\n",
                        data.replace(b"constant=2,0,0,0,0\n", b""),
                        data.replace(b"xcr0=7", b"xcr0=15"),
                        data.replace(b"indexed=11,1,3,8,513,0", b"indexed=11,1,3,4,513,0"),
                        data + b"out_of_range=unknown\n"):
            with self.assertRaises(ValueError):
                self.package(changed)


if __name__ == "__main__":
    unittest.main()
