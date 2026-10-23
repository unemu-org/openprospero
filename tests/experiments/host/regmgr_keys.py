#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Extract RegMgr key triples from ONE decrypted userspace managed module.

No code decoding, external packages, kernel inputs, or checked-in firmware tables.
ECMA-335 II.24 metadata streams and II.22 tables 0..11 are sufficient.
"""
import argparse
from collections import Counter
import hashlib
from pathlib import Path

MODULE = "Sce.Vsh.Registry.dll.sprx"
REPO = Path(__file__).resolve().parents[3]
MAX_SIZE = 65536


def uint(data, pos, width):
    if pos < 0 or pos + width > len(data):
        raise ValueError("truncated metadata")
    return int.from_bytes(data[pos:pos + width], "little")


def compressed(data, pos):
    first = uint(data, pos, 1)
    if first < 0x80:
        return first, pos + 1
    if first < 0xc0:
        return ((first & 0x3f) << 8) | uint(data, pos + 1, 1), pos + 2
    if first < 0xe0:
        value = ((first & 0x1f) << 24) | (uint(data, pos + 1, 1) << 16)
        value |= (uint(data, pos + 2, 1) << 8) | uint(data, pos + 3, 1)
        return value, pos + 4
    raise ValueError("invalid compressed blob length")


def constants(image):
    root = image.find(b"BSJB")
    if root < 0 or image.find(b"BSJB", root + 4) >= 0:
        raise ValueError("expected one managed metadata root")
    pos = root + 16 + uint(image, root + 12, 4)
    count = uint(image, pos + 2, 2)
    pos += 4
    streams = {}
    for _ in range(count):
        offset, size = uint(image, pos, 4), uint(image, pos + 4, 4)
        pos += 8
        end = image.index(b"\0", pos)
        name = image[pos:end].decode("ascii")
        pos = (end + 4) & ~3
        if root + offset + size > len(image):
            raise ValueError("stream outside module")
        streams[name] = image[root + offset:root + offset + size]
    table, strings, blobs = (streams[x] for x in ("#~", "#Strings", "#Blob"))
    heaps, valid = uint(table, 6, 1), uint(table, 8, 8)
    rows, pos = [0] * 64, 24
    for t in range(64):
        if valid & (1 << t):
            rows[t] = uint(table, pos, 4)
            pos += 4
    s, g, b = [4 if heaps & bit else 2 for bit in (1, 2, 4)]
    def index(t):
        return 4 if rows[t] >= 65536 else 2
    def coded(bits, *tables):
        return 4 if max(rows[t] for t in tables) >= (1 << (16 - bits)) else 2
    # Table row sizes through Constant, including optional pointer tables.
    sizes = [2+s+3*g, coded(2, 0, 26, 35, 1)+2*s,
             4+2*s+coded(2, 2, 1, 27)+index(4)+index(6), index(4),
             2+s+b, index(6), 8+s+b+index(8), index(8), 4+s,
             index(2)+coded(2, 2, 1, 27), coded(3, 2, 1, 26, 6, 27)+s+b,
             2+coded(2, 4, 8, 23)+b]
    offsets = []
    for t, size in enumerate(sizes):
        offsets.append(pos)
        pos += rows[t] * size
    uint(table, pos - 1, 1)
    fields = {}
    for row in range(1, rows[4] + 1):
        p = offsets[4] + (row - 1) * sizes[4]
        namepos = uint(table, p + 2, s)
        end = strings.index(b"\0", namepos)
        fields[row] = strings[namepos:end].decode("utf-8")
    result = {}
    parent_width = coded(2, 4, 8, 23)
    for row in range(rows[11]):
        p = offsets[11] + row * sizes[11]
        typ, parent = uint(table, p, 2), uint(table, p + 2, parent_width)
        if parent & 3:  # HasConstant: Field=0, Param=1, Property=2
            continue
        name = fields[parent >> 2]
        if not name.startswith("SCE_REGMGR_"):
            continue
        if typ not in (0x08, 0x09):  # I4 or U4
            continue
        blobpos = uint(table, p + 2 + parent_width, b)
        length, blobpos = compressed(blobs, blobpos)
        if length != 4 or name in result:
            raise ValueError("invalid/duplicate RegMgr constant")
        result[name] = uint(blobs, blobpos, 4)
    return result


def triples(values):
    keys = {}
    prefix = "SCE_REGMGR_ENT_KEY_"
    for name, key in values.items():
        if not name.startswith(prefix):
            continue
        suffix = name[len(prefix):]
        typ = values.get("SCE_REGMGR_ENT_TYP_" + suffix)
        size = values.get("SCE_REGMGR_ENT_SIZ_" + suffix)
        if typ not in (0, 1, 2) or size is None or not 0 < size <= MAX_SIZE:
            raise ValueError(f"missing/unsupported type or size: {name}")
        if typ == 0 and size != 4:
            raise ValueError(f"integer size is not four: {name}")
        pair = (typ, size)
        if key in keys and keys[key] != pair:
            raise ValueError(f"conflicting ID alias: {key:08x}")
        keys[key] = pair
    if not keys:
        raise ValueError("no key triples")
    return [(key, *keys[key]) for key in sorted(keys)]


def firmware_module(path=None):
    candidates = ([Path(path).expanduser()] if path else [
        Path.home() / "src/orbkit-dev/obj/ps4fw-11.00/11.00",
        Path.home() / "ps4-abi-store/ps4/firmware/11.00"])
    for candidate in candidates:
        module = candidate / "system/common/lib" / MODULE if candidate.is_dir() else candidate
        if module.name != MODULE:
            raise ValueError(f"input must be the userspace {MODULE} or firmware root")
        if module.is_file():
            return module
    raise ValueError("local decrypted userspace module not found; supply --firmware")


def generate(module, output, start=0, count=128):
    output = Path(output).resolve()
    if output.is_relative_to(REPO):
        raise ValueError("generated header must be outside the source repository")
    image = module.read_bytes()
    values = constants(image)
    entries = triples(values)
    if start < 0 or count < 1 or count > 128 or start >= len(entries):
        raise ValueError("range requires 0 <= start < total and 1 <= count <= 128")
    selected = entries[start:start + count]
    digest = hashlib.sha256(image).hexdigest()
    text = ["/* Generated locally from userspace metadata; do not commit. */",
            f'#define REGWIDE_SOURCE_SHA256 "{digest}"',
            f"#define REGWIDE_TOTAL {len(entries)}u", f"#define REGWIDE_START {start}u",
            f"#define REGWIDE_MAX_SIZE {max(s for _, _, s in entries)}u",
            "static const struct regwide_key regwide_keys[] = {"]
    text += [f"    {{ 0x{k:08x}u, {t}u, {s}u }}," for k, t, s in selected]
    text += ["};", ""]
    output.parent.mkdir(parents=True, exist_ok=True)
    content = "\n".join(text)
    if not output.exists() or output.read_text() != content:
        output.write_text(content)
    lines = sum(1 + 2 * ((s + 63) // 64) for _, _, s in selected)
    full_lines = sum(1 + 2 * ((s + 63) // 64) for _, _, s in entries)
    print(f"module_sha256={digest} constants={len(values)} keys={len(entries)} "
          f"types={dict(Counter(t for _, t, _ in entries))} max_size={max(s for _, _, s in entries)} "
          f"range=[{start},{start + len(selected)}) calls={2*len(selected)} "
          f"key_lines={lines} full_key_lines={full_lines}")
    return entries


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--firmware", help="local userspace module or firmware root")
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--start", type=int, default=0, help="zero-based index sorted by unsigned ID")
    parser.add_argument("--count", type=int, default=128, help="keys this run, maximum 128")
    args = parser.parse_args()
    try:
        generate(firmware_module(args.firmware), args.out, args.start, args.count)
    except (ValueError, KeyError, IndexError, UnicodeError, OSError) as error:
        parser.exit(1, f"RegMgr metadata: {error}\n")


if __name__ == "__main__":
    main()
