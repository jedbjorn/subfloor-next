"""Only run via integration.py --research-views, with its disposable host and database.
Research in the browser: the receipt under a lead's turn, the report view, the
Research page, Check in and the lead picker, all on the Codex fixture."""
import json
import subprocess

from vault_upstream import Upstream, route


def check(h, project, fresh):
    home = h.state.parent / "fixture-codex-home"
    efforts = [{"reasoningEffort": e} for e in ("low", "medium", "high")]
    (home / "fixture-models.json").write_text(json.dumps([
        {"model": "gpt-6.2-sol", "displayName": "Sol", "description": "Fixture Sol", "isDefault": True,
         "supportedReasoningEfforts": efforts},
        {"model": "gpt-6.1-sol", "displayName": "Older Sol", "description": "Fixture",
         "supportedReasoningEfforts": efforts}]))
    fake = Upstream()
    route(h.env, fake.origin)
    h.stop()
    h.launch()
    try:
        h.request("models/available", {"provider": "codex"})
        started = h.request(f"projects/{project['id']}/runs",
                            {"kind": "ask", "prompt": "RESEARCH_LEAD Is our Rust toolchain current?"})
        row = h.wait_for(started, "complete", timeout=90)
        [receipt] = row["research"]
        fixture = dict(project=project["id"], conversation=started["conversation_id"], number=receipt["number"])
        subprocess.run(["node", "tests/research_views.mjs", str(h.port), json.dumps(fixture)],
                       check=True, timeout=300)
    finally:
        fake.close()
    runs = h.request("research")["runs"]
    assert not [r for r in runs if r["status"] in ("queued", "running")], runs
    # Save to Docs kept the report and its sources in the project's Docs.
    docs = h.sql("SELECT count(*) FROM documents WHERE body LIKE '%Rust 1.100 is the latest stable release%'"
                 " AND body LIKE '%## Sources%'")
    assert docs == "1", docs
    choice = h.request("research/leads")["choice"]
    assert choice is None, choice
    print("✓ Research views leave no run going, one saved document and the lead back on Automatic", flush=True)
