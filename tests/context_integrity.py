"""Historical links and shared decisions, on integration.py's disposable host only."""
import json
import subprocess
import uuid
from concurrent.futures import ThreadPoolExecutor


def exercise(request, wait_for, sql, pid, other, user, browser_port=None):
    url = f"projects/{pid}"
    selection = {"provider": "codex", "workload": "question", "model": "first"}

    def publish(body, prior=None, remote=None):
        return request(url + "/decisions", {"body": body, "supersedes": prior}, remote=remote)["id"]

    def feature():
        return next(f for f in request(url + "/plan")["features"] if f["id"] == fid)

    def plan_revision():
        return next(p for p in request("state")["projects"] if p["id"] == pid)["plan_revision"]

    original = publish("Original grapheme choice")
    fid = request(url + "/features", {"title": "Unicode entry", "status": "next",
                                      "decisions": [original]})["id"]
    second = request(url + "/features", {"title": "Unicode display", "status": "next",
                                         "decisions": [original]})["id"]
    unrelated = publish("Different question", remote=user)
    prior = original
    for via_proposal, rule in [(False, "Keep grapheme clusters"), (True, "Store normalized clusters")]:
        before = feature()
        revision = plan_revision()
        competing = publish("Discarded alternative", prior, user)
        if via_proposal:
            current = publish(rule, prior, user)
            assert feature() == before and plan_revision() == revision
            request(url + "/features", {**before, "decisions": [current]}, status=400)
            request("decisions/" + current + "/accept", {}, remote=user, status=404)
            request("decisions/" + current + "/accept", {})
        else:
            current = publish(rule, prior)
        after = feature()
        assert after["revision"] == before["revision"] + 1 and plan_revision() == revision + 1
        assert after["decisions"] == [current]
        assert next(f for f in request(url + "/plan")["features"] if f["id"] == second)["decisions"] == [current]
        request(url + "/features", before, status=409)
        request(url + "/features", {**after, "decisions": [prior]}, status=400)
        request("decisions/" + competing + "/accept", {}, status=409)
        states = {d["id"]: d["status"] for d in request("state?project=" + pid)["decisions"]}
        assert prior not in states and competing not in states and states[unrelated] == "proposed"
        assert sql(f"SELECT status FROM decisions WHERE id='{competing}'") == "obsolete"
        # More relevant, more recent candidates would crowd out an unlinked replacement.
        sql(f"""INSERT INTO decisions(project_id,author,body,status,accepted_by)
                SELECT '{pid}','local','Repeat context filler '||n,'active','local'
                FROM generate_series(1,21) n""")
        item = request(url + "/runs", {"kind": "ask", "prompt": "repeat context",
                                       "feature_id": fid, "selection": selection})
        answer = wait_for(item, "complete")["answer"]
        assert rule in answer and "Discarded alternative" not in answer and "Original grapheme" not in answer
        if via_proposal:
            assert "Keep grapheme clusters" not in answer
        prior = current

    # Competing accept operations serialize with edits and cannot publish twice.
    options = [publish("Option " + n, prior, user) for n in ("A", "B")]

    def accept(candidate):
        try:
            request("decisions/" + candidate + "/accept", {})
        except AssertionError as error:
            assert error.args[0][2] == 409, error
            return None
        return candidate

    with ThreadPoolExecutor(2) as pool:
        winners = list(filter(None, pool.map(accept, options)))
    assert len(winners) == 1 and feature()["decisions"] == winners
    print("✓ Direct and accepted replacements preserve linked instructions under 21 newer rules, stale edits and competing acceptances", flush=True)

    # Real fixture output and patch, then enough completed turns to cross
    # both page limits without hundreds of model calls.
    item = request(url + "/runs", {"kind": "build", "prompt": "Historical arithmetic candidate",
                                   "selection": {**selection, "workload": "quick"}})
    run = wait_for(item, "verified")
    cid, rid = item["conversation_id"], item["id"]
    outputs = {o["kind"]: o["id"] for o in run["outputs"]}
    sql(f"""UPDATE outputs SET bytes=convert_to('# Historical report

[Open image](proof.png)','UTF8') WHERE id='{outputs["markdown"]}';
        UPDATE outputs SET expires_at=now()-interval '1 minute' WHERE id='{outputs["video"]}';
        UPDATE conversations SET updated_at=now()-interval '2 days' WHERE id='{cid}';
        UPDATE runs SET created_at=now()-interval '2 days' WHERE id='{rid}';
        INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify,created_at)
        SELECT '{cid}','ask','History '||n,'Historical reply '||n,'complete','Local','',
               now()-(106-n)*interval '1 minute' FROM generate_series(1,105) n;
        WITH chats AS (
            INSERT INTO conversations(project_id,owner_login,title,role)
            SELECT '{pid}','local','Newer chat '||n,'DEV' FROM generate_series(1,501) n RETURNING id)
        INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
        SELECT id,'ask','Unrelated','Wrong thread','complete','Local','' FROM chats""")
    recent = request("state?project=" + pid)
    assert len(recent["conversations"]) == 500 and cid not in {c["id"] for c in recent["conversations"]}
    link = f"state?project={pid}&conversation={cid}"
    for suffix in ("", "&review=" + rid, "&output=" + outputs["image"], "&output=" + outputs["markdown"]):
        view = request(link + suffix)
        assert view["conversation_id"] == cid and len(view["conversations"]) == 500
        assert len(view["runs"]) == 50 and view["runs"][0]["prompt"] == "History 56"
        assert view["runs"][-1]["prompt"] == "History 105"
        if suffix:
            assert view["linked_run"]["id"] == rid and view["linked_run"]["diff"] == run["diff"]
        else:
            assert view["linked_run"] is None
        request(link + suffix, remote=user, status=404)
        request(link.replace(pid, other) + suffix, status=404)
    view = request("state?output=" + outputs["image"])
    assert view["project_id"] == pid and view["conversation_id"] == cid
    request(link + "&review=" + view["runs"][0]["id"], status=404)
    request(link.replace(cid, recent["conversation_id"]) + "&review=" + rid, status=404)
    request(link.replace(cid, recent["conversation_id"]) + "&output=" + outputs["image"], status=404)
    request(link.replace(cid, str(uuid.uuid4())), status=404)
    expired = request(link + "&output=" + outputs["video"])["linked_run"]["outputs"]
    assert next(o for o in expired if o["id"] == outputs["video"])["expired"]
    request("outputs/" + outputs["video"], status=410)
    request("outputs/" + outputs["video"], remote=user, status=404)
    # A former member still authorized globally must not recover a private
    # chat from the project where their membership has ended.
    archived = str(uuid.uuid4())
    sql(f"""INSERT INTO conversations(id,project_id,owner_login,title,role)
            VALUES('{archived}','{other}','{user}','Former chat','DEV');
            INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify)
            VALUES('{archived}','build','Earlier private work','verified','Local','')""")
    request(f"state?project={other}&conversation={archived}", status=404, remote=user)
    print("✓ Authorized historical links across 501 newer chats and 105 turns, expiry and private cross-project denial", flush=True)

    if browser_port:
        candidates = [publish(name, winners[0], user) for name in ("Selected Unicode proposal", "Competing Unicode proposal")]
        # A fresh workspace legitimately selects the most recent chat.
        # Use a different valid chat for the mismatched output link.
        wrong = next(c["id"] for c in recent["conversations"] if c["id"] != recent["conversation_id"])
        fixture = {"project": pid, "conversation": cid, "review": rid, "outputs": outputs, "feature": fid,
                   "winner": candidates[0], "wrong": wrong}
        subprocess.run(["node", "tests/browser.mjs", str(browser_port), "--context", json.dumps(fixture)], check=True)
