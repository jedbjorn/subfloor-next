"""Reproducible, disposable shared-server workload for a small Linux host.

The measurements describe this data set and test machine. They are reported
without imposing a load-time SLA on different hardware or real providers.
"""
from concurrent.futures import ThreadPoolExecutor
import json
from math import ceil
from pathlib import Path
from statistics import median
import subprocess
from time import perf_counter


def memory(pid):
    readings = {}
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith(("VmRSS:", "VmHWM:")):
            readings[line.split(":")[0]] = int(line.split()[1]) / 1024
    return readings


def seed(host, project, fresh):
    api, sql, repo, primary, second = host.request, host.sql, host.repo, project["id"], fresh["id"]
    projects = [primary, second]
    for n in range(15):
        projects.append(api("projects", {"path": str(repo.parent / f"example-{n}"), "create": True})["id"])
    # Use the normal project provisioning path above and synthetic archived
    # receipts below. No provider, database export or legacy instance is used.
    sql(f"""INSERT INTO conversations(project_id,owner_login,title,role,updated_at)
        SELECT p.id,'local',p.name || ' task ' || n,'DEV',now() - n*interval '1 hour'
        FROM projects p CROSS JOIN LATERAL
        generate_series(1,CASE WHEN p.id='{primary}' THEN 600 ELSE 160 END) n;
        INSERT INTO runs(conversation_id,kind,prompt,answer,status,created_at,started_at,
                         finished_at,dev,verify,machine_id,environment_revision)
        SELECT c.id, CASE WHEN n=1 THEN 'sprint' WHEN n IN (2,4,6) THEN 'build' ELSE 'ask' END,
          c.title || ' request ' || n,repeat('Discussion of the result. ',16),
          CASE WHEN n IN (3,5) THEN 'complete' ELSE 'verified' END,
          at_time - interval '100 seconds',at_time - interval '85 seconds',
          at_time,p.dev,'test',p.machine_id,p.environment_revision
        FROM conversations c JOIN projects p ON p.id=c.project_id
        CROSS JOIN generate_series(1,6) n
        CROSS JOIN LATERAL (SELECT c.updated_at - (6-n)*interval '5 minutes' AS at_time) stamp;
        ANALYZE runs; ANALYZE conversations;""")
    assert sql("SELECT count(*) FROM conversations") == "3160"
    assert sql("SELECT count(*) FROM runs") == "18960"
    assert sql("SELECT count(distinct machine_id) FROM projects") == "1"
    return projects


def events(h, project, fresh):
    """One person's change reaches the other's page, on a server with this much in it."""
    seed(h, project, fresh)
    profile = Path(h.request("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    subprocess.run(["node", "tests/events.mjs", str(h.port), str(h.state / "proxy-port"),
                    h.HOST, h.OWNER, h.USER, project["id"], fresh["id"]], check=True, timeout=120)


def exercise(host, project, fresh):
    repo, primary, second = host.repo, project["id"], fresh["id"]
    baseline = memory(host.daemon.pid)
    projects = seed(host, project, fresh)

    def check_label(run, title):
        ref = run["work_ref"]
        assert ref["id"] == run["id"] and ref["title"] == title and ref["number"] > 0
        assert run["feature_ref"] is None

    def observe(path):
        start = perf_counter()
        _, body = host.request(path, raw=True)
        elapsed = (perf_counter() - start) * 1000
        result = json.loads(body)
        if path.startswith("state"):
            project = path.split("=")[1]
            assert result["project_id"] == project and len(result["projects"]) == len(projects)
            assert len(result["conversations"]) == (500 if project == primary else 160)
            assert all(c["project_id"] == project for c in result["conversations"])
            assert all(c["work_ref"]["title"] == c["title"] + " request 6"
                       for c in result["conversations"])
            assert len(result["runs"]) == 6
            assert result["conversations"][0]["work_ref"] == result["runs"][-1]["work_ref"]
            assert result["questions"] == 0
            assert len(result["sprints"]) == len(result["mini_sprints"]) == 50
            assert all(not card["verification"] and not card["diff"]
                       for card in result["sprints"] + result["mini_sprints"])
            for run in result["runs"] + result["sprints"] + result["mini_sprints"]:
                if run["kind"] == "ask":
                    assert run["work_ref"] is None
                else:
                    check_label(run, run["prompt"])
        elif path == "status":
            assert result["running"] == result["action_needed"] == 0
        elif path == "project-badges":
            assert result == {pid: "finished" for pid in projects}
        elif path == "check-in":
            assert result == {"questions": [], "active": [], "recent": [],
                              "totals": {"questions": 0, "active": 0, "recent": 0}}
        else:
            assert len(result["runs"]) == 100
            assert sum(run["kind"] == "sprint" for run in result["runs"]) == 50
            for run in result["runs"]:
                check_label(run, run["title"])
        return elapsed, len(body)

    def measure(name, paths, clients=1):
        observe(paths[0])
        with ThreadPoolExecutor(max_workers=clients) as workers:
            results = list(workers.map(observe, paths))
        times = sorted(t for t, _ in results)
        p95 = times[ceil(0.95 * len(times)) - 1]
        largest = max(n for _, n in results)
        size = f"{largest} bytes" if largest < 1024 else f"{largest / 1024:.1f} KiB"
        print(f"  {name}, {clients} client(s), {len(paths)} reads, "
              f"median {median(times):.1f} ms, p95 {p95:.1f} ms, max {size}", flush=True)

    print("Shared-server fixture with 17 projects, 3,160 chats and 18,960 turns", flush=True)
    measure("Tray status", ["status"] * 20)
    measure("Check in", ["check-in"] * 20)
    measure("Project badges", ["project-badges"] * 20)
    measure("Timing history", [f"projects/{primary}/timing"] * 20)
    measure("Busy project", [f"state?project={primary}"] * 20)
    measure("Project switching", [f"state?project={pid}" for pid in projects] * 2, 3)
    final = memory(host.daemon.pid)
    print(f"✓ Scoped responses from one host process, RSS {baseline['VmRSS']:.1f} MiB before, "
          f"{final['VmRSS']:.1f} MiB after, peak {final['VmHWM']:.1f} MiB. "
          "Excludes PostgreSQL, desktop and model processes.", flush=True)
