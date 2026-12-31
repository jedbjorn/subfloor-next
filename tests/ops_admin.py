"""Private ADM sessions against the disposable host, fake providers and a local runner transport."""
import json
import re
from pathlib import Path
import subprocess
import time
import uuid

import opencode
import testbox


# Retain the normal fixture checks on harness permissions and handshakes.
# Only the disposable copies learn how to return an operation for this turn.
CODEX = r'''
answers = Path(os.environ["CODEX_HOME"]) / "ops-answers.json"
choices = json.loads(answers.read_text()) if answers.exists() else {}
# What PLN manages follows its request.
request = request.split("\nActive work. You manage ")[0].rstrip("\n")
if choices and request.startswith("The person went through your questions"):
    choices[request] = "I go on with that."
if choices and request.startswith("Check the background job results"):
    jobs = json.loads(subprocess.check_output(["sc", "job", "list", "--json"]))["jobs"]
    job, = jobs
    choices[request] = subprocess.check_output(["sc", "job", "tail", str(job["id"])], text=True).strip()
# Files and session notes can follow a scripted request. Keep the full
# prompt for assertions, and prefer an exact match for multiline requests.
scripted = request.split("\n\nFiles the person added")[0]
if scripted not in choices:
    scripted = scripted.partition("\n")[0]
if scripted in choices:
    request = scripted
    assert readonly
    response = choices[request]
    handles = re.findall(r'(?:"version":1,"turn":"|Setup turn handle: )([a-f0-9-]+)', prompt)
    handle = handles[-1] if handles else "no-grant"
    with answers.with_name("ops-inputs.jsonl").open("a") as out:
        print(json.dumps(dict(request=request, prompt=prompt, handle=handle, resumed=resumed, at=time.time())), file=out)
    def envelope(action):
        return json.dumps(dict(version=1, turn=handle, operation=action))
    # Server DevOps hands each receipt back for the next step. These
    # scripted replies take one operation, then report.
    later = "Done so far for this request (host receipts" in prompt
    if isinstance(response, list):
        # One per step: this step's own input is already logged.
        seen = answers.with_name("ops-inputs.jsonl").read_text().splitlines()
        response = response[sum(json.loads(line)["request"] == request for line in seen) - 1]
    elif later:
        response = "Done. The receipts above show what changed."
    if isinstance(response, dict):
        if response.get("target", "").startswith("@"):
            inventory = json.loads(prompt.rsplit("Current inventory\n", 1)[1].splitlines()[0])
            response["target"] = next(t["target"] for t in inventory["targets"]
                                      if t["label"] == response["target"][1:])
        answer = envelope(response)
    else:
        answer = fixture_questions.put(response.replace("<turn>", handle), prompt, can_ask, machine_call)
    if request == "What is Local?":
        subprocess.check_output(["sc", "job", "start", "--label", "Inspect Local", "--", "sh", "-c", "sleep 2; echo Local job ran"])
    # A perfectly shaped proposal outside the final message is inert.
    if handles:
        decoy = envelope({"action":"request","kind":"vm","platform":"windows"})
        emit("item/completed", item={"type":"commandExecution","text":decoy})
        emit("item/completed", item={"type":"agentMessage","phase":"commentary","text":decoy})
    if request.startswith("Hold ") and not later:
        release = answers.with_name("ops-release")
        while not release.exists():
            time.sleep(.025)
        release.unlink()
    if request.startswith("Steer ") and not later:
        correction = receive("turn/steer")
        reply(correction, turnId=turn)
    emit("item/completed", item={"type":"agentMessage","phase":"final_answer","text":answer})
    emit("turn/completed", turn={"id":turn,"status":"failed" if request == "Provider failure" else "completed"})
    sys.exit(0)
'''

ALTERNATE = r'''
import re
handle = re.findall(r'(?:"version":1,"turn":"|Setup turn handle: )([a-f0-9-]+)', prompt)[-1]
answer = json.dumps(dict(version=1, turn=handle, operation={"action":"setup","target":"local"}))
if "Done so far for this request (host receipts" in prompt:
    answer = "Done."
'''

CONFIG = """# subfloor-dev dev-builder tailscale linux guest.example.ts.net install name=Builder
Host dev-builder
    HostName guest.example.ts.net
    User sfdev
    IdentityFile ~/.ssh/dev
    IdentitiesOnly yes
"""


