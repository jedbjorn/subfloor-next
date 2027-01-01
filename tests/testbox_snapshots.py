"""Snapshot test boxes. Only run via integration.py --testbox (or --testbox-ui),
after the rolling cases. The VM is a fake libvirt domain (tests/ops_transport.py)
whose disk is a folder; the fake tailnet shows the box offline while it is off.
No real hypervisor, VM or network is touched."""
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
    images(box)
    restart_mid_save(box)
    recovery_never_deleted(box)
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
        ("with-creds", 409, "Remove the saved credentials first."),
    ]:
        assert api(url, {**base, "snapshot": snapshot}, status=status)["error"] == error, snapshot
    assert api(url, {**base, "vm": "other-vm", "snapshot": "clean"}, status=400)["error"] == \
        "Pick a snapshot from the list."
    cache = box.libvirt / "snapshots" / DOMAIN / "clean/home/sf-test/.cache/subfloor/test-files"
    cache.mkdir(parents=True)
    assert api(url, {**base, "snapshot": "clean"}, status=409)["error"] == \
        "Choose a snapshot without cached Test files or workspaces."
    cache.rmdir()
    # The refused snapshot check left the VM off and on its snapshot.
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
        assert api(url, {**base, "snapshot": "clean"}, status=400, timeout=60)["error"] == testbox.NO_CLIENT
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
    assert view["images"][0]["kind"] == "fresh" and view["images"][0]["gen"] == 1
    # The rolling cases can run for several minutes before adoption.
    assert view["images"][0]["since"] == box.domain()["snapshots"]["clean"]["created"], view
    assert view["vm"] == DOMAIN and view["recovery"] == "clean"
    member = box.view()
    assert "vm" not in member and "recovery" not in member and member["power"] == "off"
    assert set(box.domain()["snapshots"]) == {"clean", "with-creds", "live-state", "sf-fresh-1"}
    assert box.domain()["state"] == "shut off" and not (box.home / "left-from-before").exists()
    rows = h.sql(f"SELECT string_agg(kind||':'||snapshot||':'||gen,' ' ORDER BY kind) FROM box_images "
                 f"WHERE machine_id='{box.machine}'")
    assert rows == "fresh:sf-fresh-1:1 recovery:clean:0", rows
    assert api(url, {**base, "revision": box.owner()["revision"], "snapshot": "clean"},
               status=409)["error"] == "This box already has a managed reset image."
    print("✓ Owner adopts a listed offline snapshot as Fresh 1 after health and census; bad picks refused",
          flush=True)


def no_client(box):
    before = len(box.calls("snapshot-revert"))
    with testbox.broken_client(box.h):
        box.cancel_blocked(box.start("snapblocked"))
    view = box.owner()["box"]
    assert view["state"] == "needs_look" and view["look"]["reason"] == "no_client", view
    assert len(box.reset_items()) == 1
    assert len(box.calls("snapshot-revert")) == before + 1 and not box.lease()
    box.h.request(f"machines/{box.machine}/test-box/reset", {"revision": view["revision"]})
    assert box.owner()["box"]["state"] == "idle" and box.domain()["state"] == "shut off"
    print("✓ A failed connection after boot withholds the VM without a blind retry", flush=True)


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
    assert box.domain()["state"] == "shut off"
    assert not (box.home / "made-by-agent").exists() and not (box.home / "work").exists()
    reverts = [c[-1] for c in box.calls("snapshot-revert")]
    assert reverts[-2:] == ["sf-fresh-1", "sf-fresh-1"], reverts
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
        "This project has no Ready image yet. Take fresh, install the dependencies, then save it as ready."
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
    assert result["release"]["message"] == "The host could not verify the reset. The box is withheld for the owner to check.", result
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
    api(f"machines/{box.machine}/test-box/accept", {"revision": revision}, status=409)
    api(url, {"revision": revision})
    view = box.owner()["box"]
    assert (view["state"], view["power"], view["cleanup"]["result"]) == ("idle", "off", "reset"), view
    assert box.calls("snapshot-revert")[-1][-1] == "sf-fresh-1"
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


