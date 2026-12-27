"""Desktop setup runs only against files, a fake sudo and local service stubs."""
import configparser
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import testbox

SYSTEMCTL = """#!/bin/sh
set -eu
state="$SF_BOX_ROOT/fake-state"
case "$1" in
    list-unit-files) exec /usr/bin/cat "$state/units-enabled" ;;
    list-units) exec /usr/bin/cat "$state/units-running" ;;
    show) [ "$2" = display-manager.service ]; echo @UNIT@ ;;
    is-active) [ "$3" = @UNIT@ ] ;;
    try-restart)
        [ "$*" = "try-restart --no-block @UNIT@" ]
        echo restart >> "$state/restarts"
        echo "$USER" > "$state/desktop" ;;
    *) exit 1 ;;
esac
"""
LOGINCTL = """#!/bin/sh
set -eu
state="$SF_BOX_ROOT/fake-state"
case "$1" in
    list-sessions)
        echo "c1 24 greeter"
        if [ -e "$state/desktop" ]; then echo "c2 1000 $USER"; fi ;;
    show-session)
        if [ "$2" = c1 ]; then
            echo "Class=greeter"
            echo "Type=x11"
            exit
        fi
        [ "$2" = c2 ]
        echo "Name=$(/usr/bin/cat "$state/desktop")"
        echo "Type=wayland"
        echo "Active=yes"
        echo "Class=user"
        echo "Remote=no"
        echo "Service=@SERVICE@" ;;
    show-user)
        [ "$2" = "$USER" ] && [ -f "$state/desktop" ] && [ ! -e "$state/unverified" ] || exit 1
        echo c2 ;;
    *) exit 1 ;;
esac
"""

CONFIG = {
    "gdm": ("gdm/custom.conf", "daemon", "AutomaticLogin"),
    "gdm3": ("gdm3/daemon.conf", "daemon", "AutomaticLogin"),
    "lightdm": ("lightdm/lightdm.conf", "Seat:seat0", "autologin-user"),
    "sddm": ("sddm.conf", "Autologin", "User"),
}


def setup(root, manager="gdm"):
    assert root.is_absolute() and root != Path("/") and (root / "fakebin/sudo").is_file()
    path, section, key = CONFIG.get(manager, CONFIG["gdm"])
    unit = manager + ".service"
    service = ("gdm" if manager == "gdm3" else manager) + "-autologin"
    (root / "fakebin/systemctl").write_text(SYSTEMCTL.replace("@UNIT@", unit))
    (root / "fakebin/loginctl").write_text(LOGINCTL.replace("@SERVICE@", service))
    (root / "fake-state/units-running").write_text(unit + " loaded active running\n")
    session = root / "usr/share/xsessions/guest.desktop"
    session.parent.mkdir(parents=True, exist_ok=True)
    session.touch()
    conf = root / "etc" / path
    conf.parent.mkdir(parents=True, exist_ok=True)
    conf.write_text(f"# keep this\n[Other]\n{key}=keep\n[{section}]\n{key}=\n")
    return conf


def exercise(script):
    # The fixture has no access to the host's sudo or service executables.
    for manager in (*CONFIG, "unknown"):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            testbox.make_box(root, "lab")
            config = setup(root, manager)
            state = root / "fake-state"

            def run(expected=0, user="lab"):
                result = subprocess.run(["/bin/sh", "-s", "--", "desktop"], input=script, cwd=root,
                    env={"USER": user, "PATH": str(root / "fakebin"), "SF_BOX_ROOT": str(root)})
                assert result.returncode == expected, (manager, result.returncode)

            original = config.read_bytes()
            if manager == "unknown":
                run(71)
                assert config.read_bytes() == original and not (state / "restarts").exists()
                continue
            run(70, user="root")
            run(70, user="lab\nUser=root")
            (state / "desktop").write_text("another")
            run(72)
            (state / "desktop").unlink()
            assert config.read_bytes() == original and not (state / "restarts").exists()
            copy = config.with_name("untouched")
            config.rename(copy)
            config.symlink_to(copy)
            run(74)
            assert copy.read_bytes() == original
            config.unlink()
            copy.rename(config)
            if manager == "sddm":
                extra = root / "usr/share/xsessions/other.desktop"
                extra.touch()
                run(73)
                extra.unlink()
            run()
            run()  # a verified desktop must never be bounced
            assert (state / "restarts").read_text() == "restart\n"
            values = configparser.ConfigParser()
            values.read(config)
            _, section, key = CONFIG[manager]
            assert values[section][key] == "lab"
            assert values["Other"][key] == "keep" and config.read_text().startswith("# keep this")
            if manager == "sddm":
                assert values[section]["Session"] == "guest.desktop"
            elif manager == "lightdm":
                assert values[section]["autologin-user-timeout"] == "0"
            else:
                assert values[section].getboolean("AutomaticLoginEnable")


if __name__ == "__main__":
    if len(sys.argv) > 1:
        setup(Path(sys.argv[1]))
    else:
        exercise(sys.stdin.buffer.read())
