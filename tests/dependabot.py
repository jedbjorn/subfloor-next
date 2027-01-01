#!/usr/bin/python3 -I
"""Local GitHub CLI stand-in for disposable maintenance tests."""
import json
import os
from pathlib import Path
import shutil
import sys
import time


def install(h):
    executable = h.state.parent / "fixture-dependabot"
    assert not executable.is_symlink()
    h.env.update(SF_GH=str(executable), GH_CONFIG_DIR=str(h.state.parent / "gh"))
    if not executable.exists():
        shutil.copyfile(__file__, executable)
        executable.chmod(0o700)


def scenario(h, repo, alerts, pulls, *, identity=None, routes=None):
    file = h.state.parent / "dependabot.json"
    data = json.loads(file.read_text()) if file.exists() else {}
    data[repo] = {"alerts": alerts, "pulls": pulls, "identity": identity, "routes":routes or {}}
    pending = file.with_suffix(".pending")
    pending.write_text(json.dumps(data))
    pending.replace(file)
    return file


def alert(repo, number=1, *, ecosystem="npm", package="minimist", manifest="package-lock.json",
          advisory="GHSA-xvch-5gv4-984h", severity="high", version="1.2.8"):
    dependency = {"ecosystem": ecosystem, "name": package}
    return {
        "number": number, "state": "open",
        "url": f"https://api.github.com/repos/{repo}/dependabot/alerts/{number}",
        "html_url": "https://private.invalid/PRIVATE_ALERT_URL",
        "dependency": {"package": dependency, "manifest_path": manifest},
        "security_advisory": {"ghsa_id": advisory, "severity": severity, "description": "PRIVATE_DESCRIPTION"},
        "security_vulnerability": {
            "package": dependency.copy(), "severity": severity,
            "first_patched_version": {"identifier": version} if version is not None else None,
        },
    }


def pull(repo, number=42, *, head="a"*40, base="b"*40, bot=True, ref="PRIVATE_REF"):
    return {
        "number": number, "state": "open", "url": f"https://api.github.com/repos/{repo}/pulls/{number}",
        "user": ({"login": "dependabot[bot]", "id": 49699333, "type": "Bot"} if bot else
                 {"login": "someone", "id": 123, "type": "User"}),
        "head": {"sha": head, "repo": {"full_name": repo}, "ref": "dependabot/" + ref},
        "base": {"sha": base, "repo": {"full_name": repo}},
        "title": "Bump PRIVATE_DEP from PRIVATE_VERSION", "body": "PRIVATE_PROMPT",
        "html_url": "https://private.invalid/PRIVATE_PULL_URL",
    }


def fixture():
    root = Path(__file__).parent
    assert Path.cwd() == Path("/") and Path(os.environ["HOME"]) == root
    assert os.environ["GH_CONFIG_DIR"] == str(root / "gh")
    assert not ({"GH_TOKEN", "GITHUB_TOKEN", "SF_STATE", "GIT_DIR", "SF_DATABASE_URL",
                 "SSH_AUTH_SOCK", "CODEX_HOME"} & os.environ.keys())
    args = sys.argv[1:]
    with (root / "dependabot.log").open("a") as out:
        print(args[-1], file=out)
    if args == ["auth", "status", "--hostname", "github.com"]:
        return
    assert args[:-1] == [
        "api", "--hostname", "github.com", "--method", "GET", "--include",
        "-H", "Accept: application/vnd.github+json", "-H", "X-GitHub-Api-Version: 2026-03-10",
    ]
    assert os.environ["GH_PROMPT_DISABLED"] == os.environ["GH_NO_UPDATE_NOTIFIER"] == "1"
    configs = json.loads((root / "dependabot.json").read_text())
    _, prefix, owner, name, *path = args[-1].split("/", 4)
    assert prefix == "repos"
    source = {"dependabot/alerts?state=open&per_page=100": "alerts",
              "pulls?state=open&per_page=100": "pulls"}.get(path[0]) if path else "identity"
    config = configs[f"{owner}/{name}"]
    items = config[source] if source else config["routes"][path[0]]
    if items == "sleep":
        (root / "waiting").touch()
        while not (root / "release").exists():
            time.sleep(.01)
        items = []
    if items == "unavailable":
        sys.exit("PRIVATE_TOKEN")
    print("HTTP/2.0 200 OK\r\nX-Private: PRIVATE_HEADER")
    if items == "partial":
        print('Link: <PRIVATE_URL>; rel="next"')
        items = []
    print()
    print("{" if items == "malformed" else json.dumps(items))


if __name__ == "__main__":
    fixture()
