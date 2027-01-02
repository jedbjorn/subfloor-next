"""Disposable dev packs on two projects. No external VM or account."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import shutil
import subprocess

import testbox
from waiting import until


def install(h):
    # Simulate the missing prerequisites and Windows transport. Healthy
    # Linux requests run through the actual SSH fixture and paired runner.
    script = h.state.parent / "packs-ssh"
    h.env["SF_DEV_SSH"] = str(script)
    script.write_text("""#!/usr/bin/python3
import json, os, subprocess, sys, time
from pathlib import Path
fixture = %r
if sys.argv[1] == "-G":
    if sys.argv[-1] == "windows-fixture":
        print("hostname win-dev.example.ts.net")
        sys.exit(0)
    os.execv(fixture, [fixture] + sys.argv[1:])
state = Path(sys.argv[2]).parent
defect = state / "setup-fault"
fault = defect.read_text() if defect.exists() else ""
windows = sys.argv[-2] == "windows-fixture"
if not windows and not fault:
    os.execv(fixture, [fixture] + sys.argv[1:])
request = json.loads(sys.stdin.buffer.readline())
op = request["operation"]
if op == "status" and fault == "busy-example":
    sys.stdout.buffer.write(subprocess.check_output([fixture, *sys.argv[1:]], input=json.dumps(request).encode() + b"\\n"))
    sys.exit(0)
if op == "status" and fault == "miss":
    sys.exit(1)
tools = ["windows","revit"] if windows else ["linux","postgres","pm2"]
result = dict(protocol=1, machine=request["machine"], ready=True, platform="windows" if windows else "linux",
              tools=tools, runner_version="1.3.0", setup_test=True, test_packs=tools,
              pack_versions={p:2 if p == "windows" else 1 for p in tools}, revit_years=["2024","2025"] if windows else [])
if fault == "legacy":
    for key in ["runner_version","pack_versions","setup_test","test_packs","revit_years"]:
        del result[key]
elif fault == "missing":
    result["tools"] = ["linux","pm2"]
elif fault == "version":
    result["pack_versions"]["postgres"] = 2
elif fault == "changed":
    result["runner_version"] = "9.0.0"
elif windows and fault == "runtime-example":
    result["dotnet_sdk"] = False
    result["tools"] = ["windows"]
elif windows and fault == "sdk-example":
    result["dotnet_sdk"] = True
if op == "test":
    assert set(request) == {"protocol","operation","machine","run","pack","version","revit_year"}
    assert sys.stdin.buffer.read() == b""
    (state / "last-setup").write_text(json.dumps(request))
    if fault == "busy-example":
        print(json.dumps({**result, "ready": False, "busy": True}))
        sys.exit(0)
    if fault == "wait":
        for i in range(120):
            if not defect.exists(): break
            time.sleep(.025)
    year = request["revit_year"]
    result.update(run=request["run"], pack=request["pack"], version=request["version"], revit_year=year,
                  passed=fault!="failed", observed="Revit " + (year or "2025") + " (24.1.0.2) / .NET SDK 8.0.100"
                  if windows else "PostgreSQL 16.0", log="private-output")
    if request["pack"] == "windows":
        result["observed"] = "PowerShell 7.5.0 / Git 2.50.0.windows.1"
    if fault == "wrong":
        result["run"] = request["machine"]
    if fault == "oversize":
        result["observed"] = "3" * 300000
if op == "verify":
    sys.stdin.buffer.read()
    (state / "last-verify").write_text(request.get("revit_year",""))
    if fault == "wait":
        for i in range(120):
            if not defect.exists(): break
            time.sleep(.025)
    result.update(run=request["run"],tree=request["tree"],passed=True,code=0,unchanged=True,log="fixture",
                  revit_year=request.get("revit_year",""))
