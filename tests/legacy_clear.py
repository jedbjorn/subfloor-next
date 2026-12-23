"""A clean slate for the decisions and flags a v1 import brought, on synthetic data only."""
import os
import re
import subprocess

from legacy import upload
from legacy_topup import export

LONG = "Because. " * 2000
RULES = [f"INSERT INTO shell_decisions(decision_id,decision,rationale,priority,feature_id) VALUES({n},'Made-up rule {n}.','Reason {n}.','M',{1 + n % 2})"
         for n in range(5, 25)]
FIRST = [*RULES, ("INSERT INTO shell_decisions(decision_id,decision,rationale,priority,feature_id) VALUES(25,'Long rule.',?,'M',1)", (LONG,))]
# v1 moves on: one removed here changes, one kept here changes, one is new.
NEWER = [*FIRST, "UPDATE shell_decisions SET decision='Made-up rule 9, changed in v1.' WHERE decision_id=9",
         "INSERT INTO shell_decisions(decision_id,decision,rationale,priority,feature_id) VALUES(26,'New in v1.','Later.','M',1)",
         "UPDATE flags SET description='Repair the fixture index. More from v1.' WHERE flag_id=1"]
# Flags 1 and 2 come with the fixture: one open, one resolved, both on feature 1.
FLAGS = [("INSERT INTO flags(flag_id,display_name,description,priority,feature_id,resolved) VALUES(?,?,?,?,?,?)", row) for row in (
    (10, "Made-up leak", "It grows.", "High", 1, 0), (11, "Made-up drift", "It moves.", "Medium", 2, 0),
    (12, "Made-up noise", "It hums.", "Low", None, 0), (13, "Made-up gap", "It was closed.", "Medium", 2, 1),
    (14, "Made-up log", "log line\n" * 3000, "High", 1, 0), (15, "Made-up wobble", "It wobbles.", "Low", 2, 0))]
LATER = [*FLAGS, "UPDATE flags SET description='It moves. More from v1.' WHERE flag_id IN (10,11)",
         "INSERT INTO flags(flag_id,display_name,description,priority,feature_id) VALUES(16,'New in v1','Later.','Medium',1)"]
TABLES = ("streams", "features", "documents", "flags", "project_skills", "conversations")


