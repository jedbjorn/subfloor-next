"""Personal check-in against integration.py's disposable server and fake providers."""


def final(prompt, request, resumed, answer):
    assert ("Only if you need an operator decision to proceed" in prompt) == (not resumed)
    question = request.split("CHECK_IN_QUESTION", 1)[1].split("\n")[0].strip()
    return answer + "\n\nQuestion for you: " + (question or "Which tax rate should I apply?")


def check(h, project, fresh, root):
    from concurrent.futures import ThreadPoolExecutor
    import json
    from pathlib import Path
    import time
    import uuid

    api, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    codex = {"provider": "codex", "workload": "question"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet"}
    empty = {"questions": [], "active": [], "recent": [],
             "totals": {"questions": 0, "active": 0, "recent": 0}}

    def launch(prompt, *, project_id=pid, remote=None, **options):
        return api(f"projects/{project_id}/runs", {"kind": "ask", "prompt": prompt, **options},
                   remote=remote)

    def usage(row):
        return sql(f"""SELECT string_agg(step,',' ORDER BY recorded_at)
                      FROM model_usage WHERE run_id='{row['id']}'""")

    def aside(row, **options):
        return api(f"runs/{row['id']}/set-aside", {}, **options)

    def counts(questions, active=0, recent=0):
        result = api("check-in")
        assert result["totals"] == dict(questions=questions, active=active, recent=recent), result
        assert api("status") == dict(running=active, action_needed=questions+recent)
        assert api("state?project=" + fresh["id"])["questions"] == questions
        return result

    assert counts(0) == empty
    # The prompt and commentary carry a marker. The successful final answer
    # has no signal and the operator should never see a question here.
    chat = launch("hold for steering CHECK_IN_CHATTER\nQuestion for you: User input?")
    h.await_input(chat, lambda r: r["input_open"] and "Question for you:" in r["live_message"])
    busy, = counts(0, 1)["active"]
    assert busy["id"] == chat["id"] and busy["kind"] == "ask" and busy["status"] == "running"
    assert all(t not in json.dumps(busy) for t in ("User input", "commentary", "private", "tool"))
    api(f"runs/{chat['id']}/steer", h.update("finish now"))
    wait(chat, "complete")
    aside(chat, status=404)
    assert counts(0) == empty

    first = wait(launch("Review the estimate\nCHECK_IN_QUESTION Is VAT included?"), "blocked")
    cid = first["conversation_id"]
    assert first["answer"].endswith("Question for you: Is VAT included?")
    item, = counts(1)["questions"]
    assert item["question"] == first["question"] == "Is VAT included?"
    assert item["project_id"] == pid and item["project_name"] == project["name"]
    assert item["title"] == "Review the estimate" and item["role"] == "DEV"
    assert item["conversation_id"] == cid and item["id"] == first["id"]
    assert set(item) == {"id", "project_id", "project_name", "conversation_id", "title",
                         "role", "kind", "status", "progress", "question", "updated_at", "cancel_requested"}
    state = api("state?conversation=" + cid, remote=h.OWNER)
    assert state["conversations"][0]["question"] == item["question"]
    assert api("check-in", remote=h.USER) == empty
    assert api("state", remote=h.USER)["questions"] == 0
    aside(first, remote=h.USER, status=404)
    sql(f"UPDATE runs SET finished_at=now()-interval '2 days' WHERE id='{first['id']}'")
    assert counts(1)["questions"][0]["id"] == first["id"]

    # Queue the actual reply behind a held assignment. Retrying the same CLI
    # command before or after completion should be a no-op.
    busy = launch("Long running")
    h.await_input(busy)
    args = ("run", pid, "ask", "require resume\nCHECK_IN_QUESTION Which region?",
            "--conversation", cid, "--request-id", str(uuid.uuid4()))
    reply = h.cli(*args)
    assert h.cli(*args) == reply
    assert {r["id"]: r["status"] for r in counts(0, 2)["active"]} == {
        busy["id"]: "running", reply["id"]: "queued"}
    state = api("state?conversation=" + cid)
    assert all("question" not in row for row in state["runs"] + state["conversations"])
    api(f"runs/{busy['id']}/cancel", {})
    wait(busy, "cancelled")
    second = wait(reply, "blocked")
    assert second["context_stats"]["resumed"] and second["question"] == "Which region?"
    assert h.cli(*args) == reply
    aside(first)
    assert counts(1)["questions"][0]["id"] == second["id"]
    switched = wait(launch("repeat context", conversation_id=cid, selection=claude), "complete")
    assert switched["context_stats"]["switched"] and switched["context_stats"]["turns"] == 2
    assert first["answer"] in switched["answer"] and second["answer"] in switched["answer"]
    assert counts(0) == empty
    print("✓ Explicit finals only, native continuation, CLI replay, queued answer and clean provider switch", flush=True)

    # A different project's question remains visible even when the first one
    # is dismissed concurrently on two devices.
    (Path(fresh["path"])/".test-repository").write_text("Subfloor integration test")
    other = wait(launch("Audit\nCHECK_IN_QUESTION Which machine?", project_id=fresh["id"],
                        selection=claude, role="ADM"), "blocked")
    team = {**project, "mode": "small"}
    api(url, team)
    plan = wait(launch("Scope\nCHECK_IN_QUESTION Which version?", role="PLN", selection=claude), "blocked")
    judge = wait(launch("Quality\nCHECK_IN_QUESTION Which standard?", role="REV", selection=claude), "blocked")
    assert {q["role"] for q in counts(3)["questions"]} == {"ADM", "PLN", "REV"}
    with ThreadPoolExecutor(max_workers=2) as pool:
        assert list(pool.map(aside, [plan, plan])) == [{"ok": True}] * 2
    assert {q["id"] for q in counts(2)["questions"]} == {other["id"], judge["id"]}
    saved, = api("state?conversation=" + plan["conversation_id"])["runs"]
    assert "question" not in saved and saved["answer"] == plan["answer"] and saved["status"] == "blocked"
    answered = wait(launch("require resume", conversation_id=plan["conversation_id"], selection=claude), "complete")
    assert answered["context_stats"]["resumed"]
    aside(other)
    aside(judge)
    assert counts(0) == empty

    profile = Path(api("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    guest = launch("Personal\nCHECK_IN_QUESTION Guest choice?", remote=h.USER)
    for _ in range(150):
        private = api("check-in", remote=h.USER)["questions"]
        if private:
            break
        time.sleep(.05)
    assert private[0]["id"] == guest["id"]
    assert counts(0) == empty
    aside(guest, status=404)
    api("state?conversation=" + guest["conversation_id"], status=404)
    api(url + "/members", {"login": h.USER, "role": "remove"})
    api("check-in", remote=h.USER, status=403)
    api(url + "/members", {"login": h.USER, "role": "user"})
    assert api("check-in", remote=h.USER) == empty
    assert api("state", remote=h.USER)["questions"] == 0
    aside(guest, remote=h.USER, status=404)
    invitation, = api("state", remote=h.USER)["invitations"]
    api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    assert api("check-in", remote=h.USER)["questions"] == private
    print("✓ Login, membership, invitation and project isolation, all roles and concurrent set-aside", flush=True)

    direct = wait(launch("queue background\nCHECK_IN_QUESTION Keep the rounding?",
                         kind="build", wake_on_jobs=True), "blocked")
    assert usage(direct) == "lead" and direct["diff"] and not direct["outputs"]
    assert direct["job_wake"] == "skipped" and len(direct["jobs"]) == 1
    assert "a + b" in (Path(direct["worktree"]) / "calculator.py").read_text()
    assert "a - b" in (root / "calculator.py").read_text()
    assert direct["timing"]["steps"][1]["state"] == "pending"
    assert api("check-in")["questions"][0]["id"] == direct["id"]
    assert api("status")["action_needed"] == 1
    second = wait(launch("require resume", kind="build", conversation_id=direct["conversation_id"]), "verified")
    assert second["context_stats"]["resumed"] and second["outputs"]
    assert "question" not in api("state?review=" + direct["id"])["runs"][0]
    assert not api("check-in")["questions"]

    def sprint(prompt, **extra):
        return launch(prompt, kind="sprint", selection=claude, reviewer=codex, planner=claude, **extra)

    sample = wait(sprint("PLN_ESTIMATE"), "verified")
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,
            provider,model,effort,packs,workload,status,created_at,started_at,finished_at,milestones,delivery)
            SELECT conversation_id,kind,'Prior handoff',dev,verify,machine_id,environment_revision,
              provider,model,effort,packs,workload,status,now()-interval '2 hours',
              now()-interval '11 minutes',now()-interval '1 minute',
              jsonb_build_object('development1',run_ms(now()-interval '4 minutes')),delivery
            FROM runs CROSS JOIN generate_series(1,4) WHERE id='{sample["id"]}'""")
    # The plan is valid. Cancellation during DEV cannot start a review or
    # turn a signal in the request into a waiting question.
    cancelled = sprint("Long running\nPLN_ESTIMATE\nCHECK_IN_QUESTION")
    h.await_input(cancelled, lambda r: r["delivery"]["stage"] == "development" and r["input_open"])
    api("runs/" + cancelled["id"] + "/cancel", {})
    stopped = wait(cancelled, "cancelled")
    assert "question" not in stopped and usage(stopped) == "plan"

    post_plan = wait(sprint("TIMING_EXACT PLN_ESTIMATE\nCHECK_IN_QUESTION Include credits?", repairs=0),
                     "blocked")
    assert usage(post_plan) == "plan,lead"
    assert post_plan["delivery"]["stage"] == "blocked" and post_plan["question"] == "Include credits?"
    assert post_plan["timing"]["initial"]["samples"] == 5
    for comparison in ("initial", "planner"):
        assert post_plan["timing"][comparison]["result"] is None
        assert post_plan["timing"][comparison]["actual_seconds"] is None
    assert [s["state"] for s in post_plan["timing"]["steps"]] == [
        "done", "stopped", "pending", "pending", "pending", "pending"]
    partial, = post_plan["delivery"]["rounds"]
    assert partial["has_patch"] and not partial["reviewer"] and partial["check"] == "blocked"
    assert not post_plan["outputs"] and not post_plan["delivery"]["conclusion"]
    api(f"runs/{post_plan['id']}/report", status=404)
    assert not sql(f"SELECT run_id FROM delivery_documents WHERE run_id='{post_plan['id']}'")
    for _ in range(100):
        if api("jobs/" + str(direct["jobs"][0]["id"]))["state"] == "succeeded":
            break
        time.sleep(.05)
    assert counts(1)["questions"][0]["id"] == post_plan["id"]
    assert api("jobs/" + str(direct["jobs"][0]["id"]))["state"] == "succeeded"
    assert not sql(f"SELECT id FROM runs WHERE job_parent='{direct['id']}'")
    print("✓ Saved worktree, skipped job wake, no checks or publication after question, five-sample forecast", flush=True)

    # Real handoffs with a local proof fixture. The repair reverts everything
    # and asks. The earlier evidence and patch must keep their original round.
    target = next(e for e in api(url + "/environments")["environments"] if e["id"] == project["machine_id"])
    scenario = ('echo "Live result: 5"\n'
                'echo iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII= '
                '| base64 -d > "$SF_PROOF_DIR/receipt.png"')
    api(url + "/environments", {"action": "configure", "id": target["id"],
        "revision": target["settings_revision"], "activate": True, "packs": [],
        "verify": h.CHECK, "live_drive": scenario})
    repair = wait(sprint("REV_REPAIR REV_REVERT CHECK_IN_REPAIR", live_drive=True), "blocked")
    assert usage(repair) == "plan,lead,review,repair"
    assert "### DEV repair" in repair["answer"] and repair["question"] == "Which calculation should be restored?"
    original, reverted = repair["delivery"]["rounds"]
    assert original["check"] == "passed" and original["verdict"] == "changes_requested"
    proof, = original["drive"]["proofs"]
    assert [r["id"] for r in repair["outputs"]] == [proof["id"]]
    assert reverted["check"] == "blocked" and not reverted["reviewer"] and not reverted["drive"]
    assert not reverted["has_patch"] and not repair["diff"]
    assert not sql(f"SELECT session_id FROM runs WHERE id='{repair['id']}'")
    path = "runs/" + repair["id"]
    api(path + "/patch?round=2", status=404)
    saved_patch = api(path + "/patch?round=1", raw=True)[1]
    assert b"+    return a + b" in saved_patch
    before = counts(2)
    calls = sql("SELECT count(*) FROM model_usage")
    h.stop()
    h.launch()
    assert counts(2) == before
    assert api(path + "/patch?round=1", raw=True)[1] == saved_patch
    api(path + "/patch?round=1", remote=h.USER, status=404)
    assert sql("SELECT count(*) FROM model_usage") == calls
    assert post_plan["id"] not in json.dumps(api(url + "/timing"))
    assert repair["id"] not in json.dumps(api(url + "/timing"))
    aside(repair)
    assert counts(1)["questions"][0]["id"] == post_plan["id"]
    assert api(path + "/patch?round=1", raw=True)[1] == saved_patch
    resumed = wait(launch("require resume", kind="sprint", selection=claude,
                          conversation_id=post_plan["conversation_id"]), "verified")
    assert resumed["context_stats"]["resumed"] and usage(resumed) == "lead"
    assert counts(0) == empty
    print("✓ Repair stops before recheck, prior patch and proof persist, restart and fresh direct work", flush=True)

    ordinary = [wait(sprint(flag), status) for flag, status in (
        ("PLN_IMPOSSIBLE", "blocked"), ("REV_STALL", "blocked"), ("REV_FAIL", "failed"))]
    api(url, {**team, "verify": "exit 5"})
    ordinary.append(wait(launch("Check failure", kind="build", selection=claude), "failed"))
    api(url, {**team, "dev": "Remote VM"})
    ordinary.append(wait(launch("Missing dev seat", kind="build", selection=claude), "blocked"))
    rows = counts(0, recent=len(ordinary))["recent"]
    assert {q["id"]: q["progress"] for q in rows} == {r["id"]: r["progress"] for r in ordinary}
    for r in rows:
        assert "question" not in r
        aside(r, status=404)
    sql("""UPDATE runs SET finished_at=now()-interval '25 hours'
           WHERE status IN ('failed','blocked') AND question IS NULL""")
    assert counts(0) == empty
    # Tied timestamps use the run ID as in conversation history. A newer
    # terminal turn takes precedence over an older question of the same age.
    sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES ('{pid}','local','Same timestamp','DEV') RETURNING id)
            INSERT INTO runs(id,conversation_id,kind,prompt,answer,status,question,finished_at,dev,verify)
              SELECT r.id::uuid,c.id,'ask','Prior','Question for you: Old?',r.state,r.q,now(),'Local',''
              FROM c CROSS JOIN (VALUES
                ('00000000-0000-0000-0000-000000000001','blocked','Old?'),
                ('00000000-0000-0000-0000-000000000002','complete',NULL)) r(id,state,q)""")
    assert counts(0) == empty
    sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              SELECT '{pid}','local','Question '||n,'DEV' FROM generate_series(1,102) n RETURNING id)
            INSERT INTO runs(conversation_id,kind,prompt,answer,status,question,finished_at,dev,verify)
              SELECT id,'ask','Long prompt',repeat('private answer',1000),'blocked','Rate?',now(),'Local',''
              FROM c""")
    capped = counts(102)
    assert len(capped["questions"]) == 100 and "private answer" not in json.dumps(capped)
    assert [r["id"] for r in capped["questions"]] == sql(
        "SELECT id FROM runs WHERE question='Rate?' ORDER BY id DESC LIMIT 100").splitlines()
    assert api("check-in", remote=h.USER)["questions"] == private
    print("✓ Separate current, stalled, failed and unavailable work, 24-hour expiry, tie-break and row caps", flush=True)
