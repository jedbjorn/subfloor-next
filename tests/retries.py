"""Assignment receipts on integration.py's disposable host and fixture providers."""
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, HTTPServer
from threading import Barrier
import json
import re
import subprocess
import time
import uuid


def exercise(h, project, other, browser_port):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    request(url, {**project, "mode": "small"})
    def key():
        return str(uuid.uuid4())

    def concurrent(body):
        barrier = Barrier(4)

        def submit(_):
            barrier.wait(timeout=5)
            return request(runs, body)

        with ThreadPoolExecutor(max_workers=4) as pool:
            results = list(pool.map(submit, range(4)))
        assert all(r == results[0] for r in results), results
        return results[0]

    first = {"request_id": key(), "kind": "ask", "prompt": "Long running receipt test"}
    request(runs, {**first, "live_drive": True}, status=400)
    original = concurrent(first)
    cid = original["conversation_id"]
    assert h.await_input(original)["request_id"] == first["request_id"]
    assert request(runs, dict(reversed(list(first.items()))), remote=h.OWNER) == original
    assert sql("SELECT count(*) FROM runs WHERE prompt='Long running receipt test'") == "1"
    # Keep the legacy opt-in in the hash so old receipts still compare exactly.
    for edit in ({"prompt": "changed"}, {"kind": "build"}, {"role": "PLN"}, {"feature_id": key()},
                 {"expected_plan_revision": -1}, {"expected_environment_revision": -1},
                 {"conversation_id": cid}, {"selection": {"workload": "big"}}, {"wake_on_jobs": True}):
        request(runs, {**first, **edit}, status=409)

    legacy = {"kind": "ask", "prompt": "Legacy unkeyed request"}
    one, two = request(runs, legacy), request(runs, legacy)
    assert one["id"] != two["id"] and one["conversation_id"] != two["conversation_id"]
    for item in (one, two):
        request("runs/" + item["id"] + "/cancel", {})

    # Keep the worker occupied while testing isolated keys and membership loss.
    guest = "retry@example.test"
    invite = {"login": guest, "role": "user"}
    request(url + "/members", invite)
    invitation, = request("state", remote=guest)["invitations"]
    request("invitations/" + invitation["id"], {"action": "join"}, remote=guest)
    personal = request(runs, first, remote=guest)
    separate = request(f"projects/{other}/runs", first)
    assert len({r["id"] for r in (original, personal, separate)}) == 3
    assert request(runs, first, remote=guest) == personal
    request(url + "/members", {**invite, "role": "remove"})
    request(url + "/members", invite)
    request(runs, first, remote=guest, status=404)
    request(url + "/members", {**invite, "role": "remove"})
    for item in (separate, original):
        request("runs/" + item["id"] + "/cancel", {})
    wait(original, "cancelled")
    assert request(runs, first) == original

    next_turn = {**first, "request_id": key(), "conversation_id": cid, "prompt": "Long running continuation"}
    followup = concurrent(next_turn)
    h.await_input(followup)
    assert request(runs, next_turn) == followup
    request(runs, {**next_turn, "request_id": key()}, status=409)
    request("runs/" + followup["id"] + "/cancel", {})
    wait(followup, "cancelled")
    assert request(runs, next_turn) == followup
    assert sql(f"SELECT count(*) FROM runs WHERE conversation_id='{cid}'") == "2"
    print("✓ Concurrent new and existing chat receipts, active duplicate, conflicting payload, scope and revoked membership", flush=True)

    team = next(p for p in request("state")["projects"] if p["id"] == pid)
    lead = {"provider": "codex", "model": None, "effort": None}
    sprint = {"request_id": key(), "kind": "sprint", "prompt": "Retry receipt for the addition fix",
              "selection": {"workload": "big", "expected": lead}, "reviewer": {"workload": "big"},
              "expected_environment_revision": team["environment_revision"],
              "expected_plan_revision": team["plan_revision"]}
    reviewed = concurrent(sprint)
    assert wait(reviewed, "verified")["delivery"]["stage"] == "approved"
    request(url + "/presets", {"role": "DEV", "workload": "big", "provider": "codex", "model": "updated"})
    assert request(runs, sprint) == reviewed
    request(runs, {**sprint, "request_id": key()}, status=409)
    request(url + "/presets", {"role": "DEV", "workload": "big", "provider": "codex"})
    request(url + "/features", {"title": "Changed sprint plan", "status": "next"})
    assert request(runs, sprint) == reviewed
    request(runs, {**sprint, "request_id": key()}, status=409)
    request(runs, {**sprint, "reviewer": None}, status=409)
    assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{reviewed['id']}'") == "2"
    assert sql("SELECT count(*) FROM runs WHERE prompt='Retry receipt for the addition fix'") == "1"
    print("✓ Reviewed sprint receipts survive completion, preset replacement and a newer plan", flush=True)

    cli_retries(h, pid)
    if browser_port:
        subprocess.run(["node", "tests/browser.mjs", str(browser_port), "--retries", pid], check=True)


