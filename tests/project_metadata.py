"""Disposable project summaries and safe repository links."""
import errno
import os
from pathlib import Path
import stat
import subprocess


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid, other = project["id"], fresh["id"]
    endpoint = f"projects/{pid}/repository"
    other_endpoint = f"projects/{other}/repository"

    def badges(expected, guest):
        assert api("project-badges") == {pid: expected, other: "idle"}
        assert api("project-badges", remote=h.USER) == {pid: guest}

    badges("idle", "idle")
    assert api(endpoint) == api(other_endpoint) == {"url": None}
    api(other_endpoint, remote=h.USER, status=404)

    def set_origin(remote):
        subprocess.run(["git", "-C", project["path"], "config", "--local", "--replace-all",
                        "remote.origin.url", remote], check=True)

    for remote, url in [
        ("https://login:PRIVATE@github.com/acme/ledger.git?token=PRIVATE", "https://github.com/acme/ledger"),
        ("git@gitlab.example.test:group/subgroup/ledger.git", "https://gitlab.example.test/group/subgroup/ledger"),
        (fresh["path"], None),
        ("ext::malicious/command", None),
    ]:
        set_origin(remote)
        assert api(endpoint) == api(endpoint, remote=h.USER) == {"url": url}

    # Fetch uses the first configured URL. Even if a later entry is a valid
    # hosted repository, a malformed first entry must not produce a link.
    for first, expected in [
        ("https://login:PRIVATE@github.com/acme/first.git", "https://github.com/acme/first"),
        (fresh["path"], None),
        ("https://github.com/acme/first.git\nhttps://github.com/acme/hidden.git", None),
        ("https://github.com/acme/first.git\n", None),
    ]:
        set_origin(first)
        subprocess.run(["git", "-C", project["path"], "config", "--local", "--add",
                        "remote.origin.url", "https://github.com/acme/second.git"], check=True)
        assert api(endpoint) == api(endpoint, remote=h.USER) == {"url": expected}
    set_origin("https://github.com/acme/first.git")
    subprocess.run(["git", "-C", project["path"], "config", "--local", "--add",
                    "remote.origin.url", "x" * 17000], check=True)
    assert api(endpoint) == {"url": None}

    # A FIFO makes the local Git config read hang without any remote contacts.
    # The timeout must release the reader and leave the checkout untouched.
    config = Path(fresh["path"]) / ".git/config"
    saved_config = config.read_bytes()
    head = (config.parent / "HEAD").read_bytes()
    config.unlink()
    os.mkfifo(config)
    try:
        assert api(other_endpoint) == {"url": None}
        assert stat.S_ISFIFO(config.stat().st_mode)
        try:
            writer = os.open(config, os.O_WRONLY | os.O_NONBLOCK)
        except OSError as err:
            assert err.errno == errno.ENXIO
        else:
            os.close(writer)
            raise AssertionError("Git config reader survived timeout")
        assert (config.parent / "HEAD").read_bytes() == head
        assert not (config.parent / "config.lock").exists()
    finally:
        config.unlink()
        config.write_bytes(saved_config)
    assert api(other_endpoint) == {"url": None}

    alias = Path(project["path"]).with_name("example-linked-project")
    alias.symlink_to(fresh["path"], target_is_directory=True)
    subprocess.run(["git", "-C", fresh["path"], "config", "--local", "remote.origin.url",
                    "https://gitlab.example.test/example/checkout.git"], check=True)
    sql(f"UPDATE projects SET path='{alias}' WHERE id='{pid}'")
    try:
        assert api(endpoint, remote=h.USER) == {"url": None}
        assert api(endpoint) == {"url": "https://gitlab.example.test/example/checkout"}
    finally:
        sql(f"UPDATE projects SET path='{project['path']}' WHERE id='{pid}'")
        alias.unlink()
        config.write_bytes(saved_config)

    binding = f"projects/{pid}/github"
    api(binding, {**api(binding), "repository": "example/calculator"})
    assert api(endpoint, remote=h.USER) == {"url": "https://github.com/example/calculator"}

    def chat(login, state, question=None, age="0 hours"):
        q = "'" + question + "'" if question else "NULL"
        return sql(f"""WITH c AS (
            INSERT INTO conversations(project_id,owner_login,title,role)
            VALUES ('{pid}','{login}','Private chat','DEV') RETURNING id)
            INSERT INTO runs(conversation_id,kind,prompt,status,question,finished_at,dev,verify)
            SELECT id,'ask','Private prompt','{state}',{q},
                   now()-interval '{age}','Local','' FROM c RETURNING id""").splitlines()[0]

    completed = chat("local", "complete")
    badges("finished", "idle")
    running = chat("local", "running")
    badges("running", "idle")
    sql(f"""UPDATE runs SET input_open=true,input_invocation=gen_random_uuid(),provider='codex',
            finished_at=NULL WHERE id='{running}';
            INSERT INTO run_questions(run_id,conversation_id,grant_id,role,provider,invocation,
                session_key,request_key,fields,expires_at)
            SELECT run_id,conversation_id,grant_id,role,provider,invocation,'x','y',
                '[{{"question":"Private live question?"}}]',now()+interval '10 minutes'
            FROM question_turns WHERE run_id='{running}'""")
    assert sql(f"SELECT count(*) FROM pending_questions WHERE run_id='{running}'") == "1"
    badges("attention", "idle")
    sql(f"UPDATE runs SET status='cancelled',finished_at=now() WHERE id='{running}'")
    badges("finished", "idle")
    chat("local", "failed", age="25 hours")
    badges("finished", "idle")
    waiting = chat("local", "blocked", "Need a decision?", age="25 hours")
    badges("attention", "idle")
    chat(h.USER, "blocked", "Private guest question?")
    badges("attention", "attention")
    api(f"runs/{waiting}/set-aside", {})
    badges("finished", "attention")

    failed = chat("local", "failed")
    badges("attention", "attention")
    sql(f"UPDATE runs SET finished_at=now()-interval '25 hours' WHERE id='{failed}'")
    badges("finished", "attention")
    # An active command or acceptance check wins over a prior successful run.
    # Failed jobs with a queued continuation use the same suppression as status.
    job = sql(f"""INSERT INTO background_jobs(project_id,owner_login,source_run,request_key,label,tree,
             timeout_seconds,state) VALUES ('{pid}','local','{completed}',gen_random_uuid(),'fixture','',50,'running')
             RETURNING id""").splitlines()[0]
    badges("running", "attention")
    sql(f"UPDATE background_jobs SET state='failed',finished_at=now() WHERE id={job}")
    badges("attention", "attention")
    sql(f"UPDATE runs SET job_wake='queued',job_follow_up=true WHERE id='{completed}'")
    badges("finished", "attention")
    sql(f"UPDATE runs SET job_wake='off',job_follow_up=false WHERE id='{completed}'; "
        f"UPDATE background_jobs SET finished_at=now()-interval '25 hours' WHERE id={job}")
    badges("finished", "attention")

    def acceptance():
        return sql(f"""INSERT INTO acceptance_checks(run_id,project_id,login,machine_id,request_id,
                       revision,source,commit_id,status)
                 VALUES ('{completed}','{pid}','local','{project["machine_id"]}',gen_random_uuid(),
                         'fixture','{{}}',repeat('a',40),'running') RETURNING id""").splitlines()[0]

    check = acceptance()
    badges("running", "attention")
    sql(f"UPDATE acceptance_checks SET status='failed',finished_at=now() WHERE id='{check}'")
    badges("attention", "attention")
    retry = acceptance()
    badges("running", "attention")
    sql(f"UPDATE acceptance_checks SET status='passed',finished_at=now() WHERE id='{retry}'")
    badges("finished", "attention")
    sql(f"UPDATE runs SET finished_at=now()-interval '25 hours' WHERE id='{completed}'")
    badges("finished", "attention")

    another = acceptance()
    sql(f"UPDATE acceptance_checks SET status='blocked',finished_at=now() WHERE id='{another}'")
    badges("attention", "attention")
    sql(f"UPDATE acceptance_checks SET finished_at=now()-interval '25 hours' WHERE id='{another}'")
    badges("idle", "attention")
    sql(f"UPDATE runs SET finished_at=now() WHERE id='{completed}'")
    badges("finished", "attention")
    sql(f"UPDATE acceptance_checks SET finished_at=now() WHERE id='{another}'")
    badges("attention", "attention")
    cancelled = acceptance()
    badges("running", "attention")
    sql(f"""UPDATE acceptance_checks SET status='cancelled',cancel_requested=true,
            finished_at=now() WHERE id='{cancelled}'""")
    badges("finished", "attention")
    # Only the last turn in each conversation can contribute a run status.
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,status,finished_at,dev,verify)
             SELECT conversation_id,'ask','Newer result','complete',now(),'Local',''
             FROM runs WHERE id='{failed}'""")
    sql(f"UPDATE runs SET finished_at=now() WHERE id='{failed}'")
    badges("finished", "attention")
    api(f"projects/{pid}/members", {"login": h.USER, "role": "remove"})
    api("project-badges", remote=h.USER, status=403)
    api(f"projects/{pid}/members", {"login": h.USER, "role": "user"})
    assert api("project-badges", remote=h.USER) == {}
    api(endpoint, remote=h.USER, status=404)
    print("✓ Private project badges, attention precedence and expiry, membership and safe repository links", flush=True)
