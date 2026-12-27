"""Find controls in the desktop client by the name a screen reader gets.

The client has no test hook. WebKit describes each page to assistive tools over
AT-SPI, so a test can look up a control's place and use the real mouse there.
Only the suite's private session bus is used: no launcher, no user service.
"""
import atexit
import contextlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

SERVICE = Path("/usr/share/dbus-1/accessibility-services/org.a11y.atspi.Registry.service")


class ScreenReader:
    def __init__(self):
        assert os.environ["SF_TEST_DISPLAY"] == os.environ["HOME"]
        # The client reads both settings when it starts.
        os.environ.pop("NO_AT_BRIDGE", None)
        os.environ["AT_SPI_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]
        command = re.search(r"^Exec=(\S+)", SERVICE.read_text(), re.M)[1]
        registry = subprocess.Popen([command], stdout=subprocess.DEVNULL)
        atexit.register(registry.terminate)
        # A client that gets a key while its last reader leaves crashes in GTK,
        # so one reader stays as long as the test does.
        stays = subprocess.Popen([sys.executable, "-B", __file__, "--stay"])
        atexit.register(stays.terminate)

    def look(self, name="", role="", window="Subfloor", description=""):
        """The [role, name] of all this window shows, in reading order, and a box for each match."""
        # The library remembers earlier pages, so each look is a new process.
        look = subprocess.run([sys.executable, "-B", __file__, window, name, role, description],
                              capture_output=True, text=True, timeout=10)
        # Nothing to read yet, or the page changed meanwhile.
        return json.loads(look.stdout) if look.returncode == 0 else ([], [])

    def box(self, name, role="", window="Subfloor", timeout=30, description=""):
        """The x, y, width and height of the one control with this name (a pattern), once it is still."""
        until = time.monotonic() + timeout
        last = None
        while True:
            shown, boxes = self.look(name, role, window, description)
            if len(boxes) == 1 and boxes == last:
                return boxes[0]
            if time.monotonic() > until:
                raise AssertionError(f"Found {boxes} for {role or 'control'} {name!r} in {window}: "
                                     + ", ".join(f"{kind} {label!r}" for kind, label in shown if label))
            last = boxes

    def find(self, name, role="", window="Subfloor", description=""):
        """The middle of that control, for a click."""
        x, y, width, height = self.box(name, role, window, description=description)
        return x + width // 2, y + height // 2


def look(window, name, role, description=""):
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi
    Atspi.set_timeout(2000, 5000)
    shown, boxes = [], []

    def children(node):
        return filter(None, (node.get_child_at_index(i) for i in range(node.get_child_count())))

    def walk(node):
        kind, label = node.get_role_name(), " ".join((node.get_name() or "").split())
        # AT-SPI 2.52 calls role 43 "push button". Newer versions call it "button".
        if kind == "push button":
            kind = "button"
        shown.append([kind, label])
        if ((name or role) and re.fullmatch(name, label, re.I) and role in ("", kind)
                and (not description or node.get_description() == description)):
            box = node.get_extents(Atspi.CoordType.WINDOW)
            if box.width > 0 and box.height > 0:
                boxes.append([box.x, box.y, box.width, box.height])
        for child in children(node):
            walk(child)

    for app in children(Atspi.get_desktop(0)):
        for frame in children(app):
            if frame.get_name() == window:
                walk(frame)
    print(json.dumps([shown, boxes]))


def stay():
    """Read every program that comes, and never leave."""
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib
    Atspi.set_timeout(2000, 5000)
    while True:
        # A program that starts or ends meanwhile is read at the next turn.
        with contextlib.suppress(GLib.Error):
            desktop = Atspi.get_desktop(0)
            desktop.clear_cache()
            for i in range(desktop.get_child_count()):
                if app := desktop.get_child_at_index(i):
                    app.get_child_count()
        time.sleep(.1)


if __name__ == "__main__":
    stay() if sys.argv[1:] == ["--stay"] else look(*sys.argv[1:])
