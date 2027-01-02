"""An agent's request becomes a published release, run via integration.py --releases.

git_push.py's file:// repository and the gh fixture stand in for GitHub
(github_pr.py, releasing): they refuse to move a tag, to change a published
release or to publish before the tag is there. The checksums and the signature
are checked with the tools a person has, sha256sum and ssh-keygen."""
import json
import platform
import secrets
import subprocess
import time
from pathlib import Path

import git_push
import packs
import pr_watch
import testbox
from vault_password import protect, reboot, unlock
from waiting import until

REPO = git_push.REPO
PLAN = {
    "build": [{"name": "Package", "run": "sh release/build.sh"}],
    "files": ["dist/calculator-{version}-*.tar.gz", "dist/calculator-{version}.txt"],
    "test": [{"name": "Unpack", "run": "sh release/test.sh"}],
}
BUILD = """set -eu
test "$RELEASE_TAG" = "v$RELEASE_VERSION"
test -z "$(env | grep -iE 'token|secret|ssh|SF_' || true)"
test ! -s .git
if unshare -rn true 2>/dev/null; then echo "a build can start sandboxes"; exit 8; fi
echo "building $RELEASE_VERSION from $RELEASE_COMMIT"
mkdir -p dist/calculator
cp calculator.py dist/calculator/
printf '%s' "$RELEASE_VERSION" > dist/calculator/VERSION
tar -czf "dist/calculator-$RELEASE_VERSION-linux.tar.gz" --mtime="@$SOURCE_DATE_EPOCH" -C dist calculator
echo "Calculator $RELEASE_VERSION" > "dist/calculator-$RELEASE_VERSION.txt"
"""
TEST = """set -eu
cd "$(mktemp -d)"
tar -xzf "$RELEASE_FILES/calculator-$RELEASE_VERSION-linux.tar.gz"
test "$(cat calculator/VERSION)" = "$RELEASE_VERSION"
if ( echo x >> "$RELEASE_FILES/calculator-$RELEASE_VERSION.txt" ) 2>/dev/null; then exit 9; fi
unshare -rn true
echo "tested $RELEASE_VERSION"
"""


def install(h):
    root = h.state.parent
    (root / "releases.json").write_text(json.dumps({"releases": [], "assets": [], "faults": {}}))
    pr_watch.install(h)
    testbox.install(h)
    packs.install(h)


