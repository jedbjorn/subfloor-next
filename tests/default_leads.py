"""What each role runs on without a saved preset (src/models/defaults.rs): the first model of
its row that is signed in and listed, the rest behind it. Fake CLIs only, no model turns."""
import json
import os
import subprocess
import time
import uuid
from pathlib import Path
from urllib.parse import quote

import ops_admin
from disk import observe

SOL, ASTRA = "gpt-6.2-sol", "gpt-6.3-astra"
KIMI, FLASH = "ollama-cloud/kimi-k3.1-pro", "ollama-cloud/deepseek-v4.1-flash"
ROWS = {
    "PLN": ("high", ["fable", ASTRA, "opus", KIMI]),
    "DEV": ("high", [SOL, "opus", FLASH]),
    "REV": ("medium", ["opus", KIMI, ASTRA]),
    "OPS": ("medium", ["opus", ASTRA, KIMI]),
    "ADM": ("high", [SOL, "sonnet", FLASH]),
}
CONNECT = ("Sign in to Claude Code or Codex in Settings → Connections, or add an "
           "Ollama Cloud, DeepSeek or OpenRouter key in Settings → Vault.")
OLLAMA = "Fixture Ollama Cloud"
OLD = 3  # Seconds after which opening a chat reads the usage again.

CLAUDE_OPS = r'''
if prompt.startswith("Subfloor. Role OPS."):
    import re
    session = str(uuid.uuid4())
    emit("system", subtype="init", cwd=str(Path.cwd()), tools=[f"mcp__{LEAD}__{t}" for t in daemon_tools],
         permissionMode="dontAsk", additional_directories=[],
         mcp_servers=[{"name": LEAD, "status": "connected", "source": "sdk"}])
    if "Claude at its limit" in prompt.split("Current operator request:\n")[-1]:
        emit("rate_limit_event", rate_limit_info={"status": "rejected", "rateLimitType": "five_hour",
                                                  "resetsAt": int(time.time()) + 3600})
        emit("result", subtype="success", is_error=True, result="limit", num_turns=1, stop_reason="stop_sequence",
             terminal_reason="api_error", api_error_status=429, api_error_type="rate_limit_error")
        sys.exit(1)
    emit("result", subtype="success", is_error=False, result="Claude Code answered.")
    sys.exit(0)
'''


def provider(model):
    return "opencode" if "/" in model else "codex" if model.startswith("gpt") else "claude"


def codex_model(name, efforts=("low", "medium", "high", "xhigh")):
    return {"model": name, "displayName": name, "isDefault": False,
            "supportedReasoningEfforts": [{"reasoningEffort": e} for e in efforts]}


def claude_model(name, **extra):
    return {"value": name, "name": name.title(), "resolved": "claude-" + name, "description": "Fixture", **extra}


def lists(h, codex=("gpt-6.2-luna", "gpt-6.1-sol", SOL, ASTRA), claude=("fable", "opus", "sonnet", "haiku")):
    (h.fixture_home / "fixture-models.json").write_text(json.dumps(
        [codex_model(m) if isinstance(m, str) else m for m in codex]))
    (Path(h.env["CLAUDE_CONFIG_DIR"]) / "fixture-models.json").write_text(json.dumps(
        [claude_model(m) if isinstance(m, str) else m for m in claude]))


def install(h):
    """Before the server starts: the tests' model lists, and a DevOps that Claude Code answers."""
    lists(h)
    ops_admin.provider(h)
    claude = Path(h.env["CLAUDE_CONFIG_DIR"]) / "leads-claude"
    ops_admin.private_copy(h.env["SF_CLAUDE"], claude, "key,prompt = receive_user()", CLAUDE_OPS)
    for fixture in (h.ROOT / "tests").glob("fixture_*.py"):
        for folder in (claude.parent, h.fixture_home):
            (folder / fixture.name).write_bytes(fixture.read_bytes())
    h.env["SF_CLAUDE"] = str(claude)


