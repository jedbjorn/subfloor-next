"""Browser access to ADM and DevOps with disposable, local-only providers and transport."""
import json
from pathlib import Path
import subprocess

import ops_admin


def install(h):
    ops_admin.provider(h)
    ops_admin.transport(h)
    fake = Path(h.env["SF_CODEX"])
    ops_admin.private_copy(fake, fake, 'if sys.argv[1:] == ["login", "status"]:', '''
    if Path(__file__).with_name("offline").exists():
        sys.exit(1)
''')


def exercise(h, root):
    (root / "calculator.py").write_text("def add(a, b):\n    return a + b\n")
    ops_admin.git(root, "commit", "-qam", "Fix fixture arithmetic")
    head = ops_admin.git(root, "rev-parse", "HEAD")
    local = {"action": "setup", "target": "local", "verify": h.CHECK}
    answers = {
        "How do I onboard my Linux VM?":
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
    payload = dict(repo=str(root), guest=h.USER, head=head, offline=str(offline),
                   trust=str(h.state / "dev_ssh_config"), config=ops_admin.CONFIG)
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--ops-ui", json.dumps(payload)], check=True)
    records = (h.fixture_home / "ops-inputs.jsonl").read_text()
    assert "guest.example.ts.net" not in records and "dev-builder" not in records
    assert h.sql("SELECT count(*) FROM dev_machines WHERE name='Builder'") == "1"
