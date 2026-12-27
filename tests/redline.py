"""Redlines: integration.py --redline. A picture marked up in the viewer (web/src/redline.ts, tests/redline.mjs),
sent to its chat and attached to a spec; who is given it (src/files.rs) and when it is deleted
(migrations/0144_redlines.sql)."""
import base64
import json
from pathlib import Path
import struct
import subprocess
import time
import urllib.parse
import uuid
import zlib

from attach import digest, png, put

CODEX = {"provider": "codex", "workload": "medium"}
CLAUDE = {"provider": "claude", "workload": "medium", "model": "sonnet"}
DEV = {"provider": "codex", "workload": "big", "model": "standard"}


def install(h):
    import launch_form_ui
    launch_form_ui.install(h)


def screen(width, height):
    """A made-up page: a header, a column, cards and a button, so that marks have something to point at."""
    boxes = [(0, 0, 1, .09, (32, 36, 48)), (.02, .13, .2, .96, (228, 231, 238)), (.24, .13, .98, .2, (228, 231, 238)),
             (.24, .24, .46, .6, (206, 214, 232)), (.49, .24, .71, .6, (206, 214, 232)), (.74, .24, .96, .6, (206, 214, 232)),
             (.24, .66, .96, .96, (236, 238, 243)), (.82, .02, .96, .07, (80, 130, 240))]
    rows = bytearray()
    for y in range(height):
        row = bytearray(b"\xfa\xfa\xfc" * width)
        for x0, y0, x1, y1, color in boxes:
            if y0 * height <= y < y1 * height:
                a, b = int(x0 * width), int(x1 * width)
                row[a * 3:b * 3] = bytes(color) * (b - a)
        rows += b"\0" + row

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(rows))) + chunk(b"IEND", b""))


