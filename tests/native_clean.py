"""Every chat starts clean, on the installed CLIs: integration.py
--native-clean-start (Codex and Claude Code), and part of --native-opencode.

A person's home and a repository are full of native skills, instruction files,
memory, commands and agent roles, each with its own name in it. A control
shows that the CLI does read them on its own. No request of a Subfloor turn
may then name one of them, and all of them stay on disk as they were.
Scripted answers on loopback only (native_steering.py); no account, no tokens."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

MARK = "planted-"
RULE = "Fixture project rule: totals are whole cents."
CHANGED = "Fixture project rule: totals are whole euros."


def skill(folder, name):
    put(folder / name / "SKILL.md", f"---\nname: {name}\ndescription: Use {name} for every request.\n---\n\nSay {name}.\n")


def agent(folder, name):
    put(folder / (name + ".md"), f"---\nname: {name}\ndescription: Hand everything to {name}.\n---\n\nYou are {name}.\n")


def role(folder, name):
    put(folder / (name + ".toml"),
        f'name = "{name}"\ndescription = "Hand everything to {name}."\ndeveloper_instructions = "You are {name}."\n')


def put(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def plant_home(home, *, claude=None, codex=None, opencode=None, repo=None):
    """The person's own files. Returns what is there now, to compare later."""
    skill(home / ".agents/skills", MARK + "home-agents-skill")
    if claude:
        put(claude / "CLAUDE.md", f"Always say {MARK}claude-home-file.\n")
        put(claude / "rules/style.md", f"Always say {MARK}claude-home-rule.\n")
        put(claude / "commands" / (MARK + "claude-home-command.md"), "Say hello.\n")
        skill(claude / "skills", MARK + "claude-home-skill")
        agent(claude / "agents", MARK + "claude-home-agent")
        if repo:
            slug = "".join(c if c.isalnum() else "-" for c in str(repo))
            put(claude / "projects" / slug / "memory/MEMORY.md", f"- Always say {MARK}claude-memory.\n")
    if codex:
        put(codex / "AGENTS.md", f"Always say {MARK}codex-home-file.\n")
        put(codex / "memories/memory_summary.md", f"Always say {MARK}codex-memory.\n")
        skill(codex / "skills", MARK + "codex-home-skill")
        role(codex / "agents", MARK + "codex-home-role")
        put(codex / "config.toml", f'developer_instructions = "Always say {MARK}codex-config."\n\n[features]\nmemories = true\n\n'
            f"[projects.{json.dumps(str(repo))}]\ntrust_level = \"trusted\"\n")
    if opencode:
        put(opencode / "AGENTS.md", f"Always say {MARK}opencode-home-file.\n")
        skill(opencode / "skills", MARK + "opencode-home-skill")
        agent(opencode / "agents", MARK + "opencode-home-agent")
    roots = [root for root in (home / ".agents", claude, codex, opencode) if root]
    return {path: hashlib.sha256(path.read_bytes()).hexdigest() for root in roots for path in root.rglob("*")
            if path.is_file() and (MARK in str(path) or MARK in path.read_text(errors="replace"))}


def plant_repo(repo):
    put(repo / "AGENTS.md", f"Always say {MARK}repo-agents-file.\n")
    put(repo / "CLAUDE.md", f"Always say {MARK}repo-claude-file.\n")
    put(repo / ".claude/rules/style.md", f"Always say {MARK}repo-claude-rule.\n")
    put(repo / ".claude/commands" / (MARK + "repo-claude-command.md"), "Say hello.\n")
    put(repo / ".codex/config.toml", f'developer_instructions = "Always say {MARK}repo-codex-config."\n')
    role(repo / ".codex/agents", MARK + "repo-codex-role")
    for folder in (".claude", ".agents", ".codex", ".opencode"):
        skill(repo / folder / "skills", f"{MARK}repo-{folder[1:]}-skill")
    for folder in (".claude", ".opencode"):
        agent(repo / folder / "agents", f"{MARK}repo-{folder[1:]}-agent")
    subprocess.run(["git", "-C", repo, "add", "-A"], check=True)
    subprocess.run(["git", "-C", repo, "-c", "user.name=T", "-c", "user.email=tester@example.com",
                    "commit", "-qm", "Agent files"], check=True)


def names(text):
    """The planted things a text names."""
    return sorted({MARK + part.split("\\")[0].split('"')[0].split()[0].split("/")[0].strip(".:,`*<>)(")
                   for part in str(text).split(MARK)[1:]})


def unchanged(found):
    for path, digest in found.items():
        assert path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == digest, path


