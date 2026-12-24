"""Snapshot test boxes. Only run via integration.py --testbox (or --testbox-ui),
after the rolling cases. The VM is a fake libvirt domain (tests/ops_transport.py)
whose disk is a folder; the fake tailnet shows the box offline while it is off.
No real hypervisor, VM or network is touched."""
import json
import subprocess
import time

import testbox
from testbox import DOMAIN, VMBOX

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
        self.until(lambda: not self.owner()["box"].get("devops"), "DevOps's turn to end")
        return [i for i in self.h.request("attention")["items"] if i["source"] == "test-box-reset"]


def register(h, project):
    api = h.request
    endpoint = f"projects/{project}/environments"
    machine = api(endpoint, {"action": "register", "machine": {
        "name": "Snap box", "kind": "tailscale", "address": VMBOX, "platform": "linux"}})["id"]
    return machine


def exercise(h, project, fresh):
    api = h.request
    pid, other = project["id"], fresh["id"]
    machine = register(h, pid)
    box = Snap(h, machine, pid, other)
    adopt(box)
    take_and_release(box)
    no_client(box)
    dead_holder(box)
    ready_not_built(box)
    exclusion(box)
    unknown_revert(box)
    restart_mid_revert(box)
    images(box)
    restart_mid_save(box)
    recovery_never_deleted(box)
    return box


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
    # The refused credential check left the VM off and on its snapshot.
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
        try:
            api(url, {**base, "snapshot": "clean"}, timeout=1)
            raise AssertionError("the check cannot be this fast")
        except TimeoutError:
            assert box.domain()["state"] == "running"
        # Back on the page while it runs: say so, not that the VM should be shut down.
        assert api(url, {**base, "snapshot": "clean"}, status=409)["error"] == \
            "The host is already checking this box."
        box.until(lambda: box.domain()["state"] == "shut off", "the VM to go off again")
    (box.home / "left-from-before").touch()
    api(url, {**base, "snapshot": "clean"})
    view = box.owner()["box"]
    assert (view["mode"], view["state"], view["power"]) == ("snapshots", "idle", "off"), view
    assert view["images"][0]["kind"] == "fresh" and view["images"][0]["gen"] == 1
    assert 3 * 3600 - 120 <= time.time() - view["images"][0]["since"] <= 3 * 3600 + 120, view
    assert view["vm"] == DOMAIN and view["recovery"] == "clean"
    member = box.view()
    assert "vm" not in member and "recovery" not in member and member["power"] == "off"
    assert set(box.domain()["snapshots"]) == {"clean", "with-creds", "live-state", "sf-fresh-1"}
    assert box.domain()["state"] == "shut off" and not (box.home / "left-from-before").exists()
    rows = h.sql(f"SELECT string_agg(kind||':'||snapshot||':'||gen,' ' ORDER BY kind) FROM box_images "
                 f"WHERE machine_id='{box.machine}'")
    assert rows == "fresh:sf-fresh-1:1 recovery:clean:0", rows
    assert api(url, {**base, "revision": box.owner()["revision"], "snapshot": "clean"},
               status=409)["error"] == "Stop using it as a test box first."
    print("✓ Owner adopts a listed offline snapshot as Fresh 1 after health and census; bad picks refused",
          flush=True)