def homes(h):
    """The owner's Codex data and each member's: an Ask reads its answers
    from and writes its capture to its own."""
    members = [home / ".codex" for home in (h.state / "profiles").glob("*")]
    for home in members:
        home.mkdir(mode=0o700, exist_ok=True)
    return [h.fixture_home, *members]


def answer(h, messages):
    for home in homes(h):
        (home / "ops-answers.json").write_text(json.dumps(messages))


def captured(h):
    logs = [home / "ops-inputs.jsonl" for home in homes(h)]
    items = [json.loads(line) for log in logs if log.exists() for line in log.read_text().splitlines()]
    return sorted(items, key=lambda item: item["at"])


def private_copy(original, destination, line, code):
    source = Path(original).read_text()
    assert source.count(line) == 1
    result = source.replace(line, line + "\n" + code)
    # The copy is elsewhere, and still finds the fixtures beside the original.
    result = result.replace("\nimport sys\n", f"\nimport sys\nsys.path.append({str(Path(__file__).parent)!r})\n", 1)
    # A copy may run where nothing beside it is in sight, so it carries this.
    asks = Path(__file__).with_name("fixture_questions.py").read_text()
    result = re.sub(r"^( *)import fixture_questions$", lambda m: m[1] + "import types; fixture_questions = types.ModuleType('asks'); "
                    f"exec({asks!r}, fixture_questions.__dict__)", result, flags=re.M)
    compile(result, str(destination), "exec")
    destination.write_text(result)
    destination.chmod(0o700)


def provider(h):
    codex = h.fixture_home / "ops-codex"
    private_copy(h.env["SF_CODEX"], codex, 'reply(frame, turn={"id":turn})', CODEX)
    h.env["SF_CODEX"] = str(codex)


GUEST = "guest.example.ts.net"
SERVER = {"ID": "node-server", "DNSName": "server.example.ts.net."}


def tailnet():
    return {"BackendState": "Running", "Self": SERVER, "Peer": {"builder": {
        "ID": "node-builder", "HostName": "guest", "DNSName": GUEST + ".", "OS": "linux",
        "Tags": ["tag:sf-test"], "Online": True}}}


def publish_status(h, status):
    temporary = h.state / "tailnet.new"
    temporary.write_text(json.dumps(status))
    temporary.replace(h.state / "tailnet")


def discover(h):
    """Let the host discover the tagged guest before trusted registration."""
    publish_status(h, tailnet())
    machine = testbox.discovered(h, GUEST)
    assert h.sql("SELECT m.runner='' AND b.peer_id='node-builder' AND b.state='idle' "
                 "AND NOT EXISTS (SELECT FROM project_environments e WHERE e.machine_id=m.id) "
                 "FROM dev_machines m JOIN test_boxes b ON b.machine_id=m.id "
                 f"WHERE m.id='{machine}'") == "t"
    assert not (h.state / "contact").exists() and not (h.state / "ssh.log").exists()
    return machine


def transport(h):
    h.state.mkdir(mode=0o700, exist_ok=True)
    publish_status(h, {"BackendState": "Running", "Self": SERVER, "Peer": {}})
    # The explicitly pinned runner and the host's test account see the same guest disk.
    disk = h.state / "boxes" / GUEST
    testbox.make_box(disk)
    (disk / "home/sfdev").mkdir(mode=0o700)
    (h.state / "guest").symlink_to(disk / "home/sfdev")
    for name, source in (("fixture-transport", "ops_transport.py"), ("box-ssh", "testbox_transport.py")):
        script = h.state / name
        script.write_bytes((h.ROOT / "tests" / source).read_bytes())
        script.chmod(0o700)
    for key in ("SF_DEV_SSH", "SF_TAILSCALE"):
        h.env[key] = str(h.state / "fixture-transport")


