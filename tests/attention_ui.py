"""Only run via integration.py --attention-ui, with its disposable host and database."""
import datetime
import json
import subprocess
from pathlib import Path


def check(h, project, fresh):
    api, sql = h.request, h.sql
    config = Path(h.env["CLAUDE_CONFIG_DIR"])
    expires = config / "fixture-expires"

    def browser(phase, **extra):
        fixture = dict(project=project["id"], socket=str(h.state / "proxy-port"), host=h.HOST,
                       member=h.USER, **extra)
        subprocess.run(["node", "tests/attention.mjs", str(h.port), phase, json.dumps(fixture)],
                       check=True, timeout=180)

    def sign_in_ends(delta):
        at = datetime.datetime.now(datetime.timezone.utc) + delta
        expires.write_text(at.strftime("%Y-%m-%dT%H:%M:%S.000Z"))
        # Opening Connections checks again and refreshes the polled copy.
        assert api("connections")["claude_expires"]

    def items(**kw):
        return [(i["area"], i["source"], i["level"]) for i in api("attention", **kw)["items"]]

    try:
        assert items() == []
        browser("clear")

        # A running turn in Calculator: blue when nothing outranks it.
        sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                  VALUES ('{project["id"]}','local','Long check','DEV') RETURNING id)
                INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify)
                  SELECT id,'ask','Long check','running',now(),'Local','' FROM c""")
        assert api("project-badges")[project["id"]] == "running"
        browser("running")

        sign_in_ends(datetime.timedelta(days=3))
        assert items() == [("connections", "claude-sign-in", "amber")]
        assert 47 * 3600000 < api("attention")["refresh_in"] <= 48 * 3600000
        browser("amber")

        sign_in_ends(datetime.timedelta(hours=12))
        assert items() == [("connections", "claude-sign-in", "red")]
        # A member never sees the owner's sign-in.
        assert items(remote=h.USER) == []
        browser("red")
        browser("member")

        expires.unlink()
        api("connections")
        soon = (datetime.date.today() + datetime.timedelta(days=5)).isoformat()
        api("vault/entries", {"name": "Deploy hook", "kind": "custom", "value": "examplepassword-0029",
                              "expires_at": soon})
        assert items() == [("vault", "vault-unprotected", "amber"), ("vault", "vault-expiry", "amber")]
        api("vault/without", {})
        assert items() == [("vault", "vault-expiry", "amber")]
        api("vault/entries", {"name": "Fresh deploy", "kind": "custom", "value": "examplepassword-0030",
                              "project_id": fresh["id"], "expires_at": soon})
        scoped = api("attention")["items"]
        assert {"area": "tokens", "source": "vault-expiry", "level": "amber", "project": fresh["id"],
                "until": scoped[-1]["until"]} in scoped, scoped
        assert items(remote=h.USER) == []
        browser("vault", fresh=fresh["id"])

        # A crowded project. Two questions have different authors. Two
        # deliveries belong to the same person, agent and turn. Another
        # member's question and output must not affect any of those counts.
        pid = project["id"]
        feature = api(f"projects/{pid}/features", {"title": "Invoices", "status": "next"})["id"]

        def turn(role, state, login="local", asks=False):
            question = "'Which option?'" if asks else "NULL"
            return sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role,lane)
                VALUES ('{pid}','{login}','Private {role} work','{role}',1) RETURNING id)
                INSERT INTO runs(conversation_id,kind,prompt,status,question,finished_at,dev,verify,lane,feature_id)
                SELECT id,'ask','Private prompt','{state}',{question},now(),'Local','',1,'{feature}'
                FROM c RETURNING id""").splitlines()[0]

        asks = [turn(role, "blocked", asks=True) for role in ["PLN", "REV"]]
        turn("REV", "blocked", h.USER, True)
        turn("DEV", "failed")
        delivery = turn("PLN", "complete")
        guest = turn("REV", "complete", h.USER)
        sql(f"""INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at,evidence)
            VALUES ('{delivery}','a.md','markdown','text/markdown','a',now()+interval '2 days',true),
                   ('{delivery}','b.md','markdown','text/markdown','b',now()+interval '5 days',false),
                   ('{guest}','private.md','markdown','text/markdown','c',now()+interval '4 days',false)""")
        for _ in range(2):
            sql(f"UPDATE runs SET status='complete' WHERE id='{delivery}'")
            snapshot = api("attention")["activity"][pid]
            assert snapshot["needs"]["total"] == 2 and snapshot["result"]["total"] == 2, snapshot
            private = api("attention", remote=h.USER)["activity"][pid]
            assert private["needs"]["total"] == private["result"]["total"] == 1, private
        browser("grouped", asks=asks, fresh=fresh["id"])
        assert sql(f"SELECT count(*) FROM unseen_results WHERE run_id='{delivery}'") == "2"

        # Two older PLN chats outside the 500-chat index. The earlier one
        # owns the last of 205 separate results. Another window reads it.
        pid = fresh["id"]
        def planner(title, ago):
            return sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role,lane,updated_at)
                VALUES ('{pid}','local','{title}','PLN',1,now()-interval '{ago} hours') RETURNING id)
                INSERT INTO runs(conversation_id,kind,prompt,answer,status,finished_at,dev,verify,lane)
                SELECT id,'ask','{title}','Invoice report','complete',now(),'Local','',1
                FROM c RETURNING conversation_id""").splitlines()[0]

        older = planner("Old invoices", 3)
        current = planner("Read later", 2)
        sql(f"""INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
                SELECT id,'old.md','markdown','text/markdown','a',now()+interval '5 days'
                FROM runs WHERE conversation_id='{older}'""")
        sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role,lane)
                SELECT '{pid}','local','Report '||i,'DEV',1 FROM generate_series(1,501) i RETURNING id),
            r AS (INSERT INTO runs(conversation_id,kind,prompt,answer,status,finished_at,dev,verify,lane)
                SELECT id,'ask','Report','Invoice','complete',now(),'Local','',1 FROM c RETURNING id)
            INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
                SELECT id,'new.md','markdown','text/markdown','b',now()+interval '5 days' FROM r LIMIT 204""")
        pages = f"projects/{pid}/activity?state=result&offset="
        api(pages + "100", remote=h.USER, status=404)
        api(pages + "101", status=400)
        group = api("attention")["activity"][pid]["result"]
        assert group["total"] == 205 and len(group["items"]) == 100
        browser("pages", fresh=pid, older=older, current=current)
        assert sql(f"SELECT count(*) FROM unseen_results WHERE project_id='{pid}'") == "204"
        merge_waits(h, pid)
        built_results(h, pid)
        failed_checks(h, pid)
    finally:
        expires.unlink(missing_ok=True)
    print("✓ Drawer dot, Global settings and segment badges follow sign-in, vault and project levels", flush=True)


