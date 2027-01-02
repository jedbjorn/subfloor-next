"""The project records tools on the Codex fixture: an admin's lead reads a
frozen spec and a doc, opens and resolves a flag, moves its feature, revises
a doc. Neither role can file an unquoted decision. The records,
their revision history and the receipts on each turn are checked here, the
tool answers in tests/fixture_records.py."""
from waiting import ended


def check(h, project, fresh):
    api = h.request
    pid = project["id"]
    url = f"projects/{pid}"
    feature = api(url + "/features", {"title": "Records login", "status": "next",
                                      "summary": "Sign in", "criteria": "A member signs in"})
    assert "criteria" in api(url + "/features", {"title": "Example card", "status": "next",
                                                "criteria": []}, status=422)["error"]
    assert "status" in api(url + "/features", {"id": feature["id"], "status": []}, status=422)["error"]
    doc = api(url + "/docs", {"title": "Runbook", "body": "RUNBOOK_BODY first", "kind": "doc",
                              "feature_id": None})
    # A concluded sprint leaves its spec frozen.
    h.sql(f"INSERT INTO documents(project_id,feature_id,title,body,kind,frozen) "
          f"VALUES('{pid}','{feature['id']}','Shipped login','FROZEN_SPEC_BODY','spec',true)")
    spec = int(h.sql("SELECT n.number FROM document_numbers n JOIN documents d ON d.id=n.document_id "
                     "WHERE d.title='Shipped login'"))
    api(f"projects/{fresh['id']}/docs", {"title": "Elsewhere", "body": "OTHER_PROJECT_BODY", "kind": "doc",
                                        "feature_id": None})
    numbers = f"spec={spec} doc={doc['number']}"
    # PLN chats need a team project (Small).
    api(url, {**project, "mode": "small"})
    try:
        exercise(h, api, url, feature, doc, numbers)
    finally:
        api(url, {**project, "mode": "solo"})


def exercise(h, api, url, feature, doc, numbers):

    def turn(prompt, remote=None):
        started = api(url + "/runs", {"kind": "ask", "prompt": prompt, "role": "PLN",
                                      "feature_id": feature["id"]}, remote=remote)
        return ended(lambda: next(r for r in api("state?conversation=" + started["conversation_id"], remote=remote)["runs"]
                                  if r["id"] == started["id"]), "complete", timeout=90)

    row = turn(f"RECORDS_LEAD {numbers}")
    assert row["answer"].endswith("Records done."), row["answer"]
    flag_id = h.sql("SELECT id FROM flags WHERE title='Records flag'")
    feature_after = h.sql(f"SELECT status||' '||revision FROM features WHERE id='{feature['id']}'")
    assert feature_after == "in_progress 2", feature_after
    flag = h.sql(f"SELECT resolved||'|'||(feature_id='{feature['id']}')||'|'||body FROM flags WHERE id='{flag_id}'")
    assert flag == "true|true|Blocks sign in\n\nNobody can sign in\n\nResolved: Cleared by the fix", flag
    assert h.sql("SELECT body||' '||revision FROM documents WHERE title='Shipped login'") == "FROZEN_SPEC_BODY 1"
    assert h.sql("SELECT kind||' '||coalesce(feature_id::text,'') FROM documents WHERE title='Draft after frozen spec'") == f"spec {feature['id']}"
    history = api(f"{url}/docs/{doc['id']}/history")
    assert history["revision"] == 2 and [r["revision"] for r in history["history"]] == [1], history
    assert api(f"{url}/docs/{doc['id']}")["body"] == "RUNBOOK_BODY second"
    assert h.sql("SELECT count(*) FROM decisions WHERE body='Admin records rule'") == "0"
    plan = api(url + "/plan")
    assert any(f["id"] == flag_id and f["resolved"] for f in plan["flags"])
    # The turn shows what its agent wrote, labelled as written.
    got = [(r["kind"], r["action"], r["title"], r["role"]) for r in row["records"]]
    assert got == [("flag", "opened", "Records flag", "PLN"), ("flag", "added", "Records flag", "PLN"), ("flag", "resolved", "Records flag", "PLN"),
                   ("feature", "moved", "Records login", "PLN"), ("document", "revised", "Runbook", "PLN"),
                   ("document", "saved", "Draft after frozen spec", "PLN")], got
    assert row["records"][3]["detail"] == "from next to in_progress" and row["records"][3]["number"] == feature["number"]
    print("✓ A lead reads a frozen spec and a doc, opens and resolves a flag, moves its feature, revises a doc "
          "and cannot file an unquoted decision. A frozen spec refuses, a replay writes once, receipts on the turn",
          flush=True)

    # The member's own Codex profile, connected as the fixture reads it.
    profile = h.Path(api("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    row = turn(f"RECORDS_MEMBER {numbers}", remote=h.USER)
    assert row["answer"].endswith("Member records done."), row["answer"]
    assert h.sql("SELECT count(*) FROM decisions WHERE body='Member records rule'") == "0"
    assert not row.get("records")
    print("✓ A member's lead reads the same records, cannot file unquoted decisions and sees no other projects",
          flush=True)
