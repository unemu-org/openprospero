#!/usr/bin/env python3
"""Extract only categorical findings; never publish private numeric records."""
import argparse
from pathlib import Path
import re

PREFIX = "<118>sce.dyn599_summary "
BODY = re.compile(
    r"(?:phase (?:main|before|after) capture (?:complete|incomplete)"
    r"|phase (?:main|before|after) target (?:random|rtc|kernel) loaded (?:yes|no|unknown) slot (?:provider|resolver|other|unavailable)"
    r"|load random outcome (?:success|error|skipped_present|skipped_inconclusive)"
    r"|completed; tested imports never called)"
)

def extract(lines):
    result = []
    for line in lines:
        if not line.startswith(PREFIX):
            continue
        if not BODY.fullmatch(line[len(PREFIX):]):
            raise ValueError("unexpected summary fields; keep capture private")
        result.append(line)
    return result

def completed(lines):
    # Require every phase/target exactly once. Reject partial/duplicate records.
    rows = extract(lines)
    expected = {f"phase {p} capture" for p in ("main", "before", "after")}
    expected |= {f"phase {p} target {t}" for p in ("main", "before", "after") for t in ("random", "rtc", "kernel")}
    expected |= {"load random outcome", "completed; tested imports never called"}
    seen = set()
    for row in rows:
        body = row[len(PREFIX):]
        key = body if body.startswith("completed;") else " ".join(body.split()[:4 if " target " in body else 3])
        if key not in expected or key in seen:
            return False
        seen.add(key)
        if body.endswith("capture incomplete") or " unknown " in body or body.endswith(" unavailable"):
            return False
    return seen == expected

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("capture", type=Path)
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    a.out.write_text("\n".join(extract(a.capture.read_text().splitlines())) + "\n")
