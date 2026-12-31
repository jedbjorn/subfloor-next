"""Private output retention on integration.py's disposable shared server."""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
import http.client
import json
from pathlib import Path
import time

import before_update


def run(h, url):
    api, sql = h.request, h.sql
    project = url.split("/")[-1]
    other = next(p["id"] for p in api("state")["projects"] if p["id"] != project)
    library = url + "/outputs"
    other_library = f"projects/{other}/outputs"
    empty = {"items": [], "total": 0, "usage": {
        "count": 0, "bytes": 0, "kept_count": 0, "kept_bytes": 0,
        "day_count": 0, "day_bytes": 0, "next_expiry": None}}
    assert api(library) == api(other_library) == empty
    api(other_library, remote=h.USER, status=404)
    for query in ("limit=0", "limit=51", "kind=text", "status=expired", "sort=name"):
        api(library + "?" + query, status=400)
    host = api("outputs/usage")
    assert host == {"bytes": 0, "limit": 10 * 1024**3, "kept_bytes": 0, "kept_limit": 5 * 1024**3}
    # The owner sets both. Smaller ones let this test meet them.
    for bad in ({"files_gb": 0}, {"kept_gb": 11}, {"files_gb": 4}):
        api("server/limits", bad, status=400)
    api("server/limits", {"files_gb": 1}, remote=h.USER, status=403)
    assert api("server/limits", {"files_gb": 2, "kept_gb": 1})["files_gb"] == 2
    host = api("outputs/usage")
    assert (host["limit"], host["kept_limit"]) == (2 * 1024**3, 1024**3)
    api("outputs/usage", remote=h.USER, status=403)

    def build():
        return h.wait_for(api(url + "/runs", {"kind": "build", "prompt": "Fix arithmetic"}), "verified")

    def raw(item):
        return "outputs/" + item["id"]

    def keep(item, **kwargs):
        return api(raw(item) + "/keep", {"keep": True}, **kwargs)

    def release(item, confirm=False, **kwargs):
        return api(raw(item) + "/keep", {"keep": False, "kept_at": item["kept_at"],
                                         "confirm_expired": confirm}, **kwargs)

    run = build()
    rid, cid = run["id"], run["conversation_id"]
    files = {f["kind"]: f for f in run["outputs"]}
    assert set(files) == {"markdown", "image", "deck", "video"}
    bodies = {}
    for kind, item in files.items():
        headers, bodies[kind] = api(raw(item), raw=True)
        assert headers["cache-control"] == "no-store"
        assert len(bodies[kind]) == item["size"] and item["can_keep"]
        assert not item["expired"] and not item["deadline_passed"] and item["kept_at"] is None
        dt = datetime.fromisoformat(item["expires_at"]) - datetime.fromisoformat(run["finished_at"])
        ttl = 72 * 3600 if kind in ("image", "video") else 7 * 24 * 3600
        assert ttl - 30 < dt.total_seconds() <= ttl
    size = sum(map(len, bodies.values()))
    first = api(library + "?sort=size&limit=2")
    rest = api(library + "?sort=size&limit=2&offset=2")
    assert first["total"] == rest["total"] == 4
    assert [i["size"] for i in first["items"] + rest["items"]] == sorted(map(len, bodies.values()), reverse=True)
    assert all(i["run_id"] == rid and i["conversation_id"] == cid and i["run_kind"] == "build"
               and i["work_ref"] == run["work_ref"] and i["feature_ref"] is None
               for i in first["items"] + rest["items"])
    assert first["usage"] == {"count": 4, "bytes": size, "kept_count": 0, "kept_bytes": 0,
                               "day_count": 0, "day_bytes": 0,
                               "next_expiry": min(i["expires_at"] for i in files.values())}
    assert api(library + "?limit=1&offset=4") == {**first, "items": []}
    assert api(library + "?status=kept") == {**first, "items": [], "total": 0}
    assert api(library + "?status=day&kind=deck")["total"] == 0
    assert api(library + "?sort=expires")["items"][0]["expires_at"] == first["usage"]["next_expiry"]
    assert api(library, remote=h.USER) == api(other_library) == empty
    assert api("outputs/usage", remote=h.OWNER) == {**host, "bytes": size}
    assert not (Path(run["worktree"]) / ".subfloor-outputs" / rid).exists()

    # An Ask hands over files too, as many as it has. The project stays as it was.
    asked = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "Hand me the totals as files"}), "complete")
    assert len(asked["outputs"]) == 30 and "Output warning" not in asked["progress"], asked["progress"]
    home = next(p["path"] for p in api("state")["projects"] if p["id"] == project)
    assert not asked["worktree"] and not (Path(home) / ".subfloor-outputs").exists()
    assert not (h.state / "asides" / asked["conversation_id"]).exists()
    sql(f"DELETE FROM outputs WHERE run_id='{asked['id']}'")

    # A turn from before the update still has its folder, which is swept once.
    # A question does not hold files back. What it could not hand over stays
    # for the chat's next turn: a kind the library does not take.
    def ask(prompt, **chat):
        return h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": prompt, **chat}), "complete")

    with before_update.under_way(h):
        asked = ask("Draft the totals and ask me")
    assert asked["asked"] == {"count": 1, "open": 1} and not asked["worktree"], asked
    folder = h.state / "asides" / asked["conversation_id"]
    assert [o["name"] for o in asked["outputs"]] == ["draft.md"], asked["outputs"]
    assert "Not saved: rates.csv (it is not " in asked["progress"] \
        and asked["progress"].endswith("They remain in the chat's output folder"), asked["progress"]
    assert [p.name for p in folder.glob(".subfloor-outputs/*/*")] == ["rates.csv"]
    chat = {"conversation_id": asked["conversation_id"]}
    assert ask("Are the drafts still there?", **chat)["answer"] == "Kept: rates.csv"
    assert not (Path(home) / ".subfloor-outputs").exists()
    sql(f"DELETE FROM outputs WHERE run_id='{asked['id']}'")
    # Its job's long log is where the shortened one says.
    read = ask("Show me a long job log")["answer"]
    assert read.startswith("/tmp/.subfloor-outputs/full/job-") and read.endswith("has 20000 lines, the last is line 20000 of a long log."), read
    print("✓ An Ask without a checkout keeps what it could not hand over, and finds its whole job log", flush=True)

    video = files["video"]
    keep(video, remote=h.USER, status=404)
    keep(video, headers={"Origin": "https://other.invalid"}, status=403)
    api(raw(video) + "/keep", {"keep": False}, status=400)
    api(raw(video) + "/keep", {"keep": True, "confirm_expired": True}, status=400)
    # Retries converge on the first Keep date. A stale release cannot clear a later Keep.
    with ThreadPoolExecutor(4) as pool:
        copies = list(pool.map(keep, [video] * 4))
    held = copies[0]
    assert all(i == held for i in copies) and held["kept_at"]
    assert api("outputs/usage") == {**host, "bytes": size, "kept_bytes": video["size"]}
    # The unread receipt belongs to the chat. Releasing a file neither
    # returns that receipt in the retention response nor marks it read.
    original = video.copy()
    original.pop("result_id")
    assert release(held) == release(held) == original
    assert api("state?conversation=" + cid)["runs"][0]["outputs"] == run["outputs"]
    kept = {kind: keep(item) for kind, item in files.items()}
    release(held, confirm=True, status=409)
    assert api(library + "?status=expiring")["total"] == 0
    assert api(library + "?status=kept&kind=video")["items"][0]["kept_at"] == kept["video"]["kept_at"]
    assert api("outputs/usage") == {**host, "bytes": size, "kept_bytes": size}
    print("✓ Private bounded pages, byte totals, original deadlines and concurrent retries", flush=True)

    # Live drive remains a separate, downloadable proof that can be kept like any file.
    drive_id = sql(f"""WITH proof AS (
       INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at,drive_round)
       SELECT run_id,'drive-1-proof.png',kind,mime,bytes,now()+interval '24 hours',1 FROM outputs
       WHERE id='{files["image"]["id"]}' RETURNING id) SELECT id FROM proof""")
    drive = api(library + "?status=day")["items"][0]
    assert drive["id"] == drive_id and drive["drive_round"] == 1 and drive["can_keep"]
    assert api(raw(drive), raw=True)[1] == bodies["image"]
    release(keep(drive))

    # Both omitted and explicit owner identities must stay out of another member's files.
    member_id = sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES ('{project}','{h.USER}','Personal','DEV') RETURNING id),
            r AS (INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
              SELECT id,'build','Private request','Personal result','running','Local','' FROM c RETURNING id),
            o AS (INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
              SELECT id,'personal.md','markdown','text/plain','member only',now()+interval '1 hour' FROM r
              RETURNING id) SELECT id FROM o""")
    private = {"id": member_id}
    keep(private, remote=h.USER, status=409)
    sql(f"UPDATE runs SET status='complete',finished_at=now() WHERE id=(SELECT run_id FROM outputs WHERE id='{member_id}')")
    private = keep(private, remote=h.USER)
    assert api(library, remote=h.USER)["usage"]["kept_bytes"] == len("member only")
    for login in (None, h.OWNER):
        api(raw(private), remote=login, status=404)
        keep(private, remote=login, status=404)
        release(private, remote=login, status=404)
        api("state?output=" + member_id, remote=login, status=404)
        assert "personal.md" not in json.dumps(api(library, remote=login))
    api(url + "/members", {"login": h.USER, "role": "admin"})
    api("outputs/usage", remote=h.USER, status=403)
    keep(video, remote=h.USER, status=404)
    api(f"projects/{other}/members", {"login": h.USER, "role": "user"})
    invitation = api("state", remote=h.USER)["invitations"][0]
    api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    api(url + "/members", {"login": h.USER, "role": "remove"})
    api(library, remote=h.USER, status=404)
    assert api(other_library, remote=h.USER) == empty
    api(raw(private), remote=h.USER, status=404)
    api("markdown/views", {"output_id": member_id}, remote=h.USER, status=404)
    release(private, remote=h.USER, confirm=True, status=404)
    assert sql(f"SELECT kept_at IS NOT NULL AND bytes IS NOT NULL FROM outputs WHERE id='{member_id}'") == "t"

    # Private fixture restart invokes the same byte sweep as host maintenance.
    sql(f"UPDATE outputs SET expires_at=now() WHERE run_id='{rid}'")
    h.stop()
    h.launch()
    api(raw(drive), status=410)
    assert sql(f"SELECT bytes IS NULL FROM outputs WHERE id='{drive_id}'") == "t"
    assert api(library)["usage"] == {**empty["usage"], "count": 4, "bytes": size,
                                     "kept_count": 4, "kept_bytes": size}
    for kind, item in kept.items():
        headers, data = api(raw(item), remote=h.OWNER, raw=True)
        assert data == bodies[kind]
        if kind == "deck":
            assert "sandbox allow-scripts" in headers["content-security-policy"]
            assert "connect-src 'none'" in headers["content-security-policy"]
        assert keep(item)["kept_at"] == item["kept_at"]
        release(item, status=409)
    headers, part = api(raw(video), raw=True, status=206, headers={"Range": "bytes=3-25"})
    assert part == bodies["video"][3:26] and headers["content-range"] == f"bytes 3-25/{video['size']}"
    api(raw(video), raw=True, status=416, headers={"Range": "bytes=99999999-"})
    api(raw(video), remote=h.USER, status=404, headers={"Range": "bytes=0-4"})
    md = kept["markdown"]
    view = api("markdown/views", {"output_id": md["id"]})
    assert view["text"].encode() == bodies["markdown"]
    expired = release(md, confirm=True)
    assert expired == release(md, confirm=True) and expired["expired"] and expired["size"] == 0
    assert not any((h.state / "markdown-views").glob("view-*.md"))
    api(raw(md), status=410)
    api("markdown/views", {"output_id": md["id"]}, status=410)
    keep(md, status=410)
    linked = api("state?output=" + md["id"], remote=h.OWNER)["runs"][0]
    assert linked["answer"] == run["answer"] and linked["diff"] == run["diff"]
    assert {i["id"] for i in linked["outputs"] if i["expired"]} == {drive_id, md["id"]}
    assert all(i["deadline_passed"] for i in linked["outputs"])
    assert Path(run["worktree"], "calculator.py").is_file()
    print("✓ Live drive refusal, project revocation, expired releases, restart, converter, ranges and sandbox", flush=True)

    # Both decisions must use the clock after acquiring the row. The deadline
    # moves into the past while the request waits for the fixture transaction.
    def insert(name, lifetime):
        ident = sql(f"""WITH o AS (INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
            VALUES ('{rid}','{name}.webm','video','video/webm','12345678',now()+interval '{lifetime}')
            RETURNING id) SELECT id FROM o""")
        return {"id": ident}

    earlier = insert("day", "23 hours 59 minutes")
    later = insert("later", "24 hours 1 minute")
    assert [i["id"] for i in api(library + "?status=day")["items"]] == [earlier["id"]]
    assert [i["id"] for i in api(library + "?sort=expires")["items"]][:2] == [earlier["id"], later["id"]]
    later = keep(later)
    with ThreadPoolExecutor(3) as pool:
        lock = pool.submit(sql, f"""BEGIN;
            UPDATE outputs SET expires_at=clock_timestamp()+interval '600 milliseconds'
              WHERE id IN ('{earlier["id"]}','{later["id"]}');
            SELECT pg_sleep(1) /* output boundary */; COMMIT""")
        while not lock.done():
            if sql("SELECT 1 FROM pg_stat_activity WHERE wait_event='PgSleep' AND query LIKE '%output boundary%'"):
                break
            time.sleep(.02)
        assert not lock.done()
        a = pool.submit(keep, earlier, status=410)
        b = pool.submit(release, later, status=409)
        lock.result()
        a.result()
        b.result()
    assert api(raw(later), raw=True)[1] == b"12345678"
    release(later, confirm=True)
    api(raw(earlier), status=410)
    assert api(library + "?status=expiring")["total"] == 0
    # Reclaim the last eight expired bytes before the exact quota checks.
    # Otherwise a periodic sweep during the fill can change the total.
    h.stop()
    h.launch()

    # PostgreSQL compresses the repeated test data. Exercise the actual logical
    # limits without writing a gigabyte of distinct files to the shared disk.
    def fill(count, total, kept):
        chunk = 32 * 1024**2
        assert (count - 1) * chunk < total <= count * chunk
        sql(f"""INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at,kept_at)
            SELECT '{rid}','fixture-{count}-{kept}-'||n||'.webm','video','video/webm',
                convert_to(repeat('x',least({chunk},{total}-(n-1)*{chunk})),'utf8'),
                now()+interval '24 hours',{'now()' if kept else 'NULL'}
            FROM generate_series(1,{count}) n""")

    choices = (insert("last-a", "2 hours"), insert("last-b", "2 hours"))
    before = api("outputs/usage")
    fill(32, host["kept_limit"] - before["kept_bytes"] - 8, True)

    def compete(item):
        conn = http.client.HTTPConnection("127.0.0.1", h.port, timeout=5)
        conn.request("POST", "/api/" + raw(item) + "/keep", '{"keep":true}',
                     {"content-type": "application/json", **h.owner_headers()})
        response = conn.getresponse()
        payload = json.loads(response.read())
        conn.close()
        if response.status == 409:
            assert "limit for kept files" in payload["error"]
        return response.status

    with ThreadPoolExecutor(2) as pool:
        assert sorted(pool.map(compete, choices)) == [200, 409]
    assert api("outputs/usage")["kept_bytes"] == host["kept_limit"]
    assert sql(f"""SELECT count(kept_at),sum(octet_length(bytes)) FROM outputs
        WHERE id IN ('{choices[0]["id"]}','{choices[1]["id"]}')""") == "1|16"
    # Keeping up to the ceiling still leaves room for routine publishing.
    assert len(build()["outputs"]) == 4
    fill(32, host["limit"] - api("outputs/usage")["bytes"], False)
    assert api("outputs/usage")["bytes"] == host["limit"]
    full = build()
    assert not full["outputs"] and full["answer"].count("is not published: the server has no room for its ") == 4, full
    assert api("outputs/usage")["bytes"] == host["limit"]
    print("✓ Contended deadline and Keep quota, room for routine proof, and safe refusal at the owner's limit", flush=True)
