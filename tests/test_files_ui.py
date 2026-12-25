"""Only run via integration.py --test-files-ui: the Test files screen of a
project's Admin, driven in a browser with small made-up files."""
import json
import subprocess

from test_files import put


def check(h, project, fresh):
    pid = project["id"]
    for path, data in [("fams/Door.rfa", b"door v1"), ("fams/Window.rfa", b"window v1"),
                       ("samples/big model.rvt", b"x" * (3 << 20))]:
        put(h, pid, path, data)
    h.request(f"projects/{pid}/test-files/note", {"path": "fams", "note": "Revit families the door tests open"})
    work = h.state.parent / "picked"
    (work / "scans/site").mkdir(parents=True)
    (work / "scans/site/floor plan.pdf").write_bytes(b"a scan")
    (work / "scans/readme.txt").write_text("Where the scans come from")
    (work / "Table.rfa").write_text("table")
    (work / "what?.txt").write_text("no")
    (work / "Door.rfa").write_text("door v2")
    subprocess.run(["node", "tests/test_files.mjs", str(h.port), json.dumps({"project": pid, "picked": str(work)})],
                   check=True, timeout=240)
    listed = h.request(f"projects/{pid}/test-files")
    assert [f["path"] for f in listed["files"]] == [
        "Table.rfa", "fams/Door.rfa", "fams/Window.rfa", "scans/readme.txt", "scans/site/floor plan.pdf"], listed
    assert listed["notes"] == {"fams": "Revit families the door tests open", "Table.rfa": "For the table test"}
    assert (h.state / "test-files" / pid / "fams/Door.rfa").read_text() == "door v2"
    print("✓ The screen adds files and a folder, replaces, notes, downloads and removes; "
          "light and dark, wide and narrow", flush=True)
