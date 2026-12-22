"""Private outputs on integration.py's disposable server and membership fixtures."""
import json
import subprocess

NOTES = """# Invoice totals

## What changed

The calculator now adds the second line item to the running total. The example invoice shows **€600** for two items.

| Item | Amount |
| --- | ---: |
| Site visit | €480 |
| Travel | €120 |
| Total | €600 |

[View receipt](proof.png)

## Checks

- Add two positive amounts.
- Apply a credit to an invoice.
- Verify that the printed total matches the preview.
"""


def run(h, url):
    pid = url.split("/")[-1]
    other = next(p["id"] for p in h.request("state")["projects"] if p["id"] != pid)
    turn = h.wait_for(h.request(url + "/runs", {"kind": "build", "prompt": "Correct the invoice total."}), "verified")
    files = {f["kind"]: f["id"] for f in turn["outputs"]}
    h.sql(f"""UPDATE outputs SET bytes=convert_to($notes${NOTES}$notes$,'UTF8') WHERE id='{files["markdown"]}';
        INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at,drive_round)
        SELECT run_id,'drive-1-receipt.png',kind,mime,bytes,now()+interval '18 hours',1 FROM outputs
        WHERE id='{files["image"]}';
        UPDATE outputs SET expires_at=now()+interval '20 hours' WHERE id='{files["image"]}'""")
    # A separate project exercises the sparse last page of a filtered list.
    h.sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES ('{other}','local','Receipt study','DEV') RETURNING id),
            r AS (INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
              SELECT id,'ask','Create notes','Notes','complete','Local','' FROM c RETURNING id)
            INSERT INTO outputs(run_id,name,kind,mime,bytes,expires_at,kept_at)
              SELECT id,'note-'||n||'.md','markdown','text/plain','notes',now()+interval '1 day',now()
              FROM r CROSS JOIN generate_series(1,41) n""")
    h.request(f"outputs/{files['deck']}/keep", {"keep": True})
    h.wait_for(h.request(url + "/runs", {"kind": "ask", "prompt": "Explain rounding"}), "complete")
    fixture = {"project": pid, "other": other, "guest": h.USER, "repo": str(h.repo),
               "files": files, "run": turn["id"], "usage": h.request(url + "/outputs")["usage"]}
    with subprocess.Popen(["node", "tests/outputs.mjs", str(h.port), json.dumps(fixture)], text=True,
                          stdout=subprocess.PIPE, stdin=subprocess.PIPE) as browser:
        for line in browser.stdout:
            if line.strip() == "advance-expiry":
                # Advance the stored deadline after the page reads it, before Release.
                h.sql(f"""UPDATE outputs SET expires_at=now()-interval '1 minute'
                          WHERE run_id='{turn["id"]}' AND id<>'{files["image"]}'""")
                browser.stdin.write("done\n")
                browser.stdin.flush()
            else:
                print(line, end="", flush=True)
        assert browser.wait(timeout=10) == 0
    assert h.request(f"outputs/{files['markdown']}", raw=True)[1].decode() == NOTES
    h.request(f"outputs/{files['deck']}", status=410)
    assert h.sql(f"SELECT count(*) FROM outputs WHERE run_id='{turn['id']}'") == "5"
