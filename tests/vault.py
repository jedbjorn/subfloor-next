"""Only run via integration.py --vault, with its disposable host and database."""
import http.client
import json
import os
import socket
import stat
import subprocess
from datetime import date, timedelta

import vault_password
import vault_redaction
from vault_redaction import VALUES as REDACTION
from vault_upstream import PROVIDER_TEXT, Upstream, route

MISSING = "vault.key is missing. Restore it and restart, or reset the vault key."
NOT_PRIVATE = "vault.key is not private. Run chmod 600 on it and restart."
DIFFERENT = ("vault.key does not match this database. Restore the right file and restart, "
             "or reset the vault key.")
NO_VALUE = "This entry needs a value. Paste it again with Rotate."
# Obviously fake values. None may appear anywhere but the reveal route.
STASH = "sk-test-stash-7f3a9c1e5d"
CLOUD = "cf-test-token-0b8e2d4a6c"
CLOUD_NEW = "cf-test-token-rot-5a1c3e"
OPENAI = "sk-test-openai-4d2c8a1f9e"
OPENAI_NEW = "sk-test-openai-rot-6e1b3f"
COMPAT = "sk-test-compat-2b4d6f8a0c"
PROJECT = "sk-test-project-9a7c5e3b1f"
GITHUB = "ghp_test_1a2b3c4d5e6f7a8b"
CLI = "sk-test-cli-3c5e7a9b1d"
CLI_NEW = "sk-test-cli-rot-8f6d4b2a0c"
AFTER_RESET = "sk-test-after-reset-0d9c8b"
DOOMED = "sk-test-cascade-1e2d3c4b"
ANTHROPIC = "sk-test-anthropic-5c7e9a1b3d"
DEEPSEEK = "sk-test-deepseek-8b6d4f2a0e"
OLLAMA = "sk-test-ollama-1f3b5d7a9c"
COMPAT_TEST = "sk-test-compat-probe-4e6a8c"
IMPORT_BUILTIN = "sk-test-import-ollama-6c8e0a2b4d"
IMPORT_COMPAT = "sk-test-import-compat-1a3c5e7b9d"
IMPORT_KEPT = "sk-test-import-kept-0f2d4b6a8c"
BRAVE = "BSA-test-brave-3e5a7c9b1d"
BRAVE_BAD = "BSA-test-brave-bad-8d6b4f"
TAVILY = "tvly-test-tavily-6b8d0f2a4c"
TAVILY_BAD = "tvly-test-tavily-bad-1c3e"
SEARCH_OLLAMA = "sk-test-search-ollama-7a9c1e"
VALUES = [STASH, CLOUD, CLOUD_NEW, OPENAI, OPENAI_NEW, COMPAT, PROJECT, GITHUB,
          CLI, CLI_NEW, AFTER_RESET, DOOMED, ANTHROPIC, DEEPSEEK, OLLAMA, COMPAT_TEST,
          IMPORT_BUILTIN, IMPORT_COMPAT, IMPORT_KEPT, BRAVE, BRAVE_BAD, TAVILY, TAVILY_BAD,
          SEARCH_OLLAMA, *REDACTION]
KINDS = {"openai", "anthropic", "deepseek", "ollama-cloud", "openai-compatible",
         "github", "brave", "tavily", "typesafe", "cloudflare", "custom"}
NEEDS_KEY = "Add this client's key in the Vault first."
KEY_MISSING = "Research is paused until you add your key for the chosen client in Settings → Vault."
KEY_REJECTED = "Research is paused because the provider rejected the chosen client's key."
GLOBAL_ONLY = "Add this kind in Global settings."
RESET = {"confirm": "reset", "password": vault_password.PASSWORD, "code": vault_password.CODE}


def clean(text, where):
    found = [v for v in VALUES if v in text]
    assert not found, (where, found)


