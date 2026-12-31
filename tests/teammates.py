"""What teammates see of each other: integration.py --teammates, and
--teammates-ui for the pages.

Two members and an outsider. Each member and their agent read who decided,
who changed a record last and what the other's Builds and Sprints are on; a
marker in one member's prompt, answer and chat title never reaches the other;
the outsider gets nothing; someone removed sees nothing more, and what they
recorded keeps their name. A project with one member shows no names."""
import http.client
import json
import re
import subprocess
import sys
import time
from pathlib import Path

OUTSIDER = "outsider@example.test"
PROMPT, ANSWER, TITLE = ("PRIVATE" + "-" + part for part in ("PROMPT", "ANSWER", "TITLE"))
CODEX = {"provider": "codex", "workload": "medium"}
DAY = r"\d{4}-\d\d-\d\d"


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    homes = {None: Path(h.env["CODEX_HOME"])}
    api(url, {**project, "mode": "small"})

    def settled(turn, remote, statuses=("complete",)):
        until = time.monotonic() + 60
        while time.monotonic() < until:
            row = next(r for r in api("state?conversation=" + turn["conversation_id"], remote=remote)["runs"]
                       if r["id"] == turn["id"])
            if row["status"] not in ("queued", "running"):
                assert row["status"] in statuses, row
                return row
            time.sleep(.1)
        raise AssertionError(turn)

    def ask(remote, role, *tools, prompt="Look around", **extra):
        """One turn of `role`: what it was given, and what each tool answered."""
        home = homes[remote]
        (home / "team.json").write_text(json.dumps(tools))
        (home / "team-seen.json").unlink(missing_ok=True)
        turn = api(url + "/runs", {"kind": "ask", "role": role, "prompt": prompt + " TEAM_TOOLS",
                                   "selection": CODEX, **extra}, remote=remote)
        row = settled(turn, remote, ("complete", "failed"))
        refused = home / "team-refused.txt"
        assert row["status"] == "complete", refused.read_text() if refused.exists() else row
        seen = json.loads((home / "team-seen.json").read_text())
        return seen["prompt"], seen["answers"]

    def decide(body, remote=None, status=200, **extra):
        api(url + "/decisions", {"body": body, **extra}, remote=remote, status=status)
        if status != 200:
            return None
        return sql(f"SELECT d.id||' '||n.number FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id "
                   f"WHERE d.body='{body}'").split()

    def plan(remote=None):
        return api(url + "/plan", remote=remote)

    def one(kind, item, remote=None):
        return next(x for x in plan(remote)[kind] if x["id"] == item)

    # Alone in the project: no name anywhere, for the person or the agent.
    billing = api(url + "/streams", {"name": "Billing", "purpose": "Everything about money"})
    invoices = api(url + "/features", {"title": "Invoice totals", "status": "next", "summary": "Totals add up",
                                       "criteria": "Totals are right", "stream_id": billing["id"]})
    guide = api(url + "/docs", {"title": "Rounding guide", "body": "Round half up.", "kind": "doc", "feature_id": None})
    flag = api(url + "/flags", {"title": "Tax is off", "body": "By one cent", "feature_id": invoices["id"], "resolved": False})
    old, old_number = decide("Totals are whole euros")
    solo = plan()
    assert all(not x.get("changed_by") for kind in ("streams", "features", "docs", "flags") for x in solo[kind]), solo
    state = api("state?project=" + pid)
    assert state["team_work"] == [] and all(d["author"] is None for d in state["decisions"]), state["decisions"]
    lookups = [{"kind": "decision", "number": int(old_number)}, {"kind": "decision"},
               {"kind": "feature", "number": invoices["number"]}, {"kind": "document", "number": guide["number"]}]
    given, answers = ask(None, "PLN", *lookups)
    assert f"Current project decisions:\nWhole-project decisions:\n- Decision #{old_number} · Totals are whole euros\n" in given, given
    assert not any(word in text for text in (given, *answers) for word in ("who decided", "teammates", h.OWNER, "changed by")), answers
    print("✓ A project with one member shows no names, in the pages or to its agents", flush=True)

    h.membership(url, pid)
    api("state", remote=OUTSIDER, status=403)
    api(f"projects/{fresh['id']}/members", {"login": OUTSIDER, "role": "user"})
    joined = api("state", remote=OUTSIDER)["invitations"][0]["id"]
    api("invitations/" + joined, {"action": "join"}, remote=OUTSIDER)
    profile = Path(api("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    homes[h.USER] = profile / ".codex"

    # B records things in the pages; the owner changes one, and so does an agent in B's chat.
    signin = api(url + "/features", {"title": "Sign in", "status": "next", "summary": "", "criteria": "It works"}, remote=h.USER)
    member_flag = api(url + "/flags", {"title": "Reset mail is late", "body": "Ten minutes", "feature_id": None,
                                       "resolved": False}, remote=h.USER)
    draft = api(url + "/docs", {"title": "Sign-in notes", "body": "First.", "kind": "doc", "feature_id": None}, remote=h.USER)
    assert one("features", signin["id"])["changed_by"] == h.USER and one("flags", member_flag["id"])["changed_by"] == h.USER
    assert one("features", invoices["id"], h.USER)["changed_by"] == h.OWNER
    assert one("streams", billing["id"], h.USER)["changed_by"] == h.OWNER
    assert one("flags", flag["id"], h.USER)["changed_by"] == h.OWNER
    new, new_number = decide("Totals show two decimals", supersedes=old)
    ask(h.USER, "PLN", {"action": "save_document", "number": draft["number"], "revision": 1, "body": "Second, by the agent."})
    assert one("docs", draft["id"])["changed_by"] == h.USER + " via PLN"
    doc = api(f"{url}/docs/{draft['id']}")
    assert doc["changed_by"] == h.USER + " via PLN", doc
    past = api(f"{url}/docs/{draft['id']}/history")
    assert past["history"][0]["changed_by"] == h.USER, past
    # A record from before names were kept has none, until someone changes it.
    sql(f"UPDATE document_numbers SET changed_by=NULL,changed_via=NULL,changed_at=NULL WHERE document_id='{guide['id']}'")
    assert one("docs", guide["id"], h.USER)["changed_by"] is None
    # What a member decides is theirs and in force at once. Nobody accepts it,
    # and only they change it: a teammate reads it.
    proposed, proposed_number = decide("Sessions last a week", remote=h.USER)
    assert sql(f"SELECT status||' '||coalesce(accepted_by,'-') FROM decisions WHERE id='{proposed}'") == "active -"
    api(f"decisions/{proposed}/accept", {}, status=409)
    seen = {d["id"]: d for d in api("state?project=" + pid, remote=h.USER)["decisions"]}
    assert seen[new]["author"] == h.OWNER and not seen[new]["mine"] and "accepted_by" not in seen[new], seen[new]
    assert seen[proposed]["author"] == h.USER and seen[proposed]["mine"], seen[proposed]
    theirs = api("entries/" + proposed)["entry"]
    assert not theirs["mine"] and theirs["body"] == "Sessions last a week", theirs
    api("entries/" + proposed, {"revision": theirs["revision"], "body": "Sessions last a day"}, status=403)
    api(f"entries/{proposed}/retire", {"revision": theirs["revision"]}, status=403)
    decide("Not mine to replace", supersedes=proposed, status=403)
    print("✓ Each member sees who decided and who changed a record last, by hand or through an agent; "
          "an older record names nobody", flush=True)

    # B's private words, then B's open work.
    secret = api(url + "/runs", {"kind": "ask", "prompt": f"repeat context {PROMPT} {ANSWER}", "selection": CODEX}, remote=h.USER)
    assert ANSWER in settled(secret, h.USER)["answer"]
    sql(f"UPDATE conversations SET title='{TITLE}' WHERE owner_login='{h.USER}'")
    build = api(url + "/runs", {"kind": "build", "prompt": f"Fix it {PROMPT} HOLD:team", "feature_id": signin["id"],
                                "selection": CODEX}, remote=h.USER)
    until = time.monotonic() + 30
    while not (homes[h.USER] / "holds/team.started").exists():
        assert time.monotonic() < until, "the Build never started"
        time.sleep(.1)

    def seed(kind, status, delivery, feature=None, extra="", login=h.USER):
        """Work at a stage a fixture turn passes too quickly to be seen in."""
        return sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                VALUES ('{pid}','{login}','{TITLE}','DEV') RETURNING id)
            INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify,delivery,feature_id{',question' if extra else ''})
            SELECT id,'{kind}','{PROMPT}','{status}',now(),'true','true',{f"'{json.dumps(delivery)}'" if delivery else 'NULL'},
                {f"'{feature}'" if feature else 'NULL'}{f",'{extra}'" if extra else ''} FROM c RETURNING id""").splitlines()[0]

    def work(remote=None):
        return api("state?project=" + pid, remote=remote)["team_work"]

    def show(rows):
        return sorted(((w["by"], w["kind"], w["stage"], (w["feature"] or {}).get("number")) for w in rows), key=str)

    assert show(work()) == [(h.USER, "build", "building", signin["number"])], work()
    assert set(work()[0]) == {"by", "kind", "stage", "feature", "started_at"} and work(h.USER) == []
    assert set(work()[0]["feature"]) == {"id", "number", "title"}, work()
    stages = {"planning": "planning", "development": "building", "repair": "building", "checking": "review",
              "review": "review", "limited": "paused"}
    seeded = [seed("sprint", "blocked" if at == "limited" else "running", {"stage": at}, invoices["id"]) for at in stages]
    seeded.append(seed("build", "blocked", {"stage": "escalated", "agreed": True}))
    seeded.append(seed("build", "blocked", None, extra="Which one? " + PROMPT))
    seeded.append(seed("build", "blocked", None))  # over, and waiting for nobody
    # A plain Build at a usage limit goes on by itself.
    held = seed("build", "blocked", None)
    sql(f"UPDATE runs SET resume_at=now()+interval '1 hour' WHERE id='{held}'")
    seeded.append(held)
    want = sorted([(h.USER, "build", "building", signin["number"]), (h.USER, "mini-sprint", "waiting", None),
                   (h.USER, "build", "waiting", None), (h.USER, "build", "paused", None)]
                  + [(h.USER, "sprint", stage, invoices["number"]) for stage in stages.values()], key=str)
    assert show(work()) == want, work()
    if "--teammates-ui" not in sys.argv:
        # The conductor keeps trying these; the pages alone need them longer.
        sql("DELETE FROM runs WHERE status='running' AND id IN (" + ",".join(f"'{r}'" for r in seeded) + ")")
    print("✓ A teammate's Builds and Sprints show the person, the feature and the stage, and nothing without a feature", flush=True)

    # The owner's agents: names in a few characters, the work in PLN's and ADM's turns only.
    lookups = [{"kind": "decision", "number": int(new_number)}, {"kind": "decision", "number": int(old_number)},
               {"kind": "decision", "number": int(proposed_number)}, {"kind": "decision"},
               {"kind": "feature", "number": signin["number"]}, {"kind": "document", "number": draft["number"]},
               {"kind": "flag", "number": member_flag["number"]}, {"kind": "document", "number": guide["number"]}, {"query": "PRIVATE"}]
    given, answers = ask(None, "PLN", *lookups)
    # Readable, not told: an agent is given its own person's decisions and
    # nobody else's. A teammate's is looked up, and reads as reference.
    assert f"Current project decisions:\nWhole-project decisions:\n- Decision #{new_number} · Totals show two decimals\n" in given, given
    assert "Sessions last a week" not in given and "who decided" not in given, given
    assert "In progress by teammates. Plan around it" in given
    assert f"- {h.USER}: a Quick fix for Feature #{signin['number']} · Sign in, building, started " in given, given
    assert f"- {h.USER}: a Quick fix, waiting on them, started " in given, given
    replaced, before, accepted, listed, feature, document, noted, unnamed, _ = answers
    assert re.search(rf"By {re.escape(h.OWNER)} {DAY}\.", replaced) and re.search(
        rf"Decision #{old_number} · Totals are whole euros \(superseded\) · {re.escape(h.OWNER)} {DAY}", replaced), replaced
    assert re.search(rf"Decision #{new_number} · .*{re.escape(h.OWNER)} {DAY}", before), before
    assert re.search(rf"Not your person's decision: by {re.escape(h.USER)} {DAY}\. It is reference: this work follows "
                     r"its own person's decisions\.", accepted) and "accepted by" not in accepted, accepted
    assert "Sessions last a week" in accepted and "By " not in accepted, accepted
    assert re.search(rf"Decision #{proposed_number} · .*{re.escape(h.USER)} {DAY} · not your person's\n", listed), listed
    assert re.search(rf"Decision #{new_number} · .*{re.escape(h.OWNER)} {DAY}\n", listed), listed
    assert f"changed by {h.USER} " in feature and "In progress by teammates:\n- " + h.USER in feature, feature
    assert f"changed by {h.USER} via PLN " in document and f"changed by {h.USER} " in noted, (document, noted)
    assert "changed by" not in unnamed, unnamed
    admin, _ = ask(None, "ADM")
    assert "In progress by teammates" in admin, admin
    developer, _ = ask(None, "DEV")
    assert "In progress by teammates" not in developer and "Sessions last a week" not in developer, developer
    assert "Totals show two decimals" in developer, developer
    # The member's side of the same rule: their new chat, the note to their
    # running chat and their agent's lookup.
    own, (theirs, all_of_them) = ask(h.USER, "PLN", {"kind": "decision", "number": int(new_number)}, {"kind": "decision"})
    assert "In progress by teammates" not in own, own
    assert f"- Decision #{proposed_number} · Sessions last a week\n" in own, own
    assert "Totals show" not in own and "Totals are" not in own, own
    assert re.search(rf"Not your person's decision: by {re.escape(h.OWNER)} {DAY}\.", theirs) and "Totals show two decimals" in theirs
    assert re.search(rf"Decision #{new_number} · .* · not your person's\n", all_of_them), all_of_them
    assert not re.search(rf"Decision #{proposed_number} · .*not your person's", all_of_them), all_of_them
    print("✓ Agents are given their own person's decisions, read a teammate's as reference, "
          "and read who changed a record and what teammates have in hand", flush=True)

    # Every address the app reads, as the owner and as the outsider.
    def get(path, remote):
        conn = http.client.HTTPConnection("127.0.0.1", h.proxy_port() if remote else h.port, timeout=30)
        headers = {"host": h.HOST, "tailscale-user-login": remote, "x-forwarded-for": "100.64.0.50"} if remote else h.owner_headers()
        conn.request("GET", "/api/" + path, headers=headers)
        res = conn.getresponse()
        body = res.read().decode(errors="replace")
        conn.close()
        return res.status, body

    paths = set()
    for source in Path("src").rglob("*.rs"):
        paths |= set(re.findall(r'"/api/([a-z_\-/{}]+)"', source.read_text()))
    chat, held = build["conversation_id"], build["id"]
    fill = {"{id}": None, "{cid}": chat, "{doc}": draft["id"], "{revision}": "1", "{run}": held, "{project}": pid,
            "{thread}": chat, "{job}": held, "{batch}": held, "{machine}": held, "{number}": "1"}
    owned = {"runs": held, "projects": pid, "decisions": proposed, "research": held, "outputs": held}
    addresses = ["state", "state?project=" + pid, "state?conversation=" + chat, "state?run=" + held]
    for path in sorted(paths - {"events", "state"}):
        if "{}" in path or "{*" in path:
            continue
        for name, value in fill.items():
            path = path.replace(name, value or owned.get(path.split("/")[0], held))
        addresses.append(path)
    read = 0
    for path in addresses:
        status, body = get(path, None)
        read += status == 200
        assert not any(mark in body for mark in (PROMPT, ANSWER, TITLE)), (path, body[:600])
    for text in (given, *answers, admin, developer):
        assert not any(mark in text for mark in (PROMPT, ANSWER, TITLE)), text
    assert read >= 25, read
    for path in [a for a in addresses if a.startswith(("projects/", "runs/", "conversations/", "decisions/", "state"))]:
        status, body = get(path, OUTSIDER)
        assert not any(word in body for word in (PROMPT, ANSWER, TITLE, h.USER, "Sign in", "Invoice", "Totals")), (path, status, body[:600])
    get_outsider = json.loads(get("state?project=" + pid, OUTSIDER)[1])
    assert not get_outsider.get("team_work") and not get_outsider.get("decisions"), get_outsider
    api(url + "/plan", remote=OUTSIDER, status=404)
    print(f"✓ A marker in a teammate's prompt, answer and chat title is in none of {len(addresses)} addresses "
          f"({read} answered), tool results or built contexts; the outsider gets nothing", flush=True)

    if "--teammates-ui" in sys.argv:
        subprocess.run(["node", "tests/teammates.mjs", str(h.port), json.dumps({
            "project": pid, "signin": signin["id"], "invoices": invoices["id"], "draft": draft["id"], "stream": billing["id"],
            "user": h.USER, "owner": h.OWNER, "private": [PROMPT, ANSWER, TITLE]})], check=True)

    # Finished work leaves the list; what someone removed recorded keeps their name.
    (homes[h.USER] / "holds/team").touch()
    settled(build, h.USER, ("verified", "complete"))
    # The note to the member's running chat names their own change, and
    # nothing the owner decided meanwhile.
    decide("Totals are in cents")
    later, later_number = decide("Sessions last a month", remote=h.USER)
    told = settled(api(url + "/runs", {"kind": "ask", "prompt": "repeat context", "selection": CODEX,
                                       "conversation_id": secret["conversation_id"]}, remote=h.USER), h.USER)
    assert sql(f"SELECT session_reason FROM runs WHERE id='{told['id']}'") == "continued"
    assert f"- New whole-project decision: Decision #{later_number} · Sessions last a month" in told["answer"], told["answer"]
    assert not any(text in told["answer"] for text in ("Totals are", "Totals show", "Sessions last a week")), told["answer"]
    sql("DELETE FROM runs WHERE id IN (" + ",".join(f"'{r}'" for r in seeded) + ")")
    assert work() == [], work()
    api(url + "/members", {"login": h.USER, "role": "remove"})
    api(url + "/plan", remote=h.USER, status=403)
    status, body = get("state?project=" + pid, h.USER)
    assert not any(word in body for word in ("Sign in", "Invoice", "Totals")), (status, body[:600])
    assert one("features", signin["id"])["changed_by"] == h.USER and one("docs", draft["id"])["changed_by"] == h.USER + " via PLN"
    assert one("features", invoices["id"])["changed_by"] is None
    kept = {d["id"]: d["author"] for d in api("state?project=" + pid)["decisions"]}
    assert kept[proposed] == h.USER and kept[new] is None, kept
    given, (read,) = ask(None, "PLN", {"kind": "decision", "number": int(proposed_number)})
    assert "Sessions last a week" not in given and "In progress by teammates" not in given, given
    assert re.search(rf"Not your person's decision: by {re.escape(h.USER)} {DAY}\.", read), read
    print("✓ Someone removed sees nothing more, and what they recorded keeps their name", flush=True)
