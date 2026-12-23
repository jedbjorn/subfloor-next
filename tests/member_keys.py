"""Members' own provider keys, run via integration.py --member-keys.

The server owner, two members (one a project admin) and an outsider. Fake
providers on loopback record which key each request carried. Every value is
made up at run time."""
import json
import re
import secrets
import socket
import subprocess
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import git_push
import github_pr
from vault_upstream import route

SECOND = "second@example.test"
OUTSIDER = "outsider@example.test"
MARK = "[redacted secret]"
NO_KEY = "Add a key with its models in Settings → Vault to use OpenCode."
KEY_MISSING = "Research is paused until you add your key for the chosen client in Settings → Vault."
PUBLIC = "Use the provider's public HTTPS base URL."
MODEL = "deepseek/deepseek-flash"
DEV = {"workload": "quick", "provider": "opencode", "model": MODEL}


def made(tag):
    return "test" + "-" + tag + "-" + secrets.token_hex(12)


class Provider:
    """An AI provider and a Brave-shaped search API in one. `seen` holds the
    key of each model request, `searches` that of each search."""

    def __init__(self):
        self.seen, self.searches, self.tests = [], [], []
        fake = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def key(self):
                return self.headers.get("authorization", "").removeprefix("Bearer ")

            def answer(self, body, kind):
                self.send_response(200)
                self.send_header("content-type", kind)
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                if self.path.startswith("/res/v1/"):
                    fake.searches.append(self.headers.get("x-subscription-token"))
                    return self.answer(json.dumps({"web": {"results": [
                        {"title": "Release", "url": "https://blog.example.com/release", "description": "Out."}]}}).encode(),
                        "application/json")
                fake.tests.append(self.key())
                self.answer(b'{"data":[]}', "application/json")

            def do_POST(self):
                self.rfile.read(int(self.headers["content-length"]))
                fake.seen.append(self.key())
                self.answer(b"data: probe-ok\n\ndata: [DONE]\n\n", "text/event-stream")

            def log_message(self, *args):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.server.server_port
        self.origin = f"http://127.0.0.1:{self.port}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()


def install(h):
    global fake
    fake = Provider()
    route(h.env, fake.origin)
    h.env["SF_RESEARCH_UPSTREAM_BRAVE"] = fake.origin
    h.env["SF_RESEARCH_LOOPBACK"] = f"127.0.0.1:{fake.port}"


def replay(h, token):
    """What a process on the host gets for a run token now."""
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(5)
        sock.connect(str(h.state / "vault-proxy.sock"))
        body = b'{"model":"deepseek-flash","stream":true,"messages":[]}'
        sock.sendall(b"POST /deepseek/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:4319\r\nAuthorization: Bearer "
                     + token.encode() + b"\r\nContent-Type: application/json\r\nContent-Length: "
                     + str(len(body)).encode() + b"\r\nConnection: close\r\n\r\n" + body)
        return int(sock.recv(64).split()[1])


