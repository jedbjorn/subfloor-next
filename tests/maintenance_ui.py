"""Browser fixtures for integration.py --maintenance-ui. Disposable host and CLIs only."""
import json
import subprocess

import dependabot as bot


def before(h):
    subprocess.run(["node", "tests/fresh_settings.mjs", str(h.port)], check=True)
    assert not h.request("state")["projects"] and not h.request("maintenance/defaults")["projects"]


def exercise(h, project):
    other = next(p for p in h.request("state")["projects"] if p["id"] != project["id"])
    h.request("projects/" + other["id"], {**other, "name": "Invoices"})
    h.request("projects/" + other["id"] + "/github", {
        "revision": 0, "repository": "example/invoices", "ci": "off", "required": [],
    })
    repository = "example/calculator"
    bot.scenario(h, "example/invoices", [], [])
    scenario = bot.scenario(h, repository, [
        bot.alert(repository, 17), bot.alert(repository, 18, package="example-lib", version=None, severity="medium")
    ], [bot.pull(repository), bot.pull(repository, 43, bot=False)])
    fixture = {
        "scenario": str(scenario), "project": project["id"], "repository": repository, "owner": h.OWNER,
        "repo": str(h.repo), "extra": bot.alert(repository, 23, package="@example/component", severity="critical"),
    }
    subprocess.run(["node", "tests/maintenance.mjs", str(h.port), json.dumps(fixture)], check=True)
    assert h.sql("SELECT count(*) FROM maintenance_attempts") == "2"
    assert h.sql("SELECT count(*) FROM runs WHERE kind='build'") == "2"
    assert all(p["mode"] == "off" for p in h.request("maintenance")["projects"])
