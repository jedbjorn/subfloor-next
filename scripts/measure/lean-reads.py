#!/usr/bin/env python3
"""Compare the branch with the Beta baseline on one generated PostgreSQL dataset."""

import argparse
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
MIGRATION = "0240_lean_reads.sql"
PROJECT = "00000000-0000-4000-8000-000000000001"
STREAM = "00000000-0000-4000-8000-000000000002"

SEED = f"""
SET session_replication_role=replica;
INSERT INTO operators(login) SELECT 'example-'||n FROM generate_series(1,9) n
    ON CONFLICT DO NOTHING;
INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING;
INSERT INTO projects(id,path,name,mode,dev,verify)
    VALUES('{PROJECT}','/example/repo','Example','large','Local','');
INSERT INTO members(project_id,login,role) SELECT '{PROJECT}',login,'admin' FROM operators;
INSERT INTO streams(id,project_id,name) VALUES('{STREAM}','{PROJECT}','Example stream');
INSERT INTO stream_numbers(project_id,stream_id,number) VALUES('{PROJECT}','{STREAM}',1);

CREATE TEMP TABLE chat AS SELECT n, gen_random_uuid() id FROM generate_series(1,1000) n;
INSERT INTO conversations(id,project_id,owner_login,role,title,auto_close,lane,updated_at)
    SELECT id,'{PROJECT}',CASE WHEN n%10>=5 THEN 'local' ELSE 'example-'||(1+n%9) END,
        'DEV','Example chat',n%5=0,1,now()-n*interval '12 hours'
    FROM chat;
CREATE TEMP TABLE card AS SELECT n,gen_random_uuid() id FROM generate_series(1,2500) n;
INSERT INTO features(id,project_id,stream_id,title,status,updated_at)
    SELECT id,'{PROJECT}','{STREAM}','Example card','next',now()-n*interval '1 hour' FROM card;
INSERT INTO feature_numbers(project_id,feature_id,number) SELECT '{PROJECT}',id,n FROM card;
INSERT INTO documents(id,project_id,feature_id,title,body,kind)
    SELECT id,'{PROJECT}',id,'Example document',repeat('Example text ',250),'doc' FROM card;
INSERT INTO document_numbers(project_id,document_id,number) SELECT '{PROJECT}',id,n FROM card;
INSERT INTO legacy_imports(id,project_id,summary) VALUES('{STREAM}','{PROJECT}','{{}}');
INSERT INTO legacy_items(import_id,kind,source_id,id,details)
    SELECT '{STREAM}','task',task.number,card.id,jsonb_build_object('example',repeat('example ',16))
    FROM generate_series(1,100000) task(number) JOIN card ON card.n=task.number%100+1;
INSERT INTO decisions(id,project_id,author,body,status,stream_id,created_at)
    SELECT id,'{PROJECT}','local','# Example decision'||chr(10)||repeat('Example body ',120),
        'active','{STREAM}',now()-n*interval '1 hour' FROM card;
INSERT INTO decision_numbers(project_id,decision_id,number) SELECT '{PROJECT}',id,n FROM card;
INSERT INTO decision_related(decision_id,stream_id,set_by) SELECT id,'{STREAM}','person' FROM card;

CREATE TEMP TABLE work AS
    SELECT c.n,nth,c.id AS chat,gen_random_uuid() AS id,card.id AS feature,
        CASE WHEN c.n%10=9 AND nth=2 THEN 'sprint'
             WHEN c.n%10=8 AND nth=2 OR nth%5=0 THEN 'build' ELSE 'ask' END AS kind,
        now()-(c.n*30+nth)*interval '30 minutes' AS at
    FROM chat c CROSS JOIN generate_series(1,30) nth
    JOIN card ON card.n=(c.n+nth)%2500+1;
INSERT INTO runs (id,conversation_id,kind,prompt,status,dev,verify,feature_id,created_at,started_at,finished_at,delivery)
    SELECT id,chat,kind,'Example turn '||nth,CASE WHEN kind<>'ask' AND nth=2 THEN 'failed' ELSE 'complete' END,
        '',CASE WHEN kind='ask' THEN '' ELSE 'example-check' END,feature,at,at+interval '1 minute',at+interval '2 minutes',
        CASE WHEN kind<>'ask' THEN '{{"stage":"failed"}}'::jsonb END
    FROM work;
INSERT INTO runs (parent_run,step,kind,prompt,status,dev,verify,seat,created_at,started_at,finished_at)
    SELECT id,'develop','step','Example step','complete','','','DEV',at,at,at+interval '1 minute'
    FROM work WHERE kind<>'ask';
INSERT INTO work_labels(project_id,owner_login,conversation_id,run_id,number,title,label,feature_ref)
    SELECT c.project_id,c.owner_login,c.id,w.id,CASE WHEN w.kind<>'ask' THEN 30*w.n+w.nth END,
        CASE WHEN w.kind<>'ask' THEN 'Example work' END,
        CASE w.kind WHEN 'sprint' THEN 'Sprint' WHEN 'build' THEN 'Quick fix' END,
        jsonb_build_object('id',w.feature,'title','Example card')
    FROM work w JOIN conversations c ON c.id=w.chat;
INSERT INTO model_usage(run_id,step,model,input_tokens,output_tokens,recorded_at)
    SELECT id,'lead','example-model',100,20,at+interval '3 minutes' FROM work;
INSERT INTO unseen_results(owner_login,project_id,conversation_id,run_id,kind,source_id,role)
    SELECT c.owner_login,c.project_id,c.id,w.id,'work',w.id,c.role
    FROM chat x JOIN conversations c ON c.id=x.id JOIN work w ON w.chat=x.id AND w.nth=1 WHERE x.n%5=0;

INSERT INTO pull_requests(id,project_id,run_id,repository,number,branch,base_sha,head_sha,pushed_tree,draft,opened_by,merge_wait)
    SELECT id,'{PROJECT}',id,'example/example',n,'sf/example-'||n,repeat('a',40),repeat('b',40),
        repeat('c',40),false,'local','overlaps' FROM work WHERE kind='sprint';
INSERT INTO merge_grants(project_id,kind,pr_id,repository,granted_by,via,revoked_at,revoked_by)
    SELECT '{PROJECT}','pr',p.id,'example/example','local','button',now(),'local'
    FROM pull_requests p CROSS JOIN generate_series(1,10);
INSERT INTO merge_grants(project_id,kind,sprint_run_id,repository,granted_by,via)
    SELECT '{PROJECT}','sprint',run_id,'example/example','local','launch' FROM pull_requests;
INSERT INTO merge_grants(project_id,kind,pr_id,repository,granted_by,via)
    SELECT '{PROJECT}','pr',id,'example/example','local','button' FROM pull_requests WHERE number%4=1;
INSERT INTO merges(pull_request,project_id,grant_id,head_sha,tree,ci,state,merge_sha,merged_at)
    SELECT p.id,p.project_id,CASE WHEN p.number%3=0 THEN g.id END,p.head_sha,p.pushed_tree,
        'off','merged',repeat('d',40),now()
    FROM pull_requests p
    CROSS JOIN LATERAL (
        SELECT id FROM merge_grants WHERE pr_id=p.id AND revoked_at IS NOT NULL ORDER BY id LIMIT 1
    ) g
    WHERE p.number%3<>2;
INSERT INTO test_files(project_id,path,folded,size,sha256,added_by)
    SELECT '{PROJECT}', 'example/file-'||n, 'example/file-'||n, 123, repeat('a',64), 'local'
    FROM generate_series(1,50000) n;
UPDATE pull_requests SET next_poll_at=now() WHERE number%5=0;\nRESET session_replication_role;
ANALYZE;
"""


