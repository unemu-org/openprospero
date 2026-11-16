#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""S32 C1 interval worksheet, never a measurement collector or an ADR verdict.

All durations are ns; counts, ratios and bytes have explicit units. Input terms
carry low/central/high, source, pin and confidence. None means UNKNOWN, not zero.
The pin identifies a *frozen complete invocation manifest*, not only x86jit.
This analysis schema is independent of H's raw-record protocol: the supervisor
must reconcile matched runs, cost ownership and causal paths before filling it.

Usage: c1_project.py --template > /private/tmp/m2t2/M/worksheet.json
       c1_project.py worksheet.json [--format text|json]
       c1_project.py --baseline-program --detail 0 > /private/tmp/m2t2/M2/sparse.d

Empty services/exits lists need a sourced services_zero_count/exits_zero_count
term (count, exactly zero) on the same frame or boot node. Otherwise their cost
is UNKNOWN. Owner limits are sourced terms under owner_limits; missing limits
remain UNKNOWN rather than falling back to a policy constant.

The template is deliberately incomplete. Even a COMPLETE PROJECTION is not a
certified C1 measurement. Raw records and supervisor sign-off remain necessary.
"""

import argparse
from copy import deepcopy
from dataclasses import asdict, dataclass
import json
import math
from pathlib import Path
import sys


SCHEMA = "s32-c1-projection-v1"
UNKNOWN = "UNKNOWN"
BUDGETS = (33_300_000, 16_700_000)
GIB = 1024 ** 3
COVERAGE = (
    "trap_sites", "live_flags", "exact_gpr_recovery", "back_exit_checks",
    "chain_exit_checks", "fences", "frame_pointers", "fpcr", "ordering",
)
SCENARIOS = ("JIT", "TIERED", "AOT")
CONFIDENCE = ("MEASURED", "BOUNDED", "ASSUMED", "UNKNOWN")
OWNER_LIMIT_SOURCE = "READ: owner decisions 2026-11-06, bead op-xe1.26.5.2"


def baseline_program(detail):
    """Generate D source without enabling any detail probes in sparse mode."""
    if detail not in (0, 1):
        raise ValueError("detail must be 0 or 1")
    source = Path(__file__).with_name("c1_baseline.d").read_text()
    parts = source.split("/* C1_DETAIL_BEGIN */")
    program = [parts[0]]
    for part in parts[1:]:
        clause, rest = part.split("/* C1_DETAIL_END */", 1)
        if detail:
            program.append(clause)
        program.append(rest)
    return "".join(program).replace("@DETAIL@", str(detail))


@dataclass(frozen=True)
class Span:
    low: float | None
    central: float | None
    high: float | None

    @property
    def finite(self):
        return self.low is not None and self.high is not None


def exact(value):
    return Span(value, value, value)


def add(*values):
    def total(key):
        parts = [getattr(v, key) for v in values]
        return None if None in parts else sum(parts)
    return Span(*(total(k) for k in ("low", "central", "high")))


def multiply(a, b):
    """Nonnegative quantities only; in particular 0 * UNKNOWN is exactly 0."""
    def product(x, y):
        if x == 0 or y == 0:
            return 0
        return None if x is None or y is None else x * y
    return Span(*(product(getattr(a, k), getattr(b, k))
                  for k in ("low", "central", "high")))


def subtract(a, b):
    def difference(x, y):
        return None if x is None or y is None else x - y
    return Span(difference(a.low, b.high), difference(a.central, b.central),
                difference(a.high, b.low))


def divide(a, b):
    # Used for positive clocks/rates and required-r sensitivity. A possible zero
    # denominator has no finite upper bound; no invented nominal denominator.
    def quotient(x, y):
        return None if x is None or y is None or y <= 0 else x / y
    return Span(quotient(a.low, b.high), quotient(a.central, b.central),
                quotient(a.high, b.low))


def greater(a, b):
    if a.low is not None and b.high is not None and a.low > b.high:
        return True
    if a.high is not None and b.low is not None and a.high <= b.low:
        return False
    return UNKNOWN


def negate(value):
    return UNKNOWN if value == UNKNOWN else not value


def conjunction(*values):
    if False in values:
        return False
    return UNKNOWN if UNKNOWN in values else True


def minimum(a, b):
    def bound(x, y):
        return min(x, y) if x is not None and y is not None else (
            x if y is None else y)
    # low=None means unbounded below, high=None unbounded above.
    low = None if a.low is None or b.low is None else min(a.low, b.low)
    central = None if a.central is None or b.central is None else min(a.central, b.central)
    return Span(low, central, bound(a.high, b.high))


def envelope(a, b):
    """Conservative product-vs-combined interaction envelope; nominal is combined."""
    return Span(None if a.low is None or b.low is None else min(a.low, b.low),
                b.central, None if a.high is None or b.high is None else max(a.high, b.high))


class Worksheet:
    def __init__(self, document):
        if document.get("schema") != SCHEMA:
            raise ValueError("unsupported worksheet schema")
        if document.get("data_kind") not in (
                "ASSUMED_TEMPLATE", "ASSUMED_EXAMPLE", "SUPERVISOR_INPUTS"):
            raise ValueError("data_kind must distinguish assumed inputs")
        self.doc = document
        self.pin = document["pin"]
        if not isinstance(self.pin, str) or not self.pin.strip():
            raise ValueError("pin must name the frozen invocation manifest")
        self.gaps = []

    def term(self, item, unit, label, floor=0, ceiling=None):
        if not isinstance(item, dict) or item.get("unit") != unit:
            raise ValueError(f"{label}: expected unit {unit}")
        for key in ("low", "central", "high", "source", "pin", "confidence"):
            if key not in item:
                raise ValueError(f"{label}: missing {key}")
        if not isinstance(item["source"], str) or not item["source"].strip():
            raise ValueError(f"{label}: source required even for UNKNOWN")
        if item["pin"] != self.pin:
            raise ValueError(f"{label}: mixed manifest/pin")
        if item["confidence"] not in CONFIDENCE:
            raise ValueError(f"{label}: invalid confidence")
        values = [item[k] for k in ("low", "central", "high")]
        for value in values:
            if value is not None and (isinstance(value, bool) or
                    not isinstance(value, (int, float)) or not math.isfinite(value)):
                raise ValueError(f"{label}: finite numbers or null required")
            if value is not None and floor is not None and value < floor:
                raise ValueError(f"{label}: below physical bound {floor}")
            if value is not None and ceiling is not None and value > ceiling:
                raise ValueError(f"{label}: above bound {ceiling}")
        known = [v for v in values if v is not None]
        if known != sorted(known):
            raise ValueError(f"{label}: reversed interval")
        if values[1] is not None and (values[0] is None or values[2] is None):
            raise ValueError(f"{label}: nominal requires finite bounds")
        span = Span(*values)
        if item["confidence"] == "UNKNOWN" and span.finite:
            raise ValueError(f"{label}: UNKNOWN confidence needs unresolved bounds")
        if not span.finite:
            self.gaps.append(f"{label}: {item['source']}")
        return span

    def correctness(self):
        rows = self.doc["correctness"]
        if len(rows) != len(COVERAGE) or {r["feature"] for r in rows} != set(COVERAGE):
            raise ValueError("correctness matrix must cover every required feature once")
        factor = exact(1)
        for row in rows:
            status = row["status"]
            if status not in ("included", "residual", "unknown"):
                raise ValueError("invalid correctness status")
            if not row.get("strategy"):
                raise ValueError("name exactly one strategy per feature; alternatives are scenarios")
            delta = self.term(row["delta"], "ratio", row["feature"], floor=-1)
            if status == "included" and delta != exact(0):
                raise ValueError("included correctness feature must have residual zero")
            if status == "unknown" and delta.finite:
                raise ValueError("unknown feature requires unresolved residual bounds")
            factor = multiply(factor, add(exact(1), delta))
        combined = self.term(self.doc["combined_correctness_factor"], "ratio",
                             "all-correctness interaction check")
        return {"product_factor": asdict(factor), "combined_factor": asdict(combined),
                "used_factor": asdict(envelope(factor, combined)), "coverage": rows}

    def boundary(self, rows, label, services=False, zero_count=None):
        if not rows:
            if zero_count is None:
                self.gaps.append(f"{label}: empty list needs sourced zero-count evidence")
                return Span(0, None, None)
            count = self.term(zero_count, "count", label + ".zero_count")
            if count == exact(0):
                return exact(0)
            if count.finite:
                raise ValueError(f"{label}: empty list requires an exact zero count")
            return Span(0, None, None)
        result = exact(0)
        names = set()
        for row in rows:
            name = row["class"]
            if name in names:
                raise ValueError(f"{label}: duplicate boundary class")
            names.add(name)
            count = self.term(row["count"], "count", f"{label}.{name}.count")
            cost = self.term(row["increment_ns"], "ns", f"{label}.{name}.increment")
            if services:
                if row["scope"] not in ("publication_native_svc_proxy", "real_xi"):
                    raise ValueError("service boundary must be explicitly proxy or real_xi")
                if row["accounting"] != "incremental_above_handler":
                    raise ValueError("reconcile full round trips before using incremental costs")
                uncovered = self.term(row["uncovered_ns"], "ns", f"{label}.{name}.uncovered")
                # A bounded integration estimate is allowed, but proxy zero is
                # not evidence that XI is free.
                if row["scope"] == "publication_native_svc_proxy" and uncovered == exact(0):
                    raise ValueError("native-svc proxy cannot erase the unknown XI delta")
                cost = add(cost, uncovered)
            result = add(result, multiply(count, cost))
        return result

    def frame(self, row, factor):
        name = row["name"]
        if row["availability"] not in ("available", "unavailable") or not row.get("reason"):
            raise ValueError("frame availability and reason required")
        if row["cost_ownership"] != "user_excludes_boundaries_kernel_includes_handlers":
            raise ValueError("frame costs need reconciled boundary/handler ownership")
        # These remain distinct observations, even when they do not enter G_x.
        values = {key: self.term(row[key], unit, f"{name}.{key}") for key, unit in (
            ("G_tcg_ns", "ns"), ("U_tcg_ns", "ns"), ("K_tcg_ns", "ns"),
            ("I_user", "count"), ("frame_elapsed_ns", "ns"),
            ("off_cpu_dependency_ns", "ns"), ("pacing_io_ns", "ns"),
            ("r", "ratio"), ("mix_factor", "ratio"),
            ("K_native_hvf_ns", "ns"), ("orbis_handler_delta_ns", "ns"),
            ("compile_critical_ns", "ns"))}
        # G is critical-path U+K, never summed per-vCPU time or inverse flip rate.
        uk = add(values["U_tcg_ns"], values["K_tcg_ns"])
        g = values["G_tcg_ns"]
        if (greater(uk, g) is True or greater(g, uk) is True):
            raise ValueError(f"{name}: G_tcg interval incompatible with U+K")
        rc = multiply(multiply(values["r"], factor), values["mix_factor"])
        user = multiply(values["U_tcg_ns"], rc)
        overhead = add(values["K_native_hvf_ns"], values["orbis_handler_delta_ns"],
                       self.boundary(row["services"], name + ".svc", services=True,
                                     zero_count=row.get("services_zero_count")),
                       self.boundary(row["exits"], name + ".exits",
                                     zero_count=row.get("exits_zero_count")),
                       values["compile_critical_ns"])
        gx = add(user, overhead)
        half_target = multiply(g, exact(0.5))
        half = negate(greater(gx, half_target))
        budgets = []
        for budget in BUDGETS:
            target = minimum(exact(budget), half_target)
            remaining = subtract(target, overhead)
            u = values["U_tcg_ns"]
            # Negative required r is retained: it means no nonnegative r can fit.
            # Signed numerator / positive denominator needs all four corners.
            if u.low is not None and u.low > 0 and remaining.finite and u.finite:
                corners = [x / y for x in (remaining.low, remaining.high)
                           for y in (u.low, u.high)]
                required = Span(min(corners),
                                None if remaining.central is None or u.central is None
                                else remaining.central / u.central, max(corners))
            else:
                required = Span(None, None, None)
            fit = negate(greater(gx, exact(budget)))
            budgets.append({"budget_ns": budget, "need": greater(g, exact(budget)),
                            "half": half, "fit": fit,
                            "pass_gain": conjunction(half, fit),
                            "headroom_ns": asdict(subtract(exact(budget), gx)),
                            "required_r_c": asdict(required),
                            "zero_user_overhead_fits": negate(greater(overhead, target))
                            if u == exact(0) else None,
                            "no_nonnegative_r_can_fit": greater(exact(0), remaining)})
        if row["availability"] == "unavailable":
            self.gaps.append(f"{name}: unavailable: {row['reason']}")
            # A placeholder never serves as evidence for either a pass or fail.
            half = UNKNOWN
            for budget in budgets:
                for key in ("need", "half", "fit", "pass_gain", "no_nonnegative_r_can_fit",
                            "zero_user_overhead_fits"):
                    budget[key] = UNKNOWN
        return {"name": name, "availability": row["availability"], "reason": row["reason"],
                "G_tcg_ns": asdict(g), "r_c": asdict(rc), "user_lower_bound_ns": asdict(user),
                "overhead_ns": asdict(overhead), "G_x_ns": asdict(gx),
                "miss_half": negate(half), "budgets": budgets,
                "wait_policy": "dependency/pacing observations retained; never scaled by r"}

    def boot(self, scenario, baseline, factor):
        nodes = scenario["nodes"]
        by_id = {n["id"]: n for n in nodes}
        if not nodes or len(by_id) != len(nodes):
            raise ValueError("boot DAG needs unique nonempty nodes")
        finishes, paths, active = {}, {}, set()

        def visit(node_id):
            if node_id in active:
                raise ValueError("cycle in boot DAG")
            if node_id not in by_id:
                raise ValueError("missing boot dependency")
            if node_id in finishes:
                return
            active.add(node_id)
            node = by_id[node_id]
            if len(set(node["depends"])) != len(node["depends"]):
                raise ValueError("duplicate boot dependency")
            for dep in node["depends"]:
                visit(dep)
            prefix = f"boot.{scenario['name']}.{node_id}"
            t = lambda key, unit="ns": self.term(node[key], unit, prefix + "." + key)
            duration = add(t("exec_map_bind_ns"), multiply(t("I_interp", "count"), t("q_interp_ns")),
                           t("compile_critical_ns"), multiply(t("I_compiled", "count"), t("q_x_c_ns")),
                           t("kernel_native_ns"), t("orbis_handler_delta_ns"),
                           self.boundary(node["services"], prefix + ".svc", services=True,
                                         zero_count=node.get("services_zero_count")),
                           self.boundary(node["exits"], prefix + ".exits",
                                         zero_count=node.get("exits_zero_count")), t("unaccelerated_ns"))
            end, path = [], {}
            for key in ("low", "central", "high"):
                choices = [(getattr(finishes[d], key), paths[d][key]) for d in node["depends"]]
                if key == "low" and choices:
                    # An unknown predecessor cannot erase another branch's
                    # certain lower bound. Upper/nominal still need all paths.
                    known = [(v, p) for v, p in choices if v is not None]
                    wait, chain = max(known, key=lambda c: c[0]) if known else (None, [])
                elif any(v is None for v, _ in choices):
                    wait, chain = None, []
                else:
                    wait, chain = max(choices, key=lambda c: c[0]) if choices else (0, [])
                own = getattr(duration, key)
                end.append(None if wait is None or own is None else wait + own)
                path[key] = chain + [node_id]
            finishes[node_id], paths[node_id] = Span(*end), path
            active.remove(node_id)

        for node_id in by_id:
            visit(node_id)
        sink = scenario["sink"]
        if sink not in finishes:
            raise ValueError("boot DAG needs an explicit ShellUI-ready sink")
        total = finishes[sink]
        critical = {key: paths[sink][key] if getattr(total, key) is not None else UNKNOWN
                    for key in ("low", "central", "high")}
        target = divide(baseline, factor)
        coverage = self.term(scenario["aot_coverage"], "ratio", scenario["name"] + ".aot_coverage", ceiling=1)
        cache = self.term(scenario["aot_cache_bytes"], "bytes", scenario["name"] + ".aot_cache")
        cache_limit = self.owner_limit("aot_cache_bytes", "bytes")
        return {"name": scenario["name"], "conditional": scenario["name"] == "AOT",
                "T_x_ns": asdict(total), "target_ns": asdict(target),
                "boot_pass": negate(greater(total, target)) if factor.finite else UNKNOWN,
                "boot_miss": greater(total, target) if factor.finite else UNKNOWN,
                "critical_paths": critical, "node_finishes_ns": {k: asdict(v) for k, v in finishes.items()},
                "aot_coverage": asdict(coverage), "aot_cache_bytes": asdict(cache),
                "aot_cache_limit_bytes": asdict(cache_limit),
                "aot_cache_fits": negate(greater(cache, cache_limit)) if cache_limit.finite else UNKNOWN,
                "aot_policy": "node census/map/bind/compile costs supplied explicitly; no automatic credit"}

    def owner_limit(self, name, unit, ceiling=None):
        item = self.doc.get("owner_limits", {}).get(name)
        if item is None:
            item = term(unit, pin=self.pin, source=f"UNKNOWN: missing owner_limits.{name}")
        return self.term(item, unit, "owner_limits." + name, ceiling=ceiling)

    def report(self):
        correctness = self.correctness()
        factor = Span(**correctness["used_factor"])
        rows = self.doc["frames"]
        if len(rows) != 3 or {r["name"] for r in rows} != {"UI", "gameplay", "title"}:
            raise ValueError("separate UI, gameplay and title rows required")
        frames = {r["name"]: self.frame(r, factor) for r in rows}
        boot = self.doc["boot"]
        if boot["criterion"] != "translated_arm64_to_ShellUI_no_slower_than_amd64_TCG":
            raise ValueError("boot criterion must preserve owner decision 2026-11-06")
        baseline = self.term(boot["baseline_ns"], "ns", "boot.baseline")
        # An explicitly unknown factor remains unknown. Owner's selected factor
        # is exactly 1, not the superseded example's factor of 2.
        f_boot = self.term(boot["factor"], "ratio", "boot.factor", floor=1, ceiling=1)
        scenarios = boot["scenarios"]
        if len(scenarios) != 3 or {s["name"] for s in scenarios} != set(SCENARIOS):
            raise ValueError("JIT, TIERED and conditional AOT scenarios required")
        boot_results = {s["name"]: self.boot(s, baseline, f_boot) for s in scenarios}
        if boot["primary"] not in SCENARIOS:
            raise ValueError("unknown primary boot scenario")
        memory = []
        if set(self.doc["translator_memory_bytes"]) != {"4", "8"}:
            raise ValueError("translator peak memory at both 4 and 8 GiB required")
        share = self.owner_limit("translator_memory_share", "ratio", ceiling=1)
        for gib in (4, 8):
            peak = self.term(self.doc["translator_memory_bytes"][str(gib)], "bytes", f"memory.{gib}GiB")
            limit = multiply(exact(gib * GIB), share)
            memory.append({"guest_gib": gib, "limit_bytes": asdict(limit), "peak_bytes": asdict(peak),
                           "fits": negate(greater(peak, limit)) if share.finite else UNKNOWN})
        signed = {name: asdict(self.term(t, "ns", "signed_delta." + name, floor=None))
                  for name, t in self.doc.get("signed_deltas_ns", {}).items()}
        primary = boot_results[boot["primary"]]
        old_trigger = conjunction(frames["UI"]["miss_half"], frames["gameplay"]["miss_half"],
                                  primary["boot_miss"])
        direct = {"status": "UNAVAILABLE; real arm64 title integration deferred"}
        if self.doc.get("direct_title") is not None:
            metric = self.doc["direct_title"]
            if metric.get("drawing_disabled") is not True or not metric.get("matched_phase"):
                raise ValueError("direct metric requires matched title phase with drawing disabled")
            rates = {}
            for leg in ("tcg", "hvf"):
                flips = self.term(metric[leg]["flips"], "count", "direct." + leg + ".flips")
                elapsed = self.term(metric[leg]["elapsed_ns"], "ns", "direct." + leg + ".elapsed")
                rates[leg] = multiply(divide(flips, elapsed), exact(1e9))
            direct = {"status": "DIRECT METRIC; owner judges clearly", "unit": "flips/s",
                      "rates": {k: asdict(v) for k, v in rates.items()},
                      "speedup": asdict(divide(rates["hvf"], rates["tcg"])),
                      "difference_flips_s": asdict(subtract(rates["hvf"], rates["tcg"])),
                      "matched_phase": metric["matched_phase"], "clear_win": "OWNER JUDGMENT"}
        finite = not self.gaps
        ambiguous = (old_trigger == UNKNOWN or any(
            b[key] == UNKNOWN for frame in frames.values() for b in frame["budgets"]
            for key in ("half", "fit")) or any(row["fits"] == UNKNOWN for row in memory)
            or any(row[key] == UNKNOWN for row in boot_results.values()
                   for key in ("boot_pass", "aot_cache_fits")))
        state = "PARTIAL BOUNDS" if not finite else "INCONCLUSIVE" if ambiguous else "COMPLETE PROJECTION"
        return {"schema": SCHEMA, "data_kind": self.doc["data_kind"], "pin": self.pin,
                "state": state, "measurement_status": "UNSIGNED; not C1 measurement certification",
                "units": "durations ns; counts count; multipliers ratio; memory bytes",
                "correctness": correctness, "frames": frames, "boot": boot_results,
                "primary_boot_scenario": boot["primary"], "memory": memory,
                "signed_deltas_ns": signed, "direct_title": direct,
                "missing_inputs": list(dict.fromkeys(self.gaps)),
                "historical_advisory": {"old_C1_trigger": old_trigger},
                "adr_decision": "OWNER JUDGMENT; direct Mac no-draw title flips/s by M9a; no new threshold",
                "input_worksheet": self.doc}


def analyze(document):
    report = Worksheet(document).report()
    exceptions = []
    for change in document.get("optimizations", []):
        qualified = (bool(change.get("name")) and change.get("matched_runs") is True
                     and change.get("measured_effect", {}).get("confidence") == "MEASURED")
        if not qualified:
            exceptions.append({"name": change.get("name", "unnamed"), "exception": False,
                               "reason": "named measured matched-run effect required"})
            continue
        effect = Worksheet(document).term(change["measured_effect"], "ns", "optimization.effect", floor=None)
        if not effect.finite:
            raise ValueError("measured optimization effect requires finite bounds")
        after = change["after"]
        if after.get("optimizations"):
            raise ValueError("nested optimization scenarios unsupported")
        if (after["pin"] != document["pin"] or after["boot"]["baseline_ns"] != document["boot"]["baseline_ns"]
                or after["boot"]["factor"] != document["boot"]["factor"]
                or after["boot"]["primary"] != document["boot"]["primary"]):
            raise ValueError("optimization must retain manifest, baseline and primary scenario")
        before_frames = {r["name"]: r for r in document["frames"]}
        for row in after["frames"]:
            for key in ("G_tcg_ns", "U_tcg_ns", "K_tcg_ns", "I_user", "frame_elapsed_ns",
                        "off_cpu_dependency_ns", "pacing_io_ns", "availability"):
                if row[key] != before_frames[row["name"]][key]:
                    raise ValueError("optimization cannot replace baseline work or missing coverage")
        result = Worksheet(after).report()
        exceptions.append({"name": change["name"],
                           "exception": negate(result["historical_advisory"]["old_C1_trigger"]),
                           "recomputed_state": result["state"], "recomputed": result})
    exception = True if any(c["exception"] is True for c in exceptions) else (
        UNKNOWN if any(c["exception"] == UNKNOWN for c in exceptions) else False)
    advisory = report["historical_advisory"]
    advisory.update({"optimization_exception": exception,
                     "recommend_early_stop_advisory_only": conjunction(advisory["old_C1_trigger"], negate(exception)),
                     "tested_changes": exceptions, "binding": False})
    return report


def term(unit, value=None, *, pin="UNFROZEN", source="UNKNOWN: supervisor must supply matched evidence",
         confidence="UNKNOWN", low=0, high=None):
    return {"unit": unit, "low": value if value is not None else low,
            "central": value, "high": value if value is not None else high,
            "source": source, "pin": pin, "confidence": confidence}


def template():
    t = term
    frame = {"availability": "unavailable", "reason": "baseline not collected",
             "cost_ownership": "user_excludes_boundaries_kernel_includes_handlers"}
    for key, unit in (("G_tcg_ns", "ns"), ("U_tcg_ns", "ns"), ("K_tcg_ns", "ns"),
                      ("I_user", "count"), ("frame_elapsed_ns", "ns"),
                      ("off_cpu_dependency_ns", "ns"), ("pacing_io_ns", "ns"),
                      ("r", "ratio"), ("mix_factor", "ratio"), ("K_native_hvf_ns", "ns"),
                      ("orbis_handler_delta_ns", "ns"), ("compile_critical_ns", "ns")):
        frame[key] = t(unit)
    service = {"class": "unclassified", "scope": "publication_native_svc_proxy",
               "accounting": "incremental_above_handler", "count": t("count"),
               "increment_ns": t("ns"), "uncovered_ns": t("ns")}
    frame["services"] = [service]
    frame["exits"] = [{"class": "unclassified", "count": t("count"), "increment_ns": t("ns")}]
    node = {"id": "UNRESOLVED_BOOT_PATH", "depends": [], "services": [deepcopy(service)],
            "exits": deepcopy(frame["exits"])}
    for key in ("exec_map_bind_ns", "compile_critical_ns", "kernel_native_ns",
                "orbis_handler_delta_ns", "unaccelerated_ns", "q_interp_ns", "q_x_c_ns"):
        node[key] = t("ns")
    node["I_interp"], node["I_compiled"] = t("count"), t("count")
    owner = "READ: owner decisions 2026-11-06; no slower boot to ShellUI"
    return {"schema": SCHEMA, "data_kind": "ASSUMED_TEMPLATE", "pin": "UNFROZEN",
            "correctness": [{"feature": name, "status": "unknown", "strategy": "UNRESOLVED",
                             "delta": t("ratio")} for name in COVERAGE],
            "combined_correctness_factor": t("ratio", low=1),
            "frames": [dict(deepcopy(frame), name=name) for name in ("UI", "gameplay", "title")],
            "boot": {"criterion": "translated_arm64_to_ShellUI_no_slower_than_amd64_TCG",
                     "baseline_ns": t("ns"), "factor": t("ratio", 1, source=owner, confidence="ASSUMED"),
                     "primary": "JIT", "scenarios": [
                         {"name": name, "nodes": [deepcopy(node)], "sink": node["id"],
                          "aot_coverage": t("ratio", high=1, confidence="BOUNDED",
                                            source="ASSUMED: mathematical coverage bound only; no cache credit"),
                          "aot_cache_bytes": t("bytes")} for name in SCENARIOS]},
            "translator_memory_bytes": {"4": t("bytes"), "8": t("bytes")},
            "owner_limits": {
                "aot_cache_bytes": t("bytes", 2 * GIB, source=OWNER_LIMIT_SOURCE, confidence="ASSUMED"),
                "translator_memory_share": t("ratio", 0.25, source=OWNER_LIMIT_SOURCE, confidence="ASSUMED")},
            "signed_deltas_ns": {}, "optimizations": []}


def format_span(span, scale=1):
    return "/".join(UNKNOWN if span[k] is None else f"{span[k] / scale:.6g}"
                    for k in ("low", "central", "high"))


def render(report):
    lines = [f"{report['state']} — {report['data_kind']}", report["measurement_status"],
             f"Manifest: {report['pin']}", "Intervals: low/central/high; durations below in ms."]
    for name in ("UI", "gameplay", "title"):
        frame = report["frames"][name]
        lines.append(f"{name}: {frame['availability']}; {frame['reason']}; G_x={format_span(frame['G_x_ns'], 1e6)} ms")
        for row in frame["budgets"]:
            lines.append(f"  B={row['budget_ns']/1e6:g} ms need={row['need']} half={row['half']} fit={row['fit']} "
                         f"headroom={format_span(row['headroom_ns'], 1e6)} ms required_r_c={format_span(row['required_r_c'])}")
    for name, boot in report["boot"].items():
        lines.append(f"Boot {name}: {format_span(boot['T_x_ns'], 1e6)} ms target={format_span(boot['target_ns'], 1e6)} ms "
                     f"pass={boot['boot_pass']} cache_fits={boot['aot_cache_fits']} paths={boot['critical_paths']}")
    for row in report["memory"]:
        lines.append(f"Memory {row['guest_gib']} GiB: {format_span(row['peak_bytes'])} bytes; limit={format_span(row['limit_bytes'])}; fits={row['fits']}")
    lines.append("Historical advisory: " + json.dumps({k: v for k, v in report["historical_advisory"].items() if k != "tested_changes"}))
    for row in report["historical_advisory"]["tested_changes"]:
        lines.append(f"Optimization {row['name']}: exception={row['exception']}")
    for name, span in report["signed_deltas_ns"].items():
        lines.append(f"Signed delta {name}: {format_span(span)} ns")
    lines.append("ADR-018: " + report["adr_decision"])
    lines.append("Direct title: " + json.dumps(report["direct_title"]))
    lines.append("Correctness residuals (alternatives require separate scenarios):")
    for row in report["correctness"]["coverage"]:
        lines.append(f"  {row['feature']}: {row['status']}; strategy={row['strategy']}; delta={format_span(row['delta'])}")
    lines.append("Missing inputs (collect the first applicable matched run; no pass implied):")
    lines.extend("  " + gap for gap in report["missing_inputs"])
    lines.append("Input evidence (every term; raw worksheet retained in JSON output):")

    def evidence(value, path):
        if isinstance(value, dict) and "unit" in value and "source" in value:
            lines.append(f"  {path}: {format_span(value)} {value['unit']}; {value['confidence']}; "
                         f"source={value['source']}; pin={value['pin']}")
        elif isinstance(value, dict):
            for key, child in value.items():
                evidence(child, path + "." + key)
        elif isinstance(value, list):
            for index, child in enumerate(value):
                evidence(child, f"{path}[{index}]")

    evidence(report["input_worksheet"], "worksheet")
    return "\n".join(lines) + "\n"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worksheet", nargs="?", type=Path)
    parser.add_argument("--template", action="store_true")
    parser.add_argument("--format", choices=("text", "json"), default="text")
    parser.add_argument("--baseline-program", action="store_true", help="generate the baseline D program")
    parser.add_argument("--detail", type=int, choices=(0, 1), default=0)
    args = parser.parse_args(argv)
    if args.baseline_program:
        print(baseline_program(args.detail), end="")
        return 0
    if args.template:
        print(json.dumps(template(), indent=2, allow_nan=False))
        return 0
    if args.worksheet is None:
        parser.error("worksheet or --template required")
    try:
        result = analyze(json.loads(args.worksheet.read_text()))
        print(json.dumps(result, indent=2, allow_nan=False) if args.format == "json" else render(result), end="\n" if args.format == "json" else "")
    except (ValueError, KeyError, TypeError, OSError) as error:
        print(f"invalid C1 worksheet: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
