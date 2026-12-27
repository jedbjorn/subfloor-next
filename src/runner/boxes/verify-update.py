# The guest package manager, not a borrower's command or note, must account
# for a shared update. Only paths and package names arrive on stdin.
import json
import os
from pathlib import Path
import re
import subprocess
import sys


def require(ok):
    if not ok:
        sys.exit(1)


def query(*args):
    result = subprocess.run(args, text=True, env=dict(os.environ, LC_ALL="C"),
                            capture_output=True, check=True)
    require(not result.stderr.strip())
    return result.stdout


def manifest(manager, name):
    require(re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_.+@:-]*", name))
    if manager == "pacman":
        query("pacman", "-Qkk", name)
        return query("pacman", "-Qlq", name)
    if manager == "apt":
        require(not query("dpkg", "--verify", name).strip())
        return query("dpkg-query", "-L", name)
    require(manager == "dnf")
    require(not query("rpm", "-V", "--noscripts", name).strip())
    return query("rpm", "-ql", name)


def check(path):
    # A directory appearing in a manifest does not authorize extra files.
    require(str(path) in owned)
    actual = Path(os.environ.get("SF_BOX_ROOT", "/")) / path.relative_to("/")
    require(not actual.is_symlink() and actual.exists())
    if actual.is_dir():
        for child in actual.iterdir():
            check(path / child.name)


manager, packages, paths = json.load(sys.stdin)
owned = set()
for package in packages:
    owned.update(line.rstrip("/") for line in manifest(manager, package).splitlines())
for changed in paths:
    check(Path(changed))
print("verified")
