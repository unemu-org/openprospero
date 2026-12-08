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
    def setUp(self):
        # Most tests isolate backend launch with a mocked Popen. Probe tests
        # below replace check_output explicitly with their own results/errors.
        self.enterContext(patch.object(s24.subprocess, 'check_output', return_value=''))

    def test_dma_buf_probe_requires_an_exact_capability_line(self):
        backend = s24.NoDrawBackend('/unused', '/built/opgpu', '4G')
        with patch.object(s24.sys, 'platform', 'linux'), patch.dict(os.environ):
            os.environ.pop('OP_OPGPU_RAM', None)
            for output, expected in [('ram_memfd_dma_buf=true\n', True),
                                     ('other=true\nram_memfd_dma_buf=true\n', True),
                                     ('ram_memfd_dma_buf=false\n', False),
                                     ('prefix_ram_memfd_dma_buf=true\n', False), ('', False)]:
                with self.subTest(output=output), patch.object(
                        s24.subprocess, 'check_output', return_value=output) as probe:
                    self.assertEqual(backend.supports_dma_buf_ram(), expected)
                    probe.assert_called_once_with(['/built/opgpu', 'capabilities'],
                                                  stderr=subprocess.DEVNULL, timeout=5, text=True)
            for error in [OSError('missing'), subprocess.CalledProcessError(1, 'opgpu'),
                          subprocess.TimeoutExpired('opgpu', 5)]:
                with self.subTest(error=error), patch.object(
                        s24.subprocess, 'check_output', side_effect=error):
                    self.assertFalse(backend.supports_dma_buf_ram())
        for platform, override in [('darwin', None), ('linux', 'file'), ('linux', 'memfd')]:
            with self.subTest(platform=platform, override=override), \
                    patch.object(s24.sys, 'platform', platform), patch.dict(os.environ), \
                    patch.object(s24.subprocess, 'check_output') as probe:
                os.environ.pop('OP_OPGPU_RAM', None)
                if override:
                    os.environ['OP_OPGPU_RAM'] = override
                self.assertFalse(backend.supports_dma_buf_ram())
                probe.assert_not_called()

    def test_default_and_missing_inputs(self):
        self.assertFalse(s24.nodraw_config(Namespace()))
        with self.assertRaisesRegex(ValueError, 'require --opgpu-no-draw'):
            s24.nodraw_config(Namespace(opgpu_module=Path('/missing')))
        with self.assertRaisesRegex(ValueError, 'requires --opgpu-module'):
            s24.nodraw_config(Namespace(opgpu_no_draw=True))

    @patch.dict(os.environ, OP_OPGPU_RAM='file')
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
                    self.assertTrue(any('size=4294967296' in a and 'share=on' in a for a in backend.args))
                    self.assertIn('virtio-id=6,num_vqs=1', backend.args[-1])
                    self.assertEqual((d/'opgpu-ram').stat().st_size, 4 * 1024**3)
            process.terminate.assert_called_once()
            process.wait.assert_called_once()
            self.assertTrue((d/'opgpu-backend.log').exists())
            self.assertTrue((d/'opgpu-launch.json').exists())
            self.assertFalse((d/'opgpu-ram').exists())

    def test_macos_default_is_posix_shm_without_a_ram_file(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {}, clear=False):
            os.environ.pop('OP_OPGPU_RAM', None)
            d = Path(tmp); (d/'iso').mkdir(); (d/'iso/opgpu.ko').write_bytes(b'module')
            process = Mock(); process.poll.return_value = None
            with patch.object(s24.sys, 'platform', 'darwin'), \
                    patch.object(s24.subprocess, 'Popen', return_value=process):
                with s24.NoDrawBackend(d, '/built/opgpu', '32G', capture=False) as backend:
                    self.assertEqual(backend.args[1], 'memory-backend-shm,id=opgpu_ram,size=34359738368,'
                                                      'share=on,prealloc=off')
                    self.assertFalse((d/'opgpu-ram').exists())
            with patch.object(s24.sys, 'platform', 'linux'):
                self.assertEqual(s24.NoDrawBackend.ram_mode(), 'file')
            with patch.dict(os.environ, OP_OPGPU_RAM='bogus'):
                with self.assertRaisesRegex(ValueError, 'OP_OPGPU_RAM'):
                    s24.NoDrawBackend.ram_mode()

    def test_linux_memfd_default_requires_backend_capability(self):
        with patch.object(s24.sys, 'platform', 'linux'), patch.dict(os.environ, {}, clear=False):
            os.environ.pop('OP_OPGPU_RAM', None)
            with tempfile.TemporaryDirectory() as tmp:
                d = Path(tmp); (d/'iso').mkdir(); (d/'iso/opgpu.ko').write_bytes(b'module')
                process = Mock(); process.poll.return_value = None
                for capable, kind in [(True, 'memfd'), (False, 'file')]:
                    with self.subTest(capable=capable), \
                            patch.object(s24.subprocess, 'check_output', return_value=(
                                'ram_memfd_dma_buf=true\n' if capable else 'old backend')), \
                            patch.object(s24.subprocess, 'Popen', return_value=process):
                        with s24.NoDrawBackend(d, '/built/opgpu', '8G') as backend:
                            self.assertIn('memory-backend-' + kind + ',', backend.args[1])
                            self.assertEqual((d/'opgpu-ram').exists(), not capable)
                            if capable:
                                self.assertIn('share=on,seal=on', backend.args[1])
                                self.assertIn('prealloc=on', backend.args[1])
                            else:
                                self.assertIn('prealloc=off', backend.args[1])
                with patch.object(s24.subprocess, 'check_output', side_effect=OSError):
                    self.assertFalse(s24.NoDrawBackend(d, '/old/opgpu', '8G').supports_dma_buf_ram())
                with patch.dict(os.environ, OP_OPGPU_RAM='file'):
                    self.assertEqual(s24.NoDrawBackend.ram_mode(True), 'file')
                with patch.dict(os.environ, OP_OPGPU_RAM='memfd'):
                    self.assertEqual(s24.NoDrawBackend.ram_mode(), 'memfd')
            with patch.object(s24.sys, 'platform', 'darwin'), \
                    patch.dict(os.environ, OP_OPGPU_RAM='memfd'):
                with self.assertRaisesRegex(ValueError, 'requires Linux'):
                    s24.NoDrawBackend.ram_mode(True)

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
            with self.assertRaisesRegex(ValueError, 'must be nonnegative'):
                s24.nodraw_config(Namespace(opgpu_no_draw=True, opgpu_frame_interval_ms=-1))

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
        start=guest.index('if [ "$OPGPU_NO_DRAW" = 1 ]; then', guest.index('# Fail closed before any Sony'))
        block=guest[start:guest.index('case $LAUNCH in', start)]
        self.assertLess(start,guest.index('for w in $WORKAROUNDS'))
        self.assertLess(start,guest.index('jexec -d $W sony'))
        fake='''kldstat() { return 1; }
kldload() { echo LOAD; return "$LOAD_FAIL"; }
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
                env=dict(os.environ,S24_ARCH='amd64',OPGPU_NO_DRAW=enabled,OPGPU_MODE='no-draw',
                         LOAD_FAIL=load,PING_FAIL=ping,RESULT=result,DEAD=dead)
                proc=subprocess.run(['sh'],input=fake+block+'echo SONY-START\n',text=True,
                                    capture_output=True,env=env,timeout=5)
                self.assertEqual(proc.returncode==0,ok,proc.stdout+proc.stderr)
                self.assertEqual('SONY-START' in proc.stdout,ok)
                self.assertEqual('OPGPU-PING-VERIFIED' in proc.stdout,ok and enabled=='1')
                if enabled=='0':self.assertNotIn('PING',proc.stdout)
        for mode in ('draws', 'no-draw'):
            env=dict(os.environ, S24_ARCH='amd64', OPGPU_NO_DRAW='1', OPGPU_MODE=mode, LOAD_FAIL='0',
                     PING_FAIL='0', RESULT='n=8 err=0 timeouts=0 stale=0', DEAD='0')
            proc=subprocess.run(['sh'], input=fake+block, text=True, capture_output=True,
                                env=env, timeout=5)
            self.assertEqual(proc.returncode, 0, proc.stdout+proc.stderr)
            self.assertIn(f'opgpu-mode={mode} ', proc.stdout)

    @patch.dict(os.environ, OP_OPGPU_RAM='file')
    def test_sparse_ram_matches_qemu_units_and_is_removed_on_startup_failure(self):
        for memory, size in (('32G', 32 * 1024**3), ('32768', 32 * 1024**3),
                             ('512M', 512 * 1024**2), ('1048576K', 1024**3)):
            with self.subTest(memory=memory), tempfile.TemporaryDirectory() as tmp:
                d = Path(tmp)
                (d / 'iso').mkdir()
                (d / 'iso/opgpu.ko').write_text('authored module')
                process = Mock(); process.poll.return_value = None
                with patch.object(s24.subprocess, 'Popen', return_value=process):
                    with s24.NoDrawBackend(d, '/authored/opgpu', memory, capture=False) as backend:
                        info = (d / 'opgpu-ram').stat()
                        self.assertEqual(info.st_size, size)
                        self.assertLess(info.st_blocks * 512, 1024**2)
                        self.assertIn(f'size={size},', backend.args[1])
                        self.assertIn('prealloc=off', backend.args[1])
                        self.assertNotIn('--capture', json.loads((d / 'opgpu-launch.json').read_text())['backend'])
                self.assertFalse((d / 'opgpu-ram').exists())
                manager = s24.NoDrawBackend(d, '/authored/opgpu', memory)
                with patch.object(s24.subprocess, 'Popen', side_effect=OSError('authored exec failure')):
                    with self.assertRaisesRegex(OSError, 'authored exec failure'):
                        manager.__enter__()
                self.assertFalse((d / 'opgpu-ram').exists())
                self.assertTrue(manager.log.closed)
                self.assertTrue(all(fd.fileno() == -1 for fd in manager.pair))
        for memory in ('0', '0G', 'bogus', '-1G', '32G,share=on'):
            with self.subTest(memory=memory), self.assertRaises(ValueError):
                s24.memory_bytes(memory)

    def test_arm_preflight_requires_matching_module_ram_and_interrupts(self):
        guest = Path(s24.HERE, 'syscore_guest.sh').read_text()
        start = guest.index('if [ "$OPGPU_NO_DRAW" = 1 ]; then',
                            guest.index('# Fail closed before any Sony'))
        block = guest[start:guest.index('case $LAUNCH in', start)]
        fake = r'''