def check(h, project, fresh):
    api, sql = h.request, h.sql
    pid, other = project["id"], fresh["id"]
    key = h.state / "vault.key"

    def get(path="vault", **kw):
        data = api(path, **kw)
        clean(json.dumps(data), path)
        return data

    def entry(name, project=None):
        path = "vault" + (f"?project={project}" if project else "")
        return next(e for e in get(path)["entries"] if e["name"] == name)

    def error(path, body, status, **kw):
        data = api(path, body, status=status, **kw)
        clean(json.dumps(data), path)
        return data["error"]

    empty = get()
    assert empty["state"] == "empty" and empty["entries"] == [] and empty["local"]
    assert empty["lock"] is None and empty["message"] is None
    assert {k["kind"] for k in empty["kinds"]} == KINDS
    assert {k["kind"] for k in empty["kinds"] if k["revealable"]} == {"custom", "cloudflare"}
    assert not key.exists()
    assert not get(remote=h.OWNER)["local"]
    # Members keep their own provider keys (member_keys.py), nothing else.
    api("vault/reset", RESET, remote=h.USER, status=403)
    api("vault/entries", {"name": "x", "kind": "custom", "value": STASH}, remote=h.USER, status=400)
    assert get(remote=h.USER)["entries"] == [] and not key.exists()
    print("✓ Empty vault, listing and kinds", flush=True)

    stash = api("vault/entries", {"name": "Deploy notes", "kind": "custom", "value": STASH,
                                  "note": "ops runbook"})
    meta = key.stat()
    assert meta.st_mode & 0o777 == 0o600 and meta.st_size == 32 and meta.st_nlink == 1
    assert stash["hint"] is None and len(stash["fingerprint"]) == 12 and stash["version"] == 1
    clean(json.dumps(stash), "create")
    cloud = api("vault/entries", {"name": "Cloudflare DNS", "kind": "cloudflare", "value": CLOUD},
                remote=h.OWNER)
    assert cloud["hint"] is None
    # Several Cloudflare tokens may share a scope; names stay unique.
    second = api("vault/entries", {"name": "Cloudflare R2", "kind": "cloudflare", "value": CLOUD_NEW})
    error("vault/entries", {"name": "cloudflare r2", "kind": "cloudflare", "value": CLOUD}, 409)
    api(f"vault/entries/{second['id']}/delete", {"version": 1})
    openai = api("vault/entries", {"name": "OpenAI", "kind": "openai", "value": OPENAI,
                                   "models": ["gpt-5", "o4-mini"]}, remote=h.OWNER)
    assert openai["hint"] == OPENAI[-4:]
    # One per kind and scope; names unique per scope, case-insensitive.
    error("vault/entries", {"name": "OpenAI 2", "kind": "openai", "value": OPENAI_NEW}, 409)
    error("vault/entries", {"name": "deploy NOTES", "kind": "custom", "value": STASH}, 409)
    # Validation never echoes the value.
    for body in ({"name": "Bad", "kind": "openai", "value": "sk-test with space"},
                 {"name": "Bad", "kind": "anthropic", "value": "short"},
                 {"name": "", "kind": "custom", "value": STASH},
                 {"name": "Bad", "kind": "nope", "value": STASH},
                 {"name": "Bad", "kind": "claude-token", "value": OPENAI},
                 {"name": "Bad", "kind": "github", "value": GITHUB},
                 {"name": "Bad", "kind": "custom", "value": STASH, "models": ["gpt-5"]},
                 {"name": "Bad", "kind": "custom", "value": STASH, "expires_at": "2001-01-01"},
                 {"name": "Bad", "kind": "custom", "value": STASH, "alias": "x", "base_url": "https://x.test"},
                 {"name": "Bad", "kind": "openai-compatible", "value": COMPAT, "alias": "openai",
                  "base_url": "https://llm.example.test/v1"},
                 {"name": "Bad", "kind": "openai-compatible", "value": COMPAT, "alias": "local-llm",
                  "base_url": "http://llm.example.test/v1"},
                 {"name": "Bad", "kind": "custom", "value": 12}):
        error("vault/entries", body, 400)
    compat_body = {"name": "Local LLM", "kind": "openai-compatible", "value": COMPAT,
                   "alias": "local-llm", "base_url": "http://127.0.0.1:9/v1", "models": ["qwen3"]}
    error("vault/entries", compat_body, 403, remote=h.OWNER)
    compat = api("vault/entries", compat_body)
    listed = get()
    assert [e["name"] for e in listed["entries"]] == ["Cloudflare DNS", "Deploy notes", "Local LLM", "OpenAI"]
    by = {e["name"]: e for e in listed["entries"]}
    assert by["OpenAI"]["integrated"] and not by["OpenAI"]["revealable"]
    assert by["Deploy notes"]["revealable"] and by["Cloudflare DNS"]["revealable"]
    assert by["OpenAI"]["models"] == ["gpt-5", "o4-mini"] and by["Local LLM"]["alias"] == "local-llm"
    assert all(not e["locked"] for e in listed["entries"])
    print("✓ Create global stash and integrated entries, scope and value rules, key file 0600", flush=True)

    # Rotate: the one rotate spot, optimistic version, previous hint kept.
    error(f"vault/entries/{openai['id']}/rotate", {"value": OPENAI_NEW, "version": 7}, 409)
    error(f"vault/entries/{openai['id']}/rotate", {"value": "bad value", "version": 1}, 400)
    api(f"vault/entries/{openai['id']}/rotate", {"value": OPENAI_NEW, "version": 1}, remote=h.USER, status=404)
    turned = api(f"vault/entries/{openai['id']}/rotate", {"value": OPENAI_NEW, "version": 1}, remote=h.OWNER)
    clean(json.dumps(turned), "rotate")
    assert turned["version"] == 2 and turned["hint"] == OPENAI_NEW[-4:]
    assert turned["previous_hint"] == OPENAI[-4:] and turned["fingerprint"] != openai["fingerprint"]
    assert turned["rotated_at"] == entry("OpenAI")["rotated_at"]
    error(f"vault/entries/{openai['id']}/rotate", {"value": OPENAI_NEW, "version": 1}, 409)
    row = entry("OpenAI")
    assert row["version"] == 2 and row["rotated_at"] and row["previous_hint"] == OPENAI[-4:]
    assert sql(f"SELECT previous IS NOT NULL AND previous_until > now() + interval '6 days' "
               f"FROM vault_entries WHERE id='{openai['id']}'") == "t"
    api(f"vault/entries/{cloud['id']}/rotate", {"value": CLOUD_NEW, "version": 1})
    print("✓ Rotate with stale-version 409, previous hint and grace window, remote owner allowed", flush=True)

    # Reveal: stash kinds, physical loopback, owner only.
    assert api(f"vault/entries/{stash['id']}/reveal", {})["value"] == STASH
    assert api(f"vault/entries/{cloud['id']}/reveal", {})["value"] == CLOUD_NEW
    assert entry("Deploy notes")["revealed_at"]
    error(f"vault/entries/{openai['id']}/reveal", {}, 403)
    error(f"vault/entries/{compat['id']}/reveal", {}, 403)
    error(f"vault/entries/{stash['id']}/reveal", {}, 403, remote=h.OWNER)
    error(f"vault/entries/{stash['id']}/reveal", {}, 403, remote=h.USER)
    api("vault/entries/00000000-0000-0000-0000-000000000000/reveal", {}, status=404)
    print("✓ Reveal only stash values on loopback; integrated, Serve and member denied", flush=True)

    # Metadata edits carry the entry's revision; base URL and delete are loopback-only.
    def edit(target, body, **kw):
        revision = next(e for e in get()["entries"] if e["id"] == target["id"])["revision"]
        return api(f"vault/entries/{target['id']}", {"revision": revision, **body}, **kw)

    soon = (date.today() + timedelta(days=10)).isoformat()
    rev = entry("Deploy notes")["revision"]
    error(f"vault/entries/{stash['id']}", {"name": "Deploy runbook"}, 400)
    assert api(f"vault/entries/{stash['id']}", {"revision": rev, "name": "Deploy runbook", "note": "",
                                                "expires_at": soon}, remote=h.OWNER) == {"revision": rev + 1}
    # The last edit wins, whatever revision it was read at.
    assert api(f"vault/entries/{stash['id']}", {"revision": rev, "note": ""}) == {"revision": rev + 2}
    rev += 1
    row = entry("Deploy runbook")
    assert row["expires_at"].startswith(soon) and row["note"] == "" and row["version"] == 1
    assert row["revision"] == rev + 1
    edit(stash, {"expires_at": ""})
    # A reminder to rotate counts from the last rotation and is never red.
    remind = api("vault/entries", {"name": "Reminded", "kind": "custom", "value": "remind-me-value-1", "rotate_days": 30})
    fresh = entry("Reminded")
    assert fresh["rotate_days"] == 30 and not fresh["rotate_due"]
    warned = lambda: [i["level"] for i in api("attention")["items"] if i["source"] == "vault-rotate"]
    assert not warned()
    h.sql("UPDATE vault_entries SET created_at=now()-interval '31 days' WHERE name='Reminded'")
    assert entry("Reminded")["rotate_due"] and warned() == ["amber"]
    api(f"vault/entries/{remind['id']}/rotate", {"value": "remind-me-value-2", "version": 1})
    assert entry("Reminded")["rotate_days"] == 30 and not entry("Reminded")["rotate_due"] and not warned()
    edit(remind, {"rotate_days": 0})
    assert entry("Reminded")["rotate_days"] is None
    error(f"vault/entries/{remind['id']}", {"revision": entry("Reminded")["revision"], "rotate_days": 4000}, 400)
    api(f"vault/entries/{remind['id']}/delete", {"version": 2})
    assert entry("Deploy runbook")["expires_at"] is None
    error(f"vault/entries/{stash['id']}", {"revision": rev + 2, "expires_at": "2001-01-01"}, 400)
    error(f"vault/entries/{stash['id']}", {"revision": rev + 2, "base_url": "https://llm.example.test/v1"}, 400)
    error(f"vault/entries/{stash['id']}", {"revision": rev + 2, "name": "openai"}, 409)
    error(f"vault/entries/{stash['id']}", {"revision": rev + 2, "name": "evil\u202ename"}, 400)
    # Every edit field: members never; the remote owner for all but the base URL.
    compat_rev = entry("Local LLM")["revision"]
    for body in ({"name": "x"}, {"note": "x"}, {"expires_at": soon}, {"models": ["gpt-5"]},
                 {"base_url": "https://llm.example.test/v1"}):
        error(f"vault/entries/{compat['id']}", {"revision": compat_rev, **body}, 404, remote=h.USER)
    error(f"vault/entries/{compat['id']}", {"revision": compat_rev, "base_url": "https://llm.example.test/v1"},
          403, remote=h.OWNER)
    for body in ({"name": "Local LLM"}, {"note": "remote"}, {"expires_at": soon}, {"models": ["qwen3"]}):
        edit(compat, body, remote=h.OWNER)
    sql(f"UPDATE vault_entries SET check_status='ok', checked_at=now() WHERE id='{compat['id']}'")
    # Never the daemon's own listener, on edit as on create.
    error(f"vault/entries/{compat['id']}", {"revision": compat_rev + 4, "base_url": f"http://127.0.0.1:{h.port}/v1"},
          400)
    edit(compat, {"base_url": "https://llm.example.test/v1"})
    row = entry("Local LLM")
    assert row["base_url"] == "https://llm.example.test/v1" and row["check_status"] is None
    assert row["version"] == 1 and row["revision"] == compat_rev + 5
    error(f"vault/entries/{openai['id']}", {"revision": entry("OpenAI")["revision"], "models": ["bad model"]}, 400)
    edit(openai, {"models": ["gpt-5"]}, remote=h.OWNER)
    assert entry("OpenAI")["models"] == ["gpt-5"]
    assert sql("SELECT string_agg(remote::text, ',' ORDER BY id) FROM vault_events WHERE action='edit'") == \
        "true,false,false,false,true,true,true,true,false,true"
    error(f"vault/entries/{compat['id']}/delete", {"version": 1}, 403, remote=h.OWNER)
    error(f"vault/entries/{compat['id']}/delete", {"version": 1}, 404, remote=h.USER)
    error(f"vault/entries/{compat['id']}/delete", {"version": 4}, 409)
    api(f"vault/entries/{compat['id']}/delete", {"version": 1})
    assert "Local LLM" not in [e["name"] for e in get()["entries"]]
    print("✓ Metadata edits over Serve; base URL changes and delete stay on loopback", flush=True)

    # Project scope: visible only with that project; same names allowed per scope.
    repo = api("vault/entries", {"name": "Deploy notes", "kind": "custom", "value": PROJECT, "project_id": pid})
    gh = api("vault/entries", {"name": "GitHub", "kind": "github", "value": GITHUB, "project_id": pid},
             remote=h.OWNER)
    assert gh["hint"] == GITHUB[-4:]
    override = api("vault/entries", {"name": "OpenAI", "kind": "openai", "value": OPENAI, "project_id": pid})
    error("vault/entries", {"name": "OpenAI 2", "kind": "anthropic", "value": OPENAI, "project_id": pid,
                            "models": ["claude"]}, 400)
    error("vault/entries", {"name": "Nope", "kind": "custom", "value": PROJECT,
                            "project_id": "00000000-0000-0000-0000-000000000000"}, 404)
    scoped = get(f"vault?project={pid}")
    assert sorted(e["name"] for e in scoped["entries"]) == ["Deploy notes", "GitHub", "OpenAI"]
    assert all(e["project_id"] == pid for e in scoped["entries"])
    assert "GitHub" not in [e["name"] for e in get()["entries"]]
    assert get(f"vault?project={other}")["entries"] == []
    assert api(f"vault/entries/{repo['id']}/reveal", {})["value"] == PROJECT
    assert api(f"vault?project={pid}", remote=h.USER)["entries"] == []
    assert override["hint"] == OPENAI[-4:]
    print("✓ Project entries, project override of a global kind, per-scope names and isolation", flush=True)

    # The CLI reads values from stdin only and never prints them except reveal.
    def sf(*args, data=None, status=0):
        proc = subprocess.run(["scripts/subfloor", "cli", "vault", *args], env=h.env, input=data,
                              capture_output=True, text=True, timeout=30)
        assert proc.returncode == status, (args, proc.returncode, proc.stderr[-400:])
        if args[0] != "reveal":
            clean(proc.stdout + proc.stderr, "sf vault " + args[0])
        return proc.stdout
    added = json.loads(sf("add", "CLI token", "--kind", "custom", "--note", "from a pipe", data=CLI + "\n"))
    assert added["hint"] is None
    sf("add", "Empty", "--kind", "custom", data="", status=1)
    listing = json.loads(sf("list"))
    assert "kinds" not in listing and "CLI token" in [e["name"] for e in listing["entries"]]
    assert sf("reveal", "cli TOKEN") == CLI
    sf("rotate", "CLI token", data=CLI_NEW)
    assert sf("reveal", added["id"]) == CLI_NEW
    assert json.loads(sf("list", "--project", pid))["entries"][0]["project_id"] == pid
    assert sf("reveal", "Deploy notes", "--project", pid) == PROJECT
    sf("rm", "CLI token")
    sf("reveal", "CLI token", status=1)
    sf("reset", status=1)
    # A person typing is told where to get the key; a pipe is not.
    ours, theirs = os.openpty()
    typed = subprocess.Popen(["scripts/subfloor", "cli", "vault", "add", "Typed", "--kind", "anthropic"],
                             env=h.env, stdin=theirs, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        assert typed.stderr.readline() == "Get a key: https://platform.claude.com/keys/api-keys\n"
    finally:
        typed.kill()
        typed.communicate()
        os.close(ours)
        os.close(theirs)
    print("✓ sf vault add, list, rotate, reveal and rm through a pipe", flush=True)

    probe(h, get, entry, error, pid)
    research(h, get, entry, error, pid)

    # A database dump holds ciphertext, names and hints, never value bytes.
    dump = subprocess.run(["pg_dump", "--no-owner", "postgres"], capture_output=True, check=True,
                          env={**h.env, "PGHOST": str(h.state / "pg")}).stdout
    assert b"vault_entries" in dump and b"Deploy runbook" in dump
    for value in VALUES:
        assert value.encode() not in dump, value
    rows = sql("SELECT row_to_json(e)::text FROM vault_entries e; SELECT row_to_json(k)::text FROM vault_keys k")
    assert "sealed" in rows
    clean(rows, "SELECT *")
    assert sql("SELECT string_agg(action || ':' || remote, ',' ORDER BY id) FROM vault_events").startswith(
        "create:false,create:true,create:false,delete:false,create:true,create:false,rotate:true,rotate:false,"
        "reveal:false,reveal:false,edit:true,edit:false")
    print("✓ pg_dump and raw rows contain no value bytes; audit events recorded", flush=True)

    # Missing, replaced or loosened key file: locked, metadata still listed.
    aside = h.state.parent / "vault.key.aside"
    h.stop()
    key.rename(aside)
    h.launch()
    locked = get()
    assert locked["state"] == "locked" and all(e["locked"] for e in locked["entries"])
    assert locked["lock"] == "missing" and locked["message"] == MISSING
    assert "Deploy runbook" in [e["name"] for e in locked["entries"]]
    assert error(f"vault/entries/{stash['id']}/reveal", {}, 409) == MISSING
    assert error("vault/entries", {"name": "New", "kind": "custom", "value": STASH}, 409) == MISSING
    assert error(f"vault/entries/{stash['id']}/rotate", {"value": STASH, "version": 1}, 409) == MISSING
    assert not key.exists()
    for swap, reason, message in (("other", "different_key", DIFFERENT), ("loose", "not_private", NOT_PRIVATE)):
        h.stop()
        if swap == "other":
            fd = os.open(key, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            os.write(fd, os.urandom(32))
            os.close(fd)
        else:
            key.unlink()
            aside.rename(key)
            key.chmod(0o644)
        h.launch()
        state = get()
        assert (state["state"], state["lock"], state["message"]) == ("locked", reason, message), swap
        listed = subprocess.run(["scripts/subfloor", "cli", "vault", "list"], env=h.env, capture_output=True,
                                text=True, timeout=30)
        assert listed.returncode == 0 and json.loads(listed.stdout)["lock"] == reason
        assert "Vault locked: " + message in listed.stderr
    h.stop()
    key.chmod(0o600)
    h.launch()
    assert get()["state"] == "ready"
    assert api(f"vault/entries/{stash['id']}/reveal", {})["value"] == STASH
    print("✓ Missing, foreign or loose key file locks the vault with its own remedy; restoring it unlocks", flush=True)

    vault_password.check(h, stash["id"], STASH, clean)

    # Reset: new key, values gone, metadata kept, re-entry through rotate. The
    # old key file is kept beside the new one.
    old = key.read_bytes()
    error("vault/reset", RESET, 403, remote=h.OWNER)
    error("vault/reset", {**RESET, "confirm": "yes"}, 400)
    error("vault/reset", {"confirm": "reset"}, 400)
    assert key.read_bytes() == old
    vault_password.reboot(h)
    done = api("vault/reset", RESET, timeout=30)
    assert done["state"] == "ready" and done["kept"].startswith("vault.key.") and done["kept"].endswith("Z.old")
    kept = h.state / done["kept"]
    assert kept.read_bytes() == old and kept.stat().st_mode & 0o777 == 0o600 and kept.stat().st_nlink == 1
    assert key.read_bytes() != old and key.stat().st_mode & 0o777 == 0o600
    kept.unlink()
    after = get()
    assert after["state"] == "ready" and all(e["locked"] for e in after["entries"])
    assert sorted(e["name"] for e in after["entries"]) == ["Cloudflare DNS", "Deploy runbook", "OpenAI"]
    assert all(e["fingerprint"] == "" and e["hint"] is None for e in after["entries"])
    assert sql("SELECT count(*) FROM vault_entries WHERE sealed IS NOT NULL OR previous IS NOT NULL") == "0"
    assert error(f"vault/entries/{stash['id']}/reveal", {}, 409) == NO_VALUE
    version = entry("Deploy runbook")["version"]
    redo = api(f"vault/entries/{stash['id']}/rotate", {"value": AFTER_RESET, "version": version})
    assert redo["previous_hint"] is None
    assert api(f"vault/entries/{stash['id']}/reveal", {})["value"] == AFTER_RESET
    assert not entry("Deploy runbook")["locked"]
    h.stop()
    h.launch()
    assert api(f"vault/entries/{stash['id']}/reveal", {})["value"] == AFTER_RESET
    assert sql("SELECT count(*) FROM vault_events WHERE action='reset'") == "1"
    print("✓ Reset keeps metadata, drops values, survives restart and re-entry works by rotate", flush=True)

    # Deleting a project removes its entries.
    doomed = api("vault/entries", {"name": "Short lived", "kind": "custom", "value": DOOMED, "project_id": other})
    sql(f"DELETE FROM projects WHERE id='{other}'")
    assert sql(f"SELECT count(*) FROM vault_entries WHERE id='{doomed['id']}'") == "0"
    print("✓ Project deletion cascades to its entries", flush=True)

    import_legacy(h, get, error)
    vault_redaction.check(h, project, key)

    h.stop()
    log = (h.state.parent / "daemon.log").read_text(errors="replace")
    for message in (MISSING, DIFFERENT, NOT_PRIVATE):
        assert "Token vault locked. " + message in log
    clean(log, "daemon.log")
    assert PROVIDER_TEXT not in log
    h.launch()
    print("✓ No value in the daemon log", flush=True)


def import_legacy(h, get, error):
    """The owner's plaintext OpenCode account.json moves into the vault once."""
    from opencode import legacy
    api, sql = h.request, h.sql
    home = h.state / "profiles/local/opencode"
    assert not get("vault/import")["found"]
    assert error("vault/import", {}, 404) == "No plaintext OpenCode key file was found."
    # A built-in id at its canonical base becomes that built-in kind.
    file = legacy(home, provider="ollama-cloud", key=IMPORT_BUILTIN, base="https://ollama.com/v1",
                  models=("gpt-oss:20b",))
    assert get("vault/import")["found"]
    get("vault/import", remote=h.USER, status=403)
    error("vault/import", {}, 403, remote=h.USER)
    error("vault/import", {}, 403, remote=h.OWNER)
    assert file.exists()
    for found in [e for e in get()["entries"] if e["kind"] == "ollama-cloud"]:
        assert "already has a key" in error("vault/import", {}, 409) and file.exists()
        api(f"vault/entries/{found['id']}/delete", {"version": found["version"]})
    receipt = api("vault/import", {})
    clean(json.dumps(receipt), "import")
    assert receipt["kind"] == "ollama-cloud" and receipt["provider"] == "ollama-cloud" and receipt["deleted"]
    assert receipt["message"] == ("Imported. The old key was stored in plain text: rotate it at the provider, "
                                  "then Rotate here.")
    assert not file.exists() and not get("vault/import")["found"]
    entry = next(e for e in get()["entries"] if e["kind"] == "ollama-cloud")
    assert entry["models"] == ["gpt-oss:20b"] and entry["alias"] is None and entry["base_url"] is None
    assert entry["project_id"] is None and entry["name"] == "OpenCode ollama-cloud (imported)"
    assert sql(f"SELECT count(*) FROM vault_events WHERE entry_id='{entry['id']}' AND action='import'") == "1"
    # Anything else becomes an openai-compatible entry whose alias is the file's provider.
    file = legacy(home, provider="legacy-llm", key=IMPORT_COMPAT, base="https://llm.example.test/v1", models=("m-1",))
    cli = subprocess.run(["scripts/subfloor", "cli", "vault", "import"], env=h.env, capture_output=True, text=True)
    assert cli.returncode == 0 and "rotate it at the provider" in cli.stderr, cli.stderr
    clean(cli.stdout + cli.stderr, "sf vault import")
    receipt = json.loads(cli.stdout)
    assert receipt["kind"] == "openai-compatible" and receipt["provider"] == "legacy-llm" and not file.exists()
    entry = next(e for e in get()["entries"] if e["alias"] == "legacy-llm")
    assert entry["base_url"] == "https://llm.example.test/v1" and entry["models"] == ["m-1"]
    # Refusals keep the file and change nothing.
    before = len(get()["entries"])
    for provider, base in (("legacy-llm", "https://llm.example.test/v1"), ("openai", "https://proxy.example.test/v1"),
                           ("groq", "https://api.groq.example.test/v1"), ("legacy-two", "http://llm.example.test/v1")):
        file = legacy(home, provider=provider, key=IMPORT_KEPT, base=base)
        said = error("vault/import", {}, 400 if provider == "legacy-two" else 409)
        assert said and file.exists(), (provider, said)
    file.write_text("not json " + IMPORT_KEPT)
    error("vault/import", {}, 400)
    file.unlink()
    assert len(get()["entries"]) == before
    dump = subprocess.run(["pg_dump", "--no-owner", "postgres"], capture_output=True, check=True,
                          env={**h.env, "PGHOST": str(h.state / "pg")}).stdout
    for value in (IMPORT_BUILTIN, IMPORT_COMPAT, IMPORT_KEPT):
        assert value.encode() not in dump, value
    print("✓ Plaintext account.json import: built-in or alias mapping, never overwrites, owner on loopback only, "
          "file deleted, no key in responses or pg_dump", flush=True)


def research(h, get, entry, error, pid):
    """Brave and Tavily keys and the research web switch, on loopback fakes."""
    api, sql = h.request, h.sql
    fake = Upstream(ok={BRAVE, TAVILY}, rejected={BRAVE_BAD, TAVILY_BAD})
    route(h.env, fake.origin)
    h.stop()
    h.launch()

    def settings(**kw):
        data = get("research/settings", **kw)
        assert set(data) <= {"backend", "revision", "options", "ready", "message"}, data
        return data

    def put(body, status=200, **kw):
        data = api("research/settings", body, status=status, method="PUT", **kw)
        clean(json.dumps(data), "PUT research/settings")
        return data["error"] if status != 200 else data

    def keys(data):
        return {o["id"]: o["key"] for o in data["options"]}

    def research_items(**kw):
        return [(i["area"], i["source"], i["level"]) for i in api("attention", **kw)["items"]
                if i["area"] == "research"]

    def sf(*args, data=None, status=0):
        proc = subprocess.run(["scripts/subfloor", "cli", *args], env=h.env, input=data,
                              capture_output=True, text=True, timeout=30)
        assert proc.returncode == status, (args, proc.returncode, proc.stderr[-400:])
        clean(proc.stdout + proc.stderr, "sf " + " ".join(args[:2]))
        return proc

    def test(eid, expected):
        before = len(fake.seen)
        out = api(f"vault/entries/{eid}/test", {})
        assert out["check_status"] == expected and PROVIDER_TEXT not in json.dumps(out), out
        assert len(fake.seen) == before + 1
        return fake.seen[-1]

    try:
        start = settings()
        assert start["backend"] == "native" and start["ready"] and "message" not in start
        assert [(o["id"], o["label"]) for o in start["options"]] == [
            ("native", "Native"), ("ollama", "Ollama"), ("brave", "Brave"), ("tavily", "Tavily")]
        assert keys(start) == {"native": None, "ollama": "missing", "brave": "missing", "tavily": "missing"}
        # Any signed-in login reads it; only the owner changes it.
        assert settings(remote=h.USER)["backend"] == "native"
        put({"revision": start["revision"], "backend": "native"}, 403, remote=h.USER)
        assert put({"revision": start["revision"], "backend": "brave"}, 400) == NEEDS_KEY
        assert put({"revision": start["revision"], "backend": "searxng"}, 400)
        assert put({"revision": start["revision"], "backend": "brave", "extra": 1}, 400)
        assert put({"backend": "native"})["backend"] == "native"
        assert research_items() == []

        # Global only, one per scope, integrated with a last-4 hint.
        for kind, value in (("brave", BRAVE), ("tavily", TAVILY)):
            assert error("vault/entries", {"name": kind, "kind": kind, "value": value, "project_id": pid},
                         400) == GLOBAL_ONLY
        brave = api("vault/entries", {"name": "Brave Search", "kind": "brave", "value": BRAVE_BAD},
                    remote=h.OWNER)
        clean(json.dumps(brave), "create brave")
        assert brave["hint"] == BRAVE_BAD[-4:]
        error("vault/entries", {"name": "Brave 2", "kind": "brave", "value": BRAVE}, 409)
        error("vault/entries", {"name": "Brave models", "kind": "brave", "value": BRAVE, "models": ["x"]}, 400)
        out = sf("vault", "add", "Tavily", "--kind", "tavily", data=TAVILY_BAD + "\n")
        tavily = json.loads(out.stdout)
        assert tavily["hint"] == TAVILY_BAD[-4:]
        sf("vault", "add", "Tavily project", "--kind", "tavily", "--project", pid, data=TAVILY + "\n", status=1)
        listed = {e["name"]: e for e in get()["entries"]}
        assert listed["Brave Search"]["integrated"] and not listed["Brave Search"]["revealable"]
        error(f"vault/entries/{brave['id']}/reveal", {}, 403)

        # Test: Brave's one-result search with its own header (422 = refused key),
        # Tavily's free usage read with a bearer token.
        seen = test(brave["id"], "rejected")
        assert seen["path"] == "/res/v1/web/search?q=subfloor&count=1"
        assert seen["headers"]["x-subscription-token"] == BRAVE_BAD and "authorization" not in seen["headers"]
        api(f"vault/entries/{brave['id']}/rotate", {"value": BRAVE, "version": 1})
        assert test(brave["id"], "ok")["headers"]["x-subscription-token"] == BRAVE
        seen = test(tavily["id"], "rejected")
        assert seen["path"] == "/usage" and seen["headers"]["authorization"] == "Bearer " + TAVILY_BAD
        assert seen["headers"]["user-agent"].startswith("Subfloor/")
        sf("vault", "rotate", "Tavily", data=TAVILY)
        assert test(tavily["id"], "ok")["headers"]["authorization"] == "Bearer " + TAVILY
        assert keys(settings()) == {"native": None, "ollama": "missing", "brave": "present", "tavily": "present"}
        print("✓ Brave and Tavily keys: global only, one per scope, write-only with hints; Test probes on a "
              "loopback fake classify ok and rejected (Brave 422) without provider text", flush=True)

        # Choosing a client.
        rev = settings()["revision"]
        chosen = put({"revision": rev, "backend": "brave"}, remote=h.OWNER)
        assert chosen["backend"] == "brave" and chosen["ready"] and chosen["revision"] == rev + 1
        assert sql("SELECT backend FROM research_settings") == "brave"
        assert sf("research", "web").stdout.strip() == "Brave"
        assert sf("research", "web", "tavily").stdout.strip() == "Tavily"
        sf("research", "web", "searxng", status=2)
        assert research_items() == []

        # A rejected key: the choice stays, research is not ready, amber notice.
        version = entry("Tavily")["version"]
        api(f"vault/entries/{tavily['id']}/rotate", {"value": TAVILY_BAD, "version": version})
        test(tavily["id"], "rejected")
        paused = settings()
        assert paused["backend"] == "tavily" and not paused["ready"] and paused["message"] == KEY_REJECTED
        assert keys(paused)["tavily"] == "rejected"
        assert research_items() == [("research", "research-not-ready", "amber")]
        assert research_items(remote=h.USER) == []
        # A member's research needs their own key: no notice, the reason in Research.
        assert settings(remote=h.USER)["message"] == KEY_MISSING

        # The key is deleted: still Tavily, never a silent switch to Native.
        api(f"vault/entries/{tavily['id']}/delete", {"version": entry("Tavily")["version"]})
        gone = settings()
        assert gone["backend"] == "tavily" and not gone["ready"] and gone["message"] == KEY_MISSING
        assert keys(gone)["tavily"] == "missing"
        assert research_items() == [("research", "research-not-ready", "amber")]
        proc = sf("research", "web")
        assert proc.stdout.strip() == "Tavily" and KEY_MISSING in proc.stderr
        # Re-choosing it is refused; Native and a client with a key work.
        assert put({"revision": gone["revision"], "backend": "tavily"}, 400) == NEEDS_KEY
        assert put({"revision": gone["revision"], "backend": "native"})["ready"]
        assert research_items() == []

        # Ollama uses the one global ollama-cloud entry; a project entry does not count.
        api("vault/entries", {"name": "Ollama project", "kind": "ollama-cloud", "value": SEARCH_OLLAMA,
                              "project_id": pid})
        assert keys(settings())["ollama"] == "missing"
        ollama = api("vault/entries", {"name": "Ollama Cloud", "kind": "ollama-cloud", "value": SEARCH_OLLAMA})
        rev = settings()["revision"]
        assert put({"revision": rev, "backend": "ollama"})["ready"]
        api(f"vault/entries/{ollama['id']}/delete", {"version": 1})
        api(f"vault/entries/{entry('Ollama project', pid)['id']}/delete", {"version": 1})
        assert settings()["message"] == KEY_MISSING
        assert put({"revision": rev + 1, "backend": "native"})["backend"] == "native"
        api(f"vault/entries/{brave['id']}/delete", {"version": entry("Brave Search")["version"]})
        assert sql("SELECT count(*) FROM vault_entries WHERE kind IN ('brave','tavily')") == "0"
        print("✓ Research web switch: owner-only PUT with revision, missing-key refusal, no fallback after a "
              "rejected or deleted key, amber notice for the owner only, Ollama shares the OpenCode key, "
              "sf research web", flush=True)
    finally:
        fake.close()


def proxy_call(h, method, path, headers):
    """One request to the key proxy's unix socket."""
    conn = http.client.HTTPConnection("127.0.0.1", 4319, timeout=5)
    conn.sock = socket.socket(socket.AF_UNIX)
    conn.sock.settimeout(5)
    conn.sock.connect(str(h.state / "vault-proxy.sock"))
    try:
        conn.request(method, path, "{}", {"content-type": "application/json", **headers})
    except BrokenPipeError:
        pass  # Refused on its headers, before the body was sent. The answer is there.
    res = conn.getresponse()
    body = json.loads(res.read())
    conn.close()
    return res.status, body["error"]["message"]


def probe(h, get, entry, error, pid):
    api = h.request
    # Every built-in upstream points at a loopback fake; deepseek at a dead port.
    fake = Upstream(ok={OPENAI_NEW, GITHUB, ANTHROPIC, OLLAMA, COMPAT_TEST}, rejected={OPENAI})
    route(h.env, fake.origin, closed={"deepseek"})
    h.stop()
    h.launch()
    try:
        made = {name: api("vault/entries", {"name": name, "kind": kind, "value": value})["id"]
                for name, kind, value in (("Anthropic", "anthropic", ANTHROPIC), ("DeepSeek", "deepseek", DEEPSEEK),
                                          ("Ollama", "ollama-cloud", OLLAMA))}
        compat = api("vault/entries", {"name": "Probe LLM", "kind": "openai-compatible", "value": COMPAT_TEST,
                                       "alias": "probe-llm", "base_url": fake.origin + "/compat/v1"})["id"]
        error("vault/entries", {"name": "Loop", "kind": "openai-compatible", "value": COMPAT_TEST,
                                "alias": "loop-llm", "base_url": f"http://localhost:{h.port}/v1"}, 400)
        openai = entry("OpenAI")["id"]
        override = entry("OpenAI", pid)["id"]
        gh = entry("GitHub", pid)["id"]
        cloud = entry("Cloudflare DNS")["id"]
        runbook = entry("Deploy runbook")["id"]

        def test(eid, expected, path=None, **kw):
            before = len(fake.seen)
            out = api(f"vault/entries/{eid}/test", {}, **kw)
            assert set(out) == {"check_status", "checked_at"} and out["check_status"] == expected, out
            assert PROVIDER_TEXT not in json.dumps(out)
            if path is None:
                assert len(fake.seen) == before, eid
                return None, out
            assert len(fake.seen) == before + 1 and fake.seen[-1]["path"] == path, fake.seen[-1:]
            return fake.seen[-1]["headers"], out

        seen, out = test(openai, "ok", "/v1/models")
        assert seen["authorization"] == "Bearer " + OPENAI_NEW and seen["user-agent"].startswith("Subfloor/")
        assert entry("OpenAI")["check_status"] == "ok" and entry("OpenAI")["checked_at"] == out["checked_at"]
        test(override, "rejected", "/v1/models", remote=h.OWNER)
        assert entry("OpenAI", pid)["check_status"] == "rejected"
        seen, _ = test(made["Anthropic"], "ok", "/v1/models")
        assert seen["x-api-key"] == ANTHROPIC and seen["anthropic-version"] and "authorization" not in seen
        test(made["Ollama"], "ok", "/v1/models")
        test(made["DeepSeek"], "unreachable")
        test(compat, "ok", "/compat/v1/models")
        seen, _ = test(gh, "ok", "/user")
        assert seen["authorization"] == "Bearer " + GITHUB
        test(cloud, "unreachable", "/client/v4/user/tokens/verify")
        test(runbook, "unsupported")
        assert entry("Deploy runbook")["check_status"] == "unsupported"
        api(f"vault/entries/{openai}/test", {}, remote=h.USER, status=404)
        api("vault/entries/00000000-0000-0000-0000-000000000000/test", {}, status=404)
        # A rotate clears the stored result.
        version = entry("Ollama")["version"]
        api(f"vault/entries/{made['Ollama']}/rotate", {"value": OLLAMA, "version": version})
        assert entry("Ollama")["check_status"] is None
        assert h.sql("SELECT string_agg(remote::text, ',' ORDER BY id) FROM vault_events WHERE action='test'") == \
            "false,true,false,false,false,false,false,false,false"
        out = subprocess.run(["scripts/subfloor", "cli", "vault", "test", "Probe LLM"], env=h.env,
                             capture_output=True, text=True, timeout=30)
        assert out.returncode == 0 and json.loads(out.stdout)["check_status"] == "ok", out.stderr[-300:]
        clean(out.stdout + out.stderr, "sf vault test")
        for name in ("Anthropic", "DeepSeek", "Ollama"):
            api(f"vault/entries/{made[name]}/delete", {"version": entry(name)["version"]})
        api(f"vault/entries/{compat}/delete", {"version": 1})
        print("✓ Test probe: ok, rejected, unreachable, unsupported per kind on loopback fakes; owner over Serve, "
              "member 404; only status stored; audit event; sf vault test", flush=True)
    finally:
        fake.close()

    # The key proxy listens on an owner-only unix socket and refuses by default.
    sock = h.state / "vault-proxy.sock"
    meta = sock.lstat()
    assert stat.S_ISSOCK(meta.st_mode) and meta.st_mode & 0o777 == 0o600
    host = {"host": "127.0.0.1:4319"}
    bogus = "sfp_" + "A" * 43
    assert proxy_call(h, "POST", "/openai/responses", {"host": f"localhost:{h.port}"})[0] == 403
    assert proxy_call(h, "POST", "/openai/responses", {**host, "origin": "http://evil.test"})[0] == 403
    assert proxy_call(h, "OPTIONS", "/openai/responses", host)[0] == 405
    assert proxy_call(h, "GET", "/openai/responses", {**host, "upgrade": "websocket"})[0] == 404
    assert proxy_call(h, "POST", "/openai/models", host)[0] == 404
    for path, auth in (("/openai/responses", {"authorization": "Bearer " + bogus}),
                       ("/anthropic/messages", {"x-api-key": bogus}),
                       ("/deepseek/chat/completions", {})):
        status, message = proxy_call(h, "POST", path, {**host, **auth})
        assert status == 401 and message == "Subfloor vault proxy: this run token is not valid.", (path, status)
    print("✓ Key proxy on a 0600 unix socket: wrong Host, Origin, OPTIONS, paths and unknown tokens refused",
          flush=True)
