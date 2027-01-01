"""Browser access to ADM and DevOps with disposable, local-only providers and transport."""
import json
from pathlib import Path
import subprocess

import ops_admin
import testbox


def install(h):
    ops_admin.provider(h)
    ops_admin.transport(h)
    fake = Path(h.env["SF_CODEX"])
    ops_admin.private_copy(fake, fake, 'if sys.argv[1:] == ["login", "status"]:', '''
    if Path(__file__).with_name("offline").exists():
        sys.exit(1)
''')


def exercise(h):
    root = h.repo
    (root / "calculator.py").write_text("def add(a, b):\n    return a + b\n")
    ops_admin.git(root, "commit", "-qam", "Fix fixture arithmetic")
    head = ops_admin.git(root, "rev-parse", "HEAD")
    local = {"action": "setup", "target": "local", "verify": h.CHECK}
    answers = {
        "How do I enroll a private dev machine?":
            "Verify its SSH host key first. [Prepare the Linux VM]"
            "(/help/tailscale.html#let-devops-enroll-a-trusted-dev-machine) and tell me its display name.",
        "Done. Enroll Builder and check it.": {"action": "enroll", "target": "@Builder"},
        "Check Builder again.": {"action": "check", "target": "@Builder"},
        "Hold this check": {"action": "check", "target": "@Builder"},
        "Set up dev for this project. Find and run the usual checks on the active target and save them if they pass.": local,
        "Use Builder and run our checks.": {"action": "setup", "target": "@Builder"},
        "How are we checking this project?": "The project has a Python check.",
        "Check the other machine.": "Question for you: Which dev machine should I check?",
        "Prepare a spare VM.": "Question for you: Which operating system should the spare VM use?",
        "Steer machine setup": "No changes needed.",
        "Request a Linux VM.": {"action": "request", "kind": "vm", "platform": "linux"},
    }
    (h.fixture_home / "ops-answers.json").write_text(json.dumps(answers))
    offline = h.fixture_home / "offline"
    offline.touch()
    (h.state / "tailnet.new").write_text(json.dumps(ops_admin.tailnet()))
    payload = dict(tailnet=str(h.state / "tailnet"), repo=str(root), guest=h.USER, head=head, offline=str(offline),
                   trust=str(h.state / "dev_ssh_config"), config=ops_admin.CONFIG)
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--ops-ui", json.dumps(payload)], check=True)
    records = (h.fixture_home / "ops-inputs.jsonl").read_text()
    assert "guest.example.ts.net" not in records and "dev-builder" not in records
    assert h.sql("SELECT count(*) FROM dev_machines WHERE name='Builder'") == "1"
    before_request = h.sql("SELECT count(*) FROM ops_requests")
    payload = fuller(h, root)
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--ops-reference", json.dumps(payload)], check=True)
    assert h.sql("SELECT count(*) FROM ops_requests") == before_request


def fuller(h, root):
    """Fill the server for the reference panel: machines in each state, a
    production device and an unused tagged one, a test box that needs a look,
    a second project with a machine request, and an admin's escalation that
    now waits on the owner."""
    def peer(name, system="linux", tag="tag:sf-test", up=True):
        return {"ID": "node-" + name, "HostName": name, "DNSName": name + ".example.ts.net.",
                "OS": system, "Tags": [tag], "Online": up}

    seen = '{"available":true,"runner":true,"tools":[],"detail":"Online on Tailscale."}'
    lost = '{"available":false,"runner":false,"tools":[],"detail":"The Tailscale device is offline."}'
    h.sql(f"""
        WITH added AS (
            INSERT INTO dev_machines(name,kind,address,platform,runner,checked_at,observation) VALUES
                ('Runner Two','tailscale','runner2.example.ts.net','linux','dev-runner2',now(),'{seen}'),
                ('Win Bench','tailscale','bench.example.ts.net','windows','dev-bench',now()-interval '2 hours','{lost}'),
                ('Mac Mini','tailscale','mini.example.ts.net','macos','dev-mini',NULL,NULL),
                ('Box One','tailscale','box1.example.ts.net','linux','',now(),'{seen.replace('"runner":true', '"runner":false')}')
            RETURNING id,name
        )
        INSERT INTO machine_maintenance(machine_id,paused,pause_note)
        SELECT id,name='Mac Mini',CASE WHEN name='Mac Mini' THEN 'Disk swap' ELSE '' END FROM added;
        INSERT INTO test_boxes(machine_id,reset,state,look)
        SELECT id,'rolling','needs_look',jsonb_build_object('reason','changes','at',extract(epoch FROM now())::bigint,
            'devops',gen_random_uuid()) -- DevOps had its turn: this one is the owner's
        FROM dev_machines WHERE name='Box One'""")
    status = ops_admin.tailnet()
    status["Peer"].update({
        "runner2": peer("runner2"), "bench": peer("bench", "windows", up=False),
        "mini": peer("mini", "macOS"), "box1": peer("box1"), "spare": peer("spare"),
        "release": peer("release", tag="tag:sf-prod")})
    project = next(p for p in h.request("state")["projects"] if p["path"] == str(root))
    other = h.request("projects", {"name": "Billing", "path": str(root.parent / "billing"), "create": True})
    revision = h.request(f"projects/{other['id']}/environments")["request_revision"]
    h.request(f"projects/{other['id']}/environments/request",
              {"revision": revision, "action": "request", "kind": "vm", "platform": "windows", "packs": [],
               "note": "For the installer build"})
    # Let the automatic scan discover compatible boxes while the request
    # waits for the owner. No DevOps chat is opened on the project's behalf.
    ops_admin.publish_status(h, status)
    testbox.discovered(h, "box1.example.ts.net")
    testbox.discovered(h, "spare.example.ts.net")
    assert h.request(f"projects/{other['id']}/environments")["request"]["status"] == "pending"
    assert not h.sql("SELECT 1 FROM ops_requests WHERE started_by='request'")
    # The owner's newest DevOps question was woken by the project admin's escalation.
    run, chat = h.sql("""SELECT run_id||' '||conversation_id FROM questions
        WHERE role='OPS' AND status='open' ORDER BY number DESC LIMIT 1""").split()
    admin = h.sql(f"SELECT id FROM conversations WHERE project_id='{project['id']}' AND role='ADM' ORDER BY updated_at LIMIT 1")
    h.sql(f"""
        WITH sent AS (
            INSERT INTO role_messages(thread_id,subject,hops,from_project,from_role,from_conversation,
                to_role,to_conversation,owner_login,kind,body,wake,woke_run)
            VALUES(gen_random_uuid(),'The Windows build needs a spare VM',1,'{project['id']}','ADM','{admin}',
                'OPS','{chat}','local','escalation','The Windows build needs a spare VM.',true,'{run}')
            RETURNING id
        )
        UPDATE runs SET role_message=(SELECT id FROM sent) WHERE id='{run}'""")
    state = {p["id"]: p for p in h.request("state")["projects"]}
    return {"project": {k: state[project["id"]][k] for k in ("name", "path", "dev")},
            "other": {k: state[other["id"]][k] for k in ("name", "path", "dev")}}
