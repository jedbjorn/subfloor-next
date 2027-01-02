"""Private, reproducible exports from integration.py's disposable projects."""
from datetime import datetime
from concurrent.futures import ThreadPoolExecutor
import fcntl
import hashlib
import os
from pathlib import Path
import signal
import stat
import subprocess

import testbox


REF = "refs/heads/subfloor-reviewed"


def git(path, *args, data=None, fail=False):
    result = subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Test",
                             "-c", "user.email=test@example.test", *args],
                            cwd=path, input=data, capture_output=True, timeout=10)
    assert (result.returncode != 0) == fail, (args, result.stderr)
    return result.stdout.strip()


def snapshot(root):
    # Also track writes that leave identical bytes, including refreshed indexes and loose objects.
    result = {}
    for path in root.rglob("*"):
        meta = path.lstat()
        if path.is_symlink():
            content = os.readlink(path)
        elif stat.S_ISREG(meta.st_mode):
            content = hashlib.sha256(path.read_bytes()).digest()
        else:
            assert path.is_dir()
            content = None
        result[path.relative_to(root)] = meta.st_ino, meta.st_ctime_ns, meta.st_mode, content
    return result


def assert_unchanged(root, before):
    after = snapshot(root)
    changed = {str(path): [name for name, old, new in zip(
        ("inode", "ctime", "mode", "content"), before[path], after[path]) if old != new]
        for path in sorted(before.keys() & after.keys()) if before[path] != after[path]}
    added = sorted(map(str, after.keys() - before.keys()))
    removed = sorted(map(str, before.keys() - after.keys()))
    assert not (changed or added or removed), {"changed": changed, "added": added, "removed": removed}


