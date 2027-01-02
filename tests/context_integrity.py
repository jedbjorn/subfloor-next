"""Historical links and shared decisions, on integration.py's disposable host only."""
import json
import subprocess
import uuid
from concurrent.futures import ThreadPoolExecutor


def exercise(h, project, fresh):
    continuity(h, project)
    request, wait_for, sql, user = h.request, h.wait_for, h.sql, h.USER
    pid, other = project["id"], fresh["id"]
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
    # A member's decision is theirs and in force. A teammate's is not theirs to replace.
    unrelated = publish("Different question", remote=user)
    request(url + "/decisions", {"body": "Not mine to replace", "supersedes": original}, remote=user, status=403)
    prior = original
    for rule in ("Keep grapheme clusters", "Store normalized clusters"):
        before = feature()
        revision = plan_revision()
        current = publish(rule, prior)
        after = feature()
        assert after["revision"] == before["revision"] + 1 and plan_revision() == revision + 1
        assert after["decisions"] == [current]
        assert next(f for f in request(url + "/plan")["features"] if f["id"] == second)["decisions"] == [current]
        assert before["decisions"] == [prior]
        request(url + "/features", {**after, "decisions": [prior]}, status=400)
        states = {d["id"]: d["status"] for d in request("state?project=" + pid)["decisions"]}
        assert prior not in states and states[unrelated] == "active"
        # More relevant, more recent candidates would crowd out an unlinked replacement.
        sql(f"""INSERT INTO decisions(project_id,author,body,status,accepted_by)
                SELECT '{pid}','local','Repeat context filler '||n,'active','local'
                FROM generate_series(1,21) n""")
        item = request(url + "/runs", {"kind": "ask", "prompt": "repeat context",
                                       "feature_id": fid, "selection": selection})
        answer = wait_for(item, "complete")["answer"]
        assert rule in answer and "Original grapheme" not in answer
        assert rule == "Keep grapheme clusters" or "Keep grapheme clusters" not in answer
        prior = current

    # Competing replacements serialize with edits and cannot publish twice.
    def replace(name):
        try:
            return publish("Option " + name, prior)
        except AssertionError as error:
            assert error.args[0][2] == 409, error

    with ThreadPoolExecutor(2) as pool:
        winners = list(filter(None, pool.map(replace, ("A", "B"))))
    assert len(winners) == 1 and feature()["decisions"] == winners
    # Retiring takes a decision off its cards. Where an earlier version left the link, a save
    # that leaves it alone goes through. Taken off, it cannot be linked again.
    gone = publish("Out of force while the card is open")
    card = next(f for f in request(url + "/plan")["features"] if f["id"] == second)
    both = card["decisions"] + [gone]
    linked = f"SELECT count(*) FROM feature_decisions WHERE feature_id='{second}'"
    request(url + "/features", {**card, "decisions": both})
    request(f"entries/{gone}/retire", {})
    assert sql(linked) == "1"
    sql(f"INSERT INTO feature_decisions VALUES('{second}','{gone}')")
    request(url + "/features", {**card, "title": "Unicode display, reworded", "decisions": both})
    assert sql(linked) == "2"
    request(url + "/features", card)
    assert sql(linked) == "1"
    request(url + "/features", {**card, "decisions": both}, status=400)
    print("✓ Replacements preserve linked instructions under 21 newer rules, stale edits and competing writes", flush=True)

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

    # A fresh workspace legitimately selects the most recent chat.
    # Use a different valid chat for the mismatched output link.
    wrong = next(c["id"] for c in recent["conversations"] if c["id"] != recent["conversation_id"])
    fixture = {"project": pid, "conversation": cid, "review": rid, "outputs": outputs, "feature": fid,
               "replaced": winners[0], "wrong": wrong}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--context", json.dumps(fixture)], check=True)


