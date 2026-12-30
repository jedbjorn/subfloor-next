"""One-pass consolidation, authorization and capacity on the disposable host."""
import json
from pathlib import Path

from decision_learning import member_home


def exercise(h, project, fresh, fake, key, submit):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    home = Path(h.env["CODEX_HOME"])
    log = home / "compilations.jsonl"
    reply = home / "compiled.txt"
    api("vault/entries", {"name": "TypeSafe", "kind": "typesafe", "value": key})
    api("server/decisions", {"jev": True})
    api("models/available", {"provider": "codex"})
    api("research/leads", {"choice": {"lead": "sol", "model": "gpt-6.2-sol"}}, method="PUT")

    def calls():
        return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []

    def records():
        return api("state?project=" + pid)["decisions"]

    def current():
        return {r["body"] for r in records() if r["status"] == "active"}

    def personal():
        return {r["body"] for r in api("state?project=" + pid)["personal_preferences"]}

    def file(text, **fields):
        return submit("Settled: " + text, {"body": text, "words": text, **fields}, new=True)

    def one(row):
        assert len(row["records"]) == 1, (row["answers"], fake.problems)
        return row["records"][0]

    def approve(record, status=200):
        api(f"decisions/{record['id']}/accept", {}, status=status)

    def deny(record):
        api(f"decisions/{record['id']}/feedback", {"positive": False})

    def add(text):
        item = one(file(text))
        approve(item)
        return item["number"]

    # A previous answer, source message and next answer are all available to the compiler.
    before = submit("What happens when a chat finishes?", new=True)
    old = "Archive finished conversations."
    row = submit("Our policy from now on is to archive finished chats.",
                 {"body": old, "words": "archive finished chats"})
    original = one(row)
    approve(original)
    keep = "Keep unresolved questions visible."
    both = [original["number"], add(keep)]
    fake.sure(changes=both, p=.59)
    distinct = one(file("Archive all inbox items weekly."))
    assert not calls() and current() == {old, keep}
    deny(distinct)

    fake.sure(changes=both, p=.60)
    compiled = "Archive finished chats after a week, keeping chats with unanswered questions visible."
    reply.write_text(compiled)
    scored = len(fake.seen)
    proposal = one(file("Wait a week before archiving finished chats."))
    assert len(fake.seen) == scored + 1 and len(calls()) == 1
    call, = calls()
    assert call["model"] == "gpt-6.2-sol"
    evidence = json.loads(call["prompt"].split("\n")[-1])
    assert {item["text"] for item in evidence["current"]} == {old, keep}
    assert evidence["new"] == "Wait a week before archiving finished chats."
    source, = [e for e in evidence["source_messages"] if "Our policy" in e["message"]]
    assert source["before"] == before["answer"] and source["after"] == row["answer"], source
    pending, = [r for r in records() if r["status"] == "proposed"]
    assert pending["body"] == compiled and {d["number"] for d in pending["replaces"]} == set(both)
    assert current() == {old, keep}
    # Two proposals target the same pair. Approval cannot commit both.
    rival = one(file("Wait two weeks before archiving."))
    approve(proposal)
    approve(rival, status=409)
    assert current() == {compiled} and len(records()) == 1
    assert len(calls()) == 2 and len(fake.seen) == scored + 2
    print("✓ 59% stands alone. At 60% one research-model call combines two sources and the change. Approval is atomic.", flush=True)

    # A malformed or unsafe compilation must not retire any source.
    fake.sure(changes=[proposal["number"]])
    for invalid in ("é" * 281, "A new policy.\nA second paragraph."):
        reply.write_text(invalid)
        assert not file("Wait a month.")["records"]
        assert current() == {compiled}
    assert len(calls()) == 4

    # A different author's private messages must not enter this user's compiler.
    fake.sure()
    remote = member_home(h)
    secret = "PRIVATE_MEMBER_SOURCE"
    shared = "Retain a backup of exported files."
    member = one(submit("Always keep a backup. " + secret,
                        {"body": shared, "words": "Always keep a backup"}, remote=h.USER, folder=remote))
    approve(member)
    fake.sure(changes=[member["number"]])
    revised = "Back up exported files for 30 days."
    reply.write_text(revised)
    change = one(file("Keep backups for thirty days."))
    assert shared in calls()[-1]["prompt"] and secret not in calls()[-1]["prompt"]
    assert secret not in fake.seen[-1]["text"]
    approve(change)
    assert current() == {compiled, revised}
    print("✓ Invalid compilations leave sources intact. Another author's words stay private.", flush=True)

    fake.sure()
    preference = "Prefer concise replies."
    one(file(preference, action="record_preference"))
    assert personal() == {preference}
    fake.sure(changes=[1])
    concise = "Prefer concise replies, with detailed explanations for design reviews."
    reply.write_text(concise)
    n = len(calls())
    one(file("Explain design reviews in detail.", action="record_preference"))
    assert len(calls()) == n + 1 and personal() == {concise}
    assert preference in calls()[-1]["prompt"] and shared not in calls()[-1]["prompt"]
    assert current() == {compiled, revised}

    # Fill three independent scopes. The weakest is deliberately not the oldest.
    feature = api(url + "/features", {"title": "Product import", "status": "next"})
    sql(f"""INSERT INTO decisions(project_id,author,body,status,accepted_by,memory,impact)
          SELECT '{pid}','local','Project policy '||n,'active','local',true,
                 CASE WHEN n=6 THEN 0.65 ELSE 0.8 END FROM generate_series(1,18) n;
        INSERT INTO preferences(login,body,impact)
          SELECT 'local','My preference '||n,CASE WHEN n=7 THEN 0.65 ELSE 0.8 END FROM generate_series(1,19) n;
        WITH seeded AS (
          INSERT INTO decisions(project_id,author,body,status,accepted_by,memory,impact,memory_feature)
            SELECT '{pid}','local','Feature policy '||n,'active','local',true,
                   CASE WHEN n=8 THEN 0.65 ELSE 0.8 END,'{feature['id']}' FROM generate_series(1,20) n
            RETURNING id)
          INSERT INTO feature_decisions(feature_id,decision_id) SELECT '{feature['id']}',id FROM seeded""")
    assert len(current()) == 40 and len(personal()) == 20
    fake.sure(lasting=.61)
    assert not file("Low impact rule.")["records"] and len(fake.numbers()) == 20
    assert not file("Low impact preference.", action="record_preference")["records"]
    fake.sure(lasting=.98)
    one(file("Private priority.", action="record_preference"))
    assert len(personal()) == 20 and "Private priority." in personal() and "My preference 7" not in personal()
    assert len(fake.numbers()) == 20 and "Project policy" not in fake.seen[-1]["text"]
    # Unscored CLI/import records are outside the chat quota.
    sql(f"""INSERT INTO decisions(project_id,author,body,status,accepted_by)
            SELECT '{pid}','local','Imported policy '||n,'active','local'
            FROM generate_series(1,25) n""")
    chat = file("Project priority.")
    high = one(chat)
    assert sql(f"""SELECT EXISTS(SELECT FROM decisions d JOIN runs r ON d.id=ANY(r.session_decisions)
                   WHERE r.id='{chat['id']}' AND d.body='Project policy 6')""") == "t"
    assert "Project policy 6" in current() and "Feature policy" not in fake.seen[-1]["text"]
    approve(high)
    assert "Project policy 6" not in current() and "Project priority." in current()
    assert submit("Continue after approval.")["context_stats"]["resumed"]
    top = one(file("Feature priority.", feature=feature["number"]))
    assert len(fake.numbers()) == 20 and "Project policy" not in fake.seen[-1]["text"]
    approve(top)
    assert "Feature policy 8" not in current() and "Feature priority." in current()
    assert len(current()) == 65 and len(personal()) == 20
    assert sum(item.startswith("Imported policy ") for item in current()) == 25
    linked = next(f["decisions"] for f in api(url + "/plan")["features"] if f["id"] == feature["id"])
    assert len(linked) == 20 and top["id"] in linked
    print("✓ Private refinement is automatic. Each project, feature and user retains its own 20 highest-impact items.", flush=True)
