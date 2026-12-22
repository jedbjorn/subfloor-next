"""Private catalogs and fixture turns for --families-ui."""
import json
import subprocess
from families import catalog, listing


def check(ctx, project, other):
    pid, sid = project["id"], other["id"]

    def presets(project_id):
        return ctx.request("state?project=" + project_id)["presets"]

    def exercise(phase, models):
        catalog(ctx, models)
        fixture = {"project": pid, "phase": phase}
        subprocess.run(["node", "tests/browser.mjs", str(ctx.port), "--families-ui", json.dumps(fixture)], check=True)

    # The first explicit refresh comes from an empty search. It can update
    # opted-in choices on another project, even before local presets exist.
    view = {"project": sid, "user": ctx.request("state?project=" + sid)["user"], "presets": []}
    for role in ("ADM", "DEV", "PLN", "REV"):
        for workload in ("question", "quick", "medium", "big"):
            ctx.request("projects/" + sid + "/presets", {"role": role, "workload": workload, "provider": "codex",
                        "model": "gpt-6.1-sol", "effort": "high", "follow_latest": True, "preview": view})
            view["presets"] = presets(sid)
    exercise("search", [listing("gpt-6.2-sol", "high")])
    assert {p["model"] for p in presets(sid)} == {"gpt-6.2-sol"}
    assert not presets(pid)
    exercise("upgrade", [
        listing("gpt-6.10-astra", "high", "xhigh"), listing("gpt-6.9-astra", "high", "xhigh"),
        listing("gpt-7-astra", "high"), listing("gpt-8-astra"), listing("gpt-9-astra-preview", "xhigh"),
        listing("gpt-6.3-sol", "high"), listing("gpt-6.4-sol", "low"),
    ])
    assert not ctx.request("state?project=" + pid, remote=ctx.USER)["presets"]
    assert {p["model"] for p in presets(sid)} == {"gpt-6.3-sol"}
    assert ctx.sql("SELECT count(*) FROM runs WHERE kind='ask' AND status='complete'") == "4"
    frozen = presets(pid), presets(sid)
    stored = ctx.request("models")["family_refresh"]
    exercise("failed", None)
    assert ctx.request("models")["family_refresh"] == stored
    exercise("missing", [])
    assert not ctx.request("models")["family_refresh"]["catalog_available"]
    assert frozen == (presets(pid), presets(sid))
    # Protect the enrolled REV medium choice used by automatic maintenance.
    ctx.sql(f"""INSERT INTO github_projects(project_id,revision,repository,ci,required)
        VALUES ('{sid}',1,'fixture/private','off','[]');
        INSERT INTO maintenance_projects(project_id,mode,event_action,event_pin,event_repository,
            event_installation,event_enabled) VALUES ('{sid}','track','sync','private',1,1,now())""")
    exercise("held", [listing("gpt-6.4-sol", "high")])
    assert [(p["role"], p["workload"]) for p in presets(sid) if p["model"] == "gpt-6.3-sol"] == [("REV", "medium")]
    ctx.request("projects/" + pid, {**project, "mode": "small"})
    exercise("sprint", [listing("gpt-6.10-astra", "xhigh")])

    # Independent provider timestamps, including a known active reserve.
    ctx.sql("""INSERT INTO rate_windows(login,provider,bucket,minutes,used,reset_at,checked_at) VALUES
        ('local','codex','codex',300,75,extract(epoch from now())::bigint+3600,now()-interval '10 min'),
        ('local','codex','codex',10080,90,extract(epoch from now())::bigint+120,now()-interval '8 min'),
        ('local','claude','five_hour',300,91,NULL,now()-interval '15 min'),
        ('local','claude','seven_day',10080,83,NULL,now()-interval '4 min')
        ON CONFLICT (login,provider,bucket,minutes) DO UPDATE SET
        used=excluded.used,reset_at=excluded.reset_at,checked_at=excluded.checked_at""")
    exercise("usage", [])
