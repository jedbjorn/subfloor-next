"""Guest-only upkeep. Run solely with the isolated fake tailnet and commands."""
from pathlib import Path
import subprocess
import tempfile

import testbox


def schedule(box, task, **options):
    api = box.h.request
    return api(f"machines/{box.machine}/test-box/upkeep",
               {"revision": box.owner()["box"]["revision"], "task": task}, **options)


def verified(box, action):
    sql = box.h.sql
    return sql(f"""SELECT count(*) FROM box_repairs WHERE machine_id='{box.machine}'
                   AND actor='server-devops' AND '{action}'=ANY(action) AND outcome='exited'
                   AND code=0 AND verified_at IS NOT NULL""") == "1"


def fwupd_stamps():
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        testbox.make_box(root)
        # Model root ownership without privileges. GNU find supplies the
        # actual type, permissions, link count, size and ctime.
        find = root / "fakebin/find"
        find.write_text(r"""#!/bin/sh
[ "$2" = -xdev ] || exec /usr/bin/find "$@"
dirs=$(printf %s "$4" | sed 's/%U:%G/0:0/')
files=$(printf %s "$4" | sed "s/%U:%G/$OWNER/")
exec /usr/bin/find "$1" -xdev -type d -printf "$dirs" -o -printf "$files"
""")
        find.chmod(0o755)
        home = root / "home/sf-test"

        def inventory(owner="0:0"):
            script = Path(__file__).resolve().parents[1] / "src/runner/boxes/fingerprint.sh"
            lines = subprocess.check_output(["/bin/sh", script], text=True, env={
                "HOME": str(home), "USER": "sf-test", "SF_BOX_ROOT": str(root),
                "PATH": f"{root}/fakebin:/usr/bin:/bin", "OWNER": owner}).splitlines()
            assert lines[-1] == "done\tok"
            return {line for line in lines if line.startswith(("path\t", "cred\t"))}

        stamps = [root / "var/lib/systemd/timers/stamp-fwupd-refresh.timer", root / "var/cache/fwupd/devices.json"]
        for path in stamps:
            path.parent.mkdir(parents=True)
            path.parent.chmod(0o755)
            path.touch()
            path.chmod(0o644)
        stamps[0].parent.parent.chmod(0o755)
        before = inventory()
        stamps[0].touch()
        replacement = stamps[1].with_suffix(".new")
        replacement.touch()
        replacement.chmod(0o644)
        replacement.replace(stamps[1])
        assert inventory() == before
        assert inventory("1000:0") != before and inventory("0:1000") != before
        for path in stamps:
            sibling = path.with_name("another")
            sibling.touch()
            assert inventory() != before
            sibling.unlink()
            path.parent.chmod(0o700)
            assert inventory() != before
            path.parent.chmod(0o755)
            path.chmod(0o600)
            assert inventory() != before
            path.chmod(0o644)
            path.write_bytes(b"x")
            assert inventory() != before
            path.write_bytes(b"")
            link = root / "outside"
            link.hardlink_to(path)
            assert inventory() != before
            path.unlink()
            assert inventory() != before
            path.symlink_to(link)
            assert inventory() != before
            link.replace(path)
            assert inventory() == before
        (home / ".netrc").write_text("private")
        assert "cred\t/home/sf-test/.netrc" in inventory()


def before_first_use(box):
    fwupd_stamps()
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
    fresh.until(lambda: verified(fresh, "startup"), "unattended startup before the first loan")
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
    fresh.until(lambda: verified(fresh, "reboot"), "a different boot ID, access and guest readiness")
    assert boot.read_text().startswith("a3a3fb1f")
    assert h.sql("SELECT count(*) FROM runs") == turns
    temp = status.with_suffix(".tmp")
    temp.write_text(initial)
    temp.replace(status)
    fresh.until(lambda: not fresh.owner()["box"]["live"], "removed guest to leave the shared pool")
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
    box.until(lambda: verified(box, "update"), "idle upkeep after the borrower left and the host restarted")
    assert not verified(box, "reboot")
    assert (box.root / "fake-state/update").read_text().splitlines() == ["updated", "proved"]
    assert "sample 2" in (box.root / "fake-state/packages").read_text()
    assert "upkeep" not in box.owner()["box"]
    print("✓ Idle update ran once after release, survived host restart and passed a separate package check", flush=True)
