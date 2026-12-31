"""Stable shared item numbers, original names and role scope on a disposable host."""
from concurrent.futures import ThreadPoolExecutor
import json


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid = project["id"]
    path = "projects/" + pid
    other = "projects/" + fresh["id"]
    plan = path + "/plan"
    docs = path + "/docs"
    decisions = path + "/decisions"
    user = h.USER

    def summary(item):
        return {key: item[key] for key in ("id", "number", "title")}

    def active():
        return api("state?project=" + pid)["decisions"]

    def current(key, item):
        return next(v for v in api(plan, remote=user)[key] if v["id"] == item["id"])

    def turn(**changes):
        request = {"kind": "ask", "prompt": "repeat context", **changes}
        return h.wait_for(api(path + "/runs", request), "complete")

    # A title is neither unique nor a selector. The same numbers in a
    # different project must resolve to the other project's records.
    group = api(path + "/streams", {"name": "Invoices", "number": 123})
    blocker = api(path + "/features", {"title": "Totals", "status": "shipped"})
    first = api(decisions, {"body": "# Keep fractions\r\n\r\nUse the configured precision."})
    assert first["title"] == "Keep fractions"
    feature = api(path + "/features", {"title": "Totals", "status": "next", "stream_id": group["id"],
                                       "blockers": [blocker["id"]], "decisions": [first["id"]]})
    link = {"feature_id": feature["id"]}
    flag = api(path + "/flags", {**link, "title": "$deliver-sprint · watch rounding", "number": 999})
    spec = api(docs, {**link, "kind": "spec", "title": "Cents", "body": "Store the remainder."})
    assert all(v["number"] == 1 for v in (group, blocker, first, flag, spec))
    assert feature["number"] == 2 and spec["feature_ref"] == feature
    for route, fields in [
        ("streams", {"name": "Invoices"}), ("features", {"title": "Totals", "status": "next"}),
        ("docs", {"title": "Cents", "kind": "spec", "body": "PRIVATE_OTHER_DOC"}),
        ("flags", {"title": "PRIVATE_OTHER_FLAG"}), ("decisions", {"body": "PRIVATE_OTHER_RULE"}),
    ]:
        other_row = api(other + "/" + route, fields)
        assert other_row["number"] == 1
        api(other + "/" + route, fields, remote=user, status=404)
    api(other + "/docs/" + spec["id"], status=404)
    api(other + "/plan", remote=user, status=404)
    api(other + "/flags", {**link, "title": "Invalid link"}, status=404)
    assert "PRIVATE_OTHER_" not in json.dumps([active(), api(plan), api("state?project=" + pid, remote=user)])
    print("✓ Separate projects, identical titles, typed numbers and member-only links", flush=True)

    def save(i):
        return api(docs, {**link, "kind": "spec" if i % 2 else "doc", "title": "Cents",
                          "retired": True, "body": f"RETIRED_{i}"}, remote=user if i % 2 else None)

    with ThreadPoolExecutor(4) as pool:
        copies = list(pool.map(save, range(8)))
    assert sorted(v["number"] for v in copies) == list(range(2, 10))
    assert len({v["id"] for v in copies}) == len(copies)
    sql(f"DELETE FROM documents WHERE id='{max(copies, key=lambda v: v['number'])['id']}'")
    assert save(10)["number"] == 10

    # A direct writer also takes the project counter lock. Exercise the
    # trigger independently of the editor's project-wide planning lock.
    def insert(_):
        sql(f"INSERT INTO flags(project_id,title,body,resolved) VALUES ('{pid}','Duplicate','',true)")
    with ThreadPoolExecutor(4) as pool:
        list(pool.map(insert, range(8)))
    assert sorted(f["number"] for f in api(plan)["flags"]) == list(range(1, 10))
    prior = api(docs + "/" + spec["id"])
    assert api(docs, {**prior, "number": 55, "feature_ref": blocker}) == spec
    renamed = api(path + "/features", {**current("features", feature), "title": "Totals today"})
    converted = api(docs, {**prior, "kind": "doc", "title": "Guide", "feature_ref": blocker, "number": 55})
    assert converted["number"] == spec["number"] and converted["feature_ref"] == renamed
    restored = api(docs, {**prior, "revision": 2})
    assert restored["revision"] == 3 and restored["number"] == 1
    old = docs + "/" + spec["id"] + "/history"
    for version, parent in ((1, feature), (2, renamed)):
        archived = api(old + "/" + str(version))
        assert archived["feature_ref"] == parent and archived["number"] == 1
        metadata = next(r for r in api(old)["history"] if r["revision"] == version)
        assert {k: v for k, v in archived.items() if k != "body"} == metadata
    print("✓ Concurrent authors and direct writers, deletion, stale labels and exact revision parents", flush=True)

    prompt = turn(**link)
    for label in ("Stream: #1 · Invoices", "Feature #2 · Totals today", "Dependency (shipped): #1 · Totals",
                  "Open flag: #1 · $deliver-sprint · watch rounding", "Linked spec: #1 · Cents (revision 3)",
                  "Decision #1 · Keep fractions", "Use the configured precision.", "Store the remainder."):
        assert label in prompt["answer"], label
    assert "deliver-sprint" not in prompt["skills"]
    assert not any(term in prompt["answer"] for term in ("PRIVATE_OTHER_", "RETIRED_"))
    cid = prompt["conversation_id"]
    # A proposal to replace it, as a v1 import leaves one. Nothing else waits for an approval.
    seeded = sql(f"""INSERT INTO decisions(project_id,author,body,status,supersedes)
                     VALUES('{pid}','{user}','Use cents','proposed','{first['id']}') RETURNING id""").split()[0]
    proposal = {"ok": True, "id": seeded, "number": 2, "title": "Use cents"}
    pending, = [v for v in active() if v["id"] == proposal["id"]]
    assert pending["replaces"] == [summary(first)] and pending["number"] == 2
    resumed = turn(conversation_id=cid)
    assert resumed["context_stats"]["resumed"]
    assert all(term not in resumed["answer"] for term in ("Use cents", "Keep fractions", "Subfloor. Role"))
    api("decisions/" + proposal["id"] + "/accept", {}, remote=user, status=404)
    accepted = api("decisions/" + proposal["id"] + "/accept", {})
    assert accepted == proposal
    assert current("features", feature)["decision_refs"] == [summary(accepted)]
    # The chat keeps its session and is told the difference, once, at the
    # end. Nothing it was sent before comes again.
    updated = turn(conversation_id=cid)
    assert updated["context_stats"]["resumed"], updated["context_stats"]
    assert "In place of Decision #1, whole-project decision: Decision #2 · Use cents" in updated["answer"], updated["answer"]
    assert all(term not in updated["answer"] for term in ("Subfloor. Role", "Use the configured precision.",
                                                          "Current project decisions"))
    again = turn(conversation_id=cid)
    assert again["context_stats"]["resumed"] and "Use cents" not in again["answer"]
    once = api(decisions, {"body": "Use cents"})
    extra = turn(conversation_id=cid)
    assert extra["context_stats"]["resumed"]
    assert f"- New whole-project decision: Decision #{once['number']} · Use cents" in extra["answer"], extra["answer"]
    assert "Decision #2" not in extra["answer"] and "Use cents" not in turn(conversation_id=cid)["answer"]
    assert sql(f"SELECT count(DISTINCT session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    fresh = turn(**link)["answer"]
    assert "Decision #2 · Use cents" in fresh and f"Decision #{once['number']} · Use cents" in fresh
    assert "Keep fractions" not in fresh
    print("✓ Replacing and adding decisions preserve the native chat, which is told each difference once. "
          "A new chat gets both current decisions.", flush=True)

    ruling = "### \u202eTax\u2069\tthreshold " + "😀" * 100 + "\r\nUse gross sales"
    long = api(decisions, {"body": ruling})
    assert len(long["title"]) == 96 and long["title"].endswith("…") and long["title"].startswith("Tax threshold ")
    row = next(v for v in active() if v["id"] == long["id"])
    assert row["body"] == ruling and row["title"] == long["title"]
    assert api(decisions, {"body": "## Heading\u2028Next line"})["title"] == "Heading"
    # A linked ruling stays identifiable even after 500 newer proposals.
    sql(f"""INSERT INTO decisions(project_id,author,body,status)
             SELECT '{pid}','local','Unexpected proposal '||i,'proposed' FROM generate_series(1,501) i""")
    assert len(active()) > 500 and any(v["id"] == accepted["id"] for v in active())
    assert current("features", feature)["decision_refs"] == [summary(accepted)]
    assert "Unexpected proposal" not in turn(**link)["answer"]

    # Sixteen KiB of decision text fits the prompt. Another linked ruling is
    # named there and handed over as a file.
    full = [api(decisions, {"body": str(i) + "x" * 4095}) for i in range(4)]
    def bind(rows):
        api(path + "/features", {**current("features", feature), "decisions": [v["id"] for v in rows]})
    bind(full)
    review = {"kind": "build", "prompt": "Implement arithmetic", **link,
              "reviewer": {"workload": "medium", "provider": "claude", "model": "sonnet"}}
    result = h.wait_for(api(path + "/runs", review), "verified")
    scope = result["delivery"]["scope"]
    assert all(f"Decision #{v['number']} · {v['title']}" in scope for v in full)
    assert scope.count("x" * 4095) == 4 and "Unexpected proposal" not in scope
    bind([*full, accepted])
    scope = h.wait_for(api(path + "/runs", review), "verified")["delivery"]["scope"]
    assert scope.count("x" * 4095) == 4 and scope.count("Linked decision not shown here: ") == 1
    assert f"scope/decision-{accepted['number']}.md" in scope
    print("✓ Bounded Unicode decision names, a review past 16 KiB and exact links outside the recent list", flush=True)
