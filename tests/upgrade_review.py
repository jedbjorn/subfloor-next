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


def previous_tools(folder, _release=None):
    """The stand-ins for the previous host. check() puts those of its own version here: they know its
    commands. Without its source (two builds of one version, by hand) it gets this checkout's."""
    if not folder.exists():
        print("The previous version gets the stand-ins of this checkout: no --source was given.", flush=True)
        shutil.copytree(Path(__file__).resolve().parent, folder, ignore=shutil.ignore_patterns("__pycache__"))
    return {"SF_CODEX": str(folder / "fixture-codex"), "SF_CLAUDE": str(folder / "fixture-claude")}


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
            follow = ask("require resume. repeat context", conversation_id=chat["conversation_id"])
            assert h.sql(f"SELECT session_id||' '||session_reason FROM runs WHERE id='{follow['id']}'") == session + " continued"
            assert "Subfloor. Role" not in follow["answer"] and "Before the upgrade" not in follow["answer"]
            print("✓ Previous chat continued in the same session without replaying the prompt", flush=True)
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
