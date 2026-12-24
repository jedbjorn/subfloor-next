"""Flags belong to a stream and say who is next: integration.py --flags.

Over the API first: where a flag counts, what each role's turn is given, that
only PLN closes, and what a sprint's end settles. Then the page (flags.mjs)."""
import json
import subprocess


def exercise(h, project, fresh):
    api, sql, wait = h.request, h.sql, h.wait_for
    pid = project["id"]
    url = "projects/" + pid
    api(url, {**project, "mode": "small"})

    def stream(name, path=url):
        return api(path + "/streams", {"name": name, "purpose": name + " work"})["id"]

    def feature(title, where, status="next"):
        return api(url + "/features", {"title": title, "stream_id": where, "status": status})["id"]

    def flags():
        return {f["title"]: f for f in api(url + "/plan")["flags"]}

    billing, search = stream("Billing"), stream("Search")
    theirs = stream("Elsewhere", "projects/" + fresh["id"])
    totals = feature("Calculator totals", billing)

    # A flag without a word about streams or who is next is an agent's, and unfiled.
    api(url + "/flags", {"title": "Totals drift by a cent", "body": "2.005 + 1", "feature_id": totals})
    api(url + "/flags", {"title": "Cents get lost", "body": "", "stream_id": billing})
    api(url + "/flags", {"title": "Results come in any order", "body": "", "stream_id": billing, "next_up": "outside"})
    api(url + "/flags", {"title": "An old worry", "body": "From before streams"})
    now = flags()
    assert [(now[t]["stream_id"], now[t]["next_up"]) for t in
            ("Totals drift by a cent", "Cents get lost", "Results come in any order", "An old worry")] == \
        [(None, "agent"), (billing, "agent"), (billing, "outside"), (None, "agent")], now
    api(url + "/flags", {"title": "x", "body": "", "stream_id": theirs}, status=404)
    api(url + "/flags", {"title": "x", "body": "", "next_up": "someone"}, status=400)
    # A save that names neither keeps both.
    kept = {k: now["Results come in any order"][k] for k in ("id", "revision", "title", "feature_id", "resolved")}
    api(url + "/flags", {**kept, "body": "On ties"})
    row = flags()["Results come in any order"]
    assert (row["body"], row["stream_id"], row["next_up"]) == ("On ties", billing, "outside"), row
    print("✓ A flag has a stream and says who is next; what a save leaves out stays", flush=True)

    # Each role's turn gets what it needs.
    def told(role, **extra):
        return wait(api(url + "/runs", {"kind": "ask", "role": role, "prompt": "Please repeat context",
                                        "feature_id": totals, **extra}), "complete")["answer"]

    dev, pln = told("DEV"), told("PLN")
    for answer in (dev, pln):
        assert "Open flag: #1 · Totals drift by a cent" in answer and answer.count("Totals drift by a cent") == 1, answer
        # How to treat a flag is said once, in how every role works.
        assert answer.count("is a claim until you have looked") == 1 and "A flag is a claim" not in answer
    assert "Cents get lost" not in dev and "An old worry" not in dev
    assert "Other open flags in this feature's stream:\n- Flag #3 · " in pln and "- Flag #2 · Cents get lost" in pln
    assert "(1 without a stream: kind flag, status unfiled)" in pln and "An old worry" not in pln
    assert "Results come in any order" not in dev and pln.count("Results come in any order") == 1
    print("✓ DEV sees its feature's flags, PLN the rest of the stream too", flush=True)

    # Only PLN closes.
    turn = wait(api(url + "/runs", {"kind": "ask", "role": "DEV", "prompt": "RECORDS_FLAGS fixed=1 same=2 stream=2"}), "complete")
    assert turn["answer"].endswith("Flags done."), turn["answer"]
    now = flags()
    assert [(now[t]["resolved"], now[t]["reported"]) for t in ("Totals drift by a cent", "Cents get lost")] == \
        [(False, "fixed"), (False, "duplicate")], now
    assert (now["Nobody chose the currency"]["stream_id"], now["Nobody chose the currency"]["next_up"]) == (search, "you")
    assert [(r["action"], r["role"]) for r in turn["records"]] == [("reported", "DEV"), ("reported", "DEV"), ("opened", "DEV")]
    # The person closes and reopens as before. Neither leaves the report behind.
    row = now["Cents get lost"]
    for resolved in (True, False):
        api(url + "/flags", {**{k: row[k] for k in ("id", "title", "body", "feature_id")},
                             "revision": flags()["Cents get lost"]["revision"], "resolved": resolved})
        after = flags()["Cents get lost"]
        assert (after["resolved"], after["reported"], after["stream_id"]) == (resolved, None, billing), after
    print("✓ DEV reports fixed and duplicate with the proof, PLN and the person close", flush=True)

    # The end of a sprint: PLN settles what the review raised and what the stream holds.
    lead = {"provider": "codex", "workload": "big", "model": "standard"}
    rev = {"provider": "claude", "workload": "medium", "model": "sonnet"}
    run = wait(api(url + "/runs", {"kind": "sprint", "feature_id": totals, "selection": lead, "planner": lead,
                                   "reviewer": rev, "prompt": "Add both inputs REV_LOW PLN_SETTLE"}), "verified")
    now = flags()
    raised = now["Clarify the calculator example"]
    assert raised["resolved"] and raised["body"].endswith("Resolved: The example names both inputs now."), raised
    assert now["Results come in any order"]["stream_id"] == search and not now["Results come in any order"]["resolved"]
    assert not now["Totals drift by a cent"]["resolved"] and now["Totals drift by a cent"]["reported"] == "fixed"
    written = [(r["action"], r["title"], r["role"]) for r in run["records"] if r["kind"] == "flag"]
    assert written == [("resolved", "Clarify the calculator example", "PLN"),
                       ("edited", "Results come in any order", "PLN")], written
    assert "\"flags\"" not in json.dumps(run["delivery"]["conclusion"])
    print("✓ A sprint's end closes and moves its flags with a receipt, and leaves the rest open", flush=True)

    # The audits are a person's to start, in a chat.
    prompt = told("REV", prompt="Please repeat context $data-leak-audit")
    assert "Come first as a stranger without a sign-in" in prompt and "Your question is what could go wrong" in prompt
    prompt = told("ADM", prompt="Please repeat context $flag-sweep")
    assert "Ask what went wrong, and what of it is still open." in prompt
    build = wait(api(url + "/runs", {"kind": "build", "prompt": "Correct addition $ram-audit"}), "verified")
    assert "ram-audit" not in build["skills"], build["skills"]
    print("✓ The audits and the flag sweep start from the person's word only", flush=True)

    sql(f"UPDATE flags SET priority='high' WHERE project_id='{pid}' AND title='Totals drift by a cent'")
    data = {"pid": pid, "billing": billing, "search": search, "feature": totals}
    subprocess.run(["node", "tests/flags.mjs", str(h.port), json.dumps(data)], check=True)

    # PLN's chat keeps its native session when a flag comes in its stream.
    ask = {"kind": "ask", "role": "PLN", "prompt": "Which flag first?", "feature_id": totals}
    first = wait(api(url + "/runs", ask), "complete")
    api(url + "/flags", {"title": "Rates are a day old", "body": "", "stream_id": billing})
    second = wait(api(url + "/runs", {**ask, "conversation_id": first["conversation_id"]}), "complete")
    sessions = sql(f"SELECT count(DISTINCT session_id) FROM runs WHERE id IN ('{first['id']}','{second['id']}')")
    assert sessions == "1", sessions
    row = flags()["Rates are a day old"]
    api(url + "/flags", {**{k: row[k] for k in ("id", "revision", "title", "body", "feature_id")}, "resolved": True})
    print("✓ A flag in the stream does not end PLN's session", flush=True)
