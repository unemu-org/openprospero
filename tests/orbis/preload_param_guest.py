#!/usr/bin/env python3
"""Matched-title snapshot-VM calibration; no console access or kernel changes."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path

import np_startup_guest
import title_guest

REPO = Path(__file__).resolve().parents[2]
SRC = REPO/'tests/experiments/preload-param'
spec = importlib.util.spec_from_file_location('preload_summary',SRC/'summary.py')
summary = importlib.util.module_from_spec(spec); spec.loader.exec_module(summary)
TITLES = {'control':'TMPS10057','spc':'TMPS10058'}

def validate(app):
    meta = json.loads((app/'preload-param.json').read_text())
    variant = meta.get('variant')
    if (meta.get('schema') != 1 or meta.get('experiment') != 't2_preload_param' or
            variant not in TITLES or meta.get('title_id') != TITLES[variant] or
            meta.get('capture') != 'main-entry-only' or meta.get('phases') != ['main']):
        raise ValueError('matched main-entry-only title manifest required')
    mods = meta.get('modules_sha256',{})
    if set(mods) != {'libc.prx','libSceFios2.prx'}: raise ValueError('unexpected SDK modules')
    files = {p.relative_to(app).as_posix() for p in app.rglob('*') if p.is_file()}
    payload = {'eboot.bin','preload-param.json','sce_module/libc.prx','sce_module/libSceFios2.prx'}
    if not payload <= files or files-payload-{'sce_sys/param.sfo','pkg.gp4','pkg-build.log'}:
        raise ValueError('unexpected staged file/module')
    for rel, expected in {'eboot.bin':meta.get('eboot_sha256'),**{'sce_module/'+n:h for n,h in mods.items()}}.items():
        if hashlib.sha256((app/rel).read_bytes()).hexdigest() != expected:
            raise ValueError('staged identity mismatch: '+rel)
    return meta

def completed(lines, variant=None):
    return (summary.completed(lines,variant) and
            lines.count(title_guest.end_line('t2_preload_param')) == 1 and
            lines.count(title_guest.DONE) == 1)

def main():
    p = argparse.ArgumentParser(description=__doc__)
    for n in ('app','image','out'): p.add_argument('--'+n,type=Path,required=True)
    a = p.parse_args()
    if a.out.resolve().is_relative_to(REPO): p.error('keep private artifacts outside the repository')
    meta = validate(a.app)
    return np_startup_guest.run(a,meta,experiment='t2_preload_param',extract=summary.extract,
                               complete=lambda lines:completed(lines,meta['variant']),label='Preload '+meta['variant'])

if __name__ == '__main__': raise SystemExit(main())
