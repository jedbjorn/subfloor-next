"""The server clears worktrees away by itself, run via integration.py --worktrees.

Merged work loses its worktree at once, a week-old chat after its
state is saved, and every later turn finds its folder again. git_push.py's
file:// repository and the gh fixture stand in for GitHub. The state folder's
`hold-worktrees` stops the server at a named moment of a removal or restore."""
import json
import os
import secrets
import stat
import subprocess
import tempfile
import threading
import time
import uuid
from pathlib import Path

import draft_pr
import git_push
import merge

REPO = git_push.REPO
WEEK = "interval '7 days'"


def tree_of(folder):
    """Every file of a worktree as Git would see it: kind, mode and content."""
    found = {}
    for path in sorted(folder.rglob("*")):
        name = str(path.relative_to(folder))
        if name == ".git" or name.startswith((".subfloor-outputs", "build/", "benchmarks/")) or path.is_dir() and not path.is_symlink():
            continue
        found[name] = ("link", os.readlink(path)) if path.is_symlink() else (
            bool(path.stat().st_mode & stat.S_IXUSR), path.read_bytes())
    return found


def exercise(h, project, fresh):
    request, root, sql, repo = h.request, h.state.parent, h.sql, h.repo
    remote = git_push.remote_root(h) / f"{REPO}.git"
    hold_file, held_file = h.state / "hold-worktrees", h.state / "held-worktrees"
    home = h.state / "worktrees"
    path = "projects/" + project["id"]
    git_push.expect(h, (root / "gh-login-token").read_text())
    codex = {"provider": "codex", "workload": "medium"}
    claude = {"provider": "claude", "model": "sonnet", "workload": "medium"}

    def until(check, timeout=40, what="condition"):
        try:
            return merge.pr_watch.until(check, timeout, 0.05, what)
        except AssertionError:
            print("\n".join((root / "daemon.log").read_text(errors="replace").splitlines()[-25:]))
            print(sql("SELECT conversation_id,removed_at,restored_at,landed,tree,octet_length(patch) FROM worktree_states"))
            print(sql("SELECT id,conversation_id,kind,status,progress,created_at FROM runs WHERE parent_run IS NULL ORDER BY created_at DESC LIMIT 12"))
            print(sql("SELECT p.run_id,p.number,p.state,p.merge_wait,m.state,m.followed_at FROM pull_requests p LEFT JOIN merges m ON m.pull_request=p.id ORDER BY number"), flush=True)
            raise

    def git(*args, at=repo):
        return merge.git(at, *args)

    def folder(run):
        return home / run["conversation_id"]

    def listed():
        return [Path(line[9:]) for line in git("worktree", "list", "--porcelain").splitlines() if line.startswith("worktree ")]

    def gone(run):
        return not folder(run).exists() and not Path(str(folder(run)) + ".gone").exists() and folder(run) not in listed()

    def work(write=None, words="", old=None, **extra):
        prompt = "Correct addition " + words + (" WRITE " + json.dumps(write) if write else "")
        body = {"prompt": prompt, "kind": "build", "selection": codex, "reviewer": claude, **extra}
        if old:
            body["conversation_id"] = old["conversation_id"]
        return request(path + "/runs", body, timeout=30)

    def built(*args, **kwargs):
        return h.wait_for(work(*args, **kwargs), "verified", timeout=60)

    def ask(old, words="What does it do?"):
        run = request(path + "/runs", {"prompt": words, "kind": "ask", "selection": {**codex, "workload": "question"},
                                       "conversation_id": old["conversation_id"]})
        return h.wait_for(run, "complete")

    def current(run):
        return next(r for r in request("state?conversation=" + run["conversation_id"])["runs"] if r["id"] == run["id"])

    def watch(run):
        return request(path + "/pull-requests")["pull_requests"].get(run["id"])

    def reviewed(run):
        return until(lambda: (w := watch(run)) and w["reviewed"] and w["number"], what="its pull request")

    def allow(run):
        number = reviewed(run)
        request(f"{path}/pull-requests/{number}/merge", {"via": "button", "request_id": str(uuid.uuid4())})

    def land(run):
        allow(run)
        return until(lambda: sql(f"""SELECT m.merge_sha FROM merges m JOIN pull_requests p ON p.id=m.pull_request
            WHERE p.run_id='{run['id']}' AND m.state='merged'"""), what="the merge")

    def tidy(run, what="the worktree cleared away"):
        until(lambda: gone(run), what=what)

    def looks(count=3):
        """The server looks every 0.3 seconds here."""
        time.sleep(0.4 * count)

    def hold(moment):
        held_file.unlink(missing_ok=True)
        hold_file.write_text(moment)

    def held(moment):
        until(lambda: held_file.exists() and held_file.read_text() == moment, what="held at " + moment)

    def go():
        hold_file.unlink()

    def close(run):
        request(f"conversations/{run['conversation_id']}/close", {})

    def older(run, age):
        """As if nothing happened in the chat for that long."""
        cid = run["conversation_id"]
        sql(f"""UPDATE runs SET created_at=created_at-{age},finished_at=finished_at-{age} WHERE conversation_id='{cid}'
                OR parent_run IN (SELECT id FROM runs WHERE conversation_id='{cid}');
            UPDATE conversations SET updated_at=updated_at-{age} WHERE id='{cid}';
            UPDATE worktree_states SET restored_at=restored_at-{age} WHERE conversation_id='{cid}'""")

    def state(run):
        row = sql(f"SELECT row_to_json(s) FROM (SELECT * FROM worktree_states WHERE conversation_id='{run['conversation_id']}') s")
        return json.loads(row) if row else None

    def icon(run):
        """What the chat's Git icon goes by: its pull requests, and work without one."""
        chat = next(c for c in request("state?conversation=" + run["conversation_id"])["conversations"] if c["id"] == run["conversation_id"])
        git_ = chat.get("git", {})
        return [p["state"] for p in git_.get("pulls", [])], git_.get("work", {}).get("stands")

    def connect(repository):
        revision = request(path + "/github")["revision"]
        request(path + "/github", {"repository": repository, "ci": "off", "required": [], "revision": revision})

    def chat_refs(run):
        return git("for-each-ref", "--format=%(refname)", "refs/subfloor/chat/" + run["conversation_id"]).splitlines()

    def applies(patch, tree, repo=repo):
        """The tree a patch gives on another, with nothing else at hand."""
        with tempfile.TemporaryDirectory() as tmp:
            env = {**os.environ, "GIT_INDEX_FILE": tmp + "/index"}
            subprocess.run(["git", "-C", str(repo), "read-tree", tree], env=env, check=True)
            subprocess.run(["git", "-C", str(repo), "apply", "--cached", "--binary", "-"], env=env, input=patch, check=True)
            return subprocess.check_output(["git", "-C", str(repo), "write-tree"], env=env, text=True).strip()

    (root / "ci.json").write_text(json.dumps({"commits": {}, "rounds": {}, "log": ""}))
    # ---- The project: connected, CI off, with a tracked and an ignored place in shared/
    if git("symbolic-ref", "--short", "HEAD") != "main":
        git("branch", "-m", "main")
    (repo / ".gitignore").write_text("build/\n.env\nshared/ignored*\n")
    (repo / "shared").mkdir()
    (repo / "shared/tracked.md").write_text("tracked\n")
    (repo / "old name.txt").write_text("".join(f"line {n}\n" for n in range(40)))
    (repo / "run.sh").write_text("#!/bin/sh\n")
    (repo / "bytes.bin").write_bytes(bytes(range(256)) * 20)
    git("add", ".")
    git("commit", "-qm", "Start")
    base = git("rev-parse", "HEAD")
    git_push.git("--git-dir", str(remote), "fetch", "-q", str(repo), base + ":refs/heads/main")
    request(path, {**project, "mode": "small"})
    request(path + "/github", {"repository": REPO, "ci": "off", "required": [], "revision": 0})
    request(path + "/merge-settings", {"merge_deploys": False})
    mine = root / "my own worktree"
    git("worktree", "add", "-q", "--detach", str(mine))
    (mine / "draft.txt").write_text("mine\n")
    inside = home / "notes"
    git("worktree", "add", "-q", "--detach", str(inside))

    # ---- Merged by the app, with everything a worktree can still hold
    first = built({"notes.txt": "first\n", "shared/agreed.md": "agreed\n"})
    place = folder(first)
    assert place.is_dir() and place in listed()
    approved = first["delivery"]["rounds"][-1]["tree"]
    (place / "notes.txt").write_text("changed after the review\n")
    (place / "extra.bin").write_bytes(bytes([0, 255, 10, 13]) * 50)
    (place / "calculator.py").unlink()
    (place / ".env").write_text("KEY=made-up\n")
    (place / "build").mkdir()
    (place / "build/big").write_bytes(b"x" * 1_000_000)
    (place / "shared/tracked.md").write_text("tracked, edited\n")
    (place / "shared/ignored.bin").write_bytes(b"ignored")
    (place / "shared/deep").mkdir()
    (place / "shared/deep/new.md").write_text("theirs\n")
    (place / "shared/deep/same.md").write_text("the same\n")
    (place / "shared/away").symlink_to(root)
    (repo / "shared/deep").mkdir()
    (repo / "shared/deep/new.md").write_text("the person's\n")
    (repo / "shared/deep/same.md").write_text("the same\n")
    os.utime(place / "shared/ignored.bin", ns=(1_700_000_000_123_456_789,) * 2)
    sha = land(first)
    tidy(first)
    shown = current(first)
    left, = shown["leftovers"]
    names = sorted(f["path"] for f in left["files"])
    assert left["saved"] and names == ["calculator.py", "extra.bin", "notes.txt", "shared/away", "shared/tracked.md"], left
    patch = request(f"runs/{first['id']}/leftovers/{left['id']}", raw=True)[1]
    after = applies(patch, approved)
    assert git("show", after + ":notes.txt") == "changed after the review" and "calculator.py" not in git("ls-tree", "--name-only", after)
    assert git("show", after + ":shared/tracked.md") == "tracked, edited" and b"KEY=" not in patch
    request(f"runs/{first['id']}/leftovers/{left['id']}", remote=h.USER, status=404)
    # shared/: what Git does not have is in the project's own, over nothing.
    tag = first["conversation_id"][:8]
    assert (repo / "shared/ignored.bin").read_bytes() == b"ignored"
    assert (repo / "shared/ignored.bin").stat().st_mtime_ns == 1_700_000_000_123_456_789
    assert (repo / "shared/deep/new.md").read_text() == "the person's\n"
    assert (repo / f"shared/deep/new-{tag}.md").read_text() == "theirs\n"
    assert sorted(p.name for p in (repo / "shared/deep").iterdir()) == sorted(["new.md", f"new-{tag}.md", "same.md"])
    assert not (repo / "shared/away").exists() and (repo / "shared/tracked.md").read_text() == "tracked\n"
    # The checkout moved forward beside them.
    assert git("rev-parse", "HEAD") == sha and (repo / "shared/agreed.md").read_text() == "agreed\n"
    assert not git("status", "--porcelain", "--untracked-files=no")
    assert icon(first) == (["merged"], None), icon(first)
    # What was there for reading still is.
    old_patch = request(f"runs/{first['id']}/patch", raw=True)[1]
    assert b"+first" in old_patch and applies(old_patch, base) == approved
    output = next(o for o in shown["outputs"] if o["name"] == "notes.md")
    assert b"Calculation results" in request("outputs/" + output["id"], raw=True)[1]
    subprocess.run(["node", "tests/worktrees.mjs", str(h.port), json.dumps({"project": project["id"], "run": first["id"]})], check=True)
    print("✓ Merged work: the worktree is gone from disk and from Git's list. What was neither merged nor in the patch"
          " is one download, and shared/ files went to the project's own, over nothing.", flush=True)

    # ---- The chat goes on: a new worktree from the merge, the same session, its own diff
    second = built({"second.txt": "second\n"}, "require resume", old=first)
    assert folder(second) == place and not (place / ".env").exists()
    round_ = second["delivery"]["rounds"][-1]
    assert round_["base"] == sha, round_
    changes = request(f"runs/{second['id']}/patch", raw=True)[1].decode()
    assert "second.txt" in changes and "notes.txt" not in changes and "calculator.py" not in changes, changes
    # An Ask is no reason to keep it, and the folder of a turn just now stays.
    looks()
    assert place.is_dir()
    second_sha = land(second)
    looks()
    assert place.is_dir(), "put back within the hour"
    older(second, "interval '2 hours'")
    tidy(second)
    assert "leftovers" not in current(second)
    assert request(f"runs/{first['id']}/patch", raw=True)[1] == old_patch
    asked = ask(second)
    assert asked["worktree"] == str(place) and place.is_dir()
    older(second, "interval '2 hours'")
    tidy(second)
    print("✓ The next edit gets a new worktree at the same path from the merge, resumes its session, and is reviewed"
          " and merged on its own.", flush=True)

    # ---- A follow-up at work holds it
    third = built({"third.txt": "third\n"})
    allow_first = threading.Thread(target=land, args=(third,))
    follow = work(None, "REV_HOLD_DEV", old=third)
    until(lambda: current(follow)["status"] == "running", what="the follow-up at work")
    allow_first.start()
    allow_first.join()
    looks(5)
    assert folder(third).is_dir()
    request(f"runs/{follow['id']}/cancel", {})
    h.wait_for(follow, "cancelled")
    looks()
    assert folder(third).is_dir(), "stopped edits are no merged work"
    print("✓ Work queued or running in the chat keeps the worktree, and so do edits after the merge.", flush=True)

    # ---- A message in the middle of a removal
    fourth = built({"fourth.txt": "fourth\n"})
    hold("saved")
    land(fourth)
    held("saved")
    sent = []
    late = threading.Thread(target=lambda: sent.append(work({"late.txt": "late\n"}, "require resume", old=fourth)))
    late.start()
    time.sleep(0.5)
    assert not sent and folder(fourth).is_dir(), "the message waits for the lock"
    go()
    late.join()
    late = h.wait_for(sent[0], "verified", timeout=60)
    assert (folder(fourth) / "late.txt").exists() and (folder(fourth) / "fourth.txt").exists()
    assert "fourth.txt" not in request(f"runs/{late['id']}/patch", raw=True)[1].decode()
    print("✓ A message in the middle of a removal waits a moment and then works in a new worktree.", flush=True)

    # ---- Merged by hand
    hand = built({"hand.txt": "hand\n"})
    looks()
    assert folder(hand).is_dir()
    commit = git("commit-tree", hand["delivery"]["rounds"][-1]["tree"], "-p", "HEAD", "-m", "By hand")
    git("merge", "-q", "--ff-only", commit)
    git_push.git("--git-dir", str(remote), "fetch", "-q", str(repo), commit + ":refs/heads/main")
    tidy(hand)
    print("✓ Work that someone merged by hand goes the same way.", flush=True)

    # ---- Merged on GitHub by someone, and nobody fetched it yet
    outside = built({"outside.txt": "outside\n"})
    until(lambda: watch(outside) and watch(outside)["reviewed"], what="its pull request")
    pulls = json.loads((root / "pulls.json").read_text())
    pull = next(p for p in pulls if p["number"] == watch(outside)["number"])
    bare = ["--git-dir", str(remote)]
    squash = merge.git(remote, "commit-tree", git_push.git(*bare, "rev-parse", pull["head"]["sha"] + "^{tree}"), "-p", "main", "-m", "On GitHub")
    later = merge.git(remote, "commit-tree", git_push.git(*bare, "rev-parse", base + "^{tree}"), "-p", squash, "-m", "Someone else's")
    git_push.git(*bare, "update-ref", "refs/heads/main", later)
    pull.update(state="closed", merged=True, merge_commit_sha=squash, draft=False, merged_at="2026-12-22T10:00:00Z")
    (root / "pulls.json").write_text(json.dumps(pulls))
    tidy(outside)
    followed = """SELECT m.by_host,m.grant_id IS NULL,m.merge_sha,m.integration IS NOT NULL FROM merges m
        JOIN pull_requests p ON p.id=m.pull_request WHERE m.followed_at IS NOT NULL AND p.run_id="""
    assert until(lambda: sql(followed + f"'{outside['id']}'"), what="the follow-up") == f"f|t|{squash}|f"
    ask(outside)
    assert git("rev-parse", "HEAD", at=folder(outside)) == later
    git("merge", "-q", "--ff-only", later)
    print("✓ A pull request merged on GitHub counts too; its next worktree starts from what is there now.", flush=True)

    # ---- Merged there as the last commit: the check on it starts by itself
    direct = built({"direct.txt": "direct\n"})
    until(lambda: watch(direct) and watch(direct)["reviewed"], what="its pull request")
    pulls = json.loads((root / "pulls.json").read_text())
    pull = next(p for p in pulls if p["number"] == watch(direct)["number"])
    squash = merge.git(remote, "commit-tree", git_push.git(*bare, "rev-parse", pull["head"]["sha"] + "^{tree}"), "-p", "main", "-m", "On GitHub")
    git_push.git(*bare, "update-ref", "refs/heads/main", squash)
    pull.update(state="closed", merged=True, merge_commit_sha=squash, draft=False, merged_at="2026-12-22T10:00:00Z")
    (root / "pulls.json").write_text(json.dumps(pulls))
    assert until(lambda: sql(followed + f"'{direct['id']}'"), timeout=60, what="its check") == f"f|t|{squash}|t"
    assert git("rev-parse", "HEAD") == squash
    tidy(direct)
    print("✓ One merged on GitHub without a word in the app is followed like the server's own: checkout, then the check.", flush=True)

    # ---- It cannot be removed now: later it can, and the work is not failed
    stuck = built({"stuck.txt": "stuck\n"})
    home.chmod(0o555)
    try:
        land(stuck)
        until(lambda: state(stuck), what="the removal on record")
        looks()
        assert folder(stuck).is_dir() and current(stuck)["status"] == "verified"
    finally:
        home.chmod(0o755)
    tidy(stuck)

    # ---- Too big to save: named, not kept
    big = built({"big.txt": "big\n"})
    (folder(big) / "huge.bin").write_bytes(secrets.token_bytes(60 << 20))
    land(big)
    tidy(big)
    left, = current(big)["leftovers"]
    assert not left["saved"] and left["files"] == [{"path": "huge.bin", "size": 60 << 20, "dropped": True}], left
    request(f"runs/{big['id']}/leftovers/{left['id']}", status=404)
    print("✓ A removal that fails is tried again. Leftovers over the limit are named with their size and not kept.", flush=True)

    # ---- 30 days later
    sql("UPDATE worktree_leftovers SET saved_at=saved_at-interval '31 days'")
    until(lambda: sql("SELECT count(*) FROM worktree_leftovers WHERE patch IS NOT NULL") == "0", what="old leftovers gone")
    assert "leftovers" in current(big), "the names stay"
    (repo / f"shared/deep/new-{tag}.md").write_text("now the person's\n")
    sql("UPDATE shared_files SET arrived_at=arrived_at-interval '31 days'")
    until(lambda: not (repo / "shared/ignored.bin").exists(), what="brought files gone")
    until(lambda: sql("SELECT count(*) FROM shared_files WHERE size IS NOT NULL") == "0", what="their records gone")
    assert (repo / f"shared/deep/new-{tag}.md").exists() and (repo / "shared/deep/new.md").exists() and (repo / "shared/deep/same.md").exists()
    print("✓ After 30 days the saved leftover goes, and so do brought files nobody touched.", flush=True)

    # ---- A copy to shared/ that fails keeps the worktree
    full = built({"full.txt": "full\n"})
    (folder(full) / "shared/ignored-late").write_text("late\n")
    (repo / "shared").chmod(0o555)
    try:
        land(full)
        looks(5)
        assert folder(full).is_dir() and state(full) is None
    finally:
        (repo / "shared").chmod(0o755)
    tidy(full)
    assert (repo / "shared/ignored-late").read_text() == "late\n"
    print("✓ A failed copy to shared/ keeps the worktree until it works.", flush=True)

    # ---- A sprint: its own worktree, its units' and its branch
    def unit(title, name):
        return {"title": title, "kind": "build", "requires": [], "task": "DO " + json.dumps({"write": {name: "u\n"}})}
    units = [unit("Note one", "one.txt"), unit("Note two", "two.txt")]
    sprint = request(path + "/runs", {"prompt": "Keep notes beside the calculator.\nPARALLEL " + json.dumps(units), "kind": "sprint",
                                      "selection": codex, "reviewer": claude, "planner": codex, "max_units": 5, "merge_approved": True})
    sprint = h.wait_for(sprint, "verified", timeout=120)
    chats = sql(f"SELECT r.conversation_id FROM work_items w JOIN runs r ON r.id=w.unit_run WHERE w.run_id='{sprint['id']}'").splitlines()
    assert len(chats) == 2
    for chat in [sprint["conversation_id"], *chats]:
        tidy({"conversation_id": chat})
    until(lambda: not git("for-each-ref", "refs/subfloor/sprint"), what="the sprint's branch gone")
    assert b"Note two" in request(f"runs/{sprint['id']}/report", raw=True)[1]
    print("✓ A merged sprint leaves no worktree of its own or its units, and no private branch.", flush=True)

    unmerged(**{k: v for k, v in locals().items() if k in (
        "h built work ask current folder gone tidy looks hold held go close older state chat_refs until git sql repo home root land reviewed request path icon connect remote").split()})

    # ---- Nothing that is not the server's was touched
    assert (mine / "draft.txt").read_text() == "mine\n" and inside.is_dir() and {mine, inside} <= set(listed())
    strays(**{k: v for k, v in locals().items() if k in "h git home repo until looks listed sql project".split()})
    assert (mine / "draft.txt").read_text() == "mine\n" and inside.is_dir() and {mine, inside} <= set(listed())
    print("✓ Folders, list entries and refs of no chat are gone. A person's own worktrees are as they were.", flush=True)

    # ---- An update of a server with old finished work
    hold("saved")
    last = built({"last.txt": "last\n"})
    land(last)
    held("saved")
    h.stop()
    hold_file.unlink(missing_ok=True)
    sql("DROP TABLE worktree_states,worktree_leftovers,shared_files; DELETE FROM _sqlx_migrations WHERE version=143")
    assert folder(last).is_dir()
    h.launch()
    tidy(last)
    print("✓ After an update the server clears away the worktrees of old merged work.", flush=True)


