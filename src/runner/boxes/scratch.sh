# Use the same private folders for every command in a loan.
sf_work="$HOME/.cache/subfloor/scratch"
mkdir -p -m 700 "$sf_work" || exit 1
export TMPDIR="$sf_work/tmp" XDG_CACHE_HOME="$sf_work/cache" XDG_CONFIG_HOME="$sf_work/config"
export XDG_DATA_HOME="$sf_work/data" XDG_STATE_HOME="$sf_work/state"
sf_stores="$sf_work/downloads"
sf_dir "$sf_stores"
# Prepare the warm stores once, including when two commands arrive together.
# Cargo can unpack its sources from the compressed crates. Leave the bulky
# source tree, tool configuration, credentials and logs on the shared account.
if [ ! -d "$sf_stores" ] && { [ -d "$HOME/.cargo/registry" ] || [ -d "$HOME/.npm/_cacache" ]; } &&
    command -v python3 >/dev/null; then
    python3 -IS - "$sf_work" "$HOME" <<'STORES' || exit 1
import fcntl, os, shutil, stat, sys, tempfile
from pathlib import Path

work, home = map(Path, sys.argv[1:])
lock = os.open(work, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
fcntl.flock(lock, fcntl.LOCK_EX)
if os.path.lexists(work / "downloads"):
    sys.exit(0)
stage = Path(tempfile.mkdtemp(dir=work))

def seed(tool, paths):
    # Prefer copy-on-write. On other filesystems bound actual copies to
    # 256 MiB or 1/16 of free space per tool. Misses download into scratch.
    clone = sys.platform == "linux"
    room = min(256 << 20, shutil.disk_usage(work).free // 16)
    for path in paths:
        source = home / ("." + tool) / path
        if not source.is_dir() or source.resolve() != source:
            continue
        for folder, _, names, parent in os.fwalk(source):
            target = stage / tool / path / Path(folder).relative_to(source)
            target.mkdir(parents=True, exist_ok=True)
            for name in names:
                try:
                    info = os.stat(name, dir_fd=parent, follow_symlinks=False)
                    size = max(4096, info.st_size)
                    if not stat.S_ISREG(info.st_mode) or (not clone and size > room):
                        continue
                    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
                except (FileNotFoundError, PermissionError):
                    continue  # An unavailable cache entry is a miss.
                with os.fdopen(fd, "rb") as src, (target / name).open("xb") as dst:
                    if clone:
                        try:
                            fcntl.ioctl(dst, getattr(fcntl, "FICLONE", 0x40049409), src.fileno())
                            continue
                        except OSError:
                            clone = False
                    if size > room:
                        (target / name).unlink()
                        continue
                    shutil.copyfileobj(src, dst)
                    room -= size
                    if room < 4096:
                        return

seed("cargo", ["registry/index", "registry/cache"])
seed("npm", ["_cacache/index-v5", "_cacache/content-v2"])
stage.rename(work / "downloads")
STORES
fi
export CARGO_HOME="$sf_stores/cargo" npm_config_cache="$sf_stores/npm"
for sf_path in "$TMPDIR" "$XDG_CACHE_HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" \
               "$sf_stores" "$CARGO_HOME" "$CARGO_HOME/registry" "$npm_config_cache" "$sf_work/output"; do
    sf_dir "$sf_path"
    mkdir -p "$sf_path" || exit 1
done
