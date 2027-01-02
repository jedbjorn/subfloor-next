"""Only run via integration.py --components, with its disposable host and database.

A loopback fake of GitHub's releases stands in for every download host. A fake
Windows dev account runs the real runner and checkout cleanup. Nothing is
downloaded from the internet and no downloaded file is run.
"""
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import re
import subprocess
from pathlib import Path
import threading

from waiting import until
import testbox

REPO = "jedbjorn/dos-win-mcp"
SETUP = "dos-win-mcp-setup.exe"
CHECKSUM = "The download did not match its checksum. Nothing was installed."
INVALID = "The release could not be verified. Nothing was installed."
UNREACHABLE = "Add-on downloads could not be reached. The installed version keeps working."
SIGNER = "The installer is not signed by the expected publisher."
POSTPONED = "The update was postponed because the desktop was in use."
FAILED = "The installer did not finish. Check again later."
ELEVATED = "Desktop control is elevated. Reinstall it from an unelevated session."
SIGN_IN = "Sign the dev account in to the Windows desktop."


def sha(data):
    return hashlib.sha256(data).hexdigest()


class Releases:
    """GitHub's release list, release records, sums files and asset redirects."""

    def __init__(self):
        self.items = {}
        self.downloads = []
        self.server = None
        self.port = 0

    def publish(self, version, *, sums=None, digest=None):
        data = f"MZ fake dos-win-mcp setup {version}".encode()
        self.items[version] = dict(data=data, sums=sums or sha(data), digest=digest or sha(data))
        return self.items[version]

    @property
    def origin(self):
        return f"http://127.0.0.1:{self.port}"

    def start(self):
        releases = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                path = self.path.split("?", 1)[0]
                ordered = sorted(releases.items, key=lambda v: tuple(map(int, v.split("."))), reverse=True)
                if path == f"/repos/{REPO}/releases":
                    listed = [{"tag_name": "v9.0.0-rc.1", "draft": False, "prerelease": True},
                              {"tag_name": "v8.0.0", "draft": True, "prerelease": False}]
                    listed += [{"tag_name": "v" + v, "draft": False, "prerelease": False} for v in ordered]
                    return self.send(200, json.dumps(listed).encode())
                if m := re.fullmatch(rf"/repos/{REPO}/releases/tags/v([0-9.]+)", path):
                    item = releases.items.get(m[1])
                    if not item:
                        return self.send(404, b"{}")
                    sums = self.sums(m[1], item)
                    return self.send(200, json.dumps({"tag_name": "v" + m[1], "draft": False, "prerelease": False,
                        "assets": [{"name": SETUP, "size": len(item["data"]), "digest": "sha256:" + item["digest"]},
                                   {"name": "SHA256SUMS.txt", "size": len(sums), "digest": "sha256:" + sha(sums)}]}).encode())
                if m := re.fullmatch(rf"/{REPO}/releases/download/v([0-9.]+)/(SHA256SUMS\.txt|{SETUP})", path):
                    item = releases.items.get(m[1])
                    if not item:
                        return self.send(404, b"")
                    if m[2] == SETUP:
                        self.send_response(302)
                        self.send_header("Location", f"/assets/{m[1]}/{SETUP}?signature=fixture")
                        self.send_header("Content-Length", "0")
                        self.end_headers()
                        return
                    return self.send(200, self.sums(m[1], item))
                if m := re.fullmatch(rf"/assets/([0-9.]+)/{SETUP}", path):
                    releases.downloads.append(m[1])
                    return self.send(200, releases.items[m[1]]["data"])
                self.send(404, b"")

            def sums(self, version, item):
                return f"{item['sums']}  {SETUP}\n{'1' * 64}  dos_win_mcp-{version}-py3-none-any.whl\n".encode()

            def send(self, code, body):
                self.send_response(code)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self.server = ThreadingHTTPServer(("127.0.0.1", self.port), Handler)
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def stop(self):
        self.server.shutdown()
        self.server.server_close()


upstream = Releases()


