"""Dependent unit cases for the disposable calculator adapters only."""
from pathlib import Path
import json
import os
import re
import time

ALIAS = "Restore accurate totals in the calculator"
WAIT = "Allow time for a live correction."
REPORT = "The add function in calculator.py subtracts its second argument."
BUILD = "Updated add in calculator.py to return the sum of both inputs."


def plan(request, result):
    import fixture_parallel
    if fixture_parallel.plan(request, result):
        return
    alias = ALIAS in request
    if not alias and "UNITS_" not in request:
        return
    fix = {"title":"Restore accurate totals", "task":"Add the two inputs in calculator.py."}
    check = {"title":"Cover fractional inputs", "task":"Add a check for fractional inputs in test_total.py.",
             "requires":[1]}
    report = {"title":"Trace the incorrect total", "kind":"report", "task":"Trace the arithmetic in calculator.py."}
    if alias or "UNITS_STEER" in request:
        for unit in (fix, check):
            unit["task"] += " " + WAIT
    if "UNITS_EMPTY" in request:
        check["task"] += " UNITS_EMPTY"
    if "UNITS_SECOND_HOLD" in request:
        check["task"] += " " + WAIT
    if alias:
        result["estimate_minutes"]=[2,5]
    stages = [fix, check]
    if alias or "UNITS_CHAIN" in request:
        stages=[{**check,"requires":[3]},report,{**fix,"requires":[2]}]
    if "UNITS_INDEPENDENT" in request:
        stages=[fix,{**check,"requires":[]}]
    if "UNITS_TRAILING" in request:
        stages=[fix,check,{**report,"requires":[2]}]
    if "UNITS_BETWEEN" in request:
        stages=[fix,{**report,"requires":[1]},{**check,"requires":[2],"task":check["task"]+" UNITS_BETWEEN"}]
    if "UNITS_ONE" in request:
        stages=[fix]
    if "UNITS_ZERO" in request:
        stages=[]
    if "UNITS_INVALID" in request:
        stages=[{**fix,"requires":[2]},check]
    if "UNITS_MISSING" in request:
        stages=[fix,{**check,"requires":[3]}]
    if "UNITS_DUPLICATE" in request:
        stages=[fix,fix]
    if "UNITS_REPORT_ONLY" in request:
        stages=[report]
    if "UNITS_UNKNOWN" in request:
        stages=[fix,{**check,"kind":"production"}]
    if "UNITS_MALFORMED" in request:
        stages=[fix,"not a work unit"]
    if "UNITS_TEN" in request:
        stages=[fix,{**check,"requires":[1]}]+[
            {"title":f"Extra check {n}","task":f"Add extra check {n} in test_extra_{n}.py.","requires":[1]} for n in range(3,11)]
    result["units"]=stages


def assignment(prompt):
    if "\nAssigned unit: " in prompt:
        # A note may follow the unit, as after a restart or a limit.
        return json.loads(prompt.split("\nAssigned unit: ")[-1].splitlines()[0])
    return None


def deliver(prompt, item, readonly, resumed):
    assert not any(name.startswith("SF_JOB") for name in os.environ)
    assert readonly == (item["kind"]=="report")
    if "PARALLEL " in prompt:
        import fixture_parallel
        return fixture_parallel.report(prompt, item, readonly)
    if readonly:
        assert not resumed and prompt.startswith("Subfloor. Role DEV. Read-only report.")
        assert Path("candidate/.git").read_bytes()==b""
        assert not Path("candidate/.subfloor-outputs").exists()
        assert "TOTALS_CHECK_CONTEXT" not in prompt
        if "UNITS_WAIT_REPORT" in prompt:
            time.sleep(120)
        if "UNITS_DELAY_REPORT" in prompt:
            time.sleep(1.5)
        if "UNITS_REPORT_QUESTION" in prompt:
            return REPORT+"\nQuestion for you: Which amounts should the calculator support?"
        if "UNITS_TRAILING" in prompt or "UNITS_BETWEEN" in prompt:
            assert "a + b" in Path("candidate/calculator.py").read_text()
            return "The updated calculator adds its two inputs."
        assert "a - b" in Path("candidate/calculator.py").read_text()
        return REPORT

    if "UNITS_CONTEXT" in prompt and item["order"] > 1:
        assert "Model switch from codex" in prompt
        assert not resumed and "to claude" in prompt and "TOTALS_CHECK_CONTEXT" in prompt
        assert "deliver-sprint" in prompt and "You are a builder." in prompt and "PLN spec: " in prompt
        assert "Conversation history" in prompt and "private reasoning" not in prompt and "private tool" not in prompt
    source = Path("calculator.py")
    assert Path(".git").is_file()
    if "UNITS_EMPTY" in prompt:
        return "Left the implementation unchanged."
    if item["title"]=="Restore accurate totals":
        if item["order"]>1:
            assert REPORT in prompt
        source.write_text(source.read_text().replace("a - b","a + b"))
        if "UNITS_QUESTION" in prompt:
            padding="水"*9000 if "UNITS_LONG" in prompt else ""
            return BUILD+padding+"\nQuestion for you: Should I handle negative values?"
        return BUILD
    if item["title"].startswith("Extra check "):
        n = item["title"].split()[-1]
        assert "a + b" in source.read_text()
        Path(f"test_extra_{n}.py").write_text(f"from calculator import add\nassert add({n}, 1) == {n}+1\n")
        return f"Added extra check {n}."
    assert item["title"]=="Cover fractional inputs"
    assert "a + b" in source.read_text()
    if "UNITS_BETWEEN" in item["task"]:
        assert resumed and "The updated calculator adds its two inputs." in prompt and BUILD not in prompt
    if resumed:
        assert "PLN spec:" not in prompt and "Conversation history" not in prompt
        assert "Current project decisions" not in prompt and "Keep fractional amounts exact." not in prompt
    else:
        assert BUILD in prompt and "Model switch from codex" in prompt
        assert "private tool" not in prompt and "private reasoning" not in prompt
    Path("test_total.py").write_text("from calculator import add\nassert add(1.25, 0.75) == 2\n")
    return "Added a fractional-input regression check in test_total.py."


def apart(request):
    """What a unit does that is a run of its own, on the sprint branch. None for other work."""
    task, _, whole = request.partition("\n\nThe sprint's request, for context:\n")
    if "UNITS_" not in whole and ALIAS not in whole:
        return None
    source = Path("calculator.py")
    if "Restore accurate totals" in task:
        source.write_text(source.read_text().replace("a - b", "a + b"))
        return BUILD
    assert "a + b" in source.read_text()
    extra = re.search(r"Add extra check (\d+) in", task)
    if extra:
        n = extra[1]
        Path(f"test_extra_{n}.py").write_text(f"from calculator import add\nassert add({n}, 1) == {n}+1\n")
        return f"Added extra check {n}."
    assert "Cover fractional inputs" in task
    Path("test_total.py").write_text("from calculator import add\nassert add(1.25, 0.75) == 2\n")
    return "Added a fractional-input regression check in test_total.py."


def review(prompt, scope):
    assert BUILD not in prompt and "Added a fractional-input regression" not in prompt
    assert Path("candidate/test_total.py").is_file()
    request=scope["assignment"]
    if any(u["kind"]=="report" for u in scope["units"]):
        assert any(u.get("report") for u in scope["units"])
    if "UNITS_STEER" in request:
        assert len(scope["accepted_updates_in_order"]) >= 2
    if ALIAS in request:
        return request+" REV_REPAIR REV_LOW"
    return request
