"""Only run via integration.py --browser-pack, with its disposable host and database.

A loopback fake of the npm registry and Playwright's download host stands in
for every download host. Each "browser" is a copy of /usr/bin/true, so ldd
reads real libraries and nothing like a browser ever starts. The fake Linux
dev account runs the real runner; the test boxes are folders behind the fake
tailnet. Nothing is downloaded from the internet.
"""
import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import threading
import time
import zipfile

from fleet import until

NOT_IN_BUILD = "The Browser add-on is not available in this build yet."
LIBRARIES = ("Chrome needs nss, atk, cups, libdrm, mesa (gbm), libxkbcommon, pango and alsa-lib on this machine; "
             "ask DevOps to install them.")
NO_START = "Chrome did not start on this machine. Install its pending system updates, then test again."
RUNNER = ("This machine's dev runner cannot prepare the browsers. Replace it with this server's "
          "scripts/subfloor-dev-runner. A Mac needs Apple silicon.")
NO_BROWSERS = "Playwright 1.54.0, which this project uses, has no browsers the server can verify."
FIRST_USE = "Hashed on its first download: Playwright publishes no checksums for its browsers."
CHECKSUM = "The download did not match its checksum. Nothing was installed."
UNREACHABLE = "Add-on downloads could not be reached. The installed version keeps working."
BOX_READY = ("Playwright's browsers are in /opt/subfloor/browser; every command there gets "
             "PLAYWRIGHT_BROWSERS_PATH and SF_CHROME.")
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
TRUE = Path("/usr/bin/true").read_bytes()


def sha(data):
    return hashlib.sha256(data).hexdigest()


