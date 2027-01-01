"""In-app updates end to end (integration.py --update, run alone).

Two disposable installs, each with its own state, database and ports:

- a clone of this checkout with a local bare remote, updated for real to the
  releases a loopback fake of GitHub lists: the release's tag and setup's own
  build (web check and build, cargo build, offline). The first build is
  adopted from this checkout's outputs.
- a release install updated from the same fake; the new release carries the
  clone's freshly built server, with one more migration than the running one.

Nothing leaves this machine and no real account is used. Commit first: the
clone is made from this checkout's HEAD. SF_UPDATE_SCRATCH names a parent
folder for the scratch files (default: the system temporary folder);
SF_UPDATE_TEST_PORTS="SERVER,RELEASES" pins the two ports (default: free ones).
"""
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import http.client
import io
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import subprocess
import sys
import tarfile
import threading
import time

from scratch import folder
from suites import needs_history
import vault_password

ROOT = Path(__file__).resolve().parents[1]
needs_history()
OWNER = "admin@example.test"
USER = "operator@example.test"
HOST = "subfloor.example.ts.net"
STASHED = "sk-example-update-0000000000000000"
VERSION = re.search(r"^SF_VERSION=(.+)$", (ROOT / "scripts/env").read_text(), re.M)[1]
REPO = re.search(r'^repository = "https://github.com/([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
# The newest migration in this checkout, and the probe an update adds after it.
LAST = max(int(m.name[:4]) for m in (ROOT / "migrations").glob("[0-9][0-9][0-9][0-9]_*.sql"))
PROBE = LAST + 1
ARCH = os.uname().machine


def successors():
    """Four releases after this one, in order: two pre-releases, the release, a later one.
    From 0.4.0-alpha.1: 0.4.0-alpha.2, 0.4.0-alpha.3, 0.4.0, 0.4.1."""
    core, _, pre = VERSION.partition("-")
    x, y, z = map(int, core.split("."))
    if pre:
        word, _, number = pre.rpartition(".")
        return f"{core}-{word}.{int(number) + 1}", f"{core}-{word}.{int(number) + 2}", core, f"{x}.{y}.{z + 1}"
    return f"{x}.{y}.{z + 1}-alpha.1", f"{x}.{y}.{z + 1}-alpha.2", f"{x}.{y}.{z + 1}", f"{x}.{y}.{z + 2}"


PRE, PRE2, FINAL, LATER = successors()
GIT = ["git", "-c", "user.name=Update Test", "-c", "user.email=update@example.test", "-c", "core.hooksPath=/dev/null"]

CHECKSUM = "The download did not match its checksum. Nothing changed."
UNDONE = "The new version did not start, so the update was undone. The previous version is running."
CANCELLED = "The update was cancelled. Nothing changed."
BUSY = "Work is running. Choose Update when idle, or update after it finishes."
STILL = "Still working. This takes longer on a busy computer."
# The updater of 0.4.0-alpha.18, which followed the branch.
ALPHA18 = subprocess.check_output(["git", "-C", str(ROOT), "show", "2ea2adfa:scripts/update"])
NOTE = "Updating restarts the server. Running work must finish first, or choose Update when idle."


def sha(data):
    return hashlib.sha256(data).hexdigest()


def free_ports():
    """Two: taken together, so that they differ."""
    with socket.socket() as one, socket.socket() as two:
        one.bind(("127.0.0.1", 0))
        two.bind(("127.0.0.1", 0))
        return one.getsockname()[1], two.getsockname()[1]


def wait(predicate, what, timeout=60):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        value = predicate()
        if value:
            return value
        time.sleep(.25)
    raise AssertionError("Timed out waiting for " + what)


class Install:
    """One install: its folder, state, ports and the environment it starts with."""

    def __init__(self, tree, base, port, upstream, extra=None):
        self.tree, self.state, self.port, self.entry = tree, base / "state", port, None
        home = base / "home"
        home.mkdir(parents=True, exist_ok=True)
        self.env = {
            "HOME": str(home), "LANG": "C.UTF-8", "PATH": os.environ["PATH"],
            # The updater rebuilds with a clean environment. It passes
            # TMPDIR through, so npm's Node compile cache stays private.
            "TMPDIR": str(home),
            "SF_STATE": str(self.state), "SF_PORT": str(port),
            "SF_TAILNET_HOST": HOST, "SF_OWNER": OWNER, "SF_TIMEOUT": "40",
            "SF_CODEX": "/bin/false", "SF_CLAUDE": "/bin/false", "SF_OPENCODE": "off",
            # A scratch server beside a real one: one Subfloor server per computer otherwise.
            "SF_SCRATCH_SERVER": "1", "SF_TEST_SERVE_PEER": "1",
            "SF_TAILSCALE": str(ROOT / "tests/fixture-dev"), "SF_DEV_SSH": str(ROOT / "tests/fixture-dev"),
            "SF_COMPONENTS_UPSTREAM": "http://127.0.0.1:9", "SF_UPDATES_UPSTREAM": upstream,
            "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1", "CARGO_NET_OFFLINE": "true",
            **(extra or {}),
        }

    def run(self, *args, timeout=120):
        """scripts/subfloor ARGS: exit code and output lines."""
        result = subprocess.run([str(self.tree / "scripts/subfloor"), *args], cwd=self.tree, env=self.env,
                                stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=timeout)
        return result.returncode, (result.stdout + result.stderr).splitlines()

    def start(self):
        code, lines = self.run("start")
        assert code == 0, lines

    def stop(self):
        if self.tree.exists():
            self.run("stop")

    def pid(self):
        return int((self.state / "subfloord.pid").read_text())

    def request(self, path, data=None, *, status=200, remote=None, headers=None):
        port = int((self.state / "proxy-port").read_text()) if remote else self.port
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=120)
        hdr = {"content-type": "application/json"}
        if remote:
            hdr.update({"host": HOST, "tailscale-user-login": remote, "x-forwarded-for": "100.64.0.50"})
        elif (self.state / "owner/token").is_file():
            hdr["authorization"] = "Bearer " + (self.state / "owner/token").read_text().strip()
        hdr.update(headers or {})
        conn.request("GET" if data is None else "POST", "/api/" + path,
                     None if data is None else json.dumps(data), hdr)
        res = conn.getresponse()
        body = res.read()
        conn.close()
        assert res.status == status, (path, status, res.status, body[:300])
        # Axum's own refusals of a malformed body are plain text.
        return json.loads(body) if res.getheader("content-type") == "application/json" else body.decode()

    def update_state(self):
        return self.request("server-update")

    def sql(self, statement):
        return subprocess.check_output(
            ["psql", "-X", "-v", "ON_ERROR_STOP=1", "-Atc", statement],
            env={"PATH": os.environ["PATH"], "PGHOST": str(self.state / "pg"), "PGDATABASE": "postgres"},
            text=True).strip()

    def busy(self, project, on):
        if on:
            self.sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                      VALUES ('{project}','local','Long check','DEV') RETURNING id)
                    INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify)
                      SELECT id,'ask','Long check','running',now(),'Local','' FROM c""")
        else:
            self.sql("UPDATE runs SET status='complete' WHERE prompt='Long check'")

    def attention(self):
        return [(i["area"], i["source"], i["level"]) for i in self.request("attention")["items"]]

    def seed(self, base):
        """A project and a decision to find again after every update."""
        project = self.request("projects", {"path": str(base / "repo"), "create": True})["id"]
        decision = self.request(f"projects/{project}/decisions", {"body": "Keep this rule"})["id"]
        return project, decision

    def protect(self):
        """The vault behind a password. From now on every start opens it without asking."""
        self.entry = self.request("vault/entries", {"name": "Example stash", "kind": "custom", "value": STASHED})["id"]
        assert self.request("vault/password", {"password": vault_password.PASSWORD, "code": vault_password.CODE}) == {"state": "ready"}
        self.locked = (self.state / "vault.key").read_bytes()
        assert self.locked[:4] == b"SFVK", "The vault's key is readable"

    def intact(self, project, decision):
        state = self.request("state?project=" + project)
        assert any(p["id"] == project for p in state["projects"])
        assert any(d["id"] == decision for d in state["decisions"]), state["decisions"]
        if self.entry:
            assert self.request(f"vault/entries/{self.entry}/reveal", {})["value"] == STASHED
            assert (self.state / "vault.key").read_bytes() == self.locked
            assert len(vault_password.keepers(self)) == 1


def last(lines):
    return lines[-1] if lines else ""


def migrations(install):
    return int(install.sql("SELECT max(version) FROM _sqlx_migrations"))


def paired(install):
    """The owner's paired login answers through the Serve proxy port; a stranger does not."""
    assert install.request("server-update", remote=OWNER)["running"]
    install.request("server-update", remote=USER, status=403)


