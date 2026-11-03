"""Check the export bound offline; no backend, build or VM is started."""
import contextlib
import io
import unittest

from run_nodraw import validate_budget_wire


class BudgetWire(unittest.TestCase):
    def test_reservations_and_fragmentation_allowance(self):
        for frames in (1, 640, 4096):
            with self.subTest(frames=frames), contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(validate_budget_wire(
                    f'BUDGET-WIRE maps {frames} submits 1\n'), frames)
                self.assertIn(f'MAP frames={frames}', output.getvalue())

    def test_pagewise_regression_and_incomplete_observation_fail(self):
        for text in (
            'BUDGET-WIRE maps 327680 submits 1\n',
            'BUDGET-WIRE maps 4097 submits 1\n',
            'BUDGET-WIRE maps 0 submits 1\n',
            'BUDGET-WIRE maps 640 submits 0\n',
            'BUDGET-WIRE maps 640 submits 2\n',
            '',
            'BUDGET-WIRE maps 640 submits 1\n' * 2,
            'BUDGET-WIRE maps 640 submits 1\ndtrace: 1 drop on CPU 0\n',
            'BUDGET-WIRE maps 640 submits 1\ndtrace: error on enabled probe\n',
        ):
            with self.subTest(text=text), self.assertRaises(RuntimeError):
                validate_budget_wire(text)


if __name__ == '__main__':
    unittest.main()
