"""Runner evidence must identify each semaphore guest operation and survive selection."""
from pathlib import Path
import subprocess
import unittest
from unittest.mock import Mock

import contracts
import run
import sema_guest as guest


class SemaGuest(unittest.TestCase):
    @staticmethod
    def counters(count='1', status=0):
        return ('            Type  Use Memory  Req Size(s)\n'
                f'        sce_sema {count} 512 1234 64,512\n'
                f'sema-vmstat-rc={status}\n')

    def test_malloc_counters_require_success_and_raw_numeric_data(self):
        self.assertEqual(guest.live_count(self.counters('12345'),run.rc_of),12345)
        good = self.counters()
        for bad in ('', 'sema-vmstat-rc=0\n', good.replace('sce_sema','sce_evf'),
                    good.replace('sema-vmstat-rc=0\n',''), self.counters(status=1),
                    self.counters('1K'), self.counters('-1'), self.counters('bogus'),
                    good.replace('512 1234','512K 1234'), good+'sce_sema 1 512 1234 64,512\n'):
            with self.subTest(output=bad):
                self.assertIsNone(guest.live_count(bad,run.rc_of))
        out = subprocess.run(['sh'],input="vmstat() { printf 'sce_sema 1 5 6 64\\n'; return 7; }\n"
                             + guest.MALLOC_COUNTS,text=True,capture_output=True,check=True).stdout
        self.assertEqual(run.rc_of(out).get('sema-vmstat-rc'),7)
        self.assertIsNone(guest.live_count(out,run.rc_of))

    def test_cleanup_requires_both_samples_and_only_the_persistent_domain(self):
        good = self.counters()
        for before, after, expected in (
                (good,good,True), ('',good,False), (good,'',False),
                (self.counters('2'),good,False), (good,self.counters('2'),False),
                (good,self.counters(status=1),False)):
            with self.subTest(before=before,after=after):
                samples = iter((before,after))
                r = Mock()
                r.sh.side_effect = lambda cmd, **kw: next(samples) if cmd == guest.MALLOC_COUNTS else ''
                guest.check_sema(r,run.rc_of,'jexec sony')
                self.assertEqual(r.check.call_args_list[-1].args[1],expected)
                commands = [call.args[0] for call in r.sh.call_args_list]
                self.assertIn('./sema owner',commands[0])
                self.assertIn('./sema peer',commands[0])
                self.assertEqual(commands[1],guest.MALLOC_COUNTS)
                self.assertIn('./sema local',commands[2])

    def test_empty_output_never_passes(self):
        r = Mock()
        r.sh.return_value = ''
        guest.check_sema(r, run.rc_of, 'jexec sony')
        self.assertTrue(all(not x.args[1] for x in r.check.call_args_list))

    def test_each_mode_requires_every_named_check(self):
        source = Path(run.REPO, guest.SOURCE).read_text()
        names = contracts.check_names(guest.SOURCE, source)
        for mode, required in guest.REQUIRED.items():
            self.assertTrue(required <= names, required - names)
            out = ''.join('ok   '+x+'\n' for x in required)+'sema-rc=0\npeer-rc=0\n'
            self.assertTrue(guest.ok(out, mode, run.rc_of))
            for name in required:
                self.assertFalse(guest.ok(out.replace('ok   '+name+'\n',''),mode,run.rc_of))
            for bad in (out+'FAIL late\n',out.replace('sema-rc=0','sema-rc=124'),
                        out.replace('sema-rc=0','')):
                self.assertFalse(guest.ok(bad,mode,run.rc_of))
        out = ''.join('ok   '+x+'\n' for x in guest.REQUIRED['owner'])+'sema-rc=0\npeer-rc=1\n'
        self.assertFalse(guest.ok(out,'owner',run.rc_of))

    def test_commands_parse_and_require_observed_kernel_wait(self):
        for mode in ('owner',)+guest.MODES:
            cmd = guest.command(mode)
            subprocess.run(['sh','-n'],input=cmd,text=True,check=True)
            self.assertIn('trap cleanup',cmd)
            self.assertLess(cmd.index('waitline\n'),cmd.index('printf G >&3'))
            if mode != 'owner':
                self.assertLess(cmd.index('ps -H -o wchan='),cmd.index('printf G >&3'))
                self.assertIn('scesem',cmd)
            else:
                self.assertLess(cmd.index('./sema peer'),cmd.index('printf G >&3'))

    def test_sema_selectors_and_packed_plan_keep_real_anchors(self):
        manifest = {'self': {'refused': {}}}
        plan = run.make_plan(manifest)
        records = run.contracts.load_toml(run.REPO+'/contracts/orbis/syscalls.toml','syscall')
        for selector in ('sema','sema.c','osem_create',*map(str,range(549,557))):
            self.assertEqual(run.select_groups([selector],plan,records),{'setup','sema'})
        selected = run.make_plan(manifest,{'setup','sema'})
        selected.bind(plan)
        self.assertTrue(all(plan.packed_commands[i]==cmd for i,cmd in zip(selected.ids,selected.commands)))
        for cmd,_,_,group in selected.commands:
            if group == 'sema' and './sema' in cmd:
                self.assertIn(run.J,cmd)


if __name__ == '__main__':
    unittest.main()
