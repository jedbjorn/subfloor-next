"""Disposable model catalog, two logins and a held queue for --starters."""
import json
import subprocess


def check(ctx, project, other):
    request = ctx.request
    pid = project["id"]
    path = "projects/" + pid
    presets = path + "/presets"
    fill = presets + "/fill"
    preview = {"user": ctx.USER, "project": pid, "presets": []}
    batch = [{"role": role, "workload": workload, "provider": "codex", "model": "personal"}
             for role in ("DEV", "REV", "PLN", "ADM")
             for workload in ("big", "medium", "quick", "question")]
    body = {"preview": preview, "additions": batch}
    request(fill, body, status=409)
    request(f"projects/{other['id']}/presets/fill", body, remote=ctx.USER, status=404)
    for invalid in [batch[:-1], batch[:-1] + [batch[0]], batch[:-1] + [{**batch[-1], "model": "--arg"}],
                    batch[:-1] + [{**batch[-1], "fallback": {"provider": "claude", "allow_unknown": True}}]]:
        request(fill, {**body, "additions": invalid}, remote=ctx.USER, status=400)
        assert not request("state", remote=ctx.USER)["presets"]
    assert request(fill, body, remote=ctx.USER)["added"] == 16
    assert request(fill, body, remote=ctx.USER)["added"] == 0
    request(presets, {**batch[0], "model": "other", "preview": {**preview, "user": "local"}}, remote=ctx.USER, status=409)
    assert not request("state")["presets"]

    # Queue a host-default request before setup to exercise captured choices.
    def ask(prompt, **extra):
        return request(path + "/runs", {"kind": "ask", "prompt": prompt, "selection": {"workload": "big"}, **extra})
    active = ask("Long running")
    ctx.await_input(active)
    queued = ask("Before setup")
    ctx.wait_for(queued, "queued")
    custom = {"role": "ADM", "workload": "question", "provider": "codex", "model": "personal",
              "effort": "low", "fallback": {"provider": "claude", "model": "sonnet", "effort": "high", "allow_unknown": True}}
    request(presets, custom)
    catalog = {"models": [{"id": name, "efforts": ["high", "medium"]} for name in
                           ["gpt-6.9-astra", "gpt-6.10-astra", "gpt-6.3-sol", "gpt-6.3-luna", "gpt-8-astra-preview"]]}
    ctx.sql(f"UPDATE operators SET codex_cache='{json.dumps(catalog)}', codex_checked_at=now() WHERE login='local'")
    fixture = {"project": pid, "custom": custom, "other": other["id"], "queued": queued["conversation_id"]}
    subprocess.run(["node", "tests/browser.mjs", str(ctx.port), "--starters", json.dumps(fixture)], check=True)
    assert request("models")["cache"]["data"]["models"] == catalog["models"]
    assert all(p["model"] == "personal" for p in request("state", remote=ctx.USER)["presets"])
    assert not request("state?project=" + other["id"])["presets"]
    request("runs/" + active["id"] + "/cancel", {})
    old = ctx.wait_for(queued, "complete")
    assert old["model"] is None and old["lead_policy"] is None
    same = ask("Continue", conversation_id=queued["conversation_id"],
               selection={"workload": "big", "continue_from": old["id"]})
    assert ctx.wait_for(same, "complete")["model"] is None
    new = ctx.wait_for(ask("After setup"), "complete")
    assert new["model"] == "gpt-6.10-astra" and new["lead_policy"]["fallback"]["model"] == "opus"
    print("✓ Atomic fill, replay, member boundaries, queued and continuing lead, new launch routing", flush=True)
