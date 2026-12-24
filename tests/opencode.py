"""Vault-backed OpenCode, manual selection and conversational ACP with only a fake child."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import socket
import subprocess
import threading
import time
import uuid


MODEL = "demo/office-8107"
SECOND = "demo/office-8108"
DEV = {"workload": "quick", "provider": "opencode", "model": MODEL}
CODEX = {"workload": "medium", "provider": "codex"}
# Made-up values. The key lives only in the vault; OpenCode gets a run token.
KEY = "demo-fixture-private"
ENTRY = "Demo OpenCode"
NO_KEY = "Add a key with its models in Settings → Vault to use OpenCode."


def file_exposure(h, launch):
    """A key in a file OpenCode read is a finding, beside the message that named it."""
    token = "ghp" + "_" + uuid.uuid4().hex + uuid.uuid4().hex[:12]
    run = h.wait_for(launch("TOOL_LEAK " + token), "complete")
    until = time.monotonic() + 15
    places = []
    while time.monotonic() < until and not any(p[0] == "file" for p in places):
        places = [(p["surface"], p["detail"], p["run"]) for f in h.request("exposure")["findings"] for p in f["places"]]
        time.sleep(.1)
    assert ("file", ".env", run["id"]) in places, places
    for f in h.request("exposure")["findings"]:
        h.request("exposure/" + f["id"] + "/handle", {})


def without_opencode(h):
    """This computer may have OpenCode on PATH: stand in for each such folder
    with links to everything else in it."""
    dirs = []
    for at, entry in enumerate(h.env["PATH"].split(":")):
        if (Path(entry) / "opencode").exists():
            links = h.state / f"path-{at}"
            links.mkdir(mode=0o700)
            for tool in os.scandir(entry):
                if tool.name != "opencode":
                    (links / tool.name).symlink_to(tool.path)
            entry = str(links)
        dirs.append(entry)
    h.env["PATH"] = ":".join(dirs)


def store(h):
    """Store the fixture key through the API once per database."""
    if not any(e["alias"] == "demo" for e in h.request("vault")["entries"]):
        h.request("vault/entries", {"name": ENTRY, "kind": "openai-compatible", "alias": "demo",
                                    "base_url": "http://127.0.0.1:12345/v1", "value": KEY,
                                    "models": ["office-8107", "office-8108"]})


def configure(h):
    """Install the fake ACP child for this disposable daemon; its vault entry
    is stored through the API after each start."""
    h.state.mkdir(mode=0o700, exist_ok=True)
    fake = h.state / "fixture-opencode"
    shared = {p.stem: p.read_text() for p in Path(__file__).parent.glob("fixture_*.py")}
    script = Path(__file__).with_name("opencode_acp.py").read_text()
    fake.write_text(script.replace("FIXTURES = {}", "FIXTURES = " + repr(shared), 1))
    fake.chmod(0o700)
    h.env["SF_OPENCODE"] = str(fake)
    h.ready.append(lambda: store(h))


def legacy(folder, provider="demo", key=KEY, base="http://127.0.0.1:12345/v1", models=("office-8107",)):
    """A pre-vault plaintext account.json, as people created by hand."""
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    file = folder / "account.json"
    file.write_text(json.dumps({"provider": provider, "api_key": key, "base_url": base, "models": list(models)}))
    file.chmod(0o600)
    return file


PROBE_KEY, PROBE_ROTATED = "sk-test-probe-5b7d9f1a3c", "sk-test-probe-rot-2e4a6c"


class Upstream:
    """Loopback fake provider behind the key proxy. Streams in three parts."""

    def __init__(self):
        self.seen = []
        fake = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_POST(self):
                body = self.rfile.read(int(self.headers["content-length"]))
                fake.seen.append({"path": self.path, "headers": {k.lower(): v for k, v in self.headers.items()}, "body": body.decode()})
                self.send_response(200)
                self.send_header("content-type", "text/event-stream")
                self.send_header("transfer-encoding", "chunked")
                self.end_headers()
                for part in ("data: probe", "-ok\n\n", "data: [DONE]\n\n"):
                    self.wfile.write(f"{len(part):x}\r\n{part}\r\n".encode())
                    self.wfile.flush()
                    time.sleep(.3)
                self.wfile.write(b"0\r\n\r\n")

            def log_message(self, *args):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.base = f"http://127.0.0.1:{self.server.server_port}/v1"

    def close(self):
        self.server.shutdown()
        self.server.server_close()


def replay(h, token):
    """Send the run token to the key proxy socket directly, as a process on
    the host could after the run. Returns the status code."""
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(5)
        sock.connect(str(h.state / "vault-proxy.sock"))
        body = b'{"model":"net","stream":true,"messages":[]}'
        sock.sendall(b"POST /probe/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:4319\r\n"
                     b"Authorization: Bearer " + token.encode() + b"\r\nContent-Type: application/json\r\n"
                     b"Content-Length: " + str(len(body)).encode() + b"\r\nConnection: close\r\n\r\n" + body)
        return int(sock.recv(64).split()[1])


def check(h, project, fresh):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    presets = url + "/presets"
    home = h.state / "profiles/local/opencode"
    configured = {"status": "configured", "models": [MODEL, SECOND], "providers": ["demo"], "legacy": False}
    member_view = {"status": "unavailable", "models": [], "providers": [], "legacy": False}

    def entry(name=ENTRY):
        return next(e for e in request("vault")["entries"] if e["name"] == name)

    def edit(name=ENTRY, **change):
        request("vault/entries/" + entry(name)["id"], {"revision": entry(name)["revision"], **change})

    def launch(prompt, **options):
        return request(runs, {"kind": "ask", "selection": DEV, "prompt": prompt, **options})

    def reject(**options):
        result = request(runs, {"kind": "ask", "selection": DEV, "prompt": "Declined", **options}, status=400)
        assert "fixture-private" not in json.dumps(result)

    def usage():
        return request("models")["recent"][0]

    for path in ("connections", "state", "models"):
        assert request(path)["opencode"] == configured
        assert request(path, remote=h.USER)["opencode"] == member_view
    assert h.cli("usage", "--refresh")["opencode"] == configured
    assert not list(home.glob("*/data"))
    # Models come from the vault entry: none listed, nothing to choose.
    edit(models=[])
    assert request("state")["opencode"] == {**configured, "status": "unavailable", "models": []}
    reject()
    edit(models=["office-8107", "office-8108"])
    request(url, {**project, "mode": "small"})
    preset = {"role": "DEV", **DEV}
    for model in (None, "unnamed", "demo/unknown", "demo/../bad", "guest/office-8107", "openai/office-8107"):
        selection = {**DEV, "model": model}
        reject(selection=selection)
        request(presets, {"role": "DEV", **selection}, status=400)
    reject(selection={**DEV, "effort": "Low; rm"})
    # The levels are OpenCode's own, for each model.
    assert request("models/available")["opencode"]["efforts"] == {MODEL: ["low", "medium", "high"], SECOND: []}
    assert request("models/available", remote=h.USER)["opencode"].get("efforts", {}) == {}
    reject(kind="build", reviewer={**DEV, "model": "demo/unknown"})
    reject(kind="sprint", reviewer=CODEX, planner={**DEV, "model": "demo/unknown"})
    # A fallback may be OpenCode too, in both directions, with a model it lists.
    def behind(model, *more):
        return {"provider": "opencode", "model": model, "allow_unknown": False, "more": list(more)}
    claude = {"provider": "claude", "model": "opus"}
    request(presets, {**preset, "fallback": behind("demo/unknown")}, status=400)
    request(presets, {**preset, "fallback": behind(SECOND, {"provider": "opencode", "model": "demo/unknown"})}, status=400)
    request(presets, {**preset, "fallback": behind(SECOND, claude)})
    request(presets, {**preset, "provider": "codex", "model": None, "fallback": behind(MODEL, claude)})
    request(presets, {"role": "DEV", "workload": "quick", "reset": True})
    invalid = subprocess.run(["scripts/subfloor", "cli", "run", pid, "ask", "Declined",
                              "--provider", "opencode"], env=h.env, capture_output=True)
    assert invalid.returncode and b"--model provider/model" in invalid.stderr
    assert sql("SELECT count(*) FROM runs") == "0"
    assert sql("SELECT count(*) FROM conversations") == "0"
    print("✓ Private model list, missing profile, settings, role and fallback gates before queueing", flush=True)

    request(presets, preset)
    assert request("state?project=" + pid)["presets"][0]["model"] == MODEL
    assert not request("state?project=" + fresh["id"])["presets"]
    assert not request("state", remote=h.USER)["presets"]
    first = wait(h.cli("run", pid, "ask", "Ask about sums", "--workload", "quick"), "complete")
    assert first["model"] == MODEL and first["effort"] is None and not first["model_override"]
    assert first["answer"] == "OpenCode checked the calculator."
    assert first["lead_policy"] is None and first["route_reason"] is None
    data = usage()
    assert data["provider"] == "opencode" and data["requested_model"] == MODEL
    observed = data["usage"]
    assert observed["input_tokens"] == 125 and observed["output_tokens"] == 9
    assert observed["model"] == MODEL and observed["cached_input_tokens"] is None
    assert not sql("SELECT 1 FROM rate_windows WHERE provider='opencode'")

    def session(row):
        return sql(f"SELECT session_id FROM runs WHERE id='{row['id']}'")

    # An effort is OpenCode's own option. It holds in the chat and goes with it.
    high = wait(launch("report the effort", selection={**DEV, "effort": "high"}), "complete")
    assert high["effort"] == "high" and "Effort high." in high["answer"], high["answer"]
    assert usage()["requested_effort"] == "high"
    held = wait(h.cli("run", pid, "ask", "report the effort", "--conversation", high["conversation_id"]), "complete")
    assert held["context_stats"]["resumed"] and "Effort high." in held["answer"], held["answer"]
    lower = wait(h.cli("run", pid, "ask", "report the effort", "--conversation", high["conversation_id"],
                       "--provider", "opencode", "--model", MODEL), "complete")
    assert lower["effort"] is None and "Effort default." in lower["answer"], lower["answer"]
    for model, level, choose in ((MODEL, "max", "low, medium, high"), (SECOND, "low", "it without one")):
        refused = wait(launch("Declined", selection={**DEV, "model": model, "effort": level}), "failed")
        assert f"{model} has no {level} effort in OpenCode. Choose {choose}" in refused["progress"], refused["progress"]
    # A preset's effort belongs to its model.
    request(presets, {**preset, "effort": "low"})
    follow = wait(h.cli("run", pid, "ask", "report the effort", "--workload", "quick"), "complete")
    assert follow["effort"] == "low" and "Effort low." in follow["answer"], follow["answer"]
    other = wait(h.cli("run", pid, "ask", "Ask about sums", "--workload", "quick",
                       "--provider", "opencode", "--model", SECOND), "complete")
    assert other["effort"] is None
    request(presets, preset)
    print("✓ Efforts from OpenCode's own list per model, kept on resume, reset, refused by name", flush=True)

    # OpenCode asks another model, itself included, from an Ask of any role.
    quick = {"workload": "quick", "expected": {"provider": "opencode", "model": MODEL, "effort": None},
             "expected_fallback": None}
    turn = wait(launch("CONSULT quick", role="PLN", request_id=str(uuid.uuid4()), mixed_helpers=[quick]), "complete")
    assert "Consulted twice." in turn["answer"], turn["answer"]
    calls = turn["mixed_helpers"]["calls"]
    assert [(c["provider"], c["model"], c["status"]) for c in calls] == [("opencode", MODEL, "complete")] * 2, calls
    assert all(c["input_tokens"] and c["output_tokens"] for c in calls), calls
    print("✓ An OpenCode lead consulted an OpenCode helper in the same read-only checkout and asked it on", flush=True)

    # Compact works as on the other harnesses, and the chat goes on in its session.
    full = wait(launch("CONTEXT=150000 "), "complete")
    chat = "conversations/" + full["conversation_id"]
    assert request(chat + "/context")["compact"]["available"]
    request(chat + "/compact", {})
    until = time.monotonic() + 30
    while (row := sql(f"""SELECT status||' '||tokens_before||' '||input_tokens||' '||output_tokens FROM chat_compactions
                          WHERE conversation_id='{full["conversation_id"]}' AND status NOT IN ('queued','running')""")) == "":
        assert time.monotonic() < until
        time.sleep(.2)
    assert row.startswith("done 150000 "), row
    after = wait(launch("require resume.", conversation_id=full["conversation_id"]), "complete")
    assert after["context_stats"]["regrounded"], after["context_stats"]
    print("✓ Compact on an OpenCode chat: receipt, usage and the same session after", row, flush=True)

    # A preset change cannot retarget an existing turn, including across restart.
    sid = session(first)
    assert uuid.UUID(sid) and (home / sid / "data/fixture-session").is_file()
    request(presets, {**preset, "model": SECOND})
    stale = {"workload": "quick", "expected": {"provider": "opencode", "model": MODEL}}
    request(runs, {"kind": "ask", "prompt": "Review", "selection": stale}, status=409)
    reject(selection={"provider": "opencode", "workload": "quick"})
    h.stop()
    h.launch()
    chat = ["--conversation", first["conversation_id"]]
    again = wait(h.cli("run", pid, "ask", "Continue", *chat), "complete")
    assert again["context_stats"]["resumed"] and again["model"] == MODEL and session(again) == sid
    manual = ["--provider", "opencode", "--model", SECOND]
    changed = wait(h.cli("run", pid, "ask", "repeat context", *chat, *manual), "complete")
    assert changed["context_stats"]["switched"] and session(changed) != sid
    assert "Ask about sums" in changed["answer"] and changed["model_override"]
    assert changed["model"] == SECOND
    missing = wait(launch("missing usage"), "complete")
    assert missing["model"] == MODEL and usage()["usage"]["input_tokens"] is None
    assert usage()["usage"]["output_tokens"] is None
    failed = wait(launch("mock failure"), "failed")
    assert not failed["answer"] and "fixture-private" not in json.dumps(failed)
    # Real OpenCode failures get fixed messages. Hostile provider text never reaches the operator.
    cached = wait(launch("cached usage"), "complete")
    observed = usage()["usage"]
    assert (observed["input_tokens"], observed["cached_input_tokens"], observed["output_tokens"]) == (857, 8448, 716)
    bad = wait(launch("reject the key"), "failed")
    assert "rejected the API key" in bad["progress"] and "demo" in bad["progress"]
    assert not bad["answer"] and "fixture-private" not in json.dumps(bad)
    down = wait(launch("provider is down"), "failed")
    assert "Could not reach 127.0.0.1" in down["progress"] and "fixture-private" not in json.dumps(down)
    waiting = launch("retry then answer")
    h.await_input(waiting, lambda r: "Provider not responding, retry 2" in r["progress"])
    assert wait(waiting, "complete")["answer"] == "OpenCode checked the calculator."
    broken = wait(launch("reject next resume"), "complete")
    refused = wait(launch("Continue", conversation_id=broken["conversation_id"]), "failed")
    assert "could not reopen" in refused["progress"] and not refused["answer"] and not session(refused)
    assert wait(h.cli("admin", pid, "How does the test work?", *manual), "complete")["model"] == SECOND
    blocked = wait(launch("ask for decision"), "blocked")
    assert blocked["question"] == "Which currency?"
    print("✓ Explicit CLI leads, saved choices, private resume after restart, model swap and missing usage", flush=True)

    held = launch("hold for steering")
    active = h.await_input(held, lambda r: r["input_open"] and r["live_message"])
    assert "I’m checking" in active["live_message"] and "fixture-private" not in json.dumps(active)
    steer = "runs/" + held["id"] + "/steer"
    request(steer, h.update("Other operator"), status=404, remote=h.USER)
    update = h.update("Use euros")
    request(steer, update)
    request(steer, update)
    h.cli("steer", held["id"], "round to cents and finish now")
    result = wait(held, "complete")
    assert result["answer"] == "Applied Use euros / round to cents and finish now", result
    assert len(result["inputs"]) == 2 and all(i["status"] == "accepted" for i in result["inputs"])
    request(steer, h.update("Too late"), status=409)
    thread = {"conversation_id": held["conversation_id"]}
    handoff = wait(launch("repeat context", selection=CODEX, **thread), "complete")
    assert handoff["context_stats"]["switched"] and handoff["context_stats"]["turns"] == 1
    assert "Operator update: Use euros" in handoff["answer"]
    assert "I’m checking" not in handoff["answer"] and "fixture-private" not in handoff["answer"]
    back = wait(launch("repeat context", **thread), "complete")
    assert back["context_stats"]["switched"] and not back["context_stats"]["resumed"]
    assert session(back) != session(result) and "round to cents" in back["answer"]
    cancelled = launch("hold for steering")
    h.await_input(cancelled)
    request("runs/" + cancelled["id"] + "/cancel", {})
    assert not wait(cancelled, "cancelled")["answer"]
    file_exposure(h, launch)
    print("✓ Typed steering, private cancellation, retry and cross-provider history without partial text", flush=True)

    chart = launch("Choose two chart series")
    h.await_input(chart, lambda r:r["questions"] and r["questions"][0]["status"] == "pending")
    form, = request("questions")
    item, = form["fields"]
    assert form["run_id"] == chart["id"] and item["min"] == item["max"] == 2
    assert item["multiple"] and not item["custom"] and "series-0" not in str(form)
    url_answer = f"runs/{chart['id']}/questions/{form['id']}"
    for indexes, text in [([1],""), ([0,1,2],""), ([1],"Other")]:
        request(url_answer, {"id":str(uuid.uuid4()),"answers":[dict(choices=indexes,text=text)]}, status=400)
    request(url_answer, {"id":str(uuid.uuid4()),"answers":[dict(choices=[2,0],text="")]})
    chart_done = wait(chart,"complete")
    assert [q["status"] for q in chart_done["questions"]] == ["sent"]
    transferred = wait(launch("repeat context",selection=CODEX,conversation_id=chart["conversation_id"]), "complete")
    assert '["Fees","Orders"]' in transferred["answer"]
    assert all(v not in transferred["answer"] for v in ("series-2","Credits","toolCallId","api_key"))
    withdrawn = launch("Choose two chart series then withdraw")
    removed = wait(withdrawn,"complete")["questions"]
    assert len(removed) == 1 and removed[0]["status"] == "interrupted" and not request("questions")
    request(f"runs/{withdrawn['id']}/questions/{removed[0]['id']}", {"id":str(uuid.uuid4()),"skip":True},status=409)
    assert not wait(launch("test unsupported permission"),"failed")["questions"]
    print("✓ Bound ACP request and tool IDs, native values, selection limits, withdrawal and clean handoff", flush=True)

    # The fake child asserts the wire content: {"q0":"blue"} or {"q0_custom":"teal"}.
    for suffix, answer in (("", dict(choices=[1], text="")), (" typed", dict(choices=[], text="teal"))):
        color = launch("Choose a recorded color" + suffix)
        h.await_input(color, lambda r:r["questions"] and r["questions"][0]["status"] == "pending")
        form, = request("questions")
        item, = form["fields"]
        assert item["header"] == "Color Preference" and item["question"] == "Which color do you prefer?"
        assert item["custom"] and not item["multiple"] and item["min"] == item["max"] == 1
        assert [o["label"] for o in item["options"]] == ["red", "blue"] and "single_select" not in str(form)
        request(f"runs/{color['id']}/questions/{form['id']}", {"id":str(uuid.uuid4()),"answers":[answer]})
        done = wait(color, "complete")
        assert [q["status"] for q in done["questions"]] == ["sent"] and done["answer"] == "OpenCode checked the calculator."
        assert done["questions"][0]["answers"] == [answer]
    unsupported = wait(launch("Choose a recorded color unsupported"), "blocked")
    assert unsupported["question"] == "OpenCode asked something Subfloor cannot show. Tell it how to go on in chat.", unsupported
    assert not unsupported["questions"] and not request("questions")
    print("✓ Recorded OpenCode question with model-added keys answered by choice and by text. An unsupported form stopped visibly", flush=True)

    direct = wait(launch("Fix addition", kind="build"), "verified")
    assert "a + b" in direct["diff"] and not direct["jobs"]
    assert "a - b" in (h.repo / "calculator.py").read_text()
    reviewed = wait(launch("REV_REPAIR", kind="build", reviewer=CODEX), "verified")
    assert reviewed["git_handoff"] and len(reviewed["delivery"]["rounds"]) == 2
    assert all(r["developer"]["provider"] == "opencode" and r["reviewer"]["provider"] == "codex"
               for r in reviewed["delivery"]["rounds"])
    assert "test_add.py" in reviewed["diff"]
    # A usage limit pauses a single turn, which keeps its edit, and the step
    # of reviewed work.
    limit = wait(launch("provider limit", kind="build"), "blocked")
    assert limit["progress"].startswith("Paused: OpenCode hit its usage limit and did not say when it resets. "
                                        "It tries again by itself at "), limit
    assert limit["limited"]["provider"] == "opencode" and limit["limited"]["reset_at"] is None and limit["resume_ms"]
    assert (Path(limit["worktree"]) / "partial.txt").is_file()
    paused = wait(launch("provider limit", kind="build", reviewer=CODEX), "blocked")
    assert paused["delivery"]["stage"] == "limited", paused["delivery"]
    assert paused["question"].startswith("DEV paused: OpenCode hit its usage limit and did not say when it resets."), paused
    print("✓ An OpenCode rate limit pauses a Build in one line, and reviewed work", flush=True)

    # Claude Code's DEV paused at its limit continues on OpenCode, picked from
    # the vault's list, in the same checkout. OpenCode takes DEV only.
    held = wait(launch("Fix addition. LIMIT_DEV_CLAUDE_MID", kind="build", reviewer=CODEX,
                       selection={"workload": "quick", "provider": "claude", "model": "sonnet"}), "blocked")
    assert held["delivery"]["stage"] == "limited" and held["delivery"]["paused"]["seat"] == "DEV", held["delivery"]
    listed = request("models/available")["opencode"]
    assert listed.pop("efforts").keys() == set(listed["models"]) and listed == configured
    for pick, error in (({"provider": "opencode", "model": MODEL, "effort": "max"},
                         "Pick an effort level this model lists."),
                        ({"provider": "opencode", "model": "demo/unknown"},
                         "That model is not in the current list. Refresh the list and pick again.")):
        assert request(f"runs/{held['id']}/limit", {"choice": "continue", "pick": pick}, status=400)["error"] == error
    request(f"runs/{held['id']}/route", {"role": "REV", "provider": "opencode", "model": MODEL})
    assert h.cli("limit", held["id"], "continue", "--provider", "opencode", "--model", MODEL,
                 "--effort", "medium") == {"ok": True}
    moved = wait(held, "verified", timeout=120)
    r = moved["delivery"]["rounds"][0]
    assert (r["developer"]["provider"], r["developer"]["model"]) == ("opencode", MODEL), r
    assert r["developer"]["effort"] == "medium", r
    assert r["dev_route_reason"] == "switched by you" and r["reviewer"]["provider"] == "opencode", r
    assert "partial.txt" in moved["diff"] and "continued on opencode" in moved["diff"]
    sql("UPDATE rate_windows SET reset_at=1 WHERE login='local'")
    print("✓ Claude Code's DEV paused at its limit continues on OpenCode from the vault's list, with REV on it too; an unlisted effort is refused",
          flush=True)
    import drive
    target = next(e for e in request(url + "/environments")["environments"] if e["id"] == project["machine_id"])
    request(url + "/environments", {"action": "configure", "id": target["id"],
            "revision": target["settings_revision"], "verify": h.CHECK,
            "live_drive": drive.HTTP, "activate": True, "packs": []})
    sprint = wait(h.cli("run", pid, "sprint", "Add both numbers", *manual, "--live-drive", "--plan",
                        "--plan-provider", "claude", "--review-provider", "codex"), "verified")
    assert sprint["git_handoff"] and sprint["delivery"]["conclusion"]
    assert sprint["delivery"]["rounds"][0]["drive"]["passed"]
    assert [r["provider"] for r in request("models")["recent"][:5]] == ["claude", "opencode", "codex", "opencode", "claude"]
    print("✓ Verified private Build, independent REV, DEV repair, Live drive and single-unit Team sprint", flush=True)

    # An Ask hands over files, before its chat has a checkout and after.
    built = wait(launch("Correct addition", kind="build"), "verified")
    for chat in ({}, {"conversation_id": built["conversation_id"]}):
        asked = wait(launch("Hand me the totals as files", **chat), "complete")
        names = sorted(o["name"] for o in asked["outputs"])
        assert names == ["total-0.md", "total-1.md", "total-2.md"], asked["progress"]
        assert "Output warning" not in asked["progress"], asked["progress"]
    print("✓ An OpenCode Ask hands over files and can write nothing else in the project", flush=True)

    # A turn has this computer's network, as on the other harnesses. The
    # forwarder reaches only the key proxy, which swaps the run token for the vault key, streams the answer and forgets the token after
    # the run. A rotated key applies to the next request without a restart.
    upstream = Upstream()
    try:
        request("vault/entries", {"name": "Probe", "kind": "openai-compatible", "alias": "probe",
                                  "base_url": upstream.base, "value": PROBE_KEY, "models": ["net"]})
        probe = {**DEV, "model": "probe/net"}
        tokens = []
        for expected in (PROBE_KEY, PROBE_ROTATED):
            done = wait(launch(f"probe the network {h.port} now", selection=probe), "complete")
            words = done["answer"].split()
            assert words[:5] == ["network", "open", "proxy", "200", "True"], done["answer"]
            assert int(words[5]) >= 2, "the answer did not stream through the forwarder"
            seen = upstream.seen[-1]
            assert seen["path"] == "/v1/chat/completions"
            assert seen["headers"]["authorization"] == "Bearer " + expected
            assert "sfp_" not in json.dumps(seen) and "fixture-private" not in json.dumps(seen)
            assert not set(seen["headers"]) & {"x-opencode-session", "origin", "cookie"}
            token = (home / session(done) / "data/probe-token").read_text()
            assert token.startswith("sfp_") and token not in json.dumps(request("state?conversation=" + done["conversation_id"]))
            tokens.append(token)
            if expected == PROBE_KEY:
                found = entry("Probe")
                request(f"vault/entries/{found['id']}/rotate", {"version": found["version"], "value": PROBE_ROTATED})
        assert tokens[0] != tokens[1]
        until = time.monotonic() + 5
        while any(replay(h, t) != 401 for t in tokens):
            assert time.monotonic() < until, "a run token outlived its run"
            time.sleep(.1)
        assert len(upstream.seen) == 2
    finally:
        upstream.close()
    print("✓ The network is open, run token swapped for the vault key, streamed, revoked after the run, rotation without restart", flush=True)

    # Members use their own vault keys (member_keys.py), never the owner's.
    # Their own pre-vault account.json is never read, imported or deleted.
    member_home = Path(request("connections/profile", {"login": h.USER})["home"])
    guest_file = legacy(member_home / "opencode", provider="guest", key="guest-fixture-private")
    guest_bytes = guest_file.read_bytes()
    for path in ("connections", "state", "models"):
        assert request(path, remote=h.USER)["opencode"] == member_view
    for selection in (DEV, {**DEV, "model": "guest/office-8107"}):
        denied = request(runs, {"kind": "ask", "selection": selection, "prompt": "Member question"},
                         remote=h.USER, status=400)
        assert denied["error"] == NO_KEY, denied
        denied = request(presets, {"role": "DEV", **selection}, remote=h.USER, status=400)
        assert denied["error"] == NO_KEY, denied
    request("vault/import", None, remote=h.USER, status=403)
    request("vault/import", {}, remote=h.USER, status=403)
    assert guest_file.read_bytes() == guest_bytes
    assert request("connections")["opencode"] == {**configured, "providers": ["demo", "probe"],
                                                  "models": [MODEL, SECOND, "probe/net"]}
    assert not sql("SELECT 1 FROM model_presets WHERE login <> 'local'")
    print("✓ A member without a key gets one sentence and keeps their own files untouched; the owner is unaffected", flush=True)

    # An edited host config after queueing cannot buy a planning turn.
    held = launch("hold for steering")
    h.await_input(held)
    queued = launch("Planned assignment", kind="sprint", reviewer=CODEX, planner=CODEX)
    edit(models=[])
    request("runs/" + held["id"] + "/cancel", {})
    wait(held, "cancelled")
    stopped = wait(queued, "blocked")
    assert not stopped["answer"] and "Add a key that lists " + MODEL in stopped["progress"], stopped["progress"]
    assert not sql(f"SELECT 1 FROM model_usage WHERE run_id='{queued['id']}'")
    for path in ("connections", "state", "models", "check-in"):
        data = json.dumps(request(path))
        assert not any(token in data for token in ("fixture-private", "127.0.0.1:12345", "ses_", "sfp_"))
    for table in ("runs", "model_usage", "model_presets", "run_inputs", "run_requests"):
        assert not sql(f"""SELECT 1 FROM {table} t WHERE to_jsonb(t)::text
                         ~ '(fixture-private|127[.]0[.]0[.]1:12345|ses_[a-f0-9]{{32}}|sfp_|sk-test-probe)'""")
    edit(models=["office-8107", "office-8108"])
    print("✓ A vault change after queueing stops planning; no credential, token or native ID leaks", flush=True)

    # Import: a saved choice made against a hand-written account.json keeps
    # working once the file becomes an openai-compatible entry with that alias.
    old = legacy(home, models=("office-8107", "office-8108"))
    assert request("connections")["opencode"]["legacy"] and request("vault/import")["found"]
    refused = request("vault/import", {}, status=409)
    assert "already has a key" in refused["error"] and old.exists()
    request("vault/import", {}, remote=h.OWNER, status=403)
    demo = entry()
    request(f"vault/entries/{demo['id']}/delete", {"version": demo["version"]})
    reject(selection={"workload": "quick"})
    receipt = request("vault/import", {})
    assert receipt["kind"] == "openai-compatible" and receipt["provider"] == "demo" and receipt["deleted"]
    assert receipt["message"].startswith("Imported. The old key was stored in plain text")
    assert not old.exists() and not request("vault/import")["found"]
    assert "fixture-private" not in json.dumps(receipt) + json.dumps(request("vault"))
    imported = next(e for e in request("vault")["entries"] if e["alias"] == "demo")
    assert imported["models"] == ["office-8107", "office-8108"] and imported["base_url"] == "http://127.0.0.1:12345/v1"
    kept = wait(launch("Default choice after import", selection={"workload": "quick"}), "complete")
    assert kept["model"] == SECOND and kept["answer"] == "OpenCode checked the calculator."
    print("✓ Imported the plaintext key file, deleted it, and kept the saved lead choice working", flush=True)

    h.stop()
    h.env["SF_OPENCODE"] = "off"
    h.launch()
    for path in ("state", "connections", "models"):
        assert request(path)["opencode"] is None
    reject(selection={"workload": "quick"})
    request(presets, preset, status=400)
    request(presets, {"role": "DEV", "workload": "quick", "provider": "codex"})
    fallback = wait(launch("Default choice", selection={"workload": "quick"}), "complete")
    assert fallback["provider"] == "codex"
    print("✓ Disabled server rejects saved choices until explicitly reset", flush=True)

    # Found like Codex and Claude Code, without SF_OPENCODE: nothing installed
    # says so, the official installer's folder is found on the next read, and
    # a file other accounts can change is named instead of silently skipped.
    h.stop()
    del h.env["SF_OPENCODE"]
    without_opencode(h)
    h.launch()
    blocked = {"status": "unavailable", "models": [], "providers": []}
    assert request("connections")["opencode"] == {**blocked, "message": "Install OpenCode on the server to use it."}
    assert request("connections", remote=h.USER)["opencode"] == request("connections")["opencode"]
    installed = Path(h.env["HOME"]) / ".opencode/bin/opencode"
    installed.parent.mkdir(parents=True)
    installed.write_bytes((h.state / "fixture-opencode").read_bytes())
    installed.chmod(0o700)
    found = request("connections")["opencode"]
    assert found["status"] == "configured" and "message" not in found, found
    installed.chmod(0o777)
    assert request("connections")["opencode"] == {**blocked, "message": (
        "Install the standalone OpenCode, writable only by its owner.")}
    reject()
    installed.unlink()
    print("✓ OpenCode found in the installer's folder without SF_OPENCODE; missing and unsafe files are named",
          flush=True)
