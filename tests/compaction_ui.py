"""The chat status line and compaction markers in the browser.

Only run via `python3 -B tests/integration.py --compaction-ui`.
"""
import json
import subprocess

from compaction import CLAUDE, Suite


def check(h, project, fresh, root):
    s = Suite(h, project)
    pid = project["id"]

    def chat(prompt, minutes=None):
        first = s.ask(prompt, CLAUDE)
        cid = first["conversation_id"]
        title = prompt.split(" CONTEXT")[0]
        s.sql(f"UPDATE conversations SET title='{title}' WHERE id='{cid}'; "
              f"UPDATE runs SET prompt='Check the invoice totals.',answer='The totals add up.' WHERE conversation_id='{cid}'")
        if minutes is not None:
            s.idle(cid, minutes)
        return cid

    chats = {
        "small": chat("Small chat CONTEXT=20000 WINDOW=1000000"),
        "warm": chat("Large warm chat CONTEXT=184000 WINDOW=1000000"),
        "near": chat("Large chat near expiry CONTEXT=230000 WINDOW=1000000", 44),
        "cold": chat("Cold chat CONTEXT=310000 WINDOW=1000000", 75),
    }
    marked = chat("Compacted chat CONTEXT=412000 WINDOW=1000000")
    s.compact(marked)
    s.settled(marked, 1)
    s.ask("require resume. CONTEXT=38000", CLAUDE, marked)
    chats["marked"] = marked
    subprocess.run(["node", "tests/compaction.mjs", str(h.port), json.dumps({"project": pid, "chats": chats})],
                   check=True)
    rows = s.rows(chats["cold"])
    assert [(r["cause"], r["status"]) for r in s.settled(chats["cold"], 1)] == [("manual", "done")], rows
    print("✓ Chat status line, cache notice and compaction markers in light and dark, desktop and phone", flush=True)
