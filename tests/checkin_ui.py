"""Only run via integration.py, with its disposable host, database and providers."""
import json
from pathlib import Path
import subprocess


def check(h, project, fresh, root):
    api, wait, sql = h.request, h.wait_for, h.sql
    pid, other = project["id"], fresh["id"]
    url = f"projects/{pid}"
    api(url, {**project, "mode": "small"})
    api(f"projects/{other}", {**fresh, "name": "Invoice export"})
    (Path(fresh["path"])/".test-repository").write_text("Subfloor integration test")
    (Path(api("connections/profile", {"login": h.USER})["home"])/"connected").touch()
    api(f"projects/{other}/members", {"login": h.USER, "role": "user"})
    invitation, = api("state", remote=h.USER)["invitations"]
    api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)

    def start(prompt, project_id=pid, **options):
        return api(f"projects/{project_id}/runs", {"kind": "ask", "prompt": prompt, **options})

    lead = {"provider": "codex", "workload": "medium"}
    stalled = wait(start("Handle discounts on imported invoices\nPLN_ESTIMATE REV_STALL",
                         kind="sprint", selection=lead, planner=lead, reviewer=lead), "blocked")
    assert stalled["delivery"]["stage"] == "stalled"
    question = wait(start("Plan tax rounding\nCHECK_IN_QUESTION Should I round tax on each line or once on the invoice total?",
                          role="PLN"), "complete")
    # Keep the actual signal and replace the fixture prose with a small example.
    sql(f"""UPDATE runs SET created_at=now()-interval '16 minutes',
              started_at=now()-interval '15 minutes',finished_at=now()-interval '15 minutes'
              WHERE id='{stalled["id"]}';
            UPDATE runs SET prompt='Plan tax rounding for invoices with multiple line items.',
              answer=E'Two lines of $0.05 at 10% tax give different results.\\n\\n- **Per line** rounds each half-cent up to $0.01, for $0.02 in total.\\n- **Per invoice** adds the lines first and rounds to $0.01.',
              created_at=now()-interval '9 minutes', started_at=now()-interval '9 minutes',
              finished_at=now()-interval '8 minutes' WHERE id='{question["id"]}';
            UPDATE conversations SET updated_at=now()-interval '8 minutes'
              WHERE id='{question["conversation_id"]}';
            WITH archive AS (
              INSERT INTO conversations(project_id,owner_login,title,role,updated_at)
                SELECT '{pid}','local','Archived calculation '||n,'DEV',now()-interval '7 minutes'
                FROM generate_series(1,501) n RETURNING id)
            INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
              SELECT id,'ask','Check totals','Done','complete','Local','' FROM archive""")
    assert question["conversation_id"] not in [c["id"] for c in api("state")["conversations"]]
    # Provide context in the other project and a plain conversational question.
    sql(f"""WITH topics AS (
              INSERT INTO conversations(project_id,owner_login,title,role,updated_at)
                SELECT '{other}','local',title,'DEV',now()-age*interval '1 minute'
                FROM (VALUES ('Check the CSV layout',2), ('Currency formatting',18),
                             ('Group invoices by client',35), ('Print preview',51)) t(title,age)
                RETURNING id,title,updated_at)
            INSERT INTO runs(conversation_id,kind,prompt,answer,status,created_at,finished_at,dev,verify)
              SELECT id,'ask',title,
                E'The export includes one row per invoice.\\n\\n| Column | Example |\\n| --- | --- |\\n| Invoice | INV-042 |\\n| Subtotal | 95.00 |\\n| Tax | 9.50 |\\n| Total | 104.50 |\\n\\nAnything else?',
                'complete',updated_at,updated_at,'Local','' FROM topics""")
    draft = sql(f"SELECT id FROM conversations WHERE project_id='{other}' ORDER BY updated_at DESC LIMIT 1")
    active = start("Long running export check", other, role="ADM")
    h.await_input(active, lambda row: row["input_open"] and row["live_message"])
    sql(f"""UPDATE conversations SET title='Check the export environment'
              WHERE id='{active["conversation_id"]}'""")
    # One hosted origin and one local checkout. Status reads the metadata without a fetch.
    subprocess.run(["git", "-C", str(root), "config", "--local", "remote.origin.url",
                    "git@github.com:example/calculator.git"], check=True)
    fixture = dict(project=pid, other=other, active=active, draft=draft, question=question["conversation_id"],
                   stalled=stalled["id"], socket=str(h.state / "proxy-port"), host=h.HOST, login=h.USER)
    subprocess.run(["node", "tests/checkin.mjs", str(h.port), json.dumps(fixture)], check=True)

    # Recent issues to dismiss: three failed turns and one of the server's DevOps.
    api(url, {**project, "mode": "small"})
    api(f"projects/{other}", {**fresh, "name": "Invoice export"})
    sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              SELECT nullif(p,'')::uuid,'local',title,role
              FROM (VALUES ('{pid}','Export totals','DEV'), ('{other}','Print layout','DEV'),
                           ('{pid}','Tax rounding','REV'), ('','Add a test machine','OPS')) t(p,title,role)
              RETURNING id,title)
            INSERT INTO runs(conversation_id,kind,prompt,answer,status,progress,finished_at,dev,verify)
              SELECT id,'ask',title,'','failed','The check failed.',now(),'Local','' FROM c""")
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--dismiss-issues", json.dumps({"project": pid})], check=True)