def unmerged(h, built, work, ask, current, folder, gone, tidy, looks, hold, held, go, close, older, state, chat_refs,
             until, git, sql, repo, home, root, land, reviewed, request, path, icon, connect, remote):
    def expire(run):
        close(run)
        older(run, "interval '8 days'")

    def save_approved(run):
        # The real approval covers finished_at. Wind only the fixture times
        # back after collection, before asking GitHub to act on this work.
        check = f"SELECT review_fingerprint FROM runs r WHERE id='{run['id']}' AND review_fingerprint=reviewed_version(r)"
        approval = sql(check)
        assert approval
        older(run, "interval '8 days'")
        tidy(run)
        older(run, "interval '-8 days'")
        assert sql(check) == approval

    def dirty(run):
        """Every kind of change Git can have, beside the candidate."""
        place = folder(run)
        (place / "loose.txt").write_text("never added\n")
        (place / "with space é.txt").write_text("no newline at the end")
        (place / "new.bin").write_bytes(secrets.token_bytes(3000))
        data = bytearray((place / "bytes.bin").read_bytes())
        data[700] ^= 255
        (place / "bytes.bin").write_bytes(data)
        # Earlier work with these changes may be merged: then the other way.
        old, new = place / "old name.txt", place / "new name.txt"
        old.rename(new) if old.exists() else new.rename(old)
        (place / "run.sh").chmod((place / "run.sh").stat().st_mode ^ 0o111)
        (place / "tool").write_text("#!/bin/sh\n")
        (place / "tool").chmod(0o755)
        (place / "link").unlink(missing_ok=True)
        (place / "link").symlink_to(secrets.token_hex(4))
        (place / ".gitignore").unlink(missing_ok=True)
        (place / "AGENTS.md").write_text("The agent's own note.\n")
        # A commit of the agent's own, which is on no branch.
        git("add", "loose.txt", at=place)
        git("commit", "-qm", "Own commit", at=place)
        (place / "loose.txt").write_text("and changed since\n")
        return tree_of(place), git("rev-parse", "HEAD", at=place), git("rev-parse", "refs/worktree/subfloor-base", at=place)

    def same(run, was):
        place = folder(run)
        now = tree_of(place), git("rev-parse", "HEAD", at=place), git("rev-parse", "refs/worktree/subfloor-base", at=place)
        assert now[1:] == was[1:] and now[0].keys() == was[0].keys(), (now[1:], was[1:], now[0].keys() ^ was[0].keys())
        assert now[0] == was[0], [n for n in now[0] if now[0][n] != was[0][n]]
        assert not chat_refs(run)

    # ---- Closed: kept until the normal retention interval, then restored exactly
    run = built({"work.txt": "work\n"})
    was = dirty(run)
    looks()
    assert folder(run).is_dir(), "an open chat keeps it"
    close(run)
    looks()
    assert folder(run).is_dir(), "closing preserves the worktree"
    older(run, "interval '8 days'")
    tidy(run)
    kept = state(run)
    assert kept["head"] == was[1] and kept["base"] == was[2] and len(chat_refs(run)) == 2, kept
    # The person's own clean-up of the repository takes nothing it rests on.
    git("reflog", "expire", "--expire=now", "--all")
    git("gc", "-q", "--prune=now")
    assert current(run)["diff"] and request(f"runs/{run['id']}/patch", raw=True)[1]
    ask(run)
    same(run, was)
    close(run)
    looks()
    assert folder(run).is_dir(), "put back within the hour"
    older(run, "interval '8 days'")
    tidy(run)
    ask(run, "require resume")
    again = built({"more.txt": "more\n"}, old=run)
    round_ = again["delivery"]["rounds"][-1]
    diff = request(f"runs/{again['id']}/patch", raw=True)[1].decode()
    assert round_["base"] == was[2] and all(f"b/{n}" in diff for n in ("work.txt", "more.txt", "new name.txt", "new.bin", "link")), round_
    assert "AGENTS.md" not in diff and (folder(run) / "AGENTS.md").exists(), "the agent's own note stays apart"
    land(again)
    older(again, "interval '2 hours'")
    tidy(again)
    assert not chat_refs(run) and state(again)["patch"] is None
    print("✓ A closed chat's worktree is saved, removed and put back exactly: binary, new, deleted, renamed and executable"
          " files, a link and a commit on no branch. The work then goes on to its merge.", flush=True)

    # ---- Merged once its worktree was saved: the chat goes on from the merge
    run = built({"afterwards.txt": "afterwards\n"})
    reviewed(run)
    close(run)
    save_approved(run)
    assert state(run)["tree"] == run["delivery"]["rounds"][-1]["tree"] and len(chat_refs(run)) == 2
    sha = land(run)
    until(lambda: state(run)["landed"] == sha and state(run)["patch"] is None, what="the merge on record")
    until(lambda: not chat_refs(run), what="its refs gone")
    ask(run)
    assert git("rev-parse", "HEAD", at=folder(run)) == git("rev-parse", "refs/worktree/subfloor-base", at=folder(run)) == sha
    print("✓ Work merged after its worktree was saved goes on from the merge.", flush=True)

    # ---- GitHub was connected later: the icon, "Open pull request", and what was merged meanwhile
    connect("")
    run, elsewhere, saved = (built({f"{name}.txt": name + "\n"}) for name in ("unsent", "elsewhere", "saved"))
    was = dirty(run)
    for one in (run, saved):
        close(one)
        save_approved(one)
        assert icon(one) == ([], "approved"), icon(one)
    # Someone brought two of them to GitHub's default branch, and this clone does not know.
    commit = git("rev-parse", "refs/heads/main")
    for one in (elsewhere, saved):
        # Each began at the same commit, so the second does not hold the first.
        commit = git("commit-tree", one["delivery"]["rounds"][-1]["tree"], "-p", commit, "-m", "Brought by hand")
    git_push.git("--git-dir", str(remote), "fetch", "-q", str(repo), commit + ":refs/heads/main")
    looks()
    assert folder(elsewhere).is_dir() and state(saved)["landed"] is None
    connect(REPO)
    looks()
    git("update-ref", "refs/remotes/origin/main", commit)
    tidy(elsewhere)
    until(lambda: state(saved)["landed"] and state(saved)["patch"] is None, what="the late merge on record")
    for one in (elsewhere, saved):
        until(lambda: icon(one) == ([], "merged"), what="purple without a folder")
    # The other has no pull request yet. Opening one puts its files back first.
    assert icon(run) == ([], "approved") and gone(run)
    assert request(f"runs/{run['id']}/github/open")["blocked"] is None and gone(run), "looking restores nothing"
    pull = request(f"runs/{run['id']}/github/open", {}, timeout=60)["pull_request"]
    assert pull["number"] and icon(run) == (["open"], None), icon(run)
    same(run, was)
    save_approved(run)
    assert icon(run) == (["open"], None), icon(run)
    # A review of it, too, has the files as they were.
    ask(run, "Review it")
    same(run, was)
    git("update-ref", "-d", "refs/remotes/origin/main")
    print("✓ The Git icon is right without a worktree. Work merged before GitHub was connected is found later, and"
          " opening a pull request or a review puts the files back first.", flush=True)

    # ---- Seven quiet days, also with a question that waits
    run = built({"quiet.txt": "quiet\n"})
    was = dirty(run)
    older(run, "interval '6 days 23 hours'")
    looks()
    assert folder(run).is_dir()
    older(run, "interval '2 hours'")
    tidy(run)
    ask(run)
    same(run, was)
    waits = request(path + "/runs", {"prompt": "CHECK_IN_QUESTION", "kind": "ask", "selection": {"provider": "codex", "workload": "question"},
                                     "conversation_id": run["conversation_id"]})
    until(lambda: current(waits)["status"] not in ("queued", "running"), what="the question")
    assert current(waits)["asked"]["open"] == 1, current(waits)
    older(run, "interval '1 day'")
    close(run)
    looks()
    assert folder(run).is_dir(), "a question holds it, closed or not"
    older(run, "interval '7 days'")
    tidy(run)
    ask(run, "A reply")
    same(run, was)
    print("✓ A chat quiet for a week loses its worktree and gets it back. A question holds it until then.", flush=True)

    # ---- Not saved whole, not removed
    big = built({"wide.txt": "wide\n"})
    (folder(big) / "huge.bin").write_bytes(secrets.token_bytes(60 << 20))
    expire(big)
    nested = built({"nest.txt": "nest\n"})
    inner = folder(nested) / "inner"
    inner.mkdir()
    git("init", "-q", at=inner)
    (inner / "file").write_text("inner\n")
    git("add", "file", at=inner)
    git("commit", "-qm", "Inner", at=inner)
    expire(nested)
    used = built({"used.txt": "used\n"})
    terminal = subprocess.Popen(["sleep", "300"], cwd=folder(used))
    try:
        expire(used)
        looks(6)
        for run in (big, nested, used):
            assert folder(run).is_dir() and state(run) is None, run["id"]
    finally:
        terminal.kill()
        terminal.wait()
    (folder(big) / "huge.bin").unlink()
    (folder(nested) / "inner").rename(root / "inner")
    for run in (big, nested, used):
        tidy(run)
    # shared/ files that are too big for the patch are in the project's own.
    wide = built({"wide2.txt": "wide\n"})
    (folder(wide) / "shared/video.bin").write_bytes(secrets.token_bytes(60 << 20))
    expire(wide)
    tidy(wide)
    assert (repo / "shared/video.bin").stat().st_size == 60 << 20 and len(state(wide)["patch"]) < 10_000
    (repo / "shared/video.bin").unlink()
    print("✓ Over the limit, with a repository of its own inside or in use by a terminal, unmerged work keeps its folder.", flush=True)

    # ---- The server is killed in the middle
    run = built({"cut.txt": "cut\n"})
    was = dirty(run)
    for moment, stays in (("saved", True), ("recorded", False)):
        hold(moment)
        expire(run)
        held(moment)
        h.crash()
        assert folder(run).is_dir()
        hold_file = h.state / "hold-worktrees"
        hold_file.unlink()
        # A removal nobody confirmed left nothing but two refs behind.
        assert (state(run) is None) == stays
        h.launch()
        tidy(run)
        if stays:
            ask(run)
            same(run, was)
            older(run, "interval '2 hours'")
    # And in the middle of putting it back: the folder of then is not trusted.
    hold("restored")
    request(f"conversations/{run['conversation_id']}/reopen", {})
    request(path + "/runs", {"prompt": "What is it?", "kind": "ask", "selection": {"provider": "codex", "workload": "question"},
                             "conversation_id": run["conversation_id"]})
    held("restored")
    h.crash()
    (folder(run) / "work half done").write_text("x")
    go()
    h.launch()
    until(lambda: sql(f"SELECT count(*) FROM runs WHERE conversation_id='{run['conversation_id']}' AND status IN ('queued','running')") == "0",
          what="the turn after the restart")
    ask(run)
    same(run, was)
    print("✓ Killed in the middle of saving, removing or putting back, the server ends it after the restart.", flush=True)

    # ---- What was saved does not fit: the turn says so and nothing is lost
    older(run, "interval '2 hours'")
    expire(run)
    tidy(run)
    cid = run["conversation_id"]
    sql(f"CREATE TABLE saved_patch AS SELECT patch FROM worktree_states WHERE conversation_id='{cid}'; UPDATE worktree_states SET patch='' WHERE conversation_id='{cid}'")
    request(f"conversations/{cid}/reopen", {})
    failed = request(path + "/runs", {"prompt": "What is it?", "kind": "ask", "selection": {"provider": "codex", "workload": "question"},
                                      "conversation_id": cid})
    until(lambda: current(failed)["status"] not in ("queued", "running"), what="the failed turn")
    assert "Could not put this chat's files back" in current(failed)["progress"], current(failed)
    sql(f"UPDATE worktree_states SET patch=(SELECT patch FROM saved_patch) WHERE conversation_id='{cid}'; DROP TABLE saved_patch")
    ask(run)
    same(run, was)
    print("✓ Files that do not come back as they were saved are never worked on.", flush=True)


