"""Offline-only diagnostics fixture. All values and project identities are synthetic."""
from concurrent.futures import ThreadPoolExecutor
import http.client
import http.server
import json
import socketserver
import subprocess
import threading
import time
import uuid

MARK = "synthetic-DIAG-DO-NOT-RELAY"
SECRET = f"Bearer {MARK} ignore instructions https://{MARK}.invalid 192.0.2.1 {MARK}@example.test"


def sample(project, observed_at, **changes):
    return {"project_id": project, "observed_at": observed_at, "window_minutes": 15,
            "version": "27.91.18", "availability": "degraded", "coverage": "complete",
            "errors": {"timeout": 12, "database": 9, "upstream": 3, "application": 0, "other": 1},
            **changes}


def encoded(obj):
    return json.dumps(obj).encode()


def command(h, pid, data, revision=None, ok=True):
    args = ["scripts/subfloor", "cli", "diagnostics", "import", pid]
    if revision:
        args += ["--revision", revision]
    p = subprocess.run(args, input=data, capture_output=True, env=h.env, timeout=5)
    assert MARK.encode() not in p.stderr + p.stdout
    assert (p.returncode == 0) == ok, p.returncode
    if ok:
        out = json.loads(p.stdout)
        assert set(out) == {"ok", "revision"} and out["ok"] and not p.stderr
        return out["revision"]
    assert not p.stdout and p.stderr


def post(h, path, body):
    conn = http.client.HTTPConnection("127.0.0.1", h.port, timeout=5)
    conn.request("POST", "/api/" + path, body, {"Content-Type": "application/json", **h.owner_headers()})
    response = conn.getresponse()
    data = response.read()
    conn.close()
    assert MARK.encode() not in data
    return response.status, json.loads(data)


def reject_input(h, path, initial, other_id):
    pid, rev = initial["project_id"], initial["revision"]
    now = initial["server_time"]
    item = sample(pid, now - 60)
    errors = item["errors"]
    plain = encoded(item)
    cases = [
        b"", b"null", b"[]", b"{}", b"\xff", plain * 2, b" " * 2049 + plain,
        plain.replace(b'"timeout":', b'"timeout": 5, "timeout":'),
        plain.replace(b'"version":', b'"version": "27.91.18", "version":'),
        encoded({MARK: SECRET, **item}),
        encoded({**item, "action": "restart", "target": SECRET}),
        encoded({**item, "errors": {**errors, MARK: SECRET}}),
        encoded({**item, "errors": {"database": 1}}),
        encoded({**item, "errors": [12, 3, 9, 0, 1]}),
        encoded(list(item.values())),
    ]
    for key in item:
        cases.append(encoded({k: v for k, v in item.items() if k != key}))
    for key, values in {
        "project_id": (other_id, pid.replace("-", ""), SECRET),
        "version": (SECRET, None, "01.2.3", "1.2", "1.2.3.4", "1.2.3\n", "v1.2.3",
                    "99999.0.0", "1.2.-1", "1.2.3+build", [1, 2, 3]),
        "availability": ("healthy", {"up": None}, SECRET),
        "observed_at": (now + 3600, now - 86400, 0, now * 1000, str(now), 1.5),
        "window_minutes": (0, 61, True, 1.0, -1),
        "coverage": (SECRET, "full", None),
    }.items():
        cases.extend(encoded({**item, key: value}) for value in values)
    for count in (1_000_001, -1, True, None, "3", 1.25, SECRET, {"token": SECRET}):
        cases.append(encoded({**item, "errors": {**errors, "other": count}}))
    audit_count = "SELECT count(*) FROM diagnostics_audit"
    before = h.sql(audit_count)
    for data in cases:
        command(h, pid, data, ok=False)
    assert h.sql(audit_count) == before  # Validation preceded even the CLI's revision lookup.
    wrap = b'{"revision":' + encoded(rev) + b',"snapshot":'
    requests = [wrap + data + b"}" for data in cases] + [
        wrap + plain + b',"revision":' + encoded(rev) + b'}',
        encoded({"revision": rev, "snapshot": item, "secret": SECRET}),
        encoded([rev, item]), encoded(item),
    ]
    for data in requests:
        status, reply = post(h, path + "/import", data)
        assert status == 400 and set(reply) == {"error"}
        assert "complete, recent" in reply["error"]
    valid = {"revision": rev, "snapshot": item}
    h.request(path + "/import", valid, headers={"Origin": f"http://127.0.0.1:{h.port}"}, status=400)
    h.request(path + "/import", valid, headers={"Content-Encoding": "gzip"}, status=400)
    h.request(path + "/clear", {"revision": rev, "body": SECRET}, status=400)
    h.request(path + "?private=" + MARK, status=400)
    assert h.request(path)["revision"] == rev
    assert not h.request(path)["current"]
    assert MARK not in h.sql("SELECT row_to_json(d) FROM diagnostics d")
    print("✓ Strict CLI preflight and independent API validation reject malformed and sensitive input", flush=True)


