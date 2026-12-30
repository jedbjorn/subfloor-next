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


def stopped_delivery(h, pid):
    """Stop during independent review: the only editing thread belongs to DEV."""
    url = f"projects/{pid}/runs"
    lead = {"provider": "codex", "workload": "big", "model": "standard"}
    work = h.request(url, {"kind": "build", "prompt": "Fix arithmetic REV_WAIT", "selection": lead,
                           "reviewer": {"provider": "claude", "workload": "medium", "model": "sonnet"}})
    h.await_input(work, lambda r: r["delivery"]["stage"] == "review")
    h.request(f"runs/{work['id']}/cancel", {})
    h.wait_for(work, "cancelled")
    dev = h.sql(f"SELECT session_id FROM runs WHERE parent_run='{work['id']}' AND step='develop'")
    after = h.wait_for(h.request(url, {"kind": "ask", "prompt": "require resume. repeat context",
                                      "selection": lead, "conversation_id": work["conversation_id"]}), "complete")
    assert dev and h.sql(f"SELECT session_id FROM runs WHERE id='{after['id']}'") == dev
    assert "Files may be half edited" in after["answer"]
    print("✓ Stopped mini-sprint hands its one DEV session to the chat", flush=True)


def continuity(h, project):
    """Observe the actual launch prompts in both native adapters."""
    from pathlib import Path
    from resume import CODEX, CLAUDE
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    for selection in (CODEX, CLAUDE):
        provider = selection["provider"]
        log = Path(h.env["CODEX_HOME" if provider == "codex" else "CLAUDE_CONFIG_DIR"]) / "posture.log"
        log.touch()
        feature = api(url + "/features", {"title": "Notes for " + provider, "status": "next"})["id"]
        doc = {"feature_id": feature, "title": "Tax", "kind": "spec", "body": "Original spec text."}
        did = api(url + "/docs", doc)["id"]
        number = sql(f"SELECT number FROM document_numbers WHERE document_id='{did}'")
        start = api(url + "/runs", {"kind": "ask", "selection": selection, "feature_id": feature,
                                   "prompt": "Study the current spec"})
        h.wait_for(start, "complete")
        cid = start["conversation_id"]

        def turn(kind="ask", **extra):
            before = len(log.read_text().splitlines())
            item = api(url + "/runs", {"kind": kind, "prompt": "Study tax", "selection": selection,
                                       "conversation_id": cid, **extra})
            h.wait_for(item, "complete" if kind == "ask" else "verified", timeout=60)
            launches = [json.loads(line) for line in log.read_text().splitlines()[before:]]
            sent = next(entry for entry in launches if "Current operator request:\nStudy tax" in entry["prompt"])
            text = sent["prompt"]
            assert sent["resumed"] and "Subfloor. Role" not in text and "Current project decisions" not in text
            assert sql(f"SELECT session_reason FROM runs WHERE id='{item['id']}'") == "continued"
            return text.split("Study tax")[-1]

        api(url + "/docs", {**doc, "id": did, "revision": 1, "body": "New spec body must not replay."})
        note = turn()
        assert len(note.encode()) < 600 and f"Spec #{number} revision 2" in note and "kind document" in note, note
        assert "spec body" not in note and "Spec #" not in turn()
        api(url + "/flags", {"feature_id": feature, "title": "Rounding differs", "body": "Check the last cent"})
        assert "kind feature" in turn() and "kind feature" not in turn()
        sql(f"INSERT INTO preferences(login,body,impact) VALUES ('local','Keep notes short for {provider}',0.8)")
        assert "Keep notes short" in turn() and "Keep notes short" not in turn()
        skill = {"name": "notes-" + provider, "description": "Notes", "trigger": "manual",
                 "users": [], "everyone": True, "enabled": True, "body": "Check the invoice first."}
        sid = api(url + "/skills", skill)["id"]
        assert not turn().strip()
        api(url + "/skills", {**skill, "id": sid, "revision": 1, "trigger": "ask"})
        assert "Check the invoice first" in turn() and "Check the invoice first" not in turn()
        api(url + "/skills", {**skill, "id": sid, "revision": 2, "trigger": "ask", "body": "Check each line."})
        assert "Check each line." in turn() and "Check each line." not in turn()
        api(url + "/skills", {**skill, "id": sid, "revision": 3, "enabled": False})
        assert "No procedures selected" in turn()

        sql(f"UPDATE projects SET dev='Target {provider}',commands='full' WHERE id='{pid}'")
        note = turn()
        assert f"Dev target Target {provider}" in note and "Commands: Full access" in note, note
        sql(f"UPDATE project_environments SET packs=ARRAY['linux'] WHERE project_id='{pid}'")
        assert "add-ons: linux" in turn() and "add-ons:" not in turn()
        sql(f"UPDATE project_environments SET packs='{{}}' WHERE project_id='{pid}'; "
            f"UPDATE projects SET dev='Local',commands=NULL WHERE id='{pid}'")
        assert "Commands: Approve" in turn()
        mid = str(uuid.uuid4())
        sql(f"""INSERT INTO dev_machines(id,name,kind,platform) VALUES ('{mid}','Desktop {provider}','tailscale','windows');
                INSERT INTO machine_maintenance(machine_id) VALUES ('{mid}');
                INSERT INTO project_environments(project_id,machine_id) VALUES ('{pid}','{mid}')""")
        assert "desktop" in turn() and "Tools now:" not in turn()
        sql(f"DELETE FROM project_environments WHERE machine_id='{mid}'")
        assert "Tools now:" in turn()

        note = turn("build")
        assert "Task type build" in note and "You are a builder." in note and "Working folder now:" in note, note
        assert "Task type ask" in turn() and "Task type" not in turn()
        head = subprocess.check_output(["git", "-C", project["path"], "rev-parse", "HEAD"], text=True).strip()
        sql(f"INSERT INTO worktree_states(conversation_id,landed) VALUES ('{cid}','{head}')")
        turn()
        assert "This checkout is new" in json.loads(log.read_text().splitlines()[-1])["prompt"]
        reviewer = CLAUDE if provider == "codex" else CODEX
        assert "YOLO is on for this work" in turn("build", reviewer=reviewer, yolo=True)
        assert "YOLO is off" in turn() and "YOLO" not in turn()
        assert sql(f"SELECT count(DISTINCT session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
        moved = api(url + "/runs", {"kind": "ask", "selection": reviewer,
                                   "conversation_id": cid, "prompt": "Switch model"})
        h.wait_for(moved, "complete")
        assert sql(f"SELECT session_reason FROM runs WHERE id='{moved['id']}'") == "model_switch"
        print(f"✓ {provider}: card, preferences, skill, target, tools, access and checkout deltas on one thread", flush=True)