def no_client(box):
    with testbox.broken_client(box.h):
        run = box.start("snapblocked")
        assert box.record("snapblocked", timeout=60)["take"]["error"] == NEEDS_LOOK
        box.finished(run)
    view = box.owner()["box"]
    assert view["state"] == "needs_look" and view["look"]["reason"] == "no_client", view
    assert box.domain()["state"] == "shut off" and len(box.reset_items()) == 1
    box.h.request(f"machines/{box.machine}/test-box/reset", {"revision": view["revision"]})
    assert box.owner()["box"]["state"] == "idle"
    print("✓ A take the server cannot connect for leaves the VM off on its image and names the reason", flush=True)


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
    box.until(lambda: not box.lease(), "the host to reset a dead holder's box", 60)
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
    box.until(lambda: box.lease() == "held", "the waiter to get the box once the check ends", 60)
    assert box.domain()["state"] == "running"
    h.sql(f"UPDATE runs SET status='failed',finished_at=now() WHERE id='{waiter}'")
    box.until(lambda: not box.lease(), "release of the waiter", 60)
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
    assert result["release"]["message"] == "The box could not be reset. DevOps will look at it.", result
    box.finished(run)
    time.sleep(6)
    assert len(box.calls("snapshot-revert")) == before + 1, "an unknown revert is never retried"
    view = box.owner()["box"]
    assert view["state"] == "needs_look" and view["power"] == "unknown", view
    assert view["look"]["reason"] == "unknown" and view["look"]["operation"] == "revert", view
    assert box.view()["look"] == {"reason": "unknown"}, "members see why, not more"
    assert [(i["level"]) for i in box.reset_items()] == ["red"], box.reset_items()
    blocked = box.start("snapblocked")
    assert box.record("snapblocked")["take"]["error"] == NEEDS_LOOK
    box.finished(blocked)
    assert len(box.calls("snapshot-revert")) == before + 1
    if "--testbox-ui" in __import__("sys").argv:
        return
    owner_reset(box)
    print("✓ An unknown revert blocks the box with one red item and is not retried; the owner resets it",
          flush=True)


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
    box.until(lambda: h.sql(f"SELECT operation->>'op' FROM test_boxes WHERE machine_id='{box.machine}'") == "revert",
              "the revert to start", 60)
    # The marker is written just before virsh runs. Stopping in between would
    # leave the hang for the owner's reset.
    box.until(lambda: "snapshot-revert" not in json.loads((box.libvirt / "inject.json").read_text() or "{}"),
              "virsh to hang", 10)
    h.stop()
    h.launch()
    box.until(lambda: box.owner()["box"]["state"] == "needs_look", "the interrupted revert to surface", 30)
    view = box.owner()["box"]
    assert view["look"]["reason"] == "unknown" and view["look"]["operation"] == "revert", view
    assert not box.lease() and len(box.reset_items()) == 1
    assert "interrupted" in box.events(), box.events()
    hung = len(box.calls("snapshot-revert"))
    time.sleep(5)
    assert len(box.calls("snapshot-revert")) == hung, "the host never retries an unknown revert"
    owner_reset(box)
    print("✓ A restart in the middle of a revert surfaces an unknown outcome and waits for the owner", flush=True)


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
    assert result["fresh"]["saved"] == {"image": "fresh", "gen": 2}, result["fresh"]
    assert result["fresh"]["state"] == "held" and result["fresh"]["image_age_hours"] == 0
    assert result["ready"]["saved"] == {"image": "ready", "gen": 1} and result["ready"]["image"] == "ready"
    # The box goes on as it was, without the checkout.
    assert result["after"]["output"]["stdout"] == "updated\ndependencies\n", result["after"]
    assert result["not fresh"]["error"].startswith("This box started from a Ready image."), result["not fresh"]
    names = set(box.domain()["snapshots"])
    assert {"sf-fresh-1", "sf-fresh-2", prefix + "1"} <= names, names
    # Released: off, and back on the new Fresh image.
    assert box.domain()["state"] == "shut off" and (box.home / "system").read_text() == "updated\n"
    view = box.owner()["box"]
    assert [(i["kind"], i["gen"], i.get("project")) for i in view["images"]] == [
        ("fresh", 2, None), ("ready", 1, "Calculator")] and view["previous"], view
    assert [i["kind"] for i in box.view()["images"]] == ["fresh", "ready"] and "previous" not in box.view()
    print("✓ An agent saves the updated system as Fresh and its dependencies as Ready, keeps the box, and no saved "
          "credential goes in", flush=True)

    box.inject({"snapshot-create-as": "refuse"})
    run = box.start("snapuse")
    result = box.record("snapuse", timeout=180)
    box.finished(run)
    assert result["take"]["image"] == "ready" and result["on ready"]["output"]["stdout"] == "updated\ndependencies\n"
    assert result["fresh"]["image"] == "fresh" and result["on fresh"]["output"]["stdout"] == "updated\n", result
    assert result["refused"]["saved"] == {"image": "fresh", "message":
        "Not saved: the VM refused the new image. It may be out of disk space."}, result["refused"]
    assert result["still"]["output"]["stdout"] == "updated\n"
    assert result["newer"]["saved"] == {"image": "fresh", "gen": 3}, result["newer"]
    assert result["behind"]["image"] == "ready" and "newer than this Ready" in result["behind"]["notes"][-1], result
    # One earlier image is kept, older ones go.
    names = set(box.domain()["snapshots"])
    assert "sf-fresh-1" not in names and {"sf-fresh-2", "sf-fresh-3"} <= names, names
    print("✓ The next run starts from Ready, or from Fresh when it asks; a refused image leaves the old one and the "
          "box in use; one earlier image is kept", flush=True)

    # The owner goes back to the image before, and forth.
    revision = box.owner()["box"]["revision"]
    path = f"machines/{box.machine}/test-box/previous"
    api(path, {"revision": revision}, remote=h.USER, status=403)
    for generation in (2, 3):
        api(path, {"revision": revision})
        assert box.owner()["box"]["images"][0]["gen"] == generation

    # A new image that does not start never replaces the old one.
    run = box.start("snapbad")
    result = box.record("snapbad", timeout=240)
    box.finished(run)
    assert "the new image did not start" in result["save"]["error"], result["save"]
    assert result["clean"]["output"]["stdout"] == "old image\n", result["clean"]
    assert box.owner()["box"]["images"][0]["gen"] == 3
    names = set(box.domain()["snapshots"])
    assert {"sf-fresh-2", "sf-fresh-3"} == {n for n in names if n.startswith("sf-fresh-")}, names
    print("✓ The owner can go back to the earlier Fresh image; an image that does not start is dropped", flush=True)


