"""Private, synthetic Codex catalogs and role presets for --families."""
from concurrent.futures import ThreadPoolExecutor
import json
import time
import uuid


def catalog(ctx, models, *, guest=False, usage=21):
    path = ctx.state.parent / ("guest-list.json" if guest else "owner-list.json")
    path.write_text(json.dumps({"data": models, "usage": usage}))


def install(ctx):
    """Use the ordinary fixture for turns and a controllable local status probe."""
    root = ctx.state.parent
    cli = root / "families-codex"
    cli.write_text("""#!/usr/bin/env python3
from pathlib import Path
import json
import os
import sys
import time

root = Path(__file__).parent
if sys.argv[1:] != ["app-server", "--listen", "stdio://"]:
    fixture = """ + repr(ctx.env["SF_CODEX"]) + """
    os.execv(fixture, [fixture, *sys.argv[1:]])

def receive(method):
    message = json.loads(input())
    assert message["method"] == method
    return message.get("id")

def reply(i, **result):
    print(json.dumps({"id":i, "result":result}), flush=True)

guest = Path(os.environ["CODEX_HOME"]).parent.parent.name == "profiles"
info = json.loads((root / ("guest-list.json" if guest else "owner-list.json")).read_text())
reply(receive("initialize"))
receive("initialized")
models = receive("model/list")
usage = receive("account/rateLimits/read")
if info["data"] is None:
    sys.exit(1)
if (root / "hold-probe").exists():
    (root / "in-probe").touch()
    while (root / "hold-probe").exists():
        time.sleep(0.02)
reply(models, data=info["data"], secret="discard-probe-data")
reply(usage, rateLimits={"limitId":"codex","primary":{"windowDurationMins":300,
    "resetsAt":int(time.time())+600,"usedPercent":info["usage"]}})
""")
    cli.chmod(0o700)
    ctx.env["SF_CODEX"] = str(cli)
    catalog(ctx, [])
    catalog(ctx, [], guest=True)


def listing(model, *efforts):
    return {"model": model, "supportedReasoningEfforts": [{"reasoningEffort": e} for e in efforts]}


