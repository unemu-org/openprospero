"""Host policy and production rc script, runnable without a VM on macOS."""
import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import vm_clock

REPO = Path(__file__).resolve().parents[2]


class Clock(unittest.TestCase):
    def test_accelerator_and_architecture_guard(self):
        for arch in ('amd64', 'arm64'):
            for accel in ('tcg', 'hvf', 'kvm'):
                env = {'ACCEL': accel, 'CPU': 'unchanged'}
                args = vm_clock.qemu_args(env, arch)
                self.assertEqual(args, ['-smbios', 'type=1,product=OpenProspero-KVM-TSC']
                                 if arch == 'amd64' and accel == 'kvm' else [])
                self.assertEqual(env, {'ACCEL': accel, 'CPU': 'unchanged'})
        with patch.object(vm_clock.sys, 'platform', 'darwin'), patch.object(vm_clock.os, 'access', return_value=True):
            self.assertEqual(vm_clock.qemu_args({}), [])
        with patch.object(vm_clock.sys, 'platform', 'linux'):
            with patch.object(vm_clock.os, 'access', return_value=True):
                self.assertTrue(vm_clock.qemu_args({}))
                self.assertFalse(vm_clock.qemu_args({'ACCEL': 'tcg'}))
            with patch.object(vm_clock.os, 'access', return_value=False):
                self.assertFalse(vm_clock.qemu_args({}))

    def boot(self, product='OpenProspero-KVM-TSC', choices='HPET(950) TSC-low(800)',
             invariant='1', smp='1', active='HPET', fail_write=False):
        script = (REPO / 'tools/build/guest-clock.sh').read_text()
        # Supply only rc.subr and native host facts. Execute the actual start
        # function and sysctl selection with stock sh, including its failures.
        script = script.replace('. /etc/rc.subr', '')
        script = script.replace('load_rc_config "$name"', '')
        script = script.replace('run_rc_command "$1"', 'op_clock_start')
        with tempfile.TemporaryDirectory() as tmp:
            env = dict(os.environ, PRODUCT=product, CHOICES=choices, INVARIANT=invariant,
                       SMP_TSC=smp, ACTIVE=active, STATE=str(Path(tmp)/'selected'),
                       FAIL_WRITE=str(int(fail_write)))
            mocks = '''
kenv() { printf '%s\\n' "$PRODUCT"; }
sysctl() {
    case "$*" in
    '-n kern.timecounter.invariant_tsc') echo "$INVARIANT" ;;
    '-n kern.timecounter.smp_tsc') echo "$SMP_TSC" ;;
    '-n kern.timecounter.choice') echo "$CHOICES" ;;
    '-n kern.timecounter.hardware')
        if [ -f "$STATE" ]; then cat "$STATE"; else echo "$ACTIVE"; fi ;;
    kern.timecounter.hardware=*)
        [ "$FAIL_WRITE" = 0 ] || return 1
        printf '%s\\n' "${1#*=}" > "$STATE" ;;
    *) return 1 ;;
    esac
}
'''
            result = subprocess.run(['sh'], input=mocks+script, env=env,
                                    capture_output=True, text=True, timeout=5)
            selected = Path(env['STATE'])
            return result, selected.read_text().strip() if selected.exists() else None

    def test_kvm_selects_actual_tsc_name_and_reports_it(self):
        for counter in ('TSC', 'TSC-low'):
            result, selected = self.boot(choices=f'HPET(950) {counter}(800)')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(selected, counter)
            self.assertIn(f'op-clock: product=OpenProspero-KVM-TSC timecounter={counter}', result.stdout)

    def test_tcg_only_reports_current_counter(self):
        result, selected = self.boot(product='Standard PC (Q35 + ICH9, 2009)',
                                     choices='TSC-low(-100)', invariant='0', smp='0')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIsNone(selected)
        self.assertIn('timecounter=HPET', result.stdout)

    def test_failed_sync_unavailable_and_failed_selection_are_visible(self):
        for kwargs in ({'smp': '0'}, {'invariant': '0'}, {'choices': 'HPET(950) TSC-low(-100)'},
                       {'choices': 'HPET(950)'}, {'choices': 'TSC-low(bad)'}):
            result, selected = self.boot(**kwargs)
            self.assertNotEqual(result.returncode, 0)
            self.assertIsNone(selected)
            self.assertIn('ERROR', result.stdout)
        result, selected = self.boot(fail_write=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIsNone(selected)
        self.assertNotIn('timecounter=TSC', result.stdout)

    def test_shared_image_stages_product_tunables_only_on_amd64(self):
        spec = importlib.util.spec_from_file_location('clock_image_mock',
            REPO / 'tests/tools/test_arm64_tooling.py')
        tooling = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(tooling)
        helper = tooling.ToolingTests()
        helper.setUp()
        self.addCleanup(helper.doCleanups)
        helper.run_script('tools/build/mkimage.sh')
        amd64 = helper.root / 'obj/image/stage'
        loader = (amd64 / 'boot/loader.conf').read_text()
        self.assertIn('product_vars="smbios.system.product"', loader)
        self.assertNotIn('invariant_tsc', loader)
        profile = amd64 / 'boot/loader.conf.d/OpenProspero-KVM-TSC/clock.conf'
        self.assertIn('kern.timecounter.invariant_tsc="1"', profile.read_text())
        self.assertIn('kern.timecounter.smp_tsc="1"', profile.read_text())
        self.assertEqual((amd64 / 'etc/rc.d/op_clock').read_bytes(),
                         (REPO / 'tools/build/guest-clock.sh').read_bytes())
        helper.run_script('tools/build/mkimage.sh', '--arch', 'arm64')
        arm64 = helper.root / 'obj/image-arm64/stage'
        self.assertFalse((arm64 / 'etc/rc.d/op_clock').exists())
        self.assertNotIn('product_vars', (arm64 / 'boot/loader.conf').read_text())
        # Execute the unchanged shared QEMU launcher against its recording
        # double. KVM gets only SMBIOS; both hosts keep the reference CPU.
        cpu = (REPO / 'tools/qemu/amd64-cpu.txt').read_text().strip()
        for accel in ('kvm', 'tcg'):
            helper.run_script('tools/qemu/run.sh', *vm_clock.qemu_args({'ACCEL': accel}), ACCEL=accel)
            args = helper.calls_to('qemu')[-1]['args']
            self.assertEqual(args[args.index('-cpu')+1], cpu)
            self.assertEqual('-smbios' in args, accel == 'kvm')


if __name__ == '__main__':
    unittest.main()
