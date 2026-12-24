"""The moment a new chat opens, in the browser. Only via integration.py --position-ui."""
import json
import subprocess

from position import CLAUDE, Suite, noted


def check(h, project, fresh, root):
    s = Suite(h, project)
    chat = s.ask("Settle the rounding. " + noted("In hand: the rounding table."), CLAUDE, role="DEV")
    cid = chat["conversation_id"]
    subprocess.run(["node", "tests/position.mjs", str(h.port),
                    json.dumps({"project": project["id"], "chat": cid})], check=True)
    s.closed(cid)
    assert len(h.request("state?conversation=" + cid)["runs"]) == 1
    print("✓ New chat opens at once with the hand-over, typing works during it, reduced motion keeps still", flush=True)
