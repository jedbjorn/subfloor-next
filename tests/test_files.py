"""Test files end to end: by CLI and API, in checks and Live drive on the
server, on a paired dev runner and on a test box, in an agent's turn, and on
the Windows path of the runner. Small made-up files in disposable folders; the
runner, the box and every connection are fixtures."""
import argparse
import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import http.client
import json
import os
from pathlib import Path
import re
import resource
import shutil
import subprocess
import sys
from urllib.parse import quote
import uuid

import testbox
from waiting import until

MIB = 1 << 20
LARGE = 300 * MIB
DOOR, WINDOW = "door v1", "window v1"
# A check reads a file, and cannot change the original.
READS = '''test "$(cat "$SF_TEST_FILES/fams/Door.rfa")" = "door v1"
if (echo x >> "$SF_TEST_FILES/fams/Door.rfa") 2>/dev/null; then echo CHANGED-AN-ORIGINAL; exit 1; fi
test "$(cat "$SF_TEST_FILES/fams/Door.rfa")" = "door v1"
echo read-the-test-files'''


def sha(data):
    return hashlib.sha256(data if isinstance(data, bytes) else data.encode()).hexdigest()


def put(h, project, path, data, remote=None, status=200, replace=False, size=None):
    """One upload, as the page sends it. `data` may be bytes or blocks."""
    port = h.proxy_port() if remote else h.port
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=120)
    headers = {"content-type": "application/octet-stream",
               "content-length": str(len(data) if size is None else size)}
    if remote:
        headers.update({"host": h.HOST, "tailscale-user-login": remote, "x-forwarded-for": "100.64.0.50"})
    else:
        headers.update(h.owner_headers())
    conn.request("PUT", f"/api/projects/{project}/test-files?path={quote(path)}"
                 + ("&replace=true" if replace else ""), data, headers)
    res = conn.getresponse()
    body = res.read()
    conn.close()
    assert res.status == status, (path, status, res.status, body[:300])
    return json.loads(body)


def box_waits(h):
    """How long `sc box run` waits for the host, with a timeout and without."""
    sys.dont_write_bytecode = True
    loader = importlib.machinery.SourceFileLoader("sc_tool", str(h.ROOT / "scripts/sc"))
    sc = importlib.util.module_from_spec(importlib.util.spec_from_loader("sc_tool", loader))
    loader.exec_module(sc)
    waited = []
    sc.AGENT = True
    sc.agent = lambda action, body, wait=40: waited.append(wait) or {"state": "exited", "exit_code": 0}
    with contextlib.redirect_stdout(io.StringIO()):
        for timeout in (1, None):
            sc.box(argparse.Namespace(action="run", argv=["--", "true"], timeout=timeout, json=True))
    return waited


@contextlib.contextmanager
def closed(folder):
    """Unreadable for a while; readable again for the cleanup, however it goes."""
    folder.chmod(0)
    try:
        yield
    finally:
        folder.chmod(0o700)


def server_pid(h):
    """The server itself, which the start script may have started as a child."""
    found = [h.daemon.pid]
    for pid in found:
        if Path(f"/proc/{pid}/comm").read_text().strip() == "subfloord":
            return pid
        for task in Path(f"/proc/{pid}/task").iterdir():
            found += [int(child) for child in (task / "children").read_text().split()]
    raise AssertionError("no server process")


