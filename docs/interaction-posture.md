# How Subfloor should feel

Product decision agreed on 20 December 2026. This is the standard for building and reviewing workflows. See the [requirements checklist](requirements.md) for what ships today.

## Tell the agent the goal once

Aim for 95% of everyday chats to start with a request and Send, or one choice of workload followed by the request. That is a design target. We have no measured adoption rate yet.

For someone who has chosen **Quality** for quick features, “Keep the last filter when I reopen the board” is a complete assignment. DEV already knows the project, the current decisions, how to check the work, when to involve REV and how to finish. The work appears on the board. The operator can steer it in chat, walk away or inspect the evidence later.

The routine path should require zero repeated setup fields, zero mandatory visits to Settings, zero duplicate confirmations and zero paid turns to interpret a direct shortcut. There is no need to write a feature card or a formal spec for a small fix.

Something new gets a spec with PLN before anyone builds it. The system nudges toward that: one line and one button, once, with what was worked out carried over as a draft. It never blocks. A person who says to just do it gets it done.

## Keep four decisions separate

| Question | Where the answer lives | What the operator can change now |
|---|---|---|
| What does the project require? | Project rules, the person's decisions, linked scope, current dev target, checks, packs and available resources | An authorized project or server change |
| What work am I asking for? | The current request, role, conversation and any selected feature | Ask, implement, plan, run a sprint or manage a dev environment |
| How do I usually want it delivered? | Personal defaults for this project and size of work | Review, Live drive with automatic repairs, delegation and sprint size for this assignment |
| Who should do it? | My role and workload choices, including provider, model, effort and fallback | A compatible model or provider for this chat or assignment, even if it has no preset |

Use the latest explicit instruction within the operator's authority. Apply the saved choices to everything left open. Fill routine gaps from established project practice and sensible product defaults. Keep the resolved choices close to Send and in the receipt. An exception changes only the scope we label. Saving a new default is deliberate.

An existing chat keeps its working context and model across turns. A change to its model takes effect on the next send. Explain any history handoff and fallback change. A switch back to the preset should be as easy as the override. Changes to a preset on another client cannot silently rewrite a queued assignment or a visible draft.

## Onboard through the agent and the docs

Start with the person's goal. Inspect what the server and project already know. Consult the current feature docs before suggesting a step or a command. Do the work that belongs to the role and check the result. If another role controls it, point there directly with enough context to continue.

