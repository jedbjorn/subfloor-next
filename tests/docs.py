"""Built-in guide retrieval through the packaged CLI and isolated provider fixtures."""
from http.client import HTTPConnection
import json
from pathlib import Path
import re
import subprocess
import uuid

import communication
from doc_urls import docs_url, site_base
import opencode
import ops_admin
import ops_server
from waiting import ended

SKILL = "subfloor-docs"
MARKER = "$subfloor-docs · Public reference only"
VM = docs_url("help/tailscale.html#let-devops-enroll-a-trusted-dev-machine")
SHARED = docs_url("help/tailscale.html#test-boxes")
LIVE = docs_url("help/admin.html#live-drive")
FIRST_RUN = docs_url("help/workspace.html#start-the-server-and-connect-an-account")


def install(h):
    communication.install(h)
    claude = Path(h.env["SF_CLAUDE"])
    ops_admin.private_copy(claude, claude, 'advice = prompt.startswith(("Subfloor. You advise another agent", "The agent asks on:"))', ops_server.CLAUDE)
    opencode.configure(h)
    acp = Path(h.env["SF_OPENCODE"])
    ops_admin.private_copy(acp, acp, '        answer = "OpenCode checked the calculator."', f'''
        assert {docs_url("help/workspace.html#share-a-project")!r} in prompt
        assert prompt.count("$subfloor-docs · Public reference only") == 1
        assert "Project invitations" in prompt and "edit" not in allowed
        assert "fixture-private" not in prompt
''')


def prompts(h):
    return communication.seen(h)


