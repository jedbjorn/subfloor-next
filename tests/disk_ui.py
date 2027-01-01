"""Private worktrees and outputs for integration.py --disk-ui."""
import json
import subprocess

from disk import projects, tree


def exercise(ctx):
    project, fresh = projects(ctx)
    small, run, first = tree(ctx, project, "Export invoice summaries", 4096)
    large, _, second = tree(ctx, project, "Repair rounding errors", 256 * 1024, prompt="Repair rounding errors")
    (small / ".codex").mkdir()  # A skipped directory makes this reading partial.
    guest, private, third = tree(ctx, project, "Guest conversation", 512 * 1024, ctx.USER)
    hidden, _, fourth = tree(ctx, fresh, "Unrelated project", 128 * 1024)
    ctx.sql(f"""
        UPDATE operators SET theme='System' WHERE login='local';
        INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify,finished_at)
        VALUES ('{small.name}','ask','Where is the export?','In the previous turn.','complete','Local','',now());
        INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at,kept_at) VALUES
        ('{run}','summary.md','markdown','text/plain',repeat('a',8193)::bytea,now()-interval '1 day',now()),
        ('{run}','table.md','markdown','text/plain',repeat('b',1024)::bytea,now()+interval '1 day',now()),
        ('{run}','draft.md','markdown','text/plain',repeat('c',2048)::bytea,now()+interval '2 days',null),
        ('{private}','private-kept.md','markdown','text/plain',repeat('d',12288)::bytea,now(),now()),
        ('{private}','private-proof.png','image','image/png',repeat('e',16384)::bytea,now()+interval '3 hours',null),
        ('{private}','private-expired.png','image','image/png',repeat('f',32768)::bytea,now(),null);
    """)
    fixture = {
        "project": project["id"], "main": large.name, "repo": str(ctx.repo), "owner": ctx.OWNER,
        "private": [guest.name, hidden.name, "Guest conversation", "Unrelated project", "private-",
                    "Secret", str(ctx.state), ctx.USER],
        "allocated": [first, second, first + second + third + fourth],
    }
    subprocess.run(["node", "tests/disk.mjs", str(ctx.port), json.dumps(fixture)], check=True)
    assert ctx.sql("SELECT name FROM outputs WHERE bytes IS NULL AND name!='private-expired.png'") == "summary.md"
    assert ctx.sql("SELECT count(*) FROM runs") == "5"
