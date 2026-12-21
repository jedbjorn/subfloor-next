"""Browser fixtures for local feature placement and explicit PLN proposals."""
import json
from pathlib import Path
import subprocess


def exercise(h, project, fresh):
    url = "projects/" + project["id"]
    solo = "projects/" + fresh["id"]
    api = h.request
    api(url, {**project, "mode": "team"})
    api(url + "/presets", {"role": "PLN", "workload": "medium", "provider": "codex",
                          "model": "planning-fixture", "effort": "high"})
    api("preferences", {"theme": "Light", "style": "Light"}, remote=h.USER)

    def stream(name, purpose, project=url):
        return api(project + "/streams", {"name": name, "purpose": purpose})["id"]

    def card(sid, title, project=url, **kw):
        return api(project + "/features", {"title": title, "stream_id": sid, "status": "next", **kw})["id"]

    single = stream("Solo project", "Single operator", solo)
    card(single, "First feature", solo)
    card(single, "Second feature", solo)
    core = stream("Core Platform", "Work across the product")
    routing = stream("Model routing", "Provider selection, fallback and quota limits")
    docs = stream("Documents", "Editing and publishing Markdown")
    card(routing, "Switch providers")
    card(routing, "Usage by model")
    outside = card(docs, "Save an answer")
    a = card(core, "Verify a build", summary="Run the saved project check.", status="in_progress")
    b = card(core, "Verify a patch", blockers=[a], status="near_term")
    c = card(core, "Invite a teammate", status="shipped")
    d = card(core, "Permission checks", status="retired")
    design = api(url + "/docs", {"feature_id": b, "title": "Verification notes",
                                  "kind": "doc", "body": "PRIVATE_NOTES"})["id"]
    large = stream("Back catalog", "Imported work")
    h.sql(f"""INSERT INTO features(project_id,stream_id,title,status)
              SELECT '{project['id']}','{large}',n,'retired' FROM generate_series(1,81) n""")
    children = [
        {"name": "Verification", "purpose": "Check builds, patches and access.", "features": [a, b, d]},
        {"name": "Invitations", "purpose": "Invite people to a project.", "features": [c]},
    ]
    data = {"pid": project["id"], "solo": fresh["id"], "single": single, "guest": h.USER,
            "repo": str(h.repo), "core": core, "routing": routing, "docs": docs, "large": large,
            "children": children, "reply": str(Path(h.env["CODEX_HOME"]) / "split-reply")}
    subprocess.run(["node", "tests/streams.mjs", str(h.port), json.dumps(data)], check=True)
    prompt = (Path(h.env["CODEX_HOME"]) / "split-input").read_text()
    assert a in prompt and d in prompt and "Run the saved project check." in prompt
    assert "PRIVATE_NOTES" not in prompt and outside not in prompt and "Save an answer" not in prompt
    assert api(url + "/docs/" + design)["feature_id"] == b
    assert not api("state?project=" + project["id"], remote=h.USER)["conversations"]
    assert h.sql("SELECT count(*) FROM stream_splits") == "4"
