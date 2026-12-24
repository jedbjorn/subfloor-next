"""Verification of finished work, for the disposable provider adapters (sprint_branch.py).

VERIFY_FAIL fails until DEV repaired it once, VERIFY_NEVER always. VERIFY_PROD
leaves one criterion to production. VERIFY_MUTE never says anything usable."""
from pathlib import Path
import json

FOUND = "The note is missing when the app is opened."


def verify(prompt):
    scope = json.loads(prompt.split("\nAgreed requirements: ")[1].splitlines()[0])
    evidence = json.loads(prompt.split("\nHost dev evidence: ")[1].splitlines()[0])
    schema = json.loads(next(line for line in prompt.splitlines() if line.startswith('{"tree":')))
    assert evidence["passed"] and Path("candidate").is_dir() and Path("changes.patch").read_text()
    assert "Never touch production" in prompt and "Conversation history" not in prompt
    asked = scope["assignment"]
    if "VERIFY_MUTE" in asked:
        return "It looks fine to me."
    criteria = [{"criterion": "It does what was asked", "result": "seen", "note": "Opened it and used it."}]
    if "VERIFY_NEVER" in asked or ("VERIFY_FAIL" in asked and not Path("candidate/used.txt").exists()):
        criteria.append({"criterion": "The note is shown", "result": "failed", "note": FOUND})
    elif "VERIFY_FAIL" in asked:
        assert "An earlier candidate was verified." in prompt and FOUND in prompt
        criteria.append({"criterion": "The note is shown", "result": "seen", "note": "It is there now."})
    if "VERIFY_PROD" in asked:
        criteria.append({"criterion": "Mail arrives", "result": "production", "note": "Only the live server sends mail."})
    return json.dumps({"tree": schema["tree"], "summary": "Used the finished work.", "criteria": criteria})


def repair(prompt):
    """What DEV does about it, or None when nothing failed in use."""
    if "\nSeen failing when the approved candidate was used" not in prompt:
        return None
    assert FOUND in prompt
    path = Path("used.txt")
    path.write_text((path.read_text() if path.exists() else "") + "repaired\n")
    return "Repaired what failed when it was used."
