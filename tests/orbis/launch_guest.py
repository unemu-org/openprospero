"""Bounded authored launch syscall fixture; require every result and exit status."""
from pathlib import Path
import re
import shlex

SOURCE = 'tests/orbis/images/launch.c'
NATIVE = 'tests/orbis/images/launch_native.c'


def command(jail):
    script = '''
s=/system/sys/SceSysCore.elf
if [ -e "$s" ] || [ -L "$s" ]; then echo FAIL-launch-fixture-path-exists; exit 1; fi
trap 'rm -f "$s"' EXIT HUP INT TERM
mkdir -p /system/sys && cp -f launch "$s" || exit 1
timeout -k 2 30 "$s" system; echo launch-system-rc=$?
timeout -k 2 10 ./launch title; echo launch-title-rc=$?
timeout -k 2 10 ./launch_native; echo launch-native-jail-rc=$?
'''.strip()
    return (f'{jail} sh -c ' + shlex.quote(script) +
            '; timeout -k 2 10 ./launch_native; echo launch-native-host-rc=$?')


def required():
    import contracts
    images = Path(__file__).with_name('images')
    return set().union(*(contracts.check_names(p, (images / Path(p).name).read_text())
                         for p in (SOURCE, NATIVE)))


def ok(out, rc_of):
    return ('FAIL' not in out and
            all(rc_of(out).get('launch-' + k + '-rc') == 0
                for k in ('system', 'title', 'native-jail', 'native-host')) and
            required() <= set(re.findall(r'^ok   (.+)$', out, re.M)))


def check_launch(r, rc_of, jail):
    out = r.sh(command(jail), timeout=65)
    r.image(SOURCE, out)
    r.image(NATIVE, out)
    r.check('Orbis launch: empty reservation, bounded states, budget membership and native isolation',
            ok(out, rc_of), out)
