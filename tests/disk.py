"""Owner-only disk check on disposable, synthetic data. No Git or provider calls."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import ctypes
from datetime import datetime
import json
import os
import select
import subprocess
import time
import uuid


def projects(ctx):
    """Two directories and memberships for the host and browser fixtures."""
    root, fresh = ctx.repo, ctx.repo.parent / "fresh"
    fresh.mkdir()
    ctx.sql(f"""
        INSERT INTO projects(name,path,mode,dev,verify)
        VALUES ('Calculator','{root}','solo','Local',''),('Fresh','{fresh}','solo','Local','');
        INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
        INSERT INTO operators(login) VALUES ('{ctx.USER}');
        INSERT INTO members SELECT id,'local','admin' FROM projects;
        INSERT INTO members SELECT id,'{ctx.USER}','admin' FROM projects WHERE name='Calculator';
    """)
    items = {p["name"]: p for p in ctx.request("state")["projects"]}
    return items["Calculator"], items["Fresh"]


def tree(ctx, project, title, size, owner="local", prompt="Secret request"):
    cid, rid = str(uuid.uuid4()), str(uuid.uuid4())
    path = ctx.state / "worktrees" / cid
    path.mkdir()
    file = path / "secret-data"
    file.write_bytes(b"a" * size)
    ctx.sql(f"""
        INSERT INTO conversations (id,project_id,owner_login,title,role)
        VALUES ('{cid}','{project["id"]}','{owner}','{title}','DEV');
        INSERT INTO runs (id,conversation_id,kind,prompt,answer,status,dev,verify,worktree,finished_at)
        VALUES ('{rid}','{cid}','build','{prompt}','Secret answer','complete','Local','','{path}',now());
    """)
    return path, rid, file.stat().st_blocks * 512


@contextmanager
def observe(*paths):
    # Directory metadata requests and read access are distinct in inotify.
    # A quiet watch proves that ordinary startup never opened the worktree.
    libc = ctypes.CDLL(None)
    fd = libc.inotify_init1(os.O_CLOEXEC)
    assert fd >= 0
    try:
        for path in paths:
            assert libc.inotify_add_watch(fd, os.fsencode(path), 0x20 | 0x01) >= 0
        yield lambda: bool(select.select([fd], [], [], 0)[0])
    finally:
        os.close(fd)


def exercise(ctx):
    project, fresh = projects(ctx)
    api, sql = ctx.request, ctx.sql
    path = "outputs/disk"
    pid = project["id"]
    request = {"project_id": pid}
    blank = api(path, {})
    assert blank["bytes"] == blank["count"] == 0 and blank["next_expiry"] is None
    assert blank["worktrees"] == {"bytes": 0, "count": 0, "measured": 0,
                                  "partial": False, "largest": []}

    small, rid, first = tree(ctx, project, "First worktree", 4096)
    large, _, second = tree(ctx, project, "Second worktree", 96 * 1024)
    other, guest, third = tree(ctx, project, "Private guest", 128 * 1024, ctx.USER)
    hidden, _, fourth = tree(ctx, fresh, "Unrelated project", 64 * 1024)
    unregistered = small.parent / str(uuid.uuid4())
    unregistered.mkdir()
    outside = unregistered / "secret-private"
    outside.write_bytes(b"x" * 32768)
    nested = small / "nested"
    nested.mkdir()
    (nested / "subdirectory").symlink_to(unregistered, target_is_directory=True)
    (nested / "file").symlink_to(outside)
    (nested / "broken").symlink_to(unregistered / "missing")
    os.mkfifo(nested / "pipe")
    os.link(small / "secret-data", nested / "linked")
    (nested / "sparse").touch()
    os.truncate(nested / "sparse", 1024**3)
    first += (nested / "sparse").stat().st_blocks * 512
    expected = first + second + third + fourth
    # Another registration for this chat must neither double-count it nor
    # redirect a check to a historical path in the database.
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,status,dev,verify,worktree)
        VALUES ('{small.name}','sprint','Another','complete','Local','','{unregistered}')""")
    os.utime(small, (1, 1))
    ctx.stop()
    # Startup must discard an interrupted input copy without reading the
    # checkout or the result alongside it. The hard link adds no new bytes.
    staged = large / ".subfloor-outputs" / "files"
    staged.mkdir(parents=True)
    (staged / "interrupted.txt").write_text("partial")
    proof = staged.parent / "proof.txt"
    os.link(large / "secret-data", proof)
    with observe(small) as opened, observe(large, proof) as read_during_recovery:
        start = time.monotonic()
        ctx.launch()
        elapsed = time.monotonic() - start
        api("state")
        api("outputs/usage")
        for remote in (ctx.USER, ctx.OWNER):
            api(path, request, remote=remote, status=403)
        api(path, request, headers={"Origin": "https://other.invalid"}, status=403)
        api(path, {"path": str(unregistered)}, status=422, raw=True)
        api(path, status=405, raw=True)
        assert not opened()
        assert not read_during_recovery()
        assert not staged.exists() and proof.samefile(large / "secret-data")
        with observe(outside, unregistered, small / "secret-data", proof) as read_files:
            report = api(path, request)
            assert not read_files()
        assert opened() and small.stat().st_atime == 1
    print(f"✓ Startup took {elapsed:.2f} s with no worktree reads. Only an explicit local owner check opened it.", flush=True)

    def verify(data):
        assert data["worktrees"] == {
            "bytes": expected, "count": 4, "measured": 4, "partial": False,
            "largest": [
                {"title": "Second worktree", "conversation_id": large.name, "bytes": second, "partial": False},
                {"title": "First worktree", "conversation_id": small.name, "bytes": first, "partial": False},
            ],
        }, data
        text = json.dumps(data)
        for marker in (str(ctx.state), guest, rid, hidden.name, other.name, ctx.USER,
                       "Private guest", "Unrelated project", "secret", "Secret"):
            assert marker not in text, marker

    verify(report)
    db_size = int(sql("SELECT pg_database_size(current_database())"))
    assert report["database_bytes"] > 0 and abs(db_size - report["database_bytes"]) < 2**20
    disk = os.statvfs(ctx.state)
    assert abs(report["state_available_bytes"] - disk.f_bavail * disk.f_frsize) < 64 * 2**20
    assert ctx.cli("disk")["worktrees"]["largest"] == []
    verify(ctx.cli("disk", pid))
    second_request = {"project_id": fresh["id"]}
    assert api(path, second_request)["worktrees"]["largest"][0]["conversation_id"] == hidden.name
    sql(f"DELETE FROM members WHERE login='local' AND project_id='{fresh['id']}'")
    assert api(path, second_request)["worktrees"]["largest"] == []
    print("✓ Physical space, sparse files, hard links, FIFO, symlinks, CLI parity, ordering and revoked access", flush=True)

    sql(f"""
        INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at,kept_at,drive_round) VALUES
        ('{guest}','secret-due','video','video/mp4','123',now(),NULL,NULL),
        ('{rid}','secret-keep','deck','text/html','123456',now()-interval '2 days',now(),NULL),
        ('{rid}','secret-later','markdown','text/plain','1234',now()+interval '25 hours',NULL,NULL),
        ('{rid}','secret-swept','image','image/png',NULL,now()-interval '1 hour',NULL,NULL),
        ('{guest}','secret-proof','image','image/png','12',now()+interval '1 hour',NULL,1),
        ('{guest}','secret-temp','video','video/mp4','1',now()+interval '24 hours',NULL,NULL),
        ('{guest}','secret-retained','markdown','text/plain','1',now()+interval '1 minute',now(),NULL);
    """)
    headers, body = api(path, request, raw=True)
    assert headers["cache-control"] == "no-store"
    report = json.loads(body)
    verify(report)
    assert (report["bytes"], report["count"]) == (17, 6)
    assert (report["limit"], report["kept_limit"]) == (10 * 1024**3, 5 * 1024**3)
    assert (report["kept_bytes"], report["kept_count"]) == (7, 2)
    assert (report["due_bytes"], report["due_count"]) == (3, 1)
    assert (report["day_bytes"], report["day_count"]) == (3, 2)
    assert (report["later_bytes"], report["later_count"]) == (4, 1)
    until = datetime.fromisoformat(report["next_expiry"]) - datetime.fromisoformat(report["checked_at"])
    assert 3590 < until.total_seconds() <= 3600
    assert all(report[k] == v for k, v in api("outputs/usage").items())
    kept = api(f"projects/{pid}/outputs?status=kept&sort=size")["items"][0]
    endpoint = "outputs/" + kept["id"] + "/keep"
    release = {"keep": False, "kept_at": kept["kept_at"]}
    api(endpoint, release, status=409)
    assert api(path, {})["kept_bytes"] == 7
    api(endpoint, {**release, "confirm_expired": True})
    assert api(path, {})["kept_bytes"] == 1
    ctx.stop()
    ctx.launch()
    after = api(path, {})
    assert (after["bytes"], after["count"], after["due_count"]) == (8, 4, 0)
    print("✓ Exclusive expiry windows, retained deadlines, confirmed release and startup sweep", flush=True)

    removed = small.parent / "missing-tree"
    small.rename(removed)
    missing = api(path, request)["worktrees"]
    assert missing["partial"] and missing["measured"] == 3 and missing["bytes"] == expected - first
    small.symlink_to(unregistered, target_is_directory=True)
    assert api(path, request)["worktrees"] == missing
    small.unlink()
    removed.rename(small)
    parent = small.parent
    saved = ctx.state / "saved"
    parent.rename(saved)
    parent.symlink_to(saved, target_is_directory=True)
    unavailable = api(path, request)["worktrees"]
    assert unavailable["partial"] and unavailable["measured"] == 0 and unavailable["largest"] == []
    parent.unlink()
    saved.rename(parent)
    home = small / ".codex"
    home.mkdir()
    (home / "private").write_bytes(b"x" * 32768)
    with observe(home) as opened:
        protected = api(path, request)["worktrees"]
        assert not opened() and protected["partial"] and protected["bytes"] == expected
    home.rename(unregistered / "moved")
    deep = small.joinpath(*(["d"] * 33))
    deep.mkdir(parents=True)
    (deep / "ignored").write_bytes(b"x" * 4096)
    truncated = api(path, request)["worktrees"]
    assert truncated["partial"] and truncated["bytes"] == expected
    assert [r["partial"] for r in truncated["largest"]] == [False, True]
    check_concurrency(ctx)
    sql(f"""WITH chats AS (INSERT INTO conversations(project_id,owner_login,title,role)
        SELECT '{pid}','local','Missing '||n,'DEV' FROM generate_series(1,257) AS n RETURNING id)
        INSERT INTO runs (conversation_id,kind,prompt,status,dev,verify,worktree)
        SELECT id,'build','Old','complete','Local','','missing' FROM chats""")
    truncated = api(path, request)["worktrees"]
    assert truncated == {"count": 261, "measured": 0, "bytes": 0, "partial": True, "largest": []}
    print("✓ Stale trees, linked tree and parent, bounded depth, registration limit and one concurrent check", flush=True)


def check_concurrency(ctx):
    """Pause only this fixture's first read, then exercise the busy guard."""
    env = {**ctx.env, "PGHOST": str(ctx.state / "pg"), "PGDATABASE": "postgres"}
    with subprocess.Popen(["psql", "-XqAt", "-v", "ON_ERROR_STOP=1"], text=True, env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as lock:
        lock.stdin.write("BEGIN; LOCK TABLE outputs IN ACCESS EXCLUSIVE MODE; SELECT 1;\n")
        lock.stdin.flush()
        assert lock.stdout.readline().strip() == "1"
        with ThreadPoolExecutor(1) as pool:
            check = pool.submit(ctx.request, "outputs/disk", {})
            try:
                for _ in range(10):
                    if ctx.sql("SELECT 1 FROM pg_locks WHERE relation='outputs'::regclass AND NOT granted"):
                        break
                else:
                    raise AssertionError("Expected the first check to be waiting")
                ctx.request("outputs/disk", {}, status=409)
                ctx.request("status")
            finally:
                lock.stdin.close()
            assert check.result()["bytes"] == 8
