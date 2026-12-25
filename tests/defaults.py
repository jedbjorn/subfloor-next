"""Personal delivery choices, stale draft protection and exact private receipts."""
from concurrent.futures import ThreadPoolExecutor
import subprocess
import uuid
import drive


DIRECT = dict(review=False, repairs=0, live_drive=False, max_units=1, helpers=[])
QUALITY = dict(DIRECT, review=True, repairs=1)
DRIVE = dict(QUALITY, live_drive=True)
SPRINT = dict(DRIVE, max_units=3, repairs=1)


def key():
    return str(uuid.uuid4())


def route(workload, model=None, provider="codex", fallback=None):
    return dict(workload=workload, expected=dict(provider=provider, model=model, effort=None),
                expected_fallback=fallback)


def exercise(h, project, fresh):
    api, sql, wait, cli = h.request, h.sql, h.wait_for, h.cli
    pid = project["id"]
    path = "projects/" + pid
    runs, save = path + "/runs", path + "/delivery-defaults"

    def state(remote=None):
        return api("state?project=" + pid, remote=remote)

    def preferences(remote=None):
        return state(remote)["delivery_defaults"]

    def chosen(prefs):
        """The parts the project set itself. The rest follows the global or suggested value."""
        return {part: prefs[part] for part, source in prefs["sources"].items() if source == "project"}

    def edit(before, user=h.OWNER, **values):
        return dict(project=pid, user=user, expected=before, defaults={**chosen(before), **values})

    def model(role, choice):
        api(path + "/presets", dict(role=role, workload=choice["workload"], **choice["expected"],
                                      fallback=choice["expected_fallback"]))
        return choice

    def configure(check=h.CHECK, drive=""):
        env = path + "/environments"
        target = next(e for e in api(env)["environments"] if e["id"] == project["machine_id"])
        api(env, dict(action="configure", id=target["id"], revision=target["settings_revision"],
                      verify=check, live_drive=drive, activate=True, packs=[]))

    def reject_cli(*args):
        process = subprocess.run(["scripts/subfloor", "cli", *args], env=h.env, capture_output=True, timeout=10)
        assert process.returncode and not process.stdout
        return process.stderr

    def preview(slot, remote=None, **extra):
        data = state(remote)
        prefs = data["delivery_defaults"]
        return dict(project=pid, user=data["user"], grant=prefs["grant"],
                    expected=prefs[slot] if slot else None, **extra)

    def revisions():
        current = next(p for p in state()["projects"] if p["id"] == pid)
        return dict(expected_environment_revision=current["environment_revision"],
                    expected_plan_revision=current["plan_revision"])

    def steps(turn):
        return sql(f"SELECT string_agg(step,',' ORDER BY recorded_at) FROM model_usage WHERE run_id='{turn['id']}'")

    # Project access and identity are checked again at both save and launch.
    initial = preferences()
    assert initial == dict(grant=initial["grant"], quick=DIRECT, medium=DIRECT, big=DIRECT, sprint=None, review_rounds=5,
                           sources=dict.fromkeys(("quick", "medium", "big", "sprint", "review_rounds"), "suggested"))
    other = api("state?project=" + fresh["id"])["delivery_defaults"]
    guest = preferences(h.USER)
    assert len({guest["grant"], initial["grant"], other["grant"]}) == 3
    settings = edit(initial, quick=DRIVE, medium=QUALITY, sprint=SPRINT)
    api(save, settings, remote=h.USER, status=409)
    api(save, edit(other, medium=QUALITY), status=409)
    api("projects/" + fresh["id"] + "/delivery-defaults", settings, remote=h.USER, status=404)
    api(save, {**settings, "project": fresh["id"]}, status=409)
    for invalid in [dict(DIRECT, repairs=1), dict(DIRECT, live_drive=True),
                    dict(QUALITY, repairs=3),
                    dict(QUALITY, max_units=2), dict(QUALITY, helpers=["question"]), dict(DIRECT, helpers=["medium"])]:
        api(save, edit(initial, quick=invalid), status=400)
    for invalid in [DIRECT, dict(SPRINT, max_units=0), dict(SPRINT, max_units=11),
                    dict(SPRINT, helpers=["big"])]:
        api(save, edit(initial, sprint=invalid), status=400)
    api(save, edit(initial, quick=dict(QUALITY, extra=True)), raw=True, status=422)
    api(save, settings, remote=h.OWNER)
    api(save, settings)
    api(save, edit(initial, big=QUALITY), status=409)
    assert chosen(preferences()) == settings["defaults"] and preferences(h.USER) == guest
    assert api("state?project=" + fresh["id"])["delivery_defaults"] == other
    api(save, edit(guest, h.USER, big=QUALITY), remote=h.USER)
    old = preview("big", remote=h.USER)
    api(path + "/members", dict(role="remove", login=h.USER))
    api("state", remote=h.USER, status=403)
    api(path + "/members", dict(role="user", login=h.USER))
    invitation = state(h.USER)["invitations"][0]
    assert state(h.USER)["delivery_defaults"] is None
    api("invitations/" + invitation["id"], dict(action="join"), remote=h.USER)
    assert preferences(h.USER)["big"] == DIRECT and preferences(h.USER)["grant"] != old["grant"]
    api(save, edit(guest, h.USER, big=QUALITY), remote=h.USER, status=409)
    api(runs, dict(kind="build", role="DEV", selection=route("big"), reviewer=route("big"), repairs=1,
                   request_id=key(), launch=old, prompt="Revoked", **revisions()), remote=h.USER, status=409)
    print("✓ Private defaults, cross-client save, stale edits, budgets and revocation", flush=True)

    quick = model("DEV", route("quick", "old-dev"))
    inspect = model("REV", route("quick", "inspector", "claude"))

    def build(**extra):
        body = dict(kind="build", role="DEV", prompt="Fix the calculation. REV_REPAIR",
                    request_id=key(), selection=quick, reviewer=inspect, repairs=1, live_drive=True,
                    launch=preview("quick"), **revisions())
        return {**body, **extra}

    draft = build()
    for change in (dict(user=h.USER), dict(project=fresh["id"]),
                   dict(grant=other["grant"]), dict(expected=DIRECT)):
        api(runs, {**draft, "launch": {**draft["launch"], **change}}, status=409)
    api(runs, {**draft, "kind": "ask"}, status=409)
    for change in (dict(role="PLN"), dict(request_id=None), dict(wake_on_jobs=True),
                   dict(selection={"workload": "quick"}), dict(reviewer={"workload": "quick"}),
                   dict(expected_environment_revision=None), dict(repairs=2), dict(live_drive=False),
                   dict(reviewer=None, repairs=None, live_drive=False)):
        api(runs, {**draft, **change}, status=400)
    cli_request = dict(kind="build", role="DEV", selection={"workload": "quick"}, prompt="Ready",
                       launch={"use_current": True}, request_id=key())
    for remote in (h.USER, h.OWNER):
        api(runs, cli_request, remote=remote, status=403)
    for change in (dict(kind="ask"), dict(kind="sprint"), dict(wake_on_jobs=True),
                   dict(selection={"workload": "question"}), dict(launch={"use_current": False})):
        api(runs, {**cli_request, **change}, status=400)
    assert "Live drive" in api(runs, draft, status=400)["error"]
    configure(check="")
    assert "check" in api(runs, build(), status=400)["error"]
    assert b"check" in reject_cli("build", pid, "Fix it")
    configure(drive=drive.HTTP + """grep -F 'Calculator / Repaired' "$TMPDIR/page"\n""")
    api(runs, draft, status=409)
    api(runs, build(reviewer=route("quick")), status=409)
    assert sql("SELECT count(*) FROM run_requests") == sql("SELECT count(*) FROM runs") == "0"
    print("✓ No work on hidden changes, stale provider, incompatible intent or missing check and drive", flush=True)

    # Repeated network requests must not resolve a new route after queueing.
    draft = build(prompt="Include a regression test that makes the live result show Repaired. DRIVE_FIX")
    with ThreadPoolExecutor(4) as pool:
        copies = list(pool.map(lambda _: api(runs, draft), range(4)))
    saved = copies[0]
    assert copies == [saved] * 4
    newer = model("DEV", route("quick", "new-dev"))
    api(save, edit(preferences(), quick=DIRECT))
    assert api(runs, draft) == saved
    api(runs, {**draft, "request_id": key()}, status=409)
    api(runs, {**draft, "live_drive": False}, status=409)
    result = wait(saved, "verified")
    plan = result["delivery"]
    assert result["model"] == "old-dev" and plan["reviewer"] == inspect["expected"] and plan["planner"] is None
    assert [r["verdict"] for r in plan["rounds"]] == ["changes_requested", "approved"]
    before, after = plan["rounds"]
    assert before["check"] == after["check"] == "passed" and before["tree"] != after["tree"]
    assert not before["drive"]["passed"] and "Calculator / Original" in before["drive"]["log"]
    assert after["drive"]["passed"] and "Calculator / Repaired" in after["drive"]["log"]
    assert all("Private loopback" in r["drive"]["log"] for r in plan["rounds"])
    assert steps(result) == "lead,review,repair,recheck"
    assert any(r["id"] == saved["id"] for r in state()["mini_sprints"])
    # The same Live drive without automatic repair: it reports and stops there.
    only = wait(api(runs, build(prompt="Show Repaired in the live result. DRIVE_FIX", selection=newer, repairs=0,
                                launch=preview("quick", override=True))), "blocked")
    assert not only["delivery"]["rounds"][0]["drive"]["passed"] and only["delivery"]["repairs"] == 0
    assert steps(only) == "lead,review", steps(only)
    configure(drive="echo Verified behavior")
    # The original chat can keep its lead across a default change. A new
    # workload, provider or intentionally direct exception stays local.
    api(save, edit(preferences(), quick=DRIVE))
    api(runs, build(), status=409)
    one = build(prompt="Use the same inputs", conversation_id=saved["conversation_id"],
                selection={**quick, "continue_from": saved["id"]}, reviewer=None, repairs=None,
                live_drive=False, launch=preview("quick", from_run=saved["id"], override=True))
    direct = wait(api(runs, one), "verified")
    assert direct["model"] == "old-dev" and direct["delivery"] is None and steps(direct) == "lead"
    api(runs, {**one, "request_id": key(), "selection": newer}, status=409)
    assert chosen(preferences()) == settings["defaults"]
    ask = dict(kind="ask", role="DEV", request_id=key(), launch=preview(None), prompt="How?", selection=newer)
    readonly = wait(api(runs, ask), "complete")
    assert readonly["kind"] == "ask" and readonly["delivery"] is None and not readonly["worktree"]
    legacy = wait(cli("run", pid, "build", "Explicit direct", "--workload", "quick"), "verified")
    assert legacy["delivery"] is None and legacy["model"] == "new-dev"
    print("✓ One Quality mini-sprint, failed HTTP drive, automatic repair, passing re-drive, explicit Direct and Ask", flush=True)

    # Authorize slots, then bind each actual helper and possible reserve
    # provider once per assignment. A stale browser cannot spend the change.
    helper = model("DEV", route("medium", "advice", "claude"))
    api(save, edit(preferences(), quick=dict(DRIVE, helpers=["medium", "medium"])), status=400)
    mixed = dict(DRIVE, helpers=["medium"])
    api(save, edit(preferences(), quick=mixed))
    seen = build(selection=newer, mixed_helpers=[helper], prompt="MIXED-CALL")
    api(runs, {**seen, "mixed_helpers": None}, status=400)
    first = wait(api(runs, seen), "verified")
    assert first["mixed_helpers"]["choices"] == [helper]
    assert [c["provider"] for c in first["mixed_helpers"]["calls"]] == ["claude"]
    alternate = dict(helper["expected"], allow_unknown=False)
    current = model("DEV", route("medium", "advice-two", fallback=alternate))
    api(runs, {**seen, "request_id": key()}, status=409)
    cli_args = ["build", pid, "MIXED-CALL", "--workload", "quick", "--request-id", key()]
    turn = cli(*cli_args)
    assert api(runs, seen) == {k: first[k] for k in ("id", "conversation_id")}
    # A lead with a fallback can have helpers too.
    guarded = model("DEV", route("quick", "new-dev", fallback=alternate))
    backed = wait(api(runs, build(selection=guarded, mixed_helpers=[current], prompt="MIXED-CALL")), "verified")
    assert len(backed["mixed_helpers"]["calls"]) == 1 and backed["lead_policy"]["fallback"] == alternate, backed
    auto = wait(turn, "verified")
    assert auto["mixed_helpers"]["choices"] == [current]
    assert [c["model"] for c in auto["mixed_helpers"]["calls"]] == ["advice-two"]
    assert auto["delivery"]["rounds"][0]["drive"]["passed"]
    assert steps(auto) == "lead,review"
    pin = cli("build", pid, "MIXED-CALL", "--workload", "quick", "--provider", "codex", "--model", "pinned")
    pinned = wait(pin, "verified")
    assert pinned["model_override"] and pinned["model"] == "pinned" and pinned["lead_policy"] is None
    assert pinned["mixed_helpers"]["choices"] == [current]
    assert preferences()["quick"] == mixed
    # Another workload remains independent. No personal grant is inherited
    # by legacy launches, even on the same thread.
    explicit = wait(cli("run", pid, "build", "Explicit", "--conversation", pin["conversation_id"]), "verified")
    assert "mixed_helpers" not in explicit and explicit["delivery"] is None
    medium = wait(cli("build", pid, "One medium change"), "verified")
    assert medium["workload"] == medium["delivery"]["workload"] == "medium"
    assert medium["delivery"]["repairs"] == 1 and not medium["delivery"]["live_drive"]
    assert medium["lead_policy"]["fallback"] == alternate and "mixed_helpers" not in medium
    api(save, edit(preferences(), quick=DIRECT))
    assert cli(*cli_args) == turn
    model("DEV", route("medium"))
    api(save, edit(preferences(), quick=mixed), status=400)
    print("✓ Saved helper slots, fresh provider and fallback, pinned exception and private CLI retries", flush=True)

    # A full Team sprint still uses the saved feature, fresh role sessions
    # and normal bounds, even when its source chat has a manual lead.
    api(path, {**project, "mode": "small"})
    configure(drive="echo Verified behavior")
    feature = api(path + "/features", dict(title="UNITS_CHAIN", criteria="Verify the total.", status="next"))["id"]

    def reopen():
        # What was seen working shipped the card. More work on it needs it open again.
        item = next(f for f in api(path + "/plan")["features"] if f["id"] == feature)
        assert item["status"] == "shipped"
        api(path + "/features", {k: item[k] for k in ("id", "revision", "title", "summary", "criteria", "stream_id",
                                                     "blockers", "decisions")} | {"status": "next"})

    big = route("big")
    pln = model("PLN", route("big", "planner"))
    exception = route("big", "alternate-planner", "claude")
    custom = {**exception, **exception["expected"]}
    source = wait(api(runs, dict(kind="ask", role="PLN", selection=custom, prompt="Plan the feature.")), "complete")
    shortcut = dict(kind="sprint", role="DEV", request_id=key(), launch=preview("sprint"),
                    sprint_go=dict(number=1, user=h.OWNER,
                                   from_run=source["id"]),
                    feature_id=feature, prompt="", selection=big, reviewer=big, planner=custom,
                    max_units=3, repairs=1, live_drive=True, **revisions())
    for change in (dict(planner=None),
                   dict(planner={**custom, "continue_from": source["id"]}), dict(reviewer=None),
                   dict(max_units=1), dict(live_drive=False), dict(wake_on_jobs=True)):
        api(runs, {**shortcut, **change}, status=400)
    api(runs, {**shortcut, "reviewer": route("big", "stale")}, status=409)
    # Two units one after the other, each reviewed, then the whole.
    sprint = wait(api(runs, shortcut), "verified", timeout=90)
    delivery = sprint["delivery"]
    assert delivery["planner"] == custom["expected"] and delivery["reviewer"] == big["expected"]
    assert delivery["stage"] == "concluded" and delivery["max_units"] == 3 and delivery["repairs"] == 1
    assert delivery["rounds"][0]["drive"]["passed"] and steps(sprint) == "plan,unit2,review,verification,conclusion"
    assert sprint["conversation_id"] != source["conversation_id"]
    assert len(api("state?conversation=" + source["conversation_id"])["runs"]) == 1
    reopen()
    args = ["sprint", pid, "1", "--request-id", key()]
    launch = cli(*args)
    automatic = wait(launch, "verified", timeout=90)["delivery"]
    assert automatic["planner"] == pln["expected"] and automatic["rounds"][0]["drive"]["passed"]
    assert automatic["max_units"] == 3 and automatic["repairs"] == 1 and automatic["stage"] == "concluded"
    reopen()
    opt_out = wait(cli("sprint", pid, "1", "--no-live-drive"), "verified", timeout=90)["delivery"]
    assert opt_out["max_units"] == 3 and not opt_out["live_drive"]
    reopen()
    assert preferences()["sprint"] == SPRINT
    api(save, edit(preferences(), sprint=dict(SPRINT, live_drive=False, repairs=0)))
    added = wait(cli("sprint", pid, "1", "--live-drive"), "verified", timeout=90)["delivery"]
    assert added["repairs"] == 0 and added["rounds"][0]["drive"]["passed"]
    assert preferences()["sprint"]["repairs"] == 0
    reject_cli("sprint", pid, "/sprint #1 without live drive", "--live-drive")
    api(save, edit(preferences(), sprint=None))
    reopen()
    api(runs, {**shortcut, **revisions(), "request_id": key()}, status=409)
    assert cli(*args) == launch
    assert api(runs, shortcut)["id"] == sprint["id"]
    print("✓ Full sprint, one-off PLN, three actual DEV units, CLI drive opt-out and immutable receipts", flush=True)
