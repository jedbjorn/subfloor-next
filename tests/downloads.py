"""Check actual Linux WebKit saves using only loopback fixtures.

desktop.display supplies a disposable home, private session bus, fake
system-browser opener and working directory.
"""
import contextlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import stat
import subprocess
import sys
import threading
import time


RUN = "5817d3b3-bb75-4021-91ee-0c39aef01b30"
BASE = f"/api/runs/{RUN}"
OUTPUT = f"/api/outputs/{RUN}"
PATCH = f"subfloor-{RUN}.patch"
SAMPLES = {
    BASE + "/patch": (PATCH, "application/octet-stream", b"diff --git a/totals b/totals\n"),
    BASE + "/report?download=true": (f"subfloor-sprint-{RUN}.html", "text/html",
                                    b"<!doctype html><title>Private sprint report</title>"),
    OUTPUT: ("Estimate proof.png", "image/png", b"\x89PNG\r\n\x1a\n\x00private-proof"),
    BASE + "/bundle": (f"subfloor-{RUN}.bundle", "application/octet-stream", b"# v2 git bundle\n"),
    BASE + "/patch?round=3": (f"subfloor-{RUN}-round-3.patch", "text/plain; charset=utf-8", b"round 3"),
}
CSV = b"run_id,total_seconds\r\n" + RUN.encode() + b",61.375\r\n"
DOC = b"# Field notes\n"
INVALID = [
    f'<a href="{OUTPUT}" download="../escape.png">Traversal</a>',
    f'<a href="{OUTPUT}" download="image.desktop">Executable</a>',
    f'<a href="{OUTPUT}" download="wrong.mp4">Wrong MIME</a>',
    f'<a href="{BASE}/patch?round=4" download>Redirect</a>',
    f'<a href="{BASE}/patch?round=5" download>Expired</a>',
    f'<a href="http://localhost:PORT{OUTPUT}" download="other.png">Other origin</a>',
    '<a href="data:text/csv,private" download="subfloor-timing.csv">Data URI</a>',
    '<a id="bad" download="subfloor-timing.csv">HTML disguised as CSV</a>',
]


@contextlib.contextmanager
def busy_network():
    """Hold this client's WebKit network process, as a computer short of time does."""
    home, held = ("HOME=" + os.environ["HOME"]).encode(), []
    for entry in Path("/proc").glob("[0-9]*"):
        with contextlib.suppress(OSError):
            if (entry / "comm").read_text().startswith("WebKitNetwork") and home in (entry / "environ").read_bytes().split(b"\0"):
                held.append(int(entry.name))
    assert held, "This client's network process was not found"
    try:
        for pid in held:
            os.kill(pid, signal.SIGSTOP)
        yield
        time.sleep(.6)
    finally:
        for pid in held:
            os.kill(pid, signal.SIGCONT)


def workspace(target, reader, press, shot, wait_until, x11, run, files):
    """Exercise the real app and the fixture provider's outputs via integration.py --desktop."""
    home = Path(os.environ["HOME"])
    folder = home / "Downloads" / "Subfloor"
    assert Path.cwd().parent == home

    def pixels(box):
        x, y, width, height = box
        return subprocess.check_output(["import", "-window", target, "-crop", f"{width}x{height}+{x}+{y}",
                                        "-depth", "8", "rgb:-"], timeout=4)

    shot("outputs", target)
    for name in ("slides.html", "proof.png", "clip.webm", "notes.md"):
        press(re.escape(name), "link")
        reader.find("Download output", "link")
        if name == "slides.html":
            title = reader.box("Slide one", "heading")
            first = pixels(title)
            press("Next", "button")
            reader.find("Slide two", "heading")
            assert pixels(title) != first, "Next did not advance the sandboxed deck"
        elif name == "clip.webm":
            # ffmpeg testsrc2 renders a changing timecode in the top left. Exclude
            # the central play button, pointer and built-in progress controls.
            x, y, width, height = reader.box("", "video")
            timecode = x + width // 10, y + height // 20, width * 2 // 5, height // 4
            press("Play", "button")
            frames = set()
            for _ in range(3):
                time.sleep(.25)
                frames.add(pixels(timecode))
            assert len(frames) == 3, "WebM playback did not advance"
        press("Download output", "link")
        wait_until((folder / name).is_file)
        assert hashlib.sha256((folder / name).read_bytes()).hexdigest() == files[name]
        shot("save-" + name.split(".")[0], target)
        x11("key", "Escape")
        time.sleep(.4)
    press("Docs", "button")
    # The client's request for the file can overtake the file itself.
    save = reader.find("Download Markdown", "button")
    with busy_network():
        x11("windowfocus", "--sync", target, "mousemove", "--window", target, *save, "click", "1")
    wait_until((folder / "Field notes.md").is_file)
    assert (folder / "Field notes.md").read_text() == "# Field notes"
    press("Sprints", "button")
    press("Timing", "button")
    press("Download CSV", "button")
    csv = folder / "subfloor-timing.csv"
    wait_until(csv.is_file)
    header, row, end = csv.read_bytes().split(b"\r\n")
    assert header.startswith(b"run_id,kind,workload,") and not end
    assert row.startswith(run.encode() + b",build,") and b"Calculate totals" not in row
    assert not list(Path.cwd().iterdir()) and not (home / "opened-urls").exists()
    shot("save-timing", target)


