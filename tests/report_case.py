"""Simulated role responses for a disposable HTTP estimate calculator."""
import json
from pathlib import Path
import shutil

REQUEST = "Show the correct total on two-line estimates."
SPEC = """# Two-line estimate totals
Add both line items when calculating a studio estimate. A €480 design fee and €120 for print should total €600. Preserve the existing add(a, b) interface. Check the calculation directly and through the estimate form on the local dev server."""
CHECK = "python3 -B test_estimate.py"
TEST = """from calculator import add
total = add(480, 120)
print(f"Design €480 + print €120 → €{total} (expected €600)")
raise SystemExit(0 if total == 600 else 1)
"""
FIREFOX = bool(shutil.which("firefox", path="/usr/local/bin:/usr/bin:/bin"))

# This template is served on private loopback from a fresh copy of the exact
# candidate. Capture the page before checking the result, even if it is wrong.
DRIVE = r'''set -eu
python3 -B - <<'SERVER' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlsplit, parse_qs
from calculator import add
class Estimate(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass
    def do_GET(self):
        target = urlsplit(self.path)
        if target.path != "/estimate":
            return self.send_error(404)
        lines = parse_qs(target.query)
        design, print_fee = [int(lines[key][0]) for key in ("design","print")]
        result = add(design, print_fee)
        self.send_response(200)
        self.send_header("Content-Type","text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(f"""<!doctype html><title>Estimate</title>
<style>
* {{box-sizing:border-box}}
body {{font:20px sans-serif; color:#282532; padding:24px 40px; margin:0; background:#f7f5ef}}
header,label,form {{display:flex; align-items:center; justify-content:space-between}}
header {{padding-bottom:18px; border-bottom:2px solid #dcd8d0}}
b {{font: bold 26px serif}} small {{font-size:16px; color:#584f62}}
i {{display:inline-block;width:17px;height:17px;background:#a3472d;transform:rotate(45deg);margin-right:12px}}
h1 {{font:normal 35px serif; margin:25px 0 16px}}
section {{width:54%}}
label {{padding:10px 0}}
input {{width:89px; padding:8px; border:1px solid #c1bdb5; background:white; border-radius:6px; font:inherit; text-align:right}}
aside {{width:40%; background:#294c45; color:#fff; padding:23px 28px; border-radius:12px}}
output {{display:block; font-size:56px; letter-spacing:-2px; margin:4px 0 18px}}
button {{border:0; padding:11px 20px; border-radius:6px; color:#223f39; background:#e1eec2; font:bold 17px sans-serif}}
</style>
<header><b><i></i> Northline Studio</b><small>Estimate &nbsp; / &nbsp; 014</small></header>
<h1>Launch posters</h1>
<form action="/estimate"><section>
<label>Design <span>€ &nbsp;<input name="design" type="number" value="{design}"></span></label>
<label>Print <span>€ &nbsp;<input name="print" type="number" value="{print_fee}"></span></label>
</section><aside>Estimate total
<output>€{result}</output>
<button>Recalculate</button></aside></form>""".encode())
HTTPServer(("127.0.0.1",8090),Estimate).serve_forever()
SERVER
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
url='http://127.0.0.1:8090/estimate?design=480&print=120'
curl -fs --retry 5 --retry-connrefused --retry-delay 1 "$url" > "$TMPDIR/page"
printf 'GET /estimate?design=480&print=120 → HTTP 200\nEstimate total · '
grep '^<output>' "$TMPDIR/page" | sed 's/<[^>]*>//g'
''' + (r'''
firefox --headless --window-size 940,400 --screenshot "$SF_PROOF_DIR/estimate.png" "$url" > "$TMPDIR/browser" 2>&1
''' if FIREFOX else "") + r'''
grep -q '<output>€600</output>' "$TMPDIR/page"
'''


def review(prompt, scope, tree):
    if prompt.startswith("Subfloor. Role PLN. Planning."):
        assert "a - b" in Path("candidate/calculator.py").read_text()
        return json.dumps(dict(tree=tree, feasible=True, spec=SPEC, estimate_minutes=[1, 3],
                               reason="The estimate form and the direct check both use the same local arithmetic helper."))
    evidence = json.loads(prompt.split("\nHost dev evidence: ")[1].splitlines()[0])
    fixed = "a + b" in Path("candidate/calculator.py").read_text()
    assert scope["spec"] == SPEC and evidence["passed"] == fixed
    drive = evidence["drive"]
    assert drive["passed"] == fixed and tree in drive["log"]
    assert ("Estimate total · €600" if fixed else "Estimate total · €360") in drive["log"]
    for proof in drive["proofs"]:
        assert Path("proofs", proof["name"]).read_bytes().startswith(b"\x89PNG")
    if prompt.startswith("Subfloor. Role PLN. Conclusion."):
        assert fixed and '"verdict":"approved"' in prompt
        return json.dumps(dict(tree=tree,
            summary="The estimate now adds print costs to the design fee. The same two items that came to €360 on the first attempt now total €600. Both the arithmetic test and the local estimate form confirmed the correction.",
            docs="# Calculating an estimate\nEnter the design and print fees in euros, then select Recalculate. Both fees count toward the total. For example, €480 for design plus €120 for print gives €600."))
    assert prompt.startswith("Subfloor. Role REV.")
    if fixed:
        assert Path("repair.patch").is_file()
        return json.dumps(dict(tree=tree, verdict="approved",
            evidence="The repair changes subtraction to addition. I checked the €600 result against the two amounts and confirmed the regression test still covers the original mistake."))
    return json.dumps(dict(tree=tree, verdict="changes_requested",
        evidence="The form and direct check agree on €360. The helper subtracts the €120 print fee, so the estimate understates the cost by €240.",
        findings=[dict(severity="high", title="Add the second fee",
                       body="Correct the arithmetic in add(a, b) and rerun the same estimate."),
                  dict(severity="low", title="Clarify the print label",
                       body="Consider “Printing fee” so the field is easier to distinguish from a print action.")]))
