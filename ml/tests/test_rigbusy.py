"""laptrace_ml/rigbusy.py: the game from process names, never arguments (#202).

Run from ml/:  python -m unittest tests.test_rigbusy -v
"""

import tempfile
import unittest
from pathlib import Path

from laptrace_ml.rigbusy import game_of_name, running


def proc(root: Path, pid: int, comm: str, argv0: str):
    d = root / str(pid)
    d.mkdir()
    (d / "comm").write_text(comm + "\n")
    (d / "cmdline").write_bytes(argv0.encode() + b"\0-x\0")


class RigBusy(unittest.TestCase):
    def test_names(self):
        self.assertEqual(game_of_name("AssettoCorsaEVO"), "evo")  # comm, cut to 15
        self.assertEqual(game_of_name("Z:\\EVO\\AssettoCorsaEVO.exe"), "evo")
        self.assertEqual(game_of_name("AC2-Win64-Shipp"), "acc")
        self.assertEqual(game_of_name("acs.exe"), "ac")
        self.assertEqual(game_of_name("acr.exe"), "rally")
        for n in ("bash", "pgrep", "ssh", "laptrace-bridge.exe", "acs.exe.bak", ""):
            self.assertIsNone(game_of_name(n), n)

    def test_a_shell_naming_the_game_is_not_the_game(self):
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            proc(root, 10, "bash", "bash")  # bash -c "pgrep -f AssettoCorsaEVO.exe"
            (root / "self").mkdir()
            self.assertIsNone(running(root))
            proc(root, 11, "acs.exe", "C:\\ac\\acs.exe")
            self.assertEqual(running(root), ("ac", 11))
            proc(root, 12, "AssettoCorsaEVO", "Z:\\EVO\\AssettoCorsaEVO.exe")
            self.assertEqual(running(root), ("evo", 12))


if __name__ == "__main__":
    unittest.main()
