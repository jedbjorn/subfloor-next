"""Bulk acceptance of a large imported pile, on synthetic data only."""
import json
import time
import uuid

from legacy import upload
from legacy_export import invoke, scaled_fixture

DECISIONS, LISTS = 340, 135


def scaled_knowledge(directory):
    """Export the scaled synthetic v1 backup; return the file's bytes."""
    directory.mkdir(parents=True, exist_ok=True)
    backup, output = directory / "scaled-backup.db", directory / "knowledge.json"
    scaled_fixture(backup, DECISIONS, LISTS)
    result = invoke(backup, "--output", output, "--source-name", "Scaled interface")
    assert result.returncode == 0, result.stderr
    return output.read_bytes()


def check(host, root):
    call, sql = host.request, host.sql
    content = scaled_knowledge(root.parent / "scaled")
    new = call("projects", {"path": str(root.parent / "bulk"), "create": True})
    pid, url = new["id"], "projects/" + new["id"]
    base = url + "/legacy/"
    token = upload(host, base + "preview", content)["token"]
    receipt = upload(host, base + "import", content, token=token)
    counts = receipt["counts"]
    assert counts["checklists"] == LISTS + 1 and counts["decisions"] == DECISIONS + 3
    state = call("state?project=" + pid)
    proposed = [d for d in state["decisions"] if d["status"] == "proposed"]
    assert len(proposed) == len(state["decisions"]) == DECISIONS + 2 and all(d["imported"] for d in proposed)
    # Task lists are marked from the import ledger, not guessed from titles.
    docs = call(url + "/plan")["docs"]
    lists = [d for d in docs if d["task_list"]]
    assert len(lists) == LISTS + 1 and len(docs) == counts["documents"] + counts["checklists"]
    assert {d["id"] for d in lists} == {i["id"] for i in receipt["items"] if i["kind"] == "task"}
    # A human-made document is never a task list, whatever it is called.
    own = call(url + "/docs", {"title": "Task list notes", "body": "Mine", "kind": "doc"})
    assert not next(d for d in call(url + "/plan")["docs"] if d["id"] == own["id"])["task_list"]

    path = url + "/decisions/accept"
    ids = [d["id"] for d in proposed]
    # Same gate as accepting one: owner admin of this project only.
    call(path, {"ids": ids[:1]}, remote=host.USER, status=403)
    call(url + "/members", {"login": host.USER, "role": "user"})
    invitation = call("state", remote=host.USER)["invitations"][0]
    call("invitations/" + invitation["id"], {"action": "join"}, remote=host.USER)
    call(path, {"ids": ids[:1]}, remote=host.USER, status=404)
    call(url + "/members", {"login": host.USER, "role": "remove"})
    call("projects/" + str(uuid.uuid4()) + "/decisions/accept", {"ids": ids[:1]}, status=404)
    assert sql(f"SELECT count(*) FROM decisions WHERE project_id='{pid}' AND status='active'") == "0"
    # One to 500 distinct, well-formed ids and nothing else.
    call(path, {"ids": []}, status=400)
    call(path, {"ids": [str(uuid.uuid4()) for _ in range(501)]}, status=400)
    call(path, {"ids": ids[:1], "all": True}, status=422, raw=True)
    call(path, {"ids": ["not an id"]}, status=422, raw=True)
    call(path, {}, status=422, raw=True)

    # Mixed states: stale, unknown, other project, duplicate and a conflict
    # that happens after the proposal itself was already marked active.
    other = call("projects", {"path": str(root.parent / "bulk-other"), "create": True})["id"]
    foreign = sql(f"INSERT INTO decisions(project_id,author,body,status) VALUES('{other}','local','Elsewhere','proposed') RETURNING id").split()[0]
    parent = sql(f"INSERT INTO decisions(project_id,author,accepted_by,body,status) VALUES('{pid}','local','local','Old ruling','superseded') RETURNING id").split()[0]
    child = sql(f"INSERT INTO decisions(project_id,author,body,status,supersedes) VALUES('{pid}','local','Replacement','proposed','{parent}') RETURNING id").split()[0]
    first, second, third = ids[:3]
    sql(f"UPDATE decisions SET status='superseded' WHERE id='{third}'")
    unknown = str(uuid.uuid4())
    result = call(path, {"ids": [first, second, first, child, third, foreign, unknown]})
    assert result["accepted"] == [first, second]
    assert [s["id"] for s in result["skipped"]] == [child, third, foreign, unknown]
    assert all(s["error"] == "This proposal is no longer pending." or "original decision" in s["error"] for s in result["skipped"])
    status = lambda i: sql(f"SELECT status||'/'||coalesce(accepted_by,'') FROM decisions WHERE id='{i}'")
    assert status(first) == status(second) == "active/local"
    assert status(child) == "proposed/" and status(foreign) == "proposed/" and status(third) == "superseded/"
    sql(f"UPDATE decisions SET status='proposed' WHERE id='{third}'")

    # The rest, in one request, one transaction per decision, one change event.
    rest = [d for d in ids if d not in (first, second)]
    began = time.monotonic()
    result = call(path, {"ids": rest + [first]})
    elapsed = time.monotonic() - began
    assert sorted(result["accepted"]) == sorted(rest) and len(rest) == DECISIONS
    assert [s["id"] for s in result["skipped"]] == [first], result["skipped"]
    assert elapsed < 20, elapsed
    after = call("state?project=" + pid)["decisions"]
    assert {d["status"] for d in after if d["imported"]} == {"active"}
    assert [d["status"] for d in after if not d["imported"]] == ["proposed"]
    features = call(url + "/plan")["features"]
    assert sum(len(f["decisions"]) for f in features) == DECISIONS + 2
    assert not call(base + "report")["receipt"]["can_undo"]
    print(f"✓ Bulk accept: {DECISIONS + 2} imported proposals in one request ({elapsed:.1f}s), per-item skips, admin-only, 500 limit, task lists marked from the ledger", flush=True)
