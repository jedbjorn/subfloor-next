"""Disposable project, per-login catalogs and fixture providers for --select-model."""
import json
import subprocess


def exercise(h, project, fresh):
    pid = project["id"]
    path = "projects/" + pid
    h.request(path, {**project, "mode": "small"})
    for preset in [
        dict(role="PLN", workload="question", provider="claude", model="sonnet", effort="low",
             fallback=dict(provider="codex", model="backup", effort="medium", allow_unknown=True)),
        dict(role="PLN", workload="big", provider="codex", model="planner", effort="high"),
        dict(role="DEV", workload="medium", provider="claude", model="project-lead", effort="high"),
        dict(role="DEV", workload="quick", provider="opencode", model="demo/office-8107"),
    ]:
        h.request(path + "/presets", preset)
    original = h.request("state?project=" + pid)["presets"]
    catalog = dict(models=[
        dict(id="gpt-6.3-astra", efforts=["medium", "xhigh"]),
        dict(id="gpt-6.3-luna", efforts=["low"]),
    ])
    h.sql(f"UPDATE operators SET codex_cache='{json.dumps(catalog)}', codex_checked_at=now() WHERE login='local'")
    h.request("connections/profile", {"login": h.USER})
    fixture = dict(project=pid, other=fresh["id"], repo=project["path"], guest=h.USER)
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--select-model", json.dumps(fixture)], check=True)
    assert h.request("state?project=" + pid)["presets"] == original
    assert not h.request("state?project=" + pid, remote=h.USER)["presets"]
    assert not h.request("state?project=" + fresh["id"])["presets"]
    assert h.sql("SELECT count(*) FROM runs WHERE kind='ask' AND status='complete'") == "5"
    assert h.sql("SELECT count(*) FROM runs WHERE model_override AND lead_policy IS NULL") == "4"
    assert h.sql("SELECT count(*) FROM runs WHERE NOT model_override AND lead_policy IS NOT NULL") == "1"
