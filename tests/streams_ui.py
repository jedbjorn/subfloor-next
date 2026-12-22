"""Browser fixtures for local feature placement and explicit PLN proposals."""
import json
from pathlib import Path
import subprocess


def grouping(h):
    """Two projects of their own for the lists read by stream: one with streams, one with none."""
    api = h.request
    def project(name):
        return api("projects", {"path": str(h.repo.parent / name), "create": True})["id"]

    pid = project("grouped")
    url = "projects/" + pid
    billing, search, reports = (api(url + "/streams", {"name": name, "purpose": "Work on " + name})["id"]
                                for name in ("Billing", "Search", "Reports"))
    own, shared = (api(url + "/decisions", {"body": body})["id"]
                   for body in ("Invoices are numbered per customer", "Exports are CSV first"))
    api(url + "/decisions", {"body": "Keep one currency per account"})
    for body in ("Charge tax by delivery address", "Round to two places"):
        h.sql(f"INSERT INTO decisions(project_id,author,body,status) VALUES('{pid}','local','{body}','proposed')")

    # Numbered as listed. The plan lists the last change first, so the list order is not the page's.
    cards = [api(url + "/features", {"title": title, "stream_id": stream, "status": status, "decisions": linked})["id"]
             for title, stream, status, linked in (
                 ("Export invoices", billing, "next", [own, shared]), ("Saved views", search, "next", [shared]),
                 ("Monthly summary", reports, "next", []), ("Colour theme", None, "next", []),
                 ("Refund a payment", billing, "next", []), ("Search by date", search, "in_progress", []),
                 ("Old price list", billing, "retired", []), ("Legacy filters", search, "retired", []))]
    for title, feature, resolved in (
            ("Check tax rounding", cards[0], False), ("Confirm result order", cards[1], False),
            ("Check rounding again", cards[4], False), ("Pick a licence", None, False),
            ("Check the date picker", cards[5], True)):
        api(url + "/flags", {"title": title, "body": "", "feature_id": feature, "resolved": resolved})
    # The plan lists the last one saved first. The page reads by feature, specs before docs.
    for title, kind, feature in (
            ("Search notes", "doc", cards[1]), ("Refund spec", "spec", cards[4]), ("Style guide", "doc", None),
            ("Invoice export notes", "doc", cards[0]), ("Theme ideas", "doc", cards[3]),
            ("Invoice export spec", "spec", cards[0]), ("Release checklist", "doc", None)):
        api(url + "/docs", {"feature_id": feature, "title": title, "kind": kind, "body": "About " + title.lower() + "."})

    plain = project("plain")
    url = "projects/" + plain
    first, second = (api(url + "/features", {"title": title, "stream_id": None, "status": "next"})["id"]
                     for title in ("Tidy the home page", "Write the first guide"))
    api(url + "/flags", {"title": "Check the footer links", "body": "", "feature_id": first, "resolved": False})
    api(url + "/flags", {"title": "Confirm the licence text", "body": "", "feature_id": None, "resolved": False})
    for body in ("Keep the site static", "One page per guide"):
        api(url + "/decisions", {"body": body})
    for title, feature in (("Guide outline", second), ("Launch notes", None), ("Home page copy", first)):
        api(url + "/docs", {"feature_id": feature, "title": title, "kind": "doc", "body": "About " + title.lower() + "."})
    return {"grouped": pid, "plain": plain}


def exercise(h, project, fresh):
    url = "projects/" + project["id"]
    solo = "projects/" + fresh["id"]
    api = h.request
    api(url, {**project, "mode": "small"})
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
    data = {"pid": project["id"], "solo": fresh["id"], "single": single, "guest": h.USER, **grouping(h),
            "repo": str(h.repo), "core": core, "routing": routing, "docs": docs, "large": large,
            "children": children, "reply": str(Path(h.env["CODEX_HOME"]) / "split-reply")}
    subprocess.run(["node", "tests/streams.mjs", str(h.port), json.dumps(data)], check=True)
    prompt = (Path(h.env["CODEX_HOME"]) / "split-input").read_text()
    assert "Verify a build" in prompt and "Permission checks" in prompt and a not in prompt and "Run the saved project check." in prompt
    assert "PRIVATE_NOTES" not in prompt and outside not in prompt and "Save an answer" not in prompt
    assert api(url + "/docs/" + design)["feature_id"] == b
    assert not api("state?project=" + project["id"], remote=h.USER)["conversations"]
    assert h.sql("SELECT count(*) FROM stream_splits") == "4"
