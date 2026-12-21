"""Only run via integration.py --testbox-ui, with its disposable host and database."""
import json
import subprocess

import testbox


def check(h, project, fresh):
    h.request("projects/" + fresh["id"], {**fresh, "name": "Invoices"})
    box = testbox.exercise(h, project, fresh)

    def browser(phase):
        subprocess.run(["node", "tests/testbox.mjs", str(h.port), phase, json.dumps({"project": project["id"]})],
                       check=True, timeout=240)

    browser("look")
    assert box.owner()["box"]["state"] == "idle"
    # Another project's run holds the box and one run waits behind it.
    other = fresh["id"]
    holder = h.sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                         VALUES ('{other}','local','Installer check','DEV') RETURNING id)
                       INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify)
                         SELECT id,'build','Installer check','running',now(),'Local','' FROM c RETURNING id""").splitlines()[0]
    waiter = h.sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                         VALUES ('{project["id"]}','local','Second check','DEV') RETURNING id)
                       INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify)
                         SELECT id,'build','Second check','running',now(),'Local','' FROM c RETURNING id""").splitlines()[0]
    h.sql(f"""INSERT INTO box_leases(machine_id,holder_kind,run_id,project_id,login,role,why,phase,until,heartbeat_until,before)
              SELECT '{box.machine}','run','{holder}','{other}','local','DEV','installer check','held',
                     now()+interval '20 minutes',now()+interval '1 hour',reference FROM test_boxes
              WHERE machine_id='{box.machine}'""")
    h.sql(f"""INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,why,minutes,request_key,seen_until)
              VALUES ('{box.machine}',0,'run','{waiter}','{project["id"]}','local','DEV','second check',30,
                      gen_random_uuid(),now()+interval '1 hour')""")
    browser("in-use")
    h.sql(f"UPDATE runs SET status='failed',finished_at=now() WHERE id IN ('{holder}','{waiter}')")
    box.until(lambda: not box.lease(), "release of the fixture holder")
    print("✓ Test box block on Server machines and Environments, light, dark and phone", flush=True)