print(json.dumps(result))
""" % str(h.ROOT / "tests/fixture-dev"))
    script.chmod(0o700)


def register(h, project, name, platform, address, runner):
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    return h.cli("env", "register", project["id"], "--name", name,
                 "--address", address, "--platform", platform, "--runner", runner)["id"]


def pair(h, project, fresh):
    vm = register(h, project, "Shared Linux", "linux", "linux-dev", "runner-fixture")
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", vm], check=True,
                   env={"PATH": os.environ["PATH"], "HOME": str(h.state / "dev-home")})
    h.cli("env", "attach", fresh["id"], vm)
    return vm


def windows(h, project):
    return register(h, project, "Windows dev", "windows", "win-dev", "windows-fixture")


def readings(h, pid, win):
    """Lose one answer, recover, and upgrade the runner while work is in flight."""
    path = f"projects/{pid}/environments/{win}/check"
    revision = f"SELECT environment_revision FROM projects WHERE id='{pid}' AND machine_id='{win}'"
    before = h.sql(revision)
    assert before
    fault = h.state / "setup-fault"
    for mode, version in (("miss", None), ("normal", "1.3.0"), ("changed", "9.0.0")):
        fault.write_text(mode)
        probe = h.request(path, {})["observation"]
        assert probe["runner"] == bool(version) and probe.get("runner_version") == version, probe
        assert h.sql(revision) == before
        assert h.sql(f"SELECT invalidated FROM pack_tests WHERE machine_id='{win}' AND pack='windows'") == "t"
    fault.unlink()


def running_work(h, pid, win):
    url = f"projects/{pid}"
    codex = {"provider": "codex", "workload": "medium"}
    codex_holds = Path(h.env["CODEX_HOME"]) / "holds"
    claude_holds = Path(h.env["CLAUDE_CONFIG_DIR"]) / "holds"
    for folder in (codex_holds, claude_holds):
        folder.mkdir(exist_ok=True)

    def check(name, prompt, **extra):
        run = h.request(url + "/runs", {"selection": codex, "kind": name, "prompt": prompt, **extra})
        h.await_input(run, lambda _: (codex_holds / (name + ".started")).exists(), timeout=60)
        readings(h, pid, win)
        # The reviewer gets the same unit task, including its HOLD marker.
        for folder in (codex_holds, claude_holds):
            (folder / name).touch()
        return h.wait_for(run, "verified", pid, timeout=90)

    check("build", "Correct addition HOLD:build")
    h.request(url + "/team", {"mode": "small"})
    units = [{"title": "First", "kind": "build", "task": 'HOLD~:sprint DO {"write":{"one.txt":"one"}}'},
             {"title": "Next", "kind": "build", "requires": [1],
              "task": 'DO {"needs":["one.txt"],"write":{"two.txt":"two"}}'}]
    sprint = check("sprint", "Keep notes.\nPARALLEL " + json.dumps(units), planner=codex, max_units=2,
                   reviewer={"provider": "claude", "model": "sonnet", "workload": "medium"})
    assert "two.txt" in sprint["delivery"]["conclusion"]["summary"]
    print("✓ A build and dependent sprint units finish across a missed check, recovery and runner upgrade", flush=True)


def exercise(h, project, fresh):
    call, cli, sql = h.request, h.cli, h.sql
    pid, other, local = project["id"], fresh["id"], project["machine_id"]
    url = f"projects/{pid}"
    endpoint = url + "/environments"

    def env(machine, project_id=pid):
        return next(t for t in call(f"projects/{project_id}/environments")["environments"] if t["id"] == machine)

    def test(machine, pack, project_id=pid, **opts):
        target = env(machine, project_id)
        return call(f"projects/{project_id}/environments/{machine}/test",
                    {"revision": target["settings_revision"], "machine_revision": target["revision"],
                     "pack": pack}, **opts)

    assert all(p["version"] == (2 if p["id"] == "windows" else 1) and p["test"] for p in call(endpoint)["packs"])
    test(local, "linux", status=400)
    cli("env", "configure", pid, local, "--revision", str(env(local)["settings_revision"]),
        "--pack", "linux", "--pack", "pm2", "--pack", "postgres")
    assert env(local)["pack_versions"] == {"linux": 1, "postgres": 1, "pm2": 1}
    test(local, "unknown", status=400)
    test(local, "linux", remote=h.USER, status=403)
    check_url = f"{endpoint}/{local}/test"
    payload = {"revision": env(local)["settings_revision"], "machine_revision":1,"pack":"linux"}
    call(check_url, {**payload, "script": "false"}, status=422, raw=True)
    call(check_url, {**payload, "revision": 0}, status=409)
    call(check_url, {**payload, "machine_revision": 0}, status=409)
    cli("machine", "pause", local, "--revision", "1", "--pause-revision", "1")
    test(local, "linux", status=409)
    cli("machine", "resume", local, "--revision", "1", "--pause-revision", "2")
    for pack in ["linux", "postgres"] + (["pm2"] if shutil.which("pm2") else []):
        receipt = cli("env", "test", pid, local, pack, "--revision", str(payload["revision"]),
                      "--machine-revision", "1")
        assert receipt["status"] == "passed" and receipt["observed"], (pack, receipt)
        assert env(local)["readiness"][pack]["test"] == receipt
        assert env(local)["readiness"][pack]["state"] == "passed"
        assert not list((h.state / "runner-scratch").iterdir())
        print("✓ Local", pack, receipt["observed"], flush=True)
    assert sql("SELECT count(*) FROM runs") == sql("SELECT count(*) FROM model_usage") == "0"
    assert sql("SELECT datname FROM pg_database WHERE datname='subfloor_test'") == ""
    assert not (Path(os.environ["HOME"]) / ".pm2").exists()

    from git_handoff import snapshot
    before = snapshot(h.repo), snapshot(Path(fresh["path"]))
    vm = pair(h, project, fresh)
    fault = h.state / "setup-fault"
    last = h.state / "last-setup"
    cli("env", "configure", pid, vm, "--revision", "1", "--pack", "postgres",
        "--verify", "echo project-one", "--activate")
    cli("env", "configure", other, vm, "--revision", "1", "--pack", "postgres",
        "--verify", "echo initial", "--activate")
    cli("env", "configure", other, vm, "--revision", "2", "--verify", "echo private-custom",
        "--live-drive", "echo private-drive")

    assert testbox.designate(h, "linux-dev") == vm

    def readiness(machine, pack, expected):
        item = next(m for m in call("machines")["machines"] if m["id"] == machine)
        rows = [p for p in item["projects"] if pack in p["packs"]]
        assert len(rows) == 2, rows
        for p in rows:
            value = p["readiness"][pack]
            assert value["state"] == expected, value
            assert value == env(machine, p["id"])["readiness"][pack]
        return rows[0]["readiness"][pack]["test"]

    check = f"{endpoint}/{vm}/check"
    call(url + "/members", {"login": h.USER, "role": "admin"})
    assert other not in json.dumps(call(endpoint, remote=h.USER))
    call("machines", remote=h.USER, status=403)
    revisions = f"SELECT environment_revision FROM projects WHERE machine_id='{vm}' ORDER BY id"
    before_checks = sql(revisions)
    initial = call(check, {}, remote=h.USER)["observation"]
    assert initial["runner_version"] and initial["pack_versions"]["postgres"] == 1, initial
    assert readiness(vm, "postgres", "available") is None
    fault.write_text("missing")
    call(check, {}, remote=h.USER)
    readiness(vm, "postgres", "missing")
    fault.unlink()
    passed = test(vm, "postgres", remote=h.USER)
    assert passed["status"] == "passed" and "PostgreSQL" in passed["observed"], passed
    assert readiness(vm, "postgres", "passed") == passed
    h.stop()
    h.launch()
    assert readiness(vm, "postgres", "passed") == passed
    fault.write_text("missing")
    call(check, {})
    assert readiness(vm, "postgres", "missing") == passed
    fault.unlink()
    call(check, {})
    assert readiness(vm, "postgres", "stale") == passed
    repaired = test(vm, "postgres")
    assert repaired["checked_at"] != passed["checked_at"] and repaired["status"] == "passed"
    assert readiness(vm, "postgres", "passed") == repaired
    last.unlink(missing_ok=True)
    fault.write_text("busy-example")
    with ThreadPoolExecutor(1) as pool:
        future = pool.submit(test, vm, "postgres")
        try:
            until(last.exists)
            assert not future.done()
            assert readiness(vm, "postgres", "passed") == repaired
        finally:
            fault.unlink()
        assert future.result(timeout=30)["status"] == "passed"
    last.unlink()
    sql(f"UPDATE pack_tests SET checked_at=now()-interval '6 minutes' WHERE machine_id='{vm}'")
    call(check, {})
    readiness(vm, "postgres", "stale")
    fault.write_text("legacy")
    result = test(vm, "postgres")
    assert result["status"] == "unknown" and not result["runner_version"] and not last.exists()
    readiness(vm, "postgres", "available")
    fault.write_text("version")
    assert test(vm, "postgres")["status"] == "unknown" and not last.exists()
    readiness(vm, "postgres", "unsupported")
    for mode, status in (("failed","failed"), ("wrong","unknown"), ("oversize","unknown")):
        fault.write_text(mode)
        result = test(vm, "postgres")
        assert result["status"] == status and not result["observed"]
        assert readiness(vm, "postgres", status) == result
        assert "private-" not in json.dumps(call(endpoint, remote=h.USER))
    fault.write_text("changed")
    assert test(vm, "postgres")["runner_version"] == "9.0.0"
    fault.unlink()
    call(check, {})
    readiness(vm, "postgres", "stale")
    assert sql(revisions) == before_checks
    cli("machine", "edit", vm, "--revision", "1", "--name", "Renamed Linux")
    assert readiness(vm, "postgres", "stale")["machine_revision"] == 1
    assert test(vm, "postgres")["machine_revision"] == 1
    prior = readiness(vm, "postgres", "passed")
    print("✓ One paired PostgreSQL repair clears both projects. Expiry, connection edits and incompatible or legacy runners preserve honest evidence", flush=True)

    # Revoke while an actual request is in flight. A late successful runner
    # response cannot replace current evidence or start an assignment.
    last.unlink()
    fault.write_text("wait")
    with ThreadPoolExecutor(1) as pool:
        future = pool.submit(test, vm, "postgres", remote=h.USER, status=409)
        until(last.exists)
        assert not future.done()
        call(url + "/runs", {"kind": "build", "prompt": "Must wait"}, status=409)
        call(url + "/members", {"login": h.USER, "role": "user"})
        fault.unlink()
        future.result()
    assert readiness(vm, "postgres", "passed") == prior
    assert sql("SELECT count(*) FROM runs") == sql("SELECT count(*) FROM model_usage") == "0"
    assert (snapshot(h.repo), snapshot(Path(fresh["path"]))) == before
    for target in [pid, other]:
        assert env(vm, target)["settings_revision"] == (2 if target == pid else 3)
        assert env(vm, target)["verify"] == ("echo project-one" if target == pid else "echo private-custom")
        assert env(vm, target)["live_drive"] == ("" if target == pid else "echo private-drive")
    cli("env", "configure", pid, vm, "--revision", "2", "--clear-packs")
    assert env(vm)["pack_versions"] == env(vm)["readiness"] == {}
    assert env(vm, other)["readiness"]["postgres"]["test"] == prior
    print("✓ Busy targets, revocation, project-specific settings, removal and unchanged checkouts", flush=True)

    # Exercise the Linux runner before switching to Windows. A former
    # pooled target is historical, not an assignment to reactivate.
    import acceptance
    acceptance.settings(h, project, target=vm, packs=["linux"])
    run = acceptance.approve(h, project)
    acceptance.integrate(h, project, run)
    fault.write_text("legacy")
    acceptance.start(h, run)
    assert acceptance.wait(h, run)["current"]
    assert test(vm, "linux")["status"] == "unknown"
    fault.unlink()

    win = windows(h, project)
    cli("env", "attach", other, win)
    for project_id, year in ((pid,"2024"), (other,"2025")):
        cli("env", "configure", project_id, win, "--revision", "1", "--pack", "windows", "--pack", "revit",
            "--revit-year", year, "--activate", "--verify", "echo check")
    assert testbox.designate(h, "win-dev") == win
    assert test(win, "revit")["status"] == "passed"
    fault.write_text("runtime-example")
    assert "No .NET SDK" in test(win, "revit")["detail"]
    fault.write_text("sdk-example")
    assert test(win, "revit")["status"] == "passed"
    fault.unlink()
    assert json.loads(last.read_text())["revit_year"] == "2024"
    assert env(win, other)["readiness"]["revit"]["test"] is None
    assert test(win, "revit", other)["status"] == "passed"
    assert "2024" in env(win)["readiness"]["revit"]["test"]["observed"]
    assert "2025" in env(win, other)["readiness"]["revit"]["test"]["observed"]
    body = {"action":"configure","id":win,"revision":2,"packs":["windows","revit"],
            "verify":"echo check","activate":True}
    call(endpoint, {**body,"packs":["revit"]}, status=400)
    call(endpoint, {**body,"revit_year":"2025;exit"}, status=400)
    call(endpoint, {**body,"revit_year":"2023"})
    call(endpoint + "/" + win + "/check", {})
    assert env(win)["readiness"]["revit"]["state"] == "missing"
    assert test(win, "revit")["status"] == "unknown"
    assert "Install the selected Revit year" in test(win, "revit")["detail"]
    fault.write_text("sdk-example")
    assert "Found: 2024, 2025." in test(win, "revit")["detail"]
    fault.unlink()
    assert json.loads(last.read_text())["revit_year"] == "2025"
    call(endpoint, {**body,"revision":3,"revit_year":"2024"})
    sql(f"""UPDATE project_environments SET pack_versions='{{"revit":0,"windows":2}}'
           WHERE project_id='{pid}' AND machine_id='{win}'""")
    cli("env", "configure", pid, win, "--revision", "4", "--verify", "echo changed")
    assert env(win)["pack_versions"]["revit"] == 0
    assert env(win)["readiness"]["revit"]["state"] == "unsupported"
    test(win, "revit", status=409)
    cli("env", "configure", pid, win, "--revision", "5", "--update-pack", "revit")
    assert env(win)["pack_versions"]["revit"] == 1 and env(win)["revit_year"] == "2024"
    print("✓ Explicit version updates and separate Revit years on a simulated Windows runner", flush=True)

    integrated = acceptance.endpoint(run)
    verify = h.state / "last-verify"
    verify.unlink(missing_ok=True)
    fault.write_text("wait")
    last.unlink()
    with ThreadPoolExecutor(1) as pool:
        future = pool.submit(test, win, "revit")
        until(last.exists)
        fault.unlink()
        assert future.result()["status"] == "passed"
    fault.write_text("wait")
    acceptance.start(h, run)
    until(verify.exists)
    last.unlink(missing_ok=True)
    with ThreadPoolExecutor(1) as pool:
        setup = pool.submit(test, win, "revit")
        try:
            assert not setup.done() and not last.exists()
        finally:
            fault.unlink()
        assert setup.result(timeout=30)["status"] == "passed"
    current = acceptance.wait(h, run)
    assert current["current"] and current["target"]["revit_year"] == verify.read_text() == "2024"
    assert current["target"]["pack_versions"] == {"revit":1,"windows":2}
    fault.write_text("changed")
    call(endpoint + "/" + win + "/check", {})
    assert call(integrated)["checks"][0]["current"]
    assert env(win)["readiness"]["revit"]["state"] == "stale"
    fault.unlink()
    call(endpoint + "/" + win + "/check", {})
    assert call(integrated)["checks"][0]["current"]
    assert env(win)["readiness"]["revit"]["state"] == "stale"
    print("✓ Setup and integrated checks exclude each other. A runner change invalidates setup evidence, not the integrated check. Legacy verification still works.", flush=True)

    for year, samples in (("2024",0), ("2025",0), ("2024",1)):
        cli("env", "configure", pid, win, "--revision", str(env(win)["settings_revision"]), "--revit-year", year)
        verify.unlink(missing_ok=True)
        fault.write_text("wait")
        started = call(url + "/runs", {"kind":"build", "prompt":"Correct addition"})
        until(verify.exists)
        with ThreadPoolExecutor(1) as pool:
            setup = pool.submit(test, win, "revit")
            try:
                assert not setup.done()
            finally:
                fault.unlink()
            assert setup.result(timeout=30)["status"] == "passed"
        build = h.wait_for(started, "verified", pid)
        assert build["revit_year"] == verify.read_text() == year
        assert build["pack_versions"] == {"revit":1,"windows":2}
        assert build["timing"]["samples"] == samples, build["timing"]
    print("✓ Saved verification uses each selected year, shares only matching timing history and excludes concurrent setup tests", flush=True)

    assert test(win, "windows")["status"] == "passed"
    running_work(h, pid, win)

    import packs_runner
    packs_runner.exercise()
