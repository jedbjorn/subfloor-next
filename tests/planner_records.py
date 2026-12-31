"""Public sprint records on integration.py's disposable server and fake providers."""
import json
import subprocess
import sys
import uuid

from fixture_delivery import DOCS, SPEC


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs, docs = url + "/runs", url + "/docs"
    request(url, {**project, "mode":"small"})
    feature = request(url + "/features", {"title":"Calculator totals", "status":"next"})["id"]
    draft = {"kind":"spec", "title":"Addition draft", "body":"Original scope", "feature_id":feature}
    draft_id = request(docs, draft)["id"]

    def plan():
        return request(url + "/plan", remote=h.USER)

    def document(key):
        return request(f"{docs}/{key}", remote=h.USER)

    def revision():
        return next(p["plan_revision"] for p in request("state")["projects"] if p["id"] == pid)

    dev = {"provider":"codex","workload":"big","model":"standard"}
    rev = {"provider":"claude","workload":"medium","model":"sonnet"}
    sprint = {"kind":"sprint", "feature_id":feature, "selection":dev, "planner":dev, "reviewer":rev}
    before = revision()
    launch = {**sprint, "request_id":str(uuid.uuid4()), "expected_plan_revision":before,
              "prompt":"Private brief REV_REPAIR_STEER REV_HIGH REV_LOW VERIFY_MUTE. Do a live check."}
    turn = request(runs, launch)
    active = h.await_input(turn, lambda r:r["delivery"]["stage"] == "repair" and r["input_open"])
    assert request(runs, launch) == turn
    assert revision() == before + 1 and len(plan()["docs"]) == 1
    flag, = plan()["flags"]
    assert flag["title"] == "Clarify the calculator example" and flag["feature_id"] == feature
    assert flag["priority"] == "low"
    assert active["delivery"]["rounds"][0]["flags"] == [flag["id"]]

    # Another member edits the source and resolves the issue before re-review.
    request(docs, {**draft, "id":draft_id, "revision":1, "body":"New working copy"}, remote=h.USER)
    request(url + "/flags", {**flag, "title":"Human resolution", "resolved":True}, remote=h.USER)
    edited = revision()
    request("runs/" + turn["id"] + "/steer",
            {**h.update("Private steering. Add a regression test and finish now"), "stage":"repair"})
    done = wait(turn, "verified")
    delivery = done["delivery"]
    assert delivery["stage"] == "concluded" and "Original scope" in delivery["scope"]
    first, last = delivery["rounds"]
    assert first["flags"] == [flag["id"]]
    assert [c["result"] for c in last["verified"]["criteria"]] == ["flagged"]
    spec_id, doc_id = (delivery["conclusion"][k] for k in ("spec_id", "doc_id"))
    spec, guide = document(spec_id), document(doc_id)
    assert spec["frozen"] and spec["kind"] == "spec" and spec["body"] == delivery["plan"]["spec"] == SPEC
    assert not guide["frozen"] and guide["kind"] == "doc" and guide["body"] == DOCS
    assert all(d["feature_id"] == feature for d in (spec, guide))
    assert {spec["number"], guide["number"], document(draft_id)["number"]} == {1, 2, 3}
    assert all(d["feature_ref"] == {"id": feature, "number": 1, "title": "Calculator totals"}
               for d in (spec, guide))
    assert document(draft_id)["body"] == "New working copy" and document(draft_id)["revision"] == 2
    shared = plan()
    assert len(shared["docs"]) == 3 and not shared["runs"]
    assert all("body" not in d and d["frozen"] == (d["id"] == spec_id) for d in shared["docs"])
    # Approved, but nothing was seen working: the card waits for the person.
    assert shared["features"][0]["status"] == "next" and shared["features"][0]["delivered"] == {}
    resolved, unavailable = sorted(shared["flags"], key=lambda f: f["number"])
    assert unavailable["title"] == "The live check returned no usable result" and not unavailable["resolved"]
    assert unavailable["feature_id"] == feature and last["flags"] == [flag["id"], unavailable["id"]]
    assert resolved["id"] == flag["id"] and resolved["resolved"] and resolved["title"] == "Human resolution"
    assert flag["number"] == resolved["number"] == 1
    assert sql(f"SELECT original_title FROM flag_numbers WHERE flag_id='{flag['id']}'") == flag["title"]
    assert sql(f"SELECT original_title FROM document_numbers WHERE document_id='{doc_id}'") == guide["title"]
    # Who changed a record is shown to its members, in that one field.
    def nameless(value):
        if isinstance(value, dict):
            return {k: nameless(v) for k, v in value.items() if k != "changed_by"}
        return [nameless(v) for v in value] if isinstance(value, list) else value
    assert guide["changed_by"].startswith(h.OWNER)
    public = json.dumps(nameless([shared, spec, guide]))
    for private in (turn["id"], turn["conversation_id"], launch["prompt"], "Private steering", h.USER, h.OWNER,
                    delivery["conclusion"]["summary"], done["worktree"], done["verification"]):
        assert private and json.dumps(private)[1:-1] not in public
    # The verification flag, the documents and the card.
    assert revision() == edited + 3
    assert request(runs, launch) == turn and revision() == edited + 3 and plan() == shared
    print("✓ Concurrent draft and flag edits survive re-review, one private receipt and one public pair", flush=True)

    for change in ({"body":"replace"}, {"title":"rename"}, {"kind":"doc"}, {"feature_id":None},
                   {"retired":True}, {"frozen":False}):
        request(docs, {**spec, **change}, remote=h.USER, status=409)
    other = next(p["id"] for p in request("state")["projects"] if p["id"] != pid)
    request(f"projects/{other}/docs/{spec_id}", status=404)
    request(f"projects/{other}/docs/{spec_id}", remote=h.USER, status=404)
    request("state?review=" + turn["id"], remote=h.USER, status=404)
    assert document(spec_id) == spec and revision() == edited + 3

    # Fill all eight active slots and all 32 KiB. Historical specs must never
    # consume either limit, or appear among the linked inputs on future runs.
    if "--planner-browser" in sys.argv:
        subprocess.run(["node", "tests/planner-records.mjs", str(h.port), pid, feature, spec_id], check=True)
        successor, = [d for d in plan()["docs"] if d["title"] == "Next addition spec"]
        successor_id = successor["id"]
    else:
        successor_id = request(docs, {**draft, "title":"Next addition spec", "body":"New acceptance",
                                      "frozen":True}, remote=h.USER)["id"]
    successor = document(successor_id)
    assert not successor["frozen"] and successor["feature_id"] == feature and successor["kind"] == "spec"
    assert successor["body"] == "New acceptance" and document(spec_id) == spec
    # A member cannot freeze a draft through the API, even after a frozen
    # spec exists. Use one of the boundary documents, also on the UI path.
    forced = request(docs, {**draft, "title":"Criterion 0", "body":"x", "frozen":True}, remote=h.USER)
    editable = document(forced["id"])
    assert not editable["frozen"] and editable["feature_id"] == feature and editable["kind"] == "spec"
    assert editable["body"] == "x" and document(spec_id) == spec
    for i in range(1, 5):
        request(docs, {**draft, "title":f"Criterion {i}", "body":"x"})
    remaining = 32768 - len("New working copyNew acceptance") - 5
    request(docs, {**draft, "body":"x" * remaining, "title":"Boundary"})
    review = {**sprint, "planner":None, "kind":"build", "prompt":"Review arithmetic"}
    scope = wait(request(runs, review), "verified")["delivery"]["scope"]
    assert SPEC not in scope and DOCS not in scope and "context budget" not in scope
    assert scope.count("Linked spec: ") == 8 and "New acceptance" in scope and "New working copy" in scope
    request(docs, {**successor, "body":"New acceptance+"})
    over = wait(request(runs, review), "verified")["delivery"]["scope"]
    assert over.count("Linked spec: ") == 7 and over.count("Linked spec not shown here: ") == 1, over[-600:]
    print("✓ Frozen spec rejects changes, new draft stays editable, a scope past 32 KiB names what it does not show and still launches", flush=True)

    # The guide and spec must roll back together even if the private link
    # cannot be stored after both document inserts.
    unchanged = plan()
    previous = revision()
    sql("""CREATE FUNCTION reject_publication() RETURNS trigger LANGUAGE plpgsql AS $$
           BEGIN RAISE EXCEPTION 'fixture link failure'; END $$;
           CREATE TRIGGER reject_publication BEFORE INSERT ON delivery_documents
           FOR EACH ROW EXECUTE FUNCTION reject_publication()""")
    try:
        blocked = wait(request(runs, {**sprint, "feature_id":None, "prompt":"Check addition"}), "blocked")
    finally:
        sql("DROP TRIGGER reject_publication ON delivery_documents; DROP FUNCTION reject_publication()")
    assert blocked["delivery"]["rounds"][-1]["verdict"] == "approved"
    assert not blocked["delivery"].get("conclusion") and blocked["verification"] and blocked["diff"]
    assert plan() == unchanged and revision() == previous
    request(url + "/members", {"login":h.USER, "role":"remove"})
    request(f"{docs}/{spec_id}", remote=h.USER, status=403)
    print("✓ Failed publication rolls back both records, private evidence survives and revoked access ends", flush=True)
