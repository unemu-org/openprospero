#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Extract RegMgr key triples from ONE decrypted userspace managed module.

Constant-only extraction preserves the original survey ordering. Optional indexed
extraction joins MethodDef names to bounded x86-64 AOT affine accessors, never
executes firmware, and requires matching MIN/MAX, category, type and size metadata.
No external packages, kernel inputs, or checked-in firmware tables.
"""
import argparse
from collections import Counter
import hashlib
import re
from pathlib import Path

MODULE = "Sce.Vsh.Registry.dll.sprx"
REPO = Path(__file__).resolve().parents[3]
MAX_SIZE = 65536
INDEXED_FIELD = re.compile(r"(.+_01_([0-9]{2})(?:_[A-Z0-9_]+)?)_([a-z].*)")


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


def metadata(image):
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
    return table, strings, blobs, rows, offsets, sizes, s, b, coded(2, 4, 8, 23)


def constants(image):
    table, strings, blobs, rows, offsets, sizes, s, b, parent_width = metadata(image)
    fields = {}
    for row in range(1, rows[4] + 1):
        p = offsets[4] + (row - 1) * sizes[4]
        namepos = uint(table, p + 2, s)
        end = strings.index(b"\0", namepos)
        fields[row] = strings[namepos:end].decode("utf-8")
    result = {}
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


def methods(image):
    table, strings, blobs, rows, offsets, sizes, s, b, _ = metadata(image)
    result = []
    for row in range(rows[6]):
        p = offsets[6] + row * sizes[6]
        namepos = uint(table, p + 8, s)
        end = strings.index(b"\0", namepos)
        name = strings[namepos:end].decode("utf-8")
        blobpos = uint(table, p + 8 + s, b)
        length, blobpos = compressed(blobs, blobpos)
        uint(blobs, blobpos + length - 1, 1)
        result.append((name, blobs[blobpos:blobpos + length]))
    return result


def executable_segments(image):
    """File offset, virtual address, file size of bounded ELF64 x86-64 text."""
    if image[:6] != b"\x7fELF\x02\x01" or uint(image, 18, 2) != 62:
        raise ValueError("indexed keys require an x86-64 ELF64 userspace module")
    offset, width, count = uint(image, 32, 8), uint(image, 54, 2), uint(image, 56, 2)
    if width != 56 or not 0 < count <= 128:
        raise ValueError("invalid ELF program headers")
    result = []
    for i in range(count):
        p = offset + i * width
        uint(image, p + width - 1, 1)
        if uint(image, p, 4) == 1 and uint(image, p + 4, 4) & 1:
            start, addr, size = (uint(image, p + j, 8) for j in (8, 16, 32))
            uint(image, start + size - 1, 1)
            result.append((start, addr, size))
    if not result:
        raise ValueError("no ELF executable segment")
    return result


def aot_bodies(image, method_count):
    """Mono x86 AOT method-address table: one rel32 CALL per MethodDef.

    Find a unique maximal table, including possible trailing runtime wrappers.
    Never pair metadata with native functions by their incidental code order.
    Every target must lie within a file-backed executable segment.
    """
    segments = executable_segments(image)
    candidates = []
    for start, addr, size in segments:
        end, p = start + size, start
        while p + 5 <= end:
            if image[p] != 0xe8:
                p += 1
                continue
            begin, targets = p, []
            while p + 5 <= end and image[p] == 0xe8:
                delta = int.from_bytes(image[p + 1:p + 5], "little", signed=True)
                target = addr + p - start + 5 + delta
                mapped = [f + target - v for f, v, n in segments if v <= target < v + n]
                if len(mapped) != 1:
                    break
                targets.append(mapped[0])
                p += 5
            if len(targets) >= method_count:
                candidates.append(targets[:method_count])
            p = max(p, begin + 1)
    if len(candidates) != 1:
        raise ValueError("expected one Mono AOT method-address table")
    return candidates[0]


def affine_accessor(image, offset):
    """Recognize only: (slot-1 < count) ? (slot << shift) + bias : category.

    Full leaf-body validation, including unsigned range check and return. An
    unfamiliar compiler/body fails closed instead of guessing IDs from adjacency.
    """
    code = image[offset:offset + 29]
    if (len(code) != 29 or code[:9] != bytes.fromhex("55 48 89 e5 8d 46 ff c1 e6")
            or code[10:12] != bytes.fromhex("81 c6")
            or code[16:18] != bytes.fromhex("83 f8") or code[19] != 0xb8
            or code[24:] != bytes.fromhex("0f 42 c6 5d c3")):
        raise ValueError("unsupported indexed AOT accessor")
    shift, count = code[9], code[18]
    if not 0 < shift < 32 or not 0 < count < 128:
        raise ValueError("unsupported indexed stride/range")
    bias, category = uint(code, 12, 4), uint(code, 20, 4)
    return bias + (1 << shift), 1 << shift, count, category


def indexed_families(image, values):
    """Return (suffix, first ID, stride, slots, type, size), one row per field."""
    definitions = methods(image)
    indexed = [(i, name[19:], sig) for i, (name, sig) in enumerate(definitions)
               if name.startswith("SCE_REGMGR_ENT_KEY_")]
    orphaned = {name[19:] for name in values if name.startswith("SCE_REGMGR_ENT_TYP_")
                and "SCE_REGMGR_ENT_KEY_" + name[19:] not in values}
    if not indexed:
        if orphaned:
            raise ValueError("indexed methods do not cover orphaned type metadata")
        return []
    bodies = aot_bodies(image, len(definitions))
    entries = [(i, name) for i, (name, _) in enumerate(definitions)
               if name.startswith("SCE_REGMGR_ENT_")]
    names = {name: i for i, name in entries}
    if len(names) != len(entries):
        raise ValueError("duplicate method names in indexed module")
    result = []
    for i, suffix, sig in indexed:
        # Instance method, one U4 argument, U4 result (ECMA-335 II.23).
        if sig != bytes.fromhex("20 01 09 09"):
            raise ValueError(f"unsupported indexed signature: {suffix}")
        match = INDEXED_FIELD.fullmatch(suffix)
        if not match:
            raise ValueError(f"unsupported indexed name: {suffix}")
        family, maximum, _ = match.groups()
        first, stride, count, category = affine_accessor(image, bodies[i])
        catname = "SCE_REGMGR_ENT_CAT_" + family
        if catname not in names:
            raise ValueError(f"missing indexed category: {suffix}")
        if definitions[names[catname]][1] != sig:
            raise ValueError(f"unsupported category signature: {suffix}")
        catfirst, catstride, catcount, catfallback = affine_accessor(image, bodies[names[catname]])
        if (values.get("SCE_REGMGR_ENT_MIN_" + family) != 1
                or values.get("SCE_REGMGR_ENT_MAX_" + family) != count
                or int(maximum) != count or (catstride, catcount, catfallback) != (stride, count, category)
                or catfirst != category or not 0 < first - category < stride
                or first + (count - 1) * stride > 0xffffffff):
            raise ValueError(f"inconsistent indexed range/category: {suffix}")
        # Reuse triple validation for type, size, and integer width.
        typed = triples({"SCE_REGMGR_ENT_KEY_" + suffix: first,
                         "SCE_REGMGR_ENT_TYP_" + suffix: values.get("SCE_REGMGR_ENT_TYP_" + suffix),
                         "SCE_REGMGR_ENT_SIZ_" + suffix: values.get("SCE_REGMGR_ENT_SIZ_" + suffix)})
        _, typ, size = typed[0]
        result.append((suffix, first, stride, count, typ, size))
    if orphaned != {row[0] for row in result}:
        raise ValueError("indexed methods do not cover orphaned type metadata")
    return result


def expanded_triples(image, values, family=None):
    fields = indexed_families(image, values)
    if family is not None:
        fields = [row for row in fields if INDEXED_FIELD.fullmatch(row[0])[1] == family]
        if not fields:
            raise ValueError(f"unknown indexed family: {family}")
    expanded = dict(values) if family is None else {}
    for suffix, first, stride, count, typ, size in fields:
        for slot in range(count):
            name = re.sub(r"_01_[0-9]{2}", f"_{slot + 1:02d}", suffix, count=1)
            expanded["SCE_REGMGR_ENT_KEY_" + name] = first + slot * stride
            expanded["SCE_REGMGR_ENT_TYP_" + name] = typ
            expanded["SCE_REGMGR_ENT_SIZ_" + name] = size
    return triples(expanded)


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


def outside_repository(output):
    output = Path(output).resolve()
    if output.is_relative_to(REPO):
        raise ValueError("generated output must be outside the source repository")
    return output


def inventory(module, output):
    """Local-only inventory: all omitted field templates with exact ID ranges."""
    output = outside_repository(output)
    image = module.read_bytes()
    fields = indexed_families(image, constants(image))
    lines = [f"# module_sha256={hashlib.sha256(image).hexdigest()}",
             "family_field\tfirst_id\tlast_id\tstride\tslots\ttype\tsize"]
    for name, first, stride, count, typ, size in fields:
        lines.append(f"{name}\t0x{first:08x}\t0x{first + (count - 1) * stride:08x}"
                     f"\t0x{stride:x}\t{count}\t{('int', 'string', 'binary')[typ]}\t{size}")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text("\n".join(lines) + "\n")


def generate(module, output, start=0, count=128, indexed=False, family=None):
    output = outside_repository(output)
    image = module.read_bytes()
    values = constants(image)
    entries = expanded_triples(image, values, family) if indexed or family else triples(values)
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
    parser.add_argument("--indexed", action="store_true", help="include all metadata-backed indexed slots; changes survey ordering")
    parser.add_argument("--family", help="emit only one indexed family, e.g. COMPANION_01_16")
    parser.add_argument("--inventory", type=Path, help="write local-only indexed field ID/type/size TSV")
    args = parser.parse_args()
    try:
        module = firmware_module(args.firmware)
        generate(module, args.out, args.start, args.count, args.indexed, args.family)
        if args.inventory:
            inventory(module, args.inventory)
    except (ValueError, KeyError, IndexError, UnicodeError, OSError) as error:
        parser.exit(1, f"RegMgr metadata: {error}\n")


if __name__ == "__main__":
    main()
