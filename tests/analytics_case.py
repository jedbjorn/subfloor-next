"""Small synthetic replay inspired by public v1 PR #1842.

The fixture implements only the project-qualified session identity requirement.
The repository, session rows, role replies and all execution are disposable.
"""
import json
from pathlib import Path
import shutil

REQUEST = "Keep token analytics sessions distinct across projects."
FEATURE = "Subfloor Manager · Token analytics"
SPEC_TITLE = "Count sessions per project"
SPEC = f"""# {SPEC_TITLE}
Keep separate installations' sessions distinct even when their harness references match. Identify sessions by project, harness and reference. Count each project session once and sum its input and output tokens. Preserve the existing cross-project total.

In this fixture Atlas API has 2 sessions and 30,000 tokens. Studio Web has 2 sessions and 18,000 tokens. The all-project view must show 4 sessions and 48,000 tokens. Verify both project rows and the overall total with a regression check and a real request to the local dashboard."""
DOC_TITLE = "Cross-project token analytics"
FLAG = "Clarify the session count label"
CHECK = "python3 -B test_analytics.py"
SOURCE = "https://github.com/jedbjorn/subfloor/pull/1842"
ROWS = [
    dict(project="Atlas API", harness="codex", session="session-42", input=14200, output=3800),
    dict(project="Atlas API", harness="claude", session="session-17", input=9800, output=2200),
    dict(project="Studio Web", harness="codex", session="session-42", input=9100, output=2900),
    dict(project="Studio Web", harness="claude", session="session-88", input=5200, output=800),
]
BASELINE = '''def summarize(rows):
    sessions = {}
    for row in rows:
        key = (row["harness"], row["session"])
        sessions.setdefault(key, row)
    amounts = [row["input"] + row["output"] for row in sessions.values()]
    return {"sessions": len(sessions), "tokens": sum(amounts)}
'''
FIRST = '''def summarize(rows):
    sessions = {}
    for row in rows:
        key = (row["harness"], row["session"])
        sessions.setdefault(key, row)

    projects = {}
    for row in sessions.values():
        project = projects.setdefault(row["project"], {"sessions": 0, "tokens": 0})
        project["sessions"] += 1
        project["tokens"] += row["input"] + row["output"]

    return {
        "sessions": len(sessions),
        "tokens": sum(project["tokens"] for project in projects.values()),
        "projects": projects,
    }
'''
REPAIRED = FIRST.replace('key = (row["harness"], row["session"])',
                         'key = (row["project"], row["harness"], row["session"])')
