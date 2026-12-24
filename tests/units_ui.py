"""Disposable projects and synthetic providers from integration.py --units-ui."""
import json
import subprocess

from drive import HTTP
from fixture_units import ALIAS


def exercise(h, project):
    pid = project["id"]
    path = f"projects/{pid}"
    h.request(path, {**project, "mode": "small"})
    target = next(e for e in h.request(path + "/environments")["environments"]
                  if e["id"] == project["machine_id"])
    h.request(path + "/environments", {
        "action": "configure", "id": target["id"], "revision": target["settings_revision"],
        "activate": True, "packs": ["linux"], "verify": h.CHECK, "live_drive": HTTP,
    })
    editor = {"provider": "codex", "workload": "medium"}
    reader = {"provider": "claude", "workload": "medium", "model": "sonnet"}

    h.earlier_flow()  # Its units in one run, one prompt after another.

    def sprint(prompt, expected):
        created = h.request(path + "/runs", {
            "kind": "sprint", "prompt": prompt, "selection": editor, "planner": reader,
            "reviewer": reader, "max_units": 5,
        })
        return h.wait_for(created, expected)

    single = sprint("Add the two invoice amounts\nUNITS_ONE", "verified")
    assert not single["delivery"].get("units")
    question = sprint("Handle refunds in a total\nUNITS_CHAIN UNITS_QUESTION", "blocked")
    assert question["question"] and question["diff"]
    fixture = {"project": pid, "title": ALIAS, "question": question["question"]}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--units-ui", json.dumps(fixture)], check=True)
    board = h.request("state?project=" + pid)["sprints"]
    completed = [item for item in board if item["prompt"].startswith(ALIAS)]
    assert len(completed) == 1
    done = h.wait_for(completed[0], "verified")
    assert done["delivery"]["stage"] == "concluded" and len(done["delivery"]["rounds"]) == 2
    assert [i["unit"] for i in done["inputs"] if i["status"] == "accepted"] == [3, 1]
