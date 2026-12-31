"""Private PLN report. Run with tests/integration.py --report."""
from datetime import datetime, timezone
from pathlib import Path
import base64
import html
import json
import os
import subprocess
import sys
import report_case as case


def check_named(h, url, body):
    env = url + "/environments"
    target = h.request(env)["environments"][0]
    checks = [
        {"label": "Regression", "script": "echo '<script>passed</script>'; test -f test_add.py # PRIVATE_COMMAND"},
        {"label": "Lint", "script": "python3 -B test_add.py"},
        {"label": "Build.Linux.Archive.IntegrationArtifacts", "script": "test -f calculator.py"},
    ]

    def configure(named):
        rev = h.request(env)["environments"][0]["settings_revision"]
        h.request(env, {"action": "configure", "id": target["id"], "revision": rev, "verify": h.CHECK,
                        "named_checks": named, "activate": True, "packs": [], "live_drive": ""})

    configure(checks)
    row = h.request(url + "/runs", {**body, "live_drive": False, "prompt": "Correct addition REV_REPAIR"})
    run = h.wait_for(row, "verified")
    rounds = run["delivery"]["rounds"]
    assert [r["check"] for r in rounds] == ["failed", "passed"]
    assert rounds[0]["tree"] != rounds[1]["tree"]
    # What failed was red before the change too, so it hides none of the next
    # (tests/checks.py has the check a change broke, which skips the rest).
    assert [r["status"] for r in rounds[0]["checks"]] == ["passed", "failed", "failed", "passed"]
    assert all(r["status"] == "passed" for r in rounds[1]["checks"])
    path = "runs/" + run["id"] + "/report"
    configure([])
    archived = h.request("state?review=" + run["id"])["runs"][-1]
    assert archived["delivery"]["rounds"] == rounds and "PRIVATE_COMMAND" not in json.dumps(archived)
    for suffix in ("", "?download=true"):
        h.request(path + suffix, remote=h.USER, status=404)
        document = h.request(path + suffix, raw=True)[1].decode()
        assert "target has changed" in document and "PRIVATE_COMMAND" not in document
        assert "&lt;script&gt;passed&lt;/script&gt;" in document and "<script" not in document
        for n, attempt in enumerate(rounds, 1):
            article = document.split(f'<article id="round-{n}">')[1].split("</article>")[0]
            assert attempt["tree"] in article and rounds[2 - n]["tree"] not in article
            assert target["name"] in article and "Recorded (UTC)" in article
            rows = article.split("<tbody>")[1].split("</tbody>")[0].split("<tr>")[1:]
            assert len(rows) == len(checks) + 1
            for step, fragment in zip(attempt["checks"], rows, strict=True):
                assert step["tree"] == attempt["tree"] and step["label"] in fragment
                assert f'>{step["status"].title()}<' in fragment
                duration = step["duration_ms"]
                formatted = "—" if duration is None else f"{duration / 1000:g} s"
                assert f"<td>{formatted}</td>" in fragment
                seconds, ms = divmod(step["checked_ms"], 1000)
                stamp = datetime.fromtimestamp(seconds, timezone.utc).strftime("%d %b %Y %H:%M:%S")
                assert f"{stamp}.{ms:03}" in fragment
    sample = h.state / "sprint-checks.html"
    sample.write_text(document)
    browser = os.environ.copy()
    if "SF_SCREENSHOTS" in browser:
        folder = Path(browser["SF_SCREENSHOTS"]) / "named-checks"
        folder.mkdir(exist_ok=True)
        browser["SF_SCREENSHOTS"] = str(folder)
    subprocess.run(["node", "tests/report.mjs", "offline", run["id"], str(sample), "0"], env=browser, check=True)
    # A clean sync changes the tree, but keeps round 2's approval and named receipts.
    h.sql(f"""UPDATE runs SET delivery=jsonb_insert(delivery,'{{rounds,2}}',
                  (delivery#>'{{rounds,1}}') || jsonb_build_object('tree',repeat('a',40),
                      'sync',jsonb_build_object('carried',2,'checked',2)))
              WHERE id='{run["id"]}';
              UPDATE runs r SET review_fingerprint=reviewed_version(r) WHERE id='{run["id"]}'""")
    for suffix in ("", "?download=true"):
        document = h.request(path + suffix, raw=True)[1].decode()
        synced = document.split('<article id="round-3">')[1].split("</article>")[0]
        assert "The default branch moved" in synced and "Lint" in synced
    h.sql(f"UPDATE runs SET interrupted=true WHERE id='{run['id']}'")
    h.request(path, status=404)
    h.sql(f"""UPDATE runs SET interrupted=false,delivery=jsonb_set(delivery,'{{rounds,1,checks}}','[]')
              WHERE id='{run["id"]}'""")
    h.request(path, status=404)
    h.request(path + "?download=true", status=404)
    print("✓ Private named checks retain both trees, failed steps and those after them, repair and measured times", flush=True)


