"""Inspect provider inputs in an isolated host with synthetic replies."""
import json
from pathlib import Path
import time
import uuid

from doc_urls import docs_url
import ops_admin


def install(h):
    # Keep both providers' ordinary sandbox and protocol checks. The capture
    # lives only in this test's private directory, including in package runs.
    ops_admin.provider(h)
    for provider, line in (
        ("CODEX", 'prompt = frame["params"]["input"][0]["text"]'),
        ("CLAUDE", "key,prompt = receive_user()"),
    ):
        # Each beside its own data, the part of the disposable home an Ask sees.
        folder = Path(h.env[{"CODEX": "CODEX_HOME", "CLAUDE": "CLAUDE_CONFIG_DIR"}[provider]])
        target = folder / ("capture-" + provider.lower())
        ops_admin.private_copy(h.env["SF_" + provider], target, line, f'''
sys.dont_write_bytecode = True
sys.path.insert(0, {str(h.ROOT / 'tests')!r})
with Path(__file__).with_name("seen-prompts").open("a") as out:
    print(json.dumps([time.time(), prompt]), file=out)
''')
        h.env["SF_" + provider] = str(target)


def seen(h):
    """Every prompt both providers got, in order."""
    logs = [Path(h.env[name]) / "seen-prompts" for name in ("CODEX_HOME", "CLAUDE_CONFIG_DIR")]
    items = [json.loads(line) for log in logs if log.exists() for line in log.read_text().splitlines()]
    return [prompt for _, prompt in sorted(items)]


def without_follow_up(prompt):
    """An ordinary Ask also gets one reminder of this turn's job behavior."""
    note = ("If you leave any background job results unread, Subfloor can continue this chat once after "
            "this turn and all its jobs finish. Read each finished result with sc job status, wait or tail "
            "if you handle it in this turn.\n")
    assert prompt.count(note) == 1, prompt
    return prompt.replace(note, "")