class Leads:
    def __init__(self, h, project):
        self.h, self.project = h, project
        self.url = f"projects/{project['id']}"

    def roles(self):
        return self.h.request("state?project=" + self.project["id"])["role_defaults"]

    def chain(self, role):
        row = self.roles()["roles"][role]
        if not row["lead"]:
            return []
        fallback = row["fallback"]
        if fallback:
            assert fallback["standard"] and fallback["allow_unknown"], fallback
        leads = [row["lead"]] + ([fallback, *fallback.get("more", [])] if fallback else [])
        for lead in leads:
            assert lead["provider"] == provider(lead["model"]), lead
        return [(lead["model"], lead["effort"]) for lead in leads]

    def key(self, models, name=OLLAMA, kind="ollama-cloud", **extra):
        """The models a vault key lists; none removes the key."""
        entry = next((e for e in self.h.request("vault")["entries"] if e["name"] == name), None)
        if entry and not models:
            self.h.request(f"vault/entries/{entry['id']}/delete", {"version": entry["version"], "confirm": entry["name"]})
        elif entry:
            self.h.request("vault/entries/" + entry["id"], {"revision": entry["revision"], "models": models})
        elif models:
            self.h.request("vault/entries", {"name": name, "kind": kind, "value": "fixture-private-" + uuid.uuid4().hex,
                                             "models": models, **extra})

    def connect(self, codex=True, claude=True, keys=(KIMI, FLASH), expect=None):
        """Sign in and out, then wait until the page's defaults have followed."""
        h = self.h
        for flag, up in ((h.fixture_home / "fixture-logged-out", codex),
                         (Path(h.env["CLAUDE_CONFIG_DIR"]) / "fixture-signed-out", claude)):
            flag.unlink(missing_ok=True) if up else flag.touch()
        self.key([k.split("/", 1)[1] for k in keys])
        for name in ("codex", "claude"):
            h.request("models/available", {"provider": name})
        usable = [n for n, up in (("codex", codex), ("claude", claude), ("opencode", keys)) if up]
        expect = expect or {role: [(m, effort) for m in row if provider(m) in usable and ("/" not in m or m in keys)]
                            for role, (effort, row) in ROWS.items()}
        until = time.monotonic() + 40
        while (found := {role: self.chain(role) for role in expect}) != expect or not self.roles()["ready"]:
            assert time.monotonic() < until, (found, expect)
            time.sleep(.3)
        return expect

    def ask(self, role="DEV", prompt="Look at the calculator", status=200, **extra):
        return self.h.request(self.url + "/runs", {"kind": "ask", "role": role, "prompt": prompt,
                                                   "selection": {"workload": "quick"}, **extra}, status=status)

    def lead(self, run):
        return tuple(self.h.sql(f"SELECT provider||'|'||coalesce(model,'')||'|'||coalesce(effort,'')||'|'||model_override "
                                f"FROM runs WHERE id='{run['id']}'").split("|"))

    def policy(self, role):
        """What a new chat of the role would send: its first model and the rest behind it."""
        row = self.roles()["roles"][role]
        return {"primary": row["lead"], "fallback": row["fallback"]}

    def next(self, *asked, opened=False, **who):
        """Which model would run now, without a turn. `opened`: as a page asks when someone opens a chat."""
        return self.h.request("models/next?leads=" + quote(json.dumps(asked)) + "&fresh=true" * opened, **who)

    def reads(self, name="codex"):
        """How often a CLI was asked for its usage."""
        log = self.h.fixture_home / "fixture-readings" if name == "codex" else \
            Path(self.h.env["CLAUDE_CONFIG_DIR"]) / "fixture-usage-reads"
        return len(log.read_text().splitlines()) if log.exists() else 0

    def age(self):
        """Every reading, and the last try, is old."""
        time.sleep(OLD + .2)
        self.h.sql("UPDATE rate_windows SET checked_at=now()-interval '10 minutes'")

    def until(self, what, found):
        end = time.monotonic() + 15
        while not found():
            assert time.monotonic() < end, what
            time.sleep(.1)

    def clear_limits(self):
        self.h.sql("UPDATE rate_windows SET reset_at=1 WHERE login='local'")


