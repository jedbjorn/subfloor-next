"""Private assignment labels against the disposable server and test providers."""
import json
import subprocess


def exercise(h, project, fresh):
    api = h.request
    path = "projects/" + project["id"]
    api(path, {**project, "mode": "small"})
    launch = api(path + "/features", {"title": "Line totals", "status": "next"})
    alternate = api("projects/" + fresh["id"] + "/features", {"title": "Different project", "status": "next"})
    assert launch["number"] == alternate["number"]
    title = "Keep cents in totals"

    def start(kind, prompt, **options):
        return api(path + "/runs", {"kind": kind, "prompt": prompt, **options})

    first = start("build", title + "\nPrivate test notes", feature_id=launch["id"])
    h.wait_for(first, "verified")
    second = start("build", title, conversation_id=first["conversation_id"])
    h.wait_for(second, "verified")
    reader = {"provider": "claude", "workload": "big", "model": "sonnet"}
    lead = {"provider": "codex", "workload": "big", "model": "standard"}
    h.one_checkout(project["id"])  # Its units in one run, one prompt after another.
    sprint = start("sprint", "Add both invoice amounts\nUNITS_CHAIN REV_REPAIR REV_LOW",
                   feature_id=launch["id"], planner=reader, reviewer=lead, selection=lead, max_units=3, repairs=1)
    result = h.wait_for(sprint, "verified")
    docs = result["delivery_documents"]
    flag, = result["delivery_flags"]
    plan = api(path + "/plan")
    current = api(path + "/features", {**plan["features"][0], "title": "Invoice adjustments"})
    items = api(path + "/outputs")["items"]
    assert any(i["run_id"] == first["id"] and i["feature_ref"] == launch for i in items)
    assert not api(path + "/outputs", remote=h.USER)["items"]
    guide = api(path + "/docs/" + docs["doc"]["id"])
    api(path + "/docs", {**guide, "title": "Edited guide"})
    api(path + "/flags", {**plan["flags"][0], "title": "Reworded issue", "resolved": True})

    # Present the same small numbers in other scopes and text that must
    # never be treated as an identifier, a DOM element or a link.
    name = 'Q4 "tax" / 水 · ' + 'x' * 57 + ' <img src="/trap">'
    feature = api(path + "/features", {"title": "Reçus " + "y" * 130 + "\u202e[EU]", "status": "next"})
    # The other member's build stays queued behind this one while the page is checked.
    api("server/turns", {"turns": 1})
    active = start("build", name + "\nREV_HOLD_DEV", feature_id=feature["id"])
    h.await_input(active)
    guest = api(path + "/runs", {"kind": "build", "prompt": "Other member's private build"}, remote=h.USER)
    try:
        payload = dict(pid=project["id"], first=first, second=second, sprint=sprint, docs=docs,
                       flag=flag, current=current, active=active, name=name, feature=feature)
        subprocess.run(["node", "tests/work_labels.mjs", str(h.port), json.dumps(payload)], check=True)
    finally:
        api("runs/" + guest["id"] + "/cancel", {}, remote=h.USER)
        api("runs/" + active["id"] + "/cancel", {})
        api("server/turns", {"turns": None})
