#!/usr/bin/env python3
"""Conservative path selection for check.sh quick; no tracing/coverage inference.

Rules use case-sensitive fnmatch globs against repo-relative POSIX paths (a '*'
can cross '/'). First matching rule wins. Unmatched paths require the full gate.
Only execution below main invokes checks; planning and --dry-run are host-only.
"""
import argparse
from dataclasses import dataclass
from fnmatch import fnmatchcase
from pathlib import Path
import os
import shlex
import subprocess
import sys
import tomllib

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]


@dataclass
class Impact:
    full: bool
    groups: set[str]
    hosts: set[str]
    reasons: list[str]


def load_rules(path=HERE / 'impact.toml'):
    with open(path, 'rb') as stream:
        return tomllib.load(stream)


def validate_rules(rules, plan):
    """Reject stale selectors before running any checks, even on a docs-only diff."""
    import run

    for rule in rules['rule']:
        unknown = set(rule.get('groups', [])) - plan.groups
        if unknown:
            raise ValueError(f'{rule["name"]}: unknown groups: {sorted(unknown)}')
    for canary in rules.get('guest_canary', []):
        unknown = set(canary['when']) - plan.groups
        if unknown:
            raise ValueError(f'{canary["name"]}: unknown groups: {sorted(unknown)}')
        run.select_groups(canary['selectors'], plan, [])
    for section in ('rule', 'host_canary'):
        for row in rules[section]:
            for host in row.get('hosts', []):
                if host not in {'orbis', 'graphics', 'contracts', 'experiments'} and not (
                        host.startswith('test_') and (HERE / (host + '.py')).is_file()):
                    raise ValueError(f'{row["name"]}: unknown host check: {host}')


def select_paths(paths, rules, plan):
    """Resolve synthetic paths without git, builds or guest I/O."""
    import run

    groups, hosts, reasons = set(), set(), []
    full = False
    for path in sorted(set(paths)):
        for rule in rules['rule']:
            if (any(fnmatchcase(path, glob) for glob in rule['paths'])
                    and not any(fnmatchcase(path, glob) for glob in rule.get('exclude', []))):
                groups.update(rule.get('groups', []))
                hosts.update(rule.get('hosts', []))
                reasons.append(f'{path!r} -> {rule["name"]}: '
                               f'groups={rule.get("groups", [])}, hosts={rule.get("hosts", [])}')
                break
        else:
            full = True
            reasons.append(f'{path!r} -> UNKNOWN: FULL gate')

    # Host canaries run even for docs/no-diff plans, without starting a guest.
    for canary in rules['host_canary']:
        hosts.update(canary['hosts'])
        reasons.append(f'host canary {canary["name"]}: {canary["hosts"]}')
    if full:
        hosts.update(('orbis', 'graphics', 'contracts', 'experiments'))
        return Impact(True, set(plan.groups), hosts, reasons)

    # Empty selectors mean ALL to run.py: keep the docs/no-diff case distinct.
    if groups:
        for canary in rules.get('guest_canary', []):
            if groups.intersection(canary['when']):
                groups.update(canary['selectors'])
                reasons.append(f'guest canary {canary["name"]}: {canary["selectors"]}')
        selected = run.select_groups(sorted(groups), plan, [])
        reasons.append('dependency closure: ' + ', '.join(sorted(selected - groups)))
        # Preserve focused image selectors rather than widening them to whole xlate.
        groups.add('setup')
    return Impact(False, groups, hosts, reasons)


def changed_paths(repo, base):
    """Branch delta + staged/unstaged tracked changes + nonignored untracked files.

    Disable rename detection so both old and new names participate in selection.
    NUL framing preserves spaces, tabs and newlines in filenames.
    """
    def git(*args):
        return subprocess.check_output(['git', '-C', str(repo), *args])

    commit = git('rev-parse', '--verify', '--end-of-options', base + '^{commit}').decode().strip()
    outputs = (
        git('diff', '--name-only', '--no-renames', '-z', commit + '...HEAD', '--'),
        git('diff', '--cached', '--name-only', '--no-renames', '-z', 'HEAD', '--'),
        git('diff', '--name-only', '--no-renames', '-z', '--'),
        git('ls-files', '--others', '--exclude-standard', '-z'),
    )
    return sorted({os.fsdecode(path) for output in outputs for path in output.split(b'\0') if path})