def stopped_delivery(h, project):
    """Stop during independent review: the only editing thread belongs to DEV."""
    url = f"projects/{project['id']}/runs"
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
        # Decisions and preferences: one note at the end names what is new,
        # changed and no longer in force for this chat, and nothing else. The
        # message after carries none. What a teammate decides is never in it.
        kept = api(url + "/decisions", {"body": f"Round half up for {provider}"})
        gone = api(url + "/decisions", {"body": f"Old rule for {provider}"})
        api(url + "/decisions", {"body": f"A teammate's rule for {provider}"}, remote=h.USER)
        note = turn()
        assert note.count("- New whole-project decision: ") == 2 and "teammate" not in note, note
        assert not turn().strip()
        sql(f"UPDATE decisions SET read_as='one_case',revision=revision+1 WHERE id='{kept['id']}'")
        api(f"entries/{gone['id']}/retire", {"revision": api(f"entries/{gone['id']}")["entry"]["revision"]})
        added = api(url + "/decisions", {"body": f"Tax shows per line for {provider}"})
        sql(f"UPDATE preferences SET project_id='{pid}',revision=revision+1 WHERE body='Keep notes short for {provider}'")
        note = turn()
        head, *lines = note.strip().splitlines()
        assert head == "What this chat was told changed. Only these differ; the rest stand.", note
        assert sorted(lines) == sorted([
            f"- Changed, whole-project decision: Decision #{kept['number']} · Round half up for {provider} "
            "· One case: it changes nothing else",
            f"- No longer in force: Decision #{gone['number']} · Old rule for {provider}",
            f"- New whole-project decision: Decision #{added['number']} · Tax shows per line for {provider}",
            f"- Changed, project preference: Keep notes short for {provider}"]), note
        assert not turn().strip()
        # More than ten changes all arrive in one note, withdrawals first, and
        # are counted as told once so the next message hears none again.
        first_batch = [api(url + "/decisions", {"body": f"Batch {i} rule for {provider}"}) for i in range(14)]
        note = turn()
        assert note.count("- New whole-project decision: ") == 14, note
        assert not turn().strip()
        for d in first_batch[:3]:
            api(f"entries/{d['id']}/retire", {"revision": api(f"entries/{d['id']}")["entry"]["revision"]})
        for i in range(12):
            api(url + "/decisions", {"body": f"Followup {i} rule for {provider}"})
        head, *lines = turn().strip().splitlines()
        assert head == "What this chat was told changed. Only these differ; the rest stand.", head
        withdrawn = {f"- No longer in force: Decision #{first_batch[i]['number']} · Batch {i} rule for {provider}"
                     for i in range(3)}
        assert len(lines) == 15 and set(lines[:3]) == withdrawn, lines
        assert all(line.startswith("- New whole-project decision: ") for line in lines[3:]), lines
        assert not turn().strip()
        # A session from before this part existed has its lists from its
        # start: it goes on, takes the part up and is sent nothing again.
        sql(f"""UPDATE runs SET session_parts=session_parts-'entries'||'{{"preferences":"old mark"}}'
                WHERE conversation_id='{cid}' AND session_parts IS NOT NULL""")
        assert not turn().strip()
        assert sql(f"""SELECT session_parts->'entries'->'has' ? '{added['id']}' FROM runs
                       WHERE conversation_id='{cid}' ORDER BY created_at DESC LIMIT 1""") == "t"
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
        print(f"✓ {provider}: card, decisions, preferences, skill, target, tools, access and checkout deltas on one thread", flush=True)
    lists(h, project)