def check(host, root):
    call, sql = host.request, host.sql
    files = root.parent / "clear"
    first, newer = export(files, "first", *FIRST), export(files, "newer", *NEWER)

    def project(name):
        return call("projects", {"path": str(root.parent / name), "create": True})["id"]

    def bring(pid, content, query=""):
        base = f"projects/{pid}/legacy/"
        token = upload(host, base + "preview" + query, content)["token"]
        return upload(host, base + "import" + query, content, token=token)

    def rows(table, pid):
        return sql(f"SELECT count(*)||':'||coalesce(md5(string_agg(t::text,'' ORDER BY t::text)),'') FROM {table} t WHERE project_id='{pid}'")

    def everything(pid):
        ledger = sql(f"""SELECT md5(string_agg(l::text||coalesce(n::text,''),'' ORDER BY l.kind,l.source_id)) FROM legacy_items l
            JOIN legacy_imports i ON i.id=l.import_id LEFT JOIN legacy_numbers n USING(import_id,kind,source_id) WHERE i.project_id='{pid}'""")
        return [ledger, *(rows(t, pid) for t in (*TABLES, "decisions", "decision_submissions", "legacy_imports"))]

    def left(pid):
        found = sql(f"""SELECT coalesce(string_agg(l.source_id::text,',' ORDER BY l.source_id),'') FROM decisions d
            JOIN legacy_items l ON l.kind='decision' AND l.id=d.id WHERE d.project_id='{pid}'""")
        return [int(n) for n in found.split(",") if n]

    def cli(command, *args, code=0):
        done = subprocess.run(["scripts/subfloor", "cli", command, *map(str, args)],
                              env=host.env, capture_output=True, text=True, timeout=60)
        assert done.returncode == code, (done.stdout, done.stderr)
        for text in ("Made-up", "Long rule", "Because.", "Our own", "New in v1"):
            assert text not in done.stdout + done.stderr, text
        return done.stdout + done.stderr

    # ---- A project at work, beside one that keeps its import
    pid, other = project("cleared"), project("not-cleared")
    url, path = f"projects/{pid}", f"projects/{pid}/legacy/clear-decisions"
    assert "no import from v1" in call(path, {}, status=409)["error"]
    at = {(i["kind"], i["source_id"]): i["id"] for i in bring(pid, first)["items"]}
    bring(other, first)
    ruling = lambda n: at["decision", n]
    call(f"decisions/{ruling(2)}/accept", {})
    call(f"decisions/{ruling(5)}/filing", {"later": True})
    call(f"decisions/{ruling(6)}/filing", {"features": [at["feature", 2]]})
    sql(f"UPDATE decisions SET status='obsolete' WHERE id='{ruling(7)}'")
    own = call(url + "/decisions", {"body": "Our own rule."})["id"]
    replacement = call(url + "/decisions", {"body": "Our own replacement.", "supersedes": ruling(2)})["id"]
    # Jev's history: one turned down, and one that repeated an imported ruling.
    refused = sql(f"INSERT INTO decisions(project_id,author,body,status) VALUES('{pid}','local','Our own, refused.','obsolete') RETURNING id").split()[0]
    sql(f"""INSERT INTO decision_submissions(project_id,login,body,decision_id,relation,refers_to,unjudged,outcome,ended) VALUES
        ('{pid}','local','Our own, refused.','{refused}','new',NULL,'off','asked','refused'),
        ('{pid}','local','Made-up rule 8.',NULL,'same','{ruling(8)}',NULL,'same',NULL)""")
    sql(f"INSERT INTO conversations(project_id,owner_login,title,role) VALUES('{pid}','local','Build it','DEV')")
    call(url + "/members", {"login": host.USER, "role": "admin"})
    invitation = call("state", remote=host.USER)["invitations"][0]
    call("invitations/" + invitation["id"], {"action": "join"}, remote=host.USER)

    # ---- The owner only, and a preview saves nothing
    before, beside = everything(pid), everything(other)
    call(path, {}, remote=host.USER, status=403)
    masked = files / "masked"
    masked.mkdir(mode=0o700)
    agent = subprocess.run([host.env.get("SF_CLI", "target/debug/sf"), "clear-v1-decisions", pid], capture_output=True, text=True,
                           env={**os.environ, "SF_PORT": str(host.port), "SF_STATE": str(masked)}, timeout=60)
    assert agent.returncode == 1 and "403" in agent.stderr, agent.stderr
    shown = cli("clear-v1-decisions", pid)
    assert "19 untouched decisions from v1 would go, 18 proposed and 1 superseded." in shown, shown
    assert "Kept: 5 from v1" in shown and "and 3 made in Next" in shown, shown
    assert "feature link of 19 decisions" in shown and '"V1 decision #25"' in shown, shown
    token = re.search(r"--confirm ([0-9a-f]{64})", shown).group(1)
    preview = call(path, {})
    assert (preview["state"], preview["proposed"], preview["superseded"], preview["token"]) == ("preview", 18, 1, token)
    assert everything(pid) == before

    # ---- A stale or foreign token removes nothing
    call(path, {"confirm": token}, remote=host.USER, status=403)
    call(f"projects/{other}/legacy/clear-decisions", {"confirm": token}, status=409)
    call(path, {"confirm": "0" * 64}, status=409)
    call(f"decisions/{ruling(10)}/accept", {})
    assert "Preview again" in cli("clear-v1-decisions", pid, "--confirm", token, code=1)
    assert ruling(10) in {d["id"] for d in call("state?project=" + pid)["decisions"]}

    # ---- Confirmed: exactly the untouched ones go
    before, record = everything(pid), call(url + "/decisions/record")
    plan = call(url + "/plan")
    token = call(path, {})["token"]
    done = cli("clear-v1-decisions", pid, "--confirm", token)
    assert "18 untouched decisions from v1 removed, 17 proposed and 1 superseded." in done and "Kept: 6 from v1" in done, done
    assert left(pid) == [2, 5, 6, 7, 8, 10]
    assert {own, replacement, refused} <= set(sql(f"SELECT id FROM decisions WHERE project_id='{pid}'").split())
    after = everything(pid)
    assert after[1:len(TABLES) + 1] == before[1:len(TABLES) + 1], "everything else from the import stays"
    assert rows("decision_submissions", pid) == before[-2] and call(url + "/decisions/record") == record
    assert call(url + "/plan") == plan
    assert everything(other) == beside
    assert sql(f"SELECT count(*) FROM decision_numbers WHERE project_id='{pid}'") == "9"
    receipt = call(f"{url}/legacy/report")["receipt"]
    gone = next(i for i in receipt["items"] if i["kind"] == "decision" and i["source_id"] == 9)
    assert gone["title"] == "Removed in Next" and "next" not in gone
    assert "no untouched decisions" in cli("clear-v1-decisions", pid) and call(path, {})["token"] is None
    call(path, {"confirm": token}, status=409)
    call(f"decisions/{ruling(8)}/accept", {})
    print("✓ Clean slate: preview, exactly the untouched imported decisions, touched, own and other projects' stay, Jev's history, owner only", flush=True)

    # ---- A newer export brings what is new, and none of them back
    shown = cli("import-v1", pid, files / "newer.json")
    assert "1 new, 1 updated, 0 kept as they are in Next" in shown and "18 decisions removed in Next stay removed." in shown, shown
    cli("import-v1", pid, files / "newer.json", "--confirm", re.search(r"--confirm ([0-9a-f]{64})", shown).group(1))
    assert left(pid) == [2, 5, 6, 7, 8, 10, 26]
    # Only when asked, from the same file too, each once and with its own ID.
    shown = cli("import-v1", pid, files / "newer.json", "--decisions-again")
    assert "18 new, 0 updated" in shown and "stay removed" not in shown, shown
    token = re.search(r"--confirm ([0-9a-f]{64})", shown).group(1)
    call(url + "/legacy/import", {}, status=400)
    upload(host, url + "/legacy/import", newer, 409, token)
    cli("import-v1", pid, files / "newer.json", "--decisions-again", "--confirm", token)
    cli("import-v1", pid, files / "newer.json", "--decisions-again", "--confirm", token)
    assert left(pid) == [1, 2, 3, *range(5, 27)]
    assert sql(f"SELECT status||':'||(body LIKE '%changed in v1%') FROM decisions WHERE id='{ruling(9)}'") == "proposed:true"
    assert sql(f"SELECT status FROM decisions WHERE id='{ruling(1)}'") == "superseded"
    assert sql(f"SELECT count(*) FROM documents WHERE project_id='{pid}' AND title='V1 decision #25'") == "1"
    receipt = call(f"{url}/legacy/report")["receipt"]
    numbers = {i["source_id"]: i["next"]["number"] for i in receipt["items"] if i["kind"] == "decision"}
    assert numbers[9] == int(sql(f"SELECT number FROM decision_numbers WHERE decision_id='{ruling(9)}'"))
    assert call(path, {})["proposed"] == 18, "what came back, and the new one, can go again"
    print("✓ A newer export leaves removed decisions out, and brings them back only when asked", flush=True)

    # ---- An import from before digests, mostly decisions, is still known
    old = project("cleared-old")
    bring(old, first)
    sql(f"UPDATE legacy_items l SET digest=NULL FROM legacy_imports i WHERE i.id=l.import_id AND i.project_id='{old}'")
    sql(f"DELETE FROM legacy_items l USING legacy_imports i WHERE i.id=l.import_id AND i.project_id='{old}' AND l.kind='document' AND l.source_id>6")
    clear = f"projects/{old}/legacy/clear-decisions"
    call(clear, {"confirm": call(clear, {})["token"]})
    assert left(old) == []
    slim = [*NEWER, "DELETE FROM documents WHERE document_id>6"]
    assert bring(old, export(files, "slim", *slim))["topup"]["removed"] == 24 and left(old) == [26]

    # ---- A pristine import can still be undone, with or without a top-up
    pristine = project("cleared-pristine")
    for again in (False, True):
        bring(pristine, first)
        clear, base = f"projects/{pristine}/legacy/clear-decisions", f"projects/{pristine}/legacy/"
        assert call(clear, {"confirm": call(clear, {})["token"]})["superseded"] == 1
        assert left(pristine) == [] and call(base + "report")["receipt"]["can_undo"]
        if again:
            assert bring(pristine, newer)["can_undo"] and left(pristine) == [26]
        receipt = call(base + "report")["receipt"]
        assert call(base + "undo", {"id": receipt["id"]})["state"] == "undone"
        assert not any(call(f"projects/{pristine}/plan").values())
        call(clear, {}, status=409)
    assert everything(other) == beside
    print("✓ After a clean slate, an old import takes a newer export and a pristine one can be undone", flush=True)
    flags(host, root)


