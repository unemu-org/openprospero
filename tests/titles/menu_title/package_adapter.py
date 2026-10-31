#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Adapt a build-local copy of the kit recipe; never modify the kit checkout."""
import argparse
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--kit', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    recipe = (args.kit / 'scripts/ps4/make-pkg.sh').read_text()
    anchor = '# create-gp4 records orig_path verbatim, so it must run with the stage as cwd.'
    if recipe.count(anchor) != 1:
        parser.error('kit package recipe changed; review the SFO insertion point')
    hook = '''# S28: PkgTool supports arbitrary integer SFO entries. Keep these in
# the staged SFO AND the package, before create-gp4/pkg_build.
sfo_set DISP_LOCATION_1 Integer 4 0
sfo_set DISP_LOCATION_2 Integer 4 0
chmod 755 "$STAGE/eboot.bin"
if [[ "${S28_STAGE_ONLY:-0}" == 1 ]]; then
  echo "S28MENU pkg-stage: $STAGE (stage only; no signed package)"
  exit 0
fi

'''
    args.out.mkdir(parents=True, exist_ok=True)
    script = args.out / 'make-pkg.sh'
    script.write_text(recipe.replace(anchor, hook + anchor))
    script.chmod(0o755)


if __name__ == '__main__':
    main()
