"""Run directly for the local CLI, or via integration.py --media for the host.
SF_MEDIA_DIST optionally points at a trusted three-slide dist with an MP4 on slide 2.
"""
import base64
from html import unescape
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


INDEX = """<!doctype html>
<html lang="en"><head><title>Calculator · Adding up</title>
<link rel="stylesheet" href="brand.css"><link rel="stylesheet" href="deck.css">
<script src="deck.js" defer></script></head><body>
<header><strong>Calculator</strong><a href="https://example.invalid/">Release review</a></header>
<main><section><small>01 / Regression</small><h1>Adding up again.</h1>
<p>Our calculator used subtraction for addition.<br>One operator changed the result.</p></section>
<section hidden><div><small>02 / Replay</small><h2>Two plus three</h2>
<p>The same inputs now give the expected total.</p></div>
<video muted playsinline controls poster="assets/card.png">
<source src="assets/demo.webm" type="video/webm"><a href="assets/demo.webm">Play clip</a></video>
<img hidden class="print-poster" src="assets/card.png" alt="Result"></section>
<section hidden><small>03 / Next step</small><h2>Keep the test.</h2><p>Cover negative numbers in the next pass.</p></section></main>
<div class="speaker-notes" hidden><p>Private rehearsal</p></div>
<footer><span id="counter">1 / 3</span><button id="notes-toggle">Presenter</button>
<button id="previous">Previous slide</button><button id="next">Next slide</button></footer>
</body></html>"""
STYLE = """
body {background:var(--paper);color:#163442;margin:0;padding:4vw 6vw;box-sizing:border-box;
  min-height:100vh;display:grid;grid-template-rows:auto 1fr auto;font:2vw/1.35 sans-serif}
header,footer {display:flex;align-items:center;gap:1em;font-size:1.55vw}
header {justify-content:space-between;border-bottom:1px solid #16344250;padding-bottom:1.3em}
header strong:before {content:'+';background:#aaf3c6;border-radius:20%;margin-right:.45em;padding:.1em .36em}
main {align-self:center}
h1,h2 {font:normal 8vw/1.1 serif;letter-spacing:-.05em;margin:.23em 0}
h2 {font-size:5vw}
p {color:#465e64;max-width:44ch}
small {font:bold 1.25vw monospace;color:#24745f;letter-spacing:.08em;text-transform:uppercase}
section:nth-child(2):not([hidden]) {display:grid;grid-template-columns:1fr 54%;gap:3vw;align-items:center}
video {width:100%;border-radius:1vw}
button {border:none;background:#163442;color:white;font:inherit;border-radius:2em;padding:.7em 1.3em}
#previous {background:#e2e9e9;color:#163442;margin-left:auto}
"""
ENGINE = """
const slides = document.querySelectorAll('section');
let index = 0;
function move(step) {
  index = Math.max(0, Math.min(slides.length-1, index+step));
  slides.forEach((s,i) => s.hidden = i !== index);
  document.getElementById('counter').textContent = (index+1) + ' / ' + slides.length;
}
document.getElementById('next').onclick = () => move(1);
document.getElementById('previous').onclick = () => move(-1);
document.addEventListener('keydown', e => { if(e.key === 'ArrowUp') move(-1) });
"""


def example(root):
    assets = root / "assets"
    assets.mkdir()
    (root / "index.html").write_text(INDEX)
    (root / "brand.css").write_text(":root { --paper:#f5f4ed }")
    (root / "deck.css").write_text(STYLE)
    (root / "deck.js").write_text(ENGINE)
    video = assets / "demo.webm"
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=c=0x143441:s=800x450:r=15:d=3",
                    "-vf", "drawtext=text='2 + 3 =':fontcolor=white:fontsize=100:x=144:y=152,"
                           "drawtext=text='5':fontcolor=0x91f0ca:fontsize=136:x=561:y=136:enable='gte(t,0.5)'",
                    "-c:v", "libvpx", "-threads", "1", video], check=True)
    subprocess.run(["ffmpeg", "-v", "error", "-i", video, "-frames:v", "1", "-threads", "1",
                    assets / "card.png"], check=True)
    return video