def archive(files):
    """A zip like Playwright's: folders, executables and one relative link."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in files.items():
            info = zipfile.ZipInfo(name, (2024, 1, 1, 0, 0, 0))
            if isinstance(data, tuple):
                info.external_attr = (0o120777 << 16)
                z.writestr(info, data[0])
            else:
                info.external_attr = ((0o100755 if data in (TRUE, broken()) else 0o100644) << 16)
                z.writestr(info, data)
    return out.getvalue()


def broken():
    """/usr/bin/true needing a library no machine has."""
    return TRUE.replace(b"libc.so.6", b"libq.so.6")


class Npm:
    """npm's dist-tags, version records and tarballs, and the browser CDN."""

    def __init__(self):
        self.items = {}
        self.downloads = []
        self.server = None
        self.port = 0

    def publish(self, version, revision, chrome="140.0.7339.16", *, integrity=None):
        builds = {"browsers": [
            {"name": "chromium", "revision": revision, "browserVersion": chrome, "installByDefault": True},
            {"name": "chromium-headless-shell", "revision": revision, "browserVersion": chrome},
            {"name": "firefox", "revision": "1490", "browserVersion": "142.0"},
            {"name": "ffmpeg", "revision": "1011"}, {"name": "winldd", "revision": "1007"}]}
        tgz = io.BytesIO()
        with tarfile.open(fileobj=tgz, mode="w:gz") as t:
            for name, body in (("package/package.json", json.dumps({"name": "playwright-core", "version": version})),
                               ("package/browsers.json", json.dumps(builds))):
                data = body.encode()
                info = tarfile.TarInfo(name)
                info.size = len(data)
                t.addfile(info, io.BytesIO(data))
        tgz = tgz.getvalue()
        files = {
            f"/cft/{chrome}/linux64/chrome-linux64.zip": archive({
                "chrome-linux64/": b"", "chrome-linux64/chrome": TRUE, "chrome-linux64/locales/en-US.pak": b"pak",
                "chrome-linux64/chrome-wrapper": ("chrome",)}),
            f"/cft/{chrome}/linux64/chrome-headless-shell-linux64.zip": archive({
                "chrome-headless-shell-linux64/chrome-headless-shell": TRUE}),
            "/ffmpeg/1011/ffmpeg-linux.zip": archive({"ffmpeg-linux": TRUE}),
            f"/cft/{chrome}/win64/chrome-win64.zip": archive({"chrome-win64/chrome.exe": TRUE}),
            f"/cft/{chrome}/win64/chrome-headless-shell-win64.zip": archive({
                "chrome-headless-shell-win64/chrome-headless-shell.exe": TRUE}),
            "/ffmpeg/1011/ffmpeg-win64.zip": archive({"ffmpeg-win64.exe": TRUE}),
            "/winldd/1007/winldd-win64.zip": archive({"PrintDeps.exe": TRUE}),
        }
        if tuple(map(int, version.split("."))) < (1, 57, 0):
            # Playwright's own Chromium, before Chrome for Testing.
            files = {
                f"/chromium/{revision}/chromium-linux.zip": archive({"chrome-linux/chrome": TRUE}),
                f"/chromium/{revision}/chromium-headless-shell-linux.zip": archive({"chrome-linux/headless_shell": TRUE}),
                "/ffmpeg/1011/ffmpeg-linux.zip": files["/ffmpeg/1011/ffmpeg-linux.zip"],
            }
        self.items[version] = dict(tgz=tgz, chrome=chrome, revision=revision, files=files,
                                   integrity=integrity or "sha512-" + base64.b64encode(hashlib.sha512(tgz).digest()).decode())
        return self.items[version]

    @property
    def origin(self):
        return f"http://127.0.0.1:{self.port}"

    def start(self):
        npm = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                path = self.path.split("?", 1)[0]
                if path == "/-/package/playwright-core/dist-tags":
                    tags = {"next": "9.0.0-alpha-2026", "beta": "9.0.0-beta-1"}
                    if npm.items:
                        tags["latest"] = max(npm.items, key=lambda v: tuple(map(int, v.split("."))))
                    return self.send(200, json.dumps(tags).encode())
                if m := re.fullmatch(r"/playwright-core/([0-9.]+)", path):
                    item = npm.items.get(m[1])
                    if not item:
                        return self.send(404, b"{}")
                    return self.send(200, json.dumps({"name": "playwright-core", "version": m[1], "dist": {
                        "integrity": item["integrity"],
                        "tarball": f"https://registry.npmjs.org/playwright-core/-/playwright-core-{m[1]}.tgz"}}).encode())
                if m := re.fullmatch(r"/playwright-core/-/playwright-core-([0-9.]+)\.tgz", path):
                    npm.downloads.append("package " + m[1])
                    return self.send(200, npm.items[m[1]]["tgz"])
                # The archive host answers with a redirect, as Playwright's CDN
                # does: Chrome for Testing to Google's bucket, ffmpeg to its
                # Microsoft host. Any other path is not found.
                for pattern, target in ((r"/builds(/cft/.+)", "/chrome-for-testing-public"),
                                        (r"/dbazure/download/playwright/builds(/(?:chromium|ffmpeg|winldd)/.+)", "/microsoft")):
                    if (m := re.fullmatch(pattern, path)) and any(m[1] in i["files"] for i in npm.items.values()):
                        self.send_response(302)
                        self.send_header("Location", target + m[1] + "?sig=fixture")
                        self.send_header("Content-Length", "0")
                        self.end_headers()
                        return
                if m := re.fullmatch(r"/(?:chrome-for-testing-public|microsoft)(/.+)", path):
                    found = [i["files"][m[1]] for i in npm.items.values() if m[1] in i["files"]]
                    if found:
                        npm.downloads.append(m[1])
                        return self.send(200, found[-1])
                self.send(404, b"")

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


upstream = Npm()


def install(h):
    """Before the daemon starts: the fake download hosts, SSH and tailnet."""
    import components
    import testbox
    components.install(h)
    components.upstream.stop()
    testbox.install(h)
    # The dev VMs are tag:sf-test devices on the same fake tailnet as the boxes.
    status = h.state.parent / "testbox/status.json"
    listed = json.loads(status.read_text())
    for name, os_name in (("linux-dev", "linux"), ("win-dev", "windows")):
        listed["Peer"][name] = {"HostName": name, "DNSName": name + ".example.ts.net.", "OS": os_name,
                                "Tags": ["tag:sf-test"], "Online": True}
    status.write_text(json.dumps(listed))
    upstream.start()
    h.env["SF_COMPONENTS_UPSTREAM"] = upstream.origin
    h.env["SF_COMPONENTS_PINS"] = str(test_pins(h.state.parent / "test-pins.json"))


