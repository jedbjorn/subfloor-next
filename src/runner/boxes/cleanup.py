"""Remove only pool workspaces and checkout temp folders under this account."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

home = Path.home().resolve()
mode, lease, closed_projects = json.loads(sys.stdin.buffer.readline(1024 * 1024))
closed = mode == "return"
closed_projects = set(closed_projects)
mounts = []
if sys.platform == "linux":
    mounts = [Path(line.split()[4].replace(r"\040", " ")) for line in
              Path("/proc/self/mountinfo").read_text().splitlines()]
failed = False
for folder, pattern in ((home / ".sf", r"checkout-[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}"), (home / "work", r"[0-9a-f]{12}")):
    if folder.is_symlink() or not folder.is_dir() or folder.resolve() != folder:
        continue
    removed_work = False
    for index, path in enumerate(folder.iterdir()):
        if index >= 512:
            break
        if (not re.fullmatch(pattern, path.name) or path.is_symlink() or path.resolve() != path
                or os.path.ismount(path) or any(mount.is_relative_to(path) for mount in mounts)):
            continue
        if folder.name == ".sf":
            remove = (path.name == "checkout-" + lease) == closed
        else:
            remove = path.name in closed_projects
        if remove:
            if os.name == "nt":
                # rd removes read-only Git objects without following junctions.
                cmd = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
                result = subprocess.run(f'"{cmd}" /d /v:off /s /c "rd /s /q "%SF_REMOVE_WORKSPACE%""',
                                        env=dict(os.environ, SF_REMOVE_WORKSPACE="\\\\?\\" + str(path)),
                                        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
                failed |= result.returncode != 0
            else:
                shutil.rmtree(path, ignore_errors=True)
            removed_work |= folder.name == "work" and not path.exists()
    if removed_work:
        try:
            folder.rmdir()
        except OSError:
            pass

if failed:
    sys.exit(1)