def check(ctx, project, other):
    api, wait, guest = ctx.request, ctx.wait_for, ctx.USER
    pid, sid = project["id"], other["id"]
    path = "projects/" + pid
    presets, runs = path + "/presets", path + "/runs"

    def view(project=pid, remote=None):
        state = api("state?project=" + project, remote=remote)
        assert state["project_id"] == project
        return {"project": project, "user": state["user"], "presets": state["presets"]}

    def save(preset, project=pid, remote=None, status=200):
        api("projects/" + project + "/presets", {**preset, "preview": view(project, remote)},
            remote=remote, status=status)

    def saved(role="DEV", workload="big", project=pid, remote=None):
        return next(p for p in view(project, remote)["presets"]
                    if p["role"] == role and p["workload"] == workload)

    base = {"provider": "codex", "model": "gpt-6.9-astra", "effort": "high"}
    fallback = {"provider": "claude", "model": "opus", "effort": "high", "allow_unknown": True}
    primary = {"role": "DEV", "workload": "big", **base, "fallback": fallback, "follow_latest": True}
    alternate = {"role": "REV", "workload": "big", "provider": "claude", "model": "opus",
                 "effort": "medium", "fallback": {**base, "allow_unknown": False}, "follow_latest": True}
    static = {"role": "ADM", "workload": "big", **base, "fallback": None}
    for model in ["gpt-6.9-astra-preview", "gpt-7-astra-mini", "gpt-07-astra", "astra",
                  "gpt-0-astra", "other/gpt-7-astra", "sol-8", "gpt-8-opus", None]:
        save({**primary, "model": model}, status=400)
    save({**primary, "effort": None}, status=400)
    save({**alternate, "fallback": None}, status=400)
    save({**alternate, "fallback": {**base, "effort": None}}, status=400)
    api(presets, primary, status=409)
    assert view()["presets"] == []
    api(presets, {**primary, "follow_latest": False})
    original = view()
    save(primary)
    assert saved() == primary
    api(presets, {**primary, "preview": original}, status=409)
    api(presets, {"role": "DEV", "workload": "big"}, status=409)
    save(alternate)
    save(static)
    save(primary, remote=guest)
    save(static, project=sid)
    assert api("models")["family_refresh"] is None

    listed = [
        listing("gpt-6.10-astra", "high"), listing("gpt-6.9.9-astra", "high"),
        listing("gpt-7-astra", "low"), listing("gpt-8-astra"),
        listing("gpt-9-astra-preview", "high"), listing("other/gpt-9-astra", "high"),
        listing("gpt-10-luna", "high"), listing("gpt-11-astra", "max"),
        {**listing("gpt-12-astra", "high"), "hidden": True},
    ]
    catalog(ctx, listed)
    selection = {"workload": "big", "expected": base, "expected_fallback": fallback}
    ask = {"kind": "ask", "prompt": "require fresh", "selection": selection}
    first = wait(api(runs, ask), "complete")
    assert first["model"] == base["model"] and first["lead_policy"]["fallback"] == fallback
    assert saved() == primary and api("models")["family_refresh"] is None
    assert not api("models")["cache"]["data"]["models"]
    assert api("models")["cache"]["data"]["windows"][0]["used"] == 21
    before = view()
    busy = api(runs, {**ask, "prompt": "Long running"})
    ctx.await_input(busy)
    body = {**ask, "request_id": str(uuid.uuid4())}
    queued = api(runs, body)
    wait(queued, "queued")
    lead = {**base, "model": "pinned"}
    build = {"kind": "build", "prompt": "MIXED-CALL", "request_id": str(uuid.uuid4()),
             "selection": {"workload": "quick", **lead, "expected": lead},
             "mixed_helpers": [selection]}
    mixed = api(runs, build)
    wait(mixed, "queued")
    receipt = api("models/refresh", {})["family_refresh"]
    after = {**base, "model": "gpt-6.10-astra"}
    assert receipt["catalog_available"] and receipt["checked_at"] and receipt["following"] == 2, receipt
    assert receipt["held"] == 0 and receipt["changed"] == [
        {"project": pid, "name": project["name"], "role": role, "workload": "big", "slot": slot,
         "before": base["model"], "after": after["model"], "effort": "high"}
        for role, slot in [("DEV", "primary"), ("REV", "fallback")]
    ], receipt
    assert saved() == {**primary, **after}
    assert saved("REV") == {**alternate, "fallback": {**after, "allow_unknown": False}}
    assert saved("ADM") == static == saved("ADM", project=sid)
    assert saved(remote=guest) == primary
    assert api("models", remote=guest)["family_refresh"] is None
    assert api("models")["family_refresh"] == receipt
    assert "discard-probe" not in json.dumps(api("models"))
    assert api(runs, body) == queued and api(runs, build) == mixed
    api(runs, ask, status=409)
    api(runs, {**build, "request_id": str(uuid.uuid4())}, status=409)
    api(presets, {**primary, "preview": before}, status=409)
    active = ctx.await_input(busy)
    assert active["model"] == base["model"]
    api("runs/" + busy["id"] + "/cancel", {})
    old = wait(queued, "complete")
    assert old["model"] == base["model"] and old["lead_policy"]["primary"] == base
    helpers = wait(mixed, "verified")["mixed_helpers"]
    assert helpers["choices"] == [selection] and helpers["calls"][0]["model"] == base["model"], helpers
    continued = wait(ctx.cli("run", pid, "ask", "require resume", "--conversation",
                             first["conversation_id"]), "complete")
    assert continued["model"] == base["model"] and continued["context_stats"]["resumed"]
    assert continued["lead_policy"] == first["lead_policy"]
    assert api("models")["family_refresh"] == receipt
    updated = {**ask, "selection": {**selection, "expected": after}}
    switched = wait(api(runs, {**updated, "conversation_id": first["conversation_id"]}), "complete")
    assert switched["model"] == after["model"] and switched["context_stats"]["switched"]
    latest = wait(api(runs, updated), "complete")
    assert latest["model"] == after["model"] and latest["effort"] == "high"
    print("✓ Private opt-in, primary and alternate changes, live and queued leads, retry, helpers and chat resume", flush=True)

    # Reserve probes update windows only. Even a newer list cannot change
    # a lead until the operator explicitly refreshes.
    next_models = [listing("gpt-7-astra", "high"), listing("gpt-9-sol", "medium")]
    catalog(ctx, next_models, usage=90)
    reserved = wait(api(runs, updated), "complete")
    assert reserved["provider"] == "claude" and reserved["model"] == "opus"
    assert reserved["lead_policy"]["primary"] == after and reserved["route_reason"]
    assert saved()["model"] == after["model"] and ctx.cli("usage")["family_refresh"] == receipt
    seen = api("models")["cache"]
    catalog(ctx, [])
    blank = api("models/refresh", {})["family_refresh"]
    assert not blank["catalog_available"] and blank["following"] == 2 and not blank["changed"]
    cache = api("models")["cache"]
    assert cache["checked_at"] == seen["checked_at"] and cache["data"]["models"] == seen["data"]["models"]
    assert saved()["model"] == after["model"]
    catalog(ctx, None)
    api("models/refresh", {}, status=400)
    assert api("models")["family_refresh"] == blank and saved()["model"] == after["model"]
    catalog(ctx, [listing("gpt-6.10.0-astra", "high"), listing("gpt-6.8-astra", "high"),
                  listing("gpt-8-astra", "low"), listing("gpt-9-sol", "high")])
    assert not api("models/refresh", {})["family_refresh"]["changed"]
    assert saved()["model"] == after["model"]
    print("✓ 90% reserve, failed and partial probes, no downgrade or effort change", flush=True)

    # Pause the synthetic CLI after it has received the probe. Enrollment,
    # cancellation and even a return to the same route must win the race.
    def while_refreshing(edit, remote=None):
        hold, active = ctx.state.parent / "hold-probe", ctx.state.parent / "in-probe"
        active.unlink(missing_ok=True)
        hold.touch()
        with ThreadPoolExecutor(1) as pool:
            result = pool.submit(api, "models/refresh", {}, remote=remote)
            try:
                until = time.monotonic() + 2
                while not active.exists() and time.monotonic() < until:
                    time.sleep(.02)
                assert active.exists()
                api("models/refresh", {}, remote=remote, status=409)
                edit()
            finally:
                hold.unlink()
            return result.result()["family_refresh"]

    catalog(ctx, next_models)
    def edit():
        save({**saved(), "follow_latest": False})
        save({**saved("REV"), "follow_latest": False})
        save({**saved("REV"), "follow_latest": True})
        save({**static, "follow_latest": True}, project=sid)

    assert not while_refreshing(edit)["changed"]
    assert not saved().get("follow_latest") and saved()["model"] == after["model"]
    assert saved("REV")["fallback"]["model"] == after["model"]
    assert saved("ADM", project=sid)["model"] == base["model"]
    replace = saved("REV")
    del replace["follow_latest"]
    save({**replace, "model": "my-manual-fable"})
    assert saved("REV")["follow_latest"]
    fresh = ctx.cli("usage", "--refresh")["family_refresh"]
    assert fresh == api("models")["family_refresh"]
    assert {c["project"] for c in fresh["changed"]} == {sid, pid} and fresh["following"] == 2
    assert saved()["model"] == after["model"] and saved("ADM", project=sid)["model"] == "gpt-7-astra"
    assert saved("REV")["model"] == "my-manual-fable"
    assert saved("REV")["fallback"] == {**base, "model": "gpt-7-astra", "allow_unknown": False}
    save({**static, "model": "gpt-8-sol", "effort": "medium"}, project=sid)
    assert not saved("ADM", project=sid).get("follow_latest")
    save({"role": "REV", "workload": "big", "follow_latest": False})
    assert not api("models/refresh", {})["family_refresh"]["changed"]
    assert saved("ADM", project=sid)["model"] == "gpt-8-sol"
    print("✓ Catalog race, disable, reset, unrelated edit, personal CLI receipt across projects", flush=True)

    # A guest can see only their own model list and receipts, and only for
    # the grant under which the changes happened.
    guest_models = [listing("gpt-8-astra", "high")]
    catalog(ctx, guest_models, guest=True)
    def change_role():
        api(path + "/members", {"login": guest, "role": "admin"})

    assert not while_refreshing(change_role, guest)["changed"]
    assert saved(remote=guest) == primary
    guest_receipt = api("models/refresh", {}, remote=guest)["family_refresh"]
    assert guest_receipt["following"] == 1 and len(guest_receipt["changed"]) == 1
    assert saved(remote=guest)["model"] == "gpt-8-astra" and saved()["model"] == after["model"]
    assert "gpt-8-astra" not in json.dumps(ctx.cli("usage")["family_refresh"])

    def revoke():
        api(path + "/members", {"login": guest, "role": "remove"})
        api(path + "/members", {"login": guest, "role": "user"})
        assert not api("models", remote=guest)["family_refresh"]["changed"]
        invitation = api("state", remote=guest)["invitations"][0]
        api("invitations/" + invitation["id"], {"action": "join"}, remote=guest)
        assert not view(remote=guest)["presets"]
        assert not api("models", remote=guest)["family_refresh"]["changed"]

    revoke()
    save(primary, remote=guest)
    assert not while_refreshing(revoke, guest)["changed"]
    assert not view(remote=guest)["presets"]
    print("✓ Role change, revocation and re-invitation invalidate old grants, pending upgrades and project receipts", flush=True)

    # Distinct role, effort, family and workload. Both the older exact ID
    # and a higher but incompatible release remain available for manual use.
    for role, workload, family in (("PLN", "quick", "luna"), ("DEV", "medium", "sol")):
        save({**static, "role": role, "workload": workload, "model": f"gpt-5.8-{family}",
              "effort": "medium", "follow_latest": True})
    catalog(ctx, [listing("gpt-5.8.1-luna", "medium"), listing("gpt-6-luna", "high"),
                  listing("gpt-5.9-sol", "medium"), listing("gpt-6-astra", "medium")])
    assert len(api("models/refresh", {})["family_refresh"]["changed"]) == 2
    assert saved("PLN", "quick")["model"] == "gpt-5.8.1-luna"
    assert saved("DEV", "medium")["model"] == "gpt-5.9-sol"
    save({"role": "PLN", "workload": "quick"})
    save({"role": "DEV", "workload": "medium"})
    catalog(ctx, next_models)

    # Fill stays insert-only. It cannot enroll missing choices, discard
    # existing enrollment, or silently apply a stale preview.
    save(primary)
    preview = view()
    additions = [{**static, "role": role, "workload": workload}
                 for role in ("DEV", "REV", "ADM", "PLN")
                 for workload in ("question", "quick", "medium", "big")
                 if not any((p["role"], p["workload"]) == (role, workload) for p in preview["presets"])]
    fill = {"preview": preview, "additions": additions}
    api(presets + "/fill", {**fill, "additions": [{**additions[0], "follow_latest": True}, *additions[1:]]},
        status=400)
    api("models/refresh", {})
    api(presets + "/fill", fill, status=409)
    fill["preview"] = view()
    assert api(presets + "/fill", fill)["added"] == len(additions)
    assert api(presets + "/fill", fill)["added"] == 0
    assert len(view()["presets"]) == 16 and saved()["follow_latest"]
    assert len([p for p in view()["presets"] if p.get("follow_latest")]) == 1

    # Synthetic event authorization. Follow-only edits and refreshes leave
    # it in place. A deliberate reviewer change still invalidates it.
    ctx.sql(f"""INSERT INTO github_projects(project_id,revision,repository,ci,required)
        VALUES ('{pid}',1,'fixture/private','off','[]');
        INSERT INTO maintenance_projects(project_id,mode,event_action,event_pin,event_repository,
            event_installation,event_enabled) VALUES ('{pid}','track','sync','private',1,1,now())""")
    events = f"SELECT event_action,event_revision FROM maintenance_projects WHERE project_id='{pid}'"
    existing = ctx.sql(events)
    reviewer = saved("REV", "medium")
    save({**reviewer, "follow_latest": True})
    held = api("models/refresh", {})["family_refresh"]
    assert held["held"] == 1 and not held["changed"] and ctx.sql(events) == existing, held
    assert saved("REV", "medium")["model"] == base["model"]
    save({**reviewer, "follow_latest": False})
    assert ctx.sql(events) == existing
    save({**reviewer, "model": "other-reviewer"})
    assert ctx.sql(events).startswith("off|")
    print("✓ Insert-only fill, retry and stale previews, protected automatic maintenance", flush=True)
