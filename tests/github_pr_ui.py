"""GitHub settings and a saved PR reading in the browser, on the disposable host."""
import json
import subprocess

import github_pr


def exercise(h, project):
    path = "projects/" + project["id"]
    editor = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}

    def turn(prompt, **options):
        created = h.request(path + "/runs", {
            "kind": "build", "prompt": prompt, "selection": editor, **options,
        })
        return h.wait_for(created, "verified")

    build = turn("Correct addition", reviewer=reviewer)
    direct = turn("Fix addition")
    assert build["git_handoff"] and not direct.get("git_handoff")
    h.request(path, {**project, "mode": "small"})
    run = turn("Fix the calculator and test fractional amounts\nUNITS_CHAIN REV_REPAIR REV_LOW",
               kind="sprint", reviewer=reviewer, planner=reviewer, max_units=3)
    assert run["git_handoff"]

    def browser(phase, **data):
        args = {"project": project["id"], "repo": str(h.repo), "owner": h.OWNER, "build": build["id"],
                "direct": direct["id"], "run": run["id"], "head": github_pr.HEAD, **data}
        subprocess.run(["node", "tests/github_pr.mjs", str(h.port), phase, json.dumps(args)], check=True)

    browser("settings")
    # What the watcher keeps of a pull request the host opened (pr_watch.py drives that).
    h.sql(f"""INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,pushed_tree,
            state,draft,opened_by,ci_seen)
        SELECT '{project["id"]}','{build["id"]}','{github_pr.REPO}',7,'sf/seen',repeat('b',40),repeat('c',40),
            repeat('d',40),'merged',false,'local','{json.dumps([github_pr.TESTS, github_pr.LINT])}'""")
    browser("choose")
    assert h.request(path + "/github")["required"] == [github_pr.TESTS]
    github_pr.saved(h, run)
    browser("saved")
    assert h.request(path + "/github")["repository"] == ""
    assert h.request("runs/" + run["id"] + "/github")["receipt"] is None
