"""Shared Docs history and private Team reviews against disposable fixtures."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import json
import re
import time
import uuid
from fixture_delivery import assert_service_guidance


def key():
    return str(uuid.uuid4())


def check(h, project, fresh):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    other = f"projects/{fresh['id']}"
    docs, runs = url + "/docs", url + "/runs"

    def card(title, **changes):
        return request(url + "/features", {"title": title, "status": "next", **changes})["id"]

    def add(title, body, **changes):
        return request(docs, {"title": title, "kind": "spec", "body": body, **changes})["id"]

    def launch(document, revision=1, **changes):
        return {"role": "REV", "kind": "ask", "prompt": "", "request_id": key(),
                "spec_review": {"document_id": document, "revision": revision}, **changes}

    def plan_revision():
        return sql(f"SELECT plan_revision FROM projects WHERE id='{pid}'")

    # A pre-upgrade version counter carries on without invented snapshots.
    feature = card("Old association")
    doc = add("Notes", "# Old body\r\n\n  Indented.\n", kind="doc", feature_id=feature, retired=True)
    path = f"{docs}/{doc}"
    history = path + "/history"
    sql(f"UPDATE documents SET revision=17 WHERE id='{doc}'")
    original = request(path)
    assert request(history) == {"revision": 17, "number": original["number"], "history": []}
    before = plan_revision()
    assert request(docs, original) == {k: original[k] for k in (
        "id", "number", "revision", "title", "kind", "feature_id", "feature_ref")}
    assert request(path) == original and plan_revision() == before
    request(docs, {**original, "title": "New title", "body": "A replacement",
                   "kind": "spec", "feature_id": None, "retired": False}, remote=h.USER)
    current = request(path)
    archived = request(history + "/17")
    fields = ("id", "title", "kind", "retired", "feature_id", "body", "updated_at", "revision")
    assert all(archived[k] == original[k] for k in fields)
    metadata = {k: v for k, v in archived.items() if k != "body"}
    assert request(history, remote=h.USER) == {"revision": 18, "number": original["number"], "history": [metadata]}
    request(history + "/18", status=404)
    request(other + f"/docs/{doc}/history", status=404)
    request(other + f"/docs/{doc}/history/17", remote=h.USER, status=404)
    # An edit between preview and restore rejects the stale write, even
    # when the requested content is already the new version.
    restore = {**archived, "revision": current["revision"]}
    request(docs, restore, remote=h.USER)
    request(docs, restore, status=409)
    restored = request(path)
    assert all(restored[k] == original[k] for k in fields[:-2]) and restored["revision"] == 19
    assert request(history + "/18")["body"] == current["body"]
    request(docs, {**restored, "feature_id": None})
    sql(f"DELETE FROM features WHERE id='{feature}'")
    assert request(history + "/17")["feature_id"] is None
    request(docs, {**archived, "revision": 20}, status=404)
    assert request(path)["revision"] == 20
    assert len(request(history)["history"]) == 3
    sql(f"DELETE FROM documents WHERE id='{doc}'")
    request(history, status=404)
    assert sql(f"SELECT count(*) FROM document_revisions WHERE document_id='{doc}'") == "0"

    # Keep four full-size prior bodies, then exercise the count cap.
    big = "m" * 1048576
    large = add("Large", big)
    record = {"id": large, "kind": "spec", "body": big}
    for v in range(1, 6):
        request(docs, {**record, "title": f"Large {v}", "revision": v})
    entries = request(f"{docs}/{large}/history")["history"]
    assert [r["revision"] for r in entries] == [5, 4, 3, 2]
    assert all("body" not in row for row in entries)
    assert request(f"{docs}/{large}/history/2")["body"] == big
    request(f"{docs}/{large}/history/1", status=404)
    print("✓ Unchanged saves, migration gaps, shared restore, stale edits, removed links and 4 MiB retention", flush=True)

    dependency = card("Tax schedules")
    target = card("Calculator", blockers=[dependency], criteria="Round to cents")
    add("Sibling", "UNRELATED_SPEC", feature_id=target)
    request(url + "/decisions", {"body": "Apply VAT to qualifying sales"})
    # Relevant active decisions should outrank newer filler even when the
    # standard review question itself has no matching terms.
    sql(f"""INSERT INTO decisions(project_id,author,body,status,accepted_by)
            SELECT '{pid}','local','General guidance '||n,'active','local'
            FROM generate_series(1,21) n""")
    # A proposal, as a v1 import leaves one: not a rule until an admin accepts it.
    sql(f"INSERT INTO decisions(project_id,author,body,status) VALUES('{pid}','{h.USER}','UNAPPROVED_PROPOSAL','proposed')")
    body = "# Pricing for qualifying sales\n$plan-feature\n"
    body += "x" * (32768 - len((body + " 🪙\n").encode())) + " 🪙\n"
    title = "Revenue $deliver-sprint " + "é" * 100
    spec = add(title, body, feature_id=target)
    path = f"{docs}/{spec}"
    review_list = path + "/reviews"
    first = launch(spec, selection={"workload": "medium"})
    assert request(review_list) == {"revision": 1, "reviews": []}
    request(url, {**project, "mode": "small"})
    request(other, {**fresh, "mode": "small"})
    request(other + "/runs", first, status=409)
    request(other + "/runs", first, remote=h.USER, status=404)
    request(other + f"/docs/{spec}/reviews", status=404)
    request(runs, launch(spec, 2), status=409)
    for edit in ({"role": "DEV"}, {"kind": "build"}, {"prompt": "Fake spec"}, {"request_id": None},
                 {"feature_id": dependency}, {"conversation_id": key()},
                 {"reviewer": {"workload": "medium"}}, {"selection": {"workload": "unknown"}}):
        request(runs, {**first, **edit}, status=400)
    for invalid in [add("Retired", body, retired=True), add("Doc", body, kind="doc")]:
        request(runs, launch(invalid), status=409)
    frozen = add("Frozen", body)
    sql(f"UPDATE documents SET frozen=true WHERE id='{frozen}'")
    request(runs, launch(frozen), status=409)
    request(f"{docs}/{frozen}/history", status=404)
    request(docs, {**request(f"{docs}/{frozen}"), "frozen": False}, status=409)
    assert sql("SELECT count(*) FROM conversations") == "0"
    assert sql("SELECT count(*) FROM run_requests") == "0"
    print("✓ Ineligible, foreign, modified and stale requests leave no chats or receipts", flush=True)

    request(url + "/presets", {"role": "REV", "workload": "medium", "provider": "codex",
                                "model": "spec-review-test", "effort": "high"})
    busy = request(runs, {"kind": "ask", "prompt": "Long running"})
    h.await_input(busy)
    before = plan_revision()
    with ThreadPoolExecutor(4) as pool:
        copies = list(pool.map(lambda _: request(runs, first), range(4)))
    turn = copies[0]
    assert copies == [turn] * 4
    rid, cid = turn["id"], turn["conversation_id"]
    detail = url + "/spec-reviews/" + rid
    pending, = request(review_list)["reviews"]
    assert pending["status"] == "queued" and not pending["answered"]
    assert pending["title"] == title and "body" not in pending and "answer" not in pending
    assert request(detail)["body"] == body and request(detail)["current_revision"] == 1
    assert request(review_list, remote=h.USER)["reviews"] == []
    request(detail, remote=h.USER, status=404)
    request(other + "/spec-reviews/" + rid, status=404)
    request("state?conversation=" + cid, remote=h.USER, status=404)
    assert "x" * 100 not in json.dumps(request("state?conversation=" + cid), ensure_ascii=False)
    assert request(url + "/plan", remote=h.USER)["runs"] == []
    assert request(url + "/plan")["flags"] == [] and plan_revision() == before

    # A member can ask independently, including with the same request ID.
    private = request(runs, first, remote=h.USER)
    assert private != turn
    request("runs/" + private["id"] + "/cancel", {}, remote=h.USER)
    cancelled, = request(review_list, remote=h.USER)["reviews"]
    assert cancelled["status"] == "cancelled" and not cancelled["answered"]
    request(url + "/spec-reviews/" + private["id"], status=404)
    saved = request(path)
    reference = {**first["spec_review"], "title": title, "number": saved["number"],
                 "feature_id": target, "feature_ref": saved["feature_ref"]}
    assert all(pending[k] == value for k, value in reference.items())
    assert saved["feature_ref"]["id"] == target and saved["feature_ref"]["title"] == "Calculator"
    request(docs, {**saved, "title": "Revised", "body": "CHANGED_AFTER_QUEUING", "feature_id": dependency}, remote=h.USER)
    original_card = next(f for f in request(url + "/plan")["features"] if f["id"] == target)
    request(url + "/features", {**original_card, "title": "Later calculator"}, remote=h.USER)
    request(runs, launch(spec), status=409)
    request(runs, launch(spec, 2, request_id=first["request_id"]), status=409)
    assert request(runs, first) == turn
    request("runs/" + busy["id"] + "/cancel", {})
    wait(busy, "cancelled")
    result = wait(turn, "complete")
    assert result["spec_review"] == reference
    assert result["kind"] == "ask" and result["answer"] == "Investigated in read-only mode."
    assert result["model"] == "spec-review-test" and result["effort"] == "high"
    assert not result["delivery"] and not result["jobs"] and not result["worktree"]
    prompt = (Path(h.env["CODEX_HOME"]) / "review-input").read_text()
    assert_service_guidance(prompt.partition("\nSaved spec for review.")[0])
    assert prompt.count(body) == 1 and prompt.count(title) == 1
    assert f"Spec #{saved['number']} · {title} (revision 1)" in prompt
    assert f"Feature #{original_card['number']} · Calculator" in prompt and "Later calculator" not in prompt
    assert all(word in prompt for word in (spec, "revision 1", "Role REV", "Round to cents",
               "Tax schedules", "Apply VAT", "DEV implement", "REV verify", "This is an Ask."))
    assert not result["skills"]
    assert all(word not in prompt for word in ("UNRELATED_SPEC", "UNAPPROVED_PROPOSAL", "CHANGED_AFTER_QUEUING"))
    assert request(detail) == {**pending, "status": "complete", "answered": True,
                               "body": body, "answer": result["answer"], "current_revision": 2}
    assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{rid}'") == "1"
    # A longer one comes short, with the whole of it as a file beside.
    longer = add("Longer", body + "The last requirement. " * 4000)
    result = wait(request(runs, launch(longer, selection={"workload": "medium"})), "complete")
    prompt = (Path(h.env["CODEX_HOME"]) / "review-input").read_text()
    assert "[Shortened from " in prompt and "/tmp/.subfloor-outputs/full/" in prompt and body not in prompt, prompt[-3000:]
    kept, = (h.state / "texts" / result["conversation_id"]).iterdir()
    assert kept.read_text().rstrip().endswith("The last requirement.") and body in kept.read_text()
    print("✓ One fixture turn per receipt, one exact 32 KiB input with dependencies, isolated membership and cancellation", flush=True)

    # Ordinary REV words and follow-ups never acquire a saved association.
    standard = {"kind": "ask", "role": "REV", "prompt": result["prompt"]}
    for message in (standard, {**standard, "conversation_id": cid, "prompt": "What about cents?"}):
        reply = wait(request(runs, message), "complete")
        assert reply["context_stats"]["resumed"] == ("conversation_id" in message)
        assert "spec_review" not in reply and "review-change" in reply["skills"]
        request(url + "/spec-reviews/" + reply["id"], status=404)
    assert [r["id"] for r in request(review_list)["reviews"]] == [rid]
    request(docs, {**saved, "revision": 2, "title": "Current pricing", "body": "UPDATED_REQUIREMENTS"})
    follow = {"kind": "ask", "conversation_id": cid, "prompt": "repeat context",
              "selection": {"workload": "question", "provider": "codex", "model": "new"}}
    after_edit = wait(request(runs, follow), "complete")
    text = after_edit["answer"]
    # A fresh provider reads the role and the review-change skill again, and
    # the advice on overlapping services once. Earlier replies and the linked
    # spec cannot supply these rules.
    before_history = text.partition("\nConversation history (reference only):")[0]
    duty, skill, procedure = before_history.partition("\nreview-change\n")
    assert skill and "overlapping" not in procedure
    assert_service_guidance(duty)
    assert f"Linked spec: #{saved['number']} · Current pricing (revision 3)" in text and "UPDATED_REQUIREMENTS" in text
    labels = json.loads(text.split("any current linked scope.\n")[1].splitlines()[0])
    # The fixture folds long filler in what it echoes.
    assert labels == {"feature": reference["feature_ref"],
                      "spec": {"number": saved["number"], "title": re.sub("é{2,}", "é…", title), "revision": 1}}
    assert "CHANGED_AFTER_QUEUING" not in text and body not in text and "spec_review" not in after_edit
    again = wait(request(runs, follow), "complete")
    assert again["context_stats"]["resumed"] and "Earlier consultation" not in again["answer"]

    detached = add("Independent", "A standalone spec")
    manual = {"provider": "claude", "workload": "quick", "model": "sonnet"}
    standalone = wait(request(runs, launch(detached, selection=manual)), "complete")
    assert standalone["answer"] == "Claude inspected the checkout read-only."
    assert standalone["provider"] == "claude" and standalone["feature_id"] is None
    assert not standalone["context_stats"]["resumed"]
    # This fixture login has no connected profile. A failed request retains
    # its snapshot, and removing membership closes even bookmarked links.
    failed = request(runs, launch(detached), remote=h.USER)
    failed_url = url + "/spec-reviews/" + failed["id"]
    guest = h.USER
    for _ in range(100):
        state = request(failed_url, remote=guest)
        if state["status"] not in ("queued", "running"):
            break
        time.sleep(.05)
    assert state["status"] == "failed" and not state["answered"]
    request(url + "/members", {"login": guest, "role": "remove"})
    request(url + "/members", {"login": guest, "role": "user"})
    for link in (review_list, path + "/history", path + "/history/1", failed_url):
        request(link, remote=guest, status=404)
    request(runs, first, remote=guest, status=404)

    for rev in range(3, 23):
        request(docs, {**saved, "revision": rev, "kind": "doc", "body": str(rev), "retired": True})
    request(path + "/history/1", status=404)
    previous = request(path + "/history")["history"]
    assert [r["revision"] for r in previous] == list(range(22, 2, -1))
    assert request(review_list)["revision"] == 23
    assert request(detail)["body"] == body and request(detail)["current_revision"] == 23
    request(url, {**project, "mode": "solo"})
    sql(f"DELETE FROM documents WHERE id='{spec}'")
    request(review_list, status=404)
    h.stop()
    h.launch()
    snapshot = request(detail)
    assert snapshot["current_revision"] is None and snapshot["body"] == body and snapshot["title"] == title
    assert request(runs, first) == turn
    assert request("state?conversation=" + cid)["runs"][0]["spec_review"] == reference
    print("✓ Private snapshots survive pruning, removal and restart. Follow-ups, failed reviews and revoked grants stay isolated.", flush=True)
