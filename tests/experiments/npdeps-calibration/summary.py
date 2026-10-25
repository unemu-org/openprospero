#!/usr/bin/env python3
"""Whitelist only categories and ordered module basenames; reject extra values."""
import argparse
from pathlib import Path
import re

PREFIX = '<118>sce.npdeps_summary '
TARGETS = ('net','netctl','http','ssl','rtc','kernel','libcinternal','sysmodule')
MODULE = r'[A-Za-z][A-Za-z0-9_.+\-]{0,254}'
BODY = re.compile(r'(?:name spc|procparam (?:valid|invalid)|proc612 (?:success|error)'
                  r'|census begin|module '+MODULE+r'|census end (?:complete|incomplete)'
                  r'|target (?:'+ '|'.join(TARGETS)+r') loaded (?:yes|no|unknown) slot (?:provider|resolver|other|unavailable)'
                  r'|data nputility loaded (?:yes|no|unknown) slot (?:provider|other)'
                  r'|capture (?:complete|incomplete)|completed; no loads or tested import calls)')

def extract(lines):
    rows = []
    for line in lines:
        if not line.startswith(PREFIX.rstrip()): continue
        if not line.startswith(PREFIX) or not BODY.fullmatch(line[len(PREFIX):]):
            raise ValueError('unexpected summary fields; keep capture private')
        rows.append(line)
    return rows

def completed(lines, variant=None):
    bodies = [s[len(PREFIX):] for s in extract(lines)]
    if len(bodies) < 15 or bodies[0] not in ('name spc',): return False
    if variant and bodies[0] != 'name '+variant: return False
    if bodies[1] != 'procparam valid' or bodies[2] not in ('proc612 success','proc612 error') or bodies[3] != 'census begin':
        return False
    try: end = bodies.index('census end complete')
    except ValueError: return False
    modules = bodies[4:end]
    if not 1 <= len(modules) <= 128 or any(not s.startswith('module ') or s == 'module unavailable' for s in modules):
        return False
    rest = bodies[end+1:]
    if len(rest) != len(TARGETS)+3: return False
    for k,t in enumerate(TARGETS):
        if not re.fullmatch(r'target '+t+r' loaded (?:yes|no) slot (?:provider|resolver|other)',rest[k]):
            return False
        if 'loaded no slot provider' in rest[k]: return False
    if not re.fullmatch(r'data nputility loaded (?:yes|no) slot (?:provider|other)', rest[-3]): return False
    if rest[-3] == 'data nputility loaded no slot provider': return False
    return rest[-2:] == ['capture complete','completed; no loads or tested import calls']

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('capture',type=Path)
    p.add_argument('--out',type=Path,required=True)
    p.add_argument('--variant',choices=('spc',),required=True)
    a = p.parse_args()
    lines = a.capture.read_text().splitlines()
    rows = extract(lines)
    a.out.write_text('\n'.join(rows)+'\n')
    if not completed(lines,a.variant): raise SystemExit('INCOMPLETE observation; no absence/exec-set inference')
    print('COMPLETE value-free '+a.variant+' observation')

if __name__ == '__main__': main()
