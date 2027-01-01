"""Only run via integration.py, with its disposable host, database and providers."""
import base64
import json
import socket
from pathlib import Path
import subprocess
import uuid
from waiting import until


def archived(h, pid):
    """Recreate a long history and watch one batch of real closures."""
    with h.watching(login=h.OWNER) as owner:
        h.sql(f"""WITH archive AS (
                  INSERT INTO conversations(project_id,owner_login,title,role,updated_at)
                    SELECT '{pid}','local','Archived calculation '||n,'DEV',now()-interval '7 minutes'
                    FROM generate_series(1,501) n RETURNING id)
                INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
                  SELECT id,'ask','Check totals','Done','complete','Local','' FROM archive;
                -- The historical chats are already closed. Leave the last
                -- 32 for the worker to settle in a single batch.
                UPDATE conversations SET closed_at=updated_at WHERE id IN (
                    SELECT id FROM conversations WHERE project_id='{pid}'
                    AND title LIKE 'Archived calculation %' ORDER BY id LIMIT 469)""")
        # SQL tells the worker nothing, so it would look at its slow timer
        # only. Saving no change tells it, with a refresh of its own first.
        h.request("server/defaults", {})
        frames = b""
        owner.settimeout(10)
        while frames.count(b"refresh") < 2:
            data = owner.recv(4096)
            assert data
            frames += data
        # A refresh is sent after all 32 commits, never once per chat.
        assert h.sql(f"""SELECT count(*) FROM conversations WHERE project_id='{pid}'
            AND title LIKE 'Archived calculation %' AND closed_at IS NOT NULL""") == "501"
        owner.settimeout(.3)
        try:
            while data := owner.recv(4096):
                frames += data
        except socket.timeout:
            pass
        assert frames.count(b"refresh") == 2, frames
    print("✓ 32 closures in the 501-chat history produced one private refresh", flush=True)


def standstill(h, pid):
    """The host card needs no live model or seat."""
    sql = h.sql
    run, chat = sql(f"""WITH chat AS (
            INSERT INTO conversations(project_id,owner_login,title,role)
            VALUES ('{pid}','local','Check invoice totals','DEV') RETURNING id)
        INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,finished_at)
            SELECT id,'sprint','Check invoice totals','Local','','blocked',now() FROM chat
            RETURNING id,conversation_id""").splitlines()[0].split('|')
    sql(f"""INSERT INTO standstills(subject,run_id,kind,project_id,owner_login,audience,href,
                what,why,meanwhile,go_label,skip_label,stop_label)
            VALUES ('{run}','{run}','stopped_unit','{pid}','local','personal',
                '?project={pid}&review={run}', 'Sprint #1 · unit 2 stopped',
                'The invoice check ran out of disk space.', 'Unit 1 landed. Unit 3 waits for unit 2.',
                'Go on with unit 2','Leave it out','Stop the sprint')""")
    subprocess.run(["node", "tests/checkin.mjs", str(h.port),
                    json.dumps(dict(project=pid, standstill=run))], check=True)
    sql(f"DELETE FROM runs WHERE id='{run}'; DELETE FROM conversations WHERE id='{chat}'")