def exercise(h, project):
    request, sql = h.request, h.sql
    repo = h.repo
    temp = repo.parent
    path = "projects/" + project["id"]
    editor = {"provider": "claude", "workload": "medium", "model": "sonnet"}
    reviewer = {"provider": "codex", "workload": "medium"}

    def turn(prompt, status="verified", **options):
        created = request(path + "/runs", {
            "kind": "build", "prompt": prompt, "selection": editor, "reviewer": reviewer, **options,
        })
        return h.wait_for(created, status)

    def url(run):
        return "runs/" + run["id"] + "/bundle"

    (repo / "deleted.bin").write_bytes(b"old\0binary")
    (repo / "old name.txt").write_text("rename me\n")
    (repo / "unchanged.dat").write_bytes(os.urandom(256 * 1024))
    git(repo, "add", ".")
    git(repo, "commit", "-qm", "private subject of original parent")
    base = git(repo, "rev-parse", "HEAD").decode()
    clone = temp / "operator clone"
    git(temp, "clone", "--no-local", "-q", str(repo), str(clone))
    reviewed = turn("REV_BINARY GIT_HANDOFF private assignment")
    assert reviewed["git_handoff"], reviewed
    receipt, = reviewed["delivery"]["rounds"]
    assert receipt["base"] == base and receipt["binary_omitted"]
    assert b"GIT binary patch" in request("runs/" + reviewed["id"] + "/patch", raw=True)[1]
    work = Path(reviewed["worktree"])
    before = snapshot(repo), snapshot(work)
    headers, bundle = request(url(reviewed), raw=True)
    assert (snapshot(repo), snapshot(work)) == before
    assert headers["Content-Type"] == "application/octet-stream" and headers["Cache-Control"] == "no-store"
    assert headers["Content-Disposition"] == f'attachment; filename="subfloor-{reviewed["id"]}.bundle"'
    assert len(bundle) < 8192
    artifact = temp / "private export.bundle"
    artifact.write_bytes(bundle)
    assert base.encode() in git(clone, "bundle", "verify", str(artifact))
    commit, ref = git(clone, "bundle", "list-heads", str(artifact)).decode().split()
    assert ref == REF
    git(clone, "fetch", "--no-tags", str(artifact), REF)
    git(clone, "branch", "reviewed", "FETCH_HEAD")
    assert git(clone, "rev-parse", "reviewed^{tree}").decode() == receipt["tree"]
    assert git(clone, "rev-parse", "HEAD").decode() == base
    assert not git(clone, "status", "--porcelain")
    assert git(clone, "show", "reviewed:artifact.bin") == b"test\0data"
    assert git(clone, "show", "reviewed:calculator link") == b"calculator.py"
    assert git(clone, "ls-tree", "reviewed", "calculator link").startswith(b"120000")
    assert git(clone, "ls-tree", "reviewed", "calculator.py").startswith(b"100755")
    assert git(clone, "show", "reviewed:new name.txt") == b"rename me"
    assert not git(clone, "ls-tree", "reviewed", "old name.txt", "deleted.bin")
    date = int(datetime.fromisoformat(reviewed["finished_at"]).timestamp())
    dev = "DEV 1 <dev1-calculator@subfloornext.local>"
    assert git(clone, "cat-file", "commit", commit).decode() == (
        f"tree {receipt['tree']}\nparent {base}\nauthor {dev} {date} +0000\n"
        f"committer Subfloor Next <server@subfloornext.local> {date} +0000\n\nReviewed changes\n\nCo-authored-by: {dev}")
    assert request(url(reviewed), raw=True)[1] == bundle
    print("✓ Private one-commit bundle with exact base, approved tree, binary, symlink, rename and mode", flush=True)

    # The envelope carries neither old commit subjects nor unrelated refs.
    envelope, pack = bundle.split(b"\n\n", 1)
    assert envelope.decode().splitlines() == ["# v2 git bundle", f"-{base} Base", f"{commit} {REF}"]
    (temp / "payload.pack").write_bytes(pack)
    git(clone, "index-pack", "--strict", str(temp / "payload.pack"))
    packed = {line.split()[1] for line in git(clone, "show-index", data=(temp / "payload.idx").read_bytes()).splitlines()}
    introduced = set(git(clone, "rev-list", "--objects", "--no-object-names", commit, "^" + base).splitlines())
    assert packed == introduced and commit.encode() in packed and len(packed) == 5
    # Unreferenced candidate objects can disappear in ordinary collection.
    # Rebuild every one of them from the original base and the stored patch.
    candidate_objects = {}
    for oid in introduced - {commit.encode()}:
        name = oid.decode()
        loose = repo / ".git/objects" / name[:2] / name[2:]
        candidate_objects[loose] = loose.rename(temp / name)
    before = snapshot(repo), snapshot(work)
    assert request(url(reviewed), raw=True)[1] == bundle
    assert (snapshot(repo), snapshot(work)) == before
    for loose, saved_object in candidate_objects.items():
        saved_object.rename(loose)
    # A corrupt object carrying the approved tree's name cannot override
    # what the temporary index actually rebuilt.
    tree = receipt["tree"]
    loose = repo / ".git/objects" / tree[:2] / tree[2:]
    original = loose.rename(temp / tree)
    loose.write_bytes((repo / ".git/objects" / base[:2] / base[2:]).read_bytes())
    assert request(url(reviewed), raw=True)[1] == bundle
    original.replace(loose)
    empty = temp / "unrelated"
    git(temp, "init", "-q", str(empty))
    git(empty, "bundle", "verify", str(artifact), fail=True)
    git(clone, "branch", "reviewed", "HEAD", fail=True)
    assert git(clone, "rev-parse", "reviewed").decode() == commit

    def cli(run, output, fail=False):
        result = subprocess.run(["scripts/subfloor", "cli", "bundle", run["id"], "--output", output],
                                capture_output=True, env=h.env, timeout=10)
        assert bool(result.returncode) == fail and b"PACK" not in result.stdout, result.stderr

    saved = temp / "new file.bundle"
    cli(reviewed, saved)
    assert stat.S_IMODE(saved.stat().st_mode) == 0o600 and saved.read_bytes() == bundle
    saved.write_text("operator file")
    cli(reviewed, saved, fail=True)
    link = temp / "linked"
    link.symlink_to(saved)
    cli(reviewed, link, fail=True)
    assert link.is_symlink() and saved.read_text() == "operator file"
    request(url(reviewed) + "?round=1", status=400)
    request(url(reviewed), remote=h.USER, status=404)
    request(url(reviewed), remote="uninvited@example.test", status=403)
    request(url(reviewed), headers={"sec-fetch-site": "cross-site", "sec-fetch-mode": "navigate"}, status=403)
    request(url(reviewed), headers={"sec-purpose": "prefetch"}, status=403)
    direct = turn("Solo work", reviewer=None)
    assert not direct["git_handoff"] and request(url(direct).replace("bundle", "patch"), raw=True)[1]
    cli(direct, temp / "unavailable", fail=True)
    assert not (temp / "unavailable").exists()
    for no in [direct, turn("REV_STALL", "blocked"), turn("REV_FAIL", "failed"),
               turn("REV_REJECT", "blocked", repairs=0)]:
        assert not no["git_handoff"]
        assert request(url(no), status=404) == {"error": "This item is not available. It may have been removed, or your access changed."}
    print("✓ Only introduced objects, create-only private CLI, member isolation and no export without approval", flush=True)

    # Read a packed SHA-256 base from a path with spaces and a colon. An
    # alternate path list must never be assembled out of the user's path.
    other = temp / "packed : project"
    git(temp, "init", "-q", "--object-format=sha256", str(other))
    for name in (".test-repository", "calculator.py"):
        (other / name).write_bytes((repo / name).read_bytes())
    git(other, "add", ".")
    git(other, "commit", "-qm", "packed initial")
    git(other, "repack", "-ad")
    git(other, "prune-packed")
    packed_project = request("projects", {"path": str(other), "verify": h.CHECK})
    packed_run = h.wait_for(request("projects/" + packed_project["id"] + "/runs", {
        "kind": "build", "prompt": "Correct addition", "selection": editor, "reviewer": reviewer,
    }), "verified")
    before = snapshot(other)
    packed_bundle = request(url(packed_run), raw=True)[1]
    assert snapshot(other) == before
    assert packed_bundle.startswith(b"# v3 git bundle\n@object-format=sha256\n")
    artifact.write_bytes(packed_bundle)
    git(other, "bundle", "verify", str(artifact))
    git(other, "bundle", "unbundle", str(artifact), REF)
    packed_id = git(other, "bundle", "list-heads", str(artifact)).decode().split()[0]
    assert git(other, "rev-parse", packed_id + "^{tree}").decode() == packed_run["delivery"]["rounds"][0]["tree"]
    # A small delta can represent a huge binary. It is handed over whole.
    huge = turn("GIT_OVERSIZE")
    big = temp / "big.bundle"
    big.write_bytes(request(url(huge), raw=True)[1])
    assert b"refs/heads/subfloor-reviewed" in git(clone, "bundle", "list-heads", str(big))
    assert b"GIT binary patch" in request(url(huge).replace("bundle", "patch"), raw=True)[1]
    print("✓ Packed SHA-256 base, unusual project paths and a large binary", flush=True)

    # A real paired-runner protocol with a local test transport and disposable account.
    request(path, {**project, "mode": "small"})
    envs = path + "/environments"
    remote = request(envs, {"action": "register", "machine": {
        "name": "Fixture dev", "kind": "tailscale", "platform": "linux",
        "address": "devbox", "runner": "runner-fixture"}})["id"]
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", remote],
                   env={"PATH": os.environ["PATH"], "HOME": str(h.state / "dev-home")}, check=True)
    target = next(item for item in request(envs)["environments"] if item["id"] == remote)
    png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
    request(envs, {"action": "configure", "id": remote, "revision": target["settings_revision"],
                   "verify": h.CHECK, "activate": True, "packs": ["linux"],
                   "live_drive": h.CHECK + f'\necho {png} | base64 -d > "$SF_PROOF_DIR/answer.png"\necho pass'})
    assert testbox.designate(h, "devbox") == remote
    complete = turn("REV_REPAIR", kind="sprint", planner=reviewer, live_drive=True)
    assert complete["machine_id"] == remote and complete["git_handoff"]
    first, last = complete["delivery"]["rounds"]
    assert last["tree"] != first["tree"] and last["drive"]["passed"]
    assert complete["delivery"]["stage"] == "concluded"
    final = request(url(complete), raw=True)[1]
    artifact.write_bytes(final)
    git(clone, "bundle", "verify", str(artifact))
    git(clone, "fetch", "--no-tags", str(artifact), REF)
    assert git(clone, "rev-parse", "FETCH_HEAD^{tree}").decode() == last["tree"]
    assert git(clone, "show", "FETCH_HEAD:test_add.py")
    assert git(clone, "rev-parse", "HEAD").decode() == base
    assert git(clone, "rev-parse", "reviewed").decode() == commit
    assert b"answer.png" not in git(clone, "ls-tree", "-r", "FETCH_HEAD")
    request(url(complete) + "?round=1", status=400)

    rid = complete["id"]
    proof = last["drive"]["proofs"][0]["id"]
    sql(f"UPDATE outputs SET bytes=bytes||'x'::bytea WHERE id='{proof}'")
    request(url(complete), status=404)
    sql(f"UPDATE outputs SET expires_at=now()-interval '1 second',bytes=NULL WHERE id='{proof}'")
    assert request(url(complete), raw=True)[1] == final
    print("✓ Paired dev, repaired cumulative tree and PLN publication, invalid proof refused and normal expiry supported", flush=True)

    # Simulate incomplete or stale records, including drift that git apply
    # would silently ignore. The original delivery remains recoverable.
    sql(f"CREATE TABLE saved AS SELECT * FROM runs WHERE id='{rid}'")
    for edit in [
        "status='failed'", "status='running'", "status='cancelled'", "cancel_requested=true",
        "finished_at=NULL", "review_fingerprint=NULL", "diff=''", "diff=diff||'trailing junk'",
        "diff=replace(diff,'a + b','a / b')", "diff=repeat('x',2097153)", "verify='true'",
        "verification='passed'", "delivery=delivery-'conclusion'", "delivery=delivery-'live_drive'",
        "delivery=delivery#-'{rounds,1}'", "delivery=delivery#-'{rounds,1,reviewer}'",
        "delivery=delivery#-'{rounds,1,drive}'", "delivery=delivery#-'{rounds,1,evidence}'",
        """delivery=jsonb_set(delivery,'{rounds,1,verdict}','"stalled"')""",
        """delivery=jsonb_set(delivery,'{rounds,1,check}','"failed"')""",
        """delivery=jsonb_set(delivery,'{rounds,1,drive,passed}','false')""",
        """delivery=jsonb_set(delivery,'{rounds,1,base}','"HEAD"')""",
        """delivery=jsonb_set(delivery,'{rounds,1,tree}',delivery#>'{rounds,0,tree}')""",
    ]:
        sql(f"UPDATE runs SET {edit} WHERE id='{rid}'")
        assert not request("state?review=" + rid)["runs"][-1]["git_handoff"], edit
        request(url(complete), status=404)
        sql(f"""UPDATE runs SET (status,cancel_requested,finished_at,review_fingerprint,diff,verify,verification,delivery)=
            (SELECT status,cancel_requested,finished_at,review_fingerprint,diff,verify,verification,delivery FROM saved)
            WHERE id='{rid}'""")
    assert request(url(complete), raw=True)[1] == final
    sql(f"DELETE FROM delivery_documents WHERE run_id='{rid}'")
    request(url(complete), status=404)
    print("✓ Unfinished, cancelled, edited and incomplete approval records rejected in Review and on download", flush=True)

    later = turn("REV_LATER", reviewer=None, conversation_id=reviewed["conversation_id"])
    assert "later edit" in later["diff"] and later["worktree"] == str(work)
    prior = request("state?review=" + reviewed["id"])["runs"][0]
    assert prior["worktree_may_be_newer"] and prior["git_handoff"]
    (repo / "unrelated.dat").write_text("another operator's edit")
    git(repo, "add", ".")
    git(repo, "commit", "-qm", "post-review work")
    git(repo, "branch", "subfloor-reviewed")
    git(repo, "tag", "private-tag")
    (repo / "local").write_bytes(os.urandom(256))
    git(repo, "add", "local")
    (repo / "local").write_text("uncommitted")
    assert git(repo, "rev-parse", "HEAD").decode() != base
    dot = repo / ".git"
    marker = temp / "hook-ran"
    hooks = temp / "hooks"
    hooks.mkdir()
    for name in ("pre-commit", "post-commit", "reference-transaction", "post-index-change", "monitor"):
        hook = hooks / name
        hook.write_text(f"#!/bin/sh\ntouch '{marker}'\nexit 1\n")
        hook.chmod(0o700)
    git(repo, "config", "core.hooksPath", str(hooks))
    git(repo, "config", "core.fsmonitor", str(hooks / "monitor"))
    # Even broken checkout metadata cannot select a different parent or ref.
    (dot / "HEAD").write_text("not a ref\n")
    (dot / "config").write_text((dot / "config").read_text() + "\n[unparseable\n")
    (dot / "objects/info/alternates").write_text(str(clone / ".git/objects") + "\n")
    (work / ".git").write_text("invalid worktree metadata")
    h.stop()
    h.env.update(GIT_DIR=str(dot), GIT_INDEX_FILE=str(dot / "index"), GIT_CONFIG_COUNT="1",
                 GIT_CONFIG_KEY_0="core.hooksPath", GIT_CONFIG_VALUE_0=str(hooks),
                 GIT_ALTERNATE_OBJECT_DIRECTORIES=str(clone / ".git/objects"))
    h.launch()
    before = snapshot(repo), snapshot(work)
    usage = sql("SELECT count(*) FROM model_usage")
    assert request(url(reviewed), raw=True)[1] == bundle
    assert (snapshot(repo), snapshot(work)) == before and not marker.exists()
    assert sql("SELECT count(*) FROM model_usage") == usage
    # A missing original cannot be supplied by an alternate, nor may Git
    # fetch or substitute another revision.
    parent_file = dot / "objects" / base[:2] / base[2:]
    backup = temp / "saved parent"
    parent_file.rename(backup)
    for corruption in (None, b"corrupt object"):
        if corruption:
            parent_file.write_bytes(corruption)
        errors = request(url(reviewed), status=409)
        assert set(errors) == {"error"} and str(repo) not in errors["error"] and base not in errors["error"]
    backup.replace(parent_file)
    assert request(url(reviewed), raw=True)[1] == bundle
    # A Linux file lease stops the reader at the first access to the parent
    # object. Interrupt an export and revoke access during another without
    # sleeping, installing a test hook, or exposing a partial response.
    before = snapshot(repo), snapshot(work)
    for action in ("interrupt", "revoke"):
        previous = signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGIO})
        try:
            with ThreadPoolExecutor(1) as pool, parent_file.open("rb") as parent:
                fcntl.fcntl(parent, fcntl.F_SETLEASE, fcntl.F_WRLCK)
                pending = pool.submit(request, url(reviewed), status=404)
                assert signal.sigtimedwait({signal.SIGIO}, 3)
                if action == "interrupt":
                    h.daemon.kill()
                    h.daemon.wait(timeout=5)
                else:
                    sql(f"DELETE FROM members WHERE login='local' AND project_id='{project['id']}'")
                fcntl.fcntl(parent, fcntl.F_SETLEASE, fcntl.F_UNLCK)
                if action == "interrupt":
                    assert isinstance(pending.exception(), ConnectionError)
                    h.launch()
                    assert request(url(reviewed), raw=True)[1] == bundle
                else:
                    assert pending.result() == {"error": "This item is not available. It may have been removed, or your access changed."}
        finally:
            signal.pthread_sigmask(signal.SIG_SETMASK, previous)
    assert (snapshot(repo), snapshot(work)) == before
    assert not list((h.state / "runner-scratch").iterdir()) and not marker.exists()
    request(url(reviewed), status=404)
    print("✓ Moved HEAD, later edits, hostile config, missing base, no hooks, no source writes and revocation", flush=True)
