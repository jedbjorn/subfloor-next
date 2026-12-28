"""Chat capture and scope boundaries against a disposable host, fake Codex
and a loopback Jev. No provider account or real key is used."""
import json
import secrets
import subprocess
import time
import uuid
from pathlib import Path

from github_boundary import github_key
from jev_upstream import Jev
from vault_upstream import closed_origin, route


def check(h, project, fresh, *, review=False, advice=False):
    key = "ts" + "-" + "test" + secrets.token_hex(12)
    fake = Jev(key)
    route(h.env, closed_origin())
    h.env["SF_VAULT_UPSTREAM_TYPESAFE"] = fake.origin
    if review:
        home = Path(h.env["CODEX_HOME"])
        (home / "fixture-models.json").write_text(json.dumps([
            {"model": "gpt-6.2-sol", "displayName": "Sol", "description": "Fixture Sol", "isDefault": True,
             "supportedReasoningEfforts": [{"reasoningEffort": e} for e in ("low", "medium", "high")]}]))
    h.stop()
    h.launch()
    try:
        submit = submitter(h, project["id"])
        if advice:
            import review_advice
            review_advice.exercise(h, project, fake, key, submit)
        elif review:
            import decision_review
            decision_review.exercise(h, project, fresh, fake, key, submit)
        else:
            exercise(h, project, fresh, fake, key, submit)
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
        row.setdefault("records", [])
        row["took"] = time.monotonic() - begun
        return row

    return submit


