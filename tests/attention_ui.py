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
        api("vault/entries", {"name": "Deploy hook", "kind": "custom", "value": "sk-test-attention-5d1e",
                              "expires_at": soon})
        assert items() == [("vault", "vault-expiry", "amber")]
        api("vault/entries", {"name": "Fresh deploy", "kind": "custom", "value": "sk-test-attention-9c2a",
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
