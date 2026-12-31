"""The joined pass of Spec #97: the store, the worker, the screens and what
work is given, together, against a disposable host, fake Codex as chat and as
writer, a loopback Jev and two browser sessions of one login. A filing, the
turns that follow and Jev's answers put a receipt under the newest reply, and
Undo brings the entries back. A receipt that was held shows under the next
turn in another chat. A chat that keeps its session is told only what
differs, once, while a Build of the same person goes on. A new session holds
its own person's lists. The suite moves stored times."""
import json
import subprocess
import time
from pathlib import Path

from decision_learning import member_home

RULE = "Totals are whole cents."
ORDER = ("Within a list the newest is first, and a newer entry holds over an older one. A stream's own decision "
         "holds over a related one, a related one over a whole-project one, a project preference over a global one. "
         "An entry marked Later, One case or Taken back is not applied.\n")
NOTE = "This person's decisions and preferences changed. Only these differ; the rest stand."
# What a receipt says on screen. None of it is ever sent to a model.
RECEIPT_WORDS = ("Decision updated", "Preference updated", "Combined “", "Replaced “", "Undone", "entry_receipts")


def exercise(h, project, fresh, fake, key, submit):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    home = Path(h.env["CODEX_HOME"])
    cases = {c["case"]: c for c in json.loads(Path("src/decisions/cases.json").read_text())["cases"]}
    posture = home / "posture.log"

    def area(name, title):
        stream = api(url + "/streams", {"name": name, "purpose": f"What {name} is about"})
        card = api(url + "/features", {"title": title, "status": "next", "stream_id": stream["id"]})
        return {"stream": stream["id"], "card": card["id"], "name": f"Stream #{stream['number']} · {name}",
                "made": f"Feature #{card['number']} · {title}"}

    def say(text, *filings, chat=None, card=None):
        extra = {"conversation_id": chat} if chat else {"feature_id": card} if card else {}
        return submit(text, *filings, new=True, **extra)

    def file(said, line, card=None, chat=None):
        row = say(said, {"body": line}, chat=chat, card=card)
        assert len(row["records"]) == 1 and row["answers"][0][0], row["answers"]
        entry = api(f"entries/{row['records'][0]['id']}")["entry"]
        return {"id": entry["id"], "number": entry["number"], "chat": row["conversation_id"], "line": line}

    def skip(*ids):
        """Scenery: their own pass is not what this is about."""
        listed = ",".join(f"'{i}'" for i in ids)
        sql(f"UPDATE entry_jobs SET finished_at=clock_timestamp(),ended='done' WHERE entry_id IN ({listed}) AND finished_at IS NULL")

    def later(chat, minutes=6):
        """Move the stored times of a chat back, as if that long had passed."""
        sql(f"UPDATE runs SET created_at=created_at-interval '{minutes} minutes',"
            f"finished_at=finished_at-interval '{minutes} minutes' WHERE conversation_id='{chat}'")

    def until(check, what, timeout=45):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if check():
                return
            time.sleep(.3)
        raise AssertionError(what)

    def done(*entries):
        listed = ",".join(f"'{e['id']}'" for e in entries)
        until(lambda: sql(f"SELECT count(*) FROM entry_jobs WHERE entry_id IN ({listed}) AND finished_at IS NULL") == "0",
              f"passes not over: {[e['line'] for e in entries]}")

    def state():
        return api("state?project=" + pid)

    def in_force(stream):
        return {d["body"]: d for d in state()["decisions"]
                if d["status"] == "active" and d["mine"] and (d["stream"] or {}).get("id") == stream}

    def receipt(action, entry):
        found = [r for r in state()["entry_receipts"] if r["action"] == action
                 and entry["id"] in [r["entry"]["id"], *(o["id"] for o in r["others"])]]
        assert len(found) == 1, (action, entry, found)
        return found[0]

    def writer(*rules):
        script = [{"has": has, "answers": [answer], "delay": 0} for has, answer in rules]
        (home / "writer.json").write_text(json.dumps({"rules": script}))
        (home / "writer-counts.json").unlink(missing_ok=True)

    def launches():
        """Every message the chat model was sent, with the system slot it came under."""
        return [json.loads(line) for line in posture.read_text().splitlines()]

    def told(card=None, project=pid, chat=None, remote=None):
        """One turn that answers with the message it was sent, and that message as the harness got it."""
        extra = {"conversation_id": chat} if chat else {"feature_id": card} if card else {}
        before = len(launches())
        turn = api(f"projects/{project}/runs", {"kind": "ask", "prompt": "repeat context", **extra}, remote=remote)
        row = None
        end = time.monotonic() + 60
        while time.monotonic() < end:
            row = next(r for r in api("state?conversation=" + turn["conversation_id"], remote=remote)["runs"]
                       if r["id"] == turn["id"])
            if row["status"] not in ("queued", "running"):
                break
            time.sleep(.1)
        assert row["status"] == "complete", row
        sent = [r for r in launches()[before:] if "Current operator request:\nrepeat context" in r["prompt"]]
        return {**row, "sent": sent[-1] if sent and not remote else None}

    def between(text, start, end):
        return text.partition(start)[2].partition(end)[0]

    # Jev on, with the scores of the spec's cases, and a writer.
    api("vault/entries", {"name": "TypeSafe", "kind": "typesafe", "value": key})
    api("models/available", {"provider": "codex"})
    api("research/leads", {"choice": {"lead": "sol", "model": "gpt-6.2-sol"}}, method="PUT")
    fake.cases()
    api("server/decisions", {"jev": True})
    posture.write_text("")
    billing, screens, agents = (area("Billing", "Price list"), area("Screens and chat", "Totals screen"),
                                area("Agents and sprints", "Review rounds"))
    api(url + "/rules", {"body": RULE})

    # What stands before anything here happens: the owner's entries, a
    # teammate's own in the same stream, and a chat on the Billing card.
    c1, c6 = cases[1], cases[6]
    euros = file("Settled earlier: euros", c1["entries"]["euros"]["line"], card=billing["card"])
    weekly = file("Settled earlier: weekly", "Joined: reports go out weekly.", card=billing["card"])
    postgres = file("Settled earlier: postgres", c6["entries"]["postgres"]["line"], card=billing["card"])
    font = file("Settled earlier: the font", "Joined: screens use the system font.", card=screens["card"])
    never = file("Settled earlier: merging", cases[2]["entries"]["never"]["line"], card=agents["card"])
    fading = api(url + "/decisions", {"body": "Joined: exports are CSV first."})
    here, everywhere = "Joined: answer with the short form.", "Joined: write dates day first."
    habits = say("How I like my answers.", {"action": "record_preference", "body": here},
                 {"action": "record_preference", "body": everywhere, "global": True})
    teammate, teammate_habit = "Joined: a teammate rounds Billing totals down.", "Joined: a teammate wants long answers."
    theirs = submit("What a teammate wants.", {"body": teammate}, {"action": "record_preference", "body": teammate_habit},
                    remote=h.USER, folder=member_home(h), feature_id=billing["card"])
    assert all(ok for ok, _ in theirs["answers"]) and len(theirs["records"]) == 2, theirs["answers"]
    skip(euros["id"], weekly["id"], postgres["id"], font["id"], never["id"],
         *(r["id"] for r in habits["records"]), *(r["id"] for r in theirs["records"]))
    running = told(card=billing["card"])
    opening = running["answer"]
    assert between(opening, f"Stream decisions, {billing['name']}:\n", "Whole-project decisions:\n").count("- Decision #") == 3
    assert not running["sent"]["resumed"] and teammate not in opening and teammate_habit not in opening
    session = sql(f"SELECT session_id FROM runs WHERE id='{running['id']}'")
    assert session

    # 1. In a browser: a filing, three more turns and Jev's answers for case
    # 1 put the receipt under the newest reply. Undo brings both entries
    # back. A second session of the same login shows each step.
    good = c1["steps"][2]["line"]
    node = subprocess.Popen(["node", "tests/joined_pass.mjs", str(h.port), pid], stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, text=True)

    def browser(step, **args):
        node.stdin.write(json.dumps({"step": step, **args}) + "\n")
        node.stdin.flush()
        answer = node.stdout.readline().strip()
        assert answer == "done " + step, (step, answer, node.poll())

    try:
        browser("open", chat=euros["chat"], recorded=1)
        writer((c1["new"]["line"], good))
        new = file(c1["new"]["around"]["said"][0], c1["new"]["line"], chat=euros["chat"])
        browser("recorded", recorded=2)
        for _ in range(3):
            say("Go on.", chat=euros["chat"])
        done(new)
        combined = receipt("combined", new)
        newest = sql(f"SELECT id FROM runs WHERE conversation_id='{euros['chat']}' ORDER BY created_at DESC,id DESC LIMIT 1")
        assert (combined["held"], combined["run_id"], combined["entry"]["body"]) == (False, newest, good), combined
        assert set(in_force(billing["stream"])) >= {good} and c1["new"]["line"] not in in_force(billing["stream"])
        reads = f"Combined “{euros['line']}” and “{new['line']}” into “{good}”"
        browser("receipt", reads=reads)
        browser("undo")
        now = in_force(billing["stream"])
        assert euros["line"] in now and new["line"] in now and good not in now, sorted(now)
        assert receipt("combined", new)["undone"]

        # 2. With no further turn and the stored time past five minutes, the
        # receipt is held: it shows under the reply of the person's next
        # turn, in another chat of the project. Meanwhile a Build of the same
        # person runs, and everything the engine and the person do to
        # entries leaves it alone.
        merged = "Joined: reports go out weekly, to admins only."
        admins = "Joined: reports go to admins only."
        fake.on("2", line=admins, entry=weekly["line"], scores={"same": .9, "breaks": .1, "left": .8, "adds": .8})
        fake.on("3", line=merged, scores={"captures": .9, "complete": .9, "kept_1": .9, "invents": .1, "stale_1": .1})
        writer((admins, merged))
        pair = file("Reports only for admins", admins, card=billing["card"])
        sqlite = file(c6["new"]["around"]["said"][0], c6["new"]["line"], card=billing["card"])
        c10 = cases[10]
        cents = file(c10["new"]["around"]["said"][0], c10["new"]["line"], card=billing["card"])
        c2 = cases[2]
        green = file(c2["new"]["around"]["said"][0], c2["new"]["line"], card=agents["card"])
        build = api(url + "/runs", {"kind": "build", "prompt": "Fix it HOLD:joined", "feature_id": billing["card"]})
        until(lambda: (home / "holds/joined.started").exists(), "the Build never started")
        for entry in (pair, sqlite, cents, green):
            later(entry["chat"])
            done(entry)
        replaced = receipt("replaced", sqlite)
        assert replaced["held"] and replaced["run_id"] is None, replaced
        assert receipt("combined", pair)["entry"]["body"] == merged
        assert [s["name"] for s in receipt("related", cents)["streams"]] == ["Screens and chat"]
        assert receipt("mark", green)["mark"] == "one_case"
        api(f"entries/{fading['id']}/retire", {"revision": api(f"entries/{fading['id']}")["entry"]["revision"]})
        api(url + "/decisions", {"body": "Joined: a teammate decided this meanwhile."}, remote=h.USER)
        assert sql(f"SELECT status FROM runs WHERE id='{build['id']}'") == "running"
        (home / "holds/joined").touch()
        assert h.wait_for(build, "verified", timeout=90)["status"] == "verified"
        elsewhere = say("Something else entirely.")
        assert receipt("replaced", sqlite)["run_id"] == elsewhere["id"]
        browser("held", chat=elsewhere["conversation_id"], filed=sqlite["chat"],
                reads=f"Replaced “{postgres['line']}” with “{sqlite['line']}”")
        browser("end")
        assert node.wait(timeout=30) == 0
    finally:
        if node.poll() is None:
            node.kill()
    print("✓ In two browser sessions of one login: a filing, three more turns and Jev's answers for case 1 put the "
          "receipt under the newest reply, and Undo brings both entries back. A held receipt shows under the next "
          "turn in another chat. A Build that ran through all of it is verified.", flush=True)

    # 3. The chat that was there before all of it goes on in its session. It
    # is sent its request and one note at the end with only what differs for
    # its stream, the whole project and the preferences. The message after
    # carries none.
    before = len(launches())
    resumed = told(chat=running["conversation_id"])
    sent = resumed["sent"]
    assert sent["resumed"] and sql(f"SELECT session_id||' '||session_reason FROM runs WHERE id='{resumed['id']}'") == session + " continued"
    assert sent["rules"] == running["sent"]["rules"] and RULE in sent["rules"]
    request, _, note = sent["prompt"].partition("Current operator request:\nrepeat context\n")
    assert not any(text in request for text in ("Subfloor. Role", "Current project decisions", "Stream decisions", euros["line"]))
    head, *lines = note.strip().splitlines()
    current = in_force(billing["stream"])

    def shown(body):
        """An entry in force as a prompt names it, with the feature it was made on."""
        entry = current[body]
        made = entry["made_on"]
        return f"Decision #{entry['number']} · {body}" + (f" · from Feature #{made['number']} · {made['title']}" if made else "")

    assert head == NOTE and sorted(lines) == sorted([
        f"- New stream decision: {shown(new['line'])}",
        f"- In place of Decision #{weekly['number']}, stream decision: {shown(merged)}",
        f"- In place of Decision #{postgres['number']}, stream decision: {shown(sqlite['line'])}",
        f"- New stream decision: {shown(cents['line'])}",
        f"- No longer in force: Decision #{fading['number']} · Joined: exports are CSV first."]), note
    assert current[euros["line"]]["id"] == euros["id"] and current[new["line"]]["id"] == new["id"]
    again = told(chat=running["conversation_id"])["sent"]
    assert again["resumed"] and not again["prompt"].partition("Current operator request:\nrepeat context")[2].strip()
    assert len(launches()) == before + 2
    # No prompt of any turn here holds a receipt.
    receipt_ids = [r["id"] for r in state()["entry_receipts"]]
    for launch in launches():
        assert not any(word in launch["prompt"] or word in launch["rules"]
                       for word in (*RECEIPT_WORDS, *receipt_ids)), launch["prompt"]
    print("✓ The chat that was there before goes on in its session, under the same rules, and is sent one note at the "
          "end with only what differs for it. The message after carries none, and no prompt holds a receipt.", flush=True)

    # 4. A new session holds the lists of its own person only: the combined
    # line once and nothing retired, marks, related decisions after the
    # stream's own with the stream they are from, the order text, and the
    # project rules above, as they were.
    price = told(card=billing["card"])
    own = between(price["answer"], f"Stream decisions, {billing['name']}:\n", "\nPrivate personal preferences.")
    assert own == "".join(f"- {shown(body)}\n" for body in (
        cents["line"], sqlite["line"], merged, new["line"], euros["line"])), own
    assert price["answer"].count(merged) == 1 and not any(
        gone in price["answer"] for gone in (good, weekly["line"], admins, postgres["line"], "exports are CSV first"))
    assert RULE not in price["answer"] and price["sent"]["rules"] == running["sent"]["rules"]
    assert price["answer"].count(ORDER) == 1 and "Related decisions" not in price["answer"]
    totals = told(card=screens["card"])["answer"]
    assert between(totals, f"Stream decisions, {screens['name']}:\n", "Related decisions:\n") == (
        f"- Decision #{font['number']} · {font['line']} · from {screens['made']}\n"), totals
    assert between(totals, "Related decisions:\n", "\nPrivate personal preferences.") == (
        f"- Decision #{cents['number']} · {cents['line']} · from {billing['name']}\n"), totals
    rounds = told(card=agents["card"])["answer"]
    assert (f"- Decision #{green['number']} · {green['line']} · from {agents['made']} · One case: it changes nothing else\n"
            f"- Decision #{never['number']} · {never['line']}") in rounds, rounds
    # A project preference in its project only, a global one in both.
    for text in (price["answer"], totals, rounds):
        assert f"Project preferences:\n- {here}\nGlobal preferences:\n- {everywhere}\n" in text, text
        assert not any(word in text for word in (teammate, teammate_habit, "a teammate decided this meanwhile")), text
    other = told(project=fresh["id"])["answer"]
    assert f"Global preferences:\n- {everywhere}\n" in other and here not in other, other
    assert not any(text in other for text in (euros["line"], merged, cents["line"], "Stream decisions")), other
    # The teammate's new session holds the teammate's own, and none of the owner's.
    member = told(card=billing["card"], remote=h.USER)["answer"]
    assert teammate in member and teammate_habit in member and "a teammate decided this meanwhile" in member, member
    assert not any(text in member for text in (euros["line"], merged, cents["line"], here, everywhere)), member
    print("✓ A new session holds its own person's lists: the combined line once and nothing retired, the mark, the "
          "related decision after the stream's own with its stream, the order text, and the project rules above "
          "as before. A project preference is in its project only, a global one in both.", flush=True)

    # The chat that files has what it filed and is not sent it again. What is
    # done to it afterwards is a change: one of the two is placed on the
    # whole project before the chat's next message.
    kept, placed = "Joined: invoices carry the order number.", "Joined: no tracking pixels anywhere."
    row = say("Two things from now on.", {"body": kept}, {"body": placed}, chat=running["conversation_id"])
    assert [a[0] for a in row["answers"]] == [True, True], row["answers"]
    skip(*(r["id"] for r in row["records"]))
    moved = next(e for e in (api(f"entries/{r['id']}")["entry"] for r in row["records"]) if e["body"] == placed)
    api(f"entries/{moved['id']}", {"revision": moved["revision"], "place": "project"})
    sent = told(chat=running["conversation_id"])["sent"]
    assert sent["resumed"], sent
    note = sent["prompt"].partition("Current operator request:\nrepeat context\n")[2].strip()
    assert note == (f"{NOTE}\n- Changed, whole-project decision: Decision #{moved['number']} · {placed}"
                    f" · from {billing['made']}"), note
    again = told(chat=running["conversation_id"])["sent"]
    assert again["resumed"] and not again["prompt"].partition("Current operator request:\nrepeat context")[2].strip()
    print("✓ The chat that filed two decisions is not sent them again. The one placed on the whole project "
          "afterwards is told as a change, once.", flush=True)

    # The chat that says the opposite of a decision it has files the new one,
    # so it has both. When the pass retires the earlier one as replaced, the
    # chat is told that it is no longer in force, once.
    earlier = next(e for e in (api(f"entries/{r['id']}")["entry"] for r in row["records"]) if e["body"] == kept)
    reference = "Joined: invoices carry the customer's reference, not the order number."
    fake.on("2", line=reference, entry=kept, scores=c6["steps"][1]["scores"])
    opposite = file("Change of plan: the customer's reference, not the order number.", reference,
                    chat=running["conversation_id"])
    for _ in range(3):
        say("Go on.", chat=running["conversation_id"])
    done(opposite)
    receipt("replaced", opposite)
    assert kept not in in_force(billing["stream"]) and reference in in_force(billing["stream"])
    sent = told(chat=running["conversation_id"])["sent"]
    assert sent["resumed"], sent
    note = sent["prompt"].partition("Current operator request:\nrepeat context\n")[2].strip()
    assert note == (f"{NOTE}\n- No longer in force: Decision #{earlier['number']} · {kept} · replaced by "
                    f"Decision #{opposite['number']} · {reference} · from {billing['made']}"), note
    again = told(chat=running["conversation_id"])["sent"]
    assert again["resumed"] and not again["prompt"].partition("Current operator request:\nrepeat context")[2].strip()
    print("✓ The chat that filed a decision in place of one it has is told that the earlier one is no longer in "
          "force, once.", flush=True)