def audit(at):
    """A Data Leak Audit attacks with the open-weight models the person's keys serve."""
    h, wait = at.h, at.h.wait_for
    opus = {"workload": "quick", "provider": "claude", "model": "opus"}

    def ask(prompt, role="REV", **extra):
        return wait(at.ask(role, prompt, selection=opus, **extra), "complete", timeout=60)

    def helpers(run):
        return [(c["workload"], c["expected"]["model"]) for c in (run.get("mixed_helpers") or {"choices": []})["choices"]]

    glm = "ollama-cloud/glm-5.2:cloud"
    expect = {role: at.chain(role) for role in ROWS}
    at.connect(keys=(KIMI, FLASH, glm, "ollama-cloud/glm-5.2-air"), expect=expect)
    run = ask("$data-leak-audit CONSULT attacker-1")
    assert helpers(run) == [("attacker-1", KIMI), ("attacker-2", FLASH), ("attacker-3", glm)], run["mixed_helpers"]
    assert run["answer"].endswith(" Consulted twice."), run["answer"]
    calls = run["mixed_helpers"]["calls"]
    assert [(c["workload"], c["model"], c["status"]) for c in calls] == [("attacker-1", KIMI, "complete")] * 2, calls
    # The chat keeps them. Another chat, another role and another skill have none.
    assert helpers(ask("Go on.", conversation_id=run["conversation_id"])) == helpers(run)
    for other in (ask("Look for leaks"), ask("$ram-audit"), ask("$data-leak-audit", "DEV")):
        assert not helpers(other), helpers(other)
    at.connect(keys=())
    assert not helpers(ask("Please start the Data Leak Audit"))
    at.connect()
    print("✓ A Data Leak Audit gets one attacker of each open-weight family, and none without a key", flush=True)


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    at = Leads(h, project)
    pid, url = project["id"], at.url
    runs, presets = url + "/runs", url + "/presets"
    request(url, {**project, "mode": "small"})
    claude_home = Path(h.env["CLAUDE_CONFIG_DIR"])

    # 1. Nothing connected: one line with the way there, and nothing queued.
    at.connect(codex=False, claude=False, keys=(), expect={role: [] for role in ROWS})
    assert at.roles()["connect"] == CONNECT
    for role in ("PLN", "DEV", "REV", "ADM"):
        assert at.ask(role, status=400)["error"] == CONNECT
    assert request("ops/runs", {"prompt": "Check", "request_id": str(uuid.uuid4())}, status=400)["error"] == CONNECT
    assert request("ops")["choice"] is None and request("ops")["standard"]
    assert sql("SELECT count(*) FROM runs") == "0"
    print("✓ With nothing connected a role says in one line what to connect", flush=True)

    # 2. Everything connected: each role's row, for every size of work.
    at.connect()
    for role in ("PLN", "DEV", "REV", "ADM"):
        effort, row = ROWS[role]
        for workload in ("question", "quick", "medium", "big"):
            run = at.ask(role, selection={"workload": workload})
            assert at.lead(run) == (provider(row[0]), row[0], effort, "false"), (role, workload)
            policy = json.loads(sql(f"SELECT lead_policy FROM runs WHERE id='{run['id']}'"))
            behind = [policy["fallback"], *policy["fallback"]["more"]]
            assert [b["model"] for b in behind] == row[1:] and policy["fallback"]["standard"], policy
            done = wait(run, "complete", timeout=60)
            assert done["provider"] == provider(row[0]) and not done.get("route_reason"), done
    ops = request("ops")
    assert ops["choice"] == {"provider": "claude", "model": "opus", "effort": "medium"} and ops["fallback"]["more"]
    print("✓ Every role takes the first model of its row, for every size of work", flush=True)

    audit(at)

    # 3. Signed out, not listed, or no key: the next one, and the rest behind it.
    for state in ({"claude": False}, {"codex": False}, {"codex": False, "claude": False},
                  {"keys": (FLASH,)}, {"keys": ()}, {"claude": False, "keys": ()}):
        expected = at.connect(**state)
        for role in ("PLN", "DEV", "REV", "ADM"):
            if not expected[role]:
                assert at.ask(role, status=400)["error"] == CONNECT
                continue
            model, effort = expected[role][0]
            run = at.ask(role)
            assert at.lead(run)[:3] == (provider(model), model, effort), (state, role)
            wait(run, "complete", timeout=60)
    lists(h, claude=("opus", "haiku"))
    at.connect(expect={"PLN": [(ASTRA, "high"), ("opus", "high"), (KIMI, "high")],
                       "ADM": [(SOL, "high"), (FLASH, "high")]})
    lists(h)
    at.connect()
    print("✓ Signed out, not listed or without a key, a model is passed over for the next in its row", flush=True)

    # 4. The newest version of each family, a free one never, the nearest effort.
    lists(h, codex=(SOL, "gpt-6.10-sol", codex_model("gpt-7-astra", ("low", "medium"))),
          claude=("claude-opus-5-5", "claude-opus-5-6", claude_model("sonnet", efforts=["low"])))
    at.connect(keys=(KIMI, "ollama-cloud/kimi-k3.2-pro", "ollama-cloud/kimi-k9-pro:free", FLASH, FLASH + ":1214"),
               expect={"PLN": [("gpt-7-astra", "medium"), ("claude-opus-5-6", "high"), ("ollama-cloud/kimi-k3.2-pro", "high")],
                       "DEV": [("gpt-6.10-sol", "high"), ("claude-opus-5-6", "high"), (FLASH, "high")],
                       "ADM": [("gpt-6.10-sol", "high"), ("sonnet", "low"), (FLASH, "high")]})
    # Several keys for one model: Ollama Cloud, the maker, then OpenRouter.
    only = {"codex": False, "claude": False}
    at.key(["deepseek/deepseek-v4.1-flash", "deepseek/deepseek-v4.1-flash:free"], "Fixture OpenRouter",
           "openai-compatible", alias="router", base_url="https://openrouter.ai/api/v1")
    at.key(["deepseek-v4.1-flash"], "Fixture DeepSeek", "deepseek")
    for keys, flash in (((FLASH,), FLASH), ((), "deepseek/deepseek-v4.1-flash")):
        at.connect(**only, keys=keys, expect={"DEV": [(flash, "high")]})
    at.key([], "Fixture DeepSeek")
    at.connect(**only, keys=(), expect={"DEV": [("router/deepseek/deepseek-v4.1-flash", "high")]})
    at.key(["deepseek/deepseek-v4.1-flash:free"], "Fixture OpenRouter")
    at.connect(**only, keys=(), expect={"DEV": []})
    at.key([], "Fixture OpenRouter")
    lists(h)
    at.connect()
    print("✓ The newest listed version, the preferred provider, the nearest effort and never a free variant", flush=True)

    # 5. A saved preset wins, unchanged, with its own fallback alone. The way back drops it.
    mine = {"role": "PLN", "workload": "quick", "provider": "claude", "model": "haiku", "effort": "low",
            "fallback": {"provider": "codex", "model": SOL, "effort": "low", "allow_unknown": False}}
    request(presets, mine)
    dev = {"role": "DEV", "workload": "quick", "provider": "codex", "model": None, "effort": None, "fallback": None}
    request(presets, dev)
    request(presets, {**mine, "fallback": {**mine["fallback"], "standard": True}}, status=400)
    saved = request("state?project=" + pid)["presets"]
    assert [(p["role"], p["model"]) for p in saved] == [("DEV", None), ("PLN", "haiku")], saved
    run = at.ask("PLN")
    assert at.lead(run) == ("claude", "haiku", "low", "false")
    policy = json.loads(sql(f"SELECT lead_policy FROM runs WHERE id='{run['id']}'"))
    assert policy["fallback"] == mine["fallback"], policy
    kept = wait(run, "complete")
    assert at.lead(at.ask("PLN", selection={"workload": "medium"}))[1] == "fable"
    assert at.lead(at.ask("DEV"))[:2] == ("codex", "")
    request(presets, {"role": "PLN", "workload": "quick", "reset": True})
    request(presets, {"role": "DEV", "workload": "quick", "reset": True})
    assert request("state?project=" + pid)["presets"] == []
    assert at.lead(at.ask("PLN"))[1] == "fable" and at.lead(at.ask("DEV"))[1] == SOL
    # A chat keeps its model, and a queued turn what it was queued with.
    again = at.ask("PLN", conversation_id=kept["conversation_id"],
                   selection={"workload": "quick", "continue_from": kept["id"]})
    assert at.lead(again)[1] == "haiku"
    sql("UPDATE runs SET lead_policy=NULL,provider='codex',model=NULL,effort=NULL "
        f"WHERE id='{wait(again, 'complete')['id']}'")
    old = at.ask("PLN", conversation_id=kept["conversation_id"],
                 selection={"workload": "quick", "continue_from": again["id"]})
    assert at.lead(old)[:3] == ("codex", "", "")
    for _ in range(100):
        if sql("SELECT count(*) FROM runs WHERE status IN ('queued','running')") == "0":
            break
        time.sleep(.3)
    # What was confirmed must still be what runs.
    stale = at.ask("DEV", status=409, selection={"workload": "quick", "expected": {
        "provider": "codex", "model": "gpt-6.1-sol", "effort": "high"}, "expected_fallback": None})
    assert stale["error"].startswith("The preset changed"), stale
    print("✓ A saved preset wins with its own fallback, reset returns to the default, and chats keep their model", flush=True)

    # 6. Before a turn: a full provider is passed over, and so is one signed out since.
    meter = h.fixture_home / "simulated-percent"
    asked = at.policy("DEV")
    assert at.next(asked)[0]["lead"] == asked["primary"]
    turns = sql("SELECT count(*) FROM runs")
    meter.write_text("100")
    request("models/refresh", {})
    by_hand = {"primary": asked["primary"], "fallback": None}
    shown, picked = at.next(asked, by_hand)
    first, = shown["passed"]
    assert (first["model"], first["why"], first["used"]) == (SOL, "full", 100) and first["until"] > time.time(), shown
    assert 0 < shown["again"] <= first["until"] - time.time() + 2 and shown["stopped"] is None, shown
    # Picked by hand nothing takes over: that model, with what is wrong.
    assert picked["lead"] == asked["primary"] and picked["passed"] == [first], picked
    assert sql("SELECT count(*) FROM runs") == turns
    done = wait(at.ask("DEV"), "complete")
    assert {k: done[k] for k in ("provider", "model", "effort")} == shown["lead"], (done, shown)
    meter.write_text("97")
    request("models/refresh", {})
    done = wait(at.ask("DEV"), "complete")
    assert done["model"] == "opus" and done["route_reason"] == \
        "Codex gpt-6.2-sol is at 90% usage or more. Using Claude Code opus, the next default.", done["route_reason"]
    assert wait(at.ask("REV"), "complete")["model"] == "opus"
    (claude_home / "fixture-signed-out").touch()
    run = at.ask("DEV")
    done = wait(run, "complete", timeout=60)
    assert done["model"] == FLASH and done["provider"] == "opencode", done
    shown = at.next(asked)[0]
    assert shown["lead"]["model"] == FLASH, shown
    assert [(p["model"], p["why"]) for p in shown["passed"]] == [(SOL, "full"), ("opus", "signed_out")], shown
    # With nobody left it says what the turn would say.
    only = {**asked, "fallback": {**asked["fallback"], "more": []}}
    shown = at.next(only)[0]
    assert shown["lead"] is None and shown["stopped"].startswith("Every default model for this role is at 90%"), shown
    # A saved preset walks its own fallbacks in the same way.
    chain = {"role": "DEV", "workload": "quick", "provider": "codex", "model": SOL, "effort": "high",
             "fallback": {"provider": "claude", "model": "opus", "effort": "high", "allow_unknown": False,
                          "more": [{"provider": "opencode", "model": FLASH, "effort": None}]}}
    request(presets, chain)
    done = wait(at.ask("DEV"), "complete", timeout=60)
    assert done["model"] == FLASH and "the next fallback" in done["route_reason"], done["route_reason"]
    # A model picked by hand has none.
    held = wait(at.ask("DEV", selection={"workload": "quick", "provider": "codex", "model": SOL, "effort": "high"}), "complete")
    assert held["provider"] == "codex" and held["lead_policy"] is None, held
    request(presets, {"role": "DEV", "workload": "quick", "reset": True})
    meter.unlink()
    request("models/refresh", {})
    at.clear_limits()
    at.connect()
    print("✓ Before a turn starts a provider at the reserve or signed out gives way to the next default", flush=True)

    # 6b. A limit reached outside Subfloor shows after a chat is opened, without a turn.
    held, fails = h.fixture_home / "fixture-reading-held", h.fixture_home / "fixture-reading-fails"
    now = lambda role="DEV", **how: at.next(at.policy(role), **how)[0]
    turns = lambda: sql("SELECT count(*) FROM runs")
    assert now()["lead"]["model"] == SOL
    at.age()
    meter.write_text("100")
    held.touch()
    reads, before = at.reads(), turns()
    # Two screens at once: neither waits, and Codex is asked once.
    start = time.monotonic()
    assert [now(opened=True)["lead"]["model"] for _ in range(2)] == [SOL, SOL]
    assert time.monotonic() - start < 3
    at.until("no reading started", lambda: at.reads() == reads + 1)
    assert turns() == before
    # Sent meanwhile: the turn takes the reading that is under way.
    start = time.monotonic()
    run = at.ask("DEV")
    assert time.monotonic() - start < 3
    time.sleep(1)
    assert at.reads() == reads + 1
    held.unlink()
    done = wait(run, "complete")
    assert done["model"] == "opus" and at.reads() == reads + 1, (done["model"], at.reads(), reads)
    shown = now()
    assert shown["lead"]["model"] == "opus" and shown["passed"][0]["why"] == "full", shown
    # A failed reading leaves what is known, and is not tried again and again.
    at.age()
    meter.write_text("10")
    fails.touch()
    reads = at.reads()
    now(opened=True)
    at.until("no reading started", lambda: at.reads() == reads + 1)
    time.sleep(1)
    assert now(opened=True)["lead"]["model"] == "opus"
    for _ in range(OLD + 1):
        now()
        time.sleep(1)
    assert at.reads() == reads + 1 and now()["lead"]["model"] == "opus"
    fails.unlink()
    now(opened=True)
    at.until("the limit is over", lambda: now()["lead"]["model"] == SOL)
    # A recent reading is not taken again.
    reads = at.reads()
    now(opened=True)
    time.sleep(.5)
    assert at.reads() == reads
    # Claude Code tells its plan the same way, the weekly limit of one model too.
    usage = claude_home / "fixture-usage.json"
    until = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 3600))
    def plan(hours, fable):
        usage.write_text(json.dumps({"five_hour": {"utilization": hours, "resets_at": until}, "seven_day": None,
                                     "model_scoped": [{"display_name": "Fable", "utilization": fable, "resets_at": until}]}))
    before = turns()
    for hours, fable, pln, rev in ((5, 100, ASTRA, "opus"), (100, 5, ASTRA, KIMI), (5, 5, "fable", "opus")):
        at.age()
        plan(hours, fable)
        reads = at.reads("claude")
        now("PLN", opened=True)
        at.until((hours, fable), lambda: (now("PLN")["lead"]["model"], now("REV")["lead"]["model"]) == (pln, rev))
        assert at.reads("claude") == reads + 1
    # Signed out there is nothing to read. An API key has no plan, and keeps what is known.
    at.connect(claude=False)
    at.age()
    now("REV", opened=True)
    time.sleep(1)
    assert at.reads("claude") == reads + 1
    at.connect()
    usage.unlink()
    at.age()
    now("REV", opened=True)
    at.until("no reading started", lambda: at.reads("claude") == reads + 2)
    assert now("REV")["lead"]["model"] == "opus" and turns() == before
    # Another person's chat never reads this one's accounts.
    at.age()
    reads, asked = (at.reads(), at.reads("claude")), at.policy("DEV")
    at.next(asked, opened=True, remote=h.USER)
    time.sleep(1.5)
    assert (at.reads(), at.reads("claude")) == reads
    assert sql("SELECT count(*) FROM rate_windows WHERE login<>'local' AND provider='claude'") == "0"
    meter.unlink()
    request("models/refresh", {})
    at.clear_limits()
    at.connect()
    print("✓ Opening a chat reads old usage again: once for all screens, never in the way, and only one's own", flush=True)

    # 7. A person's turn waits for Continue before using a fallback.
    done = wait(at.ask("DEV", "LIMIT_TURN Fix addition.", selection={"workload": "quick", "provider": "claude", "model": "opus"}),
                "blocked", timeout=60)
    assert done["limited"]["provider"] == "claude"
    at.clear_limits()
    paused = wait(at.ask("REV", "LIMIT_TURN Look at the total."), "blocked")
    offer = paused["limited"]["offer"]
    assert paused["resume_ms"] and offer["model"] == KIMI
    request(f"runs/{paused['id']}/limit", {"choice": "continue", "pick": offer})
    done = wait(paused, "complete", timeout=90)
    assert (done["provider"], done["model"]) == ("opencode", KIMI), done
    at.clear_limits()

    # 8. A sprint on defaults alone: PLN, DEV and REV step down mid-work, more than once.
    big = {"workload": "big"}

    def sprint(prompt, state="verified", **extra):
        return wait(request(runs, {"kind": "sprint", "prompt": prompt, "selection": big, "reviewer": big,
                                   **extra}), state, timeout=180)

    def steps_of(row):
        return sql(f"SELECT step||' '||coalesce(route->>'model','') FROM model_usage WHERE run_id='{row['id']}' ORDER BY step")

    plain = sprint("Fix addition.", planner=big)
    d = plain["delivery"]
    first = d["rounds"][0]
    assert (first["developer"]["model"], first["reviewer"]["model"]) == (SOL, "opus"), first
    assert first["developer"]["effort"] == "high" and first["reviewer"]["effort"] == "medium", first
    assert "plan fable" in steps_of(plain) and "conclusion fable" in steps_of(plain), steps_of(plain)
    down = sprint("Fix addition. LIMIT_DEV_CODEX_MID LIMIT_DEV_CLAUDE_TOO")
    r = down["delivery"]["rounds"][0]
    assert r["developer"]["model"] == FLASH and r["dev_route_reason"] == "fallback after limit", r
    assert "partial.txt" in down["diff"] and "continued on opencode" in down["diff"], down["diff"]
    # Codex and Claude Code are at their limits now, so Kimi reviews.
    assert r["reviewer"] == {"provider": "opencode", "model": KIMI, "effort": "medium"} and r["verdict"] == "approved", r
    at.clear_limits()
    down = sprint("Fix addition. LIMIT_REV_CLAUDE_START LIMIT_REV_OPENCODE REV_REPAIR", planner=big)
    rounds = down["delivery"]["rounds"]
    assert len(rounds) == 2 and [r["reviewer"]["model"] for r in rounds] == [ASTRA, ASTRA], rounds
    # The same marker stopped Fable's planning turn: Astra planned instead.
    assert "plan gpt-6.3-astra" in steps_of(down), steps_of(down)
    at.clear_limits()
    print("✓ Mid-sprint a usage limit moves PLN, DEV and REV down their rows, more than one step", flush=True)

    # Signed out while it works: the next one goes on, with the edits kept.
    (claude_home / "holds").mkdir(exist_ok=True)
    (claude_home / "holds/gone").write_text("go")
    for kind in ("build", "sprint"):
        extra = {"reviewer": big} if kind == "sprint" else {}
        row = request(runs, {"kind": kind, "prompt": "Fix addition. CUT:gone", "selection": big, **extra})
        until = time.monotonic() + 60
        while not (h.fixture_home / "holds/gone.started").exists():
            assert time.monotonic() < until, "the turn did not start"
            time.sleep(.1)
        (h.fixture_home / "fixture-logged-out").touch()
        (h.fixture_home / "holds/gone").write_text("die")
        done = wait(row, "verified", timeout=120)
        assert (done["provider"], done["model"]) == ("claude", "opus") and "partial.txt" in done["diff"], done
        reason = done["delivery"]["rounds"][0]["dev_route_reason"] if kind == "sprint" else done["route_reason"]
        assert reason, done
        (h.fixture_home / "fixture-logged-out").unlink()
        for name in ("gone", "gone.started"):
            (h.fixture_home / "holds" / name).unlink()
        at.connect()
    print("✓ A model that is signed out during work hands the turn or step to the next one", flush=True)

    # Every step on OpenCode alone, two units and a report among them.
    at.connect(codex=False, claude=False)
    done = sprint("Fix addition. REV_REPAIR", planner=big)
    rounds = done["delivery"]["rounds"]
    assert len(rounds) == 2 and rounds[-1]["verdict"] == "approved", rounds
    assert {r["developer"]["model"] for r in rounds} == {FLASH} and {r["reviewer"]["model"] for r in rounds} == {KIMI}
    done = sprint("Fix addition. UNITS_CHAIN", planner=big, max_units=3)
    units = done["delivery"]["units"]
    assert sorted((u["kind"], u["developer"]["model"]) for u in units) == [
        ("build", FLASH), ("build", FLASH), ("report", FLASH)] and all(u["summary"] for u in units), units
    # A change too long for the prompt must have been opened, as with every reviewer.
    sprint("Fix addition. REV_LARGE_READ")
    blind = request(runs, {"kind": "sprint", "prompt": "Fix addition. REV_BLIND", "selection": big, "reviewer": big})
    until = time.monotonic() + 90
    while (row := h.request("state?conversation=" + blind["conversation_id"])["runs"][0])["status"] in ("queued", "running"):
        assert time.monotonic() < until
        time.sleep(.3)
    assert row["status"] != "verified", row
    print("✓ Kimi plans, reviews and concludes and DeepSeek builds, on a read-only copy and with a read receipt", flush=True)

    # A link out of the repository does not leave OpenCode out of the row.
    at.connect()
    repo = Path(project["path"])
    (repo / "outside").symlink_to("/etc/hostname")
    ops_admin.git(repo, "add", "outside")
    ops_admin.git(repo, "commit", "-qm", "A link out of the repository")
    done = sprint("Fix addition. LIMIT_DEV_CODEX_MID LIMIT_DEV_CLAUDE_TOO")
    assert done["delivery"]["rounds"][-1]["developer"]["model"] == FLASH, done["delivery"]
    at.clear_limits()
    ops_admin.git(repo, "rm", "-q", "outside")
    ops_admin.git(repo, "commit", "-qm", "No link")
    print("✓ OpenCode takes over in a checkout with a link out of it", flush=True)

    # 9. DevOps: the same behaviour, its own saved choice, and the way back.
    ops_admin.answer(h, {"Claude at its limit. Go on.": "Codex answered.", "Keep going.": "Still Codex."})

    def devops(prompt, state="complete", **extra):
        row = request("ops/runs", {"prompt": prompt, "request_id": str(uuid.uuid4()), **extra})
        return ops_result(row, state)

    def ops_result(row, state):
        until = time.monotonic() + 60
        while True:
            turn = next(t for t in request("ops?conversation_id=" + row["conversation_id"])["turns"] if t["id"] == row["id"])
            if turn["status"] not in ("queued", "running"):
                assert turn["status"] == state, turn
                return turn
            assert time.monotonic() < until, turn
            time.sleep(.2)

    turn = devops("Say hello.")
    assert (turn["model"], turn["effort"], turn["answer"]) == ("opus", "medium", "Claude Code answered."), turn
    paused = devops("Claude at its limit. Go on.", "blocked")
    offer = paused["limited"]["offer"]
    assert paused["resume_ms"] and offer["model"] == ASTRA
    request(f"runs/{paused['id']}/limit", {"choice": "continue", "pick": offer})
    turn = ops_result(paused, "complete")
    assert (turn["model"], turn["answer"]) == (ASTRA, "Codex answered."), turn
    at.clear_limits()
    turn = devops("Keep going.", conversation_id=turn["conversation_id"])
    assert (turn["model"], turn["answer"]) == (ASTRA, "Still Codex."), turn
    haiku = {"provider": "claude", "model": "haiku", "effort": "low"}
    assert devops("Say hello.", choice=haiku, save_choice=True)["model"] == "haiku"
    page = request("ops")
    assert page["choice"] == haiku and "standard" not in page, page
    assert devops("Say hello.")["model"] == "haiku"
    turn = devops("Say hello.", standard=True, save_choice=True)
    assert turn["model"] == "opus" and request("ops")["standard"]
    at.connect(codex=False, claude=False)
    turn = devops("Check this server.")
    assert (turn["provider"], turn["model"]) == ("opencode", KIMI) and turn["answer"].endswith("OpenCode checked Local."), turn
    print("✓ DevOps follows its row, keeps its own saved choice and goes back to the default", flush=True)

    # 10. After an update: saved presets and work queued by the older version are untouched.
    at.connect()
    request(presets, mine)
    before = sql("SELECT json_agg(p ORDER BY role) FROM model_presets p")
    old = at.ask("DEV", "Queued before the update")
    wait(old, "complete")
    sql(f"UPDATE runs SET status='queued',finished_at=NULL,provider='codex',model=NULL,effort=NULL,lead_policy=NULL,"
        f"answer='' WHERE id='{old['id']}'")
    h.stop()
    h.launch()
    done = wait(old, "complete", timeout=60)
    assert (done["provider"], done["model"]) == ("codex", None), done
    assert sql("SELECT json_agg(p ORDER BY role) FROM model_presets p") == before
    print("✓ After an update saved presets and queued work stay as they were", flush=True)


