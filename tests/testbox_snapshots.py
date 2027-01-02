"""Snapshot test boxes. Only run via integration.py --testbox (or --testbox-ui),
after the rolling cases. The VM is a fake libvirt domain (tests/ops_transport.py)
whose disk is a folder; the fake tailnet shows the box offline while it is off.
No real hypervisor, VM or network is touched."""
import tarfile
import io
import json
import subprocess
import time
from http.client import HTTPConnection

import testbox
from testbox import DOMAIN, VMBOX
from waiting import until

NEEDS_LOOK = testbox.NEEDS_LOOK


class Snap(testbox.Box):
    def __init__(self, h, machine, pid, other):
        super().__init__(h, machine, pid, other)
        self.root = self.folder / "boxes" / VMBOX
        self.home = self.root / "home/sf-test"
        self.libvirt = self.folder / "libvirt"

    def domain(self):
        return json.loads((self.libvirt / "domains.json").read_text())[DOMAIN]

    def calls(self, verb=None):
        lines = [json.loads(line) for line in (self.libvirt / "calls.log").read_text().splitlines()]
        return [c for c in lines if verb is None or verb in c]

    def virsh(self, *args):
        subprocess.run([str(self.folder / "virsh"), "-c", "qemu:///system", *args], check=True,
                       capture_output=True)

    def inject(self, effects):
        (self.libvirt / "inject.json").write_text(json.dumps(effects))

    def recovery_kept(self):
        assert "clean" in self.domain()["snapshots"]
        assert (self.libvirt / "snapshots" / DOMAIN / "clean").is_dir()
        assert not [c for c in self.calls("snapshot-delete") if "clean" in c], self.calls("snapshot-delete")

    def reset_items(self):
        until(lambda: not self.owner()["box"].get("devops"), "DevOps's turn to end")
        return [i for i in self.h.request("attention")["items"] if i["source"] == "test-box-reset"]


def exercise(h, project, fresh):
    pid, other = project["id"], fresh["id"]
    machine = testbox.discovered(h, VMBOX)
    box = Snap(h, machine, pid, other)
    adopt(box)
    first_free(box)
    dev_setup(box)
    take_and_release(box)
    no_client(box)
    dead_holder(box)
    ready_not_built(box)
    exclusion(box)
    unknown_revert(box)
    owner_reset(box)
    restart_mid_revert(box)
    return box


def dev_setup(box):
    """Run the actual setup proposal on a guest that powers off after each check."""
    h, pid, machine = box.h, box.pid, box.machine
    url = f"projects/{pid}/environments"
    prompt = "Check my project on the managed guest"
    script = "test -f calculator.py && git --version"
    answers = h.fixture_home / "ops-answers.json"
    answers.write_text(json.dumps({prompt: {"action": "setup", "target": "@box2", "activate": False,
                                           "verify": script, "packs": ["linux"]}}))
    before = len(box.calls("start"))
    assert box.domain()["state"] == "shut off"
    try:
        run = h.cli("admin", pid, prompt, "--manage")
        row = h.wait_for(run, "complete", pid, timeout=100)
    finally:
        answers.unlink()
    assert "Verification passed" in row["answer"], row["answer"]
    target = next(e for e in h.request(url)["environments"] if e["id"] == machine)
    assert not target["active"] and target["verify"] == script
    assert target["readiness"]["linux"]["state"] == "passed", target
    assert len(box.calls("start")) >= before + 3  # inspection, add-on, candidate
    assert box.domain()["state"] == "shut off" and not box.lease()
    assert not (box.home / ".config/subfloor-next/dev-machine").exists()
    h.request(url, {"action": "detach", "id": machine, "revision": target["settings_revision"]})
    print("✓ Project dev setup verified a cold managed guest and returned it after every step", flush=True)


