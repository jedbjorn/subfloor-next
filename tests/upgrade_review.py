"""Check approved evidence across a host upgrade using two trusted Linux builds.

Both archives must support reviewed delivery and integrated commit checks.
All checkouts, fixture providers, database and launcher state are temporary.
"""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile


def unpack(archive, dest):
    digest, filename = Path(str(archive) + ".sha256").read_text().split()
    assert filename == archive.name
    with archive.open("rb") as stream:
        assert hashlib.file_digest(stream, "sha256").hexdigest() == digest
    with tarfile.open(archive, "r:gz") as bundle:
        bundle.extractall(dest, filter="data")
    root, = dest.iterdir()
    assert root.is_dir() and not root.is_symlink() and (root / "bin/subfloord").is_file()
    return root


def previous_tools(folder):
    """The stand-ins for the previous host. check() puts those of its own version here: they know its
    commands. Without its source (two builds of one version, by hand) it gets this checkout's."""
    if not folder.exists():
        print("The previous version gets the stand-ins of this checkout: no --source was given.", flush=True)
        shutil.copytree(Path(__file__).resolve().parent, folder, ignore=shutil.ignore_patterns("__pycache__"))
    return {"SF_CODEX": str(folder / "fixture-codex"), "SF_CLAUDE": str(folder / "fixture-claude")}


def install(h):
    # The extracted package is under ~/.cache. A fresh harness /tmp
    # would hide the Python modules next to the fixture executables.
    h.env.update(previous_tools(h.ROOT / "previous-tools"))


def leave_news(h, chat):
    """What waits for this chat's next turn: an answer of the person whose next try is later, a
    message, one past the hourly limit and a note. The last line was read before. A release that
    stopped earlier is no news."""
    lines = ["The example answer is blue.", "The example box is free.", "Use the example box.",
             "An example note.", "An example message from before."]
    messages = ",".join(f"('{kind}','{body}',{wake},{held},{read})" for kind, body, wake, held, read in (
        ("info", lines[1], "false", "NULL", "false"), ("request", lines[2], "true", "'hourly'", "false"),
        ("info", lines[4], "false", "NULL", "true")))
    h.sql(f"""WITH c AS (SELECT c.*,r.id AS run FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id='{chat['id']}'),
        answer AS (INSERT INTO question_answers(submission,owner_login,project_id,role,asked_run,conversation_id,title,body,items,questions,retry_at)
            SELECT gen_random_uuid(),owner_login,project_id,role,run,id,'Example','{lines[0]}','[]','{{}}',now()+interval '1 day' FROM c),
        note AS (INSERT INTO agent_notes(conversation_id,role,note) SELECT id,role,'{lines[3]}' FROM c),
        release AS (INSERT INTO releases(project_id,login,conversation_id,version,notes,prerelease,repository,status,problem,finished_at)
            SELECT project_id,owner_login,id,'0.0.1','Example',false,'example/example','failed','No room.',now()-interval '2 days' FROM c),
        adm AS (INSERT INTO conversations(project_id,owner_login,title,role) SELECT project_id,owner_login,'Example','ADM' FROM c RETURNING *)
        INSERT INTO role_messages(thread_id,hops,kind,subject,body,wake,held,delivered_run,from_role,from_project,from_conversation,
                owner_login,to_role,to_project,to_conversation)
            SELECT gen_random_uuid(),1,m.kind,'Example',m.body,m.wake,m.held,CASE WHEN m.read THEN c.run END,'ADM',c.project_id,adm.id,
                c.owner_login,c.role,c.project_id,c.id FROM c,adm,(VALUES {messages}) m(kind,body,wake,held,read)""")
    return lines


