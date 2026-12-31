"""A test machine that is a VM of this server runs while it is used. Only run
via integration.py --testbox, last: box1 becomes the fake VM box1-vm. No real
hypervisor, VM or network is touched."""
import json
import subprocess
import time

import testbox

VM = "box1-vm"


def exercise(box):
    h, api = box.h, box.h.request
    libvirt = box.folder / "libvirt"
    url = f"machines/{box.machine}/test-box"
    offline = box.folder / "offline" / testbox.BOX

    def vms():
        return json.loads((libvirt / "domains.json").read_text())

    def state(name=VM):
        return vms()[name]["state"]

    def starts():
        return [c[-1] for c in map(json.loads, (libvirt / "calls.log").read_text().splitlines())
                if c[2] == "start"].count(VM)

    def notices():
        return [i for i in api("attention")["items"] if i["source"] == "test-box-reset"]

    h.stop()
    (libvirt / "domains.json").write_text(json.dumps(
        {**vms(), VM: {"state": "running", "offline": str(offline)}}))
    (libvirt / "inject.json").write_text("{}")
    h.env["SF_BOX_IDLE_SECONDS"] = "8"
    h.launch()

    # The guest says nothing about itself: nobody knows its VM, so it is left
    # alone until the owner picks it.
    time.sleep(12)
    assert "vm" not in box.owner()["box"] and "power" not in box.view()
    assert state() == "running" and state("other-vm") == "running"
    api(url + "/vm", {"vm": VM}, remote=h.USER, status=403)
    assert api(url + "/vm", {"vm": testbox.DOMAIN}, status=409)["error"] == "Another test box uses this VM."
    api(url + "/vm", {"vm": "not-listed"}, status=400)
    api(url + "/vm", {"vm": VM})
    assert box.owner()["box"]["vm"] == VM and "vm" not in box.view()
    print("✓ A machine whose VM is not certain is left running until the owner picks the VM", flush=True)

    off = lambda: box.owner()["box"].get("power") == "off"
    box.until(off, "the idle VM to shut down")
    view = box.owner()["box"]
    assert state() == "shut off" and view["state"] == "idle" and not view["look"], view
    assert not notices() and state("other-vm") == "running"
    assert h.sql(f"SELECT count(*) FROM ops_requests WHERE started_by='box' AND machine_id='{box.machine}'") == "0"
    print("✓ An idle VM is shut down and stays ready; a VM that is no test machine keeps running", flush=True)

    # A checkout starts it, and a loan keeps it up. The other machine is paused.
    others = f"UPDATE machine_maintenance SET paused=%s WHERE machine_id<>'{box.machine}' AND machine_id IN (SELECT machine_id FROM test_boxes)"
    h.sql(others % "true")
    before = starts()
    run = box.start("hold")
    assert box.record("hold-1", timeout=60)["take"]["state"] == "held"
    assert state() == "running" and starts() == before + 1
    time.sleep(12)
    assert state() == "running" and box.view()["power"] == "running"
    (box.signals / "go").touch()
    assert box.record("hold-2", timeout=90)["second"]["result"] == "clean"
    box.finished(run)
    box.until(off, "the VM to shut down after its loan")
    print("✓ A checkout starts the VM and keeps it up", flush=True)

    # Paused, it is the person's: neither switched off nor on.
    pause = f"UPDATE machine_maintenance SET paused=%s WHERE machine_id='{box.machine}'"
    h.sql(pause % "true")
    subprocess.run([str(box.folder / "virsh"), "-c", "qemu:///system", "start", "--domain", VM],
                   check=True, capture_output=True)
    time.sleep(14)
    assert state() == "running"
    h.sql(pause % "false")
    box.until(off, "the VM to shut down after the pause")
    print("✓ A paused machine is left alone", flush=True)

    h.sql(others % "false")

    # One refused start is tried again without anyone asking.
    (libvirt / "inject.json").write_text(json.dumps({"start": "refuse"}))
    run = box.start("insist")
    box.record("insist", timeout=90)
    box.finished(run)
    assert not notices()
    box.until(lambda: not box.lease() and off(), "return and shutdown", 90)

    # The second refusal withholds it with one notice, and the request waits.
    (libvirt / "inject.json").write_text(json.dumps({"start": ["refuse", "refuse"]}))
    run = box.start("insist")
    look = box.handed()
    assert (look["look"]["reason"], look["look"]["operation"]) == ("reset_failed", "start"), look
    assert len(notices()) == 1
    waiting = lambda: h.sql(f"SELECT status||':'||problem FROM box_queue WHERE run_id='{run['id']}'")
    box.until(lambda: waiting() == "waiting:The machine did not start.", "the request to wait and say why")
    api(url + "/recheck", {"revision": look["revision"]}, timeout=90)
    assert box.record("insist", timeout=60)["release"]["result"] == "clean"
    box.finished(run)
    assert not notices()
    print("✓ A failed start is tried once more, then shown; Check again starts it and the request goes on", flush=True)

    # The rule goes on after a restart of the server.
    box.until(lambda: not box.lease() and off(), "return and shutdown", 90)
    subprocess.run([str(box.folder / "virsh"), "-c", "qemu:///system", "start", "--domain", VM],
                   check=True, capture_output=True)
    h.stop()
    h.launch()
    # The server's own word for it can still be from before it was started.
    box.until(lambda: state() == "shut off" and off(), "a VM started by hand to shut down after a restart")
    calls = [json.loads(line) for line in (libvirt / "calls.log").read_text().splitlines()]
    assert not [c for c in calls if c[2] == "destroy" and c[-1] == VM], "never by force"
    assert not [c for c in calls if c[2] in ("start", "shutdown", "destroy") and c[-1] == "other-vm"]
    print("✓ A VM started by hand goes off too, also across a restart, and never by force", flush=True)

    # The cases after this one need the machine up and left alone.
    h.stop()
    del h.env["SF_BOX_IDLE_SECONDS"]
    subprocess.run([str(box.folder / "virsh"), "-c", "qemu:///system", "start", "--domain", VM],
                   check=True, capture_output=True)
    h.launch()