def peak(pid):
    """The most memory the process has held, in bytes."""
    line = next(l for l in Path(f"/proc/{pid}/status").read_text().splitlines() if l.startswith("VmHWM:"))
    return int(line.split()[1]) * 1024


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid, other, local = project["id"], fresh["id"], project["machine_id"]
    base = f"projects/{pid}/test-files"
    work = h.state.parent / "inputs"
    repo = Path(project["path"])
    editor = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    body = {"kind": "build", "prompt": "Correct the arithmetic", "selection": editor}

    def sf(*args, fails=False):
        found = subprocess.run(["scripts/subfloor", "cli", "test-files", *args], env=h.env,
                               capture_output=True, text=True, timeout=180)
        assert (found.returncode != 0) == fails, (args, found.stdout, found.stderr)
        return found.stdout + found.stderr

    def names(who=None, of=pid):
        return [f["path"] for f in api(f"projects/{of}/test-files", remote=who)["files"]]

    def git(*args):
        subprocess.run(["git", "-C", str(repo), "-c", "user.name=Test", "-c", "user.email=test@example.test",
                        "-c", "core.hooksPath=/dev/null", *args], check=True, capture_output=True)

    # A folder keeps its tree. Adding it again adds nothing.
    fams = work / "fams"
    fams.mkdir(parents=True)
    (fams / "Door.rfa").write_text(DOOR)
    (fams / "Window.rfa").write_text(WINDOW)
    (work / "samples").mkdir()
    (work / "samples/big model.rvt").write_bytes(os.urandom(2 * MIB))
    assert "Added 2, already there 0." in sf("add", pid, str(fams))
    assert "Added 0, already there 2." in sf("add", pid, str(fams))
    sf("note", pid, "fams", "Revit families")
    assert "Added 1" in sf("add", pid, str(work / "samples"))
    assert names() == ["fams/Door.rfa", "fams/Window.rfa", "samples/big model.rvt"]
    listed = api(base)
    assert listed["count"] == 3 and listed["notes"] == {"fams": "Revit families"}
    assert listed["bytes"] == len(DOOR) + len(WINDOW) + 2 * MIB
    stored = h.state / "test-files/objects" / sha(DOOR)
    assert stored.read_text() == DOOR and stored.stat().st_mode & 0o777 == 0o400
    assert sql("SELECT count(*) FROM test_files") == "3"
    out = work / "got"
    sf("get", pid, "fams", "--output", str(out))
    assert (out / "fams/Door.rfa").read_text() == DOOR
    print("✓ A folder added by CLI keeps its tree; adding it again sends nothing", flush=True)

    # Names stay inside the folder and are valid on Windows.
    for bad in ["../escape", "/etc/x", "a/../../x", "a//b", "a\\b", "CON.rfa", "a:b", "dot.", "space ",
                "q?.rfa", "x" * 201, "fams/door.rfa", "FAMS/New.rfa", "fams/Door.rfa/inside"]:
        put(h, pid, bad, b"x", status=400)
    loose = work / "loose"
    loose.mkdir()
    (loose / "ok.txt").write_text("fine")
    (loose / "link").symlink_to("/etc/hostname")
    os.mkfifo(loose / "pipe")
    open(os.path.join(os.fsencode(loose), b"bad\xff.txt"), "wb").close()
    (loose / "closed").mkdir()
    (loose / "closed/inside").write_text("unseen")
    left = ["loose/link: is a link", "loose/pipe: is not a plain file",
            "loose/bad\ufffd.txt: its name is not valid UTF-8", "loose/closed: cannot be read: Permission denied"]
    with closed(loose / "closed"):
        said = sf("add", pid, str(loose), fails=True)
        assert all("Not added: " + line in said for line in left), said
        assert "Added 1, already there 0." in said and "Not added: 4." in said, said
        # A name the server refuses is named too, and the rest still goes.
        (loose / "what?.txt").write_text("no")
        (loose / "zz.txt").write_text("after it")
        longest, longer = "n" * 194, "o" * 195
        (loose / longest).write_text("a name of 200 characters")
        (loose / longer).write_text("one of 201")
        said = sf("add", pid, str(loose), fails=True)
        assert "Not added: loose/what?.txt: " in said and "character Windows does not allow" in said, said
        assert f"Not added: loose/{longer}: " in said and "is longer than 200 characters" in said, said
        assert "Added 2, already there 1." in said and "Not added: 6." in said, said
        assert "loose/zz.txt" in names() and f"loose/{longest}" in names(), said
    # Also below a folder: its case, a file where a folder is and the reverse.
    put(h, pid, "deep/Inner/one.rfa", b"x")
    for bad in ["deep/inner/two.rfa", "Deep/other.rfa", "deep/Inner/ONE.rfa", "deep", "deep/Inner",
                "deep/Inner/one.rfa/two"]:
        put(h, pid, bad, b"x", status=400)
    put(h, pid, "deep/Inner two/one.rfa", b"x")
    sf("rm", pid, "deep")
    # A file that differs from the one there is left as it was.
    (fams / "Door.rfa").write_text("door changed")
    said = sf("add", pid, str(fams), fails=True)
    assert "Not added: fams/Door.rfa: another file is there" in said and "already there 1" in said, said
    (fams / "Door.rfa").write_text(DOOR)
    # Other content under a name needs a replace.
    put(h, pid, "fams/Door.rfa", b"other", status=409)
    sf("rm", pid, "loose")
    assert names() == ["fams/Door.rfa", "fams/Window.rfa", "samples/big model.rvt"]
    assert not list((h.state / "test-files/objects").glob("incoming-*"))
    print("✓ Names that escape the folder, clash or do not work on Windows are refused; whatever is left out is named",
          flush=True)

    short, open_ended = box_waits(h)
    assert short == open_ended > 86400, (short, open_ended)
    print("✓ sc box run waits for the host as long with --timeout as without", flush=True)

    # Members read and add, admins remove. The person is a member of this
    # project only: the other one's test files are not there for them.
    api(f"projects/{other}/test-files", remote=h.USER, status=404)
    put(h, other, "x.txt", b"x", remote=h.USER, status=404)
    api(f"projects/{other}/test-files?path=x.txt", {}, remote=h.USER, method="DELETE", status=404)
    api(f"projects/{pid}/members", {"login": h.USER, "role": "user"})
    assert len(names(h.USER)) == 3
    assert put(h, pid, "member.txt", b"from a member", remote=h.USER)["outcome"] == "added"
    put(h, pid, "member.txt", b"changed", remote=h.USER, replace=True, status=403)
    api(base + "?path=member.txt", {}, remote=h.USER, method="DELETE", status=403)
    row = next(f for f in api(base)["files"] if f["path"] == "member.txt")
    assert row["by"] == h.USER, row
    api(base + "?path=member.txt", {}, method="DELETE")
    print("✓ Members read and add, admins remove, a member of another project sees nothing", flush=True)

    # Several hundred MB goes through the server in pieces.
    pid_server = server_pid(h)
    before = peak(pid_server)
    large = work / "large"
    large.mkdir()
    block = os.urandom(MIB)
    with (large / "scan.e57").open("wb") as f:
        for _ in range(LARGE // MIB):
            f.write(block)
    assert "Added 1" in sf("add", pid, str(large))
    sf("get", pid, "large", "--output", str(out))
    assert (out / "large/scan.e57").stat().st_size == LARGE
    grew = peak(pid_server) - before
    assert grew < 120 * MIB, f"the server grew by {grew // MIB} MB"
    shutil.rmtree(out)
    print(f"✓ A {LARGE // MIB} MB file added and fetched; the server's peak grew by {grew // MIB} MB", flush=True)

    # On the server: verification and Live drive read them, read only.
    def env_path():
        return f"projects/{pid}/environments"

    def configure(target, verify, drive="", packs=()):
        saved = next(e for e in api(env_path())["environments"] if e["id"] == target)
        api(env_path(), {"action": "configure", "id": target, "revision": saved["settings_revision"],
                         "verify": verify, "live_drive": drive, "activate": True, "packs": list(packs),
                         "named_checks": []})

    def run(status="verified", **args):
        return h.wait_for(api(f"projects/{pid}/runs", {**body, **args}), status, timeout=120)

    def driven(done):
        round_, = done["delivery"]["rounds"]
        assert round_["drive"]["passed"], round_["drive"]

    api(f"projects/{pid}", {**project, "mode": "small"})
    # What a check, a drive or a turn with test files measured is recorded too.
    feature = api(f"projects/{pid}/features", {"title": "Measured", "status": "next"})["id"]
    number = sql(f"SELECT number FROM feature_numbers WHERE feature_id='{feature}'")
    measure = lambda name: (f'mkdir -p benchmarks/feature-{number} && cat "$SF_TEST_FILES/fams/Door.rfa" '
                            f'> benchmarks/feature-{number}/{name}.md')

    def measured(*wanted):
        for name in wanted:
            body = sql(f"SELECT body FROM benchmark_current WHERE project_id='{pid}' AND name='{name}'")
            assert body == DOOR, (name, body)

    drive = 'test "$(cat "$SF_TEST_FILES/fams/Door.rfa")" = "door v1" && echo drove-with-test-files'
    sprint ={"kind": "sprint", "reviewer": reviewer, "planner": editor, "live_drive": True, "repairs": 0}
    configure(local, f"{h.CHECK}\n{READS}\necho at=$SF_TEST_FILES\nwc -c \"$SF_TEST_FILES/large/scan.e57\"\n"
              + measure("server-check"), f"{drive} && {measure('server-drive')}")
    done = run(**sprint)
    measured("server-check", "server-drive")
    assert "read-the-test-files" in done["verification"] and "at=/opt/subfloor/test-files" in done["verification"]
    assert str(LARGE) in done["verification"]
    driven(done)
    assert (h.state / "test-files" / pid / "fams/Door.rfa").read_text() == DOOR
    sf("rm", pid, "large")
    print("✓ Verification and Live drive on the server read a test file through SF_TEST_FILES and cannot change it",
          flush=True)

    # A tracked list narrows what the checks get.
    (repo / ".subfloor").mkdir(exist_ok=True)
    (repo / ".subfloor/test-files").write_text("fams/\n")
    git("add", ".subfloor/test-files")
    git("commit", "-qm", "List the test files the checks need")
    narrow = f'{h.CHECK}\ntest -f "$SF_TEST_FILES/fams/Door.rfa"\ntest ! -e "$SF_TEST_FILES/samples"\necho narrowed'
    configure(local, narrow, 'test ! -e "$SF_TEST_FILES/samples" && ls "$SF_TEST_FILES"/fams')
    driven(run(**sprint))
    (repo / ".subfloor/test-files").write_text("fams\nmissing-folder\n")
    git("commit", "-qam", "List a folder that is not there")
    configure(local, h.CHECK)
    refused = run("blocked")
    assert "lists missing-folder" in refused["verification"], refused["verification"]
    git("rm", "-q", ".subfloor/test-files")
    git("commit", "-qm", "No list")
    print("✓ .subfloor/test-files narrows what a check gets; a name it cannot find is said", flush=True)

    # An agent's turn: told once, reads them, adds with a note, removes when asked.
    record = h.state.parent / "agent-turn"
    record.mkdir()

    def turn(flags, of=pid, order=""):
        (record / "agent.json").unlink(missing_ok=True)
        configure(local, h.CHECK) if of == pid else None
        prompt = f"Correct the arithmetic.{order} TESTFILES {flags} {record}"
        h.wait_for(api(f"projects/{of}/runs", {**body, "prompt": prompt}), "verified" if of == pid else "complete",
                   project=of, timeout=120)
        return json.loads((record / "agent.json").read_text())

    order = json.dumps({"write": {f"feature-{number}/agent-turn.md": DOOR}})
    seen = turn("LIST CHANGE", order=f"\nBENCH {order}\n")
    measured("agent-turn")
    assert seen["door"] == DOOR and seen["wrote"] is False, seen
    assert seen["beside"] == [pid], seen["beside"]
    assert len(seen["told"]) == 1 and "This project has 3 test files" in seen["told"][0], seen["told"]
    assert seen["list"]["count"] == 3
    assert seen["add"]["added"] == 1 and seen["again"]["same"] == 1, seen
    assert "other content" in seen["differs"]["refused"][0]["reason"], seen["differs"]
    assert seen["there"] == "made by the agent", "in the turn's folder at once"
    odd = {r["path"]: r["reason"] for r in seen["odd"]["refused"]}
    assert odd == {"odd/link": "is a link", "odd/bad\ufffd.txt": "its name is not valid UTF-8",
                   "odd/closed": "cannot be read: Permission denied (os error 13)"}, odd
    assert seen["odd"]["added"] == 1 and "not added: odd/link: is a link" in seen["said"], seen["said"]
    assert seen["hidden"]["refused"] == [{"path": "1", "reason": "cannot be read by you here"}], seen["hidden"]
    assert seen["noted"]["made"] == "Input for the addition test" and seen["removed"]["removed"] == 1
    assert names() == ["fams/Door.rfa", "fams/Window.rfa", "samples/big model.rvt"]
    print("✓ An agent is told in one line, reads them read-only, adds with a note and removes when asked", flush=True)

    # The same work on a paired dev runner.
    state = h.state
    old = state.parent / "old-runner"
    ssh = state.parent / "paired-ssh"
    pool = state / "fixture-boxes"
    guest = pool / "boxes/devbox.example.ts.net/home/sfdev"
    ops = state.parent / "files-ops"
    files_ops = lambda: ops.read_text().splitlines() if ops.exists() else []
    ssh.write_text(f"""#!/usr/bin/python3
import json, os, subprocess, sys
from pathlib import Path
if "-G" in sys.argv:
    print("hostname devbox")
    sys.exit(0)
command, runner = sys.argv[-1], {str(h.ROOT / "scripts/subfloor-dev-runner")!r}
os.environ["HOME"] = {str(guest)!r}
if command != "subfloor-dev-runner":
    os.execv("/bin/sh", ["sh", "-c", command])
data = sys.stdin.buffer.read()
line, rest = data.split(b"\\n", 1)
header = json.loads(line)
if header["operation"] == "files":
    sent = len(json.loads(rest[:header["bytes"]])["send"])
    with open({str(ops)!r}, "a") as log:
        log.write(f"files {{sent}}\\n")
found = subprocess.run([runner], input=data, stdout=subprocess.PIPE)
if Path({str(old)!r}).exists():
    found.stdout = found.stdout.replace(b'"test_files": 1, ', b'')
sys.stdout.buffer.write(found.stdout)
sys.exit(found.returncode)
""")
    ssh.chmod(0o700)
    resource.setrlimit(resource.RLIMIT_NOFILE, (1024, resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
    h.stop()
    h.env["SF_DEV_SSH"] = str(ssh)
    h.launch()
    limits = Path(f"/proc/{server_pid(h)}/limits").read_text()
    assert re.search(r"Max open files\s+1024\s", limits), limits
    config = state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    peer = api(env_path(), {"action": "register", "machine": {
        "kind": "tailscale", "name": "Dev guest", "platform": "linux",
        "address": "devbox", "runner": "runner-fixture"}})["id"]
    copy = guest / ".sf-tests" / pid[:8]
    paired = f'{h.CHECK}\n{READS}\necho at=$SF_TEST_FILES\nls "$SF_TEST_FILES"\n{measure("paired-check")}'
    configure(peer, paired, f"{drive} && {measure('paired-drive')}", packs=["linux"])
    assert testbox.designate(h, "devbox") == peer
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", peer],
                   env={"PATH": "/usr/bin:/bin", "HOME": str(guest)}, check=True)
    done = run(**sprint)
    measured("paired-check", "paired-drive")
    assert "read-the-test-files" in done["verification"] and f"at={copy / 'files'}" in done["verification"]
    assert "Remote dev check" in done["verification"]
    driven(done)
    assert "files 3" in files_ops() and not copy.exists(), files_ops()
    print("✓ A paired runner reads private inputs read-only in a check and Live drive, then clears both copies",
          flush=True)

    # A previous interrupted transfer cannot supply a spoiled or obsolete
    # input. A later check gets fresh content even on the same machine.
    put(h, pid, "fams/Window.rfa", b"window v2", replace=True)
    api(base + "?path=samples", {}, method="DELETE")
    door = copy / "s" / sha(DOOR)
    door.parent.mkdir(parents=True)
    door.write_text("spoiled on the machine")
    configure(peer, paired + '\ntest ! -e "$SF_TEST_FILES/samples"\n'
              'test "$(cat "$SF_TEST_FILES/fams/Window.rfa")" = "window v2"', packs=["linux"])
    for _ in range(2):
        before = len(files_ops())
        run()
        assert files_ops()[before:] == ["files 0", "files 2"] and not copy.exists(), files_ops()[before:]
    print("✓ A changed file replaces the old copy and removed inputs stay gone on repeated checks", flush=True)

    # Many small files, with the server at the usual limit of 1024 open files.
    many = work / "many"
    many.mkdir()
    for n in range(1500):
        (many / f"f{n:04}.txt").write_text(f"small file {n}")
    assert "Added 1500, already there 0." in sf("add", pid, str(many))
    configure(peer, 'test "$(ls "$SF_TEST_FILES/many" | wc -l)" = 1500 && echo all-arrived', packs=["linux"])
    assert "all-arrived" in run()["verification"]
    api(base + "?path=many", {}, method="DELETE")
    print("✓ A first send of 1500 files to a paired runner stays within 1024 open files", flush=True)

    # A runner that cannot keep them is named; the check does not run without.
    old.touch()
    configure(peer, "echo ran-without-them", packs=["linux"])
    named = run("blocked")
    assert "Dev guest cannot get this project's test files: its dev runner is too old" in named["verification"], \
        named["verification"]
    assert "ran-without-them" not in named["verification"]
    old.unlink()
    print("✓ An old runner is named and the check does not run without the files", flush=True)

    # Without any left, the next check drops the machine's copy.
    api(base + "?path=fams", {}, method="DELETE")
    assert names() == [] and not list((state / "test-files/objects").iterdir())
    configure(peer, 'test -z "${SF_TEST_FILES:-}" && echo none-here', packs=["linux"])
    assert "none-here" in run()["verification"] and not copy.exists()
    configure(local, 'test -z "${SF_TEST_FILES:-}" && echo none-here')
    assert "none-here" in run()["verification"]
    seen = turn("")
    assert seen["folder"] is None and seen["told"] == [], seen
    print("✓ A project without test files has no variable, no line, and no copy left on the machine", flush=True)

    # A Local project borrows this same guest. Commands share the copy
    # inside one loan, including an addition between two commands.
    assert "Added 2" in sf("add", pid, str(fams))
    log = pool / "ssh.log"
    sent = lambda: sum("head -c" in line for line in log.read_text().splitlines())
    private = guest.with_name("sf-test") / ".cache/subfloor/test-files"
    before = sent()
    seen = turn("MACHINE_RUN")
    for ok, said in seen["machine"]:
        assert ok and DOOR in said and "exit code 0" in said, seen["machine"]
    assert "later" in seen["machine"][2][1] and "later" not in seen["machine"][1][1], seen["machine"]
    assert sent() == before + 2 and not private.exists()
    print("✓ During one loan, agent commands reuse unchanged files and send the new one", flush=True)

    # Two commands while the machine gets them for the first time.
    slow = pool / "slow-send"
    slow.touch()
    before = sent()
    seen = turn("TWO")
    for ok, said in seen["two"]:
        assert ok and DOOR in said and "exit code 0" in said and "not set" not in said, seen["two"]
    assert not slow.exists() and sent() == before + 1 and not private.exists()
    api(base + "?path=fams", {}, method="DELETE")
    print("✓ A second command waits for the first send and finds everything there", flush=True)

    windows(h, state.parent / "windows-home")
    box(h, project, fresh, sf, work, local, configure)


def windows(h, home):
    """The runner as a Windows account runs it: a copy that was changed is
    found by its SHA-256 before use and replaced."""
    machine, project = str(uuid.uuid4()), str(uuid.uuid4())
    pairing = home / ".config/subfloor-next"
    pairing.mkdir(mode=0o700, parents=True)
    (pairing / "dev-machine").write_text(machine + "\n")

    def files(listing, send=(), data=b""):
        listed = json.dumps({"files": listing, "send": list(send)}).encode()
        head = json.dumps({"protocol": 1, "operation": "files", "machine": machine, "project": project,
                           "bytes": len(listed)}).encode()
        found = subprocess.run(
            ["/usr/bin/python3", "-I", str(h.ROOT / "tests/fixture_windows_runner.py"),
             str(h.ROOT / "scripts/subfloor-dev-runner"), str(home), str(home / "log")],
            input=head + b"\n" + listed + data, capture_output=True, timeout=60)
        assert found.returncode == 0, found.stderr
        reply = json.loads(found.stdout)
        assert reply["platform"] == "windows" and reply["machine"] == machine
        return reply["files"]

    content = b"door for windows"
    listing = [["Fam Door/Door.rfa", len(content), sha(content), True]]
    assert files(listing)["missing"] == [sha(content)]
    ready = files(listing, [sha(content)], content)
    door = Path(ready["path"]) / "Fam Door/Door.rfa"
    assert ready["ready"] and door.read_bytes() == content and not door.stat().st_mode & 0o222
    # A test writes to it anyway.
    os.chmod(door, 0o600)
    door.write_bytes(b"changed by a test")
    assert files(listing)["missing"] == [sha(content)], "the changed copy is not used"
    assert files(listing, [sha(content)], content)["ready"] and door.read_bytes() == content
    # The longest name the server allows, below a Windows account name of 20
    # characters, still fits in 259.
    longest = "d" * 196 + "/a.b"
    ready = files([[longest, len(content), sha(content), True]])
    assert ready["ready"] and (Path(ready["path"]) / longest).read_bytes() == content
    below_home = ready["path"].removeprefix(str(home))
    assert len("C:\\Users\\" + "a" * 20 + below_home + "\\" + longest) <= 259, below_home
    # A name that leaves the folder is refused by the runner as well.
    listed = json.dumps({"files": [["../out", 1, sha("x"), True]], "send": []}).encode()
    head = json.dumps({"protocol": 1, "operation": "files", "machine": machine, "project": project,
                       "bytes": len(listed)}).encode()
    bad = subprocess.run(
        ["/usr/bin/python3", "-I", str(h.ROOT / "tests/fixture_windows_runner.py"),
         str(h.ROOT / "scripts/subfloor-dev-runner"), str(home), str(home / "log")],
        input=head + b"\n" + listed, capture_output=True, timeout=60)
    assert bad.returncode != 0
    print("✓ On the Windows path a changed copy is replaced before use", flush=True)


def box(h, project, fresh, sf, work, local, configure):
    """A test box: the host gives it the files before the agent's command."""
    api = h.request
    pid = project["id"]
    # The fake tailnet of the box suite, from here on.
    h.stop()
    testbox.install(h)
    h.launch()
    machine = testbox.discovered(h, testbox.BOX)
    held = testbox.Box(h, machine, pid, fresh["id"])
    assert "Added 2" in sf("add", pid, str(work / "fams"))
    assert "Added 1500" in sf("add", pid, str(work / "many"))
    assert "Added 1" in sf("add", pid, str(work / "samples"))
    other = os.urandom(2 * MIB)
    put(h, held.other, "other.bin", other)
    configure(local, h.CHECK)
    cache = held.home / ".cache"
    cache.mkdir()
    (cache / "shared-tool").write_text("current")
    disk = lambda: {p.relative_to(held.root): p.stat().st_size for p in held.root.rglob("*") if p.is_file()}
    baseline = disk()
    # A guest copy from before the upgrade, with no server-side record.
    legacy = cache / "subfloor/test-files/0123456789ab/s/old"
    legacy.parent.mkdir(parents=True)
    legacy.write_bytes(os.urandom(2 * MIB))
    legacy.parent.chmod(0o500)
    (held.folder / "slow-send").touch()
    # 1503 files take their time on a slow machine: wait while they arrive.
    arrived = lambda: sum(len(files) for _, _, files in os.walk(cache / "subfloor/test-files"))
    run = held.start("testfiles")
    try:
        first = held.record("first", progress=arrived)
    except AssertionError:
        print((h.state.parent / "daemon.log").read_text()[-3000:], flush=True)
        raise
    out = first["first"]["output"]["stdout"].split("\n")
    folder = held.home / ".cache/subfloor/test-files" / pid.replace("-", "")[:12]
    assert not legacy.exists()
    model = (work / "samples/big model.rvt").read_bytes()
    assert (folder / "files/samples/big model.rvt").read_bytes() == model
    assert out[0] == DOOR and out[1] == str(folder / "files") and "fams" in out, out
    for both in first["both"]:
        assert both["exit"] == 0 and DOOR in both["output"]["stdout"], first["both"]
    assert not (held.folder / "slow-send").exists()
    assert first["write"]["exit"] != 0, "a box command cannot change the original"
    assert (folder / "files/fams/Door.rfa").read_text() == DOOR
    log = held.folder / "ssh.log"
    sent = lambda: sum("head -c" in line for line in log.read_text().splitlines())
    assert sent() == 1
    api(f"projects/{pid}/test-files?path=fams/Window.rfa", {}, method="DELETE")
    (held.signals / "changed").touch()
    second = held.record("second")
    assert "Door.rfa" in second["second"]["output"]["stdout"]
    assert "Window" not in second["second"]["output"]["stdout"], second["second"]
    assert sent() == 1, "nothing is sent again"
    assert second["release"]["result"] == "clean", second["release"]
    held.finished(run)
    print("✓ A test box gets 1503 files within 1024 open files, once for two commands at once, read only, "
          "and drops a removed one", flush=True)

    def next_project():
        assert not folder.parent.exists() and disk() == baseline
        assert (h.state / "test-files/objects" / sha(model)).read_bytes() == model
        run = held.start("nextproject", held.other)
        held.record("nextproject")
        copies = list(folder.parent.glob("*/s/*"))
        assert len(copies) == 1 and copies[0].read_bytes() == other
        assert "Door.rfa" not in json.dumps(held.view(held.other))
        (held.signals / "go").touch()
        held.finished(run)
        assert not folder.parent.exists() and disk() == baseline

    next_project()
    run = held.start("testcancel")
    held.record("testcancel")
    assert (cache / "subfloor/scratch/tmp/private").read_bytes() == model
    api(f"runs/{run['id']}/cancel", {})
    h.wait_for(run, "cancelled")
    until(lambda: not held.lease(), "cleanup on cancellation")
    assert held.owner()["box"]["state"] == "idle"
    next_project()
    assert not (held.folder / "libvirt/calls.log").exists()
    print("✓ Rolling release and cancellation clear all private files before the next project; no disk growth, "
          "restore or loss of original data and shared tools.", flush=True)