def exercise(h, project):
    from acceptance import approve, endpoint, integrate, settings, start, wait

    # integration.py has set up a private cluster, a synthetic Git repository
    # and scripted providers inside the first extracted package.
    running = Path.cwd()
    work = running.parents[1]
    if running.parent.name != "previous" or not work.name.startswith("subfloor-reviewed-upgrade-"):
        raise RuntimeError("Start this fixture with tests/upgrade_review.py")
    next_host, = (work / "candidate").iterdir()
    assert (next_host / "bin/subfloord").is_file()
    settings(h, project, packs=["linux", "postgres"])
    run = approve(h, project)
    commit = integrate(h, project, run)
    start(h, run)
    first = wait(h, run)
    assert first["current"] and first["passed"] and first["commit"] == commit
    run_id = run["id"]
    url = f"runs/{run_id}"
    query = f"SELECT encode(review_fingerprint,'hex') FROM runs WHERE id='{run_id}'"
    seal = h.sql(query)
    patch = h.request(url + "/patch", raw=True)[1]
    assert len(seal) == 64 and patch
    assert h.request(url + "/bundle", raw=True)[1].startswith(b"# v2 git bundle")
    print("✓ Integrated the reviewed change with Linux and PostgreSQL on the previous host", flush=True)

    def ask(prompt, **extra):
        turn = h.request(f"projects/{project['id']}/runs", {
            "kind": "ask", "prompt": prompt, "selection": {"provider": "codex", "workload": "question",
                                                         "model": "first", "effort": "high"}, **extra})
        return h.wait_for(turn, "complete")

    chat = ask("require fresh. repeat context. Before the upgrade")
    assert "Subfloor. Role" in chat["answer"]
    session = h.sql(f"SELECT session_id FROM runs WHERE id='{chat['id']}'")
    assert session
    waiting = leave_news(h, chat)
    h.stop()
    os.chdir(next_host)
    h.env["SF_CODEX"] = str(running / "tests/fixture-codex")
    h.env["SF_CLAUDE"] = str(running / "tests/fixture-claude")
    for attempt in (1, 2):
        h.launch()
        view = h.request(endpoint(run))
        assert h.request(url + "/patch", raw=True)[1] == patch
        assert h.request(url + "/bundle", raw=True)[1].startswith(b"# v2 git bundle")
        assert h.sql(query) == seal
        results = view["checks"]
        original = next(row for row in results if row["id"] == first["id"])
        assert original["passed"] and original["commit"] == commit and original["log"] == first["log"]
        assert results[0]["passed"] and results[0]["commit"] == commit
        if attempt == 1:
            assert results[0]["id"] == first["id"] and original["current"]
            assert h.request("state")["questions"] == h.request("check-in")["waiting"] == 1
            # What the previous host left waiting starts no turn by itself.
            assert h.sql("SELECT count(*) FROM waking_news") == "0"
            follow = ask("require resume. repeat context", conversation_id=chat["conversation_id"])
            assert h.sql(f"SELECT session_id||' '||session_reason FROM runs WHERE id='{follow['id']}'") == session + " continued"
            assert "Subfloor. Role" not in follow["answer"] and "Before the upgrade" not in follow["answer"]
            print("✓ Previous chat continued in the same session without replaying the prompt", flush=True)
            assert [follow["answer"].count(line) for line in waiting] == [1, 1, 1, 1, 0], follow["answer"]
            assert h.request("state")["questions"] == 0 and "waiting" not in h.request("check-in")
            later = ask("require resume. repeat context again", conversation_id=chat["conversation_id"])
            assert not any(line in later["answer"] for line in waiting), later["answer"]
            print("✓ News that waited in the previous host came with the chat's next turn, once", flush=True)
            start(h, run)
            second = wait(h, run)
            assert second["current"] and second["id"] != first["id"]
            h.stop()
        else:
            assert len(results) == 2 and results[0]["id"] == second["id"] and results[0]["current"]
        print("✓ Approval, patch, bundle and integrated results survived upgraded launch", attempt, flush=True)


def check(previous, candidate, source=None):
    # Not below /tmp: a harness has a /tmp of its own, so the stand-ins would lose the modules beside them.
    cache = Path.home() / ".cache"
    cache.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="subfloor-reviewed-upgrade-", dir=cache) as work:
        root = Path(work)
        launch = unpack(previous, root / "previous")
        unpack(candidate, root / "candidate")
        shutil.copytree(Path(__file__).parent, launch / "tests", ignore=shutil.ignore_patterns("__pycache__"))
        if source:
            shutil.copytree(source / "tests", launch / "previous-tools")
        home = root / "home"
        home.mkdir(mode=0o700)
        env = {k: os.environ[k] for k in ("PATH", "LANG") if k in os.environ}
        env.update(HOME=str(home), XDG_DATA_HOME=str(home / "data"), XDG_STATE_HOME=str(home / "state"))
        subprocess.run([sys.executable, "-B", "tests/integration.py", "--reviewed-upgrade"],
                       cwd=launch, env=env, check=True)


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Run this test with Python assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--source", type=Path, metavar="FOLDER",
                        help="the previous version's source: its stand-in agents serve the previous host")
    args = parser.parse_args()
    check(args.previous.resolve(), args.candidate.resolve(), args.source and args.source.resolve())
