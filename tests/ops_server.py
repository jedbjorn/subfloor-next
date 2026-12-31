"""Private DevOps turns on a disposable host, two fake leads and synthetic VM transport."""
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import time
import uuid

from fixture_marks import halted
import ops_admin


CLAUDE = r'''
if prompt.startswith("Subfloor. Role OPS."):
    # DevOps has the manual and research as daemon tools, and turns to use them.
    # tests/docs.py runs this after the shared fixture took sf_question off the list.
    guide = ["subfloor_docs", "research", "research_result"]
    asks = [t for t in daemon_tools if t not in ("sc", "sf_question")]
    assert asks == guide and globals().get("every_tool", daemon_tools)[-1] == "sc", daemon_tools
    assert snapshot and "--no-session-persistence" in args and option("--max-turns") == "200"
    assert "--resume" not in args and "--model=sonnet" in args and "--effort=high" in args
    session = str(uuid.uuid4())
    emit("system", subtype="init", cwd=str(Path.cwd()), tools=[f"mcp__{LEAD}__{t}" for t in globals().get("every_tool", daemon_tools)],
         permissionMode="dontAsk", additional_directories=[],
         mcp_servers=[{"name": LEAD, "status": "connected", "source": "sdk"}])
    import fixture_marks
    fixture_marks.through(lead_call)
    answer = fixture_marks.Inventory(prompt).steps([{"action": "check", "target": "local"}, "Checked Local."])
    if "$subfloor-docs first run" in prompt.split("Current operator request:\n")[-1]:
        ok, text = lead_call("subfloor_docs", {"query": "first run"})
        assert ok, text
        link = __import__("re").search(r"\((https?://[^)\s]+/help/[a-z]+\.html#[a-z0-9-]+)\)", text).group(1)
        answer = "Start with the first run guide: " + link
    emit("result", subtype="success", is_error=False, result=answer)
    sys.exit(0)
'''


def install(h):
    ops_admin.provider(h)
    ops_admin.transport(h)
    fake = Path(h.env["SF_CODEX"])
    ops_admin.private_copy(fake, fake, 'if sys.argv[1:] == ["login", "status"]:', '''
    if Path(__file__).with_name("offline").exists():
        sys.exit(1)
''')
    claude = h.fixture_home / "ops-claude"
    ops_admin.private_copy(h.env["SF_CLAUDE"], claude, "key,prompt = receive_user()", CLAUDE)
    h.env.update(SF_CLAUDE=str(claude), SF_MODEL="host-default", SF_EFFORT="medium")


def request(prompt, **kwargs):
    return {"prompt": prompt, "request_id": str(uuid.uuid4()), **kwargs}