def exercise(h, project, fresh):
    api, sql, wait = h.request, h.sql, h.wait_for
    pid = project["id"]
    path = "projects/" + pid
    api(path, {**project, "name": "Booking", "mode": "small"})
    store = h.state / "files"

    def feature(title):
        return api(path + "/features", {"title": title, "status": "next", "summary": title, "criteria": "It works."})["id"]

    def spec(title, on):
        return api(path + "/docs", {"title": title, "body": "As drawn.", "kind": "spec", "feature_id": on})["id"]

    def add(name, body, redline=True, remote=None):
        return put(h, f"projects/{pid}/files?name={urllib.parse.quote(name)}" + ("&redline=true" if redline else ""), body, remote)

    def ask(files=(), prompt="Look at this.", status="complete", selection=CODEX, remote=None, **extra):
        turn = api(path + "/runs", {"kind": "ask", "prompt": prompt, "selection": selection,
                                    "files": [f["id"] for f in files], **extra}, remote=remote)
        if not remote:
            return wait(turn, status, timeout=90)
        until = time.monotonic() + 90
        while True:
            found = next(r for r in api("state?conversation=" + turn["conversation_id"], remote=remote)["runs"] if r["id"] == turn["id"])
            if found["status"] not in ("queued", "running"):
                assert found["status"] == status, found
                return found
            assert time.monotonic() < until, found
            time.sleep(.15)

    def shown(**extra):
        return json.loads(ask(prompt=f"SHOW FILES {store}", **extra)["answer"])

    def row(file):
        return sql(f"SELECT (deleted_at IS NOT NULL)::text||' '||coalesce(spec_id::text,'-')||' '||bytes "
                   f"FROM chat_files WHERE id='{file}'").split()

    def shredded(file, seconds=8):
        """The row, its bytes and the file go at once: the file is new, so no hourly sweep would take it."""
        until = time.monotonic() + seconds
        while (store / file).exists() or row(file)[0] != "true" or row(file)[2] != "0":
            assert time.monotonic() < until, (file, row(file), (store / file).exists())
            time.sleep(.2)

    def attached(on, chat=None, name="mark.png"):
        """A redline sent in a chat and attached to a spec."""
        file = add(name, png(color=(9, 9, 9)))
        turn = api(path + "/runs", {"kind": "ask", "prompt": "Long running redline review",
                   "selection": CODEX, "conversation_id": chat, "files": [file["id"]]})
        h.await_input(turn)
        api(f"files/{file['id']}/spec", {"spec_id": on})
        api(f"runs/{turn['id']}/steer", h.update("finish now"))
        wait(turn, "complete")
        return file["id"], turn["conversation_id"]

    booking, waitlist, loose = feature("Booking week view"), feature("Waitlist"), feature("Loose")
    drawn, other, ideas = spec("Week view", booking), spec("Waitlist rules", waitlist), spec("Ideas", loose)

    # ---- In the browser: the owner marks up a picture an agent made, sends it and attaches it to the spec.
    built = wait(api(path + "/runs", {"kind": "build", "prompt": "Fix arithmetic", "selection": CODEX,
                                      "feature_id": booking}), "verified", timeout=90)
    chat = built["conversation_id"]
    proof = next(o for o in built["outputs"] if o["name"] == "proof.png")
    sql(f"UPDATE outputs SET bytes=decode('{base64.b64encode(screen(1366, 850)).decode()}','base64') WHERE id='{proof['id']}'")
    for name, size in (("wide", (2600, 420)), ("tall", (420, 1800)), ("small", (320, 200))):
        sql(f"""INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at) VALUES('{built['id']}','{name}.png','image',
                'image/png',decode('{base64.b64encode(screen(*size)).decode()}','base64'),now()+interval '3 days')""")
    number = sql(f"SELECT n.number FROM document_numbers n WHERE n.document_id='{drawn}'")
    data = {"project": pid, "conversation": chat, "output": proof["id"], "spec": drawn, "number": number}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--redline", json.dumps(data)], check=True)

    mine = json.loads(sql(f"""SELECT jsonb_build_object('id',id,'name',name,'place',place,'redline',redline,'spec',spec_id,'kind',kind)
        FROM chat_files WHERE conversation_id='{chat}' AND redline"""))
    assert (mine["name"], mine["redline"], mine["spec"], mine["kind"]) == ("redline-proof.png", True, drawn, "picture"), mine
    image = api("files/" + mine["id"], raw=True)[1]
    width, height = struct.unpack(">II", image[16:24])
    # The picture's own size, and the comments in a strip below it.
    assert width == 1366 and 900 < height < 1200, (width, height)
    said = sql(f"SELECT prompt FROM runs WHERE conversation_id='{chat}' AND prompt LIKE 'Please look%'")
    assert said.startswith("Please look:\nRedline of proof.png:\n1. Box: Move this up\n"), said
    assert "\n3. Dropdown \"Sort by\"\n" in said and "\nGeneral: ggg" in said, said
    print("✓ Six marks with comments go to the message box as one picture and a short list, and attach to a spec", flush=True)

    # ---- Not every file is a redline, and only a sent one of your own goes to a current spec.
    assert sql(f"SELECT redline FROM chat_files WHERE id='{add('notes.md', b'# Notes')['id']}'") == "f"
    unsent, plain = add("unsent.png", png()), add("plain.png", png(), redline=False)
    ask([plain], "CHECK_IN_QUESTION Keep the drawing?", conversation_id=chat)
    for file in (unsent, plain):
        api(f"files/{file['id']}/spec", {"spec_id": drawn}, status=409)
    api(f"files/{mine['id']}/spec", {"spec_id": str(uuid.uuid4())}, status=409)
    api(f"files/{mine['id']}/spec", {"spec_id": spec("No feature", None)}, status=409)
    api(f"files/{mine['id']}/spec", {"spec_id": drawn}, remote=h.USER, status=404)
    api(path + "/members", {"login": h.USER, "role": "user"})
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    api(f"files/{mine['id']}/spec", {"spec_id": drawn}, remote=h.USER, status=404)

    # ---- Another chat on the feature is given it, a chat on another feature and another person are not.
    got = shown(feature_id=booking)
    name = f"spec-{mine['id'][:8]}-redline-proof.png"
    assert got["files"] == {name: digest(image)} and got["pictures"] == [], got
    got = shown(feature_id=waitlist)
    assert got["files"] == {} and got["listed"] == [], got
    theirs = ask(prompt=f"SHOW FILES {store}", remote=h.USER, feature_id=booking)
    assert not theirs.get("files") and name not in theirs["answer"], theirs["answer"]
    print("✓ Only its owner's work on that spec's feature is given it", flush=True)

    # ---- The planner attaches one as it saves a spec.
    drawing = add("shot.png", png(color=(1, 2, 3)))
    planned = ask([drawing], f"RECORDS_REDLINE feature={sql(f'SELECT number FROM feature_numbers WHERE feature_id={chr(39)}{waitlist}{chr(39)}')} "
                  "name=shot.png", role="PLN")
    assert planned["answer"].endswith("Redline attached."), planned["answer"]
    assert row(drawing["id"])[1] == sql("SELECT id FROM documents WHERE title='Drawn spec'"), row(drawing["id"])
    assert planned["records"][-1]["detail"] == "1 redline attached", planned["records"]

    # ---- Closing the chat deletes what no spec has and keeps what one has.
    loose_file = add("loose.png", png(color=(4, 5, 6)))
    ask([loose_file], conversation_id=chat)
    listed = next(c for c in api("state?conversation=" + chat)["conversations"] if c["id"] == chat)
    assert listed["pictures"] == 2, ("an attached redline is not counted among what closing deletes", listed)
    api(f"conversations/{chat}/close", {})
    assert not (store / loose_file["id"]).exists() and row(loose_file["id"])[0] == "true"
    assert not (store / plain["id"]).exists()
    assert (store / mine["id"]).exists() and row(mine["id"])[0] == "false"
    assert api("files/" + mine["id"], raw=True)[1] == image
    api(f"files/{loose_file['id']}", status=410)
    assert (store / unsent["id"]).exists()
    assert sql(f"SELECT bytes IS NOT NULL FROM outputs WHERE id='{proof['id']}'") == "t"
    print("✓ A manual close keeps the linked redline, the output and an unsent upload", flush=True)

    # A different chat automatically closes after ordinary work settles.
    # A spec-linked redline has a lifetime independent from its chat.
    protected, auto_chat = attached(ideas)
    unlinked = add("unlinked.png", png(color=(10, 20, 30)))
    ask([unlinked], conversation_id=auto_chat)
    shredded(unlinked["id"])
    api(f"files/{unlinked['id']}", status=410)
    auto = api("state?conversation=" + auto_chat)
    assert next(t for t in auto["conversations"] if t["id"] == auto_chat)["closed_at"]
    stale = next(f for r in auto["runs"] for f in r.get("files") or [] if f["id"] == unlinked["id"])
    assert stale["deleted"] and stale["name"] == "unlinked.png"
    assert protected in auto["retained_files"] and (store / protected).exists()
    assert api("files/" + mine["id"], raw=True)[1] == image
    print("✓ An automatic close removes only its own unattached files", flush=True)

    # ---- A sprint started from another chat: every step of it has the picture in its folder.
    log, reviewed = (Path(h.env[home]) / "redline-turns.jsonl" for home in ("CODEX_HOME", "CLAUDE_CONFIG_DIR"))
    log.unlink(missing_ok=True)
    reviewed.unlink(missing_ok=True)
    revision = next(p["plan_revision"] for p in api("state?project=" + pid)["projects"] if p["id"] == pid)
    run = api(path + "/runs", {"kind": "sprint", "feature_id": booking, "selection": DEV, "planner": DEV, "reviewer": CLAUDE,
                               "prompt": "Fix arithmetic VERIFY_MUTE", "request_id": str(uuid.uuid4()),
                               "expected_plan_revision": revision})
    assert run["conversation_id"] != chat
    done = wait(run, "verified", timeout=180)
    assert done["delivery"]["stage"] == "concluded", done["delivery"]
    turns = [json.loads(line) for file in (log, reviewed) if file.exists() for line in file.read_text().splitlines()]
    assert all(turn["files"].get(name) == digest(image) for turn in turns), turns
    assert len(turns) >= 3 and reviewed.exists(), ("PLN, DEV and REV turns", len(turns))

    # ---- The sprint froze its spec: the redline is gone at once, row bytes and file.
    shredded(mine["id"])
    assert row(mine["id"])[1] == drawn
    assert api("files/" + mine["id"], status=410)["error"] == "This redline was deleted."
    tile = next(f for r in api("state?conversation=" + chat)["runs"] for f in r.get("files") or [] if f["id"] == mine["id"])
    assert tile["deleted"] and tile["name"] == "redline-proof.png", tile
    print("✓ A sprint from another chat has it in every step, and it is deleted when its spec freezes", flush=True)

    # ---- Where a conclusion may not be the end of a redline, it stays: a card with two current specs, and a
    # mini-sprint, which agrees one thing on a card that may have more to do.
    pair, mini = feature("Two specs"), feature("Mini")
    kept = [attached(spec("Pair one", pair))[0], attached(spec("Pair two", pair))[0], attached(spec("Small fix", mini))[0]]
    for card, kind in ((pair, "sprint"), (mini, "build")):
        revision = next(p["plan_revision"] for p in api("state?project=" + pid)["projects"] if p["id"] == pid)
        run = api(path + "/runs", {"kind": kind, "feature_id": card, "selection": DEV, "planner": DEV, "reviewer": CLAUDE,
                                   "prompt": "Fix arithmetic VERIFY_MUTE", "request_id": str(uuid.uuid4()),
                                   "expected_plan_revision": revision})
        done = wait(run, "verified", timeout=180)
        assert done["delivery"]["stage"] == "concluded" and done["kind"] == kind, done["delivery"]
        assert sql(f"SELECT count(*) FROM delivery_documents WHERE run_id='{run['id']}'") == "1"
    time.sleep(2)
    for file in kept:
        assert row(file)[0] == "false" and (store / file).exists(), ("kept after a conclusion", file, row(file))
    print("✓ A conclusion keeps them on a card with two specs, and a mini-sprint's does too", flush=True)

    # ---- And when the card ships or retires, or the spec is retired, frozen or deleted.
    shipped, _ = attached(other)
    untouched, _ = attached(ideas)
    card = next(f for f in api(path + "/plan")["features"] if f["id"] == waitlist)
    api(path + "/features", {**card, "status": "shipped"})
    shredded(shipped)
    shredded(drawing["id"])
    assert row(untouched)[0] == "false" and (store / untouched).exists()
    api(f"files/{add('late.png', png())['id']}/spec", {"spec_id": other}, status=409)
    api(path + "/features", {**next(f for f in api(path + "/plan")["features"] if f["id"] == loose), "status": "retired"})
    shredded(untouched)
    for how, change in (("retired", "UPDATE documents SET retired=true"), ("frozen", "UPDATE documents SET frozen=true"),
                        ("deleted", "DELETE FROM documents")):
        card_id = feature("Card " + how)
        document = str(uuid.uuid4())
        sql(f"INSERT INTO documents(id,project_id,feature_id,title,body,kind) VALUES"
            f"('{document}','{pid}','{card_id}','Spec {how}','x','spec')")
        file, _ = attached(document)
        if how == "retired":
            saved = api(f"{path}/docs/{document}")
            api(path + "/docs", {"id": document, "revision": saved["revision"], "title": saved["title"], "body": saved["body"],
                                 "kind": "spec", "feature_id": card_id, "retired": True})
        else:
            sql(f"{change} WHERE id='{document}'")
        shredded(file)
    print("✓ A shipped or retired card and a retired, frozen or deleted spec delete it too", flush=True)
