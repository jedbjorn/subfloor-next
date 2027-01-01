"""REV keeps the last word. Jev only gets screened evidence."""
import json
import threading
from pathlib import Path


def exercise(h, project, fake, key, submit):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    api(url, {**project, "mode": "small"})
    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet", "effort": "high"}

    def build(prompt, status="verified"):
        fake.seen.clear()
        run = api(url + "/runs", {"kind": "build", "selection": codex, "reviewer": claude, "prompt": prompt})
        # A full machine makes every step slow, so wait on the steps.
        return h.wait_for(run, status, limit=120)

    no_pointer = 'NO_POINTER WRITE {"more.py":"# More sums."}'
    api("server/decisions", {"jev": True})
    earlier = build(no_pointer)["id"]
    assert not fake.seen
    sql(f"""INSERT INTO run_inputs(id,run_id,body,status,passed_on,unspoken) VALUES
        (gen_random_uuid(),'{earlier}',repeat('old steer ',6000),'accepted',false,false),
        (gen_random_uuid(),'{earlier}','PRIVATE_STEER chase wrong totals','accepted',false,false),
        (gen_random_uuid(),'{earlier}','PRIVATE_STEER leave polish for later','accepted',false,false),
        (gen_random_uuid(),'{earlier}','missed','missed',false,false),
        (gen_random_uuid(),'{earlier}','forwarded','accepted',true,false),
        (gen_random_uuid(),'{earlier}','placeholder','accepted',false,true)""")
    api("server/decisions", {"jev": False})
    api("vault/entries", {"name": "TypeSafe", "kind": "typesafe", "value": key})
    build(no_pointer)
    assert not fake.seen
    api("server/decisions", {"jev": True})
    decision, = submit("PRIVATE_SOURCE always use decimals." + " more" * 1000 + " CLIPPED_SOURCE",
                       {"body": "Use exact decimals."})["records"]
    assert decision["action"] == "noted"

    def review(marker="", rounds=3, status="blocked", **extra):
        fake.seen.clear()
        h.ask_after(pid, rounds)
        prompt = "Cover additions. WEIGH_TIMING REV_REJECT " + marker
        run = api(url + "/runs", {"kind": "build", "repairs": 1, "selection": claude, "reviewer": codex, "prompt": prompt, **extra})
        if "RESTART_FINAL" in marker:
            holds = Path(h.env["CODEX_HOME"]) / "holds"
            h.await_input(run, lambda _: (holds / "jev-final.started").exists(), timeout=60)
            h.stop()
            (holds / "jev-final").touch()
            h.launch()
        row = h.wait_for(run, status, timeout=90)
        if status == "blocked":
            assert row["delivery"]["stage"] == "escalated", (row["progress"], len(fake.seen), fake.problems)
            api(f"runs/{row['id']}/escalation", {"choice": "stop", "round": rounds})
        assert len(row["delivery"]["rounds"]) == rounds
        if "BOTH_ADVICE" in marker:
            assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{row['id']}' AND step='recheck2'") == "1"
        stored = sql(f"SELECT findings FROM review_advice WHERE project_id='{pid}' AND run_id='{row['id']}'")
        return row["delivery"]["rounds"][-1], json.loads(stored or "[]")

    last, stored = review(rounds=2)
    assert not fake.seen and not stored and last["verdict"] == "changes_requested"
    last, stored = review("REV_HIGH REV_LOW")
    assert len(fake.seen) == 10 and len(stored) == 2, (fake.seen, stored, fake.problems)
    assert [s["before"] for s in stored] == [s["after"] for s in stored] == ["medium", "high"]
    assert last["verdict"] == "changes_requested" and last["evidence"].endswith("\n\nFinal review of addition."), last
    evidence = {r["state"]["section"]: r["state"]["evidence"] for r in fake.seen}
    assert evidence["requirements and spec"]["assignment"].startswith("Cover additions")
    assert "PRIVATE_SOURCE" in str(evidence["decisions"]) and "CLIPPED_SOURCE" not in str(evidence["decisions"])
    assert "DEV checked negative" in evidence["checks, Live drive and DEV"]["dev"]
    assert evidence["earlier owner steers"]["most_recent_first"] == [
        "PRIVATE_STEER leave polish for later", "PRIVATE_STEER chase wrong totals"]
    outside = [r["state"]["evidence"]["untouched_files_named"] for r in fake.seen
               if r["state"]["section"] == "review history"]
    assert sorted(outside) == [[], ["package.json"]], outside
    loop = evidence["review history"]
    assert loop["round"] == 3 and len(loop["changes_in_order"]) == 3
    assert "insertion" in loop["changes_in_order"][1]["change"]
    assert stored[0]["answers"]["review history"][0]["timing"]["later"] == .9
    print("✓ Timing starts at round three. REV kept both corrections over Jev's advice.", flush=True)

    sql(f"""INSERT INTO run_inputs(id,run_id,body,status,passed_on,unspoken) VALUES
        (gen_random_uuid(),'{earlier}','PRIVATE_STEER chase invoices ' || repeat('é"quote"',9000),
         'accepted',false,false)""")
    # A decision made on a card holds for that card's stream, and work elsewhere is not read it.
    stream = api(url + "/streams", {"name": "Sums", "purpose": "Arithmetic"})
    feature = api(url + "/features", {"title": "Addition", "status": "next", "stream_id": stream["id"]})
    scoped, = submit("Use the existing calculator.", {"body": "Reuse calculator."},
                     new=True, feature_id=feature["id"])["records"]
    assert scoped["action"] == "noted"
    api(url + "/docs", {"feature_id": feature["id"], "title": "Arithmetic", "kind": "spec",
                         "body": "Start of spec. " + "é" * 30000 + " End of spec."})
    last, stored = review("WEIGH_LOW", status="verified", feature_id=feature["id"])
    newest, = [r["state"]["evidence"]["most_recent_first"] for r in fake.seen
               if r["state"]["section"] == "earlier owner steers"]
    assert len(newest) == 1 and newest[0].startswith("PRIVATE_STEER chase invoices ") and newest[0].endswith("…")
    parts = [r["state"]["evidence"] for r in fake.seen if r["state"]["section"] == "requirements and spec"]
    parts.sort(key=lambda text: "Start of spec." not in text)
    assert len(parts) > 1 and "é" * 30000 in "".join(parts)
    assert any("Reuse calculator." in r["text"] for r in fake.seen if r["state"]["section"] == "decisions")
    assert last["verdict"] == "approved" and len(last["flags"]) == 1
    assert stored[0]["before"] == "medium" and stored[0]["after"] == "low"
    assert "PRIVATE_SOURCE" not in str(last)
    print("✓ REV's final low finding opened a flag.", flush=True)

    for marker in ("FINAL_INCONSISTENT", "FINAL_BROKEN", "FINAL_DIED"):
        last, stored = review(marker, rounds=4, status="verified")
        assert last["evidence"] == "DEV repaired the draft finding."
        assert stored[0]["after"] == "medium"
    last, stored = review("WEIGH_LOW RESTART_FINAL")
    assert len(fake.seen) == 5 and not stored and last["verdict"] == "changes_requested"
    print("✓ A broken word on the advice kept the review for repair. After a restart it stands as it was marked.", flush=True)

    fake.status = 503
    last, stored = review()
    assert len(fake.seen) == 5 and not stored and last["verdict"] == "changes_requested"
    assert "Final review" not in last["evidence"]
    assert all("Reuse calculator." not in r["text"] for r in fake.seen)
    fake.status = 200
    fake.bad_section = "review history"
    last, stored = review()
    assert len(fake.seen) == 5 and "review history" not in stored[0]["answers"]
    assert len(stored[0]["answers"]) == 4 and "Final review" in last["evidence"]
    fake.bad_section = "slow"
    last, stored = review()
    assert len(fake.seen) == 5 and "review history" not in stored[0]["answers"]
    assert len(stored[0]["answers"]) == 4 and "Final review" in last["evidence"]
    fake.bad_section = None
    last, stored = review("WEIGH_SECRET")
    assert not fake.seen and not stored and last["verdict"] == "changes_requested"
    assert "Final review" not in last["evidence"]
    assert "gh" + "p_" in last["findings"][0]["body"]
    print("✓ Good pages survived a timeout or bad answer. An unavailable Jev or secret kept the draft.", flush=True)

    (h.repo / "prior.py").write_text("# Existing total helper.\n# Second line stays local.\ndef total(a, b): return a + b\n")
    h.commit_fixture(h.repo)
    reuse, = submit("Use the existing total helper.",
                    {"body": "Reuse existing services."}, new=True)["records"]
    assert reuse["action"] == "noted"

    build("Change the sum. NO_POINTER")
    assert not fake.seen
    row = build("Change the sum. CHECK_REUSE")
    assert [r["verdict"] for r in row["delivery"]["rounds"]] == ["changes_requested", "approved"]
    assert not row["delivery_flags"]
    initial = [r for r in fake.seen if "rev_case" not in r["state"]]
    replies = [r["state"] for r in fake.seen if "rev_case" in r["state"]]
    assert sorted(r["state"]["addition"]["path"] for r in initial) == ["calculator.py", "new total.py", "test_total.py"]
    assert len(replies) == 2 and all("prior.total is internal, and invoices need separate rounding" in r["rev_case"]
                                    for r in replies)
    assert all(r["comments"]["prior.py"] == "# Existing total helper." for r in replies)
    for request in initial:
        assert "Reuse existing services." in request["text"] and "Second line stays local" not in request["text"]
        files = {f["path"]: f["comment"] for f in request["state"]["candidates"]}
        assert files["prior.py"] == "# Existing total helper."
        assert all(path.endswith(".py") for path in files) and "new total.py" not in files

    def additions(row):
        return json.loads(sql(f"SELECT jsonb_agg(additions ORDER BY round) FROM review_advice WHERE run_id='{row['id']}'"))

    saved = additions(row)
    assert [a["created"] for a in saved[0]] == [False, True]
    assert "because the helper is internal" in saved[0][0]["description"]
    assert [a["case"] for a in saved[0]] == [r["rev_case"] for r in replies]
    assert all(a["first"] and a["doubts"] == ["prior.py"] for a in saved[0])
    for item in saved[0]:
        assert [p["path"] for p in item["first"] if "path" in p] == ["prior.py"]
        assert any(p["reuse"] == .9 for p in item["first"])
    assert [a["reply"]["keep"] for a in saved[0]] == [.1, .9]
    assert all("decision" not in a and len(a["first"]) == 1 for a in saved[0])
    assert row["delivery"]["rounds"][0]["findings"][0]["title"] == "Consolidate into prior.py"
    assert not saved[1][0]["doubts"] and "Existing total helper" not in str(saved)
    print("✓ REV weighed both replies and asked DEV to consolidate. Only the repair’s new file went back.", flush=True)

    row = build("Change the sum. CHECK_REUSE KEEP_NEW")
    first, = row["delivery"]["rounds"]
    assert first["verdict"] == "approved" and first["evidence"].startswith("Compared both") and "Final review" in first["evidence"]
    assert len(fake.seen) == 4 and "Keep invoice rounding separate." in first["evidence"]
    assert not row["delivery_flags"]
    row = build(no_pointer)
    item, = additions(row)[0]
    assert len(fake.seen) == 1 and not item["first"] and not item["doubts"] and item["reply"] is None
    print("✓ REV could approve despite a doubt. An undoubted addition stayed out of review.", flush=True)

    for marker, status, verdict in (
        ("FINAL_FAILED", "failed", "failed"),
        ("FINAL_UNPROVEN", "blocked", "inconclusive"),
        ("FINAL_BROKEN", "verified", "approved"),
    ):
        row = build("Change the sum. CHECK_REUSE " + marker, status)
        result, = row["delivery"]["rounds"]
        assert result["verdict"] == verdict and len(fake.seen) == 4
        assert result["evidence"].startswith("Compared both helpers.")
        assert ("Final review of addition." in result["evidence"]) == (verdict != "approved"), result["evidence"]
        assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{row['id']}' AND step='review'") == "1"
    print("✓ REV could reject or call an approved draft inconclusive. One that marked nothing on the advice kept approval.", flush=True)

    fake.seen.clear()
    fake.delay = 25
    waiting = api(url + "/runs", {"kind": "build", "selection": codex, "reviewer": claude, "prompt": no_pointer})
    h.await_input(waiting, lambda _: bool(fake.seen))
    api(f"runs/{waiting['id']}/cancel", {})
    h.wait_for(waiting, "cancelled", timeout=8)
    fake.delay = 0
    print("✓ Cancel interrupted a waiting Jev stage.", flush=True)

    fake.bad_section = "need"
    row = build("Change the sum. CHECK_REUSE KEEP_NEW")
    fake.bad_section = None
    draft, = row["delivery"]["rounds"]
    assert len(fake.seen) == 4 and draft["verdict"] == "approved" and "Compared both" in draft["evidence"]
    assert all(a["case"] and not a["reply"] for a in additions(row)[0])
    last, stored = review("WEIGH_LOW BOTH_ADVICE", status="verified")
    assert len(fake.seen) == 7 and sum("rev_case" in r["state"] for r in fake.seen) == 1
    assert "public route stays" in last["evidence"] and stored[0]["after"] == "low"
    print("✓ A bad reply left the draft intact. Timing and reuse shared one message in the same session.", flush=True)

    fake.bad_section = "addition"
    last, stored = review("FAIL_ADVICE NO_POINTER")
    assert len(fake.seen) == 6 and "addition" in fake.seen[0]["state"] and stored
    assert last["verdict"] == "changes_requested" and "Final review" in last["evidence"]
    fake.bad_section = None
    fake.status = 503
    row = build(no_pointer)
    assert len(fake.seen) == 1 and len(row["delivery"]["rounds"]) == 1
    assert sql(f"SELECT count(*) FROM review_advice WHERE run_id='{row['id']}'") == "0"
    fake.status = 200
    from github_boundary import github_key
    (h.repo / "private.py").write_text("# " + github_key() + "\n")
    h.commit_fixture(h.repo)
    build(no_pointer)
    assert not fake.seen
    last, stored = review("FAIL_ADVICE NO_POINTER")
    assert len(fake.seen) == 5 and stored and "Final review" in last["evidence"]
    print("✓ No key, disabled, no additions, bad upstream and a secret in a comment left reuse out.", flush=True)

    # More than a page of both imported decisions and files. One screened
    # page must not hide a match elsewhere, nor repeat the decision pages.
    (h.repo / "private.py").write_text("# Ordinary helper.\n")
    for n in range(380):
        (h.repo / f"z{n:03}.py").write_text("# Existing helper.\n")
    (h.repo / "z379.py").write_text("# " + github_key() + "\n")
    h.commit_fixture(h.repo)
    build(no_pointer)
    assert len(fake.seen) > 1
    for page in fake.seen:
        assert "candidates" in page["state"]
        assert {d["body"] for d in page["state"]["decisions"]} == {"Use exact decimals.", "Reuse existing services."}
        assert "PRIVATE_SOURCE" in page["text"] and "existing total helper" in page["text"]
    print("✓ Small decision sets and owner words reached every file page without selection.", flush=True)

    sql(f"""INSERT INTO decisions(project_id,author,body,status)
            SELECT '{pid}','local','Imported ' || n || '. ' || repeat('Use the shared service. ',45),'active'
            FROM generate_series(1,70) n""")
    fake.overlap = threading.Event()
    row = build("Change the sum. CHECK_REUSE KEEP_NEW")
    assert fake.overlap.is_set() and not fake.problems, fake.problems
    assert row["delivery"]["rounds"][0]["evidence"].count("Final review") == 1
    for path in ("calculator.py", "new total.py"):
        pages = [r for r in fake.seen if r["state"]["addition"]["path"] == path]
        rules = [r for r in pages if "basis" in r["questions"]]
        files = [r for r in pages if "candidates" in r["state"]]
        assert len(rules) > 1 and len(files) > 1 and len(pages) == len(files) + len(rules) + 1
        assert sum(len(r["state"]["decisions"]) for r in rules) == 72
        selected = [d for r in rules for d in r["state"]["decisions"][:2]]
        assert any(len(d["body"]) > 96 for d in selected)
        for page in files:
            assert sorted(page["state"]["decisions"], key=lambda d: d["number"]) == sorted(selected, key=lambda d: d["number"])
        names = [f["path"] for r in files for f in r["state"]["candidates"]]
        assert len(set(names)) == len(names) and "prior.py" in names and "z379.py" not in names
    print("✓ Concurrent file and decision pages kept a clean match despite a secret elsewhere.", flush=True)

    # With every option above none, the selected bodies alone span pages.
    build(no_pointer)
    decisions = {d["number"]: d for r in fake.seen if "basis" in r["questions"] for d in r["state"]["decisions"]}
    files = [r["state"] for r in fake.seen if "candidates" in r["state"]]
    carried = {d["number"]: d for page in files for d in page["decisions"]}
    assert len(decisions) == 72 and carried == decisions
    names = [f["path"] for page in files for f in page["candidates"]]
    assert len(names) == len(set(names))
    print("✓ Even an oversized selection carried every decision body without repeating file pages.", flush=True)
