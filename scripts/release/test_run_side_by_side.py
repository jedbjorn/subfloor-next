"""Exercise the release runner with short commands that fail on cue."""
from contextlib import chdir, redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from run_side_by_side import ROOT, Result, finish, run, width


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
        self.assertEqual(resolve([]), "default")
        for direct in ("live", "reviewed-upgrade"):
            self.assertNotIn(direct, names)
            self.assertEqual(resolve(["--" + direct]), direct)

    def test_every_scene_is_listed_and_its_functions_exist(self):
        import ast
        from scenes import SCENES
        from suites import listed
        self.assertEqual({name for part in listed() for name in part} - {"pilot"}, set(SCENES) - {"live", "reviewed-upgrade"})
        for name, scene in SCENES.items():
            for wanted, default in [(w, "exercise") for w in scene.runs] + [(w, "install") for w in scene.stand_ins]:
                module, _, function = wanted.partition(".")
                tree = ast.parse((ROOT / "tests" / (module + ".py")).read_text())
                self.assertIn(function or default, {d.name for d in tree.body if isinstance(d, ast.FunctionDef)}, (name, wanted))

    def test_refused_before_build_or_setup(self):
        from suites import resolve
        for bad in ("conversation", "report-ui", "reprot", "report --planner-browser"):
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
        code, _, calls = self.plan("report", "retries")
        self.assertEqual(code, 0)
        self.assertCountEqual(calls, ["report", "retries"])
        for broken in units:
            code, summary, calls = self.plan(broken=broken)
            self.assertEqual(code, 1)
            self.assertIn("Failed twice: " + broken, summary)
            self.assertEqual(set(calls[:4]), units, "unit tests go first")
            self.assertEqual([c for c in calls[4:] if c in units], [broken], "and once, but for the retry")
            self.assertEqual(calls.count("default"), 1)
            self.assertTrue({"revoke", "live", "reviewed-upgrade"}.isdisjoint(calls))


class WidthTest(unittest.TestCase):
    def test_processors_and_the_memory_that_is_free_now(self):
        for processors, free, suites in ((32, 100, 10), (32, 30, 7), (32, 3, 1), (8, 14, 2), (64, 200, 10)):
            with (patch.dict(os.environ), patch("os.cpu_count", return_value=processors),
                  patch("run_side_by_side.free_memory", return_value=free)):
                os.environ.pop("SF_SUITES_AT_ONCE", None)
                self.assertEqual(width(), suites, (processors, free))
                os.environ["SF_SUITES_AT_ONCE"] = "12"
                self.assertEqual(width(), 12, "a person's own number wins")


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


# A small checkout with the real runner: two suites on modules of their own, one that starts a
# program and reads the documentation.
CHECKOUT = {
    "tests/integration.py": """import subprocess, sys
import suites
suites.note_files()
name = sys.argv[1].removeprefix("--")
if name == "page":
    subprocess.run([sys.executable, "tests/page.py"], check=True)
else:
    __import__(name).check()
print("ran", name)
""",
    "tests/suites.txt": "one\ntwo\npage\n[alone]\n[focused]\n",
    "tests/one.py": "def check():\n    import both\n",
    "tests/two.py": '"""Not like one.py."""\ndef check():\n    import both\n',
    "tests/both.py": "",
    "tests/page.py": 'print(open("tests/page.mjs").read(), open("docs/help.md").read())\n',
    "tests/page.mjs": "import './part.mjs'",
    "tests/part.mjs": "// Like two.py.\n",
    "tests/fixture-codex": "#!/usr/bin/env python3\nimport stand_in\n",
    "tests/stand_in.py": "",
    "tests/idle.py": "",
    "docs/help.md": "Help",
    "src/main.rs": "",
}