def source(path, rev):
    if rev is None:
        return (ROOT / path).read_text()
    return subprocess.check_output(["git", "show", f"{rev}:{path}"], cwd=ROOT, text=True)


def rust_sql(text, start):
    literal = text[text.index('"' + start):]
    return re.match(r'"((?:[^"\\]|\\.)*)"', literal, re.S)[1]


def queries(rev, chat):
    def bind(query, *args):
        return re.sub(r"\$(\d+)\b", lambda m: args[int(m[1]) - 1], query).strip().rstrip(";")

    project = f"'{PROJECT}'::uuid"
    auth = "'local'::text"
    none = "NULL::uuid"
    turn = source("src/turns.sql", rev)
    decision_store = source("src/decisions/store.rs", rev)
    decision = rust_sql(decision_store, "jsonb_build_object('id',d.id").rstrip('";')
    decision_list = rust_sql(decision_store, "SELECT {DECISION} FROM decisions").replace("{DECISION}", decision)
    files = rust_sql(source("src/test_files.rs", rev), "SELECT jsonb_build_object('path',path")
    files = files.replace("{digest}", "")
    return {
        "Waiting count": "SELECT count(*) FROM waiting_you WHERE login='local'",
        "Merge panel grants": "SELECT merge_view(id) FROM pull_requests",
        "Chat closing": ("SELECT * FROM chat_close_candidates()" if rev is None else
                         "SELECT id FROM conversations WHERE auto_close AND closed_at IS NULL "
                         "AND chat_ready_to_close(id) ORDER BY id LIMIT 32"),
        "Chat turns": bind(turn, chat, project, auth, "NULL::text", none, none, "NULL::uuid[]"),
        "Sprint slice": bind(turn, chat, project, auth, "'sprint'", none, none, "NULL::uuid[]"),
        "Build slice": bind(turn, chat, project, auth, "'build'", none, none, "NULL::uuid[]"),
        "Roadmap and Docs": bind(source("src/plan.sql", rev), project, auth, auth),
        "Active decisions": bind(decision_list, auth, auth, project),
        "Token analytics": bind(source("src/analytics.sql", rev), "'UTC'::text", "7", "''::text",
                                "''::text", "''::text", auth),
        "Recent usage": bind(rust_sql(source("src/models.rs", rev),
                            "SELECT jsonb_build_object('role',CASE WHEN u.step IN"), auth, auth),
        "Browser test files": bind(files, project, auth),
        "PR watcher": "SELECT id FROM pull_requests WHERE next_poll_at<=now() ORDER BY next_poll_at LIMIT 16",
    }


