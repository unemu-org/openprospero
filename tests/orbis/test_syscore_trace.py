"""Full S24 composition regressions, including hosts without guest DTrace/CTF."""
from pathlib import Path
import unittest
from unittest.mock import patch

import evf_trace
import exec_snapshot
import gpu_ipc_trace
import pad_trace
import syscore_trace


class FullTrace(unittest.TestCase):
    def test_dev_title_observers_use_ctf_for_module_placement(self):
        for name in ('dev_title_launch.d', 'dev_title_quiet.d'):
            with self.subTest(name=name):
                script = (syscore_trace.HERE / name).read_text()
                self.assertIn('this->obj = (struct sce_obj *)*(uintptr_t *)self->objp;', script)
                for field in ('handle', 'path', 'base', 'map_start', 'map_end'):
                    self.assertIn('this->obj->' + field, script)
                self.assertNotIn('this->obj +', script)
                self.assertNotIn('struct sce_obj (sce_dynlib.h) without CTF', script)
                self.assertEqual(syscore_trace.pointer_type_errors(script), [])

    def test_thread_context_records_entry_return_and_caller_target_identity(self):
        script = syscore_trace.compose(False, False)
        for name in ("suspend", "resume", "get"):
            self.assertEqual(script.count(f'probefunc == "orbis_thr_{name}_ucontext"'),
                             4 if name == "get" else 2)
        self.assertIn('thread-context enter %s caller %d target %d', script)
        self.assertIn('thread-context return %s caller %d target %d result %d errno %d', script)

    def test_production_composition_and_pointer_types_all_modes(self):
        guest = (syscore_trace.HERE / 'syscore_guest.sh').read_text()
        base = guest.split("cat > $R/trace.d <<'EOF'\n", 1)[1].split('\nEOF\n', 1)[0] + '\n'
        for payload in (False, True):
            for snapshot in (False, True):
                with self.subTest(payload=payload, snapshot=snapshot):
                    script = syscore_trace.compose(payload, snapshot)
                    expected = (base + evf_trace.script() +
                                (exec_snapshot.script() if snapshot else '') +
                                gpu_ipc_trace.GPU + gpu_ipc_trace.CAPTURE + pad_trace.script() +
                                (gpu_ipc_trace.payload_script() if payload else ''))
                    self.assertEqual(script, expected)
                    self.assertEqual(syscore_trace.pointer_type_errors(script), [])
                    admitted = syscore_trace.compose(payload, snapshot, admission_tails=True)
                    self.assertIn(gpu_ipc_trace.ADMISSION, admitted)
                    self.assertEqual(syscore_trace.pointer_type_errors(admitted), [])

    def test_r85_conflict_detected_only_when_fragments_are_composed(self):
        # The old focused script had no IPMI clause: it missed this collision.
        broken = 'fbt::kqueue_register:entry { this->k = (struct kevent *)arg1; }\n'
        self.assertEqual(syscore_trace.pointer_type_errors(broken), [])
        with patch.object(gpu_ipc_trace, 'CAPTURE', broken):
            # The bounded pad observer replaces the old raw IPMI clause;
            # retain its historical type here as the regression fixture.
            legacy = 'sce:::ipmi-diag { this->k = (uint64_t *)arg5; }\n'
            errors = syscore_trace.pointer_type_errors(legacy + syscore_trace.compose())
        self.assertEqual(len(errors), 1)
        self.assertIn('this->k: uint64_t *', errors[0])
        self.assertIn('= struct kevent *', errors[0])

    def test_lint_struct_types_comments_strings_resets_and_scopes(self):
        script = '''BEGIN {
 this->p = (struct socket *)arg0;
 this->p = 0;
 self->p = (struct kevent *)arg1;
 /* this->p = (struct fake *)arg0; */
 printf("this->p = (struct fake *)arg0;");
}
fbt:::entry { this->p = (struct uio *)arg2; }
'''
        errors = syscore_trace.pointer_type_errors(script)
        self.assertEqual(len(errors), 1)
        self.assertIn('line 8: this->p: struct socket * (line 2) = struct uio *', errors[0])

    def test_focused_vm_compiles_full_variants_before_running_fixtures(self):
        import gpu_capture_probe as probe
        self.assertIn('for script in trace-no-gnm.d trace.d trace-snapshot.d', probe.GUEST)
        self.assertLess(probe.GUEST.index('dtrace -e -Z -s'),
                        probe.GUEST.index('jexec sony /tmp/capture-probe/GnmCompositor'))
        source = Path(probe.__file__).read_text()
        self.assertIn('admission_tails=admission)', source)
        self.assertIn("'trace-admission.d'", source)


if __name__ == '__main__':
    unittest.main()
