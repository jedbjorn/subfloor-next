"""integration.py --decision-review, using the same disposable Codex and Jev as --decision-learning."""
import json
import secrets
import subprocess
from pathlib import Path


def exercise(h, project, fresh, fake, key, submit):
    api, sql = h.request, h.sql
    pid, other = project["id"], fresh["id"]
    url = f"projects/{pid}"
    decisions = url + "/decisions"
    review, publish = decisions + "/review", decisions + "/consolidate"

    def items():
        return {d["number"]: d for d in api(review)["items"]}

    def sources(*rows):
        return [{"id": d["id"], "revision": d["revision"]} for d in rows]

    def combine(body, *rows, **kw):
        return api(publish, {"body": body, "sources": sources(*rows)}, **kw)

    def state(n):
        return next(d for d in api("state?project=" + pid)["decisions"] if d["number"] == n)

    def status(d):
        return sql(f"""SELECT status FROM decisions WHERE id='{d["id"]}'""")

    def decide(body, **kw):
        return api(decisions, {"body": body}, **kw)["number"]

    def file(n, **filing):
        api("decisions/" + state(n)["id"] + "/filing", filing)

    def revision():
        return int(sql(f"SELECT plan_revision FROM projects WHERE id='{pid}'"))

    # Review spans the project, even decisions beyond the workspace's 500 most recent.
    elsewhere = f"projects/{other}/decisions"
    outside = api(elsewhere, {"body": "Other project only"})["number"]
    sql(f"""WITH proposed AS (
        INSERT INTO decisions(project_id,author,body,status) VALUES
            ('{other}','{h.USER}','Old proposal for review','proposed') RETURNING id,body)
        INSERT INTO decision_submissions(project_id,login,decision_id,body,relation,answers,unjudged,outcome)
        SELECT '{other}','{h.USER}',id,body,'new',
            jsonb_build_object('review',jsonb_build_array(jsonb_build_object('number',{outside},'relation','refines'))),
            'off','asked' FROM proposed""")
    old_proposal = int(sql(f"SELECT max(number) FROM decision_numbers WHERE project_id='{other}'"))
    sql(f"""INSERT INTO decisions(project_id,author,body,status,accepted_by)
        SELECT '{other}','local','Other policy '||n,'active','local' FROM generate_series(1,500) n""")
    visible = api("state?project=" + other)["decisions"]
    assert len(visible) == 500 and not any(d["number"] == outside for d in visible)
    remote = api(elsewhere + "/review")["items"]
    assert len(remote) == 502
    foreign = next(d for d in remote if d["number"] == outside)
    api(elsewhere + "/consolidate", {"sources": sources(*remote[:25]), "body": "Too many"}, status=400)
    api(elsewhere + "/review", remote=h.USER, status=404)
    api(elsewhere + "/review", {"number": outside}, remote=h.USER, status=404)
    api(elsewhere + "/consolidate", {"sources": sources(foreign), "body": "Other"}, remote=h.USER, status=404)
    assert not items()

    a = decide("Archive finished chats.\n\nKeep ongoing work easy to find.")
    b = decide("Archive finished chats.\n\nKeep ongoing work easy to find.")
    c = decide("Keep chats with unanswered questions open.")
    pending = decide("A normal member proposal", remote=h.USER)
    current = items()
    assert set(current) == {a, b, c}
    assert current[a]["body"].endswith("Keep ongoing work easy to find.")
    api(review, remote=h.USER, status=403)
    api(review, {"number": a}, remote=h.USER, status=403)
    combine("Denied", current[a], current[b], remote=h.USER, status=403)
    combine("Elsewhere", current[a], foreign, status=409)
    combine("No sources", status=400)
    combine("Duplicate", current[a], current[a], status=400)
    combine(current[a]["body"], current[a], status=400)
    combine("Missing", {**current[a], "revision": "stale"}, status=409)
    combine("  ", current[a], status=400)
    combine("é" * 2049, current[a], status=400)
    local = api(review)
    assert not local["jev"] and any(s["source"] == "local" and s["kind"] == "same"
                                    and set(s["numbers"]) == {a, b} for s in local["suggestions"]), local
    assert api(review, {"number": c})["error"] == "off" and not fake.seen
    assert items() == current and status(foreign) == "active"
    print("✓ Project-wide review beyond 500, local duplicates without Jev, member and project boundaries", flush=True)

    # The reviewed snapshot includes filing. Do not silently drop changes made in another tab.
    stream = api(url + "/streams", {"name": "Conversations", "purpose": "Chat history", "parent_id": None})
    history, inbox = (api(url + "/features", {"title": name, "status": "next"}) for name in ("History", "Inbox"))
    file(b, features=[inbox["id"]])
    combine("Stale links", current[a], current[b], status=409)
    current = items()
    file(a, stream_id=stream["id"], features=[history["id"], inbox["id"]])
    combine("Stale filing", current[b], current[a], status=409)
    before = items()
    file(b, later=True)
    combine("Stale Later", before[b], status=409)
    current = items()
    combine("Mixed timing", current[a], current[b], status=400)
    assert items() == current
    file(b, later=False, stream_id=stream["id"])
    current = items()
    old = revision()
    result = combine(current[a]["body"], current[a], current[b])
    merged = items()[result["number"]]
    assert result["ok"] and result["id"] == merged["id"] and merged["status"] == "active"
    assert merged["stream"] == "Conversations" and not merged["later"], merged
    assert {f["id"] for f in merged["features"]} == {history["id"], inbox["id"]}
    assert {d["number"] for d in merged["replaces"]} == {a, b}
    assert revision() == old + 1
    links = {f["id"]: f["decisions"] for f in api(url + "/plan")["features"]}
    assert links[history["id"]] == links[inbox["id"]] == [merged["id"]]
    combine("Double click", current[a], current[b], status=409)
    assert status(current[a]) == status(current[b]) == "superseded"
    assert sql(f"""SELECT body FROM decisions WHERE id='{current[a]["id"]}'""") == current[a]["body"]
    # Later stays later. There is no single stream for this pair.
    second = api(url + "/streams", {"name": "Mail", "purpose": "", "parent_id": None})
    x, y = decide("Send a weekly digest"), decide("Offer a weekly summary")
    file(x, stream_id=stream["id"], later=True)
    file(y, stream_id=second["id"], later=True)
    current = items()
    digest = combine("Offer a weekly email digest.", current[x], current[y])
    item = items()[digest["number"]]
    assert item["later"] and item["stream"] is None
    assert set(items()) == {merged["number"], c, digest["number"]}
    # A previous change may have lost a surviving requirement. The admin can read and restore it.
    old_rule = api(decisions, {"body": "Test machines need automatic login, unattended setup and a backup."})
    changed = api(decisions, {"body": "A backup is optional.", "supersedes": old_rule["id"]})["number"]
    assert any(s["kind"] == "stale" and s["numbers"] == [changed] for s in api(review)["suggestions"])
    old_rule, = items()[changed]["replaces"]
    assert "unattended setup" in old_rule["body"]
    restored = combine("Keep automatic login and unattended setup. Backups are optional.", items()[changed])
    assert not any(s["kind"] == "stale" and restored["number"] in s["numbers"] for s in api(review)["suggestions"])
    print("✓ Stale links, stream and Later rejected atomically; lineage, reasons, links and timing survive", flush=True)

    api("vault/entries", {"name": "TypeSafe", "kind": "typesafe", "value": key})
    api("server/decisions", {"jev": True})
    assert api(review)["jev"] and not fake.seen
    first = merged["number"]
    fake.sure(conflicts=[c])
    checked = api(review, {"number": first})
    assert any(s["source"] == "jev" and s["kind"] == "conflicts" and set(s["numbers"]) == {c, first}
               for s in checked["suggestions"]), checked
    sent = fake.seen[-1]
    assert "chat" not in sent["state"] and "earlier_submissions" not in sent["state"]
    assert all(q.startswith("decision_") for q in sent["questions"]) and first not in fake.numbers()
    assert "Other project only" not in sent["text"] and "A normal member proposal" not in sent["text"]
    assert status(merged) == "active" and status(current[c]) == "active"
    fake.status = 500
    assert api(review, {"number": first})["error"] == "unavailable"
    fake.status = 200
    print("✓ Advisory Jev check sends only project decisions, handles failure and changes no policy", flush=True)

    # Earn enough trust for both automatic additions and automatic replacements.
    def trust():
        sql(f"""INSERT INTO decision_submissions(project_id,login,body,relation,model,lasting,score,answers,
                    outcome,ended,ended_at,ended_by)
                SELECT '{pid}','local','Earlier '||n,rel,'jev-1.16.0',.95,.85,'{{}}','asked','accepted',now(),'local'
                FROM generate_series(1,12) n, unnest(ARRAY['new','replaces']) rel""")

    trust()
    for relation, body in (("refines", "Archive finished chats after a day."),
                           ("conflicts", "Never archive any chats."),
                           ("exception", "Keep chats with unseen results open.")):
        fake.sure(**{relation: [first]}, features=[history["number"]])
        private = f"Private words about {relation}"
        row = submit(private, {"body": body, "words": private, "supersedes": first}, new=True)
        record, = row["records"]
        success, text = row["answers"][0]
        assert success and "An admin must review" in text, text
        proposal = record["number"]
        expected = [{"number": first, "relation": relation}]
        assert record["action"] == "asked" and record["decision"]["review"] == expected, record
        assert state(proposal)["submission"]["review"] == expected
        waiting, = api("check-in")["decisions"]
        assert waiting["decision"]["review"] == expected
        page = api(review)
        assert private not in json.dumps(page)
        card = next(d for d in page["items"] if d["number"] == proposal)
        assert card["status"] == "proposed" and card["review"] == expected
        assert any(s["source"] == "proposal" and s["kind"] == relation and s["numbers"] == [proposal, first]
                   for s in page["suggestions"]), page["suggestions"]
        api("decisions/" + card["id"] + "/accept", {}, status=409)
        ids = [card["id"]]
        if relation == "refines":
            ids.append(state(pending)["id"])
        bulk = api(decisions + "/accept", {"ids": ids})
        assert bulk["accepted"] == ids[1:] and [d["id"] for d in bulk["skipped"]] == ids[:1], bulk
        assert status(card) == "proposed" and status(merged) == "active"
        if relation == "refines":
            kept = combine("Show an archive reminder after a day.", card)
            assert status(merged) == "active" and status(card) == "obsolete"
            assert history["id"] in {f["id"] for f in items()[kept["number"]]["features"]}
        elif relation == "conflicts":
            combine(body, card, merged, status=400)
            combine(merged["body"] + "\n\n" + body, card, merged, status=400)
            assert status(card) == "proposed"
            # Rewording while Jev is off must not sidestep the unresolved review.
            api("server/decisions", {"jev": False})
            retry = submit("Keep every chat", {"body": "All chats stay open.", "words": "Keep every chat",
                                                "supersedes": proposal})
            changed, = retry["records"]
            assert status(card) == "obsolete" and changed["decision"]["review"] == expected
            assert "An admin must review" in retry["answers"][0][1]
            api("decisions/" + changed["id"] + "/accept", {}, status=409)
            api("decisions/" + changed["id"] + "/dismiss", {})
            api("server/decisions", {"jev": True})
    print("✓ Earned trust, an explicit replacement, single Accept and bulk Accept all preserve review", flush=True)

    # A member's words are private. Two review-required proposals cannot be disposed of in one edit.
    profile = Path(api("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    private = "Private member words"
    member = submit(private, {"body": "Keep starred chats open.", "words": private}, remote=h.USER, folder=profile / ".codex")
    proposed, = member["records"]
    assert proposed["action"] == "proposed" and "An admin must review" in member["answers"][0][1]
    member_item = items()[proposed["number"]]
    assert private not in json.dumps(api(review)) and "words" not in state(proposed["number"])["submission"]
    assert member_item["review"] == [{"number": first, "relation": "exception"}]
    combine("Deal with both", card, member_item, status=400)
    api("decisions/" + member_item["id"] + "/dismiss", {})

    fake.sure(conflicts=[c])
    decide("First regular proposal", remote=h.USER)
    decide("Second regular proposal", remote=h.USER)
    data = dict(project=pid, other=other, oldProposal=old_proposal, conversation=row["conversation_id"], original=first, proposal=proposal,
                question=c, questionId=current[c]["id"], later=digest["number"])
    subprocess.run(["node", "tests/decision_review.mjs", str(h.port), json.dumps(data)], check=True, timeout=120)
    assert status(merged) == "superseded" and status(card) == "obsolete"
    assert sql(f"""SELECT ended FROM decision_submissions WHERE decision_id='{card["id"]}'""") == "reworded"
    assert not api("check-in").get("decisions")
    result = next(d for d in items().values() if d["body"].startswith("Archive finished chats unless"))
    assert [s["number"] for s in result["replaces"]] == [first]
    assert {f["id"] for f in result["features"]} == {history["id"], inbox["id"]}
    # Follow the links in both directions as an agent. The proposal never became a project rule.
    lookup = submit("Check the decisions", *({"kind": "decision", "number": n}
                                             for n in (first, proposal, result["number"])), new=True)
    old, pending, active = [value for ok, value in lookup["answers"] if ok]
    assert "superseded" in old and f"Replaced by Decision #{result['number']}" in old
    assert "obsolete proposal" in pending and f"Reworded as Decision #{result['number']}" in pending
    assert f"Rewords proposal #{proposal}" in active and f"Replaces Decision #{first}" in active
    assert "Private words" not in active
    # Replacing a rule cannot quietly dismiss an exception to that rule.
    # This applies both to a named predecessor and a comparison Jev made.
    fake.sure(exception=[result["number"]])
    for explicit in [True, False]:
        ask = {"body": f"Flagged conversations stay open ({explicit})", "words": "Keep flagged chats"}
        if explicit:
            ask["supersedes"] = result["number"]
        submitted = submit("Keep flagged chats", ask, new=True)
        number = submitted["records"][0]["number"]
        pending = items()[number]
        assert pending["review"] == [{"number": result["number"], "relation": "exception"}]
        combine(ask["body"], pending, result, status=400)
        revised = combine(result["body"] + " Archive them in history.", result)
        assert status(pending) == "proposed"
        fresh = items()[number]
        assert fresh["review"] == [{"number": revised["number"], "relation": "exception"}]
        assert fresh["revision"] != pending["revision"]
        combine("Another exception", pending, status=409)
        api("decisions/" + fresh["id"] + "/accept", {}, status=409)
        api("decisions/" + fresh["id"] + "/dismiss", {})
        result = items()[revised["number"]]
        fake.sure(exception=[result["number"]])
    print("✓ Pending exceptions follow the replacement and invalidate old drafts", flush=True)
    # Merge A+B automatically with an exception pending on A only.
    # Undo must restore precisely A as the target, without widening it to B.
    left, right = decide("Label red archived tickets"), decide("Label blue archived tickets")
    fake.sure(exception=[left])
    pending = submit("Exclude red tickets on hold", {"body": "Leave red archived tickets on hold unlabeled.",
                     "words": "Exclude red tickets on hold", "supersedes": left}, new=True)
    pn = pending["records"][0]["number"]
    trust()
    fake.sure(replaces=[left, right])
    joined = submit("Label both", {"body": "Label both red and blue archived tickets.",
                    "words": "Label both", "supersedes": left}, new=True)
    note = joined["records"][0]
    assert note["action"] == "noted", note
    assert [t["number"] for t in items()[pn]["replaces"]] == [note["number"]]
    api("decisions/" + note["id"] + "/undo", {})
    pending = items()[pn]
    assert pending["review"] == [{"number": left, "relation": "exception"}]
    assert [t["number"] for t in pending["replaces"]] == [left]
    api("decisions/" + pending["id"] + "/dismiss", {})
    print("✓ Undo restores the pending exception's exact scope", flush=True)
    # Future scope must not automatically remove current requirements.
    trust()
    fake.sure(later=.97, replaces=[result["number"]])
    future = submit("Sometime later", {"body": "Archive finished conversations after a year.",
                    "words": "Sometime later", "supersedes": result["number"]}, new=True)
    record, = future["records"]
    assert record["action"] == "asked" and status(result) == "active"
    delayed = items()[record["number"]]
    assert delayed["review"] == [{"number": result["number"], "relation": "later"}]
    api("decisions/" + delayed["id"] + "/accept", {}, status=409)
    combine("Mixed timing", result, delayed, status=400)
    separate = combine(delayed["body"], delayed)
    assert items()[separate["number"]]["later"] and status(result) == "active"
    manual = decide("Record current scope")
    manual_old = items()[manual]
    written = api(decisions, {"body": "Maybe change scope", "supersedes": manual_old["id"]}, remote=h.USER)
    file(written["number"], later=True)
    api("decisions/" + written["id"] + "/accept", {}, status=409)
    assert status(manual_old) == "active"
    file(written["number"], later=False)
    api("decisions/" + written["id"] + "/accept", {})
    print("✓ Deferred work cannot automatically retire a decision in force now", flush=True)
    # Even on an explicit check, the existing vault guard blocks sending a stored value.
    held = "held" + secrets.token_hex(14)
    api("vault/entries", {"name": "Fixture", "kind": "custom", "value": held})
    before = len(fake.seen)
    n = decide("Keep this value private " + held)
    assert api(review, {"number": n})["error"] == "secret" and len(fake.seen) == before
    print("✓ Member privacy, decision and proposal history for agents, and no outbound check of protected text", flush=True)