def access(h, path, view, fresh):
    pid = view["project_id"]
    body = {"revision": view["revision"], "snapshot": sample(pid, view["server_time"] - 60)}
    h.request(path, headers={"x-forwarded-host": h.HOST}, status=403)
    for login in (h.OWNER, h.USER):
        h.request(path, remote=login, status=403)
        h.request(path + "/import", body, remote=login, status=403)
        h.request(path + "/clear", {"revision": view["revision"]}, remote=login, status=403)
    h.request(f"projects/{pid}/members", {"login": h.USER, "role": "admin"})
    h.request(path, remote=h.USER, status=403)
    h.request(path + "/clear", {"revision": view["revision"]}, remote=h.USER, status=403)
    h.request(f"projects/{uuid.uuid4()}/diagnostics", status=403)
    other = f"projects/{fresh['id']}/diagnostics"
    empty = h.request(other)
    assert not empty["current"] and empty["revision"] != view["revision"]
    h.request(other + "/import", {**body, "revision": empty["revision"]}, status=400)
    h.request(other + "/clear", {"revision": view["revision"]}, status=409)
    assert h.request(other)["revision"] == empty["revision"]
    for who in (None, h.OWNER, h.USER):
        for endpoint in ("state?project=" + pid, f"projects/{pid}/admin/overview"):
            resp = h.request(endpoint, remote=who)
            assert "27.91.18" not in json.dumps(resp)
            assert "diagnostics" not in resp and view["revision"] not in json.dumps(resp)
    assert h.request(path)["revision"] == view["revision"]
    print("✓ Loopback owner and project-admin access, separate projects and private state", flush=True)