class EarlierTryTest(unittest.TestCase):
    """What a next try of the same version runs again. Every doubt runs."""

    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        for path, text in CHECKOUT.items():
            self.change(path, text)
        shutil.copytree(ROOT / "scripts/release", self.root / "scripts/release", ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copy(ROOT / "tests/suites.py", self.root / "tests")
        self.kept = None

    def change(self, path, text):
        (self.root / path).parent.mkdir(parents=True, exist_ok=True)
        (self.root / path).write_text(text)

    def release(self, commit, changed=(), names=("one", "two", "page"), code=0, results=True, spoil=None):
        """One try. Returns the suites that ran, and all it printed."""
        folder = Path(self.enterContext(TemporaryDirectory()))
        env = {k: v for k, v in os.environ.items() if not k.startswith(("RELEASE_", "SF_SUITE"))}
        # A path outside this checkout names nothing a suite here uses.
        env["EXAMPLE_ELSEWHERE"] = "/opt/example/scripts/release/version"
        env["EXAMPLE_PATHS"] = f"config={self.root}/tests/example-config; other=/opt/example/tests/example-other"
        if results:
            (folder / "results").mkdir()
            env |= {"RELEASE_RESULTS": str(folder / "results"), "RELEASE_COMMIT": commit * 8}
            if self.kept:
                # The app hands over a copy, with what changed since.
                self.kept = Path(shutil.copytree(self.kept, folder / "earlier"))
                (self.kept / "changed").write_text("".join(path + "\n" for path in changed))
                if spoil:
                    text = (self.kept / "suites.jsonl").read_text()
                    self.assertNotEqual(text, spoil(text))
                    (self.kept / "suites.jsonl").write_text(spoil(text))
                env["RELEASE_EARLIER"] = str(self.kept)
        done = subprocess.run([sys.executable, "-B", "scripts/release/test-all", "--no-build", "--jobs", "1", *names],
                              cwd=self.root, env=env, capture_output=True, text=True)
        self.assertEqual(done.returncode, code, done.stdout + done.stderr)
        if results:
            self.kept = folder / "results"
        return [line.split()[1] for line in done.stdout.splitlines() if line.startswith(("ok  ", "FAILED "))], done.stdout

    def test_a_fixed_suite_runs_alone_and_the_origin_stays(self):
        self.change("tests/two.py", "def check():\n    raise SystemExit(3)\n")
        ran, _ = self.release("a1", code=1)
        self.assertEqual(ran, ["one", "two", "page", "two"])
        self.change("tests/two.py", CHECKOUT["tests/two.py"])
        ran, said = self.release("b2", ["tests/two.py"])
        self.assertEqual(ran, ["two"])
        summary = "3 of 3 passed. 1 run now, 2 passed on a1a1a1a1 with the same app.\n"
        self.assertTrue(said.endswith("\n" + summary), said)
        self.assertEqual((self.kept / "summary").read_text(), summary)
        # A third try takes over what the second one took over, still from the first commit.
        ran, said = self.release("c3", ["tests/one.py"])
        self.assertEqual(ran, ["one"])
        self.assertIn("1 run now, 1 passed on a1a1a1a1, 1 passed on b2b2b2b2 with the same app.", said)
        rows = {row["suite"]: row for row in map(json.loads, (self.kept / "suites.jsonl").read_text().splitlines())}
        self.assertEqual({name: (row["result"], row["commit"][:2]) for name, row in rows.items()},
                         {"one": ("passed", "c3"), "two": ("passed", "b2"), "page": ("passed", "a1")})
        self.assertTrue(all(row["seconds"] >= 0 and row["machine"] for row in rows.values()))

        self.change("tests/one.py", "def check(:")
        self.assertEqual(self.release("d4", ["tests/one.py"], code=1)[0], ["one", "one"])

    def test_what_runs_again(self):
        everything = ["one", "two", "page"]
        self.assertEqual(self.release("a1")[0], everything)
        first = self.kept
        for changed, expected in (
                ([], []),
                (["tests/idle.py", "scripts/release/version", "tests/example-other",
                  "tests/suites.txt"], []),
                (["tests/example-config"], ["page"]),
                (["tests/one.py"], ["one"]),
                (["tests/both.py"], ["one", "two"]),
                (["tests/page.py"], ["page"]),
                # Named in a file that a program started by the suite reads, and one further.
                (["tests/page.mjs"], ["page"]),
                (["tests/part.mjs"], ["page"]),
                (["docs/help.md"], ["page"]),
                (["README.md"], ["page"]),
                # The app, also where Markdown is a part of it, and a name Git had to quote.
                (["src/main.rs"], everything),
                (["skills/plan/SKILL.md", "tests/one.py"], everything),
                (["Cargo.lock"], everything),
                ([".subfloor/release.json"], everything),
                (['"tests/\\303\\251.py"'], everything),
                # What every suite goes through.
                (["tests/integration.py"], everything),
                (["tests/suites.py"], everything),
                (["tests/fixture-codex"], everything),
                (["tests/fixture_new.py"], everything),
                (["tests/stand_in.py"], everything),
                (["scripts/release/test-all"], everything),
                (["scripts/release/run_side_by_side.py"], everything)):
            with self.subTest(changed=changed):
                self.kept = first
                ran, said = self.release("b2", changed)
                self.assertEqual(ran, expected, said)

    def test_a_result_that_does_not_count(self):
        self.release("a1", names=["one", "two"])
        first = self.kept
        for spoil, expected in (
                (lambda text: text.replace("Python ", "Python 2 "), ["one", "two", "page"]),
                (lambda text: text[:len(text) // 2 + 5], ["two", "page"]),
                # Nobody noted what the suite used.
                (lambda text: re.sub(r'"uses": \[[^]]*', '"uses": [', text, count=1), ["one", "page"]),
                (lambda text: "".join(line.replace("passed", "skipped") if '"one"' in line else line
                                      for line in text.splitlines(True)), ["one", "page"])):
            with self.subTest(expected=expected):
                self.kept = first
                self.assertEqual(self.release("b2", spoil=spoil)[0], expected)

    def test_by_hand_nothing_changes(self):
        for _ in range(2):
            ran, said = self.release("a1", results=False)
            self.assertEqual(ran, ["one", "two", "page"])
            self.assertTrue(said.endswith("\n3 of 3 passed.\n"), said)

    def test_unit_tests_run_again_for_what_they_read(self):
        from earlier_results import UNITS, Uses, touched
        # Not by its whole name: then this file would use it.
        page = "tests/flags" + ".mjs"
        for changed, expected in (("docs/delivery.md", {"host-unit", "desktop-unit", "web-unit"}),
                                  ("tests/testbox_transport.py", {"host-unit"}),
                                  ("scripts/release/test_run_side_by_side.py", {"runner-unit"}),
                                  (page, set())):
            uses = Uses([changed])
            self.assertEqual({name for name in UNITS if touched(name, [], [changed], uses)} & (expected or set(UNITS)), expected)


if __name__ == "__main__":
    unittest.main()
