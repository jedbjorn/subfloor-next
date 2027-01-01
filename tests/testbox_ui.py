"""Only run via integration.py --testbox-ui, with its disposable host and database."""
import json
import subprocess

import testbox
from waiting import until


def check(h, project, fresh):
    h.request("projects/" + fresh["id"], {**fresh, "name": "Invoices"})
    box = testbox.Box(h, testbox.discovered(h, testbox.BOX), project["id"], fresh["id"])
    testbox.dirtied(box)

    def browser(phase, **options):
        fixture = {"project": project["id"], "missingSandbox": str(box.root / ".missing-sandbox"), **options}
        subprocess.run(["node", "tests/testbox.mjs", str(h.port), phase, json.dumps(fixture)],
                       check=True, timeout=240)

    browser("look")
    assert box.owner()["box"]["state"] == "idle"
    testbox.temporary(box, browser)
    # A setup issue has one owner action. Keep the driver from resolving
    # this synthetic finding until the owner runs the real guest probe.
    h.sql(f"""WITH fault AS (UPDATE test_boxes
               SET state='needs_look',revision=revision+1,
                   look='{{"reason":"setup","repair":"blocked","note":"Start the guest network service."}}'
               WHERE machine_id='{box.machine}' RETURNING machine_id,revision)
             INSERT INTO box_repairs(machine_id,revision,reason,tools,observed_at)
               SELECT machine_id,revision,'setup','{{}}',now() FROM fault""")
    assert box.view(fresh["id"])["look"] == {"reason": "setup"}
    alerts = [i for i in h.request("attention")["items"] if i["source"] == "test-box-setup"]
    assert len(alerts) == 1 and alerts[0]["level"] == "red"
    assert all(i["source"] != "test-box-setup" for i in h.request("attention", remote=h.USER)["items"])
    url = f"machines/{box.machine}/test-box/recheck"
    revision = box.owner()["box"]["revision"]
    h.request(url, {"revision": revision}, remote=h.USER, status=403)
    h.request(url, {"revision": revision - 1}, status=409)
    before = h.sql("SELECT count(*) FROM ops_requests")
    browser("setup")
    assert box.owner()["box"]["state"] == "idle"
    assert not [i for i in h.request("attention")["items"] if i["source"] == "test-box-setup"]
    assert h.sql("SELECT count(*) FROM ops_requests") == before
    assert h.sql(f"""SELECT verified_at IS NOT NULL FROM box_repairs
                     WHERE machine_id='{box.machine}' AND revision={revision}""") == "t"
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
    until(lambda: not box.lease(), "release of the fixture holder")
    print("✓ Test box block on Server machines and Environments, light, dark and phone", flush=True)

    # Snapshot mode: adopt through the form, then an unknown reset.
    import testbox_snapshots
    machine = testbox.discovered(h, testbox.VMBOX)
    snap = testbox_snapshots.Snap(h, machine, project["id"], other)
    browser("register")
    assert snap.owner()["box"]["mode"] == "snapshots"
    testbox_snapshots.unknown_revert(snap)
    snap.handed()
    browser("unknown")
    assert snap.owner()["box"]["state"] == "idle" and snap.domain()["state"] == "shut off"
    print("✓ Snapshot box adoption, image age, power and the unknown reset, light, dark and phone", flush=True)

    # A failed managed repair has no automatic probe left. Its owner can
    # reset directly from the card without starting a conversation.
    h.sql(f"""WITH fault AS (UPDATE test_boxes
               SET state='needs_look',revision=revision+1,
                   look='{{"reason":"capability","repair":"blocked","note":"Check the package source."}}'
               WHERE machine_id='{snap.machine}' RETURNING machine_id,revision)
             INSERT INTO box_repairs(machine_id,revision,reason,tools,observed_at,outcome,code)
               SELECT machine_id,revision,'capability','{{shellcheck}}',now(),'exited',1 FROM fault""")
    browser("managed-repair")
    assert snap.owner()["box"]["state"] == "idle" and snap.domain()["state"] == "shut off"

    # One real request on a freshly discovered guest. Only the dedicated
    # account exists. Keep the same request waiting while correcting it.
    machine = testbox.designate(h, "bench", "linux", new=True)
    bench = testbox.Box(h, machine, project["id"], other)
    root = bench.folder / "boxes/bench.example.ts.net"
    (root / "home/sf-test").rmdir()
    testbox.make_box(root, "tester")
    run = bench.start("first_login")
    denied = bench.handed()
    assert denied["first_login"] and "first_login" not in bench.view()
    request = h.sql(f"SELECT id FROM box_queue WHERE run_id='{run['id']}' AND status='blocked'")
    assert request and not bench.lease()
    url = f"machines/{machine}/test-box"
    edit = {"revision": bench.owner()["revision"], "account": "tester"}
    h.request(url, edit, remote=h.USER, status=403)
    h.request(url, {**edit, "account": "nosuch"}, status=400)
    assert bench.owner()["box"]["state"] == "needs_look"
    browser("account")
    assert bench.record("first_login")["release"]["result"] == "clean"
    bench.finished(run)
    assert h.sql(f"SELECT id FROM box_queue WHERE run_id='{run['id']}' AND status='finished'") == request
    assert bench.owner()["box"]["account"] == "tester"
    assert h.sql("SELECT count(*) FROM ops_requests") == before
    assert h.sql(f"SELECT count(*) FROM box_events WHERE machine_id='{machine}' AND kind='taken'") == "1"
    # Losing access later must never allow switching away from a loan's history.
    (root / "home/tester").rename(root / "home/sf-test")
    later = bench.start("first_login")
    assert "first_login" not in bench.handed()
    h.request(url, {**edit, "account": "sf-test"}, status=409)
    bench.cancel_blocked(later)