When showing someone [how to find a chat](workspace.md#find-the-right-conversation), distinguish the raised selection, the open transcript and the agent's **Current** return point. A glow behind each agent's icon shows what it is doing: a blue ripple means working, steady amber queued and steady grey paused. One sign at the right shows what needs the person: a violet question mark, a red sign for blocked or failed work, or a green package for an unseen result. The words appear when the person points at the card for two seconds. Point to the chat with the request or result. A new result clears when its message is visible in the foreground or its work is verified.

Some steps really do need a person. Explain the next one and how to tell it worked. Link to the exact section of the guide. Never collect a login, key, token or production data in chat. After a person says they are ready, check the state again and pick up the original goal. Report a saved change only from a real receipt.

## Let each role finish its work

- **ADM** sets up and proves project checks. A request for a separate dev target goes into the server inventory only when the operator asks for one.
- **DevOps** administers tagged guests through the host. A live test tag authorizes access inside the guest. The host handles borrowing, waiting, preparation, repair and return without a role message or backup prompt. Host key approval applies only to a separate private connection.
- **PLN** turns an objective into a feasible plan, checks that the proposed test is possible and owns the final documentation and report after approval.
- **DEV** implements the request, delegates within its allowance and returns a candidate for the configured checks. A small change stays small.
- **REV** judges by reading the change against the request, spec and evidence, without repeating tests. It can pass, fail or call a stall. It looks for services with overlapping responsibilities and explains where reuse or consolidation would help. Optional improvements stay low. A reproducible material defect warrants a bounded repair. A speculative concern can be recorded without starting a loop.

For problems outside routine guest work, PLN, DEV and REV can escalate to ADM, ADM to DevOps, and DevOps back to the ADM of any project. ADM writes to DEV only on the operator's word in the ADM chat. A role messages another only when it must act or needs to know, replies done when a task it was sent is done, and sends no thanks or confirmations. The host enforces who may write to whom and stops a thread that loops. When it cannot wake a receiver after a few tries, each after a longer wait, the message waits for the receiver's next turn, Check in says so and the sender's next turn is told.

Each role has one target. Before anything goes into a prompt, a skill list or a tool, ask whether that role needs it to hit its own. If not, it goes to the role that does, or stays out. The system does the lifting, so an agent can keep its eye on the work.

Every role works from one short shared text (`src/posture.md`), in ordinary chats, in DevOps and in each delivery step:

- Be proactive. Investigate first, do everything the role allows, and never hand the person a step the agent could take. Stop for a real decision, a sign-in or something it may not do.
- Read the current project decisions and those that apply to this feature first, and follow them until the person changes one. Use preferences as the person’s own defaults where the request, rules and decisions leave room. When information is missing, work from current choices and report any assumptions. Never rely on a retired item. Record only what the person settled with lasting impact. It is theirs and in force at once, so never ask for a confirmation.
- What an agent starts ends with its turn. What it hands to Docker, systemd or tmux does not, so it stops what is no longer needed, and only what it started.
- Check the real thing, not a report about it.
- Run a release when the work calls for it or the person asks. Never deploy to a server or touch production.
- Keep it simple. Build the plain version and add complexity when real use demands it, never in anticipation.
- Do what was asked and nothing more.

PLN and REV also read what makes a good design (`src/design.md`), in chat and in delivery. PLN puts it in the spec and REV looks for it:

- A data boundary sets who can see and use something from here on. It never rewrites, redacts or deletes what already happened, in the project or in the apps it builds. An owner deleting their data, or asking for it, is normal.
- Scale freshness to the consequence and to how it feels to use. A chat message within a second or two feels fast; a stage change in a yearly cycle can wait. Cache locally and update as often as the context needs.
- Nobody can predict load, so design smart and let the hardware follow: lean queries, no work repeated for every open screen, and an index from day one on any table that will grow fast, like a click log.

In chat, PLN, ADM and DevOps let the person's intent set the depth (`src/depth.md`): they offer the lightest version that does the job and name what it leaves open.

Each role adds a little. DEV builds the spec as written, or the request when there is no spec, and says so when it cannot work. PLN asks the question that could delete the work and never turns an unconfirmed suggestion into a requirement. REV judges what a real user will plausibly hit and seeks the smallest remedy. Two people saving at once is not a finding: last writer wins, people are accountable for what they do, and what is recorded is recorded. ADM owns the project's floor and acts on a project admin's request from the same chat as any question. Given a marked-up screenshot, a chat says what it sees and proposes, then waits for a yes.

Use judgment to decide what matters. Let the host do the repeatable work of routing, applying authority, running checks, keeping evidence and recovering receipts. Give each role fresh facts and tools that work in its scope. Never ask a person to relay results between authorized roles or to repeat a selection the host can recover.

**Live drive includes fixing.** When a drive exposes a defect in the requested behavior, REV sends the actionable findings to DEV together. Run the checks and the scenario again on the repaired candidate. There is no separate repair switch or second permission prompt. REV can stall when a runner is down or another attempt has no credible path forward. A silent exit 0 passes without a claim about what anyone saw. A failed drive can never pass as a verified result.

**Put the next step beside the blocker.** If the project needs a verification command or a scenario, explain what is missing where the operator requested Live drive. Show “Set up dev environment for Live drive” and an **Open Admin** action for an authorized person. Keep their work in place so they can come back to it. When an operator lacks access, point to the role that can help. Apply the same rule to a missing model, device, account or project setting.

## Ask only when the answer changes the work

If two features match, ask which one. If the chosen VM is unavailable, say what is missing and which work can continue. If a capability needs human authorization, explain the one action, keep credentials outside chat and resume from the recorded state. A missing required check, unsupported model or changed target needs a visible remedy. Silently dropping review, switching machines, expanding a budget or claiming an unverified pass would defeat the operator's choice.

A question gets an answer: the agent may run commands to find it, and changes nothing. Work starts on an explicit request to act. A suggestion in a document, an agent reply or a live correction cannot start another assignment. Server access, project membership, machine trust, isolation, verification and the human production boundary always apply. An agent may run a release when the work calls for it or the person asks. It never deploys to a server or touches production.

For a real choice, ask with [`sf_question`](delivery.md#answer-questions) and go on with what does not depend on it. Offer two to four choices that differ, and mark the one you recommend. Respect **You decide** and **Defer**. An answer clarifies existing work and carries no extra authority.

## Speak to the person doing the work

Keep the reporting habits that made original Subfloor useful. Start with the answer, outcome or blocker. Match the depth to the request. A quick question can have a one-sentence answer. A release decision needs enough evidence for the operator to act.

- **Identify the work.** Put the item’s number and display name together everywhere it is referenced. A spec should include its document number, exact title and revision alongside the linked feature’s number and title. Link to the exact record or result. Preserve the submitted label on historical evidence. When an identifier is missing, never guess it.
- **Report what happened.** Distinguish a proposed action, an attempted action, an observed result and a judgment. Say which revision and dev environment the check covered when they matter. Link to evidence and describe the key observation in words so it survives expiry.
- **Ask a useful question.** Say what is missing, what it blocks and the smallest step that would unblock it. Explain significant tradeoffs before asking someone to choose. Skip the question when the project already supplies the answer.
- **Use readable Markdown.** Prefer short paragraphs, meaningful links and inline code for literal values. Use a small table to compare options, numbered steps for an ordered task and fenced blocks for commands. Save a longer walkthrough as a document. Keep setup secrets, raw production data and internal tool traces out of chat.

An example after a failed drive might read “Feature #42, saved filters, now passes the reopen test on Builder. The first run lost the selected filter. DEV fixed the restore path and the second drive retained it. REV approved the repaired candidate. The integration check is still pending.” In the app, link the recorded proof and the relevant spec when available.

## Keep controls short

The dialog is for the choice. Give the user a clear action, any immediate consequence and a direct link to the relevant docs. Routine explanations have a three-line ceiling, including on a phone. Prefer one sentence. If a button and its label are enough, leave out the explanation.

Open the feature's own section of the public manual in the browser. Keep the current selection, draft and position available in Subfloor. Do not pack a guide into the dialog, even behind a disclosure. Long values, user content, findings and proof should remain readable. Never hide a consequence or clip a message to make it fit.

## Review a workflow by running it twice

1. Use a new account or project. Record the steps only a person can complete. Check that the agent explains those steps and handles the rest.
2. Repeat a real task on another client. Count required choices, repeated fields, confirmations, settings visits and model calls. Count from the user's starting screen through submission. Report the first run separately.
3. Make a one-off exception, including a model absent from this role's presets. Open a new chat. The saved defaults should still be there.
4. Change one fact that matters, such as a removed permission or a new dev target. Check for an actionable stop, preservation of the draft and no duplicate work after retry.
5. Follow the actual run to its outcome. Confirm that work, checks, review, evidence, cleanup and remaining human tasks match what the operator saw at Send.

Apply this test to chat, terminal and phone check-ins. A phone needs a quick way to steer, answer, inspect evidence and read a doc. Detailed administration can stay on a larger screen.

The [verification record](verification.md) describes the historical interaction, live-question and agent-onboarding checks.
