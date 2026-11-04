"""S24 opt-in launch and fail-closed pre-Sony PING, without running firmware."""
from argparse import Namespace
import os
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch
import syscore_explore as s24


class NoDrawS24(unittest.TestCase):
    def test_default_and_missing_inputs(self):
        self.assertFalse(s24.nodraw_config(Namespace()))
        with self.assertRaisesRegex(ValueError, 'require --opgpu-no-draw'):
            s24.nodraw_config(Namespace(opgpu_module=Path('/missing')))
        with self.assertRaisesRegex(ValueError, 'requires --opgpu-module'):
            s24.nodraw_config(Namespace(opgpu_no_draw=True))

    def test_connected_backend_shared_ram_log_and_cleanup(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp); (d/'iso').mkdir(); (d/'iso/opgpu.ko').write_bytes(b'module')
            process = Mock(); process.poll.return_value = None
            with patch.object(s24.subprocess, 'Popen', return_value=process) as popen:
                with s24.NoDrawBackend(d, '/built/opgpu', '4G') as backend:
                    self.assertEqual(popen.call_args.args[0][:4], ['/built/opgpu','vhost','--no-draw','--fd'])
                    self.assertEqual(popen.call_args.args[0][-2:], ['--capture', str(d/'opgpu-ibs')])
                    self.assertEqual(len(popen.call_args.kwargs['pass_fds']), 1)
                    self.assertEqual(len(backend.pass_fds), 1)
                    self.assertIn('memory-backend=opgpu_ram', backend.args)
                    self.assertTrue(any('size=4G' in a and 'share=on' in a for a in backend.args))
                    self.assertIn('virtio-id=6,num_vqs=1', backend.args[-1])
                    (d/'opgpu-ram').touch()
            process.terminate.assert_called_once()
            process.wait.assert_called_once()
            self.assertTrue((d/'opgpu-backend.log').exists())
            self.assertTrue((d/'opgpu-launch.json').exists())
            self.assertFalse((d/'opgpu-ram').exists())

    def test_scanout_options_reach_backend_and_launch_record(self):
        import json
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp); (d / 'iso').mkdir(); (d / 'iso/opgpu.ko').write_bytes(b'module')
            process = Mock(); process.poll.return_value = None
            with patch.object(s24.subprocess, 'Popen', return_value=process) as popen:
                with s24.NoDrawBackend(d, '/built/opgpu', '4G', frames=d / 'frames',
                                      frame_interval_ms=500, window=True):
                    argv = popen.call_args.args[0]
                    self.assertEqual(argv[-5:], ['--frames', str((d / 'frames').resolve()),
                                                '--frame-interval-ms', '500', '--window'])
                    record = json.loads((d / 'opgpu-launch.json').read_text())
                    self.assertEqual(record['backend'], argv)
                    self.assertIn('asynchronous scanout', record['display'])
            with patch.object(s24.subprocess, 'Popen', return_value=process) as popen:
                with s24.NoDrawBackend(d, '/built/opgpu', '4G', window=True):
                    argv = popen.call_args.args[0]
                    self.assertEqual(argv[-1], '--window')
                    self.assertNotIn('--frame-interval-ms', argv)
            with self.assertRaisesRegex(ValueError, 'require --opgpu-no-draw'):
                s24.nodraw_config(Namespace(opgpu_frames=d / 'frames'))
            with self.assertRaisesRegex(ValueError, 'must be positive'):
                s24.nodraw_config(Namespace(opgpu_no_draw=True, opgpu_frame_interval_ms=0))

    def test_backend_failure_reaps_process_and_closes_log(self):
        with tempfile.TemporaryDirectory() as tmp:
            process=Mock();process.poll.return_value=2
            backend=s24.NoDrawBackend(tmp, '/bad/opgpu','2G')
            with patch.object(s24.subprocess,'Popen',return_value=process):
                with self.assertRaisesRegex(RuntimeError,'exited before QEMU'):
                    backend.__enter__()
            self.assertTrue(backend.log.closed)
            process.wait.assert_called_once()
            process.terminate.assert_not_called()

    def test_guest_ping_block_fails_closed_and_default_does_nothing(self):
        guest=Path(s24.HERE,'syscore_guest.sh').read_text()
        start=guest.index('if [ "$OPGPU_NO_DRAW" = 1 ]; then')
        block=guest[start:guest.index('case $LAUNCH in', start)]
        self.assertLess(start,guest.index('for w in $WORKAROUNDS'))
        self.assertLess(start,guest.index('jexec -d $W sony'))
        fake='''kldload() { echo LOAD; return "$LOAD_FAIL"; }
sysctl() {
 case "$*" in
 dev.opgpu.0.ping=8) echo PING; return "$PING_FAIL" ;;
 '-n dev.opgpu.0.result') echo "$RESULT" ;;
 '-n dev.opgpu.0.dead') echo "$DEAD" ;;
 *) exit 9 ;;
 esac
}
'''
        cases=[('0','0','0','garbage','1',True),
               ('1','0','0','n=8 err=0 timeouts=0 stale=0','0',True),
               ('1','1','0','n=8 err=0 timeouts=0 stale=0','0',False),
               ('1','0','1','n=8 err=0 timeouts=0 stale=0','0',False),
               ('1','0','0','n=7 err=1 timeouts=0 stale=0','0',False),
               ('1','0','0','n=8 err=0 timeouts=1 stale=0','0',False),
               ('1','0','0','n=8 err=0 timeouts=0 stale=0','1',False)]
        for enabled,load,ping,result,dead,ok in cases:
            with self.subTest(enabled=enabled,load=load,ping=ping,result=result,dead=dead):
                env=dict(os.environ,OPGPU_NO_DRAW=enabled,OPGPU_MODE='no-draw',
                         LOAD_FAIL=load,PING_FAIL=ping,RESULT=result,DEAD=dead)
                proc=subprocess.run(['sh'],input=fake+block+'echo SONY-START\n',text=True,
                                    capture_output=True,env=env,timeout=5)
                self.assertEqual(proc.returncode==0,ok,proc.stdout+proc.stderr)
                self.assertEqual('SONY-START' in proc.stdout,ok)
                self.assertEqual('OPGPU-PING-VERIFIED' in proc.stdout,ok and enabled=='1')
                if enabled=='0':self.assertNotIn('PING',proc.stdout)
        for mode in ('draws', 'no-draw'):
            env=dict(os.environ, OPGPU_NO_DRAW='1', OPGPU_MODE=mode, LOAD_FAIL='0',
                     PING_FAIL='0', RESULT='n=8 err=0 timeouts=0 stale=0', DEAD='0')
            proc=subprocess.run(['sh'], input=fake+block, text=True, capture_output=True,
                                env=env, timeout=5)
            self.assertEqual(proc.returncode, 0, proc.stdout+proc.stderr)
            self.assertIn(f'opgpu-mode={mode} ', proc.stdout)

    def test_opt_in_run_uses_platform_qemu_and_records_the_launched_binary(self):
        # Both host branches use authored executables and console doubles.
        with tempfile.TemporaryDirectory() as tmp:
            d=Path(tmp);(d/'image').mkdir();(d/'image/openprospero.qcow2').touch()
            module=d/'opgpu.ko';module.write_bytes(b'module')
            executable=d/'opgpu';executable.write_text('#!/bin/sh\n');executable.chmod(0o755)
            stock=d/'bin/qemu-system-x86_64'
            custom=d/'prefix/bin/qemu-system-x86_64'
            for qemu in (stock,custom):
                qemu.parent.mkdir(parents=True)
                qemu.write_text('#!/bin/sh\nexit 0\n');qemu.chmod(0o755)
            clean={k:v for k,v in os.environ.items() if k not in ('QEMU','QEMU_VHOST','QEMU_PREFIX')}
            clean.update(PATH=str(stock.parent)+os.pathsep+clean.get('PATH',''),QEMU_PREFIX=str(d/'prefix'))
            for platform in ('darwin','linux'):
                for mode in (None, 'no-draw', 'draws'):
                    enabled = mode is not None
                    with self.subTest(platform=platform,mode=mode):
                        label=f'{platform}-{mode}'
                        args=Namespace(out=tmp,label=label,firmware=tmp,module=None,wait=0,
                            workaround=[],launch='direct',prog=None,pre=[],opgpu_no_draw=mode=='no-draw',
                            opgpu_draws=mode=='draws',
                            opgpu_capture_admission_tails=enabled,
                            opgpu_module=module if enabled else None,opgpu_backend=executable if enabled else None)
                        c=Mock();c.expect.side_effect=[None,None,Mock(group=lambda _: b'0'),None]
                        ch=Mock();ch.buf=b'=== teardown ===\nteardown-left=0\nteardown-status=0\n=== end ===\n'
                        process=Mock();process.poll.return_value=None
                        with patch.object(s24,'Console',return_value=c) as console, \
                             patch.object(s24,'Channel',return_value=ch),patch.object(s24,'wait_free'), \
                             patch.object(s24,'Lock'),patch.object(s24.subprocess,'run'), \
                             patch.object(s24.subprocess,'Popen',return_value=process), \
                             patch.object(s24.sys,'platform',platform),patch.dict(os.environ,clean,clear=True):
                            self.assertEqual(s24.run(args),0)
                        argv=console.call_args.args[0];kw=console.call_args.kwargs
                        self.assertEqual('pass_fds' in kw,enabled)
                        self.assertEqual(any('vhost-user-test-device' in a for a in argv),enabled)
                        config=(d/'runs'/label/'iso/s24.conf').read_text()
                        self.assertEqual('OPGPU_NO_DRAW=1' in config,enabled)
                        self.assertEqual(f'OPGPU_MODE={mode}' in config,enabled)
                        fragment=(d/'runs'/label/'iso/gpu_trace.d').read_text()
                        self.assertEqual('gc-ib-tail' in fragment,enabled)
                        if enabled:
                            expected=custom if platform=='darwin' else stock
                            self.assertEqual(kw['env']['QEMU'],str(expected.resolve()))
                            self.assertEqual(kw['env'].get('QEMU_VHOST'),'1' if platform=='darwin' else None)
                            record=json.loads((d/'runs'/label/'opgpu-launch.json').read_text())
                            self.assertEqual(record['qemu'],kw['env']['QEMU'])
                            self.assertTrue((d/'runs'/label/'iso/opgpu.ko').exists())

    def test_qemu_explicit_override_wins_over_vhost_prefix_and_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            executable=Path(tmp,'explicit-qemu')
            executable.write_text('#!/bin/sh\nexit 0\n');executable.chmod(0o755)
            env=dict(QEMU=str(executable),QEMU_VHOST='1',QEMU_PREFIX='/unused',PATH='')
            self.assertEqual(s24.qemu_binary(env),str(executable.resolve()))