def exercise(h, project, fresh):
    root, repo, sql = h.state.parent, h.repo, h.sql
    remote = git_push.remote_root(h) / f"{REPO}.git"
    store = root / "releases.json"
    path = "projects/" + project["id"]
    token = (root / "gh-login-token").read_text()
    seen = []

    def api(*args, **kwargs):
        result = h.request(*args, **kwargs)
        seen.append(json.dumps(result))
        return result

    def git(*args):
        return git_push.git("--git-dir", str(remote), *args)

    def github():
        return json.loads(store.read_text())

    def fault(**faults):
        state = github()
        state["faults"] = faults
        store.write_text(json.dumps(state))

    def commit(files, message):
        """The project's work as someone merged it on GitHub: the checkout here does not have it yet."""
        work = root / "work"
        if not work.exists():
            git_push.git("clone", "-q", str(remote), str(work))
        git_push.git("-C", str(work), "pull", "-q", "--ff-only", "origin", "main")
        for name, text in files.items():
            (work / name).parent.mkdir(parents=True, exist_ok=True)
            (work / name).write_text(text)
        git_push.git("-C", str(work), "add", "-A")
        git_push.git("-C", str(work), "-c", "user.name=Test", "-c", "user.email=test@example.test", "commit", "-qm", message)
        git_push.git("-C", str(work), "push", "-q", "origin", "HEAD:refs/heads/main")
        return git("rev-parse", "refs/heads/main")

    def agent(*calls, kind="ask", **extra):
        """One turn of an agent that runs these sc release commands."""
        prompt = "RELEASE_SC " + json.dumps(calls)
        run = h.wait_for(h.request(path + "/runs", {"prompt": prompt, "kind": kind,
                         "selection": {"provider": "codex", "workload": "question"}, **extra}), "complete", timeout=90)
        said = json.loads(run["answer"].split("RELEASE_SAID ", 1)[1].split(" RELEASE_END", 1)[0])
        # The turn that waits is told to make room for REV's. The release goes on without it.
        for answer in said:
            if answer[0] == 3 and "Live drive" in answer[1]:
                assert "End your turn" in answer[1], answer
                row = until(lambda: (r := last())["status"] not in ("waiting", "running") and r, "the live drive", 90)
                answer[:] = [{"published": 0, "held": 3}.get(row["status"], 1), row["version"] + " · " + row["line"]]
        seen.append(json.dumps(said))
        return said

    def releases():
        return api(path + "/releases")

    def last():
        return releases()["releases"][0]

    def reaches(status, timeout=60):
        return until(lambda: (r := last())["status"] == status and r, status, timeout)

    def look(name, version, line=None, buttons=(), settings=(), press=None):
        """The line on the chat page and Settings → Releases in a browser (releases.mjs)."""
        subprocess.run(["node", "tests/releases.mjs", str(h.port), json.dumps({"project": project["id"], "name": name,
            "version": version, "line": line, "buttons": buttons, "settings": settings, "press": press})], check=True)

    def published(version):
        """Everything a person can check about it, with their own tools."""
        state = github()
        release = next(r for r in state["releases"] if r["tag_name"] == "v" + version)
        assert release["draft"] is False
        folder = root / "downloads" / version
        folder.mkdir(parents=True)
        for asset in state["assets"]:
            if asset["release"] == release["id"]:
                (folder / asset["name"]).write_bytes((root / "release-files" / str(asset["id"])).read_bytes())
        names = sorted(p.name for p in folder.iterdir())
        assert names == state["published_with"], (names, state["published_with"])
        subprocess.run(["sha256sum", "--strict", "-c", "SHA256SUMS"], cwd=folder, check=True, stdout=subprocess.PIPE)
        listed = {line.split("  ")[1] for line in (folder / "SHA256SUMS").read_text().splitlines()}
        assert listed == set(names) - {"SHA256SUMS", "SHA256SUMS.sig", "allowed_signers"}

        def verify(text):
            return subprocess.run(["ssh-keygen", "-Y", "verify", "-f", "allowed_signers", "-I", REPO, "-n", "file",
                                   "-s", "SHA256SUMS.sig"], cwd=folder, input=text, capture_output=True)
        good = verify((folder / "SHA256SUMS").read_bytes())
        assert good.returncode == 0 and releases()["key"]["fingerprint"].encode() in good.stdout, good
        assert releases()["key"]["line"] in (folder / "allowed_signers").read_text()
        assert verify((folder / "SHA256SUMS").read_bytes().replace(b"calculator", b"calculatos")).returncode != 0
        return release, folder

    base = git_push.git("-C", str(repo), "rev-parse", "HEAD")
    branch = git_push.git("-C", str(repo), "symbolic-ref", "--short", "HEAD")
    git("fetch", "-q", str(repo), base + ":refs/heads/main")
    git_push.git("-C", str(repo), "remote", "add", "origin", "https://github.com/" + REPO + ".git")
    git_push.expect(h, token)

    # Without GitHub there is nothing to release to.
    [[code, said]] = agent(["start", "1.0.0", "--notes", "First."])
    assert code == 1 and "not connected to GitHub" in said, said
    current = h.request(path + "/github")
    h.request(path + "/github", {"revision": current["revision"], "repository": REPO, "ci": "off", "required": []})
    assert releases()["steps"] is None and releases()["key"] is None

    # What a project still has to do comes back as one sentence.
    [[code, _], [waited, why]] = agent(["start", "1.0.0", "--notes", "First."], ["wait", "--for", "60"])
    assert code == 0 and waited == 1 and "There is no .subfloor/release.json in main" in why, why
    assert api("state?project=" + project["id"])["release"]["line"] == why.split(" · ", 1)[1]
    commit({".subfloor/release.json": json.dumps({**PLAN, "deploy": "now"})}, "Release file")
    [[code, said], [waited, why]] = agent(["continue"], ["wait", "--for", "60"])
    assert waited == 1 and "unknown field `deploy`" in why, why
    print("✓ Without GitHub, a release file or a right one, the agent and the person read the same one sentence.", flush=True)

    # Two cards with work that is in the release: one is whole, one has a part left.
    cards = {title: api(path + "/features", {"title": title, "status": "in_progress"})["id"] for title in ("Better addition", "Subtraction")}
    for (title, card), state in zip(cards.items(), ("built", "left")):
        sql(f"""WITH r AS (INSERT INTO runs(conversation_id,feature_id,kind,prompt,dev,verify,status,diff,delivery,finished_at)
                    SELECT conversation_id,'{card}','build','{title}','true','true','verified','','{{"rounds":[]}}',now()
                    FROM runs WHERE conversation_id IS NOT NULL ORDER BY created_at DESC LIMIT 1 RETURNING id)
                INSERT INTO delivery_cards(run_id,feature_id,state,remaining)
                SELECT id,'{card}','{state}',{"'Negative numbers'" if state == "left" else "NULL"} FROM r""")

    # The whole way, from a request in a chat.
    tip = commit({".subfloor/release.json": json.dumps(PLAN), "release/build.sh": BUILD, "release/test.sh": TEST}, "Release steps")
    notes = "## Better addition\n\nIt adds now."
    [[code, said], [waited, done]] = agent(
        ["start", "1.0.0", "--notes", notes + "\n\nCo-Authored-By: Claude <noreply@anthropic.com>"],
        ["wait", "--for", "90"])
    [[_, log], [again, refused]] = agent(["log"], ["start", "1.0.0", "--notes", notes])
    assert code == 0 and waited == 0 and "Published" in done, (said, done, log)
    assert "building 1.0.0 from " + tip in log and "tested 1.0.0" in log, log
    assert again == 1 and "published already" in refused, refused
    release, folder = published("1.0.0")
    whole, part = (next(f for f in api(path + "/plan")["features"] if f["id"] == card) for card in cards.values())
    assert whole["status"] == "shipped" and whole["release"]["version"] == "1.0.0" and not whole["delivered"], whole
    assert part["status"] == "in_progress" and part["release"]["version"] == "1.0.0", part
    assert part["delivered"] == {"left": "Negative numbers"} and "Shipped with it: Feature #1\n" in log, (part, log)
    # Afterwards, on its own, the server clears away what the work left.
    log = Path(h.state) / "releases" / sql("SELECT id FROM releases WHERE version='1.0.0' AND status='published'") / "log"
    until(lambda: "Cleaned up after the release: " in log.read_text(), lambda: log.read_text())
    assert "Not cleaned" not in log.read_text(), log.read_text()
    assert release["body"].startswith(notes + "\n\n---\n") and release["prerelease"] is False, release["body"]
    assert git("rev-parse", "refs/tags/v1.0.0") == tip and release["target_commitish"] == tip
    assert git_push.git("-C", str(repo), "rev-parse", "HEAD") == base, "the checkout is left alone"
    row = last()
    assert row["url"] == release["html_url"] and row["can"] == dict.fromkeys(row["can"], False), row
    assert {f["name"] for f in row["files"]} == {p.name for p in folder.iterdir()}
    assert api("state?project=" + project["id"])["release"] is None
    assert not (h.state / "releases" / row["id"] / "files").exists(), "the built files are gone from the server"
    detail = f"releases/{row['id']}"
    original = log.read_bytes()
    try:
        log.write_bytes(b"example line\n" * 5500)
        full = api(detail)
        tail = api(detail + "/log")
        assert tail["status"] == "published" and tail["log"] == full["log"]
        assert len(tail["log"].encode()) == 64 * 1024
        query = detail + "/log?tag=" + tail["tag"] + "&status="
        assert api(query + "published") == {"status": "published", "tag": tail["tag"]}
        assert api(query + "running") == tail
        with log.open("ab") as out:
            out.write("final example €\n".encode())
        end = api(query + "published")
        assert end["tag"] != tail["tag"]
        assert end["log"] == api(detail)["log"] and end["log"].endswith("final example €\n")
    finally:
        log.write_bytes(original)

    print("✓ An agent's request became a published release: its commit tagged, its files whole, checksums and signature valid.", flush=True)

    # The key stays here: it is in no list of the vault, and nothing shows it.
    first = releases()["key"]
    assert first["fingerprint"].startswith("SHA256:") and sql("SELECT count(*) FROM vault_signing_keys WHERE sealed IS NOT NULL") == "1"
    assert api("vault")["entries"] == [] and api("vault?project=" + project["id"])["entries"] == []
    key = sql("SELECT id FROM vault_signing_keys")
    for action in ("reveal", "delete", "rotate"):
        h.request(f"vault/entries/{key}/{action}", {"version": 1, "value": "x" * 40}, status=(400, 404)[1] if action != "rotate" else 404)

    # Every step that can break off goes on without a second build, and never shows half a release.
    def builds():
        row = last()
        return api("releases/" + row["id"])["log"].count("building ")
    fault(draft="lost", upload=[None, "cut"], publish="lost", tag=403)
    [[_, said], [waited, why]] = agent(["start", "1.1.0", "--notes", "Second."], ["wait", "--for", "60"])
    assert waited == 1, why
    ways = [why]
    for _ in range(6):
        assert all(r["draft"] for r in github()["releases"] if r["tag_name"] == "v1.1.0"), "shown too early"
        [[_, said], [waited, why]] = agent(["continue"], ["wait", "--for", "60"])
        if waited == 0:
            break
        ways.append(why)
    assert waited == 0 and builds() == 1, (ways, builds())
    assert any("gh auth refresh" in w and "make the tag" in w for w in ways), ways
    published("1.1.0")
    assert len([r for r in github()["releases"] if r["tag_name"] == "v1.1.0"]) == 1
    print("✓ A lost answer, half a file and a missing right: it goes on where it stopped, with one build and one draft.", flush=True)

    # Cleaning up leaves nothing behind; a tag that is there is never moved.
    fault(publish=403)
    agent(["start", "1.2.0", "--notes", "Third."], ["wait", "--for", "60"])
    failed = reaches("failed")
    assert failed["can"]["clean_up"] and failed["can"]["continue"] and git("rev-parse", "refs/tags/v1.2.0")
    api(f"releases/{failed['id']}/stop", {}, remote=h.USER, status=403)
    api(f"releases/{failed['id']}/stop", {})
    reaches("cancelled")
    assert not [r for r in github()["releases"] if r["tag_name"] == "v1.2.0"] and "v1.2.0" not in git("tag").split()
    git("tag", "v1.2.0", base)
    [[_, _], [waited, why]] = agent(["start", "1.2.0", "--notes", "Third."], ["wait", "--for", "60"])
    assert waited == 1 and "a tag never moves" in why and git("rev-parse", "refs/tags/v1.2.0") == base, why
    assert not [r for r in github()["releases"] if r["tag_name"] == "v1.2.0"]
    (root / "read-only").touch()
    [[_, _], [waited, why]] = agent(["start", "1.2.1", "--notes", "Third."], ["wait", "--for", "60"])
    (root / "read-only").unlink()
    assert waited == 1 and "right to write Contents" in why, why
    print("✓ Clean up takes back the draft and its own tag; a tag that is there stays where it is; a read-only connection is named.", flush=True)

    # GitHub made the draft but asked to wait: that outlives a restart, and a stop leaves nothing behind.
    fault(draft={"after": 600})
    agent(["start", "1.2.1", "--notes", "Third."])
    until(lambda: last()["line"] == "Waiting for GitHub", "the wait")
    assert [r for r in github()["releases"] if r["tag_name"] == "v1.2.1"]
    h.crash()
    h.launch()
    row = last()
    assert row["status"] == "waiting" and row["line"] == "Waiting for GitHub" and row["can"]["stop"], row
    api(f"releases/{row['id']}/stop", {})
    reaches("cancelled")
    assert not [r for r in github()["releases"] if r["tag_name"] == "v1.2.1"], "a draft was left on GitHub"
    # What someone left in the project's Git folder in place of the commit counts for nothing.
    git_push.git("-C", str(repo), "update-ref", "refs/replace/" + tip, base)
    # Away for a moment, late, or asking to wait: it goes on by itself, with one build.
    fault(list=502, draft="lost", upload=[None, "late", "cut"], tag="late", publish={"after": 3}, download="broken")
    [[_, _], [waited, why]] = agent(["start", "1.2.1", "--notes", "Third."], ["wait", "--for", "80"])
    assert waited == 0 and builds() == 1 and not github()["faults"], (why, github()["faults"])
    published("1.2.1")
    # Not for ever, and never for what waiting does not change.
    fault(draft=502)
    sql("CREATE FUNCTION often() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.tries=99; RETURN NEW; END $$;"
        "CREATE TRIGGER often BEFORE INSERT OR UPDATE ON releases FOR EACH ROW EXECUTE FUNCTION often()")
    [[_, _], [waited, why]] = agent(["start", "1.2.2", "--notes", "Third."], ["wait", "--for", "60"])
    sql("DROP TRIGGER often ON releases")
    assert waited == 1 and why.endswith("GitHub did not answer. Try again later."), why
    api(f"releases/{last()['id']}/stop", {})
    reaches("cancelled")
    git_push.git("-C", str(repo), "update-ref", "-d", "refs/replace/" + tip)
    # No run sees what is built and signed, so none can put another file there.
    assert (h.state / "releases" / last()["id"] / "log").exists()
    assert agent(["look", str(h.state / "releases")]) == [[0, ""]]
    # A setting of the connection changes during a long step, and a stop comes as the last file arrives.
    commit({"release/build.sh": BUILD + "\nsleep 3\n"}, "Longer")
    fault(assets=[None, "pause"])
    agent(["start", "1.2.2", "--notes", "Third."])
    until(lambda: "building 1.2.2" in api("releases/" + last()["id"])["log"], "the build")
    current = h.request(path + "/github")
    h.request(path + "/github", {"revision": current["revision"], "repository": REPO, "ci": "advisory", "required": []})
    until(lambda: (root / "release-paused").exists(), "the last file")
    api(f"releases/{last()['id']}/stop", {})
    (root / "release-paused").unlink()
    reaches("cancelled")
    assert "v1.2.2" not in git("tag").split() and not [r for r in github()["releases"] if r["tag_name"] == "v1.2.2"]
    commit({"release/build.sh": BUILD}, "Short again")
    print("✓ While GitHub is away it waits and goes on by itself; a stop leaves nothing there; a new setting ends no release.", flush=True)

    # Where publishing deploys, everything is ready and the person publishes.
    assert api(path + "/releases", {"deploys": True})["deploys"] is True
    [[_, _], [waited, why], [asked, no]] = agent(
        ["start", "1.3.0-beta.1", "--notes", "Fourth."], ["wait", "--for", "60"], ["continue"])
    assert waited == 3 and "deploys to a server" in why and asked == 1, (why, no)
    held = last()
    draft = next(r for r in github()["releases"] if r["tag_name"] == "v1.3.0-beta.1")
    assert draft["draft"] and "v1.3.0-beta.1" not in git("tag").split()
    assert held["can"]["publish"]
    look("held", "1.3.0-beta.1", "deploys to a server", ["Publish", "Stop"],
         ["Publishing deploys to a server", "waits for a project admin to publish it", "Unpack", first["fingerprint"]], press="Publish")
    reaches("published")
    assert published("1.3.0-beta.1")[0]["prerelease"] is True
    api(path + "/releases", {"deploys": False})
    print("✓ Where publishing deploys, the draft waits without a tag until a person publishes it.", flush=True)

    # Nothing secret leaves in a file, also inside an archive in an archive.
    stash = "vaulted-" + secrets.token_hex(12)
    api("vault/entries", {"name": "Deploy notes", "kind": "custom", "value": stash})
    [[code, said]] = agent(["start", "1.4.0", "--notes", "Now with " + stash])
    assert code == 1 and "vault value" in said, said
    leak = BUILD.replace("tar -czf", "echo '" + stash[:12] + "''" + stash[12:] + "' > inner.txt; tar -czf dist/calculator/inner.tgz inner.txt\ntar -czf")
    commit({"release/build.sh": leak}, "Leak")
    [[_, _], [waited, why]] = agent(["start", "1.4.0", "--notes", "Fifth."], ["wait", "--for", "60"])
    assert waited == 1 and "vault value" in why and "inner.txt" in why, why
    row = last()
    assert row["step"] == "files" and row["findings"][0]["name"] == "Deploy notes" and not row["can"]["continue"], row
    assert not [r for r in github()["releases"] if r["tag_name"] == "v1.4.0"]
    look("leak", "1.4.0", "Not sent to GitHub", ["Clean up"], ["inner.txt", "Deploy notes"])
    # The repair is merged and the same version starts again.
    commit({"release/build.sh": BUILD}, "No leak")
    [[_, _], [waited, why]] = agent(["start", "1.4.0", "--notes", "Fifth."], ["wait", "--for", "60"])
    assert waited == 0, why
    published("1.4.0")
    print("✓ A vault value in the notes or two archives deep stops a release before GitHub sees anything.", flush=True)

    live_drives(h, project, agent, last, until, reaches, commit, github, api, look)

    # Stopped while it builds, and carried on after the server went away.
    slow = BUILD + "\nwhile [ ! -e /tmp/never ]; do echo waiting; sleep 0.2; done\n"
    commit({"release/build.sh": slow}, "Slow")
    agent(["start", "1.5.0", "--notes", "Sixth."])
    until(lambda: "waiting" in api("releases/" + last()["id"])["log"], "the build")
    assert last()["line"] == "Building · Package"
    look("building", "1.5.0", "Building · Package", ["Stop"], ["1.4.0", "From .subfloor/release.json"])
    [[code, said]] = agent(["start", "1.6.0", "--notes", "Too soon."])
    assert code == 1 and "1.5.0 is under way" in said, said
    h.crash()
    h.launch()
    until(lambda: api("releases/" + last()["id"])["log"].count("building ") == 2, "the second build")
    agent(["stop"])
    reaches("cancelled")
    state = github()
    state["faults"] = {"tag": "hang"}
    store.write_text(json.dumps(state))
    commit({"release/build.sh": BUILD}, "Fast")
    agent(["start", "1.5.0", "--notes", "Sixth."])
    until(lambda: (root / "release-held").exists(), "the tag")
    api(f"releases/{last()['id']}/stop", {}, status=409)
    h.crash()
    h.launch()
    reaches("published")
    assert git("rev-parse", "refs/tags/v1.5.0") == git("rev-parse", "refs/heads/main")
    published("1.5.0")
    # The server went away between the last comparison and saying so.
    h.crash()
    sql("UPDATE releases SET status='running',step='done' WHERE version='1.5.0' AND status='published'")
    h.launch()
    reaches("published")
    print("✓ A stopped build ends; a server that went away while it built or tagged goes on by itself.", flush=True)

    # Tests on a machine of their own, in the queue every agent uses.
    machine = testbox.discovered(h, testbox.BOX)
    previous = next(e for e in api(path + "/environments")["environments"] if e["active"])
    win = packs.windows(h, project)
    h.cli("env", "configure", project["id"], win, "--revision", "1", "--activate", "--pack", "windows",
          "--verify", "echo check")
    assert testbox.designate(h, "win-dev", "windows") == win
    setup = api(f"{path}/environments/{win}/test", {"revision": 2, "machine_revision": 1, "pack": "windows"})
    assert setup["status"] == "passed", setup
    gate = root / "testbox/boxes" / testbox.BOX / "wait-for-check"
    gate.touch()
    onbox = {**PLAN, "test": [*PLAN["test"], {"name": "Wait", "on": "test box",
             "run": 'while test -e "$SF_BOX_ROOT/wait-for-check"; do sleep .1; done'},
             {"name": "Install", "on": "test box", "run":
             "git log -1 --format=%H; sh release/test.sh; test \"$(git rev-parse HEAD)\" = \"$RELEASE_COMMIT\"; echo on $USER"}]}
    # A real box has its files to itself. This one's are the test's own, so they can be written.
    tip = commit({".subfloor/release.json": json.dumps(onbox), "release/test.sh": TEST.replace("exit 9", "true")}, "Test on a box")
    agent(["start", "1.6.0", "--notes", "Seventh."])
    until(lambda: sql(f"SELECT 1 FROM box_release_actions WHERE machine_id='{machine}' "
                      "AND action='test' AND state='started'"), "a held release box")
    import acceptance
    try:
        acceptance.pause(h, {"machine_id": machine}, True)
        packs.readings(h, project["id"], win)
    finally:
        gate.unlink()
    row = reaches("published")
    acceptance.pause(h, {"machine_id": machine}, False)
    h.cli("env", "use", project["id"], previous["id"], "--revision", str(previous["settings_revision"]))
    assert tip in api("releases/" + row["id"])["log"] and "on sf-test" in api("releases/" + row["id"])["log"]
    until(lambda: sql("SELECT count(*) FROM box_leases") == "0", "the box to be handed back")
    box = next(m for m in api("machines")["machines"] if m["id"] == machine)["box"]
    assert box["state"] == "idle", box
    work = root / "testbox/boxes" / testbox.BOX / "home/sf-test/work"
    assert not work.exists(), (list(p.name for p in work.iterdir()),
        sql(f"""SELECT string_agg(concat_ws('|', r.kind, r.status, r.question_set_aside,
                     r.live_drive IS NOT NULL, r.cancel_requested), ',')
                FROM runs r JOIN conversations c ON c.id=r.conversation_id
                WHERE c.project_id='{project["id"]}' AND r.status IN ('queued','running','blocked')"""))
    print("✓ Tests that need a machine ran on a test box with the commit and the files, and gave it back clean.", flush=True)

    earlier_results(h, project, agent, last, until, reaches, commit, api)

    # A mixed pool, deliberately in the wrong order. The Linux guest from
    # the previous release has a stale architecture fingerprint.
    pool = root / "testbox"
    status = pool / "status.json"
    inventory = json.loads(status.read_text())
    del inventory["Peer"]["vmbox"]
    start = len((pool / "ssh.log").read_text().splitlines())
    target = (f"SELECT machine_id,dev,verify,environment_revision,"
              f"(SELECT array_agg(assignment_id ORDER BY assignment_id) FROM project_environments WHERE project_id=p.id) "
              f"FROM projects p WHERE p.id='{project['id']}'")
    original = sql(target)
    arch = platform.machine()
    wrong = "aarch64" if arch == "x86_64" else "x86_64"

    def stub(host, tool, body):
        executable = pool / "boxes" / host / "fakebin" / tool
        executable.write_text("#!/bin/sh\n" + body + "\n")
        executable.chmod(0o755)

    def reveal(name, system, tools):
        host = name + ".example.ts.net"
        guest = pool / "boxes" / host
        testbox.make_box(guest)
        if system in ("darwin", "macos"):
            testbox.make_mac(guest)
        for tool, body in tools.items():
            stub(host, tool, body)
        inventory["Peer"][name] = {"ID": "node-" + name, "HostName": name, "DNSName": host + ".",
                                    "OS": system, "Tags": ["tag:sf-test"], "Online": True}
        tmp = status.with_suffix(".tmp")
        tmp.write_text(json.dumps(inventory))
        tmp.replace(status)
        return host, testbox.discovered(h, host)

    stub(testbox.BOX, "uname", f'[ "$1" != -m ] || {{ echo {wrong}; exit 0; }}; exec /usr/bin/uname "$@"')
    mac, _ = reveal("aaa-mac", "darwin", {})
    assert sql("SELECT platform FROM box_pool WHERE live ORDER BY lower(name) LIMIT 1") == "macos"
    plan = {**PLAN, "test_box": {"platform": "linux", "arch": "build",
            "tools": ["firefox", "unshare", "git", "tar", "release-fixture-tool"], "user_namespaces": True},
            "test": [{"name": "Upgrade", "on": "test box", "run":
                      'test "$(git rev-parse HEAD)" = "$RELEASE_COMMIT"; sh release/test.sh; touch .upgrade'},
                     {"name": "All suites", "on": "test box", "run":
                      'test -f .upgrade; release-fixture-tool; test -s "$RELEASE_FILES/calculator-$RELEASE_VERSION.txt"'}]}
    commit({".subfloor/release.json": json.dumps(plan)}, "Require a compatible Linux test machine")

    def waiting(version):
        [[code, said]] = agent(["start", version, "--notes", "Exercise release selection."])
        assert code == 0, said
        rid = last()["id"]
        queued = until(lambda: sql(f"SELECT id FROM box_queue WHERE release_id='{rid}' AND finished_at IS NULL "
                                   f"AND platform='linux' AND arch='{arch}' AND user_namespaces "
                                   f"AND 'release-fixture-tool'=ANY(capabilities)"), "a compatible machine request")
        assert "Waiting for a compatible" in last()["line"]
        assert sql(f"SELECT steps->'test_box'->>'arch' FROM releases WHERE id='{rid}'") == arch
        return rid, queued

    wait_override = root / "example-box-wait"
    wait_override.write_text("6")
    rid, queued = waiting("1.6.1")
    assert next(row for row in api("check-in")["releases"] if row["id"] == rid)["can"]["stop"]
    unavailable = reaches("failed")
    assert unavailable["id"] == rid and unavailable["can"]["continue"], unavailable
    assert "test box" in unavailable["line"].lower(), unavailable
    api(f"releases/{rid}/stop", {})
    reaches("cancelled")
    wait_override.unlink()

    # No right guest yet. Reject the wrong CPU before it gets any project
    # files. A restart retains the same queue position and requirements.
    rid, queued = waiting("1.6.1")
    until(lambda: sql(f"SELECT state FROM test_boxes WHERE machine_id='{machine}' AND os ? 'arch={wrong}'") == "idle",
          "the actual CPU, without breaking the box")
    assert sql(f"SELECT count(*) FROM box_matches WHERE queue_id='{queued}'") == "0"
    h.crash()
    h.launch()
    until(lambda: last()["status"] == "running" and "Waiting for a compatible" in last()["line"], "resumed wait")
    assert sql(f"SELECT id FROM box_queue WHERE release_id='{rid}' AND finished_at IS NULL") == queued
    api(f"releases/{rid}/stop", {})
    reaches("cancelled")
    until(lambda: sql(f"SELECT status FROM box_queue WHERE id='{queued}'") == "cancelled", "withdrawn request")
    assert sql(f"SELECT end_reason FROM box_queue WHERE id='{queued}'") == "The person stopped or cancelled it"

    # A removed and immediately re-invited person has a different grant.
    rid, queued = waiting("1.6.2")
    sql(f"UPDATE members SET grant_id=gen_random_uuid() WHERE project_id='{project['id']}' "
        f"AND login=(SELECT login FROM releases WHERE id='{rid}')")
    reaches("cancelled")
    until(lambda: sql(f"SELECT status FROM box_queue WHERE id='{queued}'") == "cancelled", "revoked grant")
    assert sql(f"SELECT end_reason FROM box_queue WHERE id='{queued}'") == "Access was taken away"
    assert sql("SELECT count(*) FROM box_release_actions a JOIN releases v ON a.release_id=v.id "
               "WHERE version IN ('1.6.1','1.6.2')") == "0"
    print("✓ An incompatible free guest received no release. Restart retained the wait, and stop or lost membership ended it.", flush=True)

    # The next request waits in place until the right machine appears.
    api(path + "/releases", {"deploys": True})
    rid, queued = waiting("1.6.3")
    tools = {
        "firefox": "exit 0",
        "unshare": 'test "$*" = "-rn true"',
        "release-fixture-tool": "exit 0",
        "bwrap": 'test "$*" = "--unshare-all --unshare-user --disable-userns --die-with-parent --ro-bind / / --proc /proc --dev /dev true"',
    }
    _, skipped = reveal("yy-linux", "linux", {**tools, "unshare": "exit 1"})
    until(lambda: sql(f"SELECT tool FROM box_capability_gaps WHERE queue_id='{queued}' "
                      f"AND machine_id='{skipped}'") == "unshare", "a release-specific namespace mismatch")
    assert sql(f"SELECT state FROM test_boxes WHERE machine_id='{skipped}'") == "idle"
    assert not sql(f"SELECT 1 FROM box_leases WHERE machine_id='{skipped}'")
    assert not sql(f"SELECT 1 FROM box_repairs WHERE machine_id='{skipped}'")
    ready, chosen = reveal("zzz-linux", "linux", tools)
    # REV takes that machine after the tests and gets the release itself.
    name = sql(f"SELECT name FROM dev_machines WHERE id='{chosen}'")
    borrow = lambda action, **more: {"tool": "test_box", "args": {"action": action, **more}}
    home = root / "fixture-codex-home"
    (home / "drives.jsonl").unlink(missing_ok=True)
    (home / "drives.json").write_text(json.dumps([{"steps": [borrow("take", machine=name, why="Live drive"), borrow("send"),
        {"tool": "run_on_machine", "args": {"machine": name, "command":
            "cd ~/work/*/ && git rev-parse HEAD && cat .subfloor-release/calculator-1.6.3.txt && ls .subfloor-release"}},
        borrow("release")]}]))
    reaches("held", 90)
    [drove] = [json.loads(line) for line in (home / "drives.jsonl").read_text().splitlines()]
    assert all(ok for ok, _ in drove["calls"]), drove["calls"]
    built = drove["calls"][2][1]
    assert git("rev-parse", "refs/heads/main") in built and "Calculator 1.6.3" in built and "SHA256SUMS" not in built, built
    until(lambda: sql(f"SELECT status FROM box_queue WHERE id='{queued}'") == "finished", "returned release box")
    assert sql(f"SELECT string_agg(test_index::text,',' ORDER BY id),count(DISTINCT lease_id),"
               f"bool_and(machine_id='{chosen}' AND state='exited' AND code=0) "
               f"FROM box_release_actions WHERE release_id='{rid}'") == "0,1|1|t"
    trace = [json.loads(line) for line in (pool / "ssh.log").read_text().splitlines()[start:]]
    transfers = [host for _, host, cmd in trace if any(part in cmd for part in
                 ("refs/subfloor/box-put/", ".subfloor-release", "RELEASE_FILES=", "head -c"))]
    assert transfers and set(transfers) == {ready}, transfers
    assert not any(host == mac for _, host, _ in trace)
    assert sql(target) == original
    api(f"releases/{rid}/stop", {})
    reaches("cancelled")
    api(path + "/releases", {"deploys": False})
    assert "v1.6.3" not in git("tag").split()
    print("✓ REV's live drive got the released commit and the built files on a borrowed machine.", flush=True)
    print("✓ Both steps and every file used one late Linux guest. The Mac, wrong CPU, dev target and tags stayed untouched.", flush=True)

    # Released after a merge: the pull request of this chat, from its merge commit.
    commit({".subfloor/release.json": json.dumps(PLAN)}, "Back")
    git_push.git("-C", str(repo), "pull", "-q", "--ff-only", str(remote), "main")
    h.request(path + "/merge-settings", {"draft_prs": False, "merge_deploys": False})
    turn = {"kind": "build", "selection": {"provider": "codex", "workload": "medium"},
            "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"}}
    [[code, said]] = agent(["start", "2.0.0", "--notes", "Eighth.", "--after-merge"])
    assert code == 1 and "No open pull request" in said, said
    # The turn that makes the change asks; a person opens its pull request only later.
    asks = "Correct addition\nRELEASE_SC " + json.dumps([["start", "2.0.0", "--notes", "Eighth.", "--after-merge"]])
    built = h.wait_for(h.request(path + "/runs", {"prompt": asks, **turn}), "verified")
    time.sleep(1)
    assert last()["version"] == "2.0.0" and last()["line"] == "Waiting for the merge", last()
    (root / "watch.json").write_text(json.dumps({"7": {"steps": [{"checks": [{"name": "Tests", "status": "completed",
        "conclusion": "success"}], "mergeable": "clean", "title": "Correct addition"}], "at": 0}}))
    pull = api("runs/" + built["id"] + "/github/open", {})["pull_request"]
    time.sleep(1)
    assert last()["line"] == "Waiting for the merge", last()
    api(f"{path}/pull-requests/{pull['number']}/merge", {})
    reaches("published", 90)
    assert git("rev-parse", "refs/tags/v2.0.0") == git("rev-parse", "refs/heads/main")
    published("2.0.0")
    print("✓ A release after the merge waits for it and takes its merge commit.", flush=True)

    # Lose the transport response after the second command really executed.
    # A restart or a blind Continue must not duplicate its side effect.
    plan["test"][0]["run"] += '; touch "$SF_BOX_ROOT/.drop"'
    plan["test"][1]["run"] += '; echo ran >> "$SF_BOX_ROOT/fake-state/executions"'
    commit({".subfloor/release.json": json.dumps(plan)}, "Lose one test result")
    api(path + "/releases", {"deploys": True})
    agent(["start", "2.0.1", "--notes", "Interrupted release."])
    row = reaches("failed")
    rid = row["id"]
    assert row["step"] == "test" and not row["can"]["continue"], row
    assert sql(f"SELECT string_agg(state,',' ORDER BY id) FROM box_release_actions "
               f"WHERE release_id='{rid}' AND action='test'") == "exited,uncertain"
    h.crash()
    h.launch()
    assert last()["status"] == "failed"
    api(f"releases/{rid}/continue", {}, status=409)
    assert (pool / "boxes" / ready / "fake-state/executions").read_text() == "ran\n"
    assert "v2.0.1" not in git("tag").split() and sql(target) == original
    print("✓ A guest executed the interrupted test once. Recovery and Continue both kept the unknown result closed.", flush=True)

    # The key stays the same from release to release until the vault gets a new one.
    assert releases()["key"] == first
    assert sql("SELECT count(DISTINCT signing_key) FROM releases WHERE status='published'") == "1"
    said = "".join(seen) + (root / "daemon.log").read_text(errors="replace")
    assert token not in said and stash not in said
    assert branch == git_push.git("-C", str(repo), "symbolic-ref", "--short", "HEAD")
    print("✓ One signing key for all of them. No token and no vault value in any answer or log.", flush=True)


