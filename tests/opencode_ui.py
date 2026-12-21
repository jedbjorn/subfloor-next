"""Browser checks on the disposable calculator, a fake ACP child and simulated Serve."""
import json
import subprocess

import drive


def check(h, project, fresh):
    pid = project["id"]
    url = f"projects/{pid}"
    h.request(url, {**project, "mode": "team"})
    target = next(e for e in h.request(url + "/environments")["environments"] if e["id"] == project["machine_id"])
    h.request(url + "/environments", {"action": "configure", "id": target["id"],
              "revision": target["settings_revision"], "verify": h.CHECK,
              "live_drive": drive.HTTP, "activate": True, "packs": []})
    fixture = {"project": pid, "other": fresh["id"], "guest": h.USER, "repo": str(h.repo)}

    def browser(mode):
        subprocess.run(["node", "tests/opencode.mjs", str(h.port), json.dumps(fixture), mode], check=True)

    browser("enabled")
    assert not h.request("state?project=" + fresh["id"])["presets"]
    assert not h.request("state", remote=h.USER)["presets"]
    assert "a - b" in (h.repo / "calculator.py").read_text()
    account = h.state / "profiles/local/opencode/account.json"
    settings = json.loads(account.read_text())
    settings["models"] = ["office-8108", "r" * 123]
    account.write_text(json.dumps(settings))
    browser("removed")
    h.stop()
    h.env.pop("SF_OPENCODE")
    h.launch()
    browser("disabled")
    assert not h.request("state?project=" + pid)["presets"]
