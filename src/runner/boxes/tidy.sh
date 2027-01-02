# Remove only Subfloor's own staging. In inspect mode make no changes at all.
set -eu
cd "$HOME"
mode=$1
# A disconnected command gets a few seconds to finish stopping its children.
if command -v flock >/dev/null; then flock -x -w 5 9; fi
sf_dir .config
sf_dir .config/subfloor-next
lock=.config/subfloor-next/runner.lock
locked=
[ ! -L "$lock" ]
if [ -e "$lock" ]; then
    # The paired runner can outlive a disconnected host. Hold its actual
    # kernel lock across cleanup, not just a test for a lock file.
    [ -f "$lock" ] && [ ! -s "$lock" ] || exit 1
    exec 8<"$lock"
    python3 -I -S -c 'import fcntl; fcntl.flock(8, fcntl.LOCK_EX | fcntl.LOCK_NB)'
    locked=$HOME
fi

remove() {
    sf_dir "$1"
    [ -e "$1" ] || return 0
    [ "$mode" = remove ]
    # Test files are hard linked into read-only directories. The files
    # themselves need no permission change to unlink them.
    find "$1" -type d -exec chmod u+rwx {} +
    rm -rf -- "$1"
    [ ! -e "$1" ]
    [ ! -L "$1" ]
}
remove .cache/subfloor/test-files
for old in .sf-tests/????????; do
    case "${old#.sf-tests/}" in *[!0-9a-f]*) continue ;; esac
    remove "$old"
done
if [ "$mode" = remove ]; then
    rmdir .sf-tests 2>/dev/null || :
fi
# Only the project of this or the next loan ($4) finds its compiled code
# again. A checkout without any goes whole.
kept=.cache/subfloor/kept
for old in "$kept"/*; do
    [ "$old" = "$kept/${4:-}" ] || remove "$old"
done
if [ -n "${4:-}" ]; then sf_dir "$kept/$4"; fi
if [ -n "${2:-}" ]; then
    # The borrower could have put a link here: nothing goes through one.
    sf_dir "work/$2"
    if [ "$2" = "${4:-}" ] && [ -d "work/$2" ] &&
        (cd "work/$2" && [ -n "$(sf_tagged)" ] && sf_clean) </dev/null >/dev/null 2>&1; then
        remove "$kept/$2"
        mkdir -p -m 700 "$kept"
        mv -- "work/$2" "$kept/$2"
    fi
    remove "work/$2"
    # Keep an empty work directory if it predated the checkout.
    if [ -d .cache/subfloor/scratch/new-work ]; then rmdir work 2>/dev/null || :; fi
fi
remove .cache/subfloor/scratch
# What programs in the graphical session printed is this project's own.
if [ "$mode" = remove ] && [ "$(uname -s)" = Linux ]; then
    for old in .xsession-errors .xsession-errors.old; do
        [ ! -L "$old" ] || rm -f -- "$old"
        [ ! -s "$old" ] || : > "$old"
    done
fi
# Compiled code never costs the machine the space to clear up: over $5
# kilobytes, or with less than $6 free, it goes.
fits() {
    if [ -n "${SF_BOX_ROOT:-}" ]; then
        free=$(($(cat "$SF_BOX_ROOT/fake-state/free") / 1024))
    else
        free=$(df -Pk "$HOME" | awk 'NR == 2 { print $4 }')
    fi
    [ "$free" -ge "$2" ] && [ "$(du -sk "$kept" | cut -f1)" -le "$1" ]
}
if [ -n "${4:-}" ] && [ -d "$kept/$4" ] && ! fits "$5" "$6"; then remove "$kept/$4"; fi
if [ "$mode" = remove ]; then rmdir "$kept" 2>/dev/null || :; fi

# Inspect the actual disk after cleanup, including interrupted transfers,
# workspaces the paired runner never finished and former accounts. Without
# the lease we cannot prove ownership of an old checkout: don't erase it.
S="sudo -n"
if [ "${USER:-}" = root ] && [ "$(id -u)" = 0 ]; then S=""; fi
$S sh -es -- "$HOME" "${SF_BOX_ROOT:-}" "${3:-}" "$mode" "$locked" <<'CHECK'
    # A paired dev account can differ from the box account. Its machine
    # UUID (the runner's own --pair marker), not the folder name, identifies
    # it. Drop privilege and take its actual slot before touching staging.
    paired() {
        python3 -I -S - "$1" "$2" "$3" <<'RUNNER'
import fcntl, os, re, shutil, signal, stat, sys, time
from pathlib import Path

home = Path(sys.argv[1])
owner = home.lstat()
def require(ok):
    if not ok:
        sys.exit(1)

require(home.resolve(strict=True) == home)
if os.geteuid() == 0:
    os.setgroups([])
    os.setgid(owner.st_gid)
    os.setuid(owner.st_uid)

def owned(path, directory=True):
    info = path.lstat()
    require(info.st_uid == owner.st_uid and not info.st_mode & 0o022)
    if directory:
        require(stat.S_ISDIR(info.st_mode))
    else:
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
    return info

config = home / ".config"
state = config / "subfloor-next"
staging = home / ".sf-tests"
work = state / "drive-workspaces"
for path in (home, config, state):
    owned(path)
if sys.platform == "linux":
    for line in Path("/proc/self/mountinfo").read_text().splitlines():
        mount = Path(line.split()[4].replace(r"\040", " "))
        require(mount not in (home, config, state, staging)
                and staging not in mount.parents and state not in mount.parents)
marker, slot = state / "dev-machine", state / "runner.lock"
require(owned(marker, False).st_size <= 64)
if marker.read_text().strip() not in sys.argv[2].split(","):
    sys.exit(0)  # The final inspection still refuses any foreign staging.
# Old file transfers could precede the first check and its lock file.
if not os.path.lexists(slot):
    slot.touch(mode=0o600, exist_ok=False)
require(owned(slot, False).st_size == 0)

# The paired runner gives each candidate a private HOME. Its lock is
# released by a crash, but a detached child can still have that HOME.
# Match the same marker as subfloor-dev-runner, never a saved process ID.
def stop_children(candidates):
    require(sys.platform == "linux")
    marks = {b"HOME=" + os.fsencode(path / "home") for path in candidates}
    def belongs(path):
        try:
            return path.stat().st_uid == owner.st_uid and marks.intersection(path.read_bytes().split(b"\0"))
        except PermissionError:
            return False  # Other sessions may have private environments.

    for attempt in range(21):
        found = False
        for path in Path("/proc").glob("[0-9]*/environ"):
            try:
                if not belongs(path):
                    continue
                fd = os.pidfd_open(int(path.parent.name))
                try:
                    if belongs(path):
                        signal.pidfd_send_signal(fd, signal.SIGTERM if attempt < 10 else signal.SIGKILL)
                        found = True
                finally:
                    os.close(fd)
            except (FileNotFoundError, ProcessLookupError):
                continue
        if not found:
            return
        time.sleep(0.1)
    sys.exit(1)

