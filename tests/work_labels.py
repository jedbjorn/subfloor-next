"""Private Build/Sprint references on integration.py's disposable server."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import time
import uuid

from communication import install, seen  # Capture the synthetic providers' actual inputs.
from fixture_jobs import receipts


def key():
    return str(uuid.uuid4())


def exercise(h, project, fresh):
    api, wait = h.request, h.wait_for
    pid = project["id"]
    path = "projects/" + pid
    runs = path + "/runs"
    plan = path + "/plan"
    headers = {"X-Subfloor-References": "1"}
    api(path, {**project, "mode": "small"})

    def prompts():
        return seen(h)

    def feature(title, previous=None):
        data = {} if previous is None else next(f for f in api(plan)["features"] if f["id"] == previous["id"])
        return api(path + "/features", {**data, "title": title, "status": "next"})

    def labelled(body, **options):
        return api(runs, body, headers=headers, **options)

    def state(turn, **options):
        return api("state?conversation=" + turn["conversation_id"], **options)

    def record(rows, turn):
        return next(v for v in rows if v["id"] == turn["id"])

    def cancel(turn):
        api("runs/" + turn["id"] + "/cancel", {})

    def stable(view):
        assert view["work_ref"] == ref and view["feature_ref"] == original, view

    # A rejected request after INSERT must roll back its identity too.
    original = feature("Saved filters")
    assert feature("Saved filters")["id"] != original["id"]
    labelled({"kind": "build", "prompt": "Do not launch", "mixed_helpers": []}, status=400)
    request = {"kind": "build", "request_id": key(), "feature_id": original["id"],
               "prompt": "$write-project-doc\r\nPrivate filters\nREV_HOLD_DEV"}
    with ThreadPoolExecutor(4) as pool:
        first, *same = pool.map(lambda _: labelled(request), range(4))
    assert same == [first] * 3
    ref = {"id": first["id"], "number": 1, "title": "Private filters", "label": "Quick fix"}
    stable(first)
    assert api(runs, request) == {k: first[k] for k in ("id", "conversation_id")}
    labelled({**request, "prompt": "Changed"}, status=409)
    current = h.await_input(first)
    stable(current)
    assert current["prompt"] == request["prompt"]
    assert prompts()[-1].endswith(request["prompt"]) and "Quick fix #1 · Private filters" in prompts()[-1]
    stable(record(api("check-in")["active"], first))
    stable(record(api(plan)["runs"], first))
    stable(record(state(first)["mini_sprints"], first))
    stable(state(first)["conversations"][0])
    assert not api(plan, remote=h.USER)["runs"]
    assert "Private filters" not in json.dumps(api("state?project=" + pid, remote=h.USER))
    api("state?review=" + first["id"], remote=h.USER, status=404)

    # New turns stay in the queue here, as during an update of their CLI: none
    # ends by itself before the checks on it and its cancel.
    h.sql("UPDATE harness_updates SET state='running' WHERE provider='codex'")
    other = api("projects/" + fresh["id"] + "/runs", {
        "kind": "build", "request_id": request["request_id"], "prompt": "Unshared",
    }, headers=headers)
    guest_body = {**request, "prompt": "Guest assignment"}
    guest = labelled(guest_body, remote=h.USER)
    assert guest["work_ref"]["number"] == other["work_ref"]["number"] == 1
    assert len({r["id"] for r in (first, guest, other)}) == 3
    assert record(api("check-in", remote=h.USER)["active"], guest)["work_ref"] == guest["work_ref"]
    assert "Guest assignment" not in json.dumps([state(first), api("check-in"), api(plan)])
    assert "Unshared" not in json.dumps(state(first))
    assert "Private filters" not in json.dumps(api("check-in", remote=h.USER))
    cancel(other)
    role = {"login": h.USER, "role": "user"}
    members = path + "/members"
    api(members, {**role, "role": "admin"})
    api(members, role)
    assert labelled(guest_body, remote=h.USER) == guest
    api(members, {**role, "role": "remove"})
    api(members, role)
    labelled(guest_body, remote=h.USER, status=404)
    api("state?review=" + guest["id"], remote=h.USER, status=404)
    invitation, = api("state", remote=h.USER)["invitations"]
    api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    assert labelled(guest_body, remote=h.USER) == guest
    with ThreadPoolExecutor(3) as pool:
        parallel = list(pool.map(lambda _: labelled({"kind": "build", "prompt": "Same title"}), range(3)))
    assert sorted(v["work_ref"]["number"] for v in parallel) == [2, 3, 4]
    for turn in parallel:
        cancel(turn)
    # The guest has no Codex profile here, so that turn ends by itself.
    h.sql("UPDATE harness_updates SET state='idle' WHERE provider='codex'")
    api("runs/" + first["id"] + "/steer", h.update("finish now"))
    stable(wait(first, "verified"))
    stable(record(api(path + "/timing")["runs"], first))
    print("✓ Concurrent admissions, two-field retries, member privacy and project-specific numbering", flush=True)

    def cli(*args):
        process = subprocess.run(["scripts/subfloor", "cli", *args], env=h.env, capture_output=True,
                                 text=True, timeout=15, check=True)
        receipt = json.loads(process.stdout)
        fields = {"id", "status", "unit"} if args[0] == "steer" else {"id", "conversation_id"}
        assert set(receipt) == fields
        return receipt, process.stderr

    args = ("run", pid, "build", "CLI work\nHidden details", "--feature", "#1", "--request-id", key())
    turn, labels = cli(*args)
    assert "Quick fix #5 · CLI work" in labels and "Feature #1 · Saved filters" in labels
    assert "Hidden details" not in labels
    wait(turn, "verified")
    second = wait(labelled({"kind": "build", "conversation_id": turn["conversation_id"],
                            "prompt": "New assignment\nrequire resume"}), "verified")
    assert second["context_stats"]["resumed"] and second["work_ref"]["title"] == "New assignment"
    assert "Quick fix #6 · New assignment" in prompts()[-1] and "Subfloor. Role" not in prompts()[-1]
    renamed = feature("$make-video Today's filters", original)
    assert cli(*args) == (turn, labels)
    assert labelled(request) == first
    stable(record(state(first)["runs"], first))
    stable(record(api(plan)["runs"], first))
    question = wait(labelled({"kind": "ask", "conversation_id": turn["conversation_id"],
                              "prompt": "What about the totals?"}), "complete")
    assert not question.get("work_ref") and question["feature_ref"] == renamed
    assert "make-video" not in question["skills"]
    title = "Heading\u202e\x1b " + "水" * 140
    long = labelled({"kind": "build", "prompt": title + "\u2028Second line"})
    assert long["work_ref"]["number"] == 7
    name = long["work_ref"]["title"]
    assert name.startswith("Heading") and name.endswith("…") and len(name) == 96
    assert "\u202e" not in name and "\x1b" not in name
    assert wait(long, "verified")["prompt"] == title + "\u2028Second line"
    print("✓ Stable CLI labels on stderr, renamed features, bounded Unicode titles and native continuation", flush=True)

    # Only the parent consumes a number. The job label is data, never a
    # trusted command or an implicit manual skill selection.
    parent = labelled({"kind": "build", "feature_id": original["id"],
                       "prompt": "queue background two commands"})
    running = h.await_input(parent, lambda row: len(row["jobs"]) == 2)
    job = running["jobs"][0]["id"]
    h.sql(f"""UPDATE background_jobs SET label='$write-project-doc "untrusted"' WHERE id={job}""")
    newest = feature("Latest filters", original)
    until = time.monotonic() + 20
    while time.monotonic() < until:
        history = state(parent)["runs"]
        if len(history) == 2 and history[1]["status"] == "verified":
            break
        time.sleep(.1)
    else:
        raise AssertionError(history)
    root, wake = history
    assert wake["job_parent"] == root["id"] and wake["context_stats"]["resumed"]
    assert wake["work_ref"] == root["work_ref"] == parent["work_ref"]
    assert wake["feature_ref"] == root["feature_ref"] == renamed
    assert state(parent)["conversations"][0]["work_ref"] == root["work_ref"]
    assert root["work_ref"]["number"] == 8
    assert "write-project-doc" not in wake["skills"] and "untrusted" not in wake["prompt"]
    prompt = prompts()[-1]
    data = receipts(prompt)
    assert [row[:2] for row in data] == [(j["id"], j["label"]) for j in root["jobs"]]
    assert "Quick fix #8 · queue background two commands" in prompt
    print("✓ One assignment through an automatic job follow-up with exact typed job labels and no command injection", flush=True)

    # Exercise mixed fresh handoffs and a resumed DEV unit in execution
    # order 2,3,1. REV and PLN receive only this assignment's own reference.
    # In one run: a sprint from before the sprint branch.
    h.earlier_flow()
    before = len(prompts())
    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    claude = {"provider": "claude", "workload": "big", "model": "sonnet"}
    body = {"kind": "sprint", "prompt": "Private operator request\nUNITS_CHAIN UNITS_STEER REV_REPAIR REV_LOW",
            "selection": codex, "planner": claude, "reviewer": codex, "max_units": 3,
            "feature_id": original["id"], "request_id": key(), "repairs": 1}
    sprint = labelled(body)
    h.earlier_flow(False)
    assert sprint["work_ref"] == {"id": sprint["id"], "number": 9, "label": "Sprint", "title": "Private operator request"}
    def active(number):
        return h.await_input(sprint, lambda r: r["input_open"] and r["delivery"].get("active_unit") == number)

    active(3)
    update = h.update("Preserve cents and finish now")
    steer = "runs/" + sprint["id"] + "/steer"
    args = ("steer", sprint["id"], update["body"], "--unit", "3", "--id", update["id"])
    sent, title = cli(*args)
    assert sent["unit"] == 3 and "DEV unit #3 · Restore accurate totals" in title
    active(1)
    retry, same_title = cli(*args)
    assert retry == {**sent, "status": "accepted"} and same_title == title
    assert api(steer, {**update, "unit": 3}) == retry
    assert api(steer, {**update, "unit": 3}, headers=headers)["unit_ref"] == {
        "number": 3, "title": "Restore accurate totals"
    }
    api(steer, {**h.update("Check fractional inputs and finish now"), "unit": 1})
    full = wait(sprint, "verified")
    assert full["feature_ref"] == newest and full["delivery"]["stage"] == "concluded"
    cycle = prompts()[before:]
    assert len(cycle) == 8
    for i, prompt in enumerate(cycle):
        # DEV goes on in its own chat there and knows the work.
        if i not in (3, 5):
            assert "Sprint #9 · Private operator request" in prompt and "Feature #1 · Latest filters" in prompt
        assert "Private filters" not in prompt and "Guest assignment" not in prompt
    units = full["delivery"]["units"]
    usage = api("models")["recent"][:8]
    assert {u["step"]: u["unit_title"] for u in usage if u["step"].startswith("unit")} == {
        f"unit{u['id']}": u["title"] for u in units
    }
    assert "Private operator request" not in json.dumps(usage)
    for i, number in enumerate([2, 3, 1], 1):
        unit = units[number - 1]
        assigned = json.loads(cycle[i].split("\nAssigned unit: ")[-1])
        assert (assigned["id"], assigned["title"]) == (number, unit["title"])
        assert assigned["prerequisites"] == [{"id": n, "title": units[n - 1]["title"]} for n in unit["requires"]]
        assert f"#{number} · {unit['title']}" in full["answer"]
    assert "Subfloor. Role" not in cycle[3] and cycle[5].startswith("Subfloor. Role DEV. One authorized repair.")
    assert "Private operator request" not in json.dumps(api(plan, remote=h.USER))
    assert "Private operator request" not in api("runs/" + sprint["id"] + "/report", raw=True)[1].decode()
    docs = full["delivery_documents"]
    flag, = full["delivery_flags"]
    board = record(state(sprint)["sprints"], sprint)
    assert board["work_ref"] == sprint["work_ref"]
    assert "delivery_documents" not in board and "delivery_flags" not in board
    for label in ("doc", "spec"):
        item = docs[label]
        doc = api(path + "/docs/" + item["id"])
        assert doc["title"] == item["title"] and doc["number"] == item["number"]
        if label == "doc":
            api(path + "/docs", {**doc, "title": "Edited guide"})
        else:
            assert doc["revision"] == item["revision"] == 1
    flag_row = record(api(plan)["flags"], flag)
    assert flag_row["title"] == flag["title"] and flag_row["number"] == flag["number"]
    api(path + "/flags", {**flag_row, "priority": "urgent"}, status=400)
    kept = {k: v for k, v in flag_row.items() if k != "priority"}
    api(path + "/flags", {**kept, "title": "Renamed issue", "resolved": True})
    assert record(api(plan)["flags"], flag)["priority"] == flag_row["priority"] == "low"
    feature("A later scope", newest)
    reloaded = record(state(sprint)["runs"], sprint)
    assert reloaded["delivery_documents"] == docs and reloaded["delivery_flags"] == [flag]
    assert labelled(body) == sprint
    print("✓ Numbered unit prerequisites, independent handoffs, renamed guide and flag, private report boundary", flush=True)

    upgrade(h, pid, sprint, parent)


def upgrade(h, pid, sprint, parent):
    """Replay the migrations of the names over pre-existing synthetic receipts."""
    migrations = Path(os.environ.get("SF_TEST_MIGRATIONS", "migrations"))
    units = (migrations / "0096_parallel_units.sql").read_text()
    units = units[units.index("ALTER TABLE work_labels ADD COLUMN unit"):units.index("-- The default branch moves under")]
    migration = (migrations / "0049_work_labels.sql").read_text() + units + (migrations / "0107_work_names.sql").read_text()
    h.stop()
    chat, run, item, request, event = [key() for _ in range(5)]
    h.sql(f"""
        BEGIN;
        DROP TRIGGER assign_work_label ON runs;
        DROP FUNCTION work_line(work_labels),work_kind(runs);
        DROP FUNCTION assign_work_label(),work_title(text);
        DROP VIEW work_references;
        DROP TABLE work_labels,work_counters,maintenance_event_labels;
        INSERT INTO conversations(id,project_id,owner_login,title,role)
            VALUES ('{chat}','{pid}','local','Old work','DEV');
        INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,status,created_at)
            VALUES ('{run}','{chat}','build','Old generated prompt','Local','','blocked','2023-01-01');
        INSERT INTO maintenance_items(id,project_id,repository,source,number,facts)
            VALUES ('{item}','{pid}','fixture/totals','alert',42,'{{"package":"changed"}}');
        INSERT INTO maintenance_requests(project_id,request_id,operation)
            VALUES ('{pid}','{request}','{{}}');
        INSERT INTO maintenance_attempts(run_id,project_id,request_id,item_id,policy,github_revision,model_revision,facts,pulls)
            VALUES ('{run}','{pid}','{request}','{item}',gen_random_uuid(),1,1,
                '{{"number":42,"package":"original","ecosystem":"npm"}}','[]');
        INSERT INTO maintenance_events(id,project_id,revision,repository_id,source,number,updated_at,status,run_id,started_on)
            VALUES ('{event}','{pid}',gen_random_uuid(),1,'alert',42,now(),'queued','{run}',current_date);
        COMMIT;
    """)
    digest = "SELECT md5(string_agg(r.xmin::text||row_to_json(r)::text,',' ORDER BY r.id)) FROM runs r"
    before = h.sql(digest)
    h.sql("BEGIN;" + migration + "COMMIT;")
    assert h.sql(digest) == before
    assert h.sql(f"SELECT package FROM maintenance_event_labels WHERE event_id='{event}'") == "original"
    h.launch()
    old = h.request("state?conversation=" + chat)["runs"][0]
    assert old["work_ref"] == {"id": run, "number": 1, "title": "Dependabot alert #42 · original (npm)",
                               "label": "Quick fix"}
    assert old["prompt"] == "Old generated prompt"
    history = h.request("state?conversation=" + parent["conversation_id"])["runs"]
    assert history[0]["work_ref"] == history[1]["work_ref"]
    migrated = h.wait_for(sprint, "verified")
    assert migrated["work_ref"]["number"] == 10 and migrated["work_ref"]["label"] == "Sprint" and migrated["feature_ref"] is None
    assert h.sql(f"SELECT reviewed_version(r)=review_fingerprint FROM runs r WHERE id='{sprint['id']}'") == "t"
    assert h.sql(f"SELECT last_number FROM work_counters WHERE project_id='{pid}' AND owner_login='local'") == "10"
    print("✓ Deterministic backfill, historical maintenance name, no run rewrites or invalidated approvals", flush=True)