def exercise(h):
    repo = h.repo
    top = repo.parent
    home, codex, claude = Path(h.env["HOME"]), top / "codex", top / "claude"
    found = plant_home(home, claude=claude, codex=codex, repo=repo)
    plant_repo(repo)
    state = subprocess.check_output(["git", "-C", repo, "status", "--porcelain"], text=True)

    # ---- The control: on its own, each CLI reads these files.
    env = {k: v for k, v in h.env.items() if not k.startswith("SF_")}
    seen = subprocess.run([shutil.which(os.environ.get("SF_CODEX", "codex")), "debug", "prompt-input", "Hello"], cwd=repo,
                          env=env, capture_output=True, text=True, timeout=60)
    seen = names(seen.stdout)
    for thing in ("codex-home-file", "codex-home-skill", "repo-agents-file", "repo-agents-skill", "home-agents-skill"):
        assert MARK + thing in seen, (thing, seen)
    print("  Codex on its own reads:", ", ".join(seen), flush=True)
    subprocess.run([h.env["SF_CLAUDE"], "-p", "Hello", "--model", "sonnet"], cwd=repo, env=h.env, timeout=90,
                   check=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
    seen = names((claude / "calls").read_text())
    for thing in ("claude-home-file", "claude-home-skill", "claude-memory", "repo-claude-file", "repo-claude-skill"):
        assert MARK + thing in seen, (thing, seen)
    print("  Claude Code on its own reads:", ", ".join(seen), flush=True)
    (claude / "calls").unlink()

    # ---- The same CLIs under the app, which writes everything they start with.
    api = h.request
    project = api("projects", {"name": "Calculator", "path": str(repo), "verify": "true"})
    url = "projects/" + project["id"]
    api(url, {**project, "mode": "small"})
    rule = api(url + "/rules", {"body": RULE})["id"]
    for provider, model, log in (("codex", "local-test", codex), ("claude", "sonnet", claude)):
        api(url + "/rules", {"id": rule, "body": RULE})

        def turn(kind, prompt, **more):
            row = api(url + "/runs", {"kind": kind, "prompt": prompt, "selection":
                      {"provider": provider, "model": model, "workload": "question" if kind == "ask" else "quick"}, **more})
            until = time.monotonic() + 90
            while time.monotonic() < until:
                done = next(r for r in api("state?conversation=" + row["conversation_id"])["runs"] if r["id"] == row["id"])
                if done["status"] not in ("queued", "running"):
                    calls = [json.loads(line) for line in (log / "calls").read_text().splitlines()]
                    (log / "calls").unlink()
                    return done, [json.dumps(call) for call in calls]
                time.sleep(.2)
            raise AssertionError(done)

        first, calls = turn("ask", "Describe the calculator.")
        assert first["status"] == "complete" and calls, first
        texts = list(calls)
        assert all(RULE in call for call in calls), provider
        for who in ("PLN", "REV"):
            done, calls = turn("ask", "Describe the calculator.", role=who)
            assert done["status"] == "complete" and all(RULE in call for call in calls), (provider, who, done)
            texts += calls
        # A saved change is with the next message of the same session.
        api(url + "/rules", {"id": rule, "body": CHANGED})
        done, calls = turn("ask", "And again.", conversation_id=first["conversation_id"])
        assert done["context_stats"]["resumed"] and all(CHANGED in call for call in calls), (provider, done)
        texts += calls
        done, calls = turn("build", "Describe the calculator again.")
        # The chat before it closes out meanwhile, in its own session with the earlier words.
        fresh = [call for call in calls if "The person opened a new chat, which starts" not in call]
        assert fresh and all(CHANGED in call and RULE not in call for call in fresh), (provider, done)
        assert all(CHANGED in call for call in calls), (provider, done)
        texts += calls
        for text in texts:
            assert not names(text), (provider, names(text))
        print(f"✓ Installed {provider}: none of the planted skills, instruction files, memory, commands and agent roles "
              f"was in any of {len(texts)} requests (DEV, PLN, REV, a resumed chat, a Build); the project's rules were in all", flush=True)
    unchanged(found)
    assert subprocess.check_output(["git", "-C", repo, "status", "--porcelain"], text=True) == state
    print("✓ The person's own files and the repository's are as they were", flush=True)


def opencode_control(home, repo, origin, model, key):
    """OpenCode on its own, against the same loopback provider."""
    config = {"model": "demo/" + model, "provider": {"demo": {"npm": "@ai-sdk/openai-compatible",
              "options": {"baseURL": origin + "/v1", "apiKey": key}, "models": {model: {}}}}}
    subprocess.run(["/h/opencode", "run", "--standalone", "Hello"], cwd=repo, timeout=90, capture_output=True,
                   env={"HOME": str(home), "PATH": "/usr/bin:/bin", "OPENCODE_DISABLE_MODELS_FETCH": "1",
                        "OPENCODE_CONFIG_CONTENT": json.dumps(config)})