TEST = '''import json
from analytics import summarize
from pathlib import Path

rows = json.loads(Path("sessions.json").read_text())
# Repeat an observation from one project. Its session must still count once.
rows.append(rows[0].copy())
result = summarize(rows)
expected = {
    "sessions": 4,
    "tokens": 48000,
    "projects": {
        "Atlas API": {"sessions": 2, "tokens": 30000},
        "Studio Web": {"sessions": 2, "tokens": 18000},
    },
}
for name, row in result["projects"].items():
    label = "session" if row["sessions"] == 1 else "sessions"
    print(f'{name}: {row["sessions"]} {label} · {row["tokens"]:,} tokens')
print(f'All projects: {result["sessions"]} sessions · {result["tokens"]:,} tokens')
assert result == expected, "Expected 4 sessions and 48,000 tokens across both projects"
print("PASS: project-qualified sessions, distinct harnesses, repeated observation")
'''
DASHBOARD = '''from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import json
from analytics import summarize

def page():
    data = summarize(json.loads(Path("sessions.json").read_text()))
    project_rows = []
    for name in ("Atlas API", "Studio Web"):
        row = data.get("projects", {}).get(name, {"sessions": 0, "tokens": 0})
        width = 100 * row["tokens"] / max(1, data["tokens"])
        label = "session" if row["sessions"] == 1 else "sessions"
        project_rows.append(f"""
        <div class="project" data-project="{name}" data-sessions="{row['sessions']}" data-tokens="{row['tokens']}">
          <div class="project-name"><span class="dot"></span>{name}<small>{row['sessions']} {label}</small></div>
          <div class="track"><div class="fill" style="width:{width:.1f}%"></div></div>
          <strong>{row['tokens']:,}</strong>
        </div>""")
    return """<!doctype html><html lang="en"><head><meta charset="utf-8">
    <meta name="viewport" content="width=device-width,initial-scale=1"><title>Token analytics</title>
    <style>
    *{box-sizing:border-box}
    body{margin:0;background:#111720;color:#eef3fc;font:16px system-ui,sans-serif}
    header{height:56px;padding:0 32px;display:flex;align-items:center;gap:12px;border-bottom:1px solid #2b3648}
    .mark{width:24px;height:24px;border-radius:6px;background:#3478db;display:grid;place-items:center;font-size:15px}
    header strong{font-size:18px} header span:last-child{margin-left:auto;color:#a6bad6;font-size:14px}
    main{padding:20px 32px 26px}
    .intro{display:flex;align-items:flex-end;justify-content:space-between;margin-bottom:18px}
    .intro h1{font-size:28px;letter-spacing:-.7px;margin:0 0 4px} p{margin:0;color:#9daec6;font-size:14px}
    .scope{background:#1b2638;border:1px solid #334661;border-radius:6px;padding:7px 12px;color:#c3d6f8;font-size:13px}
    .cards{display:grid;grid-template-columns:1.55fr 1fr 1fr;gap:12px;margin-bottom:18px}
    .card{padding:12px 17px;border-radius:9px;border:1px solid #344057;background:#192333}
    .card:first-child{background:#18335a;border-color:#37629f}
    .card span{display:block;color:#aebfd8;font-size:13px;margin-bottom:1px}
    .card b{font-size:32px;letter-spacing:-1px;font-weight:650;font-variant-numeric:tabular-nums}
    .usage{padding:13px 18px 15px;border:1px solid #344057;border-radius:9px;background:#17202e}
    .usage h2{font-size:15px;margin:0 0 11px;font-weight:600}
    .project{display:grid;grid-template-columns:175px minmax(0,1fr) 78px;align-items:center;gap:14px;min-height:44px}
    .project+.project{border-top:1px solid #2a3749}
    .project-name{font-weight:600;font-size:15px}
    .dot{display:inline-block;background:#5d9bff;border-radius:50%;width:8px;height:8px;margin-right:8px;vertical-align:1px}
    .project-name small{display:block;font-weight:400;color:#a8b8cf;font-size:12px;margin-left:16px}
    .track{height:9px;background:#273448;border-radius:9px;overflow:hidden}
    .fill{height:100%;border-radius:9px;background:#5d9bff}
    .project:nth-child(3) .fill,.project:nth-child(3) .dot{background:#8aa9dc}
    .project strong{text-align:right;font-size:18px;font-variant-numeric:tabular-nums}
    </style></head><body>
    <header><span class="mark">▰</span><strong>Subfloor Manager</strong><span>Replay fixture · 2 projects</span></header>
    <main><div class="intro"><div><h1>Token analytics</h1><p>Input and output tokens by project</p></div><div class="scope">All projects</div></div>
    """ + f"""<div class="cards">
    <div class="card"><span>Total tokens</span><b id="tokens">{data['tokens']:,}</b></div>
    <div class="card"><span>Sessions</span><b id="sessions">{data['sessions']}</b></div>
    <div class="card"><span>Projects</span><b>2</b></div></div>
    <section class="usage"><h2>Usage by project</h2>{''.join(project_rows)}</section></main></body></html>"""

class Dashboard(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass
    def do_GET(self):
        if self.path != "/analytics":
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(page().encode())

if __name__ == "__main__":
    HTTPServer(("127.0.0.1", 8090), Dashboard).serve_forever()
'''
FIREFOX = bool(shutil.which("firefox", path="/usr/local/bin:/usr/bin:/bin"))
DRIVE = r'''set -eu
python3 -B dashboard.py &
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
url='http://127.0.0.1:8090/analytics'
curl -fs --retry 5 --retry-connrefused --retry-delay 1 "$url" > "$TMPDIR/page"
printf 'GET /analytics → HTTP 200\n'
python3 -B - "$TMPDIR/page" <<'PYTHON'
from html.parser import HTMLParser
from pathlib import Path
import sys
class Analytics(HTMLParser):
    def __init__(self):
        super().__init__()
        self.field = ""
        self.values = {}
        self.projects = {}
    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "b" and attrs.get("id") in ("sessions", "tokens"):
            self.field = attrs["id"]
        if "data-project" in attrs:
            self.projects[attrs["data-project"]] = (int(attrs["data-sessions"]), int(attrs["data-tokens"]))
    def handle_data(self, data):
        if self.field:
            self.values[self.field] = int(data.replace(",", ""))
            self.field = ""
view = Analytics()
view.feed(Path(sys.argv[1]).read_text())
for name, (sessions, tokens) in view.projects.items():
    label = "session" if sessions == 1 else "sessions"
    print(f"{name}: {sessions} {label} · {tokens:,} tokens")
print(f"Dashboard · {view.values['sessions']} sessions · {view.values['tokens']:,} tokens")
correct = view.values == {"sessions": 4, "tokens": 48000} and view.projects == {
    "Atlas API": (2, 30000), "Studio Web": (2, 18000)}
Path(sys.argv[1] + ".result").write_text("pass" if correct else "fail")
PYTHON
firefox --headless --window-size 940,440 --screenshot "$SF_PROOF_DIR/analytics.png" "$url" > "$TMPDIR/browser" 2>&1
grep -qx 'pass' "$TMPDIR/page.result"
'''

