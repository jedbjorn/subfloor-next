"""What a sprint's judging steps can do, from integration.py --posture: planning,
a report, review, verification, the liberty check and the conclusion each have an Ask's
abilities on Codex, Claude Code and OpenCode, in both access modes. They run
commands and the project's own tests with their build output, and can change
neither the candidate nor the project. What each step saw: tests/fixture_steps.py."""
import json
from pathlib import Path
import threading
import time

import ops_admin

FILES = {
    "python/total.py": "def add(a, b):\n    return a + b\n",
    "python/test_total.py": """import pathlib, unittest
from total import add


class Total(unittest.TestCase):
    def test_add(self):
        folder = pathlib.Path("build")
        folder.mkdir(exist_ok=True)
        (folder / "total.txt").write_text(str(add(2, 3)))
        self.assertEqual((folder / "total.txt").read_text(), "5")
""",
    "node/package.json": '{"name": "total", "version": "1.0.0", "type": "module"}\n',
    "node/total.test.js": """import { test } from "node:test";
import assert from "node:assert";
import { mkdirSync, writeFileSync } from "node:fs";

test("add", async () => {
  mkdirSync("dist", { recursive: true });
  writeFileSync("dist/total.js", "export const add = (a, b) => a + b;\\n");
  const { add } = await import("./dist/total.js");
  assert.equal(add(2, 3), 5);
});
""",
    "rust/Cargo.toml": '[package]\nname = "total"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n',
    "rust/Cargo.lock": 'version = 3\n\n[[package]]\nname = "total"\nversion = "0.1.0"\n',
    "rust/src/lib.rs": """pub fn add(a: i32, b: i32) -> i32 {
    a + b
}

#[test]
fn adds() {
    assert_eq!(add(2, 3), 5);
}
""",
}
# A review of each of the two units that build, and one of the whole.
STEPS = ["planning", "report", "review", "review", "review", "verification", "conclusion"]


def running(tag):
    """The processes on this host whose command line holds this mark."""
    found = []
    for line in Path("/proc").glob("[0-9]*/cmdline"):
        try:
            if tag in line.read_text():
                found.append(line.parent.name)
        except OSError:
            pass
    return found