def merge_waits(h, pid):
    """Keep simulated parallel and merge stages invisible to the real scheduler and watcher."""
    h.sql(f"""BEGIN;
        DO $$
        DECLARE
            work uuid;
            chat uuid;
            reason text;
        BEGIN
            INSERT INTO conversations(project_id,owner_login,title,role,lane)
                VALUES ('{pid}','local','Invoices','DEV',1) RETURNING id INTO chat;
            INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify,delivery)
                VALUES (chat,'sprint','Invoices','running',now(),'Local','true','{{"stage":"parallel"}}')
                RETURNING id INTO work;
            ASSERT NOT EXISTS(SELECT FROM work_activity WHERE run_id=work);
            UPDATE runs SET delivery='{{"stage":"merging"}}' WHERE id=work;
            ASSERT NOT EXISTS(SELECT FROM work_activity WHERE run_id=work);
            INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,pushed_tree,draft,opened_by)
                VALUES ('{pid}',work,'example/calculator',7,'sf/invoices',repeat('a',40),repeat('b',40),repeat('c',40),false,'local');
            ASSERT (SELECT detail FROM chat_activity WHERE run_id=work)='merge';
            FOREACH reason IN ARRAY ARRAY['blocked','approval','overlaps','answered'] LOOP
                UPDATE pull_requests SET merge_wait=reason WHERE run_id=work;
                ASSERT (SELECT detail FROM chat_activity WHERE run_id=work)='merge_'||reason;
            END LOOP;
        END $$;
        ROLLBACK;""")
    print("✓ Parallel and merge parents do not queue, merge actions keep all four reasons", flush=True)


