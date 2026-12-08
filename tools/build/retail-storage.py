#!/usr/bin/env python3
"""ADR-015 private plain retail providers. All capacities are ASSUMED.

RETAIL_SIZE_DA0X<number> overrides a capacity (bytes or k/m/g suffix).
No owner-console data, crypto metadata, title marker or raw-log format.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import tempfile

# name, firmware subtree, ASSUMED capacity; only 15 is existence-only.
# Raw 8 and its .crypt jail alias share this clean scratch UFS2 provider.
LAYOUT = (
    ("da0x4.crypt", "system", "1536m"),
    ("da0x5.crypt", "system_ex", "1024m"),
    ("da0x0.crypt", "preinst", "256m"),
    ("da0x1.crypt", None, "64m"),
    ("da0x9.crypt", None, "512m"),
    ("da0x13.crypt", None, "2048m"),
    ("da0x14.crypt", None, "128m"),
    ("da0x12.crypt", None, "256m"),
    ("da0x8", None, "64m"),
    ("da0x15", None, "64m"),
)


def capacity(value):
    match = re.fullmatch(r"([1-9][0-9]*)([kKmMgG]?)", value)
    if not match:
        raise ValueError(f"invalid capacity: {value}")
    size = int(match[1]) * (1024 ** ("kmg".index(match[2].lower()) + 1) if match[2] else 1)
    if size < 8 * 1024 * 1024 or size % 512:
        raise ValueError("capacity must be sector aligned and at least 8 MiB")
    return size


def escape(value):
    return "".join(chr(b) if 33 <= b <= 126 and chr(b) not in "#\\=" else f"\\{b:03o}"
                   for b in os.fsencode(value))


def tree_manifest(source, content_dir):
    lines = ["/set uid=0 gid=0", ". type=dir mode=0755"]
    hashes = {}
    if source is not None:
        if not source.is_dir():
            raise ValueError(f"missing firmware subtree: {source}")
        for path in sorted(source.rglob("*")):
            relative = path.relative_to(source).as_posix()
            info = path.lstat()
            entry = f"./{escape(relative)} mode={stat.S_IMODE(info.st_mode):04o}"
            if stat.S_ISDIR(info.st_mode):
                entry += " type=dir"
            elif stat.S_ISREG(info.st_mode):
                # makefs decodes mtree names and links, but not contents=.
                # Give it safe relative paths without mutating firmware input.
                content_dir.mkdir(exist_ok=True)
                staged = content_dir / str(len(hashes))
                shutil.copyfile(path, staged)
                entry += f" type=file contents=contents/{staged.name}"
                hashes[relative] = hashlib.sha256(path.read_bytes()).hexdigest()
            elif stat.S_ISLNK(info.st_mode):
                entry += f" type=link link={escape(os.readlink(path))}"
            else:
                raise ValueError(f"unexpected firmware node: {path}")
            lines.append(entry)
    return "\n".join(lines) + "\n", hashes


def check_superblock(path):
    with path.open("rb") as image:
        image.seek(65536)
        sb = image.read(8192)
    if (len(sb) != 8192 or struct.unpack_from("<I", sb, 0x55c)[0] != 0x19540119
            or sb[0xd1] != 1 or struct.unpack_from("<Q", sb, 0x3e8)[0] != 65536):
        raise ValueError(f"not clean UFS2 at mini's superblock location: {path}")


def build(firmware, out, makefs="makefs", epoch="0"):
    out.mkdir(parents=True, exist_ok=True)
    # Invalidate any previous manifest before changing its providers.
    (out / "manifest.json").unlink(missing_ok=True)
    records = []
    for name, subtree, default in LAYOUT:
        key = "RETAIL_SIZE_" + name.split(".")[0].upper()
        size = capacity(os.environ.get(key, default))
        raw = name == "da0x15"
        path = out / (name + ".img")
        hashes = {}
        with tempfile.TemporaryDirectory(prefix="retail-storage-") as tmp:
            temporary = Path(tmp, "provider.img")
            if raw:
                with temporary.open("wb") as image:
                    image.truncate(size)
            else:
                spec, hashes = tree_manifest(firmware / subtree if subtree else None, Path(tmp, "contents"))
                manifest = Path(tmp, "tree.mtree")
                manifest.write_text(spec)
                subprocess.run([makefs, "-t", "ffs", "-B", "little", "-s", str(size),
                                "-T", epoch, "-o", "version=2", "-o", "density=16384",
                                str(temporary), str(manifest)], check=True, cwd=tmp)
                check_superblock(temporary)
            # Preserve holes while publishing each generated backing image.
            with temporary.open("rb") as src, path.open("wb") as dst:
                while block := src.read(1024 * 1024):
                    if block.count(0) == len(block):
                        dst.seek(len(block), 1)
                    else:
                        dst.write(block)
                dst.truncate(size)
        records.append(dict(name=name, file=path.name, serial="op-" + name,
                            bytes=size, size_provenance="ASSUMED", sector_size=512,
                            filesystem="raw-zero" if raw else "ufs2", source=subtree,
                            seed="none", uid_gid="ASSUMED 0:0", source_sha256=hashes))
    (out / "manifest.json").write_text(json.dumps(records, indent=2) + "\n")
    return records


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("firmware", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--makefs", default=os.environ.get("MAKEFS", "makefs"))
    parser.add_argument("--epoch", default=os.environ.get("SOURCE_DATE_EPOCH", "0"))
    args = parser.parse_args()
    build(args.firmware.resolve(), args.out.resolve(), args.makefs, args.epoch)


if __name__ == "__main__":
    main()
