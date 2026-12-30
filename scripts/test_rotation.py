"""Offline tests for the ten-case limit. No inference or network access."""
import subprocess
import sys
import unittest
from pathlib import Path

from rotation import release_cases


class RotationTests(unittest.TestCase):
    def test_dispatch_deadline(self):
        from rotation import prompt_tool_started
        for invalid in [None, True, -1, 2000, 3000, "100", 0.5]:
            self.assertFalse(prompt_tool_started(invalid))
        self.assertTrue(prompt_tool_started(1999))

    def test_stable_ten_case_groups(self):
        cases = list(range(50))
        groups = [release_cases(cases, f"0.1.{v}") for v in range(222, 232)]
        self.assertEqual(groups[:5], groups[5:])
        self.assertTrue(all(len(group) == 10 for group in groups))
        self.assertEqual(sorted(sum(groups[:5], [])), cases)

    def test_tool_fixture_count(self):
        import tempfile
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as temp:
            binary = Path(temp) / "0.1.222" / "hanasand-linux-arm64"
            binary.parent.mkdir()
            binary.touch()
            with patch.object(sys, "argv", ["inference.py", str(binary)]):
                import inference
                selected = release_cases(inference.cases, "0.1.222")
                self.assertEqual(len(selected), 10)
                for patch in range(222,232):
                    group = release_cases(inference.cases,f"0.1.{patch}")
                    self.assertEqual(sum(k.startswith("live_status_") for k in group),1)
                    self.assertEqual(sum(k.startswith("read_") for k in group),1)
                self.assertIn("live_status_1", selected)
                self.assertIn("read_1", selected)
                self.assertEqual(inference.cases["live_status_1"][0], "hvordan går det med inspur")

    def test_verified_compact_rotation(self):
        from unittest.mock import patch
        import tempfile
        with tempfile.TemporaryDirectory() as temp:
            binary=Path(temp)/"0.1.233"/"hanasand"
            binary.parent.mkdir()
            binary.touch()
            with patch.object(sys, "argv", ["inference.py", str(binary)]):
                import inference
        for n in range(232,267):
            v=f"0.1.{n}"
            self.assertTrue(inference.dialogue_release(v))
            if n>=262:
                prior, question, _ = inference.conversations(v)[f"live_status_{(n-116)%5}"]
                self.assertIn("OVH",prior[-1][0])
                self.assertNotIn("OVH",question)
                self.assertIn("Inspur",question)
            group=release_cases(inference.conversations(v), v)
            self.assertEqual(sum(name.startswith("q4_") for name in group),int(234<=n<=236 or 247<=n<=250 or 253<=n<=255))
            self.assertEqual(sum(name.startswith("tiny_") for name in group),int(n>=252))
            for kind in ["explain_", "live_status_", "read_"]:
                self.assertEqual(sum(name.startswith(kind) for name in group),1)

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
