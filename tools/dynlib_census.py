#!/usr/bin/env python3
"""Numeric-only ELF64/SCE firmware census. Never copies firmware into the repo.

Scan every ELF executable/module regardless of suffix; reject unreadable .prx,
.sprx and eboot.bin inputs. Dependency closure unions ambiguous basename matches
and bootstrap libraries: an estimate, not a retail loaded-object measurement.
"""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import struct

COUNTS = {"needed_files": 1, "needed_modules": 0x6100000f,
          "exports": 0x61000013, "imports": 0x61000015}
LIMITS = {"needed_files": "MAX_LIBS", "needed_modules": "MAX_LIBS",
          "exports": "MAX_LIBS", "imports": "MAX_LIBS", "symbols": "MAX_SYMS",
          "rela": "MAX_RELA", "jmprel": "MAX_JMPREL", "plt_slots": "MAX_JMPREL",
          "dyndata": "MAX_DYNDATA", "dynamic": "MAX_DYNAMIC", "tls": "MAX_TLS",
          "tls_align": "MAX_TLS_ALIGN", "wsegs": "MAX_WSEGS",
          "name_bytes": "NAME_MAX", "objects_estimate": "MAX_OBJS"}


def read_image(path):
    with path.open('rb') as f:
        h = f.read(64)
        if h[:4] != b'\x7fELF':
            return None
        if len(h) != 64 or h[4:6] != b'\x02\x01':
            raise ValueError(f'{path}: expected little-endian ELF64')
        typ, = struct.unpack_from('<H', h, 16)
        if typ not in (2, 3, 0xfe00, 0xfe04, 0xfe10, 0xfe18):
            return None
        off, = struct.unpack_from('<Q', h, 32)
        ent, num = struct.unpack_from('<HH', h, 54)
        if ent != 56:
            raise ValueError(f'{path}: bad program header size')
        def read(off, size):
            f.seek(off)
            data = f.read(size)
            if len(data) != size:
                raise ValueError(f'{path}: truncated ELF')
            return data
        ph = [struct.unpack('<IIQQQQQQ', read(off + i * ent, ent)) for i in range(num)]
        tags = []
        for p in ph:
            if p[0] == 2:
                data = read(p[2], p[5])
                if len(data) % 16:
                    raise ValueError(f'{path}: partial dynamic entry')
                for t, v in struct.iter_unpack('<qQ', data):
                    if t == 0:
                        break
                    tags.append((t, v))
        values = dict(tags)
        counts = Counter(t for t, _ in tags)
        m = {key: counts[tag] for key, tag in COUNTS.items()}
        for key, tag in [('symbols', 0x6100003f), ('rela', 0x61000031), ('jmprel', 0x6100002d)]:
            size = values.get(tag, 0)
            if size % 24:
                raise ValueError(f'{path}: partial {key} entry')
            m[key] = size // 24
        dl = next((p for p in ph if p[0] == 0x61000000), None)
        m['dyndata'] = dl[5] if dl else 0
        m['dynamic'] = max((p[5] for p in ph if p[0] == 2), default=0)
        m['tls'] = max((p[6] for p in ph if p[0] == 7), default=0)
        m['tls_align'] = max((p[7] for p in ph if p[0] == 7), default=0)
        m['wsegs'] = sum(p[6] != 0 and (p[0] == 1 and p[1] & 2 != 0 or p[0] == 0x61000010) for p in ph)
        names, deps = [], []
        if dl:
            strings = read(dl[2] + values.get(0x61000035, 0), values.get(0x61000037, 0))
            for tag, value in tags:
                if tag not in (*COUNTS.values(), 0x6100000d):
                    continue
                index = value if tag == 1 else value & 0xffffffff
                end = strings.find(b'\0', index)
                if end < 0:
                    raise ValueError(f'{path}: unterminated name')
                name = strings[index:end].decode('utf-8')
                names.append(end - index + 1)  # includes NUL
                if tag == 1:
                    deps.append(name)
            rela = read(dl[2] + values.get(0x6100002f, 0), values.get(0x61000031, 0))
            extra = sum(info & 0xffffffff == 7 for _, info, _ in struct.iter_unpack('<QQq', rela))
        else:
            extra = 0
        m['plt_slots'] = m['jmprel'] + extra
        m['name_bytes'] = max(names, default=0)
        return m, deps


def census(root):
    images, skipped = {}, 0
    for path in sorted(root.rglob('*')):
        if not path.is_file():
            continue
        result = read_image(path)
        if result is None:
            if path.suffix in ('.sprx', '.prx') or path.name == 'eboot.bin':
                raise ValueError(f'{path}: required executable/module is not ELF')
            skipped += 1
        else:
            images[str(path.relative_to(root))] = result
    if not images:
        raise ValueError('no ELF images found')
    by_stem = defaultdict(set)
    for name in images:
        by_stem[Path(name).stem].add(name)
    graph, unresolved = {}, 0
    for name, (_, deps) in images.items():
        graph[name] = set()
        for dep in deps:
            targets = by_stem[Path(dep).stem]
            graph[name].update(targets)
            unresolved += not bool(targets)
    roots = [n for n in images if not n.endswith(('.sprx', '.prx'))]
    for name in roots:
        # Conservative union across basename ambiguity. Runtime 594 is unknown.
        seen, pending = set(), [name]
        for stem in ('libkernel', 'libSceLibcInternal', 'libSceSysmodule'):
            pending.extend(by_stem[stem])
        while pending:
            item = pending.pop()
            if item not in seen:
                seen.add(item)
                pending.extend(graph[item] - seen)
        images[name][0]['objects_estimate'] = len(seen)
    maxima = {}
    for metric in LIMITS:
        maximum = max(m.get(metric, 0) for m, _ in images.values())
        maxima[metric] = {'max': maximum, 'file': next(n for n, (m, _) in images.items() if m.get(metric, 0) == maximum)}
    return {'images': len(images), 'executables': len(roots), 'other_files': skipped,
            'unresolved_dependency_tags': unresolved, 'maxima': maxima}


def markdown(result):
    rows = ['| Metric | Maximum | First file attaining maximum | Limit |',
            '|---|---:|---|---|']
    for key, item in result['maxima'].items():
        rows.append(f"| {key} | {item['max']} | `{item['file']}` | SCE_DYNLIB_{LIMITS[key]} |")
    return '\n'.join(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('--json', action='store_true')
    args = parser.parse_args()
    result = census(args.root)
    print(json.dumps(result, indent=2) if args.json else markdown(result))


if __name__ == '__main__':
    main()
