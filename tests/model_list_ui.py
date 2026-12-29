"""Each harness's own model list in the lead editors, for --model-list."""
import json
from pathlib import Path
import subprocess

SIGNED_OUT = "Sign in under Connections to list models."


def exercise(h, project, fresh):
    pid = project["id"]
    claude = Path(h.env["CLAUDE_CONFIG_DIR"])
    codex = Path(h.env["CODEX_HOME"])
    listed = h.request("models/available")
    text = json.dumps(listed)
    assert "discard-me" not in text and "sensitive@" not in text and "resolvedModel" not in text
    first = listed["claude"]
    assert first["status"] == "live" and first["reason"] is None and first["fetched_at"] <= listed["now"]
    assert [m["id"] for m in first["models"]] == ["opus", "sonnet", "haiku"]
    assert first["default"] == {"id": "claude-fixture-large", "label": "Default (recommended)",
                                "description": "Fixture Large · Everyday work",
                                "efforts": ["low", "medium", "high", "xhigh", "max"]}
    assert first["models"][2] == {"id": "haiku", "label": "Haiku", "description": "Fixture Small · Quick answers",
                                  "efforts": ["low"]}
    assert listed["codex"]["status"] == "live"
    assert listed["codex"]["models"] == [{"id": "owner-model", "label": "Owner Model",
                                          "description": "Fixture model for this account",
                                          "efforts": ["low", "medium", "high"]}]
    # The Codex list persists in the operator's cache, as Refresh in Status does.
    assert h.request("models")["cache"]["data"]["models"][0]["label"] == "Owner Model"
    # Cached: a second read does not start the CLI again.
    (claude / "fixture-models.json").write_text(json.dumps([dict(
        value="fable", name="Fable", resolved="claude-fixture-xl", description="Fixture XL · Hard problems")]))
    assert h.request("models/available")["claude"] == first
    (claude / "fixture-models.json").unlink()
    h.request("models/available", {"provider": "opencode"}, status=400)
    # A member has a separate profile, list and cache.
    h.request("connections/profile", {"login": h.USER})
    guest = h.request("models/available", remote=h.USER)
    assert [m["id"] for m in guest["codex"]["models"]] == ["guest-model"]

    h.request("projects/" + pid + "/presets", dict(role="REV", workload="question", provider="claude",
                                                   model="retired-model", effort="high"))
    fixture = dict(project=pid, claude=str(claude), codex=str(codex))
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--model-list", json.dumps(fixture)], check=True)
    presets = {p["role"]: p for p in h.request("state?project=" + pid)["presets"] if p["workload"] == "question"}
    lead = lambda p: (p["provider"], p["model"], p["effort"])
    assert lead(presets["DEV"]) == ("claude", "sonnet", "medium"), presets["DEV"]
    assert lead(presets["REV"]) == ("claude", "retired-model", "high"), presets["REV"]
    assert lead(presets["PLN"]) == ("claude", "typed-new-model", "low"), presets["PLN"]
    assert lead(presets["ADM"]) == ("codex", "owner-model", "high"), presets["ADM"]

    # Signing out empties the list with a fixed reason. A missing CLI is not an error either.
    (claude / "fixture-signed-out").touch()
    out = h.request("models/available", {"provider": "claude"})["claude"]
    assert out == {"status": "unavailable", "fetched_at": None, "reason": SIGNED_OUT, "default": None, "models": []}
    (claude / "fixture-signed-out").unlink()
    (codex / "fixture-signed-out").touch()
    out = h.request("models/available", {"provider": "codex"})["codex"]
    assert out["status"] == "unavailable" and out["reason"] == SIGNED_OUT
    (codex / "fixture-signed-out").unlink()
    assert h.request("models/available", {"provider": "claude"})["claude"]["status"] == "live"
    print("✓ Live Claude Code and Codex lists, per-login cache, refresh, sign-out and the saved IDs", flush=True)
