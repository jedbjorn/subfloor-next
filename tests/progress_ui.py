"""Browser fixtures for the private timing panel. Use only integration.py's temporary DB."""
import json
import subprocess
from pathlib import Path
from progress import record_wait
from waiting import until


def check(h, project):
    request, sql, wait, during, port, env = h.request, h.sql, h.wait_for, h.await_input, h.port, h.env
    pid = project["id"]
    url = f"projects/{pid}"
    quick = {"provider": "codex", "workload": "quick"}
    medium = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}

    def send(title, selection, **opts):
        return request(url + "/runs", {"kind": "build", "prompt": title, "selection": selection, **opts})

    # This mini-sprint will be outside the latest transcript page. Its evidence
    # must still resolve both from the board and from the timing report.
    old = wait(send("Keep decimal places in printed totals", quick), "verified")
    sql(f"""UPDATE runs SET created_at=now()-interval '2 hours',
                started_at=now()-interval '1 hour 1 minute', finished_at=now()-interval '1 hour'+interval '375 milliseconds',
                milestones=jsonb_build_object('checking1',run_ms(now()-interval '1 hour 3 seconds'))
            WHERE id='{old["id"]}';
            INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
              SELECT '{old["conversation_id"]}','ask','Private question '||n,'Reply','complete','Local',''
              FROM generate_series(1,52) n""")

    request(url, {**project, "mode": "small"})

    def sprint(name, flags="REV_REPAIR", selection=medium):
        return send(name + "\nPLN_ESTIMATE " + flags, selection, kind="sprint",
                    reviewer=reviewer, planner=medium)

    # Real handoffs with shortened fixture clocks. Seed a varied duration
    # history so dispatch can learn both whole-run and round-specific bands.
    seed = wait(sprint("Check totals when a line is removed"), "verified")
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,
            provider,model,effort,packs,workload,status,delivery)
            SELECT conversation_id,kind,title,dev,verify,machine_id,environment_revision,
              provider,model,effort,packs,workload,status,delivery
            FROM runs CROSS JOIN (VALUES ('Add a third line'),('Review tax rounding'),
              ('Handle zero fees'),('Test negative discounts')) t(title) WHERE id='{seed["id"]}'""")

    def stamp(run_id, age, duration):
        # Keep the queue separate, and the same 30s planning phase in
        # every example. History and PLN should report different actuals.
        start = f"date_trunc('second',now()) - interval '{age} minutes' - interval '{duration} seconds'"
        sql(f"""UPDATE runs SET created_at={start}-interval '40 seconds',started_at={start},
              finished_at={start}+interval '{duration} seconds',
              milestones=jsonb_build_object(
                'development1',run_ms({start})+30000,'checking1',run_ms({start})+76000,
                'review1',run_ms({start})+80000,'repair2',run_ms({start})+112000,
                'checking2',run_ms({start})+{duration-33}000,
                'review2',run_ms({start})+{duration-29}000,'concluding2',run_ms({start})+{duration-12}000)
              WHERE id='{run_id}'""")

    for index, run_id in enumerate(sql("SELECT id FROM runs WHERE kind='sprint' ORDER BY id").splitlines()):
        stamp(run_id, 1440 * (index+1), [186, 201, 240, 272, 310][index])
    for name, age, duration in [
        ("Keep keyboard focus on the next fee", 110, 391),
        ("Preserve a discount when editing line items", 72, 163),
        ("Include both fees in the estimate total", 32, 261),
    ]:
        # A model change should survive the export as mixed history.
        choice = {**medium, "model": "gpt-5.4"} if age == 32 else medium
        row = wait(sprint(name, selection=choice), "verified")
        stamp(row["id"], age, duration + (37 if age == 32 else 0))
        if age == 32:
            record_wait(sql, row["id"], 116, 37)
    stalled = wait(sprint("Confirm rounding on imported invoices", "REV_STALL"), "blocked")
    sql(f"""UPDATE runs SET created_at=now()-interval '15 minutes',started_at=now()-interval '14 minutes',
            finished_at=now()-interval '12 minutes 5 seconds',milestones=jsonb_build_object(
                'development1',run_ms(now())-820000,'checking1',run_ms(now())-770000,
                'review1',run_ms(now())-764000) WHERE id='{stalled["id"]}'""")
    mini = wait(send("Show the currency beside the subtotal", quick), "verified")
    sql(f"""UPDATE runs SET created_at=now()-interval '22 minutes', started_at=now()-interval '21 minutes',
            finished_at=now()-interval '20 minutes 12 seconds',
            milestones=jsonb_build_object('checking1',run_ms(now()-interval '20 minutes 15 seconds'))
            WHERE id='{mini["id"]}'""")
    # Change the lead to exercise the broader history, then hold the real
    # first repair for steering. The initial window has expired, the new one has not.
    active = sprint("Cover negative fees in the calculator", "REV_REPAIR_STEER",
                    {**medium, "model": "gpt-5.4"})
    during(active, lambda row: row["delivery"]["stage"] == "repair" and row["input_open"])
    sql(f"""UPDATE runs SET created_at=now()-interval '365 seconds',started_at=now()-interval '333 seconds',
              milestones=jsonb_build_object(
                'development1',run_ms(now())-303000,'checking1',run_ms(now())-121000,
                'review1',run_ms(now())-112000,'repair2',run_ms(now())-22000) WHERE id='{active["id"]}'""")
    # One turn at a time for this board, so the next two wait behind the sprint.
    request("server/turns", {"turns": 1})
    queued = send("Format the print preview for A4", quick)
    second = send("Add a keyboard shortcut to recalculate", medium, reviewer=reviewer)
    sql(f"""UPDATE runs SET created_at=now()-interval '73 seconds' WHERE id='{queued['id']}';
            UPDATE runs SET created_at=now()-interval '42 seconds' WHERE id='{second['id']}'""")
    def waiting():
        rows = {r["id"]: r for r in request("state?project=" + pid)["mini_sprints"]}
        return all(rows[r["id"]]["timing"]["held"] for r in (queued, second)) and rows
    rows = until(waiting)
    # Ahead counts earlier waiting turns only; each says what it waits for.
    assert [(rows[r["id"]]["timing"]["ahead"], rows[r["id"]]["timing"]["held"]) for r in (queued, second)] == \
        [(0, "Waiting for a free turn"), (1, "Waiting for a free turn")], rows
    # Hold the resumed DEV turn after the second answer. REV gets the
    # comment too, so leave its fixture free to proceed.
    release = Path(env["CODEX_HOME"]) / "holds" / "timing-answer"
    reviewer_release = Path(env["CLAUDE_CONFIG_DIR"]) / "holds" / release.name
    for marker in (release, reviewer_release):
        marker.parent.mkdir(exist_ok=True)
    reviewer_release.touch()
    fixture = {"project": pid, "active": active["id"], "old": old["id"], "recent": row["id"], "release": str(release)}
    subprocess.run(["node", "tests/browser.mjs", str(port), "--progress-ui", json.dumps(fixture)], check=True)
    assert release.with_suffix(".started").exists()
    request("server/turns", {"turns": None})
    assert wait(active, "verified")["delivery"]["stage"] == "concluded"
