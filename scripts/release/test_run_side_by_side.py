"""Exercise the release runner with short commands that fail on cue."""
from contextlib import redirect_stdout
from io import StringIO
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from run_side_by_side import ROOT, finish, run


FAKE = """
from pathlib import Path
import sys

marker = Path(sys.argv[1])
attempt = int(marker.read_text()) + 1 if marker.exists() else 1
marker.write_text(str(attempt))
print(f"{marker.name}: attempt {attempt}")
sys.exit(attempt <= int(sys.argv[2]))
"""


class RetryTest(unittest.TestCase):
    def setUp(self):
        target = ROOT / "target"
        target.mkdir(exist_ok=True)
        self.folder = Path(self.enterContext(TemporaryDirectory(dir=target)))
        self.logs = self.folder / "logs"

    def run_step(self, together, alone):
        def commands(group):
            return {name: [sys.executable, "-c", FAKE, str(self.folder / name), str(failures)]
                    for name, failures in group.items()}

        parallel, serial = commands(together), commands(alone)
        with redirect_stdout(output := StringIO()):
            failed = run(parallel, self.logs, 2) + run(serial, self.logs, 1)
            code = finish(failed, parallel | serial, self.logs)
        return code, output.getvalue()

    def test_no_session_bus_on_first_pass_or_retry(self):
        key = "DBUS_SESSION_BUS_ADDRESS"
        command = [sys.executable, "-c", f"import os; assert '{key}' not in os.environ"]
        with patch.dict(os.environ, {key: "unix:path=/run/user/fixture/bus"}):
            for env in (None, os.environ.copy()):
                tests = {"bus": command}
                self.assertEqual(run(tests, self.logs, 1, env), [])
                self.assertEqual(finish(["bus"], tests, self.logs, env), 0)
                self.assertIn(key, os.environ if env is None else env)

    def test_passes_without_a_retry(self):
        self.logs.mkdir()
        (self.logs / "ok.first.log").write_text("stale")
        code, output = self.run_step({"ok": 0}, {})
        self.assertEqual(code, 0)
        self.assertTrue(output.endswith("\n1 of 1 passed.\n"), output)
        self.assertEqual((self.folder / "ok").read_text(), "1")
        self.assertFalse((self.logs / "ok.first.log").exists())

    def test_recovered_failure_passes_the_step(self):
        code, output = self.run_step({"flaky": 1}, {"ok": 0})
        self.assertEqual(code, 0)
        self.assertTrue(output.endswith("\n2 of 2 passed. Passed on a second run: flaky.\n"), output)
        self.assertLess(output.index("ok     ok"), output.index("Running again"))
        self.assertEqual((self.folder / "ok").read_text(), "1")
        self.assertEqual((self.logs / "flaky.first.log").read_text(), "flaky: attempt 1\n")
        self.assertEqual((self.logs / "flaky.log").read_text(), "flaky: attempt 2\n")

    def test_failure_twice_shows_both_tails_and_fails_the_step(self):
        code, output = self.run_step({"flaky": 1}, {"broken": 2})
        self.assertEqual(code, 1)
        self.assertIn("Running again, one at a time: flaky, broken.", output)
        self.assertIn("broken.first.log\nbroken: attempt 1\n", output)
        self.assertIn("broken.log\nbroken: attempt 2\n", output)
        self.assertTrue(output.endswith("\n1 of 2 passed. Passed on a second run: flaky. Failed twice: broken.\n"), output)
        self.assertEqual((self.folder / "broken").read_text(), "2")

    def test_a_failure_says_why_while_others_run(self):
        with redirect_stdout(output := StringIO()):
            run({"broken": [sys.executable, "-c", "print('first cause'); raise SystemExit(3)"],
                 "slow": [sys.executable, "-c", "import time; time.sleep(1)"]}, self.logs, 2)
        said = output.getvalue()
        self.assertTrue(said.startswith("FAILED broken (0s), exit code 3\n"), said)
        self.assertLess(said.index("first cause"), said.index("ok     slow"))

    def test_many_failures_do_not_retry(self):
        together = {f"suite-{i}": 1 for i in range(5)}
        code, output = self.run_step(together, {"alone": 1})
        self.assertEqual(code, 1)
        self.assertIn("No second run: 6 failed on the first run (limit: 5).", output)
        self.assertIn("0 of 6 passed. Failed:", output)
        self.assertFalse(list(self.logs.glob("*.first.log")))
        for name in (*together, "alone"):
            self.assertEqual((self.folder / name).read_text(), "1")


if __name__ == "__main__":
    unittest.main()
