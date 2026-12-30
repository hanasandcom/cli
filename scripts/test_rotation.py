"""Offline tests for the ten-case limit. No inference or network access."""
import subprocess
import sys
import unittest
from pathlib import Path

from rotation import release_cases


class RotationTests(unittest.TestCase):
    def test_stable_ten_case_groups(self):
        cases = list(range(50))
        groups = [release_cases(cases, f"0.1.{v}") for v in range(212, 222)]
        self.assertEqual(groups[:5], groups[5:])
        self.assertTrue(all(len(group) == 10 for group in groups))
        self.assertEqual(sorted(sum(groups[:5], [])), cases)

    def test_all_rejected_before_reading_binary(self):
        result = subprocess.run(
            [sys.executable, "-B", str(Path(__file__).with_name("reliability.py")),
             "nonexistent", "0.1.136", "--all"],
            capture_output=True, text=True, timeout=5,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("10-case release rotation", result.stderr)


if __name__ == "__main__":
    unittest.main()
