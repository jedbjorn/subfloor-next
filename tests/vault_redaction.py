"""Vault redaction on the disposable vault fixture: made-up values only."""
import json
import time
from pathlib import Path

FIRST = "sk-test-redact-1a2b3c4d5e6f"
SECOND = "sk-test-redact-9z8y7x6w5v4u"
THIRD = "sk-test-redact-third-0p9o8i7u"
FIXED = "[redacted secret]"
BLOCKED = "A vault value appears in the candidate. Rotate it."
VALUES = [FIRST, SECOND, THIRD]


def check(h, project, key):
    api, sql = h.request, h.sql
    url = f"projects/{project['id']}"
    echo = Path(h.env["CODEX_HOME"]) / "vault-echo"

    def say(*values):
        echo.write_text("\n".join(values) + "\n")

    def rows(run):
        # Every text column a run can carry, as stored.
        return sql(f"SELECT row_to_json(r)::text FROM runs r WHERE id='{run['id']}'")

    def absent(text, *values, where):
        found = [v for v in values if v in text]
        assert not found, (where, len(found))

    stash = api("vault/entries", {"name": "Redaction", "kind": "custom", "value": FIRST})
    say(FIRST)

    # A turn that echoes the value in live commentary, its answer and a progress line.
    turn = api(url + "/runs", {"kind": "build", "prompt": "hold for steering VAULT_ECHO"})
    live = None
    for _ in range(120):
        try:
            feed = api(f"runs/{turn['id']}/activity")
        except AssertionError:  # not running yet
            time.sleep(0.05)
            continue
        absent(json.dumps(feed), FIRST, where="live feed")
        if FIXED in feed["live_message"]:
            live = feed
            break
        time.sleep(0.05)
    assert live and live["live_message"] == f"Using key {FIXED}", live
    done = h.wait_for(turn, "verified")
    absent(json.dumps(api("state?conversation=" + turn["conversation_id"])), FIRST, where="state")
    absent(rows(done), FIRST, where="runs row")
    assert done["answer"].endswith(f"Key {FIXED}"), done["answer"]
    print("✓ Live message, answer and stored row redact the value", flush=True)

    # A rotate counts immediately; the old value stays redacted inside its grace window.
    api(f"vault/entries/{stash['id']}/rotate", {"value": SECOND, "version": 1})
    say(FIRST, SECOND)
    rotated = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "VAULT_ECHO"}), "complete")
    assert rotated["answer"].endswith(f"Key {FIXED} and {FIXED}"), rotated["answer"]
    absent(rows(rotated), FIRST, SECOND, where="rotated row")
    print("✓ A rotated value is redacted at once and the previous one inside its grace window", flush=True)

    # A diff holding a vault value is refused, not rewritten.
    say(SECOND)
    blocked = h.wait_for(api(url + "/runs", {"kind": "build", "prompt": "VAULT_DIFF"}), "failed")
    assert blocked["progress"] == BLOCKED and not blocked.get("diff"), blocked["progress"]
    absent(rows(blocked), SECOND, where="blocked row")

    # Markdown output with a vault value is not stored; the run says why.
    held = h.wait_for(api(url + "/runs", {"kind": "build", "prompt": "VAULT_OUTPUT"}), "verified")
    assert BLOCKED in held["progress"]
    assert sql(f"SELECT count(*) FROM outputs WHERE run_id='{held['id']}' AND kind='markdown'") == "0"
    absent(rows(held), SECOND, where="held row")
    print("✓ A candidate diff or text output with a vault value is blocked with a fixed message", flush=True)

    # A value stored after publication cannot be kept.
    say(THIRD)
    plain = h.wait_for(api(url + "/runs", {"kind": "build", "prompt": "Fix arithmetic"}), "verified")
    note = next(o for o in plain["outputs"] if o["kind"] == "markdown")
    api("vault/entries", {"name": "Late", "kind": "custom", "value": THIRD})
    sql(f"UPDATE outputs SET bytes = bytes || convert_to(' {THIRD}', 'UTF8') WHERE id='{note['id']}'")
    refused = api("outputs/" + note["id"] + "/keep", {"keep": True}, status=409)
    assert refused["error"] == BLOCKED, refused
    absent(json.dumps(refused), THIRD, where="keep error")
    print("✓ Keeping a file that holds a vault value is refused", flush=True)

    # After the grace window the previous value is no longer redacted; the current one still is.
    sql(f"UPDATE vault_entries SET previous_until = now() - interval '1 minute' WHERE id='{stash['id']}'")
    time.sleep(16)
    say(FIRST, SECOND)
    lapsed = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "VAULT_ECHO"}), "complete")
    assert lapsed["answer"].endswith(f"Key {FIRST} and {FIXED}"), lapsed["answer"]
    print("✓ A lapsed grace window stops matching the previous value", flush=True)

    # Locked vault: no needles and no errors.
    h.stop()
    aside = key.with_name("vault.key.redaction")
    key.rename(aside)
    h.launch()
    assert api("vault")["state"] == "locked"
    say(SECOND)
    unlocked = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "VAULT_ECHO"}), "complete")
    assert unlocked["answer"].endswith(f"Key {SECOND}")
    h.stop()
    aside.rename(key)
    h.launch()
    assert api("vault")["state"] == "ready"
    print("✓ A locked vault redacts nothing and breaks nothing", flush=True)
