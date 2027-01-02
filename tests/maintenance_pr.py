"""One reviewed dependency PR on a disposable checkout, with a GET-only fake GitHub."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import base64
import json
import os
import subprocess
import uuid

import acceptance as dev
import dependabot as bot
import event_intake as events
import maintenance_pr_acceptance as handoff
from git_handoff import git
from github_pr import REPO, TESTS, LINT
from waiting import until

URL = "https://api.github.com/repos/" + REPO + "/"
SANDBOX = """test "$npm_config_ignore_scripts" = true
test "$npm_config_offline" = true
test -z "$GH_CONFIG_DIR$GITHUB_TOKEN$CODEX_HOME$SF_GITHUB_EVENTS_CONFIG$SF_NTFY_CONFIG"
"""
CHECK = SANDBOX + """python3 -B - <<'PYTHON'
import json
m = json.load(open("package.json"))
p = json.load(open("package-lock.json"))["packages"]
assert m["dependencies"] == p[""]["dependencies"] == {"minimist": "1.2.8"}
assert p["node_modules/minimist"]["version"] == "1.2.8"
print("Verified minimist 1.2.8")
PYTHON"""
NAMED = [{"label": "Tarball path", "script": SANDBOX + "grep -q 'minimist-1.2.8.tgz' package-lock.json"}]


def write_files(repo, patch):
    version = f"1.2.{patch}"
    root = {"name": "calculator", "version": "1.0.0", "dependencies": {"minimist": version}}
    manifest = root | {"scripts": {"test": "python3 -B calculator.py"}}
    lock = {"lockfileVersion": 3, "requires": True, "packages": {"": root, "node_modules/minimist": {
        "version": version, "resolved": f"https://registry.npmjs.org/minimist/-/minimist-{version}.tgz",
        "integrity": "sha512-"+base64.b64encode(bytes([patch])*64).decode()}}}
    # Unchanged context next to the version puts the diff beyond the inline limit.
    lock["packages"]["node_modules/minimist"]["description"] = "Long lockfile entry " * 3500
    for path, data in [("package.json", manifest), ("package-lock.json", lock)]:
        (repo / path).write_text(json.dumps(data, indent=2)+"\n")
    git(repo, "add", "package.json", "package-lock.json")


OTHER = ["requirements.txt", ".github/workflows/ci.yml"]


def write_other(repo, version):
    (repo / OTHER[0]).write_text(f"requests=={version}.0\n")
    (repo / OTHER[1]).parent.mkdir(parents=True, exist_ok=True)
    (repo / OTHER[1]).write_text(f"steps:\n  - uses: actions/checkout@v{version}\n")
    git(repo, "add", *OTHER)


def setup(h, project):
    events.setup(h, project)
    dev.settings(h, project, verify=CHECK)
    p = Pull(h, project)
    p.save()
    p.call("sync")
    return p


class Pull:
    def __init__(self, h, project):
        assert h.repo == h.state.parent / "calculator" and (h.repo / ".test-repository").is_file()
        self.h, self.project, self.pid = h, project, project["id"]
        self.endpoint = f"projects/{self.pid}/maintenance"
        self.log = h.state.parent / "dependabot.log"
        self.routes = {}
        self.alerts = [bot.alert(REPO)]
        repo = h.repo
        write_files(repo, 7)
        write_other(repo, 4)
        git(repo, "commit", "-qm", "Base npm files")
        self.base = git(repo, "rev-parse", "HEAD").decode()
        write_files(repo, 8)
        self.tree = git(repo, "write-tree").decode()
        self.head = git(repo, "commit-tree", self.tree, "-p", self.base, "-m", "Bot").decode()
        self.serve(self.tree)
        git(repo, "restore", "--source=HEAD", "--staged", "--worktree", "--", "package.json", "package-lock.json")
        self.pr = bot.pull(REPO, head=self.head, base=self.base) | {"id": 1234, "draft": False, "merged": False}
        self.pr["base"]["ref"] = "main"
        for branch in ("base", "head"):
            self.pr[branch]["repo"]["id"] = events.IDENTITY["id"]
        self.routes["pulls/42"] = self.pr
        self.add_commit(self.head, self.tree, [self.base])

    def serve(self, tree):
        """The folder listings of a tree, and the content that is not in the base."""
        repo, entries = self.h.repo, []
        known = git(repo, "ls-tree", "-r", "-t", self.base).decode()
        for line in git(repo, "ls-tree", "-l", tree).decode().splitlines():
            mode, kind, oid, size, path = line.split()
            entries.append({"mode": mode, "type": kind, "sha": oid, "path": path}
                           | ({"size": int(size)} if kind == "blob" else {}))
            if oid in known:
                continue
            if kind == "tree":
                self.serve(oid)
                continue
            blob = subprocess.check_output(["git", "-C", repo, "cat-file", "blob", oid])
            name = f"git/blobs/{oid}"
            self.routes[name] = {"url": URL+name, "sha": oid, "size": len(blob),
                                 "encoding": "base64", "content": base64.b64encode(blob).decode()}
        path = f"git/trees/{tree}"
        self.routes[path] = {"url": URL+path, "sha": tree, "tree": entries, "truncated": False}

    def add_commit(self, sha, tree, parents):
        info = {"sha": sha, "parents": [{"sha": parent} for parent in parents]}
        path = f"commits/{sha}"
        self.routes[path] = info | {"url": URL+path, "commit": {"message": "PRIVATE_MESSAGE", "tree": {"sha": tree}}}
        self.routes["git/"+path] = info | {"url": URL+"git/"+path, "tree": {"sha": tree}}
        check = {"head_sha": sha, "app": {"id": TESTS["issuer"]}, "id": 99, "name": TESTS["name"],
                 "url": URL+"check-runs/99", "status": "completed", "conclusion": "success",
                 "output": {"title": "PRIVATE_OUTPUT"}}
        self.routes[path+"/check-runs?filter=latest&per_page=100"] = {"total_count": 1, "check_runs": [check]}
        self.routes[path+"/statuses?per_page=100"] = [{"id": 100, "state": "success", "context": LINT["name"],
                                                       "creator": {"id": LINT["issuer"]}, "url": URL+"statuses/"+sha}]

    def save(self, pulls=None):
        bot.scenario(self.h, REPO, self.alerts, [self.pr] if pulls is None else pulls,
                     identity=events.IDENTITY, routes=self.routes)

    def ci(self, mode):
        url = f"projects/{self.pid}/github"
        return self.h.request(url, self.h.request(url) | {"ci": mode,
                                  "required": [TESTS, LINT] if mode == "required" else []})

    def board(self):
        return events.state(self.h, self.pid)

    def item(self):
        return next(i for i in self.board()["items"] if i["source"] == "pr" and i["number"] == 42)

    def form(self, operation, **extra):
        state = self.h.request("maintenance")
        p = events.state(self.h, self.pid, state)
        return {key:p[key] for key in ("revision", "environment_revision", "github_revision")} | {
            "request_id": str(uuid.uuid4()), "model_revision": state["revision"], "operation": operation, **extra}

    def call(self, operation, status=200, **extra):
        return self.h.request(self.endpoint, self.form(operation, **extra), status=status)

    def wait(self, status="verified"):
        item = self.item()
        assert item["run_id"], item
        return self.h.wait_for({"id": item["run_id"], "conversation_id": item["conversation_id"]}, status, self.pid)

    def verify(self):
        self.call("verify_pr", item=self.item()["id"])
        return self.wait()

    def notify(self):
        self.h.request(self.endpoint+"/notify", {"revision": self.board()["notify"]["revision"], "enabled": True})

    def notice(self, run, kind):
        told = until(lambda: self.h.sql(f"SELECT kind FROM maintenance_notifications WHERE run_id='{run['id']}' AND accepted"),
                     lambda: self.board()["notify"])
        assert told == kind, told
        assert self.h.notify.requests[-1]["click"] == f"https://{self.h.HOST}/?review={run['id']}"


def guards(h, p, fresh):
    item = p.item()
    assert p.board()["pr_local"] and item["can_verify"] and not item["can_prepare"]
    assert p.board()["events"]["action"] == "off" and not p.board()["notify"]["enabled"]
    assert not events.state(h, fresh["id"])["items"]
    packet = p.form("verify_pr", item=item["id"])
    initial = p.log.read_text()
    h.request(p.endpoint, packet, remote=h.USER, status=403)
    # Even two projects operated by the same owner need their own selection.
    other = f"projects/{fresh['id']}"
    dev.settings(h, fresh, verify=CHECK)
    h.request(other+"/github", {"revision": 0, "repository": REPO, "ci": "off", "required": []})
    events.mode(h, fresh["id"], "prepare")
    grant = events.state(h, fresh["id"])
    h.request(other+"/maintenance", packet | {
        key: grant[key] for key in ("revision", "environment_revision", "github_revision")}, status=409)
    assert not grant["items"]
    p.call("verify_pr", item=next(i["id"] for i in p.board()["items"] if i["source"] == "alert"), status=409)
    h.request(p.endpoint, packet | {"head": p.head}, status=422, raw=True)
    p.call("set", mode="track")
    p.call("verify_pr", item=item["id"], status=400)
    p.call("set", mode="prepare")
    h.request(p.endpoint, packet, status=409)
    peer = h.request(f"projects/{p.pid}/environments", {"action": "register", "machine": {
        "kind": "tailscale", "name": "Dev guest", "platform": "linux",
        "address": "devbox", "runner": "runner-fixture"}})["id"]
    dev.settings(h, p.project, verify=CHECK, target=peer)
    assert not p.board()["pr_local"] and not p.item()["can_verify"]
    p.call("verify_pr", item=item["id"], status=400)
    dev.settings(h, p.project, verify=CHECK)
    assert p.log.read_text() == initial
    p.call("pickup")
    assert not h.sql("SELECT id FROM runs")
    p.alerts = "unavailable"
    p.save()
    p.call("sync")
    assert p.board()["alerts"] == "incomplete" and p.item()["can_verify"]

    def held(text):
        packet = p.form("verify_pr", item=item["id"])
        h.request(p.endpoint, packet)
        row = p.item()
        assert row["state"] == "blocked" and text in row["hold"] and not row["run_id"], row
        before = p.log.read_text()
        h.request(p.endpoint, packet)
        assert before == p.log.read_text()

    def alter(path, **changes):
        old = p.routes[path]
        p.routes[path] = old | changes
        p.save()
        p.routes[path] = old

    for changes, text in [
        ({"id": 12345}, "changed"),
        ({"draft": True}, "open"),
        ({"state": "closed", "merged": True}, "open"),
        ({"head": p.pr["head"] | {"repo": {"id": 12345, "full_name": "another/repo"}}}, "open"),
        ({"user": p.pr["user"] | {"id": 100}}, "open"),
    ]:
        alter("pulls/42", **changes)
        held(text)
    alter("git/commits/"+p.head, parents=[])
    held("one commit")
    tree = "git/trees/"+p.tree
    alter(tree, truncated=True)
    held("file modes")
    alter(tree, tree=[r for r in p.routes[tree]["tree"] if r["path"] != "calculator.py"])
    held("file modes")
    p.save()
    dirty = h.repo / "calculator.py"
    original = dirty.read_bytes()
    dirty.write_bytes(original+b"# operator edits\n")
    held("clean")
    assert dirty.read_bytes() == original+b"# operator edits\n"
    dirty.write_bytes(original)

    p.ci("required")
    path = f"commits/{p.head}/check-runs?filter=latest&per_page=100"
    check, = p.routes[path]["check_runs"]
    for rows in [[], [check | {"conclusion": None, "status": "in_progress"}],
                 [check | {"app": {"id": 11}}], [check | {"head_sha": p.base}],
                 [check, check | {"id": 100, "url": URL+"check-runs/100"}]]:
        alter(path, check_runs=rows, total_count=len(rows))
        held("required GitHub checks")
    p.ci("off")
    p.save()
    assert not h.sql("SELECT id FROM runs") and not h.notify.requests
    assert "PRIVATE" not in json.dumps(p.board())
    print("✓ Private admission, exact source and required CI holds without model usage", flush=True)


def queue(h, p):
    def begin():
        block = h.request(f"projects/{p.pid}/runs", {"kind": "ask", "prompt": "Long running maintenance blocker"})
        h.await_input(block)
        p.call("verify_pr", item=p.item()["id"])
        assert p.item()["state"] == "queued"
        return block

    def stop(block):
        h.request(f"runs/{block['id']}/cancel", {})
        run = p.wait("blocked")
        assert not run["delivery"]["rounds"]
        assert not h.sql(f"SELECT step FROM model_usage WHERE run_id='{run['id']}'")

    block = begin()
    p.call("verify_pr", item=p.item()["id"], status=409)
    p.pr["id"] += 1
    p.save()
    stop(block)
    p.pr["id"] -= 1
    p.save()
    block = begin()
    snapshot = h.request("maintenance")
    h.request("maintenance", {"revision": snapshot["revision"], "roster_revision": snapshot["roster_revision"],
                              "lead": events.LEAD | {"effort": "medium"}})
    stop(block)
    block = begin()
    dev.settings(h, p.project, verify=CHECK, named=NAMED)
    stop(block)
    meter = Path(h.env["CODEX_HOME"]) / "simulated-percent"
    assert meter.parent == h.state.parent / "fixture-codex-home"
    meter.write_text("90")
    p.call("verify_pr", item=p.item()["id"])
    run = p.wait("blocked")
    assert "usage reserve" in run["progress"] and not h.sql(f"SELECT step FROM model_usage WHERE run_id='{run['id']}'")
    meter.write_text("10")
    print("✓ Worker rejects replaced PRs, changed lead or checks and low usage reserve before assessment", flush=True)


def exact(h, p):
    item = p.item()
    h.request(f"projects/{p.pid}/presets", {"role": "REV", "workload": "medium",
              "provider": "codex", "model": "project-reviewer", "effort": "high"})
    p.notify()
    key = str(uuid.uuid4())
    args = ("maintenance", "verify-pr", p.pid, item["id"], "--request-id", key)
    reads = p.log.read_text()
    h.cli(*args)
    run = p.wait()
    p.notice(run, "integration")
    assert run["model"] == "maintenance" and run["effort"] == "medium" and run["git_handoff"]
    assert p.item()["work_ref"] == run["work_ref"] and run["work_ref"]["title"] == "Dependabot PR #42 · minimist (npm)"
    assert not run["input_open"] and not run["jobs"] and run["delivery"]["repairs"] == 1
    assert h.sql(f"SELECT step FROM model_usage WHERE run_id='{run['id']}' ORDER BY step") == "lead\nreview"
    source = run["delivery"]["bot_pr"]
    assert source["id"] == p.pr["id"] and source["repository_id"] == events.IDENTITY["id"]
    round_, = run["delivery"]["rounds"]
    assert round_["reviewer"]["model"] == "project-reviewer"
    assert round_["base"] == p.base and round_["tree"] == p.tree and round_["verdict"] == "approved"
    assert [r["label"] for r in round_["checks"]] == ["Verification", "Tarball path"]
    assert all(r["tree"] == p.tree and r["status"] == "passed" for r in round_["checks"])
    assert "PRIVATE" not in json.dumps(run)
    assert b"1.2.7" in (h.repo/"package.json").read_bytes()
    assert git(h.repo, "rev-parse", "HEAD").decode() == p.base and not git(h.repo, "status", "--porcelain")
    assert "check-runs?" not in p.log.read_text()[len(reads):]
    assert p.item()["state"] == "integration" and not p.item()["can_verify"]
    invalid = h.sql(f"""BEGIN;
        UPDATE runs SET delivery=jsonb_set(delivery,'{{rounds,0,checks,1,tree}}', '"{p.base}"')
            WHERE id='{run["id"]}';
        SELECT state FROM maintenance_status WHERE id='{item["id"]}';
        ROLLBACK;""")
    assert "blocked" in invalid.splitlines()
    observation = p.item()["bot_pr"]
    receipt = h.request(f"runs/{run['id']}/github")["receipt"]
    assert receipt["ready"] and receipt["ci"] == "off" and receipt["tree"] == p.tree
    assert observation == {"number": 42, "package": "minimist", "from": "1.2.7", "to": "1.2.8",
                         "tree": p.tree, "head": p.head, "base": p.base, "local": False, "receipt": receipt}
    h.request(f"runs/{run['id']}/github", remote=h.USER, status=404)
    h.request(f"state?review={run['id']}", remote=h.USER, status=404)
    h.request(p.endpoint, p.form("sync") | {"request_id": key}, status=409)
    reads = p.log.read_text()
    h.stop()
    h.launch()
    h.cli(*args)
    assert p.log.read_text() == reads and p.item()["run_id"] == run["id"] and len(h.notify.requests) == 1
    p.save([])
    p.call("sync")
    assert p.item()["state"] == "closed" and p.item()["run_id"] == run["id"]
    assert not h.request(f"runs/{run['id']}/github")["receipt"]["ready"]
    p.call("verify_pr", item=item["id"], status=409)
    p.save()
    p.call("sync")
    assert p.item()["state"] == "blocked" and p.item()["bot_pr"]["receipt"]["stale"]
    # Open again, it is verified again: nobody checks one by hand.
    run = p.verify()
    p.notice(run, "integration")
    fresh = h.request(f"runs/{run['id']}/github")["receipt"]
    assert fresh["ready"] and fresh["id"] != receipt["id"]
    assert p.item()["state"] == "integration" and p.item()["run_id"] == run["id"]
    p.pr["head"]["sha"] = "a"*40
    p.save()
    p.call("sync")
    assert p.item()["state"] == "blocked" and p.item()["bot_pr"]["receipt"]["stale"]
    p.pr["head"]["sha"] = p.head
    p.save()
    p.ci("advisory")
    p.call("sync")
    assert p.item()["state"] == "blocked" and not p.item()["bot_pr"]["receipt"]["ready"]
    print("✓ CLI replay, two independent roles, exact named checks, approved tree and private receipt", flush=True)


def drift(h, p):
    path = f"commits/{p.head}/check-runs?filter=latest&per_page=100"
    check, = p.routes[path]["check_runs"]
    check["conclusion"] = "failure"
    original = check["name"]
    check["name"] = "Example\u200b check\n"
    p.save()
    run = p.verify()
    p.notice(run, "integration")
    assert p.item()["state"] == "integration"
    receipt = p.item()["bot_pr"]["receipt"]
    observed, = (row for row in receipt["checks"] if row["source"] == "check")
    assert receipt["ready"] and observed["state"] == "failure" and observed["name"] == "Example check"
    choices = h.request(f"projects/{p.pid}/github/checks")["checks"]
    assert "Example check" not in [key["name"] for key in choices]
    check["name"] = original
    check["conclusion"] = "success"
    p.save()
    p.ci("required")
    assert p.item()["state"] == "blocked"
    home = Path(h.env["CODEX_HOME"])
    assert home == h.state.parent / "fixture-codex-home"
    decisions = f"projects/{p.pid}/decisions"
    decision = h.request(decisions, {"body": "Check dependencies."})["id"]
    for changed in ("ci", "id"):
        (home/"wait-review").touch()
        p.call("verify_pr", item=p.item()["id"])
        try:
            until(lambda: (home/"reviewing").exists())
            assert (home/"reviewing").exists(), p.item()
            # Replacing a decision must not suppress the notice of a real problem.
            decision = h.request(decisions, {"body": f"Check the {changed}.", "supersedes": decision})["id"]
            if changed == "id":
                p.pr["id"] += 1
            else:
                check["conclusion"] = "failure"
            p.save()
        finally:
            (home/"wait-review").unlink()
            (home/"reviewing").unlink(missing_ok=True)
        run = p.wait()
        p.notice(run, "blocked")
        assert run["git_handoff"] and p.item()["state"] == "blocked"
        receipt = p.item()["bot_pr"]["receipt"]
        assert not receipt["ready"]
        if changed == "id":
            assert receipt["result"] == "changed"
            p.pr["id"] -= 1
        else:
            assert receipt["result"] == "match" and receipt["checks"][0]["state"] == "failure"
            check["conclusion"] = "success"
        p.save()
    print("✓ Advisory stays informative, Required CI and PR drift withhold integration alerts", flush=True)


def other(h, p):
    """Not npm: a Python requirement and a workflow in one update, in folders,
    with a file it no longer needs. A change to a link waits for a person."""
    repo, before = h.repo, (p.tree, p.head, p.pr["head"]["ref"], p.item()["run_id"])

    def commit(ref, *link):
        p.tree = git(repo, "write-tree").decode()
        if link:
            entry = git(repo, "hash-object", "-w", "--stdin", data=b"calculator.py").decode()
            git(repo, "update-index", "--add", "--cacheinfo", "120000", entry, "link")
            p.tree = git(repo, "write-tree").decode()
        p.head = git(repo, "commit-tree", p.tree, "-p", p.base, "-m", "Bot " + ref).decode()
        git(repo, "reset", "-q", "--hard", p.base)
        p.pr["head"] |= {"sha": p.head, "ref": "dependabot/" + ref}
        p.serve(p.tree)
        p.add_commit(p.head, p.tree, [p.base])
        p.save()
        p.call("sync")

    write_other(repo, 5)
    commit("pip/multi-1", "link")
    p.call("verify_pr", item=p.item()["id"])
    assert "Review it yourself" in p.item()["hold"] and p.item()["run_id"] == before[3], p.item()
    write_other(repo, 5)
    commit("pip/requests-5.0")
    dev.settings(h, p.project, verify=SANDBOX + """test "$PIP_NO_INDEX" = 1
