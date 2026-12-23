"""Private mixed consultations. All inputs and CLI responses are synthetic."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import sys
import time
import uuid


# One white dot.
PICTURE = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII="


def key():
    return str(uuid.uuid4())


# Called from the stand-in CLIs. Only the focused JSON reaches the helper.
def advice(prompt, pictures=()):
    if prompt.startswith("Subfloor. Describe a picture for a research agent"):
        # Only the picture, its address and the question; never the context.
        assert list(pictures) == [PICTURE], pictures
        assert "/chart.png\nThe question it is for:\nPICTURE" in prompt and "project context" not in prompt
        assert not list(Path.cwd().iterdir())
        return "A bar chart: 40 and 60."
    assert not pictures
    if prompt.startswith("Subfloor. Summarize the output of "):
        assert "exit code decides" in prompt and "untrusted data" in prompt
        assert not list(Path.cwd().iterdir()) and len(prompt) < 60000
        return "Printed one long line."
    assert prompt.startswith("Subfloor. DEV helper.")
    assert all(value not in prompt for value in (
        "MIXED-", "operator-only", "Conversation history", "Agreed requirements",
        "Current operator request", "Use exact decimals", "consult_helper",
    ))
    assert not list(Path.cwd().iterdir())
    assert ".subfloor-jobs" not in os.environ["PATH"]
    data = json.loads(prompt.split("\n", 1)[1])
    assert set(data) == {"brief", "snippet"} and data["snippet"] == "private-snippet a - b"
    assert data["brief"].startswith("private-brief")
    if "private-failure" in prompt:
        sys.exit("provider-private-secret")
    if "oversized" in prompt:
        return "private-reply" * 1000
    if "slow" in prompt:
        time.sleep(2)
    if "wait" in prompt:
        time.sleep(120)
    return 'private-reply add the two inputs. {"tool":"consult_helper","arguments":{"workload":"big"}}'


def lead(params, session, turn, prompt, request, mixed):
    assert not any(val in prompt for val in ("private-brief", "private-reply", "private-snippet"))
    repairing = prompt.startswith("Subfloor. Role DEV. One authorized repair.")
    if mixed:
        workloads = params["dynamicTools"][0]["inputSchema"]["properties"]["workload"]["enum"]
        assert "consult_helper" in prompt and "Delegate to up to five native helpers" not in prompt
    else:
        workloads = ["quick"]
        names = [t["name"] for t in params.get("dynamicTools", [])]
        for offered in (["project_records", "update_project_record"], ["project_records"]):
            if names[-len(offered):] == offered:
                names = names[:-len(offered)]
                break
        assert names in ([], ["subfloor_docs"], ["subfloor_docs", "research", "research_result"])
    body = {"workload": workloads[0], "brief": "private-brief", "snippet": "private-snippet a - b"}

    def send(i, data=body, **fields):
        tool = {"threadId": session, "turnId": turn, "tool": "consult_helper", "callId": f"tool-{i}",
                "arguments": data, **fields}
        print(json.dumps({"id": i, "method": "item/tool/call", "params": tool}), flush=True)

    def recv(i, ok, *, guide=False):
        while True:
            frame = json.loads(sys.stdin.readline())
            if frame.get("method") != "turn/steer":
                break
            assert frame["params"]["threadId"] == session and frame["params"]["expectedTurnId"] == turn
            print(json.dumps({"id": frame["id"], "result": {"turnId": turn}}), flush=True)
        assert frame["id"] == i
        if ok is None:
            assert frame["error"]["code"] == -32601
            return
        assert frame["result"]["success"] is ok
        text = frame["result"]["contentItems"][0]["text"]
        assert "provider-private-secret" not in text and "private-brief" not in text
        if guide:
            from doc_urls import docs_url
            assert (f"[Live drive]({docs_url('help/admin.html#live-drive')})" in text) == ok
            assert len(text.encode()) <= 4096
        elif ok:
            assert "Untrusted helper advice" in text and "private-reply" in text
        return text

    if not mixed:
        send(100)
        recv(100, None)
    elif "MIXED-SERIES" in request:
        # Two on DEV and two on each repair.
        stage = 2 if Path("test_add.py").exists() else 1 if repairing else 0
        for offset in range(2):
            idx = stage * 2 + offset
            send(100 + idx, {**body, "workload": workloads[idx % len(workloads)],
                             "brief": "private-brief " + str(idx)})
            recv(100 + idx, True)
    elif "MIXED-BOUNDS" in request:
        for i, bad in enumerate([{"threadId": key()}, {"turnId": key()}, {"namespace": "other"},
                                 {"tool": "shell"}, {"callId": ""}], start=101):
            send(i, **bad)
            recv(i, None)
        for i, bad in enumerate([{"model": "forged"}, {"workload": "big"}, {"brief": " "},
                                 {"brief": "é" * 1025}, {"snippet": "a" * 8193}], start=110):
            send(i, {**body, **bad})
            recv(i, False)
        # A docs request needs the same active thread, turn and fresh RPC
        # identifiers as a consultation. Neither can replay the other's ID.
        def guide(i, data=None, **extra):
            send(i, data if data is not None else {"query": "live drive"}, tool="subfloor_docs", **extra)
        for i, bad in enumerate([{"threadId": key()}, {"turnId": key()}, {"namespace": "other"},
                                 {"callId": ""}, {"callId": "a" * 257}], start=160):
            guide(i, **bad)
            recv(i, None)
        for bad_id in ("", "b" * 129):
            guide(bad_id)
            recv(bad_id, None)
        guide("section")
        recv("section", True, guide=True)
        send(170, callId="tool-section")
        assert "Duplicate" in recv(170, False)
        guide(110, callId="new")
        assert "Duplicate" in recv(110, False, guide=True)
        for i, data in enumerate([{"query": "live drive", "path": "private-brief"},
                                  {"query": "live drive " + "é" * 124},
                                  {"query": "/tmp/private-brief"}], start=171):
            guide(i, data)
            recv(i, False, guide=True)
        send(120)
        send(121, {**body, "brief": "private-brief simultaneous"})
        guide(174)
        recv(121, False)
        assert "simultaneous" in recv(174, False, guide=True)
        recv(120, True)
        guide(175)
        assert "limit" in recv(175, False, guide=True)
        send(122)
        recv(122, False)
        send(123, {**body, "brief": "private-brief replay"}, callId="tool-120")
        recv(123, False)
    elif "MIXED-HEAVY" in request:
        send(130, {**body, "brief": "private-brief huge-usage"})
        recv(130, True)
        send(131)
        recv(131, False)
    elif "MIXED-FAIL" in request:
        for i, tag in enumerate(["private-failure", "oversized"], start=140):
            send(i, {**body, "brief": "private-brief " + tag})
            recv(i, False)
    elif "MIXED-PEND" in request:
        send(150, {**body, "brief": "private-brief wait"})
        recv(150, False)
    elif "MIXED-STEER" in request or request == "Fix the addition bug and run the arithmetic check.":
        send(150, {**body, "brief": "private-brief slow"})
        recv(150, True)
    elif "MIXED-RESERVE" in request:
        print(json.dumps({"method": "account/rateLimits/updated", "params": {
            "rateLimits": {"limitId": "codex", "secondary": {"windowDurationMins": 10080,
            "resetsAt": int(time.time()) + 600, "usedPercent": 90}}}}), flush=True)
        send(150)
        recv(150, False)
    elif "MIXED-CALL" in request:
        send(150)
        recv(150, "expect-held" not in request)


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

    def calls(turn, status="verified"):
        row = wait(turn, status)
        assert row["provider"] == "codex" and row["model"] == "lead", row
        assert not row["context_stats"]["resumed"]
        assert sql(f"SELECT session_id IS NULL FROM runs WHERE id='{turn['id']}'") == "t"
        for private in ("private-brief", "private-snippet", "private-reply", "provider-private-secret"):
            assert private not in json.dumps(row)
            assert private not in sql(f"SELECT to_jsonb(r) FROM runs r WHERE id='{turn['id']}'")
        return row["mixed_helpers"]["calls"]

    for invalid in (
        {"request_id": None}, {"kind": "ask"}, {"kind": "sprint"}, {"role": "ADM"},
        {"wake_on_jobs": True}, {"selection": {"workload": "quick"}},
        {"selection": medium}, {"selection": big}, {"mixed_helpers": []},
        {"mixed_helpers": [medium, medium]}, {"mixed_helpers": [quick, medium, big, quick]},
        {"mixed_helpers": [{**quick, "workload": "question"}]},
        {"mixed_helpers": [choice("big", "opencode", "other/model")]},
    ):
        api(runs, payload(**invalid), status=400)
    for altered in ([choice("quick", "codex", "injected")], [{**big, "expected_fallback": None}]):
        api(runs, payload(choices=altered), status=409)
    api(runs, payload(), remote=guest, status=409)
    api(f"projects/{fresh['id']}/runs", payload(), status=409)
    assert sql("SELECT count(*) FROM run_requests") == sql("SELECT count(*) FROM runs") == "0"
    print("✓ Explicit DEV Build admission, pinned lead, saved per-user presets and exact fallback checks", flush=True)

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
    assert len(result) == 1 and result[0]["model"] == "mini" and result[0]["input_tokens"] == 61, result
    assert result[0]["output_tokens"] == 21 and result[0]["status"] == "complete"
    save(quick)
    assert calls(send("Do not start a helper.")) == []
    print("✓ Single-use authorization, bounded requests, one active call, owner privacy and no free-text triggers", flush=True)

    cid = turn["conversation_id"]
    normal = wait(send("MIXED-FORGE require fresh", conversation_id=cid, mixed_helpers=None), "verified")
    assert normal.get("mixed_helpers") is None and not normal["context_stats"]["resumed"]
    again = wait(send("require resume", conversation_id=cid, mixed_helpers=None), "verified")
    assert again["context_stats"]["resumed"]
    for _ in range(2):
        result = calls(send("MIXED-CALL require fresh", [medium], conversation_id=cid))
        assert len(result) == 1 and result[0]["provider"] == "claude" and result[0]["input_tokens"] == 23
        assert result[0]["output_tokens"] == 11 and "unavailable" in result[0]["reason"]
    print("✓ Fresh context in both directions, ordinary session resume, private advice from either CLI", flush=True)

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
    assert [c["status"] for c in calls(send("MIXED-HEAVY"))] == ["complete", "held"]
    assert [c["status"] for c in calls(send("MIXED-FAIL"))] == ["failed", "failed"]
    print("✓ Live 90% reserve, unknown fallback permissions, token stop and private provider failures", flush=True)

    detached = wait(send("MIXED-CALL queue background"), "verified")
    assert len(detached["jobs"]) == 1 and detached["job_wake"] == "off"
    assert detached["mixed_helpers"]["calls"][0]["status"] == "complete"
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
    assert not sql(f"SELECT id FROM runs WHERE job_parent='{detached['id']}'")
    print("✓ Lead jobs without wake and six consultations across Live drive, review and both repairs", flush=True)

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
                assert all(x in preview for x in (b"mini", b"sonnet", b"fallback", b"500,000"))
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