def seed(repo):
    for name, body in (("analytics.py", BASELINE), ("dashboard.py", DASHBOARD),
                       ("sessions.json", json.dumps(ROWS, indent=2))):
        (repo / name).write_text(body)

def build(repairing, prompt):
    source = Path("analytics.py")
    if repairing:
        assert source.read_text() == FIRST and "Qualify each session by project" in prompt
        source.write_text(REPAIRED)
        return "Updated the session identity to include project, harness and reference. The same regression check now covers both projects."
    assert REQUEST in prompt and source.read_text() == BASELINE
    source.write_text(FIRST)
    Path("test_analytics.py").write_text(TEST)
    return "Added project-level usage totals and a regression check covering shared session references."

def review(prompt, scope):
    candidate = Path("candidate/analytics.py").read_text()
    if prompt.startswith("Subfloor. Role PLN. Planning."):
        assert candidate == BASELINE
        return json.dumps(dict(feasible=True, spec=SPEC, estimate_minutes=[1, 3],
                               reason="The sample dashboard reads the same session aggregator as the regression test."))
    evidence = json.loads(prompt.split("\nHost dev evidence: ")[1].splitlines()[0])
    fixed = candidate == REPAIRED
    assert scope["spec"] == SPEC and evidence["passed"] == fixed
    expected = "Dashboard · 4 sessions · 48,000 tokens" if fixed else "Dashboard · 3 sessions · 36,000 tokens"
    assert evidence["drive"]["passed"] == fixed and expected in evidence["drive"]["log"]
    proof, = evidence["drive"]["proofs"]
    assert Path("proofs", proof["name"]).read_bytes().startswith(b"\x89PNG")
    if prompt.startswith("Subfloor. Role PLN. Conclusion."):
        assert fixed and '"verdict":"approved"' in prompt
        return json.dumps(dict(({"left": ""} if "sc conclude built" in prompt else {}),
            summary="Both projects now count their own sessions. The dashboard shows 4 sessions and 48,000 tokens. The first build missed a 12,000-token Studio Web session because Atlas API used the same ID. The regression test and the running dashboard now agree.",
            docs=f"# {DOC_TITLE}\nSession identity now includes the project, harness and session reference. A repeated observation of one session still counts once. In the replay, Atlas API contributes 30,000 tokens and Studio Web contributes 18,000 tokens."))
    assert prompt.startswith("Subfloor. Role REV.")
    if fixed:
        assert Path("repair.patch").is_file()
        return json.dumps(dict(verdict="approved",
            evidence="Atlas API shows 30,000 tokens and Studio Web shows 18,000. Repeating a record still counts that session once. Both the regression test and the running dashboard passed on the repaired build."))
    assert candidate == FIRST
    return json.dumps(dict(verdict="changes_requested",
        evidence="The dashboard and regression test both lose Studio Web's shared Codex session. Totals are 3 sessions and 36,000 tokens instead of 4 and 48,000.",
        findings=[dict(severity="high", title="Qualify each session by project",
                       body="Include the project in the deduplication key alongside the harness and session reference. Rerun the same checks."),
                  dict(severity="low", title=FLAG,
                       body="Consider labeling the count Project sessions so the scope is clearer in an all-project view.")]))