def first_free(box):
    """Release box2 before box1, then free both together. Each goal runs once."""
    h, sql = box.h, box.h.sql

    def queued():
        sql("UPDATE machine_maintenance SET setup_until=now()+interval '1 hour' WHERE machine_id IN "
            "(SELECT machine_id FROM test_boxes)")
        run = box.start("pooled", box.other)
        until(lambda: sql(f"SELECT count(*) FROM box_matches m JOIN box_queue q ON m.queue_id=q.id "
                              f"WHERE q.run_id='{run['id']}' AND q.machine_id IS NULL") == "2", "one flexible request matching both boxes")
        return run

    cancelled = queued()
    h.request(f"runs/{cancelled['id']}/cancel", {})
    h.wait_for(cancelled, "cancelled")
    until(lambda: sql(f"SELECT status FROM box_queue WHERE run_id='{cancelled['id']}'") == "cancelled", "cancelled request to leave")
    for both in (False, True):
        run = queued()
        sql("UPDATE machine_maintenance SET setup_until='-infinity' WHERE machine_id IN "
            f"(SELECT machine_id FROM test_boxes WHERE {both} OR machine_id='{box.machine}')")
        seen = box.record("pooled", timeout=90)
        assert seen["take"]["box"] in (["box1", "box2"] if both else ["box2"]), seen
        box.finished(run)
        assert sql("SELECT run_id FROM box_events WHERE kind='taken' "
                   f"AND run_id IN ('{cancelled['id']}','{run['id']}')") == run["id"]
    assert not sql(f"SELECT 1 FROM project_environments WHERE project_id='{box.other}' "
                   "AND machine_id IN (SELECT machine_id FROM test_boxes)")
    print("✓ Local-only project takes the first free box once, even with simultaneous availability; cancellation gets neither",
          flush=True)


def handoff(box):
    """The other project can never list, take or inherit our Ready image."""
    for ending in ("released", "cancelled"):
        if ending == "cancelled":
            run = box.start("snapcancel")
            box.record("snapcancel")
            assert (box.home / "cancelled").exists()
            box.h.request(f"runs/{run['id']}/cancel", {})
            box.h.wait_for(run, "cancelled")
            until(lambda: not box.lease(), "reset after cancellation")
            assert box.owner()["box"]["cleanup"]["result"] == "reset"
        assert not (box.home / "cancelled").exists() and (box.root / "opt/system").read_text() == "updated 1\n"
        run = box.start("snapother", box.other)
        seen = box.record("snapother")
        assert "no Ready image" in seen["ready"]["error"]
        assert seen["take"]["image"] == "fresh" and seen["release"]["result"] == "reset"
        listed = next(b for b in seen["list"]["boxes"] if b["mine"])
        assert [i["kind"] for i in listed["images"]] == ["fresh"]
        box.finished(run)
    print("✓ Automatic reset after release and cancellation; another project gets only Fresh", flush=True)