def install(h):
    import textwrap
    provider(h)
    transport(h)
    opencode.configure(h)
    acp = Path(h.env["SF_OPENCODE"])
    private_copy(acp, acp, '        answer = "OpenCode checked the calculator."',
                 textwrap.indent('assert "edit" not in allowed\n' + ALTERNATE, "    "))
    # Beside its own data, which an Ask can still see.
    folder = Path(h.env["CLAUDE_CONFIG_DIR"])
    claude = folder / "ops-claude"
    private_copy(h.env["SF_CLAUDE"], claude,
                 '        answer = prompt if "repeat context" in request else "Claude inspected the checkout read-only."',
                 textwrap.indent('assert option("--tools").startswith("Read,Glob,Grep,Bash") and not os.access(".", os.W_OK)\n' + ALTERNATE, "        "))
    # The copy runs from another folder and imports this beside itself.
    (folder / "fixture_compaction.py").write_bytes((h.ROOT / "tests/fixture_compaction.py").read_bytes())
    h.env["SF_CLAUDE"] = str(claude)


def git(repo, *args):
    return subprocess.check_output(["git", "-c", "user.name=Test", "-c", "user.email=test@example.test",
                                    "-c", "core.hooksPath=/dev/null", *args], cwd=repo, text=True).strip()


def post_export(h, project, machine):
    # This project uses a paired runner and no add-ons. One status
    # inspection at setup, another before export, then a final tailnet preflight.
    script = Path(h.env["SF_TAILSCALE"])
    assert script == Path(h.env["SF_DEV_SSH"]) == h.state / "fixture-transport"
    arm = h.state / "baseline-arm"
    offline = h.state / "baseline-offline"
    trace = h.state / "baseline-trace"
    gate = h.state / "baseline-gate"
    answers = h.fixture_home / "ops-answers.json"
    verify = "test -f .test-repository && printf '%s%s' private- check-output"
    answers.write_text(json.dumps({
        "Check clean HEAD": {"action":"setup", "target":"@Builder", "verify":verify},
        "Check once more": {"action":"setup", "target":"@Builder"},
    }))

    def submit(prompt, **extra):
        return h.request(f"projects/{project}/runs", dict(
            role="ADM", kind="ask", prompt=prompt, setup=True, request_id=str(uuid.uuid4()),
            selection={"provider":"codex","workload":"question"}, **extra))

    trace.write_text("")
    checked = h.wait_for(submit("Check clean HEAD"), "complete", project)
    assert "Verification passed" in checked["answer"] and "private-check-output" not in json.dumps(checked)
    assert trace.read_text().split() == ["status", "status", "verify"], trace.read_text()
    try:
        for pause in (True, False):
            trace.write_text("")
            arm.touch()
            turn = submit("Check once more", conversation_id=checked["conversation_id"])
            until = time.monotonic() + 10
            while not gate.exists() and time.monotonic() < until:
                time.sleep(.02)
            assert gate.exists(), trace.read_text()
            assert h.sql("SELECT count(*) FROM box_leases WHERE holder_kind='upkeep' "
                         f"AND project_id='{project}' AND phase='releasing' AND why='Dev check'") == "1"
            if pause:
                offline.touch()
            else:
                h.sql(f"UPDATE members SET role='user' WHERE project_id='{project}' AND login='local';"
                      f"UPDATE members SET role='admin' WHERE project_id='{project}' AND login='local'")
            arm.unlink()
            blocked = h.wait_for(turn, "blocked", project)
            assert "Verification passed" not in blocked["answer"]
            assert not h.sql(f"SELECT 1 FROM machine_maintenance WHERE setup_project='{project}'")
            gate.unlink()
            offline.unlink(missing_ok=True)
            # If the grant disappears, the turn can end while the host is
            # still returning the guest. Only cleanup may outlive that turn.
            until = time.monotonic() + 15
            while phase := h.sql(f"SELECT phase FROM box_leases WHERE machine_id='{machine}'"):
                assert phase == "releasing" and time.monotonic() < until, phase
                time.sleep(.05)
            assert h.sql(f"SELECT live AND state='idle' FROM test_boxes WHERE machine_id='{machine}'") == "t"
            assert trace.read_text().split() == ["status", "status"], trace.read_text()
        assert "private-check-output" not in (h.fixture_home / "ops-inputs.jsonl").read_text()
    finally:
        for marker in (arm, offline, gate, trace):
            marker.unlink(missing_ok=True)
    print("✓ Post-export device offline and grant rotation prevented all project transfers", flush=True)


