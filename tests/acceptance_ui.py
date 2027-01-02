"""The check after a merge in the browser, on the disposable loopback host, via --acceptance."""
import json
import subprocess

import acceptance
import acceptance_pr
import github_pr
from git_handoff import assert_unchanged, snapshot


def exercise(h, project, other):
    path = f"projects/{project['id']}"
    h.request(path + "/merge-settings", {"draft_prs": False})
    run = acceptance.approve(h, project)
    approved = run["delivery"]["rounds"][-1]
    commit = acceptance.integrate(h, project, run, detached=True)

    def browser(phase, **options):
        args = {"project": project["id"], "run": run["id"], "commit": commit, "owner": h.OWNER, "member": h.USER,
                "repo": str(h.repo), "tree": approved["tree"], "base": approved["base"], **options}
        before = snapshot(h.repo)
        subprocess.run(["node", "tests/acceptance.mjs", str(h.port), phase, json.dumps(args)], check=True)
        assert_unchanged(h.repo, before)

    browser("none")
    acceptance.settings(h, project, "sleep 60")
    acceptance.start(h, run)
    acceptance.command(h, run)
    browser("running")
    acceptance.wait(h, run, "cancelled")
    acceptance.settings(h, project, "exit 1")
    acceptance.start(h, run)
    acceptance.wait(h, run, "failed")
    browser("failed")

    settings = path + "/github"
    h.request(settings, {**h.request(settings), "repository": github_pr.REPO, "ci": "required",
                         "required": [github_pr.TESTS, github_pr.LINT]})
    data, scenario = acceptance_pr.prepared(h, approved["base"], approved["tree"], commit)
    scenario("success")
    acceptance.settings(h, project, drive=acceptance.DRIVE, packs=["linux"])
    acceptance.start(h, run, 42)
    passed = acceptance.wait(h, run)
    assert passed["current"] and passed["merge"]["ready"]
    # Recorded by a person in an earlier release.
    h.sql(f"""INSERT INTO acceptance_decisions(check_id,login,request_id,revision,commit_id,decision)
        SELECT id,login,gen_random_uuid(),'',commit_id,'released' FROM acceptance_checks WHERE id='{passed["id"]}'""")
    browser("passed", head=data["head"])
    acceptance.settings(h, project, "exit 0")
    browser("stale")
