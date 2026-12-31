"""Fresh-start handoff from a synthetic archive into disposable Next projects."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import http.client
import json
from pathlib import Path
import sqlite3
import shutil
import uuid

from legacy_export import LONG_TITLE, ODD_CHANGES, ODD_PREDICTED, fixture, invoke, odd_fixture


def upload(host, path, body, status=200, token=None):
    """Send actual file bytes. Decoding and re-encoding would hide discrepancies."""
    connection = http.client.HTTPConnection("127.0.0.1", host.port, timeout=15)
    headers = {"Content-Type": "application/json", **host.owner_headers()}
    if token is not None:
        headers["X-Legacy-Preview"] = token
    connection.request("POST", "/api/" + path, body, headers)
    response = connection.getresponse()
    content = response.read()
    connection.close()
    assert response.status == status, (path, status, response.status, content[:300])
    assert response.headers["cache-control"] == "no-store"
    return json.loads(content)


def original(directory):
    directory.mkdir()
    backup = directory / "legacy-backup.db"
    fixture(backup)
    with sqlite3.connect(backup) as db:
        db.execute("UPDATE documents SET body=? WHERE document_id=6",
                   ("# Canonical body\r\n" + "Large Markdown café\r\n" * 8000,))
    before = backup.read_bytes()
    output = directory / "knowledge.json"
    result = invoke(backup, "--output", output, "--source-name", "Archived interface")
    assert result.returncode == 0, result.stderr
    content = output.read_bytes()
    assert len(content) > 128 * 1024
    assert json.loads(content)["source"]["sha256"] == hashlib.sha256(before).hexdigest()
    return content, before


def invalid(host, base, content):
    path = base + "preview"
    source = json.loads(content)
    for payload in [
        b"SQLite format 3\0", content[:-100], content + b"{}",
        b'{"version":1,' + content[1:], json.dumps(list(source.values())).encode(),
    ]:
        upload(host, path, payload, 400)
    upload(host, path, b"x" * (16 * 1024 * 1024 + 1), 413)
    for query in ("?activate=1", "?activate=True", "?path=backup", "?activate=false&activate=true"):
        upload(host, path + query, content, 400)
    for patch in (
        {"format": "SUBFLOOR-V1-KNOWLEDGE"}, {"version": True}, {"path": "private.sqlite"},
        {"roles": ["DEV"]}, {"source": {**source["source"], "sha256": "z" * 64}},
        {"source": list(source["source"].values())},
        {"skipped": {**source["skipped"], "skills": -1}},
        {"blockers": source["blockers"] * 2},
        {"blockers": source["blockers"] + [{"feature_id": 1, "blocker_id": 3}]},
        {"blockers": [{"feature_id": 3, "blocker_id": 999}]},
        {"blockers": [{"feature_id": 3, "blocker_id": 1}] * 10001},
        {"decisions": [{**source["decisions"][2], "id": n} for n in range(1, 5002)]},
        {k: [] for k in ("streams", "features", "documents", "decisions", "flags", "tasks", "blockers")},
    ):
        host.request(path, {**source, **patch}, status=400)
    for category, patch in (
        ("streams", {"name": source["streams"][1]["name"].upper()}),
        ("streams", {"status": "ACTIVE"}), ("features", {"id": 0}),
        ("features", {"id": 2}), ("features", {"stream_id": 99}),
        ("features", {"id": "1"}), ("features", {"id": True}),
        ("features", {"status": "NEXT"}), ("features", {"summary": "\0"}),
        ("features", {"title": "ü" * 121}), ("features", {"sort_order": 2**53}),
        ("documents", {"id": 2**53}), ("documents", {"body": "\0"}),
        ("documents", {"title": " "}), ("documents", {"kind": "template"}),
        ("documents", {"frozen": 1}), ("documents", {"superseded_by": 1}),
        ("documents", {"retired": False}), ("documents", {"seq": 2}),
        ("documents", {"feature_id": 99}), ("documents", {"shell_id": 1}),
        ("flags", {"resolved": "false"}), ("flags", {"parent_id": 2}),
        ("flags", {"priority": "high"}), ("flags", {"feature_id": 99}),
        ("tasks", {"feature_id": 99}), ("tasks", {"document_id": 99}), ("tasks", {"title": "x" * 241}),
        ("tasks", {"seq": 1}), ("tasks", {"status": "ready"}),
        ("decisions", {"priority": "high"}), ("decisions", {"supersedes": 2}),
        ("decisions", {"document_id": 99}), ("decisions", {"decision_date": "x" * 1025}),
        ("decisions", {"decision": " "}), ("decisions", {"accepted_by": "other"}),
    ):
        rows = source[category]
        host.request(path, {**source, category: [{**rows[0], **patch}, *rows[1:]]}, status=400)
    for change in ({"kind": "task", "id": 99, "field": "title", "change": "empty"},
                   {"kind": "task", "id": 1, "field": "title", "change": "removed"}):
        host.request(path, {**source, "conversions": [change]}, status=400)
    del source["documents"][1]["superseded_by"]  # nullable but required
    host.request(path, source, status=400)
    print("✓ Strict typed file, field and body limits, no SQLite, unknown fields, broken links or cycles")


def state_checks(host, url, receipt, source):
    call = host.request
    pid = url.split("/")[1]
    mapping = {(i["kind"], i["source_id"]): i for i in receipt["items"]}

    def target(kind, ident):
        return None if ident is None else str(uuid.UUID(mapping[kind, ident]["id"]))

    assert len(mapping) == len(receipt["items"]) == 92
    assert not any("text" in row or "body" in row for row in receipt["items"])
    assert "Canonical body" not in json.dumps(receipt)
    # Live decision names are projected for the owner. Never copy a ruling,
    # even a one-line name, into durable transfer metadata.
    decision = source["decisions"][1]
    assert decision["rationale"] not in json.dumps(receipt)
    assert decision["decision"] == mapping["decision", decision["id"]]["title"]
    ledger = host.sql(f"""SELECT jsonb_agg(to_jsonb(l)||to_jsonb(n)) FROM legacy_items l
                        JOIN legacy_numbers n USING(import_id,kind,source_id) WHERE l.import_id='{receipt["id"]}'""")
    assert decision["decision"] not in ledger and decision["rationale"] not in ledger
    assert receipt["skipped"] == source["skipped"]
    assert mapping["document", 1]["superseded_by"] == 2 and mapping["document", 1]["retired"]
    assert mapping["decision", 1]["status"] == "superseded"
    assert mapping["decision", 2]["supersedes"] == 1 and mapping["decision", 2]["document_id"] == 2
    assert mapping["flag", 2]["parent_id"] == 1
    state = call("state?project=" + pid)
    assert not state["conversations"] and not state["runs"] and not state["sprints"]
    decisions = {d["id"]: d for d in state["decisions"]}
    assert len(decisions) == 2 and target("decision", 1) not in decisions
    for d in source["decisions"][1:]:
        item = decisions[target("decision", d["id"])]
        assert d["decision"] in item["body"] and d["rationale"] in item["body"]
        assert item["status"] == ("active" if receipt["activate"] else "proposed")
        # Stored, and never shown to a project's only member.
        assert host.sql(f"SELECT coalesce(accepted_by,'') FROM decisions WHERE id='{item['id']}'") \
            == ("local" if receipt["activate"] else "") and item["author"] is None and "accepted_by" not in item
    plan = call(url + "/plan")
    by_id = {row["id"]: row for group in ("docs", "features", "streams", "flags") for row in plan[group]}
    by_id.update(decisions)
    for row in mapping.values():
        label = row["next"]
        assert label["number"] > 0 and label["title"]
        if row["id"] in by_id:
            target_row = by_id[row["id"]]
            expected = {"number": target_row["number"], "title": target_row.get("name", target_row.get("title"))}
            if row["kind"] in ("document", "task"):
                expected["revision"] = 1
            assert label == expected
    assert "EXCLUDED_" not in json.dumps([state, plan, receipt])
    assert not plan["runs"]
    assert len(plan["docs"]) == 78 and all("body" not in doc for doc in plan["docs"])
    for row in source["streams"]:
        current = next(x for x in plan["streams"] if x["id"] == target("stream", row["id"]))
        assert row["name"] == current["name"] and row["standing"] in current["purpose"]
    for row in source["features"]:
        ident = row["id"]
        current = next(x for x in plan["features"] if x["id"] == target("feature", ident))
        assert current["title"] == row["title"] and current["status"] == row["status"]
        assert current["stream_id"] == target("stream", row["stream_id"])
        assert set(current["blockers"]) == {target("feature", b["blocker_id"]) for b in source["blockers"]
                                            if b["feature_id"] == ident}
        assert set(current["decisions"]) == {target("decision", d["id"]) for d in source["decisions"][1:]
                                             if receipt["activate"] and d["feature_id"] == ident}
    for row in source["flags"]:
        current = next(x for x in plan["flags"] if x["id"] == target("flag", row["id"]))
        assert current["resolved"] == row["resolved"] and current["title"] == row["title"]
        assert current["priority"] == row["priority"].lower()
        assert current["feature_id"] == target("feature", row["feature_id"])
        assert row["body"] in current["body"] and row["resolution_notes"] in current["body"]
    for row in source["documents"]:
        ident = target("document", row["id"])
        current = call(url + "/docs/" + ident)
        assert current["project_id"] == pid and current["revision"] == 1
        assert current["feature_id"] == target("feature", row["feature_id"])
        for field in ("title", "kind", "retired", "frozen", "body"):
            assert current[field] == row[field]
        if current["frozen"]:
            call(url + "/docs", {**current, "body": "should fail", "frozen": False}, status=409)
        if row["id"] in (1, 2, 4, 6):
            view = call("markdown/views", {"document_id": ident, "revision": 1})
            assert view["text"] == row["body"]
            call(f"markdown/views/{view['id']}/close", {})
    checklist = call(url + "/docs/" + target("task", 1))
    assert checklist["feature_id"] == target("feature", 1) and checklist["kind"] == "doc"
    original_doc = mapping["task", 1]["document_id"]
    assert f"#{original_doc} · {mapping['document', original_doc]['title']}" in checklist["title"]
    for task in source["tasks"]:
        assert target("task", task["id"]) == checklist["id"]
        assert all(task[k] in checklist["body"] for k in ("title", "status", "description", "resolution_notes"))
    return target


def check(host, project, fresh, root):
    call, sql = host.request, host.sql
    archive = root.parent / "old workspace"
    content, backup = original(archive)
    source = json.loads(content)
    pid = project["id"]
    url = f"projects/{pid}"
    base = url + "/legacy/"
    other = f"projects/{fresh['id']}"
    other_before = call(other + "/plan")
    assert Path(project["path"]) == root and not list(root.glob("*.md"))
    (root / "calculator.py").write_text("# Unsaved edits\n")
    (root / "untracked.txt").write_text("Local notes")

    def checkout():
        return {str(p.relative_to(root)): p.read_bytes() for p in root.rglob("*") if p.is_file()}

    before = checkout()
    call("preferences", {"theme": "Light", "converter_style": "terminal"})
    settings = call(url + "/environments")
    prefs = call("state?project=" + pid)["preferences"]
    assert call(base + "report") == {"receipt": None}

    def empty():
        assert not any(call(url + "/plan").values())
        assert not call("state?project=" + pid)["decisions"]
        for table in ("streams", "features", "documents", "flags", "decisions", "legacy_imports",
                      "legacy_items", "feature_decisions", "feature_blockers"):
            assert sql(f"SELECT count(*) FROM {table}") == "0"

    invalid(host, base, content)
    call(url + "/features", {"title": "x"*150000}, status=413, raw=True)
    upload(host, base + "import", content, 400)
    preview = upload(host, base + "preview", content)
    assert preview["file_sha256"] == hashlib.sha256(content).hexdigest()
    assert preview["state"] == "preview" and not preview["activate"]
    assert preview["project"] == {"id": pid, "name": project["name"], "path": str(root)}
    assert preview["source"]["name"] == "Archived interface"
    assert preview["counts"] == {"streams": 2, "features": 4, "blockers": 2, "documents": 77,
                                 "frozen": 2, "retired": 2, "drafts": 74, "decisions": 3,
                                 "superseded": 1, "flags": 2, "open_flags": 1, "tasks": 4,
                                 "unfinished_tasks": 2, "checklists": 1, "skills": 0,
                                 "flag_documents": 0, "crowded_features": 0,
                                 "extra_documents": 0, "changed": 1}
    assert all(item["id"] is None and "next" not in item for item in preview["items"])
    assert len([item for item in preview["items"] if item["status"] == "proposed" and item["text"]]) == 2
    token = preview["token"]
    upload(host, base + "import", content + b" ", 409, token)
    upload(host, base + "import?activate=true", content, 409, token)
    upload(host, other + "/legacy/import", content, 409, token)
    # A grant change invalidates both preview and confirmation.
    sql(f"UPDATE members SET role='user' WHERE project_id='{pid}'")
    upload(host, base + "import", content, 403, token)
    call(base + "report", status=403)
    sql(f"UPDATE members SET role='admin' WHERE project_id='{pid}'")
    upload(host, base + "import", content, 409, token)
    token = upload(host, base + "preview", content)["token"]
    call(url + "/members", {"login": host.USER, "role": "admin"})
    upload(host, base + "import", content, 409, token)
    invitation = call("state", remote=host.USER)["invitations"][0]
    call("invitations/" + invitation["id"], {"action": "join"}, remote=host.USER)
    upload(host, base + "preview", content, 409)
    for action, data in [("report", None), ("preview", {}), ("import", {}), ("undo", {})]:
        call(base + action, data, remote=host.USER, status=403)
    call(url + "/members", {"login": host.USER, "role": "remove"})
    empty()
    host.stop()
    host.launch()
    upload(host, base + "import", content, 409, token)
    token = upload(host, base + "preview", content)["token"]
    # Simulate write failures and silent corruption *after* initial inserts.
    for table, fault, status in (
        ("legacy_items", "RAISE EXCEPTION 'fixture failure';", 500),
        ("legacy_items", "RETURN NULL;", 409),
        ("documents", "NEW.body='corrupt'; RETURN NEW;", 409),
    ):
        sql(f"""CREATE FUNCTION corrupt() RETURNS trigger LANGUAGE plpgsql AS $$
                 BEGIN {fault} END $$;
                 CREATE TRIGGER inject BEFORE INSERT ON {table}
                 FOR EACH ROW EXECUTE FUNCTION corrupt()""")
        upload(host, base + "import", content, status, token)
        sql(f"DROP TRIGGER inject ON {table}; DROP FUNCTION corrupt()")
        empty()
    print("✓ Owner scoped to one clean project, no writes on preview, stale, interrupted or corrupt imports")
    with ThreadPoolExecutor(2) as pool:
        receipt, retry = pool.map(lambda _: upload(host, base + "import", content, token=token), range(2))
    assert receipt == retry == call(base + "report")["receipt"]
    assert receipt["can_undo"] and receipt["state"] == "imported"
    target = state_checks(host, url, receipt, source)
    host.stop()
    host.launch()
    assert upload(host, base + "import", content, token=token) == receipt
    assert upload(host, base + "preview", content) == receipt
    assert call(base + "report", remote=host.OWNER)["receipt"] == receipt
    repeat = upload(host, base + "preview", content + b" ")
    assert repeat["topup"]["unchanged"] == 92 and not repeat["items"]
    upload(host, base + "import?activate=true", content, 409, token)
    upload(host, base + "import", content, 409, "replacement")
    call(other + "/docs/" + target("document", 1), status=404)
    call(other + "/legacy/undo", {"id": receipt["id"]}, status=409)
    call(base + "undo", {"id": receipt["id"], "force": True}, status=400)
    call(base + "undo", [receipt["id"]], status=400)
    view = call("markdown/views", {"document_id": target("document", 2), "revision": 1})
    undone = call(base + "undo", {"id": receipt["id"]})
    assert undone["state"] == "undone" and not undone["can_undo"]
    for prior, row in zip(receipt["items"], undone["items"], strict=True):
        assert row["next"]["number"] == prior["next"]["number"]
        if row["kind"] == "decision":
            assert row["next"]["title"] is None and prior["title"] not in json.dumps(undone)
        else:
            assert row["next"] == prior["next"]
    assert call(base + "report")["receipt"] == undone
    assert call(base + "undo", {"id": receipt["id"]}) == undone
    call(f"markdown/views/{view['id']}/close", {}, status=404)
    assert not any(call(url + "/plan").values())
    assert not call("state?project=" + pid)["decisions"]
    upload(host, base + "import", content, 409, token)
    print("✓ Concurrent retry and restart, 77 exact Docs, frozen protection, MD Converter, receipt and pristine undo")

    # A fresh preview and the explicit option are both necessary for activation.
    active = upload(host, base + "preview?activate=true", content)
    assert active["token"] != token and active["activate"]
    assert sum(i["status"] == "active" and i["kind"] == "decision" for i in active["items"]) == 2
    current = upload(host, base + "import?activate=true", content, token=active["token"])
    assert current["id"] != receipt["id"] and current["can_undo"]
    for prior, row in zip(receipt["items"], current["items"], strict=True):
        assert row["next"]["number"] > prior["next"]["number"]
    call(base + "undo", {"id": receipt["id"]}, status=409)
    target = state_checks(host, url, current, source)
    doc = call(url + "/docs/" + target("document", 2))
    call(url + "/docs", {**doc, "body": "Human edit"})
    call(base + "undo", {"id": current["id"]}, status=409)
    repeated = upload(host, base + "import?activate=true", content, token=active["token"])
    assert repeated == {**current, "can_undo": False}
    assert call(url + "/docs/" + doc["id"])["body"] == "Human edit"
    assert call(url + "/environments") == settings and call("state")["preferences"] == prefs
    assert call(other + "/plan") == other_before and call(other + "/legacy/report") == {"receipt": None}
    assert sql("SELECT count(*) FROM operators") == "2"  # local plus the invited test member
    for table in ("conversations", "runs", "background_jobs", "project_skills", "model_usage"):
        assert sql(f"SELECT count(*) FROM {table}") == "0"
    assert sql("SELECT count(*) FROM legacy_items") == "184"
    sql(f"UPDATE members SET role='user' WHERE project_id='{pid}'")
    upload(host, base + "import?activate=true", content, 403, active["token"])
    call(base + "report", status=403)
    call(base + "undo", {"id": current["id"]}, status=403)
    sql(f"UPDATE members SET role='admin' WHERE project_id='{pid}'")
    print("✓ Opt-in active decisions and links, edited records survive retries, settings and other project preserved")

    # A moved checkout with local edits can be chosen independently of the
    # source label. A document-only decision inherits its feature at acceptance.
    old = root.parent / "previous"
    moved = root.parent / "moved"
    shutil.copytree(root, old)
    old.rename(moved)
    moved_before = {p.relative_to(moved): p.read_bytes() for p in moved.rglob("*") if p.is_file()}
    destination = call("projects", {"path": str(moved), "name": "Moved project", "verify": "echo manual"})
    dest = f"projects/{destination['id']}"
    source["decisions"][1]["feature_id"] = None
    content = json.dumps(source).encode()
    review = upload(host, dest + "/legacy/preview", content)
    assert review["project"]["path"] == str(moved)
    saved = upload(host, dest + "/legacy/import", content, token=review["token"])
    decision = next(i for i in saved["items"] if i["kind"] == "decision" and i["source_id"] == 2)
    assert decision["feature_id"] is None and decision["linked_feature_id"] == 1
    call(f"decisions/{decision['id']}/accept", {})
    linked = next(f for f in call(dest + "/plan")["features"] if decision["id"] in f["decisions"])
    assert linked["title"] == "Search and navigation" and linked["revision"] == 2
    call(dest + "/legacy/undo", {"id": saved["id"]}, status=409)
    assert {p.relative_to(moved): p.read_bytes() for p in moved.rglob("*") if p.is_file()} == moved_before

    for change in ("sharing", "tamper", "activity", "links"):
        new = call("projects", {"path": str(root.parent / change), "create": True})
        new_pid = new["id"]
        target = f"projects/{new_pid}"
        start = upload(host, target + "/legacy/preview", content)
        saved = upload(host, target + "/legacy/import", content, token=start["token"])
        if change == "sharing":
            call(target + "/members", {"login": host.USER, "role": "admin"})
            invitation = call("state", remote=host.USER)["invitations"][0]
            call("invitations/" + invitation["id"], {"action": "join"}, remote=host.USER)
            call(target + "/legacy/report", remote=host.USER, status=403)
            call(target + "/legacy/undo", {"id": saved["id"]}, remote=host.USER, status=403)
            call(target + "/members", {"login": host.USER, "role": "remove"})
        elif change == "tamper":
            sql(f"UPDATE documents SET body='Intervening edit' WHERE project_id='{new_pid}'")
        elif change == "links":
            sql(f"DELETE FROM feature_blockers b USING features f WHERE b.feature_id=f.id AND f.project_id='{new_pid}'")
        else:
            sql(f"INSERT INTO conversations(project_id,owner_login,title,role) VALUES('{new_pid}','local','Later chat','DEV')")
        assert not call(target + "/legacy/report")["receipt"]["can_undo"]
        call(target + "/legacy/undo", {"id": saved["id"]}, status=409)
        assert len(call(target + "/plan")["docs"]) == 78
    # The project's ADM chat can walk the owner through the transfer. Its
    # chat and runs neither block the import nor its undo; a work chat does.
    guided = call("projects", {"path": str(root.parent / "guided"), "create": True})["id"]
    target = f"projects/{guided}"
    adm = sql(f"INSERT INTO conversations(project_id,owner_login,title,role) VALUES('{guided}','local','How do I import v1?','ADM') RETURNING id").split()[0]
    run = sql(f"INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify) VALUES('{adm}','ask','How do I import v1?','complete','','') RETURNING id").split()[0]
    sql(f"INSERT INTO run_requests(project_id,login,request_id,payload_hash,run_id) VALUES('{guided}','local',gen_random_uuid(),'x','{run}')")
    start = upload(host, target + "/legacy/preview", content)
    saved = upload(host, target + "/legacy/import", content, token=start["token"])
    assert saved["can_undo"]
    sql(f"INSERT INTO conversations(project_id,owner_login,title,role) VALUES('{guided}','local','Build it','DEV')")
    assert not call(target + "/legacy/report")["receipt"]["can_undo"]
    sql(f"DELETE FROM conversations WHERE project_id='{guided}' AND role='DEV'")
    assert call(target + "/legacy/undo", {"id": saved["id"]})["state"] == "undone"
    sql(f"INSERT INTO conversations(project_id,owner_login,title,role) VALUES('{guided}','local','Build it','DEV')")
    upload(host, target + "/legacy/preview", content, 409)
    assert (archive / "legacy-backup.db").read_bytes() == backup
    assert checkout() == before
    assert not list(root.rglob("*.md"))
    print("✓ Moved dirty checkout and archive unchanged, proposal acceptance, no undo after sharing, tampering, links or chat")
    converted(host, root)
    import legacy_bulk
    legacy_bulk.check(host, root)
    import legacy_topup
    legacy_topup.check(host, root)
    import legacy_clear
    legacy_clear.check(host, root)


def converted(host, root):
    """v1 values Next cannot hold as they are arrive changed, listed, and whole."""
    call = host.request
    directory = root.parent / "odd export"
    directory.mkdir()
    backup, output = directory / "odd-backup.db", directory / "knowledge.json"
    odd_fixture(backup)
    result = invoke(backup, "--output", output)
    assert result.returncode == 0, result.stderr
    content = output.read_bytes()
    pid = call("projects", {"path": str(root.parent / "odd"), "create": True})["id"]
    base = f"projects/{pid}/legacy/"
    preview = upload(host, base + "preview", content)
    listed = {(i["kind"], i["source_id"], *c.split(":")) for i in preview["items"] for c in i.get("changes", [])}
    assert listed == {(k, n, f, c) for k, n, f, c in ODD_CHANGES | ODD_PREDICTED}, listed ^ (ODD_CHANGES | ODD_PREDICTED)
    assert preview["counts"]["changed"] == 20 and preview["counts"]["extra_documents"] == 2
    receipt = upload(host, base + "import", content, token=preview["token"])
    assert [i.get("changes") for i in receipt["items"]] == [i.get("changes") for i in preview["items"]]
    item = {(i["kind"], i["source_id"]): i for i in receipt["items"]}
    plan = call(f"projects/{pid}/plan")
    docs = {d["title"]: d for d in plan["docs"]}

    def body(title):
        return call(f"projects/{pid}/docs/" + docs[title]["id"])["body"]

    feature = next(f for f in plan["features"] if f["id"] == item["feature", 6]["id"])
    assert feature["title"].endswith("…") and len(feature["title"].encode()) <= 240
    assert feature["summary"] == f"Full v1 title: {LONG_TITLE}\n\nKept summary."
    assert {f["title"] for f in plan["features"]} >= {"Legacy feature #5", "Two lines tabbed"}
    stream = next(s for s in plan["streams"] if s["id"] == item["stream", 4]["id"])
    name = "V1 stream #4 · INTERFACE (v1 #4)"
    assert stream["name"] == "INTERFACE (v1 #4)" and len(stream["purpose"].encode()) <= 16384
    assert stream["purpose"].endswith(f'… Full v1 text in the document "{name}".')
    assert "Standing note. " * 1200 in body(name)
    decisions = {d["id"]: d["body"] for d in call("state?project=" + pid)["decisions"]}
    assert decisions[item["decision", 5]["id"]].startswith("Legacy decision #5 (no text in v1)")
    assert "Because. " * 2000 in body("V1 decision #6")
    assert body(next(t for t in docs if t.startswith("Rework the search index")))  == f"Full v1 title: {LONG_TITLE}\n\n# Kept body\n"
    flags = {f["id"]: f for f in plan["flags"]}
    assert flags[item["flag", 5]["id"]]["body"] == f"Full v1 title: {LONG_TITLE}\n\nFlag body."
    assert flags[item["flag", 7]["id"]]["body"] == "Hello"
    assert flags[item["flag", 8]["id"]]["title"] == "Legacy flag #8"
    checklist = call(f"projects/{pid}/docs/" + item["task", 5]["id"])["body"]
    for text in (f"Full v1 title: {LONG_TITLE}", "Legacy task #6", "First line Second line",
                 "fo\ufffdo", "a\ufffdb", "Owned by another feature · pending (v1 task #8"):
        assert text in checklist, text
    assert item["task", 8]["id"] == item["task", 5]["id"] and item["task", 8]["feature_id"] == 2
    print("✓ Long, empty, multi-line and NULL v1 values convert without loss, listed in the export and the preview")
