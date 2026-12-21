"""Disposable browser test for integration.py --notify-ui, with the local TLS sink."""
import json
import subprocess
import uuid

import dependabot as bot


def exercise(h, project):
    pid = project["id"]
    repo = "example/calculator"
    base = f"projects/{pid}"
    # A phone opening a review without a project selector must select the
    # owning project even when another project opens by default.
    h.sql(f"UPDATE projects SET created_at=now() - interval '1 day' WHERE id <> '{pid}'")
    assert h.request("state", remote=h.OWNER)["project_id"] != pid
    h.request(base + "/github", {"revision": 0, "repository": repo, "ci": "off", "required": []})
    bot.scenario(h, repo, [bot.alert(repo, 17), bot.alert(repo, 18, manifest="tools/package-lock.json")], [])
    h.request("maintenance", {"revision": 0, "lead": {"provider": "codex", "model": "maintenance", "effort": "high"}})

    def saved():
        return next(p for p in h.request("maintenance")["projects"] if p["id"] == pid)

    p = saved()
    h.request(base + "/maintenance", {
        **{key: p[key] for key in ("revision", "github_revision", "environment_revision")},
        "operation": "set", "mode": "prepare", "request_id": str(uuid.uuid4()), "model_revision": 1,
    })

    def browser(phase, **data):
        args = {"project": pid, "repo": str(h.repo), "owner": h.OWNER, "member": h.USER, **data}
        subprocess.run(["node", "tests/notify.mjs", str(h.port), phase, json.dumps(args)], check=True)

    def review(number, kind, status):
        p = saved()
        item = next(i for i in p["items"] if i["number"] == number)
        assert item["state"] == kind
        last = p["notify"]["last"]
        assert last["kind"] == kind and last["status"] == status and last["at_ms"] > 0
        link = h.notify.requests[-1]["click"]
        assert link == f"https://{h.HOST}/?review={item['run_id']}"
        return {"click": link, "run": item["run_id"], "conversation": item["conversation_id"]}

    assert not saved()["notify"]["enabled"] and not h.notify.requests
    browser("enable", revision=saved()["notify"]["revision"])
    assert len(h.notify.requests) == 1
    h.notify.mode = "malformed"
    browser("blocked", **review(17, "integration", "accepted"))
    assert len(h.notify.requests) == 2
    failed = review(18, "blocked", "unconfirmed")
    h.notify.profile.rename(h.notify.profile.with_suffix(".removed"))
    browser("paused", **failed)
    assert not saved()["notify"]["enabled"] and len(h.notify.requests) == 2
