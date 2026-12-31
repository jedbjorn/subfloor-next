"""What approved work means for its Roadmap card, from integration.py --delivery-card.

A card ships with its whole spec: PLN, or REV where no PLN concludes, says what
is left of it. Where the app publishes the project's releases the next one ships
it (releases.py). In other projects a passed Live drive does, and without one
the person is asked once, in the chat and in Check in. Work that did not end
approved never ships and never asks. The model fixtures are in
fixture_delivery.py; the Live drive is one real HTTP request (drive.py)."""
import json
import os
from pathlib import Path
import subprocess
import time

import drive


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    request(url, {**project, "mode": "small"})
    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet", "effort": "high"}

    def scenario(script):
        target = next(e for e in request(url + "/environments")["environments"] if e["id"] == project["machine_id"])
        request(url + "/environments", {"action": "configure", "id": target["id"], "activate": True, "packs": [],
                                        "revision": target["settings_revision"], "verify": h.CHECK, "live_drive": script})

    def feature(title, status="in_progress"):
        return request(url + "/features", {"title": title, "status": status, "criteria": "Adds both inputs."})["id"]

    def card(key):
        return next(f for f in request(url + "/plan")["features"] if f["id"] == key)

    def move(key, status):
        item = card(key)
        request(url + "/features", {k: item[k] for k in ("id", "revision", "title", "summary", "criteria", "stream_id",
                                                        "blockers", "decisions")} | {"status": status})

    def sprint(key, prompt="Add totals", **extra):
        return request(runs, {"kind": "sprint", "prompt": prompt, "selection": codex, "reviewer": codex,
                              "planner": claude, "feature_id": key, **extra})

    def mini(key, prompt="Add totals", **extra):
        return request(runs, {"kind": "build", "prompt": prompt, "selection": codex, "reviewer": codex,
                              "repairs": 1, "feature_id": key, **extra})

    def current(run):
        return next(r for r in request("state?conversation=" + run["conversation_id"])["runs"] if r["id"] == run["id"])

    def asked():
        return {c["run_id"]: c for c in request("check-in").get("cards", [])}

    def answer(run, choice, **extra):
        return request(f"runs/{run['id']}/card", {"choice": choice}, **extra)

    def restart():
        h.stop()
        h.launch()

    def report(run):
        return request(f"runs/{run['id']}/report", raw=True)[1].decode()

    quiet = request("state")["questions"]
    scenario(drive.HTTP)

    # ---- Live drive passed: the server ships it, like any other card change
    key = feature("Driven sprint")
    before = card(key)
    run = wait(sprint(key, live_drive=True), "verified", timeout=120)
    assert run["delivery"]["stage"] == "concluded" and run["delivery"]["rounds"][-1]["drive"]["passed"]
    after = card(key)
    assert after["status"] == "shipped" and after["revision"] == before["revision"] + 1, after
    assert after["changed_by"].endswith(" via PLN") and not after["delivered"], after
    assert run["card"]["state"] == "shipped" and run["card"]["feature"]["id"] == key, run["card"]
    moved, = run["records"]
    assert (moved["kind"], moved["action"], moved["detail"], moved["role"]) == (
        "feature", "moved", "from in_progress to shipped", "PLN"), moved
    assert not asked() and request("state")["questions"] == quiet
    assert "Card shipped" in report(run)
    answer(run, "keep", status=409)
    shipped = run
    print("✓ A sprint whose Live drive passed shipped its card by itself, credited and receipted", flush=True)

    # ---- No Live drive: one question, kept over a restart, answered once
    key = feature("Asked once", "next")
    run = wait(sprint(key), "verified", timeout=120)
    assert run["card"]["state"] == "asked" and card(key)["status"] == "next", run["card"]
    assert card(key)["delivered"] == {} and not run.get("records")
    item, = asked().values()
    assert item["run_id"] == run["id"] and item["card"]["feature"]["title"] == "Asked once", item
    assert request("state")["questions"] == quiet + 1
    record = report(run)
    assert "Card built, not shipped yet" in record
    assert "cards" not in request("check-in", remote=h.USER)
    answer(run, "ship", remote=h.USER, status=409)
    answer(run, "maybe", status=400)
    restart()
    assert list(asked()) == [run["id"]] and sql("SELECT count(*) FROM delivery_cards WHERE state='asked'") == "1"
    answer(run, "ship")
    assert card(key)["status"] == "shipped" and current(run)["card"]["state"] == "shipped" and not asked()
    assert "via" not in card(key)["changed_by"], card(key)["changed_by"]
    answer(run, "keep", status=409)
    assert report(run) == record, "the report is a record of its day"
    restart()
    assert not asked() and request("state")["questions"] == quiet
    print("✓ Without a Live drive the person was asked once, over a restart, and Ship moved the card", flush=True)

    # ---- Keep: open, visibly awaiting verification, never asked again
    key = feature("Kept open")
    run = wait(sprint(key), "verified", timeout=120)
    answer(run, "keep")
    assert card(key)["status"] == "in_progress" and card(key)["delivered"] == {} and not asked()
    assert current(run)["card"]["state"] == "kept"
    restart()
    time.sleep(1)
    assert not asked() and card(key)["delivered"] == {} and current(run)["card"]["state"] == "kept"
    # More work on it does not ask again.
    kept = wait(mini(key), "verified", timeout=120)
    assert kept["card"]["state"] == "kept" and not asked() and card(key)["status"] == "in_progress"
    print("✓ Keep left the card open and awaiting verification, also after a restart and more work on it", flush=True)

    # ---- PLN says part is left: open, and it says what, driven or not
    for driven in (True, False):
        key = feature("Part is left")
        run = wait(sprint(key, "Add totals PLN_LEFT", live_drive=driven), "verified", timeout=120)
        assert run["delivery"]["conclusion"]["left"] == "Subtraction, and a guide for both.", run["delivery"]["conclusion"]
        assert run["card"] == {"state": "left", "left": "Subtraction, and a guide for both.",
                               "feature": run["card"]["feature"]}, run["card"]
        assert card(key)["status"] == "in_progress" and not asked()
        assert card(key)["delivered"] == {"left": "Subtraction, and a guide for both."}
        assert "Left: Subtraction, and a guide for both." in report(run)
    partial = run
    # Finished by hand: nothing is left to say, also when it is opened again.
    move(key, "shipped")
    move(key, "in_progress")
    assert not card(key)["delivered"] and "card" not in current(run)
    print("✓ Where PLN said part of the card is left it stayed open and said what", flush=True)

    # ---- A mini-sprint planned with PLN: PLN judges the card, and the same rules apply
    key = feature("Planned mini")
    run = wait(mini(key, planner=claude, live_drive=True), "verified", timeout=120)
    assert run["delivery"]["stage"] == "concluded" and not run["delivery"]["conclusion"].get("left"), run["delivery"]
    assert run["card"]["state"] == "shipped" and card(key)["status"] == "shipped"
    assert run["records"][0]["role"] == "PLN" and card(key)["changed_by"].endswith(" via PLN")
    for driven in (True, False):
        key = feature("Planned mini, part left")
        run = wait(mini(key, "Add totals PLN_LEFT", planner=claude, live_drive=driven), "verified", timeout=120)
        assert run["card"]["state"] == "left" and run["card"]["left"] == "Subtraction, and a guide for both.", run["card"]
        assert card(key)["status"] == "in_progress" and not asked()
        assert card(key)["delivered"] == {"left": "Subtraction, and a guide for both."}
    key = feature("Planned mini, no drive")
    run = wait(mini(key, planner=claude), "verified", timeout=120)
    assert run["card"]["state"] == "asked" and list(asked()) == [run["id"]]
    answer(run, "keep")
    print("✓ PLN concludes a mini-sprint for its card: shipped after a Live drive, asked without, open where part is left", flush=True)

    # ---- A reviewed Build without PLN: REV's approval stands for the whole
    key = feature("Driven mini")
    run = wait(mini(key, live_drive=True), "verified", timeout=120)
    assert card(key)["status"] == "shipped" and run["card"]["state"] == "shipped"
    assert run["records"][0]["role"] == "REV" and card(key)["changed_by"].endswith(" via REV")
    key = feature("Plain mini")
    mini_run = wait(mini(key), "verified", timeout=120)
    assert mini_run["card"]["state"] == "asked" and list(asked()) == [mini_run["id"]]
    print("✓ A reviewed Build ships with a passed Live drive and asks without one", flush=True)

    # ---- One spec over several builds: each says what is left, and only the whole counts
    waiting = set(asked())
    key = feature("In parts")
    part = wait(mini(key, "Add totals REV_LEFT"), "verified", timeout=120)
    assert part["card"]["state"] == "left" and card(key)["delivered"] == {"left": "Subtraction."}, part["card"]
    # A quick fix that says nothing of the card changes nothing on it.
    quiet_run = wait(mini(key, "Add totals REV_MUTE", live_drive=True), "verified", timeout=120)
    assert "card" not in quiet_run and card(key)["delivered"] == {"left": "Subtraction."}
    assert card(key)["status"] == "in_progress" and set(asked()) == waiting
    whole = wait(mini(key, "Add totals REV_EARLIER", planner=claude), "verified", timeout=120)
    assert whole["card"]["state"] == "asked" and set(asked()) == waiting | {whole["id"]}
    move(key, "next")
    assert set(asked()) == waiting and not card(key)["delivered"], "moved by hand: that is the answer"
    print("✓ A card built in parts stays open and says what is left; only the whole spec asks, once", flush=True)

    # ---- Where the app publishes releases, no build asks: the next release ships it
    sql(f"INSERT INTO releases(project_id,login,version,notes,prerelease,repository,status,step) "
        f"VALUES('{pid}','local','1.0.0','',false,'example/calculator','published','done')")
    key = feature("Waits for a release")
    built = wait(mini(key, live_drive=True), "verified", timeout=120)
    assert built["card"]["state"] == "built" and card(key)["delivered"] == {"built": True}, built["card"]
    assert card(key)["status"] == "in_progress" and set(asked()) == waiting
    # What keeps it out of that release is said instead, and clears by itself.
    sql(f"""INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,pushed_tree,draft,opened_by)
            VALUES('{pid}','{built['id']}','example/calculator',8,'sf/waits',repeat('a',40),repeat('b',40),repeat('c',40),false,'local')""")
    waits = {"text": "Waits for PR #8, not merged yet", "url": "https://github.com/example/calculator/pull/8",
             "run_id": built["id"], "conversation_id": built["conversation_id"]}
    assert card(key)["delivered"] == {"built": True, "waits": waits} and current(built)["card"]["waits"] == waits
    if not os.environ.get("SF_SCREENSHOTS"):
        sql("UPDATE pull_requests SET state='merged' WHERE number=8")
        assert card(key)["delivered"] == {"built": True} and "waits" not in current(built)["card"]
        move(key, "near_term")
        assert not card(key)["delivered"] and "card" not in current(built)
    sql("DELETE FROM releases")
    print("✓ In a project with releases a whole card waits for the next one and nobody is asked", flush=True)

    # ---- An open pull request is said beside it, and gates nothing
    sql(f"""INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,pushed_tree,draft,opened_by)
            VALUES('{pid}','{mini_run['id']}','example/calculator',7,'sf/plain-mini',repeat('a',40),repeat('b',40),repeat('c',40),false,'local')""")
    pull = {"number": 7, "url": "https://github.com/example/calculator/pull/7"}
    assert asked()[mini_run["id"]]["card"]["pull_request"] == pull
    # Closed on the Roadmap first: that is the answer, and it is not asked again.
    if not os.environ.get("SF_SCREENSHOTS"):
        key = mini_run["feature_id"]
        move(key, "shipped")
        assert not asked()
        answer(mini_run, "keep", status=409)
        move(key, "in_progress")
        assert not asked() and not card(key)["delivered"]
    print("✓ An open pull request shows beside the result, and a card closed by hand settles the question", flush=True)

    # ---- YOLO never stops for it: the question comes after the end
    key = feature("YOLO work")
    run = sprint(key, "Add the invoice amounts YOLO_ASK YOLO_CHECK_HOLD", yolo=True)
    holds = [Path(h.env[v]) / "holds" for v in ("CODEX_HOME", "CLAUDE_CONFIG_DIR")]
    deadline = time.monotonic() + 120
    while not any((d / "yolo-check.started").exists() for d in holds):
        assert time.monotonic() < deadline, "the liberty check never started"
        time.sleep(.1)
    assert run["id"] not in asked() and "card" not in current(run)
    # Cut off close to its end: it still asks once, when it is over.
    restart()
    for d in holds:
        d.mkdir(exist_ok=True)
        (d / "yolo-check").touch()
    run = wait(run, "verified", timeout=120)
    assert run["card"]["state"] == "asked" and run["id"] in asked() and not run.get("question")
    assert sql(f"SELECT count(*) FROM delivery_cards WHERE run_id='{run['id']}'") == "1"
    # A newer delivery of the same card speaks for it.
    newer = wait(mini(key), "verified", timeout=120)
    assert newer["id"] in asked() and run["id"] not in asked()
    answer(run, "ship", status=409)
    # A third one ships the card: that answers every question before it.
    last = wait(mini(key, live_drive=True), "verified", timeout=120)
    assert last["card"]["state"] == "shipped" and newer["id"] not in asked()
    assert sql(f"SELECT count(*) FROM delivery_cards WHERE feature_id='{key}' AND state='settled'") == "2"
    print("✓ YOLO work asked only after its end, and a newer delivery took over the question", flush=True)

    # ---- What did not end approved neither ships nor asks
    waiting = set(asked())
    for prompt, status, live in (("Add totals REV_STALL", "blocked", False), ("Add totals REV_FAIL", "failed", True)):
        key = feature("Not approved")
        run = wait(mini(key, prompt, live_drive=live), status, timeout=120)
        assert "card" not in run and card(key)["status"] == "in_progress" and not card(key)["delivered"]
    scenario("echo The page is broken\nexit 1")
    key = feature("Failed drive")
    h.ask_after(pid, 1)
    run = mini(key, live_drive=True)
    deadline = time.monotonic() + 120
    while current(run)["status"] in ("queued", "running"):
        assert time.monotonic() < deadline, current(run)
        time.sleep(.2)
    run = current(run)
    assert run["status"] != "verified" and not run["delivery"]["rounds"][-1]["drive"]["passed"], run["status"]
    assert "card" not in run and card(key)["status"] == "in_progress"
    key = feature("Cancelled")
    run = sprint(key, "Add totals PLN_WAIT")
    time.sleep(1)
    request(f"runs/{run['id']}/cancel", {})
    run = wait(run, "cancelled")
    assert "card" not in run and card(key)["status"] == "in_progress"
    # Work without a card, and a card that is closed already, ask nothing.
    assert "card" not in wait(mini(None), "verified", timeout=120)
    key = feature("Closed meanwhile")
    run = sprint(key, "Add totals REV_SLOW")
    move(key, "shipped")
    assert "card" not in wait(run, "verified", timeout=120)
    assert set(asked()) == waiting, asked()
    print("✓ Work that stalled, failed, broke its Live drive or was cancelled never shipped or asked, nor did work without an open card", flush=True)

    if os.environ.get("SF_SCREENSHOTS"):
        names = {"shipped": shipped, "asked": mini_run, "kept": kept, "left": partial, "built": built}
        key = feature("Part is left")
        names["left"] = wait(sprint(key, "Add totals PLN_LEFT"), "verified", timeout=120)
        subprocess.run(["node", "tests/delivery_card.mjs", str(h.port), pid, json.dumps(
            {k: {"run": r["id"], "chat": r["conversation_id"], "feature": r["feature_id"]} for k, r in names.items()})], check=True)
