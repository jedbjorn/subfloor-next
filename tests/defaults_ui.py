"""Personal delivery choices on isolated desktop and phone clients."""
import json
import subprocess

from drive import HTTP


def exercise(h, project, fresh):
    pid = project["id"]
    path = "projects/" + pid
    h.request(path, {**project, "mode": "small"})
    h.request(path + "/presets", dict(role="DEV", workload="quick", provider="codex", model="mini", effort="low"))
    h.request(path + "/presets", dict(role="REV", workload="medium", provider="claude", model="sonnet"))
    h.request(path + "/features", dict(title="Add both invoice amounts", status="next",
                                       criteria="Two plus three returns five."))
    fixture = dict(project=pid, other=fresh["id"], drive=HTTP, repo=project["path"], guest=h.USER)
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--defaults-ui", json.dumps(fixture)], check=True)
    state = h.request("state?project=" + pid)
    assert len(state["sprints"]) == 1
    sprint = h.wait_for(state["sprints"][0], "verified")
    assert sprint["delivery"]["stage"] == "concluded"
    assert sprint["delivery"]["rounds"][-1]["drive"]["passed"]
    assert not h.request("state?project=" + pid, remote=h.USER)["delivery_defaults"]["quick"]["review"]
    assert not h.request("state?project=" + fresh["id"])["delivery_defaults"]["quick"]["review"]
    assert h.sql("SELECT count(*) FROM runs WHERE kind='ask'") == "1"
    assert h.sql("SELECT count(*) FROM runs WHERE kind='build'") == "5"