def check_work_units(h, url, body):
    # Units one after another. sprint_branch.py reads the report of a sprint with one branch.
    h.earlier_flow()
    row = h.request(url + "/runs", {**body, "max_units": 4, "live_drive": False,
                                    "prompt": "UNITS_CHAIN PLN_ESTIMATE REV_REPAIR"})
    h.earlier_flow(False)
    run = h.wait_for(row, "verified")
    units = sorted(run["delivery"]["units"], key=lambda u: u["order"])
    assert [u["id"] for u in units] == [2, 3, 1]
    original, repair = run["delivery"]["rounds"]
    assert units[-1]["after"] == original["tree"] != repair["tree"]
    path = "runs/" + run["id"] + "/report"
    for suffix in ("", "?download=true"):
        h.request(path + suffix, remote=h.USER, status=404)
        document = h.request(path + suffix, raw=True)[1].decode()
        section = document.split('<section class="units">')[1].split("</section>")[0]
        assert "3 of 4 authorized" in section and "Read-only report" in section
        assert section.count("Tree unchanged") == 1
        assert section.count("Tree before") == section.count("Tree after") == 2
        assert "Requires Unit 2" in section and "Requires Unit 3" in section
        assert repair["tree"] not in section and "Unavailable" not in section
        assert "private reasoning" not in document and "UNITS_CHAIN" not in document
        fragments = section.split('<div class="unit">')[1:]
        assert len(fragments) == len(units)
        for unit, fragment in zip(units, fragments):
            assert f'Unit {unit["id"]} · ' in fragment
            for other in unit["requires"]:
                title = next(u["title"] for u in units if u["id"] == other)
                assert f'Unit {other} · {title}' in html.unescape(fragment)
            for name in ("before", "after", "title", "task", "summary"):
                assert unit[name] in html.unescape(fragment)
            assert unit["developer"]["provider"] in fragment
            assert unit["developer"]["model"] in fragment
        assert "No estimate recorded" in document and "2–5 min" in document
    assert "/api/" not in document
    sample = h.state / "sprint-units.html"
    sample.write_text(document)
    env = os.environ.copy()
    env.pop("SF_SCREENSHOTS", None)  # Keep the standalone sample and its screenshots separate.
    subprocess.run(["node", "tests/report.mjs", "offline", run["id"], str(sample), "0"], env=env, check=True)
    h.sql(f"""UPDATE runs SET delivery=jsonb_set(delivery,'{{units,1,summary}}',
        to_jsonb('<script>inert</script>'::text)) WHERE id='{run["id"]}'""")
    escaped = h.request(path + "?download=true", raw=True)[1]
    assert b"&lt;script&gt;inert&lt;/script&gt;" in escaped and b"<script" not in escaped
    # A report turn cannot account for a code change. Never display a broken
    # tree chain as evidence for the original candidate.
    h.sql(f"""UPDATE runs SET delivery=jsonb_set(delivery,'{{units,1,after}}','"other"')
        WHERE id='{run["id"]}'""")
    h.request(path, status=404)
    h.request(path + "?download=true", status=404)
    print("✓ Private ordered work units, read-only report, cumulative tree and independent repair", flush=True)


