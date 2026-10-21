"""Host checks of the two-process guest runner's fail-closed oracles."""
import subprocess
import unittest
from unittest.mock import Mock

import ipmi_guest as guest
import run


def normal_output(mode='normal'):
    names = ['ipmi handshake has separate result', 'ipmi live connection keeps server EBUSY',
             'ipmi destroy session', 'ipmi 202 B0 record stops dispatcher', 'ipmi destroy server',
             'ipmi 0x30013 opaque 12-byte response', 'ipmi disconnect 310/222', 'ipmi destroy client',
             'ipmi stale KID returns ENOENT', 'ipmi missing name timeout EAGAIN']
    names += ['ipmi two-process sync']*10
    names += ['ipmi 201 record and untouched tails']*(14 if mode=='terminate' else 13)
    if mode=='terminate':
        names += ['ipmi terminateConnection', 'ipmi A0 does not complete disconnect']
    if mode=='normal':
        names += ['ipmi 0x10 diagnostic event']
    return '\n'.join('ok   '+x for x in names)+'\nclient-rc=0\nserver-rc=0\n'


class IPMIGuest(unittest.TestCase):
    def test_normal_and_terminate_need_all_records_and_actual_status(self):
        for mode in ('normal','terminate'):
            out=normal_output(mode)
            self.assertTrue(guest.pair_ok(out,mode,run.rc_of))
            for bad in (out.replace('server-rc=0','server-rc=1'),
                        out.replace('client-rc=0','client-rc=124'),
                        out.replace('ok   ipmi two-process sync\n','',1),
                        out.replace('ok   ipmi 201 record and untouched tails\n','',1),
                        out+'FAIL bad tail\n',out.replace('ok   ipmi destroy server','wrong marker')):
                self.assertFalse(guest.pair_ok(bad,mode,run.rc_of))

    def test_normal_requires_diagnostic_event(self):
        out=normal_output()
        self.assertTrue(guest.pair_ok(out,'normal',run.rc_of))
        self.assertFalse(guest.pair_ok(out.replace('ok   ipmi 0x10 diagnostic event\n',''),
                                       'normal',run.rc_of))

    def test_signal_invoke_requires_retry_further_call_and_no_duplicate_delivery(self):
        names=['ipmi EINTR in signal mcontext', 'ipmi delivered invoke interrupted',
               'ipmi interrupted invoke retry consumes reply', 'ipmi session usable after signal']
        out=normal_output()+''.join('ok   '+name+'\n' for name in names)
        self.assertTrue(guest.pair_ok(out,'signal-invoke',run.rc_of))
        for name in names:
            self.assertFalse(guest.pair_ok(out.replace('ok   '+name+'\n',''),
                                          'signal-invoke',run.rc_of))
        self.assertFalse(guest.pair_ok(out+'ok   ipmi 201 record and untouched tails\n',
                                      'signal-invoke',run.rc_of))
        self.assertFalse(guest.pair_ok(out.replace('ok   ipmi two-process sync\n','',1),
                                      'signal-invoke',run.rc_of))
        cmd=guest.pair_command('signal-invoke')
        self.assertLess(cmd.index('waitline IPMI-INTERRUPTED'),cmd.index('printf G >&3'))
        self.assertLess(cmd.index('printf G >&3'),cmd.index('wait "$c"; echo client-rc'))

    def test_shell_commands_parse_without_running_images(self):
        commands=[guest.pair_command(mode) for mode in ('normal','reject','terminate',
                  'serverdeath','clientdeath','signal-invoke')]
        commands += [guest.signal_command('ipmi_server','signal-receive'),
                     guest.signal_command('ipmi_client','signal-connect')]
        for cmd in commands:
            subprocess.run(['sh','-n'],input=cmd,text=True,check=True)
            self.assertIn('trap cleanup',cmd)
            self.assertIn('waitline',cmd)
            self.assertNotIn('fork',cmd)

    def test_runner_launches_both_images_and_never_accepts_empty_output(self):
        r=Mock();r.sh.return_value=''
        guest.check_ipmi(r,run.rc_of)
        self.assertEqual(r.check.call_count,9)
        self.assertTrue(all(not call.args[1] for call in r.check.call_args_list))
        pair_commands=[call.args[0] for call in r.sh.call_args_list[:6]]
        self.assertTrue(all('./ipmi_server' in cmd and './ipmi_client' in cmd for cmd in pair_commands))
        self.assertTrue(all('timeout -k 2 20' in cmd for cmd in pair_commands))


if __name__=='__main__': unittest.main()
