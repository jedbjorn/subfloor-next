"""Browser checks using integration.py's temporary database and fake providers."""
import json
import subprocess

from drive import HTTP


def check(h, project, fresh):
    request, sql, wait, port = h.request, h.sql, h.wait_for, h.port
    pid = project["id"]
    path = f"projects/{pid}"
    request(path, {**project, "mode": "small"})
    target = next(e for e in request(path + "/environments")["environments"]
                  if e["id"] == project["machine_id"])
    request(path + "/environments", {
        "action": "configure", "id": target["id"], "revision": target["settings_revision"],
        "activate": True, "packs": ["linux"], "verify": project["verify"], "live_drive": HTTP,
    })
    request(path + "/presets", {"role": "REV", "provider": "claude", "model": "sonnet", "workload": "big"})

    def add(title, **changes):
        return request(path + "/features", {
            "title": title, "status": "next", "criteria": "Return five when adding two and three.", **changes,
        })["id"]

    first = add("Support keyboard totals")
    request("projects/" + fresh["id"] + "/features", {
        "title": "Import the invoice file", "criteria": "Show its rows.", "status": "next",
    })
    add("Show tax", summary="For online orders")
    add("Show tax", summary="On a printed invoice")
    add("Check discounts", criteria="")
    add("Support old tax rates", status="retired")
    add("Label fees", status="shipped")
    add("Count extra lines", blockers=[first])
    held = add("Inspect totals while editing", criteria="REV_HOLD_DEV")
    for number in range(9, 42):
        add(f"Old estimate format {number}", status="retired")
    ready = add("Add both invoice amounts", summary="Use the calculator for the total.")
    request(path + "/docs", {"feature_id": ready, "title": "Invoice totals", "kind": "spec",
                             "body": "Count both values exactly once."})
    earlier = wait(request(path + "/runs", {
        "kind": "ask", "role": "PLN", "prompt": "Do we round per item?",
    }), "complete")
    sql(f"UPDATE runs SET answer='sprint. feature 42. go' WHERE id='{earlier['id']}'")
    fixture = dict(project=pid, other=fresh["id"], ready=ready, held=held, first=first,
                   source=earlier["conversation_id"], previous=earlier["id"])
    subprocess.run(["node", "tests/browser.mjs", str(port), "--sprint-go-ui", json.dumps(fixture)], check=True)
    sprints = request("state?project=" + pid)["sprints"]
    assert len(sprints) == 3
    assert {row["feature_id"] for row in sprints} == {ready, first, held}
    for item in sprints:
        row = wait(item, "verified")
        assert row["delivery"]["stage"] == "concluded"
        assert row["delivery"]["rounds"][-1]["verdict"] == "approved"
        if row["feature_id"] == ready:
            assert row["conversation_id"] != earlier["conversation_id"]
            assert row["prompt"] == ("Add both invoice amounts\nUse the calculator for the total.\n\n"
                                     "Acceptance criteria\nReturn five when adding two and three.")
            assert row["delivery"]["rounds"][-1]["drive"]["passed"]
        if row["feature_id"] == held:
            assert row["inputs"][0]["body"] == "sprint. feature 42. go"
            assert row["inputs"][0]["status"] == "accepted"
    assert sql("SELECT count(*) FROM runs WHERE kind='ask'") == "2"
    assert sql("SELECT count(*) FROM run_requests WHERE sprint_go") == "3"
