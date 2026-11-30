import copy
import json
from pathlib import Path
import tempfile
import unittest

from tools import route_tapes as rt


FIXTURES = Path(__file__).resolve().parents[1] / 'tools/fixtures/route-tapes'


class TapeTest(unittest.TestCase):
    def setUp(self):
        self.path = FIXTURES / 'mixed-levels.jsonl'
        self.tape = rt.read_tape(self.path)

    def invalid(self, mutate, message):
        tape = copy.deepcopy(self.tape)
        mutate(tape)
        with tempfile.TemporaryDirectory() as directory:
            fixture = Path(directory) / 'fixture.jsonl'
            fixture.write_text('\n'.join(map(json.dumps, [tape.header, *tape.rows])))
            with self.assertRaisesRegex(ValueError, message):
                rt.read_tape(fixture)

    def test_checked_in_tapes(self):
        self.assertEqual(len(self.tape.header['players']), 50)
        end = rt.read_tape(FIXTURES / 'end-arrival.jsonl')
        self.assertEqual(len(end.rows), 1)

    def test_invalid_rows(self):
        for key, value, message in [
            ('tick', self.tape.header['final'] + 1, 'out-of-window'),
            ('op', 'invalid', 'unknown operation'),
            ('label', self.tape.rows[0]['label'], 'duplicate'),
            ('actor', '@a', 'ambiguous target'),
            ('barrier', {}, 'expected fields'),
        ]:
            with self.subTest(key=key):
                self.invalid(lambda tape: tape.rows[1].update({key: value}), message)

    def test_reversed_rows(self):
        self.invalid(lambda tape: tape.rows.reverse(), 'reversed')

    def test_ambiguous_occurrence(self):
        self.invalid(lambda tape: tape.header['players'].append(tape.header['players'][0]), 'ambiguous')

    def test_controls_leave_positive_expectations(self):
        for control in ['zero', 'suppress', 'repeat-input', 'skip-transfer']:
            self.assertEqual(rt.variant(self.tape, control).header['expected'], self.tape.header['expected'])
        self.assertEqual(rt.variant(self.tape, 'frozen').header['final'], self.tape.header['final'] + 5)


class LedgerTest(unittest.TestCase):
    def setUp(self):
        self.row = {'op': 'switch', 'tick': 1, 'label': 'one', 'actor': 'Actor', 'occurrence': 1}
        self.expected = {'switch': dict(issued=1, admitted=1, completed=1, refused=0)}
        self.ledger = rt.Ledger(self.expected)

    def test_exact_and_repeated(self):
        self.ledger.issue(self.row)
        self.ledger.record('one', 'admitted', 1)
        self.ledger.record('one', 'completed', 2)
        self.ledger.finish()
        with self.assertRaisesRegex(ValueError, 'repeated'):
            self.ledger.issue(self.row)
        with self.assertRaisesRegex(ValueError, 'invalid completed'):
            self.ledger.record('one', 'completed', 2)

    def test_pending_zero_and_refused(self):
        with self.assertRaisesRegex(ValueError, 'wrong counts'):
            self.ledger.finish()
        self.ledger.issue(self.row)
        with self.assertRaisesRegex(ValueError, 'pending'):
            self.ledger.finish()
        with self.assertRaisesRegex(ValueError, 'invalid completed'):
            self.ledger.record('one', 'completed', 1)
        self.ledger.record('one', 'refused', 'fixture rejection')
        with self.assertRaisesRegex(ValueError, 'wrong counts'):
            self.ledger.finish()


if __name__ == '__main__':
    unittest.main()
