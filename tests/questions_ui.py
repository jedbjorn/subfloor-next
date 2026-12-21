"""A CLI request in one project and two browsers on the same disposable host."""
import json
import subprocess


def check(h, project, fresh, root):
    prompt = "Choose a report layout and a date range for the finance team."
    turn = h.cli("run", project["id"], "ask", prompt)
    waiting = h.await_input(turn, lambda row: row["questions"])
    batch, = waiting["questions"]
    assert batch["status"] == "pending" and len(batch["fields"]) == 2
    data = dict(project=project["id"], other=fresh["id"], turn=turn, batch=batch["id"])
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--questions-ui", json.dumps(data)],
                   check=True, timeout=120)
    done = h.wait_for(turn, "complete")
    sent, = done["questions"]
    assert sent["id"] == batch["id"] and sent["status"] == "sent"
    assert sent["answers"] == [{"choices": [0], "text": ""}, {"choices": [], "text": "Last quarter"}]
    assert not h.request("questions")