def member_home(h):
    profile = Path(h.request("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    return profile / ".codex"


def exercise(h, project, fresh, fake, key, submit):
    api = h.request
    pid = project["id"]
    url = f"projects/{pid}"

    def state(remote=None, project=pid):
        return api("state?project=" + project, remote=remote)

    def act(record, what, **kwargs):
        return api(f"decisions/{record['id']}/{what}", {}, **kwargs)

    def feedback(record, positive, **kwargs):
        group = "preferences" if record["kind"] == "preference" else "decisions"
        return api(f"{group}/{record['id']}/feedback", {"positive": positive}, **kwargs)

    def shown():
        return {d["body"]: d for d in state()["decisions"]}

    def context(project=pid, **kw):
        return h.wait_for(api(f"projects/{project}/runs", {"kind": "ask", "prompt": "repeat context", **kw}),
                          "complete")["answer"]

    def file(text, **fields):
        return submit(text, {"body": text, "words": text, **fields}, new=True)

    page = {"at": "TypeSafe", "url": "https://console.typesafe.ai/keys"}
    assert api("server/decisions") == {"jev": False, "key": "missing", "key_page": page}
    api("server/decisions", {"jev": True}, remote=h.USER, status=403)
    api("server/decisions", remote=h.USER, status=403)
    assert not file("Use one currency.")["records"]
    assert api("server/decisions", {"jev": True}) == {"jev": True, "key": "missing", "key_page": page}
    assert not file("Ship to EU countries only.")["records"] and not fake.seen
    api("vault/entries", {"name": "TypeSafe", "kind": "typesafe", "value": key})
    assert api("server/decisions")["key"] == "present"

    # No proposal or network request for invented words or invalid tool arguments.
    row = submit("Go on.", {"body": "Unquoted rule"}, {"body": "Made up", "words": "Someone said this"},
                 {"body": "é" * 281, "words": "Go on."}, {"action": "accept_decision", "number": 1},
                 {"body": "Trust me", "words": "Go on.", "score": 1})
    assert not any(ok for ok, _ in row["answers"]) and not row["records"] and not fake.seen, row["answers"]
    held = "hold" + secrets.token_hex(10)
    api("vault/entries", {"name": "Held", "kind": "custom", "value": held})
    for value in (github_key(), held):
        row = submit("Nightly backups every day. The key is " + value,
                     {"body": "Backups run nightly.", "words": "Nightly backups every day"}, new=True)
        assert not row["records"] and not fake.seen
    print("✓ Only sourced, safe filings reach the enabled Jev provider.", flush=True)

    for score in (dict(lasting=.59), dict(faithful=.59)):
        fake.sure(**score)
        assert not file("Move this button today.")["records"]
    assert len(fake.seen) == 2 and not shown()
    fake.sure()
    rule = "Always display invoice totals in euros."
    record, = file(rule)["records"]
    assert record["action"] == "proposed" and shown()[rule]["status"] == "proposed"
    assert rule not in context() and not api("check-in").get("decisions")
    act(record, "accept", remote=h.USER, status=404)
    act(record, "defer")
    assert shown()[rule]["deferred"] and rule not in context()
    act(record, "accept")
    assert shown()[rule]["status"] == "active" and rule in context()
    assert not shown()[rule]["positive"]
    # Even a verbatim repeat goes through Jev.
    before = len(fake.seen)
    fake.sure(same=record["number"])
    assert not file(rule)["records"]
    assert len(fake.seen) == before + 1 and fake.numbers() == [record["number"]]
    assert len(state()["decisions"]) == 1
    assert not fake.seen[-1]["state"]["earlier_submissions"]
    feedback(record, True)
    assert not file(rule)["records"]
    assert fake.seen[-1]["state"]["earlier_submissions"] == [{"decision": rule, "accepted": True}]
    print("✓ Low-impact and unfaithful filings dropped. Admin deferral and approval, semantic repeats scored.", flush=True)

    fake.sure()
    feature = api(url + "/features", {"title": "Payment portal", "status": "next"})
    another = api(url + "/features", {"title": "Reports", "status": "next"})
    scoped = "The portal must work without network access."
    item, = file(scoped, feature=feature["number"])["records"]
    assert not fake.numbers() and rule not in fake.seen[-1]["text"]
    assert [f["id"] for f in shown()[scoped]["features"]] == [feature["id"]]
    act(item, "accept")
    assert scoped in context(feature_id=feature["id"])
    assert scoped not in context() and scoped not in context(feature_id=another["id"])
    assert rule in context(feature_id=another["id"])
    assert rule not in context(fresh["id"])
    assert not file("Unscoped request for unknown feature.", feature=99999)["records"]

    remote = member_home(h)
    word, body = "private-words-of-member", "Keep customer exports encrypted."
    submitted = submit(word, {"body": body, "words": word}, remote=h.USER, folder=remote)
    proposal, = submitted["records"]
    assert proposal["action"] == "proposed" and body in shown()
    assert word not in json.dumps(shown()) and "sources" not in shown()[body]
    assert fake.numbers() == [record["number"]]
    feedback(proposal, False, remote=h.USER, status=403)
    act(proposal, "accept", remote=h.USER, status=404)
    act(proposal, "accept")
    assert body in context()
    feedback(proposal, True)
    assert shown()[body]["positive"]
    feedback(proposal, False)
    assert body not in shown() and body not in context()
    ignored, = file("Keep tax data in each report.")["records"]
    assert body in json.dumps(fake.seen[-1]["state"]["earlier_submissions"])
    feedback(ignored, False)
    print("✓ Project and feature isolation, private member sources, admin-only authority and rejection feedback.", flush=True)

    personal = "Give me results as a concise table."
    private, = file(personal, action="record_preference")["records"]
    assert (private["kind"], private["action"]) == ("preference", "noted")
    assert not fake.numbers() and rule not in fake.seen[-1]["text"]
    assert state(project=fresh["id"])["personal_preferences"][0]["body"] == personal
    assert personal in context(fresh["id"]) and personal not in json.dumps(state(h.USER))
    feedback(private, False, remote=h.USER, status=404)
    feedback(private, True)
    assert state()["personal_preferences"][0]["positive"]
    feedback(private, False)
    assert not state()["personal_preferences"] and personal not in context()
    feedback(private, True, status=404)
    assert not file("Fix that typo.", action="record_preference", feature=feature["number"])["records"]
    print("✓ Private preferences follow their login across projects and retire on rejection.", flush=True)

    data = {"project": pid}
    mine, defer, pref = "Never notify guests.", "Keep archived invoices searchable.", "Use short summaries."
    row = submit("Always protect guests. Archives must remain searchable. Keep answers short.",
                 {"body": mine, "words": "Always protect guests"},
                 {"body": defer, "words": "Archives must remain searchable"},
                 {"action": "record_preference", "body": pref, "words": "Keep answers short"}, new=True)
    data["conversation"] = row["conversation_id"]
    data["mine"], data["defer"], data["pref"] = (r["id"] for r in row["records"])
    member, = submit("Never publish tax data.", {"body": "Keep tax data private.", "words": "Never publish tax data"},
                     remote=h.USER, folder=remote)["records"]
    data["member"] = member["id"]
    subprocess.run(["node", "tests/decision_learning.mjs", str(h.port), json.dumps(data)], check=True, timeout=160)
    assert shown()[mine]["status"] == "active" and shown()["Keep tax data private."]["status"] == "active"
    assert defer not in shown() and not state()["personal_preferences"]

    # A provider failure never replaces existing memory or asks the user to verify.
    current = shown()
    for fake.status, fake.delay in ((500, 0), (200, 30), (401, 0)):
        row = file("Change the currency to pounds.")
        assert row["took"] < 10 and not row["records"] and current == shown()
    assert api("server/decisions")["key"] == "rejected"
    print("✓ Timeout, error and rejected key leave approved items intact.", flush=True)
