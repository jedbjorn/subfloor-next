"""Disposable browser fixture for integration.py --helpers-ui."""
import json
import subprocess


def exercise(h, project, fresh):
    endpoint = "projects/" + project["id"]
    for workload, provider, model, effort in (
        ("quick", "codex", "mini", "low"),
        ("medium", "claude", "sonnet", "medium"),
        ("big", "codex", "large", "high"),
    ):
        h.request(endpoint + "/presets", dict(
            role="DEV", workload=workload, provider=provider, model=model, effort=effort,
            fallback=dict(provider="claude", model="opus", effort="high", allow_unknown=True)
            if workload == "big" else None,
        ))
    adm = h.request(endpoint + "/runs", dict(kind="ask", role="ADM", prompt="Check the test setup"))
    h.wait_for(adm, "complete")
    old = h.request(endpoint + "/runs", dict(kind="ask", role="DEV", prompt="Before preset registration",
                    selection=dict(provider="codex", model="lead", workload="quick")))
    h.wait_for(old, "complete")
    h.sql(f"UPDATE runs SET session_parts=NULL,context_stats=context_stats-'codex_presets' WHERE id='{old['id']}'")
    fixture = dict(project=project["id"], other=fresh["id"], source=adm["conversation_id"],
                   legacy=old["conversation_id"], holds=str(h.fixture_home / "holds"))
    subprocess.run(["node", "tests/helpers.mjs", str(h.port), json.dumps(fixture)], check=True)
    receipts = h.sql("SELECT mixed_helpers FROM runs WHERE mixed_helpers IS NOT NULL")
    assert not any(key in receipts for key in ("private-brief", "private-reply", "private-snippet"))
    assert h.sql("SELECT count(*) FROM runs WHERE prompt='Fix the addition bug and run the arithmetic check.'") == "1"
    for cid in h.sql("SELECT conversation_id FROM runs WHERE mixed_helpers IS NOT NULL").splitlines():
        h.request("state?conversation=" + cid, remote=h.USER, status=404)
