"""Fault-path mutation checks; synthetic evidence, never live acceptance."""
import unittest
from fault_paths import validate_path


class FaultPaths(unittest.TestCase):
    def test_tiers_helpers_and_exact_sites_are_independent(self):
        pc = 0x140000000
        cases = [
            ((1, 0, 0, pc, 0, 0, 'interpreter', 'load'), True),
            ((2, 0x70001000, 0, pc, pc, 1, 'block', 'split-store'), True),
            ((3, 0x70001000, pc, pc, pc, 8, 'region', 'retry'), True),
            ((4 | 1 << 8 | 2 << 16, 0x70001000, 0, pc, 0, 0, 'compiled-helper', 'x87-helper'), True),
            ((4 | 3 << 8 | 3 << 16, 0x70001000, pc, pc, 0, 0, 'region', 'rep-progress'), True),
            ((5, 0, pc+4096, pc+4095, 0, 0, 'lifter-fetch', 'fetch-straddle'), True),
        ]
        for args, expected in cases:
            self.assertEqual(validate_path(*args, expected_entry=pc), expected)
        args = list(cases[1][0])
        for index, value in ((0, 0), (0, 1), (0, 2 | 1 << 8), (1, 0),
                             (2, pc), (3, 0), (4, pc+1), (5, 0), (5, 65),
                             (1, -1), (1, 2**64), (6, 'region'), (6, 'chain')):
            bad = args.copy(); bad[index] = value
            self.assertFalse(validate_path(*bad), bad)
        helper = list(cases[3][0])
        for descriptor in (4 | 3 << 8 | 2 << 16, 4 | 1 << 8 | 1 << 16):
            helper[0] = descriptor
            self.assertFalse(validate_path(*helper))
        region = list(cases[2][0]); region[2] = 0xdeadbeef
        self.assertFalse(validate_path(*region, expected_entry=pc))
        region[2] = 0
        self.assertFalse(validate_path(*region))

    def test_u5_fetch_and_plain_interpreter_reject_wrong_paths(self):
        for kind, host, entry in [(1,0,0), (2,0x70001000,0), (3,0x70001000,0x140000000)]:
            self.assertFalse(validate_path(kind, host, entry, 0x140000fff, 0, 0,
                                          'interpreter' if kind == 1 else 'block' if kind == 2 else 'region',
                                          'fetch-straddle', expected_entry=0x140000000))
        self.assertFalse(validate_path(4 | 3 << 8 | 1 << 16, 0, 0, 0x140000000,
                                       0, 0, 'interpreter', 'load'))

    def test_checked_compiled_exit_has_identity_without_inventing_a_transfer(self):
        args = (2, 0x70001000, 0, 0x140000000, 0, 0, 'block')
        self.assertTrue(validate_path(*args))
        self.assertTrue(validate_path(*args, 'checked-null'))
        self.assertFalse(validate_path(*args, 'load'))
        for tier in ('interpreter', 'block', 'region', 'compiled-helper', 'lifter-fetch'):
            self.assertTrue(validate_path(5, 0, 0x140001000, 0x140000fff, 0, 0,
                                         tier, 'fetch-straddle'))
            self.assertFalse(validate_path(5, 0, 0x140001000, 0x140000ffe, 0, 0,
                                          tier, 'fetch-straddle'))