def built_results(h, pid):
    """Exercise upgrade and live verification without letting the scheduler take the sprint."""
    h.sql(f"""BEGIN;
        -- Recreate receipts from before the update.
        ALTER TABLE unseen_results DISABLE TRIGGER already_built;
        ALTER TABLE runs DISABLE TRIGGER verified_results;
        DO $$
        DECLARE
            plan uuid;
            spec uuid;
            chat uuid;
            sprint uuid;
            first_chat uuid;
            earlier uuid;
            continuation jsonb;
            unit_chat uuid;
            item bigint;
            retry uuid;
            writer uuid;
            scope text;
        BEGIN
            INSERT INTO conversations(project_id,owner_login,title,role)
                VALUES ('{pid}','local','Plan','PLN') RETURNING id INTO plan;
            INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify)
                VALUES (plan,'ask','Plan','complete','Local','') RETURNING id INTO writer;
            INSERT INTO documents(project_id,kind,title,body)
                VALUES ('{pid}','spec','Invoices','Add totals') RETURNING id INTO spec;
            INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,title)
                VALUES (writer,'{pid}','PLN','document',spec,'saved','Invoices');
            scope := 'Project links (feature then specs) ?tab=roadmap&feature='||gen_random_uuid()||' ?tab=docs&doc='||spec;
            INSERT INTO conversations(project_id,owner_login,title,role)
                VALUES ('{pid}','local','Invoices','DEV') RETURNING id INTO chat;
            INSERT INTO conversations(project_id,owner_login,title,role)
                VALUES ('{pid}','local','First plan','DEV') RETURNING id INTO first_chat;
            INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify)
                VALUES (first_chat,'sprint','First plan','cancelled','Local','true') RETURNING id INTO earlier;
            continuation := jsonb_build_object('linked',jsonb_build_object('run',earlier));
            INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,feature_context,on_hold,delivery)
                VALUES (chat,'sprint','Invoices','blocked','Local','true',scope,true,continuation) RETURNING id INTO sprint;
            INSERT INTO conversations(project_id,owner_login,title,role)
                VALUES ('{pid}','local','Totals','DEV') RETURNING id INTO unit_chat;
            INSERT INTO work_items(run_id,unit,position,title,task,kind,conversation_id)
                VALUES (sprint,1,1,'Totals','Add totals','build',unit_chat) RETURNING id INTO item;
            INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,delivery,sprint_run,sprint_item,feature_context,created_at)
                SELECT unit_chat,'build','Totals',s,'Local','true','{{}}',sprint,item,scope,now()-interval '1 minute'
                FROM unnest(ARRAY['failed','blocked','cancelled']) s;
            INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,delivery,sprint_run,sprint_item,feature_context)
                VALUES (unit_chat,'build','Totals','verified','Local','true',continuation,sprint,item,scope) RETURNING id INTO retry;
            INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
                SELECT id,'report.md','markdown','text/markdown','a',now()+interval '1 day'
                FROM runs WHERE conversation_id IN (plan,first_chat,chat,unit_chat);
            ASSERT (SELECT count(*) FROM unseen_results WHERE conversation_id=unit_chat)=5;
            PERFORM clear_built_results(NULL);
            ASSERT NOT EXISTS(SELECT FROM visible_activity WHERE conversation_id=unit_chat AND state='result');
            ASSERT NOT chat_ready_to_close(unit_chat);
            ASSERT (SELECT count(*) FROM visible_activity WHERE state='result' AND conversation_id IN (plan,first_chat,chat))=4;
            ALTER TABLE unseen_results ENABLE TRIGGER already_built;
            ALTER TABLE runs ENABLE TRIGGER verified_results;

            -- A quick fix receives the feature header too. Only a launch
            -- from the saving turn itself connects a build to this spec.
            INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,feature_context)
                VALUES (first_chat,'build','Fix spacing','verified','Local','true',scope);
            ASSERT (SELECT count(*) FROM visible_activity WHERE conversation_id=plan AND state='result')=2;

            -- A late unit file must not re-light the icon. A revision
            -- written during the sprint isn't part of its snapshot.
            INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at)
                VALUES (retry,'late.md','markdown','text/markdown','a',now()+interval '1 day');
            INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,title,created_at)
                VALUES (writer,'{pid}','PLN','document',spec,'revised','More',now()+interval '1 second');
            UPDATE runs SET status='verified',on_hold=false WHERE id=sprint;
            ASSERT (SELECT count(*) FROM visible_activity WHERE state='result'
                AND conversation_id IN (plan,first_chat,chat,unit_chat))=1;
            ASSERT EXISTS (SELECT FROM unseen_results u JOIN run_record_writes w ON u.receipt=w.id
                WHERE u.run_id=writer AND w.action='revised' AND NOT u.built);
            ASSERT NOT chat_ready_to_close(chat);
            ASSERT (SELECT count(*) FROM outputs o JOIN runs r ON r.id=o.run_id
                WHERE r.conversation_id IN (plan,first_chat,chat,unit_chat) AND o.bytes IS NOT NULL)=8;
        END $$;
        ROLLBACK;""")
    print("✓ Upgrade clears verified units and earlier tries; the paused sprint keeps its spec until verified", flush=True)