def publish(dest, home):
    """Scripted Codex edit, using the chat-local installed helper."""
    assert home.name == "fixture-codex-home"
    assert Path(shutil.which("sc")).parent.name == ".subfloor-jobs"
    dest.mkdir(parents=True)
    with tempfile.TemporaryDirectory(dir=".") as name:
        dist = Path(name)
        supplied = home / "media-sample"
        if supplied.exists():
            shutil.copytree(supplied, dist, dirs_exist_ok=True, symlinks=True)
            video = next(dist.glob("assets/*.mp4"))
        else:
            video = example(dist)
        output = "demo" + video.suffix
        for args in (["check"], ["pack-deck", dist, "--output", dest/"slides.html"],
                     ["video", video, "--output", dest/output]):
            subprocess.run(["sc", "media", *args], stdout=subprocess.PIPE, check=True)
    return ("The calculator now returns five for two plus three.\n\n"
            f"[Open slides](slides.html) · [Watch demo]({output})")


def exercise(host, project):
    supplied = os.getenv("SF_MEDIA_DIST")
    pid = project["id"]
    url = f"projects/{pid}"
    skills = {s["name"]: s for s in host.request(url + "/skills")["skills"] if s["builtin"]}
    for name in ("make-video", "make-presentation"):
        assert skills[name]["trigger"] == "manual"
    ask = host.wait_for(host.request(url + "/runs", {"kind": "ask", "prompt": "repeat context"}), "complete")
    assert not ask["skills"] and "sc media" not in ask["answer"]
    if supplied:
        shutil.copytree(supplied, Path(host.env["CODEX_HOME"]) / "media-sample", symlinks=True)
    prompt = "Show the calculator fix in a deck and a short demo. $make-presentation $make-video"
    run = host.wait_for(host.request(url + "/runs", {"kind": "build", "prompt": prompt}), "verified")
    if supplied:
        shutil.rmtree(Path(host.env["CODEX_HOME"]) / "media-sample")
    assert set(run["skills"]) == {"make-presentation", "make-video"}
    assert len(run["outputs"]) == 2 and "Output warning" not in run["progress"], run
    outputs = {o["kind"]: o["url"].removeprefix("/api/") for o in run["outputs"]}
    worktree = Path(run["worktree"])
    assert worktree.parent == host.state/"worktrees"
    assert not (worktree/".subfloor-outputs"/run["id"]).exists()
    worktree.rename(host.state/"retired-media-tree")
    for output in outputs.values():
        host.request(output, remote=host.USER, status=404)
    headers, page = host.request(outputs["deck"], remote=host.OWNER, raw=True)
    assert "sandbox allow-scripts" in headers["Content-Security-Policy"]
    assert "connect-src 'none'" in headers["Content-Security-Policy"]
    assert b"NOTE_6982X" not in page and b"Private rehearsal" not in page
    assert b"example.invalid" not in page and b"data:image/" in page
    _, clip = host.request(outputs["video"], remote=host.OWNER, raw=True)
    assert page.count(base64.b64encode(clip)) == 1
    browser = ["node", "tests/media.mjs", str(host.port), pid, run["conversation_id"],
               str(page.count(b"data:font/")), "mp4" if supplied else "webm"]
    subprocess.run(browser, check=True)
    host.sql(f"UPDATE outputs SET expires_at=now() WHERE kind='video' AND run_id='{run['id']}'")
    host.request(outputs["video"], status=410)
    subprocess.run([*browser, "expired"], check=True)
    host.sql(f"DELETE FROM members WHERE login='local' AND project_id='{pid}'")
    host.request(outputs["deck"], status=404)
    print("✓ Chat-local sc, opt-in skills, worktree removal, remote access, expiry and revocation")


