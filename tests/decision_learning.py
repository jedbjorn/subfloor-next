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


def check(h, project, fresh, *, review=False):
    key = "ts" + "-" + "test" + secrets.token_hex(12)
    fake = Jev(key)
    route(h.env, closed_origin())
    h.env["SF_VAULT_UPSTREAM_TYPESAFE"] = fake.origin
    h.stop()
    h.launch()
    try:
        submit = submitter(h, project["id"])
        if review:
            import decision_review
            decision_review.exercise(h, project, fresh, fake, key, submit)
        else:
            exercise(h, project, fake, key, submit)
        assert not fake.problems, fake.problems
        h.stop()
        assert key not in (h.state.parent / "daemon.log").read_text(errors="replace")
        h.launch()
    finally:
        fake.close()


def submitter(h, pid):
    api = h.request
    url = f"projects/{pid}"
    home = Path(h.env["CODEX_HOME"])
    chat = []

    def submit(message, *args, remote=None, folder=home, new=False, **request):
        """One turn in the same chat: the person's message, and what the lead submits."""
        (folder / "submit.json").write_text(json.dumps(args))
        begun = time.monotonic()
        started = api(url + "/runs", {"kind": "ask", "prompt": message + "\n\nDECIDE_SUBMIT", "request_id": str(uuid.uuid4()),
                                      **({"conversation_id": chat[-1]} if chat and not new and not remote else {}), **request},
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

    return submit


def exercise(h, project, fake, key, submit):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"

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
    page = {"at": "TypeSafe", "url": "https://console.typesafe.ai/keys"}
    assert api("server/decisions") == {"jev": False, "key": "missing", "key_page": page}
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
    assert api("server/decisions", {"jev": True}) == {"jev": True, "key": "missing", "key_page": page}
    # A role's offer that repeats the person's line leaves it theirs in this chat.
    sql(f"INSERT INTO handoff_offers(run_id,role,what) VALUES('{row['id']}','PLN','Ship to EU countries only.')")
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
    fake.sure(replaces=[first])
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
    fake.sure(replaces=[pounds])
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
    act(fortnight, "filing", {"stream_id": stream["id"]})
    act(fortnight, "accept")
    assert sql(f"SELECT ended FROM decision_submissions WHERE decision_id='{ident(fortnight)}'") == "moved"
    fake.sure(same=fortnight)
    _, text = one("Yes, reminders every two weeks.", "Remind customers every two weeks", "reminders every two weeks")
    assert text == (f"Already on record as Decision #{fortnight} · Reminders go out every two weeks. Nothing was added. "
                    "If the person changed it, submit the change with supersedes and this number."), text
    fake.sure(stream=f"stream_{stream['number']}")
    _, text = one("Reminders are plain text.", "Reminders are plain text")
    plain = number(text)
    assert sql(f"SELECT stream_id FROM decisions WHERE id='{ident(plain)}'") == stream["id"]
    act(plain, "accept")
    print("✓ New wording replaces the waiting one, Jev files by stream, a repeat adds nothing", flush=True)
    fake.sure()
    filing(h, pid, fake, submit, one, act, ident, last, number)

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
    fake.sure(lasting=.15, repeat="hint_1")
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
    for n, what in ((waits, "accept"), (waits, "dismiss"), (noted, "undo"), (noted, "filing")):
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
    # It is filed all the same, and none of that happens before an admin accepts it.
    api(url + "/features", {"title": "Customer list", "status": "next", "summary": "", "criteria": ""})
    clients = max(f["number"] for f in api(url + "/plan")["features"])
    act(plain, "filing", {"later": True})
    fake.sure(features=[clients], replaces=[plain], later=.9)
    _, text = one("Call them clients.", "Customers are called clients", remote=h.USER, folder=profile / ".codex")
    theirs = number(text)
    assert text == (f"Proposed Decision #{theirs} · Customers are called clients. It shows on this turn. "
                    "It is not a project rule until an admin accepts it. It is for later: do not build it now."), text
    assert status(theirs) == "proposed" and not api("check-in", remote=h.USER).get("decisions")
    for n, what in ((theirs, "accept"), (theirs, "dismiss"), (noted, "undo"), (noted, "filing"), (theirs, "filing")):
        act(n, what, remote=h.USER, status=404 if what == "accept" else 403)
    # The quote is from a private chat: the admin sees the proposal, not the words.
    seen = next(d for d in api("state?project=" + pid)["decisions"] if d["id"] == ident(theirs))
    assert "words" not in seen["submission"], seen
    assert [d["number"] for d in seen["replaces"]] == [plain], seen
    assert [f["number"] for f in seen["features"]] == [clients] and seen["later"], seen
    member = f"SELECT count(*) FROM feature_decisions WHERE decision_id='{ident(theirs)}'"
    assert status(plain) == "active" and sql(member) == "0"
    act(theirs, "accept")
    assert status(plain) == "superseded" and sql(member) == "1"
    fake.sure()
    print("✓ No shell can accept, undo or score; a member only proposes, and their words stay theirs", flush=True)

    dump = sql("SELECT row_to_json(s)::text FROM decision_submissions s")
    assert not any(v in dump for v in (key, token, held))
    assert not any(v in s["text"] for v in (key, token, held) for s in fake.seen)
    ui(h, project, fake, submit, number, ident)


def filing(h, pid, fake, submit, one, act, ident, last, number):
    """Jev files a submission: features, every decision it replaces, and later."""
    api, sql = h.request, h.sql
    url = f"projects/{pid}"

    def rule(body):
        return api(url + "/decisions", {"body": body})["number"]

    def feature(title, summary="", status="next", decisions=()):
        return api(url + "/features", {"title": title, "status": status, "summary": summary, "criteria": "",
                                       "decisions": [ident(n) for n in decisions]})

    def card(n):
        return next(d for d in api("state?project=" + pid)["decisions"] if d["number"] == n)

    def linked():
        """Every link on the plan: decision number to feature numbers."""
        rows = sql(f"""SELECT dn.number||' '||fn.number FROM feature_decisions l JOIN decision_numbers dn ON dn.decision_id=l.decision_id
                       JOIN feature_numbers fn ON fn.feature_id=l.feature_id WHERE dn.project_id='{pid}' ORDER BY 1""")
        found = {}
        for row in rows.splitlines():
            d, f = map(int, row.split())
            found.setdefault(d, set()).add(f)
        return found

    def revisions():
        return {f["number"]: f["revision"] for f in api(url + "/plan")["features"]}

    def plan():
        return int(sql(f"SELECT plan_revision FROM projects WHERE id='{pid}'"))

    def status(*numbers):
        return [sql(f"SELECT status FROM decisions WHERE id='{ident(n)}'") for n in numbers]

    def numbers(refs):
        return [r["number"] for r in refs]

    def ended(n):
        return sql(f"SELECT coalesce(ended,'')||'|'||refiled FROM decision_submissions WHERE decision_id='{ident(n)}'")

    def earn(score_of):
        """Twelve kept replacements as sure as this one."""
        sql(f"""INSERT INTO decision_submissions(project_id,login,run_id,body,words,said_in,relation,model,lasting,score,answers,outcome,ended,ended_at,ended_by)
            SELECT project_id,login,run_id,'Kept replacement '||n,words,said_in,'replaces',model,lasting,score,answers,outcome,'accepted',clock_timestamp(),login
            FROM decision_submissions, generate_series(1,12) n WHERE decision_id='{ident(score_of)}'""")

    csv, zipped, cloud = rule("Backups are CSV files"), rule("Backups are zipped"), rule("Backups go to the cloud")
    backup = feature("Backup files", "Write a backup every night", decisions=[csv])
    restore = feature("Restore", "Bring a backup back", decisions=[zipped, cloud])
    feature("Old backups", "Backups of the past", status="retired")
    for n in range(12):
        feature(f"Filler {n}")
    mail, other = feature("Mail"), feature("Unrelated chart")
    b, r, m, o = (f["number"] for f in (backup, restore, mail, other))

    # Several features and several replaced. It waits, and the plan is untouched.
    links, before, seen = linked(), revisions(), plan()
    fake.sure(replaces=[csv, zipped], features=[b, m])
    row = submit("From now on backups are plain JSON.", {"body": "Backups are plain JSON", "words": "backups are plain JSON"},
                 new=True, feature_id=other["id"])
    json_ = number(row["answers"][0][1])
    offered = fake.seen[-1]["state"]["features"]
    # The chat's own feature first, then the closest by text; a retired one is not offered.
    assert offered[0]["id"] == f"feature_{o}" and offered[0]["this_chat_works_on_it"], offered
    assert {offered[1]["id"], offered[2]["id"]} == {f"feature_{b}", f"feature_{r}"} and len(offered) == 12, offered
    assert not any(f["title"] == "Old backups" or f.get("this_chat_works_on_it") for f in offered[1:]), offered
    item = row["records"][0]["decision"]
    assert item["waiting"] and numbers(item["replaces"]) == [csv, zipped] and numbers(item["features"]) == [b, r, m], item
    assert (linked(), revisions(), plan()) == (links, before, seen)
    asked = api("check-in")["decisions"][0]["decision"]
    assert numbers(asked["replaces"]) == [csv, zipped] and numbers(asked["features"]) == [b, r, m] and "later" not in asked
    # Another proposal for one of them is set aside with it.
    fake.sure(replaces=[zipped])
    _, text = one("Or tar files.", "Backups are tar files", "tar files")
    tar = number(text)
    act(json_, "accept")
    assert status(csv, zipped, cloud, json_, tar) == ["superseded", "superseded", "active", "active", "obsolete"]
    assert linked() == {**{d: f for d, f in links.items() if d not in (csv, zipped)}, json_: {b, r, m}}, linked()
    assert (ended(json_), ended(tar)) == ("accepted|false", "overtaken|false")
    now = revisions()
    assert {n for n in now if now[n] != before[n]} == {b, r, m} and all(now[n] == before[n] + 1 for n in (b, r, m))
    assert plan() == seen + 1 and numbers(card(json_)["replaces"]) == [csv, zipped]
    print("✓ Jev links several features and retires several decisions; nothing moves until the tap", flush=True)

    # Eleven do not earn it, and several need what one replacement needs. Then it is noted, and Undo restores all of it.
    fake.sure(replaces=[json_, cloud], features=[o])
    _, text = one("Backups are Parquet on our own disk.", "Backups are Parquet on our own disk")
    parquet = number(text)
    assert text.startswith("Asked about"), text
    act(parquet, "dismiss")
    earn(parquet)
    fake.sure(replaces=[cloud])
    _, text = one("Hm, backups on two disks.", "Backups go to two disks", "backups on two disks")
    waiting = number(text) if text.startswith("Asked") else act(number(text), "undo")["number"]
    assert status(waiting) == ["obsolete"], "a sure single one is noted too"
    earn(parquet)
    sql(f"""UPDATE decisions SET status='proposed' WHERE id='{ident(waiting)}'""")
    sql(f"""UPDATE decision_submissions SET outcome='asked',ended=NULL,ended_at=NULL,ended_by=NULL WHERE decision_id='{ident(waiting)}'""")
    links, before, seen = linked(), revisions(), plan()
    fake.sure(replaces=[json_, cloud], features=[o])
    row, text = one("Backups are Parquet, on one local disk.", "Backups are Parquet on one local disk", "Backups are Parquet")
    noted = number(text)
    assert text == (f"Noted Decision #{noted} · Backups are Parquet on one local disk (replaces #{cloud}, #{json_}). "
                    "The person can undo it on this turn."), text
    assert status(json_, cloud, waiting, noted) == ["superseded", "superseded", "obsolete", "active"]
    assert linked() == {**{d: f for d, f in links.items() if d not in (json_, cloud)}, noted: {b, r, m, o}}, linked()
    item = row["records"][0]["decision"]
    assert item["can_undo"] and numbers(item["replaces"]) == [cloud, json_] and numbers(item["features"]) == [b, r, m, o], item
    # Changing its links or its later mark keeps it: a correction to the filing.
    act(noted, "filing", {"later": True, "features": [mail["id"], other["id"]]})
    assert ended(noted) == "moved|true" and linked()[noted] == {m, o} and card(noted)["later"]
    act(noted, "undo")
    assert status(json_, cloud, waiting, noted) == ["active", "active", "proposed", "obsolete"]
    assert linked() == links and ended(waiting) == "|false" and ended(noted) == "undone|true", linked()
    assert plan() > seen and all(revisions()[n] > before[n] for n in (b, r, m, o)) and not card(cloud)["later"]
    act(waiting, "dismiss")
    # One noted by the version before, which kept only the features of the one it replaced.
    earn(parquet)
    fake.sure(replaces=[json_])
    _, text = one("Backups are XML.", "Backups are XML")
    xml = number(text)
    sql(f"""UPDATE decision_submissions SET undo=jsonb_build_object('proposals','[]'::jsonb,'features',
            jsonb_build_array('{backup["id"]}','{restore["id"]}','{mail["id"]}')) WHERE decision_id='{ident(xml)}'""")
    act(xml, "undo")
    assert status(json_, xml) == ["active", "obsolete"] and linked() == links, linked()
    print("✓ Several replaced need a replacement's record; Undo restores each one, its links and the proposals set aside", flush=True)

    # Later: on the card, in every prompt and lookup, first where its feature is planned, and one switch.
    stream = api(url + "/streams", {"name": "Sync", "purpose": "Between devices", "parent_id": None})
    fake.sure(later=.9, features=[r], stream=f"stream_{stream['number']}")
    row, text = one("Restoring from a phone is for the next version.", "Backups can be restored from a phone",
                    "Restoring from a phone is for the next version")
    phone = number(text)
    assert text.startswith("Asked about") and text.endswith(" It is for later: do not build it now."), text
    assert row["records"][0]["decision"]["later"] and card(phone)["later"] and card(phone)["status"] == "proposed"
    act(phone, "accept")
    assert ended(phone) == "accepted|false"
    # The project has two members, so each rule says who decided and when.
    day = sql(f"SELECT to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD') FROM decisions WHERE id='{ident(phone)}'")
    mark = f"- Decision #{phone} · Backups can be restored from a phone · {h.OWNER.split('@')[0]} {day}"
    later = " · Later: plan for it, do not build it now"

    def told(**request):
        return h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "repeat context", **request}), "complete")
    sql(f"UPDATE projects SET mode='small' WHERE id='{pid}'")
    run = told(role="PLN", feature_id=restore["id"])
    rules_ = [line for line in run["answer"].splitlines() if line.startswith("- Decision #")]
    assert mark + later in rules_[:3], rules_
    assert mark + later in told()["answer"]
    fake.sure()
    row = submit("Look it up.", {"kind": "decision", "status": "later"}, {"kind": "decision", "number": phone},
                 {"kind": "feature", "number": r}, {"kind": "stream", "number": stream["number"]})
    texts = [t for ok, t in row["answers"] if ok]
    assert len(texts) == 4 and "for later, not to build now" in texts[0] and "Backups are plain JSON" not in texts[0], texts
    assert "for later: plan for it, do not build it now" in texts[1], texts[1]
    assert all("Backups can be restored from a phone (for later)" in t for t in texts[2:]), texts
    refs = next(f for f in api(url + "/plan")["features"] if f["number"] == r)["decision_refs"]
    assert [d["number"] for d in refs if d.get("later")] == [phone], refs
    # Switched off, a chat that read the mark starts afresh and reads it without.
    again = dict(role="PLN", conversation_id=run["conversation_id"])
    assert told(**again)["context_stats"]["resumed"]
    act(phone, "filing", {"later": False})
    assert ended(phone) == "moved|true" and card(phone)["stream_id"] == stream["id"] and linked()[phone] == {r}
    fresh = told(**again)
    assert not fresh["context_stats"]["resumed"] and mark in fresh["answer"].splitlines(), fresh["answer"]
    act(phone, "filing", {"later": True})
    assert mark + later in told(**again)["answer"]
    sql(f"UPDATE projects SET mode='solo' WHERE id='{pid}'")
    # A newer decision settles it, and it is replaced like any other.
    fake.sure(replaces=[phone])
    _, text = one("Let's do the phone restore now.", "Restoring from a phone is part of this version", "do the phone restore now")
    known = next(d for d in fake.seen[-1]["state"]["decisions_on_record"] if d["id"] == f"decision_{phone}")
    assert known["status"] == "put off for later" and "do not build" not in text
    if text.startswith("Asked"):
        act(number(text), "accept")
    settled = number(text)
    assert status(phone, settled) == ["superseded", "active"] and linked()[settled] == {r} and not card(settled)["later"]
    print("✓ Later shows to agents and planners, is switched off and on, and a newer decision settles it", flush=True)

    # The person changes what a waiting one would do. A carried link comes off too, and other words keep the filing.
    fake.sure(replaces=[settled], features=[b], later=.9, p=.8)
    _, text = one("Phone restore for paying customers.", "Phone restore is for paying customers", "Phone restore for paying")
    paid = number(text)
    assert numbers(card(paid)["features"]) == [b, r] and text.startswith("Asked"), text
    assert card(paid)["submission"]["review"] == [{"number": settled, "relation": "later"}]
    act(paid, "accept", status=409)
    elsewhere = sql(f"SELECT id FROM projects WHERE id<>'{pid}' LIMIT 1")
    foreign = api(f"projects/{elsewhere}/features", {"title": "Elsewhere", "status": "next"})
    act(paid, "filing", {"features": [foreign["id"]]}, status=404)
    act(paid, "filing", {"features": [mail["id"], backup["id"], mail["id"]], "later": False})
    seen = plan()
    _, text = one("Paying customers and staff.", "Phone restore is for paying customers and staff", "Paying customers and staff",
                  supersedes=paid)
    staff = number(text)
    assert numbers(card(staff)["features"]) == [b, m] and not card(staff)["later"] and plan() == seen
    assert numbers(card(staff)["replaces"]) == [settled]
    act(staff, "accept")
    assert linked()[staff] == {b, m} and settled not in linked() and ended(staff) == "moved|true"
    print("✓ Links and later change while it waits and hold through other words; the filing is corrected, not the decision", flush=True)

    # Without Jev: one tap, no links but those the replaced one had, nothing marked.
    api("server/decisions", {"jev": False})
    count = len(fake.seen)
    fake.sure(replaces=[cloud, json_], features=[o], later=.9)
    _, text = one("Phone restore for everyone.", "Phone restore is for everyone", supersedes=staff)
    plain = number(text)
    item = card(plain)
    assert text.startswith("Asked about") and len(fake.seen) == count and last("unjudged") == "off"
    assert numbers(item["replaces"]) == [staff] and numbers(item["features"]) == [b, m] and not item["later"], item
    act(plain, "accept")
    assert linked()[plain] == {b, m} and status(staff, cloud, json_) == ["superseded", "active", "active"]
    api("server/decisions", {"jev": True})
    fake.sure()
    print("✓ With Jev off nothing is linked, marked or retired beyond what the shell named", flush=True)