def measure(psql, queries):
    results = {}
    for name, query in queries.items():
        # One connection per statement shape, warming its own buffers first.
        raw = psql("".join(f"EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {query};\n" for _ in range(3)))
        plans = []
        decoder = json.JSONDecoder()
        while raw.strip():
            plan, length = decoder.raw_decode(raw.lstrip())
            plans.append(plan[0])
            raw = raw.lstrip()[length:]
        best = min(plans, key=lambda plan: plan["Execution Time"])
        node = best["Plan"]
        digest = None if name == "Browser test files" else psql(
            "SELECT md5(coalesce(string_agg(to_jsonb(row)::text,'' ORDER BY to_jsonb(row)::text),'')) "
            f"FROM ({query}) row;"
        )
        results[name] = (best["Execution Time"], node["Shared Hit Blocks"] + node["Shared Read Blocks"], digest)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", default="v0.4.0-alpha.42", help="baseline Git ref (default: %(default)s)")
    args = parser.parse_args()
    pg_bin = Path(subprocess.check_output(["pg_config", "--bindir"], text=True).strip())
    with tempfile.TemporaryDirectory(prefix="sf-reads-") as work:
        folder = Path(work)
        data = folder / "data"
        postgres = pg_bin / "postgres"
        subprocess.run([pg_bin / "initdb", "-D", data, "-A", "trust", "--no-locale", "-E", "UTF8",
                        "-U", "example"], check=True, stdout=subprocess.DEVNULL)
        env = {k: v for k, v in os.environ.items() if not k.startswith("PG")}
        env.update(PGHOST=work, PGPORT="5432", PGUSER="example", PGDATABASE="postgres",
                   PGOPTIONS="-c jit=off -c statement_timeout=25000")
        with (folder / "postgres.log").open("w") as log:
            server = subprocess.Popen([postgres, "-D", data, "-k", work, "-c", "listen_addresses=",
                                       "-c", "fsync=off", "-c", "autovacuum=off"], stdout=log, stderr=log)
            try:
                for _ in range(100):
                    if subprocess.run([pg_bin / "pg_isready", "-q"], env=env).returncode == 0:
                        break
                    if server.poll() is not None:
                        raise RuntimeError("The measuring database exited")
                    time.sleep(.05)
                else:
                    raise RuntimeError("The measuring database did not start")

                def psql(sql):
                    result = subprocess.run([pg_bin / "psql", "-XqAt", "-v", "ON_ERROR_STOP=1"], input=sql,
                                            text=True, env=env, stdout=subprocess.PIPE, check=True)
                    return result.stdout.strip()

                for file in sorted((ROOT / "migrations").glob("*.sql")):
                    if file.name >= MIGRATION:
                        break
                    psql("BEGIN;\n" + file.read_text() + "\nCOMMIT;")
                psql(SEED)
                chat = psql("SELECT id FROM conversations WHERE owner_login='local' ORDER BY updated_at DESC LIMIT 1")
                chat = f"'{chat}'::uuid"
                before = measure(psql, queries(args.before, chat))
                psql((ROOT / "migrations" / MIGRATION).read_text())
                after = measure(psql, queries(None, chat))
                print("| Query | Before ms | After ms | Before blocks | After blocks |")
                print("|---|---:|---:|---:|---:|")
                for name, (ms, blocks, digest) in before.items():
                    new_ms, new_blocks, new_digest = after[name]
                    if digest != new_digest:
                        raise RuntimeError(f"{name} returned different rows")
                    print(f"| {name} | {ms:.3f} | {new_ms:.3f} | {blocks:,} | {new_blocks:,} |")
            finally:
                server.send_signal(signal.SIGINT)
                server.wait(timeout=15)


if __name__ == "__main__":
    main()
