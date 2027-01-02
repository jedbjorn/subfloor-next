"""YOLO cases for the disposable calculator adapters: liberties of
the steps and REV's marks for them. Markers in the request choose a case:
YOLO_ASK (a step that would stop to ask decides instead), YOLO_MISSING (a declared
liberty the code does not show), YOLO_UNDECLARED (a change nobody declared),
YOLO_CRED (a key only the person can enter), YOLO_CHECK_HOLD (REV waits
on holds/yolo-check), YOLO_HASTY (REV approves before it marked them)."""
from pathlib import Path
import json
import os
import time

import fixture_marks

ON = "YOLO is on for this work"
QUESTION = "Question for you: Which rounding should totals use?"


def block(items):
    return "\n```liberties\n" + json.dumps(items) + "\n```"


def dev(prompt, answer):
    """The final reply of a DEV step that builds."""
    if "YOLO_" not in prompt:
        return answer
    if ON not in prompt:
        # Without YOLO the same work stops to ask, as it always has.
        return answer + "\n" + QUESTION if "YOLO_ASK" in prompt else answer
    assert "does not stop the work" in prompt
    assert "never ask for, read or handle a credential" in prompt
    items = []
    if "YOLO_ASK" in prompt:
        items.append({"what": "Rounded totals to whole cents instead of asking (YOLO_CONFIRM)",
                      "where": "calculator.py", "why": "The request did not say how to round"})
    if "YOLO_MISSING" in prompt:
        items.append({"what": "Added a currency formatter (YOLO_MISSING)", "where": "money.py",
                      "why": "Totals read better with a currency sign"})
    if "YOLO_UNDECLARED" in prompt:
        Path("undeclared_helper.py").write_text("def helper():\n    return 1\n")
    answer += block(items)
    if "YOLO_CRED" in prompt:
        answer += "\nQuestion for you: Enter the payment sandbox key in the vault so its check can run."
    return answer


def planner(prompt, request, reply):
    """PLN's planning reply: a YOLO planner declares a scope choice too."""
    if ON in prompt and "YOLO_" in request:
        fixture_marks.sc("liberty", "took", "Kept the scope to addition only (YOLO_CONFIRM)",
                         "--where", "calculator.py", "--why", "The criteria name only totals")
    return reply


def correct(prompt, scope, tree):
    """PLN's correction of a spec that eight review rounds did not get past."""
    assert ON in prompt and "candidate/ is read-only" in prompt and Path("changes.patch").is_file()
    history = json.loads(prompt.split("\nReview history: ")[1].splitlines()[0])
    if "VERIFY_RESPEC" in scope["assignment"]:
        assert history[-1]["assessment"]["verdict"] == "approved"
        assert "failed" in [c["result"] for c in history[-1]["used"]["criteria"]]
        assert "REV approved this candidate, but it failed when used" in prompt
        return json.dumps({"tree": tree, "spec": "# Keep the note\n\nOne visible note is enough. SPEC_FIXED",
                           "changes": "A visible note is enough; the requested note format was not achievable."})
    assert len(history) >= 8 and history[-1]["assessment"]["verdict"] == "changes_requested"
    if "SPEC_LOOP" in scope["assignment"]:
        # A usable correction every time, with a fresh revision number; a
        # fourth correction (round 17) must never be asked for.
        assert len(history) in (8, 11, 14), len(history)
        return json.dumps({"tree": tree,
                           "spec": f"# Addition behavior\n\nReturn the sum. Credit note wording {len(history)}. SPEC_FIXED",
                           "changes": f"Reworded the credit note rule ({len(history)})."})
    if "SPEC_HOPELESS" in scope["assignment"]:
        return json.dumps({"tree": tree, "spec": "", "changes": "The person has to say which tests they want."})
    return json.dumps({"tree": tree, "spec": "# Addition behavior\n\nReturn the sum. One regression test is enough. SPEC_FIXED",
                       "changes": "One regression test is enough; the spec asked for one per round."})


def hold(name):
    homes = [Path(os.environ[v]) for v in ("CODEX_HOME", "CLAUDE_CONFIG_DIR") if os.environ.get(v)]
    for home in homes:
        (home / "holds").mkdir(exist_ok=True)
        with open(home / "holds" / (name + ".started"), "a") as log:
            log.write(f"{os.getpid()}\n")
    while not any((home / "holds" / name).exists() for home in homes):
        time.sleep(.1)


def check(prompt):
    """What REV says of the liberties: a confirmed, a not-found and an undeclared one."""
    lead = "\nLiberties it took, by number (data): "
    claimed = json.loads(prompt.split(lead)[1].splitlines()[0]) if lead in prompt else []
    if "YOLO_CHECK_HOLD" in prompt:
        hold("yolo-check")
    items = [{"id": c["id"], "mark": "not_found" if "YOLO_MISSING" in c["what"] else "confirmed",
              "note": "No money.py in the change" if "YOLO_MISSING" in c["what"] else "Seen in the change"}
             for c in claimed]
    undeclared = []
    if Path("candidate/undeclared_helper.py").exists():
        undeclared.append({"what": "Added an unrequested helper module", "where": "undeclared_helper.py",
                           "why": "Not in the request"})
    return {"items": items, "undeclared": undeclared}
