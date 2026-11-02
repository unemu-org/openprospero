"""Budget guest oracle: require every check, every exit status, and bounded execution."""
from pathlib import Path
import re
import shlex

SOURCE = 'tests/orbis/images/budget.c'
NATIVE = 'tests/orbis/images/budget_native.c'


def command(jail):
    script = '''
s=/system/sys/SceSysCore.elf
if [ -e "$s" ] || [ -L "$s" ]; then echo FAIL-budget-fixture-path-exists; exit 1; fi
trap 'rm -f "$s"' EXIT HUP INT TERM
mkdir -p /system/sys && cp -f budget "$s" || exit 1
timeout -k 2 30 "$s" system; echo budget-system-rc=$?
timeout -k 2 10 ./budget title; echo budget-title-rc=$?
timeout -k 2 10 ./budget_native; echo budget-native-jail-rc=$?
'''.strip()
    return (f'{jail} sh -c ' + shlex.quote(script) +
            '; timeout -k 2 10 ./budget_native; echo budget-native-host-rc=$?')


def required():
    import contracts
    images = Path(__file__).with_name('images')
    return set().union(*(contracts.check_names(p, (images / Path(p).name).read_text())
                         for p in (SOURCE, NATIVE)))


def ok(out, rc_of):
    return ('FAIL' not in out and
            all(rc_of(out).get('budget-' + k + '-rc') == 0
                for k in ('system', 'title', 'native-jail', 'native-host')) and
            required() <= set(re.findall(r'^ok   (.+)$', out, re.M)))


def check_budget(r, rc_of, jail):
    out = r.sh(command(jail), timeout=65)
    r.image(SOURCE, out)
    r.image(NATIVE, out)
    r.check('Orbis reporting budgets: measured tables, title ENOSYS, created lifetime, fork exec identity and native isolation',
            ok(out, rc_of), out)