def refresh_skips_opencode(h):
    # Invalidate the effort cache without changing which models are configured.
    binary = Path(h.env["SF_OPENCODE"])
    stamp = binary.stat()
    os.utime(binary, (stamp.st_atime, int(stamp.st_mtime) + 1))
    with observe(binary) as opened:
        refreshed = h.request("models/refresh", {"all": True})
        assert set(refreshed["available"]) == {"now", "claude", "codex"}
        # A default-lead scan would be started in the background by the POST.
        time.sleep(2)
        assert not opened(), "Status refresh started an OpenCode probe"
        # An explicit catalog read still refreshes the invalidated cache.
        assert h.request("models/available")["opencode"]["efforts"][KIMI]
        assert opened(), "The fixture did not observe the explicit OpenCode probe"
    print("✓ Status refresh leaves OpenCode alone even when its effort cache is invalidated", flush=True)


def screens(h, project):
    at = Leads(h, project)
    h.request(at.url, {**project, "mode": "small"})
    for phase in ("nothing", "all"):
        if phase == "nothing":
            at.connect(codex=False, claude=False, keys=(), expect={role: [] for role in ROWS})
        else:
            at.connect()
        subprocess.run(["node", "tests/default_leads.mjs", str(h.port), project["id"], phase], check=True)
    refresh_skips_opencode(h)
    # A limit reached outside Subfloor, then the first choice at its limit, then every one.
    turns = h.sql("SELECT count(*) FROM runs WHERE prompt<>''")
    meter = h.fixture_home / "simulated-percent"
    meter.write_text("10")
    h.request("models/refresh", {})
    subprocess.run(["node", "tests/default_leads.mjs", str(h.port), project["id"], "before"], check=True)
    at.age()
    meter.write_text("100")
    reads = at.reads()
    subprocess.run(["node", "tests/default_leads.mjs", str(h.port), project["id"], "elsewhere", str(h.fixture_home)], check=True)
    assert at.reads() == reads + 1 and h.sql("SELECT count(*) FROM runs WHERE prompt<>''") == turns, at.reads()
    h.request("models/refresh", {})
    subprocess.run(["node", "tests/default_leads.mjs", str(h.port), project["id"], "limit", str(meter)], check=True)
    meter.write_text("100")
    at.connect(keys=())
    h.request("models/refresh", {})
    h.sql("INSERT INTO rate_windows(login,provider,bucket,minutes,used,reset_at) "
          "VALUES('local','claude','five_hour',300,100,extract(epoch FROM now())::bigint+3600) "
          "ON CONFLICT (login,provider,bucket,minutes) DO UPDATE SET used=100,reset_at=excluded.reset_at,checked_at=now()")
    subprocess.run(["node", "tests/default_leads.mjs", str(h.port), project["id"], "stopped"], check=True)