def install(h):
    """Before the daemon starts: the fake release host and the fake SSH."""
    upstream.start()
    h.env["SF_COMPONENTS_UPSTREAM"] = upstream.origin
    script = h.state.parent / "components-ssh"
    log = h.state.parent / "runner-calls.jsonl"
    desktop = h.state.parent / "components-desktop.py"
    desktop.write_text((h.ROOT / "tests/fixture_desktop.py").read_text())
    cleanup = h.ROOT / "src/runner/boxes/cleanup.py"
    script.write_text(f"""#!/usr/bin/python3 -I
import base64, json, os, subprocess, sys
from pathlib import Path
if sys.argv[1] == "-G":
    hosts = {{"runner-fixture": "linux-dev", "windows-fixture": "win-dev"}}
    print("hostname " + hosts[sys.argv[-1]] + ".example.ts.net")
    sys.exit(0)
state = Path({str(h.state)!r})
if sys.argv[-2] == "windows-fixture":
    home = state / "windows-home"
    command = sys.argv[-1]
    if command == "dos-win-mcp attach":
        sys.exit(subprocess.run(["/usr/bin/python3", "-I", {str(desktop)!r}],
                                cwd=home).returncode)
    cleanup = Path({str(cleanup)!r})
    encoded = base64.b64encode(cleanup.read_bytes()).decode("ascii")
    if command == f'''python -IS -c "exec(__import__('base64').b64decode('{{encoded}}'))"''':
        sys.exit(subprocess.run(["/usr/bin/python3", "-IS", str(cleanup)], cwd=home,
                                env=dict(os.environ, HOME=str(home))).returncode)
    child = ["/usr/bin/python3", "-I", {str(h.ROOT / "tests/fixture_windows_runner.py")!r},
             {str(h.ROOT / "scripts/subfloor-dev-runner")!r}, str(home), {str(log)!r}]
    sys.exit(subprocess.run(child).returncode)
head = sys.stdin.buffer.readline()
with open({str(log)!r}, "a") as out:
    out.write(json.dumps(dict(json.loads(head), platform="linux")) + "\\n")
run = subprocess.run([{str(h.ROOT / "tests/fixture-dev")!r}] + sys.argv[1:], input=head + sys.stdin.buffer.read())
sys.exit(run.returncode)
""")
    script.chmod(0o700)
    h.env["SF_DEV_SSH"] = str(script)


