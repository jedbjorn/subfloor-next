"""The question panel in a real browser (tests/questions.mjs)."""
import json
import subprocess

from questions import OPTIONS, Person, question, script


def check(h, project, fresh, root):
    me = Person(h, project)
    period = [{"label": "Last week", "description": "Seven days up to yesterday."}, {"label": "Last month", "recommended": True}]
    data = {
        "project": project["id"],
        "short": "Draft the finance report. hold for steering" + script({"questions": [
            question("How should the finance report open?", "Layout"), question("Which period should it cover?", "Period", period),
            question("Which currency do the totals use?", "Currency", [{"label": "Euro"}, {"label": "Dollar"}, {"label": "Both"}])]}),
        "long": "Plan the export." + script({"questions": [
            question(f"Which rule applies to column {n} of the export?", f"Column {n}") for n in range(1, 13)]}),
    }
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--questions-ui", json.dumps(data)], check=True, timeout=240)
    assert not me.open() and OPTIONS
    flags = h.request(me.url + "/plan")["flags"]
    assert flags and all(f["priority"] == "low" for f in flags)
