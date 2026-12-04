#!/usr/bin/env python3
"""S12 corpus check using production C, never saving Sony bytes.

The corpus is restricted to system{,_ex} userspace ELF/SPRX/SELF/PRX paths.
--baseline-reader accepts the pre-change host reader.so for PS4 differential
checks (including table digests exported by test_sce_image.compile_reader).
"""
import argparse
import collections
import ctypes
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / 'tests/orbis'))
import test_sce_image as reader

SUFFIXES = {'.sprx', '.prx', '.elf', '.self'}


def images(root):
    for sub in ('system', 'system_ex'):
        yield from sorted(p for p in (root / sub).rglob('*') if p.suffix in SUFFIXES)


def headers(path):
    with path.open('rb') as f:
        header = f.read(64)
        if len(header) != 64 or header[:4] != b'\x7fELF':
            return None
        eh = struct.unpack('<16sHHIQQQIHHHHHH', header)
        f.seek(eh[5])
        ph = [struct.unpack('<IIQQQQQQ', f.read(56)) for _ in range(eh[10])]
        dyn = next((h for h in ph if h[0] == 2), None)
        tags = []
        if dyn:
            f.seek(dyn[2])
            for _ in range(dyn[5] // 16):
                tag, value = struct.unpack('<QQ', f.read(16))
                tags.append(tag)
                if tag == 0:
                    break
    return eh, ph, tags


def measure(paths, lib, root):
    counts = collections.Counter()
    abi = collections.Counter()
    errors = []
    for path in paths:
        counts['paths'] += 1
        error = lib.classify(bytes(path))
        if error:
            errors.append({'image': str(path.relative_to(root)), 'errno': error,
                           'reason': (lib.reason() or b'physical read failure').decode()})
            continue
        counts['parsed'] += 1
        counts['prospero' if lib.image_format(bytes(path)) else 'orbis'] += 1
        parsed = headers(path)
        if parsed is None:
            counts['container'] += 1
            continue
        eh, ph, tags = parsed
        abi[eh[0][8]] += 1
        counts['exec_type' if eh[1] == 0xFE10 else 'module_type'] += 1
        loads = [h for h in ph if h[0] == 1]
        metadata = next((h for h in loads if not h[1] & 7), None)
        ps5 = not any(h[0] == 0x61000000 for h in ph)
        if ps5 and metadata:
            counts['1_metadata_load'] += 1
        if {0x61000041, 0x61000043}.issubset(tags):
            counts['2_new_module_tags'] += 1
        if 5 in tags and 6 in tags:
            counts['3_standard_tables'] += 1
        if 4 in tags:
            counts['4_standard_hash'] += 1
        if len(loads) == 5:
            counts['5_five_loads'] += 1
        if any(h[1] & 7 == 1 for h in loads):
            counts['6_execute_only'] += 1
        if any(h[0] == 0x6474E552 for h in ph):
            counts['7_gnu_relro'] += 1
        if metadata and any(h[1] & 2 and
                            h[3] <= metadata[3] < (h[3] + h[6] + 0x3FFF) & ~0x3FFF
                            for h in loads):
            counts['8_bss_shared_page'] += 1
        if any(h[0] == 0x61000001 and h[5] == 0x60 for h in ph):
            counts['9_procparam_60'] += 1
        if any(h[0] == 7 and h[7] == 0 for h in ph):
            counts['10_tls_align_zero'] += 1
        if ps5:
            counts['11_prospero_abi_version'] += 1
        if not ps5:
            counts['12_ps4_format'] += 1
    return {'counts': dict(sorted(counts.items())), 'abi_versions': dict(sorted(abi.items())),
            'refusals': errors}


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--ps5', type=Path, required=True)
    ap.add_argument('--ps4', type=Path, required=True)
    ap.add_argument('--out', type=Path, required=True)
    baseline_args = ap.add_mutually_exclusive_group()
    baseline_args.add_argument('--baseline-reader', type=Path)
    baseline_args.add_argument('--baseline-ref', help='git revision before the format branch')
    ap.add_argument('--sanitize', action='store_true')
    args = ap.parse_args()
    out = args.out.resolve()
    if out == REPO or REPO in out.parents:
        ap.error('--out must be outside the repository')
    # An absent or partial corpus must not pass as an empty, refusal-free census.
    for root in (args.ps5 / 'system', args.ps5 / 'system_ex', args.ps4 / 'system/common/lib'):
        if not root.is_dir():
            ap.error(f'corpus directory missing: {root}')
    out.mkdir(parents=True, exist_ok=True)
    cc = os.environ.get('CC') or shutil.which('clang')
    lib = reader.compile_reader(out, cc)
    ps5 = list(images(args.ps5))
    # S12's comparison corpus is exactly system/common/lib/*.sprx.
    ps4 = sorted((args.ps4 / 'system/common/lib').glob('*.sprx'))
    if len(ps5) != 537 or not ps4:
        ap.error(f'incomplete corpus: {len(ps5)} PS5 paths (S12 had 537), {len(ps4)} PS4 modules')
    result = {'ps5': measure(ps5, lib, args.ps5),
              'ps4': measure(ps4, lib, args.ps4),
              's12_reference': {'total': 537, 'prospero': 536, 'orbis': 1,
                                'tls_align_zero': 525, 'procparam_60': 15,
                                'ps4_common_sprx': 413}}
    if args.baseline_ref:
        baseline_dir = out / 'baseline'
        baseline_dir.mkdir(exist_ok=True)
        def at_ref(name):
            return subprocess.check_output(
                ['git', 'show', args.baseline_ref + ':kernel/sys/compat/sce/' + name],
                cwd=REPO, text=True)
        reader.compile_reader(baseline_dir, cc, image_source=at_ref('sce_image.c'),
                              dynlib_source=at_ref('sce_dynlib.c'))
        args.baseline_reader = baseline_dir / 'reader.so'
        result['baseline_ref'] = subprocess.check_output(
            ['git', 'rev-parse', args.baseline_ref], cwd=REPO, text=True).strip()
    if args.baseline_reader:
        baseline = ctypes.CDLL(str(args.baseline_reader.resolve()))
        baseline.classify.argtypes = [ctypes.c_char_p]
        baseline.table_digest.restype = ctypes.c_uint64
        baseline.reason.restype = ctypes.c_char_p
        baseline.compiled_sdk.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_uint32)]
        baseline.mapped_layout.argtypes = [ctypes.c_char_p, ctypes.c_void_p,
                                          ctypes.POINTER(ctypes.c_int)]
        differences = []
        for path in ps4:
            summaries = []
            for parser in (baseline, lib):
                error = parser.classify(bytes(path))
                sdk, count = ctypes.c_uint32(), ctypes.c_int()
                segments = ctypes.create_string_buffer(64 * 56)
                parser.compiled_sdk(bytes(path), ctypes.byref(sdk))
                parser.mapped_layout(bytes(path), segments, ctypes.byref(count))
                summaries.append((error, parser.reason(), parser.table_digest(), sdk.value,
                                  segments.raw[:count.value * 56]))
            if summaries[0] != summaries[1]:
                differences.append(str(path.relative_to(args.ps4)))
        result['ps4_differential'] = {'compared': len(ps4), 'differences': differences}
    if args.sanitize:
        # Compile the exact host reader as a standalone ASan/UBSan corpus probe.
        source = (out / 'reader.c').read_text() + r'''
int main(int argc, char **argv) {
 int parsed=0, refused=0;
 for(int i=1;i<argc;i++) { if(classify(argv[i])) refused++; else parsed++; }
 printf("sanitizers: parsed=%d refused=%d\n",parsed,refused); return 0;
}
'''
        (out / 'sanitized.c').write_text(source)
        subprocess.run([cc, '-O1', '-g', '-fsanitize=address,undefined',
                        '-fno-sanitize-recover=all', '-Wno-macro-redefined',
                        str(out / 'sanitized.c'), '-o', str(out / 'sanitized')], check=True)
        run = subprocess.run([str(out / 'sanitized'), *map(str, ps5 + ps4)],
                             capture_output=True, text=True, timeout=180)
        result['sanitizers'] = {'returncode': run.returncode, 'stdout': run.stdout,
                                'stderr': run.stderr}
    (out / 'results.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result, indent=2))
    # A missing/truncated corpus member must keep the census red.
    return int(bool(result['ps5']['refusals'] or result['ps4']['refusals'] or
                    result.get('ps4_differential', {}).get('differences') or
                    result.get('sanitizers', {}).get('returncode', 0)))


if __name__ == '__main__':
    raise SystemExit(main())
