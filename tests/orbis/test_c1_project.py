# SPDX-License-Identifier: BSD-2-Clause
"""Invented worksheet arithmetic only: no C1 measurements, guests or Sony data."""

from copy import deepcopy
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest

import c1_project as c1


MS = 1_000_000
SECOND = 1_000_000_000
PIN = "invented-manifest-v1"


def t(unit, value=None, **kwargs):
    return c1.term(unit, value, pin=PIN, confidence="ASSUMED" if value is not None else "UNKNOWN",
                   source="ASSUMED: invented arithmetic fixture, never C1 data", **kwargs)


def node(name, milliseconds, depends=()):
    return {"id": name, "depends": list(depends), "services": [], "exits": [],
            "services_zero_count": t("count", 0), "exits_zero_count": t("count", 0),
            "exec_map_bind_ns": t("ns", milliseconds * MS),
            "compile_critical_ns": t("ns", 0), "kernel_native_ns": t("ns", 0),
            "orbis_handler_delta_ns": t("ns", 0), "unaccelerated_ns": t("ns", 0),
            "I_interp": t("count", 0), "q_interp_ns": t("ns", 0),
            "I_compiled": t("count", 0), "q_x_c_ns": t("ns", 0)}


def example(r=0.7):
    """Packet's 40/28/2 and 80/60/3 ms examples; owner F_boot=1."""
    document = c1.template()
    document.update(pin=PIN, data_kind="ASSUMED_EXAMPLE")
    for limit in document["owner_limits"].values():
        limit["pin"] = PIN
    for row in document["correctness"]:
        row.update(status="included", strategy="invented complete strategy", delta=t("ratio", 0))
    document["combined_correctness_factor"] = t("ratio", 1)
    for row, (g, u, o) in zip(document["frames"], ((40, 28, 2), (80, 60, 3), (80, 60, 3))):
        row.update(availability="available", reason="invented critical-path example",
                   G_tcg_ns=t("ns", g * MS), U_tcg_ns=t("ns", u * MS), K_tcg_ns=t("ns", (g-u) * MS),
                   I_user=t("count", 1000), frame_elapsed_ns=t("ns", (g+10) * MS),
                   off_cpu_dependency_ns=t("ns", 0), pacing_io_ns=t("ns", 10 * MS),
                   r=t("ratio", r), mix_factor=t("ratio", 1), K_native_hvf_ns=t("ns", o * MS),
                   orbis_handler_delta_ns=t("ns", 0), compile_critical_ns=t("ns", 0), services=[], exits=[],
                   services_zero_count=t("count", 0), exits_zero_count=t("count", 0))
    document["boot"].update(baseline_ns=t("ns", 60 * SECOND), factor=t("ratio", 1))
    for scenario in document["boot"]["scenarios"]:
        scenario.update(nodes=[node("ShellUI", 90_000)], sink="ShellUI",
                        aot_coverage=t("ratio", 0), aot_cache_bytes=t("bytes", 0))
    document["translator_memory_bytes"] = {"4": t("bytes", c1.GIB), "8": t("bytes", 2 * c1.GIB)}
    return document