def test_pins(path):
    """The shipped pin list with the browsers pin as a release leaves it before
    a maintainer records it: Playwright 1.57.0, every value a placeholder. The
    hosts, paths and folders stay the shipped templates. The server reads it
    only while its downloads go to this loopback fake."""
    pins = json.loads((Path(__file__).parent.parent / "src/runner/components.json").read_text())
    for entry in [c for c in pins["components"] if c["id"] == "playwright-browsers"]:
        entry["version"] = "1.57.0"
        entry["source"]["integrity"] = "placeholder"
        for item in entry["source"]["archives"]:
            item.update(revision="placeholder", size=0, sha256="placeholder")
            if "browser_version" in item:
                item["browser_version"] = "placeholder"
    path.write_text(json.dumps(pins))
    return path


def calls(h, **match):
    path = h.state.parent / "runner-calls.jsonl"
    rows = [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []
    return [r for r in rows if all(r.get(k) == v for k, v in match.items())]


def exercise(h, project, fresh):
    call, cli, sql = h.request, h.cli, h.sql
    pid, local = project["id"], project["machine_id"]
    url = f"projects/{pid}"
    endpoint = url + "/environments"
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)

    def register(name, platform, address, runner, home):
        machine = cli("env", "register", pid, "--name", name, "--address", address,
                      "--platform", platform, "--runner", runner)["id"]
        subprocess.run(["scripts/subfloor-dev-runner", "--pair", machine], check=True, capture_output=True,
                       env={"PATH": "/usr/bin:/bin", "HOME": str(h.state / home)})
        return machine

    def target(machine, remote=None):
        return next(t for t in call(endpoint, remote=remote)["environments"] if t["id"] == machine)

    def lines(machine, remote=None):
        return [l for l in target(machine, remote).get("components", []) if l["id"] == "playwright-browsers"]

    def line(machine=local, remote=None):
        found = lines(machine, remote)
        assert len(found) == 1 and found[0]["pack"] == "browser", found
        return found[0]

    def items():
        return [(i["area"], i["source"], i["level"]) for i in call("attention")["items"]]

    def check(machine=local):
        observed = call(f"{endpoint}/{machine}/check", {})["observation"]
        assert observed["available"] is True and observed["runner"] is True, observed
        # The background upkeep lists releases first; a placeholder line never shows Preparing.
        platform = target(machine)["platform"]
        until(lambda: sql("SELECT count(*) FROM component_listings WHERE component='playwright-browsers' "
                          f"AND platform='{platform}' AND checked_at > now()-interval '10 minutes'"), lambda n: n == "1", timeout=30)
        until(lambda: line(machine)["label"], lambda label: label != "Preparing", timeout=90)
        return observed

    def relist():
        sql("UPDATE component_listings SET checked_at=now()-interval '1 hour'")

    def pinned(platform="linux"):
        return next(c for c in call("components")["components"]
                    if c["id"] == "playwright-browsers" and c["platform"] == platform)

    def configure(machine, packs, **extra):
        t = target(machine)
        body = {"action": "configure", "id": machine, "revision": t["settings_revision"], "packs": packs,
                "verify": extra.pop("verify", t.get("verify") or "true"), "activate": machine == local}
        call(endpoint, {**body, **extra})

    def test(machine, pack="browser"):
        t = target(machine)
        return call(f"{endpoint}/{machine}/test", {"revision": t["settings_revision"],
                                                   "machine_revision": t["revision"], "pack": pack})

    local_root = h.state / "components/browser"

    # ---- The test pin list's browsers pin carries placeholders: refused with one sentence.
    packs = {p["id"]: p for p in call(endpoint)["packs"]}
    assert packs["browser"]["platforms"] == ["linux", "windows", "macos"] and packs["browser"]["version"] == 1, packs["browser"]
    assert pinned()["pinned"]["version"] == "1.57.0" and pinned()["message"] == NOT_IN_BUILD, pinned()
    assert lines(local) == [], "no line until a project uses the add-on"
    upstream.publish("1.58.0", "1190")
    configure(local, ["linux", "browser"], verify=h.CHECK)
    check()
    current = line()
    assert (current["label"], current["level"], current["message"]) == ("Not available", "warn", NOT_IN_BUILD), current
    assert current["installed"] is None and current["newer"] == "1.58.0", current
    assert current["name"] == "Chrome for Testing" and current["program"] == "Playwright", current
    assert upstream.downloads == [] and not local_root.exists()
    print("✓ The placeholder pin is refused with its fixed message; nothing is downloaded", flush=True)

    # ---- The owner's Use hashes 1.58.0 on its first download; Check prepares Local.
    call(f"projects/{pid}/members", {"login": h.USER, "role": "admin"})
    call("components/playwright-browsers/adopt", {"platform": "linux", "version": "1.58.0", "revision": current["revision"]},
         remote=h.USER, status=403)
    call("components/playwright-browsers/adopt", {"platform": "linux", "version": "1.58.0", "revision": current["revision"]})
    assert pinned()["pinned"]["version"] == "1.58.0" and pinned()["pinned"]["source"] == "adopted"
    assert pinned()["message"] == "" and pinned()["cached"] is True
    fetched = list(upstream.downloads)
    assert fetched[0] == "package 1.58.0" and len(fetched) == 4, fetched
    check()
    current = line()
    assert (current["installed"], current["label"], current["level"]) == ("1.58.0", "Ready", "good"), current
    assert current["note"] == FIRST_USE and "note" not in line(remote=h.USER)
    folder = local_root / "1.58.0"
    chrome = folder / "chromium-1190/chrome-linux64/chrome"
    assert chrome.read_bytes() == TRUE and chrome.stat().st_mode & 0o777 == 0o755
    assert (folder / "chromium-1190/chrome-linux64/chrome-wrapper").readlink() == Path("chrome")
    assert (folder / "chromium_headless_shell-1190/INSTALLATION_COMPLETE").exists()
    assert (folder / "ffmpeg-1011/ffmpeg-linux").exists()
    assert sorted(p.name for p in local_root.iterdir()) == ["1.58.0"]
    assert target(local)["observation"]["components"] == {"playwright-browsers": {"version": "1.58.0"}}
    assert "browser" in target(local)["observation"]["tools"]
    receipt = test(local)
    assert receipt["status"] == "passed" and receipt["observed"] == "Playwright 1.58.0 / Chrome 140.0.7339.16", receipt
    assert items() == [], items()
    print("✓ First prepare on Local: hashed on first download, unpacked, line Ready, setup test passes", flush=True)

    installs = sql("SELECT count(*) FROM component_installs")
    before = len(upstream.downloads)
    relist()
    check()
    assert len(upstream.downloads) == before and sql("SELECT count(*) FROM component_installs") == installs
    print("✓ Already current: nothing is fetched or unpacked again", flush=True)

    # ---- A Linux dev account gets the same verified archives over the runner.
    linux = register("Shared Linux", "linux", "linux-dev", "runner-fixture", "dev-home")
    configure(linux, ["linux", "browser"])
    check(linux)
    assert line(linux)["installed"] == "1.58.0" and line(linux)["label"] == "Ready", line(linux)
    sent = calls(h, platform="linux", operation="component")
    assert [(c["id"], c["version"], [a["name"] for a in c["archives"]]) for c in sent] == \
        [("playwright-browsers", "1.58.0", ["chromium", "chromium-headless-shell", "ffmpeg"])], sent
    assert len(upstream.downloads) == before, "the server's cache serves every machine"
    remote = h.state / "dev-home/.config/subfloor-next/components/browser/1.58.0"
    assert (remote / "chromium-1190/chrome-linux64/chrome").read_bytes() == TRUE
    receipt = test(linux)
    assert receipt["status"] == "passed" and receipt["observed"] == "Playwright 1.58.0 / Chrome 140.0.7339.16", receipt
    print("✓ A Linux dev runner gets the verified archives from the server's cache and passes its setup test",
          flush=True)

    # A check on the dev runner gets a short TMPDIR: Chrome's singleton socket
    # lives under it, and a long home path exceeds the Unix socket limit.
    runner_check = ('test -n "$TMPDIR" && test "${#TMPDIR}" -le 40 && test -w "$TMPDIR"\n'
                    'test "$SF_CHROME" = "$PLAYWRIGHT_BROWSERS_PATH/chromium-1190/chrome-linux64/chrome"\n'
                    '"$SF_CHROME"\n')
    assert len(str(remote)) > 60, "the fixture home is long enough to matter"
    configure(linux, ["linux", "browser"], verify=runner_check + h.CHECK, activate=True)
    checked = h.wait_for(call(url + "/runs", {"kind": "build", "prompt": "Correct addition"}), "verified",
                         timeout=120)
    assert "Check exit 0" in checked["verification"], checked["verification"]
    print("✓ A check on the dev runner gets a TMPDIR short enough for Chrome's socket", flush=True)

    # ---- Checks and Live drive see the variables and the browser; proof lands.
    env_check = ('test "$PLAYWRIGHT_BROWSERS_PATH" = /opt/subfloor/browser/1.58.0\n'
                 'test "$PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD" = 1 && test "$SF_PLAYWRIGHT_VERSION" = 1.58.0\n'
                 'test "$SF_CHROME" = /opt/subfloor/browser/1.58.0/chromium-1190/chrome-linux64/chrome\n'
                 '"$SF_CHROME" && test -f "$PLAYWRIGHT_BROWSERS_PATH/ffmpeg-1011/INSTALLATION_COMPLETE"\n'
                 '! touch "$PLAYWRIGHT_BROWSERS_PATH/written" 2>/dev/null\n')
    if Path("/etc/fonts").is_dir():
        # Chrome renders a check's screenshots with the machine's fonts, as in Live drive.
        env_check += "test -d /etc/fonts\n"
    drive = (env_check + f"echo {base64.b64encode(PNG).decode()} | base64 -d > \"$SF_PROOF_DIR/answer.png\"\n"
             'printf trace > "$SF_PROOF_DIR/trace.zip"\necho "Live result: chrome ran"\n')
    configure(local, ["linux", "browser"], verify=env_check + h.CHECK, live_drive=drive)
    run = h.wait_for(call(url + "/runs", {"kind": "build", "prompt": "Exercise the calculator",
                                          "selection": {"provider": "claude", "workload": "medium", "model": "sonnet"},
                                          "reviewer": {"provider": "codex", "workload": "big", "model": "standard"},
                                          "live_drive": True}), "verified", timeout=120)
    rounds = run["delivery"]["rounds"]
    assert rounds and rounds[-1]["drive"]["passed"], rounds[-1]
    proofs = rounds[-1]["drive"]["proofs"]
    assert [p["name"] for p in proofs] == [f"drive-{len(rounds)}-answer.png"], proofs
    assert rounds[-1]["drive"]["omitted"], "the trace stays out of proof"
    assert call("outputs/" + proofs[0]["id"], raw=True)[1] == PNG
    print("✓ A check and Live drive see the four variables and the read-only browser; proof is captured, "
          "the trace is not", flush=True)

    # ---- The project's lockfile names another Playwright: it is fetched, beside the pin.
    lock = {"lockfileVersion": 3, "packages": {"": {"devDependencies": {"@playwright/test": "1.56.0"}},
                                               "node_modules/playwright-core": {"version": "1.56.0"}}}
    git = ["git", "-c", "user.name=Test", "-c", "user.email=test@example.test", "-c", "core.hooksPath=/dev/null"]
    (h.repo / "web").mkdir()

    def pin(version):
        lock["packages"]["node_modules/playwright-core"]["version"] = version
        (h.repo / "web/package-lock.json").write_text(json.dumps(lock))
        subprocess.run(git + ["add", "web/package-lock.json"], cwd=h.repo, check=True)
        subprocess.run(git + ["commit", "-qm", "Pin Playwright " + version], cwd=h.repo, check=True)

    def built(expected="verified", **extra):
        return h.wait_for(call(url + "/runs", {"kind": "build", "prompt": "Correct addition", **extra}), expected,
                          timeout=120)

    upstream.publish("1.56.0", "1185", "139.0.7258.5")
    pin("1.56.0")
    older = ('test "$PLAYWRIGHT_BROWSERS_PATH" = /opt/subfloor/browser/1.56.0\n'
             'test "$SF_PLAYWRIGHT_VERSION" = 1.56.0\n'
             'test "$SF_CHROME" = /opt/subfloor/browser/1.56.0/chromium-1185/chrome-linux/chrome\n'
             '"$SF_CHROME" && test -f "$PLAYWRIGHT_BROWSERS_PATH/chromium_headless_shell-1185/INSTALLATION_COMPLETE"\n'
             '! touch "$PLAYWRIGHT_BROWSERS_PATH/written" 2>/dev/null\n')
    before = len(upstream.downloads)
    # Only paths under the mount differ from what the drive above checked.
    live = older + 'echo "Live result: chrome ran"\n'
    configure(local, ["linux", "browser"], verify=older + h.CHECK, live_drive=live)
    run = built(live_drive=True, selection={"provider": "claude", "workload": "medium", "model": "sonnet"},
                reviewer={"provider": "codex", "workload": "big", "model": "standard"})
    assert run["delivery"]["rounds"][-1]["drive"]["passed"], run["delivery"]["rounds"][-1]
    assert upstream.downloads[before:].count("package 1.56.0") == 1 and len(upstream.downloads) == before + 4, \
        upstream.downloads[before:]
    projects = h.state / "components/browser-projects"
    assert sorted(p.name for p in projects.iterdir()) == ["1.56.0"]
    assert sorted(p.name for p in local_root.iterdir()) == ["1.58.0"], "the prepared version stays"
    configure(local, ["linux", "browser"], verify=older + h.CHECK, live_drive="")
    built()
    assert len(upstream.downloads) == before + 4, "a kept version is not fetched again"
    check()
    assert (line()["installed"], line()["label"]) == ("1.58.0", "Ready"), line()

    # The dev runner keeps it beside its own too, and says so.
    configure(linux, ["linux", "browser"], verify=older.replace("/opt/subfloor/browser", str(
        h.state / "dev-home/.config/subfloor-next/components/project-browsers")) + h.CHECK, activate=True)
    sent = len(calls(h, platform="linux", operation="component"))
    built()
    built()
    assert len(calls(h, platform="linux", operation="component")) == sent + 1
    assert (remote / "chromium-1190/chrome-linux64/chrome").exists(), "the prepared version stays"
    check(linux)
    assert target(linux)["observation"]["project_browsers"] == ["1.56.0"], target(linux)["observation"]
    assert line(linux)["installed"] == "1.58.0"
    print("✓ A project lockfile naming another Playwright gets those browsers for its checks and Live drive, "
          "fetched once and kept beside the prepared ones", flush=True)

    # One that cannot be had says so, and the next check tries again.
    pin("1.54.0")
    configure(local, ["linux", "browser"], verify=h.CHECK, live_drive="")
    stopped = built("blocked")
    assert NO_BROWSERS in stopped["verification"], stopped["verification"]
    # A version no check used for a month goes with the next one fetched.
    marker = projects / "1.56.0/browser/1.56.0/.subfloor-component.json"
    old = time.time() - 31 * 86400
    os.utime(marker, (old, old))
    upstream.publish("1.55.0", "1180", "138.0.7204.9")
    pin("1.55.0")
    built()
    assert sorted(p.name for p in projects.iterdir()) == ["1.55.0"]
    pin("1.58.0")
    built()
    print("✓ A version without browsers is named; one unused for a month is removed", flush=True)

    # ---- Missing system libraries: the setup test names what to install.
    chrome.chmod(0o755)
    shutil.copyfile(chrome, h.state / "chrome.good")
    chrome.write_bytes(broken())
    receipt = test(local)
    assert (receipt["status"], receipt["detail"]) == ("failed", LIBRARIES), receipt
    assert target(local)["readiness"]["browser"]["test"]["detail"] == LIBRARIES
    remote_chrome = remote / "chromium-1190/chrome-linux64/chrome"
    remote_chrome.write_bytes(broken())
    receipt = test(linux)
    assert (receipt["status"], receipt["detail"]) == ("failed", LIBRARIES), receipt
    chrome.write_bytes(TRUE)
    remote_chrome.write_bytes(TRUE)
    assert test(local)["status"] == "passed" and test(linux)["status"] == "passed"
    print("✓ Missing system libraries fail the setup test with one fixed message", flush=True)

    # ---- Upstream unreachable: everything keeps working, one amber item.
    upstream.stop()
    relist()
    check()
    current = line()
    assert current["label"] == "Ready" and current["download"] == UNREACHABLE, current
    assert items() == [("server", "addon-download", "amber")], items()
    assert test(local)["status"] == "passed"
    upstream.start()
    relist()
    check()
    assert "download" not in line() and items() == [], items()
    print("✓ With the download hosts unreachable the environment stays usable and one amber item shows",
          flush=True)

    # ---- Test boxes: rolling keeps the host's files; snapshot gets them at every take.
    boxes(h, pid, fresh)

    # ---- A Windows machine gets the Windows builds, from a pin and a cache of their own.
    win = register("Windows dev", "windows", "win-dev", "windows-fixture", "windows-home")
    call(f"{endpoint}/{win}/check", {})
    assert lines(win) == [], "no line until a project uses the add-on"
    before = len(upstream.downloads)
    configure(win, ["windows", "browser"])
    check(win)
    current = line(win)
    assert (current["label"], current["newer"]) == ("Not available", "1.58.0"), current
    call("components/playwright-browsers/adopt", {"platform": "windows", "version": "1.58.0",
                                                  "revision": current["revision"]})
    assert pinned("windows")["pinned"]["version"] == "1.58.0" and pinned("macos")["pinned"]["version"] == "1.57.0"
    check(win)
    assert (line(win)["installed"], line(win)["label"]) == ("1.58.0", "Ready"), line(win)
    fetched = upstream.downloads[before:]
    assert len(fetched) == 5 and not [f for f in fetched if "linux" in f or "mac" in f], fetched
    folder = h.state / "windows-home/.config/subfloor-next/components/browser/1.58.0"
    assert (folder / "chromium-1190/chrome-win64/chrome.exe").read_bytes() == TRUE
    assert (folder / "winldd-1007/PrintDeps.exe").exists() and (folder / "winldd-1007/INSTALLATION_COMPLETE").exists()
    assert sorted(p.name for p in (h.state / "components").iterdir() if p.name.startswith("playwright-browsers")) == \
        ["playwright-browsers", "playwright-browsers-windows"]
    receipt = test(win)
    assert receipt["status"] == "passed" and receipt["observed"] == "Playwright 1.58.0 / Chrome 140.0.7339.16", receipt
    fault = h.state / "windows-home/fault"
    fault.write_text("nochrome")
    receipt = test(win)
    assert (receipt["status"], receipt["detail"]) == ("failed", NO_START), receipt
    fault.unlink()
    assert test(win)["status"] == "passed"
    # A runner from before this add-on: told to replace it, and nothing is sent.
    sent = len(calls(h, operation="component"))
    sql(f"UPDATE dev_machines SET observation=observation #- '{{pack_versions,browser}}' WHERE id='{win}'")
    assert (line(win)["label"], line(win)["message"]) == ("Not available", RUNNER), line(win)
    check(win)
    assert line(win)["label"] == "Ready" and len(calls(h, operation="component")) == sent
    print("✓ A Windows machine gets the Windows builds and its setup test opens a page; an old runner is named",
          flush=True)

    # ---- A pinned hash that no longer matches is refused; nothing changes.
    upstream.publish("1.59.0", "1195", "141.0.7390.3")
    relist()
    check()
    newer = line()["newer"]
    assert newer == "1.59.0", line()
    call("components/playwright-browsers/adopt", {"platform": "linux", "version": "1.59.0", "revision": line()["revision"]})
    item = upstream.items["1.59.0"]
    path = "/cft/141.0.7390.3/linux64/chrome-linux64.zip"
    item["files"][path] = archive({"chrome-linux64/chrome": TRUE, "chrome-linux64/extra": b"changed"})
    cached = h.state / "components/playwright-browsers/1.59.0/chromium.zip"
    cached.unlink()
    check()
    current = line()
    assert (current["installed"], current["pinned"]) == ("1.58.0", "1.59.0"), current
    assert current["label"] == "Update waiting" and current["message"] == CHECKSUM, current
    assert sorted(p.name for p in local_root.iterdir()) == ["1.58.0"] and not cached.exists()
    assert items() == [("server", "addon-download", "amber")], items()
    upstream.publish("1.60.0", "1200", integrity="sha512-" + base64.b64encode(b"0" * 64).decode())
    relist()
    check()
    refused = call("components/playwright-browsers/adopt", {"platform": "linux", "version": "1.60.0", "revision": line()["revision"]},
                   status=502)
    assert refused["error"] == CHECKSUM, refused
    assert pinned()["pinned"]["version"] == "1.59.0"
    print("✓ A hash or npm integrity mismatch is refused with one fixed message; Local keeps 1.58.0",
          flush=True)

    # Back to a good pin for the screens.
    del upstream.items["1.60.0"]
    sql("UPDATE component_listings SET problem=NULL,problem_version=NULL,newer=NULL")
    upstream.publish("1.61.0", "1205", "142.0.7444.2")
    relist()
    call("components/playwright-browsers/adopt", {"platform": "linux", "version": "1.61.0", "revision": line()["revision"]})
    check()
    assert line()["installed"] == "1.61.0" and sorted(p.name for p in local_root.iterdir()) == ["1.61.0"]
    assert target(local)["readiness"]["browser"]["state"] == "stale", "the receipt proved 1.58.0"
    receipt = test(local)
    assert receipt["observed"] == "Playwright 1.61.0 / Chrome 142.0.7444.2", receipt
    assert target(local)["readiness"]["browser"]["state"] == "passed"
    upstream.publish("1.62.0", "1210", "143.0.7499.4")
    relist()
    check()
    assert line()["newer"] == "1.62.0"
    screens(h, pid, local)


