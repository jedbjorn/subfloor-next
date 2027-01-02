"""Unpack the host's Git bundle on the approved SSH connection."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

project, reference = sys.argv[1:]
home = Path.home().resolve()
work = home / "work" / project
if work.resolve() != work or (work / ".git").is_symlink():
    sys.exit("The checkout is a link.")
work.mkdir(parents=True, exist_ok=True)
env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0")


def git(*args):
    return subprocess.check_output(
        ["git", "-c", "core.longpaths=true", "-c", "core.hooksPath=" + os.devnull, *args],
        cwd=work, env=env, stdin=subprocess.DEVNULL,
    )


try:
    size, assets = json.loads(sys.stdin.buffer.readline(65537))
    with tempfile.TemporaryDirectory() as tmp:
        bundle = Path(tmp) / "checkout.bundle"
        with bundle.open("wb") as file:
            while size:
                part = sys.stdin.buffer.read(min(size, 1024 * 1024))
                if not part:
                    raise OSError("Incomplete checkout bundle.")
                file.write(part)
                size -= len(part)
        if not (work / ".git").exists():
            git("init", "--quiet", "--template=")
        git("fetch", "--quiet", "--no-tags", str(bundle), reference)
        git("checkout", "--quiet", "--force", "-B", "work", "FETCH_HEAD")
        if assets:
            folder = work / ".subfloor-release"
            if folder.is_symlink() or (folder.exists() and folder.resolve() != folder.absolute()):
                raise OSError("The release folder is a link.")
            folder.mkdir(exist_ok=True)
            for name, size in assets:
                if Path(name).name != name or name in (".", "..") or any(c in name for c in "/\\:"):
                    raise OSError("Invalid release file name.")
                path = folder / name
                with tempfile.NamedTemporaryFile(dir=folder, delete=False) as file:
                    try:
                        while size:
                            part = sys.stdin.buffer.read(min(size, 1024 * 1024))
                            if not part:
                                raise OSError("Incomplete release file.")
                            file.write(part)
                            size -= len(part)
                        file.close()
                        os.replace(file.name, path)
                    finally:
                        Path(file.name).unlink(missing_ok=True)
        sys.stdout.buffer.write(git("rev-parse", "HEAD"))
except subprocess.CalledProcessError as error:
    sys.exit(f"Git {error.cmd[5]} exited {error.returncode}.")
except OSError as error:
    sys.exit(str(error))
