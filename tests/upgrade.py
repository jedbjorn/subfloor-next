"""Upgrade an isolated copy of the previous Linux package to this host.

Usage: python3 tests/upgrade.py PREVIOUS.tar.gz [CANDIDATE.tar.gz]
Uses no model login and never opens an operator's state directory.
"""
import ctypes
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import urllib.request

import launcher
import scratch
import vault_password

# A long decision in force before the upgrade, which rules six matters.
SIX_MATTERS = """# Six matters

Decided after the review, with the reasons kept in the report.

1. Prices are in euros, without decimals.
2. Reports are stored in Postgres.
3. Lists load 50 rows at a time.
4. Nothing merges by itself.
5. Exports are CSV first.
6. Logs stay for a year."""


def check(previous, candidate, base):
    port=launcher.port()
    addr=f"http://127.0.0.1:{port}/"
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
    state=base/"state"
    env={"PATH":os.environ["PATH"],"HOME":str(base),"SF_STATE":str(state),"SF_PORT":str(port),
         "SF_CODEX":"/bin/false","SF_CLAUDE":"/bin/false","SF_SCRATCH_SERVER":"1","SF_TEST_SMALL_ARGON2":"1"}
    stashed="sk-example-upgrade-0000000000000000"
    def host(tree, command):
        subprocess.run(["scripts/subfloor",command],cwd=tree,env=env,check=True,timeout=45)
    def fetch(path,data=None):
        # Releases up to 0.4.0-alpha.3 have no token and take any local caller for the owner.
        token=state/"owner/token"
        headers={"Content-Type":"application/json"}
        if token.exists():
            headers["Authorization"]="Bearer "+token.read_text().strip()
        return opener.open(urllib.request.Request(addr+path,data,headers=headers),timeout=10)
    def call(path,body=None):
        with fetch("api/"+path,None if body is None else json.dumps(body).encode()) as res:
            return json.load(res)
    def sql(query):
        subprocess.run(["psql","-X","-v","ON_ERROR_STOP=1","-c",query],
                       env={**env,"PGHOST":str(state/"pg"),"PGDATABASE":"postgres"},check=True)
    def value(query):
        return subprocess.check_output(["psql","-XAt","-v","ON_ERROR_STOP=1","-c",query],text=True,
                       env={**env,"PGHOST":str(state/"pg"),"PGDATABASE":"postgres"},timeout=15).strip()
    def migration(version):
        return value(f"SELECT row_to_json(m) FROM _sqlx_migrations m WHERE version={version} AND success")
    def fingerprint():
        # Compare user data and schema from this fixture's private PostgreSQL socket.
        fields = ["_sqlx_migrations", "projects", "decisions", "conversations", "runs"]
        if has_records:
            fields += ["model_presets"]
        query = "SELECT " + ", ".join(
            f"(SELECT json_agg(row_to_json(r) ORDER BY row_to_json(r)::text) FROM {table} AS r)"
            for table in fields)
        return subprocess.check_output(["psql", "-XAt", "-v", "ON_ERROR_STOP=1", "-c", query],
                       env={**env, "PGHOST":str(state/"pg"), "PGDATABASE":"postgres"},timeout=15)
    def reveals():
        assert call(f"vault/entries/{entry}/reveal",{})["value"]==stashed
    def bell():
        return [i["source"] for i in call("attention")["items"] if i["area"]=="vault"]
    # Use foreground serve for the restart and recovery checks.
    def start(tree):
        proc=subprocess.Popen(["scripts/subfloor","serve"],cwd=tree,env=env)
        import time
        for _ in range(120):
            try:
                assert proc.poll() is None
                call("status")
                return proc
            except OSError:
                time.sleep(.1)
        proc.terminate()
        proc.wait(timeout=15)
        raise AssertionError("Startup timed out")
    def stop(tree,proc):
        proc.terminate()
        proc.wait(timeout=20)
        host(tree,"stop")

    host(previous,"start")
    try:
        p=call("projects",{"path":str(base/"repo"),"create":True})["id"]
        second=call("projects",{"path":str(base/"second"),"create":True})["id"]
        # 0.3 keeps model presets per project, links features only to active
        # decisions and keeps dev targets as environments: seed what the
        # previous version itself accepts.
        per_project=value("""SELECT EXISTS (SELECT FROM information_schema.columns
                             WHERE table_name='model_presets' AND column_name='project_id')""")=="t"
        if per_project:
            targets_before=[(t["id"],t["name"],t["kind"],t["verify"],t["active"])
                            for t in call(f"projects/{second}/environments")["environments"]]
        else:
            sql(f"UPDATE projects SET dev='Old VM',verify='echo old-check' WHERE id='{second}'")
        call("preferences",{"profile":"Compact","style":"Sepia"})
        reset_memory = not migration(166)
        previous_decision = call(f"projects/{p}/decisions",{"body":"Previous decision"})["id"]
        # From a release where a decision waited for approval: one a person
        # wrote and another accepted, a chat proposal that waits on its card,
        # a proposal and a checklist from a v1 import, two preferences, a short line captured
        # on a feature, and three long decisions in force, one of which rules
        # six matters. They belong to a project of their own, so the checks
        # on the others hold.
        owned = bool(migration(166)) and value("SELECT to_regclass('entry_jobs') IS NULL") == "t"
        seeded = {p, second}
        if owned:
            third = call("projects",{"path":str(base/"third"),"create":True})["id"]
            seeded.add(third)
            sql(f"""INSERT INTO operators(login) VALUES('other@example.test');
                    INSERT INTO members(project_id,login,role) VALUES('{third}','other@example.test','user');
                    INSERT INTO streams(id,project_id,name) VALUES('00000000-0000-0000-0000-000000000051','{third}','Area');
                    INSERT INTO features(id,project_id,title,status,stream_id) VALUES
                        ('00000000-0000-0000-0000-0000000000f1','{third}','Card','next','00000000-0000-0000-0000-000000000051');
                    INSERT INTO decisions(id,project_id,author,accepted_by,body,status) VALUES
                        ('00000000-0000-0000-0000-0000000000d1','{third}','other@example.test','local','Written by one, accepted by another.','active');
                    INSERT INTO decisions(id,project_id,author,body,status,memory,memory_feature,impact,deferred) VALUES
                        ('00000000-0000-0000-0000-0000000000d2','{third}','other@example.test','Totals in euros.','proposed',true,
                         '00000000-0000-0000-0000-0000000000f1',0.9,true);
                    INSERT INTO decisions(id,project_id,author,body,status) VALUES
                        ('00000000-0000-0000-0000-0000000000d4','{third}','local','From v1.','proposed');
                    INSERT INTO legacy_imports(id,project_id,token,summary,project_stamp,fingerprint) VALUES
                        ('00000000-0000-0000-0000-0000000000e1','{third}','t','{{}}','','');
                    INSERT INTO legacy_items(import_id,kind,source_id,id,details) VALUES
                        ('00000000-0000-0000-0000-0000000000e1','decision',1,'00000000-0000-0000-0000-0000000000d4','{{}}'),
                        ('00000000-0000-0000-0000-0000000000e1','task',1,'00000000-0000-0000-0000-0000000000a4','{{}}');
                    INSERT INTO documents(id,project_id,title,body,kind) VALUES
                        ('00000000-0000-0000-0000-0000000000a4','{third}','Tasks from v1','- [ ] Totals','doc'),
                        ('00000000-0000-0000-0000-0000000000a5','{third}','Guide','About totals.','doc');
                    INSERT INTO decisions(id,project_id,author,accepted_by,body,status,memory,memory_feature,impact) VALUES
                        ('00000000-0000-0000-0000-0000000000d6','{third}','local','local','Lists load 50 rows at a time.','active',true,
                         '00000000-0000-0000-0000-0000000000f1',0.7);
                    INSERT INTO decisions(id,project_id,author,body,status,created_at) VALUES
                        ('00000000-0000-0000-0000-0000000000d7','{third}','local',$long${SIX_MATTERS}$long$,'active',now()-interval '3 days'),
                        ('00000000-0000-0000-0000-0000000000d8','{third}','local',repeat('One long line. ',20),'active',now()-interval '2 days'),
                        ('00000000-0000-0000-0000-0000000000d9','{third}','local',$long$# Two lines

With its reasons.$long$,'active',now()-interval '1 day');
                    INSERT INTO preferences(login,body,impact) VALUES('local','Short replies.',0.9),('other@example.test','Tables first.',0.7)""")
        has_rules = bool(migration(116))
        if has_rules:
            sql(f"""INSERT INTO project_rules(project_id,body,changed_by)
                    VALUES('{p}','Never deploy without approval.','local')""")
        # A vault with its key in a readable file, as every release before the password has it.
        entry = None
        if migration(55):
            entry = call("vault/entries",{"name":"Example stash","kind":"custom","value":stashed})["id"]
        has_records="plan_revision" in call("state")["projects"][0]
        if has_records:
            records=f"projects/{second}"
            first=call(records+"/decisions",{"body":"Legacy rule"})["id"]
            card={"title":"Carried feature","status":"next","decisions":[first]}
            feature=call(records+"/features",card)["id"]
            if not per_project:
                # 0.2 kept proposals pending even after another replacement had been published.
                sql(f"""INSERT INTO decisions(project_id,author,body,status,supersedes)
                        VALUES('{second}','local','Obsolete proposal','proposed','{first}')""")
            middle=call(records+"/decisions",{"body":"Second rule","supersedes":first})["id"]
            final=call(records+"/decisions",{"body":"Current rule","supersedes":middle})["id"]
            # 0.2 allowed links to multiple generations; 0.3 moves links to the replacement itself.
            linked=[first,middle,final] if not per_project else [final]
            call(records+"/features",{**card,"title":"Already linked","decisions":linked})
            rev=next(p["plan_revision"] for p in call("state")["projects"] if p["id"]==second)
            revisions={c["id"]:c["revision"] for c in call(records+"/plan")["features"]}
            if per_project:
                for project in (p,second):
                    call(f"projects/{project}/presets",{"role":"DEV","workload":"big","provider":"codex","model":"sample"})
                # Rate windows have their own table since 0013.
                sql("""INSERT INTO rate_windows(login,provider,bucket,minutes,used,reset_at)
                    VALUES ('local','codex','codex',300,51,1900000000)""")
            else:
                sql("""INSERT INTO model_presets(login,role,workload,provider,model,effort)
                    VALUES ('local','DEV','big','codex','sample','high');
                UPDATE operators SET codex_cache='{"models":[],"windows":[{"bucket":"codex","minutes":300,"used":51,"reset":1900000000}]}',
                    codex_checked_at=now() WHERE login='local'""")
        sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES ('{p}','local','Earlier thread','DEV') RETURNING id)
              INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
              SELECT id,'ask','Original request','Earlier answer','running','Local','' FROM c""")
        # A first-generation host has no newer queue or job tables.
        # Even here, install must wait for outstanding work to finish.
        launcher.launch(candidate, "install", env, "busy")
        assert call("state?project="+p)["runs"][0]["status"] == "running"
        assert not (base / ".local/share/applications/dev.subfloor.next.local.desktop").exists()
        sql("UPDATE runs SET status='complete' WHERE prompt='Original request'")
        # Alpha.26 already applied decision review before the job migration landed.
        review = migration(146)
        backfill = review and not migration(145)
        if backfill:
            sql(f"""UPDATE runs SET wake_on_jobs=true WHERE prompt='Original request';
                    INSERT INTO background_jobs(project_id,owner_login,request_key,label,tree,
                                                timeout_seconds,state,finished_at)
                    VALUES ('{p}','local',gen_random_uuid(),'Earlier job','',5,'succeeded',now())""")
        # Since alpha.29 the retention worker closes idle chats on startup.
        # Close this completed fixture before taking the snapshot so rollback
        # can compare every column, including closed_at, without a race.
        if migration(164):
            chat = value("SELECT conversation_id FROM runs WHERE prompt='Original request'")
            call(f"conversations/{chat}/close", {})
        previous_data = fingerprint()
        launcher.install_running(candidate, env, state)
    finally:
        if (state/"subfloord.pid").exists() or (state/"postgres/postmaster.pid").exists():
            host(previous,"stop")
        launcher.reap()
    print("✓ Install refused active work, then stopped the old host and its managed database.")

    # Keep a complete, cold backup. Clients and daemon keep the same absolute paths.
    backup = base / "before-upgrade"
    assert not (state/"postgres/postmaster.pid").exists()
    # The documented copy: cp -a keeps permissions, links and socket nodes (0.3 leaves serve.sock).
    subprocess.run(["cp", "-a", "--", state, backup], check=True, timeout=60)
    for i in range(2):
        proc=start(candidate)
        try:
            if i==0:
                # Foreground serve has no launcher PID file.
                launcher.launch(candidate, "install", env, "already uses port")
                assert proc.poll() is None
            snapshot=call("state?project="+p)
            assert snapshot["project_id"]==p
            # Clear old decisions once, never on a subsequent restart.
            expected = set() if reset_memory else {previous_decision}
            if i:
                expected.add(new_decision)
            assert {d["id"] for d in snapshot["decisions"]}==expected
            if entry and i==0:
                # Stays open and says what is missing, then takes a password.
                reveals()
                assert bell()==["vault-unprotected"] and len((state/"vault.key").read_bytes())==32
                assert call("vault/password",{"password":vault_password.PASSWORD,"code":vault_password.CODE})=={"state":"ready"}
                assert (state/"vault.key").read_bytes()[:4]==b"SFVK"
            if entry:
                # The second start comes by itself: the keeper has the key.
                reveals()
                assert bell()==[]
                if i:
                    print("✓ The vault of before opens, takes a password, and the next start does not ask for it.")
            if has_rules:
                assert value(f"SELECT body FROM project_rules WHERE project_id='{p}'")=="Never deploy without approval."
            assert snapshot["runs"][0]["answer"]=="Earlier answer"
            original=snapshot["runs"][0]
            assert original.get("inputs")==[] and not original["input_open"]
            assert original.get("jobs")==[] and original["job_wake"]=="off"
            assert not original["lead_policy"] and not original["route_reason"]
            # Check the combined job, decision and VM schema on both cold
            # starts. A saved version number alone cannot prove which of
            # two migrations originally written with that number ran.
            assert value("""SELECT result_read FROM background_jobs LIMIT 0;
                            SELECT unplaced FROM entry_jobs LIMIT 0;
                            SELECT checkout FROM box_leases LIMIT 0;
                            SELECT peer_id FROM test_boxes LIMIT 0;
                            SELECT revision FROM box_first_login LIMIT 0;""") == ""
            if owned:
                # Every entry is its person's: the accepter's, the author's in
                # force in the stream of its card and queued, the import's
                # proposal retired, both preferences global, the limit 20.
                # The short line holds for its feature's stream, with that
                # feature as where it was made.
                assert value(f"""SELECT string_agg(concat_ws(' ',right(id::text,2),owner,status,right(stream_id::text,2),right(made_on::text,2)),
                                     ',' ORDER BY id) FROM entries WHERE project_id='{third}'""") == \
                    ("d1 local active,d2 other@example.test active 51 f1,d4 local obsolete,d6 local active 51 f1,"
                     "d7 local active,d8 local active,d9 local active")
                # All three long decisions are in force and unchanged, and
                # each has not had its pass, the oldest first. No other
                # decision is in that state, and none of them has a job.
                assert value("""SELECT string_agg(concat_ws(' ',right(id::text,2),status,distil,by_hand,distil_from<=now()),','
                                    ORDER BY created_at,id) FROM decisions WHERE distil IS NOT NULL""") == \
                    "d7 active waits f t,d8 active waits f t,d9 active waits f t"
                assert value("SELECT md5(body) FROM decisions WHERE id='00000000-0000-0000-0000-0000000000d7'") == \
                    hashlib.md5(SIX_MATTERS.encode()).hexdigest()
                assert value("SELECT string_agg(concat_ws(' ',right(entry_id::text,2),owner,why,unplaced),',') FROM entry_jobs WHERE finished_at IS NULL") \
                    == "d2 other@example.test upgrade f"
                assert value("SELECT string_agg(concat_ws(' ',owner,current,project_id IS NULL),',' ORDER BY owner) FROM entries WHERE kind='preference'") \
                    == "local t t,other@example.test t t"
                assert value("SELECT entry_limit FROM decision_settings") == "20"
                shown = {d["id"][-2:]: (d["status"], d["mine"], d["distil"]) for d in call("state?project="+third)["decisions"]}
                assert shown == {"d1": ("active", True, None), "d2": ("active", False, None),
                                 "d6": ("active", True, None), "d7": ("active", True, "waits"), "d8": ("active", True, "waits"),
                                 "d9": ("active", True, "waits")}, shown
                out = call(f"projects/{third}/entries/retired")["decisions"]
                assert [(d["id"][-2:], d["body"], d["status"]) for d in out] == [("d4", "From v1.", "obsolete")], out
                docs = {d["title"]: d["task_list"] for d in call(f"projects/{third}/plan")["docs"]}
                assert docs == {"Tasks from v1": True, "Guide": False}, docs
                if i:
                    print("✓ Each decision and preference is its person's: the accepter's, a waiting chat proposal in force "
                          "and queued, the import's proposal retired and readable, its checklist still marked, both preferences global, the limit 20. A short line "
                          "holds for its feature's stream. Three long decisions are in force, unchanged and wait for their pass.")
            if backfill:
                assert migration(146) == review
                assert value("SELECT job_follow_up FROM runs WHERE prompt='Original request'") == "t"
                assert value("SELECT result_read FROM background_jobs WHERE label='Earlier job'") == "f"
                if i == 0:
                    follow_up = migration(145)
                    assert follow_up
                else:
                    assert migration(145) == follow_up
                    print("✓ Backfilled 0145 once, keeping the original 0146 receipt and earlier job settings.")
            other=call("state?project="+second)
            targets=call(f"projects/{second}/environments")["environments"]
            if per_project:
                assert [(t["id"],t["name"],t["kind"],t["verify"],t["active"]) for t in targets]==targets_before, targets
            else:
                old=next(t for t in targets if t["active"])
                assert old["name"]=="Old VM" and old["kind"]=="tailscale" and old["platform"]=="unknown"
                assert not old["address"] and not old["has_runner"] and old["verify"]=="echo old-check"
                assert any(t["kind"]=="local" and not t["verify"] for t in targets)
            if has_records:
                cards=call(records+"/plan")["features"]
                assert len(cards)==2 and any(c["id"]==feature for c in cards)
                # Repair old 0.2 links once. Clearing a linked decision bumps
                # each affected feature's revision and the project's once.
                links = [] if reset_memory else [final]
                assert all(c["decisions"]==links and
                           c["revision"]==(revisions[c["id"]] if per_project else 2)+int(reset_memory)
                           for c in cards), cards
                assert [d["id"] for d in other["decisions"]]==links
                plan=next(p["plan_revision"] for p in other["projects"] if p["id"]==second)
                assert plan==rev+(0 if per_project else 1)+int(reset_memory), (plan, rev)
                assert other["presets"][0]["model"]=="sample"
                assert snapshot["presets"][0]["model"]==("sample" if i==0 else "edited")
                assert call("models")["cache"]["data"]["windows"][0]["used"]==51
            else:
                assert not other["presets"] and not snapshot["presets"]
            appearance={"profile":"Compact","style":"Sepia","theme":"Dark"}
            # The retired converter_direct is still sent by older clients and ignored.
            converter={"converter_profile":"deck","converter_style":"canopy"}
            defaults={"converter_profile":"doc","converter_style":"dossier"}
            assert snapshot["preferences"]==other["preferences"]=={**appearance,**(converter if i else defaults)}
            with fetch("") as page:
                html=page.read().decode()
                import re
                asset=re.search('src="(/assets/[^"]+\\.js)"',html)[1]
                assert b"Roadmap" in fetch(asset.lstrip("/")).read()
            if i==0:
                new_decision=call(f"projects/{p}/decisions",{"body":"New decision"})["id"]
                call("preferences",{**converter,"converter_direct":True})
                call("preferences",{"profile":"Compact","style":"Sepia"})
                call(f"projects/{p}/features",{"title":"New feature","status":"next"})
                fresh=call("projects",{"path":str(base/"fresh"),"create":True})["id"]
                assert not call("state?project="+fresh)["presets"]
                if has_records:
                    call(f"projects/{p}/presets",{"role":"DEV","workload":"big","provider":"codex","model":"edited"})
            assert len(call(f"projects/{p}/plan")["features"])==1
        finally:
            stop(candidate,proc)
    print("✓ Upgrade respected the one-time decision reset and preserved rules, conversations, features, model defaults and dev targets.")

    # Rehearse a rollback without exposing a migrated database to the older host.
    assert not (state/"postgres/postmaster.pid").exists()
    newer = base / "after-upgrade"
    state.rename(newer)
    subprocess.run(["cp", "-a", "--", backup, state], check=True, timeout=60)
    proc = start(previous)
    try:
        assert {item["id"] for item in call("state")["projects"]} == seeded
        assert fingerprint() == previous_data, "The old state changed after restore"
        if entry:
            reveals()
    finally:
        stop(previous,proc)

    # The backup and work saved after cutover must both remain usable.
    state.rename(base/"recovered")
    newer.rename(state)
    proc = start(candidate)
    try:
        assert {item["id"] for item in call("state")["projects"]} == seeded | {fresh}
        assert call("state?project="+p)["preferences"] == {**appearance, **converter}
        assert call(f"projects/{p}/plan")["features"][0]["title"] == "New feature"
        if entry:
            if bell() == ["vault-closed"]:
                # Its folder was away for longer than the keeper waits.
                assert call("vault/open",{"password":vault_password.PASSWORD})=={"state":"ready"}
            reveals()
    finally:
        stop(candidate,proc)
    print("✓ Restored the pre-upgrade backup on the prior release, then reopened later work on the new host.")

    # Without a worker, queued work stays queued. An idle-looking port
    # must not hide it, even when only the private database is running.
    host(candidate, "db")
    postmaster = state / "postgres/postmaster.pid"
    try:
        postgres = Path("/proc", postmaster.read_text().splitlines()[0], "exe")
        sql("UPDATE runs SET status='queued' WHERE prompt='Original request'")
        launcher.launch(candidate, "install", env, "busy")
        assert postgres.exists()
        sql("UPDATE runs SET status='complete' WHERE prompt='Original request'")
        launcher.launch(candidate, "install", env)
        assert not postgres.exists() and not postmaster.exists()
    finally:
        if postmaster.exists():
            host(candidate, "stop")
    print("✓ Install checked queued work before stopping a standalone managed database.")


if __name__=="__main__":
    if not __debug__ or ctypes.CDLL(None).prctl(36, 1, 0, 0, 0):
        sys.exit("Run with assertions and Linux child process reaping available.")
    with scratch.folder("sf-upgrade-") as tmp:
        base=Path(tmp)
        previous=launcher.unpack(sys.argv[1],base/"previous")
        candidate=launcher.unpack(sys.argv[2],base/"candidate") if len(sys.argv)>2 else launcher.ROOT
        check(previous,candidate,base)
        # Keep the key across the restarts above. Once the fixture is finished,
        # removing this socket asks the keeper to leave on its next 30-second look.
        (base / "state/keeper/key.sock").unlink(missing_ok=True)
        launcher.reap(timeout=35)