def host_commands(hosts, repo=REPO):
    """Use the existing host suites; exclude the retired replay spike crate."""
    commands = [(repo, [sys.executable, 'tools/test_no_sony_keys.py'])]
    modules = sorted(h for h in hosts if h.startswith('test_'))
    if 'orbis' in hosts:
        commands.append((repo / 'tests/orbis', [sys.executable, '-m', 'unittest', 'discover',
                                              '-p', 'test_*.py']))
    elif modules:
        commands.append((repo / 'tests/orbis', [sys.executable, '-m', 'unittest', *modules]))
    for host, directory in (('contracts', 'tools/contracts'), ('experiments', 'tests/experiments/host')):
        if host in hosts:
            commands.append((repo / directory, [sys.executable, '-m', 'unittest', 'discover',
                                                '-p', 'test_*.py']))
    if 'graphics' in hosts:
        manifests = [*(repo / 'graphics').glob('*/Cargo.toml'),
                     *(repo / 'graphics/transport').glob('*/Cargo.toml')]
        for manifest in sorted(manifests):
            for action in ('test', 'clippy'):
                commands.append((manifest.parent, ['cargo', action, '--offline']))
        commands.append((repo / 'tests/vhost', [sys.executable, '-m', 'unittest',
                                               'test_run_nodraw']))
    return commands


def gate_command(impact, repo=REPO):
    if impact.full:
        return ['sh', str(repo / 'tools/check.sh'), 'all']
    if impact.groups:
        return ['sh', str(repo / 'tools/check.sh'), 'orbis',
                *(arg for group in sorted(impact.groups) for arg in ('--only', group))]
    return None


def execute(impact, commands, gate, repo=REPO):
    env = dict(os.environ, RUSTC_WRAPPER='', PYTHONDONTWRITEBYTECODE='1')
    for directory, command in commands:
        result = subprocess.run(command, cwd=directory, env=env)
        if result.returncode:
            return 128 - result.returncode if result.returncode < 0 else 1
    if gate:
        # The existing gate retains pin checks, locks, signals and partial status.
        os.chdir(repo)
        os.execvpe(gate[0], gate, env)
    if os.environ.get('OP_PIN_OVERRIDE') == '1':
        print('check (quick): PARTIAL UNPINNED host pass; full gate required before every merge')
        return 4
    print('check (quick): PARTIAL host pass; full gate required before every merge')
    return 5


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--base', default='main', metavar='REF')
    parser.add_argument('--dry-run', action='store_true', help='print selection/commands only')
    args = parser.parse_args(argv)
    import run

    try:
        rules = load_rules()
        paths = changed_paths(REPO, args.base)
        plan = run.make_plan({'self': {'refused': {}}})
        validate_rules(rules, plan)
        impact = select_paths(paths, rules, plan)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
    print(f'quick: base={args.base!r}; {len(paths)} changed path(s)')
    if any(fnmatchcase(path, glob) for path in paths for glob in
           ('runtime/orbis-xlate/**', 'kernel/sys/compat/sce/sce_xi*')):
        print('quick: translator differential checks run only in the full gate')
    for reason in impact.reasons:
        print('  ' + reason)
    selected = run.select_groups(sorted(impact.groups), plan, []) if impact.groups and not impact.full else None
    print('quick selection: ' + ('FULL gate (unknown path)' if impact.full else
          ', '.join(sorted(selected)) if selected else 'host checks only'))
    if selected is not None and selected.xlate_images is not None:
        print('  focused xlate images: ' + ', '.join(sorted(selected.xlate_images)))
    commands = host_commands(impact.hosts)
    gate = gate_command(impact)
    for directory, command in commands:
        print(f'  host ({directory.relative_to(REPO)}): {shlex.join(command)}')
    if gate:
        print('  gate: ' + shlex.join(gate))
    print('quick: development selection; tools/check.sh all remains the merge gate', flush=True)
    if args.dry_run:
        return 0
    return execute(impact, commands, gate)


if __name__ == '__main__':
    sys.exit(main())
