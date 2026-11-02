"""Exercise the S8 oracle with the complete six retail records, offline."""
import contextlib
import io
from pathlib import Path
import re
import tempfile
import unittest

import run
import t4_memory_guest as memory
import title_guest as title


class RetailOracle(unittest.TestCase):
    def record(self, name):
        return Path(title.REPO, title.expected_path(name)).read_text()

    def log(self, name):
        return self.record(name).replace("{commit}", "1234567-dirty+op7654321").splitlines() + [title.DONE]

    def compare(self, name, log):
        return memory.compare(log, self.record(name), name)

    def good(self, name, log):
        result = self.compare(name, log)
        self.assertEqual(result.problems, [])
        return result

    def change(self, name, before, after, passes=False):
        log = self.log(name)
        self.assertTrue(any(before in line for line in log), before)
        changed = [line.replace(before, after) for line in log]
        if passes:
            return self.good(name, changed)
        self.assertTrue(self.compare(name, changed).problems, (before, after))

    def test_all_real_records_compare_in_full(self):
        for name in memory.EXPERIMENTS:
            with self.subTest(name=name):
                result = self.good(name, self.log(name))
                self.assertEqual(result.divergences, [])
                self.assertEqual(result.commit, "1234567-dirty+op7654321")

    def test_envelope_order_missing_extra_duplicate_and_unknown_diagnostics(self):
        for name in memory.EXPERIMENTS:
            good = self.log(name)
            variants = [[], good[:-1], good + [title.DONE], good[1:],
                        good[:4] + good[5:], good[:4] + good[3:],
                        good[:3] + ["<118>unexpected"] + good[3:],
                        [good[1], good[0]] + good[2:],
                        good[:1] + [title.DONE] + good[1:-1],
                        good + ["<118>ps4-abi: secret is 0x1, unresolved"]]
            for i, log in enumerate(variants):
                with self.subTest(name=name, variant=i):
                    self.assertTrue(self.compare(name, log).problems)
            current = good[:-2] + [good[-1], good[-2]]
            current.insert(1, "<118>ps4-abi: sceKernelDebugOutText is 0x123, linked symbol")
            self.good(name, current)

    def test_descriptor_mask_preserves_errors_and_selected_unit(self):
        result = self.change("t4_dmem_ctx", "rc 14 cf 0", "rc 37 cf 0", True)
        self.assertIn("DESCRIPTOR", result.masks)
        for before, after in (("rc 14 cf 0", "rc -1 cf 0"),
                              ("586(-1) rc 1", "586(-1) rc 0"),
                              ("609 budget-id rc 78 cf 1", "609 budget-id rc 1 cf 0"),
                              ("bytes 120000000", "bytes 30000000"),
                              ("/dev/dmem0 rc 1 cf 1", "/dev/dmem0 rc 0 cf 0"),
                              ("width 8 value", "width 4 value"),
                              ("guards 1", "guards 0")):
            self.change("t4_dmem_ctx", before, after)

    def test_oid_width_is_reported_with_bead_and_not_masked(self):
        for name in ("t4_dmem_ctx", "t4_flex_charge", "t4_flex_refund"):
            result = self.change(name, "width 12 guards 1", "width 8 guards 1", True)
            self.assertTrue(result.divergences)
            self.assertTrue(all("S7_OID_WIDTH [op-gf6.7.11]" in d for d in result.divergences))
            self.change(name, "width 12 guards 1", "width 4 guards 1")
            self.change(name, "width 12 guards 1", "width 8 guards 0")

    def shift_entry(self, name, delta):
        """Independent fixture shift: same trace, a constant raw entry difference."""
        log = []
        for line in self.log(name):
            if "mlock_avail read " in line:
                old = int(re.search(r"value (\d+)", line)[1])
                new = old + delta
                line = line.replace(f"value {old} hex {old:x} bytes {old:x}",
                                    f"value {new} hex {new:x} bytes {new:x}")
            if " available " in line and " MiB " in line:
                m = re.search(r"bytes (\d+) MiB (\d+)", line)
                line = line.replace(m[0], f"bytes {int(m[1])+delta} MiB {int(m[2])+(delta>>20)}")
            if "last-available " in line:
                line = line.replace("last-available 4194304", f"last-available {4194304+delta}")
            log.append(line)
        return log

    def test_entry_shift_keeps_all_charge_refund_and_wrapper_deltas(self):
        for name in ("t4_dmem_ctx", "t4_flex_charge", "t4_flex_refund"):
            log = self.shift_entry(name, 2 << 20)
            self.assertIn("ENTRY_CHARGE", self.good(name, log).masks)
            changed = list(log)
            i = next(i for i, line in enumerate(changed) if "mlock_avail read " in line)
            changed[i] = re.sub(r"(?<=bytes )[0-9a-f]+", "1234", changed[i], count=1)
            # ctx has only one read; other probes also have many later deltas.
            self.assertTrue(self.compare(name, changed).problems)
            if name != "t4_dmem_ctx":
                changed = list(log)
                i = next(i for i, line in enumerate(changed) if "available after-munmap " in line)
                changed[i] = changed[i].replace("MiB ", "MiB 9")
                self.assertTrue(self.compare(name, changed).problems)
        for delta in (-0x4000, 32 << 20, 1):
            self.assertTrue(self.compare("t4_dmem_ctx", self.shift_entry("t4_dmem_ctx", delta)).problems)

    def test_entry_deviation_reflows_exact_fit_exhaustion_and_cleanup(self):
        name = "t4_flex_charge"
        log = self.log(name)
        # Extra map number 28 and its complete snapshot; extra cleanup #28.
        log[204:204] = [line.replace("222400000", "223400000")
                       .replace("total-MiB 432", "total-MiB 448") for line in log[197:204]]
        cleanup = [line.replace("208400000", "223400000") for line in self.log(name)[211:223]]
        pos = next(i for i, line in enumerate(log) if "available before-read-only " in line)
        log[pos:pos] = cleanup
        # Populate balances using the independently counted successful maps and
        # explicit releases, including the exempt SYSTEM stage.
        charged, last_release = 0, 0
        for i, line in enumerate(log):
            if "map " in line and " rc 0 va " in line and "system 1 " not in line:
                charged += int(re.search(r"len (\w+)", line)[1], 16)
            if "ReleaseFlexibleMemory " in line:
                last_release = 0 if "ReleaseFlexibleMemory system " in line else 16 << 20
            if " munmap rc 0 " in line:
                charged -= last_release
            raw = (448 << 20) - charged
            wrapper = max(0, (raw // (1 << 20) - 1)) * (1 << 20)
            if "mlock_avail read " in line:
                line = re.sub(r"value \d+ hex \w+ bytes \w+", f"value {raw} hex {raw:x} bytes {raw:x}", line)
            if " available " in line and " MiB " in line:
                line = re.sub(r"bytes \d+ MiB \d+", f"bytes {wrapper} MiB {wrapper>>20}", line)
            if "last-available " in line:
                line = re.sub(r"last-available \d+", f"last-available {wrapper}", line)
            log[i] = line
        self.good(name, log)
        for before, after in (("rc 80020016 va 0", "rc 8002000c va 0"),
                              ("reserved total-MiB 448", "reserved total-MiB 449")):
            self.assertTrue(self.compare(name, [s.replace(before, after) for s in log]).problems)

    def test_va_relocation_preserves_query_lengths_offsets_and_fixed_identity(self):
        for name in ("t4_dmem_alias", "t4_vq_bytes", "t4_flex_refund"):
            log = self.log(name)
            # Move all VAs by 4 GiB, both printed hex values and raw mmap rc.
            shifted = []
            for line in log:
                line = re.sub(r"(?<![\w])(?:2[0-9a-f]{8}|7[0-9a-f]{8})(?![\w])",
                              lambda m: f"{int(m[0],16)+(1<<32):x}", line)
                line = re.sub(r"(?<=rc )8\d{9}(?= cf 0)",
                              lambda m: str(int(m[0])+(1<<32)), line)
                shifted.append(line)
            self.assertIn("VA_PLACEMENT", self.good(name, shifted).masks)
        self.change("t4_flex_refund", "returned 209400000", "returned 209404000")
        self.change("t4_dmem_alias", "208410000 8200000", "208414000 8200000")

    def test_token_relocation_requires_consistent_references_alignment_and_bounds(self):
        name = "t4_dmem_alias"
        log = [re.sub(r"\b820[048]000\b", lambda m: f"{int(m[0],16)+0x200000:x}", line)
               for line in self.log(name)]
        self.assertIn("TOKEN_PLACEMENT", self.good(name, log).masks)
        self.change(name, "phys 8200000 guards", "phys 8204000 guards")
        self.change(name, "map a phys 8200000", "map a phys 8400000")
        self.change("t4_dmem_alloc", "token-minus-S 16384", "token-minus-S 0")
        self.change("t4_dmem_alloc", "end-exclusive-fit 1", "end-exclusive-fit 0")
        self.change("t4_dmem_alloc", "len 8000 align 4000", "len 4000 align 4000")

    def test_residency_mask_is_bounded_and_does_not_mask_errors_or_guards(self):
        self.assertIn("LAZY_RESIDENCY", self.change(
            "t4_flex_charge", "cf 0 nonzero 1024", "cf 0 nonzero 0", True).masks)
        for before, after in (("cf 0 nonzero 1024", "cf 0 nonzero 1025"),
                              ("cf 0 nonzero 1024", "cf 1 nonzero 0"),
                              ("unchanged 0 guards 1", "unchanged 1 guards 1"),
                              ("rc 12 cf 1 nonzero -1", "rc 0 cf 0 nonzero 0")):
            self.change("t4_flex_charge", before, after)

    def test_madv_content_and_unsettled_reuse_do_not_mask_fixed_zeros_or_coherence(self):
        result = self.change("t4_flex_refund", "pattern-5a 1024 nonzero 1024", "pattern-5a 0 nonzero 0", True)
        self.assertIn("MADV_FREE_CONTENT", result.masks)
        self.change("t4_flex_refund", "pattern-5a 1024 nonzero 1024", "pattern-5a 1024 nonzero 0")
        self.change("t4_flex_refund", "pattern-5a 0 nonzero 0", "pattern-5a 0 nonzero 1")
        self.assertIn("UNSETTLED_REUSE", self.change(
            "t4_dmem_alias", "bytes 6d b2 same 1", "bytes 0 0 same 1", True).masks)
        self.change("t4_dmem_alias", "bytes 6d b2 same 1", "bytes 0 0 same 0")
        self.change("t4_dmem_alias", "a-to-b 5a b-to-a c3", "a-to-b 0 b-to-a c3")
        self.change("t4_dmem_alias", "same 1 seeded 1", "same 1 seeded 0")

    def test_default_names_only_named_wire_flags_types_padding_and_tails_stay_exact(self):
        name = "t4_vq_bytes"
        log = [line.replace("30303a6e6f6e6112 3863633430303030 3364 0", "12 0 0 0")
               for line in self.log(name)]
        self.assertIn("ANON_DEFAULT_NAME", self.good(name, log).masks)
        for before, after in (("6766656463626112", "6766656463626212"),
                              ("300000033", "300000003"),
                              ("30303a6e6f6e6112", "30303a6e6f6e6111"),
                              ("3863633430303030 3364 0", "3863633430303030 3364 0 0"),
                              ("3364 0", "3364 1"),
                              ("intact 1 changed 0 first -1", "intact 0 changed 1 first 72")):
            self.change(name, before, after)

    def test_fixed_retail_replies_reject_previous_divergences(self):
        cases = [("t4_dmem_alias", f"643 mode {mode} rc 0 errno 0 cf 0",
                  f"643 mode {mode} rc -1 errno 22 cf 1") for mode in (0, 3)]
        cases += [("t4_dmem_alias", f"{stage} rc 0 errno 0 raw 0 cf 0",
                   f"{stage} rc -1 errno 13 raw d cf 1")
                  for stage in ("ordinary-hole", "ordinary-already-released")]
        cases += [("t4_dmem_alloc", "rc 12 cf 1 start 8200000 size a5a5a5a5a5a5a5a5",
                   "rc 0 cf 0 start 8200000 size 0")]
        for name, before, after in cases:
            self.change(name, before, after)
        self.change("t4_dmem_alloc", "rc 12 cf 1 start 8200000 size a5a5a5a5a5a5a5a5",
                    "rc 12 cf 1 start 8200000 size 0")

    def test_run_merging_and_next_divergences_keep_the_live_allocation_bounds(self):
        result = self.change("t4_dmem_alloc", "type hole-anchor token 10000 rc 0 cf 0 start 0 end 1c000",
                             "type hole-anchor token 10000 rc 0 cf 0 start 10000 end 1c000", True)
        self.assertTrue(any("DIRECT_RUN_OR_NEXT [op-gf6.7.14]" in d for d in result.divergences))
        self.change("t4_dmem_alloc", "type hole-anchor token 10000 rc 0 cf 0 start 0 end 1c000",
                    "type hole-anchor token 10000 rc 0 cf 0 start 10000 end 20000")
        self.change("t4_dmem_alloc", "type hole-anchor token 10000 rc 0 cf 0 start 0 end 1c000 type 3",
                    "type hole-anchor token 10000 rc 0 cf 0 start 10000 end 1c000 type 0")

    def test_entire_572_current_vm_matrix_reports_divergences(self):
        name = "t4_vq_bytes"
        log, error = [], None
        for line in self.log(name):
            header = re.search(r"572 ([\w-]+) va \w+ flags \d+ size (\d+)", line)
            if header:
                stage, size = header[1], int(header[2])
                error = 22 if size != 72 else (45 if stage.startswith(("flexible", "system-flexible", "stack")) else None)
                if error:
                    line = re.sub(r"rc \d+ errno \d+ cf [01]", f"rc {error} errno {error} cf 1", line)
            if "572 bytes " in line:
                head, words = line.split(" words ")
                if error:
                    line = head + " words " + " ".join([memory.POISON] * len(words.split()))
                elif "offset 32 " in line and ("default " in line or "reserved " in line or "bytes hole flags 1 " in line):
                    flags = 1 if "reserved " in line or "bytes hole " in line else 0x12
                    line = head + f" words {flags:x} 0 0 0"
            log.append(line)
        result = self.good(name, log)
        self.assertTrue(any("VQ_RESERVATION_FLAGS" in d for d in result.divergences))
        self.assertTrue(any("VQ_SIZE_OR_KIND" in d for d in result.divergences))
        self.assertTrue(any("VQ_UNWRITTEN_REPLY" in d for d in result.divergences))

    def test_munlock_cleanup_alternate_is_coupled_to_success(self):
        name = "t4_flex_charge"
        log = [line.replace("munlock rc -1 errno 22 raw 16 cf 1", "munlock rc 0 errno 0 raw 0 cf 0")
               .replace("done cleanup-ok 0", "done cleanup-ok 1") for line in self.log(name)]
        result = self.good(name, log)
        self.assertEqual(len(result.divergences), 2)
        self.change(name, "done cleanup-ok 0", "done cleanup-ok 1")
        self.change(name, "munlock rc -1 errno 22 raw 16 cf 1", "munlock rc 0 errno 0 raw 0 cf 0")

    def test_572_unsupported_replies_require_every_poison_word_and_canary(self):
        name = "t4_vq_bytes"
        log = self.log(name)
        start = next(i for i, line in enumerate(log) if "572 flexible va " in line)
        log[start] = log[start].replace("rc 0 errno 0 cf 0", "rc 45 errno 45 cf 1")
        for i in range(start+1, start+4):
            head, words = log[i].split(" words ")
            log[i] = head + " words " + " ".join([memory.POISON] * len(words.split()))
        result = self.good(name, log)
        self.assertEqual(len(result.divergences), 4)
        for i in range(start, start+5):
            bad = list(log)
            bad[i] += " unexpected"
            self.assertTrue(self.compare(name, bad).problems)

    def test_gate_runs_all_six_and_saves_the_report(self):
        for name in memory.EXPERIMENTS:
            self.assertIn(name, title.EXPERIMENTS)
            self.assertTrue(title.expected_path(name).endswith(".expected"))
            runner = run.Run(None)
            with tempfile.TemporaryDirectory() as out:
                runner.out = out
                def step(cmd, timeout):
                    self.assertIn(f"'{name}' > /data/opexp.cfg", cmd)
                    statuses = ("title-swap-rc=0", "title-done=1", "title-alive=1",
                                "title-left=0", "title-restore-rc=0")
                    log = self.log(name)
                    if name == "t4_dmem_ctx":
                        log = [line.replace("width 12 guards 1", "width 8 guards 1") for line in log]
                    return "\n".join(statuses + tuple("title-log: " + line for line in log))
                runner.sh = step
                output = io.StringIO()
                with contextlib.redirect_stdout(output):
                    title.check_experiment(runner, {"staged": True}, run.rc_of, run.J, name)
                self.assertEqual([ok for _, ok, _ in runner.results], [True, True])
                self.assertEqual(runner.skipped, [])
                report = Path(out, "runs", f"title-{name}", "retail-oracle.txt")
                self.assertIn("BUILD_STAMP", report.read_text())
                if name == "t4_dmem_ctx":
                    self.assertIn("known divergence S7_OID_WIDTH [op-gf6.7.11]", output.getvalue())
                    self.assertIn("known divergence S7_OID_WIDTH [op-gf6.7.11]", report.read_text())


if __name__ == "__main__":
    unittest.main()