def local(sc, root):
    def run(*args, fail=False):
        result = subprocess.run([sc, "media", *args], cwd=root, capture_output=True, timeout=10)
        assert bool(result.returncode) == fail and b"Traceback" not in result.stderr, result
        return result.stderr if fail else result.stdout

    assert b"unchecked" in run("check")
    arch = root/"tools/plugins/arch-linux"
    for tool in ("deck", "check", "build"):
        script = arch / "presentation-pipeline/tools" / (tool + ".py")
        script.parent.mkdir(parents=True, exist_ok=True)
        script.write_text("raise AssertionError()")
    for plugins in (root/"tools", arch):
        assert b"presentation-pipeline tools found" in run("check", "--plugins", plugins)
    run("check", "--plugins", root/"missing", fail=True)
    dist = root/"dist"
    dist.mkdir()
    video = example(dist)
    packed = root/"slides.html"
    def pack(fail=False):
        output = run("pack-deck", dist, "--output", packed, fail=fail)
        assert packed.exists() != fail
        return output

    # Round-trip all content as bytes, including one large clip with a fallback.
    font = dist/"assets/font.woff2"
    font.write_bytes(b"wOF2test")
    css = dist/"brand.css"
    css.write_text("@font-face{src:url('assets/font.woff2')} body{background:url(assets/card.png)}")
    pack()
    html = packed.read_bytes()
    assert b"data:font/woff2" in html and html.count(b"data:image/png") == 3
    assert html.count(base64.b64encode(video.read_bytes())) == 1
    assert b"Private rehearsal" not in html and b"example.invalid" not in html
    assert html.index(b'id="next"') < html.index(b"function move")
    run("pack-deck", dist, "--output", packed, fail=True)
    assert packed.read_bytes() == html and packed.stat().st_mode & 0o777 == 0o600
    packed.unlink()
    alias = root/"alias"
    alias.symlink_to(dist)
    run("pack-deck", alias, "--output", packed, fail=True)
    run("pack-deck", dist, "--output", alias/"slides.html", fail=True)
    run("pack-deck", dist, "--output", root/".hidden.html", fail=True)
    assert not packed.exists() and not (dist/"slides.html").exists()
    fonts = dist/"assets/fonts"
    fonts.mkdir()
    (fonts/"DMMono-Regular.woff2").write_bytes(font.read_bytes())
    (fonts/"Private-Regular.woff2").write_bytes(font.read_bytes())
    css.write_text("@font-face{src:url(assets/fonts/DMMono-Regular.woff2)}"
                   "@font-face{src:url(assets/fonts/Private-Regular.woff2)}")
    other = fonts/"Private-OFL.txt"
    other.write_text("PRIVATE_NOTICE")
    (fonts/"Manrope-OFL.txt").symlink_to(other)
    pack()
    assert b"PRIVATE_NOTICE" not in packed.read_bytes() and b"data-sc-font-notice" not in packed.read_bytes()
    packed.unlink()
    notice = fonts/"DMMono-OFL.txt"
    for data in (b"", b"\xff", b"\0", b"A" * 8193, b"PRIVATE_NOTICE", b"</template><script>alert()</script>"):
        notice.write_bytes(data)
        err = pack(True)
        assert b"DMMono-OFL.txt" in err and b"PRIVATE_NOTICE" not in err
    notice.unlink()
    for link in (os.symlink, os.link):
        link(other, notice)
        assert b"DMMono-OFL.txt" in pack(True)
        notice.unlink()
    os.mkfifo(notice)
    assert b"DMMono-OFL.txt" in pack(True)
    notice.unlink()
    for bad in ("@import 'x.css'", "url(../assets/card.png)", "url('https://example.invalid/a.png')",
                "url(file:///etc/something.png)", "url(assets/.card.png)", "url(assets/%2e%2e/card.png)",
                "url(assets/./card.png)", "url(assets//card.png)", "url(assets/card.png", r"\75rl(x)",
                "image-set('card.png' 1x)", "url(assets/missing.webp)"):
        css.write_text(bad)
        pack(True)
    css.write_text(STYLE)
    index = dist/"index.html"
    for bad in ('<iframe src="assets/demo.webm"></iframe>', '<script src="unknown.js" defer></script>',
                '<video></video>', '<video><source src="assets/demo.webm" type="video/mp4"></video>',
                '<meta http-equiv="refresh" content="0">', '<img srcset="assets/card.png 1x">',
                '<img src="assets/../assets/card.png">', '<img src="/etc/hosts">',
                '<img src="https://example.invalid/a.png">', '<img src="assets/.env">',
                '<img src="assets/mislabel.png">', '<img src="assets/file.png" onload="bad()">'):
        (dist/"assets/mislabel.png").write_text("private text")
        index.write_text(INDEX.replace("<main>", "<main>" + bad))
        pack(True)
    index.write_text(INDEX)
    engine = dist/"deck.js"
    engine.write_text("throw Error('</script>')")
    pack(True)
    engine.write_text(ENGINE)
    outside = root/"outside.webm"
    video.rename(outside)
    video.symlink_to(outside)
    pack(True)
    video.unlink()
    os.link(outside, video)
    pack(True)
    video.unlink()
    os.mkfifo(video)
    pack(True)
    video.unlink()
    outside.rename(video)
    (dist/"assets").rename(root/"outside")
    (dist/"assets").symlink_to(root/"outside")
    pack(True)
    (dist/"assets").unlink()
    (root/"outside").rename(dist/"assets")
    stage = root/".subfloor-outputs/run"
    stage.mkdir(parents=True)
    target = stage/"demo.webm"
    run("video", video, "--output", target)
    assert target.read_bytes() == video.read_bytes()
    run("video", video, "--output", target, fail=True)
    run("video", video, "--output", root/"other.mp4", fail=True)
    for n in range(23):
        (stage/f"{n}.png").touch()
    run("video", video, "--output", stage/"too-many.webm", fail=True)
    (stage/"0.png").unlink()
    with (stage/"1.png").open("wb") as file:
        file.truncate(64 * 1024**2)
    run("video", video, "--output", stage/"too-big.webm", fail=True)
    video.write_text("#EXTM3U\nhttps://example.invalid/playlist")
    run("video", video, "--output", root/"bad.webm", fail=True)
    with video.open("wb") as file:
        file.write(target.read_bytes())
        file.truncate(25 * 1024**2)
        pack(True)
        file.truncate(33 * 1024**2)
    run("video", video, "--output", root/"large.webm", fail=True)
    if os.getenv("SF_MEDIA_DIST"):
        source = Path(os.environ["SF_MEDIA_DIST"])
        run("pack-deck", source, "--output", packed)
        raw = packed.read_bytes()
        assert b"data:video/mp4" in raw and b"NOTE_6982X" not in raw
        notices = re.findall(r'<template data-sc-font-notice="([^"]+)">(.*?)</template>', raw.decode(), re.S)
        brand = (source/"brand.css").read_text()
        expected = {}
        for family in ("DM Mono", "Instrument Sans", "Instrument Serif", "Manrope"):
            stem = family.replace(" ", "")
            notice = source/"assets/fonts"/(stem + "-OFL.txt")
            if f"assets/fonts/{stem}-" in brand and notice.is_file():
                expected[family] = notice.read_bytes()
        assert len(notices) == len(expected)
        assert {k: unescape(v).encode() for k, v in notices} == expected
    print("✓ Offline deck packing, static inventory, media staging, limits and rejected inputs")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        local(Path(sys.argv[1]).absolute() if len(sys.argv) > 1 else Path(__file__).resolve().parents[1]/"sc",
              Path(temp))
