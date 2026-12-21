"""Only run via integration.py --attention-ui, with its disposable host and database."""
import datetime
import json
import subprocess
from pathlib import Path


def check(h, project, fresh):
    api, sql = h.request, h.sql
    config = Path(h.env["CLAUDE_CONFIG_DIR"])
    expires = config / "fixture-expires"

    def browser(phase, **extra):
        fixture = dict(project=project["id"], socket=str(h.state / "serve.sock"), host=h.HOST,
                       member=h.USER, **extra)
        subprocess.run(["node", "tests/attention.mjs", str(h.port), phase, json.dumps(fixture)],
                       check=True, timeout=180)

    def sign_in_ends(delta):
        at = datetime.datetime.now(datetime.timezone.utc) + delta
        expires.write_text(at.strftime("%Y-%m-%dT%H:%M:%S.000Z"))
        # Opening Connections checks again and refreshes the polled copy.
        assert api("connections")["claude_expires"]

    def items(**kw):
        return [(i["area"], i["source"], i["level"]) for i in api("attention", **kw)["items"]]

    try:
        assert items() == []
        browser("clear")

        # A running turn in Calculator: blue when nothing outranks it.
        sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                  VALUES ('{project["id"]}','local','Long check','DEV') RETURNING id)
                INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify)
                  SELECT id,'ask','Long check','running',now(),'Local','' FROM c""")
        assert api("project-badges")[project["id"]] == "running"
        browser("running")

        sign_in_ends(datetime.timedelta(days=3))
        assert items() == [("connections", "claude-sign-in", "amber")]
        browser("amber")

        sign_in_ends(datetime.timedelta(hours=12))
        assert items() == [("connections", "claude-sign-in", "red")]
        # A member never sees the owner's sign-in.
        assert items(remote=h.USER) == []
        browser("red")
        browser("member")

        expires.unlink()
        api("connections")
        soon = (datetime.date.today() + datetime.timedelta(days=5)).isoformat()
        api("vault/entries", {"name": "Deploy hook", "kind": "custom", "value": "sk-test-attention-5d1e",
                              "expires_at": soon})
        assert items() == [("vault", "vault-expiry", "amber")]
        api("vault/entries", {"name": "Fresh deploy", "kind": "custom", "value": "sk-test-attention-9c2a",
                              "project_id": fresh["id"], "expires_at": soon})
        scoped = api("attention")["items"]
        assert {"area": "tokens", "source": "vault-expiry", "level": "amber", "project": fresh["id"],
                "until": scoped[-1]["until"]} in scoped, scoped
        assert items(remote=h.USER) == []
        browser("vault", fresh=fresh["id"])
    finally:
        expires.unlink(missing_ok=True)
    print("✓ Drawer dot, Global settings and segment badges follow sign-in, vault and project levels", flush=True)
