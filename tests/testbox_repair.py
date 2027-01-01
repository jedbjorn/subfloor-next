"""Real scheduler and fixture-provider requests against a disposable guest."""
from pathlib import Path
import shutil
from waiting import until

# No package manager, user install or network call outside this guest directory.
INSTALL = r"""#!/bin/sh
set -eu
PATH=/usr/bin:/bin
export PATH
state="$SF_BOX_ROOT/fake-state"
[ "$1" != -Q ] || exec cat "$state/packages"
if [ -x "$state/pacman" ]; then
    case "$*" in
        "-S --needed --noconfirm -- shellcheck") ;;
        "-Qkk shellcheck") exec cmp -s "$SF_BOX_ROOT/opt/shellcheck" "$SF_BOX_ROOT/fakebin/shellcheck" ;;
        "-Qlq shellcheck") echo /opt/shellcheck; exit 0 ;;
        *) exec "$state/pacman" "$@" ;;
    esac
fi
[ "$*" = "-S --needed --noconfirm -- shellcheck" ] || exit 3
echo installed >> "$state/installs"
[ -e "$state/auto" ] || touch "$state/working"
for i in $(seq 1 400); do
    [ ! -e "$state/working" ] && break
    sleep .1
done
[ ! -e "$state/working" ] || exit 4
cat > "$SF_BOX_ROOT/fakebin/shellcheck" <<'TOOL'
#!/bin/sh
state="$(dirname "$0")/../fake-state"
if [ "$1" = --version ]; then
    echo verified >> "$state/proofs"
    echo synthetic-1
    exit 0
fi
echo executed >> "$state/executions"
if [ -e "$state/fail" ]; then
    echo 'sh: 1: shellcheck: not found' >&2
    exit 127
fi
echo working
TOOL
chmod +x "$SF_BOX_ROOT/fakebin/shellcheck"
if [ -x "$state/pacman" ]; then
    cp "$SF_BOX_ROOT/fakebin/shellcheck" "$SF_BOX_ROOT/opt/shellcheck"
    echo "shellcheck 1" >> "$state/packages"
fi
"""


def exercise(h, box):
    root, api, sql = box.root, h.request, h.sql
    path, pacman, original = prepare(root)
    state = root / "fake-state"
    turns = api("server/turns")["choice"]
    history = f"FROM box_repairs WHERE machine_id='{box.machine}'"
    assert sql("SELECT count(*) " + history) == "0"
    assert not sql(f"SELECT 1 FROM project_environments WHERE machine_id='{box.machine}'")
    ops = sql("SELECT count(*) FROM ops_requests")
    for n, (limit, action) in enumerate(((1, "first_use"), (1, "repair"), (2, "repair"), (2, "second_failure")), 1):
        (root / "fakebin/shellcheck").unlink(missing_ok=True)
        (state / "candidates").unlink(missing_ok=True)
        if action == "second_failure":
            (state / "fail").touch()
        api("server/turns", {"turns": limit})
        run = box.start(action)
        until((state / "working").exists, "guest package installation", 45)
        # One requesting DEV, no polling turns or personal slot for repair.
        line = api("server/turns")
        assert (line["turns"], line["running"]) == (limit, 1), line
        assert not box.lease()
        assert sql(f"SELECT status FROM box_queue WHERE run_id='{run['id']}'") == "blocked"
        assert sql("SELECT count(*) " + history + " AND outcome='started'") == "1"
        assert sql("SELECT count(*) FROM ops_requests") == ops
        revision = box.owner()["box"]["revision"]
        # An accept waits for the host's work and takes nothing meanwhile.
        try:
            api(f"machines/{box.machine}/test-box/accept", {"revision": revision}, timeout=1)
            raise AssertionError("accepted during a repair")
        except TimeoutError:
            assert box.owner()["box"]["state"] == "needs_look"
        (state / "working").unlink()
        answer = box.record(action, timeout=60)
        box.finished(run)
        assert answer["release"]["result"] == "clean", answer
        assert sql("SELECT count(*) " + history + " AND outcome='exited' AND code=0 AND verified_at IS NOT NULL") == str(n)
        assert (box.signals / "dispatches").read_text().splitlines() == ["DEV"]
        assert len((state / "installs").read_text().splitlines()) == n
        assert len((state / "proofs").read_text().splitlines()) >= n
        assert len((state / "executions").read_text().splitlines()) == n
        if action != "first_use":
            assert answer["run"]["retried"] is True, answer
            candidates = (state / "candidates").read_text().splitlines()
            assert len(candidates) == 2 and candidates[0] == candidates[1], candidates
        assert sql("SELECT count(*) FROM ops_requests") == ops
        print(f"✓ {action} with turn cap {limit} used one DEV dispatch and one host repair, no relay", flush=True)
    api("server/turns", {"turns": turns})
    pacman.write_text(original)
    (root / "fakebin/shellcheck").unlink()
    shutil.rmtree(path)


def prepare(root, shared=None):
    # The host may have shellcheck. Keep the stub absent until installation.
    path = shared or (root / "test-path")
    path.mkdir()
    for tool in Path("/usr/bin").iterdir():
        if tool.name != "shellcheck":
            (path / tool.name).symlink_to(tool)
    pacman = root / "fakebin/pacman"
    original = pacman.read_text()
    if shared:
        (root / "test-path").symlink_to(shared)
        (root / "fake-state/auto").touch()
        shutil.copy2(pacman, root / "fake-state/pacman")
    pacman.write_text(INSTALL)
    return path, pacman, original