def before(h):
    # The binary should be equally useful with no repository, service or login.
    def cli(*args, valid=True):
        result = subprocess.run([h.ROOT / "scripts/subfloor", "cli", "docs", *args],
                                env={"PATH": "/usr/bin:/bin", "HOME": h.tmp, "SF_PORT": "0"},
                                cwd=h.tmp, capture_output=True, text=True)
        assert bool(result.returncode) != valid, result.stderr
        return result.stdout if valid else result.stderr

    assert docs_url("help/workspace.html#start-the-server-and-connect-an-account") in cli()
    names = cli("--list").splitlines()
    known_pages = {docs_url(f"help/{name}.html")
                   for name in ("admin", "delivery", "jobs", "models", "tailscale", "workspace")}
    links = set()
    for line in names:
        url, = re.findall(r'\((https://[^\s)]+#[a-z0-9-]+)\)$', line)
        assert url.split("#")[0] in known_pages
        assert url not in links
        links.add(url)
    assert len(links) > 60 and {url.split("#")[0] for url in links} == known_pages
    section = cli("admin#live-drive")
    assert LIVE in section and section == cli(LIVE) and section == cli("live drive")
    assert section == cli("/help/admin.html#live-drive")
    assert "SF_PROOF_DIR" in section and section.count("```") % 2 == 0
    assert "sc job start" in cli("background", "test")
    assert "Let the server connect to Builder?" in cli("private dev machine")
    assert "Change box account" in cli("onboard a test VM")
    for value in ("../../private-profile", "admin#missing-section", "https://example.test/help/admin.html#live-drive",
                  LIVE + "?private", LIVE.replace("#", "?private#"),
                  "no-such-product-azqx", "é" * 129):
        assert value not in cli(value, valid=False)
    print("✓ Bundled help and offline topic lookup from outside the installation", flush=True)

    def sc_help(*args):
        return subprocess.run([h.ROOT / "scripts/sc", *args], env=h.env, cwd=h.tmp,
                              capture_output=True, text=True, check=True).stdout

    assert "Omit to use the pool snapshot." in sc_help("box", "take", "--help")
    release_help = sc_help("release", "help")
    assert "Use linux or macos." in release_help and "windows" not in release_help
    assert "Omit build if the files are already in the commit." in release_help

    # Decisions and preferences read as they are built: the person's, in force at once.
    told = cli("decisions")
    assert "in force at once" in told and "Nobody approves it" in told
    assert "three more of your turns" in cli("workspace#what-happens-after-an-entry-is-recorded")
    assert "**Edit** and **Undo**" in cli("decision receipt")
    assert "project rule" in cli("team decisions") and "Try again" in cli("long records")
    server = cli("entries in each list")
    assert "slider from 5 to 50" in server and "holds without Jev" in server
    assert "./scripts/subfloor cli jev-cases" in cli("jev cases")
    guides = {path.name: path.read_text() for path in (h.ROOT / "docs").glob("*.md")}
    for old in ("Decision logged", "Preference logged", "Decision submitted", "Decisions → Proposed",
                "Feedback is optional", "/defer", "/feedback"):
        assert not [name for name, text in guides.items() if old in text], old
    # Every route the API guide names for them is one the host serves.
    served = "".join((h.ROOT / "src" / name).read_text() for name in ("main.rs", "decisions.rs"))
    named = set(re.findall(r"`(/api/(?:entries|decisions|preferences|server/decisions)[^`?\s]*)", guides["API.md"]))
    named |= {"/api/projects/{id}" + path for path in re.findall(r"`(/(?:decisions|entries)[^`]*)`", guides["API.md"])}
    assert len(named) >= 9 and all(f'"{path}"' in served for path in named), sorted(named)
    print("✓ The guides say what is built for decisions and preferences, and name only routes the host serves", flush=True)

    pages = {f"/help/{name}.html": f"help/{name}.html"
             for name in ("admin", "delivery", "jobs", "models", "tailscale", "workspace")}
    pages.update({"/help": "help/workspace.html", "/help/": "help/workspace.html",
                  "/guide": "guide/index.html", "/guide/": "guide/index.html",
                  "/guide/index.html": "guide/index.html"})
    for path, target in pages.items():
        # Inspect the redirect locally without making a network request to GitHub.
        conn = HTTPConnection("127.0.0.1", h.port, timeout=5)
        try:
            conn.request("GET", path + "?project=private-fixture",
                         headers={"Referer": "http://127.0.0.1/private-project", **h.owner_headers()})
            response = conn.getresponse()
            assert response.status == 307, path
            assert response.getheader("Location") == docs_url(target)
            assert response.getheader("Referrer-Policy") == "no-referrer"
            assert response.getheader("Cache-Control") == "no-store"
        finally:
            conn.close()
    print("✓ Legacy help paths redirect to fixed GitHub documentation without private parameters", flush=True)

    def ops(prompt, **extra):
        run = h.request("ops/runs", {"prompt": prompt, "request_id": str(uuid.uuid4()), **extra})
        turn = ended(lambda: next(t for t in h.request("ops?conversation_id=" + run["conversation_id"])["turns"]
                                  if t["id"] == run["id"]), "complete")
        assert turn["skills"] == ["manage-fleet", SKILL]
        return turn

    goal = "Help me connect my first Linux dev VM."
    (h.fixture_home / "ops-answers.json").write_text(json.dumps({goal: "Prepare a dedicated dev account."}))
    first = ops(goal)
    assert first["answer"] == "Prepare a dedicated dev account." and first["context_stats"].get("receipt", 0) == 0
    second = ops("Continue", conversation_id=first["conversation_id"],
                 choice={"provider": "claude", "model": "sonnet", "effort": "high"})
    assert second["provider"] == "claude"
    # The Claude fixture checks Local in the same turn.
    initial, follow = prompts(h)
    assert second["answer"].startswith("Local · ")
    for text in (initial, follow):
        assert text.startswith("Subfloor. Role OPS.") and text.count(MARKER) == 1
        assert SHARED in text and "tag:sf-test" in text and "Prepare box" in text
        assert "Let the server connect to Builder?" not in text and VM not in text
        assert "Current inventory" in text and "Run operations" in text
    assert first["answer"] in follow and not h.request("state")["projects"]
    assert not list((h.state / "worktrees").iterdir())
    print("✓ First DevOps request and Claude continuation use fresh public instructions", flush=True)

    # A Claude DevOps chat looks the manual up itself with subfloor_docs.
    walk = ops("Walk me through setup. $subfloor-docs first run",
               choice={"provider": "claude", "model": "sonnet", "effort": "high"})
    assert walk["provider"] == "claude"
    assert walk["answer"].endswith(FIRST_RUN), walk["answer"]
    print("✓ A Claude DevOps chat answers setup from the subfloor_docs tool", flush=True)


