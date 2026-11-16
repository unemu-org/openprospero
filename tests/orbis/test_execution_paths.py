"""Mutations of execution evidence: these synthetic rows never count as VM runs."""
import unittest
from execution_paths import validate_execution
import xlate_trace as xl


class ExecutionPaths(unittest.TestCase):
    def valid(self, path, tier='block', **kw):
        return validate_execution(*path, tier, entries={0x1000}, boundaries={0x1000},
                                  units=[(0x1000, 0x70000000, 4096)], **kw)

    def test_chain_requires_a_resolved_link_including_self_link(self):
        path = [2, 0x70000000, 0, 0x1000, 0, 0, 1, 0]
        self.assertTrue(self.valid(path, 'chain'))
        path[6] = 0
        self.assertFalse(self.valid(path, 'chain'))
        self.assertTrue(self.valid(path))
        for index, value in [(0,1),(1,0),(1,0x70010000),(2,0xdeadbeef),
                              (3,0x1001),(4,0x1001),(5,65),(6,2),(7,0x1001)]:
            bad=path.copy(); bad[index]=value
            self.assertFalse(self.valid(bad),bad)

    def test_region_requires_the_forced_entry_and_authored_unit(self):
        path=[3,0x70000000,0x1000,0x1000,0,0,0,0]
        self.assertTrue(self.valid(path,'region'))
        path[2]=0xdeadbeef
        self.assertFalse(self.valid(path,'region'))
        helper=[4 | 3 << 8 | 3 << 16,0x70000000,0x1000,0x1000,0,0,0,0]
        self.assertTrue(self.valid(helper,'region',rep=True,rcx=512,count=1024))
        helper[2]=0xdeadbeef
        self.assertFalse(self.valid(helper,'region',rep=True,rcx=512,count=1024))

    def test_region_preheader_entry_is_distinct_from_resume_boundaries(self):
        path = [3, 0x70000000, 0x1000, 0x1010, 0, 0, 0, 0]
        def valid(row, entries={0x1000, 0x1010}):
            return validate_execution(*row, 'region', entries=entries,
                boundaries={0x1010}, units=[(0x1000, 0x70000000, 4096)])
        self.assertTrue(valid(path))
        self.assertFalse(valid(path, entries={0x1010}))
        for field, value in [(1, 0x70001000), (2, 0x1001), (3, 0x1000), (7, 0x1001)]:
            bad = path.copy(); bad[field] = value
            self.assertFalse(valid(bad))

    def test_async_symbols_allow_only_the_named_preheader_as_an_extra_entry(self):
        image = 'xlate_sig_async'
        body = ''.join(f'XL-M3-SYMBOL {image} m3_spin_{c} {0x1010 + i * 16}\n'
                       for i, c in enumerate('abcdef'))
        entry = f'XL-M3-SYMBOL {image} m3_async_spin 4096\n'
        boundaries = xl._m3_async_boundaries(body + entry, image)
        self.assertNotIn(0x1000, boundaries)
        self.assertEqual(xl._m3_async_entries(body + entry, image, boundaries),
                         boundaries | {0x1000})
        for bad in (body + entry * 2, body + entry.replace(image, image + '_public'),
                    body + entry.replace('4096', '4112'),
                    body + entry.replace('4096', '8192'),
                    body + entry.replace('m3_async_spin', 'unrelated_entry')):
            with self.subTest(body=bad), self.assertRaises(ValueError):
                xl._m3_async_boundaries(bad, image)

    def test_rep_is_only_a_string_helper_with_partial_rcx_and_authored_caller(self):
        path=[4 | 3 << 8 | 2 << 16,0x70000000,0,0x1000,0,0,0,0]
        self.assertTrue(self.valid(path,'helper',rep=True,rcx=512,count=1024))
        for rcx in (0,1024,1025):
            self.assertFalse(self.valid(path,'helper',rep=True,rcx=rcx,count=1024))
        for descriptor in (2,4 | 1 << 8 | 2 << 16,4 | 3 << 8 | 1 << 16):
            bad=path.copy(); bad[0]=descriptor
            self.assertFalse(self.valid(bad,'helper',rep=True,rcx=512,count=1024))
        self.assertFalse(self.valid(path))  # plain non-REP cell rejects helpers

    def test_returned_x87_requires_following_compiled_boundary(self):
        path=[2,0x70000000,0,0x1000,0,0,0,0]
        self.assertTrue(self.valid(path))
        path[0]=4 | 1 << 8 | 2 << 16
        self.assertFalse(self.valid(path))
        self.assertFalse(self.valid([0,0,0,0x1000,0,0,0,0]))
