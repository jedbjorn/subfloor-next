"""The evidence view and its reminders in a browser, on integration.py's
disposable server. Only run via integration.py --evidence-ui."""
import hashlib
import json
import os
import subprocess
from pathlib import Path

from evidence import World


def check(h, project, fresh):
    w = World(h, project)
    api = w.api

    def browser(phase):
        fixture = dict(project=project["id"], name=project["name"], totals=w.cards["Totals"],
                       export=w.cards["Export"], spec=spec)
        subprocess.run(["node", "tests/evidence_ui.mjs", str(h.port), phase, json.dumps(fixture)],
                       check=True, timeout=240)

    for title in ("Totals", "Export"):
        w.card(title)
        w.build(title)
        w.held(title)
    spec = api(w.url + "/docs", {"title": "Totals spec", "body": "Totals add up.", "kind": "spec",
                                 "feature_id": w.cards["Totals"]})["id"]
    browser("open")

    # Six and a half days for one card, four and a half for the other.
    w.status("Export", "shipped")
    w.later(days=1, hours=12)
    w.status("Totals", "shipped")
    w.later(days=4, hours=12)
    assert [(i["evidence"]["title"], i["level"]) for i in w.due()] == [("Export", "red"), ("Totals", "amber")], w.due()
    before = w.digests("Totals")
    browser("due")

    folder = Path(os.environ["HOME"]) / "Subfloor evidence" / project["name"] / f"{w.number('Totals')} Totals"
    after = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.iterdir()}
    assert after == before, (after, before)
    assert all(f["moved"] and not f["there"] for f in w.files("Totals"))
    assert all(f["there"] and not f["moved"] for f in w.files("Export")), "Only the moved card's files"
    print("✓ Move all from the feature put the files, unchanged, in the folder it named", flush=True)