def lists(h, project):
    """What a new session is given: its own person's lists, by the stream of its feature."""
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    order = ("Within a list the newest is first, and a newer entry holds over an older one. A stream's own decision "
             "holds over a related one, a related one over a whole-project one, a project preference over a global one. "
             "An entry marked Later, One case or Taken back is not applied.\n")

    def told(feature=None, remote=None):
        extra = {"feature_id": feature} if feature else {}
        turn = api(url + "/runs", {"kind": "ask", "prompt": "repeat context", **extra,
                                   "selection": {"provider": "codex", "workload": "question", "model": "first"}})
        return h.wait_for(turn, "complete")["answer"]

    def decide(body, stream=None, remote=None, relate=()):
        made = {**api(url + "/decisions", {"body": body}, remote=remote), "body": body}
        if stream:
            made = api(f"entries/{made['id']}", {"revision": 1, "place": "stream", "stream": stream["id"],
                                                  "relate": [s["id"] for s in relate]}, remote=remote)["entry"]
        return made

    def between(text, start, end):
        return text.partition(start)[2].partition(end)[0]

    ledger = api(url + "/streams", {"name": "Ledger", "purpose": "What is booked"})
    printing = api(url + "/streams", {"name": "Printing", "purpose": "What is printed"})
    book = api(url + "/features", {"title": "Booking", "status": "next", "stream_id": ledger["id"]})
    slips = api(url + "/features", {"title": "Slips", "status": "next", "stream_id": printing["id"]})
    name = lambda s: f"Stream #{s['number']} · {s['name']}"
    first = decide("Ledger lines are never changed", ledger)
    shared = decide("Amounts print with a thousands separator", ledger, relate=[printing])
    marked = decide("Reprint a slip on request", printing)
    sql(f"UPDATE decisions SET later=true,revision=revision+1 WHERE id='{marked['id']}'")
    local = decide("Slips print on A6", printing)
    decide("A teammate prints on A4", printing, remote=h.USER)
    replaced = decide("Slips carry a logo")
    current = {**api(url + "/decisions", {"body": "Slips carry no logo", "supersedes": replaced["id"]}),
               "body": "Slips carry no logo"}
    sql(f"INSERT INTO preferences(login,body,impact,project_id) VALUES ('local','Answer in the list form',0.5,'{pid}')")
    line = lambda d: f"- Decision #{d['number']} · {d['body']}"

    slip = told(slips["id"])
    # The stream's own, newest first, with the mark. Then the related one,
    # with the stream it is from, and not in the stream's own list.
    assert between(slip, f"Stream decisions, {name(printing)}:\n", "Related decisions:\n") == (
        line(local) + "\n" + line(marked) + " · Later: plan for it, do not build it now\n"), slip
    assert between(slip, "Related decisions:\n", "Whole-project decisions:\n") == (
        line(shared) + f" · from {name(ledger)}\n"), slip
    whole = between(slip, "Whole-project decisions:\n", "\nPrivate personal preferences.")
    assert line(current) + "\n" in whole and whole.count("Slips carry") == 1 and first["body"] not in slip, slip
    assert "teammate" not in slip and "who decided" not in slip
    assert slip.count("Current project decisions:\n") == 1 and slip.count(order) == 1
    assert slip.index("Current project decisions:") < slip.index("Private personal preferences.") < slip.index(order)
    assert between(slip, "Project preferences:\n", "Global preferences:\n").startswith("- Answer in the list form\n"), slip
    # The other stream: both are its own, and it has no related list.
    booked = told(book["id"])
    assert between(booked, f"Stream decisions, {name(ledger)}:\n", "Whole-project decisions:\n") == (
        line(shared) + "\n" + line(first) + "\n"), booked
    assert "Related decisions" not in booked and local["body"] not in booked
    # No card: the whole project and the preferences, and no stream list.
    plain = told()
    assert "Stream decisions" not in plain and "Related decisions" not in plain and line(current) in plain
    assert first["body"] not in plain and order in plain
    # The teammate's new chat holds the teammate's own and none of these.
    assert sql(f"SELECT count(*) FROM entries_given('{h.USER}','{pid}') e WHERE e.body LIKE 'A teammate prints%'") == "1"
    assert sql(f"SELECT count(*) FROM entries_given('{h.USER}','{pid}') e WHERE e.owner<>'{h.USER}'") == "0"
    print("✓ A new session holds its own person's lists: the stream's decisions, the related ones with their stream, "
          "the whole project's, marks, preferences and the order text. Nothing replaced, nothing of a teammate's.", flush=True)

    # A stream that was split: its decisions and its related marks hold for
    # each substream, as that substream's own. Twenty of a substream's own
    # stand beside them.
    api(url + "/split", {"id": printing["id"], "children": [
        {"name": "Paper", "purpose": "What goes on paper", "features": [slips["id"]]},
        {"name": "Screens", "purpose": "What goes on screens", "features": []}]})
    paper = next(s for s in api(url + "/plan")["streams"] if s["name"] == "Paper")
    for n in range(20):
        decide(f"Paper rule {n}", paper)
    after = told(slips["id"])
    own = between(after, f"Stream decisions, {name(paper)}:\n", "Related decisions:\n")
    assert own.count("- Decision #") == 22 and line(local) in own and own.count("Paper rule") == 20, after
    assert between(after, "Related decisions:\n", "Whole-project decisions:\n") == line(shared) + f" · from {name(ledger)}\n"
    print("✓ A split stream passes its decisions and related marks on to its substreams, beside twenty of their own.", flush=True)