kldstat() { [ "$LOADED" = 1 ]; }
cmp() { [ "$MATCH" = 1 ]; }
kldload() { echo LOAD; [ "$LOAD_OK" = 1 ]; }
sysctl() {
 case "$*" in
 'dev.opgpu.0.wait=0 dev.opgpu.0.timeout_ms=2000') echo BOUNDED ;;
 dev.opgpu.0.ping=8) echo PING; [ "$PING_OK" = 1 ] ;;
 '-n dev.opgpu.0.result') echo 'n=8 err=0 timeouts=0 stale=0' ;;
 '-n dev.opgpu.0.dead') echo "$DEAD" ;;
 dev.opgpu.0.ram_bench=1) echo 1 > "$IRQ_RECORD" ;;
 '-n dev.opgpu.0.bench_result') echo "ram len=1048576 authored sum_ok=$RAM_OK error=$RAM_ERROR" ;;
 '-n dev.opgpu.0.intrs')
    if [ -f "$IRQ_RECORD" ]; then echo "$IRQ_AFTER"; else echo 1; fi ;;
 '-n dev.opgpu.0.wait') echo "$WAIT_MODE" ;;
 *) echo "unexpected sysctl $*" >&2; return 9 ;;
 esac
}
'''
        cases = ({}, {'LOADED': '1'}, {'LOADED': '1', 'MATCH': '0'},
                 {'LOAD_OK': '0'}, {'PING_OK': '0'}, {'RAM_OK': '0'},
                 {'RAM_ERROR': '5'}, {'IRQ_AFTER': '1'}, {'IRQ_AFTER': 'garbage'},
                 {'WAIT_MODE': '1'}, {'DEAD': '1'})
        with tempfile.TemporaryDirectory() as tmp:
            for overrides in cases:
                with self.subTest(overrides=overrides):
                    irq = Path(tmp, 'irq')
                    irq.unlink(missing_ok=True)
                    env = dict(os.environ, S24_ARCH='aarch64', OPGPU_NO_DRAW='1', OPGPU_MODE='draws',
                               LOADED='0', MATCH='1', LOAD_OK='1', PING_OK='1', DEAD='0',
                               RAM_OK='1', RAM_ERROR='0', IRQ_AFTER='10', WAIT_MODE='0', IRQ_RECORD=str(irq))
                    env.update(overrides)
                    ok = not overrides or overrides == {'LOADED': '1'}
                    proc = subprocess.run(['sh', '-u'], input=fake + block + 'echo SONY-START\n',
                                          env=env, text=True, capture_output=True, timeout=5)
                    self.assertEqual(proc.returncode == 0, ok, proc.stdout + proc.stderr)
                    self.assertEqual('SONY-START' in proc.stdout, ok)
                    self.assertEqual('OPGPU-RAM-IRQ-VERIFIED' in proc.stdout, ok)
                    if overrides.get('LOADED') == '1':
                        self.assertNotIn('LOAD\n', proc.stdout)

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


class GpuInventoryEnvironmentTests(unittest.TestCase):
    @patch.dict(os.environ, OP_OPGPU_RAM='file')
    def test_inventory_run_path_and_explicit_path_reach_only_backend_environment(self):
        for value, discovery in (('run', ''), ('/private/summary.json', ''), ('', ''), ('', '1'), ('/private/summary.json', '1')):
            with self.subTest(value=value), tempfile.TemporaryDirectory() as tmp, \
                 patch.dict(os.environ, OPGPU_INVENTORY=value, OPGPU_DISCOVERY=discovery):
                d = Path(tmp)
                (d/'iso').mkdir()
                (d/'iso/opgpu.ko').write_bytes(b'authored module fixture')
                process = Mock()
                process.poll.return_value = None
                def launch(*args, **kwargs):
                    # A real child retains the inherited socket after Popen;
                    # keep that endpoint alive while exercising graceful EOF.
                    fd = os.dup(kwargs['pass_fds'][0])
                    self.addCleanup(os.close, fd)
                    return process
                with patch.object(s24.subprocess, 'Popen', side_effect=launch) as popen:
                    with s24.NoDrawBackend(d, '/built/opgpu', '1M'):
                        expected = str((d/'gpu-requirements.json').resolve()) if value == 'run' or (not value and discovery == '1') else value
                        self.assertEqual(popen.call_args.kwargs['env']['OPGPU_INVENTORY'], expected)
                        self.assertEqual(os.environ['OPGPU_INVENTORY'], value)
                        self.assertEqual(popen.call_args.kwargs['env']['OPGPU_DISCOVERY'], discovery)
                process.wait.assert_called_once()
                if value or discovery == '1':
                    process.terminate.assert_not_called()
                else:
                    process.terminate.assert_called_once()
