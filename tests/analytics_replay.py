"""Generate the public, synthetic replay of the v1 token analytics requirement.

Run SF_SCREENSHOTS=/tmp/replay python3 -B tests/integration.py --analytics-replay
to export the actual V2 report and its browser captures. No provider is called.
"""
import base64
import os
from pathlib import Path
import subprocess
import analytics_case as case


def prepare(repo):
    case.seed(repo)


def exercise(h):
    root = h.repo
    assert case.FIREFOX, "Firefox is needed to capture the real dashboard"
    project = h.request("projects", {"name": "Subfloor Manager", "path": str(root), "verify": case.CHECK})
    pid = project["id"]
    url = f"projects/{pid}"
    h.request(url, {**project, "mode": "small"})
    target = h.request(url + "/environments")["environments"][0]
    h.request(url + "/environments", {"action": "configure", "id": target["id"],
        "revision": target["settings_revision"], "verify": case.CHECK, "activate": True,
        "packs": [], "live_drive": case.DRIVE})
    feature = h.request(url + "/features", {"title": case.FEATURE, "status": "next",
        "criteria": "Atlas API: 2 sessions and 30,000 tokens. Studio Web: 2 sessions and 18,000 tokens. "
                    "Across both projects: 4 sessions and 48,000 tokens, even with one shared harness reference."})
    choice = {"provider": "codex", "workload": "big", "model": "standard"}
    turn = h.request(url + "/runs", {"kind": "sprint", "prompt": case.REQUEST,
        "selection": {"provider": "claude", "workload": "medium", "model": "sonnet"},
        "planner": choice, "reviewer": choice, "live_drive": True, "feature_id": feature["id"]})
    rid = turn["id"]
    run = h.wait_for(turn, "verified", timeout=60)
    before, after = run["delivery"]["rounds"]
    assert run["delivery"]["stage"] == "concluded"
    assert before["check"] == "failed" and not before["drive"]["passed"]
    assert after["check"] == "passed" and after["drive"]["passed"]
    assert before["tree"] != after["tree"]
    for row, total, studio in ((before, "3 sessions · 36,000 tokens", "1 session · 6,000 tokens"),
                               (after, "4 sessions · 48,000 tokens", "2 sessions · 18,000 tokens")):
        log = row["drive"]["log"]
        assert all(text in log for text in ("Atlas API: 2 sessions · 30,000 tokens", studio, total))
    plan = h.request(url + "/plan")
    flag, = before["flags"]
    assert next(f for f in plan["flags"] if f["id"] == flag)["title"] == case.FLAG
    path = f"runs/{rid}/report"
    _, offline = h.request(path + "?download=true", raw=True)
    for i, round_ in enumerate((before, after), 1):
        proof, = round_["drive"]["proofs"]
        _, png = h.request("outputs/" + proof["id"], raw=True)
        assert png.startswith(b"\x89PNG")
        article = offline.split(f'<article id="round-{i}">'.encode())[1].split(b"</article>")[0]
        assert base64.b64encode(png) in article
    assert b'/api/' not in offline and rid.encode() not in offline
    assert b"48,000" in offline and b"36,000" in offline and b"Live drive passed" in offline
    assert (root / "analytics.py").read_text() == case.BASELINE, "The original repository was changed"
    folder = Path(os.environ.get("SF_SCREENSHOTS") or h.state)
    folder.mkdir(exist_ok=True, parents=True)
    sample = folder / "sprint-sample.html"
    label = ('<p class="note"><strong>Subfloor v1 replay · Sprint #38, work unit #171</strong><br>'
             'Feature #103 · Subfloor Manager, spec #284 · <code>' + case.SOURCE + '</code><br>'
             'This simulation uses sample data, scripted agents and a deliberate first-round failure. '
             'Subfloor Next ran both builds, the checks and the Firefox captures.</p>')
    example = offline.decode().replace("</header>", "</header>" + label, 1)
    example = example.replace("Private · Offline copy", "Example · Offline copy")
    example = example.replace("Private sprint report", "Subfloor Next · Example sprint report")
    sample.write_text(example)
    subprocess.run(["node", "tests/report.mjs", str(h.port), rid, str(sample), "2"], check=True)
    if os.environ.get("SF_SCREENSHOTS"):
        import json
        subprocess.run(["node", "tests/browser.mjs", str(h.port), "--report-ui",
                        json.dumps({"project": pid, "run": rid, "analytics": True})], check=True)
    print("✓ Replay of v1 PR #1842: failed candidate and repaired project-qualified session counts; real browser proof", flush=True)
