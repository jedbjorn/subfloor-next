"""Only run via integration.py --vault-ui, with its disposable host and database."""
import json
import subprocess

import vault_password
from vault_upstream import PROVIDER_TEXT, Upstream, route

# Obviously fake values, typed into the browser by tests/vault.mjs.
SECRETS = dict(stash="sk-test-ui-stash-4b6d8f", stash_new="sk-test-ui-stash-rot-1a3c",
               openai="sk-test-ui-openai-x9e7c", openai_new="sk-test-ui-openai-rot-2d4f")


def check(h, project, fresh):
    fixture = dict(project=project["id"], socket=str(h.state / "proxy-port"), host=h.HOST,
                   owner=h.OWNER, member=h.USER, secrets=SECRETS)
    # The Test button reaches a loopback fake, never a real provider.
    fake = Upstream(ok={SECRETS["openai_new"]}, rejected={SECRETS["openai"]})
    route(h.env, fake.origin)
    h.stop()
    h.launch()
    try:
        subprocess.run(["node", "tests/vault.mjs", str(h.port), json.dumps(fixture)], check=True, timeout=240)
    finally:
        fake.close()
    assert [s["path"] for s in fake.seen] == ["/v1/models", "/v1/models"]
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
    typed = password(h, fixture)
    dump = h.sql("SELECT row_to_json(e)::text FROM vault_entries e")
    assert "OpenAI" in dump
    h.stop()
    log = (h.state.parent / "daemon.log").read_text(errors="replace")
    for value in [*SECRETS.values(), *typed]:
        assert value not in dump and value not in log, value
    assert PROVIDER_TEXT not in log
    h.launch()
    print("✓ No browser-entered value in the database rows or the daemon log", flush=True)


def password(h, fixture):
    """Set and changed on the server, opened and recovered on the owner's phone."""
    def page(mode, **secrets):
        given = {**fixture, "mode": mode, "secrets": {**SECRETS, **secrets}}
        out = subprocess.run(["node", "tests/vault.mjs", str(h.port), json.dumps(given)], check=True, timeout=240,
                             stdout=subprocess.PIPE, text=True).stdout
        lines = out.splitlines()
        print("\n".join(line for line in lines if not line.startswith("SECRET ")), flush=True)
        return [json.loads(line[7:]) for line in lines if line.startswith("SECRET ")]
    [secret] = page("password")
    for recover in (False, True):
        vault_password.reboot(h)
        page("closed", **secret, recover=recover)
    return secret.values()