def adopt(box):
    api, h = box.h.request, box.h
    url = f"machines/{box.machine}/test-box"
    # The pickers read the live lists. Owner only.
    vms = api(url + "/vms")["vms"]
    assert vms == [{"name": "other-vm", "power": "running"}, {"name": DOMAIN, "power": "off"}], vms
    api(url + "/vms", remote=h.USER, status=403)
    names = [s["name"] for s in api(url + "/snapshots?vm=" + DOMAIN)["snapshots"]]
    assert names == ["clean", "with-creds"], "a snapshot taken while running is never offered"
    assert api(url + "/snapshots?vm=not-listed", status=400)["error"] == "Pick a VM from the list."
    assert api(url + "/snapshots?vm=--domain", status=400)["error"] == "Pick a VM from the list."
    base = {"revision": 1, "reset": "snapshots", "vm": DOMAIN}
    for snapshot, status, error in [
        ("sf-fresh-1", 400, "Pick a snapshot the server did not make."),
        ("typed-name", 400, "Pick a snapshot from the list."),
        ("live-state", 400, "Pick a snapshot taken with the VM shut off."),
    ]:
        assert api(url, {**base, "snapshot": snapshot}, status=status)["error"] == error, snapshot
    assert api(url, {**base, "vm": "other-vm", "snapshot": "clean"}, status=400)["error"] == \
        "Pick a snapshot from the list."
    cache = box.libvirt / "snapshots" / DOMAIN / "clean/home/sf-test/.cache/subfloor/test-files"
    cache.mkdir(parents=True)
    # The refused picks left the VM off without changing snapshots.
    assert box.domain()["state"] == "shut off"
    assert not [c for c in box.calls("snapshot-create-as")], "nothing saved on a refused adoption"
    # A running VM is never powered off for an adoption.
    box.virsh("start", "--domain", DOMAIN)
    assert api(url, {**base, "snapshot": "clean"}, status=409)["error"] == "Shut down the VM first."
    assert box.domain()["state"] == "running"
    box.virsh("destroy", "--domain", DOMAIN)
    api(url, {**base, "snapshot": "clean"}, remote=h.USER, status=403)
    # The box is fine and the server cannot connect: said as such, VM off.
    with testbox.broken_client(h):
        failure = api(url, {**base, "snapshot": "clean"}, status=400, timeout=60)["error"]
        assert failure.startswith(testbox.NO_CLIENT) and "no system 'ssh' command found" in failure, failure
        assert box.domain()["state"] == "shut off"
        # The page is closed while the VM is up: the host finishes all the same.
        # Closed any earlier, nothing has begun and nothing would.
        page = HTTPConnection("127.0.0.1", h.port, timeout=60)
        page.request("POST", "/api/" + url, json.dumps({**base, "snapshot": "clean"}),
                     {"content-type": "application/json", **h.owner_headers()})
        until(lambda: box.domain()["state"] == "running", "the host to start the VM")
        page.close()
        # Back on the page while it runs: say so, not that the VM should be shut down.
        assert api(url, {**base, "snapshot": "clean"}, status=409)["error"] == \
            "The host is already checking this box. It will be free when that finishes."
        # Off is not the end: the host then goes back to the snapshot, which replaces the home.
        until(lambda: h.sql(f"SELECT operation IS NULL FROM test_boxes WHERE machine_id='{box.machine}'") == "t",
              "the host to end its check")
        assert box.domain()["state"] == "shut off"
    (box.home / "left-from-before").touch()
    api(url, {**base, "snapshot": "clean"})
    view = box.owner()["box"]
    assert (view["mode"], view["state"], view["power"]) == ("snapshots", "idle", "off"), view
    assert view["images"][0]["kind"] == "fresh" and view["images"][0]["gen"] == 0
    notes = h.sql(f"SELECT detail->'notes' FROM box_events WHERE machine_id='{box.machine}' "
                  "AND kind='registered' ORDER BY id DESC LIMIT 1")
    assert "cached Test files or workspaces" in notes, notes
    cache.rmdir()
    (box.home / ".cache/subfloor/test-files").rmdir()
    # The rolling cases can run for several minutes before adoption.
    assert view["images"][0]["since"] == box.domain()["snapshots"]["clean"]["created"], view
    assert view["vm"] == DOMAIN and view["recovery"] == "clean"
    member = box.view()
    assert "vm" not in member and "recovery" not in member and member["power"] == "off"
    assert set(box.domain()["snapshots"]) == {"clean", "with-creds", "live-state"}
    assert box.domain()["state"] == "shut off" and not (box.home / "left-from-before").exists()
    rows = h.sql(f"SELECT string_agg(kind||':'||snapshot||':'||gen,' ' ORDER BY kind) FROM box_images "
                 f"WHERE machine_id='{box.machine}'")
    assert rows == "recovery:clean:0", rows
    assert api(url, {**base, "revision": box.owner()["revision"], "snapshot": "clean"},
               status=409)["error"] == "This box already has a managed reset image."
    print("✓ Owner adopts the listed offline snapshot after health and census; bad picks refused",
          flush=True)