def exercise(h, project, fresh):
    api, wait = h.request, h.wait_for
    path = "projects/" + project["id"]
    runs = path + "/runs"
    api(path, {**project, "mode": "small"})

    def prompts():
        return seen(h)

    def turn(prompt, status="complete", kind="ask", **kw):
        return wait(api(runs, {"kind": kind, "prompt": prompt, **kw}), status)

    def fresh_prompt(text, role, chat=False, posture=True):
        assert text.startswith("Subfloor. Role " + role + ".")
        assert text.count("lead with the answer, outcome or blocker") == 1
        assert all(term in text for term in (
            "every item by both its number and display name",
            "their language", "a spec with any revision and feature it has",
            "even if proof expires", "remains unverified",
        ))
        assert text.count("Be proactive. Investigate first") == posture
        # When to write to a teammate is said once, and only where a turn can.
        sends = "```subfloor-message" in text or "- message(to, kind, body)" in text
        assert text.count("Send a message only when it moves the work forward") == sends
        assert text.count("Never relay a shared test VM request") == sends
        assert text.count("Never confirm, thank or say you received something") == sends
        assert ("descriptive Markdown links" in text) == chat
        if chat:
            assert "fenced code for commands" in text and "small tables" in text

    def request_id():
        return str(uuid.uuid4())

    # Identically titled cards and a separate project cannot supply the scope.
    title = "Invoice totals"
    group = api(path + "/streams", {"name": "Billing"})
    stream = group["id"]
    lookalike = f"Project links (feature then specs) ?tab=roadmap&feature={request_id()}"
    summary = f"Invoice totals must survive reload.\n{lookalike}\nKeep this example in the scope."
    card = {"title": title, "status": "next", "stream_id": stream, "summary": summary}
    cards = [api(path + "/features", card)["id"] for _ in range(2)]
    feature = cards[1]
    flag = api(path + "/flags", {"feature_id": feature, "title": "Check credit notes"})
    numbers = {f["id"]: f["number"] for f in api(path + "/plan")["features"]}
    spec = {"feature_id": feature, "kind": "spec", "title": "Sum both inputs", "body": "Include fractions."}
    saved = api(path + "/docs", spec)
    document = saved["id"]
    api(path + "/docs", {**spec, "id": document, "revision": 1, "body": "Include negative amounts."})
    sibling = api(path + "/docs", {**spec, "title": "Separate criteria"})["id"]
    detached = api(path + "/docs", {**spec, "feature_id": None})["id"]
    feature_link = "?tab=roadmap&feature=" + feature
    spec_link = "?tab=docs&doc=" + document
    label = f"Feature #{numbers[feature]} · {title}"
    scope_labels = [label, f"Stream: #{group['number']} · Billing", f"Open flag: #{flag['number']} · Check credit notes",
                    f"Linked spec: #{saved['number']} · Sum both inputs (revision 2)"]
    api("projects/" + fresh["id"] + "/runs", {"kind": "ask", "prompt": "Scope", "feature_id": feature},
        status=404)

    for role in ("DEV", "PLN", "REV", "ADM"):
        first = turn("Can we check negative inputs?", role=role, feature_id=feature)
        text = prompts()[-1]
        fresh_prompt(text, role, chat=True)
        assert "This is an Ask. Run the commands that find the answer" in text and "Project files are read-only here" in text
        assert all(term in text for term in (*scope_labels, feature_link, spec_link))
        header = next(line for line in text.splitlines() if line.startswith("Project links ("))
        assert header.endswith(f"{feature_link} ?tab=docs&doc={sibling} {spec_link}")
        assert cards[0] not in text and detached not in text
        # An Ask may send a role message along the chain, and says to whom.
        assert text.count("```subfloor-message") == 1 and "The host checks who may receive it." in text
        assert ("You can write to DevOps, and DEV only after the operator allows it." in text) == (role == "ADM")
        assert ("You can write to ADM in this project." in text) == (role != "ADM")
        assert not first["worktree"] and not first.get("question") and not first["delivery"]
        follow = turn("What should pass?", conversation_id=first["conversation_id"])
        assert follow["context_stats"]["resumed"]
        delta = without_follow_up(prompts()[-1]).strip()
        if role == "ADM":
            assert delta.startswith("Current project dev facts\n")
            assert "Subfloor. Role" not in delta and h.CHECK not in delta
            delta = "For shareable outputs, " + delta.split("For shareable outputs, ")[-1]
        # The one other thing each turn needs: its own output folder.
        folder, _, delta = delta.partition("\n\n")
        assert folder.startswith("For shareable outputs, use directory /tmp/.subfloor-outputs/") and "\n" not in folder
        assert delta == "Current operator request:\nWhat should pass?", delta

    switched = turn("Continue with the saved command.", conversation_id=first["conversation_id"],
                    selection={"provider": "claude", "model": "sonnet", "workload": "question"})
    assert switched["context_stats"]["switched"] and not switched["context_stats"]["resumed"]
    text = prompts()[-1]
    fresh_prompt(text, "ADM", chat=True)
    assert all(term in text for term in (feature_link, spec_link, "Model switch from codex",
               "What should pass?", first["answer"], '"verification_saved":true'))
    assert h.CHECK not in text
    print("✓ Four Ask roles, actual project records, exact native deltas and a clean model switch", flush=True)

    def review(doc, revision):
        return turn("", role="REV", request_id=request_id(), spec_review={"document_id": doc, "revision": revision})

    review(document, 2)
    text = prompts()[-1]
    fresh_prompt(text, "REV", chat=True)
    assert "subfloor-message" not in text
    assert all(term in text for term in (label, feature_link, spec_link, "Include negative amounts.",
               f"Spec #{saved['number']} · Sum both inputs (revision 2)"))
    assert text.count(spec_link) == 1 and sibling not in text and "This is an Ask." in text
    review(detached, 1)
    text = prompts()[-1]
    assert "?tab=docs&doc=" + detached in text and "?tab=roadmap&feature=" not in text
    assert label not in text and document not in text
    doc = turn("$write-project-doc Explain the arithmetic.", role="DEV", feature_id=feature)
    assert "write-project-doc" in doc["skills"] and "MD Converter" in prompts()[-1]
    revision = next(p["plan_revision"] for p in api("state")["projects"] if p["id"] == project["id"])
    split = turn("", role="PLN", request_id=request_id(), stream_split={"stream_id": stream},
                 expected_plan_revision=revision)
    text = prompts()[-1]
    # A one-shot sort of cards has nothing to chase.
    fresh_prompt(text, "PLN", posture=False)
    snapshot = text.split("Stream snapshot with short summary excerpts\n")[1].splitlines()[0]
    assert len(snapshot.encode()) <= 32768 and "revision" not in snapshot
    assert json.loads(snapshot)["number"] == group["number"] and json.loads(snapshot)["name"] == group["name"]
    labels = {f["number"]: f["title"] for f in json.loads(snapshot)["features"]}
    assert labels == {numbers[uid]: title for uid in cards} and cards[0] not in snapshot
    assert not split["skills"] and spec_link not in text and "Do not use tools" in text
    assert "subfloor-message" not in text
    print("✓ Private and detached specs, Markdown procedure and numbered read-only stream snapshot", flush=True)

    # Keep one assignment intact through planning, investigation, two edits,
    # independent judgment, a grouped repair, recheck and publication.
    policy = {"provider": "codex", "workload": "big", "model": "standard"}
    other = {"provider": "claude", "workload": "big", "model": "sonnet"}
    ruling = api(path + "/decisions", {"body": "Store money in cents"})
    decision_label = f"Decision #{ruling['number']} · Store money in cents"
    start = len(prompts())
    goal = "Correct addition. UNITS_CHAIN REV_REPAIR\n$subfloor-docs delivery#split-a-larger-build-into-work-units"
    h.earlier_flow()  # Its units in one run, one prompt after another.
    full = turn(goal, "verified", "sprint", feature_id=feature,
                selection=policy, planner=other, reviewer=policy, max_units=3, repairs=1)
    h.earlier_flow(False)
    plan, report, edit, delta, review1, repair, review2, conclusion = prompts()[start:]
    for text, role in ((plan, "PLN"), (report, "DEV"), (edit, "DEV"), (review1, "REV"),
                       (repair, "DEV"), (review2, "REV"), (conclusion, "PLN")):
        fresh_prompt(text, role, chat=role == "DEV")
        assert all(term in text for term in (*scope_labels, feature_link, spec_link))
        assert text.count(docs_url("help/delivery.html#split-a-larger-build-into-work-units")) == 1
    # Both edits and the repair share the DEV session that got the decision at startup.
    assert h.sql(f"""SELECT count(r.session_id)=3 AND count(DISTINCT r.session_id)=1
                     FROM runs r LEFT JOIN work_items w ON w.id=r.item_id
                     WHERE r.parent_run='{full['id']}' AND (w.kind='build' OR r.step='repair')""") == "t"
    for text in (plan, report, edit, review1, review2, conclusion):
        assert decision_label in text, text.splitlines()[0]
    assert decision_label not in delta and decision_label not in repair
    assert "Subfloor. Role" not in delta and "lead with the answer" not in delta
    assert "Read-only report" in report and "One authorized repair" in repair
    # Sprint steps, spec reviews and stream splits answer the host, not another role.
    assert not any("subfloor-message" in text for text in (plan, report, edit, delta, review1, repair, review2,
                                                           conclusion))
    assert "plain text in summary" in conclusion
    for text in (plan, review1, review2, conclusion):
        assert "Question for you:" not in text and "Return one JSON object" in text
        assert json.loads(text.splitlines()[-1])["tree"]
    receipt = full["delivery"]
    assert receipt["stage"] == "concluded" and len(receipt["rounds"]) == 2
    assert receipt["rounds"][-1]["verdict"] == "approved"
    assert full["skills"].count("subfloor-docs") == 1
    scope = receipt["scope"]
    assert scope.startswith(label + "\n") and summary in scope and scope.count(lookalike) == 1
    assert feature_link not in scope and spec_link not in scope
    record = api(path + "/docs/" + receipt["conclusion"]["spec_id"])
    assert record["frozen"] and record["feature_id"] == feature and record["body"] == receipt["plan"]["spec"]
    # Older snapshots lack the host header, even when supplied prose has
    # identical syntax. The UI projection must keep every line.
    legacy = f"Feature: {title}\n{summary}\n"
    h.sql(f"UPDATE runs SET feature_context='{legacy}' WHERE id='{full['id']}'")
    # The person's own decisions, in their lists, with the order they hold in.
    order = ("Within a list the newest is first, and a newer entry holds over an older one. A stream's own decision "
             "holds over a related one, a related one over a whole-project one, a project preference over a global one. "
             "An entry marked Later, One case or Taken back is not applied.\n")
    assert wait(full, "verified")["delivery"]["scope"] == (
        legacy + "\nProject decisions at submission:\nWhole-project decisions:\n- " + decision_label + "\n" + order)
    print("✓ Structured PLN and REV handoffs, report, resumed DEV edits, repair and frozen spec", flush=True)

    # Advice is distinct from a host operation, even with a guide link. The
    # fixture sends a decoy operation during commentary on each setup turn.
    guide = docs_url("help/admin.html#give-adm-a-setup-goal")
    message = "What does ADM need to get started?\n$subfloor-docs admin#give-adm-a-setup-goal"
    answer = f"Give ADM the test goal. [Set up a dev check]({guide})"
    check = "Check Local.\n$subfloor-docs admin#choose-a-dev-environment"
    (h.fixture_home / "ops-answers.json").write_text(json.dumps({
        message: answer, check: {"action": "check", "target": "local"},
    }))

    def ops(prompt, **extra):
        run = api("ops/runs", {"prompt": prompt, "request_id": request_id(), **extra})
        for _ in range(250):
            chat = api("ops?conversation_id=" + run["conversation_id"])
            row = next(r for r in chat["turns"] if r["id"] == run["id"])
            if row["status"] not in ("queued", "running"):
                assert row["status"] == "complete", row
                return row
            time.sleep(.04)
        raise AssertionError("DevOps fixture timed out")

    for role in ("OPS", "ADM"):
        def setup(prompt, **kw):
            if role == "OPS":
                return ops(prompt, **kw)
            return turn(prompt, role=role, setup=True, request_id=request_id(), **kw)

        advice = setup(message)
        text = prompts()[-1]
        fresh_prompt(text, role, chat=role == "ADM")
        assert guide in text
        assert ("Begin advice with a plain sentence" in text) == ("one whole JSON object" in text) == (role == "OPS")
        assert ("whole final reply exactly one JSON object" in text) == (role == "ADM")
        # Owner DevOps writes to admins with a typed operation, ADM with a block.
        assert ("subfloor-message" in text) == (role == "ADM")
        assert ("- message(to, kind, body): write to the ADM of project to." in text) == (role == "OPS")
        assert advice["answer"] == answer and advice["context_stats"].get("receipt", 0) == 0
        assert h.sql(f"SELECT setup_taken FROM runs WHERE id='{advice['id']}'") == "f"
        result = setup(check, conversation_id=advice["conversation_id"])
        again = prompts()[-1]
        if role == "OPS":
            fresh_prompt(again, role)
            assert advice["answer"] in again and feature_link not in again
        else:
            # The receipt went back to ADM in the same session.
            assert "Done so far for this request" in again and check in again
            again = prompts()[-2]
            assert "Done so far for this request" not in again
            assert result["context_stats"]["resumed"] and "one JSON object" not in again
        assert "Current inventory" in again
        assert docs_url("help/admin.html#choose-a-dev-environment") in again
        assert result["answer"].startswith("Local · ") and '"operation"' not in result["answer"]
        assert h.sql(f"SELECT setup_taken FROM runs WHERE id='{result['id']}'") == "t"
        assert h.sql("SELECT count(*) FROM machine_requests") == "0"
    print("✓ Owner DevOps and ADM distinguish linked advice from host actions", flush=True)