with slot.open("rb") as lock:
    if str(home) != sys.argv[3]:  # The box account already holds fd 8.
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    if os.path.lexists(work):
        info = owned(work)
        candidates = list(work.iterdir())
        require(not candidates or stat.S_IMODE(info.st_mode) == 0o700)
        for path in candidates:
            require(re.fullmatch(r"candidate-[a-z0-9_]{8}", path.name))
            require(stat.S_IMODE(owned(path).st_mode) == 0o700)
        if candidates:
            stop_children(candidates)
            for path in candidates:
                shutil.rmtree(path)
    if not os.path.lexists(staging):
        sys.exit(0)
    owned(staging)
    projects = list(staging.iterdir())
    for folder in projects:
        require(re.fullmatch(r"[a-f0-9]{8}", folder.name))
        owned(folder)
    for folder in projects:
        for directory, _, _ in os.walk(folder):
            os.chmod(directory, 0o700, follow_symlinks=False)
        shutil.rmtree(folder)
    staging.rmdir()
RUNNER
    }
    for home in "$1" "$2"/home/* "$2"/Users/* "$2"/root; do
        [ ! -L "$home" ]
        [ -d "$home" ] || continue
        for parent in .config .config/subfloor-next .cache .cache/subfloor work; do
            [ ! -L "$home/$parent" ]
        done
        # A former account borrows no more, so nobody would use this again.
        if [ "$home" != "$1" ]; then
            [ "$4" != remove ] || rm -rf -- "$home/.cache/subfloor/kept"
            [ ! -e "$home/.cache/subfloor/kept" ]
        fi
        # A disconnected runner may hold its lock before creating .sf-tests.
        state="$home/.config/subfloor-next"
        if [ "$4" = remove ] && [ -n "$3" ] && [ -f "$state/dev-machine" ] &&
            { [ -f "$state/runner.lock" ] || [ -d "$home/.sf-tests" ] || [ -d "$state/drive-workspaces" ]; }; then
            paired "$home" "$3" "$5"
        fi
        for dir in .sf-tests .config/subfloor-next/drive-workspaces .cache/subfloor/test-files .cache/subfloor/scratch; do
            [ ! -L "$home/$dir" ]
            [ -e "$home/$dir" ] || continue
            [ -d "$home/$dir" ]
            entries=$(ls -Aq "$home/$dir")
            [ -z "$entries" ]
        done
        for old in "$home"/work/????????????; do
            case "${old##*/}" in *[!0-9a-f]*) continue ;; esac
            [ ! -e "$old" ]
            [ ! -L "$old" ]
        done
    done
CHECK
echo clean
