"""Only run via integration.py --vault-ui, with its disposable host and database."""
import json
import subprocess

# Obviously fake values, typed into the browser by tests/vault.mjs.
SECRETS = dict(stash="sk-test-ui-stash-4b6d8f", stash_new="sk-test-ui-stash-rot-1a3c",
               openai="sk-test-ui-openai-x9e7c", openai_new="sk-test-ui-openai-rot-2d4f")


def check(h, project, fresh):
    fixture = dict(project=project["id"], socket=str(h.state / "serve.sock"), host=h.HOST,
                   owner=h.OWNER, member=h.USER, secrets=SECRETS)
    subprocess.run(["node", "tests/vault.mjs", str(h.port), json.dumps(fixture)], check=True, timeout=240)
    # A loose but correct key file locks the vault with the chmod remedy only.
    key = h.state / "vault.key"
    h.stop()
    key.chmod(0o644)
    h.launch()
    subprocess.run(["node", "tests/vault.mjs", str(h.port), json.dumps({**fixture, "mode": "locked"})],
                   check=True, timeout=120)
    h.stop()
    key.chmod(0o600)
    h.launch()
    assert h.request("vault")["state"] == "ready"
    dump = h.sql("SELECT row_to_json(e)::text FROM vault_entries e")
    assert "OpenAI" in dump
    h.stop()
    log = (h.state.parent / "daemon.log").read_text(errors="replace")
    for value in SECRETS.values():
        assert value not in dump and value not in log, value
    h.launch()
    print("✓ No browser-entered value in the database rows or the daemon log", flush=True)