def images(box):
    """Agents keep Fresh and Ready current while they work."""
    api, h = box.h.request, box.h
    prefix = "sf-ready-" + box.pid.replace("-", "")[:8] + "-"
    run = box.start("snapsave")
    result = box.record("snapsave", timeout=120)
    box.finished(run)
    refused = result["credentials"]
    assert refused["message"] == "Not saved. Remove these saved credentials first." and \
        refused["credentials"] == ["/home/sf-test/.config/gh/hosts.yml"], refused
    assert "private workspace" in result["workspace"]["error"], result["workspace"]
    assert "Fresh" in result["data"]["error"], result["data"]
    assert result["fresh"]["saved"] == {"image": "fresh", "gen": 2}, result["fresh"]
    assert "checkout" in result["checkout"]["error"], result["checkout"]
    assert result["fresh"]["state"] == "held" and result["fresh"]["image_age_hours"] == 0
    assert result["ready"]["saved"] == {"image": "ready", "gen": 1} and result["ready"]["image"] == "ready"
    # The box goes on as it was, without the checkout.
    assert result["after"]["output"]["stdout"] == "updated 1\ndependencies\n", result["after"]
    assert result["not fresh"]["error"].startswith("This box started from a Ready image."), result["not fresh"]
    names = set(box.domain()["snapshots"])
    assert {"sf-fresh-1", "sf-fresh-2", prefix + "1"} <= names, names
    # Released: off, and back on the new Fresh image.
    assert box.domain()["state"] == "shut off" and (box.root / "opt/system").read_text() == "updated 1\n"
    view = box.owner()["box"]
    assert [(i["kind"], i["gen"], i.get("project")) for i in view["images"]] == [
        ("fresh", 2, None), ("ready", 1, "Calculator")] and view["previous"], view
    assert [i["kind"] for i in box.view()["images"]] == ["fresh", "ready"] and "previous" not in box.view()
    print("✓ An agent saves the updated system as Fresh and its dependencies as Ready, keeps the box, and no saved "
          "credential goes in", flush=True)

    handoff(box)
    run = box.start("snapuse")
    result = box.record("snapuse", timeout=180)
    box.finished(run)
    assert result["take"]["image"] == "ready" and result["on ready"]["output"]["stdout"] == "updated 1\ndependencies\n"
    assert result["fresh"]["image"] == "fresh" and result["on fresh"]["output"]["stdout"] == "updated 1\n", result
    assert result["newer"]["saved"] == {"image": "fresh", "gen": 3}, result["newer"]
    assert "no Ready image" in result["stale"]["error"], result["stale"]
    assert result["behind"]["image"] == "fresh", result
    # One earlier image is kept, older ones go.
    names = set(box.domain()["snapshots"])
    assert "sf-fresh-1" not in names and {"sf-fresh-2", "sf-fresh-3"} <= names, names
    print("✓ The next run starts from Ready, or from Fresh when it asks; a stale Ready never undoes a Fresh update", flush=True)

    # The owner goes back to the image before, and forth.
    revision = box.owner()["box"]["revision"]
    path = f"machines/{box.machine}/test-box/previous"
    api(path, {"revision": revision}, remote=h.USER, status=403)
    for generation in (2, 3):
        api(path, {"revision": revision})
        assert box.owner()["box"]["images"][0]["gen"] == generation

    # A refused write and a failed boot both withhold the box; neither
    # publishes a replacement, returns a lease or retries behind the scenes.
    box.inject({"snapshot-create-as": "refuse"})
    for scenario, operation in [("snaprefuse", "create"), ("snapbad", "start")]:
        before = len(box.calls("snapshot-create-as"))
        run = box.start(scenario)
        result = box.record(scenario, timeout=240)
        box.finished(run)
        assert result["save"]["error"] == NEEDS_LOOK and result["again"]["error"] == NEEDS_LOOK, result
        view = box.handed()
        assert not box.lease() and view["look"]["operation"] == operation and view["images"][0]["gen"] == 3, view
        assert len(box.calls("snapshot-create-as")) == before + 1
        api(f"machines/{box.machine}/test-box/reset", {"revision": view["revision"]})
        assert not (box.root / ".no-boot").exists()
        assert (box.root / "opt/system").read_text() == "updated 2\n"
    print("✓ Failed writes and boot leave the current image intact and the box withheld", flush=True)


def restart_mid_save(box):
    h = box.h
    box.inject({"snapshot-create-as": "hang"})
    run = box.start("snapsave")
    until(lambda: h.sql(f"SELECT operation->>'op' FROM test_boxes WHERE machine_id='{box.machine}'") == "create", "the image to be written", 60)
    until(lambda: "snapshot-create-as" not in json.loads((box.libvirt / "inject.json").read_text() or "{}"), "virsh to hang", 10)
    hung = len(box.calls("snapshot-create-as"))
    h.stop()
    h.launch()
    until(lambda: box.owner()["box"]["state"] == "needs_look" and not box.lease(), "the interrupted save to release its lease")
    view = box.owner()["box"]
    assert view["look"]["operation"] == "create" and view["images"][0]["gen"] == 3, view
    # This run had already received its grant. Stop the restarted fixture
    # before reset so it cannot ask for another batch and start over.
    h.request(f"runs/{run['id']}/cancel", {})
    h.wait_for(run, "cancelled")
    revision = box.handed()["revision"]
    h.request(f"machines/{box.machine}/test-box/reset", {"revision": revision})
    assert box.calls("snapshot-revert")[-1][-1] == "sf-fresh-3"
    assert len(box.calls("snapshot-create-as")) == hung, "an unknown save is never replayed"
    assert box.owner()["box"]["state"] == "idle" and box.domain()["state"] == "shut off"
    print("✓ A restart in the middle of a save keeps the current image and waits for the owner", flush=True)


def recovery_never_deleted(box):
    api, h = box.h.request, box.h
    url = f"machines/{box.machine}/test-box"
    revision = box.owner()["box"]["revision"]
    machine_revision = box.owner()["revision"]
    box.recovery_kept()
    # Every owner path that touches images or the box leaves it alone.
    assert api(url, {"revision": machine_revision, "reset": "snapshots", "vm": DOMAIN, "snapshot": "clean"},
               status=409)["error"] == "This box already has a managed reset image."
    api(url + "/release", {}, status=409)
    api(url + "/accept", {"revision": revision}, status=409)
    api(url + "/reset", {"revision": revision}, status=409)
    try:
        h.sql(f"DELETE FROM box_images WHERE machine_id='{box.machine}' AND kind='recovery'")
        raise AssertionError("the recovery record was deleted")
    except subprocess.CalledProcessError:
        pass
    try:
        h.sql(f"UPDATE box_images SET snapshot='other' WHERE machine_id='{box.machine}' AND kind='recovery'")
        raise AssertionError("the recovery record was changed")
    except subprocess.CalledProcessError:
        pass
    box.recovery_kept()
    # An obsolete registration request must not downgrade a managed guest.
    kept = set(box.domain()["snapshots"])
    api(url, {"revision": machine_revision, "remove": True}, status=409)
    assert box.owner()["box"]["mode"] == "snapshots"
    assert set(box.domain()["snapshots"]) == kept
    box.recovery_kept()
    assert all(c[-1].startswith("sf-") for c in box.calls("snapshot-delete")), box.calls("snapshot-delete")
    print("✓ The adopted snapshot is never deleted or changed through any path", flush=True)
