"""Check fork guest oracles against absent, incomplete and failed evidence."""
from pathlib import Path
import subprocess
import unittest
from unittest.mock import Mock

import fork_guest as guest
import run


class ForkGuest(unittest.TestCase):
    @staticmethod
    def scalar():
        return ''.join('ok   '+x+'\n' for x in guest.required())+'fork-rc=0\n'

    @staticmethod
    def stress():
        return ('ok   '+guest.STRESS+'\nok   '+guest.GROUP_SIGNAL+'\n'
                'fork-gate-waits=3\nfork-single-boundary=2\n'
                'fork-fbt-rc=0\nfork-stress-rc=0\nfork-trace-rc=0\n')

    def test_scalar_requires_each_claim_and_a_success_status(self):
        good=self.scalar()
        self.assertTrue(guest.scalar_ok(good,run.rc_of))
        for line in good.splitlines(keepends=True):
            self.assertFalse(guest.scalar_ok(good.replace(line,''),run.rc_of))
        for bad in ('', good+'FAIL late\n',good.replace('fork-rc=0','fork-rc=124')):
            self.assertFalse(guest.scalar_ok(bad,run.rc_of))

    def test_stress_requires_sleep_boundary_signals_and_vm_results(self):
        good=self.stress()
        self.assertTrue(guest.stress_ok(good,run.rc_of))
        for line in good.splitlines(keepends=True):
            self.assertFalse(guest.stress_ok(good.replace(line,''),run.rc_of))
        for bad in ('',good+'FAIL\n',good+'dtrace: 1 dynamic variable drop\n',
                    good.replace('waits=3','waits=0'),good.replace('boundary=2','boundary=0'),
                    good+'FAIL fork stress: no fork1 SINGLE_BOUNDARY thread_single\n'):
            self.assertFalse(guest.stress_ok(bad,run.rc_of))

    def test_allocator_oracle_requires_both_valid_samples(self):
        good='sce_dynlib 0 0 1234 64,512\nfork-vmstat-rc=0\n'
        self.assertEqual(guest.live_count(good,run.rc_of),0)
        for bad in ('',good.replace('rc=0','rc=1'),good.replace('0 0','1K 0'),
                    good+good,good.replace('sce_dynlib','sce_dmem')):
            self.assertIsNone(guest.live_count(bad,run.rc_of))
        r=Mock();r.sh.return_value=''
        guest.check_fork(r,run.rc_of,'jexec sony')
        self.assertTrue(all(not x.args[1] for x in r.check.call_args_list))

    def test_stress_shell_is_bounded_and_cleans_up_its_own_tracer(self):
        command=guest.stress_command(run.J)
        subprocess.run(['sh','-n'],input=command,text=True,check=True)
        self.assertIn('timeout -k 2 90 ./fork_driver "$p.stop"',command)
        self.assertIn(': >"$p.stop"',command)
        self.assertIn('FORK-GATE-WAIT 256) within the bound',command)
        self.assertIn('FORK-SINGLE 2) within the bound',command)
        self.assertIn('trap cleanup',command)
        self.assertIn('kill -TERM "$d"; wait "$d"',command)
        self.assertNotIn('kill -INT',command)
        self.assertNotIn('chill(',command)

    def test_live_fork_contracts_and_images_select_the_fork_group(self):
        manifest={'self':{'refused':{}}}
        plan=run.make_plan(manifest)
        records=run.contracts.load_toml(run.REPO+'/contracts/orbis/syscalls.toml','syscall')
        for selector in ('fork','fork_orbis.c','fork_driver.c','2','7','59','66','251'):
            self.assertEqual(run.select_groups([selector],plan,records),{'setup','fork'})
        selected=run.make_plan(manifest,{'setup','fork'});selected.bind(plan)
        self.assertTrue(all(plan.packed_commands[i]==cmd for i,cmd in zip(selected.ids,selected.commands)))


if __name__ == '__main__':
    unittest.main()
