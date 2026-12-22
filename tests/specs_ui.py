"""Shared Docs, private review and concurrent writers on the disposable host."""
import json
import subprocess


def run(h, url):
    pid = url.split("/")[-1]
    projects = h.request("state")["projects"]
    project = next(p for p in projects if p["id"] == pid)
    other = next(p["id"] for p in projects if p["id"] != pid)
    h.request(url, {**project, "mode": "small"})
    h.request("preferences", {"theme": "Light", "style": "Light"}, remote=h.USER)
    h.request(url + "/presets", {"role": "REV", "workload": "medium", "provider": "codex",
                                  "model": "standard", "effort": "high"})
    feature = h.request(url + "/features", {"title": "Invoice adjustments", "status": "next"})["id"]
    docs = url + "/docs"
    first = {"title": "Receipt checklist", "kind": "doc", "retired": True,
             "body": "# Receipts\n\n- Show two prices\n- Save a PDF\n\n![Receipt](preview.png)\n"}
    spec = h.request(docs, first)["id"]
    invoice = {"title": "Invoice totals", "kind": "spec", "id": spec, "feature_id": feature,
               "body": "# Calculate the total\n\nAdd all **line items** before applying credits.\n\n"
                       "## Acceptance criteria\n\n- Show the result in euros.\n- Preserve cents on every line.\n"}
    h.request(docs, {**invoice, "revision": 1, "body": invoice["body"] + "\n<img src=x onerror=alert(1)>\n"})
    h.request(docs, {**invoice, "revision": 2, "body": invoice["body"] + "- Round once at the end.\n"})
    large = h.request(docs, {"title": "Long spec", "kind": "spec", "body": "é" * 16385})["id"]
    standalone = h.request(docs, {"title": "Payment methods", "kind": "spec", "body": "Accept euros."})["id"]
    frozen = h.request(docs, {"title": "Published", "kind": "spec", "body": "Closed"})["id"]
    h.sql(f"UPDATE documents SET frozen=true WHERE id='{frozen}'")
    solo = h.request(f"projects/{other}/docs", {"title": "Solo spec", "kind": "spec", "body": "Solo"})["id"]
    data = {"pid": pid, "other": other, "guest": h.USER, "repo": str(h.repo), "feature": feature,
            "spec": spec, "large": large, "frozen": frozen, "solo": solo, "standalone": standalone}
    subprocess.run(["node", "tests/specs.mjs", str(h.port), json.dumps(data)], check=True)
    path = f"{docs}/{spec}"
    assert h.request(path + "/history/5")["body"] == first["body"]
    assert h.request(path + "/history/6")["feature_id"] == feature
    review, = h.request(path + "/reviews")["reviews"]
    assert review["revision"] == 7 and review["answered"]
    assert h.request(path + "/reviews", remote=h.USER)["reviews"] == []
    assert h.request(f"{url}/spec-reviews/{review['id']}")["body"] == h.request(path + "/history/7")["body"]
    assert h.request(path)["revision"] == 8
    assert len(h.request(url + "/plan", remote=h.USER)["docs"]) == 4
    assert len(h.request(f"{docs}/{standalone}/reviews")["reviews"]) == 1
