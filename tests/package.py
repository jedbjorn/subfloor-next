"""Verify a freshly built Linux archive and optionally exercise its executables.

Run from the checkout used to build the archive. Tests never install the
launcher on the operator's desktop or connect to a running Subfloor instance.
Use only a trusted local build. --exercise runs the release suites serially.
"""
import argparse
from base64 import b64encode
import hashlib
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
from html.parser import HTMLParser
from urllib.parse import unquote, urljoin, urlsplit

from suites import SKIPPED


ROOT = Path(__file__).resolve().parents[1]


def links(tree):
    seen = 0
    for path in (tree / "README.md", tree / "INSTALL.md", tree / "desktop/README.md", *(tree / "docs").rglob("*.md")):
        for raw in re.findall(r"\[[^\[\]\n]+\]\(([^)\n]+)\)", path.read_text()):
            if raw.startswith(("http://", "https://", "mailto:")):
                continue
            name, _, fragment = unquote(raw.split(" ", 1)[0]).partition("#")
            target = (path.parent / name).resolve() if name else path
            assert target.is_relative_to(tree) and target.is_file(), (path, raw)
            if fragment and target.suffix in (".md", ".html"):
                page = target.read_text()
                headings = re.findall(r"^#+ (.+)$", page, re.MULTILINE)
                slugs = [re.sub(r"[^\w -]", "", h.lower()).strip().replace(" ", "-") for h in headings]
                assert fragment in slugs or f'id="{fragment}"' in page, (path, raw)
            seen += 1
    return seen


class HelpPage(HTMLParser):
    def __init__(self):
        super().__init__()
        self.targets = []
        self.anchors = set()
        self.headings = set()

    def handle_starttag(self, name, attrs):
        for key, value in attrs:
            if key == "id" and value:
                assert value not in self.anchors, value
                self.anchors.add(value)
                if name in ("h1", "h2", "h3", "h4", "h5", "h6"):
                    self.headings.add(value)
            if key in ("href", "src") and value:
                self.targets.append(value)


def check_help(web):
    """Check all internal destinations in the actual distributed pages."""
    folder = web / "help"
    pages = {f"{name}.html" for name in ("admin", "delivery", "jobs", "models", "tailscale", "workspace")}
    assert {p.name for p in folder.iterdir()} == pages | {"script.js", "style.css", "preview"}
    assert not re.search(r"@import\b|\burl\s*\(", (folder / "style.css").read_text(), re.I), "The bundled reader must work offline"
    assert {p.name for p in (folder / "preview").iterdir()} == {
        "checks-configure-phone.png", "revit-preview.png", "suggested-presets.png"}
    found = {}
    for page in pages:
        parser = HelpPage()
        parser.feed((folder / page).read_text())
        parser.close()
        assert parser.anchors and parser.targets, page
        found[page] = parser
    links = 0
    for page, data in found.items():
        for href in data.targets:
            url = urlsplit(urljoin(f"https://fixture.invalid/help/{page}", href))
            if url.netloc != "fixture.invalid":
                assert url.scheme in ("https", "http", "mailto"), (page, href)
                continue
            path = (web / unquote(url.path).lstrip("/")).resolve()
            assert path.is_relative_to(web) and path.is_file(), (page, href)
            if url.fragment and path.parent == folder and path.name in found:
                assert unquote(url.fragment) in found[path.name].anchors, (page, href)
            links += 1
    print(f"✓ {len(pages)} feature help pages and {links} local links and assets", flush=True)
    base = (ROOT / "docs/site-url.txt").read_text().strip()
    assert base.startswith("https://") and base.endswith("/")
    def published(page):
        return "docs/" + page.removesuffix(".html") + ".md" if base.endswith("/blob/main/") else "help/" + page

    return {f"{base}{published(page)}#{section}" for page, data in found.items() for section in data.headings}