def calls(h, **match):
    path = h.state.parent / "runner-calls.jsonl"
    rows = [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []
    return [r for r in rows if all(r.get(k) == v for k, v in match.items())]


def exercise(h, project, fresh):
    call, cli, sql = h.request, h.cli, h.sql
    pid = project["id"]
    endpoint = f"projects/{pid}/environments"
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)

    def register(name, platform, address, runner, home):
        machine = cli("env", "register", pid, "--name", name, "--address", address,
                      "--platform", platform, "--runner", runner)["id"]
        subprocess.run(["scripts/subfloor-dev-runner", "--pair", machine], check=True, capture_output=True,
                       env={"PATH": os.environ["PATH"], "HOME": str(h.state / home)})
        return machine

    linux = register("Shared Linux", "linux", "linux-dev", "runner-fixture", "dev-home")
    win = register("Windows dev", "windows", "win-dev", "windows-fixture", "windows-home")
    home = h.state / "windows-home"
    record = home / "AppData/Local/dos-win-mcp/install.json"
    fault = home / "fault"

    def target(machine, remote=None):
        return next(t for t in call(endpoint, remote=remote)["environments"] if t["id"] == machine)

    def machine(machine_id):
        return next(m for m in call("machines")["machines"] if m["id"] == machine_id)

    def line(remote=None):
        lines = target(win, remote)["components"]
        assert len(lines) == 1 and lines[0]["id"] == "dos-win-mcp" and lines[0]["pack"] == "windows", lines
        return lines[0]

    def items():
        return [(i["area"], i["source"], i["level"]) for i in call("attention")["items"]]

    def check(machine_id=win, remote=None):
        """Check, then wait for the background upkeep the Check started."""
        observed = call(f"{endpoint}/{machine_id}/check", {}, remote=remote)["observation"]
        assert observed["available"] is True and observed["runner"] is True, observed
        if machine_id == win:
            until(lambda: line()["label"] != "Installing", timeout=60)
        return observed

    def relist():
        sql("UPDATE component_listings SET checked_at=now()-interval '1 hour'")

    def installed():
        return json.loads(record.read_text())["version"] if record.exists() else None

    def pinned():
        return call("components")["components"][0]["pinned"]

    # Each dev target is active when the pool discovers it. Check Linux
    # before switching away: its saved assignment then becomes dormant.
    upstream.publish("0.5.0")
    cli("env", "configure", pid, linux, "--revision", "1", "--verify", "echo check", "--activate")
    assert testbox.designate(h, "linux-dev") == linux
    observed = check(linux)
    assert observed["components"] == {"playwright-browsers": {"version": None}} and "components" not in target(linux)
    assert not calls(h, platform="linux", operation="component") and calls(h, platform="linux", operation="status")
    assert not upstream.downloads and sql(f"SELECT count(*) FROM component_installs WHERE machine_id='{linux}'") == "0"
    print("✓ A Linux machine never gets the Windows component", flush=True)

    cli("env", "configure", pid, win, "--revision", "1", "--pack", "windows", "--verify", "echo check", "--activate")
    assert testbox.designate(h, "win-dev") == win
    assert target(win)["pack_versions"] == {"windows": 2}
    windows = next(p for p in call(endpoint)["packs"] if p["id"] == "windows")
    assert windows["version"] == 2 and "desktop control" in windows["summary"]
    assert pinned()["version"] == "0.5.0" and pinned()["source"] == "bundled"
    assert all(t["id"] != linux for t in call(endpoint)["environments"])
    call("components", remote=h.USER, status=403)

    # The bundled pin's recorded SHA-256 is that of the real release, so these
    # fixture bytes are refused before anything reaches the machine.
    check()
    current = line()
    assert current["installed"] is None and current["label"] == "Not installed", current
    assert current["message"] == CHECKSUM, current
    assert upstream.downloads == ["0.5.0"] and not calls(h, op="component") and installed() is None
    assert items() == [("server", "addon-download", "amber")], items()
    assert not list((h.state / "components").rglob(SETUP))
    print("✓ A download that does not match the bundled pin is refused with one fixed message", flush=True)

    # A pin recorded against the fixture release, as a Subfloor release would be.
    fake = upstream.items["0.5.0"]
    sql(f"""UPDATE component_pins SET sha256='{fake["digest"]}',size={len(fake["data"])} WHERE state='current'""")
    sql("UPDATE component_listings SET problem=NULL,problem_version=NULL")
    check()
    current = line()
    assert installed() == current["installed"] == current["pinned"] == "0.5.0", current
    assert current["label"] == "Ready" and current["level"] == "good" and current["message"] == "", current
    sent = calls(h, op="component")
    assert [(c["version"], c["size"]) for c in sent] == [("0.5.0", len(fake["data"]))]
    setup = calls(h, op="setup")
    assert setup[0]["args"][:4] == ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/MODE=quiet"], setup
    assert not any(a.startswith("/PORT=") for a in setup[0]["args"]), "8765 was free"
    assert items() == [], items()
    observed = machine(win)["observation"]["components"]
    assert observed == {"dos-win-mcp": {"version": "0.5.0", "desktop": "ready", "elevated": False},
                        "playwright-browsers": {"version": None}}
    assert machine(win)["components"][0]["installed"] == "0.5.0"
    until(lambda: sql(f"SELECT ready FROM box_desktop_proofs WHERE machine_id='{win}'") == "t",
          "the desktop click and picture proof")
    assert sql(f"SELECT outcome FROM component_installs WHERE machine_id='{win}'") == "installed"
    cached = h.state / "components/dos-win-mcp/0.5.0" / SETUP
    assert cached.read_bytes() == fake["data"] and cached.stat().st_mode & 0o077 == 0
    test = call(f"{endpoint}/{win}/test", {"revision": target(win)["settings_revision"],
                                           "machine_revision": target(win)["revision"], "pack": "windows"})
    assert test["status"] == "passed" and test["observed"].endswith(" / dos-win-mcp 0.5.0"), test
    print("✓ First install sends the verified installer once and shows 0.5.0 in machine status and Add-ons", flush=True)

    check()
    assert len(calls(h, op="component")) == 1 and upstream.downloads == ["0.5.0", "0.5.0"]
    print("✓ Already current: nothing is downloaded or sent", flush=True)

    upstream.publish("0.5.1")
    relist()
    check()
    assert installed() == line()["installed"] == "0.5.1" and line()["label"] == "Ready"
    assert pinned()["source"] == "adopted" and pinned()["pinned_by"] == "auto"
    assert items() == []
    print("✓ A patch release within the pinned minor is adopted and installed at Check", flush=True)

    upstream.publish("0.6.0")
    relist()
    check()
    current = line()
    assert installed() == current["installed"] == current["pinned"] == "0.6.0" and current["newer"] is None
    assert items() == [], items()
    assert len(calls(h, op="component")) == 3 and upstream.downloads.count("0.6.0") == 1
    call(f"projects/{pid}/members", {"login": h.USER, "role": "admin"})
    member = line(remote=h.USER)
    assert "newer" not in member and "revision" not in member and "download" not in member, member
    call("components/dos-win-mcp/adopt", {"platform": "windows", "version": "0.6.0"},
         remote=h.USER, status=403)
    call("components/dos-win-mcp/adopt", {"platform": "windows", "version": "0.7.0"}, status=400)
    call("components/dos-win-mcp/adopt", {"platform": "windows", "version": "0.6.0;x"}, status=400)
    print("✓ A pool box adopts a verified minor automatically and only the owner can change a pin", flush=True)

    call("components/dos-win-mcp/adopt", {"platform": "windows", "version": "0.6.0"})
    # The same choice from another window, whatever it had seen.
    call("components/dos-win-mcp/adopt", {"platform": "windows", "version": "0.6.0", "revision": 1})
    assert pinned()["version"] == "0.6.0" and pinned()["pinned_by"] == "auto"
    assert "newer" in line() and line()["newer"] is None and items() == []
    check()
    assert installed() == line()["installed"] == "0.6.0" and len(calls(h, op="component")) == 3
    assert sorted(p.name for p in (h.state / "components/dos-win-mcp").iterdir()) == ["0.5.1", "0.6.0"]
    print("✓ An already adopted release is idempotent and older downloads are pruned", flush=True)

    fault.write_text("busy")
    upstream.publish("0.6.1")
    relist()
    check()
    current = line()
    assert installed() == current["installed"] == "0.6.0" and current["pinned"] == "0.6.1"
    assert current["label"] == "Update waiting" and current["message"] == POSTPONED, current
    assert items() == []
    fault.unlink()
    check()
    assert installed() == "0.6.1" and upstream.downloads.count("0.6.1") == 1
    print("✓ Setup exit 7 postpones the update; the next Check installs it from the cache", flush=True)

    fault.write_text("unsigned")
    upstream.publish("0.6.2")
    relist()
    check()
    current = line()
    assert installed() == current["installed"] == "0.6.1" and current["message"] == SIGNER, current
    assert items() == [("server", "addon-install", "amber")], items()
    assert len(calls(h, op="setup", version="0.6.2")) == 0
    fault.write_text("failed")
    check()
    current = line()
    assert installed() == "0.6.1" and current["message"] == FAILED, current
    private = json.dumps([call(endpoint), call("machines"), call("attention"), call("components")])
    for text in ("private tool text", "private:", "private warning", "ERROR"):
        assert text not in private, text
    fault.write_text("malformed")
    check()
    message = line()["message"]
    assert "unreadable answer" in message and "example Windows runner returned a broken receipt" in message, message
    assert "[redacted secret]" in message and "ghp_" not in message and installed() == "0.6.1", message
    fault.unlink()
    check()
    assert installed() == line()["installed"] == "0.6.2" and items() == []
    print("✓ A wrong signer and a failed setup install nothing and say so in one fixed line", flush=True)

    installs = len(calls(h, op="setup"))
    upstream.publish("0.6.3", sums="0" * 64)
    relist()
    check()
    current = line()
    assert installed() == current["pinned"] == "0.6.2" and current["label"] == "Ready", current
    assert current["download"] == CHECKSUM and items() == [("server", "addon-download", "amber")]
    assert "download" not in line(remote=h.USER)
    assert not list((h.state / "components/dos-win-mcp").glob("0.6.3/*"))
    del upstream.items["0.6.3"]
    upstream.publish("0.6.4", digest="0" * 64)
    relist()
    check()
    assert line()["download"] == CHECKSUM and pinned()["version"] == "0.6.2"
    assert upstream.downloads.count("0.6.4") == 1
    relist()
    check()
    assert upstream.downloads.count("0.6.4") == 1, "a refused release is not fetched again"
    assert len(calls(h, op="setup")) == installs
    del upstream.items["0.6.4"]
    print("✓ A sums or digest mismatch is refused once with one fixed message; nothing is installed", flush=True)

    upstream.stop()
    relist()
    observed = check()
    assert observed["components"]["dos-win-mcp"]["version"] == "0.6.2"
    current = line()
    assert current["label"] == "Ready" and current["download"] == UNREACHABLE, current
    assert items() == [("server", "addon-download", "amber")], items()
    assert machine(win)["observation"]["available"] is True
    upstream.start()
    relist()
    check()
    assert "download" not in line() and items() == []
    print("✓ With the download host unreachable the machine stays usable and one amber item shows", flush=True)

    fault.write_text("elevated")
    check()
    assert line()["message"] == ELEVATED and line()["label"] == "Administrator"
    fault.write_text("stopped")
    check()
    assert line()["message"] == SIGN_IN and line()["label"] == "Not running"
    fault.unlink()
    check()

    windows_check(h, pid, fresh["id"], win, home)
    import components_runner
    components_runner.exercise(h.ROOT)
    screens(h, pid, win)


