"""Private PLN suggestions and atomic roadmap edits on disposable fixtures."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import json
import time
import uuid


def key():
    return str(uuid.uuid4())


def exercise(h, project, fresh):
    api, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs, plan, split = url + "/runs", url + "/plan", url + "/split"
    other = f"projects/{fresh['id']}"
    home = Path(h.env["CODEX_HOME"])
    reply = home / "split-reply"
    guest = h.USER

    def revision():
        return int(sql(f"SELECT plan_revision FROM projects WHERE id='{pid}'"))

    def stream(name, purpose=""):
        return api(url + "/streams", {"name": name, "purpose": purpose})["id"]

    def card(sid, title, **values):
        return api(url + "/features", {"stream_id": sid, "title": title, "status": "next", **values})["id"]

    def launch(sid, **extra):
        return {"role": "PLN", "kind": "ask", "prompt": "", "request_id": key(),
                "stream_split": {"stream_id": sid}, "expected_plan_revision": revision(),
                "selection": {"workload": "medium"}, **extra}

    def detail(run):
        return url + "/stream-splits/" + run["id"]

    manual = stream("Manual")
    api(split, {"id": manual, "children": [{"name": "First"}, {"name": "Second"}]})
    sid = stream("Core Platform", "Early work across the product")
    outsider = stream("Unrelated scope")
    unknown = card(outsider, "UNRELATED_CARD")
    decision = api(url + "/decisions", {"body": "PRIVATE_DECISION"})["id"]
    a = card(sid, "Usage $deliver-sprint", summary="Watch quota " + "é" * 300 + "PRIVATE_TAIL",
             criteria="OUT_OF_SCOPE")
    b = card(sid, "Fallback at 90% usage", blockers=[a], decisions=[decision], status="in_progress")
    c = card(sid, "New harness releases", status="shipped")
    d = card(sid, "Check dev target", status="retired")
    doc = api(url + "/docs", {"feature_id": b, "title": "Design", "kind": "doc", "body": "PRIVATE_DOC"})
    api(url + "/decisions", {"body": "UNRELATED_DECISION"})
    api(runs, launch(sid), status=400)  # Solo
    api(url, {**project, "mode": "small"})
    api(other, {**fresh, "mode": "small"})
    api(runs, launch(outsider), status=400)
    api(runs, launch(manual), status=409)
    api(other + "/runs", launch(sid), status=404)
    first = launch(sid)
    for override in ({"role": "DEV"}, {"kind": "build"}, {"prompt": "Fake"}, {"request_id": None},
                     {"expected_plan_revision": None}, {"feature_id": a}, {"conversation_id": key()},
                     {"selection": {"workload": "unknown"}},
                     {"reviewer": {"workload": "quick"}}, {"spec_review": {"document_id": doc["id"], "revision": 1}}):
        api(runs, {**first, **override}, status=400)
    api(runs, launch(sid, expected_plan_revision=revision()-1), status=409)
    assert sql("SELECT count(*) FROM run_requests") == sql("SELECT count(*) FROM stream_splits") == "0"
    assert sql("SELECT count(*) FROM conversations") == "0"
    print("✓ Manual Solo split and size, role, source, request and revision guards before PLN", flush=True)

    api(url + "/presets", {"role": "PLN", "workload": "medium", "provider": "codex",
                           "model": "split-test", "effort": "high"})
    busy = api(runs, {"kind": "ask", "prompt": "Long running"})
    h.await_input(busy)
    before = revision()
    with ThreadPoolExecutor(4) as pool:
        copies = list(pool.map(lambda _: api(runs, first), range(4)))
    turn = copies[0]
    assert copies == [turn] * 4
    rid, cid = turn["id"], turn["conversation_id"]
    api(runs, launch(sid), status=409)
    api(runs, {**first, "selection": {"workload": "quick"}}, status=409)
    number = next(s["number"] for s in api(plan)["streams"] if s["id"] == sid)
    assert api(detail(turn)) == {"stream_id": sid, "number": number, "name": "Core Platform", "children": None, "stale": False}
    api(detail(turn), remote=guest, status=404)
    api(other + "/stream-splits/" + rid, status=404)
    api("state?conversation=" + cid, remote=guest, status=404)
    assert api(plan, remote=guest)["runs"] == []
    marker = {"stream_id": sid, "number": number, "name": "Core Platform", "proposed": False}
    pending = api("state?conversation=" + cid)
    assert pending["runs"][0]["stream_split"] == marker and "Watch quota" not in json.dumps(pending)
    separate = api(runs, first, remote=guest)
    api("runs/" + separate["id"] + "/cancel", {}, remote=guest)
    assert api(detail(separate), remote=guest)["children"] is None
    children = [
        {"name": "Model routing", "purpose": "Quota and fallback", "features": [b, a]},
        {"name": "Harness updates", "purpose": "CLI releases", "features": [c]},
        {"name": "Verification", "purpose": "Dev checks", "features": [d]},
    ]
    advice = "Quota and fallback belong together. Harness updates and dev checks can evolve separately."

    def answer(data):
        # PLN names cards by number.
        named = {f["id"]: f["number"] for f in api(plan)["features"]}
        data = [{**child, "features": [named.get(i, i) for i in child["features"]]} for child in data]
        return advice + "\n\n```json\n" + json.dumps({"children": data}) + "\n```"

    reply.write_text(answer(children))
    api("runs/" + busy["id"] + "/cancel", {})
    wait(busy, "cancelled")
    result = wait(turn, "complete")
    assert result["stream_split"] == {**marker, "proposed": True}
    assert result["model"] == "split-test" and result["effort"] == "high"
    assert result["answer"] == advice and not result["skills"] and not result["jobs"]
    assert not result["delivery"] and not result["worktree"] and not result["feature_id"]
    assert api(detail(turn))["children"] == children
    prompt = (home / "split-input").read_text()
    assert not any(card in prompt for card in (a, b, c, d))
    assert all(term in prompt for term in ("Role PLN", "Core Platform", "Early work",
               "Watch quota", "Usage $deliver-sprint", "New harness releases", "Check dev target"))
    assert not any(term in prompt for term in (unknown, "UNRELATED", "PRIVATE_", "OUT_OF_SCOPE"))
    assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{rid}'") == "1"
    assert sql(f"SELECT session_id IS NULL FROM runs WHERE id='{rid}'") == "t"
    assert revision() == before and api(plan)["runs"] == []
    print("✓ Private bounded input, one read-only PLN turn, cancellation, duplicate receipts and editable draft", flush=True)

    move = {"id": sid, "proposal_run_id": rid, "children": children}
    api(split, move, remote=guest, status=404)
    api(split, {**move, "id": outsider}, status=409)
    for ids in ([], [b], [b, c], [a, b, unknown]):
        invalid = [{**children[0], "features": ids}, *children[1:]]
        api(split, {**move, "children": invalid}, status=409)
        assert revision() == before and not any(s["name"] == "Model routing" for s in api(plan)["streams"])
    api(url, {**project, "mode": "solo"})
    assert api(detail(turn))["stale"]
    api(split, move, status=409)
    api(url, {**project, "mode": "small"})
    assert not api(detail(turn))["stale"]
    # A follow-up may repeat exactly the same data but can never create a draft.
    ordinary = {"role": "PLN", "kind": "ask", "prompt": "repeat context\n" + answer(children)}
    for request in [ordinary, {**ordinary, "conversation_id": cid}]:
        normal = wait(api(runs, request), "complete")
        assert "stream_split" not in normal and answer(children) in normal["answer"]
        assert "plan-feature" in normal["skills"] and "Watch quota" not in normal["answer"]
        if "conversation_id" in request:
            data = json.loads(normal["answer"].split("any current linked scope.\n")[1].splitlines()[0])
            assert data == {"stream": {"number": number, "name": "Core Platform"}}
        api(detail(normal), status=404)
    words = 'sc stream split "Model routing" "Quota and fallback" 1 2'
    for text, expected in [("Keep it together.", "Keep it together."), (words, words),
                           (answer(children).replace("```json", "```"),) * 2,
                           (answer(children[:-1]), advice),
                           (answer([{**children[0], "features": [unknown, a]}, *children[1:]]), advice)]:
        reply.write_text(text)
        result = wait(api(runs, launch(sid)), "complete")
        # An incomplete split is asked for once more, and here only the words come again.
        assert result["answer"] in (expected, f"{expected}\n\n{expected}") and result["stream_split"] == marker, (expected, result)
        assert api(detail(result))["children"] is None
        api(split, {**move, "proposal_run_id": result["id"]}, status=409)
    assert revision() == before
    print("✓ No automatic moves, foreign drafts, follow-up triggers or drafts from words, incomplete and keep replies", flush=True)

    api(url + "/features", {"id": a, "revision": 1, "title": "Usage $deliver-sprint",
                             "summary": "Watch quota " + "é" * 300 + "PRIVATE_TAIL",
                             "stream_id": sid, "status": "next", "criteria": "EDITED"}, remote=guest)
    assert api(detail(turn))["stale"]
    api(split, move, status=409)
    assert api(runs, first) == turn
    reply.write_text(answer(children))
    updated = wait(api(runs, launch(sid)), "complete")
    # Unrelated work should leave the draft usable.
    card(outsider, "Unrelated work")
    before = revision()
    h.stop()
    h.launch()
    assert not api(detail(updated))["stale"]
    edited = [{**children[0], "name": "Quota routing", "features": [b]},
              {**children[1], "features": [a, c]}, children[2]]
    apply = {**move, "proposal_run_id": updated["id"], "children": edited}
    order = [f["id"] for f in api(plan)["features"]]
    assert api(split, apply) == {"id": sid, "number": number, "name": "Core Platform"}
    api(split, apply, status=409)
    assert api(detail(updated))["stale"] and revision() == before + 1
    board = api(plan)
    assert [f["id"] for f in board["features"]] == order
    names = {s["id"]: s["name"] for s in board["streams"] if s["parent_id"] == sid}
    cards = {f["id"]: f for f in board["features"] if f["stream_id"] in names}
    assert {k: names[f["stream_id"]] for k, f in cards.items()} == {
        a: "Harness updates", b: "Quota routing", c: "Harness updates", d: "Verification"}
    assert [cards[k]["status"] for k in (a, b, c, d)] == ["next", "in_progress", "shipped", "retired"]
    assert cards[b]["blockers"] == [a] and cards[b]["decisions"] == [decision]
    assert api(url + "/docs/" + doc["id"])["feature_id"] == b
    api(url + "/features", {"title": "New", "stream_id": sid, "status": "next"}, status=409)
    print("✓ Stale revisions, restart, manual overrides, atomic confirmation, preserved links and summary parent", flush=True)

    selection = {"provider": "claude", "model": "sonnet", "workload": "quick"}
    claude = wait(api(runs, launch(outsider, selection=selection)), "complete")
    assert claude["answer"] == "Claude inspected the checkout read-only."
    assert not claude["stream_split"]["proposed"]
    busy = api(runs, {"kind": "ask", "prompt": "Long running"})
    h.await_input(busy)
    queued = api(runs, launch(outsider))
    card(outsider, "Added after submission")
    api("runs/" + busy["id"] + "/cancel", {})
    assert "before PLN started" in wait(queued, "failed")["progress"]
    assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{queued['id']}'") == "0"
    # The invited operator has no provider connection in this fixture.
    failed = api(runs, launch(outsider), remote=guest)
    for _ in range(100):
        result = api("state?conversation=" + failed["conversation_id"], remote=guest)["runs"][0]
        if result["status"] not in ("queued", "running"):
            break
        time.sleep(.05)
    assert result["status"] == "failed" and api(detail(failed), remote=guest)["children"] is None
    api(url + "/members", {"login": guest, "role": "remove"})
    api(detail(failed), remote=guest, status=403)
    api(url + "/members", {"login": guest, "role": "user"})
    api(detail(failed), remote=guest, status=404)
    api(split, apply, remote=guest, status=404)
    # A stream far past the old 80 cards: PLN reads every batch and one
    # proposal, by feature number, places every card.
    big = stream("Back catalog")
    sql(f"""INSERT INTO features(project_id,stream_id,title,summary,status)
            SELECT '{pid}','{big}','Card '||n,repeat('界',180),'shipped' FROM generate_series(1,130) n""")
    rows = [f for f in api(plan)["features"] if f["stream_id"] == big]
    numbers = [f["number"] for f in rows]
    reply.write_text(answer([{"name": "Mail", "purpose": "Mail", "features": numbers[:70]},
                             {"name": "Access", "purpose": "Access", "features": numbers[70:]}]))
    whole = wait(api(runs, launch(big)), "complete")
    prompt = (home / "split-input").read_text()
    assert "Batch 3 of 3" in prompt and "130 features in 3 batches" in prompt
    assert all(f'"title":"{f["title"]}"' in prompt for f in rows)
    draft = api(detail(whole))["children"]
    assert [len(c["features"]) for c in draft] == [70, 60]
    assert {i for c in draft for i in c["features"]} == {f["id"] for f in rows}
    api(split, {"id": big, "proposal_run_id": whole["id"], "children": draft})
    print("✓ A 130-card stream is reviewed in batches and split whole", flush=True)
    print("✓ Alternate provider, stale queued scope, disconnected login and revoked access", flush=True)


def native(h, root):
    """Check the installed CLIs at the loopback-only fake provider boundary."""
    api = h.request
    project = api("projects", {"name": "Example", "path": str(root), "verify": h.CHECK})
    url = "projects/" + project["id"]
    api(url, {**project, "mode": "small"})
    (root / "AGENTS.md").write_text("UNRELATED_PROJECT_INSTRUCTIONS")
    sid = api(url + "/streams", {"name": "Core Platform"})["id"]
    children, named = [], []
    for name in ("Harness updates", "Model routing"):
        card = api(url + "/features", {"title": name, "stream_id": sid, "status": "next",
                                      "criteria": "PRIVATE_CRITERIA"})["id"]
        children.append({"name": name, "purpose": name + " work", "features": [card]})
        # PLN names cards by number.
        number = next(f["number"] for f in api(url + "/plan")["features"] if f["id"] == card)
        named.append({**children[-1], "features": [number]})
    answer = "Separate releases from usage management."
    (root.parent / "split-reply").write_text(answer + "\n```json\n" + json.dumps({"children": named}) + "\n```")
    for provider, model in [("codex", "local-test"), ("claude", "sonnet")]:
        revision = api("state")["projects"][0]["plan_revision"]
        turn = api(url + "/runs", {"role": "PLN", "prompt": "", "request_id": key(), "kind": "ask",
                    "stream_split": {"stream_id": sid}, "expected_plan_revision": revision,
                    "selection": {"workload": "quick", "provider": provider, "model": model}})
        result = h.wait_for(turn, "complete")
        assert result["answer"] == answer and result["stream_split"]["proposed"]
        assert api(url + "/stream-splits/" + turn["id"])["children"] == children
        calls = (root.parent / provider / "calls").read_text().splitlines()
        # One request for each stream it marks, then its words.
        call, *more = [json.loads(line) for line in calls if "Subfloor. Role PLN. Stream split." in line]
        assert len(more) == len(children)
        tools = {t["name"] for t in call.get("tools", [])}
        # Some Codex builds advertise a Plan-mode question even without
        # tools. The host rejects that RPC, exercised by fixture-codex.
        assert tools - {"DeferredToolPlaceholder", "message_user"} == {{"codex": "sc"}.get(provider, "mcp__subfloor__sc")}, tools
        for namespace in call.get("tools", []):
            if namespace["name"] == "message_user":
                assert {tool["name"] for tool in namespace["tools"]} == {"request_user_input"}
        assert "PRIVATE_CRITERIA" not in str(call) and "UNRELATED_PROJECT_INSTRUCTIONS" not in str(call)
        print(f"✓ Installed {provider} saw one split request with one tool, sc, and no project files or helpers", flush=True)