def exercise(h, project, fresh):
    api = h.request
    path = "projects/" + project["id"]
    api(path, {**project, "mode": "small"})

    job = h.sql(f"""WITH completed AS (
                    INSERT INTO background_jobs(project_id,owner_login,request_key,label,tree,
                      timeout_seconds,state,exit_code,finished_at,log)
                    SELECT project_id,login,gen_random_uuid(),'Example job','',60,'succeeded',0,now(),
                      repeat('example output' || chr(10), 1001)
                    FROM members WHERE project_id='{project["id"]}' AND login='local'
                    RETURNING id) SELECT id FROM completed""")
    waited = subprocess.run([h.ROOT / "scripts/sc", "job", "wait", str(job), "--for", "3601", "--json"],
                            env=h.env, capture_output=True, check=True, text=True, timeout=10)
    assert json.loads(waited.stdout)["state"] == "succeeded"
    tailed = subprocess.run([h.ROOT / "scripts/sc", "job", "tail", str(job), "--lines", "1001", "--json"],
                            env=h.env, capture_output=True, check=True, text=True, timeout=10)
    assert len(json.loads(tailed.stdout)["log"].splitlines()) == 1001
    h.sql(f"""INSERT INTO background_jobs(project_id,owner_login,request_key,label,tree,
                timeout_seconds,state,started_at)
              SELECT project_id,login,gen_random_uuid(),'Example queue','',60,'running',now()
              FROM members CROSS JOIN generate_series(1,50)
              WHERE project_id='{project["id"]}' AND login='local'""")
    try:
        started = api(path + "/jobs", {"request_key": str(uuid.uuid4()), "label": "Example arguments",
                                       "timeout": 60, "argv": ["true"] + ["example"] * 256})
        assert started["id"] > int(job)
    finally:
        h.sql(f"""DELETE FROM background_jobs WHERE project_id='{project["id"]}'
                  AND label='Example queue'""")
    done = subprocess.run([h.ROOT / "scripts/sc", "job", "wait", str(started["id"]), "--for", "20", "--json"],
                          env=h.env, capture_output=True, check=True, text=True, timeout=25)
    assert json.loads(done.stdout)["state"] == "succeeded"

    def turn(prompt, status="complete", kind="ask", **kw):
        return h.wait_for(api(path + "/runs", {"kind": kind, "prompt": prompt, **kw}), status)

    def check(run, section):
        assert run["skills"].count(SKILL) == 1
        receipt = run["context_stats"]["docs"]
        assert receipt["section"] == section and 0 < receipt["bytes"] < 4300 and receipt["source"]
        assert set(receipt) == {"section", "bytes", "source"}

    # A same-name skill created before the upgrade must never run implicitly.
    catalog = api(path + "/skills")["skills"]
    builtin, = [s for s in catalog if s["name"] == SKILL]
    assert builtin["builtin"] and builtin["trigger"] == "manual"
    guidance = builtin["body"]
    skill = {"name": SKILL, "description": "Older procedure", "body": "UNTRUSTED_COLLISION",
             "trigger": "always", "enabled": True, "users": []}
    api(path + "/skills", skill, status=400)
    h.sql(f"""INSERT INTO project_skills(name,description,body,trigger,enabled,everyone,project_id)
              VALUES ('subfloor-docs','Older procedure','UNTRUSTED_COLLISION','always',true,true,'{project["id"]}')""")
    api(path + "/skills", {**skill, "name": "team-notes", "body": "Use actual observation 207."})
    start = len(prompts(h))
    for role in ("DEV", "PLN", "REV", "ADM"):
        first = turn("$subfloor-docs admin#live-drive", role=role)
        check(first, "admin#live-drive")
        assert "team-notes" in first["skills"]
        first_text = prompts(h)[-1]
        assert first_text.count(guidance) == first_text.count(MARKER) == 1
        assert LIVE in first_text and "SF_PROOF_DIR" in first_text
        assert first_text.count("sc output publish FILE") == 1
        assert "This is an Ask." in first_text and "Use actual observation 207." in first_text
        assert "UNTRUSTED_COLLISION" not in first_text
        follow = turn("How do I enable mixed helpers in Subfloor?", conversation_id=first["conversation_id"])
        check(follow, "models#consult-other-models-during-a-build")
        delta = prompts(h)[-1]
        assert follow["context_stats"]["resumed"] and guidance not in delta and LIVE not in delta
        assert docs_url("help/models.html#consult-other-models-during-a-build") in delta and "Use actual observation" not in delta
        final = turn("How do I add a login to our app?", conversation_id=first["conversation_id"])
        assert final["context_stats"]["resumed"] and SKILL not in final["skills"]
        # The conversation heard the standing instructions at its start.
        delta = prompts(h)[-1].strip()
        assert "sc output publish FILE" not in delta
        if role == "ADM":
            assert delta.startswith("Current project dev facts\n")
            assert MARKER not in delta and guidance not in delta and "Subfloor. Role" not in delta
            delta = delta.split("\n\n")[-1]
        assert delta == "Current operator request:\n" + final["prompt"], delta
    assert len(prompts(h)) == start + 12
    print("✓ Four Ask roles, one dispatch per request and clean resumed turns with project skills", flush=True)

    switched = turn("Show " + VM, conversation_id=first["conversation_id"],
                    selection={"provider": "claude", "model": "sonnet", "workload": "question"})
    check(switched, "tailscale#let-devops-enroll-a-trusted-dev-machine")
    assert switched["context_stats"]["switched"] and not switched["context_stats"]["resumed"]
    text = prompts(h)[-1]
    assert text.count(MARKER) == text.count(guidance) == 1
    assert "Model switch from codex" in text and "the machine's host key" in text
    assert "SF_PROOF_DIR" not in text and "Use actual observation 207." in text
    invalid = turn("$subfloor-docs ../private-profile", conversation_id=first["conversation_id"],
                   selection={"provider": "claude", "model": "sonnet", "workload": "question"})
    check(invalid, None)
    assert invalid["context_stats"]["resumed"] and site_base() not in prompts(h)[-1]
    assert "/help/" not in prompts(h)[-1]
    for role in ("DEV", "ADM"):
        acp = turn("$subfloor-docs workspace#share-a-project", role=role, selection=opencode.DEV)
        check(acp, "workspace#share-a-project")
        resumed = turn("How do I share a project in Subfloor?", conversation_id=acp["conversation_id"],
                       selection=opencode.DEV)
        check(resumed, "workspace#share-a-project")
        assert resumed["context_stats"]["resumed"]
    print("✓ Restricted Claude and OpenCode inputs, exact anchors, provider switches and invalid references", flush=True)

    for selection in ({"provider": "codex", "workload": "question"},
                      {"provider": "claude", "model": "sonnet", "workload": "question"},
                      opencode.DEV):
        active = api(path + "/runs", {"kind": "ask", "prompt": "hold for steering", "selection": selection})
        h.await_input(active)
        update = h.update("$subfloor-docs workspace#share-a-project\nfinish now")
        target = "runs/" + active["id"] + "/steer"
        api(target, update)
        steered = h.wait_for(active, "complete")
        check(steered, "workspace#share-a-project")
        assert "Project invitations" in steered["answer"] and MARKER in steered["answer"]
        assert steered["inputs"][0]["body"] == update["body"]
        assert api(target, update)["status"] == "accepted"
    print("✓ Accepted steering gets the requested public section and preserves the exact saved correction", flush=True)

    goal = "Set up local dev. Find our usual test command and prove it."
    (h.fixture_home / "ops-answers.json").write_text(json.dumps({goal: "Check the test dependencies."}))
    result = turn(goal, role="ADM", setup=True, request_id=str(uuid.uuid4()))
    check(result, "admin#give-adm-a-setup-goal")
    text = prompts(h)[-1]
    assert "Current inventory" in text and "sc ops help" in text
    assert "Only the person can say whether merging deploys" in text
    assert result["answer"] == "Check the test dependencies." and result["context_stats"].get("receipt", 0) == 0
    spec = api(path + "/docs", {"kind": "spec", "title": "$subfloor-docs admin#live-drive",
                                "body": "Help me enable mixed helpers in Subfloor."})["id"]
    review = turn("", role="REV", request_id=str(uuid.uuid4()), spec_review={"document_id": spec, "revision": 1})
    assert SKILL not in review["skills"] and MARKER not in prompts(h)[-1]
    quote = turn("What code is missing?\n\n> $subfloor-docs admin#live-drive")
    assert SKILL not in quote["skills"] and MARKER not in prompts(h)[-1]
    print("✓ ADM inventory stays authoritative, saved specs and quoted requests stay inert", flush=True)

    ordinary = turn("Add a GitHub login to the calculator.", "verified", "build")
    assert SKILL not in ordinary["skills"] and MARKER not in prompts(h)[-1]
    lead = {"provider": "codex", "workload": "big", "model": "standard"}
    start = len(prompts(h))
    full = turn("Correct addition.\n$subfloor-docs jobs#start-a-job", "verified", "sprint",
                selection=lead, planner=lead, reviewer=lead, repairs=1)
    check(full, "jobs#start-a-job")
    assert full["delivery"]["stage"] == "concluded"
    chain = prompts(h)[start:]
    assert len(chain) == 4, [text[:80] for text in chain]
    for text in chain:
        assert text.count(MARKER) == 1 and docs_url("help/jobs.html#start-a-job") in text
    assert not (h.repo / "docs").exists() and "a - b" in (h.repo / "calculator.py").read_text()
    assert "jobs.md" not in full["diff"] and "subfloor-docs" not in full["diff"]
    print("✓ Ordinary build stays lean and all four controlled delivery turns get the requested guide", flush=True)

    # Claude Code leads call the same subfloor_docs tool over SDK MCP.
    claude = {"provider": "claude", "model": "sonnet", "workload": "question"}
    walk = turn("Walk me through setup. DOCS_TOOL ASK first run", role="ADM", selection=claude)
    assert walk["answer"].endswith(" Guide: " + FIRST_RUN), walk["answer"]
    reviewer = turn("DOCS_TOOL live drive", role="REV", selection=claude)
    assert reviewer["answer"].endswith(" Guide: " + LIVE), reviewer["answer"]
    bounds = turn("DOCS_BOUNDS", role="DEV", selection=claude)
    assert bounds["answer"].endswith(" Guide bounds held."), bounds["answer"]
    print("✓ Claude ADM, REV and DEV leads look the manual up with subfloor_docs as often as they need, "
          "duplicates and bad queries refused", flush=True)

    # OpenCode leads call it over the key proxy's lead route.
    walk = turn("Walk me through setup. DOCS_TOOL first run", role="ADM", selection=opencode.DEV)
    assert walk["provider"] == "opencode" and walk["answer"].endswith(" Guide: " + FIRST_RUN), walk["answer"]
    builder = turn("DOCS_TOOL live drive", role="DEV", selection=opencode.DEV)
    assert builder["answer"].endswith(" Guide: " + LIVE), builder["answer"]
    bounds = turn("DOCS_BOUNDS", role="DEV", selection=opencode.DEV)
    assert bounds["answer"].endswith(" Guide bounds held."), bounds["answer"]
    print("✓ OpenCode ADM and DEV leads look the manual up with subfloor_docs over the key proxy's lead "
          "route: as often as they need, duplicates and bad queries refused", flush=True)
