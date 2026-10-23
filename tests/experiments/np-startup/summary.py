#!/usr/bin/env python3
"""Extract only the value-free calibration summary; reject unexpected fields."""
import argparse
from pathlib import Path
import re

PREFIX = "<118>sce.npstart_summary "
BODY = re.compile(
    r"(?:capture main_entry; phases main_before_after"
    r"|phase [234] capture (?:complete|incomplete)"
    r"|phase [234] list (?:592|659) target (?:manager|common) presence (?:unique|ambiguous|absent)"
    r"|phase [234] list (?:592|659) target (?:manager|common) state (?:readable|unavailable)"
    r"|phase [234] list (?:592|659) target common heap (?:present|absent|partial|unavailable)"
    r"|phase [234] list (?:592|659) target common lifecycle (?:failed_cleanup|other|unavailable)"
    r"|call LoadModuleInternal (?:entering|outcome (?:success|error))"
    r"|load target (?:manager|common) transition (?:inconclusive|instance_changed|state_changed|unchanged) initializer_invocation indirect_only"
    r"|completed; no queried address called)"
)

def extract(lines):
    result = []
    for line in lines:
        if not line.startswith(PREFIX): continue
        body = line[len(PREFIX):]
        if not BODY.fullmatch(body): raise ValueError("unexpected summary fields; keep capture private")
        result.append(line)
    return result

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("capture", type=Path, help="private /data/opexp.log copy")
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    a.out.write_text("\n".join(extract(a.capture.read_text().splitlines())) + "\n")
