"""Host-only synthetic evidence. No guest build, D compiler or VM acceptance."""
import copy
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import re
import shutil
import shlex
import subprocess
import tempfile
import hashlib
import unittest
from unittest.mock import patch

import m3t3_observer as obs
import m3t3_fixtures as fixtures
from test_m3t2_fixtures import host_program

HERE = Path(__file__).resolve().parent


def header():
    return dict(run='synthetic', image='xlate_fork_exact', tier='interpreter', root=100,
                source='1'*64, pin='2'*64, kernel='3'*64, module='4'*64, runtime='5'*64,
                fixtures='6'*64, observer='7'*64, artifacts={'xlate_fork_exact': '8'*64},
                producer=obs.VERSION, arguments=[], public_plan='0'*64)


class Replay:
    def __init__(self):
        self.events = []
        self.q = {}
        self.h = header()
        self.s = dict(rows=0, guest=0, tracer=0, cleanup=0, watchdog=0, descendants=0,
                      reaped=1, rss_kib=300, samples=3, fds=9, threads=4, forced=0, processes=1,
                      stdout='M3T3 1 fixture exact begin\nM3T3 1 fixture exact pass\n'.encode().hex())

    def add(self, kind, data=None, *, p=100, b=1, i=1, t=1, after=()):
        thread = (p,b,i,t)
        self.q[thread] = self.q.get(thread, 0)+1
        e = dict(p=p,b=b,i=i,t=t,q=self.q[thread],ns=999-self.q[thread],k=kind,d=data or {},after=list(after))
        self.events.append(e)
        return obs.identity(e)

    def dump(self, events=None):
        events = self.events if events is None else events
        s = dict(self.s, rows=len(events))
        return '\n'.join(['M3T3-CAPTURE 1 ' + json.dumps(self.h),
                          *('m3t3 1 ' + json.dumps(e) for e in events),
                          *('M3T3-AGG 1 ' + json.dumps(dict(metric=m, value=0)) for m in sorted(obs.METRICS)),
                          'M3T3-END 1 ' + json.dumps(s)])

    def expected(self):
        return {k: v for k,v in self.h.items() if k not in ('run','root','producer')}


def transaction():
    r = Replay()
    r.add('root')
    r.add('state', dict(ki=1,epoch=10,coordinator=1,generation=5,phase=2))
    def add(kind, **data):
        return r.add(kind, dict(ki=1,epoch=10,**data))
    add('members', members=[[1,5]])
    add('guard-enter', guard=3)
    add('snapshot', generation=5,slot=7,continuation=22,phase=1)
    add('lease-release', slot=7)
    add('guard-release', guard=3)
    add('worker', queued=0,inflight=0,done=0,joined=1)
    add('disposed', owners=0,tokens=0,builds=0,workers=0)
    add('freeze', tokens=0,builds=0)
    add('approval', generation=5)
    for stage, generation, slot, detail in (
        (17,1,0,1),(18,1,0,0),(1,1,7,22),(2,1,7,0),
        (11,1,0,2),(12,1,0,3),(13,1,0,0),(6,1,0,2)):
        add('runtime',stage=stage,generation=generation,slot=slot,detail=detail)
    add('arm', members=[[1,5]])
    add('consume', approval=5)
    spawn = r.add('spawn', dict(child=200,birth=1))
    r.add('native', dict(ki=1,epoch=10,rc=0,child=200))
    add('rebuild', role='parent',generation=6,slots=1)
    for stage, generation, slot, detail in (
        (14,2,7,22),(15,2,7,7),(16,2,7,7),(7,2,0,1)):
        add('runtime',stage=stage,generation=generation,slot=slot,detail=detail)
    add('finish', role='parent')
    add('progress', role='parent')
    add('completion', slot=7,continuation=22)
    add('import', slot=7,continuation=22)
    r.add('host', dict(generation=6,token=123,reason=2))
    r.add('host-return', dict(token=123,rc=0))
    r.add('death', dict(status=1))
    r.add('death', dict(status=1),p=200,t=2,after=[spawn])
    return r


def dedicated():
    """One held632 transaction, two genuine sides, one retained reader."""
    r=Replay(); r.h.update(image=fixtures.DEDICATED_IMAGE,tier='block')
    index=next(i for i,c in enumerate(fixtures.CELLS,1) if c.name==fixtures.DEDICATED_CELL)
    r.s['stdout']=''.join('M3T3 1 fixture '+c.name+' '+phase+'\n'
        for c in fixtures.CELLS if c.image==fixtures.DEDICATED_IMAGE for phase in ('begin','pass')).encode().hex()
    r.add('root'); r.add('cell',dict(cell=index,phase=1))
    def state(phase,**kw):
        return r.add('state',dict(ki=1,epoch=1,coordinator=1,generation=5,phase=phase),**kw)
    def site(stage,generation=1,slot=0,detail=0,**kw):
        return r.add('runtime',dict(ki=1,epoch=1,stage=stage,generation=generation,slot=slot,detail=detail),**kw)
    a=dict(request=5,owner=1,target=8,generation=10)
    r.add('hold-admit',a.copy()); r.add('held',dict(a,blob='00'*1280))
    site(19,generation=2,slot=obs.SYSCALL_EXIT_PATH|2,detail=4096)
    site(10,generation=2,slot=4098,detail=2)
    state(2);state(3);state(4)
    site(17,detail=1);site(18);site(1,slot=7);site(2,slot=7)
    site(22,generation=0,detail=7);site(11,detail=1);site(12,detail=1);site(13);site(6)
    state(5)
    ctor=r.add('bootstrap',dict(ki=2,epoch=1,coordinator=2,generation=6,phase=10))
    spawn=r.add('spawn',dict(child=200,birth=1),after=[ctor])
    site(24,generation=1,slot=1,detail=1);state(6)
    site(14,2,7);site(15,2,7,7);site(16,2,7,7);site(7,2,0,1);state(7)
    site(25,generation=1,detail=1)
    r.add('held',dict(a,blob='00'*1280))
    resume=r.add('resume',dict(request=5,target=8))
    imported=site(4,generation=2,slot=7,t=8,after=[resume]); imported=site(5,generation=2,slot=7,t=8)
    r.add('cell',dict(cell=index,phase=2),after=[imported]); r.add('death',dict(status=1))
    child=dict(p=200,t=2)
    site(24,generation=2,slot=1,detail=1,after=[spawn],**child)
    site(14,2,7,**child);site(15,2,7,7,**child);site(16,2,7,7,**child);site(7,2,0,1,**child)
    state(7,**child);site(25,generation=2,detail=1,**child)
    r.add('death',dict(status=1),**child)
    for e in r.events:
        if e['p']==200 and e['k'] in ('runtime','state'):
            e['d']['ki']=2
            if e['k']=='state': e['d'].update(coordinator=2,generation=6)
    return r


