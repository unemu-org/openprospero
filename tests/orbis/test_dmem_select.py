"""Selected-unit transport, failure cleanup, and per-invocation guest oracles."""
from pathlib import Path
import os
import shlex
import shutil
import subprocess
import tempfile
import unittest

import build
import dmem_guest
import run


class MemoryFixtures(unittest.TestCase):
    def test_selected_unit_capacity_and_failure_cleanup(self):
        source = r'''
#include <assert.h>
#include <string.h>
#define SCE_TEST_H
typedef unsigned long u64;
typedef long i64;
#define ENOSYS 78
static i64 selected, capacity;
static int query_error, open_error, size_error, opens, sizes, closes;
static i64 sc6(i64 nr,i64 a,i64 b,i64 c,i64 d,i64 e,i64 g,int *f) {
    (void)d;(void)e;(void)g;
    *f=0;
    if(nr==586) { assert(a==-1);*f=query_error;return selected; }
    if(nr==5) {
        char path[]="/dev/dmem0";path[9]+=selected;
        assert(!strcmp((const char *)a,path)&&b==2);
        opens++;*f=open_error;return open_error?13:7;
    }
    if(nr==54) {
        assert(a==7&&b==0x4008800aUL);sizes++;*f=size_error;
        if(!size_error) *(u64 *)c=capacity;
        return size_error?1:0;
    }
    assert(nr==6&&a==7);closes++;return 0;
}
#include "memory_expect.h"
int main(void) {
    struct dmem_selection s;
    int f;
    for(selected=0;selected<3;selected++) {
        capacity=selected==1?0x120000000UL:0x30000000UL;
        assert(dmem_select(&s,&f)==7&&!f&&s.unit==selected&&s.capacity==(u64)capacity);
    }
    selected=2;capacity=0;
    assert(dmem_select(&s,&f)==7&&!f&&s.capacity==0);
    opens=sizes=closes=0;
    selected=3;assert(dmem_select(&s,&f)==-1&&f&&opens==0);
    selected=-1;assert(dmem_select(&s,&f)==-1&&f&&opens==0);
    selected=0x100000001UL;assert(dmem_select(&s,&f)==-1&&f&&opens==0);
    selected=1;query_error=1;assert(dmem_select(&s,&f)==-1&&f&&opens==0);
    query_error=0;open_error=1;
    assert(dmem_select(&s,&f)==-1&&f&&opens==1&&sizes==0&&closes==0);
    open_error=0;size_error=1;
    assert(dmem_select(&s,&f)==-1&&f&&sizes==1&&closes==1);
    /* Evolving the oracle rows must not require changing this transport. */
    selected=memory_expected[MEMORY_TITLE].unit;assert(memory_profile_matches(MEMORY_TITLE));
    selected=memory_expected[MEMORY_SYSTEM].unit;assert(memory_profile_matches(MEMORY_SYSTEM));
    assert(memory_expected[MEMORY_SYSTEM].capacity[0]==0x30000000UL);
    assert(memory_expected[MEMORY_SYSTEM].flexible_total==0x30000000UL);
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix='dmem-select-') as tmp:
            src, exe = Path(tmp, 'test.c'), Path(tmp, 'test')
            src.write_text(source)
            subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-std=c11',
                            '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                            '-I', build.IMAGES, str(src), '-o', str(exe)], check=True)
            subprocess.run([str(exe)], check=True, timeout=10)

    def test_cross_profile_runner_requires_each_complete_transcript(self):
        image = Path(build.IMAGES, 'dmem_share.c')
        names = run.contracts.check_names(str(image), image.read_text())
        complete = ''.join('ok   ' + name + '\n' for name in sorted(names)) + 'dmem-share-rc=0\n'

        class Recorder:
            def __init__(self, bad=None, transcript=''):
                self.commands, self.results = [], []
                self.bad, self.transcript = bad, transcript

            def sh(self, command, **kwargs):
                self.commands.append(command)
                return self.transcript if len(self.commands) == self.bad else complete

            def image(self, *args): pass
            def check(self, name, ok, detail): self.results.append(ok)

        good = Recorder()
        run.check_dmem_share(good)
        self.assertEqual(good.results, [True, True, True])
        self.assertIn('"$s" system', good.commands[1])
        self.assertIn('/root/orbis/dmem_share title-system', good.commands[2])
        for command in good.commands:
            subprocess.run(['sh', '-n'], input=command, text=True, check=True)
        for mode in range(1, 4):
            for bad in ('', complete.replace('rc=0', 'rc=124'), complete + 'FAIL late\n',
                        *(complete.replace('ok   ' + name + '\n', '') for name in names)):
                recorder = Recorder(mode, bad)
                run.check_dmem_share(recorder)
                self.assertFalse(recorder.results[mode-1])

    def test_staging_refuses_regular_files_and_dangling_symlinks(self):
        for image in ('dmem', 'dmem_share'):
            for mode in ('system', 'title-system'):
                command = dmem_guest.staged_command('jail', image, mode, 'fixture-rc')
                script = shlex.split(command)[-1]
                subprocess.run(['sh', '-n'], input=script, text=True, check=True)
                with tempfile.TemporaryDirectory(prefix='dmem-staging-') as tmp:
                    target = Path(tmp, 'occupied')
                    script = script.replace('/system/sys/SceSysCore.elf', str(target))
                    for symlink in (False, True):
                        if symlink:
                            target.unlink()
                            target.symlink_to(Path(tmp, 'missing'))
                        else:
                            target.write_text('existing fixture')
                        result = subprocess.run(['sh', '-c', script], capture_output=True, text=True)
                        self.assertEqual(result.returncode, 1)
                        self.assertIn('FAIL-dmem-fixture-path-exists', result.stdout)
                        self.assertTrue(target.is_symlink() if symlink else target.is_file())


if __name__ == '__main__':
    unittest.main()
