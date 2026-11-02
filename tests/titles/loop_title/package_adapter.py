#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Adapt a build-local copy of the kit recipe; never modify the kit checkout."""
import argparse
import hashlib
from pathlib import Path
import shlex
import sys
import xml.etree.ElementTree as ET

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'experiments'))
from stage_adapter import stage_recipe


def generate_keystone(passcode):
    """Return OpenProspero's own 96 bytes; a console rejects this keystone."""
    passcode = passcode.encode('ascii')
    if len(passcode) != 32:
        raise ValueError('keystone passcode must be 32 ASCII characters')
    header = b'keystone\x02\x00\x01\x00' + bytes(20)
    fingerprint = hashlib.sha256(b'OpenProspero keystone fingerprint v1\0' + passcode).digest()
    digest = hashlib.sha256(b'OpenProspero keystone digest v1\0' + header + fingerprint).digest()
    return header + fingerprint + digest


def read_gp4_passcode(path):
    package = ET.parse(path).find('./volume/package')
    if package is None or 'passcode' not in package.attrib:
        raise ValueError('GP4 package must specify a keystone passcode')
    return package.attrib['passcode']


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument('--kit', type=Path)
    source.add_argument('--gp4', type=Path, help='generate a keystone from this GP4')
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    if args.gp4 is not None:
        keystone = generate_keystone(read_gp4_passcode(args.gp4))
        args.out.write_bytes(keystone)
        return
    hook = '''# Loop: display metadata in the staged SFO.
sfo_set DISP_LOCATION_1 Integer 4 0
sfo_set DISP_LOCATION_2 Integer 4 0
chmod 755 "$STAGE/eboot.bin"

'''
    keystone_hook = f'''  # OpenProspero's own keystone, using the kit's staged GP4 passcode.
  python3 -B {shlex.quote(str(Path(__file__).resolve()))} --gp4 pkg.gp4 --out sce_sys/keystone
'''
    try:
        recipe = stage_recipe(args.kit, hook, keystone_hook)
    except ValueError as error:
        parser.error(str(error))
    args.out.mkdir(parents=True, exist_ok=True)
    script = args.out / 'make-pkg.sh'
    script.write_text(recipe)
    script.chmod(0o755)


if __name__ == '__main__':
    main()
