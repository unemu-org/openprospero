"""Read ABI facts, never library bytes. Private output must stay outside git."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tomllib

TITLE = ('bSDxEpGzmUE', 'U9t5kJAWPnA', 'i1kREW2pchs')
ABSENT = ('cjt-4ySmYTs', '9jJTRrWCWK0', 'W0Aa+HAwN6U')


def public_plan(root):
    root = Path(root)
    lock = tomllib.loads(Path(__file__).resolve().parents[2].joinpath('contracts/orbdata.lock').read_text())['orbdata']
    paths = [root / 'measured/ps4/libkernel' / name for name in ('core.json', 'kernel.json', 'identity.json')]
    inventory_revision = subprocess.check_output(['git', '-C', str(root), 'rev-parse', 'HEAD'], text=True).strip()
    # The working checkout can be newer than the contract. Read the pinned
    # objects directly, without checking out or modifying the external tree.
    contents = {str(p.relative_to(root)): subprocess.check_output(
        ['git', '-C', str(root), 'show', f'{inventory_revision if p.name == "identity.json" else lock}:{p.relative_to(root)}']) for p in paths}
    core, kernel, identity = [json.loads(contents[str(p.relative_to(root))]) for p in paths]
    exports = {nid for f in identity['identity']['functions'] for nid in f['exported']}
    if not set(TITLE) <= exports or set(ABSENT) & exports:
        raise ValueError('title export inventory changed')
    if any(core['functions'][nid].get('only_in') != 'libkernel_sys.sprx' for nid in ABSENT[:2]):
        raise ValueError('system-only fork export facts changed')
    anchor, = [f for f in identity['identity']['functions'] if 'U9t5kJAWPnA' in f['exported']]
    if (identity['identity']['sha256'] != kernel['kernel']['sha256'] or
            anchor['start'] != core['functions']['U9t5kJAWPnA']['address']):
        raise ValueError('supplementary export inventory image differs from pinned facts')
    stub, = [f for f in kernel['kernel']['stubs']['found'] if f['nr'] == 2]
    if stub.get('exported'):
        raise ValueError('fork stub export inventory changed')
    return {'schema': 1, 'orbdata': lock, 'inventory_revision': inventory_revision,
            'route': 'RAW_LIBKERNEL_STUB_NO_PUBLIC_FORK',
            'library_sha256': identity['identity']['sha256'],
            'fork_delta': int(stub['address'], 16) - int(anchor['start'], 16),
            'facts': {name: hashlib.sha256(data).hexdigest() for name, data in contents.items()},
            'callback_execution': 'NOT EXERCISED: raw stub has no public atfork dispatch contract'}


if __name__ == '__main__':
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('orbdata')
    ap.add_argument('--out', required=True)
    a = ap.parse_args()
    out = Path(a.out).resolve()
    if out.is_relative_to(Path(__file__).resolve().parents[2]):
        ap.error('private ABI metadata must stay outside the repository')
    plan = public_plan(a.orbdata)
    out.write_text(json.dumps(plan, indent=2) + '\n')
    out.chmod(0o600)