def exercise(h, project, fresh):
    pid, url = project["id"], "projects/" + project["id"]
    root, home = h.state.parent, Path(h.env["CODEX_HOME"])
    values, entries, texts = {}, {}, []

    def api(*args, **kwargs):
        result = h.request(*args, **kwargs)
        texts.append(json.dumps(result))
        return result

    def join(login, where, role="user"):
        api(f"projects/{where}/members", {"login": login, "role": role})
        invite = api("state", remote=login)["invitations"][0]["id"]
        api("invitations/" + invite, {"action": "join"}, remote=login)

    def add(who, name, kind="deepseek", login=None, **extra):
        values[who] = made(who)
        body = {"name": name, "kind": kind, "value": values[who], **extra}
        if kind == "deepseek" and "project_id" not in extra:
            body["models"] = ["deepseek-flash"]
        entries[who] = api("vault/entries", body, remote=login)["id"]

    def listed(login=None, where=None):
        return {e["name"]: e for e in api("vault" + (f"?project={where}" if where else ""), remote=login)["entries"]}

    def ask(prompt="probe the sandbox network", login=None, where=pid, status=200, **extra):
        return api(f"projects/{where}/runs", {"kind": "ask", "selection": DEV,
                   "prompt": f"{prompt} {h.port} now", **extra}, remote=login, status=status)

    def done(run, status="complete", login=None):
        until = time.monotonic() + 40
        while time.monotonic() < until:
            state = api("state?conversation=" + run["conversation_id"], remote=login)
            found = next(r for r in state["runs"] if r["id"] == run["id"])
            if found["status"] == status:
                return found
            assert found["status"] in ("queued", "running"), found
            time.sleep(.1)
        raise AssertionError(found)

    def reached(login=None, where=pid):
        """The key the provider got from one turn of this person."""
        before = len(fake.seen)
        found = done(ask(login=login, where=where), login=login)
        assert " proxy 200 True " in found["answer"], found["answer"]
        assert len(fake.seen) == before + 1
        return fake.seen[-1]

    join(SECOND, pid, "admin")
    api("vault", remote=OUTSIDER, status=403)
    api("vault/entries", {"name": "x", "kind": "deepseek", "value": made("out")}, remote=OUTSIDER, status=403)

    # ---- the owner's key is nobody else's
    add("owner", "Company DeepSeek")
    assert set(api("state")["opencode"]["models"]) == {"demo/office-8107", "demo/office-8108", MODEL}
    for login in (h.USER, SECOND):
        assert listed(login) == {} and listed(login, pid) == {}
        for path in ("state", "connections", "models", "models/available"):
            assert api(path, remote=login)["opencode"] == {
                "status": "unavailable", "models": [], "providers": [], "legacy": False,
                **({"efforts": {}} if path == "models/available" else {})}
        assert ask(login=login, status=400)["error"] == NO_KEY
        assert api(url + "/presets", {"role": "DEV", **DEV}, remote=login, status=400)["error"] == NO_KEY
    assert fake.seen == []
    print("✓ Without a key of their own members get one sentence, never the owner's key", flush=True)

    # ---- each person adds their own, over the tailnet
    view = api("vault", remote=h.USER)
    assert view["manage"] and not view["local"] and view["state"] == "ready"
    kinds = {k["kind"] for k in view["kinds"]}
    assert kinds == {"openai", "anthropic", "deepseek", "ollama-cloud", "openai-compatible", "brave", "tavily"}
    for kind in ("github", "custom", "cloudflare", "typesafe"):
        api("vault/entries", {"name": "x", "kind": kind, "value": made("kind"), "project_id": pid if kind == "github" else None},
            remote=h.USER, status=400)
    add("one", "My DeepSeek", login=h.USER)
    add("two", "My DeepSeek", login=SECOND)
    for base in ("http://127.0.0.1:9/v1", f"http://127.0.0.1:{h.port}/v1", "https://10.0.0.8/v1", "https://[::1]/v1",
                 "https://100.64.0.9/v1", f"https://localhost:{h.port}/v1", "http://api.example.com/v1"):
        refused = api("vault/entries", {"name": "Near", "kind": "openai-compatible", "alias": "near", "base_url": base,
                                        "value": made("near")}, remote=h.USER, status=400)
        assert refused["error"] == PUBLIC, (base, refused)
    # A member cannot point a stored key somewhere else.
    add("office", "Office", "openai-compatible", h.USER, alias="office", base_url=fake.origin + "/v1", models=["fast"])
    office = listed(h.USER)["Office"]
    api("vault/entries/" + office["id"], {"revision": office["revision"], "base_url": "https://api.example.com/v1"},
        remote=h.USER, status=403)
    for login, name in ((None, "owner"), (h.USER, "one"), (SECOND, "two")):
        assert api(f"vault/entries/{entries[name]}/test", {}, remote=login)["check_status"] == "ok"
        assert fake.tests[-1] == values[name]
    assert set(listed(h.USER)) == {"My DeepSeek", "Office"} and set(listed(SECOND)) == {"My DeepSeek"}
    assert set(listed()) == {"Demo OpenCode", "Company DeepSeek"}
    assert api("state", remote=h.USER)["opencode"]["models"] == [MODEL, "office/fast"]
    assert api("state", remote=SECOND)["opencode"]["models"] == [MODEL]
    print("✓ Members add provider keys over the tailnet: own lists, own models, public endpoints only", flush=True)

    # ---- nobody reaches another person's entry
    people = {"owner": (None, h.OWNER), "one": (h.USER,), "two": (SECOND,), "out": (OUTSIDER,)}
    for name in ("owner", "one", "two"):
        entry = "vault/entries/" + entries[name]
        for who, logins in people.items():
            if who == name:
                continue
            for login in logins:
                status = 403 if who == "out" else 404
                api(entry, {"revision": 1, "name": "Taken"}, remote=login, status=status)
                api(entry + "/rotate", {"version": 1, "value": made("taken")}, remote=login, status=status)
                api(entry + "/test", {}, remote=login, status=status)
                # The owner deletes and reveals on the server itself only.
                local = 403 if login == h.OWNER else status
                api(entry + "/delete", {"version": 1}, remote=login, status=local)
                api(entry + "/reveal", {}, remote=login, status=403 if login else 404)
    for login in (h.USER, SECOND):
        api("vault/reset", {"confirm": "reset"}, remote=login, status=403)
        api("vault/import", remote=login, status=403)
    shown = subprocess.run(["scripts/subfloor", "cli", "vault", "list"], env=h.env, capture_output=True, text=True, check=True)
    assert "Company DeepSeek" in shown.stdout and "My DeepSeek" not in shown.stdout, shown.stdout
    print("✓ No list, edit, rotate, test, reveal or delete across people, for admins and the owner either", flush=True)

    # ---- each run on its own person's key
    assert [reached(), reached(h.USER), reached(SECOND)] == [values[n] for n in ("owner", "one", "two")]
    add("here", "Only here", login=h.USER, project_id=pid)
    assert reached(h.USER) == values["here"] and reached(SECOND) == values["two"] and reached() == values["owner"]
    assert set(listed(h.USER, pid)) == {"Only here"} and listed(SECOND, pid) == {} and listed(None, pid) == {}
    # The fake harness only works on the fixture's calculator.
    for name in (".test-repository", "calculator.py"):
        (Path(fresh["path"]) / name).write_bytes((h.repo / name).read_bytes())
    commit = ["git", "-C", fresh["path"], "-c", "user.name=Test", "-c", "user.email=test@example.test",
              "-c", "core.hooksPath=/dev/null"]
    subprocess.run([*commit, "add", "."], check=True)
    subprocess.run([*commit, "commit", "-qm", "fixture"], check=True)
    join(h.USER, fresh["id"])
    assert reached(h.USER, fresh["id"]) == values["one"]
    old, values["here2"] = values["here"], made("here2")
    api(f"vault/entries/{entries['here']}/rotate", {"version": 1, "value": values["here2"]}, remote=h.USER)
    assert reached(h.USER) == values["here2"]
    office_run = done(ask(login=h.USER, selection={**DEV, "model": "office/fast"}), login=h.USER)
    assert " proxy 200 True " in office_run["answer"] and fake.seen[-1] == values["office"]
    print("✓ Every run reaches the provider with its own person's key; project keys and rotation apply at once", flush=True)

    # ---- presets
    api(url + "/presets", {"role": "DEV", **DEV}, remote=SECOND)
    api(f"vault/entries/{entries['two']}/delete", {"version": 1}, remote=SECOND)
    before = len(fake.seen)
    assert ask(login=SECOND, selection={"workload": "quick"}, status=400)["error"] == NO_KEY
    saved = api("state?project=" + pid, remote=SECOND)
    assert saved["presets"][0]["model"] == MODEL and saved["opencode"]["models"] == []
    add("two", "My DeepSeek", login=SECOND)
    assert done(ask(login=SECOND, selection={"workload": "quick"}), login=SECOND)["model"] == MODEL
    assert fake.seen[before:] == [values["two"]]
    print("✓ A preset without its key is unavailable for that person and works again with a new key", flush=True)

    # ---- research on the person's own search and model keys
    settings = api("research/settings")
    add("brave", "Company Brave", "brave")
    settings = api("research/settings", {"revision": settings["revision"], "backend": "brave"}, method="PUT")
    assert settings["ready"]
    theirs = api("research/settings", remote=h.USER)
    assert not theirs["ready"] and theirs["message"] == KEY_MISSING

    def research(login, status):
        run = api("research", {"question": "What is the latest stable Rust release?"}, remote=login)
        until = time.monotonic() + 40
        while (found := api(f"research/{run['id']}?wait=3", remote=login))["status"] in ("queued", "running"):
            assert time.monotonic() < until, found
        assert found["status"] == status, found
        return found

    assert research(h.USER, "failed")["message"] == KEY_MISSING and fake.searches == []
    add("search", "My Brave", "brave", h.USER)
    found = research(h.USER, "complete")
    assert found["lead"]["id"] == "flash" and set(fake.searches) == {values["search"]}, found
    print("✓ Research uses the asking person's search key and model key, or says which one to add", flush=True)

    # ---- redaction covers everyone's values, current and recently rotated
    mine = [values["one"], values["here2"], old]
    (home / "vault-echo").write_text("\n".join(mine) + "\n")
    codex = {"workload": "quick", "provider": "codex"}
    echo = done(api(url + "/runs", {"kind": "ask", "prompt": "VAULT_ECHO", "selection": codex}))
    assert echo["answer"].count(MARK) == 3, echo["answer"]
    until = time.monotonic() + 15
    while not (seen := [f for f in api("exposure", remote=h.USER)["findings"] if f.get("entry_id") == entries["one"]]):
        assert time.monotonic() < until, "no finding for the key's owner"
        time.sleep(.2)
    # The key's owner is told and can rotate; where it happened is not theirs.
    assert seen[0]["entry_name"] == "My DeepSeek" and not seen[0]["places"], seen
    for login in (None, SECOND):
        assert "My DeepSeek" not in json.dumps(api("exposure", remote=login)), login
    assert any(i["source"] == "secret-exposed" for i in api("attention", remote=h.USER)["items"])
    print("✓ A member's values are redacted in others' answers; only that member is told which key", flush=True)

    # ---- pushes: a member's value never reaches GitHub, whoever's work it is
    remote = git_push.remote_root(h) / f"{github_pr.REPO}.git"
    git_push.expect(h, (root / "gh-login-token").read_text())
    base = git_push.git("-C", str(h.repo), "rev-parse", "HEAD")
    git_push.git("--git-dir", str(remote), "fetch", "-q", str(h.repo), base + ":refs/heads/main")
    api(url + "/github", {"repository": github_pr.REPO, "ci": "off", "required": [], "revision": 0})
    guest = Path(api("connections/profile", {"login": h.USER})["home"]) / ".codex"
    (guest.parent / "connected").touch()

    def work(folder, login, value):
        leak = {"write": {"settings.py": f"KEY = '{value}'\n"}, "answer": "Added."}
        fix = {"write": {"settings.py": "KEY = None\n"}, "answer": f"Fixed the arithmetic. I tried {value}."}
        (folder / "boundary.json").write_text(json.dumps({"first": leak, "told": fix}))
        (folder / "boundary.log").unlink(missing_ok=True)
        run = api(url + "/runs", {"kind": "build", "prompt": "Correct addition GITHUB_BOUNDARY", "selection": codex,
                                  "reviewer": codex}, remote=login)
        done(run, "verified", login)
        pull = api(f"runs/{run['id']}/github/open", {}, remote=login)["pull_request"]
        assert pull["number"]
        log = [json.loads(line) for line in (folder / "boundary.log").read_text().splitlines()]
        assert log[1]["told"] and value not in log[1]["prompt"]
        return log[1]["prompt"]

    assert "- settings.py:1: a vault value" in work(home, None, values["two"])
    assert '- settings.py:1: the vault value "My DeepSeek"' in work(guest, h.USER, values["one"])
    held = subprocess.run(["git", "--git-dir", str(remote), "cat-file", "--batch-all-objects", "--batch"],
                          check=True, capture_output=True).stdout.decode(errors="replace")
    held += (root / "pulls.json").read_text()
    assert MARK in held and not [n for n, v in values.items() if v in held]
    print("✓ A member's key is caught before a push of the owner's work and of their own", flush=True)

    fixture = dict(project=pid, socket=str(h.state / "proxy-port"), host=h.HOST, member=h.USER, other=SECOND,
                   name="Browser key", value=made("browser"), rotated=made("browser2"))
    values.update(browser=fixture["value"], browser2=fixture["rotated"])
    subprocess.run(["node", "tests/member_keys.mjs", str(h.port), json.dumps(fixture)], check=True, timeout=240)

    def left():
        """Run tokens the fake harness left in its own data folder."""
        files = subprocess.run(["find", str(h.state), "-name", "probe-token", "-exec", "cat", "{}", ";"],
                               capture_output=True, text=True).stdout
        return re.findall(r"sfp_[A-Za-z0-9_-]{43}", files)

    # ---- removed from the project, then from the last one
    run = ask("hold for steering leave the token", login=h.USER)
    until = time.monotonic() + 20
    while not (found := [t for t in left() if replay(h, t) == 200]):
        assert time.monotonic() < until, "no live run token"
        time.sleep(.1)
    before = len(fake.seen)
    api(url + "/members", {"login": h.USER, "role": "remove"})
    assert replay(h, found[0]) == 401 and len(fake.seen) == before
    until = time.monotonic() + 20
    while h.sql(f"SELECT status FROM runs WHERE id='{run['id']}'") != "cancelled":
        assert time.monotonic() < until
        time.sleep(.1)
    assert reached(h.USER, fresh["id"]) == values["one"]
    api("vault?project=" + pid, remote=h.USER, status=404)
    api(f"vault/entries/{entries['here']}/rotate", {"version": 2, "value": made("late")}, remote=h.USER, status=404)
    api(f"projects/{fresh['id']}/members", {"login": h.USER, "role": "remove"})
    api("vault", remote=h.USER, status=403)
    api(f"vault/entries/{entries['one']}/test", {}, remote=h.USER, status=403)
    assert entries["one"] not in json.dumps(api("vault"))
    (home / "vault-echo").write_text(values["one"] + "\n")
    echo = done(api(url + "/runs", {"kind": "ask", "prompt": "VAULT_ECHO", "selection": codex}))
    assert MARK in echo["answer"]
    join(h.USER, pid)
    assert reached(h.USER) == values["here2"]
    print("✓ Removal ends a live run's token at once; the keys stay sealed, unusable and redacted, and return on rejoining",
          flush=True)

    h.stop()
    h.launch()
    stored = "".join(h.sql(f"SELECT coalesce(json_agg(t)::text,'') FROM {table} t") for table in
                     ("vault_entries", "vault_events", "runs", "conversations", "research_runs", "exposure_findings",
                      "github_refusals", "model_presets"))
    logs = (root / "daemon.log").read_text(errors="replace")
    for where, text in (("API", "".join(texts)), ("database", stored), ("log", logs)):
        found = [name for name, value in values.items() if value in text]
        assert not found, (where, found)
    print("✓ No value in any API answer, database row or the server log", flush=True)