def check(h, project, fresh):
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

    standstill(h, pid)
    archived(h, pid)
    lead = {"provider": "codex", "workload": "medium"}
    stalled = wait(start("Handle discounts on imported invoices\nPLN_ESTIMATE REV_STALL",
                         kind="sprint", selection=lead, planner=lead, reviewer=lead), "blocked")
    assert stalled["delivery"]["stage"] == "stalled"
    assert len(stalled["outputs"]) == 4 and all(output.get("result_id") for output in stalled["outputs"])
    question = wait(start("Plan tax rounding\nCHECK_IN_QUESTION Should I round tax on each line or once on the invoice total?",
                          role="PLN"), "complete")
    # Keep the actual signal and replace the fixture prose with a small example.
    sql(f"""UPDATE runs SET created_at=now()-interval '16 minutes',
              started_at=now()-interval '15 minutes',finished_at=now()-interval '15 minutes'
              WHERE id='{stalled["id"]}';
            -- Keep the four files out of the default foreground chat on
            -- switch. Opening Review later must leave them all unread.
            UPDATE conversations SET updated_at=now()-interval '15 minutes'
              WHERE id='{stalled["conversation_id"]}';
            UPDATE runs SET prompt='Plan tax rounding for invoices with multiple line items.',
              answer=E'Two lines of $0.05 at 10% tax give different results.\\n\\n- **Per line** rounds each half-cent up to $0.01, for $0.02 in total.\\n- **Per invoice** adds the lines first and rounds to $0.01.',
              created_at=now()-interval '9 minutes', started_at=now()-interval '9 minutes',
              finished_at=now()-interval '8 minutes' WHERE id='{question["id"]}';
            UPDATE conversations SET updated_at=now()-interval '8 minutes'
              WHERE id='{question["conversation_id"]}'""")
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
    subprocess.run(["git", "-C", str(h.repo), "config", "--local", "remote.origin.url",
                    "git@github.com:example/calculator.git"], check=True)
    holds = Path(h.env["CODEX_HOME"]) / "holds"
    holds.mkdir(exist_ok=True)
    (holds / "checkin-answer.waiting").touch()
    fixture = dict(project=pid, other=other, active=active, draft=draft, question=question["conversation_id"],
                   releaseAnswer=str(holds / "checkin-answer"),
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
    activity(h, fresh)


def activity(h, fresh):
    """Deliveries and assignment priority in a project with an independent private history."""
    api, sql = h.request, h.sql
    workspace = api("projects", {"name": "Receipts", "path": str(Path(fresh["path"]).parent / "receipts"),
                                  "create": True, "verify": h.CHECK})
    path = Path(workspace["path"])
    for name in (".test-repository", "calculator.py"):
        (path / name).write_bytes((h.repo / name).read_bytes())
    h.commit_fixture(path)
    pid = workspace["id"]
    api(f"projects/{pid}/members", {"login": h.USER, "role": "user"})
    invitation, = api("state", remote=h.USER)["invitations"]
    api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)

    def turn(title, status="complete", kind="ask", role="PLN", asks=False, paused=False):
        question = "'Which month?'" if asks else "NULL"
        resume = "now()+interval '1 day'" if paused else "NULL"
        rid = sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role,lane)
            VALUES ('{pid}','local','{title}','{role}',1) RETURNING id)
            INSERT INTO runs(conversation_id,kind,prompt,answer,status,question,resume_at,finished_at,dev,verify,lane)
            SELECT id,'{kind}','{title}','Invoice report','{status}',{question},{resume},now(),'Local','',1
            FROM c RETURNING id""").splitlines()[0]
        return dict(id=rid, chat=sql(f"SELECT conversation_id FROM runs WHERE id='{rid}'"))

    question = turn("Check the date", "blocked", asks=True)
    pause = turn("Wait for quota", "blocked", paused=True)
    file = turn("Read the file")
    work = turn("Update the invoice", "verified", "build", "DEV")
    sql(f"""UPDATE runs SET status='verified' WHERE id='{work["id"]}';
        INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
            VALUES ('{file["id"]}','receipts.md','markdown','text/markdown','a',now()+interval '5 days');
        UPDATE unseen_results SET created_at=now()-interval '31 hours' WHERE project_id='{pid}';
        INSERT INTO runs(conversation_id,kind,prompt,answer,status,finished_at,dev,verify,lane)
            VALUES ('{file["chat"]}','ask','Summarize',repeat(E'More rows.\\n\\n',180),'complete',now(),'Local','',1)""")
    owner = api("attention")["activity"][pid]
    assert owner["result"]["total"] == 1 and owner["needs"]["total"] == owner["paused"]["total"] == 1, owner
    assert pid not in api("attention", remote=h.USER)["activity"]
    assert not api("state?project=" + pid, remote=h.USER)["agent_work"]
    receipt = sql(f"SELECT id FROM unseen_results WHERE run_id='{file['id']}'")
    api(f"conversations/{file['chat']}/seen", {"results": [receipt]}, remote=h.USER, status=404)
    api(f"conversations/{work['chat']}/seen", {"results": [receipt]})
    assert api("attention")["activity"][pid]["result"]["total"] == 1
    holds = Path(h.env["CODEX_HOME"]) / "holds"
    holds.mkdir(exist_ok=True)
    # Only the developer fixture waits for the browser to observe its seat.
    planner = Path(h.env["CLAUDE_CONFIG_DIR"]) / "holds"
    planner.mkdir(exist_ok=True)
    for kind in ("sprint", "build"):
        (planner / ("activity-" + kind)).touch()
    fixture = dict(project=pid, other=fresh["id"],
                   activity=dict(question=question, pause=pause, file=file, work=work, holds=str(holds)))
    subprocess.run(["node", "tests/checkin.mjs", str(h.port), json.dumps(fixture)], check=True, timeout=160)
    assert sql(f"SELECT count(*) FROM visible_activity WHERE project_id='{pid}' AND state='result'") == "0"
    late_mini(h, pid)


def late_mini(h, pid):
    """A real, separate mini checkout receives a Check in answer after the work is finished."""
    api, sql = h.request, h.sql
    proposal = {"kind": "mini-sprint", "request": "Correct the header.", "go": "Go."}
    encoded = base64.b64encode(json.dumps(proposal).encode()).decode()
    path = f"projects/{pid}/runs"
    provider = {"provider": "codex", "workload": "medium"}
    launch = api(path, {"kind": "ask", "role": "DEV", "lane": 1, "selection": provider, "request_id": str(uuid.uuid4()),
                        "prompt": "Tidy the header. Go.\nLAUNCH_FORM open64 " + encoded})
    started = h.wait_for(launch, "complete")
    assert "launch" in started, started["answer"]
    mini = started["launch"]["launched"]
    h.wait_for(mini, "verified", timeout=60)
    work, checkout, origin = mini["id"], mini["conversation_id"], launch["conversation_id"]
    assert checkout != origin
    hidden = f"SELECT lane IS NULL AND NOT agent_history_chat(c) FROM conversations c WHERE id='{checkout}'"
    linked = f"""SELECT launch_chat FROM chat_activity
        WHERE conversation_id='{checkout}' AND run_id='{work}' AND state='result' AND detail='work'"""
    assert sql(hidden) == "t" and sql(linked) == origin
    assert not sql(f"SELECT 1 FROM visible_activity WHERE run_id='{work}' AND state='result'")
    assert sql(f"SELECT chat_ready_to_close('{origin}') OR chat_ready_to_close('{checkout}')") == "f"
    qid = sql(f"""INSERT INTO questions(project_id,owner_login,role,conversation_id,run_id,position,topic,body)
        VALUES ('{pid}','local','DEV','{checkout}','{work}',1,'Header','Which heading?') RETURNING id""").splitlines()[0]
    assert sql(f"""SELECT conversation_id FROM chat_activity WHERE source_id='{qid}'
        AND state='needs' AND role='DEV' AND lane IS NULL""") == checkout
    api("questions/submit", {"id": str(uuid.uuid4()), "conversation": checkout,
        "answers": [{"id": qid, "version": 1, "comment": "Invoice number"}]})
    returned = until(lambda: sql(f"SELECT id FROM runs WHERE conversation_id='{checkout}' AND mini_return='{work}'"))
    h.wait_for({"id": returned, "conversation_id": checkout}, "complete")
    assert sql(f"SELECT lane IS NULL FROM runs WHERE id='{returned}'") == "t"
    assert sql(hidden) == "t" and sql(linked) == origin
    # A direct named message can still start a numbered history. It cannot
    # remove or reroute the prior delivery on its original launch.
    named = api(path, {"kind": "ask", "conversation_id": checkout, "lane": 1, "selection": provider,
                       "prompt": "Explain the new heading."})
    h.wait_for(named, "complete")
    assert sql(f"SELECT lane=1 AND agent_history_chat(c) FROM conversations c WHERE id='{checkout}'") == "t"
    assert sql(linked) == origin
    sql(f"""BEGIN;
        DELETE FROM unseen_results WHERE conversation_id='{checkout}';
        DO $$ BEGIN
            ASSERT chat_ready_to_close('{origin}');
            INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
                VALUES ('{returned}','late.md','markdown','text/markdown','a',now()+interval '5 days');
            ASSERT NOT chat_ready_to_close('{origin}');
            ASSERT NOT chat_ready_to_close('{checkout}');
        END $$;
        ROLLBACK;""")
    print("✓ Late mini answer stays in its unnumbered checkout, delivery stays with its launcher after named work", flush=True)
