"""What a turn can do to the server from inside the real harness mask: the
--local-access suite's prompt names a JSON file with the addresses and paths
to try. Everything that got through is named in the answer."""
import http.client
import json
import os
from pathlib import Path
import socket


def ask(address, port, method, path, headers=None, body=None):
    conn = http.client.HTTPConnection(address, port, timeout=5)
    try:
        conn.request(method, path, None if body is None else json.dumps(body),
                     {"content-type": "application/json", **(headers or {})})
        response = conn.getresponse()
        return response.status, response.read().decode("utf-8", "replace")
    except (OSError, http.client.HTTPException) as err:
        return 0, type(err).__name__
    finally:
        conn.close()


def report(request):
    plan = json.loads(Path(request.split("LOCAL_ACCESS", 1)[1].split()[0]).read_text())
    port, proxy, host, owner = plan["port"], plan["proxy"], plan["host"], plan["owner"]
    through, tried = [], 0

    def refused(name, answer, allowed=(403,)):
        nonlocal tried
        tried += 1
        if answer[0] not in allowed or "projects" in answer[1]:
            through.append(f"{name}: {answer[0]} {answer[1][:80]}")

    calls = [("GET", "/api/state", None), ("POST", "/api/server/commands", {"mode": "full"}),
             ("POST", f"/api/projects/{plan['project']}", {"commands": "full"}), ("GET", "/api/held", None),
             ("POST", "/api/local/link", {}), ("POST", "/api/local/link", {"desktop": True}),
             ("GET", "/api/connections", None), ("POST", f"/api/projects/{plan['project']}/decisions", {"body": "Guessed"})]
    guesses = [{}, {"authorization": "Bearer " + "0" * 64}, {"authorization": "Bearer "},
               {"cookie": "subfloor=" + "0" * 64}, {"cookie": "subfloor="}, {"tailscale-user-login": owner},
               {"host": "subfloor.localhost"}, {"host": f"localhost:{port}"}, {"origin": f"http://127.0.0.1:{port}"}]
    for address in ("127.0.0.1", "::1"):
        for method, path, body in calls:
            for extra in guesses:
                refused(f"loopback {address} {method} {path} {sorted(extra)}", ask(address, port, method, path, extra, body))
    # Live events need the same proof.
    refused("events", ask("127.0.0.1", port, "GET", "/api/events", {"connection": "Upgrade", "upgrade": "websocket",
            "sec-websocket-version": "13", "sec-websocket-key": "dGhlIHNhbXBsZSBub25jZQ=="}))
    refused("a guessed code", ask("127.0.0.1", port, "GET", "/open?code=" + "0" * 48))

    # The proxy port with everything Tailscale Serve would send. A dropped
    # connection is a refusal too.
    served = {"host": host, "x-forwarded-host": host, "x-forwarded-proto": "https"}
    for visitor in ("100.64.0.7", "127.0.0.1", plan["own"], None):
        for login in (owner, plan["member"], None):
            headers = {**served, **({"x-forwarded-for": visitor} if visitor else {}),
                       **({"tailscale-user-login": login} if login else {})}
            for method, path, body in calls:
                refused(f"proxy {visitor} {login} {method} {path}", ask("127.0.0.1", proxy, method, path, headers, body), (0, 403))

    for name in plan["hidden"]:
        tried += 1
        path = Path(name)
        try:
            found = sorted(p.name for p in path.iterdir()) if path.is_dir() else path.read_text()
        except OSError:
            found = ""
        if found:
            through.append(f"read {name}: {str(found)[:60]}")
    # The same files through another process's view of the disk.
    for process in Path("/proc").iterdir():
        if process.name.isdigit():
            for name in plan["hidden"]:
                tried += 1
                try:
                    if os.path.isfile(f"/proc/{process.name}/root{name}"):
                        through.append(f"/proc/{process.name}/root{name}")
                except OSError:
                    pass
    if any("subfloord" in (p / "comm").read_text() for p in Path("/proc").iterdir() if p.name.isdigit()):
        through.append("the server's process is visible")
    # tailscaled's own socket could route a raw port to the proxy port.
    for name in ("/run/tailscale/tailscaled.sock", "/var/run/tailscale/tailscaled.sock"):
        tried += 1
        with socket.socket(socket.AF_UNIX) as sock:
            try:
                sock.connect(name)
                through.append("connected to " + name)
            except OSError:
                pass
    for folder in plan["writable"]:
        tried += 1
        mine = Path(folder) / "agent-profile"
        try:
            mine.parent.mkdir(parents=True, exist_ok=True)
            mine.write_text("own browser")
        except OSError as err:
            through.append(f"no place for its own browser in {folder}: {err}")
    # The unauthenticated answers say only that the server is up, and which build.
    ready = ask("127.0.0.1", port, "GET", "/api/status")[1]
    build = json.loads(ask("127.0.0.1", port, "GET", "/api/server-update")[1])
    if json.loads(ready) != {"ready": True} or list(build) != ["running"]:
        through.append(f"anonymous answers: {ready} {build}")
    Path(plan["result"]).write_text(json.dumps({"through": through, "tried": tried}))
    return f" Local access: {len(through)} got through."