def flags(host, root):
    """Every flag from v1 goes, but for the ones named, and none comes back."""
    call, sql = host.request, host.sql
    files = root.parent / "clear"
    first, later = export(files, "flags", *FLAGS), export(files, "flags-later", *LATER)

    def project(name):
        return call("projects", {"path": str(root.parent / name), "create": True})["id"]

    def bring(pid, content, query=""):
        base = f"projects/{pid}/legacy/"
        token = upload(host, base + "preview" + query, content)["token"]
        return upload(host, base + "import" + query, content, token=token)

    def everything(pid):
        rows = [sql(f"SELECT count(*)||':'||coalesce(md5(string_agg(t::text||xmin::text,'' ORDER BY t::text)),'') FROM {t} t WHERE project_id='{pid}'")
                for t in ("streams", "features", "documents", "decisions", "decision_numbers", "project_skills", "conversations", "planning_counters", "flags", "flag_numbers", "legacy_imports")]
        ledger = sql(f"""SELECT md5(string_agg(l::text||coalesce(n::text,''),'' ORDER BY l.kind,l.source_id)) FROM legacy_items l
            JOIN legacy_imports i ON i.id=l.import_id LEFT JOIN legacy_numbers n USING(import_id,kind,source_id) WHERE i.project_id='{pid}'""")
        return [*rows, ledger]

    def left(pid):
        """The v1 numbers that still have a flag, and the numbers of all flags."""
        found = sql(f"""SELECT coalesce(string_agg(l.source_id::text,',' ORDER BY l.source_id),'') FROM flags f
            JOIN legacy_items l ON l.kind='flag' AND l.id=f.id WHERE f.project_id='{pid}'""")
        return [int(n) for n in found.split(",") if n]

    def cli(*args, code=0, names=()):
        done = subprocess.run(["scripts/subfloor", "cli", *map(str, args)], env=host.env, capture_output=True, text=True, timeout=60)
        assert done.returncode == code, (done.stdout, done.stderr)
        shown = done.stdout + done.stderr
        for text in ("Made-up leak", "Made-up drift", "Made-up noise", "Made-up gap", "Made-up log", "Made-up wobble", "Our own", "It "):
            assert (text in shown) == (text in names) or text == "It " and "It may still" in shown, (text, shown)
        return shown

    pid, other = project("flags-cleared"), project("flags-not-cleared")
    url, path = f"projects/{pid}", f"projects/{pid}/legacy/clear-flags"
    assert "no import from v1" in call(path, {}, status=409)["error"]
    at = {(i["kind"], i["source_id"]): i["id"] for i in bring(pid, first)["items"]}
    bring(other, first)
    plan = lambda: call(url + "/plan")
    flag = lambda source: next(f for f in plan()["flags"] if f["id"] == at["flag", source])
    number = {source: flag(source)["number"] for source in (1, 2, 10, 11, 12, 13, 14, 15)}

    # ---- Moved, reprioritised, resolved, added to: these go too
    def change(source, **fields):
        f = flag(source)
        call(url + "/flags", {**{k: f[k] for k in ("id", "revision", "title", "body", "feature_id", "resolved")}, **fields})
    change(11, feature_id=at["feature", 1])
    change(12, priority="high")
    change(13, body="It was closed. Added here.")
    change(15, resolved=True)
    own = call(url + "/flags", {"title": "Our own", "body": "Found here.", "feature_id": at["feature", 1]})["number"]
    call(url + "/flags", {"title": "Our own, unlinked"})
    chat = sql(f"INSERT INTO conversations(project_id,owner_login,title,role) VALUES('{pid}','local','Build it','DEV') RETURNING id").split()[0]
    # A delivery's own flag, and work under way on a feature with imported ones.
    run = sql(f"INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,feature_id,finished_at) VALUES('{chat}','build','x','complete','local','true','{at['feature', 1]}',now()) RETURNING id").split()[0]
    raised = sql(f"INSERT INTO flags(project_id,feature_id,title,body,priority) VALUES('{pid}','{at['feature', 1]}','Our own finding','x','low') RETURNING id").split()[0]
    sql(f"INSERT INTO delivery_flags VALUES('{run}','our own finding','{raised}')")
    call(url + "/members", {"login": host.USER, "role": "admin"})
    call("invitations/" + call("state", remote=host.USER)["invitations"][0]["id"], {"action": "join"}, remote=host.USER)

    # ---- The owner only. The preview names the ones to keep and saves nothing
    before, beside = everything(pid), everything(other)
    call(path, {}, remote=host.USER, status=403)
    keep = f"{number[10]},{number[2]}"
    named = ("Made-up leak",)
    shown = cli("clear-v1-flags", pid, "--keep", keep, names=named)
    assert "6 flags from v1 would go, 4 open and 2 resolved. 4 of them were changed in Next." in shown, shown
    assert "Kept: 3 flags made in Next, and 2 you named:" in shown, shown
    assert f"  #{number[10]} · Made-up leak (open)\n" in shown and f"  #{number[2]} · Validate search results (resolved)\n" in shown, shown
    assert '"V1 flag #14"' in shown and "At work" not in shown, shown
    token = re.search(rf"  --keep {keep} --confirm ([0-9a-f]{{64}})", shown).group(1)
    preview = call(path, {"keep": [number[2], number[10], number[10]]})
    assert preview["token"] == token and [k["number"] for k in preview["keep"]] == sorted((number[2], number[10])), preview
    assert (preview["open"], preview["resolved"], preview["touched"], preview["own"]) == (4, 2, 4, 3)
    refused = cli("clear-v1-flags", pid, "--keep", f"{keep},998,999", code=1)
    assert "no flag #998, #999" in refused, refused
    call(path, {"keep": [0]}, status=400)
    assert call(path, {"keep": [own]})["keep"] == [{"number": own, "title": "Our own", "resolved": False}]
    assert everything(pid) == before
    sql(f"UPDATE runs SET status='running',finished_at=NULL WHERE id='{run}'")
    assert [f["number"] for f in call(path, {})["active"]] == [f["number"] for f in plan()["features"] if f["id"] == at["feature", 1]]
    assert "At work on a feature with some of these" in cli("clear-v1-flags", pid)
    sql(f"UPDATE runs SET status='complete',finished_at=now() WHERE id='{run}'")

    # ---- The token is for these flags, as they read, and this keep list
    call(path, {"confirm": token, "keep": [number[2], number[10]]}, remote=host.USER, status=403)
    call(path, {"confirm": token}, status=409)
    call(path, {"confirm": token, "keep": [number[10]]}, status=409)
    call(path, {"confirm": token, "keep": [number[2], number[10], own]}, status=409)
    call(f"projects/{other}/legacy/clear-flags", {"confirm": token, "keep": [number[2], number[10]]}, status=409)
    change(1, priority="low")
    assert "Preview again" in cli("clear-v1-flags", pid, "--keep", keep, "--confirm", token, code=1)
    assert left(pid) == [1, 2, 10, 11, 12, 13, 14, 15]

    # ---- Confirmed: exactly those go. What stays is the same row, number and all
    stay = f"SELECT string_agg(f::text||f.xmin::text||n::text||n.xmin::text,'' ORDER BY n.number) FROM flags f JOIN flag_numbers n ON n.flag_id=f.id WHERE f.project_id='{pid}'"
    kept = f"{stay} AND n.number IN ({keep},{','.join(str(f['number']) for f in plan()['flags'] if f['id'] not in at.values())})"
    same, before, record = sql(kept), everything(pid), plan()
    revision = f"SELECT plan_revision FROM projects WHERE id='{pid}'"
    was = int(sql(revision))
    token = call(path, {"keep": [number[2], number[10]]})["token"]
    done = cli("clear-v1-flags", pid, "--keep", keep, "--confirm", token, names=named)
    assert "6 flags from v1 removed, 4 open and 2 resolved. 5 of them were changed in Next." in done and "Kept: 3 flags" in done, done
    assert left(pid) == [2, 10] and sql(stay) == same
    assert everything(pid)[:8] == before[:8] and everything(other) == beside, "everything else stays"
    after = plan()
    assert {k: v for k, v in after.items() if k != "flags"} == {k: v for k, v in record.items() if k != "flags"}
    assert after["flags"] == [f for f in record["flags"] if f["id"] in (at["flag", 2], at["flag", 10]) or f["id"] not in at.values()]
    assert int(sql(revision)) == was + 1, "an open launch form is confirmed again"
    assert sql(f"SELECT count(*) FROM delivery_flags WHERE flag_id='{raised}'") == "1"
    receipt = {i["source_id"]: i for i in call(f"{url}/legacy/report")["receipt"]["items"] if i["kind"] == "flag"}
    assert receipt[1]["title"] == "Removed in Next" and "next" not in receipt[1]
    assert receipt[10]["title"] == "Made-up leak" and receipt[10]["next"]["number"] == number[10]
    call(path, {"confirm": token, "keep": [number[2], number[10]]}, status=409)
    call(path, {"keep": [number[1]]}, status=400)
    assert "no flags from v1 to remove" in cli("clear-v1-flags", pid, "--keep", keep, names=named)
    assert call(url + "/flags", {"title": "Our own, after"})["number"] == max(f["number"] for f in record["flags"]) + 1
    print("✓ Clean slate for flags: open, resolved and changed ones go; the named, own and other projects' stay as they were, owner only", flush=True)

    # ---- A newer export: a new flag comes, a kept one is updated, none comes back
    shown = cli("import-v1", pid, files / "flags-later.json", "--decisions-again")
    assert "1 new, 1 updated, 0 kept as they are in Next" in shown and "6 flags removed in Next stay removed." in shown, shown
    assert upload(host, url + "/legacy/preview", later)["topup"]["removed_flags"] == 6
    report = bring(pid, later)
    assert report["topup"]["removed_flags"] == 6 and "removed" not in report["topup"] and left(pid) == [2, 10, 16]
    assert sum(report["topup"][k] for k in ("new", "updated", "kept", "unchanged", "removed_flags")) == len(report["items"])
    assert flag(10)["body"].endswith("More from v1.") and flag(10)["number"] == number[10]
    shown = call(path, {})
    assert (shown["open"], shown["resolved"], shown["touched"]) == (2, 1, 0), "an update from v1 is no change made here"
    call(path, {"confirm": shown["token"]})
    assert left(pid) == [] and bring(pid, export(files, "flags-last", *LATER, "UPDATE flags SET description='Again.'"))["topup"]["new"] == 0
    assert left(pid) == []

    # ---- An import that can still be undone still can, with the decisions gone too
    pristine = project("flags-pristine")
    clear, base = f"projects/{pristine}/legacy/clear-flags", f"projects/{pristine}/legacy/"
    for one in (True, False):
        bring(pristine, first)
        keep = [next(f["number"] for f in call(f"projects/{pristine}/plan")["flags"] if f["title"] == "Made-up leak")] if one else []
        assert call(clear, {"keep": keep, "confirm": call(clear, {"keep": keep})["token"]})["touched"] == 0
        assert left(pristine) == ([10] if one else [])
        both = base + "clear-decisions"
        call(both, {"confirm": call(both, {})["token"]})
        receipt = call(base + "report")["receipt"]
        assert receipt["can_undo"]
        if one:
            assert bring(pristine, later)["can_undo"] and left(pristine) == [10, 16]
        assert call(base + "undo", {"id": receipt["id"]})["state"] == "undone"
        assert not any(call(f"projects/{pristine}/plan").values())
        call(clear, {}, status=409)
    assert everything(other) == beside
    print("✓ A newer export leaves removed flags out, and a pristine import can still be undone", flush=True)
