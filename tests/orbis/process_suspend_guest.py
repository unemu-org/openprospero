"""Measured lifecycle sequence plus explicitly assumed authorization/overlap."""
from pathlib import Path
import re
import shlex

SOURCE = 'tests/orbis/images/process_suspend.c'


def command(jail):
    script = '''s=/system/sys/SceSysCore.elf
if [ -e "$s" ] || [ -L "$s" ]; then echo FAIL-suspend-fixture-path-exists; exit 1; fi
trap 'rm -f "$s"' EXIT HUP INT TERM
mkdir -p /system/sys && cp -f process_suspend "$s" || exit 1
timeout -k 2 30 "$s" system; echo suspend-system-rc=$?
timeout -k 2 10 ./process_suspend title; echo suspend-title-rc=$?
'''
    return f'{jail} sh -c ' + shlex.quote(script)


def required(source=SOURCE):
    import contracts
    return contracts.check_names(source, Path(__file__).with_name('images').joinpath(Path(source).name).read_text())


def ok(out, rc_of):
    return ('FAIL' not in out and all(rc_of(out).get('suspend-' + k + '-rc') == 0
            for k in ('system', 'title')) and
            required() <= set(re.findall(r'^ok   (.+)$', out, re.M)))


def check_process_suspend(r, rc_of, jail):
    out = r.sh(command(jail), timeout=65)
    r.image(SOURCE, out)
    r.check('process suspend retail sequence stops all target threads and preserves exit events', ok(out, rc_of), out)