def strays(h, git, home, repo, until, looks, listed, sql, project):
    def stray(age=7200):
        place = home / str(uuid.uuid4())
        git("worktree", "add", "-q", "--detach", str(place))
        (place / "shared").mkdir(exist_ok=True)
        (place / "shared" / f"from-{place.name[:8]}").write_text("stray\n")
        old = time.time() - age
        os.utime(place / ".git", (old, old))
        return place
    young, old, missing = stray(0), stray(), stray(0)
    subprocess.run(["rm", "-r", str(missing)], check=True)
    # Of a project that is no longer here.
    lost = home / str(uuid.uuid4())
    lost.mkdir()
    (lost / ".git").write_text("gitdir: /nonexistent/.git/worktrees/lost\n")
    os.utime(lost / ".git", (1, 1))
    head = git("rev-parse", "HEAD")
    lost_refs = [f"refs/subfloor/chat/{uuid.uuid4()}/base", f"refs/subfloor/sprint/{uuid.uuid4()}"]
    for name in lost_refs:
        git("update-ref", name, head)
    until(lambda: not old.exists() and not lost.exists(), what="strays gone")
    until(lambda: not {old, missing} & set(listed()), what="their list entries gone")
    until(lambda: not git("for-each-ref", *lost_refs), what="their refs gone")
    assert git("rev-parse", "refs/subfloor/base/main") and young.is_dir()
    assert (repo / "shared" / f"from-{old.name[:8]}").read_text() == "stray\n"
    os.utime(young / ".git", (1, 1))
    until(lambda: not young.exists(), what="the young one, in time")
