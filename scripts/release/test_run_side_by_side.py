"""Exercise the release runner with short commands that fail on cue."""
from contextlib import chdir, redirect_stderr, redirect_stdout
from io import StringIO
import os
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from run_side_by_side import ROOT, Result, finish, run


FAKE = """
from pathlib import Path
import sys

marker = Path(sys.argv[1])
attempt = int(marker.read_text()) + 1 if marker.exists() else 1
marker.write_text(str(attempt))
print(f"{marker.name}: attempt {attempt}")
sys.exit(attempt <= int(sys.argv[2]))
"""


class SelectionTest(unittest.TestCase):
    def setUp(self):
        self.runner = runpy.run_path(str(ROOT / "scripts/release/test-all"))

    def test_exact_dispatch(self):
        from suites import listed, resolve
        together, alone, focused = listed()
        names = together + alone + focused
        self.assertEqual(len(names), len(set(names)))
        for name in names:
            command = self.runner["command"](name)
            if name == "pilot":
                self.assertEqual(command[2:], ["tests/pilot.py"])
            else:
                self.assertEqual(command[2], "tests/integration.py")
                self.assertEqual(resolve(command[3:]), name)
        for name in ("default", "report --report-ui", "planner-records --planner-browser",
                     "converter-ui", "converter-ui --converter-desktop", "context --browser", "retries --browser"):
            self.assertIn(name, together)
        self.assertEqual(resolve([]), "default")
        for direct in ("live", "reviewed-upgrade", "browser-only", "native-steering --native-units"):
            self.assertEqual(resolve(("--" + direct).split()), direct)

    def test_refused_before_build_or_setup(self):
        from suites import resolve
        for bad in ("conversation", "report-ui", "planner-browser", "reprot", "report --planner-browser"):
            with self.assertRaises(SystemExit):
                resolve(("--" + bad).split())
            with patch.object(sys, "argv", ["test-all", "default", bad]), redirect_stderr(StringIO()):
                with patch("subprocess.run") as start, self.assertRaises(SystemExit) as error:
                    self.runner["main"]()
                self.assertNotEqual(error.exception.code, 0)
                start.assert_not_called()

    def plan(self, *names, broken=None):
        calls = []

        def stand_in(name, command, logs, env):
            calls.append(name)
            (logs / f"{name}.log").touch()
            return Result(name, name != broken, 1)

        main = self.runner["main"]
        target = ROOT / "target"
        target.mkdir(exist_ok=True)
        with TemporaryDirectory(dir=target) as folder, chdir(ROOT), patch.dict(main.__globals__, ROOT=Path(folder)):
            with patch.object(sys, "argv", ["test-all", "--no-build", *names]), patch("run_side_by_side.one", stand_in):
                with redirect_stdout(output := StringIO()):
                    code = main()
        return code, output.getvalue(), calls

    def test_full_only_and_each_group_gates_release(self):
        units = {"host-unit", "desktop-unit", "web-unit", "runner-unit"}
        code, _, calls = self.plan("report --report-ui", "retries")
        self.assertEqual(code, 0)
        self.assertCountEqual(calls, ["report+report-ui", "retries"])
        for broken in units:
            code, summary, calls = self.plan(broken=broken)
            self.assertEqual(code, 1)
            self.assertIn("Failed twice: " + broken, summary)
            self.assertEqual(set(calls[:4]), units, "unit tests go first")
            self.assertEqual([c for c in calls[4:] if c in units], [broken], "and once, but for the retry")
            self.assertEqual(calls.count("default"), 1)
            self.assertTrue({"report", "planner-records", "retries", "revoke", "context"}.isdisjoint(calls))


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
            results = run(parallel, self.logs, 2) + run(serial, self.logs, 1)
            code = finish(results, parallel | serial, self.logs)
        return code, output.getvalue()

    def test_no_session_bus_on_first_pass_or_retry(self):
        key = "DBUS_SESSION_BUS_ADDRESS"
        command = [sys.executable, "-c", f"import os; assert '{key}' not in os.environ"]
        with patch.dict(os.environ, {key: "unix:path=/run/user/fixture/bus"}):
            for env in (None, os.environ.copy()):
                tests = {"bus": command}
                first, = run(tests, self.logs, 1, env)
                self.assertTrue(first.passed)
                self.assertEqual(finish([first._replace(passed=False)], tests, self.logs, env), 0)
                self.assertIn(key, os.environ if env is None else env)

    def test_summary_orders_total_time_including_retry(self):
        self.logs.mkdir()
        (self.logs / "retry.log").touch()
        results = [Result("quick", True, .25), Result("retry", False, 2), Result("slow", True, 5)]
        with patch("run_side_by_side.one", return_value=Result("retry", True, 4)), redirect_stdout(out := StringIO()):
            self.assertEqual(finish(results, {r.name: [] for r in results}, self.logs), 0)
        lines = out.getvalue().split("slowest first:\n")[1].splitlines()
        self.assertEqual([line.strip() for line in lines[:3]],
                         ["6.00s  retry (first 2.00s, retry 4.00s)", "5.00s  slow", "0.25s  quick"])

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

    def test_a_skip_is_neither_passed_nor_failed(self):
        def suite(call):
            return [sys.executable, "-c", f"import sys; sys.path.insert(0, 'tests'); import suites; {call}"]

        tests = {"ok": suite("print('fine')"), "bare": suite("suites.skip('codex is not installed.')")}
        with chdir(ROOT), redirect_stdout(output := StringIO()):
            code = finish(run(tests, self.logs, 2), tests, self.logs)
        said = output.getvalue()
        self.assertEqual(code, 0)
        self.assertIn("skipped bare (0s): codex is not installed.\n", said)
        self.assertNotIn("Running again", said)
        self.assertNotIn("s  bare", said)
        self.assertTrue(said.endswith("on this computer:\n  bare: codex is not installed.\n\n1 of 2 passed, 1 skipped.\n"), said)

    def test_the_skip_code_without_a_reason_fails(self):
        tests = {"odd": [sys.executable, "-c", "raise SystemExit(77)"]}
        with redirect_stdout(output := StringIO()):
            self.assertEqual(finish(run(tests, self.logs, 1), tests, self.logs), 1)
        self.assertIn("0 of 1 passed. Failed twice: odd.", output.getvalue())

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