def outcome_once(install, message):
    found = install.update_state()["outcome"]
    assert found and found["message"] == message, found
    # Every page of the owner is told. Seeing the version does not close it.
    assert install.request("state")["update_result"] == found
    install.request("server-update", {"action": "seen"})
    assert install.update_state()["outcome"] == found
    install.request("server-update", {"action": "close"})
    assert install.update_state()["outcome"] is None and install.request("state")["update_result"] is None


# ---------- The clone ----------

def clone_install(scratch, port, releases):
    upstream = scratch / "upstream.git"
    subprocess.run([*GIT, "clone", "--quiet", "--bare", str(ROOT), str(upstream)], check=True)
    tree = scratch / "clone"
    subprocess.run([*GIT, "clone", "--quiet", str(upstream), str(tree)], check=True)
    pusher = scratch / "pusher"
    subprocess.run([*GIT, "clone", "--quiet", str(upstream), str(pusher)], check=True)
    # This checkout's outputs, newer than every source: setup adopts them.
    # The folder itself, also when target links to a build cache: the clone's builds stay its own.
    subprocess.run(["cp", "-a", "--reflink=auto", str((ROOT / "target").resolve()), str(tree / "target")], check=True)
    (tree / "web/dist").mkdir(parents=True)
    shutil.copytree(ROOT / "web/dist" / VERSION, tree / "web/dist" / VERSION)
    later = time.time() + 5
    for output in (tree / "target/debug/subfloord", tree / "web/dist" / VERSION / "index.html"):
        os.utime(output, (later, later))
    # The packages this checkout installed, with the stamp that skips npm ci.
    modules = tree / "web/node_modules"
    modules.mkdir()
    real = (ROOT / "web/node_modules").resolve()
    for entry in real.iterdir():
        (modules / entry.name).symlink_to(entry)
    (modules / ".subfloor-lock").write_text(sha((tree / "web/package-lock.json").read_bytes()) + "\n")
    # The disposable install has its own HOME; its offline build still needs
    # this account's crate cache.
    toolchain = {k: os.environ.get(k, str(Path.home() / d)) for k, d in (("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup"))
                 if k in os.environ or (Path.home() / d).is_dir()}
    install = Install(tree, scratch / "clone-run", port, releases.origin,
                      {"CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS", "2"), **toolchain})
    code, lines = install.run("setup", "--build-only", "--yes", "--host-only")
    assert code == 0 and last(lines) == "Already built.", lines
    return install, pusher


