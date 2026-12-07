# SPDX-License-Identifier: BSD-2-Clause
"""Best-effort vCPU boost inside the existing board launcher's systemd job.

Use util-linux rather than duplicating host_sched.rs's sched_setattr ABI.
Only -m is supplied: preserve policy, priority, nice and the maximum clamp.
The supervisor watches while its launch/gate runs, so late-created vCPUs and
successive gate VMs are covered without a new daemon or QEMU wrapper.
"""
from contextlib import contextmanager
from pathlib import Path
import re
import shutil
import subprocess
import sys
import threading

PROC = Path('/proc')
CGROUP_ROOT = Path('/sys/fs/cgroup')


def report(log, message):
    try:
        print('qemu-uclamp: ' + message, file=log, flush=True)
    except (OSError, ValueError, UnicodeError):
        pass  # Diagnostics must not prevent launch/cleanup either.


def minimum(env, log):
    value = env.get('OP_QEMU_UCLAMP_MIN', '1024')
    if not re.fullmatch(r'[0-9]{1,10}', value) or int(value) > 1024:
        report(log, 'env=invalid-default-1024')
        return 1024
    return int(value)


def start_time(task):
    # /proc stat field 22; comm can itself contain spaces and parentheses.
    return (task/'stat').read_text().rpartition(')')[2].split()[19]


class Watcher:
    def __init__(self, members, qemu, tool, value, log):
        self.members, self.qemu, self.tool = members, qemu, tool
        self.value, self.log = value, log
        self.stop = threading.Event()
        self.seen = set()

    def scan(self):
        live = set()
        for pid in self.members.read_text().split():
            if not pid.isascii() or not pid.isdecimal():
                continue
            proc = PROC/pid
            try:
                if (proc/'exe').resolve(strict=True) != self.qemu:
                    continue
                identity = (pid, start_time(proc))
                tasks = list((proc/'task').iterdir())
            except (OSError, IndexError):
                continue  # Non-QEMU or a process that exited during discovery.
            for task in tasks:
                if self.stop.is_set():
                    return
                try:
                    name = (task/'comm').read_text().strip()
                    if not re.fullmatch(r'CPU [0-9]+/KVM', name):
                        continue
                    key = (*identity, task.name, start_time(task))
                except (OSError, IndexError):
                    continue
                live.add(key)
                if key in self.seen:
                    continue
                prefix = f'pid={pid} tid={task.name} thread={name!r} uclamp_min={self.value}'
                # Discovery is a snapshot: an earlier setter may have blocked
                # while this task exited, changed name or left the job. Recheck
                # scope and both start times immediately before using the TID.
                # This narrows the reuse race; uclampset has no pidfd interface.
                try:
                    if (pid not in self.members.read_text().split() or
                            (proc/'exe').resolve(strict=True) != self.qemu or
                            start_time(proc) != identity[1] or
                            (task/'comm').read_text().strip() != name or
                            start_time(task) != key[-1]):
                        continue
                except (OSError, IndexError):
                    continue  # Exited or no longer a discoverable vCPU.
                self.seen.add(key)  # Attempt once, including unsupported/denied.
                try:
                    result = subprocess.run([self.tool, '-m', str(self.value), '-p', task.name],
                        stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=2)
                    detail = (result.stderr or result.stdout).strip()
                    status = 'ok' if result.returncode == 0 else f'exit:{result.returncode} {detail!r}'
                except (OSError, subprocess.SubprocessError) as error:
                    status = f'error:{error!r}'
                report(self.log, f'{prefix} result={status}')
        self.seen.intersection_update(live)

    def run(self):
        try:
            while not self.stop.is_set():
                self.scan()
                self.stop.wait(0.25)
        except Exception as error:
            report(self.log, f'result=watch-stopped error={error!r}')


@contextmanager
def watch(env, unit, log=None):
    """Never change the launch outcome. Other hosts leave env and proc unread.

    Exact cgroup membership confines discovery to the caller's existing unit,
    including children that setsid/reparent (dev worker and gate step groups).
    No system/cgroup scheduling property or non-vCPU task is changed.
    """
    worker = thread = None
    log = sys.stderr if log is None else log
    try:
        if sys.platform == 'linux' and env.get('ACCEL') == 'kvm':
            value = minimum(env, log)
            if value == 0:
                report(log, 'uclamp_min=0 result=disabled')
            else:
                tool = shutil.which('uclampset', path=env.get('PATH'))
                if tool is None:
                    raise RuntimeError('uclampset missing (util-linux)')
                cgroup = next(line[3:] for line in (PROC/'self/cgroup').read_text().splitlines()
                              if line.startswith('0::'))
                if Path(cgroup).name != unit or not unit.endswith('.service'):
                    raise RuntimeError('not in the expected systemd job')
                members = CGROUP_ROOT/cgroup.lstrip('/')/'cgroup.procs'
                qemu = Path(shutil.which(env['QEMU'], path=env.get('PATH')) or env['QEMU']).resolve(strict=True)
                worker = Watcher(members, qemu, tool, value, log)
                thread = threading.Thread(target=worker.run, name='qemu-uclamp', daemon=True)
                thread.start()
                report(log, f'uclamp_min={value} result=watching unit={unit}')
    except Exception as error:
        report(log, f'result=skipped error={error!r}')
    try:
        yield
    finally:
        if worker is not None:
            worker.stop.set()
        if thread is not None and thread.ident is not None:
            thread.join()  # At most the in-flight uclampset's two-second timeout.
