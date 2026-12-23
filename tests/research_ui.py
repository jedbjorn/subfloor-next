"""Only run via integration.py --research-ui, with its disposable host and database."""
import json
import subprocess

from vault_upstream import PROVIDER_TEXT, Upstream, route

# Obviously fake, typed into the browser by tests/research.mjs.
BRAVE = "BSA-test-ui-brave-5c7e9a1b"
KEY_MISSING = "Research is paused until you add your key for the chosen client in Settings → Vault."


def check(h, project, fresh):
    fixture = dict(project=project["id"], socket=str(h.state / "proxy-port"), host=h.HOST,
                   member=h.USER, brave=BRAVE, missing=KEY_MISSING)
    # Nothing in this flow tests a key, but every provider stays on loopback anyway.
    fake = Upstream()
    route(h.env, fake.origin)
    h.stop()
    h.launch()
    try:
        subprocess.run(["node", "tests/research.mjs", str(h.port), json.dumps(fixture)], check=True, timeout=240)
    finally:
        fake.close()
    assert fake.seen == []
    state = h.request("research/settings")
    assert state["backend"] == "brave" and not state["ready"] and state["message"] == KEY_MISSING
    items = [(i["area"], i["source"], i["level"]) for i in h.request("attention")["items"]]
    assert items == [("research", "research-not-ready", "amber")], items
    dump = h.sql("SELECT row_to_json(e)::text FROM vault_entries e")
    h.stop()
    log = (h.state.parent / "daemon.log").read_text(errors="replace")
    assert BRAVE not in dump and BRAVE not in log and PROVIDER_TEXT not in log
    h.launch()
    print("✓ The chosen client stays chosen after its key is deleted; no browser-entered value in rows or log",
          flush=True)