def push(pusher, message, change):
    change(pusher)
    subprocess.run([*GIT, "-C", str(pusher), "add", "-A"], check=True)
    subprocess.run([*GIT, "-C", str(pusher), "commit", "-qm", message], check=True)
    subprocess.run([*GIT, "-C", str(pusher), "push", "-q"], check=True)
    return subprocess.check_output(["git", "-C", str(pusher), "rev-parse", "--short=12", "HEAD"], text=True).strip()


def raise_version(pusher, version):
    """What the release steps commit first: the new version everywhere."""
    return push(pusher, "Version " + version, lambda p: subprocess.run(
        [str(p / "scripts/release/version"), version], check=True, stdout=subprocess.DEVNULL))


def tag(pusher, version, at="HEAD"):
    subprocess.run([*GIT, "-C", str(pusher), "tag", "-f", "v" + version, at], check=True,
                   stdout=subprocess.DEVNULL)
    subprocess.run([*GIT, "-C", str(pusher), "push", "-qf", "origin", "v" + version], check=True)


def clone_suite(scratch, port, releases):
    install, pusher = clone_install(scratch, port, releases)
    tree = install.tree
    git = lambda *args: subprocess.run([*GIT, "-C", str(tree), *args], check=True, capture_output=True)
    branch = subprocess.check_output(["git", "-C", str(tree), "symbolic-ref", "--short", "HEAD"], text=True).strip()
    head = lambda: subprocess.check_output(["git", "-C", str(tree), "rev-parse", "HEAD"], text=True).strip()
    # As Git shortens it: how long that is depends on the size of the repository.
    short = lambda: subprocess.check_output(["git", "-C", str(tree), "rev-parse", "--short", "HEAD"], text=True).strip()

    def published(version):
        # Listed without a download for this platform: a clone builds its own.
        releases.publish(version, b"", arch="other")

    def packages():
        """The version is in the lockfile too: the same packages, ready for its build."""
        lock = subprocess.check_output(["git", "-C", str(pusher), "show", "HEAD:web/package-lock.json"])
        (tree / "web/node_modules/.subfloor-lock").write_text(sha(lock) + "\n")

    install.start()
    try:
        project, decision = install.seed(install.state.parent)
        before = install.update_state()
        assert before["running"]["kind"] == "clone" and before["supported"], before
        old = before["running"]["revision"]
        assert old == head()[:12] and before["running"]["label"] == f"{VERSION} ({short()})"

        # Nothing newer: the check and the command say so and change nothing.
        published(VERSION)
        tag(pusher, VERSION)
        code, lines = install.run("update", "--check")
        assert code == 0 and last(lines) == "Already up to date." and f"Running: {VERSION} ({short()})" in lines, lines
        checked = install.request("server-update", {"action": "check"})
        assert checked["checked_at"] and checked["available"] is None and checked["problem"] is None, checked
        code, lines = install.run("update", "--yes")
        assert code == 0 and last(lines) == "Already up to date.", lines
        outcome_once(install, "Already up to date. Nothing changed.")
        print("✓ Clone: nothing newer is reported by the check, the command and the app", flush=True)

        # Merged work that no release has yet is not offered, not even once its version is raised.
        push(pusher, "Break the web check", lambda p: (p / "web/src/attention.ts").open("a").write(
            "\nexport const broken: number = 'not a number'\n"))
        raise_version(pusher, PRE)
        code, lines = install.run("update", "--check")
        assert code == 0 and last(lines) == "Already up to date.", lines
        found = install.request("server-update", {"action": "check"})
        assert found["available"] is None and found["problem"] is None, found
        # GitHub away, or a release whose tag cannot be fetched: said, and nothing changes.
        releases.stop()
        code, lines = install.run("update", "--yes")
        assert code == 1 and last(lines) == "Issue: GitHub releases could not be reached: check the network, then update again.", lines
        found = install.request("server-update", {"action": "check"})
        assert found["available"] is None and "could not be checked" in found["problem"], found
        releases.start()
        published(PRE)
        code, lines = install.run("update", "--yes")
        assert code == 1 and last(lines) == "Issue: Could not fetch the release's tag: check the network and the remote, then update again.", lines
        assert head()[:12] == old
        print("✓ Clone: unreleased commits are not offered; an unreachable GitHub or tag changes nothing", flush=True)

        # The release that was cut from them. It does not build.
        tag(pusher, PRE)
        code, lines = install.run("update", "--check")
        assert code == 0 and "Newest: " + PRE in lines, lines
        found = install.request("server-update", {"action": "check"})
        assert found["available"] == {"version": PRE} and found["note"] == NOTE and found["notice"], found
        assert ("server", "server-update", "amber") in install.attention()
        install.request("server-update", {"action": "seen"})
        assert ("server", "server-update", "amber") not in install.attention()
        assert install.update_state()["available"] == {"version": PRE}

        # Refusals, each with one issue line and nothing changed.
        (tree / "README.md").open("a").write("local edit\n")
        code, lines = install.run("update", "--yes")
        assert code == 1 and last(lines) == "Issue: The checkout has local changes: commit or stash them, then update again.", lines
        git("checkout", "README.md")
        git("commit", "-q", "--allow-empty", "-m", "Local only")
        code, lines = install.run("update", "--yes")
        assert code == 1 and last(lines) == "Issue: This checkout has commits of its own: update it with git and setup, or go back to the release it is based on, then update again.", lines
        found = install.request("server-update", {"action": "check"})
        assert found["available"] is None and "commits of its own" in found["problem"], found
        git("reset", "-q", "--hard", "HEAD~1")
        git("remote", "rename", "origin", "gone")
        git("remote", "remove", "gone")
        code, lines = install.run("update", "--yes")
        assert code == 1 and last(lines) == "Issue: This checkout has no git remote to get a release from: add one, then update again.", lines
        git("remote", "add", "origin", str(scratch / "upstream.git"))
        git("fetch", "-q", "--no-tags", "origin")
        code, lines = install.run("update", "--yes", "--to", "99.0.0")
        assert code == 1 and last(lines) == "Issue: Release 99.0.0 is not published. Nothing changed.", lines
        install.busy(project, True)
        code, lines = install.run("update", "--yes")
        assert code == 3 and last(lines) == "Issue: Work is running: run again with --when-idle, or wait until it finishes.", lines
        # Someone commits in the checkout while the update waits: that work stays where it is.
        waiting = subprocess.Popen([str(tree / "scripts/subfloor"), "update", "--yes", "--when-idle"], cwd=tree,
                                   env=install.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                   stderr=subprocess.STDOUT, text=True)
        try:
            wait(lambda: install.update_state()["progress"] == "waiting", "the update to wait for idle")
            git("commit", "-q", "--allow-empty", "-m", "Made meanwhile")
            made = head()
            install.busy(project, False)
            output, _ = waiting.communicate(timeout=900)
        finally:
            if waiting.poll() is None:
                waiting.kill()
        assert waiting.returncode == 1 and last(output.splitlines()) == "Issue: The checkout changed while this waited: update again.", output
        assert head() == made
        git("reset", "-q", "--hard", "HEAD~1")
        outcome_once(install, "The checkout has local changes, so it was not updated. Nothing changed.")
        assert head()[:12] == old and install.update_state()["running"]["revision"] == old
        print("✓ Clone: local changes, commits of its own, no remote and running work are refused", flush=True)

        # The build fails: the checkout and the web app are restored, the server keeps running.
        packages()
        server = install.pid()
        index = (tree / "web/dist" / VERSION / "index.html").read_bytes()
        code, lines = install.run("update", "--yes", timeout=900)
        assert code == 6 and last(lines) == "Issue: The new version did not build (log: .local/setup.log). The previous version keeps running.", lines
        assert head()[:12] == old and install.pid() == server
        assert (tree / "web/dist" / VERSION / "index.html").read_bytes() == index
        assert install.update_state()["running"]["revision"] == old
        assert install.run("status")[0] == 0
        outcome_once(install, "The new version did not build. The previous version keeps running.")
        print("✓ Clone: a build that fails leaves the previous build and the running server in place", flush=True)

        # The next release: the fix and a migration. Its tag goes on it, and work merged since stays out.
        def probe(p):
            source = p / "web/src/attention.ts"
            source.write_text(source.read_text().replace("\nexport const broken: number = 'not a number'\n", ""))
            (p / f"migrations/{PROBE:04d}_update_probe.sql").write_text("CREATE TABLE update_probe (id integer);\n")
            main = p / "src/main.rs"
            main.write_text(main.read_text() + "// Update probe: the migration above is embedded.\n")
        push(pusher, "Add an update probe migration", probe)
        new = raise_version(pusher, PRE2)
        tag(pusher, PRE2)
        published(PRE2)
        packages()
        push(pusher, "Merged after the release", lambda p: (p / "README.md").open("a").write("not released\n"))
        # The updater of alpha.18 follows the branch: it must still reach what is there.
        git("fetch", "-q", "--no-tags", "origin")
        assert install.request("server-update", {"action": "check"})["available"] == {"version": PRE2}
        # No branch, as in a checkout of a release's tag, is as good as one.
        git("checkout", "-q", "--detach")
        proxy = (install.state / "proxy-port").read_text()
        install.busy(project, True)
        waiting = subprocess.Popen([str(tree / "scripts/subfloor"), "update", "--yes", "--when-idle"], cwd=tree,
                                   env=install.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                   stderr=subprocess.STDOUT, text=True)
        try:
            wait(lambda: install.update_state()["progress"] == "waiting", "the update to wait for idle")
            install.request("server-update", {"action": "update"}, status=409)
            install.busy(project, False)
            output, _ = waiting.communicate(timeout=1200)
        finally:
            if waiting.poll() is None:
                waiting.kill()
        lines = output.splitlines()
        assert waiting.returncode == 0 and last(lines) == f"Updated to {PRE2} ({short()}).", lines
        after = install.update_state()
        assert after["running"]["revision"] == new and after["running"]["kind"] == "clone", after
        assert after["running"]["version"] == PRE2 and "not released" not in (tree / "README.md").read_text()
        assert install.pid() != server and (install.state / "proxy-port").read_text() == proxy
        assert migrations(install) == PROBE and install.sql("SELECT to_regclass('update_probe') IS NOT NULL") == "t"
        install.intact(project, decision)
        paired(install)
        environ = Path(f"/proc/{install.pid()}/environ").read_bytes().split(b"\0")
        assert f"SF_TAILNET_HOST={HOST}".encode() in environ and f"SF_PORT={port}".encode() in environ
        kept = install.state / "update"
        assert (kept / "database/PG_VERSION").is_file() and (kept / "previous/subfloord").is_file()
        # The kept build is a stored copy: nothing in it can start a second server.
        assert not os.access(kept / "previous/subfloord", os.X_OK)
        assert not (kept / "database.new").exists() and not (kept / "previous.new").exists()
        outcome_once(install, f"Updated to {PRE2} ({short()}).")
        assert install.update_state()["available"] is None
        print("✓ Clone: when idle, the release's tag, real build, restart on the same ports and pairing, data kept, migration applied", flush=True)

        # Past the newest release, by hand: still nothing to offer.
        built = scratch / "built-server"
        shutil.copy2(tree / "target/debug/subfloord", built)
        git("checkout", "-q", branch)
        git("merge", "-q", "--ff-only", "origin/" + branch)
        code, lines = install.run("update", "--yes")
        assert code == 0 and last(lines) == "Already up to date.", lines
        assert install.request("server-update", {"action": "check"})["available"] is None
        install.request("server-update", {"action": "close"})
        print("✓ Clone: a checkout past the newest release has nothing to update to", flush=True)

        # An install from alpha.18: its updater follows the branch, once, and lands on this updater.
        git("checkout", "-q", "-B", branch, "refs/subfloor/release/v" + PRE2)
        git("branch", "-q", "--set-upstream-to", "origin/" + branch)
        (tree / "scripts/update-alpha18").write_bytes(ALPHA18)
        result = subprocess.run(["bash", str(tree / "scripts/update-alpha18"), "--yes"], cwd=tree, env=install.env,
                                stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=1200)
        assert result.returncode == 0 and last(result.stdout.splitlines()) == f"Updated to {PRE2} ({short()}).", result
        assert install.update_state()["running"]["revision"] == head()[:12] != new
        outcome_once(install, f"Updated to {PRE2} ({short()}).")
        install.intact(project, decision)
        code, lines = install.run("update", "--check")
        assert code == 0 and last(lines) == "Already up to date.", lines
        print("✓ Clone: the updater of alpha.18 reaches a version that follows releases", flush=True)
        return built
    finally:
        install.stop()