def ui(h, project, fake, submit, number, ident):
    """The same in the browser, on a calm example."""
    pid = project["id"]
    h.sql(f"UPDATE projects SET name='Invoices' WHERE id='{pid}'")
    h.sql(f"UPDATE features SET status='retired' WHERE project_id='{pid}'")
    url = f"projects/{pid}"
    report, portal, archive = (h.request(url + "/features", {"title": t, "status": "next", "summary": s, "criteria": ""})
                               for t, s in (("Monthly report", "What each customer owes"), ("Customer portal", "Reports and payments online"),
                                            ("Archive", "")))
    weekly, paper, euros = (h.request(url + "/decisions", {"body": b})["number"] for b in
                            ("Reports go out every Monday", "Reports are printed and mailed", "Amounts are in whole euros"))
    fake.case("Reports go out on the first of the month", replaces=[weekly, paper], features=[report["number"], portal["number"]])
    fake.case("Customers can pay from the report", later=.95, features=[portal["number"]])
    fake.case("Amounts show two decimals", replaces=[euros], features=[report["number"], portal["number"]])
    submit("Next: two decisions from me. Reports always go out on the first of the month. Paying from the report itself, that's for a later version.",
           {"body": "Reports go out on the first of the month\n\nCustomers plan their payments around it.",
            "words": "Reports always go out on the first of the month"},
           {"body": "Customers can pay from the report", "words": "Paying from the report itself, that's for a later version"}, new=True)
    numbers = h.sql("SELECT string_agg(outcome,',' ORDER BY created_at) FROM (SELECT * FROM decision_submissions "
                    "ORDER BY created_at DESC LIMIT 2) s")
    assert numbers == "asked,asked", numbers
    # Twelve kept replacements, then one is noted.
    h.sql(f"""INSERT INTO decision_submissions(project_id,login,run_id,body,words,said_in,relation,model,lasting,score,answers,outcome,ended,ended_at,ended_by)
        SELECT project_id,login,run_id,'Kept '||n,words,said_in,'replaces',model,lasting,score,answers,outcome,'accepted',clock_timestamp(),login
        FROM (SELECT * FROM decision_submissions ORDER BY created_at DESC LIMIT 1) s, generate_series(1,12) n""")
    row = submit("Also, amounts always show two decimals.",
                 {"body": "Amounts show two decimals", "words": "amounts always show two decimals"})
    assert row["answers"][0][1].startswith("Noted"), row["answers"]
    data = dict(project=pid, conversation=row["conversation_id"], noted=number(row["answers"][0][1]),
                weekly=weekly, paper=paper, euros=euros, portal=portal["number"], report=report["number"], archive=archive["number"])
    subprocess.run(["node", "tests/decision_learning.mjs", str(h.port), json.dumps(data)], check=True, timeout=240)
