"""Verification of finished work, for the disposable provider adapters (sprint_branch.py).

VERIFY_FAIL fails until DEV repaired it once, VERIFY_NEVER always, and
VERIFY_RESPEC fails until PLN corrects the spec. VERIFY_MUTE
never says anything usable. VERIFY_STAY:name keeps it running until the test
creates holds/name. A unit planned as only testable in production is left to it."""
from pathlib import Path
import json
import os
import re
import time

FOUND = "The note is missing when the app is opened."
MISSING = "The note is missing"
BASE = "Old time zone names are rejected"
UNAVAILABLE = "The settings check requires a panel that cannot open here"
FIGURE = "The field height differs from the estimate"
WRAP = "The preview fits on one line"


def verify(prompt):
    scope = json.loads(prompt.split("\nAgreed requirements: ")[1].splitlines()[0])
    evidence = json.loads(prompt.split("\nHost dev evidence: ")[1].splitlines()[0])
    schema = json.loads(next(line for line in prompt.splitlines() if line.startswith('{"tree":')))
    assert (evidence["passed"] or evidence["not_from_this_change"]) and Path("candidate").is_dir() and Path("changes.patch").read_text()
    assert "Never touch production" in prompt and "Conversation history" not in prompt
    asked = scope["assignment"]
    stay = re.search(r"VERIFY_STAY:(\w+)", asked)
    if stay:
        holds = Path(os.environ.get("CODEX_HOME") or os.environ["CLAUDE_CONFIG_DIR"]) / "holds"
        holds.mkdir(exist_ok=True)
        with (holds / (stay[1] + ".started")).open("a") as log:
            log.write("verify\n")
        while not (holds / stay[1]).exists():
            time.sleep(.05)
    if "VERIFY_MUTE" in asked:
        return "It looks fine to me."
    criteria = [] if "VERIFY_FLAGS_ONLY" in asked else [
        {"criterion": "It does what was asked", "result": "seen", "note": "Opened it and used it."}
    ]
    needs_spec = "VERIFY_RESPEC" in asked and "SPEC_FIXED" not in (scope["spec"] or "")
    if "VERIFY_NEVER" in asked or needs_spec or ("VERIFY_FAIL" in asked and not Path("candidate/used.txt").exists()):
        title = MISSING
        if needs_spec:
            repairs = Path("candidate/format-repairs.txt")
            n = len(repairs.read_text().splitlines()) if repairs.exists() else 0
            title = f"Note {n + 1} is missing"
        criteria.append({"criterion": title, "result": "failed", "note": FOUND})
    elif "VERIFY_FAIL" in asked:
        assert "An earlier candidate was verified." in prompt and FOUND in prompt
        assert "Recheck only its repair findings" in prompt
        assert "used.txt" in Path("repair.patch").read_text()
        assert all(title.lower() in prompt for title in (BASE, FIGURE, WRAP))
        assert UNAVAILABLE.lower() not in prompt
        # A checker accidentally marks the known point as repairable again.
        criteria = [
            {"criterion": "The note is shown", "result": "seen", "note": "It is there now."},
            {"criterion": BASE.upper(), "result": "failed", "note": "It still fails on this candidate."},
            {"criterion": WRAP, "result": "failed", "note": "It still fits on one line."},
        ]
    if "VERIFY_FLAGS_ONLY" in asked or ("VERIFY_FAIL" in asked and not Path("candidate/used.txt").exists()):
        criteria += [
            {"criterion": BASE, "result": "flagged", "note": "The base fails the same way.", "settled": True},
            {"criterion": UNAVAILABLE, "result": "flagged", "note": "The required panel is not available on this platform."},
        ]
        if "VERIFY_FAIL" in asked:
            criteria.append({"criterion": FIGURE, "result": "noted", "note": "The field meets the standard.", "settled": True})
    for unit in scope["units"]:
        if unit.get("verify") == "Only testable in production.":
            criteria.append({"criterion": unit["title"], "result": "production", "note": "Only the live server shows it."})
    return json.dumps({"tree": schema["tree"], "summary": "Used the finished work.", "criteria": criteria})


def repair(prompt):
    """What DEV does about it, or None when nothing failed in use."""
    if "\nSeen failing when the approved candidate was used" not in prompt:
        return None
    assert FOUND in prompt
    assert not any(title in prompt for title in (BASE, FIGURE, WRAP, UNAVAILABLE))
    path = Path("format-repairs.txt" if "VERIFY_RESPEC" in prompt else "used.txt")
    path.write_text((path.read_text() if path.exists() else "") + "repaired\n")
    return "Repaired what failed when it was used."