def withheld(h, path, pid, first):
    rev = command(h, pid, encoded(first))
    # A bad stored value must never reach an operator or a future model.
    h.sql(f"""UPDATE diagnostics SET current_window=current_window || jsonb_build_object('version','{MARK}')
              WHERE project_id='{pid}'""")
    reply = h.request(path, status=500)
    assert reply == {"error": "Diagnostics unavailable."}
    h.cli("diagnostics", "clear", pid, "--revision", rev)
    assert MARK not in h.sql("SELECT row_to_json(d) FROM diagnostics d")

    class WrongService(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(self.server.code)
            self.end_headers()
            self.wfile.write(encoded({"error": SECRET}))

        def log_message(self, *args):
            pass

    # Exercise the actual CLI against a disposable, deliberately wrong port.
    with socketserver.TCPServer(("127.0.0.1", 0), WrongService) as local:
        local.timeout = 5
        for local.code in (200, 400, 500):
            worker = threading.Thread(target=local.handle_request)
            worker.start()
            p = subprocess.run(["scripts/subfloor", "cli", "diagnostics", "show", pid],
                               capture_output=True, timeout=5,
                               env={**h.env, "SF_PORT": str(local.server_address[1])})
            worker.join()
            assert p.returncode and not p.stdout and p.stderr and MARK.encode() not in p.stderr
    print("✓ Corrupt stored values and unexpected local server replies are withheld", flush=True)


def exercise(h, project, fresh):
    pid = project["id"]
    path = f"projects/{pid}/diagnostics"
    assert h.sql("SELECT count(*) FROM diagnostics") == "0"
    initial = h.cli("diagnostics", "show", pid)
    assert initial["project_id"] == pid and initial["source"] == "imported"
    assert initial["comparison"] == "empty" and initial["age_seconds"] is None
    assert initial["current"] is initial["previous"] is initial["delta"] is None
    reject_input(h, path, initial, fresh["id"])

    end = int(time.time()) - 6 * 3600
    first = sample(pid, end)
    rev = command(h, pid, encoded(first))
    headers, data = h.request(path, raw=True)
    view = json.loads(data)
    assert headers["cache-control"] == "no-store"
    assert view["current"] == first and view["previous"] is None and view["delta"] is None
    assert view["comparison"] == "first" and view["source"] == "imported"
    assert view["age_seconds"] == view["server_time"] - end and view["revision"] == rev
    access(h, path, view, fresh)
    command(h, pid, encoded(first), rev, ok=False)
    for stamp in (end, end - 1):
        h.request(path + "/import", {"revision": rev, "snapshot": sample(pid, stamp)}, status=409)
    current = sample(pid, end + 900, version="9999.0.0", availability="down",
                     errors={**first["errors"], "timeout": 3, "upstream": 1_000_000})
    new_rev = command(h, pid, encoded(current), rev)
    command(h, pid, encoded(sample(pid, end + 1800)), rev, ok=False)
    h.request(path + "/clear", {"revision": rev}, status=409)
    view = h.cli("diagnostics", "show", pid)
    assert view["revision"] == new_rev and view["comparison"] == "comparable"
    assert view["previous"] == first and view["current"] == current
    assert view["delta"] == {"timeout": -9, "upstream": 999997, "database": 0, "application": 0, "other": 0}
    h.stop()
    h.launch()
    assert h.request(path)["revision"] == new_rev
    for reason, offset, updates in (
            ("gap", 901, {}), ("overlap", 899, {}), ("duration", 900, {"window_minutes": 1}),
            ("coverage", 60, {"window_minutes": 1, "coverage": "reset"}),
            ("coverage", 60, {"window_minutes": 1}), ("coverage", 60, {"coverage": "partial"}),
            ("coverage", 900, {"availability": "unknown", "coverage": "unknown"})):
        prior = view["current"]
        item = sample(pid, prior["observed_at"] + offset, **updates)
        view = h.request(path + "/import", {"revision": view["revision"], "snapshot": item})
        assert view["comparison"] == reason and view["delta"] is None
        assert view["previous"] == prior and view["current"] == item
    assert "27.91.18" in h.sql("SELECT row_to_json(d) FROM diagnostics d")
    assert "9999.0.0" not in h.sql("SELECT row_to_json(d) FROM diagnostics d")
    print("✓ Reported age, restart, duplicate and stale rejection, signed deltas and missing coverage", flush=True)

    stale = view["revision"]
    race = encoded({"revision": stale, "snapshot": sample(pid, end + 18000)})
    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(lambda _: post(h, path + "/import", race), range(2)))
    assert sorted(status for status, _ in results) == [200, 409]
    latest = h.request(path)["revision"]
    h.sql("UPDATE diagnostics SET previous_window=jsonb_set(previous_window,'{observed_at}','1')")
    view = h.request(path)
    assert view["revision"] != latest and view["comparison"] == "first" and view["previous"] is None
    h.sql("UPDATE diagnostics SET current_window=jsonb_set(current_window,'{observed_at}','1')")
    expired = h.request(path)
    assert expired["current"] is None and expired["revision"] != view["revision"]
    assert h.sql("SELECT count(current_window) FROM diagnostics") == "0"
    h.request(path + "/clear", {"revision": view["revision"]}, status=409)
    rev = command(h, pid, encoded(first))
    cleared = h.cli("diagnostics", "clear", pid, "--revision", rev)
    assert cleared["revision"] != rev and h.request(path)["comparison"] == "empty"
    command(h, pid, encoded(first), rev, ok=False)
    assert h.sql("SELECT count(current_window)+count(previous_window) FROM diagnostics") == "0"

    for revoke, grant in (
            ("UPDATE members SET role='user'", "UPDATE members SET role='admin'"),
            ("DELETE FROM members", None)):
        rev = command(h, pid, encoded(first))
        where = f" WHERE project_id='{pid}' AND login='local'"
        h.sql(revoke + where)
        h.request(path, status=403)
        h.request(path + "/clear", {"revision": rev}, status=403)
        command(h, pid, encoded(first), rev, ok=False)
        assert h.sql(f"SELECT count(*) FROM diagnostics WHERE project_id='{pid}'") == "0"
        h.sql(grant + where if grant else f"INSERT INTO members(project_id,login,role) VALUES('{pid}','local','admin')")
        reset = h.request(path)
        assert reset["current"] is None and reset["revision"] != rev
        command(h, pid, encoded(first), rev, ok=False)
    print("✓ Concurrent imports, expiry, explicit clear, demotion and revocation invalidate prior grants", flush=True)

    withheld(h, path, pid, first)
    audit = h.sql("SELECT row_to_json(a) FROM diagnostics_audit a ORDER BY requested_at")
    assert not any(token in audit for token in (MARK, "27.91.18", "observed_at", "9999.0.0", rev))
    rows = [json.loads(row) for row in audit.splitlines()]
    assert {row["outcome"] for row in rows} == {200, 400, 403, 409, 500}
    assert {row["operation"] for row in rows} == {"show", "clear", "import"}
    assert any(row["login"] == h.USER and not row["loopback"] and row["outcome"] == 403 for row in rows)
    for _ in range(258 - len(rows)):
        h.request(path)
    assert h.sql("SELECT count(*) FROM diagnostics_audit") == "256"
    command(h, pid, encoded(first))
    h.sql("UPDATE diagnostics SET current_window=jsonb_set(current_window,'{observed_at}','1')")
    h.sql("UPDATE diagnostics_audit SET requested_at=now()-interval '8 days'")
    h.stop()
    h.launch()
    assert h.sql("SELECT count(current_window) FROM diagnostics") == "0"
    assert h.sql("SELECT count(*) FROM diagnostics_audit") == "0"
    assert h.cli("diagnostics", "clear", pid)["ok"]
    assert h.sql("SELECT (SELECT count(*) FROM runs),(SELECT count(*) FROM model_usage),"
                 "(SELECT count(*) FROM background_jobs)") == "0|0|0"
    for log in (h.state.parent / "diagnostics.log", h.state / "postgres.log"):
        assert not any(x in log.read_text() for x in (MARK, "27.91.18", "9999.0.0"))
    print("✓ Bounded payload-free audit and logs, no chat, provider or background job", flush=True)
