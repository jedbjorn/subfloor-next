"""Portable checks for scripts/mac-bench. Run with python3 tests/mac_bench.py."""
from pathlib import Path
import json
import runpy
import tempfile
import unittest
from unittest.mock import patch

bench = runpy.run_path("scripts/mac-bench")


class Bench(unittest.TestCase):
    def test_setup_preserves_profiles_and_refreshes_tools(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            profile = home / ".zshenv"
            profile.write_text("export EXISTING=1")
            for version in ("old", "new"):
                bench["setup"](home, home / version, home / "rust tools")
            state = home / ".config/subfloor-next"
            self.assertEqual((state / "bench-bin/python3").resolve(), home / "new")
            self.assertIn("'"+str(home / "rust tools")+"'", (state / "bench-path.zsh").read_text())
            self.assertTrue(profile.read_text().startswith("export EXISTING=1\n"))
            for name in (".zprofile", ".zshenv"):
                self.assertEqual((home / name).read_text().count(bench["SOURCE"]), 1)

    def test_linked_profile_is_left_alone(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            (home / ".zprofile").symlink_to(home / "other")
            with self.assertRaises(ValueError):
                bench["setup"](home, home / "python", home / "rust")
            self.assertFalse((home / "other").exists())
            self.assertFalse((home / ".zshenv").exists())

    def test_smoke_checks_each_guest_and_keeps_physical_checks_unprivileged(self):
        import subprocess
        original = subprocess.check_output
        for vm in (True, False):
            projects = set()

            def run(cmd, **kwargs):
                if cmd[0] == "git":
                    return original(cmd, **kwargs)
                header, payload = kwargs["input"].split(b"\n", 1)
                request = json.loads(header)
                self.assertEqual(len(payload), request["bytes"])
                self.assertEqual("sudo -kn /usr/bin/id -u" in request["script"], vm)
                label = "second" if projects else "first"
                projects.add(request["project"])
                scratch = bench["STATE"] / "drive-workspaces" / request["run"]
                return json.dumps(dict(passed=True, run=request["run"], log=f"{label}\n{scratch}"))

            with patch("subprocess.check_output", run):
                bench["smoke"]("bench", vm)
            self.assertEqual(len(projects), 2)

    def test_busy_or_failed_probe_cannot_pass(self):
        for busy, passed in [(True, True), (False, False)]:
            def answer(cmd, input, **options):
                return json.dumps(dict(machine="bench", platform="macos", ready=True,
                                       busy=busy, passed=passed, run=json.loads(input)["run"]))
            with patch("subprocess.check_output", answer), self.assertRaises(ValueError):
                bench["probe"]("bench", "macos")


if __name__ == "__main__":
    unittest.main()
