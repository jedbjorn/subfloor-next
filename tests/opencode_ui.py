"""Browser checks on the disposable calculator, a fake ACP child and simulated Serve."""
import json
import subprocess

import drive
import opencode


def check(h, project, fresh):
    pid = project["id"]
    url = f"projects/{pid}"
    h.request(url, {**project, "mode": "small"})
    target = next(e for e in h.request(url + "/environments")["environments"] if e["id"] == project["machine_id"])
    h.request(url + "/environments", {"action": "configure", "id": target["id"],
              "revision": target["settings_revision"], "verify": h.CHECK,
              "live_drive": drive.HTTP, "activate": True, "packs": []})
    fixture = {"project": pid, "other": fresh["id"], "guest": h.USER, "repo": str(h.repo)}

    def browser(mode):
        subprocess.run(["node", "tests/opencode.mjs", str(h.port), json.dumps(fixture), mode], check=True)

    browser("add-key")
    browser("enabled")
    assert not h.request("state?project=" + fresh["id"])["presets"]
    assert not h.request("state", remote=h.USER)["presets"]
    assert "a - b" in (h.repo / "calculator.py").read_text()
    # A hand-written plaintext key file from before the vault: found and imported.
    old = opencode.legacy(h.state / "profiles/local/opencode", provider="legacy-llm", key="legacy-fixture-private",
                          models=("office-9",))
    browser("import")
    assert not old.exists() and not h.request("vault/import")["found"]
    imported = next(e for e in h.request("vault")["entries"] if e["alias"] == "legacy-llm")
    assert imported["kind"] == "openai-compatible" and imported["models"] == ["office-9"]
    entry = next(e for e in h.request("vault")["entries"] if e["alias"] == "demo")
    h.request("vault/entries/" + entry["id"], {"revision": entry["revision"], "models": ["office-8108", "r" * 123]})
    browser("removed")
    h.stop()
    h.env["SF_OPENCODE"] = "off"
    h.launch()
    browser("disabled")
    assert not h.request("state?project=" + pid)["presets"]