class Decoder(unittest.TestCase):
    def test_terminal_reports_keep_kind_and_all_scalars_before_guest_status(self):
        for image,args in (('xlate_fork_resources', []), ('xlate_fork_exec', ['unselected'])):
            for kind,arg1,arg3,label in ((1,4,0x52310004,'parent rebuild'),
                                       (1,3,0x123456789,'unknown instruction'),
                                       (3,12345,0,'runtime PANIC'),
                                       (2,3,0,'runtime INIT: map'),
                                       (6,1,0,'runtime SELFTEST failed')):
                r=Replay(); r.h.update(image=image, arguments=args)
                r.s.update(guest=70<<8,stdout='')
                r.add('root')
                data=dict(kind=kind,arg1=arg1,arg2=0x123456789,arg3=arg3)
                r.add('stop',data)
                r.add('death',dict(status=1))
                private=[]
                ok,detail=obs.verdict(r.dump(),image,r.expected(),private_details=private)
                with self.subTest(image=image,kind=kind,arg1=arg1):
                    self.assertIs(ok,False)
                    self.assertIn('exit 70',detail)
                    self.assertIn(label,detail)
                    self.assertIn('before first fixture marker',detail)
                    self.assertNotIn(str(0x123456789),detail)
                    self.assertNotIn('12345',detail)
                    self.assertIn(repr(data),'\n'.join(private))

    def test_fixture_and_stop_diagnostics_both_survive_guest_failure(self):
        r=Replay();r.add('root')
        r.add('stop',dict(kind=1,arg1=4,arg2=0,arg3=0x52300005))
        r.add('death',dict(status=1))
        r.s.update(guest=256,stdout='M3T3-SETUP secondary await failed\nM3T3 1 fixture setup fail\n'.encode().hex())
        private=[]
        ok,detail=obs.verdict(r.dump(),r.h['image'],r.expected(),private_details=private)
        self.assertIs(ok,False)
        for cause in ('guest wait status 256','fixture assertion failure',
                      'secondary await failed','checkpoint failed'):
            self.assertIn(cause,detail)
        self.assertIn('fixture setup fail','\n'.join(private))

    def test_legacy_stop_and_unknown_scalars_never_invent_a_cause_or_leak_detail(self):
        for reason in (0,0x52310003):
            r=Replay();r.h['producer']=obs.LEGACY_VERSION;r.add('root')
            r.add('stop',dict(reason=reason));r.add('death',dict(status=1))
            r.s.update(guest=70<<8,stdout='')
            ok,detail=obs.verdict(r.dump(),r.h['image'],r.expected())
            self.assertIs(ok,False)
            self.assertIn('child rebuild' if reason else 'report kind/arguments unavailable',detail)
        r.h['producer']=obs.VERSION
        self.assertIn('event fields',obs.verdict(r.dump(),r.h['image'],r.expected())[1])
        r=Replay();r.add('root');r.add('stop',dict(kind=99,arg1=0,arg2=0,arg3=0))
        self.assertIn('stop report kind',obs.verdict(r.dump(),r.h['image'],r.expected())[1])

    def test_producer_preserves_terminal_reports_and_excludes_successful_selftest(self):
        spec=importlib.util.spec_from_file_location('m3t3_generator',HERE/'m3t3/observer.py')
        module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
        script=module.generate()
        self.assertEqual(script,(HERE/'m3t3/observer.d').read_text())
        stop=next(part for part in script.split('\n\n') if '\\"k\\":\\"stop\\"' in part)
        for name in ('kind','arg1','arg2','arg3'):
            self.assertIn('\\"'+name+'\\":%u',stop)
        self.assertIn('arg0 == 6 && arg2 != 255',stop)
        self.assertIn('producer\\":\\"'+obs.VERSION, json.dumps((HERE/'m3t3/run.sh').read_text()))

    def test_dedicated_core_is_strict_and_other_cells_defer_extra_proofs(self):
        r=dedicated()
        self.assertTrue(obs.verdict(r.dump(),r.h['image'],r.expected(),cell_name='held632')[0])
        for stage,field,value in ((22,'stage',20),(22,'detail',3),(12,'detail',0),
                                  (12,'generation',9),(24,'slot',0),(25,'detail',0)):
            bad=dedicated()
            next(e for e in bad.events if e['k']=='runtime' and e['d']['stage']==stage)['d'][field]=value
            with self.subTest(stage=stage,field=field):
                ok,detail=obs.verdict(bad.dump(),bad.h['image'],bad.expected(),cell_name='held632')
                self.assertFalse(ok);self.assertIn('FAIL',detail)
        for kind in ('resume','held'):
            bad=dedicated()
            next(e for e in reversed(bad.events) if e['k']==kind)['d']['request']=6
            self.assertFalse(obs.verdict(bad.dump(),bad.h['image'],bad.expected(),cell_name='held632')[0])
        for role in (1,2):
            for stage in (24,25):
                bad=dedicated()
                e=next(e for e in bad.events if e['k']=='runtime' and
                       e['d']['stage']==stage and e['d']['generation']==role)
                e['d'].update(stage=20,generation=0,slot=0,detail=0)
                with self.subTest(missing_stage=stage,role=role):
                    self.assertFalse(obs.verdict(bad.dump(),bad.h['image'],bad.expected(),cell_name='held632')[0])
        for c in fixtures.CELLS:
            for tier in fixtures.ALL_TIERS:
                required=fixtures.requirements(c,tier)
                self.assertEqual('products' in required, c.name=='held632' and tier=='block')
                if tier not in fixtures.CORE_TIERS or c.external or c.image==fixtures.PUBLIC_IMAGE:
                    self.assertFalse(required)

    def test_required_product_phases_bind_cell_epoch_and_shutdown_counts(self):
        def capture():
            r=Replay(); r.h['tier']='block'; r.add('root')
            r.add('cell',dict(cell=1,phase=1))
            def state(phase):
                r.add('state',dict(ki=1,epoch=1,coordinator=1,generation=5,phase=phase))
            def site(stage,generation=1,slot=0,detail=0):
                r.add('runtime',dict(ki=1,epoch=1,stage=stage,generation=generation,slot=slot,detail=detail))
            state(2); state(3); state(4)
            site(17,detail=1); site(18); site(1,slot=7); site(2,slot=7)
            site(22,generation=0,detail=7)
            site(11,detail=1); site(12,detail=1); site(13); site(6)
            state(5); state(6)
            site(14,2,7); site(15,2,7,7); site(16,2,7,7); site(7,2,0,1)
            state(7); r.add('cell',dict(cell=1,phase=2)); r.add('death',dict(status=1))
            return r
        r=capture(); c=obs.Capture(r.dump(),r.expected())
        self.assertTrue(c.cell_products('exact'))
        for stage,field,value in ((22,'stage',20),(22,'epoch',2),(22,'detail',3),
                                  (11,'detail',0),(12,'detail',0),(12,'generation',2)):
            bad=capture()
            next(e for e in bad.events if e['k']=='runtime' and e['d']['stage']==stage)['d'][field]=value
            with self.subTest(stage=stage,field=field), self.assertRaises(obs.EvidenceError):
                obs.Capture(bad.dump(),bad.expected()).cell_products('exact')
        # Missing evidence is a failed compiled-cell requirement, not a blanket gap.
        bad=capture(); next(e for e in bad.events if e['k']=='runtime' and e['d']['stage']==22)['d']['stage']=20
        ok,detail=obs.verdict(bad.dump(),bad.h['image'],bad.expected(),cell_name='exact')
        self.assertFalse(ok); self.assertIn('executed block path missing for exact',detail)
        self.assertNotIn('compiler product',detail)

    def test_causal_replay_is_order_independent_and_never_live_acceptance(self):
        r=transaction()
        c=obs.Capture(r.dump(),r.expected())
        backwards=obs.Capture(r.dump(list(reversed(r.events))),r.expected())
        self.assertEqual(c.ancestors,backwards.ancestors)
        ok, detail=obs.verdict(r.dump(),r.h['image'],r.expected())
        self.assertFalse(ok)
        self.assertIn('NOT EXERCISED',detail)
        for dependency in ('xj-ir6.3','xj-ir6.20'):
            self.assertNotIn(dependency,detail)

    def test_report_bridge_requires_shutdown_before_arm_and_policy_before_finish(self):
        def capture(drop=None, corrupt=None):
            r=Replay(); r.add('root')
            def state(phase):
                r.add('state',dict(ki=1,epoch=1,coordinator=1,generation=5,phase=phase))
            def site(stage,generation=1,slot=0,detail=0):
                if stage==drop: return
                if stage==corrupt: detail=1 if stage in (13,18) else 23 if stage==14 else 0
                r.add('runtime',dict(ki=1,epoch=1,stage=stage,generation=generation,slot=slot,detail=detail))
            state(2); state(3); state(4)
            site(17,detail=1); site(18); site(1,slot=7,detail=22); site(2,slot=7)
            site(11,detail=2); site(12,detail=3); site(13); site(6,detail=2)
            state(5); state(6)
            site(14,2,7,22); site(15,2,7,7); site(16,2,7,7); site(7,2,0,1)
            state(7); r.add('death',dict(status=1))
            return r
        r=capture(); c=obs.Capture(r.dump(),r.expected())
        self.assertNotIn('runtime snapshot/lease/disposal/rebuild sites lack a gated REPORT bridge',c.gaps)
        for stage in (1,2,6,7,11,12,13,14,15,16,17,18):
            r=capture(drop=stage)
            with self.subTest(missing=stage), self.assertRaises(obs.EvidenceError):
                obs.Capture(r.dump(),r.expected())
        for stage in (13,14,15,16,18):
            r=capture(corrupt=stage)
            with self.subTest(corrupt=stage), self.assertRaises(obs.EvidenceError):
                obs.Capture(r.dump(),r.expected())

    def test_zero_source_id_retains_exact_saved_release_and_restore_binding(self):
        r=Replay(); r.add('root')
        def state(phase):
            r.add('state',dict(ki=1,epoch=1,coordinator=1,generation=5,phase=phase))
        def site(stage,generation=1,slot=0,detail=0):
            r.add('runtime',dict(ki=1,epoch=1,stage=stage,generation=generation,slot=slot,detail=detail))
        state(2); state(3); state(4)
        for stage,generation,slot,detail in ((17,1,0,1),(18,1,0,0),(1,1,7,0),(2,1,7,0),
                (11,1,0,2),(12,1,0,3),(13,1,0,0),(6,1,0,2)):
            site(stage,generation,slot,detail)
        state(5); state(6)
        site(14,2,7,0); site(15,2,7,7); site(16,2,7,7); site(7,2,0,1)
        state(7); r.add('death',dict(status=1))
        obs.Capture(r.dump(),r.expected())
        for mutation in ('missing-release','wrong-slot','wrong-generation','changed-source'):
            bad=copy.deepcopy(r)
            for e in bad.events:
                if e['k']=='runtime' and e['d']['stage']==2:
                    if mutation=='missing-release': bad.events.remove(e)
                    if mutation=='wrong-slot': e['d']['slot']+=1
                    if mutation=='wrong-generation': e['d']['generation']+=1
                    break
            if mutation=='changed-source':
                next(e for e in bad.events if e['k']=='runtime' and e['d']['stage']==14)['d']['detail']=1
            for n,e in enumerate(bad.events,1): e['q']=n
            with self.subTest(mutation=mutation), self.assertRaises(obs.EvidenceError):
                obs.Capture(bad.dump(),bad.expected())

    def test_executed_tier_requires_owned_path_between_same_cell_markers(self):
        for tier,path,chain,want in (('interpreter',1,0,True),('block',2,0,False),
                                    ('chain',2,0,False),('chain',2,1,True),
                                    ('region',2,0,False),('region',3,0,True),
                                    ('helper',2,0,False),('helper',4 | 1<<8 | 2<<16,0,True),
                                    ('background',3,0,False)):
            r=Replay(); r.h['tier']=tier; r.add('root')
            r.add('cell',dict(cell=1,phase=1))
            r.add('runtime',dict(ki=1,epoch=0,stage=19,generation=path,slot=chain,detail=0))
            r.add('cell',dict(cell=1,phase=2)); r.add('death',dict(status=1))
            c=obs.Capture(r.dump(),r.expected())
            self.assertEqual(c.cell_tier('exact'),want)
            self.assertFalse(c.cell_tier('resources'))
            self.assertFalse(c.cell_guard('exact'))

    def test_block_requires_owned_syscall_path_for_every_call_exit(self):
        def replay(mutation=None, length=2):
            r=Replay(); r.h['tier']='block'; r.add('root')
            r.add('cell',dict(cell=1,phase=1))
            for code in (2,59,7,7):
                path=dict(ki=1,epoch=0,stage=19,generation=2,
                          slot=obs.SYSCALL_EXIT_PATH|code,detail=4096)
                if mutation=='interpreter': path['generation']=1
                if mutation=='wrong-call': path['slot']=obs.SYSCALL_EXIT_PATH|251
                if mutation=='wrong-rip': path['detail']=8194
                if mutation=='equal-rip': path['detail']=4096+length
                if mutation=='one-byte': path['detail']=4096+length-1
                if mutation=='too-long': path['detail']=4096+length-16
                path_thread=2 if mutation=='wrong-thread' else 1
                if mutation=='wrong-image': path['ki']=2
                if mutation=='wrong-epoch': path['epoch']=1
                if mutation!='missing':
                    r.add('runtime',path,t=path_thread,after=[obs.identity(r.events[0])])
                if mutation=='stale':
                    r.add('runtime',dict(ki=1,epoch=0,stage=19,generation=2,slot=0,detail=0))
                r.add('runtime',dict(ki=1,epoch=0,stage=10,generation=code,slot=4096+length,detail=length))
            r.add('cell',dict(cell=1,phase=2));r.add('death',dict(status=1))
            return r
        # Includes unprefixed, legacy-prefixed and maximum-length encodings.
        # Tagged slots carry the call number, never a chain-link requirement.
        for length in (2,3,15):
            r=replay(length=length)
            self.assertTrue(obs.Capture(r.dump(),r.expected()).cell_tier('exact'))
        for mutation in ('interpreter','wrong-call','wrong-rip','equal-rip','one-byte',
                         'too-long','wrong-epoch','wrong-image','wrong-thread','missing','stale'):
            r=replay(mutation)
            with self.subTest(mutation=mutation):
                self.assertFalse(obs.Capture(r.dump(),r.expected()).cell_tier('exact'))
        r=replay();r.events.pop(next(i for i,e in enumerate(r.events)
            if e['k']=='runtime' and e['d']['slot']==obs.SYSCALL_EXIT_PATH|7))
        for q,e in enumerate(r.events,1):e['q']=q
        self.assertFalse(obs.Capture(r.dump(),r.expected()).cell_tier('exact'))

    def test_dedicated_syscall_rip_requires_exact_validated_encoding_length(self):
        # Authored unprefixed and prefixed encodings start at 4096. Each valid
        # replay must pass before changing only the instruction RIP.
        for length, mutated_rip in ((2,4095), (2,4083), (3,4097)):
            r=dedicated()
            boundary=next(e for e in r.events if e['k']=='runtime' and e['d']['stage']==10)
            boundary['d'].update(slot=4096+length,detail=length)
            self.assertTrue(obs.verdict(r.dump(),r.h['image'],r.expected(),cell_name='held632')[0])
            path=next(e for e in r.events if e['k']=='runtime' and e['d']['stage']==19)
            path['d']['detail']=mutated_rip
            with self.subTest(length=length,rip=mutated_rip):
                ok,detail=obs.verdict(r.dump(),r.h['image'],r.expected(),cell_name='held632')
                self.assertFalse(ok);self.assertIn('executed block path missing',detail)

    def test_terminal_child_exec_binds_old_image_before_replacement(self):
        def replay(name, mutation=None):
            r=Replay(); r.h.update(image='xlate_fork_exec',tier='block')
            r.add('root')
            index=next(i for i,c in enumerate(fixtures.CELLS,1) if c.name==name)
            r.add('cell',dict(cell=index,phase=1))
            def site(stage, code, slot, detail, **kw):
                return r.add('runtime',dict(ki=1,epoch=1,stage=stage,
                             generation=code,slot=slot,detail=detail),**kw)
            site(19,2,obs.SYSCALL_EXIT_PATH|2,4096);site(10,2,4098,2)
            spawn=r.add('spawn',dict(child=200,birth=1))
            # The child emits no cell marker. Its terminal exec never returns;
            # the path must precede stage10 in the image being replaced.
            if mutation!='missing':
                site(19,1 if mutation=='interpreter' else 2,
                     obs.SYSCALL_EXIT_PATH|(2 if mutation=='wrong-call' else 59),
                     8191 if mutation=='wrong-rip' else 8192,p=200,t=2,after=[spawn])
                path=r.events[-1]
                if mutation=='wrong-epoch':path['d']['epoch']+=1
                if mutation=='wrong-ki':path['d']['ki']+=1
                if mutation=='stale':site(19,2,0,0,p=200,t=2)
            site(10,59,8194,0 if mutation=='legacy-length' else 2,p=200,t=2,after=[spawn])
            commit=r.add('exec',p=200,t=2)
            entry=r.add('entry',p=200,i=2,t=2,after=[commit])
            death=r.add('death',dict(status=1),p=200,i=2,t=2,after=[entry])
            site(19,2,obs.SYSCALL_EXIT_PATH|7,4096,after=[death]);site(10,7,4098,2)
            r.add('cell',dict(cell=index,phase=2));r.add('death',dict(status=1))
            return obs.Capture(r.dump(),r.expected())
        for name in ('exec-native','exec-translated','exec-oracle','exec-postcommit'):
            with self.subTest(name=name):
                self.assertTrue(replay(name).cell_tier(name))
                for mutation in ('missing','interpreter','wrong-call','wrong-rip',
                                 'wrong-epoch','wrong-ki','stale','legacy-length'):
                    self.assertFalse(replay(name,mutation).cell_tier(name),mutation)

    def test_syscall_encoding_length_is_required_and_bounded(self):
        for length in (0,1,3,15,16,2**64-1):
            r=dedicated()
            boundary=next(e for e in r.events if e['k']=='runtime' and e['d']['stage']==10)
            boundary['d']['detail']=length
            with self.subTest(length=length):
                self.assertFalse(obs.verdict(r.dump(),r.h['image'],r.expected(),cell_name='held632')[0])

    def test_held632_rejects_early_duplicate_and_wrong_rebuilt_completion(self):
        for mutation in ('early','duplicate','generation','slot','missing'):
            r=dedicated()
            e=next(e for e in r.events if e['k']=='runtime' and e['d']['stage']==4)
            if mutation=='early':
                resume=next(e for e in r.events if e['k']=='resume')
                e['after']=[];resume['after']=[obs.identity(e)]
            elif mutation=='duplicate':
                e=copy.deepcopy(e);e['q']=3;r.events.append(e)
                next(x for x in r.events if x['k']=='cell' and x['d']['phase']==2)['after'].append(obs.identity(e))
            elif mutation=='missing':
                e['d']['stage']=20
            else:e['d'][mutation]+=1
            with self.subTest(mutation=mutation):
                self.assertFalse(obs.verdict(r.dump(),r.h['image'],r.expected(),cell_name='held632')[0])

    def test_missing_syscall_accessor_stays_not_exercised(self):
        r=dedicated()
        e=next(e for e in r.events if e['k']=='runtime' and e['d']['stage']==19)
        # Legacy owned block execution is real, but cannot bind this syscall.
        e['d'].update(slot=0,detail=0)
        ok,detail=obs.verdict(r.dump(),r.h['image'],r.expected(),cell_name='held632')
        self.assertFalse(ok);self.assertIn('NOT EXERCISED',detail)
        self.assertIn('executed block path missing',detail)

    def test_exec_entry_edge_is_required_for_a_new_thread(self):
        r=Replay(); root=r.add('root'); commit=r.add('exec')
        entry=r.add('entry',i=2,after=[commit])
        peer=r.add('spawn',dict(child=200,birth=1),i=2,t=2,after=[entry])
        r.add('death',dict(status=1),p=200,t=3,after=[peer])
        r.add('death',dict(status=1),i=2,after=[peer])
        obs.Capture(r.dump(),r.expected())
        r.events[3]['after']=[root,commit]
        with self.assertRaisesRegex(obs.EvidenceError,'missing exec image entry'):
            obs.Capture(r.dump(),r.expected())
        import importlib.util
        spec=importlib.util.spec_from_file_location('m3t3_generator',HERE/'m3t3/observer.py')
        mod=importlib.util.module_from_spec(spec); spec.loader.exec_module(mod)
        script=mod.generate()
        self.assertIn('m3_exec[pid]=this->eid;',script.split('proc:::exec-success')[1].split('syscall::write:entry')[0].rsplit('@m3_rows=sum(1);',1)[1])

    def test_locked_peer_report_ledger_orders_terminal_exec_without_timestamp_inference(self):
        r=Replay(); root=r.add('root')
        peer=r.add('runtime',dict(ki=1,epoch=0,stage=19,generation=1,slot=0,detail=0),t=2,after=[root])
        last=r.add('report',dict(kind=17,flags=0),t=2,after=[peer])
        commit=r.add('exec',after=[last])
        entry=r.add('entry',i=2,after=[commit]); r.add('death',dict(status=1),i=2,after=[entry])
        obs.Capture(r.dump(list(reversed(r.events))),r.expected())
        r.events[3]['after']=[]
        with self.assertRaisesRegex(obs.EvidenceError,'old-context event'):
            obs.Capture(r.dump(),r.expected())
        spec=importlib.util.spec_from_file_location('m3t3_generator',HERE/'m3t3/observer.py')
        mod=importlib.util.module_from_spec(spec); spec.loader.exec_module(mod)
        script=mod.generate()
        for probe in ('sce:xi::m3t3-runtime','sce:xi::m3-runtime','sce:xi::lifecycle-state'):
            self.assertIn('m3_locked[pid]=this->eid;',script.split(probe)[1].split('}\n')[0])
        self.assertIn('m3_locked[pid]',script.split('proc:::exec-success')[1].split('}\n')[0])

    def test_interpreter_copy_cells_launch_and_remain_required_with_a_bound_manifest(self):
        import run
        from unittest.mock import Mock
        runner = Mock()
        runner.sh.return_value = 'authored host capture'
        runner.selected = {'m3t3'}
        runner.group.side_effect = lambda name: name == 'm3t3'
        manifest = dict(m3t3_evidence=header(), title={'staged': True})
        launched = []
        def command(image, tier, evidence, args=()):
            launched.append((image, tier, args))
            return 'authored-host-test-command'
        with patch.object(obs, 'command', side_effect=command), \
                patch.object(obs, 'verdict', return_value=(False, 'NOT EXERCISED: missing causal evidence')):
            run.guest_checks(runner, manifest)
        for image in ('xlate_fork_exact', 'xlate_fork_peers', 'xlate_fork_signals',
                      'xlate_fork_exec'):
            self.assertIn((image, 'interpreter', ()), launched)
        results = {call.args[0]: call.args[1:] for call in runner.check.call_args_list}
        self.assertEqual(results['S32 M3t-3: xlate_fork_exact/interpreter/default'],
                         (False, 'NOT EXERCISED: missing causal evidence'))
        self.assertTrue(all(tier in fixtures.CORE_TIERS and image not in
                            ('thread_suspend', fixtures.PUBLIC_IMAGE) for image,tier,_ in launched))
        self.assertTrue(runner.defer.called)
        self.assertFalse(fixtures.PIN_UNAVAILABLE)
        self.assertFalse(obs.PIN_GAPS)

    def test_negative_lifecycle_mutations(self):
        changes = {
            'stale epoch': ('snapshot','epoch',9),
            'wrong members': ('arm','members',[[1,6]]),
            'old owner': ('disposed','owners',1),
            'missing join': ('worker','joined',0),
            'inflight': ('worker','inflight',1),
            'done product': ('worker','done',1),
            'partial token': ('freeze','tokens',1),
            'building frame': ('freeze','builds',1),
            'inherited approval': ('consume','approval',999),
            'stale completion': ('import','continuation',999),
            'old token': ('host-return','token',999),
            'wrong role': ('finish','role','child'),
            'no slots': ('rebuild','slots',0),
        }
        for label,(kind,key,value) in changes.items():
            with self.subTest(label=label):
                r=transaction(); next(e for e in r.events if e['k']==kind)['d'][key]=value
                with self.assertRaises(obs.EvidenceError): obs.Capture(r.dump(),r.expected())

    def test_early_arm_missing_join_guard_or_lease_and_duplicate_creation(self):
        for remove in ('worker','guard-release','lease-release','snapshot','disposed','members','freeze'):
            with self.subTest(remove=remove):
                r=transaction()
                # Keep ordinals contiguous: this is a semantically missing
                # witness, not merely a detectable lost trace row.
                r.events=[e for e in r.events if e['k']!=remove]
                for n,e in enumerate(e for e in r.events if e['p']==100): e['q']=n+1
                spawn=next(e for e in r.events if e['k']=='spawn')
                r.events[-1]['after']=[obs.identity(spawn)]
                with self.assertRaises(obs.EvidenceError): obs.Capture(r.dump(),r.expected())
        for kind in ('spawn','native','consume','import'):
            r=transaction(); original=next(e for e in r.events if e['k']==kind)
            at=r.events.index(original)
            duplicate=copy.deepcopy(original)
            r.events.insert(at+1,duplicate)
            for n,e in enumerate(e for e in r.events if e['p']==100): e['q']=n+1
            r.events[-1]['after']=[obs.identity(next(e for e in r.events if e['k']=='spawn'))]
            with self.subTest(kind=kind), self.assertRaises(obs.EvidenceError): obs.Capture(r.dump(),r.expected())

    def test_cross_thread_evidence_needs_an_explicit_edge_not_timestamp(self):
        r=transaction()
        snapshot=next(e for e in r.events if e['k']=='snapshot')
        release=next(e for e in r.events if e['k']=='lease-release')
        prior=next(e for e in r.events if e['k']=='guard-enter')
        snapshot.update(t=3,q=1,after=[obs.identity(prior)])
        release.update(t=3,q=2)
        for e in r.events:
            if e['k'] in ('members','arm'): e['d']['members']=[[3,5]]
        for n,e in enumerate(e for e in r.events if e['p']==100 and e['t']==1): e['q']=n+1
        r.events[-1]['after']=[obs.identity(next(e for e in r.events if e['k']=='spawn'))]
        with self.assertRaises(obs.EvidenceError): obs.Capture(r.dump(),r.expected())
        next(e for e in r.events if e['k']=='arm')['after']=[obs.identity(release)]
        obs.Capture(r.dump(),r.expected())

    def test_exec_revokes_old_image_and_child_cannot_inherit_parent_authority(self):
        r=Replay(); r.add('root'); commit=r.add('exec'); entry=r.add('entry',i=2,after=[commit])
        r.add('death',dict(status=1),i=2,after=[entry])
        obs.Capture(r.dump(),r.expected())
        r.add('write',dict(ki=1,epoch=10),after=[entry])
        with self.assertRaises(obs.EvidenceError): obs.Capture(r.dump(),r.expected())
        r=transaction(); child=r.events[-1]
        child.update(k='consume',d=dict(ki=1,epoch=10,approval=5))
        r.add('death',dict(status=1),p=200,t=2)
        with self.assertRaises(obs.EvidenceError): obs.Capture(r.dump(),r.expected())

    def test_child_constructor_runs_in_parent_and_binds_real_creation(self):
        r=Replay(); r.add('root')
        ctor=r.add('bootstrap',dict(ki=30,epoch=10,coordinator=2,generation=51,phase=10))
        spawn=r.add('spawn',dict(child=200,birth=1),after=[ctor])
        r.add('state',dict(ki=30,epoch=10,coordinator=2,generation=51,phase=7),p=200,t=2,after=[spawn])
        r.add('death',dict(status=1),p=200,t=2)
        r.add('death',dict(status=1))
        with self.assertRaisesRegex(obs.EvidenceError, 'FINISH missing runtime rebuild'):
            obs.Capture(r.dump(),r.expected())
        r.events[3]['d']['generation']=5
        with self.assertRaises(obs.EvidenceError): obs.Capture(r.dump(),r.expected())

    def test_existing_payload_binding_detects_stale_artifacts_without_building(self):
        from test_m3t3_gate import binding_source
        with tempfile.TemporaryDirectory(prefix='m3t3-bind-') as tmp:
            binding_source(self, Path(tmp))
            out=Path(tmp); guest=out/'extra/root/orbis'; guest.mkdir(parents=True)
            (guest/'xlate_fork_exact').write_bytes(b'authored-fixture')
            (guest/'m3t3_reaper').write_bytes(b'authored-owner')
            (guest/'orbis-xlate').write_bytes(b'authored-runtime')
            for name in ('observer.d','run.sh'):
                (guest/('m3t3-'+name)).write_bytes((HERE/'m3t3'/name).read_bytes())
            manifest=dict(xi_version=5,observer_sha256=obs.bundle_hash(),destinations={
                'xlate_fork_exact':{'sha256':hashlib.sha256(b'authored-fixture').hexdigest()}})
            (guest/'m3t3-fixtures.json').write_text(json.dumps(manifest))
            (out/'payloads.json').write_text(json.dumps({'m3t3_fixtures':manifest}))
            plan=obs.prepare(out)
            bound=json.loads(plan.read_text())
            self.assertEqual(set(bound['plumbing']),{'m3t3-observer.d','m3t3-run.sh','m3t3_reaper'})
            (guest/'xlate_fork_exact').write_bytes(b'stale-fixture')
            with self.assertRaisesRegex(obs.EvidenceError,'stale fixture artifact'): obs.prepare(out)
    def test_loss_partial_tokens_resources_and_diagnostics_are_fatal(self):
        r=transaction(); text=r.dump()
        bads=[text+'\nextra',text.rsplit('\n',1)[0],text.replace('m3t3 1 ','m3t2 2 ',1),
              text.replace('"q": 2','"q": 1',1),text.replace(f'"rows": {len(r.events)}',f'"rows": {len(r.events)-1}'),
              text.replace('M3T3-AGG 1 ', 'dtrace: 1 drop\nM3T3-AGG 1 ',1)]
        for field in ('guest','tracer','cleanup','watchdog','descendants','forced'):
            bads.append(text.replace(f'"{field}": 0',f'"{field}": 1'))
        bads.append(text.replace('"samples": 3','"samples": 0'))
        bads.append(text.replace('"reaped": 1','"reaped": 0'))
        # Remove the independent count seal's last row without changing its count.
        bads.append('\n'.join(line for line in text.splitlines() if not ('"k": "host-return"' in line)))
        bads.append(text.replace('"source": "'+'1'*64+'"','"source": "'+'9'*64+'"'))
        for n,bad in enumerate(bads):
            with self.subTest(n=n), self.assertRaises((obs.EvidenceError,ValueError)):
                obs.Capture(bad,r.expected())

    def test_short_v1_capture_distinguishes_missing_seal_startup_and_version(self):
        r = Replay()
        h = 'M3T3-CAPTURE 1 ' + json.dumps(r.h)
        cases = [(h + '\ngrep: trace: No such file or directory\n', 'partial capture/seal'),
                 (h + '\nM3T3-ERROR observer-startup\ndtrace: private compiler detail\n',
                  'observer startup failure (private diagnostics)'),
                 (h + '\nM3T3-ERROR seal\n', 'producer failure (private diagnostics)'),
                 (h.replace('CAPTURE 1', 'CAPTURE 2'), 'partial capture/version')]
        for text, reason in cases:
            with self.subTest(reason=reason):
                private = []
                ok, detail = obs.verdict(text, r.h['image'], r.expected(), private_details=private)
                self.assertFalse(ok)
                self.assertEqual(detail, 'M3t-3 FAIL: ' + reason)
                self.assertNotIn('private compiler detail', detail)

    def test_deferred_cells_never_launch_or_collect_contract_passes(self):
        import run
        runner = run.Run(None, selected={'m3t3'})
        manifest = dict(m3t3_evidence=header(), title={'staged': True})
        with contextlib.redirect_stdout(io.StringIO()), \
                patch.object(obs, 'command', return_value='authored-command') as command, \
                patch.object(runner, 'sh', return_value=''), \
                patch.object(obs, 'verdict', return_value=(True, 'core evidence')):
            run.guest_checks(runner, manifest)
        self.assertTrue(fixtures.CORE_ARTIFACTS.isdisjoint({'thread_suspend',fixtures.PUBLIC_IMAGE,
                                                          'thread_suspend_debug_native','process_signal_native'}))
        self.assertFalse(run.needs_title({'setup','m3t3'}))
        self.assertFalse(run.title_required_missing({'title': {'staged': False}}, {'setup','m3t3'}, '1'))
        self.assertTrue(runner.deferred)
        self.assertTrue(all(reason == fixtures.DEFERRED for _,reason in runner.deferred))
        self.assertFalse(runner.skipped)
        self.assertTrue(all(ok for _,ok,_ in runner.results))
        for call in command.call_args_list:
            image,tier = call.args[:2]
            self.assertIn(tier, fixtures.CORE_TIERS)
            self.assertNotIn(image, ('thread_suspend', fixtures.PUBLIC_IMAGE))
        deferred = {name for name,_ in runner.deferred}
        self.assertIn('S32 M3t-3: guest-atfork/native', deferred)
        self.assertIn('S32 M3t-3: exact/chain', deferred)
        self.assertIn('S32 M3t-3: original debugger-pending632', deferred)
        for image in ('thread_suspend', fixtures.PUBLIC_IMAGE):
            self.assertEqual(obs.verdict('even a failed capture',image,
                             dict(tier='block',arguments=[])), (None,fixtures.DEFERRED))

    def test_startup_failure_flushes_private_errors_and_reaps_without_releasing_guest(self):
        shell = (HERE/'m3t3/run.sh').read_text()
        for partial in (False, True):
            with self.subTest(partial=partial), tempfile.TemporaryDirectory(prefix='m3t3-shell-') as tmp:
                root = Path(tmp)
                (root/'orbis.ko').touch()
                script = shell.replace('/boot/kernel/orbis.ko /boot/modules/orbis.ko',
                                       shlex.quote(str(root/'orbis.ko')))
                script += r'''
sysctl() { if [ "$1" = -n ]; then echo 0; fi; }
sha256() { echo synthetic-hash; }
kldstat() { return 0; }
uuidgen() { echo synthetic-run; }
timeout() {
    shift 3
    dir=$2
    echo "$dir" > "$TEST_ROOT/dir"
    echo 100 > "$dir/pid"
    while [ ! -f "$dir/cancel" ]; do
        if [ -f "$dir/go" ]; then echo released > "$TEST_ROOT/released"; return 1; fi
        sleep 0.01
    done
    echo reaped > "$TEST_ROOT/reaped"
}
dtrace() {
    while [ "$#" -gt 0 ]; do
        if [ "$1" = -o ]; then shift; trace=$1; fi
        shift
    done
    if [ "$TEST_PARTIAL" = 1 ]; then echo partial-private-trace > "$trace"; fi
    echo 'dtrace: synthetic private compilation failure' >&2
    return 3
}
m3_main xlate_fork_exact native '{}' ''
'''
                import os
                result = subprocess.run(['sh'], input=script, text=True, capture_output=True,
                    timeout=5, env=dict(os.environ, TEST_ROOT=tmp, TEST_PARTIAL=str(int(partial))))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('M3T3-ERROR observer-startup', result.stdout)
                self.assertIn('dtrace: synthetic private compilation failure', result.stdout)
                self.assertEqual('partial-private-trace' in result.stdout, partial)
                self.assertNotIn('M3T3-END', result.stdout)
                self.assertNotIn('grep:', result.stderr)
                self.assertTrue((root/'reaped').exists())
                self.assertFalse((root/'released').exists())
                self.assertFalse(Path((root/'dir').read_text().strip()).exists())

    def test_manifest_and_stdout_cannot_make_a_witness(self):
        r=Replay(); r.add('root'); r.add('death',dict(status=1))
        ok,detail=obs.verdict(r.dump(),r.h['image'],r.expected())
        self.assertFalse(ok); self.assertIn('NOT EXERCISED',detail)
        r.s['stdout']='M3T3 1 fixture exact fail\n'.encode().hex()
        self.assertIn('FAIL',obs.verdict(r.dump(),r.h['image'],r.expected())[1])

    def test_source_binding_includes_uncommitted_new_runtime_source(self):
        with tempfile.TemporaryDirectory(prefix='m3t3-binding-') as tmp:
            root=Path(tmp); (root/'tests/orbis/images').mkdir(parents=True)
            (root/'runtime').mkdir()
            (root/'tests/orbis/images/m3t3_reaper.c').write_text('authored owner')
            source=root/'runtime/new.rs'; source.write_text('authored first revision')
            subprocess.run(['git','init','-q',tmp],check=True,capture_output=True)
            with patch.object(obs,'__file__',str(root/'tests/orbis/m3t3_observer.py')):
                first=obs.source_hash()
                source.write_text('authored second revision')
                self.assertNotEqual(obs.source_hash(),first)

    def test_pinned_orbdata_plan_checks_title_exports_and_image_identity(self):
        import m3t3_orbdata as facts
        # Entirely authored metadata, without Sony offsets or bytes.
        files = {
            'core.json': {'functions': {'cjt-4ySmYTs': {'only_in':'libkernel_sys.sprx'},
                                       '9jJTRrWCWK0': {'only_in':'libkernel_sys.sprx'},
                                       'U9t5kJAWPnA': {'address':'0x1000'}}},
            'kernel.json': {'kernel': {'sha256':'a'*64, 'stubs':{'found':[{'nr':2,'address':'0x800'}]}}},
            'identity.json': {'identity': {'sha256':'a'*64, 'functions':[
                {'exported':['U9t5kJAWPnA','i1kREW2pchs','bSDxEpGzmUE'],'start':'0x1000'}]}},
        }
        calls=[]
        def git(args, **kwargs):
            calls.append(args)
            if args[-2:]==['rev-parse','HEAD']: return 'c'*40+'\n'
            return json.dumps(files[args[-1].split('/')[-1]]).encode()
        with patch.object(facts.subprocess,'check_output',side_effect=git):
            p=facts.public_plan('/synthetic/orbdata')
            self.assertEqual(p['fork_delta'],-2048)
            self.assertEqual(p['route'],'RAW_LIBKERNEL_STUB_NO_PUBLIC_FORK')
            self.assertTrue(any('f35563c2bf5f' in a[-1] for a in calls))
            files['identity.json']['identity']['sha256']='b'*64
            with self.assertRaisesRegex(ValueError,'inventory image'): facts.public_plan('/synthetic/orbdata')
            files['identity.json']['identity']['sha256']='a'*64
            files['identity.json']['identity']['functions'][0]['exported'].append('cjt-4ySmYTs')
            with self.assertRaisesRegex(ValueError,'export inventory'): facts.public_plan('/synthetic/orbdata')

    def test_generated_d_types_providers_and_stress_cardinality(self):
        spec=importlib.util.spec_from_file_location('m3t3_generator', HERE/'m3t3/observer.py')
        module=importlib.util.module_from_spec(spec); spec.loader.exec_module(module)
        d=module.generate()
        self.assertEqual(d,(HERE/'m3t3/observer.d').read_text())
        declarations=d[:d.index('dtrace:::BEGIN')]
        for var in set(re.findall(r'(?:self|this)->([a-z0-9_]+)',d)):
            self.assertRegex(declarations,rf'(self|this) (uint64_t|pid_t|string|uint8_t \*)\s*{var};')
        for var in set(re.findall(r'(?<!@)\b(m3_[a-z0-9_]+)\[',d)):
            self.assertRegex(declarations,rf'(uint64_t|string) {var}\[')
        self.assertNotRegex(d,r'\b(pid|usdt|fbt):')
        self.assertNotIn('orbis_xlate_m3t3_runtime',d)
        self.assertNotRegex(d,r'@m3_metrics\[[^"\]]')
        self.assertIn('@m3_rows=sum(1)',d)
        self.assertNotIn('sprintf(',d)
        self.assertIn('strjoin(',d)
        self.assertIn('proc:::create',d); self.assertIn('proc:::exec-success',d)
        admission=d[d.index('sce:suspend::admit'):d.index('sce:suspend::ready')]
        self.assertIn('m3_retained[pid,arg2]=1',admission)
        self.assertIn('arg0 == 19 && !(arg2 & (1ULL << 63))',d)
        shell=(HERE/'m3t3/run.sh').read_text()
        subprocess.run(['sh','-n'],input=shell,text=True,check=True)
        for bad in ('killall','pkill'):
            self.assertNotIn(bad,shell)
        self.assertNotRegex(shell,r'dtrace[^\n]*-p ')

    def test_generated_runtime_filter_keeps_first_child_syscall_without_marker(self):
        # Execute the generated predicate itself as C (shared scalar syntax),
        # including short-circuiting before any shift by tagged slots/RIPs.
        spec=importlib.util.spec_from_file_location('m3t3_generator', HERE/'m3t3/observer.py')
        module=importlib.util.module_from_spec(spec); spec.loader.exec_module(module)
        predicate=module.generate().split('sce:xi::m3t3-runtime\n/',1)[1].split('/\n{',1)[0]
        predicate=predicate.replace('m3_retained[pid,tid]','m3_retained[pid][tid]')
        host_program('''
#include <assert.h>
#include <stdint.h>
struct local { uint64_t m3_cell,m3_seen,m3_seen_epoch; } local,*self=&local;
uint64_t m3_owned[1],m3_active[1],m3_retained[1][1],M3_DETAILED;
uint64_t pid,tid,arg0,arg1,arg2,arg3,arg4;
static int keep(void) { return '''+predicate+'''; }
int main(void) {
    uint64_t image_epoch[2]={1,1}; arg4=(uintptr_t)image_epoch;
    arg0=19; arg1=2; arg2=(1ULL<<63)|59; arg3=8192;
    assert(!keep()); /* Ownership is still required. */
    m3_owned[0]=1;
    for (unsigned call=0;call<4;call++) {
        const uint64_t calls[]={2,251,59,7}; arg2=(1ULL<<63)|calls[call];
        assert(keep()); assert(keep()); /* No marker, lifecycle or dedup. */
    }
    arg0=10; arg2=8194; arg3=2; assert(keep());
    arg0=19; arg2=0; arg3=0; assert(!keep()); /* Ordinary paths stay bounded. */
    self->m3_cell=1; assert(keep());
    self->m3_seen_epoch=1; self->m3_seen=1ULL<<2; assert(!keep());
    self->m3_seen_epoch=0; assert(keep());
    self->m3_cell=0; m3_active[0]=1; assert(!keep());
    M3_DETAILED=1; assert(keep());
    arg0=21; m3_active[0]=0; assert(!keep()); self->m3_cell=1; assert(keep());
    arg0=4; assert(!keep()); m3_retained[0][0]=1; assert(keep());
    arg0=5; assert(keep()); m3_retained[0][0]=0; assert(!keep());
    return 0;
}
''')

    def test_real_runner_enables_products_only_on_dedicated_block_leg(self):
        import os
        shell=(HERE/'m3t3/run.sh').read_text()+r'''
mktemp() { printf '%s' "$m3_flags" > "$TEST_FLAGS"; return 1; }
m3_main "$TEST_IMAGE" "$TEST_TIER" '{}' ''
'''
        with tempfile.TemporaryDirectory() as tmp:
            flags=Path(tmp)/'flags'
            for image in (fixtures.DEDICATED_IMAGE,'xlate_fork_exact'):
                for tier in fixtures.CORE_TIERS:
                    subprocess.run(['sh'],input=shell,text=True,capture_output=True,
                        env=dict(os.environ,TEST_FLAGS=str(flags),TEST_IMAGE=image,TEST_TIER=tier))
                    value=int(flags.read_text())
                    self.assertEqual(bool(value & 8192), image==fixtures.DEDICATED_IMAGE and tier=='block')

    def test_native_owner_typechecks_without_build(self):
        if not shutil.which('clang'): self.skipTest('clang required')
        subprocess.run(['clang','--target=x86_64-unknown-freebsd','-ffreestanding','-fno-builtin',
                        '-fsyntax-only','-std=c11','-Wall','-Wextra','-Werror',str(HERE/'images/m3t3_reaper.c')],check=True,capture_output=True)

    def test_real_shell_preattached_flushes_fast_tracer_and_continues_after_limits(self):
        import os
        with tempfile.TemporaryDirectory(prefix='m3t3-leg-') as tmp:
            root = Path(tmp)
            (root/'orbis.ko').touch()
            (root/'owner.py').write_text('''
import os, signal, sys, time
from pathlib import Path
d=Path(sys.argv[1])
assert sys.argv[2:4]==['180','32']
(d/'pid').write_text(str(os.getpid()))
while not (d/'go').exists(): time.sleep(.01)
(d/'stopping').touch()
# PREATTACHED: the observer is READY before this owner releases execution.
print('M3T3 1 fixture exact begin', flush=True)
print('M3T3 1 fixture exact pass', flush=True)
reason=int(os.environ['TEST_LIMIT'])
guest=int(os.environ.get('TEST_GUEST','0'))
print(f'M3T3-REAPER {guest} {int(bool(reason))} 0 0 1 {reason} {33 if reason==2 else 1} 123 ', flush=True)
sys.exit(bool(guest or reason))
''')
            (root/'tracer.py').write_text('''
import os, signal, sys, time
from pathlib import Path
a=sys.argv; p=Path(a[a.index('-o')+1])
# Match dtrace's preservation of ignored SIGINT in an asynchronous shell child.
assert signal.getsignal(signal.SIGINT)==signal.SIG_IGN
def end(*args):
    if not os.environ.get('TEST_DROP'):
        with p.open('a') as f: f.write('M3T3-ROWS 1\\n')
    sys.exit(int(os.environ.get('TEST_TRACER','0')))
signal.signal(signal.SIGTERM,end)
p.write_text('M3T3-READY\\n')
while True: time.sleep(.01)
''')
            shell=(HERE/'m3t3/run.sh').read_text().replace('/boot/kernel/orbis.ko /boot/modules/orbis.ko',
                                                         shlex.quote(str(root/'orbis.ko')))
            shell += r'''
sysctl() { if [ "$1" = -n ]; then echo 0; fi; }
sha256() { echo synthetic-hash; }
kldstat() { return 0; }
uuidgen() { echo synthetic-run; }
timeout() { shift 3; shift; exec python3 "$TEST_ROOT/owner.py" "$@"; }
dtrace() { exec python3 "$TEST_ROOT/tracer.py" "$@"; }
m3_sample() { echo '1 100 1 7' > "$m3_dir/resources"; }
ps() { if [ -f "$m3_dir/stopping" ]; then sleep 0.01; echo T; else echo S; fi; }
TEST_LIMIT=1; export TEST_LIMIT
m3_main xlate_fork_exact interpreter '{}' ''
TEST_LIMIT=2
m3_main xlate_fork_exact interpreter '{}' ''
TEST_LIMIT=0
m3_main xlate_fork_exact interpreter '{}' ''
# The public wrapper supplies both errexit and nounset. Failed wait commands
# must still produce a seal, finish cleanup, and allow the following leg.
set -eu
TEST_GUEST=256; TEST_TRACER=3; export TEST_GUEST TEST_TRACER
m3_main xlate_fork_exact interpreter '{}' ''
TEST_GUEST=0; TEST_TRACER=0; TEST_DROP=1; export TEST_DROP
m3_main xlate_fork_exact interpreter '{}' ''
'''
            result=subprocess.run(['sh'],input=shell,text=True,capture_output=True,timeout=10,
                                  env=dict(os.environ,TEST_ROOT=tmp))
            self.assertEqual(result.returncode,0,result.stderr)
            self.assertIn('M3T3-ERROR leg-timeout',result.stdout)
            self.assertIn('M3T3-ERROR process-limit',result.stdout)
            self.assertEqual(result.stdout.count('M3T3-ERROR observer-seal-missing'),1)
            seals=[json.loads(l.removeprefix('M3T3-END 1 ')) for l in result.stdout.splitlines()
                   if l.startswith('M3T3-END 1 ')]
            self.assertEqual(len(seals),5)
            self.assertEqual([s['tracer'] for s in seals],[0,0,0,3,0])
            self.assertEqual([s['watchdog'] for s in seals],[1,1,0,0,0])
            self.assertEqual([s['processes'] for s in seals],[1,33,1,1,1])
            self.assertEqual([s['guest'] for s in seals],[0,0,0,256,0])
            self.assertTrue(all(s['rss_kib']==123 for s in seals))
            self.assertTrue(all('exact pass' in bytes.fromhex(s['stdout']).decode() for s in seals))

    def test_named_limits_and_lowercase_fixture_failures_fail_closed(self):
        r=Replay(); r.add('root'); r.add('death',dict(status=1))
        for reason in ('leg-timeout','process-limit','owner-timeout','runtime-startup-timeout'):
            text=r.dump().replace('M3T3-END 1 ', 'M3T3-ERROR '+reason+'\nM3T3-END 1 ')
            self.assertEqual(obs.verdict(text,r.h['image'],r.expected())[1], 'M3t-3 FAIL: '+reason)
        r.s['stdout']+='M3T3 1 fixture setup fail\n'.encode().hex()
        self.assertEqual(obs.verdict(r.dump(),r.h['image'],r.expected())[1],
                         'M3t-3 FAIL: fixture assertion failure')
        r.s['stdout']='M3T3 1 fixture exact begin\nM3T3 1 fixture exact pass\n'.encode().hex()
        for count in (0,33):
            r.s['processes']=count
            self.assertEqual(obs.verdict(r.dump(),r.h['image'],r.expected())[1], 'M3t-3 FAIL: process count cap')

    def test_sampler_measures_captured_root_without_requiring_timeout_wrapper_in_ps(self):
        import os
        with tempfile.TemporaryDirectory(prefix='m3t3-sample-') as tmp:
            shell=(HERE/'m3t3/run.sh').read_text()+r'''
m3_dir=$TEST_ROOT; m3_pid=100; m3_runner=90; calls=0
kill() { calls=$((calls+1)); [ "$calls" -eq 1 ]; }
ps() {
    [ "$*" = '-ax -o pid= -o ppid= -o rss= -o nlwp=' ] || return 1
    printf '100 1 10 1\n101 100 20 2\n999 1 900 90\n'
}
procstat() { printf 'fd1\nfd2\n'; }
sleep() { :; }
m3_sample
cat "$m3_dir/resources"
'''
            result=subprocess.run(['sh'],input=shell,text=True,capture_output=True,timeout=5,
                                  env=dict(os.environ,TEST_ROOT=tmp))
            self.assertEqual(result.returncode,0,result.stderr)
            self.assertEqual(result.stdout.strip(),'1 30 3 2')

    def test_native_exec_driver_requires_stopped_root_and_successful_configuration(self):
        import os
        shell=(HERE/'m3t3/run.sh').read_text()+r'''
m3_pid=100; m3_runner=200; m3_argument=$DRIVER_ARGUMENT
ps() { [ "$*" = '-o state= -p 100' ] || exit 9; echo "$DRIVER_STATE"; }
kill() { if [ "$1" = -0 ]; then return 1; fi; echo "resume:$*"; }
sysctl() { echo "configure:$*" >&2; return "$DRIVER_ERROR"; }
if m3_drive_exec; then echo driver-ok; else echo driver-failed; fi
'''
        for argument, replacement in (('missing-translator',''),('postcommit','/root/orbis/xlate_fork_invalid')):
            for state,error,want in (('T',0,True),('R',0,False),('T',1,False)):
                result=subprocess.run(['sh'],input=shell,text=True,capture_output=True,timeout=5,
                    env=dict(os.environ,DRIVER_ARGUMENT=argument,DRIVER_STATE=state,DRIVER_ERROR=str(error)))
                with self.subTest(argument=argument,state=state,error=error):
                    self.assertEqual(result.returncode,0,result.stderr)
                    self.assertEqual('resume:-CONT 100' in result.stdout,want)
                    self.assertEqual('driver-ok' in result.stdout,want)
                    self.assertEqual('configure:debug.sce_xlate.translator='+replacement+'\n' in result.stderr,state=='T')
            cell=next(c for c in fixtures.CELLS if c.arguments==(argument,))
            self.assertFalse(cell.external)
        h=header()
        cmd=obs.command('xlate_fork_exec','block',h,('postcommit',))
        self.assertIn(hashlib.sha256(fixtures.INVALID_CONTENT).hexdigest(),cmd)

    def test_resource_measurements_are_not_positive_minima(self):
        r=Replay(); r.add('root'); r.add('death',dict(status=1))
        r.s.update(samples=1,rss_kib=0,threads=0,fds=0)
        obs.Capture(r.dump(),r.expected())
        for field in ('samples','reaped'):
            bad=copy.deepcopy(r); bad.s[field]=0
            with self.assertRaisesRegex(obs.EvidenceError,'missing resource accounting'):
                obs.Capture(bad.dump(),bad.expected())

    def test_guest_failure_is_distinct_from_native_capture_cleanup(self):
        for field,value,reason in (('guest',11,'guest wait status 11'),
                                  ('guest',256,'guest wait status 256'),
                                  ('guest',512,'guest wait status 512'),
                                  ('tracer',137,'tracer failure 137'),
                                  ('cleanup',1,'cleanup failure 1'),
                                  ('watchdog',1,'watchdog failure 1'),
                                  ('descendants',1,'descendants failure 1'),
                                  ('forced',1,'forced failure 1')):
            r=Replay();r.add('root');r.add('death',dict(status=1));r.s[field]=value
            with self.subTest(field=field,value=value):
                self.assertEqual(obs.verdict(r.dump(),r.h['image'],r.expected())[1], 'M3t-3 FAIL: '+reason)
    def test_sampler_rejects_freebsd_single_column_and_missing_target(self):
        import os
        for rows in ('100\\n101\\n', '999 1 100 3\\n'):
            with self.subTest(rows=rows), tempfile.TemporaryDirectory() as tmp:
                shell=(HERE/'m3t3/run.sh').read_text()+r'''
m3_dir=$TEST_ROOT; m3_pid=100; m3_runner=90; calls=0
kill() { calls=$((calls+1)); [ "$calls" -eq 1 ]; }
ps() { printf "$TEST_ROWS"; }
sleep() { :; }
m3_sample
test ! -f "$m3_dir/resources"
'''
                result=subprocess.run(['sh'],input=shell,text=True,capture_output=True,timeout=5,
                                      env=dict(os.environ,TEST_ROOT=tmp,TEST_ROWS=rows))
                self.assertEqual(result.returncode,0,result.stderr)

    def test_resource_verdict_requires_each_invalid_flag_assertion(self):
        r=Replay(); r.h.update(image='xlate_fork_resources',tier='native')
        r.add('root'); r.add('death',dict(status=1))
        cells=[c.name for c in fixtures.CELLS if c.image==r.h['image'] and not c.arguments]
        def output(omit=None):
            return ''.join(f'M3T3 1 fixture {c} {p}\n' for c in cells for p in ('begin','pass')
                           if (c,p)!=omit).encode().hex()
        r.s['stdout']=output()
        self.assertTrue(obs.verdict(r.dump(),r.h['image'],r.expected())[0])
        for flags in ('0','10','20','1014','4010'):
            r.s['stdout']=output(('rfork-invalid-'+flags,'pass'))
            self.assertIn('missing fixture assertions',obs.verdict(r.dump(),r.h['image'],r.expected())[1])

    def test_parent632_snapshot_and_generation_mutations(self):
        r=Replay(); r.add('root')
        a=dict(request=5,owner=1,target=8,generation=10)
        r.add('hold-admit',a.copy())
        r.add('held',dict(a,blob='00'*1280))
        r.add('held',dict(a,blob='00'*1280))
        r.add('death',dict(status=1))
        obs.Capture(r.dump(),r.expected())
        for key,value in (('blob','01'*1280),('generation',11),('owner',2)):
            with self.subTest(key=key):
                bad=copy.deepcopy(r); bad.events[3]['d'][key]=value
                with self.assertRaises(obs.EvidenceError): obs.Capture(bad.dump(),bad.expected())

    def test_native_reaper_production_adapter_owns_timeout_and_orphans(self):
        source=(HERE/'images/m3t3_reaper.c').read_text().replace('#include "sce_test.h"','')
        source=source.replace('int main(long *ap)','int fixture_main(long *ap)')
        host_program(r'''
#include <assert.h>
#include <string.h>
#include <stdlib.h>
typedef unsigned long u64; typedef long i64;
static i64 sc6(i64,i64,i64,i64,i64,i64,i64,int *);
static void out(const char *);
''' + source + r'''
static int mode,acquired,killed,waits,status_calls,ticks;
static u64 clock_ns;
static char output[256];
static void out(const char *s) { strcat(output,s); }
static i64 sc6(i64 nr,i64 a,i64 b,i64 c,i64 d,i64 e,i64 g,int *f) {
    (void)a;(void)e;(void)g; *f=0;
    if(nr==232) {
        assert(a==4); i64 *ts=(void *)b;
        if(mode==4 && acquired) { *f=1; return 5; }
        ts[0]=clock_ns/1000000000; ts[1]=clock_ns%1000000000; return 0;
    }
    if(nr==544) {
        if(c==2) { acquired=1; return 0; }
        assert(acquired);
        if(c==4) {
            struct reap_status *s=(void *)d;
            s->descendants=mode && !killed ? (mode==2 ? 33 : 2) : (mode==5 ? 1 : 0);
            status_calls++; return 0;
        }
        assert(c==6 && mode);
        struct reap_kill *k=(void *)d;
        assert(k->sig==9 && !k->flags); k->killed=2; killed++; return 0;
    }
    if(nr==2) { assert(acquired); return 100; }
    if(nr==5) { if(mode!=3) { *f=1; return 2; } return 3; }
    if(nr==6)return 0;
    if(nr==240) { ticks++; clock_ns+=100000000UL; return 0; }
    if(nr==7) {
        assert(d); ((struct native_rusage *)d)->maxrss=123;
        waits++;
        if(mode==0 && waits==1) { *(int *)b=23<<8; return 100; }
        if(killed && waits<15) { *(int *)b=9; return waits==1 ? 100 : 101; }
        return 0;
    }
    if(nr==4) { strncat(output,(void *)b,(size_t)c); return c; }
    assert(0); return -1;
}
int main(void) {
    long ap[]={5,(long)"reaper",(long)"/tmp/private",(long)"1",(long)"32",(long)"fixture",0,0};
    assert(fixture_main(ap)); assert(acquired && !killed && status_calls>=2);
    assert(strstr(output,"M3T3-REAPER 5888 0 0 0 1 0 0 123 "));
    for(mode=1;mode<=5;mode++) {
        acquired=killed=waits=ticks=status_calls=0; clock_ns=0; output[0]=0;
        assert(fixture_main(ap)); assert(killed==1 && ticks<=61 && status_calls>=2);
        char *tail=mode==1 ? " 1 2 " : mode==2 ? " 2 33 " : mode==3 ? " 3 2 " : mode==4 ? " 4 0 " : " 1 2 ";
        assert(strstr(output,tail));
        if(mode==1)assert(ticks==10); /* wall time, independent of poll count */
    }
    acquired=0; ap[3]=(long)"181"; assert(fixture_main(ap)==2 && !acquired);
    ap[3]=(long)"1"; ap[4]=(long)"33"; assert(fixture_main(ap)==2 && !acquired);
    return 0;
}
''')

    def test_run_group_selects_core_without_public_prerequisites_and_keeps_private_transport(self):
        import run
        plan=run.make_plan({'title':{'staged':False}}, {'m3t3'})
        self.assertEqual(run.select_groups(['m3t3'],plan,[]),{'setup','m3t3'})
        self.assertFalse(run.xlate_private_output(str(HERE),{'m3t3'}))
        self.assertFalse(run.title_required_missing({'title':{'staged':False}},{'m3t3'},'1'))
        source=Path(run.__file__).read_text()
        self.assertLess(source.index("images = ('xlate_fork_exact'"),source.index("if r.group(\"m3t2\")"))
        cmd=obs.command('xlate_fork_resources','interpreter',header(),('busy',))
        self.assertIn('busy',cmd)
        self.assertNotIn('pid::: ',cmd)


if __name__ == '__main__': unittest.main()
