"""The question panel in a real browser (tests/questions.mjs)."""
import json
from pathlib import Path
import subprocess

from questions import Person, question


def check(h, project, fresh, root):
    me = Person(h, project)
    period = [{"label": "Last week", "description": "Seven days up to yesterday."}, {"label": "Last month", "recommended": True}]
    ready = Path(h.env["CODEX_HOME"]) / "answered"
    asks = {
        "Settle the totals.": {"steps": [{"questions": [question("What precision applies?", "Precision")]}]},
        "Draft the finance report.": {"steps": [{"questions": [
            question("How should the finance report open?", "Layout"), question("Which period should it cover?", "Period", period),
            question("Which currency do the totals use?", "Currency", [{"label": "Euro"}, {"label": "Dollar"}, {"label": "Both"}])]}, {"await": str(ready)}]},
        "Plan the export.": {"steps": [{"questions": [
            question(f"Which rule applies to column {n} of the export?", f"Column {n}") for n in range(1, 13)]}]},
        "Turn the choices of column 12 around.": {"steps": [{"questions": [
            question("Which rule applies to column 12 of the export?", "Column 12", [{"label": "Full details"}, {"label": "Summary first"}],
                     replaces="Q15")]}]},
    }
    (Path(h.env["CODEX_HOME"]) / "asks.json").write_text(json.dumps(asks))
    data = {"project": project["id"], "ready": str(ready)}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--questions-ui", json.dumps(data)], check=True, timeout=240)
    assert not me.open()
    flags = h.request(me.url + "/plan")["flags"]
    assert flags and all(f["priority"] == "low" for f in flags)