def exercise(h, root):
    api, cli, sql = h.request, h.cli, h.sql
    path = "ops/runs"
    home = h.fixture_home
    release = home / "ops-release"
    check = {"action": "check", "target": "local"}
    enroll = {"action": "enroll", "target": "@Builder"}
    pause = {"action": "pause", "target": "@Builder"}
    offer = {"action": "offer", "request": "%", "target": "@Builder"}
    replies = {
        "How do I onboard Builder?": "Mark the dedicated dev connection after verifying its host key.",
        "Enroll Builder": enroll, "Done, continue": enroll, "Hold enrollment": enroll,
        "Hold pause": pause, "Check Builder now": {"action": "check", "target": "@Builder"}, "Pause Builder": pause, "Resume Builder": {"action": "resume", "target": "@Builder"},
        "Private admin request": {"action": "request", "kind": "vm", "platform": "linux",
                                  "packs": ["linux"], "note": "Private request note"},
        "Offer Builder": offer,
        "Hold response": {"action": "block", "request": "%", "note": "The original request needs details."},
        "What uses Builder?": "Builder is available for shared tests.",
        "Another check": check, "Which machine?": "Question for you: Which dedicated machine should I check?",
        "Unclear": {**pause, "ssh": "arbitrary"},
        "Project operation": {"action": "setup", "target": "local", "verify": "exit 1"},
        "Provider failure": "Not sent.", "Untrusted": {"action": "enroll", "target": "unknown"},
        "Only words": "sc ops pause local",
    }
    ops_admin.answer(h, replies)

    def logged():
        return ops_admin.captured(h)

    def inventory(at=-1):
        return json.loads(logged()[at]["prompt"].rsplit("Current inventory\n", 1)[1].splitlines()[0])

    def wait(result, expected="complete"):
        for _ in range(250):
            turns = api("ops?conversation_id=" + result["conversation_id"])["turns"]
            row = next(t for t in turns if t["id"] == result["id"])
            if row["status"] not in ("queued", "running"):
                assert row["status"] == expected, row
                return row
            time.sleep(.04)
        raise AssertionError(row)

    def hold(prompt):
        prior = len(logged())
        result = api(path, request(prompt))
        for _ in range(150):
            records = logged()
            if len(records) > prior and records[-1]["prompt"].endswith(prompt):
                return result
            time.sleep(.04)
        raise AssertionError("Provider did not receive the held prompt")

    def check_in(questions, active=0, remote=None):
        items = api("check-in", remote=remote)
        assert sum(a["count"] for a in items.get("asked", [])) == api("state", remote=remote)["questions"] == questions
        assert items["totals"]["active"] == active
        assert api("status", remote=remote) == dict(running=active, action_needed=questions+items["totals"]["recent"])
        return items

    host = {"provider": "codex", "model": "host-default", "effort": "medium"}
    assert cli("ops") == {"choice": host, "conversation_id": None, "conversations": [], "turns": []}
    api("ops", remote=h.USER, status=403)
    for extra in ({"request_id": str(uuid.UUID(int=0))}, {"save_choice": True},
                  {"choice": {"provider": "opencode"}}, {"choice": {**host, "effort": "max"}},
                  {"choice": {**host, "model": "--arg"}, "save_choice": True}):
        api(path, request("Invalid", **extra), status=400)
    api(path, request("Invalid", project_id=str(uuid.uuid4())), status=422, raw=True)
    assert not api("ops")["conversations"] and api("ops")["choice"] == host
    (home / "offline").touch()
    offline = wait(cli("ops", "Enroll Builder"), "blocked")
    assert "Connections" in offline["answer"] and not (home / "ops-inputs.jsonl").exists()
    issue, = check_in(0)["recent"]
    assert issue["id"] == offline["id"] and issue["role"] == "OPS" and "question" not in issue
    sql(f"UPDATE runs SET finished_at=now()-interval '25 hours' WHERE id='{offline['id']}'")
    assert not check_in(0)["recent"]
    sql(f"UPDATE runs SET finished_at=now() WHERE id='{offline['id']}'")
    assert check_in(0)["recent"]
    api(f"runs/{offline['id']}/set-aside", {})
    assert not check_in(0)["recent"]
    (home / "offline").unlink()

    first = request("How do I onboard Builder?", expected_choice=host)
    with ThreadPoolExecutor(2) as pool:
        a, b = pool.map(lambda _: api(path, first, remote=h.OWNER), range(2))
    assert a == b
    cid = a["conversation_id"]
    advice = wait(a)
    assert advice["answer"] == replies["How do I onboard Builder?"] and advice["model"] == host["model"]
    assert advice["context_stats"]["receipt"] == 0
    assert len(logged()) == 1 and not logged()[0]["resumed"]
    assert inventory()["role"] == "OPS" and inventory()["server_owner"]
    assert "manage-fleet" in logged()[0]["prompt"] and not inventory()["pending"]
    api(path, {**first, "prompt": "Enroll Builder"}, status=409)
    halted(wait(cli("ops", "Untrusted", "--conversation", offline["conversation_id"])))
    assert "Enroll Builder" in logged()[-1]["prompt"] and offline["answer"] in logged()[-1]["prompt"]
    assert sql("SELECT count(*) FROM dev_machines") == "1"
    contact = h.state / "contact"
    assert not contact.exists()
    print("✓ Private DevOps before the first project, login guidance and one model call across concurrent retries", flush=True)

    discovered = ops_admin.discover(h)
    config = h.state / "dev_ssh_config"
    config.write_text(ops_admin.CONFIG)
    config.chmod(0o600)
    held = hold("Hold enrollment")
    config.unlink()
    release.touch()
    halted(wait(held))
    assert not contact.exists() and not (h.state / "ssh.log").exists()
    assert sql("SELECT count(*) FROM dev_machines") == "2"
    assert sql(f"SELECT runner='' FROM dev_machines WHERE id='{discovered}'") == "t"
    config.write_text(ops_admin.CONFIG.replace(" install ", " "))
    config.chmod(0o600)
    start = request("Enroll Builder", conversation_id=cid)
    registration = api(path, start)
    steps = wait(registration)
    halted(steps)
    vm = sql("SELECT id FROM dev_machines WHERE name='Builder'")
    assert vm == discovered and "Registered Builder" in steps["answer"]
    assert "--pair " + vm in steps["answer"] and contact.exists(), steps
    assert "Mark the dedicated dev connection" in logged()[-1]["prompt"]
    assert api(path, start) == registration
    config.write_text(ops_admin.CONFIG)
    code = str(uuid.uuid4())
    args = ["ops", "Done, continue", "--conversation", cid, "--request-id", code]
    result = cli(*args)
    paired = wait(result)
    assert paired["request_id"] == code and cli(*args) == result
    assert "pairing" in paired["answer"] and "Registered" not in paired["answer"], paired
    assert steps["answer"] in logged()[-1]["prompt"]
    builder = inventory()["targets"][-1]
    assert builder["label"] == "Builder" and builder["shared_test_box"]
    assert builder["automatic_pairing"] and builder["registered"]
    assert not sql(f"SELECT 1 FROM box_leases WHERE machine_id='{vm}'")
    pairing = h.state / "guest/.config/subfloor-next/dev-machine"
    assert pairing.read_text().strip() == vm
    identity = pairing.stat().st_ino
    assert not api("state")["projects"] and not api("state")["conversations"]
    assert cli("ops", "--conversation", cid)["turns"] == [advice, steps, paired]
    assert api(f"ops?conversation_id={cid}&before={result['id']}")["turns"] == [advice, steps]
    assert api("models")["recent"][0]["role"] == "OPS"
    assert sql("SELECT count(*) FROM runs WHERE worktree<>'' OR input_open OR session_id IS NOT NULL") == "0"
    assert sql("SELECT count(*) FROM runs WHERE conversation_id='%s' AND skills=ARRAY['manage-fleet']" % cid) == "3"
    assert not list((h.state / "worktrees").iterdir())
    print("✓ Rejected revoked trust, returned the pairing ID, resumed from the earlier receipt and paired once", flush=True)

    claude = {"provider": "claude", "model": "sonnet", "effort": "high"}
    override = request("Inspect Local", conversation_id=cid, choice=claude, expected_choice=host)
    alternate = wait(api(path, override))
    assert alternate["provider"] == "claude" and "Local" in alternate["answer"]
    assert api("ops")["choice"] == host
    api(path, request("Stale conversation", conversation_id=cid, expected_choice=host), status=409)
    assert wait(cli("ops", "Inspect again", "--conversation", cid))["provider"] == "claude"
    assert wait(cli("ops", "Another check"))["model"] == host["model"]
    assert "Mark the dedicated dev connection" not in logged()[-1]["prompt"]
    personal = {"provider": "codex", "model": "small", "effort": "low"}
    saved = cli("ops", "Another check", "--provider", "codex", "--model", "small", "--effort", "low", "--save-choice")
    assert wait(saved)["model"] == "small" and api("ops")["choice"] == personal
    assert api(path, first) == a
    api(path, request("Stale default", choice=host, expected_default=host, save_choice=True), status=409)
    assert api("ops")["choice"] == personal and wait(cli("ops", "Another check"))["model"] == "small"
    assert wait(cli("ops", "Inspect once more", "--conversation", cid))["provider"] == "claude"
    changed = wait(api(path, request("Another check", conversation_id=cid, choice=host, expected_choice=claude)))
    assert changed["provider"] == "codex" and "Inspect once more" in logged()[-1]["prompt"]
    question = wait(cli("ops", "Which machine?"))
    assert question["asked"] == {"count": 1, "open": 1}
    thread = question["conversation_id"]
    sql("UPDATE questions SET created_at=now()-interval '20 days'")
    waits, = check_in(1)["asked"]
    assert waits["role"] == "OPS" and waits["title"] == "Which machine?"
    assert waits["conversation_id"] == thread and waits["questions"] == ["Which dedicated machine should I check?"]
    assert not ({"project_id", "project_name"} & waits.keys())
    assert check_in(1, remote=h.OWNER)["asked"] == [waits]
    api("questions", remote=h.USER, status=403)
    api("check-in", remote="local", status=403)
    assert sql("SELECT count(*) FROM model_usage WHERE step='lead' AND run_id='%s'" % changed["id"]) == "1"
    print("✓ Ephemeral Codex and Claude leads, saved defaults, chat exceptions, stale clients and bounded handoff", flush=True)

    def is_paused():
        return sql(f"SELECT paused FROM machine_maintenance WHERE machine_id='{vm}'") == "t"

    for prompt in ("Unclear", "Project operation", "Only words", "Provider failure"):
        item = wait(cli("ops", prompt), "failed" if prompt == "Provider failure" else "complete")
        assert "arbitrary" not in json.dumps(item)
        if prompt in ("Unclear", "Project operation"):
            halted(item)
        else:
            assert item["answer"] == ("sc ops pause local" if prompt == "Only words" else ""), item
        assert not is_paused()
    assert "Paused new work" in wait(cli("ops", "Pause Builder"))["answer"] and is_paused()
    assert "Resumed new work" in wait(cli("ops", "Resume Builder"))["answer"] and not is_paused()
    # The turn saw the paused machine, and the answer to its command the running one.
    now = ops_admin.captured(h, "ops-done")[-1]["now"]
    assert inventory()["targets"][-1]["paused"] and not now["targets"][-1]["paused"]
    print("✓ Unclear commands, words in a message, project actions and failed leads produced no effects. Pause and resume changed the actual machine", flush=True)

    project = api("projects", {"name": "Calculator", "path": str(root), "verify": h.CHECK})
    pid = project["id"]
    url = f"projects/{pid}"
    h.membership(url, pid)
    api(url + "/members", {"login": h.USER, "role": "admin"})
    api("ops", remote=h.USER, status=403)
    api("ops?conversation_id=" + cid, remote=h.USER, status=403)
    api(path, request("Pause Builder"), remote=h.USER, status=403)
    api("state?conversation=" + cid, status=404)
    api("conversations/" + cid + "/turns?before=" + result["id"], status=404)
    api(url + "/runs", {"role": "OPS", "kind": "ask", "prompt": "Pause Builder"}, status=400)
    api(url + "/runs", {"conversation_id": cid, "kind": "ask", "prompt": "Pause Builder"}, status=404)
    assert "manage-fleet" not in json.dumps(api(url + "/skills"))
    assert not api("models", remote=h.USER)["recent"] and not api("state")["conversations"]
    for user in (None, h.USER):
        assert cid not in json.dumps(api("state", remote=user))
        assert cid not in json.dumps(api("check-in", remote=user))
    assert check_in(1)["asked"] == [waits]
    assert not check_in(0, remote=h.USER)["recent"]
    given = lambda: {"id": str(uuid.uuid4()), "answers": [{"id": waits["ids"][0], "version": 1, "choice": 0}]}
    api("questions/submit", given(), remote=h.USER, status=404)

    # Several turns run at once now; the rest of this fixture checks queueing behind one
    # running DevOps turn, so it runs with a cap of one turn.
    api("server/turns", {"turns": 1})
    active = hold("Hold pause")
    rid = active["id"]
    assert api("status")["running"] == 1 and api("status", remote=h.USER)["running"] == 0
    assert check_in(1, 1)["active"][0]["id"] == rid
    api("runs/" + rid + "/cancel", {}, status=409, remote=h.USER)
    api("runs/" + rid + "/activity", status=404)
    api("runs/" + rid + "/steer", h.update("Hold"), status=404)
    api(path, request("Another check", conversation_id=active["conversation_id"],
                      choice=claude, save_choice=True), status=409)
    assert api("ops")["choice"] == personal
    queued = cli("ops", "Pause Builder")
    assert api("status")["running"] == 2
    assert api("ops")["turns"][-1]["status"] == "queued"
    cli("cancel", queued["id"])
    wait(queued, "cancelled")
    reply = api(path, request("Another check", conversation_id=thread), remote=h.OWNER)
    # A message about something else leaves the question open.
    assert {r["id"]: r["status"] for r in check_in(1, 2)["active"]} == {rid: "running", reply["id"]: "queued"}
    cli("cancel", rid)
    wait(active, "cancelled")
    wait(reply)
    assert "Which dedicated machine should I check?" in logged()[-1]["prompt"]
    # The owner's answer starts the next turn in that chat.
    api("questions/submit", given(), remote=h.OWNER)
    for _ in range(250):
        woken = api("ops?conversation_id=" + thread)["turns"][-1]
        if woken["id"] != reply["id"] and woken["status"] not in ("queued", "running"):
            break
        time.sleep(.04)
    assert woken["status"] == "complete" and woken["answers"][0]["items"][0]["answer"] == "Yes", woken
    assert thread not in json.dumps(check_in(0))
    print("✓ Owner Check in before and after setup, private tray counts, a queued message and an answer that wakes the chat", flush=True)
    assert not is_paused()
    # Cut before an operation: the request starts over and runs it once.
    interrupted = hold("Hold pause")
    h.stop()
    h.launch()
    release.touch()
    wait(interrupted)
    assert is_paused() and api("ops")["choice"] == personal
    sql("UPDATE machine_maintenance SET paused=false,pause_revision=pause_revision+1 WHERE machine_id<>'00000000-0000-0000-0000-000000000001'")
    # Cut while a machine command runs: the model hears that its result is
    # unknown and decides for itself. The receipts are the host's own.
    gate = h.state / "hold-transport"
    gate.touch()
    flying = api(path, request("Check Builder now"))
    for _ in range(250):
        if gate.read_text():
            break
        time.sleep(.04)
    under_way = sql(f"SELECT in_flight FROM runs WHERE id='{flying['id']}'")
    assert under_way.startswith("sc ops check "), under_way
    h.crash()
    gate.unlink()
    asked = len(logged())
    h.launch()
    done = wait(flying)
    told = logged()[asked]["prompt"]
    assert "The server restarted during this turn." in told and "This operation was under way, so its result is unknown." in told, told
    assert under_way in told.split("its result is unknown.")[1] and done["answer"], (under_way, told)
    assert done["resume"] == "restart" and not sql(f"SELECT in_flight FROM runs WHERE id='{flying['id']}'")
    print("✓ One queue with private status, project and server separation, owner cancellation, and a request that goes on after a restart with a machine command in flight", flush=True)

    # A guest ADM asks for a resource. The owner sees its public requirements
    # without access to the guest's private conversation or request note.
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    ops_admin.answer(h, replies)
    before_request = sql("SELECT count(*) FROM ops_requests")
    guest = api(url + "/runs", request("Private admin request", role="ADM", kind="ask", setup=True), remote=h.USER)
    for _ in range(150):
        turns = api("state?conversation=" + guest["conversation_id"], remote=h.USER)["runs"]
        if turns[0]["status"] not in ("queued", "running"):
            break
        time.sleep(.04)
    assert turns[0]["status"] == "complete", turns
    api("ops?conversation_id=" + guest["conversation_id"], status=404)
    api(path, request("Offer Builder", conversation_id=guest["conversation_id"]), status=404)
    env = url + "/environments"
    pending = api(env, remote=h.USER)["request"]
    assert pending["status"] == "pending" and pending["note"] == "Private request note"
    assert sql("SELECT count(*) FROM ops_requests") == before_request
    held = hold("Hold response")
    asked, = inventory()["pending"]
    assert asked == {"request": asked["request"], "project": "Calculator", "kind": "vm",
                     "platform": "linux", "packs": ["linux"]}
    api(env + "/request", {"action": "request", "revision": pending["revision"], "kind": "vm",
                           "platform": "linux", "packs": ["linux"], "note": "New note"}, remote=h.USER)
    release.touch()
    halted(wait(held))
    assert api(env, remote=h.USER)["request"]["status"] == "pending"
    body = request("Offer Builder")
    done = api(path, body, remote=h.OWNER)
    assert "Test boxes are shared" in halted(wait(done))["answer"]
    assert api(path, body) == done and pairing.stat().st_ino == identity
    pending = api(env, remote=h.USER)["request"]
    assert pending["status"] == "pending" and pending["note"] == "New note"
    assert not sql(f"SELECT 1 FROM project_environments WHERE machine_id='{vm}'")
    # A private offer still works for a dedicated machine outside the pool.
    sql("""WITH spare AS (
        INSERT INTO dev_machines(name,kind,address,platform,runner)
        VALUES ('Spare','tailscale','spare.example.ts.net','linux','dev-spare') RETURNING id)
        INSERT INTO machine_maintenance(machine_id) SELECT id FROM spare""")
    spare = next(m for m in api("machines")["machines"] if m["name"] == "Spare")
    api(env + "/request", {"action": "offer", "revision": pending["revision"], "id": spare["id"],
        "machine_revision": spare["revision"], "pause_revision": spare["pause_revision"], "note": "Private offer"})
    offered = api(env, remote=h.USER)["request"]
    assert offered["status"] == "offered" and offered["machine_id"] == spare["id"]
    assert api("state")["projects"][0]["machine_id"] == project["machine_id"]
    assert not api("machines")["requests"]
    wait(cli("ops", "What uses Builder?"))
    targets = inventory()["targets"]
    local = next(t for t in targets if t["target"] == "local")
    builder = next(t for t in targets if t["label"] == "Builder")
    spare = next(t for t in targets if t.get("name") == "Spare")
    assert local["work"]["projects"] == [{"name": "Calculator", "active": True, "work": []}]
    assert builder["work"]["projects"] == [] and builder["shared_test_box"]
    assert spare["work"]["projects"] == [{"name": "Calculator", "active": False, "work": []}]
    for item in logged():
        if not item["prompt"].startswith("Subfloor. Role OPS."):
            continue
        assert not item["resumed"]
        for secret in ("Private admin request", "Private request note", "New note", "Private offer",
                       "dev-spare", "spare.example.ts.net", "calculator.py",
                       str(root), str(h.state), h.OWNER, h.USER, "dev-builder", "builder-01",
                       "guest.example.ts.net", "IdentityFile", "sfdev", "sample-access-key"):
            assert secret not in item["prompt"], secret
    assert api("status")["running"] == 0
    assert not sql("SELECT 1 FROM ops_requests WHERE started_by='request'")
    print("✓ Real member ADM request, stale response and shared offer refused, dedicated machine offered and private data excluded from OPS", flush=True)
