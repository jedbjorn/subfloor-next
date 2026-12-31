"""Private mixed consultations. All inputs and CLI responses are synthetic."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import time
import uuid

import doc_urls  # noqa: F401  fixture_helpers checks a link to a help page: a change in docs/ matters here


# One white dot.
PICTURE = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII="


def key():
    return str(uuid.uuid4())


def exercise(h, project, fresh):
    api, wait, sql = h.request, h.wait_for, h.sql
    url = f"projects/{project['id']}"
    runs = url + "/runs"
    guest = h.USER

    def choice(workload, provider, model, effort="medium", fallback=None):
        expected = {"provider": provider, "model": model, "effort": effort}
        return {"workload": workload, "expected": expected, "expected_fallback": fallback}

    def save(item, remote=None):
        api(url + "/presets", {"role": "DEV", "workload": item["workload"], **item["expected"],
                               "fallback": item["expected_fallback"]}, remote=remote)
        return item

    quick = save(choice("quick", "codex", "mini", "low"))
    medium = save(choice("medium", "claude", "sonnet"))
    fallback = {**medium["expected"], "allow_unknown": False}
    big = save(choice("big", "codex", "large", "high", fallback))
    pinned = choice("quick", "codex", "lead")
    selection = {**pinned, **pinned["expected"]}

    def payload(prompt="MIXED-CALL", choices=None, **extra):
        return {"request_id": key(), "kind": "build", "selection": selection, "prompt": prompt,
                "mixed_helpers": choices if choices is not None else [quick, medium], **extra}

    def send(*args, **kwargs):
        return api(runs, payload(*args, **kwargs))

    def calls(turn, status="verified", resumed=False):
        row = wait(turn, status)
        assert row["provider"] == "codex" and row["model"] == "lead", row
        assert row["context_stats"]["resumed"] == resumed
        for private in ("private-question", "private-reply", "provider-private-secret"):
            assert private not in json.dumps(row)
            assert private not in sql(f"SELECT to_jsonb(r) FROM runs r WHERE id='{turn['id']}'")
        return row["mixed_helpers"]["calls"]

    for invalid in (
        {"request_id": None}, {"kind": "sprint"}, {"role": "ADM"}, {"mixed_helpers": []},
        {"mixed_helpers": [medium, medium]}, {"mixed_helpers": [quick, medium, big, quick]},
        {"mixed_helpers": [{**quick, "workload": "question"}]},
    ):
        api(runs, payload(**invalid), status=400)
    for altered in ([choice("quick", "codex", "injected")], [choice("big", "opencode", "other/model")], [{**big, "expected_fallback": None}]):
        api(runs, payload(choices=altered), status=409)
    api(runs, payload(), remote=guest, status=409)
    api(f"projects/{fresh['id']}/runs", payload(), status=409)
    assert sql("SELECT count(*) FROM run_requests") == sql("SELECT count(*) FROM runs") == "0"
    print("✓ Only the presets each person saved, exactly as shown, fallback included", flush=True)

    # A queued retry returns the original authorization even after preset edits.
    busy = api(runs, {"kind": "ask", "prompt": "Long running"})
    h.await_input(busy)
    body = payload("MIXED-BOUNDS operator-only")
    with ThreadPoolExecutor(4) as pool:
        copies = list(pool.map(lambda _: api(runs, body), range(4)))
    turn = copies[0]
    assert copies == [turn] * 4
    save(choice("quick", "codex", "changed"))
    assert api(runs, body) == turn
    api(runs, {**body, "mixed_helpers": [medium]}, status=409)
    api("state?conversation=" + turn["conversation_id"], remote=guest, status=404)
    assert not api(url + "/plan", remote=guest)["runs"]
    api("runs/" + busy["id"] + "/cancel", {})
    result = calls(turn)
    # Two side by side, then one asked on.
    assert [(c["model"], c["status"], c["input_tokens"], c["output_tokens"]) for c in result] == \
        [("mini", "complete", 61, 21)] * 3, result
    save(quick)
    assert calls(send("Do not start a helper.")) == []
    print("✓ Single-use authorization, helpers side by side, asking on, long texts, owner privacy and no free-text triggers", flush=True)

    cid = turn["conversation_id"]
    normal = wait(send("MIXED-FORGE require resume", conversation_id=cid, mixed_helpers=None), "verified")
    assert normal.get("mixed_helpers") is None and normal["context_stats"]["resumed"]
    again = wait(send("require resume", conversation_id=cid, mixed_helpers=None), "verified")
    assert again["context_stats"]["resumed"]
    # Authorize only the selected preset without changing the thread.
    first = calls(send("MIXED-CALL require resume", [medium], conversation_id=cid), resumed=True)
    more = calls(send("CONSULT medium require resume", [medium], conversation_id=cid), resumed=True)
    assert (len(first), len(more)) == (1, 2)
    assert len(calls(send("MIXED-CALL require resume", [quick], conversation_id=cid), resumed=True)) == 1
    for call in first + more:
        assert (call["provider"], call["input_tokens"], call["output_tokens"]) == ("claude", 23, 11), call
        assert "unavailable" in call["reason"], call
    assert sql(f"SELECT count(DISTINCT session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    print("✓ One session across clearing and changing presets, private advice from either CLI", flush=True)

    # A pre-update thread without the tool cannot acquire it, even after
    # another resumed turn records the current marks.
    old = wait(send("No presets", mixed_helpers=None), "verified")
    sql(f"""UPDATE runs SET session_parts=NULL,context_stats=context_stats-'codex_presets'
            WHERE id='{old['id']}'""")
    legacy = old["conversation_id"]
    wait(send("require resume", conversation_id=legacy, mixed_helpers=None), "verified")
    noted = wait(send("repeat context", [quick], kind="ask", conversation_id=legacy), "complete")
    assert noted["context_stats"]["resumed"] and noted["context_stats"]["codex_presets"] == []
    assert "helper presets: none" in noted["answer"] and "new Codex chat" in noted["answer"], noted["answer"]

    def reset():
        sql("DELETE FROM rate_windows")
    reset()
    assert calls(send("MIXED-RESERVE"))[0]["status"] == "held"
    assert calls(send("MIXED-CALL expect-held", [big]))[0]["status"] == "held"
    unknown = save({**big, "expected_fallback": {**fallback, "allow_unknown": True}})
    alternate = calls(send("MIXED-CALL", [unknown]))[0]
    assert alternate["provider"] == "claude" and "unknown usage" in alternate["reason"]
    save(big)
    sql("INSERT INTO rate_windows(login,provider,bucket,minutes,used) VALUES ('local','claude','five_hour',300,50)")
    alternate = calls(send("MIXED-CALL", [big]))[0]
    assert alternate["provider"] == "claude" and "fallback" in alternate["reason"]
    sql("UPDATE rate_windows SET used=90 WHERE provider='claude'")
    assert calls(send("MIXED-CALL expect-held", [big]))[0]["status"] == "held"
    reset()
    assert [c["status"] for c in calls(send("MIXED-FAIL"))] == ["failed", "complete"]
    print("✓ Live 90% reserve, unknown fallback permissions and private provider failures", flush=True)

    # Any role, an Ask too, on a lead with a fallback.
    api(url, {**project, "mode": "small"})
    for role, lead in (("PLN", {**medium, **medium["expected"]}), ("REV", {**quick, **quick["expected"]}), ("DEV", big)):
        turn = send("CONSULT quick", [quick], kind="ask", role=role, selection=lead)
        row = wait(turn, "complete")
        assert row["answer"].endswith(" Consulted twice."), row["answer"]
        assert [c["status"] for c in row["mixed_helpers"]["calls"]] == ["complete"] * 2, row
    row = wait(send("Correct addition CONSULT medium", [medium], selection={**medium, **medium["expected"]}), "verified")
    assert row["provider"] == "claude" and len(row["mixed_helpers"]["calls"]) == 2, row
    print("✓ Claude Code and Codex consult from an Ask and a Build, in every role", flush=True)

    detached = wait(send("MIXED-CALL queue background"), "verified")
    assert len(detached["jobs"]) == 1
    assert detached["mixed_helpers"]["calls"][0]["status"] == "complete"
    until = time.monotonic() + 20
    while len(history := api("state?conversation=" + detached["conversation_id"])["runs"]) == 1:
        assert time.monotonic() < until, history
        time.sleep(.1)
    parent, follow_up = history
    assert parent["job_wake"] == "queued" and follow_up["job_parent"] == parent["id"]
    assert not wait(follow_up, "verified").get("mixed_helpers")
    target = next(e for e in api(url + "/environments")["environments"] if e["id"] == project["machine_id"])
    scenario = "python3 -B -c 'from calculator import add; print(add(2, 3))'"
    api(url + "/environments", {"action": "configure", "id": target["id"], "activate": True,
         "revision": target["settings_revision"], "packs": [], "verify": h.CHECK, "live_drive": scenario})
    # Keep the fourth helper's row lock across a 500 ms delivery monitor tick.
    # The runner must still be polled to commit. Bound a regression by closing
    # the transaction if the monitor is waiting on the suspended runner.
    sql("""CREATE FUNCTION pause_helper() RETURNS trigger LANGUAGE plpgsql AS $$
              BEGIN
                SET LOCAL idle_in_transaction_session_timeout = '5s';
                PERFORM pg_sleep(1);
                RETURN NEW;
              END $$;
           CREATE TRIGGER pause_helper AFTER UPDATE OF mixed_helpers ON runs
           FOR EACH ROW WHEN (OLD.mixed_helpers#>>'{calls,3,status}' = 'running'
                          AND NEW.mixed_helpers#>>'{calls,3,status}' = 'complete')
           EXECUTE FUNCTION pause_helper()""")
    try:
        reviewed = send("MIXED-SERIES REV_TWO", reviewer={"workload": "quick"}, repairs=1, live_drive=True)
        receipts = calls(reviewed)
    finally:
        sql("DROP TRIGGER pause_helper ON runs; DROP FUNCTION pause_helper()")
    assert [c["phase"] for c in receipts] == ["lead", "lead", "repair", "repair", "repair2", "repair2"], receipts
    assert all(c["status"] == "complete" for c in receipts)
    assert [c["provider"] for c in receipts] == ["codex", "claude", "codex", "claude", "codex", "claude"]
    plan = wait(reviewed, "verified")["delivery"]
    assert plan["stage"] == "approved" and all(r["drive"]["passed"] for r in plan["rounds"])
    print("✓ Automatic job follow-up carries no consultation grant; six consultations across Live drive, review and both repairs", flush=True)

    terminal(h, project, lambda: save(choice("quick", "codex", "changed")))

    def consulting(row):
        return any(c["status"] == "running" for c in row["mixed_helpers"]["calls"])

    active = send("MIXED-STEER")
    h.await_input(active, consulting)
    api("runs/" + active["id"] + "/steer", h.update("keep this change"))
    h.await_input(active, lambda row: consulting(row) and row["inputs"] and row["inputs"][0]["status"] == "accepted")
    assert calls(active)[0]["status"] == "complete"
    active = send("MIXED-PEND")
    h.await_input(active, consulting)
    api("runs/" + active["id"] + "/cancel", {})
    assert calls(active, "cancelled")[0]["status"] == "cancelled"
    profile = Path(api("connections/profile", {"login": guest})["home"])
    (profile / "connected").touch()
    save(quick, guest)
    shared_limits(h, project, fresh, profile, medium)
    active = api(runs, payload("MIXED-PEND", [quick]), remote=guest)
    for _ in range(120):
        row = api("state?conversation=" + active["conversation_id"], remote=guest)["runs"][-1]
        if consulting(row):
            break
        time.sleep(.05)
    assert consulting(row)
    api(url + "/members", {"login": guest, "role": "remove"})
    api("state?conversation=" + active["conversation_id"], remote=guest, status=403)
    assert sql(f"SELECT mixed_helpers#>>'{{calls,-1,status}}' FROM runs WHERE id='{active['id']}'") == "cancelled"
    active = send("MIXED-PEND")
    h.await_input(active, consulting)
    h.stop()
    h.launch()
    # The turn goes on in a new session. The consultation that was cut off
    # stays ended; asking again is a new one.
    h.await_input(active, lambda row: len(row["mixed_helpers"]["calls"]) == 2 and consulting(row))
    row = api("state?conversation=" + active["conversation_id"])["runs"][-1]
    assert row["mixed_helpers"]["calls"][0]["status"] == "cancelled" and row["resume"] == "restart"
    api("runs/" + active["id"] + "/cancel", {})
    calls(active, "cancelled")
    print("✓ Live steering during a consultation, cancellation and a restart that goes on", flush=True)


class Workers:
    """Observe actual provider starts independently of the counts used by Chats."""
    def __init__(self, h, *extra):
        self.h = h
        self.holds = [Path(p) / "holds" for p in (h.env["CODEX_HOME"], h.env["CLAUDE_CONFIG_DIR"], *extra)]

    def batch(self, project, label, count, role="DEV", remote=None, note="", advice=None):
        body = {"kind": "ask", "role": role, "request_id": key(),
                "selection": {"provider": "codex", "model": "lead", "workload": "quick"},
                "prompt": f"BATCH {count} {label} Use subagents for these checks. {note}"}
        if advice:
            body["mixed_helpers"] = [advice]
            body["prompt"] += " plus advice"
        return self.h.request(f"projects/{project['id']}/runs", body, remote=remote)

    def starts(self, label):
        return sorted(p.stem for folder in self.holds for p in folder.glob(label + "*.started")
                      for _ in p.read_text().split())

    def release(self, *labels):
        for folder in self.holds:
            folder.mkdir(parents=True, exist_ok=True)
            for label in labels:
                (folder / label).touch()

    def check(self, run, running, outstanding, label, started):
        end = time.monotonic() + 15
        while time.monotonic() < end:
            status, live, left, receipts = self.h.sql(f"""
                SELECT r.status,coalesce(a.running,0),coalesce(a.outstanding,0),
                    coalesce(r.mixed_helpers->'calls','[]')
                FROM runs r LEFT JOIN subagent_activity a ON a.work_id=r.id
                WHERE r.id='{run["id"]}'""").split("|", 3)
            actual = self.starts(label)
            if (int(live), int(left), len(actual)) == (running, outstanding, started):
                return json.loads(receipts)
            if status not in ("queued", "running"):
                break
            time.sleep(.08)
        raise AssertionError((label, status, live, left, actual, receipts[:500]))


def shared_limits(h, project, fresh, profile, medium):
    h.stop()
    h.env.update(SF_MEMORY_TOTAL="65536", SF_MEMORY_AVAILABLE="49152", SF_MAX_SUBAGENTS="12")
    h.launch()
    w = Workers(h, profile / ".codex")
    # Asking for a preference is model behavior. The host enforces the route,
    # refusal of Ask edits, usage limits and transport replay.
    row = h.wait_for(w.batch(project, "", "ask"), "complete")
    assert "Which models" in row["answer"] and not row.get("mixed_helpers")
    held = h.wait_for(w.batch(project, "", "refuse"), "complete")
    refused, = held["mixed_helpers"]["calls"]
    assert refused["status"] == "held" and refused["model"] == "unavailable-model"
    assert not refused["input_tokens"] and not refused["output_tokens"]
    dev = w.batch(project, "dev", 4, advice=medium, note="Use owner-model at low effort")
    calls = w.check(dev, 4, 5, "dev", 4)
    assert all(c["model"] == "owner-model" and c["effort"] == "low" for c in calls[:4])
    assert calls[-1]["provider"] == "claude" and calls[-1]["status"] == "queued", calls
    state = h.request("state?conversation=" + dev["conversation_id"])
    assert state["runs"][-1]["subagents"] == 4
    assert next(a["work"] for a in state["agent_work"] if a["role"] == "DEV")["subagents"] == 4
    planner = w.batch(project, "planner", 4, role="PLN", remote=h.USER, note="You choose the model.")
    w.check(planner, 4, 4, "planner", 4)
    assert len(list((profile / ".codex" / "holds").glob("planner*.started"))) == 4
    reviewer = w.batch(project, "reviewer", 3, role="REV")
    w.check(reviewer, 2, 3, "reviewer", 2)
    spare = w.batch(fresh, "spare", 1)
    w.check(spare, 1, 1, "spare", 1)
    assert not w.starts("advice") and len(w.starts("reviewer")) == 2
    w.release("planner0")
    w.check(planner, 3, 3, "planner", 4)
    w.check(reviewer, 3, 3, "reviewer", 3)
    assert not w.starts("advice")
    w.release("dev0")
    w.check(dev, 4, 4, "advice", 1)
    assert (w.holds[1] / "advice.started").exists()
    w.release("advice", "spare0", *[name + str(n) for name in ("dev","planner","reviewer") for n in range(4)])
    for run in (dev, reviewer, spare):
        row = h.wait_for(run, "complete")
        assert all(c["status"] == "complete" for c in row["mixed_helpers"]["calls"])
        assert "private-question" not in json.dumps(row) and "private-reply" not in json.dumps(row)
    assert len(w.check(planner, 0, 0, "planner", 4)) == 4
    assert not h.sql("SELECT * FROM subagent_activity")
    print("✓ Four per shell and ten per project across members and providers. Spare project progressed, one waiter per released slot, no replay spend.", flush=True)


def terminal(h, project, change):
    """The CLI previews the resolved choices on its terminal before submitting."""
    import pty
    import select
    import subprocess
    command = ["scripts/subfloor", "cli", "run", project["id"], "build", "MIXED-CALL",
               "--provider", "codex", "--model", "lead", "--effort", "medium",
               "--consult", "quick,big", "--request-id", key()]
    before = h.sql("SELECT count(*) FROM runs")
    reply = subprocess.run(command, input="yes\n", env=h.env, text=True, capture_output=True)
    assert reply.returncode and "terminal" in reply.stderr, reply

    def confirm(text, ok, edit=False):
        master, slave = pty.openpty()
        try:
            with subprocess.Popen(command, env=h.env, stdin=slave, stderr=slave, stdout=subprocess.PIPE) as p:
                preview = b""
                while b"Type yes" not in preview:
                    if not select.select([master], [], [], 5)[0]:
                        p.kill()
                        raise AssertionError(preview)
                    preview += os.read(master, 16384)
                assert all(x in preview for x in (b"mini", b"sonnet", b"fallback", b"change nothing"))
                if edit:
                    change()
                os.write(master, (text + "\n").encode())
                out = p.communicate(timeout=10)[0]
                assert (p.returncode == 0) == ok, (p.returncode, preview)
                return json.loads(out) if ok else None
        finally:
            os.close(master)
            os.close(slave)

    confirm("no", False)
    confirm("yes", False, edit=True)
    assert h.sql("SELECT count(*) FROM runs") == before
    h.request(f"projects/{project['id']}/presets", {"role": "DEV", "workload": "quick",
        "provider": "codex", "model": "mini", "effort": "low"})
    turn = confirm("yes", True)
    assert turn == confirm("yes", True)
    assert h.wait_for(turn, "verified")["mixed_helpers"]["calls"][0]["model"] == "mini"
    assert int(h.sql("SELECT count(*) FROM runs")) == int(before) + 1
    print("✓ Terminal-only preview, cancellation, stale choices and idempotent mixed CLI retry", flush=True)
