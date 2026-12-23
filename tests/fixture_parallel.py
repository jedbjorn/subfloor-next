"""Units side by side, for the disposable provider adapters (parallel.py).

The sprint's request carries PLN's units as one line of JSON after PARALLEL.
A "~" in a task is dropped there, so a marker reaches its own unit only. What
a unit does is the JSON after its first DO: files to write, or text to replace."""
from pathlib import Path
import json
import re

CONFLICT = re.compile(r"<<<<<<<[^\n]*\n(.*?)(?:\|\|\|\|\|\|\|[^\n]*\n.*?)?=======\n(.*?)>>>>>>>[^\n]*\n", re.S)


def plan(request, result):
    if "PARALLEL " not in request:
        return False
    units = json.loads(request.split("PARALLEL ", 1)[1].splitlines()[0])
    result["units"] = [{**unit, "task": unit["task"].replace("~", "")} for unit in units]
    return True


def note(prompt):
    for lead in ("\nSprint unit: ", '"sprint_unit":'):
        if lead in prompt:
            return json.JSONDecoder().raw_decode(prompt.split(lead, 1)[1])[0]
    raise AssertionError("no sprint unit in the prompt")


def build(prompt, request, resumed):
    assert Path(".git").is_file()
    if not resumed:
        unit = note(prompt)
        assert 1 <= unit["unit"] <= unit["of"]
        for result in unit["prior_unit_results"]:
            assert result["summary"], result
    done = "Went on with the work."
    if "DO {" in request:
        work, _ = json.JSONDecoder().raw_decode(request[request.index("DO {") + 3:])
        for path in work.get("needs", []):
            assert Path(path).is_file(), (path, sorted(p.name for p in Path(".").iterdir()))
        for path in work.get("without", []):
            assert not Path(path).exists(), path
        for path, text in work.get("write", {}).items():
            Path(path).write_text(text)
        for path, (old, new) in work.get("replace", {}).items():
            text = Path(path).read_text()
            assert old in text or new in text, (path, text)
            Path(path).write_text(text.replace(old, new))
        done = "Wrote " + ", ".join([*work.get("write", {}), *work.get("replace", {})]) + "."
        if work.get("ask") and "Yes, please." not in prompt:
            done += "\nQuestion for you: " + work["ask"]
    return done


def report(prompt, item, readonly):
    assert readonly and item["kind"] == "report"
    names = sorted(p.name for p in Path("candidate").iterdir() if p.suffix == ".txt")
    return "The checkout has " + (" ".join(names) or "no text files") + "."


def review(prompt, scope, tree, failing):
    unit = scope["sprint_unit"]
    task = scope["assignment"].split("\n\nThe sprint's request, for context:\n")[0]
    if "task" in unit:
        # A person went on with the unit in its chat.
        assert "DO {" in unit["task"] and "DO {" not in task, scope
    else:
        assert f"Unit {unit['unit']} of {unit['of']} in Sprint #" in task and not scope["units"]
    again = Path("repair.patch").is_file()
    gap = "Add the missing note." if "REV_REPAIR" in task and not again else ""
    for path in Path("candidate").glob("*.txt"):
        assert "<<<<<<<" not in path.read_text(), path
    evidence = "The unit does what its task says."
    if "Synced with the default branch" in prompt:
        evidence += " Looked at the sync."
    return json.dumps({"tree": tree, "verdict": "changes_requested" if gap else "approved", "evidence": evidence,
                       "gaps": gap, "findings": [{"severity": "medium", "title": "Note missing", "body": gap}] if gap else []})


def repair(prompt, failing):
    told = []
    for path in sorted(Path(".").glob("*.txt")):
        text = path.read_text()
        if "<<<<<<<" in text:
            path.write_text(CONFLICT.sub(lambda m: m[1] + m[2], text))
            told.append("Resolved the conflict in " + path.name + ".")
    if failing:
        Path("ci_ok.txt").write_text("repaired\n")
        told.append("Repaired the check.")
    if "Add the missing note." in prompt:
        Path(f"note-{note(prompt)['unit']}.txt").write_text("noted\n")
        told.append("Added the note.")
    assert told, "nothing to repair"
    return " ".join(told)


def conclude(prompt, tree):
    units = json.loads(prompt.split("\nUnits as reviewed: ", 1)[1].splitlines()[0])
    built = [u for u in units if u.get("verdict")]
    assert built and all(u["verdict"] == "approved" for u in built), units
    names = sorted(p.name for p in Path("candidate").iterdir() if p.suffix == ".txt")
    numbers = " ".join("#%d" % u["pull_request"] for u in built if "pull_request" in u)
    return json.dumps({"tree": tree, "summary": f"All units are merged: {numbers}. Files: {' '.join(names)}.",
                       "docs": "# Notes\n\nThe notes are text files next to the calculator."})
