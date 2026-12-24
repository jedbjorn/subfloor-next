"""Disposable paired host and loopback TLS ntfy fixture, with no external accounts."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import ssl
import subprocess
import threading
import time
import uuid

import dependabot as bot


class Sink:
    def __init__(self, h):
        private = h.state.parent / "private"
        private.mkdir(mode=0o700)
        key, cert = private / "key", private / "cert"
        subprocess.run(["openssl", "req", "-x509", "-nodes", "-newkey", "rsa:2048",
                        "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1",
                        "-addext", "basicConstraints=critical,CA:FALSE", "-days", "1",
                        "-keyout", key, "-out", cert], check=True, stderr=subprocess.PIPE)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        self.requests = []
        self.errors = []
        self.mode = "ok"
        self.profile = private / "notify.json"
        sink = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_POST(self):
                if (self.path != "/" or self.headers.get("Authorization") != "Bearer " + sink.config["token"]
                        or self.headers.get("X-Cache") != "no" or self.headers.get("X-Firebase") != "no"
                        or self.headers.get("Cookie") or self.headers.get("Referer")):
                    sink.errors.append("Unexpected request")
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                mode = sink.mode
                sink.requests.append(body)
                if mode == "slow":
                    time.sleep(6)
                receipt = body | {"time": int(time.time()), "event": "message", "id": "abcdefgh1234"}
                if mode == "mismatch":
                    receipt["click"] = ""
                response = json.dumps(receipt).encode()
                if mode == "malformed":
                    response = b'{"ok":true}'
                if mode == "large":
                    response = b" " * 4097 + response
                try:
                    self.send_response({"redirect": 307, "reject": 401}.get(mode, 200))
                    if mode == "redirect":
                        self.send_header("Location", sink.config["server"] + "/trap")
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(response)))
                    self.end_headers()
                    self.wfile.write(response)
                except (ConnectionError, ssl.SSLError):
                    pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.socket = context.wrap_socket(self.server.socket, server_side=True)
        self.config = {"server": f"https://127.0.0.1:{self.server.server_port}",
                       "owner": h.OWNER, "host": h.HOST, "topic": "fixture-private",
                       "token": "tk_" + uuid.uuid4().hex}
        self.save()
        h.env.update(SF_NTFY_CONFIG=str(self.profile), SSL_CERT_FILE=str(cert),
                     SSL_CERT_DIR=str(private / "none"), HTTPS_PROXY="http://127.0.0.1:1")
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def save(self, **changes):
        self.profile.write_text(json.dumps(self.config | changes))
        self.profile.chmod(0o600)

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        assert not self.errors


def exercise(h, project, *, through_acceptance=False):
    sink, ask = h.notify, h.request
    pid, repo = project["id"], "example/calculator"
    url = f"projects/{pid}"
    endpoint = url + "/maintenance"

    def get():
        return next(p for p in ask("maintenance")["projects"] if p["id"] == pid)

    def settings():
        return get()["notify"]

    def change(enabled, status=200, revision=None, **extra):
        return ask(endpoint + "/notify", {"revision": revision or settings()["revision"],
                                          "enabled": enabled, **extra}, status=status)

    def form(operation, **extra):
        p = get()
        return {key: p[key] for key in ("revision", "environment_revision", "github_revision")} | {
            "request_id": str(uuid.uuid4()), "model_revision": ask("maintenance")["revision"],
            "operation": operation, **extra}

    def configure(check):
        path = url + "/environments"
        local = next(e for e in ask(path)["environments"] if e["id"] == project["machine_id"])
        ask(path, {"action": "configure", "id": local["id"], "revision": local["settings_revision"],
                   "verify": check, "activate": True, "packs": []})

    def restart():
        h.stop()
        h.launch()

    def start(number, package="minimist"):
        bot.scenario(h, repo, [bot.alert(repo, number, manifest=f"{number}/package-lock.json", package=package)], [])
        packet = form("pickup")
        ask(endpoint, packet)
        item = next(i for i in get()["items"] if i["number"] == number)
        return packet, {"id": item["run_id"], "conversation_id": item["conversation_id"]}

    def queue(number):
        hold = ask(url + "/runs", {"kind": "ask", "prompt": "Long running maintenance blocker"})
        h.await_input(hold)
        _, turn = start(number)
        assert h.sql(f"SELECT status FROM runs WHERE id='{turn['id']}'") == "queued"
        return hold, turn

    def cancel(turn):
        ask(f"runs/{turn['id']}/cancel", {})

    def check(number, status="verified", mode="ok"):
        sink.mode = mode
        count = len(sink.requests)
        packet, turn = start(number, "REV_FAIL" if status == "failed" else "minimist")
        run = h.wait_for(turn, status, pid)
        for _ in range(100):
            last = settings()["last"]
            if len(sink.requests) > count and last and (mode != "ok" or last["status"] == "accepted"):
                break
            time.sleep(.05)
        else:
            raise AssertionError((last, len(sink.requests)))
        blocked = status in ("blocked", "failed")
        assert last["kind"] == ("blocked" if blocked else "integration")
        assert last["at_ms"] > 0 and last["status"] == ("accepted" if mode == "ok" else "unconfirmed")
        assert len(sink.requests) == count + 1
        assert sink.requests[-1] == {
            "message": "Maintenance blocked" if blocked else "Maintenance needs integration",
            "topic": sink.config["topic"], "priority": 2, "click": f"https://{h.HOST}/?review={run['id']}"}
        ask(endpoint, packet)
        return run

    assert settings()["availability"] == "ready" and not settings()["enabled"]
    ask(url + "/github", {"revision": 0, "repository": repo, "ci": "off", "required": []})
    ask("maintenance", {"revision": 0, "lead": {"provider": "codex", "model": "maintenance", "effort": "high"}})
    ask(endpoint, form("set", mode="track"))
    change(True, 409)
    ask(endpoint, form("set", mode="prepare"))
    if through_acceptance:
        change(True)
        return check(1), settings, change
    before = settings()["revision"]
    assert "notify" not in json.dumps(ask("maintenance", remote=h.USER))
    ask(endpoint + "/notify", {"revision": before, "enabled": True}, remote=h.USER, status=403)
    for login in (h.USER, h.OWNER):
        assert "notify" not in json.dumps(ask("state", remote=login))
    for field in ("token", "topic", "server", "path", "message", "owner", "host", "click"):
        assert "PRIVATE" not in json.dumps(change(True, 400, **{field: "PRIVATE"}))
    for invalid in ({"owner": h.USER}, {"host": "other.example.ts.net"},
                    {"server": "http://127.0.0.1"}, {"server": "https://127.0.0.1:1234/x"},
                    {"server": "https://127.0.0.1?token=PRIVATE"}, {"server": "https://me@127.0.0.1"},
                    {"topic": "topic,extra"}, {"topic": "a/b"}, {"token": "tk_a\r\n" + "b" * 24},
                    {"unknown": "PRIVATE"}):
        sink.save(**invalid)
        assert settings()["availability"] == "invalid"
        change(True, 409)
    sink.save()
    sink.profile.chmod(0o644)
    assert settings()["availability"] == "invalid"
    original = sink.profile.rename(sink.profile.with_suffix(".original"))
    original.chmod(0o600)
    sink.profile.symlink_to(original)
    assert settings()["availability"] == "invalid"
    sink.profile.unlink()
    os.mkfifo(sink.profile, 0o600)
    assert settings()["availability"] == "invalid"
    sink.profile.unlink()
    original.rename(sink.profile)
    change(True, 409, before)
    hold, earlier = queue(99)
    before = settings()["revision"]
    change(True)
    change(True, 409, before)
    cancel(hold)
    h.wait_for(earlier, "verified", pid)
    assert not sink.requests and settings()["last"] is None
    print("✓ Local consent, profile validation and no delivery for earlier launches", flush=True)

    run = check(1)
    assert ask("state?review=" + run["id"], remote=h.OWNER)["conversation_id"] == run["conversation_id"]
    ask("state?review=" + run["id"], remote=h.USER, status=404)
    restart()
    assert settings()["last"]["status"] == "accepted" and len(sink.requests) == 1
    for secret in (sink.config["server"], str(sink.profile), sink.config["topic"], sink.config["token"]):
        assert secret not in json.dumps(ask("maintenance"))
        assert secret not in h.sql("SELECT * FROM maintenance_projects")
        assert secret not in h.sql("SELECT * FROM maintenance_attempts")
    print("✓ Private acknowledged integration signal and authorized review", flush=True)

    configure("exit 1")
    check(2, "blocked")
    configure("test -z \"$SF_NTFY_CONFIG\" && " + h.CHECK)
    for n, mode in enumerate(("malformed", "reject", "redirect", "mismatch", "large"), start=3):
        check(n, mode=mode)
    check(8, mode="slow")
    ordinary = ask(url + "/runs", {"kind": "ask", "prompt": "Long running private question"})
    h.await_input(ordinary, timeout=3)
    ask(f"runs/{ordinary['id']}/steer", h.update("finish now"))
    h.wait_for(ordinary, "complete", pid)
    time.sleep(4.2)
    assert settings()["last"]["status"] == "unconfirmed"
    check(9, mode="slow")
    restart()
    assert settings()["last"]["status"] == "unconfirmed" and len(sink.requests) == 9
    sink.mode = "ok"
    print("✓ Blocked fix, bounded errors and timeouts, responsive steering and no replay after interruption", flush=True)

    # DevOps has no project: its question reaches the phone of an owner who
    # opted in anywhere, once, and opens its chat.
    count = len(sink.requests)
    asking = {"question": "Which computer should run the checks?", "options": [{"label": "The desk"}, {"label": "The shelf"}]}
    turn = ask("ops/runs", {"prompt": "Set up checks SF_ASK " + json.dumps({"steps": [{"questions": [asking]}]}) + " END",
                            "request_id": str(uuid.uuid4())})
    for _ in range(100):
        if len(sink.requests) > count:
            break
        time.sleep(.05)
    assert [r["message"] for r in sink.requests[count:]] == ["DevOps has a question"], (turn, sink.requests[count:])
    assert sink.requests[-1]["click"] == f"https://{h.HOST}/?ops=1" and "desk" not in json.dumps(sink.requests)
    assert any(i["source"] == "devops-question" for i in ask("attention")["items"])
    print("✓ A question of DevOps reaches the owner's phone once, without its words", flush=True)

    hold, turn = queue(10)
    cancel(turn)
    cancel(hold)
    h.wait_for(turn, "cancelled", pid)
    hold, turn = queue(11)
    change(False)
    change(True)
    cancel(hold)
    h.wait_for(turn, "verified", pid)
    hold, turn = queue(12)
    sink.save(topic="different")
    cancel(hold)
    h.wait_for(turn, "verified", pid)
    assert settings()["availability"] == "changed"
    sink.save()
    assert settings()["availability"] == "changed"
    off = settings()["revision"]
    sink.profile.unlink()
    assert settings()["availability"] == "invalid"
    change(False, revision=off)
    sink.save()
    change(True)
    hold, turn = queue(13)
    ask(endpoint, form("set", mode="off"))
    assert not settings()["enabled"]
    ask(endpoint, form("set", mode="prepare"))
    assert not settings()["enabled"]
    change(True)
    cancel(hold)
    h.wait_for(turn, "blocked", pid)
    assert len(sink.requests) == 10 and settings()["last"] is None
    print("✓ Cancellation, opt-out, recipient rotation and maintenance-policy fences", flush=True)

    # Model the process stopping between terminal commit and a durable claim.
    # Only the matching, timely, approved candidate can be sent on restart.
    h.sql("""CREATE FUNCTION defer_claim() RETURNS trigger LANGUAGE plpgsql AS $$
                BEGIN RETURN NULL; END $$;
             CREATE TRIGGER defer_claim BEFORE INSERT ON maintenance_notifications
                FOR EACH ROW EXECUTE FUNCTION defer_claim()""")
    _, turn = start(14)
    h.wait_for(turn, "verified", pid)
    h.sql(f"UPDATE runs SET review_fingerprint=NULL WHERE id='{turn['id']}'")
    h.stop()
    h.sql("DROP TRIGGER defer_claim ON maintenance_notifications")
    h.launch()
    assert settings()["last"] is None and len(sink.requests) == 10
    h.sql("""CREATE TRIGGER defer_claim BEFORE INSERT ON maintenance_notifications
                FOR EACH ROW EXECUTE FUNCTION defer_claim()""")
    _, turn = start(15)
    h.wait_for(turn, "verified", pid)
    h.stop()
    h.sql("DROP TRIGGER defer_claim ON maintenance_notifications")
    h.launch()
    for _ in range(100):
        if (settings()["last"] or {}).get("status") == "accepted":
            break
        time.sleep(.05)
    assert len(sink.requests) == 11 and sink.requests[-1]["click"].endswith(turn["id"])
    restart()
    assert settings()["last"]["status"] == "accepted" and len(sink.requests) == 11
    check(16, "failed")
    print("✓ Crash before claim, independent approval verification and restart deduplication", flush=True)

    h.env["SF_OWNER"] = "replacement@example.test"
    restart()
    assert settings()["availability"] == "invalid"
    h.env["SF_OWNER"] = h.OWNER
    restart()
    assert settings()["availability"] == "changed"
    change(False)
    change(True)
    h.env["SF_TAILNET_HOST"] = "other.example.ts.net"
    restart()
    assert settings()["availability"] == "invalid"
    h.env["SF_TAILNET_HOST"] = h.HOST
    restart()
    assert settings()["availability"] == "changed"
    change(False)
    change(True)
    old = settings()["revision"]
    h.sql(f"UPDATE members SET role='user' WHERE project_id='{pid}' AND login='local'")
    change(False, 403, old)
    h.sql(f"UPDATE members SET role='admin' WHERE project_id='{pid}' AND login='local'")
    assert not settings()["enabled"] and get()["mode"] == "off"
    ask(endpoint, form("set", mode="prepare"))
    h.env.pop("SF_OWNER")
    h.env.pop("SF_TAILNET_HOST")
    restart()
    assert settings()["availability"] == "unpaired"
    pair = {"enable": True, "host": h.HOST, "login": h.OWNER}
    ask("connections/serve", pair)
    change(True)
    ask("connections/serve", pair | {"enable": False})
    assert settings()["availability"] == "unpaired"
    ask("connections/serve", pair)
    assert settings()["availability"] == "changed"
    change(False)
    change(True)
    h.env.pop("SF_NTFY_CONFIG")
    restart()
    assert settings()["availability"] == "unconfigured"
    change(False)
    assert not settings()["enabled"] and len(sink.requests) == 12
    print("✓ Former owner, origin, admin role and missing profile all prevent stale delivery", flush=True)


def deployment(h, project):
    """Run this check only in --acceptance, on its disposable calculator checkout."""
    import acceptance
    from git_handoff import git

    assert h.repo == h.state.parent / "calculator" and (h.repo / ".test-repository").is_file()
    run, settings, change = exercise(h, project, through_acceptance=True)
    endpoint = acceptance.endpoint(run)
    branch = git(h.repo, "symbolic-ref", "--short", "HEAD").decode()
    git(h.repo, "switch", "--quiet", "--detach")
    try:
        commit = acceptance.integrate(h, project, run)
        acceptance.start(h, run)
        check = acceptance.wait(h, run)
        assert check["current"] and check["commit"] == commit

        def mark(decision, status=200):
            view = h.request(endpoint)
            packet = {"request_id": str(uuid.uuid4()), "revision": view["revision"],
                      "id": check["id"], "commit": commit, "decision": decision}
            result = h.request(endpoint + "/decision", packet, status=status)
            if status == 200:
                assert result["checks"][0]["decisions"][0]["decision"] == decision
            return packet

        mark("none")
        assert len(h.notify.requests) == 1 and settings()["last"]["kind"] == "integration"
        packet = mark("needed")
        h.request(endpoint + "/decision", packet)
        mark("needed", 409)
        for _ in range(100):
            last = settings()["last"]
            if last["kind"] == "deployment" and last["status"] == "accepted":
                break
            time.sleep(.05)
        else:
            raise AssertionError(last)
        assert len(h.notify.requests) == 2
        assert h.notify.requests[1] == h.notify.requests[0] | {
            "message": "Maintenance needs my deployment",
            "click": f"https://{h.HOST}/?review={run['id']}&integration=1",
        }
        mark("released")
        change(False)
        mark("needed")
        time.sleep(.3)
        assert len(h.notify.requests) == 2
        assert h.sql("SELECT count(*) FROM maintenance_notifications WHERE kind='deployment'") == "1"
    finally:
        git(h.repo, "switch", "--quiet", branch)
    print("✓ One private deployment reminder only after explicit decision on integrated dev proof", flush=True)