def no_client(box):
    before = len(box.calls("snapshot-revert"))
    with testbox.broken_client(box.h):
        run = box.start("snapblocked")
        def problem():
            return box.h.sql(f"""SELECT problem FROM box_queue WHERE run_id='{run['id']}'
                AND status='blocked' AND NOT EXISTS(SELECT FROM box_leases WHERE machine_id='{box.machine}')""")
        failure = until(problem, "the failed connection to return the snapshot and keep its request")
        assert "no system 'ssh' command found" in failure, failure
    view = box.owner()["box"]
    assert view["state"] == "idle" and view["look"] is None, view
    assert len(box.calls("snapshot-revert")) >= before + 2
    answer = box.record("snapblocked", timeout=90)
    assert answer["take"]["state"] == "held", answer
    box.finished(run)
    until(lambda: not box.lease() and box.domain()["state"] == "shut off", "the resumed snapshot to return")
    assert box.owner()["box"]["state"] == "idle"
    print("✓ The same snapshot request resumes when the connection works again", flush=True)


def take_and_release(box):
    run = box.start("snap")
    result = box.record("snap", timeout=90)
    take = result["take"]
    assert take["state"] == "held" and take["mode"] == "snapshots" and take["image"] == "fresh", take
    assert take["image_age_hours"] == 3, take
    assert result["made"]["output"]["stdout"] == "made\n"
    put = result["put"]
    assert put["state"] == "put" and put["path"].startswith("~/work/") and len(put["commit"]) == 12, put
    lines = result["git"]["output"]["stdout"].splitlines()
    assert "fixture" in lines and put["commit"] in lines, lines
    assert result["release"]["result"] == "reset", result["release"]
    box.finished(run)
    report = result["release"]["archive"]
    assert "example-too-large.bin" in report and "example:odd.txt" in report and ".git" in report, report
    found = box.h.sql(f"SELECT id FROM outputs WHERE run_id='{run['id']}' AND kind='archive'")
    assert found, report
    data = box.h.request(f"outputs/{found}", raw=True)[1]
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        assert archive.extractfile("./files/example-result.txt").read() == b"example\n"
        assert b"example-too-large.bin" in archive.extractfile("./skipped.txt").read()
        assert "./files/example-too-large.bin" not in archive.getnames()
    assert box.domain()["state"] == "shut off"
    assert not (box.home / "made-by-agent").exists() and not (box.home / "work").exists()
    reverts = [c[-1] for c in box.calls("snapshot-revert")]
    assert reverts[-2:] == ["clean", "clean"], reverts
    assert box.events().endswith("released:reset:released"), box.events()
    assert box.owner()["box"]["cleanup"]["result"] == "reset"
    print("✓ Take resets to Fresh and boots; put ships a git checkout; release reverts and powers off",
          flush=True)


def dead_holder(box):
    run = box.start("snapdie")
    assert box.record("snapdie", timeout=90)["made"]["state"] == "exited"
    assert (box.home / "dead-holder-file").exists()
    box.finished(run)
    until(lambda: not box.lease(), "the host to reset a dead holder's box", 60)
    assert box.events().endswith("released:reset:run_ended") or box.events().endswith("released:reset:heartbeat")
    assert box.domain()["state"] == "shut off" and not (box.home / "dead-holder-file").exists()
    print("✓ A holder that dies is reverted and powered off without anyone asking", flush=True)


def ready_not_built(box):
    run = box.start("snapready")
    assert box.record("snapready")["take"]["error"] == \
        "This project has no older Ready image. Use the pool snapshot."
    box.finished(run)