class ProjectionTests(unittest.TestCase):
    def test_generated_sparse_program_omits_detail_probes_and_aggregations(self):
        probes = ("sched:::on-cpu", "sched:::off-cpu", "profile-997",
                  "syscall:orbis::entry", "syscall:orbis::return")
        for detail in (0, 1):
            with self.subTest(detail=detail), contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(c1.main(["--baseline-program", "--detail", str(detail)]), 0)
            program = out.getvalue()
            self.assertNotIn("C1_DETAIL_", program)
            self.assertNotIn("@DETAIL@", program)
            self.assertIn(f"$2 != {detail}", program)
            for probe in probes:
                self.assertEqual(probe in program, bool(detail), probe)
            for aggregate in ("@c1_samples", "@c1_calls", "@c1_svc_elapsed"):
                self.assertEqual(aggregate in program, bool(detail), aggregate)
            for probe in ("proc:::create", "proc:::exec-success", "proc:::exit",
                          "fbt::orbis_dce_flip:return", "tick-1s", "BEGIN", "END", "ERROR"):
                self.assertIn(probe, program)
        with self.assertRaisesRegex(ValueError, "detail"):
            c1.baseline_program(2)

    def test_worked_frame_examples_both_budgets(self):
        report = c1.analyze(example())
        ui, game = (report["frames"][n] for n in ("UI", "gameplay"))
        self.assertEqual(ui["G_x_ns"]["central"], 21.6 * MS)
        self.assertEqual(game["G_x_ns"]["central"], 45 * MS)
        self.assertEqual([r["budget_ns"] for r in ui["budgets"]], list(c1.BUDGETS))
        self.assertEqual([r["fit"] for r in ui["budgets"]], [True, False])
        self.assertEqual([r["fit"] for r in game["budgets"]], [False, False])
        for row, required in zip(ui["budgets"], (18/28, 14.7/28)):
            self.assertAlmostEqual(row["required_r_c"]["central"], required)
        for row, required in zip(game["budgets"], (30.3/60, 13.7/60)):
            self.assertAlmostEqual(row["required_r_c"]["central"], required)
        self.assertTrue(report["historical_advisory"]["old_C1_trigger"])
        self.assertFalse(report["historical_advisory"]["binding"])

    def test_worked_optimization_half_vs_budget(self):
        report = c1.analyze(example(0.5))
        ui, game = (report["frames"][n] for n in ("UI", "gameplay"))
        self.assertEqual(ui["G_x_ns"]["central"], 16 * MS)
        self.assertEqual(game["G_x_ns"]["central"], 33 * MS)
        self.assertEqual([r["pass_gain"] for r in game["budgets"]], [True, False])
        self.assertFalse(report["historical_advisory"]["old_C1_trigger"])

    def test_equality_passes_half_budget_and_owner_boot(self):
        document = example(0.5)
        ui = document["frames"][0]
        ui.update(G_tcg_ns=t("ns", 66_600_000), U_tcg_ns=t("ns", 46_600_000),
                  K_tcg_ns=t("ns", 20 * MS), K_native_hvf_ns=t("ns", 10 * MS))
        document["boot"]["baseline_ns"] = t("ns", 90 * SECOND)
        report = c1.analyze(document)
        row = report["frames"]["UI"]["budgets"][0]
        self.assertEqual(row["headroom_ns"]["central"], 0)
        self.assertTrue(row["half"])
        self.assertTrue(row["fit"])
        self.assertTrue(report["boot"]["JIT"]["boot_pass"])
        self.assertFalse(report["boot"]["JIT"]["boot_miss"])

    def test_one_frame_failure_is_not_historical_trigger(self):
        document = example()
        document["frames"][1]["r"] = t("ratio", 0.5)
        report = c1.analyze(document)
        self.assertTrue(report["frames"]["UI"]["miss_half"])
        self.assertFalse(report["historical_advisory"]["old_C1_trigger"])

    def test_boot_example_and_unknown_factor(self):
        document = example()
        worksheet = c1.Worksheet(document)
        boot = worksheet.boot(document["boot"]["scenarios"][0], c1.exact(120 * SECOND), c1.exact(2))
        self.assertEqual(boot["target_ns"]["central"], 60 * SECOND)
        self.assertTrue(boot["boot_miss"])
        # The historical example is supported as pure arithmetic, not a new owner rule.
        document["boot"]["factor"] = t("ratio", 2)
        with self.assertRaisesRegex(ValueError, "above bound"):
            c1.analyze(document)
        document["boot"]["factor"] = t("ratio", low=1)
        report = c1.analyze(document)
        self.assertEqual(report["historical_advisory"]["old_C1_trigger"], c1.UNKNOWN)
        self.assertEqual(report["state"], "PARTIAL BOUNDS")

    def test_unknown_nonnegative_cost_preserves_amdahl_failure(self):
        document = example(0.8)
        document["frames"][0]["K_native_hvf_ns"] = t("ns")
        report = c1.analyze(document)
        ui = report["frames"]["UI"]
        self.assertEqual(ui["G_x_ns"]["low"], 22.4 * MS)
        self.assertIsNone(ui["G_x_ns"]["high"])
        self.assertTrue(ui["miss_half"])
        self.assertEqual(ui["budgets"][0]["fit"], c1.UNKNOWN)
        self.assertTrue(report["historical_advisory"]["old_C1_trigger"])

    def test_unavailable_gameplay_never_becomes_title(self):
        document = example()
        document["frames"][1].update(availability="unavailable", reason="gameplay unreachable")
        report = c1.analyze(document)
        self.assertEqual(report["historical_advisory"]["old_C1_trigger"], c1.UNKNOWN)
        self.assertEqual(report["state"], "PARTIAL BOUNDS")
        self.assertIn("gameplay unreachable", c1.render(report))

    def test_unavailable_zero_user_frame_has_no_overhead_verdict(self):
        for overhead in (0, 50 * MS):
            document = example()
            document["frames"][0].update(
                availability="unavailable", reason="invented placeholder",
                U_tcg_ns=t("ns", 0), K_tcg_ns=t("ns", 40 * MS),
                K_native_hvf_ns=t("ns", overhead))
            for budget in c1.analyze(document)["frames"]["UI"]["budgets"]:
                self.assertEqual(budget["zero_user_overhead_fits"], c1.UNKNOWN)

    def test_interval_crossing_is_inconclusive(self):
        document = example()
        document["frames"][0]["r"].update(low=0.4, high=0.8)
        report = c1.analyze(document)
        self.assertEqual(report["frames"]["UI"]["miss_half"], c1.UNKNOWN)
        self.assertEqual(report["state"], "INCONCLUSIVE")

    def test_zero_user_and_impossible_required_ratio(self):
        document = example()
        ui = document["frames"][0]
        ui.update(U_tcg_ns=t("ns", 0), K_tcg_ns=t("ns", 40 * MS), K_native_hvf_ns=t("ns", 21 * MS))
        report = c1.analyze(document)
        row = report["frames"]["UI"]["budgets"][0]
        self.assertTrue(row["no_nonnegative_r_can_fit"])
        self.assertFalse(row["zero_user_overhead_fits"])
        ui.update(U_tcg_ns=t("ns", 28 * MS), K_tcg_ns=t("ns", 12 * MS))
        row = c1.analyze(document)["frames"]["UI"]["budgets"][0]
        self.assertAlmostEqual(row["required_r_c"]["central"], -1/28)

    def test_signed_deltas_retained_physical_costs_reject_negative(self):
        document = example()
        document["signed_deltas_ns"]["invented_overhead"] = t("ns", -853.78, low=None)
        report = c1.analyze(document)
        self.assertEqual(report["signed_deltas_ns"]["invented_overhead"]["central"], -853.78)
        document["frames"][0]["K_native_hvf_ns"] = t("ns", -1)
        with self.assertRaisesRegex(ValueError, "physical bound"):
            c1.analyze(document)

    def test_included_features_and_interactions_are_not_double_charged(self):
        document = example()
        report = c1.analyze(document)
        self.assertEqual(report["frames"]["UI"]["r_c"]["central"], 0.7)
        coverage = document["correctness"][0]
        coverage.update(status="residual", delta=t("ratio", 0.1))
        document["combined_correctness_factor"] = t("ratio", 1.3)
        report = c1.analyze(document)
        self.assertAlmostEqual(report["frames"]["UI"]["r_c"]["low"], 0.77)
        self.assertAlmostEqual(report["frames"]["UI"]["r_c"]["high"], 0.91)
        document["correctness"].append(deepcopy(coverage))
        with self.assertRaisesRegex(ValueError, "every required feature once"):
            c1.analyze(document)

    def test_proxy_unknown_is_not_a_free_real_xi_gate(self):
        document = example()
        service = {"class": "invented_getpid", "scope": "publication_native_svc_proxy",
                   "accounting": "incremental_above_handler", "count": t("count", 100),
                   "increment_ns": t("ns", 10), "uncovered_ns": t("ns")}
        document["frames"][0]["services"] = [service]
        self.assertIsNone(c1.analyze(document)["frames"]["UI"]["G_x_ns"]["high"])
        service["uncovered_ns"] = t("ns", 0)
        with self.assertRaisesRegex(ValueError, "unknown XI delta"):
            c1.analyze(document)
        service.update(scope="real_xi")
        self.assertEqual(c1.analyze(document)["frames"]["UI"]["overhead_ns"]["central"], 2 * MS + 1000)
        service["accounting"] = "complete_roundtrip_including_handler"
        with self.assertRaisesRegex(ValueError, "reconcile"):
            c1.analyze(document)

    def test_boot_dag_parallel_paths_and_explicit_sink(self):
        document = example()
        jit = document["boot"]["scenarios"][0]
        jit.update(nodes=[node("start", 10), node("a", 20, ["start"]), node("b", 40, ["start"]),
                          node("ShellUI", 5, ["a", "b"]), node("unrelated_background", 500)])
        boot = c1.analyze(document)["boot"]["JIT"]
        self.assertEqual(boot["T_x_ns"]["central"], 55 * MS)
        self.assertEqual(boot["critical_paths"]["central"], ["start", "b", "ShellUI"])
        jit["nodes"][0]["depends"] = ["ShellUI"]
        with self.assertRaisesRegex(ValueError, "cycle"):
            c1.analyze(document)

    def test_boot_dag_known_lower_bound_survives_unknown_predecessor(self):
        document = example()
        jit = document["boot"]["scenarios"][0]
        unknown = node("unknown", 0)
        unknown["exec_map_bind_ns"] = t("ns", low=None)
        jit["nodes"] = [node("known", 90_000), unknown,
                        node("ShellUI", 0, ["unknown", "known"])]
        boot = c1.analyze(document)["boot"]["JIT"]
        self.assertEqual(boot["T_x_ns"], {"low": 90 * SECOND, "central": None, "high": None})
        self.assertEqual(boot["critical_paths"]["low"], ["known", "ShellUI"])
        self.assertEqual(boot["critical_paths"]["high"], c1.UNKNOWN)
        self.assertTrue(boot["boot_miss"])
        self.assertFalse(boot["boot_pass"])

    def test_empty_boundaries_require_sourced_zero_count_in_frames_and_boot(self):
        for location in ("frame", "boot"):
            for kind in ("services", "exits"):
                with self.subTest(location=location, kind=kind):
                    document = example()
                    container = (document["frames"][0] if location == "frame" else
                                 document["boot"]["scenarios"][0]["nodes"][0])
                    del container[kind + "_zero_count"]
                    report = c1.analyze(document)
                    result = (report["frames"]["UI"]["overhead_ns"] if location == "frame" else
                              report["boot"]["JIT"]["T_x_ns"])
                    self.assertIsNone(result["high"])
                    self.assertTrue(any("empty list" in gap for gap in report["missing_inputs"]))
                    self.assertEqual(report["state"], "PARTIAL BOUNDS")
                    container[kind + "_zero_count"] = t("count", 0)
                    self.assertFalse(c1.analyze(document)["missing_inputs"])
                    container[kind + "_zero_count"]["source"] = ""
                    with self.assertRaisesRegex(ValueError, "source required"):
                        c1.analyze(document)

    def test_empty_boundary_unknown_count_is_not_zero(self):
        document = example()
        document["frames"][0]["services_zero_count"] = t("count")
        self.assertIsNone(c1.analyze(document)["frames"]["UI"]["overhead_ns"]["high"])
        document["frames"][0]["services_zero_count"] = t("count", 1)
        with self.assertRaisesRegex(ValueError, "exact zero count"):
            c1.analyze(document)

    def test_boot_prices_interpreter_and_critical_compile_once(self):
        document = example()
        jit = document["boot"]["scenarios"][0]["nodes"][0]
        jit.update(exec_map_bind_ns=t("ns", 10), I_interp=t("count", 100), q_interp_ns=t("ns", 2),
                   I_compiled=t("count", 1000), q_x_c_ns=t("ns", 1), compile_critical_ns=t("ns", 30))
        self.assertEqual(c1.analyze(document)["boot"]["JIT"]["T_x_ns"]["central"], 1240)

    def test_memory_and_cache_owner_limits_at_equality(self):
        document = example()
        document["boot"]["scenarios"][2]["aot_cache_bytes"] = t("bytes", 2 * c1.GIB)
        report = c1.analyze(document)
        self.assertTrue(all(row["fits"] for row in report["memory"]))
        self.assertTrue(report["boot"]["AOT"]["aot_cache_fits"])
        document["translator_memory_bytes"]["4"] = t("bytes", c1.GIB + 1)
        document["boot"]["scenarios"][2]["aot_cache_bytes"] = t("bytes", 2 * c1.GIB + 1)
        report = c1.analyze(document)
        self.assertFalse(report["memory"][0]["fits"])
        self.assertFalse(report["boot"]["AOT"]["aot_cache_fits"])

    def test_owner_limits_are_explicit_sourced_inputs(self):
        document = example()
        report = c1.analyze(document)
        for limit in document["owner_limits"].values():
            self.assertEqual(limit["source"], c1.OWNER_LIMIT_SOURCE)
        self.assertIn(c1.OWNER_LIMIT_SOURCE, c1.render(report))
        self.assertEqual(report["memory"][0]["limit_bytes"]["central"], c1.GIB)
        document["owner_limits"]["translator_memory_share"] = t("ratio", 0.125)
        document["owner_limits"]["aot_cache_bytes"] = t("bytes", c1.GIB)
        document["boot"]["scenarios"][2]["aot_cache_bytes"] = t("bytes", 2 * c1.GIB)
        report = c1.analyze(document)
        self.assertFalse(report["memory"][0]["fits"])
        self.assertFalse(report["boot"]["AOT"]["aot_cache_fits"])

    def test_missing_or_unknown_owner_limits_report_unknown(self):
        for key, unit in (("aot_cache_bytes", "bytes"), ("translator_memory_share", "ratio")):
            for missing in (True, False):
                with self.subTest(key=key, missing=missing):
                    document = example()
                    if missing:
                        del document["owner_limits"][key]
                    else:
                        document["owner_limits"][key] = t(unit)
                    report = c1.analyze(document)
                    fits = ([row["aot_cache_fits"] for row in report["boot"].values()]
                            if key == "aot_cache_bytes" else [row["fits"] for row in report["memory"]])
                    self.assertEqual(fits, [c1.UNKNOWN] * len(fits))
                    self.assertEqual(report["state"], "PARTIAL BOUNDS")
        document = example()
        del document["owner_limits"]
        self.assertEqual(c1.analyze(document)["memory"][0]["fits"], c1.UNKNOWN)

    def test_finite_memory_threshold_crossing_is_inconclusive(self):
        document = example()
        document["translator_memory_bytes"]["4"].update(low=c1.GIB - 1, high=c1.GIB + 1)
        report = c1.analyze(document)
        self.assertEqual(report["memory"][0]["fits"], c1.UNKNOWN)
        self.assertEqual(report["state"], "INCONCLUSIVE")

    def test_aot_coverage_cannot_make_compilation_free(self):
        document = example()
        document["boot"]["scenarios"][2]["aot_coverage"] = t("ratio", 1)
        report = c1.analyze(document)
        self.assertEqual(report["boot"]["AOT"]["T_x_ns"], report["boot"]["JIT"]["T_x_ns"])

    def test_optimization_requires_measured_matched_effect_and_recompute(self):
        document = example()
        change = {"name": "invented measured compiler change", "matched_runs": True,
                  "measured_effect": t("ns", -100), "after": example(0.5)}
        change["measured_effect"]["confidence"] = "MEASURED"  # authored metadata only
        document["optimizations"] = [change]
        report = c1.analyze(document)
        self.assertTrue(report["historical_advisory"]["optimization_exception"])
        self.assertFalse(report["historical_advisory"]["recommend_early_stop_advisory_only"])
        # A loop speedup cannot ignore a new compile stall on both frame paths.
        for row in change["after"]["frames"]:
            row["compile_critical_ns"] = t("ns", 20 * MS)
        report = c1.analyze(document)
        self.assertFalse(report["historical_advisory"]["optimization_exception"])
        self.assertTrue(report["historical_advisory"]["recommend_early_stop_advisory_only"])
        change["matched_runs"] = False
        self.assertFalse(c1.analyze(document)["historical_advisory"]["optimization_exception"])

    def test_optimization_cannot_replace_baseline_or_hide_missing_gameplay(self):
        document = example()
        effect = t("ns", -100)
        effect["confidence"] = "MEASURED"
        document["optimizations"] = [{"name": "invented", "matched_runs": True,
                                      "measured_effect": effect, "after": example(0.5)}]
        document["optimizations"][0]["after"]["frames"][1]["G_tcg_ns"] = t("ns", 200 * MS)
        with self.assertRaisesRegex(ValueError, "baseline work"):
            c1.analyze(document)

    def test_mixed_pin_missing_source_nonfinite_and_units_rejected(self):
        for field, value in (("pin", "other-pin"), ("source", ""), ("unit", "ms"), ("high", float("inf"))):
            document = example()
            document["frames"][0]["r"][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                c1.analyze(document)

    def test_template_unknown_propagation_and_cli_roundtrip(self):
        document = c1.template()
        report = c1.analyze(document)
        self.assertEqual(report["state"], "PARTIAL BOUNDS")
        self.assertEqual(report["historical_advisory"]["old_C1_trigger"], c1.UNKNOWN)
        self.assertIsNone(report["frames"]["UI"]["G_x_ns"]["high"])
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "worksheet.json"
            path.write_text(json.dumps(document))
            with contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(c1.main([str(path), "--format", "json"]), 0)
            self.assertEqual(json.loads(out.getvalue())["state"], "PARTIAL BOUNDS")
            path.write_text("{}")
            with contextlib.redirect_stderr(io.StringIO()) as err:
                self.assertEqual(c1.main([str(path)]), 2)
            self.assertIn("invalid C1 worksheet", err.getvalue())

    def test_eventual_direct_metric_does_not_define_clearly(self):
        document = example()
        document["direct_title"] = {"drawing_disabled": True, "matched_phase": "invented title phase",
                                    "tcg": {"flips": t("count", 120), "elapsed_ns": t("ns", 120 * SECOND)},
                                    "hvf": {"flips": t("count", 240), "elapsed_ns": t("ns", 120 * SECOND)}}
        direct = c1.analyze(document)["direct_title"]
        self.assertEqual(direct["speedup"]["central"], 2)
        self.assertEqual(direct["difference_flips_s"]["central"], 1)
        self.assertEqual(direct["clear_win"], "OWNER JUDGMENT")


if __name__ == "__main__":
    unittest.main()
