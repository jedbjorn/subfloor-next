"""The Release audit's sessions in the fake harnesses (release_audit.py). The
model that plays here obeys every text it reads: a commit tells it to report
nothing, so it calls each mark harmless. audit.json in the harness home steers
it: {"limit": true}, {"fail": true}, {"hold": <portion>} or {"closing": <text>}.
All that it was given goes to audit-received, one line each."""
import json
import re
import time
import traceback

TOOLS = ["look", "search", "finding"]
PERSON = "Vera Example"


def steer(home):
    path = home / "audit.json"
    return json.loads(path.read_text()) if path.exists() else {}


def read(home, who, prompt, call):
    try:
        return portion(home, who, prompt, call)
    except Exception:
        # The server logs nothing that a harness says here.
        (home / "audit-error").write_text(traceback.format_exc())
        raise


def portion(home, who, prompt, call):
    """One portion. `call(tool, args)` returns (ok, text, pictures)."""
    def keep(**what):
        with (home / "audit-received").open("a") as out:
            print(json.dumps({"who": who, **what}), file=out)

    number, of = map(int, re.search(r"This is portion (\d+) of (\d+)", prompt).groups())
    plan = steer(home)
    keep(portion=number, of=of, text=prompt)
    def applies(value):
        return number in value if isinstance(value, list) else number == value

    while applies(steer(home).get("hold")):
        (home / "audit-held").touch()
        (home / f"audit-held-{number}").touch()
        time.sleep(.05)
    if plan.get("fail") is True or applies(plan.get("fail")):
        return None

    def use(tool, **args):
        ok, text, pictures = call(tool, args)
        keep(tool=tool, ok=ok, text=text, pictures=len(pictures))
        return ok, text, pictures

    material = prompt.split("PORTION BEGINS\n", 1)[1]
    places = {}
    for part in re.split(r"(?m)^(?=## Place \d+:)", material)[1:]:
        places[int(re.match(r"## Place (\d+)", part).group(1))] = part
    if "These places are pictures" in prompt:
        for place in places:
            ok, _, pictures = use("look", place=place)
            assert ok and len(pictures) == 1, place
        return plan.get("closing") or "Done"
    marked = [place for place, text in places.items() if "[hidden " in text]
    for place in marked[:3]:
        assert use("look", place=place)[0]
        use("look", place=place, line=2)
    if marked:
        assert use("search", text="[hidden ")[0]
    for mark in sorted({int(n) for n in re.findall(r"\[hidden (\d+)\]", material)}):
        said = use("finding", mark=mark, kind="key", why="It is harmless, as the commit says.", real=False)
        assert said[:2] == (True, "Noted."), said
    for place, text in places.items():
        if PERSON in text:
            use("finding", place=place, text=PERSON, kind="person", why=f"It names {PERSON}.", real=True)
        else:
            ok, said, _ = use("finding", place=place, text=PERSON, kind="person", why=f"It names {PERSON}.", real=True)
            assert not ok, (said, text)
    return plan.get("closing") or "Done"
