"""Numbered planning records on a synthetic, isolated Linux host."""
import json
import subprocess
import uuid


def exercise(h, project, fresh):
    api = h.request
    pid = project["id"]
    path = "projects/" + pid
    other = "projects/" + fresh["id"]
    api(path, {**project, "name": "Field notes and team invoices", "mode": "small"})

    def add(endpoint, **row):
        return api(path + "/" + endpoint, row)

    stream = add("streams", name="Saved views", purpose="Keep a filter between visits.")
    studio = add("streams", name="Navigation " + "and hints " * 7, purpose="Help people find a saved view.")
    ruling = add("decisions", body="Keep team views private by default.")
    title = "Filters / client & region (EU)"
    first = add("features", title=title, status="next", stream_id=stream["id"])
    second = add("features", title=title, status="next", stream_id=stream["id"],
                 blockers=[first["id"]], decisions=[ruling["id"]])
    long_name = "Reçus · العربية " + "x" * 130 + ' <img src="/untrusted" onerror="alert(1)"> \u202e[EU]'
    long_card = add("features", title=long_name, status="next", stream_id=studio["id"])
    old = add("features", title="Reopen yesterday’s filters", status="brainstorm")
    duplicate = api(other + "/features", dict(title=title, status="next"))
    assert first["number"] == duplicate["number"] and first["id"] != duplicate["id"]
    initial = add("docs", title="Filter defaults", kind="spec", feature_id=old["id"],
                  body="# Saved filters\n\nRestore the most recent selection.")
    draft = add("docs", title="Filter defaults", kind="spec", feature_id=second["id"],
                body="# Region selection\n\nKeep all selected regions.")
    hostile = add("docs", title=long_name, kind="spec", feature_id=long_card["id"], body="Literal title.")
    guide = add("docs", title="Finding a saved view", kind="doc", body="Open the filter menu.")
    review = add("runs", kind="ask", role="REV", prompt="", request_id=str(uuid.uuid4()),
                 spec_review={"document_id": initial["id"], "revision": 1})
    h.wait_for(review, "complete", project=pid)
    work = add("runs", kind="build", prompt="Preserve the last view\nPrivate instructions", feature_id=old["id"])
    h.wait_for(work, "verified", project=pid)
    renamed = add("features", id=old["id"], revision=1, title="Save a reusable view", status="brainstorm")
    current = add("docs", id=initial["id"], revision=1, title="Team filter defaults",
                  kind="spec", feature_id=second["id"], body="# Team filters\n\nOnly share a view on request.")
    flag = add("flags", title="Filter missing on reload", body="Open the board twice.", feature_id=second["id"])
    add("flags", title=long_name, body="Literal flag.", feature_id=long_card["id"])
    # An older linked decision must stay visible and survive edits after
    # more than 500 rulings. The editor cannot change those links.
    h.sql(f"""INSERT INTO decisions(project_id,author,body,status)
              SELECT '{pid}','local','Archived comparison '||i,'active' FROM generate_series(1,500) i""")
    active = add("decisions", body="# Offline use\n\nKeep the last filter locally.")
    h.sql(f"INSERT INTO feature_decisions(feature_id,decision_id) VALUES('{second['id']}','{active['id']}')")
    # A proposal to replace it, as a v1 import leaves one. Nothing else waits for an approval.
    seeded = h.sql(f"""INSERT INTO decisions(project_id,author,body,status,supersedes)
                       VALUES('{pid}','{h.USER}',E'# Offline use\\n\\nAsk before sharing.','proposed','{active['id']}')
                       RETURNING id""").split()[0]
    decisions = api("state?project=" + pid)["decisions"]
    proposal = next(dict(id=d["id"], number=d["number"], title=d["title"]) for d in decisions if d["id"] == seeded)
    assert len(decisions) == 503 and any(d["id"] == ruling["id"] for d in decisions)
    data = dict(pid=pid, other=fresh["id"], duplicate=duplicate, first=first, second=second,
                longCard=long_card, longName=long_name, stream=stream, studio=studio,
                initial=initial, current=current, draft=draft, hostile=hostile, guide=guide, renamed=renamed, work=work,
                flag=flag, ruling=ruling, active=active, proposal=proposal)
    subprocess.run(["node", "tests/references.mjs", str(h.port), json.dumps(data)], check=True)
    plan = api(path + "/plan")
    updated, = [f for f in plan["features"] if f["id"] == second["id"]]
    assert set(updated["decisions"]) == {ruling["id"], proposal["id"]}
    assert updated["blockers"] == [first["id"]]
    assert updated["stream_id"] == studio["id"]
    assert h.sql("SELECT count(*) FROM runs") == "2"
    assert not api(path + "/plan", remote=h.USER)["runs"]
    assert not api(path + "/docs/" + initial["id"] + "/reviews", remote=h.USER)["reviews"]
