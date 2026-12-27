"""Private, clock-controlled progress projections in the disposable integration DB."""
import json
from pathlib import Path
import sys
import time
import uuid


def record_wait(sql, run_id, offset, seconds):
    """Insert a private receipt in a synthetic clock. Sending takes two more seconds."""
    at = f"r.started_at + interval '{offset} seconds'"
    submit = f"{at} + interval '{seconds} seconds'"
    sql(f"""INSERT INTO run_questions(run_id,conversation_id,grant_id,role,provider,invocation,
                session_key,request_key,fields,status,created_at,expires_at,submitted_at,sent_at,closed_at)
            SELECT r.id,c.id,m.grant_id,c.role,r.provider,gen_random_uuid(),'x','y',
                '[{{"question":"private timing fixture"}}]','sent',{at},{submit}+interval '5 seconds',
                {submit},{submit}+interval '2 seconds',{submit}+interval '2 seconds'
            FROM runs r JOIN conversations c ON r.conversation_id=c.id
            JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login WHERE r.id='{run_id}'""")


def check(request, sql, wait, during, root, user, cli):
    state = request("state")
    project = next(p for p in state["projects"] if p["path"] == str(root))
    pid = project["id"]
    url = f"projects/{pid}"
    second = next(p["id"] for p in state["projects"] if p["id"] != pid)

    def board():
        return request("state?project=" + pid)

    def launch(prompt, **extra):
        return request(url + "/runs", {"kind": "build", "prompt": prompt, **extra})

    def detail(row):
        return next(r for r in request("state?review=" + row["id"])["runs"] if r["id"] == row["id"])

    def report():
        return request(url + "/timing")["runs"]

    def phases(row):
        return [s["stage"] for s in row["timing"]["steps"]]

    assert not board()["mini_sprints"] and not report()
    busy = launch("Long running", kind="ask")
    during(busy)
    receipt = str(uuid.uuid4())
    queued = launch("Add numbers", request_id=receipt)
    assert queued == launch("Add numbers", request_id=receipt)
    other = launch("Cancel this")
    assert [r["id"] for r in board()["mini_sprints"]] == [other["id"], queued["id"]]
    # Solo runs one DEV turn at a time. Ahead counts earlier waiting turns; the reason says why.
    for _ in range(50):
        if detail(other)["timing"]["held"]:
            break
        time.sleep(.1)
    assert [(detail(r)["timing"]["ahead"], detail(r)["timing"]["held"]) for r in (queued, other)] == \
        [(0, "Waiting for DEV's current turn"), (1, "Waiting for DEV's current turn")]
    request("runs/" + other["id"] + "/cancel", {})
    cancelled = wait(other, "cancelled")["timing"]
    assert cancelled["started_ms"] is None and not cancelled["initial"]
    assert all(step["state"] == "pending" for step in cancelled["steps"])
    sql(f"UPDATE runs SET created_at=now()-interval '2 hours' WHERE id='{queued['id']}'")
    request("runs/" + busy["id"] + "/cancel", {})
    first = wait(queued, "verified")
    timing = first["timing"]
    assert timing["started_ms"] - timing["queued_ms"] > 7100000
    assert timing["ended_ms"] <= board()["server_ms"]
    assert phases(first) == ["development", "checking"]
    dev, check = timing["steps"]
    assert dev["started_ms"] == timing["started_ms"] < dev["ended_ms"] == check["started_ms"]
    assert check["ended_ms"] == timing["ended_ms"] and check["state"] == "done"
    assert not timing["initial"] and timing["samples"] == 0 and not timing["last_seconds"]
    assert report()[0]["seconds"] == (timing["ended_ms"] - timing["started_ms"]) / 1000
    assert not request(url + "/timing", remote=user)["runs"]
    assert not request("state?project=" + pid, remote=user)["mini_sprints"]
    request("state?review=" + first["id"], remote=user, status=404)
    print("✓ Private mini-sprint queue, cancellation, dispatch and direct check timing", flush=True)

    # Keep one exact route. Rows with another owner, project, route, time
    # shape or outcome must never make this route eligible for a forecast.
    def clone(owner="local", project=pid):
        return sql(f"""WITH c AS (
              INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES ('{project}','{owner}','Independent sample','DEV') RETURNING id),
            s AS (
              INSERT INTO runs(conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,
                       status,created_at,started_at,finished_at,milestones)
              SELECT c.id,'build','Private {owner}',r.dev,r.verify,r.machine_id,r.environment_revision,
                     'verified',now()-interval '2 days',now()-interval '1 day',now()-interval '1 hour','{{}}'
                FROM c,runs r WHERE r.id='{first["id"]}' RETURNING id)
            SELECT id FROM s""")
    foreign = clone(owner=user)
    outsider = clone(project=second)
    assert foreign not in json.dumps(board()) and outsider not in json.dumps(board())
    assert len(request(url + "/timing", remote=user)["runs"]) == 1
    assert len(report()) == 1
    assert cli("timing", pid) == {"runs": report()}
    assert cli("timing", second)["runs"][0]["id"] == outsider
    attention = set()
    for changes in ("status='failed'", "status='cancelled'", "interrupted=true", "kind='sprint'",
                    "workload='quick'", "provider='claude'", "model='other'", "verify='different'",
                    "finished_at=now()+interval '1 hour'", "finished_at=created_at", "started_at=NULL",
                    "job_wake='skipped'", f"job_parent='{first['id']}'"):
        sample = clone()
        sql(f"UPDATE runs SET {changes} WHERE id='{sample}'")
        if changes in ("status='failed'", "job_wake='skipped'"):
            attention.add(sample)
    assert not detail(first)["job_followup"]  # corrupt cross-conversation link
    sparse = wait(launch("Sparse history"), "verified")
    stats = sparse["timing"]
    assert stats["samples"] == 1 and not stats["initial"]
    assert stats["last_seconds"] == (timing["ended_ms"] - timing["started_ms"]) / 1000
    assert not detail(first)["timing"]["initial"]

    # Replace the clock only in our isolated DB. Each sample has extra queue
    # latency, slow and fast outliers, and a known remaining check interval.
    def stamp(row, seconds, days=1):
        end = f"date_trunc('second',now()) - {days} * interval '1 day'"
        sql(f"""UPDATE runs SET finished_at={end},
            started_at={end} - {seconds} * interval '1 second',created_at={end}-interval '1 day',
            milestones=jsonb_build_object('checking1',run_ms({end} - {seconds} * interval '0.1 seconds'))
            WHERE id='{row}'""")
    ids = [first["id"], sparse["id"], clone(), clone(), clone()]
    for n, (row, seconds) in enumerate(zip(ids, [10, 160, 240, 300, 1800])):
        stamp(row, seconds, n+2)
    result = wait(launch("Measure a new request"), "verified")
    forecast = result["timing"]["initial"]
    assert forecast["samples"] == 5 and forecast["low_seconds"] == 160 and forecast["high_seconds"] == 300, forecast
    assert forecast["at_ms"] == result["timing"]["started_ms"]
    assert forecast["result"] == "early"
    assert detail(first)["timing"]["initial"] is None
    assert forecast["mixed_routes"] is False
    mixed = wait(launch("Different lead", selection={"provider":"claude","model":"sonnet","workload":"big"}), "verified")
    assert mixed["timing"]["samples"] == 0
    sql("UPDATE runs SET workload='big' WHERE id IN ("
        + ",".join(f"'{r}'" for r in ids) + ")")
    different = wait(launch("Route fallback", selection={"provider":"claude","model":"sonnet","workload":"big"}), "verified")
    assert different["timing"]["samples"] == 6 and different["timing"]["mixed_routes"]
    assert different["timing"]["initial"]["mixed_routes"]
    original = sql(f"SELECT forecast FROM runs WHERE id='{result['id']}'")
    assert json.loads(original)["remaining"]["checking1"] == {
        "low_ms": 16000, "high_ms": 30000, "samples": 5, "mixed_routes": False}
    for seconds, outcome in ((160, "within"), (300, "within"), (301, "late"), (159, "early")):
        stamp(result["id"], seconds)
        actual = detail(result)["timing"]["initial"]
        assert actual["result"] == outcome and actual["actual_seconds"] == seconds
        assert actual == next(r["initial"] for r in report() if r["id"] == result["id"])
    stamp(ids[4], 20)
    assert sql(f"SELECT forecast FROM runs WHERE id='{result['id']}'") == original
    assert detail(result)["timing"]["initial"]["high_seconds"] == 300
    print("✓ Matching and exclusion, frozen five-sample forecast, exact early/within/late comparisons", flush=True)

    # A provider withdrawal ends a wait immediately. An interrupted writer
    # retains an earlier submission. Late cleanup never extends the deadline.
    stamp(result["id"], 310)
    record_wait(sql, result["id"], 10, 10)
    for fields, delay in [
        ("status='interrupted',sent_at=NULL", 10),
        ("submitted_at=NULL,closed_at=created_at+interval '6 seconds'", 6),
        ("closed_at=now()+interval '1 day'", 15),
        ("status='expired'", 15),
        ("status='interrupted',closed_at=created_at-interval '2 seconds'", 0),
    ]:
        sql(f"UPDATE run_questions SET {fields} WHERE run_id='{result['id']}'")
        clock = detail(result)["timing"]
        row = next(r for r in report() if r["id"] == result["id"])
        assert clock.get("wait_ms", 0) == delay * 1000 and "waiting_until_ms" not in clock
        assert row["seconds"] == row["initial"]["actual_seconds"] == 310 - delay
        assert row["initial"]["result"] == ("within" if delay >= 10 else "late")
        assert row["initial"] == clock["initial"]
    assert sql(f"SELECT forecast FROM runs WHERE id='{result['id']}'") == original
    print("✓ Submitted, withdrawn, interrupted and expired answer waits stay within their receipt", flush=True)

    held = launch("Long running", selection={"provider":"codex","workload":"big"})
    running = during(held)
    assert running["timing"]["initial"] and running["timing"]["steps"][0]["state"] == "active"
    # The window stays anchored to dispatch even after it expires.
    sql(f"""UPDATE runs SET started_at=now()-interval '1 hour',created_at=now()-interval '2 hours'
        WHERE id='{held["id"]}'""")
    live = detail(held)["timing"]
    assert live["initial"]["at_ms"] + live["initial"]["high_seconds"]*1000 < board()["server_ms"]
    assert detail(held)["timing"]["initial"] == live["initial"]
    request("runs/" + held["id"] + "/cancel", {})
    stopped = wait(held, "cancelled")["timing"]
    assert stopped["steps"][0]["state"] == "stopped" and not stopped["initial"]["result"]
    assert not stopped["initial"]["actual_seconds"]
    assert held["id"] not in json.dumps(report())

    follow = launch("queue background two commands slowly")
    parent = wait(follow, "verified")
    assert phases(parent)[-2:] == ["jobs", "followup"]
    assert parent["timing"]["steps"][-2]["state"] == "active"
    assert parent["timing"]["steps"][-1]["state"] == "pending"
    for _ in range(300):
        parent = detail(follow)
        if parent["job_followup"] and parent["job_followup"]["status"] == "verified":
            break
        time.sleep(.1)
    child = parent["job_followup"]
    assert parent["timing"]["steps"][-1]["state"] == "done"
    assert child["timing"]["initial"] is None
    assert child["timing"]["started_ms"] > parent["timing"]["ended_ms"]
    assert sum(r["conversation_id"] == follow["conversation_id"] for r in board()["mini_sprints"]) == 1
    assert follow["id"] not in json.dumps(report()) and child["id"] not in json.dumps(report())
    assert follow["id"] not in json.dumps(request("state?project=" + pid, remote=user))
    print("✓ Fixed overrun, cancellation and detached work with exactly one board card", flush=True)

    # Build selected in a conversation that still has the question preset.
    choice = {"provider":"codex","workload":"question"}
    thread = wait(launch("Original question", kind="ask", selection=choice), "complete")
    switched = wait(launch("Build in this thread", selection=choice,
                           conversation_id=thread["conversation_id"]), "verified")
    card, = [r for r in board()["mini_sprints"] if r["conversation_id"] == thread["conversation_id"]]
    assert card["id"] == switched["id"] and card["workload"] == "question"
    assert card["timing"]["samples"] == 0 and not card["timing"]["initial"]

    codex = {"provider":"codex","workload":"big","model":"standard"}
    claude = {"provider":"claude","workload":"medium","model":"sonnet","effort":"high"}
    mini = wait(launch("DEV_CONTEXT Review a mini", selection=claude, reviewer=codex), "verified")
    assert phases(mini) == ["development", "checking", "review"]
    assert mini["id"] in json.dumps(board()["mini_sprints"])
    resumed = wait(launch("DEV_CONTEXT require resume", selection=claude, reviewer=codex,
                          conversation_id=mini["conversation_id"]), "verified")
    assert resumed["context_stats"]["resumed"]
    request(url, {**project, "mode":"small"})
    advice = wait(launch("repeat context", kind="ask", role="PLN"), "complete")
    assert "AI execution minutes or hours" in advice["answer"] and "human working days" in advice["answer"]
    assert "\nAfter planning: " not in advice["answer"]
    def sprint(prompt, **extra):
        return launch(prompt, kind="sprint", selection=claude, reviewer=codex, planner=claude, **extra)

    full = wait(sprint("TIMING_COLD PLN_ESTIMATE REV_REPAIR"), "verified")
    assert phases(full) == ["planning","development","checking","review","repair","checking","review","verifying","concluding"]
    timing = full["timing"]
    assert timing["planner"]["at_ms"] == timing["steps"][1]["started_ms"] > timing["started_ms"]
    assert timing["planner"]["actual_seconds"] == (timing["ended_ms"] - timing["planner"]["at_ms"])/1000
    assert not timing["initial"] and timing["planner"]["result"] == "early"
    assert timing["planner"] == next(r["planner"] for r in report() if r["id"]==full["id"])
    prior = timing["started_ms"]
    for step in timing["steps"]:
        assert step["state"] == "done" and prior == step["started_ms"] <= step["ended_ms"]
        prior = step["ended_ms"]
    assert [s["round"] for s in timing["steps"]] == [1,1,1,1,2,2,2,2,2]
    assert prior == timing["ended_ms"]
    assert full["id"] not in json.dumps(board()["mini_sprints"])
    sparse = wait(sprint("TIMING_SPARSE PLN_IMPOSSIBLE"), "blocked")
    assert sparse["timing"]["samples"] == 1
    # Prior successful handoffs are evidence. The forecast captured when
    # their first run started must remain absent even after adding examples.
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,
            provider,model,effort,packs,workload,status,created_at,started_at,finished_at,milestones,delivery)
            SELECT conversation_id,kind,'Prior handoff',dev,verify,machine_id,environment_revision,
              provider,model,effort,packs,workload,status,now()-interval '2 hours',
              now()-interval '12 minutes',now()-interval '1 minute',
              jsonb_build_object('development1',run_ms(now()-interval '4 minutes 45 seconds')),delivery
            FROM runs CROSS JOIN generate_series(1,4) WHERE id='{full["id"]}'""")
    # Synthetic pre- and post-plan waits keep the same 600s dispatch and
    # 180s post-plan AI durations. The PLN fixture checks its aggregate.
    for rid in sql("SELECT id FROM runs WHERE prompt='Prior handoff'").splitlines():
        record_wait(sql, rid, 10, 15)
        record_wait(sql, rid, 500, 45)
    for prior in (r for r in report() if r["title"] == "Prior handoff"):
        assert prior["ended_ms"] - prior["started_ms"] == 660000
        assert prior["wait_ms"] == 60000 and prior["seconds"] == 600
        assert prior["planner"]["wait_ms"] == 45000 and prior["planner"]["actual_seconds"] == 180
        assert "private timing fixture" not in json.dumps(prior)
    both = wait(sprint("TIMING_EXACT PLN_ESTIMATE", repairs=0), "verified")["timing"]
    assert both["initial"]["samples"] == 5 and not both["initial"]["mixed_routes"]
    assert both["initial"]["at_ms"] == both["started_ms"] < both["planner"]["at_ms"]
    assert both["planner"]["actual_seconds"] < both["initial"]["actual_seconds"]
    assert both["initial"]["low_seconds"] == both["initial"]["high_seconds"] == 600
    assert both["planner"]["low_seconds"] == 120 and both["planner"]["high_seconds"] == 300
    # A switched reviewer on a later repair belongs only to the mixed set.
    sql("""UPDATE runs SET delivery=jsonb_set(delivery,'{rounds,1,reviewer,provider}','"claude"')
             WHERE prompt='Prior handoff'""")
    for marker, expected in (("REV_STALL","blocked"),("REV_FAIL","failed")):
        row = wait(sprint(marker + " TIMING_MIXED PLN_ESTIMATE", repairs=1), expected)
        assert [s["state"] for s in row["timing"]["steps"]] == ["done"]*3+["stopped","pending","pending"]
        assert row["timing"]["planner"] and row["timing"]["planner"]["result"] is None
        assert row["timing"]["initial"]["mixed_routes"] and row["timing"]["initial"]["result"] is None
        assert row["id"] not in json.dumps(report())
    blocked = wait(sprint("PLN_IMPOSSIBLE PLN_ESTIMATE"), "blocked")
    assert blocked["timing"]["planner"] is None and not blocked["timing"]["initial"]["result"]
    assert blocked["timing"]["steps"][0]["state"] == "stopped"
    print("✓ Question preset Build, reviewed mini, full repair, post-plan ETA, timing, stall and failure", flush=True)

    # Units one after another: sprints from before the sprint branch.
    sys.modules["__main__"].earlier_flow()
    # Dispatch knows only the authorized cap. A plan choosing fewer turns
    # still belongs to that cohort. Never borrow the single-DEV history.
    chain = wait(sprint("UNITS_CHAIN TIMING_COLD PLN_ESTIMATE", max_units=4), "verified")
    cold = chain["timing"]
    assert cold["samples"] == 0 and cold["initial"] is None
    assert phases(chain) == ["planning"] + ["development"]*3 + ["checking", "review", "concluding"]
    plan, *turns = cold["steps"][:4]
    assert [turn["unit"] for turn in turns] == [2, 3, 1]
    assert plan["ended_ms"] == cold["planner"]["at_ms"]
    previous = plan["ended_ms"]
    for step in turns:
        unit = chain["delivery"]["units"][step["unit"] - 1]
        assert step["state"] == "done" and step["kind"] == unit["kind"]
        assert previous <= step["started_ms"] == unit["started_ms"] < unit["ended_ms"] == step["ended_ms"]
        previous = step["ended_ms"]
    assert previous <= cold["steps"][4]["started_ms"]
    assert cold["planner"]["actual_seconds"] == (cold["ended_ms"] - plan["ended_ms"])/1000
    card = next(r for r in board()["sprints"] if r["id"] == chain["id"])
    assert card["timing"] == cold
    assert all("summary" not in unit and "task" not in unit for unit in card["delivery"]["units"])
    other_cap = wait(sprint("UNITS_PAIR TIMING_COLD", max_units=2), "verified")
    assert other_cap["timing"]["samples"] == 0

    # Four exact matches including the original, one unit rerouted, then
    # four invalid unit histories despite a successful top-level status.
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,
            provider,model,effort,packs,workload,status,created_at,started_at,finished_at,milestones,delivery)
        SELECT conversation_id,kind,'Prior units '||s,dev,verify,machine_id,environment_revision,
              provider,model,effort,packs,workload,status,created_at,started_at,finished_at,milestones,
              CASE s
                WHEN 4 THEN jsonb_set(delivery,'{{units,1,developer,provider}}','"codex"')
                WHEN 5 THEN jsonb_set(delivery,'{{units,1,state}}','"stopped"')
                WHEN 6 THEN jsonb_set(delivery,'{{units,1,state}}','"pending"')
                WHEN 7 THEN delivery #- '{{units,1,ended_ms}}'
                WHEN 8 THEN jsonb_set(delivery,'{{units,1,started_ms}}',to_jsonb(run_ms(started_at)))
                ELSE delivery END
        FROM runs CROSS JOIN generate_series(1,8) s WHERE id='{chain["id"]}'""")
    pending = sprint("UNITS_CHAIN UNITS_SECOND_HOLD PLN_ESTIMATE", max_units=4)
    held = during(pending, lambda r: r["input_open"] and r["delivery"]["active_unit"] == 1)
    live = held["timing"]
    assert [s["state"] for s in live["steps"][:4]] == ["done"]*3 + ["active"]
    assert live["refined"]["at_ms"] == live["steps"][3]["started_ms"] > live["planner"]["at_ms"]
    assert live["refined"]["samples"] == 5 and live["refined"]["mixed_routes"]
    expected = (cold["ended_ms"] - turns[-1]["started_ms"]) / 1000
    assert live["refined"]["low_seconds"] == live["refined"]["high_seconds"] == expected
    request("runs/" + pending["id"] + "/steer", {"id": str(uuid.uuid4()), "body": "finish now",
            "stage": "development", "round": 1, "unit": 1})
    compared = wait(pending, "verified")
    t = compared["timing"]
    for source in ("initial", "planner"):
        assert t[source]["at_ms"] == live[source]["at_ms"]
    assert t["initial"]["samples"] == 5 and t["initial"]["mixed_routes"]
    assert t["initial"]["at_ms"] == t["started_ms"] < t["planner"]["at_ms"]
    assert t["initial"]["actual_seconds"] == (t["ended_ms"] - t["started_ms"])/1000
    assert t["planner"]["actual_seconds"] == (t["ended_ms"] - t["steps"][0]["ended_ms"])/1000
    assert t["initial"]["actual_seconds"] > t["planner"]["actual_seconds"]
    measured = next(r for r in report() if r["id"] == compared["id"])
    assert measured["initial"] == t["initial"] and measured["planner"] == t["planner"]
    assert len([r for r in report() if r["title"].startswith("Prior units ")]) == 4
    assert detail(chain)["timing"] == cold
    question = wait(sprint("UNITS_QUESTION PLN_ESTIMATE", max_units=4), "blocked")
    halted = question["timing"]
    assert [s["state"] for s in halted["steps"]] == ["done", "stopped"] + ["skipped"]*4
    assert halted["initial"]["samples"] == 5 and not halted["initial"]["mixed_routes"]
    assert halted["initial"]["result"] is None and halted["planner"]["actual_seconds"] is None
    assert all(row["id"] != question["id"] for row in report())
    print("✓ Ordered unit receipts, cap and model matching, independent clocks and skipped work", flush=True)

    # Both waits of a sprint for its person: after the unit and after the repair.
    from questions import question as asks
    wish = "Choose a report layout REV_REPAIR UNITS_CHAIN PLN_ESTIMATE"
    Path(sys.modules["__main__"].env["CODEX_HOME"], "asks.json").write_text(json.dumps({wish: {
        "steps": [{"questions": [asks("How should the report open?")]}], "dev": True, "repair": True,
        "unit": "Restore accurate totals"}}))
    pending = launch(wish, selection=codex, reviewer=claude, planner=claude, kind="sprint", max_units=3)
    for stage in ("development", "repair"):
        turn = during(pending, lambda r: r["progress"] == "DEV waits for your answer" and r["delivery"]["stage"] == stage)
        card = next(r for r in board()["sprints"] if r["id"] == pending["id"])
        clock = card["timing"]
        assert "How should the report open?" not in json.dumps(clock)
        assert clock["waiting_at_ms"] < clock["waiting_until_ms"], clock
        assert pending["id"] not in json.dumps(request("state?project=" + pid, remote=user))
        open_one, = [q for q in request("questions")["questions"] if q["run_id"] == pending["id"]]
        time.sleep(.3)
        request("questions/submit", {"id": str(uuid.uuid4()), "answers": [
            {"id": open_one["id"], "version": open_one["version"], "choice": 0, "comment": "Keep headings compact"}]})
        during(pending, lambda r: r["progress"] != "DEV waits for your answer")
    done = wait(pending, "verified")
    clock = done["timing"]
    waits = [int(n) for n in sql(f"SELECT run_ms(closed_at)-run_ms(waited_at) FROM questions WHERE run_id='{pending['id']}' ORDER BY number").splitlines()]
    assert len(waits) == 2 and min(waits) >= 300
    assert "waiting_at_ms" not in clock and "waiting_until_ms" not in clock
    assert [s["wait_ms"] for s in clock["steps"] if s.get("wait_ms")] == waits, (clock["steps"], waits)
    assert clock["planner"]["wait_ms"] == clock["wait_ms"] == sum(waits)
    assert clock["planner"]["actual_seconds"] == (clock["ended_ms"] - clock["planner"]["at_ms"] - sum(waits))/1000
    measured = next(r for r in report() if r["id"] == done["id"])
    assert measured["work_ref"] == done["work_ref"] and measured["planner"] == clock["planner"]
    assert measured["seconds"] == (measured["ended_ms"] - measured["started_ms"] - sum(waits))/1000
    assert "Keep headings compact" not in json.dumps(measured)
    assert cli("timing", pid) == {"runs": report()}
    for suffix in ("", "?download=true"):
        page = request(f"runs/{done['id']}/report" + suffix, raw=True)[1].decode()
        assert "AI time excludes" in page and "AI time · " in page and "waiting for answers" in page
        assert "Keep headings compact" not in page and "How should the report open?" not in page
        old = request(f"runs/{full['id']}/report" + suffix, raw=True)[1].decode()
        assert "waiting for answers" not in old and "PLN · After planning" in old
    print("✓ Live DEV and repair waits, private active time in Timing, CLI and both HTML reports", flush=True)

    # A busy installation should not evict the other list, turn missing clocks
    # into estimates, leak logs, or return an unbounded page on each refresh.
    sql(f"""WITH many AS (INSERT INTO conversations(project_id,owner_login,title,role)
              SELECT '{pid}','local','Older work '||n,'DEV' FROM generate_series(1,520) n RETURNING id)
           INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,answer,verification,diff)
              SELECT id,'build',repeat('x',32000),'Local','check','verified',
                     repeat('y',32768),'private verification','private diff' FROM many""")
    mixed = board()
    cards = mixed["mini_sprints"]
    assert len(cards) == 50 and len(mixed["conversations"]) == 500
    assert any(r["id"] == blocked["id"] for r in mixed["sprints"])
    assert len(json.dumps(cards)) < 350000
    # Older unresolved work keeps its place beside the new untimed rows.
    assert {r["id"] for r in cards if r["timing"]["started_ms"] is not None} == attention
    assert {r["id"] for r in cards if r.get("board", {}).get("history") is False} == attention
    assert all(not r["verification"] and not r["diff"] for r in cards)
    assert len(report()) <= 100
    assert detail(full)["timing"] == timing
    sql(f"INSERT INTO members(project_id,login,role) VALUES ('{second}','{user}','user')")
    sql(f"DELETE FROM members WHERE login='{user}' AND project_id='{pid}'")
    request(url + "/timing", remote=user, status=404)
    request("state?review=" + foreign, remote=user, status=404)
    print("✓ Older rows without timestamps, bounded pages for 520 chats, exact links and revoked access", flush=True)
