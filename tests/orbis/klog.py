#!/usr/bin/env python3
"""Cut a run's klog out of a VM console capture, in the console's format.

On the console (ps4-abi-console-run docs/hardware-schema.md) a run's klog is the lines of the raw
capture from `run.begin <name>` to `run.end <name>` that carry `<118>run.`, `<118>sce.` or
`<118>stamp `, each prefixed with the host's UTC receive time `HH:MM:SS.mmm `, the payload's text
byte for byte and nothing else: the console adds no prefix to them.

OpenProspero's mdbg_service prints `[pid comm] <text>` to the kernel console, so here the line is
taken from its first `<118>` on. Everything before it (the process prefix, a kernel timestamp, a
console's interleaving) is the capture's and is dropped, as the console capture drops GoldHEN's own
lines by the same marks.
"""
import re
import sys

MARKS = ("<118>run.", "<118>sce.", "<118>stamp ")


def cut(lines, name):
    """lines: [(stamp, bytes)] -> klog text lines 'HH:MM:SS.mmm <118>...' for one run."""
    out, inside = [], False
    for stamp, raw in lines:
        text = raw.decode("utf-8", "replace")
        at = text.find("<118>")
        if at < 0:
            continue
        body = text[at:]
        if body == f"<118>run.begin {name}":
            inside = True
        if inside and body.startswith(MARKS):
            out.append(f"{stamp} {body}")
        if body == f"<118>run.end {name}":
            break
    return out


def text_of(klog_lines):
    """Drop the receive time: what a diff between console and VM compares."""
    return [re.sub(r"^\d\d:\d\d:\d\d\.\d\d\d ", "", l) for l in klog_lines]


if __name__ == "__main__":
    # klog.py <capture> <name>: lines without receive times get 00:00:00.000.
    data = open(sys.argv[1], "rb").read().replace(b"\r", b"").split(b"\n")
    for l in cut([("00:00:00.000", x) for x in data], sys.argv[2]):
        print(l)