def check_clock_boundaries(sql, request, rid, path):
    # Only after exporting the measured sample, vary this throwaway clock
    # independently of the queue. The ranges must retain their own origin.
    for total, remaining, first, second in (
            (8, 6, "In range", "Early"),
            (75, 60, "Late", "In range"),
            (240, 180.001, "Late", "Late")):
        sql(f"""UPDATE runs SET created_at=finished_at-interval '2 hours',
                started_at=finished_at-interval '{total} seconds',
                milestones=jsonb_build_object('development1',run_ms(finished_at-interval '{remaining} seconds'))
                WHERE id='{rid}'""")
        html = request(path + "?download=true", raw=True)[1].decode()
        history, planner = html.split("<tbody>")[1].split("</tbody>")[0].split("</tr>")[:2]
        assert first in history and second in planner
    assert "3 min 0.001 s" in planner and "4 min" in history
    sql(f"""UPDATE runs SET forecast='{{"samples":2,"last_seconds":9182}}' WHERE id='{rid}'""")
    sparse = request(path, raw=True)[1]
    assert b"Too little history" in sparse and b"2 of 5 comparable runs" in sparse
    assert b"No estimate recorded" in sparse and b"9182" not in sparse.split(b"<tbody>")[1].split(b"</tbody>")[0]
    assert b"3 min 0.001 s" in sparse
    print("✓ Separate execution clocks, early/in-range/late boundaries and sparse history", flush=True)


