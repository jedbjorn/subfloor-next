"""Browser fixtures for --checks-ui on integration.py's disposable calculator."""
import json
import subprocess

import acceptance


def exercise(h, project, fresh):
    pid = project["id"]
    path = f"projects/{pid}"
    extra = [
        {"label": "Syntax", "script": "python3 -B -m ast calculator.py >/dev/null"},
        {"label": "Regression tests", "script": "python3 -B test_add.py"},
        {"label": "Negative inputs", "script": "python3 -B -c 'from calculator import add; assert add(-2, 1) == -1'"},
    ]
    drive = "python3 -B -c 'from calculator import add; print(add(2, 3))'"

    def browser(phase, **options):
        args = dict(project=pid, other=fresh["id"], guest=h.USER, repo=str(h.repo),
                    verify=h.CHECK, drive=drive, extra=extra, **options)
        subprocess.run(["node", "tests/checks.mjs", str(h.port), phase, json.dumps(args)], check=True)

    def saved():
        target = next(t for t in h.request(path + "/environments")["environments"] if t["active"])
        assert target["verify"] == h.CHECK and target["live_drive"] == drive and not target["packs"]
        return target

    def assign(prompt, status, **options):
        body = {"kind": "build", "selection": {"provider": "codex", "workload": "medium"},
                "prompt": prompt, **options}
        return h.wait_for(h.request(path + "/runs", body), status, pid)

    old = assign("Correct addition", "verified")
    h.request(path + "/members", {"login": h.USER, "role": "admin"})
    browser("configure")
    target = saved()
    assert target["named_checks"] == extra
    h.cli("env", "configure", pid, target["id"], "--revision", str(target["settings_revision"]),
          "--verify", "echo changed >> calculator.py")
    blocked = assign("Check addition in a disposable copy", "blocked")
    target = next(t for t in h.request(path + "/environments")["environments"] if t["active"])
    assert target["named_checks"] == extra
    # Change one script through CLI. Log output with a fabricated verdict is plain text.
    extra[1]["script"] = "echo 'Passed <img src=invalid>'\n" + extra[1]["script"] + " # private-step"
    h.cli("env", "configure", pid, target["id"], "--revision", str(target["settings_revision"]),
          "--verify", h.CHECK, *(a for c in extra for a in ("--check", c["label"] + "=" + c["script"])))
    assert saved()["named_checks"] == extra
    member = h.request("state?project=" + pid, remote=h.USER)
    assert member["projects"][0]["check_labels"] == [c["label"] for c in extra]
    assert "private-step" not in json.dumps(member)
    assert "Regression tests" not in json.dumps(h.request("machines"))

    direct = assign("Fix addition and run the checks", "failed")
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    build = assign("Test addition and repair any regressions\nREV_REPAIR", "verified", reviewer=reviewer)
    sprint = assign("Cover positive and negative inputs\nREV_REPAIR", "verified", kind="sprint",
                    reviewer=reviewer, planner=reviewer, live_drive=True)
    first, last = sprint["delivery"]["rounds"]
    assert first["tree"] != last["tree"] and last["drive"]["passed"]
    acceptance.integrate(h, project, sprint)
    acceptance.start(h, sprint)
    result = acceptance.wait(h, sprint)
    browser("review", old=old["id"], direct=direct["id"], blocked=blocked["id"], build=build["id"], sprint=sprint["id"],
            original=first["tree"], repaired=last["tree"])
    assert result["drive"]["passed"] and [c["label"] for c in result["checks"]] == [
        "Verification", *(c["label"] for c in extra)]
    assert not saved()["named_checks"]
    h.request(f"state?review={sprint['id']}", remote=h.USER, status=404)
