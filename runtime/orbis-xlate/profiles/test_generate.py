# SPDX-License-Identifier: BSD-2-Clause
import hashlib
import unittest
import generate


class PackagingTests(unittest.TestCase):
    def fixture(self):
        # Entirely authored transport fixture, not a new measured capture.
        sig = generate.signature(generate.effective_cpu())
        rows = ["c1_cpuid=1", "profile=EPYC-Rome-v1", "xcr0=7",
                "out_of_range=highest-basic", "fallback=0,0,0,0"]
        for leaf in range(15):
            if leaf == 0xb:
                rows += ["indexed=11,0,0,1,256,0", "indexed=11,1,3,8,513,0",
                         "topology=11,2,0,0,2,0"]
            elif leaf == 0xd:
                rows += ["indexed=13,0,7,832,832,0", "invalid=13,0,0,0,0"]
            elif leaf == 7:
                rows += ["indexed=7,0,0,0,0,0", "invalid=7,0,0,0,0"]
            else:
                regs = {0: (14, 1, 2, 3), 1: (sig, 8 << 16, 3 << 26, 0)}.get(leaf, (0, 0, 0, 0))
                rows.append(f"constant={leaf}," + ",".join(map(str, regs)))
        rows += ["constant=0x80000000,0x8000000a,1,2,3"]
        for leaf in range(0x80000001, 0x8000000b):
            regs = (sig, 0, 0, 0) if leaf == 0x80000001 else (0, 0, 0, 0)
            rows.append(f"constant={leaf}," + ",".join(map(str, regs)))
        rows += ["constant=0x40000000,0,0,0,0", "constant=0x40000001,0,0,0,0"]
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
            data.replace(b"fallback=0,0,0,0", b"fallback=7,832,832,0"),
            data.replace(b"constant=0,14,1,2,3", b"constant=0,13,1,2,3"),
            data.replace(b"constant=14,0,0,0,0", b"constant=14,1,0,0,0"),
            data.replace(b"constant=14,0,0,0,0\n", b""),
        ):
            self.assertNotEqual(data, changed)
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

    def test_rejects_old_cpu_invocation_and_rdseed_advertisement(self):
        data = self.fixture()
        self.assertIn(",-rdseed", generate.effective_cpu())
        for changed in (data.replace(b"indexed=7,0,0,0,0,0", b"indexed=7,0,0,262144,0,0"),
                        data.replace(b"indexed=7,0,0,0,0,0\n", b"")):
            with self.assertRaisesRegex(ValueError, "RDSEED"):
                self.package(changed)
        for prop in ("kvm=off", "tcg-cpuid=off", "guest-phys-bits=0", "level=0xe"):
            self.assertIn("," + prop, generate.effective_cpu())
            with self.assertRaisesRegex(ValueError, "configuration"):
                self.package(data, cpu=generate.effective_cpu().replace("," + prop, ""))
        for feature in ("rdseed", "monitor", "x2apic", "vme", "svm"):
            self.assertIn(",-" + feature, generate.effective_cpu())
            with self.assertRaisesRegex(ValueError, "configuration"):
                self.package(data, cpu=generate.effective_cpu().replace(",-" + feature, ""))

    def test_rejects_alignment_bits_and_nonzero_or_missing_svm_dependent_leaf(self):
        data = self.fixture()
        sig = generate.signature(generate.effective_cpu())
        leaf1 = f"constant=1,{sig},{8 << 16},{3 << 26},0".encode()
        extended = f"constant={0x80000001},{sig},0,0,0".encode()
        svm = f"constant={0x8000000a},0,0,0,0".encode()
        mutations = [data.replace(leaf1, f"constant=1,{sig},{8 << 16},{(3 << 26) | bit},{edx}".encode())
                     for bit, edx in ((1 << 3, 0), (1 << 21, 0), (0, 1 << 1))]
        mutations += [data.replace(extended, f"constant={0x80000001},{sig},0,{ecx},{edx}".encode())
                      for ecx, edx in ((1 << 2, 0), (0, 1 << 1))]
        mutations += [data.replace(svm, (f"constant={0x8000000a}," +
                                        ",".join(str(int(i == reg)) for i in range(4))).encode())
                      for reg in range(4)]
        mutations += [data.replace(row + b"\n", b"") for row in (extended, svm)]
        for changed in mutations:
            self.assertNotEqual(data, changed)
            with self.assertRaisesRegex(ValueError, "KVM alignment"):
                self.package(changed)

    def test_rejects_accelerator_leaves_and_host_guest_physical_width(self):
        data = self.fixture()
        for leaf in (0x40000000, 0x40000001):
            row = f"constant={leaf:#x},0,0,0,0".encode()
            mutations = [data.replace(row + b"\n", b"")]
            mutations += [data.replace(row, (f"constant={leaf:#x}," + ",".join(str(int(i == reg)) for i in range(4))).encode()) for reg in range(4)]
            for mutation in mutations:
                with self.assertRaisesRegex(ValueError, "accelerator"):
                    self.package(mutation)
        row = f"constant={0x80000008},0,0,0,0".encode()
        for mutation in (data.replace(row + b"\n", b""), data.replace(row, f"constant={0x80000008},{40 << 16},0,0,0".encode())):
            with self.assertRaisesRegex(ValueError, "guest-phys-bits"):
                self.package(mutation)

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