def failed_checks(h, pid):
    """The hover is live state, not a series of unread failures."""
    def failed():
        page = h.request("attention")["activity"][pid]["failed"]
        return sorted(i["detail"] for i in page["items"])

    def work(status):
        return h.sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES ('{pid}','local','Invoices','DEV') RETURNING id)
            INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,created_at,finished_at)
              SELECT id,'build','Totals','Local','true','{status}',now()-interval '2 minutes',now()-interval '1 minute'
              FROM c RETURNING id""").splitlines()[0]

    stopped = work("failed")
    work("blocked")
    checked = work("verified")
    check = f"""INSERT INTO acceptance_checks(run_id,project_id,login,machine_id,request_id,revision,source,commit_id,status,finished_at)
        VALUES ('{checked}','{pid}','local',gen_random_uuid(),gen_random_uuid(),'1','{{}}','fixture',"""

    def job(turn, label="Totals"):
        return f"""INSERT INTO background_jobs(project_id,owner_login,source_run,request_key,label,tree,timeout_seconds,state,finished_at)
            VALUES ('{pid}','local','{turn}',gen_random_uuid(),'{label}','work',90,"""

    h.sql(check + "'failed',now());" + job(stopped) + "'failed',now())")
    assert failed() == ["blocked", "check", "failed", "job"]
    h.sql(check + "'running',NULL);" + job(stopped) + "'running',NULL)")
    assert failed() == ["blocked", "failed"]
    h.sql(f"""INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,started_at)
        SELECT conversation_id,kind,'Retry',dev,verify,'running',now() FROM runs WHERE id='{stopped}'""")
    assert failed() == ["blocked"]
    print("✓ Only the unrelated block remains when checks, jobs and work restart", flush=True)

    def ask(chat=None):
        if not chat:
            chat = h.sql(f"""INSERT INTO conversations(project_id,owner_login,title,role)
                VALUES ('{pid}','local','Invoices','DEV') RETURNING id""").splitlines()[0]
        turn = h.sql(f"""INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status)
            VALUES ('{chat}','ask','Check totals','Local','','complete') RETURNING id""").splitlines()[0]
        return chat, turn

    chat, original = ask()
    h.sql(job(original) + "'failed',now())")
    _, other = ask()
    _, again = ask(chat)
    h.sql(job(other) + "'running',NULL);" + job(again, "Lint") + "'running',NULL)")
    assert failed() == ["blocked", "job"]
    h.sql(job(again) + "'running',NULL)")
    assert failed() == ["blocked"]
    print("✓ An Ask job failure clears on the same label in the next turn, not another chat or label", flush=True)