def operator_docs(tree, headings):
    """Compare every public heading to the CLI bundled with this release."""
    with tempfile.TemporaryDirectory(prefix="sf-offline-docs-") as directory:
        def lookup(arg):
            return subprocess.run([tree / "bin/sf", "docs", arg], cwd=directory,
                                  env={"HOME": directory, "LANG": "C.UTF-8"},
                                  capture_output=True, check=True, text=True, timeout=5).stdout

        link = re.compile(r"\]\((https://[^\s)]+/(?:help/[a-z]+\.html|docs/[a-z]+\.md)#[a-z0-9-]+)\)")
        listed = link.findall(lookup("--list"))
        assert headings and set(listed) == headings, (headings - set(listed), set(listed) - headings)
        assert len(listed) == len(headings), "Duplicate CLI heading"
        for href in listed:
            excerpt = lookup(href)
            targets = link.findall(excerpt)
            assert targets and targets[0] == href and set(targets) <= headings, (href, targets)
            assert len(excerpt.rstrip("\n").encode()) <= 4096, href
        assert not list(Path(directory).iterdir()), "Offline docs should work without creating any local state"
    print(f"✓ {len(listed)} exact sections shared by offline CLI lookup and web help", flush=True)


def contents(tree):
    version = re.search(r"^SF_VERSION=(.+)$", (ROOT / "scripts/env").read_text(), re.MULTILINE)[1]
    web = tree / "web/dist" / version
    home = str(Path.home().resolve()).encode() + b"/"
    for path in tree.rglob("*"):
        if path.is_symlink():
            assert path.resolve().is_relative_to(tree) and path.exists(), path
        if not path.is_file():
            continue
        relative = path.relative_to(tree)
        assert relative.parts[0] in ("web", "scripts", "bin", "sc", "README.md", "INSTALL.md", "LICENSE", "NOTICE",
                                     "THIRD_PARTY_NOTICES.txt", "docs", "desktop", "VERSION"), path
        if relative.parts == ("VERSION",):
            # What the server reports and scripts/update compares with releases.
            assert path.read_text() == version + "\n"
            continue
        source = ROOT / relative
        if path.parent == tree / "bin":
            source = ROOT / ("desktop" if path.name == "subfloor-desktop" else "") / "target/release" / path.name
        data = path.read_bytes()
        assert data == source.read_bytes(), relative
        # Nothing from the machine that packaged it, binaries' panic paths included.
        assert home == b"//" or home not in data, f"{relative} contains the packaging home path"
        # Also reproduce the release worker's home check on a developer build.
        # Adjacent string literals in an executable can form a path here.
        assert b"/home/subfloor/" not in data, f"{relative} contains the sandbox home path"
    assert (tree / "scripts/install-stop").is_file() and (tree / "scripts/one-install").is_file() and (tree / "scripts/at-boot").is_file()
    assert (tree / "docs/site-url.txt").is_file()
    assert (tree / "docs/start.md").is_file()
    for name in ("LICENSE", "NOTICE", "THIRD_PARTY_NOTICES.txt"):
        assert (tree / name).is_file()
    assert {p.name for p in (tree / "docs/research").iterdir()} == {
        "v1-feature-parity.md", "v1-transfer.md", "role-posture.md"}
    for notice in ("md-converter", "inter", "jetbrains-mono"):
        assert (web / "licenses" / (notice + ".txt")).is_file()
    for name in ("scripts/subfloor", "scripts/setup", "scripts/update", "scripts/uninstall", "scripts/install-launcher", "scripts/sc", "scripts/subfloor-dev-runner", "scripts/subfloor-v1-export",
                 "bin/sf", "bin/subfloord", "bin/subfloor-desktop"):
        assert os.access(tree / name, os.X_OK), name
    assert (tree / "sc").is_symlink() and (tree / "sc").resolve() == tree / "scripts/sc"
    for url in re.findall(r'(?:src|href)="([^"]+)"', (web / "index.html").read_text()):
        if not url.startswith(("data:", "http:", "https:")):
            assert (web / url.lstrip("/")).is_file(), url
    operator_docs(tree, check_help(web))
    offline = (tree / "docs/feature-guide.html").read_bytes()
    guide = web / "guide"
    script = (guide / "script.js").read_bytes()
    served = (guide / "index.html").read_bytes()
    workflows = (ROOT / "docs/workflows.md").read_bytes()
    pattern = rb'data-src="preview/([\w-]+\.png)"'
    names = re.findall(pattern, served)
    assert names and names == re.findall(rb"^!\[[^\]]+\]\(preview/([\w-]+\.png)\)", workflows, re.M)
    assert {p.name for p in (guide / "preview").iterdir()} == {name.decode() for name in names}

    def screenshot(match):
        name = match[1].decode()
        data = (guide / "preview" / name).read_bytes()
        assert data == (tree / "docs/preview" / name).read_bytes(), name
        return b'src="data:image/png;base64,' + b64encode(data) + b'"'

    assert served.count(b"img-src 'self' data:;") == 1
    served = re.sub(pattern, screenshot, served)
    served = served.replace(b"img-src 'self' data:;", b"img-src data:;", 1)
    assert served.replace(b'<script src="script.js"></script>', b"<script>" + script + b"</script>") == offline
    requirements = (tree / "docs/requirements.md").read_text()
    rows = re.findall(r"^\| ([A-Z]+[0-9]+) \| (Available|Partial|Open|Retired|Later) \|", requirements, re.MULTILINE)
    assert rows and len(rows) == len(set(key for key, _ in rows))
    for key, status in rows:
        assert f'id="{key}" data-status="{status}"'.encode() in offline, key
    print(f"✓ {links(tree)} internal links and {len(rows)} checklist states, packaged files and both guides", flush=True)


