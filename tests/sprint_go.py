"""A numbered feature uses the same checked sprint, worktree and receipts as the form."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import json
import os
import subprocess
import uuid

import legacy_export


def key():
    return str(uuid.uuid4())


def migration(h, project, fresh):
    api, sql = h.request, h.sql
    path = "projects/" + project["id"]
    other = "projects/" + fresh["id"]
    first = api(path + "/features", {"title": "Calculation", "status": "next", "number": 42})["id"]
    source = legacy_export.export_fixture(h.state.parent / "old")
    legacy = other + "/legacy/"
    token = api(legacy + "preview", source)["token"]
    receipt = api(legacy + "import", source, headers={"x-legacy-preview": token})
    assert receipt["can_undo"]

    def numbers(url):
        return {f["number"]: f["id"] for f in api(url + "/plan")["features"]}

    assert numbers(path) == {1: first}
    assert sorted(numbers(other)) == [1, 2, 3, 4]
    prior = api(path + "/docs", {"title": "Original guide", "kind": "doc", "body": "Original", "feature_id": first})
    api(path + "/docs", {**prior, "title": "Revised guide", "body": "Revised", "retired": True})
    changed = api(path + "/flags", {"title": "Initial issue", "feature_id": first})
    api(path + "/flags", {**changed, "title": "Resolved issue", "revision": 1, "resolved": True})
    # Simulate the upgrade with existing features and an untouched import in
    # this private cluster. Leave every source row and its xmin in place.
    h.stop()
    migrations = Path(os.environ.get("SF_TEST_MIGRATIONS", "migrations"))
    sql("""
        BEGIN;
        DROP VIEW legacy_number_sources;
        DROP TRIGGER assign_document_number ON documents;
        DROP TRIGGER assign_stream_number ON streams;
        DROP TRIGGER assign_flag_number ON flags;
        DROP TRIGGER assign_decision_number ON decisions;
        DROP FUNCTION assign_planning_number(),decision_title(text),feature_reference(uuid,uuid);
        DROP TABLE planning_counters,stream_numbers,document_numbers,flag_numbers,decision_numbers,legacy_numbers;
        ALTER TABLE documents DROP CONSTRAINT documents_project_id_id_key;
        ALTER TABLE flags DROP CONSTRAINT flags_project_id_id_key;
        ALTER TABLE decisions DROP CONSTRAINT decisions_project_id_id_key;
        ALTER TABLE stream_splits DROP COLUMN number;
        ALTER TABLE spec_reviews DROP COLUMN number, DROP COLUMN feature_ref;
        ALTER TABLE document_revisions DROP COLUMN feature_ref;
        DROP TRIGGER assign_feature_number ON features;
        DROP FUNCTION assign_feature_number();
        DROP TABLE feature_counters,feature_numbers;
        ALTER TABLE run_requests DROP COLUMN sprint_go;
    """ + (migrations / "0043_feature_numbers.sql").read_text()
        + (migrations / "0048_planning_numbers.sql").read_text()
        # Who changed each record last sits beside its number: later columns.
        + "".join(line + "\n" for line in (migrations / "0093_who_changed.sql").read_text().splitlines()
                  if line.startswith("ALTER TABLE") and "_numbers " in line) + "COMMIT;")
    h.launch()
    imported = numbers(other)
    assert sorted(imported) == [1, 2, 3, 4] and numbers(path) == {1: first}
    upgraded = api(legacy + "report")["receipt"]
    # This fixture replays both migrations. Initial numbers are assigned
    # deterministically by stored timestamps and IDs, not upload order.
    def original(report):
        return {**report, "items": [{k: v for k, v in row.items() if k != "next"} for row in report["items"]]}

    assert original(receipt) == original(upgraded) and upgraded["can_undo"]
    assert all(row["next"]["number"] > 0 and row["next"]["title"] for row in upgraded["items"])
    assert all(imported[row["next"]["number"]] == row["id"] for row in upgraded["items"] if row["kind"] == "feature")
    assert sql(f"SELECT original_title FROM document_numbers WHERE document_id='{prior['id']}'") == "Original guide"
    assert sql(f"SELECT original_title IS NULL FROM flag_numbers WHERE flag_id='{changed['id']}'") == "t"
    archived = api(path + "/docs/" + prior["id"] + "/history/1")
    assert archived["number"] == 1 and archived["feature_id"] == first and archived["feature_ref"] is None
    api(other + "/plan", remote=h.USER, status=404)
    api(legacy + "undo", {"id": receipt["id"]})
    second_token = api(legacy + "preview", source)["token"]
    second = api(legacy + "import", source, headers={"x-legacy-preview": second_token})
    assert sorted(numbers(other)) == [5, 6, 7, 8] and second["can_undo"]

    with ThreadPoolExecutor(4) as pool:
        list(pool.map(lambda i: api(path + "/features", {"title": f"Work {i}", "status": "next"}), range(7)))
    saved = numbers(path)
    assert sorted(saved) == list(range(1, 9)) and saved[1] == first
    sql(f"DELETE FROM features WHERE id='{saved.pop(8)}'")
    ninth = api(path + "/features", {"title": "More work", "status": "next"})["id"]
    saved[9] = ninth
    h.stop()
    h.launch()
    assert numbers(path) == saved
    assert {f["number"]: f["id"] for f in h.cli("features", project["id"])} == saved
    print("✓ Upgrade, exact legacy undo, reimport, concurrent cards, deletion and restart", flush=True)
    return saved


def exercise(h, project, fresh):
    api, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    machine = project["machine_id"]
    path = "projects/" + pid
    runs, plan = path + "/runs", path + "/plan"
    ids = migration(h, project, fresh)
    team = {**project, "mode": "small"}

    def feature(number):
        return next(f for f in api(plan)["features"] if f["number"] == number)

    def edit(number, **values):
        before = feature(number)
        api(path + "/features", {**before, "number": 999, **values})
        assert feature(number)["id"] == before["id"]

    def command(number=1, **values):
        state = api("state?project=" + pid)
        current = next(p for p in state["projects"] if p["id"] == pid)
        go = {"number": number, "user": state["user"]}
        default = {"workload": "big", "expected": {"provider": "codex", "model": None, "effort": None}}
        return dict({"request_id": key(), "role": "DEV", "kind": "sprint", "prompt": "",
                     "sprint_go": go, "feature_id": ids[number], "selection": default, "reviewer": default,
                     "planner": default, "repairs": 1, "expected_plan_revision": current["plan_revision"],
                     "expected_environment_revision": current["environment_revision"]}, **values)

    def reject_cli(*args):
        process = subprocess.run(["scripts/subfloor", "cli", *args], env=h.env, capture_output=True, timeout=10)
        assert process.returncode and not process.stdout

    edit(1, criteria="The sum of 2 and 3 is 5.")
    api(runs, command(), status=400)  # Solo
    api(path, {**team, "verify": ""})
    assert "check" in api(runs, command(), status=400)["error"]
    stale = command()
    api(path, team)
    api(runs, stale, status=409)
    api(runs, command(live_drive=True), status=400)
    edit(2, status="retired", criteria="Verify the old behavior.")
    api(runs, command(2), status=400)
    stale = command()
    edit(1, blockers=[ids[2]])
    edit(2, status="shipped")
    api(runs, command(2), status=400)
    api(runs, stale, status=409)
    edit(3, criteria="é"*8192, summary="x"*16384)
    api(runs, command(3), status=400)
    edit(4, criteria="Check every spec.")
    ready = command()
    go = ready["sprint_go"]
    for change in ({"role": "PLN"}, {"conversation_id": key()}, {"kind": "ask"}, {"kind": "build"},
                   {"prompt": "More work"}, {"feature_id": None}, {"max_units": 2},
                   {"planner": None}, {"selection": {"workload": "big"}}, {"reviewer": None},
                   {"request_id": None},
                   {"expected_plan_revision": None}, {"expected_environment_revision": None},
                   {"wake_on_jobs": True}, {"mixed_helpers": []}, {"stream_split": {"stream_id": key()}}):
        api(runs, {**ready, **change}, status=400)
    for change in ({"user": h.USER}, {"number": 0}, {"number": 2}):
        api(runs, {**ready, "sprint_go": {**go, **change}}, status=409)
    api(runs, {**ready, "feature_id": api("projects/" + fresh["id"] + "/plan")["features"][0]["id"]}, status=409)
    api(runs, ready, remote=h.USER, status=409)
    api(runs, {**ready, "sprint_go": {"number": 1, "use_current": True}}, remote=h.OWNER, status=403)
    reject_cli("sprint", pid, "sprint. feature 1. go?")
    reject_cli("sprint", pid, "sprint. feature 1. go and merge")
    reject_cli("sprint", pid, "8")
    reject_cli("run", pid, "ask", "unknown", "--feature", "#8")
    sql(f"UPDATE machine_maintenance SET paused=true WHERE machine_id='{machine}'")
    api(runs, ready, status=409)
    sql(f"UPDATE machine_maintenance SET paused=false WHERE machine_id='{machine}'")
    assert all(sql(f"SELECT count(*) FROM {table}") == "0" for table in
               ("conversations", "runs", "run_requests", "model_usage"))
    print("✓ No work on Solo, stale, unsafe, ambiguous or unverified requests", flush=True)

    wording = "sprint. feature 1. go"
    read_only = h.cli("run", pid, "ask", wording, "--feature", "#1")
    row = wait(read_only, "complete")
    assert row["kind"] == "ask" and row["prompt"] == wording and row["feature_id"] == ids[1]
    busy = api(runs, {"conversation_id": read_only["conversation_id"], "kind": "ask", "prompt": "Long running"})
    h.await_input(busy)
    for previous in [read_only, busy]:
        api(runs, {**ready, "sprint_go": {**go, "from_run": previous["id"]}}, status=409)
    api("runs/" + busy["id"] + "/steer", h.update(wording))
    assert not api("state")["sprints"]
    # Prevent a new launch while either a form or shortcut sprint is active.
    manual = {"kind": "sprint", "prompt": "Ordinary DEV sprint", "feature_id": ids[1]}
    occupied = api(runs, manual)
    api(runs, ready, status=409)
    api("runs/" + occupied["id"] + "/cancel", {})
    api("runs/" + busy["id"] + "/cancel", {})
    wait(busy, "cancelled")
    original = api("state?conversation=" + read_only["conversation_id"])["runs"]

    decision = api(path + "/decisions", {"body": "Keep signed inputs."})["id"]
    env = path + "/environments"
    active = next(t for t in api(env)["environments"] if t["id"] == machine)
    api(env, {"action": "configure", "id": machine, "revision": active["settings_revision"], "activate": True,
              "verify": h.CHECK, "live_drive": "echo Calculator works", "packs": []})
    edit(1, title="Fix addition", summary="REV_REPAIR $make-video", decisions=[decision])
    spec = {"feature_id": ids[1], "title": "Arithmetic", "kind": "spec", "body": "Include fractions."}
    api(path + "/docs", spec)
    api(path + "/docs", {**spec, "body": "OLD_SCOPE", "retired": True})
    req = command()
    req["sprint_go"]["from_run"] = busy["id"]
    for field, role, provider, model in (("selection", "DEV", "codex", "editor"),
                                         ("planner", "PLN", "claude", "opus"),
                                         ("reviewer", "REV", "claude", "sonnet")):
        lead = {"provider": provider, "model": model, "effort": "high"}
        api(path + "/presets", {"role": role, "workload": "big", **lead})
        assert "preset" in api(runs, req, status=409)["error"]
        req[field] = {"workload": "big", "expected": lead}
    assert not sql("SELECT run_id FROM run_requests WHERE sprint_go")
    with ThreadPoolExecutor(4) as pool:
        receipts = list(pool.map(lambda _: api(runs, req), range(4)))
    receipt = receipts[0]
    assert receipts == [receipt]*4 and receipt["conversation_id"] != busy["conversation_id"]
    api(runs, {**req, "request_id": key()}, status=409)
    api(runs, {**req, "live_drive": True}, status=409)
    api(runs, manual, status=409)
    api(runs, {**command(), "sprint_go": {**go, "user": h.USER}}, remote=h.USER, status=409)
    result = wait(receipt, "verified")
    delivery = result["delivery"]
    assert delivery["stage"] == "concluded" and delivery["repairs"] == delivery["max_units"] == 1
    assert result["feature_id"] == ids[1] and result["kind"] == "sprint" and result["git_handoff"]
    assert result["skills"] == ["deliver-sprint"]
    assert result["prompt"] == "Fix addition\nREV_REPAIR $make-video\n\nAcceptance criteria\nThe sum of 2 and 3 is 5."
    assert all(s in delivery["scope"] for s in ["Include fractions", "Keep signed inputs", "Dependency (shipped)"])
    assert "OLD_SCOPE" not in delivery["scope"] and "Long running" not in json.dumps(result)
    assert result["model"] == "editor" and not result["model_override"]
    assert delivery["planner"] == req["planner"]["expected"] and delivery["reviewer"] == req["reviewer"]["expected"]
    assert [r["verdict"] for r in delivery["rounds"]] == ["changes_requested", "approved"]
    assert not delivery["live_drive"] and result["request_id"] == req["request_id"]
    rid = result["id"]
    assert sql(f"SELECT string_agg(step,',' ORDER BY recorded_at) FROM model_usage WHERE run_id='{rid}'") == (
        "plan,lead,review,repair,recheck,verification,conclusion")
    assert len(api("state?conversation=" + receipt["conversation_id"])["runs"]) == 1
    assert api("state?conversation=" + busy["conversation_id"])["runs"] == original
    assert not api(plan, remote=h.USER)["runs"]
    report = api(f"runs/{rid}/report", raw=True)[1]
    assert delivery["rounds"][-1]["tree"].encode() in report and b"REV_REPAIR" not in report
    api(f"runs/{rid}/report", raw=True, remote=h.USER, status=404)
    assert api(runs, req) == receipt
    print("✓ Ask and steering preserved, one checked sprint, pinned team, review, repair, conclusion and report", flush=True)

    # The verification saw it working, so its card shipped.
    assert feature(1)["status"] == "shipped"
    edit(1, summary="Keep the operands in order.", status="next")
    request_id = key()
    args = ["sprint", pid, wording, "--live-drive", "--request-id", request_id]
    second = h.cli(*args)
    assert second["conversation_id"] != receipt["conversation_id"]
    completed = wait(second, "verified")
    assert completed["delivery"]["stage"] == "concluded" and completed["delivery"]["rounds"][0]["drive"]["passed"]
    assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{second['id']}'") == "5"
    assert h.cli(*args) == second
    reject_cli("sprint", pid, "#1", "--request-id", request_id)
    assert api(runs, req) == receipt
    assert api("state?conversation=" + receipt["conversation_id"])["runs"][0]["git_handoff"]
    assert api(f"runs/{rid}/report", raw=True)[1] == report
    assert "a - b" in (Path(project["path"]) / "calculator.py").read_text()
    print("✓ CLI Live drive, five turns, exact retries, previous approval and untouched checkout", flush=True)

    # A preset or a model named for one seat. The others keep the saved presets.
    api(path + "/presets", {"role": "DEV", "workload": "quick", "provider": "codex", "model": "small", "effort": "low"})
    if feature(1)["status"] == "shipped":  # by the verification above
        edit(1, status="next")
    reject_cli("sprint", pid, "#1", "--rev", "huge")
    third = wait(h.cli("sprint", pid, "#1", "--dev", "quick", "--rev", "claude opus", "--no-live-drive"), "verified")
    delivery = third["delivery"]
    assert third["model"] == "small", third
    assert delivery["reviewer"]["provider"] == "claude" and delivery["reviewer"]["model"] == "opus", delivery["reviewer"]
    assert delivery["planner"]["model"] == "opus", delivery["planner"]
    print("✓ CLI sprints use the saved presets, except for a seat that names another", flush=True)

    # No criteria and an open blocker: it starts anyway. PLN writes the criteria first, into the spec and on the card.
    waits = api(path + "/features", {"title": "Label the total", "status": "next", "blockers": [ids[3]]})
    number = next(f["number"] for f in api(plan)["features"] if f["id"] == waits["id"])
    fourth = wait(h.cli("sprint", pid, f"#{number}", "--no-live-drive"), "verified")
    assert fourth["prompt"] == "Label the total"
    assert "Dependency (" in fourth["delivery"]["scope"]
    assert fourth["delivery"]["plan"]["spec"].endswith("\n\n## Acceptance criteria\n\n- Two and three total five.\n")
    assert feature(number)["criteria"] == "- Two and three total five."
    print("✓ A sprint without criteria or with an open blocker starts; PLN writes the criteria first", flush=True)