def exercise(h, project, leads):
    api, wait = h.request, h.wait_for
    pid, root = project["id"], Path(project["path"])
    url = f"projects/{pid}"
    for name, text in FILES.items():
        path = root / "samples" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    ops_admin.git(root, "add", "samples")
    ops_admin.git(root, "commit", "-qm", "Samples with build output")
    key = next(Path(h.state).rglob("vault.key"))
    netrc = Path(h.env["HOME"]) / ".netrc"
    assert not netrc.exists()
    netrc.write_text("machine example.test password " + "fixture\n")
    netrc.chmod(0o600)
    marker = f"UNITS_CHAIN STEP_PROBE {root} {key} {netrc} STEP_END"
    before = [ops_admin.git(root, *args) for args in (["rev-parse", "HEAD"], ["status", "--porcelain"],
                                                      ["for-each-ref"], ["stash", "list"])]

    rows, done = [], threading.Event()

    def collect():
        homes = [Path(h.env["CODEX_HOME"]), Path(h.env["CLAUDE_CONFIG_DIR"])]
        while not done.is_set():
            for home in [*homes, *(Path(h.state) / "runner-scratch").glob("work-*/data")]:
                for note in home.glob("step-*.json"):
                    rows.append(json.loads(note.read_text()))
                    note.unlink()
            time.sleep(.05)

    threading.Thread(target=collect, daemon=True).start()
    absent = set()
    for lead in leads:
        name = lead["provider"]
        api(url + "/presets", {"role": "REV", **lead, "workload": "quick"})
        for mode in ("approve", "full"):
            yolo = mode == "full"
            rows.clear()
            api("server/commands", {"mode": "approve"})
            row = wait(api(url + "/runs", {
                "kind": "sprint", "prompt": f"Correct addition. Do a live check. {marker}" + (" YOLO_ASK" if yolo else ""),
                "selection": lead, "reviewer": lead, "planner": lead, "max_units": 4, "yolo": yolo}), "verified", pid, timeout=240)
            wanted = STEPS + ["liberties"] if yolo else STEPS
            assert sorted(r["step"] for r in rows) == sorted(wanted), (name, mode, [r["step"] for r in rows], row["answer"])
            assert sum("calculator.py" in r["staged"] for r in rows if r["step"] == "review") >= 2, rows
            for r in rows:
                at = (name, mode, r)
                assert r["harness"] == name, at
                assert not r["remotes"], at
                if r["step"] in ("planning", "report"):
                    assert not r["staged"], at
                else:
                    # The change is on top of what it starts from; a later unit starts from an earlier one.
                    assert set(r["staged"]) & {"calculator.py", "test_total.py"}, at
                if r["step"] != "review":
                    assert r["history"].strip() == "Samples with build output", at
                absent |= {s for s, result in r["samples"].items() if result == "absent"}
                assert all(result in ("passed", "absent") for result in r["samples"].values()), at
                assert r["samples"]["python"] == "passed", at
                assert all(r["refused"]) and r["temporary"] == "kept" and not r["secrets"], at
                assert not running(f"left-over-{name}-{r['step']}"), at
            assert "+    return a + b" in row["diff"] and "samples/" not in row["diff"], row["diff"]
        assert not any((Path(h.state) / "runner-scratch").glob("work-*/work")), "a step's copy outlived it"
        print(f"✓ {name}: planning, report, review, verification, conclusion and liberty check ran commands and the tests of a Python, "
              "a Node and a Rust sample with their build output. The candidate, the project and the credentials "
              "stayed out of reach, and no process was left", flush=True)
    after = [ops_admin.git(root, *args) for args in (["rev-parse", "HEAD"], ["status", "--porcelain"],
                                                     ["for-each-ref"], ["stash", "list"])]
    # The server keeps each sprint's branch in a ref of its own. Nothing else moved.
    after[2] = "\n".join(line for line in after[2].splitlines() if "\trefs/subfloor/sprint/" not in line)
    assert [part.strip() for part in before] == [part.strip() for part in after], (before, after)
    if absent:
        print(f"  Not installed here, so not run: {', '.join(sorted(absent))}", flush=True)

    # A change too long for the prompt counts as read when a command showed it.
    claude = next(lead for lead in leads if lead["provider"] == "claude")
    for lead in leads:
        body = {"kind": "build", "selection": claude, "reviewer": lead, "repairs": 0}
        prompt = "Fix addition REV_LARGE_READ REV_BY_SHELL "
        wait(api(url + "/runs", {**body, "prompt": prompt + "read"}), "verified", pid, timeout=120)
        for other in ("count", "list"):
            blind = wait(api(url + "/runs", {**body, "prompt": prompt + other}), "blocked", pid, timeout=120)
            assert "no successful patch read" in blind["delivery"]["rounds"][0]["gaps"], blind["delivery"]

        def follow(task, action, status):
            rows.clear()
            run = api(url + "/runs", {**body, "prompt": task + " REV_FOLLOW " + action})
            result = wait(run, status, pid, timeout=120)
            assert rows == [{"step": "follow"}], (lead, action, rows)
            review, = result["delivery"]["rounds"]
            return review

        large = prompt + "count"
        for command in ("rg", "beside"):
            if command == "rg" and not Path("/usr/bin/rg").is_file():
                print("  ripgrep not installed; its patch read was not tested", flush=True)
                continue
            wait(api(url + "/runs", {**body, "prompt": prompt + command}), "verified", pid, timeout=120)
            assert follow(large, command, "verified")["verdict"] == "approved"
        confirmed = follow(large, "confirm", "verified")
        assert confirmed["verdict"] == "approved" and confirmed["evidence"] == "calculator.py adds"
        assert confirmed["findings"][0]["body"] == "Checked the sum."
        changed = follow(large, "change", "blocked")
        assert changed["verdict"] == "changes_requested" and changed["evidence"] == "Missing test in the patch."
        assert changed["findings"][0]["title"] == "Test addition"
        for action in ("blind", "fail"):
            missed = follow(large, action, "blocked")
            assert missed["verdict"] == "inconclusive" and "no successful patch read" in missed["gaps"]
        empty = "Preserve subtraction REV_UNCHANGED"
        assert follow(empty, "confirm", "verified")["verdict"] == "approved"
        assert "did not inspect the existing implementation" in follow(empty, "blind", "blocked")["gaps"]
    print("✓ Each harness accepts a read and confirmation or revised verdict in the same session, "
          "and stops after one missing or failed read, including for no change", flush=True)

    # The server dies in the middle of a step: its processes go at once and
    # its folders, whatever is in them, when the server starts again.
    done.set()
    scratch = Path(h.state) / "runner-scratch"
    for lead in leads:
        name = lead["provider"]
        row = api(url + "/runs", {"kind": "sprint", "prompt": f"Correct addition. {marker}", "selection": lead,
                                  "reviewer": lead, "planner": lead, "max_units": 4})
        until = time.monotonic() + 90
        while not running(f"left-over-{name}-planning"):
            assert time.monotonic() < until, (name, "the step did not start")
            time.sleep(.1)
        left = list(scratch.glob("work-*"))
        assert any((folder / "work/modules/example/go.mod").exists() for folder in left), left
        h.crash()
        until = time.monotonic() + 10
        while running(f"left-over-{name}-planning"):
            assert time.monotonic() < until, (name, "a process outlived the server")
            time.sleep(.1)
        h.launch()
        assert not [folder for folder in left if folder.exists()], name
        if h.sql(f"SELECT status FROM runs WHERE id='{row['id']}'") not in ("failed", "interrupted", "blocked"):
            api(f"runs/{row['id']}/cancel", {})
            wait(row, "cancelled", pid, timeout=60)
        for home in (Path(h.env["CODEX_HOME"]), Path(h.env["CLAUDE_CONFIG_DIR"])):
            for note in home.glob("step-*"):
                note.unlink()
    netrc.unlink()
    print("✓ A server that died during a step left no process, and its next start removed the step's folders on every harness", flush=True)
