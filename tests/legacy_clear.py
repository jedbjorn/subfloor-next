"""A clean slate for decisions a v1 import brought, on synthetic data only."""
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