# ---------- The release install ----------

def release_tree(dest, version, server, web):
    """The package script's layout, with only what serving and updating need."""
    (dest / "bin").mkdir(parents=True)
    (dest / "scripts").mkdir()
    shutil.copy2(server, dest / "bin/subfloord")
    for name in ("subfloor", "setup", "update", "env", "install-stop", "install-launcher", "one-install", "at-boot"):
        shutil.copy2(ROOT / "scripts" / name, dest / "scripts" / name)
    env = dest / "scripts/env"
    env.write_text(env.read_text().replace(f"SF_VERSION={VERSION}\n", f"SF_VERSION={version}\n"))
    shutil.copytree(web, dest / "web/dist" / version)
    (dest / "VERSION").write_text(version + "\n")
    return dest


class Releases:
    """GitHub's release list, release records and asset downloads, on loopback."""

    def __init__(self, port):
        self.items = {}
        self.port = port

    def publish(self, version, archive, *, arch=ARCH, sums=None, prerelease=False):
        name = f"subfloor-next-{version}-linux-{arch}.tar.gz"
        self.items[version] = dict(name=name, data=archive, sums=sums or sha(archive), prerelease=prerelease)

    @property
    def origin(self):
        return f"http://127.0.0.1:{self.port}"

    def start(self):
        releases = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def assets(self, item):
                text = f"{item['sums']}  {item['name']}\n".encode()
                return text, [{"name": item["name"], "size": len(item["data"]), "digest": "sha256:" + sha(item["data"])},
                              {"name": item["name"] + ".sha256", "size": len(text), "digest": "sha256:" + sha(text)}]

            def record(self, version, item):
                return {"tag_name": "v" + version, "draft": False, "prerelease": item["prerelease"],
                        "assets": self.assets(item)[1]}

            def do_GET(self):
                path = self.path.split("?", 1)[0]
                if path == f"/repos/{REPO}/releases":
                    listed = [{"tag_name": "v9.9.9", "draft": True, "assets": []}]
                    listed += [self.record(v, i) for v, i in releases.items.items()]
                    return self.send(200, json.dumps(listed).encode())
                if m := re.fullmatch(rf"/repos/{REPO}/releases/tags/v(.+)", path):
                    item = releases.items.get(m[1])
                    return self.send(200, json.dumps(self.record(m[1], item)).encode()) if item else self.send(404, b"{}")
                if m := re.fullmatch(rf"/{REPO}/releases/download/v([^/]+)/([^/]+)", path):
                    item = releases.items.get(m[1])
                    if not item:
                        return self.send(404, b"")
                    if m[2] == item["name"] + ".sha256":
                        return self.send(200, self.assets(item)[0])
                    if m[2] == item["name"]:
                        self.send_response(302)
                        self.send_header("Location", f"/assets/{m[1]}?signature=fixture")
                        self.send_header("Content-Length", "0")
                        self.end_headers()
                        return
                if m := re.fullmatch(r"/assets/(.+)", path):
                    if item := releases.items.get(m[1]):
                        return self.send(200, item["data"])
                self.send(404, b"")

            def send(self, code, body):
                self.send_response(code)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self.server = ThreadingHTTPServer(("127.0.0.1", self.port), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def stop(self):
        self.server.shutdown()
        self.server.server_close()


def pack(tree, top):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz", compresslevel=1) as bundle:
        bundle.add(tree, arcname=top, filter=lambda i: (setattr(i, "uid", 0), setattr(i, "gid", 0),
                                                         setattr(i, "uname", ""), setattr(i, "gname", ""), i)[-1])
    return buffer.getvalue()


def release(scratch, folder, server, *, arch=ARCH, version=None):
    version = version or folder
    top = f"subfloor-next-{version}-linux-{arch}"
    return pack(release_tree(scratch / "releases" / folder / top, version, server, ROOT / "web/dist" / VERSION), top)


def browser(install, phase, project, version=PRE):
    subprocess.run(["node", "tests/update.mjs", str(install.port), phase, project, version], cwd=ROOT, check=True,
                   timeout=400, env={**os.environ, "NODE_OPTIONS": "--import=" + (ROOT / "tests/local_access.mjs").as_uri(),
                                     "SF_TEST_PORT": str(install.port), "SF_TEST_TOKEN": str(install.state / "owner/token")})


def cut_short(install, scratch, project, decision):
    """Ctrl-C while the database is being copied, and again while that is
    put right: the database stays whole, and so does the previous version."""
    shims = scratch / "shims"
    shims.mkdir()
    shim = shims / "cp"
    # The backup gets part of the database, then the terminal's signal
    # reaches the whole group, as Ctrl-C does.
    shim.write_text(f"""#!/bin/bash
for last; do :; done
if [[ $last != */update/database.* ]]; then exec {shutil.which('cp')} "$@"; fi
mkdir -p "$last" && echo part > "$last/PG_VERSION" && touch {shims}/hit
(trap '' INT; for _ in 1 2 3 4 5 6; do sleep 0.15; kill -INT 0; done) &
kill -INT 0
sleep 5
""")
    shim.chmod(0o755)
    server = install.pid()
    result = subprocess.run([str(install.tree / "scripts/subfloor"), "update", "--yes", "--to", PRE2],
                            cwd=install.tree, env={**install.env, "PATH": f"{shims}:{install.env['PATH']}"},
                            stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=200,
                            start_new_session=True)
    lines = (result.stdout + result.stderr).splitlines()
    assert (shims / "hit").exists(), lines
    assert (install.state / "postgres/base").is_dir(), "The database was lost: " + "\n".join(lines)
    assert result.returncode == 1 and last(lines) == f"Issue: The update was interrupted, so nothing changed: {VERSION} is running.", lines
    assert install.run("status")[0] == 0 and install.pid() != server
    assert not list((install.state / "update").glob("database.*"))
    assert install.sql("SELECT count(*)>0 FROM decisions") == "t" and migrations(install) == LAST
    install.intact(project, decision)
    outcome_once(install, "The update stopped. The previous version is running.")
    shutil.rmtree(shims)
    print("✓ Release: interrupted while it copies the database, the update leaves it whole and the old version running", flush=True)


def startup(install, match, action):
    """The next server's start does this at the statement that contains `match`.
    A real server and a real migration, slowed or failed by the database."""
    exists = install.sql("SELECT count(*) FROM pg_event_trigger WHERE evtname='at_startup'") == "1"
    install.sql(f"""CREATE OR REPLACE FUNCTION at_startup() RETURNS event_trigger LANGUAGE plpgsql AS $$
        BEGIN IF current_query() LIKE '%{match}%' THEN {action}; END IF; END $$;"""
        + ("" if exists else """CREATE EVENT TRIGGER at_startup ON ddl_command_start
            WHEN TAG IN ('CREATE TABLE') EXECUTE FUNCTION at_startup()"""))


def undone(install, project, decision, code, lines):
    assert code == 7 and last(lines) == f"Issue: The new version did not start, so the update was undone: {VERSION} is running again.", lines
    assert (install.tree / "VERSION").read_text() == VERSION + "\n" and migrations(install) == LAST
    assert install.update_state()["running"]["version"] == VERSION
    assert not list((install.state / "update").glob("database.*")) and not (install.state / "postgres.replaced").exists()
    assert b"SF_START_LIMIT" not in Path(f"/proc/{install.pid()}/environ").read_bytes()
    install.intact(project, decision)
    outcome_once(install, UNDONE)


def failed_starts(install, project, decision):
    """PRE2 is a real build here; its own migration fails, or never ends."""
    startup(install, "update_probe", "RAISE EXCEPTION 'migration refused'")
    began = time.monotonic()
    code, lines = install.run("update", "--yes", "--to", PRE2, timeout=300)
    took = time.monotonic() - began
    undone(install, project, decision, code, lines)
    assert "migration refused" in (install.state / "daemon.log").read_text()
    # Long before the limit for a start that hangs.
    assert took < 120, took
    print(f"✓ Release: a migration that fails is undone at once ({took:.0f} s)", flush=True)

    startup(install, "update_probe", "PERFORM pg_sleep(3600)")
    began = time.monotonic()
    install.env["SF_START_LIMIT"] = "30"
    code, lines = install.run("update", "--yes", "--to", PRE2, timeout=400)
    del install.env["SF_START_LIMIT"]
    took = time.monotonic() - began
    assert 30 <= took < 300, took
    undone(install, project, decision, code, lines)
    assert STILL in lines, lines
    print("✓ Release: a start that hangs is undone at its limit", flush=True)

    # Ctrl-C while the new version migrates does not wait for that limit.
    update = subprocess.Popen([str(install.tree / "scripts/subfloor"), "update", "--yes", "--to", PRE2],
                              cwd=install.tree, env=install.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, text=True, start_new_session=True)
    try:
        def migrating():
            try:
                return install.sql("SELECT count(*) FROM pg_stat_activity WHERE wait_event='PgSleep'") == "1"
            except subprocess.CalledProcessError:
                return False
        wait(migrating, "the new version to migrate", timeout=120)
        os.killpg(update.pid, signal.SIGINT)
        output, _ = update.communicate(timeout=200)
    finally:
        if update.poll() is None:
            update.kill()
    undone(install, project, decision, update.returncode, output.splitlines())
    print("✓ Release: interrupted while the new version migrates, the update is undone and the database is back", flush=True)


def slow_answers(install, scratch, project, decision):
    """A start slower than usual, whose first answers do not come in time either."""
    shims = scratch / "shims"
    shims.mkdir()
    shim = shims / "curl"
    shim.write_text(f"""#!/bin/bash
for last; do :; done
missed=({shims}/missed.*)
if [[ $last == */api/server-update && $(<{install.state}/update/status.json) == *restarting* && ${{#missed[@]}} -lt 3 ]]; then
    mktemp {shims}/missed.XXXXXX >/dev/null
    exit 28
fi
exec {shutil.which('curl')} "$@"
""")
    shim.chmod(0o755)
    startup(install, "_sqlx_migrations", "PERFORM pg_sleep(30)")
    path = install.env["PATH"]
    install.env["PATH"] = f"{shims}:{path}"
    code, lines = install.run("update", "--yes", "--to", FINAL, timeout=600)
    install.env["PATH"] = path
    assert code == 0 and last(lines) == f"Updated to {FINAL}." and STILL in lines, lines
    assert len(list(shims.glob("missed.*"))) == 3
    install.sql("DROP EVENT TRIGGER at_startup")
    assert install.update_state()["running"]["version"] == FINAL
    install.intact(project, decision)
    outcome_once(install, f"Updated to {FINAL}.")
    print("✓ Release: a slow start and unanswered requests are waited for, and the command says so", flush=True)


def archive_suite(scratch, base, port, upstream_port, new_server):
    upstream = Releases(upstream_port)
    upstream.start()
    apps = scratch / "apps"
    root = release_tree(apps / f"subfloor-next-{VERSION}-linux-{ARCH}", VERSION, ROOT / "target/debug/subfloord",
                        ROOT / "web/dist" / VERSION)
    install = Install(root, base, port, upstream.origin)
    crash = scratch / "crash"
    # A build that changes the database, then never answers.
    crash.write_text("#!/bin/sh\npsql -X -q -d postgres -c 'CREATE TABLE update_damage (id integer)' >/dev/null 2>&1\nexit 1\n")
    crash.chmod(0o755)
    upstream.publish(VERSION, release(scratch, VERSION, ROOT / "target/debug/subfloord"))
    install.start()
    try:
        state = install.update_state()
        assert state["running"] == {"version": VERSION, "revision": None, "kind": "archive", "label": VERSION}, state
        code, lines = install.run("update", "--check")
        assert code == 0 and last(lines) == "Already up to date." and f"Install: release archive for linux-{ARCH}" in lines, lines
        assert install.request("server-update", {"action": "check"})["available"] is None

        # A bad checksum and a release for another platform: refused, nothing changed.
        upstream.publish(FINAL, release(scratch, FINAL, new_server), sums="0" * 64)
        upstream.publish(LATER, release(scratch, LATER, new_server, arch="riscv64"), arch="riscv64")
        assert install.request("server-update", {"action": "check"})["available"] == {"version": FINAL}
        # A fresh install has no project yet: the owner still reaches the version and Update.
        assert ("server", "server-update", "amber") in install.attention()
        browser(install, "fresh", "", FINAL)
        assert ("server", "server-update", "amber") not in install.attention()
        project, decision = install.seed(install.state.parent)
        install.protect()
        server = install.pid()
        code, lines = install.run("update", "--yes")
        assert code == 1 and last(lines) == "Issue: " + CHECKSUM, lines
        # A member of the project is not told; the owner is, on any page, until they close it.
        install.request(f"projects/{project}/members", {"login": USER, "role": "user"})
        member = install.request("state", remote=USER)
        assert member["update_result"] is None and member["build"] == VERSION, member
        browser(install, "failed", project, CHECKSUM)
        assert install.update_state()["outcome"] is None
        code, lines = install.run("update", "--yes", "--to", LATER)
        assert code == 1 and last(lines) == f"Issue: Release {LATER} has no download for linux-{ARCH}. Nothing changed.", lines
        code, lines = install.run("update", "--yes", "--to", VERSION)
        assert code == 1 and last(lines) == f"Issue: {VERSION} is not newer than the running {VERSION}. Nothing changed.", lines
        code, lines = install.run("update", "--to", "latest")
        assert code == 2, lines
        assert install.pid() == server and (root / "VERSION").read_text() == VERSION + "\n"
        assert [p.name for p in apps.iterdir()] == [root.name]
        print("✓ Release: a bad checksum, another platform's release and an older version are refused", flush=True)

        # Only the owner, and only the action words.
        install.request("server-update", remote=USER, status=403)
        install.request("server-update", {"action": "update"}, remote=USER, status=403)
        for body in ({"action": "update", "version": FINAL}, {"action": "update", "command": "id"},
                     {"action": "update", "path": "/tmp"}, {"version": FINAL}):
            install.request("server-update", body, status=422)
        install.request("server-update", {"action": "update; id"}, status=400)
        state = install.update_state()
        assert state["progress"] is None and state["outcome"] is None and install.pid() == server, state
        print("✓ Release: members, versions, commands and paths from the browser are refused", flush=True)

        # One install per computer: an Applications entry for another install stops the update.
        entries = Path(install.env["HOME"]) / ".local/share/applications"
        entries.mkdir(parents=True)
        entry = entries / "dev.subfloor.next.local.desktop"
        other = scratch / "other install"
        (other / "scripts").mkdir(parents=True)
        shutil.copy2(ROOT / "scripts/subfloor", other / "scripts/subfloor")
        entry.write_text(f'[Desktop Entry]\nType=Application\nName=Subfloor Next\nExec="{other}/scripts/subfloor" desktop\n')
        for args in (("--check",), ("--yes",)):
            code, lines = install.run("update", *args)
            assert code == 1 and last(lines) == f"Issue: Another Subfloor install at {other} is on this computer: keep one install, then update that one.", lines
        outcome_once(install, "Another Subfloor install is on this computer, so this one was not updated. Nothing changed.")
        entry.write_text(f'[Desktop Entry]\nType=Application\nName=Subfloor Next\nExec="{root}/scripts/subfloor" desktop\n')
        assert install.run("update", "--check")[0] == 0
        print("✓ Release: a second install on this computer stops the update", flush=True)

        # A new build that changes the database and does not start: everything is restored.
        upstream.publish(PRE2, release(scratch, PRE2, crash))
        cut_short(install, scratch, project, decision)
        # Pre-releases order as SemVer does: the release outranks every pre-release before it.
        assert install.request("server-update", {"action": "check"})["available"] == {"version": FINAL}
        code, lines = install.run("update", "--yes", "--to", PRE2, timeout=300)
        assert code == 7 and last(lines) == f"Issue: The new version did not start, so the update was undone: {VERSION} is running again.", lines
        assert install.update_state()["running"]["version"] == VERSION and install.run("status")[0] == 0
        assert install.sql("SELECT to_regclass('update_damage') IS NULL") == "t" and migrations(install) == LAST
        assert (root / "VERSION").read_text() == VERSION + "\n"
        assert [p.name for p in apps.iterdir()] == [root.name]
        install.intact(project, decision)
        outcome_once(install, UNDONE)
        print("✓ Release: a build that does not start is undone, its database changes too, and the old server answers", flush=True)

        upstream.publish(PRE2, release(scratch, PRE2 + "-real", new_server, version=PRE2))
        failed_starts(install, project, decision)
        server = install.pid()

        # The real release, a later pre-release than the running one; the drawer says so once.
        for version in (PRE2, FINAL):
            del upstream.items[version]
        upstream.publish(PRE, release(scratch, PRE, new_server), prerelease=True)
        assert install.request("server-update", {"action": "check"})["available"] == {"version": PRE}
        assert ("server", "server-update", "amber") in install.attention()
        browser(install, "available", project)
        assert ("server", "server-update", "amber") not in install.attention()

        # Work running: refused unless when idle; waiting can be cancelled.
        install.busy(project, True)
        refused = install.request("server-update", {"action": "update"}, status=409)
        assert refused == {"error": BUSY}, refused
        assert install.request("server-update", {"action": "update-when-idle"})["progress"] in ("preparing", "waiting")
        wait(lambda: install.update_state()["progress"] == "waiting", "waiting for idle")
        install.request("server-update", {"action": "update-when-idle"}, status=409)
        install.request("server-update", {"action": "cancel"})
        wait(lambda: install.update_state()["outcome"], "the cancelled outcome")
        outcome_once(install, CANCELLED)
        install.request("server-update", {"action": "cancel"}, status=409)
        install.busy(project, False)
        assert install.pid() == server
        print("✓ Release: running work refuses Update; Update when idle waits and can be cancelled", flush=True)

        # Update from the page: it follows a slow restart. Every page shows the result until it is closed.
        startup(install, "update_probe", "PERFORM pg_sleep(60)")
        proxy = (install.state / "proxy-port").read_text()
        browser(install, "update", project)
        after = install.update_state()
        assert after["running"]["version"] == PRE and after["outcome"] is None, after
        assert install.pid() != server and (install.state / "proxy-port").read_text() == proxy
        assert migrations(install) == PROBE and install.sql("SELECT to_regclass('update_probe') IS NOT NULL") == "t"
        install.intact(project, decision)
        paired(install)
        assert (root / "VERSION").read_text() == PRE + "\n"
        # Replaced in place; the previous install is a stored copy, not a second install.
        assert [p.name for p in apps.iterdir()] == [root.name]
        with tarfile.open(install.state / "update/previous.tar") as kept:
            assert kept.extractfile("./VERSION").read() == (VERSION + "\n").encode()
        assert (install.state / "update/database/PG_VERSION").is_file()
        assert install.request("server-update", {"action": "check"})["available"] is None
        print("✓ Release: Update from the page, restart on the same ports and pairing, data kept, migration applied", flush=True)

        upstream.publish(FINAL, release(scratch, FINAL + "-again", new_server, version=FINAL))
        slow_answers(install, scratch, project, decision)
    finally:
        install.stop()
        upstream.stop()


def ours(scratch):
    """Processes running from the scratch folder: servers, databases, updaters."""
    found = []
    for proc in Path("/proc").iterdir():
        if not proc.name.isdecimal() or int(proc.name) == os.getpid():
            continue
        try:
            if proc.stat().st_uid != os.getuid():
                continue
            text = (proc / "cmdline").read_bytes()
            try:
                text += (proc / "environ").read_bytes()
            except PermissionError:
                pass  # The vault's keeper shows nobody its memory.
        except OSError:
            continue
        if str(scratch).encode() in text:
            found.append(int(proc.name))
    return found


def check():
    if not __debug__:
        sys.exit("Run this test with Python assertions enabled")
    assert (ROOT / "target/debug/subfloord").is_file() and (ROOT / "web/dist" / VERSION / "index.html").is_file(), \
        "Build the host and the web app first"
    if subprocess.check_output(["git", "-C", str(ROOT), "status", "--porcelain", "--untracked-files=no",
                                "--", "src", "migrations", "scripts", "web/src"], text=True).strip():
        sys.exit("Commit first: the clone is made from this checkout's HEAD.")
    ports = os.environ.get("SF_UPDATE_TEST_PORTS")
    server, releases = map(int, ports.split(",")) if ports else free_ports()
    # The scratch clone holds a copy of the build output: keep it on disk,
    # beside the checkout's filesystem, never in a memory-backed /tmp.
    parent = os.environ.get("SF_UPDATE_SCRATCH") or str(
        Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "sf-update-test")
    Path(parent).mkdir(parents=True, exist_ok=True)
    with folder("sf-update-", parent) as name:
        scratch = Path(name)
        try:
            listed = Releases(releases)
            listed.start()
            try:
                new_server = clone_suite(scratch, server, listed)
            finally:
                listed.stop()
            # In the suites' user namespace /tmp is the one shared folder that the
            # vault's key file may lie below (`private_file`).
            with folder("sf-archive-") as base:
                archive_suite(scratch, Path(base), server, releases, new_server)
        finally:
            for sign in (signal.SIGTERM, signal.SIGKILL):
                for pid in ours(scratch):
                    try:
                        os.kill(pid, sign)
                    except ProcessLookupError:
                        pass
                time.sleep(1)
    print("✓ In-app updates of clone and release installs, end to end", flush=True)