def restart_mid_save(box):
    h = box.h
    box.inject({"snapshot-create-as": "hang"})
    run = box.start("snapsave")
    box.until(lambda: h.sql(f"SELECT operation->>'op' FROM test_boxes WHERE machine_id='{box.machine}'") == "create",
              "the image to be written", 60)
    box.until(lambda: "snapshot-create-as" not in json.loads((box.libvirt / "inject.json").read_text() or "{}"),
              "virsh to hang", 10)
    h.stop()
    h.launch()
    box.until(lambda: box.owner()["box"]["state"] == "needs_look", "the interrupted save to surface", 30)
    view = box.owner()["box"]
    assert view["look"]["operation"] == "create" and view["images"][0]["gen"] == 3 and not box.lease(), view
    revision = view["revision"]
    h.request(f"machines/{box.machine}/test-box/reset", {"revision": revision})
    assert box.calls("snapshot-revert")[-1][-1] == "sf-fresh-3"
    print("✓ A restart in the middle of a save keeps the current image and waits for the owner", flush=True)


def recovery_never_deleted(box):
    api, h = box.h.request, box.h
    url = f"machines/{box.machine}/test-box"
    revision = box.owner()["box"]["revision"]
    machine_revision = box.owner()["revision"]
    box.recovery_kept()
    # Every owner path that touches images or the box leaves it alone.
    assert api(url, {"revision": machine_revision, "reset": "snapshots", "vm": DOMAIN, "snapshot": "clean"},
               status=409)["error"] == "Stop using it as a test box first."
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
    # Stopping use removes only the records; the VM keeps every snapshot.
    api(url, {"revision": machine_revision, "remove": True})
    assert "box" not in box.owner()
    kept = {s for s in box.domain()["snapshots"] if s.startswith("sf-fresh-")}
    newest = max(int(s.rsplit("-", 1)[1]) for s in kept)
    box.recovery_kept()
    # Adopting again makes a new generation and never reuses a name.
    api(url, {"revision": box.owner()["revision"], "reset": "snapshots", "vm": DOMAIN, "snapshot": "clean"})
    assert box.owner()["box"]["images"][0]["gen"] == newest + 1
    assert kept | {"clean", f"sf-fresh-{newest + 1}"} <= set(box.domain()["snapshots"])
    box.recovery_kept()
    assert all(c[-1].startswith("sf-") for c in box.calls("snapshot-delete")), box.calls("snapshot-delete")
    print("✓ The adopted snapshot is never deleted or changed through any path", flush=True)