def boxes(h, pid, fresh):
    import testbox
    import testbox_snapshots
    api, sql = h.request, h.sql
    endpoint = f"projects/{pid}/environments"
    machine = api(endpoint, {"action": "register", "machine": {"name": "Test box", "kind": "tailscale",
                                                               "address": testbox.BOX, "platform": "linux"}})["id"]
    api(f"machines/{machine}/test-box", {"revision": 1})
    sql(f"UPDATE project_environments SET packs='{{linux,browser}}' WHERE machine_id='{machine}'")
    box = testbox.Box(h, machine, pid, fresh["id"])
    folder = box.root / "opt/subfloor/browser/1.58.0"
    expected = ("/opt/subfloor/browser/1.58.0|1|1.58.0|"
                "/opt/subfloor/browser/1.58.0/chromium-1190/chrome-linux64/chrome")
    for take in (1, 2):
        run = box.start("browser")
        seen = box.record("browser", timeout=90)
        assert seen["take"]["browser"] == "1.58.0" and BOX_READY in seen["take"]["notes"], seen["take"]
        assert seen["env"]["output"]["stdout"].replace(str(box.root), "") == expected + "\n", seen["env"]
        assert (seen["release"]["state"], seen["release"]["result"]) == ("released", "clean"), seen["release"]
        box.finished(run)
        assert (folder / "chromium-1190/chrome-linux64/chrome").read_bytes() == TRUE
        assert not (box.root / "opt/subfloor/browser/.incoming").exists()
    layer = json.loads(sql(f"SELECT pack_layer FROM box_leases WHERE machine_id='{machine}'") or "null")
    assert layer is None, "the lease ended"
    sends = [l for l in (box.folder / "ssh.log").read_text().splitlines() if "sha256sum" in l]
    assert len(sends) == 1, "a rolling box keeps the files: the second take only checks them"
    print("✓ A rolling test box gets the verified browsers once; its cleanup check does not count them",
          flush=True)

    snap = testbox_snapshots.register(h, pid)
    sql(f"UPDATE project_environments SET packs='{{linux,browser}}' WHERE machine_id='{snap}'")
    sbox = testbox_snapshots.Snap(h, snap, pid, fresh["id"])
    api(f"machines/{snap}/test-box", {"revision": 1, "reset": "snapshots", "vm": testbox.DOMAIN,
                                      "snapshot": "clean"})
    run = sbox.start("snapbrowser")
    seen = sbox.record("snapbrowser", timeout=120)
    assert seen["take"]["browser"] == "1.58.0", seen["take"]
    assert seen["env"]["output"]["stdout"].replace(str(sbox.root), "") == expected + "\n", seen["env"]
    assert seen["release"]["result"] == "reset", seen["release"]
    sbox.finished(run)
    assert not (sbox.root / "opt/subfloor").exists(), "the revert takes the browsers with it"
    print("✓ A snapshot test box gets the browsers after boot at every Fresh take", flush=True)


def screens(h, pid, local):
    """The Browser card on Add-ons, in light, dark and on a phone."""
    fixture = json.dumps(dict(project=pid, machine=local))
    subprocess.run(["node", "tests/browser_pack.mjs", str(h.port), fixture], check=True, timeout=180)
    print("✓ Browser card renders in light, dark and phone", flush=True)
