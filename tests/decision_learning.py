"""Decisions learn when to ask: integration.py --decision-learning.

A lead on the Codex fixture submits decisions (tests/fixture_decisions.py), a
loopback fake of Jev scores them (tests/jev_upstream.py) and the host notes,
asks or keeps a hint. No real key and no real API. Secret shapes are
assembled at run time."""
import http.client
import json
import re
import secrets
import subprocess
import time
import uuid
from pathlib import Path

from github_boundary import github_key
from jev_upstream import Jev
from vault_upstream import closed_origin, route


def check(h, project, fresh):
    key = "ts" + "-" + "test" + secrets.token_hex(12)
    fake = Jev(key)
    route(h.env, closed_origin())
    h.env["SF_VAULT_UPSTREAM_TYPESAFE"] = fake.origin
    h.stop()
    h.launch()
    try:
        exercise(h, project, fake, key)
        assert not fake.problems, fake.problems
        h.stop()
        assert key not in (h.state.parent / "daemon.log").read_text(errors="replace")
        h.launch()
    finally:
        fake.close()


def exercise(h, project, fake, key):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    home = Path(h.env["CODEX_HOME"])
    chat = []

    def submit(message, *args, remote=None, folder=home, new=False):
        """One turn in the same chat: the person's message, and what the lead submits."""
        (folder / "submit.json").write_text(json.dumps(args))
        begun = time.monotonic()
        started = api(url + "/runs", {"kind": "ask", "prompt": message + "\n\nDECIDE_SUBMIT", "request_id": str(uuid.uuid4()),
                                      **({"conversation_id": chat[-1]} if chat and not new and not remote else {})},
                      remote=remote)
        until = time.monotonic() + 60
        while time.monotonic() < until:
            row = next(r for r in api("state?conversation=" + started["conversation_id"], remote=remote)["runs"]
                       if r["id"] == started["id"])
            if row["status"] not in ("queued", "running"):
                break
            time.sleep(.1)
        assert row["status"] == "complete", row
        if not remote:
            chat.append(row["conversation_id"])
        row["answers"] = json.loads(row["answer"].rsplit("\n", 1)[1])
        row["took"] = time.monotonic() - begun
        return row

    def one(message, body, words=None, ok=True, **kw):
        args = {k: kw.pop(k) for k in ("supersedes",) if k in kw}
        row = submit(message, {"body": body, "words": words or message, **args}, **kw)
        (success, text), = row["answers"]
        assert success is ok, text
        return row, text

    def last(columns):
        return sql(f"SELECT concat_ws('|',{columns}) FROM decision_submissions ORDER BY created_at DESC LIMIT 1")

    def number(text):
        return int(re.search(r"Decision #(\d+)", text).group(1))

    def ident(n):
        return sql(f"SELECT decision_id FROM decision_numbers WHERE project_id='{pid}' AND number={n}")

    def act(n, what, data=None, **kw):
        return api(f"decisions/{ident(n)}/{what}", data or {}, **kw)

    def status(n):
        return sql(f"SELECT status FROM decisions WHERE id='{ident(n)}'")

    def waiting():
        return [d["number"] for d in api("check-in").get("decisions", [])]

    # Off until the owner turns it on, and only the owner can.
    assert api("server/decisions") == {"jev": False, "key": "missing"}
    api("server/decisions", {"jev": True}, remote=h.USER, status=403)
    api("server/decisions", remote=h.USER, status=403)
    row, text = one("Let's keep invoices in euros from now on.", "Invoices are in euros\n\nAll customers pay in euros.",
                    "keep invoices in euros")
    first = number(text)
    assert text == (f"Asked about Decision #{first} · Invoices are in euros. It waits for the person's tap on this turn "
                    "and is no project rule until then. If they want other words, submit those with supersedes and this number."), text
    assert last("outcome,unjudged,said_in IS NOT NULL,score") == "asked|off|t", last("outcome,unjudged,said_in IS NOT NULL,score")
    receipt, = row["records"]
    assert receipt["action"] == "asked" and receipt["decision"]["waiting"] and receipt["decision"]["words"] == "keep invoices in euros"
    assert waiting() == [first] and status(first) == "proposed"
    assert api("server/decisions", {"jev": True}) == {"jev": True, "key": "missing"}
    _, text = one("Ship to EU countries only.", "Ship to the EU only")
    assert last("outcome,unjudged") == "asked|no_key" and not fake.seen
    second = number(text)
    assert waiting() == [second, first]
    print("✓ Off by default and owner only; without Jev or its key a submission waits for one tap, also in Check in", flush=True)

    api("vault/entries", {"name": "TypeSafe", "kind": "typesafe", "value": key})
    assert api("server/decisions")["key"] == "present"
    act(first, "accept")
    act(second, "accept")
    assert status(first) == "active" and waiting() == []

    # Everything asks at first, however sure Jev is.
    rules = ["Dates are day first", "Totals round per invoice", "Drafts never send mail", "Tax is shown on its own line",
             "Exports are CSV", "Reports open on the summary", "Refunds need a reason"]
    row = submit("From now on: " + "; ".join(rules) + ".", *({"body": r, "words": r} for r in rules))
    numbers = [number(t) for _, t in row["answers"]]
    assert all(t.startswith("Asked about") for _, t in row["answers"]), row["answers"]
    assert len(fake.seen) == 7 and last("outcome,unjudged,model") == "asked|jev-1.16.0"
    sent = fake.seen[-1]
    assert sent["state"]["submission"] == {"decision": rules[-1], "their_words": rules[-1]}
    assert rules[0] in sent["state"]["chat"]["person_said"]
    assert first in fake.numbers()
    for n in numbers:
        act(n, "accept")
    _, text = one("Weeks start on Monday.", "Weeks start on Monday")
    assert text.startswith("Asked about"), text
    act(number(text), "accept")
    print("✓ Everything asks at first: eight sure ones wait for a tap each", flush=True)

    # With eight accepted it notes the next one by itself.
    before = fake.seen[-1]
    row, text = one("Use the 24 hour clock everywhere.", "Times use the 24 hour clock")
    noted = number(text)
    assert text == f"Noted Decision #{noted} · Times use the 24 hour clock. The person can undo it on this turn.", text
    receipt, = row["records"]
    assert receipt["action"] == "noted" and receipt["decision"]["can_undo"] and status(noted) == "active"
    assert any(e["how_it_ended"] == "the person accepted it unchanged" for e in fake.seen[-1]["state"]["earlier_submissions"]), before
    assert waiting() == []
    tally = api(url + "/decisions/record")
    assert (tally["noted"], tally["submitted"], tally["undone"]) == (1, 11, 0), tally
    # Less sure than anything accepted: it asks.
    fake.sure(lasting=.85, p=.9)
    _, text = one("Perhaps blue buttons, yes, blue.", "Buttons are blue", "blue buttons")
    assert text.startswith("Asked about"), text
    act(number(text), "accept")
    fake.sure()
    print("✓ After eight kept ones it notes the next by itself; one Jev is less sure of still asks", flush=True)

    # A replacement asks where an addition would not.
    fake.sure(relation=f"replaces_{first}")
    _, text = one("Actually, invoices in dollars.", "Invoices are in dollars", "invoices in dollars", supersedes=first)
    dollars = number(text)
    assert text.startswith("Asked about"), text
    assert last("relation,outcome") == "replaces|asked" and status(first) == "active"
    # Jev recognises one the shell did not name.
    _, text = one("No wait, invoices in pounds.", "Invoices are in pounds", "invoices in pounds")
    assert last("relation,outcome") == "replaces|asked", last("relation,outcome")
    pounds = number(text)
    act(pounds, "accept")
    assert status(first) == "superseded" and status(dollars) == "obsolete" and last("ended") == "accepted"
    assert sql(f"SELECT ended FROM decision_submissions WHERE decision_id='{ident(dollars)}'") == "overtaken"
    fake.sure()
    _, text = one("Show the week number.", "Calendars show the week number", "week number")
    assert text.startswith("Noted"), text
    print("✓ Replacing a decision asks where adding one is noted", flush=True)

    # Twelve accepted replacements later it replaces by itself, and Undo puts everything back.
    sql(f"""INSERT INTO decision_submissions(project_id,login,run_id,body,words,said_in,relation,model,lasting,score,answers,outcome,ended,ended_at,ended_by)
        SELECT project_id,login,run_id,'Earlier replacement '||n,words,said_in,relation,model,lasting,score,answers,outcome,ended,now(),ended_by
        FROM decision_submissions, generate_series(1,11) n WHERE decision_id='{ident(pounds)}'""")
    feature = api(url + "/features", {"title": "Billing", "status": "next", "summary": "", "criteria": "", "decisions": [ident(pounds)]})
    links = f"SELECT decision_id FROM feature_decisions WHERE feature_id='{feature['id']}'"
    assert sql(links) == ident(pounds)
    fake.sure(relation=f"replaces_{pounds}")
    _, text = one("Go back to invoices in euros, for good.", "Invoices are in euros again", "invoices in euros")
    euros = number(text)
    assert text == (f"Noted Decision #{euros} · Invoices are in euros again (replaces #{pounds}). "
                    "The person can undo it on this turn."), text
    assert status(pounds) == "superseded" and sql(links) == ident(euros)
    act(euros, "undo")
    assert status(euros) == "obsolete" and status(pounds) == "active" and sql(links) == ident(pounds)
    act(euros, "undo", status=409)
    fake.sure()
    print("✓ Undo restores the decision it replaced and its feature links", flush=True)

    # An undo makes it ask again.
    _, text = one("Bold totals.", "Totals are bold")
    bold = number(text)
    assert text.startswith("Noted"), "an undone replacement leaves additions alone: " + text
    act(bold, "undo")
    row, text = one("Italic notes.", "Notes are italic")
    assert text.startswith("Asked about"), text
    italic = number(text)
    tally = api(url + "/decisions/record")
    assert tally["undone"] == 2 and [d["number"] for d in tally["undone_decisions"]] == [bold, euros], tally
    # Undone is history: on record, in no prompt.
    asked = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "repeat context"}), "complete")["answer"]
    assert "Drafts never send mail" in asked and "Totals are bold" not in asked and "Notes are italic" not in asked
    # The same submission again from the same message is refused.
    act(italic, "dismiss")
    assert status(italic) == "obsolete" and last("ended,ended_by") == "refused|local"
    _, text = one("Go on.", "Notes are italic", "Italic notes", ok=False)
    assert text == "The person already turned this down. Submit it again only if they say it again.", text
    print("✓ An undo makes it ask again; undone ones stay in history and out of every prompt", flush=True)

    # A quote the person never wrote records nothing and sends nothing.
    count, sent = sql("SELECT count(*) FROM decision_submissions"), len(fake.seen)
    _, text = one("What does the export do?", "Export hourly", "export every hour", ok=False)
    assert text == ("Those words are not in the person's messages in this chat. Copy them exactly. "
                    "Your own choice goes in your report, not here."), text
    # Nor do the assistant's own words count.
    said = row["answer"].split("\n")[0][:40]
    _, text = one("Go on.", "The assistant's words", said, ok=False)
    assert "not in the person's messages" in text, text
    assert sql("SELECT count(*) FROM decision_submissions") == count and len(fake.seen) == sent
    # Without a quote it only ever asks.
    row = submit("Sort by name.", {"body": "Lists sort by name"})
    assert row["answers"][0][1].startswith("Asked about") and last("unjudged") == "unquoted" and len(fake.seen) == sent
    act(number(row["answers"][0][1]), "dismiss")
    print("✓ Words the person never wrote are refused; without words it asks; neither reaches Jev", flush=True)

    # A secret near the decision stops the send.
    token = github_key()
    held = "hold" + secrets.token_hex(10)
    api("vault/entries", {"name": "Held", "kind": "custom", "value": held})
    for value in (token, held):
        row, text = one(f"Nightly backups, always. The key is {value}", "Backups run nightly " + value[:3], "Nightly backups, always")
        assert text.startswith("Asked about") and last("unjudged,outcome") == "secret|asked", (text, last("unjudged"))
        act(number(text), "dismiss")
    assert len(fake.seen) == sent
    print("✓ A key in the message or a vault value stops the send, and it waits for a tap", flush=True)

    # Busy, slow or refusing: one tap, and the turn is not held.
    fake.failures = 1
    _, text = one("Archive after a year.", "Archive after a year")
    assert last("unjudged,model") == "jev-1.16.0" and len(fake.seen) == sent + 2, "one retry"
    act(number(text), "accept")
    for how, reason in ((dict(status=429), "limited"), (dict(status=529), "limited"), (dict(delay=30), "timeout"),
                        (dict(status=500), "unavailable")):
        fake.status, fake.delay = how.get("status", 200), how.get("delay", 0)
        row, text = one(f"Keep logs for {reason} {how}.", f"Logs stay {reason} {len(fake.seen)}")
        assert text.startswith("Asked about") and last("unjudged,outcome") == reason + "|asked", (how, last("unjudged"))
        assert row["took"] < 9, (how, row["took"])
        act(number(text), "dismiss")
    fake.delay, fake.status = 0, 401
    _, text = one("Round up.", "Round up")
    assert last("unjudged,outcome") == "rejected|asked" and api("server/decisions")["key"] == "rejected"
    act(number(text), "dismiss")
    fake.status = 200
    print("✓ 429, 529, a slow answer, an error and a refused key all end in one tap within seconds", flush=True)

    # Rewording, filing under a stream, and a decision that is already there.
    _, text = one("Send reminders weekly.", "Reminders go out weekly")
    weekly = number(text)
    _, text = one("Make that every two weeks.", "Reminders go out every two weeks", "every two weeks", supersedes=weekly)
    fortnight = number(text)
    assert text.startswith("Asked about") and status(weekly) == "obsolete"
    assert sql(f"SELECT ended FROM decision_submissions WHERE decision_id='{ident(weekly)}'") == "reworded"
    stream = api(url + "/streams", {"name": "Reminders", "purpose": "Mail to customers", "parent_id": None})
    act(fortnight, "stream", {"stream_id": stream["id"]})
    act(fortnight, "accept")
    assert sql(f"SELECT ended FROM decision_submissions WHERE decision_id='{ident(fortnight)}'") == "moved"
    fake.sure(relation=f"same_as_{fortnight}")
    _, text = one("Yes, reminders every two weeks.", "Remind customers every two weeks", "reminders every two weeks")
    assert text == (f"Already on record as Decision #{fortnight} · Reminders go out every two weeks. Nothing was added. "
                    "If the person changed it, submit the change with supersedes and this number."), text
    fake.sure(stream=f"stream_{stream['number']}")
    _, text = one("Reminders are plain text.", "Reminders are plain text")
    plain = number(text)
    assert sql(f"SELECT stream_id FROM decisions WHERE id='{ident(plain)}'") == stream["id"]
    act(plain, "accept")
    print("✓ New wording replaces the waiting one, Jev files by stream, a repeat adds nothing", flush=True)

    # Unlikely: asks until five were turned down, then a hint; said again, it counts.
    fake.sure(lasting=.12)
    for n in range(5):
        _, text = one(f"Skip chapter {n} today.", f"Chapter {n} is skipped")
        assert text.startswith("Asked about"), text
        act(number(text), "dismiss")
    row, text = one("No logo on this page.", "Pages carry no logo")
    assert text == ("Not noted: it does not look like something lasting the person settled. "
                    "It is kept, so it counts if they say it again."), text
    assert last("outcome,decision_id") == "hint" and not row.get("records") and waiting() == []
    fake.sure(lasting=.2, repeat="hint_1")
    _, text = one("Again: no logo on pages.", "No logo on any page", "no logo on pages")
    assert text.startswith("Asked about"), text
    act(number(text), "accept")
    fake.sure()
    print("✓ Unlikely ones go quiet after five were turned down, and a repeat asks", flush=True)

    # Authority: the shell has no such action, and nothing on this computer acts without the owner's proof.
    row, text = one("Free shipping over fifty.", "Shipping is free over fifty")
    waits = number(text)
    for args in ({"action": "accept_decision", "number": waits}, {"body": "Sneaky", "score": 1, "outcome": "noted"},
                 {"action": "undo_decision", "number": noted}):
        row = submit("Go on.", args)
        assert row["answers"][0][0] is False, row["answers"]
    for n, what in ((waits, "accept"), (waits, "dismiss"), (noted, "undo"), (noted, "stream")):
        conn = http.client.HTTPConnection("127.0.0.1", h.port, timeout=5)
        conn.request("POST", f"/api/decisions/{ident(n)}/{what}", "{}", {"content-type": "application/json"})
        code = conn.getresponse().status
        assert code in (401, 403), (what, code)
        conn.close()
    assert status(waits) == "proposed" and status(noted) == "active"

    # A member's submission proposes, however sure Jev is and whatever was kept before.
    profile = Path(api("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    if h.USER not in [m["login"] for m in api(url + "/members")["members"]]:
        api(url + "/members", {"login": h.USER, "role": "user"})
        invitation, = api("state", remote=h.USER)["invitations"]
        api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    sql(f"""INSERT INTO decision_submissions(project_id,login,run_id,body,words,said_in,relation,model,lasting,score,answers,outcome,ended,ended_at,ended_by)
        SELECT project_id,'{h.USER}',run_id,'Member rule '||n,words,said_in,relation,model,lasting,score,answers,outcome,'accepted',now(),'{h.USER}'
        FROM decision_submissions, generate_series(1,20) n WHERE decision_id='{ident(plain)}'""")
    _, text = one("Call them clients.", "Customers are called clients", remote=h.USER, folder=profile / ".codex")
    theirs = number(text)
    assert text == (f"Proposed Decision #{theirs} · Customers are called clients. It shows on this turn. "
                    "It is not a project rule until an admin accepts it."), text
    assert status(theirs) == "proposed" and not api("check-in", remote=h.USER).get("decisions")
    for n, what in ((theirs, "accept"), (theirs, "dismiss"), (noted, "undo"), (noted, "stream")):
        act(n, what, remote=h.USER, status=404 if what == "accept" else 403)
    # The quote is from a private chat: the admin sees the proposal, not the words.
    seen = next(d for d in api("state?project=" + pid)["decisions"] if d["id"] == ident(theirs))
    assert "words" not in seen["submission"], seen
    print("✓ No shell can accept, undo or score; a member only proposes, and their words stay theirs", flush=True)

    dump = sql("SELECT row_to_json(s)::text FROM decision_submissions s")
    assert not any(v in dump for v in (key, token, held))
    assert not any(v in s["text"] for v in (key, token, held) for s in fake.seen)
    ui(h, project, fake, submit, number, ident)


def ui(h, project, fake, submit, number, ident):
    """The same in the browser, on a calm example."""
    pid = project["id"]
    h.sql(f"UPDATE projects SET name='Invoices' WHERE id='{pid}'")
    submit("Next: two decisions from me. Reports always go out on the first of the month, and every report opens on the summary.",
           {"body": "Reports go out on the first of the month\n\nCustomers plan their payments around it.",
            "words": "Reports always go out on the first of the month"},
           {"body": "Every report starts with the summary", "words": "every report opens on the summary"}, new=True)
    numbers = h.sql("SELECT string_agg(outcome,',' ORDER BY created_at) FROM (SELECT * FROM decision_submissions "
                    "ORDER BY created_at DESC LIMIT 2) s")
    assert numbers == "asked,asked", numbers
    # Eight kept ones again, then one is noted.
    h.sql(f"""INSERT INTO decision_submissions(project_id,login,run_id,body,words,said_in,relation,model,lasting,score,answers,outcome,ended,ended_at,ended_by)
        SELECT project_id,login,run_id,'Kept '||n,words,said_in,relation,model,lasting,score,answers,outcome,'accepted',clock_timestamp(),login
        FROM (SELECT * FROM decision_submissions ORDER BY created_at DESC LIMIT 1) s, generate_series(1,8) n""")
    row = submit("Also, amounts always show two decimals.",
                 {"body": "Amounts show two decimals", "words": "amounts always show two decimals"})
    assert row["answers"][0][1].startswith("Noted"), row["answers"]
    data = dict(project=pid, conversation=row["conversation_id"], noted=number(row["answers"][0][1]))
    subprocess.run(["node", "tests/decision_learning.mjs", str(h.port), json.dumps(data)], check=True, timeout=240)
