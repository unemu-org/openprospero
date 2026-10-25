"""Runner evidence must identify each guest operation and survive selection."""
import re
import subprocess
import unittest
from unittest.mock import Mock

import evf_guest as guest
import run


class EVFGuest(unittest.TestCase):
    @staticmethod
    def counters(count='2', status=0):
        return ('            Type  Use Memory  Req Size(s)\n'
                f'         sce_evf {count} 512 1234 64,512\n'
                f'evf-vmstat-rc={status}\n')

    def test_malloc_counters_require_success_and_raw_numeric_data(self):
        self.assertEqual(guest.live_count(self.counters('12345'),run.rc_of),12345)
        self.assertEqual(guest.live_count(self.counters('0'),run.rc_of),0)
        good = self.counters()
        for bad in ('', 'evf-vmstat-rc=0\n', good.replace('sce_evf','other'),
                    good.replace('evf-vmstat-rc=0\n',''), self.counters(status=1),
                    self.counters('1K'), self.counters('-1'), self.counters('1.5'),
                    self.counters('bogus'), good.replace('512 1234','512K 1234'),
                    good.replace('512 1234','512 1.2K'), good.replace('2 512 1234 64,512','2'),
                    good+'sce_evf 1 512 1234 64,512\n'):
            with self.subTest(output=bad):
                self.assertIsNone(guest.live_count(bad,run.rc_of))

    def test_cleanup_requires_both_samples_and_only_the_persistent_domain(self):
        good = self.counters()
        for before, after, expected in (
                (good,good,True), ('',good,False), (good,'',False),
                (self.counters(status=1),good,False), (good,self.counters(status=1),False),
                (self.counters('bad'),good,False), (good,self.counters('1K'),False),
                (self.counters('3'),good,False), (good,self.counters('3'),False)):
            with self.subTest(before=before,after=after):
                samples = iter((before,after))
                r = Mock()
                r.sh.side_effect = lambda cmd, **kw: next(samples) if cmd == guest.MALLOC_COUNTS else ''
                guest.check_evf(r,run.rc_of,'jexec sony')
                check = next(c for c in r.check.call_args_list
                             if c.args[0] == 'EVF process exit releases all objects and owners')
                self.assertEqual(check.args[1],expected)
                commands = [call.args[0] for call in r.sh.call_args_list]
                self.assertIn('./evf owner',commands[0])
                self.assertEqual(commands[1],guest.MALLOC_COUNTS)
                self.assertIn('./evf local',commands[2])

    def test_malloc_command_requests_raw_values_and_preserves_failure_status(self):
        self.assertIn('vmstat -H -m',guest.MALLOC_COUNTS)
        for status in (0,7):
            cmd = f"vmstat() {{ printf 'sce_evf 1 512 1234 64,512\\n'; return {status}; }}\n"
            out = subprocess.run(['sh'],input=cmd+guest.MALLOC_COUNTS,text=True,
                                 capture_output=True,check=True).stdout
            self.assertEqual(run.rc_of(out).get('evf-vmstat-rc'),status)
            self.assertEqual(guest.live_count(out,run.rc_of),1 if status == 0 else None)

    def test_empty_missing_markers_and_failed_status_never_pass(self):
        r = Mock()
        r.sh.return_value = ''
        guest.check_evf(r, run.rc_of, 'jexec sony')
        self.assertTrue(all(not x.args[1] for x in r.check.call_args_list))
        for mode, names in (
            ('owner', ['evf second Sony process opens distinct shared handles',
                       'evf peer reads creator bits and sets shared bits',
                       'evf peer delete returns measured EPERM',
                       'evf peer close preserves other handles and shared object',
                       'evf peer leaves a distinct opener for exit cleanup',
                       'evf owner observes peer bits after peer exit',
                       'evf owner deletes shared named object']),
            ('set', ['evf waiter exits with output guards intact',
                     'evf set wakes blocked waiter (provisional)']),
            ('cancel', ['evf waiter exits with output guards intact',
                        'evf cancel reports one queued waiter (provisional)',
                        'evf cancel wakes waiter with ECANCELED (provisional)']),
            ('delete', ['evf waiter exits with output guards intact',
                        'evf deleted waiter returns EIDRM (provisional)']),
            ('signal', ['evf waiter exits with output guards intact',
                        'evf EINTR preserves result and remaining time'])):
            names += ['evf create returns a signed positive KID']
            out = ''.join('ok   '+x+'\n' for x in names)+'evf-rc=0\npeer-rc=0\n'
            self.assertTrue(guest.ok(out, mode, run.rc_of))
            for name in names:
                self.assertFalse(guest.ok(out.replace('ok   '+name+'\n',''),mode,run.rc_of))
            for bad in (out+'FAIL late\n',out.replace('evf-rc=0','evf-rc=124'),out.replace('evf-rc=0','')):
                self.assertFalse(guest.ok(bad,mode,run.rc_of))

    def test_commands_parse_and_require_observed_kernel_wait(self):
        for mode in ('owner','set','cancel','delete','close','signal'):
            cmd = guest.command(mode)
            subprocess.run(['sh','-n'],input=cmd,text=True,check=True)
            self.assertIn('trap cleanup',cmd)
            self.assertIn('waitline',cmd)
            self.assertLess(cmd.index('waitline\n'),cmd.index('printf G >&3'))
            if mode != 'owner':
                self.assertLess(cmd.index('ps -H -o wchan='),cmd.index('printf G >&3'))
            else:
                self.assertLess(cmd.index('./evf peer'),cmd.index('printf G >&3'))

    def test_evf_selectors_and_packed_plan_keep_real_anchors(self):
        manifest = {'self': {'refused': {}}}
        plan = run.make_plan(manifest)
        records = run.contracts.load_toml(run.REPO+'/contracts/orbis/syscalls.toml','syscall')
        for selector in ('evf','evf.c','evf_create',*map(str,range(538,547))):
            self.assertEqual(run.select_groups([selector],plan,records),{'setup','evf'})
        selected = run.make_plan(manifest,{'setup','evf'})
        selected.bind(plan)
        self.assertTrue(all(plan.packed_commands[i]==cmd for i,cmd in zip(selected.ids,selected.commands)))
        for cmd,_,_,group in selected.commands:
            if group == 'evf' and re.search(r'\./evf(?: |$)',cmd):
                self.assertIn(run.J,cmd)
