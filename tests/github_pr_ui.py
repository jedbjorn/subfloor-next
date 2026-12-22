"""Browser GitHub handoff against the disposable host and fixture CLI."""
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
    first, final = run["delivery"]["rounds"]
    assert run["git_handoff"] and first["tree"] != final["tree"]
    fixture = {
        "project": project["id"], "repo": str(h.repo), "owner": h.OWNER,
        "build": build["id"], "direct": direct["id"], "run": run["id"],
        "tree": final["tree"], "base": final["base"], "head": github_pr.HEAD,
        "scenario": str(github_pr.scenario(h, final)),
    }
    subprocess.run(["node", "tests/github_pr.mjs", str(h.port), json.dumps(fixture)], check=True)
    assert h.request(path + "/github")["repository"] == ""
    assert h.request("runs/" + run["id"] + "/github")["receipt"] is None