def verify(archive, args):
    digest, filename = Path(str(archive) + ".sha256").read_text().split()
    assert filename == archive.name
    with archive.open("rb") as stream:
        assert hashlib.file_digest(stream, "sha256").hexdigest() == digest
    captures = args.capture.resolve() if args.capture else None
    if captures:
        captures.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(prefix="subfloor-bundle-") as work:
        stage = Path(work).resolve()
        tree = stage / archive.name.removesuffix(".tar.gz")
        with tarfile.open(archive, "r:gz") as bundle:
            for entry in bundle.getmembers():
                assert entry.uid == entry.gid == 0 and not entry.uname and not entry.gname, entry.name
            bundle.extractall(stage, filter="data")
        assert list(stage.iterdir()) == [tree] and not tree.is_symlink()
        contents(tree)
        home = stage / "home"
        home.mkdir()
        env = {k: os.environ[k] for k in ("PATH", "LANG", "CHROMIUM") if k in os.environ}
        env.update(HOME=str(home), XDG_DATA_HOME=str(home / "data"), XDG_STATE_HOME=str(home / "state"))
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            env["SF_PORT"] = str(sock.getsockname()[1])
        subprocess.run(["scripts/subfloor", "install"], cwd=tree, env=env, check=True)
        entry = home / "data/applications/dev.subfloor.next.local.desktop"
        assert list(entry.parent.glob("*.desktop")) == [entry]
        assert f'Exec="{tree}/scripts/subfloor" desktop' in entry.read_text()
        subprocess.run(["bin/sf", "--version"], cwd=tree, env=env, check=True)
        suites, skipped = [], []
        if args.exercise:
            suites.extend([[], ["--context", "--browser"], ["--browser"], ["--delivery"], ["--drive"], ["--progress"], ["--progress-ui"],
                           ["--planner-records", "--planner-browser"], ["--report", "--report-ui"],
                           ["--retries", "--browser"], ["--thinking"], ["--converter"], ["--converter-ui"],
                           ["--legacy"], ["--legacy-ui"], ["--starters"], ["--role-starters"], ["--attach"], ["--attach-ui"], ["--families"], ["--families-ui"],
                           ["--check-in"], ["--check-in-ui"], ["--compaction"], ["--compaction-ui"], ["--vault"], ["--vault-ui"], ["--research-ui"], ["--research-views"],
                           ["--role-handoff-ui"],
                           ["--units"], ["--units-ui"], ["--git-handoff"], ["--git-handoff-ui"],
                           ["--fleet"], ["--fleet-ui"], ["--media"], ["--outputs"], ["--outputs-ui"],
                           ["--disk"], ["--disk-ui"],
                           ["--opencode"], ["--opencode-ui"], ["--specs"], ["--specs-ui"],
                           ["--github"], ["--github-ui"], ["--maintenance"], ["--maintenance-ui"],
                           ["--maintenance-pr"], ["--maintenance-pr-ui"],
                           ["--bridge"], ["--bridge-ui"], ["--streams"], ["--streams-ui"],
                           ["--harness-updates"], ["--harness-updates-ui"],
                           ["--notify"], ["--notify-ui"], ["--acceptance"], ["--acceptance-pr"],
                           ["--acceptance-ui"], ["--diagnostics"], ["--diagnostics-ui"],
                           ["--helpers"], ["--helpers-ui"],
                           ["--packs"], ["--packs-ui"],
                           ["--checks"], ["--checks-ui"],
                           ["--event-intake"], ["--event-intake-ui"],
                           ["--sprint-go"], ["--sprint-go-ui"],
                           ["--ops-admin"], ["--ops-server"], ["--ops-ui"], ["--ops-onboard"], ["--ops-fleet"], ["--ops-limits"], ["--ops-limits-ui"],
                           ["--defaults"], ["--defaults-ui"], ["--select-model"], ["--model-list"],
                           ["--communication"], ["--communication-ui"], ["--docs"],
                           ["--questions"], ["--questions-ui"], ["--questions-cli"],
                           ["--references"], ["--references-ui"], ["--work-labels"], ["--work-labels-ui"],
                           ["--events"], ["--footprint"], ["--project-metadata"], ["--analytics-replay"]])
        if args.desktop:
            suites.extend([["--desktop"], ["--converter-ui", "--converter-desktop"]])
        if args.native_steering:
            suites.append(["--native-steering", "--native-helpers", "--native-units"])
            suites.append(["--native-opencode"])
            suites.append(["--native-streams"])
            suites.append(["--native-mixed"])
            suites.append(["--native-docs"])
            suites.append(["--native-questions"])
            suites.append(["--native-claude-questions"])
            suites.append(["--native-oc-questions"])
        if suites:
            # Only the test drivers and their Node dependency come from source.
            shutil.copytree(ROOT / "tests", tree / "tests", ignore=shutil.ignore_patterns("__pycache__"))
            shutil.copy(ROOT / "web/package.json", tree / "web/package.json")
            (tree / "web/node_modules").symlink_to(ROOT / "web/node_modules", target_is_directory=True)
        if args.exercise:
            subprocess.run([sys.executable, "-B", "tests/pilot.py"], cwd=tree, env=env, check=True)
            subprocess.run([sys.executable, "-B", "tests/legacy_export.py"], cwd=tree, env=env, check=True)
            subprocess.run([sys.executable, "-B", "tests/media.py", str(tree / "sc")],
                           cwd=tree, env=env, check=True)
        if args.desktop:
            subprocess.run([sys.executable, "-B", "tests/downloads.py"], cwd=tree, env=env, check=True)
        for flags in suites:
            print("Testing the archive with", *flags, flush=True)
            suite_env = env.copy()
            if {"--sprint-go", "--work-labels", "--maintenance-pr"}.intersection(flags):
                # The driver replays migrations in its disposable database.
                # The installed daemon still uses its own embedded migrations.
                suite_env["SF_TEST_MIGRATIONS"] = str(ROOT / "migrations")
            if captures:
                # Suites can use the same file names for different user journeys.
                destination = captures / ("-".join(flag.removeprefix("--") for flag in flags) or "default")
                destination.mkdir(mode=0o700)
                suite_env["SF_SCREENSHOTS"] = str(destination)
            ended = subprocess.run([sys.executable, "-B", "tests/integration.py", *flags], cwd=tree, env=suite_env)
            if ended.returncode == SKIPPED:
                skipped.append(" ".join(flags))
            else:
                ended.check_returncode()
        print(f"✓ {archive.name} verified with {len(suites) - len(skipped)} disposable integration suites")
        if skipped:
            print("Skipped, so not tested: " + ", ".join(skipped))


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Run this test with Python assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--exercise", action="store_true", help="API and Chromium against the packaged host")
    parser.add_argument("--desktop", action="store_true", help="Linux WebKit under Xvfb")
    parser.add_argument("--native-steering", action="store_true", help="installed CLIs against loopback fixtures")
    parser.add_argument("--capture", type=Path, help="write fixture screenshots to a new directory, grouped by suite")
    options = parser.parse_args()
    if options.capture and not (options.exercise or options.desktop):
        parser.error("--capture needs --exercise or --desktop")
    verify(options.archive.resolve(), options)
