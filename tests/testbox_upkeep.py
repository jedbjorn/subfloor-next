"""Guest-only upkeep. Run solely with the isolated fake tailnet and commands."""
import testbox
from waiting import until


def schedule(box, task, **options):
    api = box.h.request
    return api(f"machines/{box.machine}/test-box/upkeep",
               {"revision": box.owner()["box"]["revision"], "task": task}, **options)


def verified(box, action):
    sql = box.h.sql
    return sql(f"""SELECT count(*) FROM box_repairs WHERE machine_id='{box.machine}'
                   AND actor='server-devops' AND '{action}'=ANY(action) AND outcome='exited'
                   AND code=0 AND verified_at IS NOT NULL""") == "1"


def before_first_use(box):
    h = box.h
    status = box.folder / "status.json"
    initial = status.read_text()
    machine = testbox.designate(h, "newguest", "linux", new=True)
    fresh = testbox.Box(h, machine, box.pid, box.other)
    root = box.folder / "boxes/newguest.example.ts.net"
    units = root / "fake-state/units-enabled"
    units.write_text("sshd.service enabled\n")
    ctl = root / "fakebin/systemctl"
    ctl.write_text(ctl.read_text() + """
if [ "$*" = "enable tailscaled.service" ]; then
    echo 'tailscaled.service enabled' >> "$SF_BOX_ROOT/fake-state/units-enabled"
fi
""")
    turns = h.sql("SELECT count(*) FROM runs")
    schedule(fresh, "prepare", remote=h.USER, status=403)
    schedule(fresh, "prepare")
    until(lambda: verified(fresh, "startup"), "unattended startup before the first loan")
    assert units.read_text().count("tailscaled.service enabled") == 1
    assert fresh.owner()["box"]["state"] == "idle"
    assert not h.sql(f"SELECT 1 FROM box_events WHERE machine_id='{machine}' AND kind='taken'")
    assert not h.sql(f"SELECT 1 FROM project_environments WHERE machine_id='{machine}'")
    boot = root / "proc/sys/kernel/random/boot_id"
    boot.parent.mkdir(parents=True)
    boot.write_text("8bea947c-f221-4742-85de-832bdd6d86b1\n")
    stub = root / "fakebin/systemd-run"
    stub.write_text("""#!/bin/sh
[ "$*" = "--on-active=3s systemctl reboot" ] || exit 3
echo a3a3fb1f-6243-4186-8cd2-6d63de715b36 > "$SF_BOX_ROOT/proc/sys/kernel/random/boot_id"
""")
    stub.chmod(0o755)
    schedule(fresh, "reboot")
    until(lambda: verified(fresh, "reboot"), "a different boot ID, access and guest readiness")
    assert boot.read_text().startswith("a3a3fb1f")
    assert h.sql("SELECT count(*) FROM runs") == turns
    temp = status.with_suffix(".tmp")
    temp.write_text(initial)
    temp.replace(status)
    until(lambda: not fresh.owner()["box"]["live"], "removed guest to leave the shared pool")
    print("✓ Unassigned guest prepared before first use and verified after a guest reboot without a model turn", flush=True)


def while_held(box):
    # A real borrower holds the guest when the owner schedules maintenance.
    stub = box.root / "fakebin/pacman"
    stub.write_text("""#!/bin/sh
state="$SF_BOX_ROOT/fake-state"
case "$*" in
    "-Syu --noconfirm")
        echo updated >> "$state/update"
        echo 'sample 2' >> "$state/packages"
        exit 0 ;;
    "-Dk")
        echo proved >> "$state/update"
        exit 0 ;;
esac
""" + stub.read_text())
    schedule(box, "reboot")
    assert box.owner()["box"]["upkeep"] == "reboot"
    schedule(box, "update", status=409)
    schedule(box, "cancel")
    schedule(box, "update")
    assert box.owner()["box"]["upkeep"] == "update"
    assert "upkeep" not in box.view()
    assert box.lease() == "held" and not (box.root / "fake-state/update").exists()


def after_return(box):
    until(lambda: verified(box, "update"), "idle upkeep after the borrower left and the host restarted")
    assert not verified(box, "reboot")
    assert (box.root / "fake-state/update").read_text().splitlines() == ["updated", "proved"]
    assert "sample 2" in (box.root / "fake-state/packages").read_text()
    assert "upkeep" not in box.owner()["box"]
    print("✓ Idle update ran once after release, survived host restart and passed a separate package check", flush=True)