def sent(target, press, shot, wait_until, name, digest):
    """Click a file in the chat whose message carried it."""
    saved = Path(os.environ["HOME"]) / "Downloads" / "Subfloor" / name
    press(f".*{re.escape(name)}.*", "link")
    time.sleep(.5)
    shot("save-sent", target)
    wait_until(saved.is_file)
    assert hashlib.sha256(saved.read_bytes()).hexdigest() == digest


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        attachment = None
        status = 200
        if self.path == "/api/status":
            mime, data = "application/json", b'{"running":0,"action_needed":0}'
        elif self.path == "/":
            links = "".join(f'<a href="{path}" download="{name if path == OUTPUT else ""}">{name}</a>'
                            for path, (name, _, _) in SAMPLES.items())
            bad = "".join(INVALID).replace("PORT", str(self.server.server_port))
            html = f"""<!doctype html><meta charset="utf-8">
                <style>body{{margin:0}}a,button{{display:block;width:500px;height:40px}}</style>
                {links}
                <a id="local" download="subfloor-timing.csv">Save CSV</a>
                <button data-blob-download="md">Download Markdown</button>
                <button data-blob-download="csv">Download CSV</button>
                {bad}
                <iframe sandbox="allow-scripts" src="/deck"></iframe>
                <script src="/exports.js"></script>"""
            mime, data = "text/html", html.encode()
        elif self.path == "/exports.js":
            # Use the same synchronous temporary anchor as the workspace.
            script = """
                const csv = CSV_SOURCE, doc = DOC_SOURCE
                const blob = (body, type) => URL.createObjectURL(new Blob([body], {type:type+';charset=utf-8'}))
                document.getElementById('local').href = blob(csv, 'text/csv')
                document.getElementById('bad').href = blob('<script>location="/executed"</script>', 'text/html')
                for (const button of document.querySelectorAll('button')) button.onclick = () => {
                    const md = button.dataset.blobDownload === 'md'
                    const link = document.createElement('a')
                    link.hidden = true
                    link.download = md ? 'Field notes.md' : 'subfloor-timing.csv'
                    link.href = md ? blob(doc, 'text/markdown') : blob(csv, 'text/csv')
                    document.body.append(link)
                    link.click()
                    link.remove()
                }
                new MutationObserver(records => {
                    if (!records.some(r => r.addedNodes[0]?.role === "status")) return
                    const status = document.querySelector('[role=status]')?.innerText
                    if (status) fetch(status === 'Saved in Downloads / Subfloor' ? '/saved' :
                        status.startsWith('Could not save') ? '/failed' : '/unexpected')
                }).observe(document.body, {childList:true})
                if (window.webkit?.messageHandlers?.subfloorDownload) fetch('/exposed')
                document.querySelector('a').click()
            """.replace("CSV_SOURCE", json.dumps(CSV.decode())).replace("DOC_SOURCE", json.dumps(DOC.decode()))
            mime, data = "text/javascript", script.encode()
        elif self.path == "/deck":
            mime, data = "text/html", f"""<!doctype html>
                <a href="{OUTPUT}" download="from-frame.png">Frame download</a>
                <script>document.querySelector('a').click()</script>""".encode()
        elif self.path in SAMPLES:
            name, mime, data = SAMPLES[self.path]
            if self.path != OUTPUT:
                attachment = name
        elif self.path == BASE + "/patch?round=4":
            self.send_response(302)
            self.send_header("Location", BASE + "/patch")
            self.end_headers()
            return
        elif self.path == BASE + "/patch?round=5":
            status, mime, data = 410, "text/plain", b"expired"
        elif self.path in ("/saved", "/failed", "/unexpected", "/executed", "/exposed"):
            self.server.events.append(self.path)
            mime, data = "text/plain", b""
        else:
            self.send_error(404)
            return
        self.send_response(status)
        if self.path == "/":
            self.send_header("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'")
        if attachment:
            self.send_header("Content-Disposition", f'attachment; filename="{attachment}"')
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def interact(executable, window, click, shot, wait_until):
    # Called by desktop.interact after verifying the private X server.
    home = Path(os.environ["HOME"])
    assert Path.cwd().parent == home
    custom = "--custom-directory" in sys.argv
    root = home / ("My Downloads" if custom else "Downloads")
    folder = root / "Subfloor"
    if custom:
        config = Path(os.environ["XDG_CONFIG_HOME"])
        config.mkdir()
        (config / "user-dirs.dirs").write_text('XDG_DOWNLOAD_DIR="$HOME/My Downloads"\n')
        root.mkdir()
        folder.symlink_to(Path.cwd(), target_is_directory=True)
    client = subprocess.Popen([executable])
    try:
        target = window("^Subfloor$")
        time.sleep(1.5)
        if custom:
            click(target, 110, 20)
            assert not list(Path.cwd().iterdir())
            folder.unlink()
            folder.mkdir(mode=0o700)
            (folder / PATCH).symlink_to(home / "escape")
            click(target, 110, 20)
            duplicate = folder / PATCH.replace(".patch", " (1).patch")
            wait_until(duplicate.exists)
            assert duplicate.read_bytes() == SAMPLES[BASE + "/patch"][2]
            assert (folder / PATCH).is_symlink() and not (home / "escape").exists()
            assert not (home / "Downloads").exists()
            return

        expected = {name: data for name, _, data in SAMPLES.values()}
        expected.update({"subfloor-timing.csv": CSV, "Field notes.md": DOC, "subfloor-timing (1).csv": CSV})
        for index in range(len(expected)):
            click(target, 110, 20 + index * 40)
        click(target, 110, 20)
        expected[PATCH.replace(".patch", " (1).patch")] = expected[PATCH]
        shot("download", target)

        def contents():
            return {p.name: p.read_bytes() for p in folder.glob("*") if p.is_file()}

        try:
            wait_until(lambda: contents() == expected, timeout=5)
        except AssertionError:
            raise AssertionError((list(expected), list(contents()))) from None
        assert stat.S_IMODE(folder.stat().st_mode) == 0o700
        assert all(stat.S_IMODE(p.stat().st_mode) == 0o600 for p in folder.iterdir())
        for index in range(len(INVALID)):
            click(target, 110, 20 + (len(SAMPLES) + 3 + index) * 40)
        shot("download-failure", target)
        assert contents() == expected, list(contents())
        assert not list(Path.cwd().iterdir()) and not (root / "escape.png").exists()
        assert not (home / "opened-urls").exists(), "Saving an attachment launched another application"
    finally:
        client.terminate()
        client.wait(timeout=5)


def exercise():
    import desktop
    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.events = []
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            desktop.display(server.server_port, "--downloads")
            assert server.events == ["/saved"] * (len(SAMPLES) + 4) + ["/failed"] * len(INVALID), server.events
            server.events.clear()
            desktop.display(server.server_port, "--downloads", "--custom-directory")
            assert server.events == ["/failed", "/saved"], server.events
        finally:
            server.shutdown()
            worker.join(timeout=5)
    print("✓ Desktop patch, report, attachment, Git bundle, CSV and Markdown saves, private XDG folders, collisions and blocked downloads")


if __name__ == "__main__":
    exercise()
