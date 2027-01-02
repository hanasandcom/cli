import unittest
from unittest.mock import patch

from completion import compare_cycles, load_cycle


def fixture(i):
    names = [f'{kind}_{i%5}' for kind in ('read','live_status','switch','reference','decision','confirmation')]
    names.extend(f'engineering_{i%5}_{n}' for n in range(4))
    return dict(suite='suite', version=str(i), sha256=str(i)), {
        name: dict(sha256=str(i), first_tool_ms=2000 if i==1 else 42,
                   passed=i!=1, false_success=False) for name in names}


@patch('completion.read', side_effect=fixture)
class Comparison(unittest.TestCase):
    def test_gains(self, _):
        result=compare_cycles(range(5),range(5,10))
        self.assertEqual(len(result['improved']),10)
        self.assertEqual(result['before']['within_two_seconds'],8)
        self.assertEqual(result['after']['passed']['engineering'],20)

    def test_rejects_mixed_or_reused_evidence(self, _):
        for versions in (range(4),[1,2,3,4,6]):
            with self.assertRaises(ValueError):
                load_cycle(versions)
        with self.assertRaises(ValueError):
            compare_cycles(range(5),range(5))


if __name__=='__main__':
    unittest.main()
