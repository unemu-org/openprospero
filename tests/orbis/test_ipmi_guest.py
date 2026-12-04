"""Host checks of the two-process guest runner's fail-closed oracles."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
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
        names += ['ipmi 0x10 diagnostic event', 'ipmi S22 create size 24',
                  'ipmi S22 raw getter userData', 'ipmi S22 destroy size 24 client',
                  'ipmi S22 create size 23', 'ipmi S22 destroy size 23 client']
    return '\n'.join('ok   '+x for x in names)+'\nclient-rc=0\nserver-rc=0\n'


class IPMIGuest(unittest.TestCase):
    def test_staged_system_preserves_public_command_and_timeout(self):
        expected = '''(
set -eu
test -d /root/title/system && test ! -e /root/title/ipmi-test-system
mv -f /system /root/title/ipmi-test-system
restore() {
    [ ! -e /system ] || mv -f /system /root/title/system
    mv -f /root/title/ipmi-test-system /system
}
trap restore EXIT
mv -f /root/title/system /system
jexec sony timeout -k 2 30 sh -c 'echo public; exit 7'
)'''
        self.assertEqual(guest.public_command('jexec sony', 'echo public; exit 7'), expected)
        self.assertEqual(guest.public_command('jexec sony', 'echo public; exit 7', timeout=30), expected)
        self.assertEqual(guest.public_command('jexec sony', 'echo public; exit 7', timeout=300),
                         expected.replace('timeout -k 2 30 ', 'timeout -k 2 300 '))
        script = guest.staged_system('echo arbitrary-body')
        self.assertIn('\necho arbitrary-body\n)', script)
        subprocess.run(['sh', '-n'], input=script, text=True, check=True)

    def test_normal_requires_each_s22_retail_observation_once(self):
        out=normal_output()
        self.assertTrue(guest.pair_ok(out,'normal',run.rc_of))
        for line in out.splitlines():
            if line.startswith('ok   ipmi S22 '):
                self.assertFalse(guest.pair_ok(out.replace(line+'\n',''),'normal',run.rc_of))
                self.assertFalse(guest.pair_ok(out+line+'\n','normal',run.rc_of))

    def test_c7_fatal_cases_require_real_process_status_and_preceding_success(self):
        for case,marker in ((12,'IPMI78-REPLIED'),(16,'IPMI78-WOKE')):
            names=['ipmi78 validated delivery']
            if case==12:names+=['ipmi78 async error preserves outputs']
            else:names+=['ipmi78 disconnect EBUSY unchanged','ipmi78 sync error preserves outputs','ipmi78 client cleanup']
            codes='killed-client-rc=137\n' if case==12 else 'client-rc=0\n'
            out=''.join('ok   '+n+'\n' for n in names)+marker+'\n'+codes+'server-rc=134\n'
            self.assertTrue(guest.step78_ok(out,run.rc_of,case))
            for bad in (out.replace('server-rc=134','server-rc=0'),
                        out.replace(marker+'\n',''),out+'FAIL fatal returned\n',
                        out.replace('ipmi78 validated delivery','unvalidated')):
                self.assertFalse(guest.step78_ok(bad,run.rc_of,case))
        for case in range(1,18):
            self.assertFalse(guest.step78_ok('',run.rc_of,case))
            cmd=guest.step78_command(case)
            subprocess.run(['sh','-n'],input=cmd,text=True,check=True)
            self.assertIn('trap cleanup',cmd)
            self.assertIn(f'./ipmi_step78 server {case}',cmd)
            self.assertIn(f'./ipmi_step78 client {case}',cmd)

    def test_step8_needs_every_isolation_and_recovery_check(self):
        names=['ipmi8 eight sessions four dispatchers','ipmi8 reversed sync replies',
               'ipmi8 nonnegative handshake results',
               'ipmi8 reversed async and isolated flags queues','ipmi8 teardown under load',
               'ipmi8 sync session isolation','ipmi8 exhaustion preserves outputs',
               'ipmi8 recovery and traffic isolation']
        out=''.join('ok   '+n+'\n' for n in names)+'client-rc=0\nserver-rc=0\n'
        self.assertTrue(guest.step8_ok(out,run.rc_of))
        for name in names:
            self.assertFalse(guest.step8_ok(out.replace('ok   '+name+'\n',''),run.rc_of))
        self.assertFalse(guest.step8_ok(out.replace('client-rc=0','client-rc=124'),run.rc_of))
        subprocess.run(['sh','-n'],input=guest.step8_command(),text=True,check=True)

    def test_step3_requires_every_transaction_and_both_process_statuses(self):
        counts={'ipmi step3 mixed mode matrix':20,'ipmi step3 own computed status':2,
                'ipmi step3 client EFAULT retains result':2,
                'ipmi step3 retry consumes retained result':2,
                'ipmi step3 session usable after fault':2,
                'ipmi step3 excess response retained':2,
                'ipmi step3 faulting reply retained':2,
                'ipmi step3 r41 shape gets own reply':1,
                'ipmi step46 raw unresolved preserves outputs':4,
                'ipmi step3 exactly once callbacks':1,'ipmi step3 disconnect':1,
                'ipmi step3 destroy client':1,'ipmi step3 destroy session':1,
                'ipmi step3 destroy server':1,'ipmi step3 original dispatcher':1,
                'ipmi step3 dispatcher shutdown':1,'ipmi step3 session identity':1}
        out=''.join(('ok   '+name+'\n')*n for name,n in counts.items())+'client-rc=0\nserver-rc=0\n'
        for public in (False,True):
            self.assertTrue(guest.step3_ok(out,run.rc_of,public))
            for name in counts:
                if not public and name in ('ipmi step3 original dispatcher',
                        'ipmi step3 dispatcher shutdown','ipmi step3 session identity',
                        'ipmi step46 public unresolved is ENOSYS',
                        'ipmi step46 public preserves outputs'):
                    continue
                self.assertFalse(guest.step3_ok(out.replace('ok   '+name+'\n','',1),run.rc_of,public))
            self.assertFalse(guest.step3_ok(out.replace('server-rc=0','server-rc=124'),run.rc_of,public))
            self.assertFalse(guest.step3_ok(out+'FAIL broken\n',run.rc_of,public))
        for cmd in (guest.step3_command(),guest.public_step3_command('jexec sony')):
            subprocess.run(['sh','-n'],input=cmd,text=True,check=True)
        self.assertIn('trap restore EXIT',guest.public_step3_command('jexec sony'))

    def test_public_step3_missing_firmware_is_visible_skip(self):
        r=Mock();r.sh.return_value=''
        guest.check_step3(r,run.rc_of,'jexec sony')
        self.assertEqual(r.sh.call_count,1)
        self.assertFalse(r.check.call_args.args[1])
        self.assertIn('ORBIS_KIT_DIR',r.skip.call_args.args[1])
        guest.check_step3(r,run.rc_of,'jexec sony',{'staged':True})
        self.assertIn('ipmi-test-system',r.sh.call_args.args[0])
        self.assertFalse(r.check.call_args.args[1])

    def test_c46_requires_all_87_observations_and_both_exits(self):
        out=''.join(f'ok   ipmi c46 seq {i}\n' for i in range(1,88))
        out+='ok   ipmi c46 client teardown\nok   ipmi c46 server teardown\nclient-rc=0\nserver-rc=0\n'
        extra={'ipmi c46 zero wait poll preserves canaries':8,
               'ipmi c46 zero set preserves canaries':1,'ipmi c46 zero masks preserve state':1}
        out+=''.join(('ok   '+name+'\n')*n for name,n in extra.items())
        self.assertTrue(guest.step46_ok(out,run.rc_of))
        for name in extra:
            self.assertFalse(guest.step46_ok(out.replace('ok   '+name+'\n','',1),run.rc_of))
        for i in range(1,88):
            self.assertFalse(guest.step46_ok(out.replace(f'ok   ipmi c46 seq {i}\n',''),run.rc_of))
        for bad in (out+'ok   ipmi c46 seq 87\n',out+'FAIL broken\n',
                    out.replace('client-rc=0','client-rc=124'),out.replace('server-rc=0','server-rc=1'),
                    out.replace('ok   ipmi c46 server teardown\n','')):
            self.assertFalse(guest.step46_ok(bad,run.rc_of))
        for cmd in (guest.step46_command(),guest.public_step46_command('jexec sony')):
            subprocess.run(['sh','-n'],input=cmd,text=True,check=True)
            self.assertIn('exec 3<>',cmd);self.assertIn('exec 4<>',cmd)
        r=Mock();r.sh.return_value=''
        guest.check_step46(r,run.rc_of,'jexec sony')
        self.assertEqual(r.sh.call_count,1);self.assertFalse(r.check.call_args.args[1])
        self.assertTrue(r.skip.called)
        guest.check_step46(r,run.rc_of,'jexec sony',{'staged':True})
        self.assertIn('ipmi_step46_public',r.sh.call_args.args[0])

    def test_step57_requires_both_exits_every_result_and_death_status(self):
        required = ['ipmi step57 mode12 null wait', 'ipmi step57 mode12 clears word',
                    'ipmi step57 queue timeout', 'ipmi step57 blocking queue wake',
                    'ipmi step57 short queue retains head', 'ipmi step57 queue fault retains head',
                    'ipmi step57 128 delete before reply', 'ipmi step57 128 disconnects complete',
                    'ipmi step57 destroy client', 'ipmi step57 destroy server']
        for public in (False,True):
            names=required+['ipmi step57 async framing']*(2 if public else 4)
            names+=['ipmi step57 async computed result']*(2 if public else 4)
            names+=['ipmi step57 async fault retained']*(1 if public else 2)
            out=''.join('ok   '+n+'\n' for n in names)+'client-rc=0\nserver-rc=0\n'
            self.assertTrue(guest.step57_ok(out,run.rc_of,public=public))
            for name in set(names):
                self.assertFalse(guest.step57_ok(out.replace('ok   '+name+'\n','',1),run.rc_of,public=public))
            self.assertFalse(guest.step57_ok(out+'FAIL broken\n',run.rc_of,public=public))
            self.assertFalse(guest.step57_ok(out.replace('client-rc=0','client-rc=124'),run.rc_of,public=public))
        for mode in ('queue-signal','queue-clientdeath','queue-serverdeath',
                     'flag-clientdeath','flag-serverdeath'):
            cmd=guest.step57_command(mode)
            subprocess.run(['sh','-n'],input=cmd,text=True,check=True)
            self.assertIn('waitblocked "$c"',cmd)
            self.assertFalse(guest.step57_ok('client-rc=0\nserver-rc=0\n',run.rc_of,mode))
        r=Mock();r.sh.return_value=''
        guest.check_step57(r,run.rc_of,'jexec sony')
        self.assertTrue(r.skip.called)
        self.assertEqual(r.check.call_count,6)
        self.assertTrue(all(not call.args[1] for call in r.check.call_args_list))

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

    def test_step2_requires_callbacks_packing_and_pending_destroy(self):
        names=['ipmi connect session config slot is zero',
               'ipmi server-local callbacks connect sync disconnect',
               'ipmi zero discovery ESRCH and result channels',
               'ipmi failed discovery releases client busy state']
        for mode in ('step2-zero','step2-null','step2-finite'):
            required=names+(['ipmi pending discovery destroy EBUSY without cancellation']
                            if mode=='step2-null' else [])
            out=normal_output()+''.join('ok   '+n+'\n' for n in required)+'IPMI-CONNECT-RETURNED\n'
            self.assertTrue(guest.pair_ok(out,mode,run.rc_of))
            self.assertFalse(guest.pair_ok(out.replace('IPMI-CONNECT-RETURNED\n',''),mode,run.rc_of))
            for n in required:
                self.assertFalse(guest.pair_ok(out.replace('ok   '+n+'\n',''),mode,run.rc_of))
        cmd=guest.pair_command('step2-null')
        self.assertIn('ps -H -o wchan=',cmd)
        self.assertLess(cmd.index('waitline IPMI-DESTROY-CHECKED'),cmd.index('printf G >&3'))
        self.assertLess(cmd.index('waitline IPMI-CONNECT-DELIVERED'),cmd.rindex('printf G >&3'))

    def test_shell_commands_parse_without_running_images(self):
        commands=[guest.pair_command(mode) for mode in ('normal','reject','terminate',
                  'serverdeath','clientdeath','signal-invoke','step2-zero','step2-null','step2-finite',
                  'flag-signal','flag-clientdeath','flag-serverdeath')]
        commands += [guest.signal_command('ipmi_server','signal-receive'),
                     guest.signal_command('ipmi_client','signal-connect')]
        for cmd in commands:
            subprocess.run(['sh','-n'],input=cmd,text=True,check=True)
            self.assertIn('trap cleanup',cmd)
            self.assertIn('waitline',cmd)
            self.assertNotIn('fork',cmd)

    def test_flag_lifecycle_requires_peer_errors_signal_and_real_process_exits(self):
        base={'ipmi handshake has separate result','ipmi flag lifecycle message queued'}
        client={'ipmi flag wait interrupted preserves canaries',
                'ipmi queued message after signal or peer exit','ipmi flag lifecycle destroy client'}
        server={'ipmi exited flag client retains flag set','ipmi exited flag client rejects send',
                'ipmi destroy session','ipmi 202 B0 record stops dispatcher','ipmi destroy server'}
        for mode in ('flag-signal','flag-clientdeath','flag-serverdeath'):
            names=base | (client if mode=='flag-serverdeath' else server)
            codes='client-rc=0\nserver-rc=0\n'
            if mode=='flag-signal':
                names |= client | {'ipmi EINTR in signal mcontext','ipmi flag usable after signal',
                                   'ipmi flag lifecycle set after signal'}
            else:
                codes+=('killed-client-rc=137\n' if mode=='flag-clientdeath' else 'killed-server-rc=137\n')
            out=''.join('ok   '+n+'\n' for n in names)+codes
            self.assertTrue(guest.pair_ok(out,mode,run.rc_of))
            for n in names:
                self.assertFalse(guest.pair_ok(out.replace('ok   '+n+'\n',''),mode,run.rc_of))
            for bad in (out+'FAIL broken\n',out.replace('client-rc=0','client-rc=1'),
                        out.replace('server-rc=0','server-rc=1'),out.replace('=137','=0')):
                if bad!=out:self.assertFalse(guest.pair_ok(bad,mode,run.rc_of))
            cmd=guest.pair_command(mode)
            action='kill -USR1' if mode=='flag-signal' else 'kill -KILL'
            # Ignore cleanup's kill; the scenario action follows kernel sleep observation.
            self.assertLess(cmd.index('waitblocked "$c"',cmd.index('IPMI-FLAG-QUEUED')),
                            cmd.index(action,cmd.index('IPMI-FLAG-QUEUED')))

    def test_step2_refuses_early_connect_return_even_with_sleeping_thread(self):
        with tempfile.TemporaryDirectory(prefix='ipmi-early-return-') as tmp:
            path=Path(tmp)
            # Model a client that already returned from connect while another
            # thread still sleeps in ipmi. Acceptance must remain gated.
            programs={
                'ipmi_server': f'#!{sys.executable}\nimport sys\nfrom pathlib import Path\n'
                    'print("IPMI-PUBLISH-GATED", flush=True)\n'
                    'print("IPMI-READY", flush=True)\n'
                    'sys.stdin.read(1)\nprint("IPMI-CONNECT-DELIVERED", flush=True)\n'
                    'sys.stdin.read(1)\nPath("accepted").touch()\n',
                'ipmi_client': f'#!{sys.executable}\nimport time\n'
                    'print("IPMI-CONNECTING", flush=True)\n'
                    'print("IPMI-CONNECT-RETURNED", flush=True)\n'
                    'print("IPMI-DESTROY-CHECKED", flush=True)\ntime.sleep(10)\n',
                'ps': '#!/bin/sh\necho ipmi\n',
            }
            for name,source in programs.items():
                program=path/name
                program.write_text(source)
                program.chmod(0o755)
            for mode in ('step2-zero','step2-null','step2-finite'):
                with self.subTest(mode=mode):
                    result=subprocess.run(['sh','-c',guest.pair_command(mode)],cwd=path,
                        env={**os.environ,'PATH':tmp+os.pathsep+os.environ['PATH']},
                        capture_output=True,text=True,timeout=5)
                    self.assertNotEqual(result.returncode,0,result.stdout)
                    self.assertIn('FAIL-ipmi-connect-returned-before-accept',result.stdout)
                    self.assertFalse((path/'accepted').exists())

    def test_reject_requires_checked_client_removal(self):
        names = ['ipmi handshake has separate result',
                 'ipmi 201 record and untouched tails',
                 'ipmi rejected client destroyed',
                 'ipmi 202 B0 record stops dispatcher', 'ipmi destroy server']
        out = ''.join('ok   '+n+'\n' for n in names)+'client-rc=0\nserver-rc=0\n'
        self.assertTrue(guest.pair_ok(out, 'reject', run.rc_of))
        for name in names:
            self.assertFalse(guest.pair_ok(out.replace('ok   '+name+'\n', ''),
                                          'reject', run.rc_of))

    def test_reject_releases_server_only_after_successful_client_exit(self):
        with tempfile.TemporaryDirectory(prefix='ipmi-reject-') as tmp:
            path = Path(tmp)
            programs = {
                'ipmi_server': f'#!{sys.executable}\nimport sys\nfrom pathlib import Path\n'
                    'print("IPMI-READY", flush=True)\n'
                    'sys.stdin.read(1)\n'
                    'assert Path("removed").exists()\n'
                    'Path("released").touch()\n',
                'ipmi_client': f'#!{sys.executable}\nimport os, time\nfrom pathlib import Path\n'
                    'time.sleep(.15)\n'
                    'if os.environ["CLIENT_RC"] == "0": Path("removed").touch()\n'
                    'raise SystemExit(int(os.environ["CLIENT_RC"]))\n',
            }
            for name, source in programs.items():
                program = path/name
                program.write_text(source)
                program.chmod(0o755)
            for rc in (0, 1):
                with self.subTest(client_rc=rc):
                    for name in ('removed', 'released'):
                        (path/name).unlink(missing_ok=True)
                    result = subprocess.run(['sh', '-c', guest.pair_command('reject')],
                        cwd=path, env={**os.environ, 'CLIENT_RC': str(rc)},
                        capture_output=True, text=True, timeout=5)
                    self.assertEqual(result.returncode, rc, result.stdout)
                    self.assertEqual((path/'released').exists(), rc == 0)
                    self.assertIn(f'client-rc={rc}', result.stdout)
                    if rc == 0:
                        self.assertIn('server-rc=0', result.stdout)

    def test_runner_launches_both_images_and_never_accepts_empty_output(self):
        r=Mock();r.sh.return_value=''
        guest.check_ipmi(r,run.rc_of)
        self.assertEqual(r.check.call_count,15)
        self.assertTrue(all(not call.args[1] for call in r.check.call_args_list))
        pair_commands=[call.args[0] for call in r.sh.call_args_list[:9]]
        self.assertTrue(all('./ipmi_server' in cmd and './ipmi_client' in cmd for cmd in pair_commands))
        self.assertTrue(all('timeout -k 2 20' in cmd for cmd in pair_commands))


if __name__=='__main__': unittest.main()