def windows_check(h, pid, previous, win, home):
    """The native runner owns its files. The fixture has no POSIX guest shell."""
    import test_files
    # A previous host stopped after sending part of another project's input.
    old = home / ".sf-tests" / previous[:8]
    (old / "s").mkdir(parents=True)
    (old / "s/part").write_bytes(b"previous project")
    stale_checkout = home / ".sf" / f"checkout-{previous}"
    stale_checkout.mkdir(parents=True)
    (stale_checkout / "example.txt").write_text("example leftover checkout")
    h.sql(f"INSERT INTO test_file_copies(project_id,machine_id) VALUES ('{previous}','{win}')")
    test_files.put(h, pid, "private.rfa", b"private sample")
    long = Path(*(["example-" + "x" * 60] * 5), "example.txt")
    sample = h.repo / long
    sample.parent.mkdir(parents=True, exist_ok=True)
    sample.write_text("example long path\n")
    subprocess.run(["git", "-C", str(h.repo), "add", "--", str(long)], check=True)
    subprocess.run(["git", "-C", str(h.repo), "-c", "user.name=example", "-c", "user.email=example@example.test",
                    "commit", "-qm", "Add example long path"], check=True)
    root = h.state / "fixture-boxes"
    hold = home / "hold-check"
    (root / "no-ssh").touch()
    # From here on over a connection the owner approved.
    h.sql(f"UPDATE dev_machines SET address='win-dev.example.ts.net' WHERE id='{win}'")
    (h.state / "dev_ssh_config").write_text(
        "# subfloor-dev windows-fixture tailscale windows win-dev.example.ts.net name=Studio\n"
        "Host windows-fixture\n    HostName win-dev.example.ts.net\n    User sfdev\n    IdentityFile ~/.ssh/example\n")
    check = f"projects/{pid}/environments/{win}/check"
    state = lambda: h.sql(f"SELECT state,revision,look,upkeep FROM test_boxes WHERE machine_id='{win}'")

    def mark(**look):
        h.sql(f"""UPDATE test_boxes SET state='needs_look',revision=revision+1,look='{json.dumps(look)}'
                  WHERE machine_id='{win}'""")

    def asked():
        """Every shared operation answers with one sentence and changes nothing."""
        before = state()
        revision = int(before.split("|")[1])
        machine = int(h.sql(f"SELECT revision FROM dev_machines WHERE id='{win}'"))
        for path, body in (("/upkeep", {"revision": revision, "task": "prepare"}),
                           ("/upkeep", {"revision": revision, "task": "update"}),
                           ("/recheck", {"revision": revision}),
                           ("", {"revision": machine})):
            said = h.request(f"machines/{win}/test-box{path}", body, status=409)["error"]
            assert said.startswith("Use the approved Windows connection"), (path, said)
        assert state() == before

    try:
        # What a prepare over the shared route left behind, then the owner's check.
        asked()
        mark(reason="setup", upkeep="prepare", at=1, repair="blocked", login_refused=True,
             note="The test box refused the connection. Check its Tailscale SSH rule and account.")
        assert h.request(check, {})["observation"]["runner"] is True
        assert state().startswith("idle|")
        mark(reason="changes", residue=["path added: /tmp/example"], credentials=[])
        asked()
        assert h.request(check, {})["observation"]["runner"] is True
        assert state().startswith("idle|")
        mark(reason="setup", upkeep="prepare", at=1, repair="blocked")
        hold.touch()
        job = h.request(f"projects/{pid}/runs", {"kind": "build", "prompt": "Correct the arithmetic",
                                              "selection": {"provider": "codex", "workload": "medium"}})
        until((home / "checking").exists)
        assert not old.exists()
        assert not stale_checkout.exists()
        # The host keeps the reservation in memory and marks the durable
        # lease for return before dispatch so a restart can release it.
        assert h.sql(f"SELECT holder_kind||':'||phase FROM box_leases WHERE machine_id='{win}'") == "upkeep:releasing"
        assert h.sql(f"SELECT 1 FROM test_file_copies WHERE machine_id='{win}'") == "1"
        h.request(f"projects/{pid}/environments/{win}/check", {}, status=409, timeout=10)
        hold.unlink()
        done = h.wait_for(job, "verified")
        assert done["machine_id"] == win and "verified with Windows runner" in done["verification"]
        assert not h.sql(f"SELECT 1 FROM box_leases WHERE machine_id='{win}'")
        assert not (home / ".sf-tests" / pid[:8]).exists()
        assert not h.sql(f"SELECT 1 FROM test_file_copies WHERE machine_id='{win}'")
        assert not h.sql(f"SELECT 1 FROM box_repairs WHERE machine_id='{win}'")
        assert h.sql(f"SELECT state FROM test_boxes WHERE machine_id='{win}'") == "idle"
    finally:
        hold.unlink(missing_ok=True)
        (root / "no-ssh").unlink()
    print("✓ The paired Windows runner holds its checkout during the check and clears Test files on return",
          flush=True)


def screens(h, pid, win):
    """The Add-ons line and the attention item, in light, dark and on a phone."""
    fixture = json.dumps(dict(project=pid, machine=win))
    fault = h.state / "windows-home/fault"

    def check():
        h.sql("UPDATE component_listings SET checked_at=now()-interval '1 hour'")
        h.request(f"projects/{pid}/environments/{win}/check", {})
        until(lambda: all(line["label"] != "Installing" for t in h.request(f"projects/{pid}/environments")["environments"]
                          for line in t.get("components", [])), timeout=60)

    fault.write_text("busy")
    upstream.publish("0.6.5")
    check()
    subprocess.run(["node", "tests/components.mjs", str(h.port), "waiting", fixture], check=True, timeout=180)
    fault.unlink()
    check()
    upstream.publish("0.7.0")
    check()
    assert [i["source"] for i in h.request("attention")["items"]] == []
    subprocess.run(["node", "tests/components.mjs", str(h.port), "current", fixture], check=True, timeout=180)
    print("✓ Add-ons and Server show the current pool desktop in light, dark and phone", flush=True)
