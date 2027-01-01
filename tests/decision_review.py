"""The background pass on decisions and preferences against a disposable host,
fake Codex as chat and as writer, and a loopback Jev: the wait, what Jev's
answers lead to, the one loop, failures, making room, the receipts, the log
and the pass on long records. The cases are those of Spec #97, from
src/decisions/cases.json, with the scores that file holds. The suite moves
stored times; the host has no clock of its own to move."""
import json
import secrets
import subprocess
import time
from pathlib import Path
from waiting import until


def exercise(h, project, fresh, fake, key, submit):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    home = Path(h.env["CODEX_HOME"])
    calls = home / "compilations.jsonl"
    release = home / "writer-release"
    cases = {c["case"]: c for c in json.loads(Path("src/decisions/cases.json").read_text())["cases"]}
    said_or_written = []  # every line and message of this suite: none may be in the log
    numbers = iter(range(1, 10_000))

    # Helpers.

    def writer(*rules):
        """Script the writer afresh: (a text the prompt holds, its answers[, seconds it takes or "hold"])."""
        script = [{"has": r[0], "answers": [r[1]] if isinstance(r[1], str) else list(r[1]), "delay": (r[2:] or [0])[0]}
                  for r in rules]
        (home / "writer.json").write_text(json.dumps({"rules": script}))
        (home / "writer-counts.json").unlink(missing_ok=True)
        calls.unlink(missing_ok=True)
        release.unlink(missing_ok=True)

    def written():
        return [json.loads(line) for line in calls.read_text().splitlines()] if calls.exists() else []

    def sent(call):
        """The state a writer call was given."""
        return json.loads(call["prompt"].split("\n", 1)[1])

    def area(name=None):
        n = next(numbers)
        stream = api(url + "/streams", {"name": name or f"Area {n}", "purpose": f"What area {n} is about"})
        card = api(url + "/features", {"title": f"Card {n}", "status": "next", "stream_id": stream["id"]})
        return {"stream": stream["id"], "card": card["id"], "name": name or f"Area {n}"}

    def say(text, *filings, chat=None, card=None):
        extra = {"conversation_id": chat} if chat else {"feature_id": card} if card else {}
        said_or_written.append(text)
        return submit(text, *filings, new=True, **extra)

    def file(said, line, card=None, chat=None, **fields):
        row = say(said, {"body": line, **fields}, chat=chat, card=card)
        assert len(row["records"]) == 1 and row["answers"][0][0], row["answers"]
        said_or_written.append(line)
        return {"id": row["records"][0]["id"], "chat": row["conversation_id"], "run": row["id"], "line": line}

    def ids(entries):
        return ",".join(f"'{e['id']}'" for e in entries)

    def skip(*entries):
        """These are the scenery of a case: their own pass is not what it is about."""
        sql(f"UPDATE entry_jobs SET finished_at=clock_timestamp(),ended='done' WHERE entry_id IN ({ids(entries)}) AND finished_at IS NULL")

    def later(chat, minutes=6):
        """Move the stored times of a chat back, as if that long had passed."""
        sql(f"UPDATE runs SET created_at=created_at-interval '{minutes} minutes',"
            f"finished_at=finished_at-interval '{minutes} minutes' WHERE conversation_id='{chat}'")

    def done(*entries, timeout=45):
        """The pass of each of these is over."""
        until(lambda: sql(f"SELECT count(*) FROM entry_jobs WHERE entry_id IN ({ids(entries)}) AND finished_at IS NULL") == "0",
              f"passes not over: {[e.get('line') for e in entries]}", timeout)

    def ended(entry):
        return sql(f"SELECT ended FROM entry_jobs WHERE entry_id='{entry['id']}' ORDER BY queued_at DESC,started_at DESC LIMIT 1")

    def read(entry):
        return api(f"entries/{entry['id']}")

    def first(entry):
        """The entry as it was recorded."""
        return read(entry)["entry"]

    def now(entry):
        """The entry that stands for it now."""
        found = read(entry)
        return found.get("now", found["entry"])

    def state():
        return api("state?project=" + pid)

    def in_force(stream=None):
        """The owner's decisions in force in one stream, or in none."""
        return {d["body"]: d for d in state()["decisions"]
                if d["status"] == "active" and d["mine"] and (d["stream"] or {}).get("id") == stream}

    def receipts(action=None, entry=None):
        """Receipts, the newest first, by action and by the entry they are about or touch."""
        def touches(r):
            return entry is None or entry["id"] in [r["entry"]["id"], *(o["id"] for o in r["others"])]
        return [r for r in state()["entry_receipts"] if (action is None or r["action"] == action) and touches(r)]

    def undo(receipt):
        api(f"entries/receipts/{receipt['id']}/undo", {})

    def logged(entry):
        """What the log holds for an entry, in order: event:action:reason."""
        rows = [r for r in api("entries/log?project=" + pid)["rows"] if r["entry_id"] == entry["id"]]
        return [":".join(x for x in (r["event"], r["action"], r["reason"]) if x) for r in reversed(rows)]

    def log_is(entry, rows, first=False):
        got = logged(entry)
        assert (got[:1] == [rows] if first else got == rows), (got, rows)
        return True

    def scene(current, said, line, *, card=None, after=(), turns=False, **wait):
        """One case: the current entries, the new one, what followed, and its pass."""
        card = card or area()["card"]
        old = [file("Settled earlier: " + text, text, card=card) for text in current]
        if old:
            skip(*old)
        new = file(said, line, card=card)
        for text in after:
            say(text, chat=new["chat"])
        for _ in range(3 - len(after) if turns else 0):
            say("Go on.", chat=new["chat"])
        if not turns:
            later(new["chat"])
        done(new, **wait)
        return old, new

    def pair(tag):
        """Lines of a current entry and a new one that Jev reads as one matter, to combine."""
        old, new = f"{tag}: reports go out weekly.", f"{tag}: reports go to admins only."
        fake.on("2", line=new, scores={"same": .9, "breaks": .1, "left": .8, "adds": .8})
        return old, new

    def context(card=None):
        extra = {"feature_id": card} if card else {}
        return h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "repeat context", **extra}), "complete")["answer"]

    def record(text, stream=None, days=1):
        """A long decision written directly, as old as `days`. It has not had its pass."""
        made = api(url + "/decisions", {"body": text})
        said_or_written.append(text)
        if stream:
            api(f"entries/{made['id']}", {"revision": 1, "place": "stream", "stream": stream})
        sql(f"UPDATE decisions SET created_at=now()-interval '{days} days' WHERE id='{made['id']}'")
        return {"id": made["id"], "line": text}

    def due(*records):
        """Their five minutes are over: the worker may take them."""
        sql(f"UPDATE decisions SET distil_from=now() WHERE id IN ({ids(records)}) AND distil='waits'")

    def passed(*records, timeout=60):
        """Each of these records has had its pass, and so have the lines it gave."""
        def over():
            waits = sql(f"SELECT count(*) FROM decisions WHERE id IN ({ids(records)}) AND status='active' AND distil='waits'")
            open_jobs = sql("SELECT count(*) FROM entry_jobs j LEFT JOIN decisions l ON l.id=j.entry_id "
                            f"WHERE j.finished_at IS NULL AND (j.entry_id IN ({ids(records)}) OR l.distilled_from IN ({ids(records)}))")
            return (waits, open_jobs) == ("0", "0")
        until(over, "records not through their pass", timeout)

    def lines_of(rec):
        return [d for d in api(f"entries/{rec['id']}")["entry"]["distilled_into"]]

    def record_pause_over():
        """A pass that could not reach Jev or the writer holds the next record back for a while."""
        sql("UPDATE entry_jobs SET finished_at=finished_at-interval '1 hour' WHERE why='record' AND finished_at IS NOT NULL")

    # With Jev off: long records are in force and wait, and nothing is asked.
    assert api("server/decisions")["limit"] == 20
    waiting = [record(f"LR-{n} is a long record.\nIt rules matter {n} and nothing else.", days=30 - n) for n in (1, 2, 3)]
    due(*waiting)
    # The one limit holds without Jev (D12): the 21st entry stays, here the
    # sixth of five, and the weakest other one leaves, which is the oldest
    # where nothing has a score.
    api("server/decisions", {"limit": 5})
    shop = area()
    old = [file(f"Shop rule {n}, please", f"Shop rule number {n} holds.", card=shop["card"]) for n in range(1, 6)]
    skip(*old)
    new = file("And a sixth rule for the shop", "Shop rule number 6 holds.", card=shop["card"])
    later(new["chat"])
    done(new)
    assert ended(new) == "off" and log_is(new, ["judged:off"]), logged(new)
    assert set(in_force(shop["stream"])) == {f"Shop rule number {n} holds." for n in range(2, 7)}
    left, = receipts("left")
    assert (left["entry"]["body"], left["limit"], left["held"], left["undone"]) == ("Shop rule number 1 holds.", 5, True, False)
    assert first(old[0])["retired_why"] == "limit" and logged(old[0]) == ["action:left"]
    undo(left)
    assert "Shop rule number 1 holds." in in_force(shop["stream"]) and receipts("left")[0]["undone"]
    # Lowering the limit retires nothing when it is saved. The next job in a
    # list brings it down: not the entry just recorded and not the one the
    # person brought back. Raising it brings nothing back.
    api("server/decisions", {"limit": 20})
    api("server/decisions", {"limit": 5})
    assert len(in_force(shop["stream"])) == 6
    new = file("And a seventh rule for the shop", "Shop rule number 7 holds.", card=shop["card"])
    later(new["chat"])
    done(new)
    assert set(in_force(shop["stream"])) == {f"Shop rule number {n} holds." for n in (1, 4, 5, 6, 7)}
    assert {r["entry"]["body"] for r in receipts("left") if not r["undone"]} == {f"Shop rule number {n} holds." for n in (2, 3)}
    api("server/decisions", {"limit": 30})
    assert len(in_force(shop["stream"])) == 5 and len(receipts("left")) == 3
    api("server/decisions", {"limit": 20})
    # Both chat jobs above finished while the long records were due.
    assert not fake.passes and not written() and sql("SELECT count(*) FROM entry_jobs WHERE why='record'") == "0"
    assert all(first(r)["distil"] == "waits" for r in waiting) and not any(logged(r) for r in waiting)
    told = context()
    assert all(r["line"] in told for r in waiting)
    print("✓ With Jev off nothing is asked: long records are in force and wait without a reason logged, "
          "and a full list still makes room, with a receipt and Undo.", flush=True)

    # The cases against Jev, one command for the server owner. It sends
    # nothing without the yes, and changes no entry.
    api("vault/entries", {"name": "TypeSafe", "kind": "typesafe", "value": key})
    api("models/available", {"provider": "codex"})
    api("research/leads", {"choice": {"lead": "sol", "model": "gpt-6.2-sol"}}, method="PUT")
    fake.cases()
    before = sql("SELECT (SELECT count(*) FROM entry_receipts)||' '||(SELECT sum(revision) FROM decisions)")
    said = subprocess.check_output(["scripts/subfloor", "cli", "jev-cases"], env=h.env, text=True)
    count = int(said.split("This sends ")[1].split()[0])
    assert "Nothing was sent" in said and "--yes" in said and count > 40 and not fake.passes, said
    table = subprocess.check_output(["scripts/subfloor", "cli", "jev-cases", "--yes"], env=h.env, text=True)
    rows = [[c.strip() for c in line.strip("|").split("|")] for line in table.splitlines()[2:] if line.startswith("|")]
    assert table.splitlines()[0].startswith("| Case | Request | Question | Score | Compared with | Reading | Expected |")
    assert rows and all(r[-1] == "yes" and r[5] == r[6] for r in rows), [r for r in rows if r[-1] != "yes"]
    assert {int(r[0]) for r in rows} == set(range(1, 23)) - {19} and f"{count} of {count} requests read as expected" in table
    assert len(fake.passes) == count and key not in table
    assert before == sql("SELECT (SELECT count(*) FROM entry_receipts)||' '||(SELECT sum(revision) FROM decisions)")
    assert not written()
    fake.passes.clear()
    print(f"✓ jev-cases says how many requests it is ({count}) and sends none without --yes. With it every case "
          "reads as expected against the loopback Jev, and no entry changes.", flush=True)

    # Jev on. The long records that waited are distilled, the oldest first.
    writer(*((f"LR-{n} is", f"- LR-{n} rules matter {n}.\n- LR-{n} rules nothing else.") for n in (1, 2, 3)))
    fake.on("6a", line="LR-", scores={"project": .9})
    api("server/decisions", {"jev": True})
    passed(*waiting)
    assert [next(n for n in (1, 2, 3) if f"LR-{n} is" in c["prompt"]) for c in written()] == [1, 2, 3]
    for n, rec in enumerate(waiting, 1):
        was = first(rec)
        assert (was["status"], was["retired_why"]) == ("obsolete", "distilled") and len(was["distilled_into"]) == 2, was
        assert {f"LR-{n} rules matter {n}.", f"LR-{n} rules nothing else."} <= set(in_force())
    told = context()
    assert "LR-1 rules matter 1." in told and "LR-1 is a long record." not in told
    print("✓ Switched on, the long records that waited are distilled, the oldest first, and a new chat holds "
          "their lines and not the records.", flush=True)
    writer()
    screens, agents, billing = area("Screens and chat"), area("Agents and sprints"), area("Billing")

    # Criterion 5: the wait.
    waits = area()
    one = file("W1: round the totals", "Wait one: totals are rounded.", card=waits["card"])
    time.sleep(4)
    assert not fake.asked(line="Wait one")
    two = file("W2: and make them bold", "Wait two: totals are bold.", chat=one["chat"])
    say("W3: go on", chat=one["chat"])
    time.sleep(4)
    assert not fake.asked(line="Wait")
    say("W4: and more", chat=one["chat"])
    done(one, two)
    looks = [r["state"] for r in fake.asked("1", "Wait")]
    assert [s["line"] for s in looks] == ["Wait one: totals are rounded.", "Wait two: totals are bold."], looks
    after = [t["person"].split("\n")[0] for t in looks[0]["context"]["after"]]
    assert (looks[0]["context"]["after_turns"], after) == (3, ["W2: and make them bold", "W3: go on", "W4: and more"])
    assert looks[0]["context"]["said"] == ["W1: round the totals\n\nDECIDE_SUBMIT"] and not looks[0]["context"]["before"]
    assert looks[1]["context"]["after_turns"] == 2 and looks[1]["context"]["before"][0]["person"].startswith("W1:")
    # Released as one, with one time, and not held: the chat went on.
    assert sql(f"SELECT count(DISTINCT ready_at)||' '||count(*) FILTER (WHERE held) FROM entry_jobs WHERE entry_id IN ({ids([one, two])})") == "1 0"
    assert len(read(one)["evidence"]) == 4 and len(read(two)["evidence"]) == 3
    alone = file("W5: grey totals", "Wait three: totals are grey.", card=waits["card"])
    later(alone["chat"], 4)
    time.sleep(4)
    assert not fake.asked(line="Wait three")
    later(alone["chat"], 2)
    done(alone)
    look, = fake.asked("1", "Wait three")
    assert look["state"]["context"]["after_turns"] == 0 and look["state"]["place"].endswith(waits["name"])
    assert sql(f"SELECT held FROM entry_jobs WHERE entry_id='{alone['id']}'") == "t"
    print("✓ No request before the third later turn has finished, none before five minutes with no further turn. "
          "Two entries filed in that window run together, in order, each with the turns that followed.", flush=True)

    # Case 1 and criterion 11: combined, round 2 and the one loop.
    c = cases[1]
    good, bad = c["steps"][2]["line"], c["steps"][3]["line"]
    writer((c["new"]["line"], [bad, good]))
    (euros,), new = scene([c["entries"]["euros"]["line"]], c["new"]["around"]["said"][0], c["new"]["line"], card=billing["card"])
    both = written()
    assert len(both) == 2 and "failed" not in sent(both[0]) and "line" not in sent(both[0])
    assert sent(both[1])["failed"] == ["Part of entry_1 that still holds is missing."] and sent(both[1])["line"] == bad
    checks = fake.asked("3")
    assert [r["state"]["line"] for r in checks] == [bad, good]
    assert all(set(r["state"]) == {"about", "kind", "place", "line", "new", "entries"} for r in checks)
    line = now(new)
    assert (line["body"], line["status"], line["by_hand"]) == (good, "active", False)
    for was in (first(euros), first(new)):
        assert (was["status"], was["retired_why"], was["replaced_by"]) == ("superseded", "combined", line["id"]), was
    assert set(in_force(billing["stream"])) == {good}
    done_, = receipts("combined", new)
    assert done_["entry"]["body"] == good and {o["body"] for o in done_["others"]} == {euros["line"], new["line"]}
    assert not done_["held"] or done_["run_id"] is None
    undo(done_)
    assert set(in_force(billing["stream"])) == {euros["line"], new["line"]} and first(line)["status"] != "active"
    # With the check failing twice everything is as before: never more than
    # two writer calls and two checks.
    old_line, new_line = pair("Twice")
    writer((new_line, ["Twice: first try.", "Twice: second try."]))
    fake.on("3", line="Twice:", scores={"kept_1": .3})
    (old,), new = scene([old_line], "Reports only for admins", new_line)
    assert len(written()) == 2 and len(fake.asked("3", "Twice:")) == 2
    assert first(old)["status"] == first(new)["status"] == "active" and "now" not in read(new) and not receipts(entry=new)
    assert log_is(new, ["judged:failed_twice"]) and ended(new) == "failed_twice"
    print("✓ Case 1: combined into the line that keeps euros. The line without them fails kept_1, the second "
          "writing is told so and passes. A check that fails twice leaves everything as it was.", flush=True)

    # Cases 2 to 4 and criterion 8: one case, taken back, later.
    writer()
    for n, mark, turns in ((2, "one_case", False), (3, "taken_back", True), (4, "later", False)):
        c = cases[n]
        current = [e["line"] for e in c.get("entries", {}).values()]
        after = [t["person"] for t in c["new"]["around"].get("after", [])]
        old, new = scene(current, c["new"]["around"]["said"][0], c["new"]["line"], after=after, turns=turns)
        assert (now(new)["mark"], now(new)["status"], "now" in read(new)) == (mark, "active", False), now(new)
        assert all(first(e)["status"] == "active" for e in old) and not fake.asked("2", c["new"]["line"])
        how, = receipts(entry=new)
        assert (how["action"], how["mark"], how["entry"]["body"]) == ("mark", mark, c["new"]["line"])
        if turns:
            # After three turns the receipt is under that chat's newest reply.
            newest = sql(f"SELECT id FROM runs WHERE conversation_id='{new['chat']}' ORDER BY created_at DESC LIMIT 1")
            assert (how["held"], how["run_id"]) == (False, newest)
            assert fake.asked("1", c["new"]["line"])[0]["state"]["context"]["after"][0]["person"].startswith("Scratch that")
        else:
            assert how["held"] and how["run_id"] is None
        undo(how)  # "It stands."
        assert (now(new)["mark"], now(new)["by_hand"], now(new)["status"]) == (None, True, "active")
    print("✓ Cases 2 to 4: read as for one case, as taken back and as put off. The mark is set, nothing is "
          "retired, no round 1 is asked, the receipt says how it was read, and Undo lifts the mark.", flush=True)

    # Cases 5, 6 and 8 and criterion 9: a repeat, replaced whole, independent.
    c = cases[5]
    (old,), new = scene([c["entries"]["iso"]["line"]], c["new"]["around"]["said"][0], c["new"]["line"])
    assert (first(new)["retired_why"], first(new)["replaced_by"]) == ("repeat", old["id"])
    assert first(old)["status"] == "active" and now(new)["number"] == first(old)["number"]
    repeat, = receipts("repeat", new)
    assert repeat["entry"]["body"] == old["line"] and [o["body"] for o in repeat["others"]] == [new["line"]]
    undo(repeat)
    assert first(new)["status"] == "active" and first(new)["by_hand"]
    c = cases[6]
    (old,), new = scene([c["entries"]["postgres"]["line"]], c["new"]["around"]["said"][0], c["new"]["line"])
    assert (first(old)["retired_why"], first(old)["replaced_by"], first(new)["status"]) == ("replaced", new["id"], "active")
    replaced, = receipts("replaced", new)
    assert replaced["entry"]["body"] == new["line"] and [o["body"] for o in replaced["others"]] == [old["line"]]
    # It ran on the five minutes: the receipt is held, and shows under the
    # reply of the person's next turn, in another chat of the project.
    assert replaced["held"] and replaced["run_id"] is None
    elsewhere = say("Something else entirely.")
    assert receipts("replaced", new)[0]["run_id"] == elsewhere["id"]
    undo(replaced)
    assert first(old)["status"] == first(new)["status"] == "active"
    c = cases[8]
    (old,), new = scene([c["entries"]["pdf"]["line"]], c["new"]["around"]["said"][0], c["new"]["line"])
    assert first(old)["status"] == first(new)["status"] == "active" and not receipts(entry=new) and not receipts(entry=old)
    assert log_is(new, ["judged"]) and ended(new) == "done" and not written()
    print("✓ Cases 5, 6 and 8: a repeat keeps the old entry and its number, replaced whole retires at once without "
          "the writer, and two entries that only share words both stand, with no receipt.", flush=True)

    # Case 7 and criterion 7: a single entry is judged by intent.
    c = cases[7]
    whole = c["steps"][1]["line"]
    writer((c["new"]["line"], whole))
    after = [t["person"] for t in c["new"]["around"]["after"]]
    _, new = scene([], c["new"]["around"]["said"][0], c["new"]["line"], after=after, turns=True)
    call, = written()
    assert sent(call)["failed"] == ["A condition, exception or limit of the new statement is missing."]
    assert sent(call)["line"] == c["new"]["line"] and sent(call)["context"]["after_turns"] == 3
    assert (now(new)["body"], first(new)["retired_why"]) == (whole, "reworded")
    reworded, = receipts("reworded", new)
    assert reworded["entry"]["body"] == whole and reworded["others"][0]["body"] == c["new"]["line"]
    assert [r["state"]["line"] for r in fake.asked("1l")] == [whole]
    assert len(read(new)["evidence"]) == 4
    # captures at 0.50, then 0.80 on the second line: one writer call that
    # names the failed point. Undo puts the first line back, by hand.
    writer(("Intent: first wording", "Intent: second wording of it."))
    fake.on("1", line="Intent: first wording", scores={"captures": .5})
    fake.on("1l", line="Intent: second wording", scores={"captures": .8})
    _, new = scene([], "Something meant another way", "Intent: first wording of it.")
    call, = written()
    assert sent(call)["failed"] == ["The line does not state what the person intends now."]
    assert now(new)["body"] == "Intent: second wording of it." and not fake.asked("1l", "Intent: first")
    reworded, = receipts("reworded", new)
    undo(reworded)
    assert (first(new)["status"], first(new)["by_hand"], first(new)["body"]) == ("active", True, "Intent: first wording of it.")
    assert "Intent: second wording of it." not in in_force(first(new)["stream"]["id"])
    writer(("Half of it", "The other half, still wrong."))
    fake.on("1", line="Half of it", scores={"captures": .5})
    fake.on("1l", line="The other half", scores={"captures": .5})
    _, new = scene([], "Something with two halves", "Half of it is recorded.")
    assert len(written()) == 1 and first(new)["status"] == "active" and "now" not in read(new)
    assert not receipts(entry=new) and not fake.asked("2", "Half of it") and log_is(new, ["judged:failed_twice"])
    print("✓ Case 7: a line that holds half is reworded once to the whole intent, with the failed point named. "
          "A second line that fails too leaves the entry as first recorded, with no receipt and no round 1.", flush=True)

    # Case 9: a neighbour the person edited by hand is never an input.
    c = cases[9]
    writer()
    card = area()["card"]
    typed = file("Numbers by year", "Invoices are numbered by the year", card=card)
    by_hand = api(f"entries/{typed['id']}", {"revision": 1, "body": c["entries"]["numbered"]["line"]})["entry"]
    skip(by_hand)
    _, new = scene([], c["new"]["around"]["said"][0], c["new"]["line"], card=card)
    assert fake.asked("2", c["new"]["line"]) and not written() and not receipts(entry=new)
    assert first(by_hand)["status"] == first(new)["status"] == "active"
    print("✓ Case 9: read as one matter with an entry the person edited by hand, both stand and nothing is combined.", flush=True)

    # A clean-up with the planner asks nobody and starts no pass. What it
    # wrote is by hand: a later statement combines nothing with it, and can
    # replace it whole.
    a = area()
    first_line, second_line = pair("CU")
    wordy, twin = (file("About reports", text, card=a["card"]) for text in ("CU: reports go out weekly, I think.", "CU: reports are weekly."))
    skip(wordy, twin)
    named = [{"number": first(e)["number"], "revision": first(e)["revision"]} for e in (wordy, twin)]
    number = int(sql(f"SELECT number FROM stream_numbers WHERE stream_id='{a['stream']}'"))
    writer()
    asked, jobs = len(fake.passes), sql("SELECT count(*) FROM entry_jobs")
    row = submit("Yes, write it", {"action": "clean_up_decisions", "stream": number, "changes": [
        {"change": "combine", "entries": named, "body": first_line}]}, new=True, role="PLN")
    assert row["answers"][0][0], row["answers"]
    later(row["conversation_id"], 10)
    assert (len(fake.passes), sql("SELECT count(*) FROM entry_jobs")) == (asked, jobs)
    combined = in_force(a["stream"])[first_line]
    assert combined["by_hand"] and now(wordy)["id"] == now(twin)["id"] == combined["id"], combined
    new = file("Only admins get reports", second_line, card=a["card"])
    later(new["chat"])
    done(new)
    assert set(in_force(a["stream"])) == {first_line, second_line} and not written()
    # It was read as one matter, and the one pass since is that of the new entry.
    assert fake.asked("2", second_line) and int(sql("SELECT count(*) FROM entry_jobs")) == int(jobs) + 1
    whole = "CU: reports go out daily and weekly ones stop."
    fake.on("2", line=whole, scores={"same": .9, "breaks": .9, "left": .1, "adds": .8})
    new = file("Daily from now on, no weekly reports", whole, card=a["card"])
    later(new["chat"])
    done(new)
    assert first_line not in in_force(a["stream"]) and whole in in_force(a["stream"]), in_force(a["stream"])
    assert read(combined)["entry"]["retired_why"] == "replaced"
    print("✓ A clean-up asks neither Jev nor the writer. Its lines are by hand: nothing combines with them, and a later "
          "statement replaces one whole", flush=True)

    # Case 10 and criterion 19: related streams, and their one re-judging.
    c = cases[10]
    cents = c["new"]["line"]
    fake.on("2", line=cents, entry="Amounts are shown", scores={}, then=[{"same": .9, "breaks": .1, "left": .8, "adds": .8}])
    (shown,), new = scene(["Amounts are shown with a thousands separator."], c["new"]["around"]["said"][0], cents, card=billing["card"])
    asked = fake.asked("4a", cents)
    names = {s["name"] for r in asked for s in r["state"]["streams"]}
    with_cards = {s["name"] for s in api(url + "/plan")["streams"]
                  if any(f["stream_id"] == s["id"] for f in api(url + "/plan")["features"])}
    assert names == with_cards - {"Billing"} and asked[0]["state"]["home"].endswith("· Billing"), (names, with_cards)
    assert [(s["name"], s["by"]) for s in now(new)["related"]] == [("Screens and chat", "engine")]
    related, = receipts("related", new)
    assert [s["name"] for s in related["streams"]] == ["Screens and chat"]
    assert cents in in_force(billing["stream"]) and cents not in in_force(screens["stream"])
    # A new session on a feature of that stream holds it under Related
    # decisions, with the stream it is from, and not among the stream's own.
    told = context(screens["card"])
    assert f" · {cents} · from Stream #" in told.partition("Related decisions:\n")[2].split("\n")[0], told
    assert told.partition("Related decisions:\n")[2].split("\n")[0].endswith("· Billing")
    assert cents not in told.partition("Related decisions:\n")[0] and cents in context(billing["card"]).partition(
        "Stream decisions, ")[2].partition("Whole-project decisions:\n")[0]
    # Undo of the receipt removes the marks.
    fake.on("4a", line="Undo related:", scores={"Screens and chat": .9})
    _, rounding = scene([], "Undo related: round half up", "Undo related: amounts round half up.", card=billing["card"])
    marks, = receipts("related", rounding)
    assert [s["name"] for s in now(rounding)["related"]] == ["Screens and chat"]
    undo(marks)
    assert now(rounding)["related"] == [] and now(rounding)["status"] == "active"
    # The person removes the mark. The pass of that edit combines the line
    # with its neighbour; the new line is asked about once, and the mark the
    # person removed does not come back.
    merged = "Every amount is stored as integer cents and shown with a thousands separator"
    writer((cents, merged))
    edited = api(f"entries/{new['id']}", {"revision": now(new)["revision"], "unrelate": [screens["stream"]]})["entry"]
    assert edited["related"] == []
    sql(f"UPDATE entry_jobs SET queued_at=queued_at-interval '6 minutes' WHERE entry_id='{new['id']}' AND finished_at IS NULL")
    done(new)
    assert now(new)["body"] == merged and now(new)["related"] == [] and len(fake.asked("4a", merged)) >= 1
    assert sum(any(s["name"] == "Screens and chat" for s in r["state"]["streams"]) for r in fake.asked("4a", merged)) == 1
    assert [q for r in fake.asked("1i", cents) for q in r["questions"]] == ["impact"]
    print("✓ Case 10: Jev is asked about every stream that holds cards but the decision's own, and at 0.60 it is a "
          "related decision there. A mark the person removed stays removed when the line is combined.", flush=True)

    # Case 11: widened. Case 14 and criterion 31: round 1 inside a stream.
    c = cases[11]
    _, new = scene([], c["new"]["around"]["said"][0], c["new"]["line"], card=screens["card"])
    assert now(new)["stream"] is None and c["new"]["line"] in in_force()
    widened, = receipts("widened", new)
    assert [s["name"] for s in widened["streams"]] == ["Screens and chat"] and not fake.asked("4a", c["new"]["line"])
    undo(widened)
    assert now(new)["stream"]["id"] == screens["stream"]
    c = cases[14]
    lists = area()
    other = api(url + "/features", {"title": "A second card of the stream", "status": "next", "stream_id": lists["stream"]})
    fifty = file("Fifty rows", c["entries"]["fifty"]["line"], card=lists["card"])
    skip(fifty)
    _, hundred = scene([], c["new"]["around"]["said"][0], c["new"]["line"], card=other["id"])
    assert (first(fifty)["retired_why"], first(fifty)["replaced_by"]) == ("replaced", hundred["id"])
    assert first(fifty)["made_on"]["id"] == lists["card"] and first(hundred)["made_on"]["id"] == other["id"]
    assert {r["state"]["entry"]["line"] for r in fake.asked("2", c["new"]["line"])} == {c["entries"]["fifty"]["line"]}
    print("✓ Cases 11 and 14: a stance about the whole product is widened from its stream. An entry made on another "
          "feature of the same stream is replaced whole, and no entry of another stream is asked about.", flush=True)

    # Case 12: SEPARATE. Case 13 and criterion 10: replaced whole does not wait.
    c = cases[12]
    writer((c["new"]["line"], "SEPARATE"))
    old, new = scene([e["line"] for e in c["entries"].values()], c["new"]["around"]["said"][0], c["new"]["line"])
    assert len(written()) == 1 and all(first(e)["status"] == "active" for e in (*old, new))
    assert log_is(new, ["judged:separate"]) and not receipts(entry=new) and len(sent(written()[0])["entries"]) == 3
    c = cases[13]
    writer((c["new"]["line"], "Never read", 70))
    (s3, days), new = scene([e["line"] for e in c["entries"].values()], c["new"]["around"]["said"][0], c["new"]["line"], timeout=120)
    assert (first(s3)["retired_why"], first(days)["status"], first(new)["status"]) == ("replaced", "active", "active")
    assert log_is(new, ["action:replaced", "judged:timeout"]) and "now" not in read(new)
    print("✓ Cases 12 and 13: SEPARATE leaves all four standing. With the writer timing out on the combined entry, "
          "the one replaced whole is still retired and the other stays separate.", flush=True)

    # Criterion 12: a failure leaves things as they were, and the log names the reason.
    held = "hold" + secrets.token_hex(10)
    api("vault/entries", {"name": "Held", "kind": "custom", "value": held})
    for tag, answer, reason in (("Too long", "é" * 281, "no_fit"), ("Two lines", "one\ntwo", "no_fit"),
                                ("Secret", "The key is " + held, "secret")):
        old_line, new_line = pair(tag)
        writer((new_line, answer))
        (old,), new = scene([old_line], f"{tag}: only admins get them", new_line)
        assert first(old)["status"] == first(new)["status"] == "active" and "now" not in read(new), (tag, read(new), logged(new))
        assert log_is(new, [f"judged:{reason}"]) and not receipts(entry=new) and len(written()) == 1, (tag, logged(new))
    writer()
    fake.pass_invalid = True
    old_line, new_line = pair("Invalid")
    (old,), new = scene([old_line], "Invalid: only admins get them", new_line)
    fake.pass_invalid = False
    assert first(old)["status"] == first(new)["status"] == "active" and log_is(new, ["judged:invalid"])
    seven = [f"Seven: point {n} about reports." for n in range(1, 8)]
    fake.on("2", line="Seven: the eighth", scores={"same": .9, "breaks": .1, "left": .8, "adds": .8})
    old, new = scene(seven, "Seven: and an eighth point", "Seven: the eighth point about reports.")
    assert all(first(e)["status"] == "active" for e in (*old, new)) and log_is(new, ["judged:too_many"]) and not written()
    # Criterion 13: the person wins a race. An input is edited while the writer waits.
    old_line, new_line = pair("Race")
    writer((new_line, "Race: reports go out weekly, to admins only.", "hold"))
    card = area()["card"]
    old = file("Race: weekly reports", old_line, card=card)
    skip(old)
    new = file("Race: only admins", new_line, card=card)
    later(new["chat"])
    until(written, "the writer was not called")
    mine = api(f"entries/{old['id']}", {"revision": 1, "body": "Race: reports go out monthly."})["entry"]
    release.touch()
    done(new)
    assert mine["status"] == "active" == first(new)["status"] and "now" not in read(new)
    assert set(in_force(first(new)["stream"]["id"])) == {"Race: reports go out monthly.", new_line}
    assert logged(new)[-1] == "judged:changed" and "refused:combined:changed" in logged(new) + logged(old), (logged(new), logged(old))
    assert not receipts(entry=new)
    print("✓ A writer line of 281 characters, of two lines, with a secret, an invalid answer of Jev and seven "
          "inputs each leave every entry in force and unchanged, with the reason in the log. An edit made while "
          "the writer waits wins.", flush=True)

    # Criterion 14: an edit gets one pass and rests.
    card = area()["card"]
    neighbour = file("Edits: digest weekly", "Edits: the digest goes out weekly.", card=card)
    typed = file("Edits: digest for admins", "Edits: the digest is for admins.", card=card)
    skip(neighbour, typed)
    mine = first(typed)
    for text in ("Edits: the digest is for all admins.", "Edits: the digest is for admins and owners.",
                 "Edits: the digest is for admins and for owners."):
        mine = api(f"entries/{mine['id']}", {"revision": mine["revision"], "body": text})["entry"]
    assert sql(f"SELECT count(*) FROM entry_jobs WHERE finished_at IS NULL AND entry_id IN (SELECT id FROM decisions WHERE body LIKE 'Edits: the digest is for%')") == "1"
    time.sleep(4)
    assert not fake.asked(line="Edits: the digest is for admins and for owners.")
    fake.on("2", line=mine["body"], entry=neighbour["line"], scores={"same": .9, "breaks": .1, "left": .8, "adds": .8})
    fake.on("3", line="Edits: one line for both", scores={"captures": .3})
    writer((mine["body"], "Edits: one line for both."))
    sql(f"UPDATE entry_jobs SET queued_at=queued_at-interval '6 minutes' WHERE entry_id='{mine['id']}'")
    done(mine)
    ranked, = fake.asked("1i", mine["body"])
    assert list(ranked["questions"]) == ["impact"] and len(written()) == 1 and len(fake.asked("3", "Edits: one line")) == 1
    assert (first(mine)["status"], first(mine)["by_hand"]) == ("active", True) and first(neighbour)["status"] == "active"
    # A later statement on the same matter does not reword it, and can replace it whole.
    writer()
    fake.on("2", line="Edits: later, the digest also goes to guests.", entry=mine["body"], scores={"same": .9, "breaks": .1, "left": .8, "adds": .8})
    _, also = scene([], "Edits: guests too", "Edits: later, the digest also goes to guests.", card=card)
    assert first(mine)["status"] == "active" == first(also)["status"] and not written() and not receipts(entry=also)
    fake.on("2", line="Edits: the digest is for nobody any more.", entry=mine["body"], scores={"same": .9, "breaks": .9, "left": .05, "adds": .9})
    _, instead = scene([], "Edits: stop the digest", "Edits: the digest is for nobody any more.", card=card)
    assert (first(mine)["retired_why"], first(mine)["replaced_by"]) == ("replaced", instead["id"])
    print("✓ Three quick edits are one pass, five minutes after the last: ranked only, one writer call, and a "
          "failed check leaves the edit as written. A later statement does not reword it and can replace it whole.", flush=True)

    # Case 15 and criterion 32: a chat with no card.
    c = cases[15]
    loose = file(c["new"]["around"]["said"][0], c["new"]["line"])
    assert first(loose)["stream"] is None and c["new"]["line"] in in_force()
    later(loose["chat"])
    done(loose)
    assert now(loose)["stream"]["id"] == screens["stream"]
    placed, = receipts("placed", loose)
    assert [s["name"] for s in placed["streams"]] == ["Screens and chat"]
    assert fake.asked("1", c["new"]["line"])[0]["state"]["place"] == "no stream yet"
    undo(placed)
    fake.on("1", line="Loose: nowhere", scores={"project": .3})
    nowhere = file("Loose: about nothing in particular", "Loose: nowhere in particular.")
    later(nowhere["chat"])
    done(nowhere)
    assert now(loose)["stream"] is None and len(fake.asked("4h", c["new"]["line"])) == 1
    assert now(nowhere)["stream"] is None and fake.asked("4h", "Loose: nowhere") and not receipts(entry=nowhere)
    fake.on("1", line="Loose: everywhere", scores={"project": .7})
    everywhere = file("Loose: about everything", "Loose: everywhere at once.")
    later(everywhere["chat"])
    done(everywhere)
    assert now(everywhere)["stream"] is None and not fake.asked("4h", "Loose: everywhere") and not receipts(entry=everywhere)
    print("✓ Case 15: a decision from a chat with no card is in force for the whole project at once and placed in "
          "its stream by the pass; Undo puts it back and it is not placed again.", flush=True)

    # Preferences: a new global one retires the project one it says again.
    fake.on("2", line="Answer in short sentences everywhere.", entry="Answer in short sentences here.",
            scores={"same": .9, "breaks": .05, "left": .05, "adds": .1})
    here = say("Short sentences, please", {"action": "record_preference", "body": "Answer in short sentences here."})
    here = {"id": here["records"][0]["id"], "chat": here["conversation_id"]}
    skip(here)
    wide = say("Short sentences in all my projects", {"action": "record_preference", "body": "Answer in short sentences everywhere.", "global": True})
    wide = {"id": wide["records"][0]["id"], "chat": wide["conversation_id"]}
    later(wide["chat"])
    done(wide)
    assert (first(here)["retired_why"], first(here)["replaced_by"], first(wide)["status"]) == ("now_global", wide["id"], "active")
    assert fake.asked("1", "Answer in short sentences everywhere.")[0]["state"]["place"] == "all of the person's projects"
    assert "project" not in fake.asked("1", "Answer in short sentences everywhere.")[0]["questions"]
    print("✓ A new global preference that says a project one again retires it as now global.", flush=True)

    # Long records. Case 16 and criterion 35: a record becomes its lines.
    def distil(n, answers, stream=None, days=5, before=None, **wait):
        c = cases[n]
        writer((c["record"]["text"].split("\n")[0].lstrip("# "), answers))
        rec = record(c["record"]["text"], stream, days)
        if before:
            before()
        due(rec)
        passed(rec, **wait)
        return rec

    def turn(**extra):
        return h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "repeat context", **extra}), "complete")

    c = cases[16]
    three = [s["line"] for s in c["steps"][:3]]
    title = c["record"]["text"].split("\n")[0].lstrip("# ")
    # A chat on the card that has the record before it is distilled.
    watching = []
    rec = distil(16, "- " + "\n- ".join(three), billing["stream"],
                 before=lambda: watching.append(turn(feature_id=billing["card"])))
    was = first(rec)
    # R32 and criterion 21: that chat keeps its session, and no note tells it of the distilling.
    assert f"· {title}\n" in watching[0]["answer"] and not any(f"· {line}\n" in watching[0]["answer"] for line in three)
    quiet = turn(conversation_id=watching[0]["conversation_id"])
    session = "SELECT session_id||' '||coalesce(session_reason,'') FROM runs WHERE id='{}'"
    assert sql(session.format(quiet["id"])) == sql(session.format(watching[0]["id"])).split()[0] + " continued"
    asked, rest = quiet["answer"].rpartition("repeat context")[::2]
    assert asked.endswith("Current operator request:\n") and "Stream decisions" not in asked, quiet["answer"]
    assert not any(text in rest for text in (*three, title, f"Decision #{was['number']}", "istil")), rest
    assert (was["status"], was["retired_why"], len(was["distilled_into"])) == ("obsolete", "distilled", 3)
    mine = in_force(billing["stream"])
    assert all(mine[line]["distilled_from"]["id"] == rec["id"] and not mine[line]["by_hand"] for line in three)
    # A manually filed record has a source link, not chat evidence.
    assert read(mine[three[0]])["evidence"] == []
    told = context(billing["card"])
    assert all(line in told for line in three) and "what we settled" not in told
    call, = written()
    assert set(sent(call)) == {"kind", "place", "record", "date"} and sent(call)["place"].endswith("· Billing")
    assert sent(call)["record"] == c["record"]["text"]
    # Each line is checked alone against the record, and the set once.
    assert len(fake.asked("6a", three[0])) == 1 and len([r for r in fake.asked("6b") if r["state"]["record"] == c["record"]["text"]]) == 1
    print("✓ Case 16: a long record becomes three lines in its place, each with the record as where it came from. "
          "The record is retired and readable, and a new chat holds the lines and not the record.", flush=True)

    # Cases 17 and 18 and criterion 36: the one loop for a record.
    c = cases[17]
    lines = [s["line"] for s in c["steps"]]
    rec = distil(17, ["\n".join(lines), "\n".join(lines[:2])], screens["stream"])
    assert len(written()) == 2 and sent(written()[1])["failed"] == ["Line 3 states something the record does not rule now."]
    assert sent(written()[1])["lines"] == lines
    assert {d["number"] for d in first(rec)["distilled_into"]} and lines[2] not in in_force(screens["stream"])
    assert all(line in in_force(screens["stream"]) for line in lines[:2])
    c = cases[18]
    rec = distil(18, ["\n".join(c["steps"][0]["lines"]), "\n".join(c["steps"][1]["lines"])], agents["stream"])
    assert sent(written()[1])["failed"] == ["Something the record rules is in none of the lines."]
    assert set(c["steps"][1]["lines"]) <= set(in_force(agents["stream"])) and len(written()) == 2
    fake.on("6b", line="Twice record", scores={"kept": .5})
    writer(("Twice record", "Twice record: the one rule."))
    twice = record("Twice record\nIt rules one thing, with a condition.")
    due(twice)
    passed(twice)
    assert (first(twice)["status"], first(twice)["distil"], first(twice)["distil_why"]) == ("active", "rests", "failed_twice")
    assert len(written()) == 2 and first(twice)["body"] == twice["line"]
    assert log_is(twice, ["refused:distilled:failed_twice", "judged:failed_twice"])
    assert len(fake.asked("1i", "Twice record")) == 1
    print("✓ Cases 17 and 18: a line that states a dropped point fails captures and a missing condition fails kept; "
          "the second writing is told and passes. Failing twice leaves the record in force, and it rests.", flush=True)

    # Case 19 and criterion 37: a failed pass leaves the record, with a way out.
    rec = distil(19, "SEPARATE")
    assert (first(rec)["status"], first(rec)["distil"], first(rec)["distil_why"]) == ("active", "rests", "separate")
    assert first(rec)["body"] == cases[19]["record"]["text"] and not fake.asked("6a", "Tabs are four spaces")
    time.sleep(4)
    assert len(written()) == 1
    api(f"entries/{rec['id']}/again", {"revision": first(rec)["revision"]})
    passed(rec)
    assert len(written()) == 2 and first(rec)["distil_why"] == "separate"
    api(f"entries/{rec['id']}/retire", {"revision": first(rec)["revision"]})
    nine = "\n".join(f"Fail nine: line {n}." for n in range(1, 10))
    for tag, answer, reason in (("Fail nine", nine, "too_many"), ("Fail long", "é" * 281, "no_fit"),
                                ("Fail secret", "The key is " + held, "secret")):
        writer((tag, answer))
        rec = record(f"{tag} record\nwith a second line.")
        due(rec)
        passed(rec)
        assert (first(rec)["status"], first(rec)["distil"], first(rec)["distil_why"]) == ("active", "rests", reason), first(rec)
        assert first(rec)["body"] == rec["line"] and log_is(rec, f"refused:distilled:{reason}", first=True)
        api(f"entries/{rec['id']}/retire", {"revision": first(rec)["revision"]})
    writer(("Fail invalid", "Fail invalid: the rule."), ("Fail slow", "Fail slow: the rule."))
    fake.pass_invalid = True
    rec = record("Fail invalid record\nwith a second line.")
    due(rec)
    passed(rec)
    fake.pass_invalid = False
    assert (first(rec)["distil"], first(rec)["distil_why"]) == ("rests", "invalid")
    api(f"entries/{rec['id']}/retire", {"revision": first(rec)["revision"]})
    fake.pass_delay = 25
    rec = record("Fail slow record\nwith a second line.")
    due(rec)
    passed(rec, timeout=90)
    fake.pass_delay = 0
    assert (first(rec)["distil"], first(rec)["distil_why"]) == ("rests", "timeout")
    api(f"entries/{rec['id']}/retire", {"revision": first(rec)["revision"]})
    record_pause_over()
    # An edit during the pass: the edit stands, and the lines are dropped.
    writer(("Fail edit", "Fail edit: the rule.", "hold"))
    rec = record("Fail edit record\nwith a second line.")
    due(rec)
    until(written, "the writer was not called")
    mine = api(f"entries/{rec['id']}", {"revision": first(rec)["revision"], "body": "Fail edit record\nas I now want it."})["entry"]
    release.touch()
    until(lambda: sql(f"SELECT count(*) FROM entry_jobs WHERE entry_id='{rec['id']}' AND finished_at IS NULL") == "0", "the pass did not end")
    assert (mine["status"], mine["distil"]) == ("active", "waits") and "Fail edit: the rule." not in in_force()
    assert first(rec)["retired_why"] == "edited"
    api(f"entries/{mine['id']}/retire", {"revision": first(mine)["revision"]})
    print("✓ Case 19: SEPARATE, nine lines, 281 characters, a secret, an invalid answer, no answer in time and an "
          "edit during the pass each leave the record in force and unchanged. Try again starts exactly one more pass.", flush=True)

    # Case 20 and criterion 38: newer holds over older, in both orders of arrival.
    c = cases[20]
    older, newer = c["entries"]["older"], c["new"]
    for old_first in (True, False):
        here = area()
        writer(("Sessions, September", older["line"]), ("Sessions, December", newer["line"]))
        september = record(older["evidence"][0], here["stream"], days=90)
        december = record(newer["around"]["said"][0], here["stream"], days=10)
        for rec in ((september, december) if old_first else (december, september)):
            due(rec)
            passed(rec)
        assert set(in_force(here["stream"])) == {newer["line"]}, (old_first, set(in_force(here["stream"])))
        gone = api(f"entries/{first(september)['distilled_into'][0]['id']}")["entry"]
        assert (gone["retired_why"], gone["replaced_by"]) == ("replaced", first(december)["distilled_into"][0]["id"])
    print("✓ Case 20: the older record's line is the one retired, whichever record is distilled first.", flush=True)

    # Cases 21 and 22 and criterion 40: place and mark of the lines.
    c = cases[21]
    lines = [s["line"] for s in c["steps"][:2]]
    writer(("Later: payment by card", "\n".join(lines)))
    here = area()
    in_the_way = file("Cards: two providers", "Cards are charged through two providers.", card=here["card"])
    skip(in_the_way)
    rec = record(c["record"]["text"], here["stream"])
    sql(f"UPDATE decisions SET later=true WHERE id='{rec['id']}'")
    due(rec)
    passed(rec)
    mine = in_force(here["stream"])
    assert all(mine[line]["mark"] == "later" for line in lines) and in_the_way["line"] in mine
    assert not fake.asked("2", lines[0]) and not fake.asked("4a", lines[0])
    c = cases[22]
    lines = [s["line"] for s in c["steps"][:3]]
    rec = distil(22, "\n".join(lines))
    assert lines[0] in in_force(billing["stream"]) and lines[1] in in_force(screens["stream"]) and lines[2] in in_force()
    assert "project" in fake.asked("6a", lines[0])[0]["questions"] and not fake.asked("4h", lines[2])
    # A record on cards of two streams and with none of its own: its lines
    # are in the first card's stream and related to the second's, by the
    # person's hand, which the engine does not judge again.
    first_area, second_area = area(), area()
    writer(("Two cards", "Two cards: the rule for both."))
    rec = record("Two cards record\nIt rules one thing for two areas.")
    sql(f"INSERT INTO feature_decisions(feature_id,decision_id) VALUES('{first_area['card']}','{rec['id']}'),('{second_area['card']}','{rec['id']}')")
    due(rec)
    passed(rec)
    line = in_force(first_area["stream"])["Two cards: the rule for both."]
    assert [(s["id"], s["by"]) for s in line["related"]] == [(second_area["stream"], "person")]
    assert "project" not in fake.asked("6a", "Two cards")[0]["questions"]
    print("✓ Cases 21 and 22: Later is carried and such lines replace nothing. A whole-project record gives one line "
          "in each stream it rules on and one for the whole project; card links give the place and a related mark.", flush=True)

    # Criterion 39: long records are no longer exempt.
    writer(("Resting", "SEPARATE"))
    here = area()
    resting = record("Resting record on exports\nExports are zipped. Exports are signed.", here["stream"])
    due(resting)
    passed(resting)
    assert first(resting)["distil"] == "rests"
    writer()
    fake.on("2", line="Exports are signed with the team key.", entry="Resting record", scores={"same": .9, "breaks": .1, "left": .8, "adds": .8})
    _, overlap = scene([], "Sign exports with the team key", "Exports are signed with the team key.", card=here["card"])
    assert first(resting)["status"] == "active" == first(overlap)["status"] and not written() and not receipts(entry=overlap)
    entry = fake.asked("2", "Exports are signed with the team key.")[0]["state"]["entry"]
    assert entry["evidence_state"] == "record" and entry["line"] == resting["line"]
    fake.on("2", line="Exports are plain files, unzipped and unsigned.", entry="Resting record", scores={"same": .9, "breaks": .9, "left": .05, "adds": .9})
    _, instead = scene([], "Plain exports from now on", "Exports are plain files, unzipped and unsigned.", card=here["card"])
    assert (first(resting)["retired_why"], first(resting)["replaced_by"]) == ("replaced", instead["id"])
    assert receipts("replaced", instead)[0]["others"][0]["id"] == resting["id"]
    assert "changes Decision" not in json.dumps(state())
    print("✓ A chat statement that replaces a resting long record whole retires it with a receipt; one that only "
          "overlaps it leaves both standing.", flush=True)

    # Case 23 and criterion 41: the limit and the backlog.
    for body, d in in_force().items():
        api(f"entries/{d['id']}/retire", {"revision": d["revision"]})
    sql("UPDATE entry_jobs SET finished_at=clock_timestamp(),ended='done' WHERE finished_at IS NULL")
    backlog = 25
    # Hold the fourth writer until the chat filing is ready in the same queue.
    writer(*((f"Backlog {n:02} ", f"Backlog {n:02}: the first rule.\nBacklog {n:02}: the second rule.",
              "hold" if n == 4 else 0) for n in range(1, backlog + 1)))
    fake.on("6a", line="Backlog ", scores={"project": .9})
    for n in range(1, backlog + 1):
        fake.on("6a", line=f"Backlog {n:02}: the first rule.", scores={"project": .9, "impact": .3 + n / 100})
    records = [record(f"Backlog {n:02} record\nIt rules two things for everyone.", days=60 - n) for n in range(1, backlog + 1)]
    seen_before = {r["id"] for r in receipts()}
    due(*records)
    # A chat filing while records wait: its job runs before the next record.
    until(lambda: len(written()) == 4, "the fourth backlog writer did not start", 60)
    chat = file("Backlog: and one from chat", "Backlog: said in chat while records wait.", card=shop["card"])
    later(chat["chat"])
    until(lambda: sql(f"SELECT ready_at IS NOT NULL FROM entry_jobs WHERE entry_id='{chat['id']}'") == "t",
          "the chat filing did not become ready")
    release.touch()
    done(chat, timeout=60)
    assert int(sql("SELECT count(*) FROM decisions WHERE distil='waits' AND status='active'")) >= 10
    assert not [r for r in receipts() if r["id"] not in seen_before and r["action"] in ("distilled", "left")]
    assert api("entries/log?project=" + pid)["long_waiting"]["count"] >= 10
    passed(*records, timeout=600)
    assert sql(f"""SELECT c.finished_at < r.started_at FROM entry_jobs c, entry_jobs r
                   WHERE c.entry_id='{chat['id']}' AND r.entry_id='{records[4]['id']}'""") == "t"
    until(lambda: len([r for r in receipts("distilled") if r["id"] not in seen_before]) == backlog, "the backlog's receipt did not show", 20)
    mine = in_force()
    assert len(mine) == 20 and all(body.startswith("Backlog ") for body in mine), sorted(mine)
    # What left is what mattered least: the second rules, at 0.70, stay.
    assert sum(body.endswith("the second rule.") for body in mine) == 20
    new = [r for r in receipts() if r["id"] not in seen_before and r["action"] in ("distilled", "left")]
    assert len([r for r in new if r["action"] == "left"]) == 2 * backlog - 20 and all(r["run_id"] is None and r["held"] for r in new)
    after = say("Backlog: what happened meanwhile?")
    new = [r for r in receipts() if r["id"] not in seen_before and r["action"] in ("distilled", "left")]
    assert {r["run_id"] for r in new} == {after["id"]} and len(new) == backlog + 2 * backlog - 20
    one = next(r for r in new if r["action"] == "left")
    undo(one)
    assert one["entry"]["body"] in in_force() and len(in_force()) == 21
    # Undo of Distilled: the record is back as it was and rests, its lines leave.
    distilled = next(r for r in new if r["action"] == "distilled" and any(o["current"] for o in r["others"]))
    undo(distilled)
    back = api(f"entries/{distilled['entry']['id']}")["entry"]
    assert (back["status"], back["distil"], back["distil_why"], back["by_hand"]) == ("active", "rests", "undone", True)
    assert not any(api(f"entries/{o['id']}")["entry"]["status"] == "active" for o in distilled["others"])
    time.sleep(4)
    assert sql(f"SELECT count(*) FROM entry_jobs WHERE entry_id='{back['id']}' AND why='record'") == "1"
    print(f"✓ Case 23: {backlog} records of two lines leave 20 entries in the list. No receipt shows while a record "
          "waits; then one, under the next turn, naming every record and every entry that left. A chat entry's "
          "job runs before the next record. Undo brings an entry back, and a record with its lines gone.", flush=True)

    # Criterion 18: the prompt sent to a model holds no receipt.
    told = context(billing["card"])
    assert not any(r["id"] in told for r in receipts()) and "entry_receipts" not in told

    # Criterion 26: the log tells, and holds no text.
    log = api("entries/log?project=" + pid)
    counts = {(c["event"], c["action"], c["reason"]): 0 for c in log["counts"]}
    for c in log["counts"]:
        counts[c["event"], c["action"], c["reason"]] += c["count"]
    for expected in (("judged", None, "failed_twice"), ("judged", None, "separate"), ("judged", None, "timeout"),
                     ("judged", None, "no_fit"), ("judged", None, "secret"), ("judged", None, "invalid"),
                     ("judged", None, "too_many"), ("judged", None, "changed"), ("judged", None, "off"),
                     ("refused", "combined", "changed"), ("refused", "distilled", "separate"),
                     ("action", "combined", None), ("action", "reworded", None), ("action", "replaced", None),
                     ("action", "repeat", None), ("action", "widened", None), ("action", "placed", None),
                     ("action", "related", None), ("action", "distilled", None), ("action", "left", None),
                     ("action", "mark", None), ("undone", "combined", None), ("undone", "mark", None),
                     ("undone", "distilled", None), ("again", "distilled", None)):
        assert counts.get(expected), (expected, sorted(counts, key=str))
    # 281 characters and two lines for an entry, 281 characters for a record; cases 2 to 4.
    assert (counts["judged", None, "no_fit"], counts["action", "mark", None], counts["undone", "mark", None]) == (3, 3, 3), counts
    judged = next(r for r in reversed(log["rows"]) if r["event"] == "judged" and r["scores"] and r["requests"] > 2)
    assert all(set(s) == {"request", "attempt", "question", "subject", "score"} for s in judged["scores"])
    everything = json.dumps(log) + json.dumps(api("server/decisions/log"))
    assert not [text for text in said_or_written if text.split("\n")[0] in everything]
    assert all(set(t) == {"event", "action", "reason", "count"} for t in api("server/decisions/log")["totals"])
    assert key not in everything and not fake.seen
    print("✓ The log counts every action and names a reason for everything left as it was. No row holds a word "
          "of a message, a line or a record.", flush=True)
