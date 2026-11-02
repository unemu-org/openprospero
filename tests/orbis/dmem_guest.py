"""Stage only authored fixtures at the listed SysCore path, with bounded runs."""
import shlex


def staged_command(jail, image, mode, status):
    script = f'''s=/system/sys/SceSysCore.elf
if [ -e "$s" ] || [ -L "$s" ]; then echo FAIL-dmem-fixture-path-exists; exit 1; fi
trap 'rm -f "$s"' EXIT HUP INT TERM
mkdir -p /system/sys && cp -f /root/orbis/{image} "$s" || exit 1
timeout -k 2 60 {('"$s"' if mode == 'system' else '/root/orbis/' + image)} {mode}; echo {status}=$?
'''
    return f'{jail} sh -c ' + shlex.quote(script)
