"""The Defaults tab and the project screens: integration.py --global-defaults-ui.
SF_SCREENSHOTS keeps its pictures, 1920 and 640 px wide, light and dark."""
import json
import subprocess


def exercise(h, project, fresh):
    pid = project["id"]
    # Enough of a GitHub connection for Settings → GitHub to draw its choices.
    h.sql(f"INSERT INTO github_projects(project_id,revision,repository,ci,required) "
          f"VALUES('{pid}',1,'owner/repo','off','[]')")
    fixture = dict(project=pid, other=fresh["id"])
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--global-defaults-ui", json.dumps(fixture)],
                   check=True)
    # What the screens left: only what each scope set.
    assert h.sql(f"SELECT count(*) FROM model_presets WHERE project_id='{pid}'") == "0"
    assert h.sql("SELECT role||'|'||workload FROM global_presets") == "DEV|medium"
    assert h.sql("SELECT count(*) FROM delivery_defaults") == "0"
    assert json.loads(h.sql("SELECT policies FROM global_delivery_defaults"))["review_rounds"] == 3
    created = next(p for p in h.request("state")["projects"] if p["name"] == "third")
    assert created["mode"] == "small" and created["commands"] is None, created
    print("✓ The Defaults tab and the project screens say where each value comes from", flush=True)
