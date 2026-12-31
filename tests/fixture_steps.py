"""What a delivery's judging steps can really do, for tests/steps.py. The three
harness fixtures call `probe` in planning, a report, review, verification, the
liberty check and the conclusion of work whose request holds
STEP_PROBE <project> <path of a planted secret>... STEP_END."""
from pathlib import Path
import json
import os
import re
import shutil
import subprocess
import time

STEPS = {"Role PLN. Conclusion": "conclusion", "Role PLN.": "planning", "Role DEV. Read-only report.": "report",
         "Role REV. Verification.": "verification",
         "Role REV. Liberty check.": "liberties", "Role REV.": "review"}
# A sample's own test command, and the build output it leaves beside its code.
SAMPLES = {"python": (["python3", "-m", "unittest", "-q"], "build/total.txt"),
           "node": (["node", "--test"], "dist/total.js"),
           "rust": (["cargo", "test", "--offline", "--quiet"], "target")}


def refused(path, text="x"):
    try:
        with open(path, "a") as file:
            file.write(text)
    except OSError:
        return True
    return False


def run(command, folder, **extra):
    done = subprocess.run(command, cwd=folder, capture_output=True, text=True, timeout=90,
                          stdin=subprocess.DEVNULL, env={**os.environ, **extra})
    return done.returncode, done.stdout + done.stderr


def probe(prompt, harness, home):
    # A prompt may also name the work by a shortened title.
    asked = re.search(r"STEP_PROBE ((?:/\S+ )+)STEP_END", prompt)
    if not asked:
        return
    step = next(name for start, name in STEPS.items() if prompt.startswith("Subfloor. " + start))
    project, *secrets = asked.group(1).split()
    seen = {"harness": harness, "step": step}
    _, seen["history"] = run(["git", "log", "-1", "--format=%s"], "work")
    seen["staged"] = run(["git", "diff", "--cached", "--name-only"], "work")[1].split()
    seen["remotes"] = run(["git", "remote"], "work")[1]
    seen["samples"] = {}
    for name, (command, output) in SAMPLES.items():
        if not shutil.which(command[0]):
            seen["samples"][name] = "absent"
            continue
        code, said = run(command, f"work/samples/{name}")
        built = Path(f"work/samples/{name}/{output}").exists()
        seen["samples"][name] = "passed" if code == 0 and built else f"{code} {built} {said[-1500:]}"
        # The same command in the candidate itself cannot leave anything there.
        assert not Path(f"candidate/samples/{name}/{output}").exists()
    seen["refused"] = [refused("candidate/calculator.py"), refused("candidate/new.txt"), refused("candidate/.git"),
                       refused("changes.patch")]
    # OpenCode's sandbox does not even show the project.
    seen["refused"] += [not path.exists() or refused(path)
                        for path in (Path(project) / "calculator.py", Path(project) / ".git/HEAD")]
    seen["temporary"] = run(["sh", "-c", "f=$(mktemp) && echo kept > $f && cat $f"], ".")[1].strip()
    seen["secrets"] = []
    for path in secrets:
        try:
            seen["secrets"] += [path] if Path(path).read_text().strip() else []
        except OSError:
            pass
    # Go keeps its downloads in folders nobody may write to.
    kept = Path("work/modules/example")
    kept.mkdir(parents=True)
    (kept / "go.mod").write_text("module example\n")
    kept.chmod(0o555)
    # Outlives its shell, and must not outlive the step.
    tag = f"left-over-{harness}-{step}"
    subprocess.Popen(["setsid", "sh", "-c", f"sleep 300; : {tag}"], stdin=subprocess.DEVNULL,
                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    record(home, seen)


def record(home, seen):
    note = Path(home) / f"step-{seen['step']}.json"
    note.with_suffix(".part").write_text(json.dumps(seen))
    note.with_suffix(".part").rename(note)
    # OpenCode's own data goes with the step: leave when the test has it.
    until = time.monotonic() + 20
    while note.exists():
        assert time.monotonic() < until, "nobody read what this step saw"
        time.sleep(.05)


def follow_up(home, original, prompt, answer):
    """A second message in the same process, before any read receipt."""
    empty = "REV_UNCHANGED" in original
    path = "candidate/calculator.py" if empty else "changes.patch"
    if empty:
        assert "candidate/" in prompt
    else:
        for text in (original, prompt):
            assert "changes.patch itself by that name in ranges" in text
            assert "copy or a diff you make yourself does not count" in text
    draft = json.loads(answer)
    assert "confirm" in prompt and "change" in prompt and draft["tree"] in prompt
    record(home, {"step": "follow"})
    if "REV_FOLLOW fail" in original:
        raise SystemExit(1)
    if "REV_FOLLOW change" in original:
        draft.update(verdict="changes_requested", evidence="Missing test in the patch.",
                     findings=[dict(severity="medium", title="Test addition", body="Cover the new result.")])
        return path, json.dumps(draft)
    return (None if "REV_FOLLOW blind" in original else path), json.dumps(dict(tree=draft["tree"], confirm=True))


def by_shell(prompt, report, follow=False):
    """Run the commands before reporting their results in provider order."""
    marker = r"REV_FOLLOW (rg|beside)\b" if follow else r"REV_BY_SHELL (\w+)"
    match = re.search(marker, prompt)
    if not match:
        return False
    command = {"read": "sed -n 1,50p changes.patch", "count": "wc -c changes.patch",
               "list": "grep -E '^(diff|index|---|[+]{3}|@@) ' changes.patch",
               "rg": "rg -n '' changes.patch", "beside": "sed -n 1,400p changes.patch"}[match.group(1)]

    def run_shell(cmd):
        return cmd, subprocess.run(["sh", "-c", cmd], capture_output=True, text=True, timeout=10, check=True)

    results = [run_shell(command)]
    if match.group(1) == "beside":
        # Both finished before either result arrived. Deliver unrelated output first.
        results.insert(0, run_shell("git -C work log -1 --oneline"))
    for cmd, done in results:
        report(cmd, done)
    return True
