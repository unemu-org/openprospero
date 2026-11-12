#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Install portable oracle tests on the clean E1r production base."""
import argparse
from pathlib import Path
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('base_checkout', type=Path)
parser.add_argument('--base-revision', default='c41dbf051349e1f5554267ff6dba10bd2c29f3ef')
args = parser.parse_args()
root = args.base_checkout.resolve()
revision = subprocess.check_output(['git', '-C', str(root), 'rev-parse', 'HEAD'], text=True).strip()
base = subprocess.check_output(['git', '-C', str(root), 'rev-parse', args.base_revision], text=True).strip()
subprocess.run(['git', '-C', str(root), 'merge-base', '--is-ancestor', 'c41dbf051349e1f5554267ff6dba10bd2c29f3ef', base], check=True)
if revision != base:
    raise SystemExit(f'Expected base {args.base_revision} ({base}), found {revision}')
if subprocess.check_output(['git', '-C', str(root), 'status', '--porcelain'], text=True).strip():
    raise SystemExit('Base checkout must be clean before installing test support')
support = root / 'graphics/runtime/tests/support'
source = Path(__file__).resolve().parent
for name in ['interval_golden.rs', 'interval_observables.rs', 'interval_regression_fixtures.rs']:
    # The oracle source uses S4a's ownership paths; the pinned pre-S4a runtime
    # exposes the same state directly. Adapt test accesses only, preserving the
    # fixture corpus and every observable byte written by the base renderer.
    text = (source / name).read_text()
    text = text.replace('.lane.draws', '.draws').replace('.device.mappings', '.mappings')
    (support / name).write_text(text)
with (support / 'host_import.rs').open('a') as out:
    out.write('\n#[path = "interval_observables.rs"]\nmod interval_observables;\n#[path = "interval_golden.rs"]\nmod interval_golden;\n#[path = "interval_regression_fixtures.rs"]\nmod interval_regression_fixtures;\n')
p = support / 'draw_coverage.rs'
p.write_text(p.read_text().replace('mod htile_deferred;', 'pub(crate) mod htile_deferred;'))
p = support / 'htile_deferred.rs'
s = p.read_text()
for name in ['two_draws', 'metadata_copy', 'silent_boundaries', 'labels_and_submit_end', 'depth_texture_read']:
    s = s.replace(f'\nfn {name}(', f'\npub(crate) fn {name}(')
p.write_text(s)
print('Installed portable oracle test support; renderer/publication code is untouched.')

# Pin this installation to the exact supervisor-reviewed E1r + cleanup fix.
p = support / 'interval_observables.rs'
p.write_text(p.read_text().replace('const BASE: &str = "c41dbf051349e1f5554267ff6dba10bd2c29f3ef";', f'const BASE: &str = "{revision}";'))
print(f'Golden writer pinned to {revision}; no production files changed.')
