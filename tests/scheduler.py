"""Several turns at once, from integration.py --scheduler.

Fixture turns hold on HOLD:name until the test creates the file, so the test
decides exactly which turns overlap. Memory is read from a file the test
writes (SF_MEMORY_AVAILABLE), total memory is 16 GiB (cap 4, one check) and
two turns of one CLI may run at once.
"""
import json
import os
from pathlib import Path
import subprocess
import time

CODEX = {"provider": "codex", "workload": "medium"}
CLAUDE = {"provider": "claude", "workload": "medium", "model": "sonnet"}


def exercise(h, calculator, fresh):
    request, sql = h.request, h.sql
    holds = [Path(h.env["CODEX_HOME"]) / "holds", Path(h.env["CLAUDE_CONFIG_DIR"]) / "holds"]
    memory = Path(h.env["SF_MEMORY_AVAILABLE"])
    used = set()

    def name(label):
        assert label not in used, label
        used.add(label)
        return label

    def new_project(label, mode):
        path = Path(h.tmp) / label
        subprocess.run(["git", "clone", "-q", str(h.repo), str(path)], check=True)
        project = request("projects", {"name": label, "path": str(path), "verify": h.CHECK})
        request(f"projects/{project['id']}/team", {"mode": mode})
        return project

    def turn(project, kind, prompt, provider="codex", **extra):
        return request(f"projects/{project['id']}/runs", {"kind": kind, "prompt": prompt,
                       "selection": CODEX if provider == "codex" else CLAUDE, **extra})

    def row(t):
        return next(r for r in request("state?conversation=" + t["conversation_id"])["runs"] if r["id"] == t["id"])

    def until(check, what, timeout=30):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            found = check()
            if found:
                return found
            time.sleep(.1)
        raise AssertionError(what)

    def started(label, n=1):
        def count():
            return sum(len((d / (label + ".started")).read_text().split())
                       for d in holds if (d / (label + ".started")).exists())
        until(lambda: count() >= n, f"{label} never started")

    def running(t, label=None):
        until(lambda: row(t)["status"] == "running", f"{t} never ran")
        if label:
            started(label)

    def held(t, reason):
        seen = {}
        def check():
            r = seen["row"] = row(t)
            assert r["status"] == "queued", r
            return r if r["progress"] == reason and (r["timing"] or {}).get("held", reason) == reason else None
        try:
            found = until(check, f"not held for {reason}", timeout=15)
        except AssertionError:
            raise AssertionError((reason, seen.get("row", {}).get("progress"),
                sql("SELECT string_agg(concat_ws(' ',p.name,s.role,s.lane,s.state),', ') FROM project_seats s JOIN projects p ON p.id=s.project_id"),
                sql("SELECT string_agg(concat_ws(' ',p.name,r.status,c.role,c.lane,r.lane,r.kind,left(r.prompt,30)),', ') FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id WHERE r.status IN ('queued','running')")))
        assert found["progress"] == reason, found
        return found

    def alive(label):
        """Host processes, in any namespace, still holding the turn's .alive file."""
        paths = {str(d / (label + ".alive")) for d in holds}
        found = []
        for fd in Path("/proc").glob("[0-9]*/fd/*"):
            try:
                if os.readlink(fd) in paths:
                    found.append(fd.parts[2])
            except OSError:
                pass
        return found

    def release(*labels):
        # Memory is sampled once a second: let each held turn be seen first.
        for d in holds:
            for label in labels:
                if (d / (label + ".started")).exists():
                    time.sleep(max(0, (d / (label + ".started")).stat().st_mtime + 1.5 - time.time()))
        for d in holds:
            d.mkdir(exist_ok=True)
            for label in labels:
                (d / label).touch()

    def done(t, status="complete", timeout=60):
        return h.wait_for(t, status, timeout=timeout)

    def lane(t):
        return sql(f"SELECT coalesce(lane::text,'') FROM runs WHERE id='{t['id']}'")

    memory.write_text("8192")
    alpha = new_project("alpha", "small")
    bravo = new_project("bravo", "small")
    charlie = new_project("charlie", "solo")
    caps = request("server/turns")
    assert (caps["turns"], caps["source"], caps["auto"], caps["checks"], caps["per_provider"]) == (4, "memory", 4, 1, 2), caps
    request("server/turns", remote=h.USER, status=403)
    request("server/turns", {"turns": 5}, status=400)

    # Two projects run two Builds each at once; a fifth waits for a free turn and starts when one ends.
    builds = [turn(alpha, "build", "Fix the totals HOLD:" + name("a1")),
              turn(alpha, "build", "Fix the totals HOLD:" + name("a2"), "claude"),
              turn(bravo, "build", "Fix the totals HOLD:" + name("b1")),
              turn(bravo, "build", "Fix the totals HOLD:" + name("b2"), "claude")]
    for build, label in zip(builds, ["a1", "a2", "b1", "b2"]):
        running(build, label)
    assert sorted([lane(b) for b in builds[:2]]) == ["1", "2"] and sorted([lane(b) for b in builds[2:]]) == ["1", "2"]
    fifth = turn(charlie, "build", "Fix the totals HOLD:" + name("c1"))
    held(fifth, "Waiting for a free turn")
    line = request("server/turns")
    assert (line["running"], line["queued"], line["held"]) == (4, 1, 1), line
    release("a1")
    assert done(builds[0], "verified")["status"] == "verified"
    running(fifth, "c1")
    release("a2", "b1", "b2", "c1")
    for build in builds[1:] + [fifth]:
        done(build, "verified")
    # The peak memory of each turn's processes is in its usage row (48 MiB held by the fixture).
    peaks = sql("SELECT string_agg(coalesce(peak_rss_kb,0)::text,',') FROM model_usage WHERE run_id IN ("
                + ",".join(f"'{b['id']}'" for b in builds + [fifth]) + ")").split(",")
    assert len(peaks) == 5 and all(int(kb) >= 48 * 1024 for kb in peaks), peaks
    print(f"✓ Two projects ran two Builds each at once; a fifth waited for a free turn, then ran; "
          f"peak memory per turn {min(map(int, peaks)) // 1024}–{max(map(int, peaks)) // 1024} MiB", flush=True)

    # Reviewed Builds fill the background share (cap − 1); an Ask still starts.
    request(f"projects/{alpha['id']}/team", {"mode": "large"})
    reviewed = [turn(alpha, "build", "Fix the totals HOLD:" + name(f"r{n}"), provider, reviewer=CLAUDE)
                for n, provider in [(1, "codex"), (2, "codex"), (3, "claude")]]
    for build, n in zip(reviewed, (1, 2, 3)):
        running(build, f"r{n}")
    fourth = turn(alpha, "build", "Fix the totals HOLD:" + name("r4"), "claude", reviewer=CLAUDE)
    held(fourth, "Waiting for a free turn")
    question = turn(alpha, "ask", "Which file adds the numbers? HOLD:" + name("q1"), "claude")
    running(question, "q1")
    # The Ask took the last DEV seat, so the fourth now waits for a seat as well.
    held(fourth, "Waiting for a DEV seat")
    release("q1")
    done(question)
    release("r1")
    done(reviewed[0], "verified")
    running(fourth, "r4")
    release("r2", "r3", "r4")
    for build in reviewed[1:] + [fourth]:
        assert done(build, "verified")["delivery"]["rounds"][-1]["verdict"] == "approved"
    print("✓ Reviewed Builds took three of four turns; an Ask started beside them; the fourth waited", flush=True)

    # Solo runs one turn at a time.
    first = turn(charlie, "ask", "Where is add? HOLD:" + name("s1"))
    running(first, "s1")
    second = turn(charlie, "ask", "Where is subtract?", "claude")
    held(second, "Waiting for the project's current turn")
    release("s1")
    done(first)
    done(second)
    print("✓ Solo ran one turn at a time", flush=True)

    # Two DEV chats in a Small team run together; a third waits for a seat. The browser shows it.
    request(f"projects/{alpha['id']}/team", {"mode": "small"})
    chats = [turn(alpha, "ask", "Long look at totals HOLD:" + name("d1")),
             turn(alpha, "ask", "Long look at rounding HOLD:" + name("d2"), "claude")]
    for chat, label in zip(chats, ("d1", "d2")):
        running(chat, label)
    third = turn(alpha, "ask", "Long look at taxes HOLD:" + name("d3"), "claude")
    held(third, "Waiting for a DEV seat")
    fixture = {"project": alpha["id"], "held": third["conversation_id"]}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--scheduler", json.dumps(fixture)], check=True)
    assert request("server/turns")["choice"] is None
    release("d1")
    done(chats[0])
    running(third, "d3")
    assert lane(third) == lane(chats[0])
    release("d2", "d3")
    done(chats[1])
    done(third)
    print("✓ Two DEV chats ran together in a Small team; a third waited for a DEV seat", flush=True)

    # The per-CLI cap holds a third Codex turn while a Claude turn starts.
    request(f"projects/{alpha['id']}/team", {"mode": "large"})
    codex = [turn(alpha, "ask", f"Codex look {n} HOLD:" + name(f"p{n}")) for n in (1, 2)]
    for t, n in zip(codex, (1, 2)):
        running(t, f"p{n}")
    third_codex = turn(bravo, "ask", "Codex look 3 HOLD:" + name("p3"))
    held(third_codex, "Waiting for a free Codex turn")
    claude = turn(bravo, "ask", "Claude look HOLD:" + name("p4"), "claude")
    running(claude, "p4")
    release("p1")
    running(third_codex, "p3")
    release("p2", "p3", "p4")
    for t in codex + [third_codex, claude]:
        done(t)
    print("✓ A third Codex turn waited for a free Codex turn while a Claude turn started", flush=True)

    # Low memory holds new background work; a person's question starts above its own floor.
    memory.write_text("1536")
    background = turn(bravo, "build", "Fix the totals HOLD:" + name("m1"), reviewer=CLAUDE)
    held(background, "Waiting for memory")
    asked = turn(alpha, "ask", "Is there room? HOLD:" + name("m2"), "claude")
    running(asked, "m2")
    memory.write_text("900")
    later = turn(charlie, "ask", "And now?", "claude")
    held(later, "Waiting for memory")
    memory.write_text("8192")
    release("m1", "m2")
    done(asked)
    done(later)
    done(background, "verified")
    print("✓ Low memory held new work; a question started above its 1 GiB floor and waited below it", flush=True)

    # A CLI update holds that CLI's turns only. The update loop checks harness_busy per CLI.
    busy = [turn(alpha, "ask", "Hold codex HOLD:" + name("u1"))]
    running(busy[0], "u1")
    assert sql("SELECT harness_busy('codex')") == "t" and sql("SELECT harness_busy('claude')") == "f"
    state = sql("SELECT state FROM harness_updates WHERE provider='codex'")
    sql("UPDATE harness_updates SET state='running' WHERE provider='codex'")
    try:
        waiting = turn(bravo, "ask", "Codex during update")
        held(waiting, "Waiting for the Codex update")
        other = turn(charlie, "ask", "Claude during update", "claude")
        done(other)
    finally:
        sql(f"UPDATE harness_updates SET state='{state}' WHERE provider='codex'")
    release("u1")
    done(busy[0])
    done(waiting)
    print("✓ A Codex update held Codex turns only; harness_busy saw Codex busy and Claude free", flush=True)

    # Cancel stops the right one of two running turns.
    pair = [turn(alpha, "ask", "Cancel me HOLD:" + name("x1")), turn(bravo, "ask", "Keep me HOLD:" + name("x2"), "claude")]
    for t, label in zip(pair, ("x1", "x2")):
        running(t, label)
    assert alive("x1") and alive("x2")
    request(f"runs/{pair[0]['id']}/cancel", {})
    assert done(pair[0], "cancelled")["status"] == "cancelled"
    # The whole confined process tree of the cancelled turn is gone; the other runs on.
    until(lambda: not alive("x1"), "the cancelled turn's harness still runs", timeout=10)
    assert row(pair[1])["status"] == "running" and alive("x2")
    release("x1", "x2")
    done(pair[1])
    print("✓ Cancel stopped the right one of two running turns", flush=True)

    # A restart recovers every running turn the way one is recovered.
    def restart(turns):
        h.stop()
        h.launch()
        return [(row(t)["status"], row(t)["progress"]) for t in turns]
    alone = turn(alpha, "ask", "Restart alone HOLD:" + name("w1"))
    running(alone, "w1")
    [single] = restart([alone])
    assert single[0] in ("blocked", "failed"), single
    both = [turn(alpha, "ask", "Restart one HOLD:" + name("w2")), turn(bravo, "ask", "Restart two HOLD:" + name("w3"), "claude")]
    for t, label in zip(both, ("w2", "w3")):
        running(t, label)
    assert restart(both) == [single, single]
    release("w1", "w2", "w3")
    print(f"✓ A restart with two turns running ended both as one is ended: {single[0]}, \"{single[1]}\"", flush=True)

    # Four reviewed Builds of one project at once: every delivery record arrives, no pool timeout.
    request("server/turns", {"turns": 6})
    four = [turn(alpha, "build", "Fix the totals HOLD:" + name(f"f{n}"), provider, reviewer=CLAUDE)
            for n, provider in [(1, "codex"), (2, "codex"), (3, "claude"), (4, "claude")]]
    for t, n in zip(four, range(1, 5)):
        running(t, f"f{n}")
    release(*[f"f{n}" for n in range(1, 5)])
    for t in four:
        result = done(t, "verified", timeout=120)
        assert result["delivery"]["stage"] == "approved" and len(result["delivery"]["rounds"]) == 1, result["delivery"]
        assert result["delivery"]["rounds"][0]["verdict"] == "approved"
    assert sql("SELECT count(*) FROM runs WHERE id IN (" + ",".join(f"'{t['id']}'" for t in four)
               + ") AND review_fingerprint IS NOT NULL AND diff<>''") == "4"
    assert sql("SELECT count(DISTINCT run_id) FROM model_usage WHERE run_id IN ("
               + ",".join(f"'{t['id']}'" for t in four) + ")") == "4"
    request("server/turns", {"turns": None})
    print("✓ Four reviewed Builds of one project ran at once and each kept its delivery record", flush=True)
