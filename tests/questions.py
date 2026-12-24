"""Live decisions via the disposable Codex fixture, private host and PostgreSQL."""
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import time
import uuid

ASK = "Choose a report layout"
PROMPT = "How should the report open?"


def choice(index):
    return {"choices": [index], "text": ""}


def custom(text):
    return {"choices": [], "text": text}


def response(*answers):
    return {"id": str(uuid.uuid4()), **({"answers": list(answers)} if answers else {"skip": True})}


def path(batch):
    return f"runs/{batch['run_id']}/questions/{batch['id']}"


def check(h, project, fresh, root):
    api, wait, sql = h.request, h.wait_for, h.sql
    url = "projects/" + project["id"]
    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet"}

    def start(prompt=ASK, remote=None, **options):
        return api(url + "/runs", {"kind": "ask", "prompt": prompt, **options}, remote=remote)

    def usage(turn):
        return sql(f"""SELECT string_agg(step,',' ORDER BY recorded_at)
                      FROM model_usage WHERE run_id='{turn['id']}'""")

    def current(turn, remote=None):
        until = time.monotonic() + 15
        while time.monotonic() < until:
            item, = api("state?conversation=" + turn["conversation_id"], remote=remote)["runs"]
            if item["status"] not in ("queued", "running"):
                raise AssertionError(item)
            rows = api("questions", remote=remote)
            if rows:
                batch, = rows
                assert batch["run_id"] == turn["id"] and batch["conversation_id"] == turn["conversation_id"]
                assert batch["project_id"] == project["id"] and batch["provider"] == "codex"
                assert batch["status"] == "pending" and batch["fields"][0]["question"] == PROMPT
                assert batch["created_ms"] <= batch["server_ms"] < batch["expires_ms"]
                assert 0 < batch["expires_ms"] - batch["created_ms"] <= 600_000
                assert not any(t in batch for t in ("session_key", "request_key", "grant_id", "invocation", "exchange"))
                return batch
            time.sleep(.04)
        raise AssertionError(turn)

    assert not api("questions")
    turn = start(ASK + " and a date range. hold for steering")
    batch = current(turn)
    assert batch["kind"] == "ask" and not any(batch[key] for key in ("work_ref", "unit_ref", "feature_ref"))
    cid = turn["conversation_id"]
    assert not batch["answers"] and len(batch["fields"]) == 2 and not usage(turn)
    state = api("state?conversation=" + cid)
    assert state["conversations"][0]["live_question_id"] == batch["id"]
    item, = state["runs"]
    assert item["questions"][0]["id"] == batch["id"] and "question" not in item
    assert api("state?project=" + fresh["id"])["questions"] == 1
    assert api("status") == {"running": 1, "action_needed": 1}
    listed, = api("check-in")["questions"]
    assert listed["live_question_id"] == batch["id"] and listed["question"] == PROMPT
    assert listed["expires_ms"] == batch["expires_ms"] and not api("check-in")["active"]
    assert not api("check-in", remote=h.USER)["questions"] and not api("questions", remote=h.USER)
    api(f"runs/{turn['id']}/set-aside", {}, status=404)
    steer = f"runs/{turn['id']}/steer"
    api(steer, h.update("Hold this draft"), status=409)
    endpoint = path(batch)
    answer = response(choice(0), custom("Financial year 2025"))
    for data in (response(choice(0)), response(choice(2), choice(0)), response(choice(1), custom(" ")),
                 response(choice(-1), choice(0)), response(choice(0), custom("a\0b")),
                 response(choice(0), custom("水"*1366)), response({**choice(0), "text": "also"}, choice(0)),
                 response({"choices": [1, 1], "text": ""}, choice(0)), response([[1], ""], choice(0)),
                 {**answer, "skip": False}, {**answer, "id": str(uuid.UUID(int=0))},
                 {**answer, "grant": True}, response({**choice(0), "role": "ADM"}, choice(0))):
        api(endpoint, data, status=400)
    api(endpoint, answer, remote=h.USER, status=404)
    api(endpoint.replace(turn["id"], str(uuid.uuid4())), answer, status=404)
    api(endpoint.replace(batch["id"], str(uuid.uuid4())), answer, status=404)
    assert current(turn)["id"] == batch["id"]
    # Two tabs retry the same HTTP operation. A different payload cannot reuse it.
    with ThreadPoolExecutor(max_workers=2) as pool:
        for receipt in pool.map(lambda _: api(endpoint, answer), range(2)):
            assert receipt["id"] == batch["id"] and receipt["status"] in ("sent", "submitted")
    api(endpoint, response(), status=409)
    api(endpoint, {"id": answer["id"], "skip": True}, status=409)
    h.await_input(turn, lambda r: r["questions"][0]["status"] == "sent")
    assert not api("questions") and not api("check-in")["questions"]
    api(steer, h.update("Keep totals and finish now"))
    done = wait(turn, "complete")
    q, = done["questions"]
    assert q["status"] == "sent" and q["answers"] == answer["answers"]
    assert q["created_ms"] <= q["submitted_ms"] <= q["sent_ms"] and q["submitted_ms"] <= q["expires_ms"]
    assert done["inputs"][0]["status"] == "accepted" and usage(turn) == "lead"
    assert api(endpoint, answer) == {"id": q["id"], "status": "sent"}
    handoff = wait(start("repeat context", conversation_id=cid, selection=claude), "complete")
    assert handoff["context_stats"]["switched"] and handoff["context_stats"]["turns"] == 1
    history = handoff["answer"]
    assert all(history.count(s) == 1 for s in (PROMPT, "Summary first", "Financial year 2025"))
    assert "Full details" not in history and "Last week" not in history
    assert history.index("Financial year 2025") < history.index("Keep totals and finish now")
    print("✓ Private batch, answer bounds, exact retry, ordered steering and clean handoff", flush=True)

    for suffix, result, status in (("", "complete", "skipped"), (" and a date range for a moment, then ask again", "complete", "expired"),
                                   (" then withdraw", "complete", "interrupted"),
                                   (" then disconnect", "failed", "interrupted")):
        turn = start(ASK + suffix)
        batch = current(turn)
        if status == "skipped":
            skip = response()
            api(path(batch), skip)
        if status == "expired":
            # A missed question never blocks the next one.
            h.await_input(turn, lambda r: len(r["questions"]) == 2)
            api(path(current(turn)), response(choice(1), choice(0)))
        done = wait(turn, result)
        q, *later = done["questions"]
        assert q["status"] == status and q["answers"] is None
        api(path(q), response(*(choice(1) for f in q["fields"])), status=409)
        if status == "skipped":
            assert api(path(q), skip)["status"] == "skipped"
            history = wait(start("repeat context", conversation_id=turn["conversation_id"], selection=claude), "complete")
            assert PROMPT not in history["answer"]
        if status == "expired":
            # The agent decided it, so nothing waits in Check in.
            assert "question" not in done and not q["submitted_ms"]
            assert [q["status"] for q in later] == ["sent"]
            assert [f["question"] for f in q["fields"]] == [PROMPT, "Which period should it cover?"]
            assert not api("check-in")["questions"]
    # A provider can fail even after the host has returned no answer on
    # timeout. That is a failure like any other, without a fabricated reply.
    turn = start(ASK + " for a moment. hold for steering")
    current(turn)
    h.await_input(turn, lambda r: r["questions"][0]["status"] == "expired" and r["questions"][0]["sent_ms"])
    api(f"runs/{turn['id']}/steer", h.update("lose connection"))
    done = wait(turn, "failed")
    assert "question" not in done and not done["answer"] and not usage(turn)
    print("✓ Skip, a missed question then an answered one, withdrawal and lost provider", flush=True)

    for cancel in (True, False):
        turn = start()
        batch = current(turn)
        if cancel:
            api(f"runs/{turn['id']}/cancel", {})
        else:
            h.daemon.kill()
            h.daemon.wait(timeout=10)
            h.launch()
            # The turn goes on and asks again. The old call takes no answer.
            again = current(turn)
            assert again["id"] != batch["id"]
            api(path(batch), response(choice(0)), status=409)
            api(path(again), response(choice(1)))
        done = wait(turn, "cancelled" if cancel else "complete")
        assert [q["status"] for q in done["questions"]] == ["interrupted", *([] if cancel else ["sent"])]
        assert not api("questions") and "question" not in done
        if cancel:
            assert not usage(turn)
        api(path(batch), response(choice(0)), status=409)
    print("✓ Cancellation discards a pending question; a killed host asks it again", flush=True)

    (Path(api("connections/profile", {"login": h.USER})["home"])/"connected").touch()
    for role in ("admin", "remove"):
        turn = start(remote=h.USER)
        batch = current(turn, h.USER)
        assert not api("questions")
        api(path(batch), response(choice(0)), status=404)
        api(url + "/members", {"login": h.USER, "role": role})
        api(url + "/members", {"login": h.USER, "role": "user"})
        if role == "remove":
            invitation, = api("state", remote=h.USER)["invitations"]
            api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
        assert not api("questions", remote=h.USER)
        api(path(batch), response(choice(0)), remote=h.USER, status=404)
        for _ in range(100):
            row, = api("state?conversation=" + turn["conversation_id"], remote=h.USER)["runs"]
            if row["status"] != "running":
                break
            time.sleep(.05)
        assert row["status"] in ("cancelled", "failed") and row["questions"][0]["status"] == "interrupted"
    print("✓ Role replacement and removal with immediate rejoin invalidate the old grant", flush=True)

    api(url, {**project, "mode": "small"})
    for role in ("ADM", "PLN", "REV"):
        turn = start(role=role)
        batch = current(turn)
        assert batch["role"] == role
        api(path(batch), response(choice(0)))
        assert wait(turn, "complete")["questions"][0]["status"] == "sent"
    feature = api(url + "/features", {"title": "Invoice totals", "status": "next",
                                     "criteria": "Both lines count."})
    expected_feature = {key: feature[key] for key in ("id", "number", "title")}
    for multi in (False, True):
        if multi:  # Units in one run: a sprint from before the sprint branch.
            h.earlier_flow()
        options = {"kind": "sprint", "planner": claude, "max_units": 3} if multi else {"kind": "build"}
        turn = start(ASK + " QUESTION_SCOPE REV_REPAIR" + (" UNITS_CHAIN" if multi else ""),
                     selection=codex, reviewer=claude, feature_id=feature["id"], **options)
        first = current(turn)
        assert first["kind"] == options["kind"] and first["feature_ref"] == expected_feature
        assert first["work_ref"]["id"] == turn["id"] and first["work_ref"]["number"] > 0
        assert first["work_ref"]["title"].startswith(ASK)
        assert first["unit_ref"] == ({"number": 3, "title": "Restore accurate totals"} if multi else None)
        assert (first["unit"], first["stage"], first["round"]) == (3 if multi else None, "development", 1)
        assert usage(turn) == ("plan,unit2" if multi else "")
        original = response(custom("Keep headings compact"))
        api(path(first), original)
        repair = current(turn)
        assert repair["work_ref"] == first["work_ref"] and repair["feature_ref"] == expected_feature
        assert repair["unit_ref"] is None
        assert (repair["unit"], repair["stage"], repair["round"]) == (None, "repair", 2)
        assert usage(turn) == ("plan,unit2,unit3,unit1,review" if multi else "lead,review")
        api(path(first), response(choice(1)), status=409)
        api(path(repair), original, status=409)
        assert current(turn)["id"] == repair["id"]
        api(path(repair), response(custom("Preserve the footer")))
        done = wait(turn, "verified")
        assert [q["id"] for q in done["questions"]] == [first["id"], repair["id"]]
        assert all(q["status"] == "sent" for q in done["questions"])
        assert [r["check"] for r in done["delivery"]["rounds"]] == ["passed", "passed"]
        assert usage(turn) == ("plan,unit2,unit3,unit1,review,repair,recheck,conclusion" if multi
                               else "lead,review,repair,recheck")
        assert "test_add.py" in done["diff"] and "a - b" in (root/"calculator.py").read_text()
        if multi:
            h.earlier_flow(False)
    print("✓ ADM, PLN, REV, reviewed Build and dependent DEV units with scoped repair and recheck", flush=True)