def exclusion(box):
    """A box is not handed over while a setup proof uses its machine."""
    h = box.h
    h.sql(f"UPDATE machine_maintenance SET setup_until=now()+interval '1 hour' WHERE machine_id='{box.machine}'")
    waiter = h.sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                         VALUES ('{box.pid}','local','Waits for a check','DEV') RETURNING id)
                       INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify)
                         SELECT id,'build','Waits for a check','running',now(),'Local','' FROM c RETURNING id""").splitlines()[0]
    h.sql(f"""INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,why,minutes,request_key,
                                    seen_until,image)
              VALUES ('{box.machine}',2,'run','{waiter}','{box.pid}','local','DEV','waits',30,gen_random_uuid(),
                      now()+interval '1 hour','fresh')""")
    time.sleep(5)
    assert not box.lease(), "granted while a setup proof holds the machine"
    assert box.domain()["state"] == "shut off"
    h.sql(f"UPDATE machine_maintenance SET setup_until='-infinity' WHERE machine_id='{box.machine}'")
    until(lambda: box.lease() == "held", "the waiter to get the box once the check ends", 60)
    assert box.domain()["state"] == "running"
    h.sql(f"UPDATE runs SET status='failed',finished_at=now() WHERE id='{waiter}'")
    until(lambda: not box.lease(), "release of the waiter", 60)
    assert box.domain()["state"] == "shut off"
    print("✓ A box waits while a check uses its machine, then goes to the next waiter", flush=True)


def unknown_revert(box):
    api, h = box.h.request, box.h
    run = box.start("snaphold")
    assert box.record("snaphold-1", timeout=90)["take"]["state"] == "held"
    before = len(box.calls("snapshot-revert"))
    box.inject({"snapshot-revert": "unknown"})
    (box.signals / "go").touch()
    result = box.record("snaphold-2", timeout=90)
    assert result["release"]["message"] == "The host could not verify the reset. The box is withheld for the server owner to check.", result
    box.finished(run)
    time.sleep(6)
    assert len(box.calls("snapshot-revert")) == before + 1, "an unknown revert is never retried"
    assert h.sql(f"SELECT count(*) FROM ops_requests WHERE started_by='box' AND machine_id='{box.machine}'") == "0"
    view = box.owner()["box"]
    assert view["state"] == "needs_look" and view["power"] == "unknown", view
    assert view["look"]["reason"] == "unknown" and view["look"]["operation"] == "revert", view
    assert box.view()["look"] == {"reason": "unknown"}, "members see why, not more"
    assert [(i["level"]) for i in box.reset_items()] == ["red"], box.reset_items()
    blocked = box.start("snapblocked")
    assert box.record("snapblocked")["take"]["error"] == NEEDS_LOOK
    box.finished(blocked)
    assert len(box.calls("snapshot-revert")) == before + 1
    print("✓ An unknown revert blocks the box with one red item and is not retried", flush=True)


def owner_reset(box):
    api = box.h.request
    url = f"machines/{box.machine}/test-box/reset"
    revision = box.owner()["box"]["revision"]
    api(url, {"revision": revision}, remote=box.h.USER, status=403)
    api(url, {"revision": revision})
    view = box.owner()["box"]
    assert (view["state"], view["power"], view["cleanup"]["result"]) == ("idle", "off", "reset"), view
    assert box.calls("snapshot-revert")[-1][-1] == "clean"
    assert not box.reset_items()


def restart_mid_revert(box):
    h = box.h
    box.inject({"snapshot-revert": "hang"})
    run = box.start("snapdie")
    until(lambda: h.sql(f"SELECT operation->>'op' FROM test_boxes WHERE machine_id='{box.machine}'") == "revert", "the revert to start", 60)
    # The marker is written just before virsh runs. Stopping in between would
    # leave the hang for the owner's reset.
    until(lambda: "snapshot-revert" not in json.loads((box.libvirt / "inject.json").read_text() or "{}"), "virsh to hang", 10)
    hung = len(box.calls("snapshot-revert"))
    h.stop()
    h.launch()
    until(lambda: box.owner()["box"]["state"] == "needs_look" and not box.lease(), "the interrupted revert to release its lease")
    view = box.owner()["box"]
    assert view["look"]["reason"] == "unknown" and view["look"]["operation"] == "revert", view
    assert len(box.reset_items()) == 1
    assert "interrupted" in box.events(), box.events()
    time.sleep(5)
    assert len(box.calls("snapshot-revert")) == hung, "the host never retries an unknown revert"
    # The unstarted loan survives the restart. Withdraw it while the box
    # is withheld, or the successful reset can immediately grant it.
    box.cancel_blocked(run)
    owner_reset(box)
    assert len(box.calls("snapshot-revert")) == hung + 1
    assert not h.sql(f"SELECT 1 FROM box_events WHERE run_id='{run['id']}' AND kind='taken'")
    print("✓ An interrupted revert is not replayed; cancelling the surviving request leaves the recovered box idle", flush=True)
