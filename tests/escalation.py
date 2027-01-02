"""Review rounds have no cap: after a stretch without approval the operator decides."""
import json
import time


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    request(url, {**project, "mode": "small"})
    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet", "effort": "high"}
    body = {"kind": "sprint", "selection": claude, "reviewer": codex}

    def launch(prompt, **extra):
        return request(runs, {**body, "prompt": prompt, **extra})

    def answer(row, choice, round, status=200):
        return request(f"runs/{row['id']}/escalation", {"choice": choice, "round": round}, status=status)

    def current(row):
        return next(r for r in request("state?conversation=" + row["conversation_id"])["runs"] if r["id"] == row["id"])

    def asked(row, round):
        row = wait(row, "blocked", timeout=90)
        delivery = row["delivery"]
        assert delivery["stage"] == "escalated" and len(delivery["rounds"]) == round, row
        assert all(r["verdict"] == "changes_requested" for r in delivery["rounds"])
        item = next(i for i in request("check-in")["questions"] if i["id"] == row["id"])
        assert item["question"] == row["question"] and item["escalation"]["round"] == round
        assert not item.get("live_question_id") and not item.get("expires_ms")
        return row, item

    def files(row, n):
        return request(f"runs/{row['id']}/patch?round={n}", raw=True)[1]

    # Seven rounds needed, asked after the fifth, continue, conclude.
    h.ask_after(pid, 5)
    row, item = asked(launch("Cover additions. REV_ROUNDS"), 5)
    question = row["question"]
    assert question.startswith("Round 5 of review ended without approval. That is past the usual 3 or 4 rounds, "
                               "so it may have stopped moving forward. REV still objects: "), question
    assert "Cover additions." in question and question.endswith(" Keep going or stop?"), question
    assert not item["escalation"]["rewrite"] and "choice" not in item["escalation"]
    assert row["progress"] == "Waiting for you after round 5 of review."
    # Waiting on the operator is not a failure: REV's round is done, not stopped.
    assert [s["state"] for s in row["timing"]["steps"]][-1] == "done", row["timing"]["steps"]
    import subprocess
    subprocess.run(["node", "tests/escalation.mjs", str(h.port), pid, row["id"]], check=True)
    # Nothing expires it: an hour later, and after a restart, it still waits
    # for the operator with no live question or model turn behind it.
    sql(f"UPDATE runs SET finished_at=finished_at-interval '1 hour' WHERE id='{row['id']}'")
    h.stop()
    h.launch()
    time.sleep(1)
    later = current(row)
    assert later["status"] == "blocked" and later["question"] == question
    assert sql(f"SELECT count(*) FROM run_questions WHERE run_id='{row['id']}'") == "0"
    answer(row, "rewrite", 5, status=400)
    answer(row, "go", 4, status=409)
    answer(row, "go", 5)
    answer(row, "go", 5, status=409)
    done = wait(row, "verified", timeout=90)
    delivery = done["delivery"]
    assert len(delivery["rounds"]) == 7 and delivery["rounds"][-1]["verdict"] == "approved"
    assert [r["verdict"] for r in delivery["rounds"][:6]] == ["changes_requested"] * 6
    assert len({r["tree"] for r in delivery["rounds"]}) == 7
    assert delivery["escalations"] == [{**item["escalation"], "choice": "go"}]
    assert b"test_round_6.py" in files(done, 7) and b"test_round_2.py" in files(done, 3)
    assert not done.get("question") and "test_round_6.py" in done["diff"]
    print("✓ Seven review rounds: asked after five with no expiry, kept going on the operator's word and concluded", flush=True)

    # A shorter setting asks sooner; stop ends with the record intact.
    h.ask_after(pid, 3)
    row, item = asked(launch("Cover additions again. REV_ROUNDS"), 3)
    assert row["question"].startswith("Round 3 of review ended without approval, the point you set for a check-in.")
    answer(row, "stop", 3)
    stopped = wait(row, "blocked")
    delivery = stopped["delivery"]
    assert delivery["stage"] == "changes_requested" and len(delivery["rounds"]) == 3 and not stopped.get("question")
    assert stopped["progress"] == "You stopped after round 3 of review. REV still requests changes."
    assert stopped["diff"] and b"test_round_2.py" in files(stopped, 3)
    answer(row, "go", 3, status=409)
    assert not any(i["id"] == row["id"] for i in request("check-in")["questions"])
    print("✓ Stopping after a review check-in ends the delivery with every round kept", flush=True)

    # PLN cancels work that waits here. Of finished work it never says that it
    # paused or went on. Work the person stopped can go on.
    h.ask_after(pid, 1)
    waiting, _ = asked(launch("Cover additions once more. REV_ROUNDS"), 1)
    gone, no = (current(r)["work_ref"]["number"] for r in (done, waiting))
    acts = {"do": "pause", "sprint": gone}, {"do": "resume", "sprint": gone}, {"do": "cancel", "sprint": no}
    said = request(runs, {"kind": "ask", "role": "PLN", "selection": claude, "prompt": "MANAGE_DIRECTIVE " + json.dumps(acts)})
    ended = f"Nothing changed. #{gone} is not active work of yours in this project."
    words = wait(said, "complete")["answer"].splitlines()
    assert words == [
        f"Sprint #{no} is cancelled. What it built so far stays in its chat.", "", ended, ended], words
    wait(waiting, "cancelled")
    assert current(done)["status"] == "verified" and not current(done)["on_hold"]
    print("✓ PLN cancelled the sprint that waited after its review, and said that the ended one did not change", flush=True)

    # By round eight the spec is the likely problem: a third choice cancels the
    # sprint for a rewrite, while the running sprint keeps its launch spec.
    # With the default, the check-ins come at 5, then every 3: 8, 11...
    h.ask_after(pid, 5)
    feature = request(url + "/features", {"title": "Rounds feature", "status": "next", "criteria": "adds"})["id"]
    spec = {"feature_id": feature, "title": "Rounds spec", "kind": "spec", "body": "launch-spec-311"}
    doc = request(url + "/docs", spec)["id"]
    row, item = asked(launch("Never approved. REV_REJECT", feature_id=feature), 5)
    assert not item["escalation"]["rewrite"] and row["question"].endswith(" Keep going or stop?")
    answer(row, "go", 5)
    row, item = asked(row, 8)
    question = row["question"]
    assert question.startswith("Round 8 of review ended without approval. This many rounds usually means the spec "
                               "is the problem. REV still objects: "), question
    assert question.endswith(" Keep going, stop, or cancel and rewrite the spec?") and item["escalation"]["rewrite"]
    assert not row.get("spec_changed")
    request(url + "/docs", {**spec, "id": doc, "revision": 1, "body": "rewritten-spec-312"})
    changed = current(row)
    assert changed["spec_changed"] and "launch-spec-311" in changed["delivery"]["scope"]
    reply = answer(row, "rewrite", 8)
    assert reply["feature_id"] == feature and reply["round"] == 8 and "Cover additions" in reply["objections"]
    cancelled = wait(row, "cancelled")
    assert len(cancelled["delivery"]["rounds"]) == 8 and cancelled["diff"] and not cancelled.get("question")
    assert cancelled["delivery"]["escalations"][-1]["choice"] == "rewrite"
    answer(row, "go", 8, status=409)
    print("✓ Round eight offers cancel and rewrite; the sprint is cancelled with its record and launch spec kept", flush=True)
