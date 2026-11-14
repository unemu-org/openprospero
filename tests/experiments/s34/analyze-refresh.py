#!/usr/bin/env python3
"""Read grep-selected backend metadata from stdin, never open a guest artifact."""
import collections
import json
import re
import statistics
import sys

contexts = collections.defaultdict(lambda: collections.defaultdict(list))
flips = collections.Counter()
refusals = collections.Counter()
progress = collections.defaultdict(list)
fields = (
    "execute_us", "mirror_refresh_us", "prep_vertex_mirror_us", "prep_overlap_us",
    "mirror_refreshed_bytes", "mirror_uploaded_bytes", "mirror_rebuilds",
    "mirror_rebuild_missing", "mirror_residency_entered_pages",
    "mirror_residency_walk_pages", "mirror_refresh_walk_pieces",
    "mirror_layout_reused_pieces", "mirror_checked_pieces", "labels",
    "resident_hits", "publications_avoided", "target_loads", "target_readbacks",
)
for line in sys.stdin:
    values = dict(re.findall(r"\b(\w+)=([0-9]+)\b", line))
    if line.startswith("opgpu: phase=draw_batch "):
        # Later wait-origin text can contain ctx fields; use the prefix only.
        match = re.match(r"opgpu: phase=draw_batch ctx=(\d+) submit=(\d+) draws=(\d+) ", line)
        if match:
            contexts[int(match[1])][int(match[3])].append(values)
    elif line.startswith("opgpu: phase=flip "):
        flips[(int(values["ctx"]), "result=ok" in line)] += 1
    elif line.startswith("opgpu: draw refusal batch "):
        refusals[int(values["ctx"])] += 1
    elif line.startswith("opgpu: phase=submit_progress "):
        values["completed"] = "submit_complete=true" in line
        progress[int(values["ctx"])].append(values)

out = {}
for ctx, by_draws in sorted(contexts.items()):
    out[ctx] = {"draw_distribution": {n: len(rows) for n, rows in sorted(by_draws.items())},
                "flip_ok": flips[(ctx, True)], "flip_error": flips[(ctx, False)],
                "refusal_batches": refusals[ctx], "last_100_by_draw_count": {}}
    for draws, rows in sorted(by_draws.items()):
        sample = rows[-100:]
        out[ctx]["last_100_by_draw_count"][draws] = {
            "samples": len(sample), "first_submit": int(rows[0]["submit"]),
            "last_submit": int(rows[-1]["submit"]),
            "mean": {f: round(statistics.mean(int(r[f]) for r in sample if f in r), 2)
                     for f in fields if any(f in r for r in sample)},
        }
    if progress[ctx]:
        rows = progress[ctx]
        out[ctx]["progress"] = {
            "samples": len(rows), "incomplete": sum(not r["completed"] for r in rows),
            "executed_draws": sum(int(r["executed_draws"]) for r in rows),
            "skipped_draws": sum(int(r["skipped_draws"]) for r in rows),
            "faults": sum(int(r["faults"]) for r in rows),
        }
print(json.dumps(out, indent=2))