def earlier_results(h, project, agent, last, until, reaches, commit, api):
    """The next try of a version keeps what passed, with this repository's own suite runner."""
    runner = ("scripts/release/test-all", "scripts/release/run_side_by_side.py", "scripts/release/earlier_results.py", "tests/suites.py")
    here = 'cat "${RELEASE_EARLIER:-/none}/note" 2>/dev/null || echo first try; echo "left $RELEASE_COMMIT" > "$RELEASE_RESULTS/note"'
    suites = "python3 -B scripts/release/test-all --no-build --jobs 1 one two"
    wrong = "def check():\n    raise SystemExit('wrong sum')\n"
    first = commit({**{path: (h.ROOT / path).read_text() for path in runner},
        ".subfloor/release.json": json.dumps({**PLAN, "test": [{"name": "Note", "run": here},
                                                               {"name": "Suites", "on": "test box", "run": suites}]}),
        "tests/integration.py": "import sys\nimport suites\nsuites.note_files()\n__import__(sys.argv[1][2:]).check()\n",
        "tests/suites.txt": "one\ntwo\n[alone]\n[focused]\n",
        "tests/one.py": "def check():\n    pass\n", "tests/two.py": wrong}, "Suites")

    def attempt(status, *flags):
        [[code, said]] = agent(["start", "1.7.0", "--notes", "Seventh.", *flags])
        assert code == 0, said
        row = reaches(status, 90)
        until(lambda: h.sql("SELECT count(*) FROM box_leases") == "0", "the box to be handed back")
        log = api("releases/" + row["id"])["log"]
        return row, log, [line.split()[1] for line in log.splitlines() if line.startswith(("ok  ", "FAILED "))]

    row, log, ran = attempt("failed")
    assert ran == ["one", "two", "two"] and "Suites failed (exit 1)" in row["line"] and "first try" in log, log
    kept = h.state / "releases" / row["id"] / "results/1"
    assert {p.name for p in kept.iterdir()} == {"suites.jsonl", "summary", "commit"}, list(kept.iterdir())
    # The app changed: every suite again.
    second = commit({"sum.py": "from calculator import add\nprint(add(3, 3))\n"}, "Print another sum")
    _, log, ran = attempt("failed")
    assert ran == ["one", "two", "two"] and "the app changed since the last try (sum.py)" in log and "run now" not in log, log
    assert "left " + first in log, log
    # Nothing changed, but the person wants every test.
    _, log, ran = attempt("failed", "--all-tests")
    assert ran == ["one", "two", "two"] and "first try" in log and "run now" not in log, log
    # Only a test was wrong: it runs alone, and people and REV read where the rest passed.
    drives = h.state.parent / "fixture-codex-home/drives.jsonl"
    drives.unlink(missing_ok=True)
    commit({"tests/two.py": "def check():\n    pass\n"}, "Repair a test")
    _, log, ran = attempt("published")
    line = f"2 of 2 passed. 1 run now, 1 passed on {second[:8]} with the same app."
    assert ran == ["two"] and line in log and "left " + second in log, log
    [prompt] = [json.loads(turn)["prompt"] for turn in drives.read_text().splitlines()]
    assert "- Suites: " + line in prompt, prompt
    print("✓ After a repair in a test, only that suite ran on the test box. A change in the app or --all-tests ran all.", flush=True)


