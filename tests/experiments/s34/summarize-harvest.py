#!/usr/bin/env python3
"""Summarize grep-selected S34 metadata lines on stdin; never reads guest RAM."""
import json
import re
import statistics
import sys
from collections import defaultdict

submits = defaultdict(list)
harvests = []
misses = races = 0
for line in sys.stdin:
    fields = {k: int(v) for k, v in re.findall(r"\b(\w+)=(\d+)\b", line)}
    misses = max(misses, fields.get("s34_missed_writes", 0), fields.get("s34_missed_write", 0))
    races = max(races, fields.get("s34_racing_differences", 0), fields.get("s34_racing_difference", 0))
    if "phase=submit " in line and "s34_harvests" in fields:
        submits[fields["ctx"]].append(fields)
    elif "opgpu: s34_harvest_us=" in line:
        harvests.append(fields)


def summary(values):
    ordered = sorted(values)
    if not ordered:
        return None
    return dict(mean=round(statistics.mean(ordered), 2),
                median=statistics.median(ordered),
                p95=ordered[(len(ordered) * 95 - 1) // 100], max=ordered[-1])


report = {"contexts": {}, "missed_writes": misses, "racing_differences": races}
for ctx, rows in sorted(submits.items()):
    report["contexts"][ctx] = dict(
        submits=len(rows), harvests=sum(r["s34_harvests"] for r in rows),
        skipped=sum(r["s34_harvests"] == 0 for r in rows),
        qemu_us_per_submit=summary([r["s34_harvest_us"] for r in rows]),
        roundtrip_and_ledger_us_per_submit=summary([r["s34_roundtrip_us"] for r in rows]),
        execute_us=summary([r["execute_us"] for r in rows]))
if harvests:
    report["harvests"] = dict(
        samples=len(harvests), qemu_us=summary([r["s34_harvest_us"] for r in harvests]),
        roundtrip_and_ledger_us=summary([r["s34_roundtrip_us"] for r in harvests]),
        rearmed_granules=summary([r["s34_rearmed_granules"] for r in harvests]),
        vcpu_barriers=sum(r["s34_vcpu_barrier"] for r in harvests),
        missed_writes=misses,
        racing_differences=races,
        pending_gpu_granules_max=max(r["s34_pending_gpu_granules"] for r in harvests),
        gpu_completion_granules=max(r["s34_gpu_completion_granules"] for r in harvests))
print(json.dumps(report, indent=2))