def cli_retries(h, pid):
    """Exercise the packaged CLI entry point against the same disposable host."""
    import drive
    url = f"projects/{pid}"

    def invoke(args, *, port=h.port, code=0):
        result = subprocess.run(["scripts/subfloor", "cli", "--port", str(port), *args],
                                env=h.env, text=True, capture_output=True, timeout=15)
        assert result.returncode == code, (result.stderr, result.stdout)
        if code:
            assert not result.stdout
        return result

    class DropResponse(BaseHTTPRequestHandler):
        def do_POST(self):
            assert self.path == "/api/" + url + "/runs"
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            self.server.receipt = h.request(url + "/runs", body)
            self.server.key = body["request_id"]
            # The host committed. Close the caller's connection without replying.
            self.close_connection = True

    def lost(args):
        with HTTPServer(("127.0.0.1", 0), DropResponse) as proxy, ThreadPoolExecutor(1) as pool:
            proxy.timeout = 5
            handled = pool.submit(proxy.handle_request)
            result = invoke(args, port=proxy.server_port, code=1)
            handled.result()
            key = re.search(r"--request-id ([0-9a-f-]{36})", result.stderr)[1]
            assert str(uuid.UUID(key)) == proxy.key
            return key, proxy.receipt

    def retry(args, key, *, conflict=False):
        result = invoke([*args, "--request-id", key], code=1 if conflict else 0)
        assert f"--request-id {key}" in result.stderr
        if conflict:
            assert "409 Conflict" in result.stderr
        else:
            return json.loads(result.stdout)

    admin = ["admin", pid, "Explain the saved check", "--workload", "quick"]
    invoke([*admin, "--request-id", "invalid"], code=2)
    key, original = lost(admin)
    assert retry(admin, key) == original
    assert h.wait_for(original, "complete")["request_id"] == key
    retry([*admin, "--model", "different"], key, conflict=True)

    cid = original["conversation_id"]
    follow = ["run", pid, "ask", "Explain the calculator", "--conversation", cid]
    key = str(uuid.uuid4())
    with ThreadPoolExecutor(2) as pool:
        first, second = pool.map(lambda _: retry(follow, key), range(2))
    assert first == second and h.wait_for(first, "complete")["workload"] == "quick"
    assert retry(follow, key) == first
    assert h.sql(f"SELECT count(*) FROM runs WHERE conversation_id='{cid}'") == "2"
    # Move the receipt to a page boundary and then beyond the current page.
    for turns in (49, 2):
        h.sql(f"""INSERT INTO runs (conversation_id,kind,prompt,status,dev,verify,workload)
                  SELECT '{cid}','ask','Later turn','complete','Local','','medium'
                  FROM generate_series(1,{turns})""")
        assert retry(follow, key) == first
    retry([*follow, "--workload", "medium"], key, conflict=True)
    print("✓ Lost Admin response, concurrent CLI continuation and replay across history pages", flush=True)

    def configure(script):
        endpoint = url + "/environments"
        local = next(e for e in h.request(endpoint)["environments"] if e["active"])
        h.request(endpoint, {"action": "configure", "id": local["id"], "revision": local["settings_revision"],
                             "verify": local["verify"], "packs": local["packs"], "live_drive": script, "activate": True})
        return local["live_drive"]

    args = ["run", pid, "sprint", "CLI retry with queue background", "--plan", "--live-drive",
            "--provider", "codex", "--review-provider", "claude", "--plan-provider", "codex", "--repairs", "1"]
    previous = configure(drive.HTTP)
    try:
        key, receipt = lost(args)
        assert retry(args, key) == receipt
        run = h.wait_for(receipt, "verified")
        assert run["delivery"]["stage"] == "concluded" and run["delivery"]["rounds"][0]["drive"]["passed"]
        job, = run["jobs"]
        until = time.monotonic() + 15
        while (result := h.request(f"jobs/{job['id']}"))["state"] in ("queued", "running"):
            assert time.monotonic() < until, result
            time.sleep(.1)
        assert result["state"] == "succeeded" and result["wake"] == "off" and not result["follow_up"], result
    finally:
        configure(previous)
    assert retry(args, key) == receipt
    for change in ([*args, "--plan-model", "other"], [*args, "--review-model", "other"],
                   [*args, "--max-units", "2"], [arg for arg in args if arg != "--live-drive"]):
        retry(change, key, conflict=True)
    rid = receipt["id"]
    assert h.sql("SELECT count(*) FROM runs WHERE prompt='CLI retry with queue background'") == "1"
    assert h.sql(f"SELECT count(*) FROM background_jobs WHERE source_run='{rid}'") == "1"
    assert h.sql(f"SELECT count(*) FROM delivery_documents WHERE run_id='{rid}'") == "1"
    assert h.sql(f"SELECT string_agg(step,',' ORDER BY recorded_at) FROM model_usage WHERE run_id='{rid}'") == "plan,lead,review,verification,conclusion"
    print("✓ Lost full sprint CLI response, one PLN/DEV/drive/REV handoff, one job, conflicting options rejected", flush=True)
