#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Extract only the kit's directory staging and metadata recipe (ADR-016)."""
import argparse
from pathlib import Path


ANCHOR = '# create-gp4 records orig_path verbatim, so it must run with the stage as cwd.'


def stage_recipe(kit, before_gp4='', after_gp4=''):
    recipe = (kit / 'scripts/ps4/make-pkg.sh').read_text()
    if recipe.count(ANCHOR) != 1:
        raise ValueError('kit recipe changed; review the stage-only boundary (ADR-016)')
    # Discard the entire upstream tail. Never retain its signing commands, even
    # behind an environment-dependent early exit.
    prefix = recipe.split(ANCHOR)[0]
    return prefix + before_gp4 + '''
# Directory metadata only; no package generation (ADR-016).
(
  cd "$STAGE"
  "$CREATE_GP4" -out pkg.gp4 --content-id="$CONTENT_ID" --files "${GP4_FILES[*]}" > /dev/null
  gp4_patch_rootdir pkg.gp4 ${EXTRA_DIRS+"${EXTRA_DIRS[@]}"}
''' + after_gp4 + ''')
echo "pkg-stage: $STAGE (stage only; ADR-016)"
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--kit', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(stage_recipe(args.kit))


if __name__ == '__main__':
    main()
