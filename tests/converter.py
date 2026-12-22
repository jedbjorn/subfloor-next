"""Private host-side Markdown handoffs. Uses integration.py's disposable state only."""
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import stat
import time
import uuid


def check(host, project, other):
    call, sql, member = host.request, host.sql, host.USER
    pid, second = project["id"], other["id"]
    folder = host.state / "markdown-views"
    views = "markdown/views"
    assert folder.is_dir() and not folder.is_symlink()
    assert stat.S_IMODE(folder.stat().st_mode) == 0o700
    assert not any(folder.iterdir())

    def preferences(login=None, project=pid):
        return call("state?project=" + project, remote=login)["preferences"]

    defaults = {"profile": "Default", "style": "Dark", "theme": "Dark",
                "converter_profile": "doc", "converter_style": "dossier"}
    assert preferences() == preferences(member) == defaults
    for theme in ("editorial bauhaus terminal atelier dossier risograph almanac neongrid manuscript "
                  "expose drafting canopy sorbet riviera").split():
        call("preferences", {"converter_style": theme})
        assert preferences()["converter_style"] == theme
    chosen = {"converter_profile": "deck", "converter_style": "bauhaus"}
    # Markdown always opens in MD Converter. An older client still sends the
    # retired choice: accepted, ignored and never returned.
    call("preferences", {**chosen, "converter_direct": True})
    assert "converter_direct" not in preferences()
    # An older client still sends history_kib; it is ignored without an error.
    legacy = {"profile": "Reading", "style": "Sepia", "theme": "Light"}
    call("preferences", {**legacy, "history_kib": 64})
    call("preferences", {"profile": "Reading", "style": "Sepia"})
    call("preferences", {"converter_style": "riviera"}, remote=member)
    assert preferences(member) == {**defaults, "converter_style": "riviera"}
    # Legacy preview columns had no database constraint. Keep a stored
    # selection visible until the owner explicitly repairs it.
    sql(f"UPDATE operators SET profile='Unknown reader' WHERE login='{member}'")
    call("preferences", {"converter_profile": "doc"}, remote=member)
    assert preferences(member)["profile"] == "Unknown reader"
    call("preferences", preferences(member), remote=member, status=400)
    call("preferences", {"profile": "Default"}, remote=member)
    for key in ["profile", "style", "converter_profile", "converter_style", "theme"]:
        call("preferences", {"converter_direct": False, key: "../other"}, status=400)
    call("preferences", {"converter_direct": "true"})
    assert preferences() == preferences(host.OWNER, second) == {**legacy, **chosen}

    def doc(project, text, kind="doc"):
        doc_id = call(f"projects/{project}/docs", {"title": "Notes", "body": text, "kind": kind})["id"]
        return {"document_id": doc_id, "revision": 1}

    def output(owner, data, kind="markdown"):
        oid = sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES ('{pid}','{owner}','Converter check','DEV') RETURNING id),
            r AS (INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
              SELECT id,'ask','Create notes','Notes','complete','Local','' FROM c RETURNING id),
            o AS (INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
              SELECT id,'notes.md','{kind}','text/plain',{data},now()+interval '1 hour' FROM r
              RETURNING id) SELECT id FROM o""")
        return {"output_id": str(uuid.UUID(oid))}

    body = "# Design review\r\n\r\nOne café ☕\n\n```rust\nlet n = 1;\n```\n"
    first = doc(pid, body)
    other_doc = doc(second, "## Frozen spec", "spec")
    sql(f"UPDATE documents SET frozen=true WHERE id='{other_doc['document_id']}'")
    mine = output("local", "'owner only'::bytea")
    theirs = output(member, "'member only'::bytea")

    def files():
        return list(folder.glob("view-*.md"))

    def verify(*expected):
        paths = files()
        assert len(paths) == len(expected), (paths, len(expected))
        assert all(not path.is_symlink() and stat.S_IMODE(path.stat().st_mode) == 0o600 for path in paths)
        assert Counter(p.read_bytes() for p in paths) == Counter(text.encode() for text in expected)
        assert not any(Path(project["path"]).glob("**/view-*.md"))

    def open_view(payload, text, remote=None):
        headers, raw = call(views, payload, remote=remote, raw=True)
        assert headers["cache-control"] == "no-store"
        response = json.loads(raw)
        assert set(response) == {"id", "text"} and response["text"] == text
        ident = str(uuid.UUID(response["id"]))
        assert all(ident not in path.name for path in files())
        return f"{views}/{ident}/close"

    def close(path, remote=None):
        assert call(path, {}, remote=remote) == {"ok": True}

    # Simultaneous reads of the same revision own different files and IDs.
    with ThreadPoolExecutor(3) as pool:
        a, b, c = pool.map(lambda args: open_view(*args), [
            (first, body), (first, body), (other_doc, "## Frozen spec")])
    assert len({a, b, c}) == 3
    verify(body, body, "## Frozen spec")
    call(a, {}, remote=member, status=404)
    call(a, {"path": "../remove"}, status=400)
    call(a + "?path=x", {}, status=400)
    verify(body, body, "## Frozen spec")
    close(b)
    call(b, {}, status=404)
    verify(body, "## Frozen spec")
    close(a)
    close(c)
    verify()
    assert call(f"projects/{pid}/docs/" + first["document_id"])["body"] == body

    # An invitation, an ID or a caller-provided path is never a grant.
    for payload in [{}, {"path": "../notes.md"}, {**first, "path": str(host.state)},
                    {**mine, "url": "file:///etc/passwd"}, {**mine, **first},
                    {"document_id": first["document_id"]}, {**mine, "revision": None},
                    {"output_id": "../notes.md"}, {**first, "revision": "1"}, {**first, "revision": 0}]:
        call(views, payload, status=400)
    call(views + "?path=x", first, status=400)
    call(views, first, headers={"Origin": "https://other.invalid"}, status=403)
    call(views, other_doc, remote=member, status=404)
    call(views, {**first, "revision": 2}, status=409)
    call(views, {"document_id": str(uuid.uuid4()), "revision": 1}, status=404)
    call(views, {"output_id": str(uuid.uuid4())}, status=404)
    call(views, mine, remote=member, status=404)
    call(views, theirs, status=404)
    for data, kind, status in [
        ("NULL", "markdown", 410), ("''::bytea", "markdown", 400),
        ("decode('ff','hex')", "markdown", 400), ("decode('0061','hex')", "markdown", 400),
        ("repeat('x',1048577)::bytea", "markdown", 413), ("'deck'::bytea", "deck", 400),
        ("'image'::bytea", "image", 400), ("'video'::bytea", "video", 400),
    ]:
        call(views, output("local", data, kind), status=status)
    verify()
    large = "é" * 524288
    big = open_view(output("local", "repeat('é',524288)::bytea"), large)
    verify(large)
    close(big)
    print("✓ Private simultaneous Markdown handoffs, source checks and per-user profile compatibility", flush=True)

    # A replaced storage directory must neither receive the file nor have
    # its contents or permissions changed, even on repeated failed opens.
    outside = host.state.parent / "unrelated"
    outside.mkdir(mode=0o700)
    folder.rmdir()
    folder.symlink_to(outside, target_is_directory=True)
    for _ in range(9):
        error = call(views, first, status=500)
        assert str(host.state) not in str(error)
    assert not any(outside.iterdir())
    folder.unlink()
    folder.mkdir(mode=0o755)
    folder.chmod(0o755)
    call(views, first, status=500)
    assert stat.S_IMODE(folder.stat().st_mode) == 0o755
    folder.chmod(0o700)
    opened = [open_view(first, body) for _ in range(8)]
    call(views, first, status=429)
    verify(*([body] * 8))
    remote = open_view(theirs, "member only", member)
    close(remote, member)
    for path in opened:
        close(path)
    verify()

    # Revocation must clean only that project for that user. The other
    # membership keeps the proxy session otherwise authorized.
    call(f"projects/{second}/members", {"login": member, "role": "user"})
    call(views, other_doc, remote=member, status=404)
    invitation = call("state", remote=member)["invitations"][0]
    call("invitations/" + invitation["id"], {"action": "join"}, remote=member)
    kept = open_view(other_doc, "## Frozen spec", member)
    private = open_view(theirs, "member only", member)
    open_view(first, body, member)
    owner = open_view(mine, "owner only")
    verify("## Frozen spec", "member only", body, "owner only")
    call(f"projects/{pid}/members", {"login": member, "role": "remove"})
    verify("## Frozen spec", "owner only")
    call(private, {}, remote=member, status=404)
    call(views, first, remote=member, status=404)
    call(views, theirs, remote=member, status=404)

    # An abandoned view of an expired output or stale revision is collected
    # by normal maintenance, without a second viewer API call.
    old = open_view(first, body)
    verify("## Frozen spec", "owner only", body)
    call(f"projects/{pid}/docs", {"id": first["document_id"], "revision": 1,
                                  "title": "Updated", "kind": "doc", "body": "New revision"})
    sql(f"UPDATE outputs SET expires_at=now()-interval '1 second' WHERE id='{mine['output_id']}'")
    call(views, mine, status=410)
    call(views, first, status=409)
    deadline = time.monotonic() + 22
    while len(files()) > 1 and time.monotonic() < deadline:
        time.sleep(.15)
    verify("## Frozen spec")
    call(owner, {}, status=404)
    call(old, {}, status=404)
    close(kept, member)
    verify()
    print("✓ Failed opens, bounded storage, membership revocation, expired outputs and stale revisions", flush=True)

    # Simulate a crash rather than relying on graceful shutdown cleanup.
    current = {**first, "revision": 2}
    lost = open_view(current, "New revision")
    verify("New revision")
    host.daemon.kill()
    host.daemon.wait(timeout=10)
    verify("New revision")
    unrelated = folder / "notes.md"
    unrelated.write_text("export")
    unrelated.chmod(0o600)
    link = folder / f"view-{uuid.uuid4()}.md"
    link.symlink_to(unrelated)
    host.launch()
    assert set(folder.iterdir()) == {unrelated, link}
    assert link.is_symlink() and unrelated.read_text() == "export"
    link.unlink()
    call(lost, {}, status=404)
    assert preferences() == preferences(project=second) == {**legacy, **chosen}
    assert preferences(member)["converter_style"] == "riviera"
    open_view(current, "New revision")
    open_view(other_doc, "## Frozen spec")
    verify("New revision", "## Frozen spec")
    host.stop()
    verify()
    assert unrelated.read_text() == "export"
    print("✓ Crash and shutdown cleanup, unrelated files preserved, cross-project preferences after restart", flush=True)
