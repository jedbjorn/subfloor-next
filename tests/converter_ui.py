"""Private Markdown fixtures for integration.py --converter-ui."""
import json
import subprocess
import sys
import time


NOTES = """---
title: Checkout study
project: Calculator
date: 2026-12-18
purpose: Release review
---

# Checkout study

## Field notes

We watched twelve shop owners build their first estimate. **Ten sent a quote without help.** The other two paused at the same step, adding a discount to an existing line.

```stats
:::class2
value: 83%
label: First try
description: 10 of 12 participants
:::class3
value: 1m 24s
label: Median time
description: From blank estimate to sent
```

> [!class1]
> Keep the running total visible while a line is being edited.

[Review the next steps](#next-steps)

## Next steps

- [x] Pin the total above the keypad.
- [ ] Show the discount beside the line it changes.
- [ ] Repeat the study with a larger estimate.

```linear
Estimate :::class1 -> Review :::class2 -> Send :::class3
```

## Calculation

```ts
const cents = lines.reduce((total, { price, quantity, discount }) => total + price * quantity - discount, 0)
```

```mermaid
graph LR
  A[Estimate] --> B[Send]
```
"""

UNTRUSTED = """
## Attachments

[Inspect receipt](proof.png)

[Visit](https://telemetry.invalid/test) ![Pixel](https://telemetry.invalid/image)
![Local](/api/untrusted.png) [click](javascript:alert(1))
![Track](data:image/svg+xml;base64,PHN2Zy8+)

https://telemetry.invalid/draft.mp4

<svg onload=alert(1)><script>window.parent.bad = true</script></svg>
</style><img src="/api/untrusted.png"><style>body{display:none}</style>
"""


def check(request, sql, wait, project, port, root):
    directory = root.parent / "state" / "markdown-views"
    if "--converter-desktop" in sys.argv:
        check_desktop(request, port, directory)
        return
    pid = project["id"]
    path = f"projects/{pid}"
    other = next(p["id"] for p in request("state")["projects"] if p["id"] != pid)
    feature = request(path + "/features", {"title": "Estimate totals", "status": "next"})["id"]
    spec = request(path + "/docs", {"kind": "spec", "title": "Calculation rules",
                                    "feature_id": feature, "body": "Round each amount once."})["id"]
    sql(f"UPDATE documents SET frozen=true WHERE id='{spec}'")
    doc = request(path + "/docs", {"kind": "doc", "title": "Checkout study", "body": NOTES})["id"]
    second = request(f"projects/{other}/docs", {"kind": "doc", "title": "First draft",
                                                "body": "Retain the introduction.\n\n## Review\n\nChanges."})["id"]
    job = wait(request(path + "/runs", {"kind": "build", "prompt": "Check the calculator totals."}), "verified")
    output = next(o["id"] for o in job["outputs"] if o["kind"] == "markdown")
    sql(f"UPDATE outputs SET bytes=convert_to($notes${NOTES + UNTRUSTED}$notes$,'UTF8') WHERE id='{output}'")
    # Markdown always opens in MD Converter, also with the retired choice stored as off.
    sql("UPDATE operators SET converter_direct=false")
    # Agent Markdown MD Converter refuses is marked on the turn and still published.
    marked = wait(request(path + "/runs", {"kind": "build", "prompt": "Fix arithmetic BROKEN_MARKDOWN"}),
                  "verified")
    named = {o["name"]: o["id"] for o in marked["outputs"]}
    assert {"broken.md", "fence.md", "AGENTS.md"} <= set(named), named
    assert "Output warning: broken.md won't open in MD Converter. MD Converter needs UTF-8 text without NUL bytes." \
        in marked["progress"], marked["progress"]
    assert "AGENTS.md" not in marked["progress"] and "fence.md" not in marked["progress"]
    fixture = {"project": pid, "other": other, "second": second, "doc": doc, "feature": feature,
               "chat": job["conversation_id"], "output": output,
               "marked": marked["conversation_id"], "broken": named["broken.md"],
               "fence": named["fence.md"], "agents": named["AGENTS.md"],
               # A long spec with front matter, read in the Docs pane.
               "long_spec": request(path + "/docs", {"kind": "spec", "title": "Checkout spec", "feature_id": feature,
                                                     "body": NOTES + "\n## Appendix\n\n" + "Line items stay in order.\n\n" * 60})["id"],
               "directory": str(directory)}
    subprocess.run(["node", "tests/browser.mjs", str(port), "--converter-ui", json.dumps(fixture)], check=True)
    assert request(f"{path}/docs/{doc}")["body"] == NOTES
    assert request(f"{path}/docs/{spec}")["frozen"]


def check_desktop(request, port, directory):
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
    import threading
    import desktop

    requests = []

    class Tracker(BaseHTTPRequestHandler):
        def do_GET(self):
            requests.append(self.path)
            self.send_error(404)

        do_POST = do_HEAD = do_GET

    with ThreadingHTTPServer(("127.0.0.1", 0), Tracker) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            target = f"http://127.0.0.1:{server.server_port}"
            body = NOTES + UNTRUSTED.replace("https://telemetry.invalid", target)
            for item in request("state")["projects"]:
                request(f"projects/{item['id']}/docs", {"kind": "doc", "title": "Checkout study", "body": body})
            desktop.display(port, "--converter", str(directory))
        finally:
            server.shutdown()
            worker.join(timeout=5)
    assert not requests, requests
    print("✓ WebKit MD Converter document, deck, mouse, keyboard, offline media and file cleanup", flush=True)


def interact(workspace, click, shot, wait_until, x11, directory):
    # Called only by desktop.py under its isolated X server and session bus.
    def files():
        return list(directory.glob("view-*.md"))

    def heading():
        # Compare just the slide title, away from hover and focus effects.
        return subprocess.check_output(["import", "-window", workspace, "-crop", "680x100+300+210",
                                        "-depth", "8", "rgb:-"], timeout=4)

    click(workspace, 606, 26)  # Docs at the 1280 px desktop width
    time.sleep(.5)
    click(workspace, 1025, 145)
    x11("mousemove", 10, 10)
    wait_until(lambda: len(files()) == 1)
    assert "# Checkout study" in files()[0].read_text()
    time.sleep(.75)
    shot("converter-doc", workspace)
    # The numbered document has a separate label above the profile controls.
    click(workspace, 157, 143)  # Deck
    time.sleep(.65)
    first = heading()
    shot("converter-deck", workspace)
    click(workspace, 1218, 477)
    time.sleep(.65)
    assert heading() != first
    shot("converter-next", workspace)
    x11("key", "Left")
    time.sleep(.7)
    assert heading() == first
    assert len(files()) == 1
    x11("key", "Escape")
    wait_until(lambda: not files())