grep -q 'requests==5.0' requirements.txt
grep -q 'checkout@v5' .github/workflows/ci.yml""", named=[])
    run = p.verify()
    assert run["work_ref"]["title"] == "Dependabot PR #42 · requests-5.0 (pip)", run["work_ref"]
    assert "It changes .github/workflows/ci.yml, requirements.txt." in run["prompt"], run["prompt"]
    source, (round_,) = run["delivery"]["bot_pr"], run["delivery"]["rounds"]
    assert source["files"] == sorted(OTHER) and source["ecosystem"] == "pip" and not source["from"], source
    assert round_["tree"] == p.tree and round_["verdict"] == "approved", round_
    assert p.item()["state"] == "integration" and p.item()["bot_pr"]["ecosystem"] == "pip", p.item()
    # Nothing of it reached the project's own files.
    assert (repo / OTHER[0]).read_text() == "requests==4.0\n" and not git(repo, "status", "--porcelain")
    p.tree, p.head, ref, _ = before
    p.pr["head"] |= {"sha": p.head, "ref": ref}
    p.save()
    dev.settings(h, p.project, verify=CHECK, named=NAMED)
    p.call("sync")
    print("✓ An update of other files and ecosystems is checked the same way; a link waits for a person", flush=True)


def repair(h, p):
    dev.settings(h, p.project, verify=CHECK, named=NAMED, drive=SANDBOX + "python3 -B -c 'from calculator import add; print(add(2, 3)); assert add(2, 3) == 5'")
    p.call("set", mode="drive")
    p.notify()
    run = p.verify()
    p.notice(run, "blocked")
    first, second = run["delivery"]["rounds"]
    assert run["diff_truncated"] and first["verdict"] == "changes_requested"
    assert first["tree"] == p.tree and not first["drive"]["passed"]
    assert second["tree"] != p.tree and second["drive"]["passed"]
    assert second["verdict"] == "approved" and run["git_handoff"]
    assert p.item()["state"] == "blocked" and p.item()["bot_pr"]["local"]
    receipt = p.item()["bot_pr"]["receipt"]
    assert receipt["tree"] == p.tree and not receipt["ready"]
    assert b"a - b" in (h.repo/"calculator.py").read_bytes()
    print("✓ Failed Live drive leads to one verified local repair, separate from the source PR", flush=True)
    p.ci("off")
    handoff.local(h, p, run)
    p.ci("required")
    dev.settings(h, p.project, verify=CHECK, named=NAMED, drive=SANDBOX + "grep '1.2.8' package.json")


def upgrade(h, p):
    # Replay the new schema over a live alert-only subscription in this
    # disposable cluster. The setting, opaque identity and scope must survive.
    before = p.board()["events"]
    assert before["action"] == "prepare"
    migrations = Path(os.environ.get("SF_TEST_MIGRATIONS", "migrations"))
    sql = (migrations/"0052_maintenance_pr.sql").read_text()
    h.stop()
    h.sql("""BEGIN;
        DROP VIEW maintenance_status;
        DROP VIEW maintenance_pr_reviews;
        ALTER TABLE maintenance_items DROP COLUMN hold;
        ALTER TABLE maintenance_attempts DROP COLUMN stale_receipt;
        ALTER TABLE maintenance_projects DROP CONSTRAINT maintenance_projects_event_action_check,
            ADD CHECK(event_action IN ('off','sync','prepare'));
    """ + sql + "COMMIT;")
    h.launch()
    assert p.board()["events"] == before


def automatic(h, p):
    def policy(action, status=200):
        body = {"action": action, "revision": p.board()["events"]["revision"]}
        if action != "off":
            body.update(repository_id=events.REPO_ID, installation_id=events.INSTALLATION_ID)
        return h.request(p.endpoint+"/events", body, status=status)

    def change_head():
        p.head = git(h.repo, "commit-tree", p.tree, "-p", p.base, "-m", "New bot commit "+p.head).decode()
        p.pr["head"]["sha"] = p.head
        p.add_commit(p.head, p.tree, [p.base])

    def pull(**fields):
        p.pr["updated_at"] = events.fresh_time()
        p.save()
        return events.envelope(h, {"action": "synchronize", "number": 42, "pull_request": p.pr | fields,
            "repository": events.IDENTITY, "installation": {"id": int(events.INSTALLATION_ID)}}, "pull_request")

    def post(packet, expected="held"):
        result = h.request(events.IMPORT, packet, headers=events.HEADERS)
        assert result["status"] == expected, result
        assert "PRIVATE" not in json.dumps(result)
        return result["reason"]

    def count():
        return int(h.sql("SELECT count(*) FROM maintenance_attempts"))

    assert p.board()["events"]["action"] == "off"
    initial = count()
    p.alerts = [bot.alert(REPO)]
    change_head()
    policy("prepare")
    upgrade(h, p)
    policy("verify_pr", 409)
    post(pull(), "synced")
    assert count() == initial and p.item()["head"] == p.head
    policy("off")
    policy("verify_pr")
    row, packet = events.alert(h, 21, when=events.fresh_time())
    p.alerts = [row]
    p.save([])
    post(packet, "synced")
    assert "exact open item" in post(pull(id=p.pr["id"]+1))
    p.pr["draft"] = True
    assert "non-draft" in post(pull())
    p.pr["draft"] = False
    assert count() == initial and p.board()["events"]["today"] == 0
    block = h.request(f"projects/{p.pid}/runs", {"kind": "ask", "prompt": "Long running maintenance blocker"})
    h.await_input(block)
    packet = pull()
    post(packet, "queued")
    policy("off")
    h.request(f"runs/{block['id']}/cancel", {})
    blocked = p.wait("blocked")
    assert not h.sql(f"SELECT step FROM model_usage WHERE run_id='{blocked['id']}'")
    h.stop()
    h.launch()
    policy("prepare_and_verify")
    post(packet, "duplicate")
    post(packet | {"delivery": str(uuid.uuid4())}, "duplicate")
    # Shift only this fixture's UTC count. A new hint on the
    # previous source still cannot purchase another assignment.
    h.sql(f"UPDATE maintenance_events SET started_on=started_on-1 WHERE project_id='{p.pid}'")
    assert "already attempted" in post(pull())
    assert count() == initial+1
    row, packet = events.alert(h, 23, when=events.fresh_time())
    p.alerts = [row]
    p.save()
    assert "may already update this package" in post(packet)
    change_head()
    p.alerts = "unavailable"
    packet = pull()
    with ThreadPoolExecutor(2) as pool:
        results = pool.map(lambda _: h.request(events.IMPORT, packet, headers=events.HEADERS), range(2))
        assert sorted(r["status"] for r in results) == ["duplicate", "queued"]
    run = p.wait()
    settings = p.board()["events"]
    assert settings["action"] == "prepare_and_verify" and settings["today"] == 1
    assert p.board()["alerts"] == "incomplete" and p.board()["prs"] == "complete"
    assert settings["last"]["work_ref"] == run["work_ref"] == p.item()["work_ref"]
    assert settings["last"]["package"] == "minimist" and settings["last"]["source"] == "pr"
    assert count() == initial+2 and run["delivery"]["bot_pr"]["head"] == p.head
    assert run["delivery"]["rounds"][0]["drive"]["passed"]
    assert "PRIVATE" not in json.dumps(p.board())
    p.notice(run, "integration")
    policy("off")
    print("✓ Separate PR consent, replay after restart and exact new head pickup", flush=True)
    return run


def exercise(h, project, fresh):
    p = setup(h, project)
    guards(h, p, fresh)
    queue(h, p)
    exact(h, p)
    drift(h, p)
    other(h, p)
    repair(h, p)
    run = automatic(h, p)
    assert p.item()["state"] == "integration" and p.item()["bot_pr"]["receipt"]["ci"] == "complete"
    handoff.receipt(h, p, run)
    handoff.merged(h, project, p, run)