def exercise(h, project):
    request, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    request(url, {**project, "name": "Studio estimates", "mode": "small"})
    selection = {"provider": "claude", "workload": "medium", "model": "sonnet"}
    lead = {"provider": "codex", "workload": "big", "model": "standard"}
    body = {"kind": "sprint", "prompt": case.REQUEST, "selection": selection,
            "planner": lead, "reviewer": lead, "live_drive": True}

    # A concluded sprint without Live drive does not invent media or an
    # interaction receipt. Passing a legacy review alone cannot create a close.
    for planner in (None, lead):
        simple = request(url + "/runs", {**body, "planner": planner, "live_drive": False,
                                        "prompt": "Correct the arithmetic in calculator.py."})
        h.wait_for(simple, "verified")
        endpoint = "runs/" + simple["id"] + "/report"
        if planner:
            page = request(endpoint, raw=True)[1]
            assert b"Live drive off" in page and b"<img" not in page and b"#drive-" not in page
            assert b"No historical or PLN estimates recorded" in page
        else:
            request(endpoint, status=404)
            request(endpoint + "?download=true", status=404)

    check_work_units(h, url, body)
    check_named(h, url, body)
    settings = request(url + "/environments")["environments"][0]
    request(url + "/environments", {"action": "configure", "id": settings["id"],
            "revision": settings["settings_revision"], "verify": case.CHECK, "activate": True,
            "packs": [], "live_drive": case.DRIVE})
    # Give the disposable project comparable historical durations. The host
    # must learn its range at dispatch and keep earlier prompts private.
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,
            provider,model,effort,packs,workload,status,created_at,started_at,finished_at,milestones,delivery)
        SELECT r.conversation_id,r.kind,'Private pricing check',p.dev,p.verify,p.machine_id,p.environment_revision,
            r.provider,r.model,r.effort,r.packs,r.workload,r.status,now()-interval '2 days',
            now()-interval '1 day'-s*interval '1 second',now()-interval '1 day',
            jsonb_build_object('development1',run_ms(now()-interval '1 day'-s*interval '0.5 seconds')),
            jsonb_set(r.delivery,'{{live_drive}}',to_jsonb(p.live_drive))
        FROM runs r,projects p,unnest(ARRAY[2,3,5,8,90]) s
        WHERE r.id='{simple["id"]}' AND p.id='{pid}'""")
    card = request(url + "/features", {"title": "Estimate calculator", "status": "next",
                                       "criteria": "Both fees count towards the total."})
    linked = next(row for row in request(url + "/plan")["features"] if row["id"] == card["id"])
    turn = request(url + "/runs", {**body, "feature_id": card["id"]})
    rid = turn["id"]
    path = f"runs/{rid}/report"
    request(path, status=404)
    run = h.wait_for(turn, "verified", timeout=50)
    delivery = run["delivery"]
    before, after = delivery["rounds"]
    assert delivery["stage"] == "concluded"
    assert before["check"] == "failed" and not before["drive"]["passed"]
    assert after["check"] == "passed" and after["drive"]["passed"]
    assert after["tree"] != before["tree"]
    # Changing history after dispatch cannot revise the original projection.
    sql("UPDATE runs SET started_at=started_at-interval '1 hour' WHERE prompt='Private pricing check'")
    refs = request(url + "/timing")["runs"]
    measured = next(row for row in refs if row["id"] == rid)
    history, planner = measured["initial"], measured["planner"]
    assert history["samples"] == 5 and not history["mixed_routes"]
    assert history["low_seconds"] == 3 and history["high_seconds"] == 8
    assert planner["at_ms"] > history["at_ms"]
    assert 0 < planner["actual_seconds"] < history["actual_seconds"] == measured["seconds"]
    print("✓ Private HTTP interaction and arithmetic check failed on €360, then passed on €600", flush=True)
    if "--report-ui" in sys.argv:
        subprocess.run(["node", "tests/browser.mjs", str(h.port), "--report-ui",
                        json.dumps({"project": pid, "run": rid})], check=True)
    headers, online = request(path, raw=True)
    assert headers["content-type"].startswith("text/html")
    assert headers["cache-control"] == "no-store" and headers["referrer-policy"] == "no-referrer"
    assert headers["content-disposition"] == "inline"
    assert "default-src 'none'" in headers["content-security-policy"]
    assert "frame-ancestors 'none'" in headers["content-security-policy"]
    request(path, remote=h.USER, status=404)
    request(path + "?download=true", remote=h.USER, status=404)
    headers, offline = request(path + "?download=true", raw=True)
    assert headers["content-disposition"].startswith("attachment; filename=")
    cli = h.state / "sprint.html"
    export = ["scripts/subfloor", "cli", "report", rid, "--output", str(cli)]
    subprocess.run(export, env=h.env, check=True, stdout=subprocess.PIPE)
    assert cli.read_bytes() == offline and cli.stat().st_mode & 0o777 == 0o600
    assert subprocess.run(export, env=h.env, capture_output=True).returncode
    assert cli.read_bytes() == offline
    assert b'/api/' not in offline and b'data:image/' not in online
    conclusion = delivery["conclusion"]
    flag, = before["flags"]
    plan = request(url + "/plan")
    spec = next(row for row in plan["docs"] if row["id"] == conclusion["spec_id"])
    work = run["work_ref"]
    assert work["id"] == rid and work["number"] > 0 and work["title"]
    heading = f"<h1>Sprint #{work['number']} · {html.escape(spec['title'])}</h1>".encode()
    assert rid.encode() not in offline
    def published(kind, collection, key):
        record = next(row for row in plan[collection] if row["id"] == key)
        assert record["number"] > 0 and record["title"]
        return f"{kind} #{record['number']} · {record['title']}".encode()
    labels = [published("Flag", "flags", flag), published("Frozen spec", "docs", conclusion["spec_id"]),
              published("Doc", "docs", conclusion["doc_id"])]
    for token in ("?review=" + rid, "feature=" + card["id"], "doc=" + conclusion["doc_id"], "doc=" + conclusion["spec_id"],
                  "flag=" + flag, "/patch?round=1", "/patch?round=2"):
        assert token.encode() in online
    for report in (online, offline):
        assert heading in report
        assert all(label in report for label in labels)
        assert f'Flag {flag[:8]}'.encode() not in report
        for token in (f"Feature #{linked['number']} · Estimate calculator", "revision 1",
                      "€360", "€600", "REV approved", "High · Add the second fee",
                      conclusion["summary"], before["tree"], after["tree"], case.SPEC.splitlines()[1]):
            assert token.encode() in report, token
        for token in (case.REQUEST, h.OWNER, h.USER, str(h.state), "SF_PROOF_DIR", "private reasoning", "<script",
                      "http://127.0.0.1", "Private pricing check", simple["id"]):
            assert token.encode() not in report, token
        for source, estimate, reference in (("History · From start", "3–8 s", history),
                                            ("PLN · After planning", "1–3 min", planner)):
            row = report.decode().split(source)[1].split("</tr>")[0]
            expected = {"early": "Early", "within": "In range", "late": "Late"}[reference["result"]]
            assert expected in row and estimate in row
            assert f'>{reference["actual_seconds"]:g} s<' in row
        assert b"5 runs" in report
    print("✓ Private completed sprint, checks, findings, documents, clock and create-only CLI export", flush=True)
    images = []
    if case.FIREFOX:
        for i, round_ in enumerate([before, after], 1):
            proof, = round_["drive"]["proofs"]
            _, png = request("outputs/" + proof["id"], raw=True)
            assert png.startswith(b"\x89PNG") and png not in images
            images.append(png)
            assert ("src=\"/api/outputs/" + proof["id"] + "\"").encode() in online
            fragment = offline.split(f'<article id="round-{i}">'.encode())[1].split(b"</article>")[0]
            assert b"data:image/png;base64," + base64.b64encode(png) in fragment
    sample = Path(os.environ.get("SF_SCREENSHOTS") or h.state) / "sprint-sample.html"
    label = ('<p class="note"><strong>Illustrative sprint</strong> · Simulated agent replies and timing history. '
             + ('Real local checks and browser captures.' if images else 'Real local checks.') + '</p>')
    sample.write_bytes(offline.replace(b"</header>", b"</header>" + label.encode(), 1))
    subprocess.run(["node", "tests/report.mjs", str(h.port), rid, str(sample), str(len(images))], check=True)

    # Preserve the signed judgment, but never embed a missing, expired or
    # swapped receipt. The other round and the intentional export still work.
    if images:
        def update(assignments):
            sql(f"UPDATE outputs SET {assignments} WHERE run_id='{rid}' AND drive_round=1")
        update("drive_round=3")
        assert b"Proof unavailable" in request(path, raw=True)[1]
        sql(f"UPDATE outputs SET drive_round=1,bytes=bytes||'x'::bytea WHERE run_id='{rid}' AND drive_round=3")
        assert b"Proof unavailable" in request(path + "?download=true", raw=True)[1]
        update("expires_at=now()-interval '1 second'")
        for suffix in ("", "?download=true"):
            stale = request(path + suffix, raw=True)[1]
            assert b"Proof expired" in stale and b"Live drive failed" in stale
            assert b"drive-2-estimate.png" in stale
            assert base64.b64encode(images[0]) not in stale
            if suffix:
                assert base64.b64encode(images[1]) in stale
            else:
                assert before["drive"]["proofs"][0]["id"].encode() not in stale
        assert cli.read_bytes() == offline
        print("✓ Proof hashes and rounds enforced, expired files omitted, earlier offline copy retained", flush=True)

    check_clock_boundaries(sql, request, rid, path)

    # Current shared records may be edited without changing this evidence.
    sql(f"""UPDATE documents SET title='New private title',body='New private content',revision=revision+1 WHERE id='{conclusion["doc_id"]}';
        UPDATE projects SET environment_revision=environment_revision+1 WHERE id='{pid}';
        UPDATE flags SET title='Updated flag name', resolved=true WHERE id='{flag}';
        INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,worktree)
        SELECT conversation_id,'build','fresh private work','verified',dev,verify,worktree FROM runs WHERE id='{rid}'""")
    stale = request(path, raw=True)[1]
    assert heading in stale
    assert all(label in stale for label in labels)
    assert b"New private title" not in stale and b"Updated flag name" not in stale
    assert b"guide has changed" in stale and b"New private content" not in stale and b"resolved" in stale
    assert b"target has changed" in stale and b"changed the worktree" in stale and b"fresh private" not in stale

    # An untrusted narrative cannot break out of a text node.
    hostile = '</p><img src="https://invalid.test/" onerror="alert(1)"><script>alert(2)</script>'
    sql(f"""UPDATE runs SET delivery=jsonb_set(delivery,'{{conclusion,summary}}',to_jsonb('{hostile}'::text))
            WHERE id='{rid}'""")
    for suffix in ("", "?download=true"):
        escaped = request(path + suffix, raw=True)[1]
        assert b"&lt;script&gt;" in escaped and b"<script" not in escaped and hostile.encode() not in escaped
    sql(f"""UPDATE runs SET delivery=jsonb_set(delivery,'{{rounds,1,verdict}}','"stalled"') WHERE id='{rid}'""")
    request(path, status=404)
    sql(f"""UPDATE runs SET delivery=jsonb_set(delivery,'{{rounds,1,verdict}}','"approved"') WHERE id='{rid}'""")
    request(path, raw=True)
    sql(f"DELETE FROM members WHERE login='local' AND project_id='{pid}'")
    request(path, status=404)
    request(path + "?download=true", status=404)
    print("✓ Edited documents, target and checkout drift, active membership and escaped narrative", flush=True)
