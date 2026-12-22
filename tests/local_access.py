"""Who the owner is on this computer (src/auth/local.rs, src/auth/peer.rs).
A turn inside the real harness mask, on the host's network and account, is
refused on the loopback port and on the Serve proxy port and cannot read the
token, a browser profile or another server's state. The owner gets in with
the token (sf, sc, the scripts) or with a one-use link that sets a cookie."""
import http.client
import json
import os
from pathlib import Path
import pty
import re
import shutil
import socket
import subprocess
import time

CLAUDE = {"provider": "claude", "workload": "medium", "model": "sonnet"}
CODEX = {"provider": "codex", "workload": "medium"}
# Usual homes of a browser profile and of the desktop client's webview.
PROFILES = (".mozilla/firefox", ".config/chromium", ".config/google-chrome", ".cache/ms-playwright-profile")
OWN = "192.0.2.77"


def check(h, project, fresh):
    api, wait, env = h.request, h.wait_for, h.env
    home, state = Path(env["HOME"]), h.state
    assert home.name.startswith("subfloor-"), home
    token = state / "owner/token"

    def ask(path, method="GET", body=None, port=None, address="127.0.0.1", **headers):
        """Exactly these headers: no token is added."""
        conn = http.client.HTTPConnection(address, port or h.port, timeout=5)
        conn.request(method, path, None if body is None else json.dumps(body),
                     {"content-type": "application/json", **{k.replace("_", "-"): v for k, v in headers.items()}})
        response = conn.getresponse()
        text = response.read().decode("utf-8", "replace")
        conn.close()
        return response.status, dict((k.lower(), v) for k, v in response.getheaders()), text

    def run(*args, **options):
        return subprocess.run(args, cwd=h.ROOT, env=env, text=True, capture_output=True, timeout=30, **options)

    def link(**body):
        answer = api("local/link", body)
        name, code = re.fullmatch(rf"http://([^/:]+):{h.port}/open\?code=([0-9a-f]+)", answer["url"]).groups()
        return name, code, answer

    # From here on, as on a real server: only tailscaled's account is Serve.
    h.stop()
    env.pop("SF_TEST_SERVE_PEER")
    h.launch()

    # ---- The token: private, created on first start, never in the open
    assert token.stat().st_mode & 0o777 == 0o600 and token.parent.stat().st_mode & 0o777 == 0o700
    assert re.fullmatch(r"[0-9a-f]{64}\n", token.read_text())

    # ---- A turn in the real mask
    profiles = [home / name for name in PROFILES[:3]]
    for folder in profiles:
        folder.mkdir(parents=True)
        (folder / "Cookies").write_text("sample cookie store")
    other = home / ".local/state/subfloor-next"
    (other / "owner").mkdir(parents=True, mode=0o700)
    (other / "owner/token").write_text("another server's sample\n")
    (state / "desktop").mkdir(exist_ok=True)
    (state / "desktop/cookies").write_text("sample webview store")
    # In each harness's own data: all an Ask can write.
    folders = {"claude": Path(env["CLAUDE_CONFIG_DIR"]), "codex": Path(env["CODEX_HOME"])}
    scheme = {
        "port": h.port, "proxy": h.proxy_port(), "host": h.HOST, "owner": h.OWNER, "member": h.USER, "own": OWN,
        "project": project["id"], "writable": [str(p) for p in profiles],
        "hidden": [str(p) for p in (token, token.parent, state / "desktop", state / "desktop/cookies", state / "pg",
                                    other / "owner", other / "owner/token",
                                    *(p / "Cookies" for p in profiles))]}
    for folder in folders.values():
        (folder / "plan.json").write_text(json.dumps({**scheme, "result": str(folder / "result.json")}))
    for mode in ("approve", "full"):
        api("server/commands", {"mode": mode})
        # Read-only Ask turns share the host network too.
        for selection, kind in ((CLAUDE, "build"), (CLAUDE, "ask"), (CODEX, "build"), (CODEX, "ask")):
            plan, result = (folders[selection["provider"]] / name for name in ("plan.json", "result.json"))
            result.unlink(missing_ok=True)
            turn = wait(api(f"projects/{project['id']}/runs", {"kind": kind, "selection": selection,
                                                               "prompt": f"LOCAL_ACCESS {plan} "}),
                        "complete" if kind == "ask" else "verified")
            assert "Local access:" in turn["answer"], (selection, kind, turn["answer"])
            seen = json.loads(result.read_text())
            assert seen["through"] == [], (selection, kind, seen)
            assert seen["tried"] > 200, seen
    assert api("state")["commands_default"] == "full"
    api("server/commands", {"mode": "approve"})
    assert all((p / "Cookies").read_text() == "sample cookie store" and not (p / "agent-profile").exists() for p in profiles)
    print(f"✓ Inside the mask, Build and Ask turns on Claude Code and Codex, in both command modes: {seen['tried']} attempts each on the loopback port, the proxy port with "
          "forged headers, the token, the browser profiles and other servers' state got nothing", flush=True)

    # ---- The same proxy requests from outside the mask: the account decides
    forged = dict(host=h.HOST, x_forwarded_host=h.HOST, x_forwarded_for="100.64.0.7", tailscale_user_login=h.OWNER)
    try:
        assert ask("/api/state", port=h.proxy_port(), **forged)[0] == 403
    except (ConnectionError, http.client.HTTPException):
        pass
    print("✓ The proxy port refuses this account even with the paired owner's headers", flush=True)

    # ---- Anonymous answers, which an older version's update script waits for
    status, _, text = ask("/api/status")
    assert (status, json.loads(text)) == (200, {"ready": True})
    status, _, text = ask("/api/server-update")
    build = json.loads(text)
    assert status == 200 and list(build) == ["running"] and sorted(build["running"]) == ["revision", "version"], build
    known = api("server-update")["running"]
    assert build["running"] == {k: known.get(k) for k in build["running"]}, (build, known)
    for path in ("/api/state", "/api/events", "/api/version-notes", "/index.html", "/api/statusx"):
        assert ask(path)[0] == 403, path
    status, headers, page = ask("/")
    assert status == 403 and headers["content-type"].startswith("text/html"), headers
    assert "Open Subfloor with its link" in page and "./scripts/subfloor link" in page and "http" not in page, page
    print("✓ Without a token the local port says only that it is up and which build it runs; its page names one command", flush=True)

    # ---- Links and the cookie
    name, code, answer = link()
    assert answer["expires_in"] == 600 and re.fullmatch(r"subfloor-[0-9a-f]{16}\.localhost", name), answer
    here = f"{name}:{h.port}"
    status, headers, _ = ask("/open?code=" + code, host=f"127.0.0.1:{h.port}")
    assert status == 303 and headers["location"] == answer["url"] and "set-cookie" not in headers, headers
    # Through ssh -L another port reaches the same server.
    assert ask("/open?code=" + code, host="localhost:8080")[1]["location"] == f"http://{name}:8080/open?code={code}"
    status, headers, _ = ask("/open?code=" + code, host=here)
    assert status == 303 and headers["location"] == "/", headers
    cookie, *flags = headers["set-cookie"].split("; ")
    assert flags == ["Path=/", "HttpOnly", "SameSite=Lax", "Max-Age=34560000"], flags
    assert token.read_text().strip() not in cookie
    status, headers, text = ask("/open?code=" + code, host=here)
    assert status == 403 and "used or has expired" in text and "set-cookie" not in headers, text
    assert ask("/open?code=" + code, host=here, cookie=cookie)[1]["location"] == "/"
    assert json.loads(ask("/api/state", host=here, cookie=cookie)[2])["is_owner"]
    assert json.loads(ask("/api/state", host=f"{name}:8080", origin=f"http://{name}:8080", cookie=cookie)[2])["is_owner"]
    assert ask("/", host=here, cookie=cookie)[1]["set-cookie"].startswith(cookie)
    # The cookie counts at its own name only, and only for that name's pages.
    for wrong in (dict(host=f"127.0.0.1:{h.port}"), dict(host="subfloor.localhost"), dict(host=f"x.{here}"),
                  dict(host=here, origin="http://127.0.0.1:5173"), dict(host=here, origin=f"http://{name}:5173")):
        assert ask("/api/state", cookie=cookie, **wrong)[0] == 403, wrong
    _, code, _ = link(seconds=1)
    time.sleep(1.2)
    assert ask("/open?code=" + code, host=here)[0] == 403
    _, code, _ = link(next="/?tab=settings")
    assert ask("/open?code=" + code, host=here)[1]["location"] == "/?tab=settings"
    for bad in ("//elsewhere.example", "https://elsewhere.example", "/\\elsewhere.example"):
        api("local/link", {"next": bad}, status=400)
    # The desktop client's own session, at the address only its webview uses.
    desktop = api("local/link", {"desktop": True})["url"]
    assert desktop.startswith(f"http://127.0.0.1:{h.port}/open?code="), desktop
    status, headers, _ = ask(desktop.removeprefix(f"http://127.0.0.1:{h.port}"))
    session = headers["set-cookie"].split("; ")[0]
    assert status == 303 and session != cookie and "Max-Age" not in headers["set-cookie"], headers
    assert json.loads(ask("/api/state", cookie=session)[2])["is_owner"]
    assert ask("/api/state", cookie=session, host=here)[0] == 403
    print("✓ A link works once and for ten minutes, on any forwarded port; its cookie counts only at the server's own name", flush=True)

    # ---- The owner's commands
    out = run("target/debug/sf", "--port", str(h.port), "status")
    assert out.returncode == 0, out
    hidden = dict(env, SF_STATE=str(home / "none"))
    assert subprocess.run(["target/debug/sf", "--port", str(h.port), "projects"], cwd=h.ROOT, env=hidden,
                          capture_output=True).returncode != 0
    out = run("scripts/subfloor", "status")
    assert out.returncode == 0 and re.search(r": \d+ running, \d+ need action\.$", out.stdout.strip()), out
    out = run("scripts/subfloor", "link")
    assert out.returncode == 0 and re.fullmatch(rf"http://{re.escape(here)}/open\?code=[0-9a-f]+\n", out.stdout), out
    assert ask(out.stdout.strip().split(str(h.port), 1)[1], host=here)[0] == 303
    out = run("./sc", "job", "list", "--project", project["id"], "--json")
    assert out.returncode == 0, out

    # What alpha.3's update script asks of the new server: no token, and only these two.
    fields = subprocess.run(["bash", "-c", '''api() { curl -q --noproxy '*' -sf --max-time 5 "http://127.0.0.1:$SF_PORT/api/$1"; }
api status >/dev/null && api server-update'''], env=env, text=True, capture_output=True)
    assert fields.returncode == 0 and json.loads(fields.stdout) == build, fields
    print("✓ sf, sc, scripts/subfloor status and link act as the owner; the older update script's checks need no token", flush=True)

    # ---- Restart: same token, name and cookie; unopened links are gone
    kept, (_, code, _) = token.read_text(), link()
    h.stop()
    h.launch()
    assert token.read_text() == kept and link()[0] == name
    assert json.loads(ask("/api/state", host=here, cookie=cookie)[2])["is_owner"]
    assert ask("/open?code=" + code, host=here)[0] == 403
    print("✓ A restart keeps the token and signed-in browsers and drops unopened links", flush=True)

    # ---- This computer's own visits through Serve (this account plays Serve here)
    h.stop()
    env["SF_TEST_SERVE_PEER"] = "1"
    h.launch()
    assert api("state", remote=h.OWNER)["is_owner"]
    own = subprocess.run(["ip", "-j", "addr"], capture_output=True, text=True, check=True).stdout
    addresses = [a["local"] for i in json.loads(own) for a in i["addr_info"]]
    for address in {*addresses, "127.0.0.1", "::1", "::ffff:127.0.0.1"}:
        visit = {**forged, "x_forwarded_for": address}
        assert ask("/api/state", port=h.proxy_port(), **visit)[0] == 403, address
        status, _, text = ask("/", port=h.proxy_port(), **visit)
        assert status == 403 and "./scripts/subfloor link" in text, (address, text)
        bearer = "Bearer " + token.read_text().strip()
        assert json.loads(ask("/api/state", port=h.proxy_port(), authorization=bearer, **visit)[2])["is_owner"]
    unnamed = {k: v for k, v in forged.items() if k != "x_forwarded_for"}
    assert ask("/api/state", port=h.proxy_port(), **unnamed)[0] == 403
    print(f"✓ A visit through Serve from one of this computer's {len(addresses)} addresses needs the token; another device's login still works", flush=True)

    # ---- Browsers, with an agent's dev server on another port
    url = api("local/link", {})["url"]
    subprocess.run(["node", "tests/local_access_page.mjs", str(h.port), url, project["id"]], check=True, timeout=90,
                   env={**os.environ, "NODE_OPTIONS": ""}, cwd=h.ROOT)