def live_drives(h, project, agent, last, until, reaches, commit, github, api, look):
    """Between the last test and publishing: only REV's go publishes."""
    root, sql, home = h.state.parent, h.sql, h.state.parent / "fixture-codex-home"
    log = home / "drives.jsonl"

    def drives(*answers):
        (home / "drives.json").write_text(json.dumps(answers))
        log.unlink(missing_ok=True)

    def told():
        return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []

    def start(version):
        return agent(["start", version, "--notes", "What is new in " + version], ["wait", "--for", "60"])[1]

    def chat_of(version):
        return h.request(f"state?project={project['id']}&conversation=" + sql(
            f"SELECT conversation_id FROM releases WHERE version='{version}' ORDER BY created_at DESC LIMIT 1"))["runs"]

    def turns(version):
        """Without the turn that the end of a release brings."""
        return [r for r in chat_of(version) if not r.get("release_ended")]

    def heard(version):
        """The chat goes on by itself when its release stopped."""
        run = until(lambda: next((r for r in chat_of(version) if r.get("release_ended")
            and r["status"] not in ("queued", "running")), None), "the chat to hear of its release")
        assert run["status"] == "complete" and run["unspoken"], run
        return run

    def hidden(version):
        return not [r for r in github()["releases"] if r["tag_name"] == "v" + version]

    # Fixes: nothing is published, every point is a flag, and Try again is no way round it.
    point = {"title": "Adding prints nothing", "seen": "calculator.py 2 2 printed nothing. I expected 4."}
    note = {"title": "The help is one line", "seen": "--help shows one line."}
    drives({"hold": "example-verdict", "reply": {"answer": "fixes", "fixes": [point], "flags": [note]}})
    agent(["start", "1.4.1", "--notes", "What is new in 1.4.1"])
    until(lambda: (home / "example-verdict.started").exists(), "the live drive")
    subprocess.run(["node", "tests/releases.mjs", str(h.port), json.dumps({
        "project": project["id"], "version": "1.4.1", "conversation": turns("1.4.1")[-1]["conversation_id"],
        "finishDrive": str(home / "example-verdict"),
    })], check=True)
    failed = reaches("failed")
    assert "1 point to fix. Nothing is published" in failed["line"] and point["title"] in failed["line"], failed
    assert hidden("1.4.1") and last()["step"] == "drive" and not last()["can"]["continue"], last()
    api(f"releases/{last()['id']}/continue", {}, status=409)
    assert sql("SELECT string_agg(title||'/'||priority,', ' ORDER BY title) FROM flags WHERE body LIKE '%release 1.4.1.'") \
        == "Adding prints nothing/high, The help is one line/medium"
    [turn] = told()
    first = turn["prompt"]
    assert "What is new in 1.4.1" in first and "Merged since the last published release" in first and "No leak" not in first, first
    assert "calculator-1.4.1.txt" in first and "Run no test suites" in first and not turn["resumed"]
    *_, asked, drove = turns("1.4.1")
    assert drove["prompt"] == "Live drive of release 1.4.1" and drove["live_drive"] and not asked["live_drive"]
    assert "```" not in drove["answer"] and "Flag #" in drove["answer"] and point["title"] in drove["answer"], drove["answer"]
    look("fixes", "1.4.1", "1 point to fix", ["Clean up"], ["REV installs and uses it"])
    ended = heard("1.4.1")
    assert sql(f"SELECT news||' '||(told_run='{ended['id']}') FROM releases WHERE id='{last()['id']}'") == "waits true"
    # The chat goes on in its own session, and knows what REV said.
    h.wait_for(h.request(f"projects/{project['id']}/runs", {"prompt": "require resume", "kind": "ask",
        "conversation_id": drove["conversation_id"], "selection": {"workload": "question", "continue_from": ended["id"]}}), "complete")
    before = last()["id"]

    # The fix is merged: every test again, and a drive of only what came since.
    commit({"sum.py": "from calculator import add\nprint(add(2, 2))\n"}, "Print the sum")
    drives()
    waited, why = start("1.4.1")
    assert waited == 0 and last()["id"] != before, why
    # Published asks nothing of the agent: no turn, its chat's next one is told.
    time.sleep(4)  # The inbox looks every three seconds.
    assert sql(f"SELECT news||' '||(told_run IS NULL) FROM releases WHERE id='{last()['id']}'") == "waits true"
    assert not [r for r in chat_of("1.4.1") if r.get("release_ended")]
    [turn] = told()
    assert "Cover only the fixes merged since" in turn["prompt"] and point["seen"] in turn["prompt"], turn["prompt"]
    assert "Print the sum" in turn["prompt"] and api("releases/" + last()["id"])["log"].count("tested 1.4.1") == 1
    print("✓ What a live drive finds to fix is flagged and stops the release; the next one covers the fix and publishes.", flush=True)

    # No mark: one question in the same session, then another turn, and never the tests again.
    drives({"text": "Looks good to me."}, {})
    waited, why = start("1.4.2")
    assert waited == 0, why
    first, second = told()
    assert not first["resumed"] and not second["resumed"], second
    assert "ended without marking an answer" in second["prompt"] and "Looks good to me." in second["prompt"], second
    assert api("releases/" + last()["id"])["log"].count("tested 1.4.2") == 1
    drives({"text": "Looks good to me."}, {"text": "Still good."})
    waited, why = start("1.4.3")
    assert waited == 3 and "no clear answer" in why and hidden("1.4.3") and len(told()) == 2, why
    look("unclear", "1.4.3", "no clear answer", ["Publish", "Stop"], ["REV installs and uses it"], press="Publish")
    reaches("published")
    assert api("releases/" + last()["id"])["log"].count("tested 1.4.3") == 1 and len(told()) == 2
    print("✓ A live drive without a mark is asked once in its own session and done once more; then the person publishes or stops it.", flush=True)

    # Stopped during it, and the server goes away during it.
    for version, end in (("1.4.4", "stop"), ("1.4.5", "crash")):
        drives({"hold": "drive-" + end})
        agent(["start", version, "--notes", "What is new in " + version])
        until(lambda: (home / f"drive-{end}.started").exists(), "the live drive")
        assert last()["line"] == "Live drive · REV uses what was built", last()
        if end == "stop":
            release = last()["id"]
            queued = sql(f"""WITH request AS (
                INSERT INTO box_queue(lane,holder_kind,run_id,project_id,login,role,
                        minutes,request_key,seen_until,grant_id,capabilities,problem)
                SELECT 2,'run',r.id,c.project_id,c.owner_login,c.role,60,gen_random_uuid(),
                       now(),m.grant_id,ARRAY['example-tool'],'The example tool is unavailable.'
                FROM releases v JOIN runs r ON r.live_drive=v.test_batch
                JOIN conversations c ON c.id=r.conversation_id
                JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
                WHERE v.id='{release}' AND r.status='running' RETURNING box_queue.id)
                SELECT id FROM request""")
            waiting = next(r for r in api("check-in")["releases"] if r["id"] == release)
            assert "REV is waiting for a test box" in waiting["line"]
            assert "The example tool is unavailable." in waiting["line"] and waiting["can"]["stop"]
            sql(f"UPDATE box_queue SET seen_until=now()-interval '1 day' WHERE id='{queued}'")
            until(lambda: sql(f"SELECT problem FROM box_queue WHERE id='{queued}' AND status='finished'")
                  .startswith("No test box became available in time."), "the drive's box wait to end")
            api(f"releases/{last()['id']}/stop", {})
            reaches("cancelled")
            until(lambda: turns(version)[-1]["status"] == "cancelled", "REV's turn to end")
            assert hidden(version)
        else:
            h.crash()
            h.launch()
            reaches("published")
            assert api("releases/" + last()["id"])["log"].count("tested " + version) == 1
    print("✓ Stop ends the live drive with its release; a restart goes on with both.", flush=True)

    # The live drive is no newer turn of its chat: the card, a job that ends
    # during it and a question to the person all go on as if it was not there.
    runs = f"projects/{project['id']}/runs"
    api(f"projects/{project['id']}/features", {"title": "Printed sums", "status": "next"})
    card = sql("SELECT id FROM features WHERE title='Printed sums'")
    nap = f"600.{h.port}"
    drives({"hold": "drive-job", "reply": {"answer": "go", "fixes": [], "flags": [{"title": "No sum of three", "seen": "It adds two."}]}})
    agent(["job", f"sleep {nap}; echo four"], ["start", "1.4.6", "--notes", "What is new in 1.4.6"], feature_id=card)
    until(lambda: (home / "drive-job.started").exists(), "the live drive")
    [asked, drove] = turns("1.4.6")
    assert [j["state"] for j in asked["jobs"]] == ["running"] and drove["live_drive"], asked["jobs"]
    subprocess.run(["pkill", "-f", f"^sleep {nap}$"], check=True)
    until(lambda: turns("1.4.6")[0]["jobs"][0]["state"] == "succeeded", "the job")
    time.sleep(4)  # The job worker looks every three seconds.
    assert len(turns("1.4.6")) == 2 and turns("1.4.6")[0]["job_wake"] == "pending"
    (home / "drive-job").touch()
    reaches("published")
    back = until(lambda: len(r := turns("1.4.6")) == 3 and r[2]["status"] == "complete" and r[2], "the job's result")
    assert back["job_parent"] == asked["id"] and "Job said four." in back["answer"], back
    assert sql("SELECT count(*) FROM flags WHERE title='No sum of three' AND feature_id IS NULL") == "1"
    print("✓ A job that ends during a live drive brings its result back after it.", flush=True)

    chat = {"conversation_id": asked["conversation_id"], "feature_id": card}
    drives()

    def ends(prompt, how, submit):
        """The turn with this prompt stops this way instead of completing."""
        sql(f"""CREATE FUNCTION ends_so() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
            IF NEW.status='complete' AND NEW.prompt LIKE '{prompt}' THEN
                NEW.status:='blocked'; {how}; END IF; RETURN NEW; END $$;
            CREATE TRIGGER ends_so BEFORE UPDATE ON runs FOR EACH ROW EXECUTE FUNCTION ends_so()""")
        stopped = h.wait_for(submit(), "blocked")
        sql("DROP TRIGGER ends_so ON runs; DROP FUNCTION ends_so()")
        return stopped

    def starts(version):
        until(lambda: sql("SELECT (SELECT count(*) FROM runs WHERE status IN ('queued','running'))+(SELECT count(*) FROM waking_news)")
            == "0", "the chat to be free")
        return h.request(runs, {**chat, "kind": "ask", "prompt": "RELEASE_SC " + json.dumps(
            [["start", version, "--notes", "What is new in " + version]]), "selection": {"provider": "codex", "workload": "question"}})

    asked = ends("RELEASE_SC%1.4.7%", "NEW.question:='Which sum?'", lambda: starts("1.4.7"))
    until(lambda: last()["line"].endswith("what waits for you in this chat is settled"), "the wait for the answer")
    assert not told()
    sql(f"UPDATE runs SET question_set_aside=true WHERE id='{asked['id']}'")
    reaches("published")
    assert turns("1.4.7")[-1]["live_drive"] and "No job result comes back" in told()[0]["prompt"]
    index = h.request(f"state?project={project['id']}&conversation={asked['conversation_id']}")["conversations"]
    assert [c["feature_ref"]["id"] for c in index if c["id"] == asked["conversation_id"]] == [card]
    h.wait_for(h.request(runs, {**chat, "prompt": "And now?", "kind": "ask",
        "selection": {"workload": "question", "continue_from": asked["id"]}}), "complete")
    assert {r["feature_id"] for r in turns("1.4.7") if not r["live_drive"]} == {card}
    print("✓ A question in the chat is settled before the live drive, and the chat keeps its card after it.", flush=True)

    # A turn paused at a usage limit waits on through a live drive, and a
    # paused live drive through the person's next message.
    limit = "NEW.resume_at:=now()+interval '1 hour'; NEW.progress:='Paused at a usage limit'"
    listed = lambda: [i["id"] for i in h.request("check-in")["recent"]]
    drives()
    held = ends("RELEASE_SC%1.4.8%", limit, lambda: starts("1.4.8"))
    reaches("published")
    [held, drove] = turns("1.4.8")[-2:]
    assert drove["live_drive"] and held["status"] == "blocked" and held["resume_ms"], held
    assert held["id"] in listed()
    sql(f"UPDATE runs SET resume_at=now() WHERE id='{held['id']}'")
    until(lambda: next(r for r in turns("1.4.8") if r["id"] == held["id"])["status"] == "complete", "the paused turn")
    drives()

    def drive():
        h.wait_for(starts("1.4.9"), "complete")
        return until(lambda: (r := turns("1.4.9")[-1])["live_drive"] and r["prompt"].endswith("1.4.9") and r, "the live drive")
    drove = ends("Live drive of release 1.4.9", limit, drive)
    h.wait_for(h.request(runs, {**chat, "prompt": "Meanwhile?", "kind": "ask",
        "selection": {"workload": "question", "continue_from": turns("1.4.9")[-2]["id"]}}), "complete")
    drove = next(r for r in turns("1.4.9") if r["id"] == drove["id"])
    assert drove["status"] == "blocked" and drove["resume_ms"] and last()["status"] == "running", drove
    api(f"releases/{last()['id']}/stop", {})
    reaches("cancelled")
    print("✓ A turn paused at a usage limit goes on after a live drive, and a message leaves a paused live drive waiting.", flush=True)

    # The person takes it back as REV ends with its go, and that turn fails.
    drives({"hold": "drive-late"})
    agent(["start", "1.4.10", "--notes", "What is new in 1.4.10"])
    until(lambda: (home / "drive-late.started").exists(), "the live drive")
    drove = turns("1.4.10")[-1]
    h.request(f"runs/{drove['id']}/steer", h.update("Stop, then fail"))
    h.await_input(drove, lambda r: r["inputs"][0]["status"] == "sending")
    (home / "drive-late").touch()
    drove = h.wait_for(drove, "blocked")
    assert drove["answer"].startswith("I installed it and added two numbers.\n\nThe verdict of this live drive was not used")
    assert "live-drive" not in drove["answer"] and drove["progress"].startswith("The live drive gave no verdict"), drove
    reaches("held")
    assert hidden("1.4.10")
    api(f"releases/{last()['id']}/stop", {})
    reaches("cancelled")
    print("✓ A go that the person's late update may have taken back publishes nothing.", flush=True)

    # The computer starts again while a release runs, and its vault is closed.
    signer = h.request(f"projects/{project['id']}/releases")["key"]
    protect(h)
    drives({"hold": "drive-closed"})
    agent(["start", "1.4.11", "--notes", "What is new in 1.4.11"])
    until(lambda: (home / "drive-closed.started").exists(), "the live drive")
    asked = len((root / "github-calls.log").read_text().splitlines())
    reboot(h)
    until(lambda: last()["line"] == "Waits for the vault password", lambda: last())
    time.sleep(4)
    assert last()["status"] == "waiting" and sql(f"SELECT tries FROM releases WHERE id='{last()['id']}'") == "0", last()
    assert len((root / "github-calls.log").read_text().splitlines()) == asked and hidden("1.4.11")
    unlock(h)
    reaches("published")
    assert api("releases/" + last()["id"])["log"].count("tested 1.4.11") == 1
    # Signed with the same key as what was published before the password.
    assert h.request(f"projects/{project['id']}/releases")["key"] == signer
    assert sql("SELECT count(DISTINCT signing_key) FROM releases WHERE status='published'") == "1"
    print("✓ With a closed vault a release waits before its next step and goes on by itself after opening.", flush=True)