def exercise(h, project, fresh, root):
    api, cli, sql, wait = h.request, h.cli, h.sql, h.wait_for
    pid, other, local = project["id"], fresh["id"], project["machine_id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    messages = {}

    def reply(prompt, response):
        messages[prompt] = response
        answer(h, messages)
        return prompt

    def log():
        # The first step of each turn. After an operation ADM gets another.
        return [i for i in captured(h) if "Done so far for this request (host receipts" not in i["prompt"]]

    def submit(prompt, **overrides):
        return dict({"role":"ADM", "kind":"ask", "prompt":prompt, "setup":True,
                     "request_id":str(uuid.uuid4()), "selection":{"workload":"question"}}, **overrides)

    def state(project_id=pid):
        return next(p for p in api("state?project=" + project_id)["projects"] if p["id"] == project_id)

    def environment(machine, project_id=pid):
        return next(t for t in api(f"projects/{project_id}/environments")["environments"] if t["id"] == machine)

    setup = {"action":"setup", "target":"local", "verify":h.CHECK}
    proposal = submit(reply("Configure Local", setup))
    api(runs, proposal, remote=h.USER, status=403)
    # A legacy job opt-in must not acquire setup authority, even from ADM.
    for change in ({"role":"DEV"}, {"role":None}, {"request_id":None}, {"request_id":str(uuid.UUID(int=0))},
                   {"kind":"build"}, {"wake_on_jobs":True}, {"live_drive":True}):
        api(runs, {**proposal, **change}, status=400)
    assert sql("SELECT count(*) FROM runs") == "0"
    assert sql("SELECT count(*) FROM run_requests") == "0"
    # DEV has no setup path, and neither has an ADM turn without a retry key:
    # the same well-formed proposal runs nothing.
    advice = reply("Explain $configure-dev", setup)
    first = wait(api(runs, submit(advice, role="DEV", setup=False)), "complete")
    assert not first["setup"] and "configure-dev" not in first["skills"]
    assert log()[-1]["handle"] == "no-grant" and '"action": "setup"' in first["answer"]
    api(runs, submit(advice, conversation_id=first["conversation_id"]), status=400)
    api(runs, submit(advice, setup=False, conversation_id=first["conversation_id"]), status=400)
    unkeyed = submit(advice, setup=False)
    del unkeyed["request_id"]
    first = wait(api(runs, unkeyed), "blocked")
    assert not first["setup"] and log()[-1]["handle"] == "no-grant"
    assert "No setup operation ran" in first["answer"] and '"operation"' not in first["answer"]
    assert '"observation":"unknown"' in log()[-1]["prompt"] and h.CHECK not in log()[-1]["prompt"]
    # An admin's keyed ADM Ask receives setup authority, not a second turn
    # for any detached job the agent starts while advising.
    first = wait(api(runs, submit(reply("What is Local?", "The server itself."), setup=False)), "complete")
    assert first["answer"] == "The server itself." and not first["setup"] and log()[-1]["handle"] != "no-grant"
    job, = first["jobs"]
    until = time.monotonic() + 15
    while (receipt := api(f"jobs/{job['id']}"))["state"] in ("queued", "running"):
        assert time.monotonic() < until, receipt
        time.sleep(.1)
    assert receipt["state"] == "succeeded" and receipt["wake"] == "off" and not receipt["follow_up"], receipt
    # An unkeyed ADM Ask can follow up, but remains advisory throughout.
    before = len(log())
    advise = wait(api(runs, {"role":"ADM", "kind":"ask", "prompt":"What is Local?",
                             "selection":{"provider":"codex","workload":"question"}}), "complete")
    cid = advise["conversation_id"]
    until = time.monotonic() + 15
    while len(history := api("state?conversation=" + cid)["runs"]) == 1:
        assert time.monotonic() < until, history
        time.sleep(.1)
    parent, child = history
    assert parent["job_wake"] == "queued" and child["job_parent"] == advise["id"]
    checked = wait(child, "complete")
    assert checked["answer"] == "Local job ran" and not checked["setup"] and checked["job_wake"] == "off"
    advice_log = log()[before:]
    assert len(advice_log) == 2 and all(r["handle"] == "no-grant" for r in advice_log)
    assert "Current project dev facts" in advice_log[-1]["prompt"]
    assert sql("SELECT count(*) FROM dev_machines WHERE observation IS NOT NULL") == "0"
    print("✓ Setup requires a current admin, ADM and a retry key. Job follow-up has advice but no setup grant", flush=True)

    # A failing project cannot be marked ready by the provider. Fix only
    # the fixture commit, then leave a broken change in its working copy.
    failed = wait(api(runs, proposal), "blocked")
    assert "Verification failed · exit 1" in failed["answer"] and failed["setup"], failed
    assert "DEV" in failed["answer"] and "integrate" in failed["answer"]
    assert "configure-dev" in failed["skills"] and h.CHECK not in log()[-1]["prompt"]
    assert api(runs, proposal)["id"] == failed["id"]
    api(runs, {**proposal, "setup":False}, status=409)
    assert sql("SELECT count(*) FROM machine_requests") == "0"
    source = root / "calculator.py"
    original = source.read_text()
    source.write_text(original.replace("a - b", "a + b"))
    git(root, "commit", "-qam", "Fix fixture arithmetic")
    head = git(root, "rev-parse", "HEAD")
    source.write_text(original)
    (root / "untracked").touch()
    import drive
    check = {"label":"Clean checkout", "script":"test ! -e untracked && test -f calculator.py"}
    goal = reply("Prepare this repo and exercise the app",
                 {**setup, "named_checks":[check], "live_drive":drive.HTTP, "packs":["linux"]})
    key = str(uuid.uuid4())
    args = ("admin", pid, goal, "--model", "chosen", "--request-id", key)
    result = cli(*args)
    assert cli(*args) == result
    row = wait(result, "complete")
    assert row["setup"] and row["model"] == "chosen" and not row["worktree"]
    assert all(t in row["answer"] for t in (head, "Verification passed", "Clean checkout passed",
                                             "Live drive passed", "setup passed", "is active")), row
    saved = environment(local)
    assert saved["verify"] == h.CHECK and saved["named_checks"] == [check]
    assert saved["live_drive"] == drive.HTTP.strip() and saved["packs"] == ["linux"]
    assert source.read_text() == original and (root / "untracked").exists()
    assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{row['id']}'") == "1"
    assert len([item for item in log() if item["prompt"].endswith(goal)]) == 1
    print("✓ One CLI goal ran the saved and named checks, a pack and Live drive on committed HEAD", flush=True)

    # Keep the existing lead, consume a new snapshot and include the actual
    # host receipt. Setup and questions share one native session.
    prior = log()[-1]
    thread = ("--conversation", row["conversation_id"])
    prompt = reply("Done, continue", {"action":"check", "target":"local"})
    continuation = wait(cli("admin", pid, prompt, "--manage", *thread), "complete")
    next_input = log()[-1]
    assert continuation["model"] == "chosen" and next_input["resumed"]
    assert row["answer"] in next_input["prompt"] and prior["handle"] != next_input["handle"]
    assert '"verification_saved":true' in next_input["prompt"] and h.CHECK not in next_input["prompt"]
    assert "configure-dev" not in next_input["prompt"]
    note = "Dev verification add-ons: linux."
    assert next_input["prompt"].split("Current operator request:\n")[-1].startswith(prompt + "\nTask type ask.")
    assert next_input["prompt"].count(note) == 1
    # Whether merging deploys here is the person's answer, saved for them.
    for deploys, said in ((True, "waits for your own click"), (False, "merge once their checks pass")):
        merging = wait(cli("admin", pid, reply(f"Merging deploys: {deploys}", {"action":"merging", "deploys":deploys}),
                           "--manage", *thread), "complete")
        assert said in merging["answer"], merging
        follow = log()[-1]
        assert follow["resumed"] and note not in follow["prompt"]
        assert api(f"projects/{pid}/merge-settings")["merge_deploys"] is deploys
    ask = reply("Private advisory question", "This is only advice.")
    reply_row = wait(cli("admin", pid, ask, *thread), "complete")
    assert not reply_row["setup"] and log()[-1]["resumed"]
    assert goal not in log()[-1]["prompt"] and "configure-dev" not in log()[-1]["prompt"]
    query = reply("Which platform?", "Question for you: Which operating system?")
    question = wait(cli("admin", pid, query, "--manage", *thread), "complete")
    assert question["asked"] == {"count": 1, "open": 1} and log()[-1]["resumed"]
    waiting, = api("check-in")["asked"]
    assert waiting["role"] == "ADM" and waiting["questions"] == ["Which operating system?"]
    assert h.CHECK not in log()[-1]["prompt"]
    assert "setup_grant" not in json.dumps(question)

    # A fake provider tries to use another turn's handle, Markdown,
    # privileged operations, or a command from a failed response.
    grant = prior["handle"]
    valid = json.dumps(dict(version=1, turn="<turn>", operation=setup))
    for index, value in enumerate((valid.replace("<turn>", grant), "Example\n" + valid, valid + valid,
                                   {**setup, "ssh":"forbidden"}, {**setup, "verify":"true"},
                                   {"action":"pause","target":"local"})):
        bad = reply(f"Malformed {index}", value)
        item = wait(api(runs, submit(bad)), "blocked")
        assert '"operation"' not in item["answer"] and log()[-1]["handle"] not in json.dumps(item)
        assert sql(f"SELECT setup_taken FROM runs WHERE id='{item['id']}'") == "f"
    failure = wait(api(runs, submit(reply("Provider failure", setup))), "failed")
    assert not failure["answer"] and not failure["live_message"]
    active = api(runs, submit(reply("Steer setup", "Understood.")))
    h.await_input(active)
    time.sleep(.65)
    assert not api("runs/" + active["id"] + "/activity")["live_message"]
    api("runs/" + active["id"] + "/steer", h.update("Only advise."))
    corrected = wait(active, "complete")
    assert corrected["answer"].endswith("Understood.") and corrected["inputs"][0]["status"] == "accepted"
    # A flag raised during the turn, as ADM is told to, does not stop its setup.
    active = api(runs, submit(reply("Steer setup", {"action":"check", "target":"local"})))
    h.await_input(active)
    api(url + "/flags", {"title":"Seen during setup", "body":"", "feature_id":None, "resolved":False})
    api("runs/" + active["id"] + "/steer", h.update("Go on."))
    checked = wait(active, "complete")
    assert "settings changed" not in checked["answer"], checked["answer"]
    assert sql(f"SELECT setup_taken FROM runs WHERE id='{active['id']}'") == "t"
    assert sql("SELECT count(*) FROM machine_requests") == "0"
    assert not environment(local)["paused"]
    print("✓ Model continuity, private receipt, fresh handles, inert streams and malformed answers", flush=True)

    for lead, model in (("claude", "sonnet"), ("opencode", opencode.MODEL)):
        result = cli("admin", pid, "Verify again", "--manage", "--provider", lead, "--model", model)
        checked = wait(result, "complete")
        assert checked["provider"] == lead and checked["model"] == model
        assert head in checked["answer"] and "Verification passed" in checked["answer"]
        assert "fixture-private" not in json.dumps(checked)
    print("✓ Claude Code and manual OpenCode stayed read-only while the host verified the project", flush=True)

    config = h.state / "dev_ssh_config"
    contact = h.state / "contact"
    release = h.fixture_home / "ops-release"

    def trust():
        config.write_text(CONFIG)
        config.chmod(0o600)

    def role(name):
        api(url + "/members", {"login":h.USER, "role":name})

    def guest_turn(body, status="complete"):
        run = api(runs, body, remote=h.USER)
        guest_wait(run, status)
        return run

    def guest_wait(run, status):
        for _ in range(120):
            turns = api("state?conversation=" + run["conversation_id"], remote=h.USER)["runs"]
            item = next(t for t in turns if t["id"] == run["id"])
            if item["status"] == status or item["status"] not in ("queued", "running"):
                assert item["status"] == status, item
                return item
            time.sleep(.075)
        raise AssertionError("Guest turn did not finish")

    trust()
    role("admin")
    (Path(api("connections/profile", {"login":h.USER})["home"]) / "connected").touch()
    request = {"action":"request", "kind":"vm", "platform":"linux", "packs":["postgres"]}
    guest_turn(submit(reply("Attach a device", {"action":"attach","target":"local"})), "blocked")
    assert '"label":"Builder"' not in log()[-1]["prompt"] and not contact.exists()
    asked = guest_turn(submit(reply("Please request PostgreSQL", request)))
    pending = api("machines")["requests"]
    assert len(pending) == 1 and pending[0]["packs"] == ["postgres"]
    # A full inventory scan during a private request must leave it pending
    # for the owner. Discovery cannot fulfill it or start a DevOps turn.
    discovered = discover(h)
    assert api("machines")["requests"] == pending
    assert not sql("SELECT 1 FROM ops_requests")
    assert state()["machine_id"] == local and not contact.exists()
    api("state?conversation=" + asked["conversation_id"], status=404)
    guest_turn(submit(reply("Cancel request", {"action":"cancel"}), conversation_id=asked["conversation_id"]))
    assert not api("machines")["requests"] and '"request_status":"pending"' in log()[-1]["prompt"]

    # Rotate the grant while a proposal is outstanding. Restoring even
    # identical rights cannot revive the old operation or its native chat.
    old = submit(reply("Hold admin request", request), conversation_id=asked["conversation_id"])
    held = api(runs, old, remote=h.USER)
    for _ in range(120):
        if log()[-1]["prompt"].endswith(old["prompt"]):
            break
        time.sleep(.05)
    assert log()[-1]["prompt"].endswith(old["prompt"])
    role("user")
    role("admin")
    stopped = guest_wait(held, "failed")
    assert "access changed" in stopped["progress"]
    assert not api("machines")["requests"]
    guest_turn(submit(reply("Refresh admin view", "Ready."), conversation_id=asked["conversation_id"]))
    assert not log()[-1]["resumed"] and "Hold admin request" not in log()[-1]["prompt"]
    print("✓ Project admin can request and cancel a resource. Reinstatement revives no previous grant", flush=True)

    # A proposal only targets a handle in the current inventory, and
    # removing trust before dispatch leaves the transport untouched.
    remote = {"action":"setup", "target":"@Builder", "packs":["postgres"],
              "verify":h.CHECK + '''\ntest "$(psql -XAt -c 'SELECT 6 * 7')" = 42'''}
    stale = api(runs, submit(reply("Hold Builder setup", remote)))
    h.await_input(stale)
    config.unlink()
    release.touch()
    wait(stale, "blocked")
    assert not contact.exists() and not (h.state / "ssh.log").exists()
    assert sql("SELECT count(*) FROM dev_machines") == "2"
    assert sql(f"SELECT runner='' FROM dev_machines WHERE id='{discovered}'") == "t"
    trust()
    cancelled = api(runs, submit(reply("Hold cancelled setup", remote)))
    h.await_input(cancelled)
    api("runs/" + cancelled["id"] + "/cancel", {})
    wait(cancelled, "cancelled")
    assert not contact.exists() and not (h.state / "ssh.log").exists()
    assert sql(f"SELECT runner='' FROM dev_machines WHERE id='{discovered}'") == "t"
    explicit = submit(reply("Set up Builder with PostgreSQL and use it", remote))
    result = api(runs, explicit)
    row = wait(result, "complete", timeout=60)
    assert api(runs, explicit) == result
    assert all(t in row["answer"] for t in ("Registered Builder", "pairing", "Prepared Builder for project dev checks.", head,
                                             "Verification passed", "PostgreSQL", "Builder is active")), row
    assert not any(t in log()[-1]["prompt"] or t in row["answer"] for t in
                   ("guest.example.ts.net", "dev-builder", "sfdev", "IdentityFile"))
    assert contact.exists() and sql("SELECT count(*) FROM dev_machines") == "2"
    assert sql("SELECT datname FROM pg_database WHERE datname='subfloor_test'") == ""
    vm = state()["machine_id"]
    assert vm == discovered
    assert sql("SELECT m.name='Builder' AND m.runner='dev-builder' AND b.live AND b.state='idle' "
               "FROM dev_machines m JOIN test_boxes b ON b.machine_id=m.id "
               f"WHERE m.id='{vm}'") == "t"
    assert not sql(f"SELECT 1 FROM box_leases WHERE machine_id='{vm}'")
    assert sql(f"SELECT dev_checks FROM project_environments WHERE project_id='{pid}' AND machine_id='{vm}'") == "t"
    calls = [json.loads(line) for line in (h.state / "ssh.log").read_text().splitlines()]
    assert calls and all((user, host) == ("sf-test", GUEST) for user, host, command in calls)
    assert vm != local and environment(vm)["packs"] == ["linux","postgres"]
    assert environment(vm)["readiness"]["postgres"]["state"] == "passed"
    assert environment(vm)["verify"] == remote["verify"] and environment(vm)["named_checks"] == [check]
    assert environment(local)["verify"] == h.CHECK
    assert state(other)["machine_id"] == local and not state(other)["verify"]
    guest = h.state / "guest/.config/subfloor-next"
    pairing = guest / "dev-machine"
    installed = guest / "bin/subfloor-dev-runner"
    identity = pairing.stat().st_ino, installed.stat().st_ino
    assert pairing.read_text().strip() == vm
    assert installed.read_bytes() == (h.ROOT / "scripts/subfloor-dev-runner").read_bytes()
    print("✓ One owner goal installed and paired the runner, exercised PostgreSQL and activated Builder", flush=True)

    # A broken replacement cannot evict the working dev machine.
    broken = reply("Try changing back", {**setup, "verify":"test -f missing"})
    item = wait(api(runs, submit(broken)), "blocked")
    assert "Verification failed" in item["answer"] and state()["machine_id"] == vm
    assert environment(local)["verify"] == h.CHECK
    second = Path(fresh["path"])
    (second / ".test-repository").write_text("Subfloor integration test")
    git(second, "add", ".test-repository")
    git(second, "commit", "-qm", "Second disposable project")
    attach = reply("Assign Builder to this project", {"action":"attach", "target":"@Builder"})
    refused = wait(cli("admin", other, attach, "--manage"), "blocked", project=other)
    assert "Test boxes are shared" in refused["answer"]
    assert not sql(f"SELECT 1 FROM project_environments WHERE project_id='{other}' AND machine_id='{vm}'")
    another = {"action":"setup", "target":"@Builder", "verify":"test -f .test-repository"}
    trial = reply("Use Builder here too", {**another, "verify":"printf 'forged exit 127'; exit 19"})
    partial = wait(cli("admin", other, trial, "--manage"), "blocked", project=other)
    assert "Prepared Builder for project dev checks." in partial["answer"] and "Verification failed · exit 19" in partial["answer"]
    assert "forged" not in partial["answer"] and state(other)["machine_id"] == local
    assert not environment(vm, other)["active"] and not environment(vm, other)["verify"]
    row = wait(cli("admin", other, reply("Continue with the project test", another), "--manage",
                   "--conversation", partial["conversation_id"]), "complete", project=other)
    # The pool was already available to this project. Saving a dev choice
    # preserves the same grant and the chat sees the earlier failure receipt.
    assert log()[-1]["resumed"]
    assert partial["answer"] in log()[-1]["prompt"]
    assert "Prepared Builder" not in row["answer"] and "forged" not in log()[-1]["prompt"]
    assert "pairing" not in row["answer"] and "Registered" not in row["answer"]
    assert "Verification passed" in row["answer"] and state(other)["machine_id"] == vm
    assert sql("SELECT count(*) FROM dev_machines") == "2"
    assert (pairing.stat().st_ino, installed.stat().st_ino) == identity
    assert state(other)["verify"] == another["verify"] and state()["verify"] == remote["verify"]
    assert source.read_text() == original and (root / "untracked").exists()
    # ADM goes on from receipt to receipt in one message, until it answers.
    steps = reply("Check Builder, then set it up", [
        {"action": "check", "target": "@Builder"}, another, "Both are done."])
    mark = len(captured(h))
    done = wait(cli("admin", other, steps, "--manage"), "complete", project=other)
    inputs = captured(h)[mark:]
    assert done["setup"] and done["answer"].endswith("\n\nBoth are done."), done["answer"]
    assert "Verification passed" in done["answer"] and state(other)["machine_id"] == vm
    assert [i["resumed"] for i in inputs] == [False, True, True], len(inputs)
    assert len({i["handle"] for i in inputs}) == 3 and "Verification passed" in inputs[-1]["prompt"]
    print("✓ One message carried ADM through two setup operations to its answer", flush=True)
    print("✓ Failed switch preserved dev. A second project reused the same trusted runner without pairing", flush=True)
    post_export(h, other, vm)
    import admin_diagnosis
    admin_diagnosis.exercise(h, pid, other, root, local, vm, reply, submit, log, guest_wait)
    assert not sql("SELECT 1 FROM ops_requests")
