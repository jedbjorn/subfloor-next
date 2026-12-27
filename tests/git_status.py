"""Whether work reached GitHub, run via integration.py --git-status.

Projects connect by themselves from their checkout's remote, a chat says how
its pull requests stand, and Check in lists what is open. The gh fixture
(github_pr.py) stands in for GitHub: can-push.json says what the sign-in may
use, open-pulls.json what is open there. Then the page (git_status.mjs)."""
import json
import subprocess
import time
import uuid

import git_push
from pr_watch import until

REPO = git_push.REPO
SCALE = 0.02
SECRET = "made-up-" + uuid.uuid4().hex


def install(h):
    h.env["SF_PR_WATCH_SCALE"] = str(SCALE)


def exercise(h, project, fresh):
    api, sql, root = h.request, h.sql, h.state.parent
    calls = root / "github-calls.log"
    may, opened = root / "can-push.json", root / "open-pulls.json"

    def git(repo, *args):
        return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, text=True).stdout.strip()

    def github(pid, **kwargs):
        rows = api("state?project=" + pid, **kwargs)["projects"]
        return next(p for p in rows if p["id"] == pid)["github"]

    def becomes(pid, what, **kwargs):
        try:
            return until(lambda: (g := github(pid)) and all(g.get(k) == v for k, v in kwargs.items()) and g, what=what)
        except AssertionError as e:
            raise AssertionError(f"{e}: {github(pid)}") from e

    def asked():
        return calls.read_text().splitlines() if calls.exists() else []

    def add(name, remote=None):
        repo = root / name
        subprocess.run(["git", "init", "-q", str(repo)], check=True)
        (repo / "notes.md").write_text(name + "\n")
        git(repo, "add", ".")
        git(repo, "-c", "user.name=Example", "-c", "user.email=example@example.com", "commit", "-qm", "Start")
        if remote:
            git(repo, "remote", "add", "origin", remote)
        return repo, api("projects", {"path": str(repo)})["id"]

    # ---------------------------------------------- connecting by themselves
    pid, other = project["id"], fresh["id"]
    may.write_text(json.dumps({"example/ledger": "example/ledger", "example/readonly": "", "example/renamed": "example/new-name"}))
    assert becomes(pid, "no remote", reason="no_remote") == {
        "repository": "", "adopted": False, "found": "", "disconnected": False, "reason": "no_remote"}
    # In any form, and without what else is in the address.
    _, https = add("ledger", f"https://someone:{SECRET}@github.com/example/ledger.git")
    now = becomes(https, "a new project connects", repository="example/ledger")
    assert now["adopted"] and now["found"] == "example/ledger", now
    saved = api(f"projects/{https}/github")
    assert (saved["revision"], saved["ci"], saved["required"]) == (1, "off", []), saved
    assert api(f"projects/{https}/merge-settings")["merge_deploys"] is None
    assert SECRET not in sql("SELECT to_jsonb(p)::text FROM projects p") + (root / "daemon.log").read_text(errors="replace")
    assert SECRET not in json.dumps(api("state?project=" + https))
    _, ssh = add("renamed", "git@github.com:Example/renamed.git")
    becomes(ssh, "the name GitHub has now", repository="example/new-name")
    _, readonly = add("readonly", "ssh://git@github.com/example/readonly")
    assert becomes(readonly, "no push access", reason="no_access")["found"] == "example/readonly"
    _, unseen = add("unseen", "https://github.com/example/unseen")
    becomes(unseen, "not visible", reason="no_access")
    count = len(asked())
    _, elsewhere = add("elsewhere", "https://gitlab.example.test/example/ledger.git")
    becomes(elsewhere, "not GitHub", reason="no_remote")
    assert len(asked()) == count, "GitHub was asked about a remote elsewhere"
    print("✓ A new project connects from an https or ssh remote it may push to; the rest say why, and no address leaks", flush=True)

    # Not signed in, then unreachable, then back: looked at again when opened, not all the time.
    (root / "gh-no-login").touch()
    later_repo, later = add("later", "https://github.com/example/later")
    becomes(later, "signed out", reason="signed_out")
    (root / "github-down").touch()
    (root / "gh-no-login").unlink()
    becomes(later, "unreachable", reason="unreachable")
    count = len(asked())
    for _ in range(5):
        github(later)
    assert len(asked()) <= count + 1, asked()[count:]
    may.write_text(json.dumps({**json.loads(may.read_text()), "example/later": "example/later"}))
    (root / "github-down").unlink()
    becomes(later, "connected once GitHub is back", repository="example/later")

    # A person's word stays: disconnected, or another repository than the remote says.
    api(f"projects/{later}/github", {"revision": 1, "repository": "", "ci": "off", "required": []})
    assert github(later)["reason"] == "disconnected"
    git(later_repo, "remote", "set-url", "origin", "https://github.com/example/ledger")
    time.sleep(4 * SCALE * 60)
    assert github(later)["repository"] == "" and github(later)["reason"] == "disconnected"
    git(root / "ledger", "remote", "set-url", "origin", "https://github.com/example/renamed")
    time.sleep(4 * SCALE * 60)
    assert github(https)["repository"] == "example/ledger"

    # A shared project: a member can change the checkout's remote, and nothing comes of it.
    shared_repo, shared = add("shared", "https://github.com/example/shared")
    becomes(shared, "no access yet", reason="no_access")
    for id in (shared, https):
        api(f"projects/{id}/members", {"login": h.USER, "role": "admin" if id == shared else "user"})
        for invitation in api("state", remote=h.USER)["invitations"]:
            api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    git(shared_repo, "remote", "set-url", "origin", "https://github.com/example/ledger")
    time.sleep(4 * SCALE * 60)
    github(shared, remote=h.USER)
    time.sleep(1)
    assert github(shared)["found"] == "example/shared" and github(shared)["repository"] == ""

    # The update: projects from before it connect in the background after the start.
    old_repo, old = add("old")
    becomes(old, "no remote", reason="no_remote")
    git(old_repo, "remote", "add", "origin", "https://github.com/example/ledger")
    h.stop()
    subprocess.run(["true"], check=True)
    h.launch()
    until(lambda: sql(f"SELECT repository FROM github_projects WHERE project_id='{old}'") == "example/ledger",
          what="connected after a start")
    assert sql(f"SELECT repository FROM github_projects WHERE project_id='{later}'") == ""
    print("✓ Later tries, a disconnect that stays, a kept connection, a shared project and a start after the update", flush=True)

    # ------------------------------------------------------------- the chats
    def chat(title, where=pid, login="local", minutes=5, status="verified", diff="x", kind="build"):
        return sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role,lane,updated_at)
              VALUES('{where}','{login}','{title}','DEV',1,now()-interval '{minutes} minutes') RETURNING id)
            INSERT INTO runs(conversation_id,kind,prompt,answer,status,created_at,finished_at,dev,verify,diff)
              SELECT id,'{kind}','{title}','Done.','{status}',now()-interval '{minutes + 5} minutes',
                CASE WHEN '{status}'<>'running' THEN now()-interval '{minutes} minutes' END,'Local','','{diff}' FROM c
            RETURNING conversation_id||' '||id""").splitlines()[0].split()

    def pull(run, number, state="open", draft=False, reviewed=True, ci="green", failing=(), moved=False,
             mergeable=None, problem=None, where=pid, title=None):
        tree, head = "1" * 40, f"{number:040x}"
        seen = "d" * 40 if moved else head
        checks = json.dumps({"total": 2, "done": 1 if ci == "pending" else 2, "failing": list(failing)})
        # These checks already came from the watcher. Without head_seen_at it
        # adopts the hour-old pull as new and replaces the scheduled read before
        # the list can use the checks. A missing pull still forces a fresh read.
        sql(f"""INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,pushed_tree,
                approved_tree,state,draft,opened_by,observed_head,ci_head,ci_state,ci_checks,mergeable_state,
                failure_class,failure_since,head_seen_at,next_poll_at,created_at)
              VALUES('{where}','{run}','{REPO}',{number},'sf/b{number}','{"2" * 40}','{head}','{tree}',
                {f"'{tree}'" if reviewed else 'NULL'},'{state}',{draft},'local','{seen}','{seen}','{ci}','{checks}',
                {f"'{mergeable}'" if mergeable else 'NULL'},{f"'{problem}'" if problem else 'NULL'},
                {'now()' if problem else 'NULL'},now(),now()+interval '1 day',now()-interval '1 hour'+interval '{number} seconds')""")
        if title:
            sql(f"""INSERT INTO branch_commits(run_id,position,project_id,repository,branch,base_sha,parent_sha,tree,head_sha,made_at,message)
                  VALUES('{run}',1,'{where}','{REPO}','sf/b{number}','{"2" * 40}','{"2" * 40}','{tree}','{head}',1700000000,'{title}')""")

    def chats(where=pid, **kwargs):
        return {c["title"]: c.get("git") for c in api("state?project=" + where, **kwargs)["conversations"]}

    # Real reviewed work, before there is a connection and after.
    turn = {"prompt": "Correct addition", "kind": "build", "selection": {"provider": "codex", "workload": "medium"},
            "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"}}
    run = h.wait_for(api(f"projects/{pid}/runs", turn), "verified")
    asking = h.wait_for(api(f"projects/{pid}/runs", {"kind": "ask", "prompt": "What does it add?"}), "complete")
    listed = {c["id"]: c for c in api("state?project=" + pid)["conversations"]}
    assert listed[run["conversation_id"]]["git"] == {"work": {"run": run["id"], "stands": "approved"}}, listed
    assert "git" not in listed[asking["conversation_id"]]
    # The same files on the default branch: merged, connected or not. No network.
    tree = run["delivery"]["rounds"][-1]["tree"]
    before, count = git(h.repo, "rev-parse", "HEAD"), len(asked())
    branch = git(h.repo, "symbolic-ref", "HEAD")
    merged = git(h.repo, "-c", "user.name=Example", "-c", "user.email=example@example.com",
                 "commit-tree", tree, "-p", before, "-m", "Merged by hand")
    git(h.repo, "update-ref", branch, merged)
    stands = lambda: chats()[listed[run["conversation_id"]]["title"]]["work"]["stands"]
    until(lambda: stands() == "merged", what="merged outside")
    # An older commit with those files is where the work went back to, not a merge.
    sql(f"UPDATE runs SET created_at=now()+interval '1 hour' WHERE id='{run['id']}'")
    assert stands() == "approved"
    sql(f"UPDATE runs SET created_at=now()-interval '1 hour' WHERE id='{run['id']}'")
    git(h.repo, "update-ref", branch, before)
    until(lambda: stands() == "approved", what="not merged any more")
    assert not [c for c in asked()[count:] if "calculator" in c]
    api(f"projects/{pid}/github", {"revision": 0, "repository": REPO, "ci": "off", "required": []})
    assert stands() == "approved" and github(pid) == {
        "repository": REPO, "adopted": False, "found": "", "disconnected": False}

    seeded = {
        "Add a tax rate": dict(number=101, title="Add a tax rate"),
        "Round to cents": dict(number=102, ci="red", failing=["Tests"], title="Round to cents"),
        "Sum by client": dict(number=103, draft=True, reviewed=False, ci="pending", title="Sum by client"),
        "Export as CSV": dict(number=104, state="merged", title="Export as CSV"),
        "Print layout": dict(number=105, state="closed", title="Print layout"),
    }
    for minutes, (title, facts) in enumerate(seeded.items(), 2):
        pull(chat(title, minutes=minutes)[1], **facts)
    several, first = chat("Split the invoice export", minutes=1)
    pull(first, 106, state="merged", title="Split the export")
    for number, facts in ((107, dict(ci="red", failing=["Lint"], title="Keep the old columns")),
                          (108, dict(mergeable="dirty", title="Name the files by month"))):
        sql(f"""INSERT INTO runs(conversation_id,kind,prompt,answer,status,created_at,finished_at,dev,verify,diff)
                VALUES('{several}','build','More','Done.','verified',now()-interval '{120 - number} seconds',now(),'Local','','x')""")
        again = sql(f"SELECT id FROM runs WHERE conversation_id='{several}' ORDER BY created_at DESC LIMIT 1")
        pull(again, number, **facts)
    chat("Fix the header", status="blocked", minutes=9)
    pull(chat("Speed up totals", status="blocked", minutes=8)[1], 109, title="Speed up totals")
    chat("Which currency is used?", kind="ask", diff="", minutes=10)
    now = chats()
    assert {t: (now[t]["pulls"][0]["number"], now[t]["pulls"][0]["state"]) for t in seeded} == {
        t: (f["number"], f.get("state", "open")) for t, f in seeded.items()}
    assert [p["number"] for p in now["Split the invoice export"]["pulls"]] == [108, 107, 106]
    red = now["Round to cents"]["pulls"][0]
    assert red["checks"] == {"state": "red", "total": 2, "done": 2, "failing": ["Tests"]} and red["title"] == "Round to cents"
    assert red["url"] == f"https://github.com/{REPO}/pull/102", red
    assert now["Which currency is used?"] is None
    assert now["Fix the header"] == {"work": {"run": now["Fix the header"]["work"]["run"], "stands": "changed"}}
    print("✓ A chat carries its pull requests, approved work without one, and what was merged by hand", flush=True)

    # -------------------------------------------------------------- Check in
    def nodes(*rows):
        return [{"number": n, "title": t, "isDraft": False, "headRefOid": head, "mergeStateStatus": merge,
                 "author": {"login": who}, "statusCheckRollup": checks and {"state": checks},
                 "latestOpinionatedReviews": {"nodes": [{"state": "APPROVED", "commit": {"oid": at}} for at in approved]}}
                for n, t, who, head, merge, checks, approved in rows]

    def there(rows, beyond=0, **more):
        opened.write_text(json.dumps({REPO: {"nodes": rows, "beyond": beyond}, **more}))

    def pulls(query="", **kwargs):
        rows = api("pull-requests?wait=true" + query, timeout=30, **kwargs)["projects"]
        return {p["id"]: p for p in rows}

    api(f"projects/{pid}/members", {"login": h.USER, "role": "user"})
    for invitation in api("state", remote=h.USER)["invitations"]:
        api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    theirs = chat("A private plan of theirs", login=h.USER)
    pull(theirs[1], 110, title="A private plan of theirs")
    head = lambda n: f"{n:040x}"
    rows = nodes((101, "Add a tax rate", "example", head(101), "CLEAN", "SUCCESS", []),
                 (102, "Round to cents", "example", head(102), "UNSTABLE", "FAILURE", []),
                 (103, "Sum by client", "example", "e" * 40, "BLOCKED", None, []),
                 (110, "Prices from a file", "example", head(110), "CLEAN", "SUCCESS", []),
                 (120, "Bump left-pad from 1.2.0 to 1.3.0", "dependabot", "f" * 40, "CLEAN", "SUCCESS", []),
                 (121, "Translate the menu", "teammate", "f" * 40, "CLEAN", "SUCCESS", ["f" * 40]),
                 (122, "Dark invoices", "teammate", "f" * 40, "BEHIND", None, ["a" * 40]))
    there(rows, beyond=4)
    found = pulls("&project=" + pid)
    mine = found[pid]
    assert list(found) == [pid] and mine["more"] == 4 and mine["problem"] is None and mine["read_at"], mine
    by = {p["number"]: p for p in mine["pulls"]}
    # Those the host opened a moment ago and GitHub's list has not: shown while the list is not whole.
    assert set(by) == {101, 102, 103, 107, 108, 109, 110, 120, 121, 122}, sorted(by)
    assert by[101]["conversation_id"] and by[101]["reviewed"], by[101]
    assert by[102]["checks"]["failing"] == ["Tests"], by[102]
    assert not by[103]["reviewed"] and by[103]["head_moved"]
    assert by[110]["conversation_id"] is None and by[110]["title"] == "Prices from a file"
    assert not by[120]["reviewed"] and by[120]["author"] == "dependabot" and by[121]["reviewed"]
    assert by[122]["reviewed"] and by[122]["head_moved"] and by[122]["mergeable"] == "behind"
    assert [w["run"] for w in mine["work"]] == [run["id"]], mine["work"]
    assert "private plan" not in json.dumps(found)
    seen = pulls("&project=" + pid, remote=h.USER)[pid]
    assert [(p["number"], p["conversation_id"]) for p in seen["pulls"] if p.get("conversation_id")] == [(110, theirs[0])]
    assert not seen["work"] and "Correct addition" not in json.dumps(seen)
    # The whole list, without some that were open here: gone from it, and read again.
    there(rows[:4])
    time.sleep(SCALE * 60 + .2)
    assert {p["number"] for p in pulls("&project=" + pid)[pid]["pulls"]} == {101, 102, 103, 110}
    until(lambda: sql("SELECT last_read_at IS NOT NULL FROM pull_requests WHERE number=107") == "t", what="read again")
    # These rows are set by hand: the watcher leaves them alone from here.
    time.sleep(.5)
    sql("UPDATE pull_requests SET next_poll_at=now()+interval '1 day',failure_class=NULL,failure_since=NULL")
    there(rows, beyond=4)
    time.sleep(SCALE * 60 + .2)
    pulls("&project=" + pid)
    print("✓ Check in has GitHub's open pull requests with what the host knows of its own, and nobody else's chats", flush=True)

    # All projects: the caller's, and nobody else's.
    every = pulls()
    assert {pid, other, https, ssh, readonly, shared, old} <= set(every)
    assert every[readonly]["github"]["reason"] == "no_access" and not every[readonly]["pulls"]
    assert set(pulls(remote=h.USER)) == {pid, https, shared}
    api("pull-requests?project=" + readonly, remote=h.USER, status=404)
    api("pull-requests?project=" + str(uuid.uuid4()), status=404)

    # GitHub away: the list stays, says since when, and nothing else waits for it.
    (root / "github-down").touch()
    time.sleep(SCALE * 60 + .2)
    first = api("pull-requests?project=" + pid)["projects"][0]
    assert first["reading"] and len(first["pulls"]) >= 7, first
    away = pulls("&project=" + pid)[pid]
    assert away["problem"]["kind"] == "unreachable" and away["read_at"] and away["problem"]["since"], away
    assert {p["number"] for p in away["pulls"]} >= {120, 121} and all(p["problem"] for p in away["pulls"])
    start = time.monotonic()
    api("check-in")
    assert time.monotonic() - start < 2
    (root / "github-down").unlink()
    there([], **{REPO: {"error": "NOT_FOUND"}})
    time.sleep(SCALE * 60 + .2)
    assert pulls("&project=" + pid)[pid]["problem"]["kind"] == "access_lost"
    there(rows, beyond=4)
    time.sleep(SCALE * 60 + .2)
    assert pulls("&project=" + pid)[pid]["problem"] is None
    # One question for a repository, however many look, and no change was ever sent.
    count = len([c for c in asked() if c == "POST graphql"])
    for _ in range(4):
        api("pull-requests?wait=true&project=" + pid, timeout=30)
    assert len([c for c in asked() if c == "POST graphql"]) <= count + 1
    assert not [c for c in asked() if c.split()[0] != "GET" and c not in ("POST graphql", "auth token github.com")], asked()
    print("✓ All projects are the caller's; GitHub away keeps the list and holds nothing up; one question per repository", flush=True)

    # -------------------------------------------------------------- the page
    chat("Read the notes", where=readonly)
    chat("Their own change", where=shared, login=h.USER)
    api(f"projects/{pid}", {**project, "name": "Calculator"})
    seen_by = {"pid": pid, "adopted": https, "off": readonly, "run": run["id"], "several": several,
               "socket": str(h.state / "proxy-port"), "host": h.HOST, "login": h.USER, "shared": shared}
    sql(f"UPDATE conversations SET title='Correct addition' WHERE id='{run['conversation_id']}'")
    # Exercise settled chats. An unseen result has its own activity mark
    # beside the Git icon until the person reads it.
    for pair in sql(f"""SELECT u.conversation_id||' '||u.id FROM unseen_results u
                        JOIN conversations c ON u.conversation_id=c.id
                        WHERE c.project_id='{pid}' AND c.owner_login='local'""").splitlines():
        chat_id, receipt = pair.split()
        api(f"conversations/{chat_id}/seen", {"results": [receipt]})
    subprocess.run(["node", "tests/git_status.mjs", str(h.port), json.dumps(seen_by)], check=True)
