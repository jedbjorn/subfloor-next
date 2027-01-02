# Deliver and review work

Subfloor keeps ordinary chat lightweight. **Sprints** is the shared workspace's private work board for all your Build and Sprint assignments, including Solo projects. Closing the app leaves the server working. Use [the feature guide](https://jedbjorn.github.io/subfloor-next/guide/index.html) for a visual tour.

## Delivery defaults

In **Settings → Model presets → Delivery defaults**, choose how you want work delivered in this project. The server remembers the choice for your account across devices. Set it once for all projects under **Global settings → Defaults**. Each workload, the sprint and the review rounds say where they come from, and **Use global default** gives a project's own back. See [defaults for every project](workspace.md#set-defaults-for-every-project).

Start in **Solo** with an Ask, then use a **Direct** Quick fix on a small, well-understood change. Set up a reliable saved check with ADM and switch quick or medium work to **Quality** once it passes reliably. For larger features with saved acceptance criteria, try a Team sprint with one DEV unit. Add **Live drive** when your dev target has a working scenario for the behavior you want to observe.

For example, choose **Use Quality for quick and medium** and save. In a DEV chat, choose **UI fix or bug**, or **Build** and a workload, describe the change and send. The quick fix appears under **Sprints**. DEV implements it and the host runs the saved checks. REV judges the result and requests a grouped fix if necessary.

| Choice | What happens |
| --- | --- |
| Direct | DEV implements. The host runs any saved check on a copy of the candidate that may [reuse compiled code](jobs.md#compiled-code-that-stays). This is the initial Build setting for each size. |
| Quality | DEV implements, the server verifies and REV judges the evidence. A saved check is required. |
| Live drive | Adds a real interaction to the checks and includes independent review and automatic repairs. |
| Subagents | At your direction the lead can [consult the chosen DEV presets](models.md#consult-other-models-during-a-build). The server resolves the allowed choices anew for each Build. |
| Team sprint | Small or Large team. PLN scopes the work and checks feasibility. DEV builds, REV judges and PLN closes a passing sprint. Choose up to ten DEV units. |

**Ask** never edits files. Workload and model choices alone leave a typed question in Ask. The labeled Build action starts an implementation draft. Review the current options next to Send if this request should be different. A one-off change leaves your saved defaults alone.

You can save a preference before the project has its checks. If the required check or scenario is missing at launch, use **Open Admin** to [set it up with ADM](admin.md#give-adm-a-setup-goal). Return to your draft once the setup succeeds. If the target, model or settings changed while the draft was open, check the updated choices before sending.

From the server terminal, use `./scripts/subfloor cli build PROJECT_ID 'Remember the board filter' --workload quick`. Omit the workload for Medium. Use `--provider`, `--model` or `--effort` for one run. The older `cli run` interface continues to accept explicit options.

## Who does what

One question decides it: is anything still to be decided?

- **No**: a bug, a tweak or a UI change you described in full. Tell DEV, and DEV does it. For UI polish or a bug the spec did not cover, DEV can run its own mini-sprint with a review, without a spec or docs.
- **Yes**: something new, or a bug whose fix means choosing new behavior. PLN talks it through, writes a spec, builds it as a mini-sprint or a sprint and writes the docs at the end.
- **The cause is unknown**: DEV or REV finds it first. REV also audits.

New things often begin small, in a chat with DEV. When DEV or REV sees that the work needs a spec, also halfway through, it says so once in a line and its reply gets a **Take it to PLN** button. The button opens a new PLN chat with a draft of what you worked out so far. Read it, change it, send it. The earlier chat stays private. If you would rather have DEV do it, say so or just go on: DEV does it and does not bring it up again. Every role can offer work to another this way: REV a bug to DEV, PLN a small fix to DEV, ADM something new to PLN.

## Choose the workflow

- **Ask** investigates with commands, without editing files, and answers in chat.
- **Build** runs DEV in a separate conversation worktree. Send an ordinary message for a direct implementation with the project's saved check. It appears on the board as a quick fix, with a review or without.
- **Reviewed Build** is available in Solo and Team. Choose **Build → Review & Live drive** beneath the composer, select **Independent review with REV**, check the reviewer model, then **Apply options**. Selecting **Live drive** includes REV and requires a saved scenario. Automatic repair stays its own choice. Send the change in the same composer. The original request and linked scope govern DEV and REV. This path can publish shared low-priority flags.
- **Mini-sprint** is one piece of new work, in Solo and Team. It has no form and no Roadmap card: say go in the chat and it starts. With PLN you agree on a short spec first, DEV builds it and REV reviews it. The app then saves the spec with the result. The spec is the plan, so PLN neither plans nor concludes it again. DEV's own mini-sprint has neither spec nor docs.
- **Full Sprint** uses PLN, DEV, REV and PLN again on success. A Small or Large team enables this path. Switching to Solo mid-sprint lets the sprint finish. Choose **Start sprint** from Sprints, a feature card or below a PLN chat's message box, or pick the **Start a sprint** card in a new PLN chat, or just ask PLN. To adopt a specific PLN answer as the launch scope, choose **Start sprint from plan** below it and edit that text. The rest of the planning chat stays private.

The launch form starts a **Quick fix** (DEV builds) or a **Sprint**, from a chat, **Sprints** or a Roadmap card. In Solo, a Roadmap card starts a mini-sprint: its button writes the message to PLN for you to send. A Roadmap card without a spec or acceptance criteria suggests **Plan with PLN** first. You can still start it as it is. Enter scope and acceptance criteria, glance at the preset for each role and start. With a saved check, a sprint plans with PLN and reviews with REV by default. Live drive is optional. **More options** holds the planner and review switches, automatic repair and the saved check; turning off planner or independent review permits the lighter Team workflow. The bottom line shows the model-turn estimate and time limit. Reviewed work follows its own workflow rather than starting a separate [background job follow-up](jobs.md#inspect-jobs-and-continue-automatically).

You can leave a Roadmap launch form open while someone files a flag or edits another card. If the linked title, summary, criteria, active specs or open blockers change, compare **Linked scope** with your draft and choose **Use current scope**. Your typed scope and criteria stay as you wrote them.

## Start with a card

A new chat shows the tasks of its role. A card of PLN or DEV opens a small dialog for a few words and [files](workspace.md#add-files-to-a-chat). All of it is optional: with nothing in it, the role asks. Closing the dialog keeps what you wrote. A card with a play mark starts at once.

| Role | Cards |
| --- | --- |
| PLN | **Start a spec**: agree on what to build. **Start a mini-sprint**: something small, from a short spec to finished work once you say go. **Start a sprint**: choose a spec that is ready; without one, PLN writes it with you first. Solo has no sprint card. **Review 14 decisions for Billing** comes first when one of your lists is long: a [clean-up](workspace.md#clean-up-a-list) with PLN. |
| DEV | **UI fix or bug**: a Build. A screenshot says most of it. |
| REV | **Data Leak Audit**, **RAM Audit** and **Test Audit**. One click starts the [audit](workspace.md#audits-and-the-flag-sweep). |
| ADM | **Flag sweep**: what went wrong. ADM hands the open flags about memory and data to PLN for one polish spec. **Add a machine**, **Set up this project** and **Admin work** are for project admins and fill the message box. |

You can ignore the cards and just write.

A card grants nothing. The role reads its procedure once, with the records you could look up yourself, and keeps both for the rest of the chat. A mini-sprint's procedure ends when its work starts. Read the procedures under **Settings → Skills**.

## Start a mini-sprint from chat

Tell DEV about something new and it says in a line that it needs a spec. **Take it to PLN** under that answer opens a planner chat with a draft of what you worked out; nothing leaves the DEV chat before you choose it. To stay with DEV, write **just do it here**. When REV found the cause of a bug and the fix is clear, its answer offers **Take it to DEV**.

1. Settle the work with PLN, or tell DEV about a bug or some UI polish.
2. Agree on the subagent models at the same time. You can name them, use your presets or leave the choice to the agent. Give your go in the same message that starts the work, for example **Go ahead, DEV on Opus high and REV on my usual model.** A model preference alone leaves the work unstarted.
3. It starts at once. The reply shows what started, the model for each role, **View** and **Cancel**.

The role starts it with a command when you give your go, never on its own account. Only a turn that began with your own message can start one, so another role's message cannot, nor can a turn that still has a question open for you. If you name a model that does not exist, nothing starts and the reply says so. Without a named model, your presets decide.

PLN coordinates two to four temporary, unnamed subagents for the agreed change. DEV builds one candidate, the host runs the saved check and an independent REV reviews it. A repair returns to the same candidate for another check and review. The app saves the spec with the result. DEV can start its own reviewed mini for a small fix without a spec. REV cannot launch work.

A new mini can run while the numbered developers and reviewers are busy, subject to [server capacity](models.md#subagents-and-independent-review). Their chats and drafts stay in place. Earlier work keeps its original assignments. In **Chats**, the launch reply shows the number of subagents running. Choose **View** for questions, steering, pauses and the final result. One mini appears as one item in **Sprints**. Use a full sprint for a larger change with several independent units.

## Let a role open the launch form

For a quick fix or a sprint you do not need the button. Describe the work in a chat and settle it with the role. Its reply opens the same form over the chat, filled in with the kind, scope, presets and options you discussed, and one line on what will happen. Press **Enter** to start, change anything first, or press **Escape**: the proposal stays on that reply as a card with **Open** until a later one replaces it. A role can propose from any turn, also from a Build or when another role woke it. If you were not there, the form waits in **Check in** until you look.

The server checks every value a role proposes. A preset that does not exist, a feature that is shipped or unknown, a sprint in a Solo project and an option that is not set up are refused with the reason, and the role corrects it in the same turn. A proposal starts nothing. Your Start is the launch. Models or presets you named for a role are filled in.

A role cannot grant what only you can grant. **YOLO** arrives on only when you told the role so; the form says who set it, and you can turn it off before Start. Where [merging deploys to a server](#merge-a-pull-request-subfloor-opened) no launch allows the merge: the pull request waits for your click. What PLN passes on to DEV never counts as your words.

PLN starts mini-sprints and sprints, DEV quick fixes and small mini-sprints, ADM quick fixes. REV judges work and starts none. DEV's own quick fix continues its chat; everything else starts in a new DEV chat.

## How a role acts

A role acts with a command that Subfloor answers at once. Its message is only words for you: nothing in it starts, sends or approves anything, not even the text of a command.

| Command | What it does |
| --- | --- |
| `sc launch` | Opens the launch form filled in, or starts a mini-sprint on your go |
| `sc handoff` | Offers to take work to another role; you choose the button |
| `sc message` | Writes to another role, replies on a thread or says that a task is done |
| `sc sprint` | Pauses, resumes, orders, skips, cancels or steers running work, or sets a seat's model, when you ask PLN |
| `sc stream` | Proposes how to split a stream, as a draft for you to edit |
| `sc ops` | Runs a setup, machine or server operation for ADM and DevOps |
| `sc position` | Saves where a chat stands for the next one |

Each says more with `help`, for example `sc launch help`. A turn gets only the commands its role and your rights allow. The same command twice in one turn runs once. A subagent has none of them.

## Start a sprint from chat

When a Team feature is ready, send **sprint. feature 42. go** in an idle chat. Use the number on the Roadmap card for this project. The short form is **/sprint #42**. The browser also accepts an exact, unique feature title. Add **with live drive** or **without live drive** to override your saved sprint choice for this run. Sending the instruction starts the sprint. There is no separate confirmation or model call to interpret it.

The composer shows the selected feature, target, role choices and allowance. Open **Scope and checks** for the details or **Customize** for one-off changes. Unless you customize the sprint, it uses your Something big models, one DEV unit and up to one repair. A new DEV chat follows the saved feature, acceptance criteria, decisions and active specs. Your previous conversation stays private. Use **Start sprint from plan** when you want a planner's reply to supply the scope.

Once that sprint starts, **Go to sprint** on the reply opens its exact Review. This also works for a sprint you start from a prepared form. Closing the form or a refused submission leaves the start available. Reloading, changing the scope before launch or starting more work later keeps the link to the original sprint.

The number belongs to the project and stays with the feature when a stream changes. A duplicate title, paused machine or missing check needs attention first. Open blockers are shown and do not hold the start. A feature without acceptance criteria starts too: PLN writes them with the spec and puts them on the card. While an agent is working, the composer still sends steering. A quoted example, an agent reply or a document cannot start a second assignment.

On the server, use the same project ID with both commands. For a missed receipt, repeat the command with the original `--request-id` UUID.

```sh
./scripts/subfloor cli features PROJECT_ID
./scripts/subfloor cli sprint PROJECT_ID 42
```

It runs on your saved presets. Name another preset or a model for one role with `--pln`, `--dev` or `--rev`, for example `--dev big --rev "opus high"`. `--no-merge` leaves the pull request to you.

## Ask another role about a result

Choose **Ask another role** under a completed answer or verified result. Select an available role in this project, type your question and review the excerpt. You can leave out the original request, the answer or both. The preview shows up to 400 characters of the request and 1,600 of the answer and identifies any truncation. Spaces after `$` keep quoted skill names inactive.

**Draft for ADM**, for example, opens a new private Ask draft. Edit the text and choose the lead before sending. If ADM already has a draft, open that draft first. Nothing runs until you send. Choose **Open source result** to revisit the exact exchange, including older work in a long conversation. The link automatically checks up to two older pages. Use **Continue looking** to go further.

The new role gets the text you chose to send and its usual project context. This action neither transfers an editing worktree nor grants approval. For a formal verdict, choose **Build → Review & Live drive**. For a plan you want to run, use **Start sprint from plan**.

## Review a spec or recover an edit

In **Docs**, open a saved, active spec in a Team project. Choose **Review spec**, select the REV model and choose **Send**. This starts one private read-only Ask. REV considers whether DEV could implement the scope, which details matter and how to verify the result. The request uses the exact current text and linked feature information where available. If another member changed the document, reopen the saved version first.

Use **History → My reviews** to inspect your last 50 requests for that document. Switch between the REV reply and the saved input. An earlier review stays tied to the earlier revision and becomes historical after an edit. You decide what to change and whether to ask again. No spec review is required to start work. Delivery review still judges the actual candidate and evidence.

For any editable document, open **History** to read earlier saves. The project keeps up to 20 previous revisions with at most 4 MiB of earlier bodies per document. A project upgraded from an earlier release starts capturing history at upgrade. A review keeps its own private copy even after ordinary history rolls off.

To restore a revision, open that version, choose **Restore** and inspect the draft. Check title, type, feature, retirement and body before saving. A save over a newer edit keeps that one in the history. Unchanged saves create no extra revision. A frozen sprint spec stays immutable. Start a new draft for later changes.

## Keep roadmap streams specific

Give each stream a purpose that tells someone which work belongs there. For example, a card about switching models at the usage reserve is easier to find under **Model routing** than under **Core Platform**. While the card is unassigned, type its title to see up to two matches. Whole words in the title and first 512 summary characters are compared with stream names, purposes and up to two examples per stream. Use **Compare streams** for each purpose and examples. Choose a match or keep the card unassigned. This works without a model call.

Each Roadmap column lists its cards by stream, in stream number order, with unassigned cards last. **Flags**, **Decisions** and **Docs** read the same way: a flag or a document sits with its feature's stream, a flag without a feature with its own, and a decision with its stream. A decision linked from more than one stream is listed once, under **Several streams**. Inside a stream, a feature's documents stay together: features in number order, specs before docs. Choose one stream in the filter to see it alone. The filter lists streams in number order too.

For a stream that now spans several independent capabilities, use **Roadmap → Split stream**. You can group cards yourself in Solo or Team. In Team you can also choose **Ask PLN to suggest a split**. The request starts one private planning conversation and uses the selected model. It includes a snapshot of the chosen stream, feature IDs, titles and short excerpts. The current limit is 2–80 features in a leaf stream and a 32 KiB snapshot.

PLN can recommend keeping a coherent stream together. If it proposes a valid split, inspect the suggested groups and edit names, purposes and card assignments before saving. A suggestion never moves a card by itself. A change to the original stream or its cards can invalidate the draft. The manual path remains available.

The original stream becomes a summary. Cards keep their ordering, IDs, history, status, blockers and links to documents and decisions. Use a child stream for new cards. To consolidate related work, edit the feature and select the more specific stream. Check the stream’s purpose and example features before moving the card.

## How each role works

The launch record keeps the original scope. Adding, replacing or retiring a decision does not interrupt a job, a saved check, review or the wait for a merge. A fresh session, including each review, reads current decisions. DEV continuing in the same session keeps its context without another decision list. To change the work in progress, use **Steer** while DEV accepts input.

1. **PLN** examines the relevant repository and safe readiness evidence. It defines a concise implementation spec and assesses whether the agreed work and proof are feasible on the selected dev environment. An infeasible plan stops before DEV, with a reason to address. PLN may estimate remaining AI wall-clock minutes to help you plan your next check-in. Existing linked active specs and decisions inform this work.
2. **DEV** implements the agreed scope in its local conversation worktree. It runs the tests that cover the change, not whole suites, and marks them with `sc work tested`. The host captures the exact candidate tree, patch and checks. At your direction DEV can delegate edits to subagents in the same candidate or [consult other models](models.md#consult-other-models-during-a-build) for read-only advice. If you have enabled independent review, DEV hands off the candidate without issuing the verdict.
3. **REV** independently inspects the actual candidate, patch, spec, relevant active decisions, accepted steering updates and verification receipts. It starts fresh, without DEV's tool history or private provider session. Of DEV's work it gets the tests DEV marked and, when a repair changed nothing, DEV's reply to the findings. It judges by reading, does not build the app or repeat tests, and runs one narrow test in [a copy of its own](models.md#command-access) only to settle a specific doubt. The size of the review follows the size of the change. It cannot change the candidate. The host runs the saved check and, if selected, Live drive on the recorded dev target before REV judges the result.
4. **PLN conclusion** follows REV approval on a full sprint. A mini-sprint ends without it: one agreed with PLN keeps its frozen spec and private report, with DEV's summary, and a DEV-led one has neither. PLN examines the approved code and behavioral evidence, describes what was delivered, creates project documentation and freezes the exact governing spec. A failed conclusion preserves the candidate and approval evidence for inspection. It does not repeat the build. A conclusion interrupted by a server restart runs again.

PLN avoids acceptance points the work cannot meet and exact figures the build cannot guarantee. For anything that repeats, retries or waits, PLN specifies and DEV builds a way out when progress stops: explain the problem, flag it where you can see it and continue with the rest. REV checks that way out.

#### How a role marks its result

What a role decides, it marks with a command. Its message is words for people, and the app reads no decision in it: “approved” in a message approves nothing.

| Turn | Command |
| --- | --- |
| Review | `sc review approve`, or `sc review finding` for each point and then `sc review changes`. Also `inconclusive`, `stalled` and `failed` with a reason. |
| Live check | `sc check seen`, `failed`, `flagged`, `noted` or `production` for each thing tried |
| Plan | `sc plan spec`, `criteria`, `unit`, then `sc plan ready`, or `sc plan blocked` with the reason |
| Conclusion | `sc conclude summary`, `guide`, `built` or `left` |
| Corrected spec | `sc spec correct`, or `sc spec ask` when no spec can help |
| DEV | `sc work tested`, `added`, `keep` and `stop`; under YOLO `sc liberty took` |
| YOLO, in the review | `sc liberties confirmed`, `missing` or `undeclared` |
| Live drive of a release | `sc drive go`, or `sc drive fix` for each point and then `sc drive fixes` |
| Any | `sc output publish` for a file you get, `sc benchmark save` for a result it measured |

Long text comes from a file (`--file PATH`) or standard input (`-`). The command answers once, with what was saved or what to change, so the agent corrects it in the same turn and never has to ask whether something landed. Text that is too long is refused with its limit, never cut. When an answer is lost on the way, the app brings it when that role starts again. Marking again replaces the earlier mark. The app knows the turn: only the role whose turn it is can mark, only its own work and only until the turn ends. Subagents cannot mark.

If a turn ends without its mark, the app asks once in the same session. Then the next model of the role’s row takes the step once. If nothing is marked after that, the work waits in **Check in**: do the step again, accept it as it is where that is possible, or stop. None of this counts as a review round, and nothing finished runs again.

What each role is told is in [`src/roles`](https://github.com/jedbjorn/subfloor-next/tree/main/src/roles). See [how Subfloor should feel](interaction-posture.md) for the reasoning.

### Split a larger build into work units

In a full sprint, leave **DEV work units** at **Single unit** for the usual path. For a larger feature, choose a ceiling of two to ten units. This lets PLN decide how much separation helps. A sprint might first investigate an import format, then implement the reader and finally update the interface. PLN can choose fewer units than you allowed.

Each unit has a task and lists the units it needs first. You can close the app. A **report** investigates a copy of the code, can run its tests, and hands findings to later work. A **build** changes the code. At least one unit must implement a change. For an investigation alone use **Ask**.

Open **Agent handoffs** in the sprint chat or Review to see the numbered agent and stage for each step that started. The developer can take other work while the reviewer checks the candidate. A repair goes back to the same developer when that one is free, and otherwise to any free developer, in the same worktree and chat. It waits only when none is free. The check has no agent: no model runs. A sprint leaves the agent’s **Current** interactive chat in place.

Open the sprint to see each unit's execution order, dependencies, lead, time, tree and result. The unit number in the plan stays with it even if a prerequisite runs first. You can steer an editing DEV unit while it accepts input, including after a model switch. Send the update in the same chat once DEV resumes. If DEV has moved on, check the intended recipient before reusing a draft. An explicit question or interruption stops further handoffs. Earlier results and the partial candidate remain available for inspection.

#### Side by side, on one branch

On a team project, units that don't need each other run at the same time, up to the free DEV seats and the server's turns, with or without GitHub. Each has its own chat and worktree, with its own check, review rounds, repairs, questions and pauses. An approved unit lands on the sprint's own local branch, and a unit that needs it starts from there. If two units changed the same file, REV looks at them together first; a conflict goes to DEV.

A unit that is stuck or waits for you holds up only the units that need it. **Go on without it** on the sprint card leaves it out, with what needs it, and the report says so. To go on with a unit that stopped, build in its chat: your turn takes the unit over. **Switch model** on the sprint reaches every unit or one. **Cancel** stops them all.

With every unit on the branch, the whole gets one check, one review of how the units fit, one draft PR and one full CI run.

#### Tested once, reviewed once

DEV runs the tests its change touches, the host runs the saved check once per finished candidate, and REV reads the change. Then it merges. A repair is rechecked for the repair only. A tree that did not change keeps the result of its check, and REV judges only what is new, such as DEV's reply to a finding. All tests run once, before a release.

#### Ask for a live check

Builds and sprints have no live check of their own. Ask for one in the request of a mini-sprint or sprint, in your own words, or turn on **Live drive**, to get one. REV reads from the request whether you asked. When it would approve the finished work, for a sprint the whole and never a unit, it tries the changed flow in the same turn the way you would, on a [throwaway test box](admin.md#use-test-boxes) when the project has one and otherwise in its own workspace. It runs no test suites. Review shows what was **Seen working**, **Failed**, **Flagged**, **Note**, **Only in production** or **Not verified**.

Review and the live check use the same rule:

- **Repair now** only if the checker saw the candidate go wrong, the base doesn’t do the same, it breaks agreed behavior or hurts someone, and this work can fix it.
- **Flag** a real problem this work cannot clear. A failure already on the base, an impossible requirement or an unavailable check becomes a project flag linked to the work and shown in Review.
- **Note** anything immaterial or not seen. A suspected bug inferred from code or a measurement that misses an estimate but meets the standard stays on the result, not the flag list.

Only repairs start another round. A later live check tries the repair and what it could have affected, without claiming full coverage. REV sees settled points from earlier rounds. A new failure can still go to DEV under the same title. Only published flags are deduplicated by title.

If the default branch moved in the same files before the merge, the work is checked and reviewed again. Two migrations with the same number count as the same file. Where nothing overlaps, the passing check and REV's approval stand and neither is repeated; the round in Review says which check it relies on. A configured Live drive does run again. Where the work cannot be taken up again, for example because the dev settings changed, only your click on the pull request merges it.

Then the PR [merges](#merge-a-pull-request-subfloor-opened), and PLN concludes on what is merged. A mini-sprint goes the same way with one unit: once it is merged, and nothing of the card is left, the flags DEV reported fixed close.

#### When the spec was wrong

Say so to PLN and agree on the corrected spec. Its launch form then goes on from the earlier sprint: starting it stops that one and keeps the units that had landed, and PLN plans only what is left or has to change. The kept units are checked and reviewed again with the whole. Work that had not landed is left behind.

### Repair, stall and failure

REV looks for services that already do the work under review. It names the overlap and explains what reuse, consolidation or optimization would save. For example, two polling loops may be worth combining later. If they send the same customer two invoices, REV can request an immediate fix for that behavior.

DEV marks what it added and why existing code would not do. With Jev configured, the host checks these additions and new files against similar files in the project. On a repair it checks only what the repair added.

REV sees only the additions Jev questions, with DEV’s reasons. REV opens the code and makes the case for keeping each addition or consolidating it into existing code. Jev replies once. REV can keep the addition and approve even if Jev still doubts it. If consolidation fixes a defect that meets the repair rule, DEV does it in this loop.

REV judges materiality and progress using its findings, code and actual proof. A high finding is a material spec failure, security risk or likely serious damage such as lost data. Medium covers concrete correctness or recovery issues that a user could plausibly encounter. Modest polish and harmless hypothetical concerns are notes. Very unlikely interaction patterns deserve proportionate attention. A rare but genuinely damaging defect can still warrant a fix.

On a request for changes, the host groups observed, repairable high and medium findings into one DEV repair and checks the new candidate independently. REV examines the original repair findings, changes since its last review, accepted updates from you and credible regressions introduced by the repair. REV uses low findings for project flags, including findings the work cannot clear. They are deduplicated and shown with the result. The flags can contain explicitly shareable issue text, with the feature linkage when applicable. Chat history, raw logs and proof files stay private. Review Ask still works as a read-only conversation with recommendations.

From round 3, if REV asks for changes, Jev can advise which high and medium findings to fix now and which can wait. REV weighs timing and reuse together in one final turn in the same round. If Jev has no advice or REV marks nothing new in the final turn, the first review stands.

REV can approve, request grouped changes, reject the delivery or call a stall on the first or any later round. Judgment about likely progress, evidence and severity comes from the model. The host enforces authorization and evidence integrity. A broken runner, unavailable provider, uncertain assessment or exhausted budget is displayed as its own blocker. **REV stalled** records an actual reviewer judgment. **Changes requested** means a repair is needed but automatic repair is off. Open the saved candidate, findings and checks, correct the blocker or narrow the request, then deliberately launch the next assignment when ready.

Automatic repair is on by default for reviewed work; turn it off to stop at the first request for changes, with or without a Live drive. Repairs have no fixed count: DEV repairs in the conversation that built the work while that is [small and recent](jobs.md#inspect-jobs-and-continue-automatically), else in a new one with a brief, and REV reviews again until REV approves, stalls or fails it. Most work takes 3 or 4 review rounds. After 5 rounds that still need repairs, including failures in use after REV approved, and every 3 rounds after you keep going, the run waits in **Check in**: keep going or stop. By round 8, a sprint linked to a feature also offers **Cancel and rewrite the spec**, which cancels it, keeps its record and opens PLN on the feature. The [next sprint](#when-the-spec-was-wrong) can keep its finished units. Previews count turns for a typical 4 rounds. A reviewed Build takes about eight turns; without repair, two. PLN's own mini-sprint adds a conclusion. A full sprint adds PLN planning and the conclusion, and one DEV turn per extra unit. A live check you asked for adds one turn.

### YOLO: deliver without stopping to ask

Turn on **YOLO** in **Start sprint** or a Build's review options when you want the work done rather than discussed. It needs independent review and is off by default. Cards and the run show a **YOLO** mark.

Under YOLO each step keeps going. It still [asks](#answer-questions) about a choice you would notice, but never waits: it goes on at once with the option it recommends, decides the other open points within the project's rules, and notes each choice as a liberty: what it assumed or changed, where and why. Steps run with Full access whatever the project's command setting. Some things do not move: no step asks for, reads or handles a credential, so a sign-in or key only you can enter still waits in **Check in** while the rest is finished. Merge approval, published decisions and REV's bar stay as they are, and the spec changes only as described below. YOLO removes the stopping, not the review.

YOLO counts as your **Keep going** at the round-5 check-in, and each automatic go is listed as a liberty. From round 8 the spec is the likely problem: PLN corrects it, DEV goes on from there and REV judges against the corrected spec. This also applies if REV approves each round but the live check keeps finding repairable defects. That repeats after every 3 more rounds and is listed as a liberty with what changed, up to three corrections. At the next check-in after the third correction, or when PLN finds that no spec can help, the run stops and asks with what REV still objects to. It also stops and asks when nothing but a check on GitHub fails.

REV gets the list with its review and marks each liberty **Confirmed in code** or **Not found in code**, and adds anything material it finds that nobody declared. It cannot approve before each has a mark. A later round adds only the new ones. The run's Review and the sprint report show one **Liberties taken** section. If the work ends before REV got to them, the section says so.

### Usage limits and switching models

Reviewed work runs as steps: planning, each unit, each check, each review with the live check you asked for, each repair and a sprint's conclusion. Each step takes a seat of its own role while it runs: DEV for development and repair, REV for review, PLN for planning and the conclusion. The saved check takes no seat and no turn; it waits only for memory, the processor and the machine it runs on. If the server restarts or updates during a step, that step runs again from the worktree as it was, with the edits so far. Finished steps are not repeated and their usage is not counted twice. A DEV step that leaves a [background job](jobs.md) running gives its seat back until the job has something to say, then takes the same developer's or any free one. **Update when idle** can go ahead between two steps; the next step waits for it.

**Pause work** on a sprint or mini-sprint lets a running step finish and holds the next step until **Resume work**. A merge you already allowed waits too, saying **Paused · not merging**, and goes on by itself when you resume with the grant unchanged. Use **Pause merges** separately to withdraw the sprint's merge permission. To withdraw permission for an individual pull request, use **Cancel merge** before merging starts.

PLN manages your running sprints, mini-sprints and quick fixes for you: say in its chat what you want, for example "pause unit 3", "do unit 4 first", "tell unit 2 to use euros", "keep going" after review rounds, "cancel sprint 12", or which model a seat uses. PLN acts only on your word and shows what changed. What a cancelled sprint built stays in its chat. PLN can't merge, change the spec or allow a command for you.

A usage limit is not a failure. When a step of reviewed work hits one, it continues on the preset's fallback in the same checkout, with the edits so far. With no usable fallback the step pauses and waits in **Check in**: no model turn is held, a restart keeps it, and nothing expires it. Choose **Continue…** to pick a model from the list, tell PLN in the sprint's chat which model to use, or wait: it resumes by itself when the reset time passes. When the provider names no reset, it tries again after 15 minutes, then less and less often, up to every four hours. A limit never counts as a review round.

An Ask, an unreviewed Build or a DevOps request does the same. It goes on with the preset's fallback, unless you picked the model yourself. Otherwise it pauses with one line and continues by itself after the reset, in the same session and checkout. Pick another model under the chat or with **Continue…** to go on now. **Stop waiting** or a new message ends the wait. Turns waiting on the same limit go on one after the other.

To switch models while a sprint runs or waits, choose **Switch model** on the sprint card or the run. Pick the seat (PLN, DEV or REV, or one DEV unit) and a model from the list. Your [OpenCode models](models.md#configure-opencode) are in the list too. It applies from that seat's next step for the rest of the work. The step in progress finishes unless you choose to stop it and continue on the new model. In the chat with PLN, you can also ask it to change a seat for one of your active sprints. Your own pick comes first, then PLN's, then the preset with its fallback. The timeline and report name the model for each step, and why when it was not the first choice: fallback at the reserve, fallback after limit, switched by you, switched by planner.

Every eligible turn may use a configured reserve fallback before dispatch. No clock bounds a reviewed delivery as a whole. No clock stops an Ask, a Build, a check or a Live drive either: a test suite can take hours. When a step shows nothing for 2 hours (`SF_TIMEOUT`), its chat says so and the work goes on; **Cancel** stops it. A step whose process ends is noticed at once. Budget or usage rules and cancelling also end a delivery. Legacy API/CLI paths without a planner preserve their lighter spending behavior, including old review-only check-first behavior.

## Read the result of each dev check

With [additional checks](admin.md#run-several-checks-on-one-candidate) configured, the host runs **Verification** followed by the named scripts in order. **Review → Verification results** shows what ran, when and how long it took. **Failed** records a check that ran and returned a problem. **Blocked** means the host could not establish a valid result. **Skipped** marks a later step that never started. A successful line in the combined log cannot override these outcomes.

Each candidate has its own results. Open an earlier round to see the failure that led to a repair. **Git handoff** shows the approved checks and, after a merge, the [check on the merged commit](#verify-the-integrated-commit-on-dev). There is no requirement to connect GitHub or enable CI for these local or paired checks.

## Live drive on dev

A saved check runs on the exact candidate. Local checks can [reuse tagged, ignored build folders](jobs.md#compiled-code-that-stays) from an earlier check or job, but may get a fresh copy. Run the build in the check itself. Other leftovers and files present only in DEV’s worktree are unavailable. A command that changes source files invalidates its result.

Live drive adds a configured interaction with the running candidate on that same dev target. Configure both under **Admin → Environments → Configure** as a project admin. Save a scenario that launches the dev app, exercises a real behavior, records the observed result and exits nonzero when the result is wrong. The host runs the scenario in a fresh disposable copy of the exact candidate with the selected environment's supported tools. See [Admin](admin.md#live-drive) for setup and a script example.

The host saves the exit result for the exact round and tree before attaching any media. A silent exit 0 passes, with a note that there is no transcript or media. That establishes the command succeeded, not what a person saw. Local Linux receipts also report accepted private loopback TCP connections when available. REV judges behavioral evidence against the spec. REV’s verdict and the host’s checks stay separate. An approval cannot override a failed Live drive or a required check that the change broke. If a drive exposes a defect in the requested behavior, REV groups the findings for DEV. The host starts the repair, reruns the checks and Live drive on the new candidate, then returns the evidence to REV. No one needs to watch for the failure or authorize the fix again. REV can stall when the runner is unavailable. Reaching the limit leaves an unresolved defect visible and blocks approval.

## Check in across projects

Open **Check in** from the app header or the Linux tray. The drawer covers the projects you can access on this server. For the server owner it includes DevOps, even before the first project exists. Each conversation contributes at most its latest turn. It shows only your own agents, even if you administer the server or share a project with other people.

- **Questions for you** includes [open questions](#answer-questions) of every role and leads that have stopped. **Answer in chat** opens the chat that asked with its questions. For a stopped lead, choose **Reply in chat** to read the conversation. Sending starts a new paid request. Check any partial change in **Review** before choosing the next assignment.
- **Active** opens a running or queued assignment. Use **Steer** while its lead is taking live input.
- **Recent issues** shows blocked and failed turns from the last 24 hours. Open the chat or review to check the reason, evidence and next step. Opening it, or checking the box beside its name, dismisses it on all your devices. Background commands have their own **Jobs** view.
- **Pull requests** comes last and lists every open one of the project's repository, also those nobody opened through Subfloor. **All projects** groups them by project. Finished work of yours without a pull request stands first. An entry leads to GitHub; one from your own chat also opens the chat. The list is at most about a minute old when you open the drawer. When GitHub doesn't answer, the last list stays, with the time it was read.

When reviewed work needs a sign-in from you, DEV stops it with `sc work stop` and the question appears in this drawer. Stopping preserves any partial candidate. The host skips further handoffs and records no successful timing outcome for the blocked turn. Once you queue another turn in that chat, the question leaves the drawer. **Set aside** hides one question while keeping the original answer in chat. Opening the drawer, setting a question aside or walking away starts no work.

### When work stands still

Look in **Check in → Questions for you**. The number in the header includes these cards. The first line tells you what stopped and when, just as on the work itself. Next comes the reason in the words of the reviewer or the server. Last, see what can continue and what must wait. Follow the link to inspect the work.

A standstill offers up to three choices: go on, go on without the blocked part, or stop. Only the choices that apply are shown. Nothing is selected for you. If the wait ends by itself instead, the card says when. A standstill holds no model turn or seat, and YOLO never answers one.

| What stopped | What you can do |
| --- | --- |
| Review after a stretch of rounds | The existing review question keeps its order: **Keep going**, **Stop here**, then **Cancel and rewrite the spec** when offered. [Review and YOLO](#yolo-deliver-without-stopping-to-ask) still work as before. |
| A step its role ended twice without a mark | Do it again, **Accept as it is** when offered, or **Stop here**. |
| A sprint unit, once independent work has finished | Go on with that unit, leave it and the named units that need it out when allowed, or stop the sprint. |
| A server step after ten failures in a row | **Try again** or **Stop**. If the step belongs to a unit, the sprint asks about that unit instead. No retry count approves work. |

The person running the work sees the card while they belong to the project. Where project admins can also act, they share the same decision. Only the server owner sees a server decision. The first answer counts, even across tabs. If the cause goes away, the card disappears without an answer. **Keep waiting**, when offered, hides it for the same interval before asking again.

## Answer questions

An agent asks when two things hold: the choice changes what the finished thing does in a way you would notice, and the request, the spec and your decisions leave it open or contradict each other. The rest it decides and lists. It goes on without waiting, and the question says with what. Its questions open in a panel to the right of the chat, and the chat stays usable: answer some now, talk one over, come back later. Up to five questions are one list; more come in pages of ten.

- Pick one of the choices, write a comment, or both. Your own words win where they differ.
- **You decide** hands the question back. The agent takes the choice it recommends and says so at the end.
- **Defer** puts it off as a low-priority flag. The agent goes on without that part. Later, **Answer** on the **Flags** page sends the answer and resolves the flag. A question from DevOps has no flag.
- **Submit** sends the section you see. What you left unanswered there is deferred, and the button says so first: **Submit 3 · defer 2**. **Next** only moves.
- **Discuss** names the question in the message box.

The control at the panel's left edge folds it away. Folded, the number of open questions rests above the message box. On a phone the panel never opens by itself. Unsent answers stay on your device. Keep passwords, codes and tokens out of answers. An answer gives an agent no permission it did not have.

Nothing expires. Your open questions follow you into the next chat with the same role under **From earlier chats**, and **Check in** shows them for every role. Each answer goes back to the chat and agent that asked, even if you answer from another agent’s chat. An eligible turn receives it live. Otherwise it wakes the original chat, including a closed one. Answering leaves your open chat and **Current** in place. If the original chat was deleted, a fresh chat with that role receives the answer.

In a sprint or mini-sprint, DEV finishes what does not depend on the answer, then waits at the end of its step, until twenty minutes after the question at most. If you miss it, DEV builds the choice it recommended, unless a current decision says otherwise, and the work goes on. Reviewed work lists that under **Liberties taken**. The question stays open, and your later answer counts as a correction.

An answer never interrupts a step or restarts work. The agent finishes what it is doing and then changes the part your answer changes. In a sprint the answer also reaches the units. If the finished work still waits for its merge, REV looks at it again with your answer first. After that the agent says what your answer would change and offers it as a follow-up.

A planner, a reviewer and [YOLO](#yolo-deliver-without-stopping-to-ask) work ask too and never wait. Automatic maintenance and Dependabot work do not ask. A step that needs a sign-in from you still stops and stays in **Check in**.

**From a terminal**, run `./scripts/subfloor cli questions` on your server, then answer by number:

```sh
./scripts/subfloor cli answer Q57 2 --comment "Keep it short"
```

Use `--you-decide` or `--defer` instead of a choice. A question that the agent rewrote is called `Q57.2`, so an answer never goes to a wording you haven't seen. The same list shows commands that wait for you, with the `allow` and `deny` lines to run.

## Progress and private timing

On **Sprints**, filter by **All**, **Builds** or **Sprints**. Quick fixes, mini-sprints and sprints share one series of numbers. Searching for a quick fix by its earlier name, such as `Mini-sprint #12`, still finds it. Cards show the active phase, completed steps, current role, repair round, elapsed time or queue position. Open a card to return to the exact run, then use its timeline and Review panel. The progress bar is completed durable steps divided by the recorded step count, with further phases added as needed. A long individual DEV step has unknown internal completion. The animated logo displays activity while a model is working, with a different indicator for checks, queues and job waits. It does not expose private reasoning.

**Finished** includes history. Each row opens the exact Review, where the timeline, warnings, reports and merge actions remain available. The row shows the recorded execution duration when known. A duration marked **AI time** excludes time waiting for your answers. Look for **Unverified** and **Ready to merge** independently. Link labels in board titles appear as plain text, with the original prompt preserved in chat.

A cancelled run moves to Finished once stopped. **Replaced by** points to the exact sprint that continued it, also available from Review. For an unrelated failure or blocker, choose **Move to history** in Needs attention. Open the row or follow the work link to Review and choose **Restore to Needs attention** to bring it back. This only changes your board. Your result, patch, chat, Check in and merge permissions stay intact. Live work, questions and pending merges take priority over an old filing. The board keeps up to 50 sprints and 50 builds, with active work and outstanding blockers first.

If a sprint stopped because no saved check ran, Review keeps its original completion message and shows what to do with the saved settings today. Saving a check leaves the original result unverified. Request a fresh check on the preserved candidate before relying on it.

The clock starts at server dispatch and uses the server timestamp so a reconnect or a phone's clock difference cannot change a recorded duration. Queue wait is shown separately. A waiting turn shows why it waits, such as **Waiting for a DEV seat**, **Waiting for memory** or **Waiting for a free turn**. Otherwise **Ahead** counts earlier queued assignments, without details of other people’s work. A job that outlives its initiating turn and a later opted-in continuation have their own timing. On failure, stall or cancellation, finished steps remain visible. Missing historical timestamps stay unavailable.

While a step [waits for your answer](#answer-questions), the estimate pauses. Answer time appears separately. The projected finish moves by that wait when the agent continues. The original prediction remains visible.

The estimate uses up to 30 of your recent successful comparable runs in the same project, workload, target, add-on versions, Revit year and verification setup. It prefers comparable model choices. With fewer than five matches, it can use other model routes if that provides five or more comparable examples, and labels that sample. With at least five durations, the range drops the bottom and top fifth (rounded down), then shows the remaining low and high. Sparse history shows the last observed duration or that it is still learning. Failed, stalled, cancelled, interrupted and untimed work, queue waits and separate job follow-ups are excluded.

The starting estimate also matches the authorized unit limit. At dispatch, PLN has yet to choose how many to use. As units start, the timeline can refine the window for that position when at least five retained examples have the same sequence of reports and builds. Each unit shows its own duration. Gaps between handoffs count toward the sprint's elapsed AI time.

PLN estimates remaining **AI wall-clock minutes** from the end of planning, including expected commands, verification, live interaction, handoffs, possible authorized repair and conclusion. This is a rough range of elapsed AI execution, counting parallel work once and excluding human staffing time, queue delay and deployment. The planner can use measured comparable history when available, or omit the estimate if evidence is too sparse. A later comparable stage may refine the forecast. Overruns stay visible with the original estimate preserved. Runs have no time budget, so the timeline measures only against the estimates. Some screenshots from earlier versions still show a limit.

Choose **Sprints → Timing** for the last 50 eligible successes of each kind. It compares original dispatch and PLN forecasts against actual durations from their respective start times. The report shows early, in-range and late totals, sample coverage and the typical miss (median absolute difference from the estimated midpoint). Runs without estimates stay visible in the list. All timing samples and reports belong to your login and project.

Read each estimate from its own start. Suppose dispatch was at 09:00, planning finished at 09:03 and the work ended at 09:15. The initial estimate is compared with 15 minutes. PLN's remaining estimate is compared with 12. That 12-minute result falls inside a 10–16 minute PLN estimate and finishes one minute before its 13-minute midpoint. If two subagents ran at once during that interval, their concurrent time still counts once. If you spent two minutes answering a question during that work, the measured AI times would instead be 13 and 10 minutes.

After five comparisons for a source, look for a typical finish earlier or later than the midpoint. This is the median signed difference. A pattern of early finishes means that source usually allowed more time than the agents needed. Typical miss counts the distance in either direction. A small signed difference with a large miss means the estimates vary widely on both sides. The median execution time also counts eligible runs that had no forecast.

Use the [kind and workload filters](preview/progress-timing-filtered.png) together to see how quickly your agents handle, for example, medium features in full sprints. **Download CSV** or **Copy CSV** exports just those rows. Each row gives the run ID, kind, workload, UTC timestamps, AI execution seconds, both forecast ranges, their measured outcomes and seconds spent waiting for your answers. Missing predictions leave blank fields. Titles, prompts and account names stay out of the export.

A concluded sprint carries both comparisons into its HTML report under **Execution**. You can see the original historical sample size, each estimate, elapsed AI time and whether it finished early, in range or late. Saving an offline copy keeps these figures. The comparison never includes a previous assignment’s text.

## Inspect and close

Select a board row or open **Review changes** or **Review run** in chat. Inspect the base and candidate tree IDs, actual role/provider choices, round-specific verification, live receipts and findings. An earlier round stays available after later edits and a repaired tree gets distinct evidence. Download its Git patch from the round when available. If settings have changed or another turn has changed the worktree, use the historical patch and evidence and request a new check on the current candidate before relying on it.

A quick fix may show **Check passed**. A reviewed Build can end at **Review approved**. Look for **Mini-sprint concluded** once REV approves the final candidate, or **Sprint concluded** once PLN completes closeout too. At that point **Open report** displays the private, printable HTML report and **Save offline** downloads a self-contained copy with proofs still available. **Project docs** and **Frozen spec** open the shared records. Model narrative is rendered as safe text inside a host-generated report. Media of a feature goes [seven days after its work is done](#evidence-of-a-feature); other media expires 72 hours after publication unless you keep it. The report retains the findings and receipt and says which proof is gone. Offline copies preserve captured media and belong to you. Keep them private. See the [sample sprint report](https://jedbjorn.github.io/subfloor-next/examples/sprint-sample.html) for a replay of a v1 analytics requirement with simulated roles, local checks and Firefox captures.

The report pairs the private sprint number with the frozen spec title. The feature keeps the number and name it had when you started the sprint. Related specs, docs and flags show the numbers and titles they had at publication. Renaming a card or editing the guide later leaves the original labels in the report. The offline copy excludes the original chat prompt and opens without a server.

A Roadmap card ships with its whole spec, not with each build. Several builds and sprints can cover it together. PLN's conclusion says what of the spec is still not built, by this work and earlier work together. Where no PLN concludes, REV says it with its approval. Units you went on without count as left. While something is left, the card stays open and says what. A build that says nothing about it, such as one without review, changes nothing on the card.

Once the whole spec is built:

- **Your project publishes its releases here**: nobody asks you. The card shows **Ships with the next release** and [the release that has its merged work](#make-a-release) moves it to **Shipped**. If something keeps it out of the next release, such as a pull request that is not merged, the card says that instead and links to it.
- **No releases here**: if a Live drive or live check saw it working, the server ships the card. Otherwise you are asked once, in the chat and in **Check in**: **Ship it**, or **Keep open** and the card shows **Awaiting verification**. No answer keeps it open, with no reminder, and later builds do not ask again after an answer.

You can move a card by hand at any time and the app does not move it back. A built card you move out of **In progress** no longer waits for a release. Agents that read the Roadmap see all of this. A mini-sprint started from chat has no card, so there is nothing to settle. Work that stalls, fails or is cancelled changes nothing. If approved work reopens for a repair, a card the server shipped goes back until the next approval. Merging stays with you: an open pull request is named beside the result.

A stalled or failed delivery retains the round evidence in Review. A concluded sprint or mini-sprint leaves a read-only copy of its governing spec. A mini-sprint uses the spec agreed before launch, including any later correction by PLN. For a sprint PLN also writes a documentation record. It says why the result is built this way: the decisions it follows and what review changed. Existing drafts and newer edits are preserved. In **Docs**, use the **Frozen docs and specs** filter to read the closed spec or choose **New draft** to continue from it. Future active context excludes frozen and retired specs. Documentation belongs to the project. Its content should be reviewed before sharing outside the project. Flags can be opened and resolved in the normal project planning view.

Subfloor cleans up temporary check, live-drive and inspection resources and processes. Saved history and patches stay, and so does work that is not merged. A chat's worktree goes [once it is not needed](#worktrees-go-by-themselves). A candidate, check result, REV verdict and concluded record are separate evidence and judgment. You keep release authority. Open a pull request from Git handoff, or apply approved changes via your own Git workflow after inspecting the saved patch and candidate. This release's authority ends at the dev environment.

### Worktrees go by themselves

The server clears a chat's worktree away without a question or an agent turn. The chat, its patches, reports and outputs stay as they are, and the next turn gets its folder back at the same path.

- **Merged work**: right after the merge, once the integration check and a sprint's conclusion are through. A pull request merged on GitHub counts, and so does work you merged by hand when its approved files are a commit of the local default branch. The units of a sprint and its private branch go too. The next turn starts from the current default branch.
- **Other work** stays in place for seven days without a turn, even if the chat closes. The server first saves its state, checks that the saved patch gives exactly the same files, and puts them back when the chat goes on or you open a pull request. A chat's saved work has no end date.

Changes in merged work that are neither in the merge nor in the run's patch are saved as one patch for 30 days: download it in **Review**. Over 64 MiB, or with a value of the vault in it, they go, and Review names the files with their sizes. Other work over that size, or with a Git repository or changed submodule of its own inside, keeps its worktree. Ignored files such as dependencies, build output and `.env` files are never saved: install or create them again. A commit on no branch is kept, a staged state is not.

Files under `shared/` that Git does not have go to `shared/` in the project's own checkout, at the same path. Nothing there is overwritten: a different file of that name gets the start of the chat's ID in its name. They are for a little while, so the server removes each 30 days later unless it was changed.

Cargo's `target` folders in all worktrees together take up to 40 GB. Over that, the server removes those of the chats that were quiet longest, and the next build there starts cold.

A worktree in use is left alone: a turn, a background job or a check, an open terminal in it, or a question that waits for you, for up to seven days. What cannot be removed or saved now is tried again later. The server only touches worktrees and refs it made itself.

### Private details

What goes to a public repository, or one GitHub doesn't describe, loses its private details: members' email addresses, home folders with an account name, and the names and addresses of this server, its machines and their tailnet. Those addresses include the server’s private gateways and DNS servers. Each becomes an example such as `example@example.com`, `/home/example`, `server.example` or `192.0.2.10`. Nothing to set up.

- **Titles, descriptions and commit messages**: replaced as they are sent.
- **Markdown and text files**: replaced before review, so REV reads what is pushed.
- **Code, tests, settings and licences**: DEV gets the place and the example to use, and repairs it in the same turn. So it does for a listed word inside a command, a link or a name. What it leaves goes back to it once more. What is left then is not sent and waits in **Check in**, with DEV's reason.

Git handoff shows **3 private details replaced**; open it for the places. A project admin can **Allow** one value there or in Check in, for this repository from then on. Project admins can list words under **Settings → GitHub → Never post**, each with what to write instead.

Only what the work adds is checked. What GitHub already has, and what people wrote there, stays. A machine or account name counts only as part of an address or path, so list it if it must never appear by itself. The name of the repository and its owner is public. Private repositories have the secret check only.

### Made-up data

Tests and guides need data that is nobody's. Write it with the word `example`, and no check stops it: not the notice for a password in a chat, not the check before GitHub, not the one for private details.

| What | Made up |
| --- | --- |
| Email | any name at `example.com`, `example.org`, `example.net` or a domain ending in `.example` |
| Person, login, home folder | `example`, `example-2`, `/home/example` |
| Customer | `Example Company` |
| Server, domain | `server.example`, `server-2.example` |
| Tailnet name | `server.example.ts.net` |
| Network address | `192.0.2.x`, `198.51.100.x`, `203.0.113.x`, `2001:db8::x`, `10.0.0.x` for a private network, and `100.64.0.x` on a tailnet |
| MAC address | `00:00:5E:00:53:xx` |
| Connection string | `postgres://example:examplepassword1@server.example/example` |
| Phone | `555-0100` to `555-0199` |
| Password, token, key | the issuer's prefix if you need it, then `example`, optionally `password`, zeros and `-`, `_`, `.` or `/`, and at most one number of up to four digits at the very end: `ghp_example0000`, `examplepassword1`, `examplepassword2` |
| Private key | the usual first and last line, with only `example` between them |

A password, token or key has to be made up as a whole. A real one with `example` added is still refused, a comment beside it changes nothing, and what the vault holds always counts. A refusal says which form to use.

### Who made a commit

The agents that did the work are named on it. The one that built most is the author, and each is a co-author, so the names survive a squash merge, where GitHub makes the account that merges the author: `Co-authored-by: DEV 1 <dev1-example-app@subfloornext.local>`. The address is the role and seat, then the project's name. Work without a seat has the role alone, such as `adm` or `devops`. A [Never post](#private-details) word in the project's name is replaced there. The pull request says it in one line: **Made by DEV 1 and DEV 2, reviewed by REV 1 in Subfloor Next.** What only the server makes, such as putting units together, is by `Subfloor Next`. Older commits stay as they are.

Lines a tool adds about itself, such as "Generated with …" or a co-author line with its maker's address, are left out of commit messages and pull requests. Co-author lines of people stay.

These addresses belong to no GitHub account, so GitHub shows the names without a profile picture and the commits as unsigned. Some places accept only authors they know: Vercel, for example, builds no preview of a private repository for them, and GitHub Enterprise can have rules for author addresses. The merge itself has your account as author.

### CI and review at the same time

With the project connected under **Settings → GitHub**, each Build, mini-sprint or sprint opens one draft PR as soon as a round goes to REV. The server rebuilds the tree as one commit on the base, pushes it to a new `sf/` branch and opens the PR with the item's title and the developer's summary. A sprint with several units opens it once they are [together](#side-by-side-on-one-branch). CI starts while REV reads. The PR says **Not reviewed yet** and its chip **Not reviewed** until REV approves exactly that tree. It stays a GitHub draft after that, so nobody is asked to look before you say so; the merge marks it ready. Where GitHub has no draft PRs, as for private repositories on some plans, it opens as an ordinary one with the same **Not reviewed yet** and the same rules.

Each repair round adds one commit to the same branch and PR. Subfloor never force-pushes, never pushes outside `sf/` branches and checks for secrets before every push.

A check that fails on GitHub goes to DEV like a finding of REV's, with its name, its result on the base and the end of its log. If REV asks for changes too, one round repairs both. DEV and REV judge whether the change broke it: a check that was already red on the base, was cancelled or failed in its infrastructure doesn't hold the work up. These rounds count toward the usual check-in, where **Stop** keeps an approved result. Checks are repaired in every CI mode, with Required only the selected ones, and only when automatic repair is on.

Slow CI never holds up a review. Approved work ends as approved while checks still run. If one fails later, the same work reopens for a repair round on the same PR, unless you have moved on in that chat, the PR changed or the merge has begun. A sprint concludes only after its merge.

If a push doesn't work, the review goes on and the chip says why: **Draft PR waiting · GitHub didn't answer** is tried again by itself; **Draft PR held · possible secret found** or **private details found** waits for you in Check in. A restart continues with the same commit and PR.

For a public repository or paid CI minutes, a project admin can turn off **Open a draft PR before review** under **Settings → GitHub**, and the server owner for every project under **Global settings → Defaults**. The project's own choice wins. Then nothing leaves before the approval, and failed checks are yours to act on.

### Take an approved result into Git

Without a PR yet, choose **Review → Git handoff → Open pull request**. The panel then shows the PR link and branch. Choosing it again, or running `./scripts/subfloor cli pr RUN_ID --open`, returns the same PR. Subfloor merges only when you say so.

After it opens, the server watches the PR. It reads that one PR by number, with the checks and statuses of its head: two minutes after the push, every 3 minutes for 20 minutes, every 5 minutes up to two hours, then every 15 minutes. The panel shows the checks (running with how many are done, failed with their names, passed, or no checks), draft or ready, merged or closed, and when it last checked. **Check now** reads it at once; `./scripts/subfloor cli pr RUN_ID --watch` and `--check-now` do the same. With CI Required only the selected checks count. With CI Off or Advisory, no checks three minutes after a push means the repository has no CI. A check that appears later still counts, and the server looks once more before it merges. A PR merged or closed on GitHub is recorded and no longer read.

### Merge a pull request Subfloor opened

Subfloor merges its own PR only on your word: choose **Merge when ready** on the Git handoff panel or beside the PR chip, type `merge #12` in that project's chat, or run `./scripts/subfloor cli merge PROJECT_ID 12`. If you allow merging at launch, the sprint or mini-sprint can merge its PR once approved and verified with passing checks. **Pause merges** on the sprint card or in Review withdraws that permission. **Allow merges** or `cli merges RUN_ID --allow` gives it again. Only the person who owns the work or a project admin can give it. **Cancel merge** or `--revoke` takes it back until the merge starts. An agent's reply never counts, whatever it says.

A sprint whose PR waits for your click stands under **Needs attention** and counts in the header like a question.

To keep one sprint's PR for yourself, untick **Merge when verified** in the form, say "leave the pull request to me" in the chat, or `--no-merge`. A quick fix or a single Build waits for your word.

Subfloor asks a project admin once, where you start work: **Does merging to main deploy to a server?** Publishing a release or package does not count. The question holds nothing up. Until it is answered, finished sprints and mini-sprints merge as after **No**, so if merging deploys to a server, answer before the first one. **Yes** leaves every merge to your own click on that pull request, **Merge when ready**, also for a sprint started before you answered. ADM asks it during setup too. Change the answer under **Settings → GitHub → Merging deploys to a server** or with `./scripts/subfloor cli merge PROJECT_ID --deploys on` or `off`. Agents never deploy to a server or touch production. They may run [a release](#make-a-release) when the work calls for it or you ask.

With your word, the server merges when all of this holds at the PR's current head: the giver can still merge here, the work, unit and sprint are not paused, the GitHub connection is the one you gave it for, REV approved exactly that tree, the checks allow it under the project's CI setting (Off: not needed when you ask for that one PR, while a sprint or mini-sprint still waits for what GitHub runs and stops at a red check REV has not judged; Advisory: recorded once finished; Required: the selected checks green), and GitHub says it can merge. It marks a draft ready and squash-merges with the PR title, the summary and the agents' names, telling GitHub the exact head it checked. A restart halfway merges once.

Until then the line under the PR says what it waits on: **Waiting for REV** when you gave your word during the review, **Waiting for checks**, **Checks failed · waiting for green**, **Needs your approval on GitHub** or **Blocked on GitHub** (both in Check in; Subfloor never approves and never tries a blocked merge), **Blocked by a repository rule** with its name, **Behind the base branch** or **Conflicts with the base branch** (a sprint or mini-sprint is synced by itself; fix other work on GitHub), or **Head changed since approval · not merging**. Waiting never fails the work.

After a merge it makes no difference whether Subfloor made it or someone did on GitHub's site, also without a word in the app. The server deletes the `sf/` branch and fetches the default branch into `refs/subfloor/base/<branch>` without handing the token to anything that reads the project's Git settings. New worktrees start from there when the checkout is on that branch and its commit is part of it, so local commits are never skipped. A clean checkout on the default branch moves forward and the integration check runs on the merge commit by itself, for work REV approved, in a sprint once PLN has concluded; turn this off with `cli merge PROJECT_ID --follow-checkout off`. A checkout with local changes, local commits, Git filters such as LFS, or on another branch is left alone with one line saying so.

When GitHub fails, the work that owns the PR carries on. Server errors and timeouts wait longer each time, up to an hour. A rate limit waits for GitHub's reset. A refused or missing PR stops reading until the project's GitHub connection changes or you choose **Check now**. Settings → GitHub then says why and since when, at once for lost access and after 30 minutes for an unreachable GitHub. A signed check, status or PR delivery passed to `maintenance import` only makes the next read happen now.

The push uses the project's vault `github` token when there is one, otherwise the server's `gh` sign-in. The token goes only to a sandboxed push process, never to an agent. If the repository isn't on GitHub, the project isn't connected or `gh` is signed out, the panel says so in one line. The bundle below still works.

For other ways, choose **Download bundle** for an approved independent review. A sprint with PLN also needs to have concluded. The server checks its approval record, reconstructs the recorded candidate from the saved patch and its base, checks the complete tree ID, and creates a single commit whose parent is that base. A newer edit in the conversation stays out of the bundle. You can still inspect an earlier round or download an ordinary patch separately.

The desktop app saves bundles in `Downloads/Subfloor/`. If a download fails, try the host CLI with a new filename. Run `./scripts/subfloor cli bundle RUN_ID --output NEW_FILENAME` from the extracted release on the server.

The bundle needs a local copy of the original base commit. It contains one ref named `refs/heads/subfloor-reviewed`. It names [the agents that made it](#who-made-a-commit), with `Subfloor Next` as committer. It is unsigned. Keep this file private like the repository itself. Downloading leaves the host’s source repository and worktree unchanged.

The host needs the base objects in a regular project checkout. It never fetches missing data. A linked checkout as the project root, an external object store, an incomplete base or a large export can prevent reconstruction. The host allows two exports at once and up to 20 seconds per export, 16 MiB per bundle and 64 MiB of expanded changes across up to 16,384 introduced objects. The patch remains a separate option. Earlier builds without an approval record retain their existing patches.

In a trusted local copy of the project, set `file` to the downloaded path and choose a **new** branch name. The following commands verify the bundle prerequisites and import its objects. They leave the working branch and your files in place.

```sh
file=./reviewed.bundle
branch=subfloor-review
git bundle verify "$file" &&
  tip=$(git bundle unbundle "$file" refs/heads/subfloor-reviewed) &&
  commit=${tip%% *} &&
  test -n "$commit" &&
  git rev-parse "$commit^{tree}" "$commit^" HEAD
```

Compare the last three IDs in order. The first must match **Approved tree** in Git handoff. The second must match **Parent commit**. The third is your current checkout. If your target branch has moved beyond the reviewed base, run your checks again on the integrated result. Stop on any error or unexpected ID.

Once satisfied, give the reviewed commit its own local branch and inspect its contents.

```sh
git branch --no-track "$branch" "$commit" &&
  git show --stat "$branch"
```

If that branch name already exists, choose another. For an existing PR, compare the proposed commit's tree with the final candidate using `git rev-parse 'YOUR_REF^{tree}'` in a copy containing that ref. A matching tree tells you the tracked files and modes agree. It says nothing about the remote review, CI status, running environment or authorization to deploy. You retain control of the PR, merge and release.

## Make a release

Ask DEV or PLN: "Release 1.4.0", or "release this once it is merged". DEV may also start one when the work calls for it. The project needs [its GitHub connection](#connect-github-and-choose-ci).

A project says once how it is built, tested and packaged, in `.subfloor/release.json` in its repository. DEV writes it with the first release and it changes through review like the code. `sc release help` prints the format. Build steps run on the server in a sandbox, on a fresh copy of one commit of the default branch. Tests run there too or on a [test box](admin.md#choose-a-dev-environment).

A test on the server gets a second copy of the commit, without its Git history, and the built files read-only in `$RELEASE_FILES`. Like a saved check, it can start databases, browsers and sandboxes of its own, and its `/tmp` is on disk. It sees no home folder, sign-in or state of the server. A build step has a small `/tmp` in memory and cannot start sandboxes, because it makes what gets signed.

For tests on the box, an optional `test_box` object names the `platform` (`linux` or `macos`). Add `arch` to require a specific `uname -m` value or use `"build"` for the build server’s architecture. List required executable names in `tools`. On Linux, `"user_namespaces": true` checks that Bubblewrap can start the sandbox. The release waits for one compatible box for all its box steps. These requirements leave the dev target unchanged.

After the last test comes the **Live drive**: one turn of REV in the chat that started the release, on your REV preset. It starts by itself as soon as that chat is free. A question that waits for you there comes first. REV takes a [test box](admin.md#use-test-boxes), installs the files that will be published, goes through what changed for a person since the last published release, once each, and says in the chat what it saw. It runs no test suites. It ends in one of two ways:

- **Go**: the release is signed and published.
- **Fixes**: the release ends and nothing is published. Each point is a flag with what REV saw. Merge the fixes and start the same version again: the tests run on the new commit, except [what still counts](#tests-that-need-not-run-again), and the live drive covers the fixes and what they touch.

What need not hold the release up becomes a flag too and does not stop it. If REV marks neither, the app asks once in the same session and then starts one more turn, on the next model of the REV row when there is one. If that marks nothing either, or the turn was stopped or failed, the release waits with **Publish**, for a project admin, and **Stop**. No test runs again for that. Where no machine fits the release or a person has nothing to drive, REV says so and gives its go.

The server does what no agent may do. It checks that the commit is on the default branch and the version is new, looks for secrets and private details in the notes, the files and the archives in them, writes `SHA256SUMS`, signs it with a key only the server has, uploads everything as a draft, makes the tag, publishes, downloads every file again and compares it. Nobody sees half a release, and an existing tag never moves.

One line on the project's chat page says where it stands, with **Stop**. When the release stops or needs a person, the chat that started it goes on by itself: the agent tells you why and what it suggests. It does not if you stopped the release, if the agent saw it already, or if the chat waits for you; then its next turn is told. A published release starts no turn: the chat's next one knows of it. When GitHub is away for a moment or asks to wait, the server tries again by itself. After a confirmed failure, **Try again** goes on at the step that failed, except after a live drive found something to fix, and **Clean up** takes the draft away. If a test ended without a result, check what ran before starting a new release. When the code has to change, merge the fix and start the same version again. **Settings → Releases** lists them with their logs. A project admin can choose **Allow** there for a value that is safe to publish.

A published release also updates the Roadmap. Each card whose [whole spec is built](#inspect-and-close) and whose merged work is in the released commit moves to **Shipped** and names the release. A card with a part left stays where it is and says what is in the release and what is left. One that waits for a merge, or that more work is under way on, is for a later release. So is one with an approved part from another chat that has no pull request yet. To give such a part up, close its chat; a pull request you closed counts as given up too. One you chose to keep open stays open. The release's log names the cards. The release never waits for them.

Once a release is published, the server cleans up after the work in the background: Cargo's `target` folders in the project's worktrees and its own working copy, the [kept folders](jobs.md#compiled-code-that-stays) of its checks and jobs, its compiled code on idle test boxes, copies an unfinished server update left, and provider session files of reviews and other steps that ended more than 14 days ago. What is in use stays, and so does the session of every chat you can still continue. The working copy this server runs from keeps its `target`. One line in the release's log says how much was freed and what could not be cleaned. The release is over by then, whatever comes of it.

Publishing never deploys to a server. If it does in your project, say so under **Settings → Releases → Publishing deploys to a server**. Then everything is made ready and waits for a project admin's **Publish**. Until someone answers, the answer for merging counts. A release started by a member without project admin access waits as well.

Tags and releases need a GitHub sign-in that can write Contents, and Workflows when the release changes files in `.github/workflows`. The server says so when yours cannot. With the server's `gh` sign-in, its owner runs `gh auth refresh -h github.com -s repo,workflow`.

### The release audit

After each public release, fixed checks scan the new commits, pull request and issue texts, and release notes. The audit opens the newest covered release’s files and leaves shared repository lines out of the model’s view. The report lists any older releases whose files it left unopened. The release never waits for the audit.

The model judges a list of distinct values such as addresses, hosts, accounts and keys, and reads up to 12 full-text portions and 40 pictures in sessions of up to four at a time. When the text exceeds the limit, messages and discussions come first, then documents, then other files from the newest commits. The report shows how much the model read in full and names pictures it left unopened.

- **Settings → Releases** shows how far it is, with **Stop audit**, and then the **Report**: who read what, what nobody read and why, and the findings. Nothing found is a green mark until you open the report. A finding needs attention and is in **Check in** for project admins and whoever made the release.
- Each finding says where it is and what to do, never the value. A project admin chooses **Done**, or **Not a leak**, which later audits and the check before GitHub both respect. A vault value closes when you rotate its entry.
- The model never gets a value the server knows or recognizes: your vault, **Never post**, this server's own details and anything shaped like a key are hidden from it. It has no shell, files or web. A vault value or a private detail stays a finding whatever the model says.
- **Audit now** looks without a release, for one made elsewhere or a project that just turned public. The first audit runs its checks across the full history. Later audits cover what has appeared since the last completed audit.
- It runs on [its own row of models](models.md#the-default-models), paid by whoever made the release or clicked. At a usage limit the next model takes over, and with all at their limit it waits.
- It does not cover pictures in comments, earlier versions of edited texts, the wiki, discussions and Actions logs.

To check a download, take `SHA256SUMS`, `SHA256SUMS.sig` and `allowed_signers` from the release too:

```sh
ssh-keygen -Y verify -f allowed_signers -I OWNER/REPOSITORY -n file -s SHA256SUMS.sig < SHA256SUMS
sha256sum --ignore-missing -c SHA256SUMS
```

The key stays the same from release to release; its fingerprint is under **Settings → Releases**. Resetting the vault key makes a new one.

### Tests that need not run again

A test step can leave text files in the folder `$RELEASE_RESULTS`, up to 1 MB in all. The server keeps them with the release for 30 days, whether the step passed or failed, on the server or on a test box, and removes vault values as in the log. When the same version starts again, or goes on after a failure, the same step finds the last ones in `$RELEASE_EARLIER`, with two files the server adds: `commit`, the commit they belong to, and `changed`, the paths that differ between it and the commit under test, one on each line. The step decides what still counts. A project that uses neither folder runs every test each time, as before.

A result file named `summary` holds one line, such as `187 of 187 passed. 12 run now, 175 passed on 0ac07917 with the same app.` REV reads it in the live drive. The step prints it too, so it is in the release's log. To run everything anyway: `sc release start VERSION --notes NOTES --all-tests`.

## Connect GitHub and choose CI

CI starts **Off**. A project can plan, build, review, verify and export the candidate without connecting to GitHub. Connect when you want Subfloor to open the PRs, unreviewed drafts included. Subfloor writes only its own `sf/` branches and PRs, and merges one only on your word. Repository rules stay with GitHub.

1. A project whose folder has a GitHub.com `origin` [connects by itself](#how-a-project-connects). Otherwise the server owner opens **Settings → GitHub** at the server and enters the exact `owner/repository` on GitHub.com. The server uses its your GitHub CLI. Members see the PRs of the project, including private repository metadata and check names and results. The owner should add only people entitled to those details, or disconnect the repository.
2. For CI, a project admin can switch from **Off** to **Advisory** or **Required**. Advisory reports the results without holding anything back. Required names up to 16 checks that must pass before a merge, on a Dependabot PR and on the merged commit; a missing, pending, unsuccessful, ambiguous or unknown one holds. Choose **Required**, then **Require** beside each check you need: the list holds those GitHub reported on the project's latest pull requests, Dependabot's too, and after its latest merges. Only a project where none were seen yet offers **Add a check by name**, for a GitHub Actions job.

Saving a different CI policy stops queued or running maintenance assignments and checks after a merge. Disconnecting the repository removes its saved PR snapshots and turns off CI and maintenance.

With CI enabled, Subfloor reads [check runs](https://docs.github.com/en/rest/checks/runs#list-check-runs-for-a-git-reference) and [commit statuses](https://docs.github.com/en/rest/commits/statuses#list-commit-statuses-for-a-reference) for the exact commit. A partial response or missing permission leaves that source incomplete.

The IDs and names below are examples. `pr` shows what was last read of a run's Dependabot PR.

```sh
./scripts/subfloor cli github PROJECT_ID
./scripts/subfloor cli github PROJECT_ID --repository OWNER/REPO --ci advisory
./scripts/subfloor cli github PROJECT_ID --ci required --require check:15368:Tests --require status:24:Lint
./scripts/subfloor cli pr RUN_ID
./scripts/subfloor cli github PROJECT_ID --disconnect
```

### How a project connects

When a project is added, and once for earlier projects that never had a connection, the server reads the `origin` remote of the project's folder. It connects the repository if it is on GitHub.com and the server's `gh` sign-in may push to it. The settings are those of a connection by hand: CI is off and the merge question is open. **Settings → General** and **Settings → GitHub** then say **Found in the project folder**. Nothing is pushed for work that finished earlier.

Otherwise the project stays unconnected, and **Settings → GitHub** says why: no GitHub remote, no push access, not signed in, or GitHub didn't answer. The server looks again when you open the project or its pull requests, at most every few minutes. Connecting by hand works as before.

An existing connection never changes by itself, even if the remote does. A repository you disconnect stays disconnected. Once a project has other members, the server keeps the name it read first, because their agents can write to the folder's Git settings. If you add a remote after that, connect it by hand.

### Whether a chat's work is merged

In the chat list, a Git icon takes the place of the check once a chat with changes is finished. A chat that works, waits for you or is blocked keeps its own status, with the icon beside it.

| Icon | Meaning |
| --- | --- |
| Yellow | Not settled: a draft, not reviewed, checks waiting or running, merge conflicts, behind or blocked, new commits since approval, or GitHub can't be read. Also approved work with no pull request. |
| Red | A check failed. |
| Green | Reviewed, and the checks passed or there are none. Ready to merge. |
| Purple | Merged. |
| Grey | Closed without merging. |
| No colour, with a red X | The project isn't connected to GitHub. Select it to connect. |

With several pull requests, the icon shows the most serious one that isn't merged. Point at it for the list, or select it to keep the list open; each entry leads to GitHub. **No pull request** leads to **Git handoff**, where you open one. Work you merged outside Subfloor counts as merged once its exact approved tree is on the default branch the server's checkout knows.

## Verify the integrated commit on dev

After the server merges a PR and moves the checkout to the merge commit, it runs the project's saved check on that commit by itself, in a sprint once PLN has concluded. **Git handoff** shows the result, with up to 20 recent checks for the run. The original review stays as it was.

- The commit's tree must match the one REV approved and its history must include the reviewed base. The server verifies an isolated snapshot with the target, add-ons, checks and Live drive saved under **Admin → Environments**. It ignores uncommitted changes.
- It reads the merged PR before and after the dev run, compares the [merged commit](https://docs.github.com/en/rest/pulls/pulls#get-a-pull-request) and, with CI on, reads the checks of that exact commit. An earlier green PR head cannot stand in for them.
- A busy dev target makes the check wait. **Cancel check** stops it. If the checkout, the target or the saved checks change later, the result stays as history.

Submodules the server has downloaded come along with their files; one it does not have is left out and named in the log. Use a regular checkout with local Git objects and loose or packed refs. The snapshot allows 64 MiB packed, 256 MiB expanded and 131,072 paths. A successful command is evidence only for the behavior it exercised.

```sh
./scripts/subfloor cli acceptance RUN_ID
./scripts/subfloor cli acceptance RUN_ID cancel CHECK_ID
```

## Maintain dependencies across projects

Any project admin can set this up for their projects, from any device. The work uses the model accounts of the admin who chose the mode. Another project admin takes it over by choosing the mode. **Admin → Maintenance** shows the last scan. Opening it spends no model usage and reads no new GitHub data. Every project starts **Off**.

Open **Global settings → Dependabot** to compare projects and choose a default for the projects you administer. **Set default** lists the connected repositories it affects, the current and proposed modes and any missing setup. Review all listed projects, including any hidden by your search. A newly connected repository stays **Off** until you include it. A project a project admin already configured keeps that mode as a project override.

Use **Override** for an exception, even to keep the current value when your default changes. Choose **Use global default** to follow your default again. If you have no default, **Use suggested** returns to **Off**. These same choices appear in the project's **Settings → GitHub**. A project managed by another project admin stays out of your default. Use **Admin → Maintenance** to deliberately take over.

Saving the mode starts no work and grants no event or merge permissions. Changing the effective mode clears GitHub event and ntfy opt-ins for that project. Changing only the source preserves those choices. If a fix needs a lead or a saved check, select **Set lead** or open that project's **Saved checks**, save the missing setup and review the mode again.

1. Connect the correct repository under [Settings → GitHub](#connect-github-and-choose-ci). Review the checkout, which may have a different local HEAD. The server uses its GitHub CLI to read [open Dependabot alerts](https://docs.github.com/en/rest/dependabot/alerts#list-dependabot-alerts-for-a-repository) and [open pull requests](https://docs.github.com/en/rest/pulls/pulls#list-pull-requests). Review this access before enabling it.
2. Start with **Track only** and choose **Sync GitHub**. Check coverage for both sources separately. Missing permissions, an unexpected response or 100 or more open records on either source prevent a complete scan. PR coverage counts all open PRs before filtering by the [Dependabot bot account](https://api.github.com/users/dependabot%5Bbot%5D). A failed scan keeps older findings. A previously open item can disappear from a complete scan for several reasons, including dismissal.
3. To authorize fixes, choose one Codex or Claude model and effort for DEV. It leads the fixes in every project whose maintenance you run. Review the project’s medium-workload REV preset. Set up a saved check in **Admin → Environments**. Choose **Reviewed fixes** for reviewed fixes or **Fixes + Live drive** to include the saved scenario too. Changing the mode alone starts no work.
4. Choose an alert with a known patched version. If an open Dependabot PR may already update the same package, the alert names it: [check that PR](#verify-a-dependabot-pr) instead. PRs on other packages hold nothing back. **Prepare fix** checks GitHub again and starts a private, reviewed Build against the registered local commit. The provider receives limited dependency facts. It must check the actual manifest and lockfile. Watch progress or steer in the linked chat.
5. For a passing candidate, choose **View evidence** and use [Git handoff](#take-an-approved-result-into-git). You still have to integrate it and decide whether to deploy. Subfloor never merges or deploys a maintenance change.

Changing your lead invalidates pending fixes across the projects you run. Changing a project's maintenance mode also invalidates pending fixes for that project. Revisit **GitHub events** after either change and check which subscriptions need to be enabled again.

**Pick up one** chooses a new eligible alert by severity and authorizes one Build. Your lead, from any provider, runs DEV and any repair, with the fallbacks you gave it. Each dispatch checks reported usage. At the usage reserve in an applicable current window the next fallback takes over; without one the fix stops and you can let it go over. If usage is unknown, the lead can still run. REV follows the project's preset and its own fallback policy.

The server CLI can show saved results or request a single scan. Replace `PROJECT_ID` with the project UUID. If the reply is lost, repeat the same command with `--request-id` and the UUID printed before the scan.

```sh
./scripts/subfloor cli maintenance list
./scripts/subfloor cli maintenance sync
./scripts/subfloor cli maintenance sync PROJECT_ID
./scripts/subfloor cli maintenance sync PROJECT_ID --pickup
```

Only `--pickup` authorizes model usage here. It selects at most one new, eligible alert in the named project, highest severity first. The worker rechecks GitHub at dispatch and stops if the alert changed or a PR for the same package opened. It skips any previous attempt and any alert whose package an open Dependabot PR updates, and stands down if coverage is incomplete. A PR that does not say which packages it updates counts for all. A blocked fix needs a deliberate retry. One assignment per project can be active. Those of several projects run together as the computer has room. Each Build allows at most one repair. There is no recurring scan or webhook listener in this release.

## Verify a Dependabot PR

Use this when the bot already opened a pull request. The server checks the proposed tree against your local base and runs your saved check. It uses the installation's existing GitHub read access. The PR stays on GitHub.

1. Choose the **Local** Linux dev target. Use a clean checkout with its own standard Git directory and SHA-1 object format at the PR’s base commit. Save a check that works with the tools available in the isolated runner. For **Fixes + Live drive**, save a scenario too.
2. Open **Admin → Maintenance**. Set your DEV lead and choose a reviewed mode for the project. Choose **Sync GitHub**, locate the bot PR by number and choose **Verify PR**. A confirmed request can use your provider accounts.
3. Open the linked Build. Your lead inspects the verified candidate. The project’s REV judges it against the update, dev results and any Live drive evidence. REV can request one grouped repair. If DEV changes the tree, treat the result as a separate local candidate. Its successful check applies to that repair alone. Use a separate PR for the repaired code.
4. **Git handoff** shows what was read of the PR at the end of the Build. Merge it on GitHub: the server watches it from here and [follows the merge](#merge-a-pull-request-subfloor-opened) like one of its own. A changed head or base needs fresh verification. Required CI needs a passing result on the PR's commit.

### Supported updates

Any open, non-draft Dependabot PR from the same repository, with one commit directly on the current base: npm, Python, Cargo, Go, GitHub Actions, Docker and the others Dependabot knows, grouped updates and updates in subfolders. It can change, add and remove ordinary files. A change to a link, a submodule, `.gitattributes` or `.gitmodules` puts verification on hold for you to review.

For one direct npm package in the root `package.json` and `package-lock.json` the receipt shows the locked versions. For every other update it shows the ecosystem, the name Dependabot gave its branch and how many files change. The lead names each dependency and its versions from the patch.

The host reads the [Git tree](https://docs.github.com/en/rest/git/trees#get-a-tree) and [file contents](https://docs.github.com/en/rest/git/blobs#get-a-blob) of what differs and reconstructs the candidate against the local commit. The whole tree must match. No remote PR title or description is passed to the agent. A passing check proves only what that check exercised. Use an appropriate saved check before relying on the dependency in production.

The update is never installed on the server. The PR’s local checks and Live drive have no network, and Subfloor tells npm, Yarn, Cargo, uv, pip and Go to stay offline, npm and Yarn also to skip install scripts. A check that has to download the new version cannot pass here, and REV says what stays unproven.

For this repair, Codex reads through an isolated file inspection tool and writes through its native patch tool. Use a lead with patch support. Claude Code uses restricted file tools. A blocked repair keeps the evidence for you to inspect.

### Request a PR check in the terminal

Run `./scripts/subfloor cli maintenance list` for the project and item UUIDs. Use the item UUID from the PR row. To start one reviewed assignment, run the following command.

```sh
./scripts/subfloor cli maintenance verify-pr PROJECT_ID ITEM_ID
```

If the reply is lost, retry with `--request-id` and the same UUID printed by the CLI. A regular sync never requests a model.

## Respond to events from GitHub

Keep using **Sync GitHub** if you have no existing webhook receiver. The optional event path connects a trusted receiver to the server's local CLI. Subfloor has no public webhook endpoint. A signed delivery prompts a new read of GitHub. It cannot supply an instruction to an agent or give it credentials.

### Connect an existing receiver

1. Use a GitHub App installation you administer. The receiver needs the original signed JSON bytes and the three [delivery headers](https://docs.github.com/en/webhooks/webhook-events-and-payloads). Keep access to the payload private and follow GitHub's [delivery guidance](https://docs.github.com/en/webhooks/using-webhooks/best-practices-for-using-webhooks).
2. In a private directory outside the repositories, give the service account a regular JSON file containing only the numeric `installation_id` and the existing webhook `secret`. The latter must be 32–256 printable ASCII characters without spaces. Keep it out of commands, logs, project files and chat. The file must have mode `0600`, one link, protected parent directories and at most 4 KiB. Set `SF_GITHUB_EVENTS_CONFIG` to its absolute canonical path in the server's launch environment.
3. As the server owner, choose **Admin → Maintenance**. Set up the repository and a maintenance mode first. Open **GitHub events** for that project. Confirm the installation ID and enter the numeric repository ID. The owner can get that ID with `gh api --hostname github.com repos/OWNER/REPOSITORY --jq .id`. The server compares it with GitHub. One repository can send events to one project at a time.
4. Set **On import**. Leave **Sync only** for tracking without model usage. For automatic work, first choose a shared maintenance model, enable fixes for this project and set the saved check command. Review the scope and choose **Turn on events**. Reopen this section for **Turn off events**.

| On import | What can start a reviewed Build |
| --- | --- |
| Sync only | Nothing. The server updates tracking. |
| Reviewed fixes | An eligible alert with a known fix. PR events update tracking. |
| Verify Dependabot PRs | A [Dependabot PR](#verify-a-dependabot-pr) against your local base. Alert events update tracking. |
| Fixes + PR verification | Either source. One assignment runs at a time per project. |

Existing alert-only settings stay alert-only after an upgrade. To allow both sources, select that choice explicitly.

### Pass one signed delivery to the CLI

Use `./scripts/subfloor cli maintenance import --raw` on the server. Pass a JSON header line on standard input, one LF byte and the unmodified request body, up to 256 KiB. The header uses `delivery` for `X-GitHub-Delivery`, `event` for `X-GitHub-Event` and `signature` for `X-Hub-Signature-256`. Keep the body byte-for-byte identical, including whitespace. Alternatively, omit `--raw` and send one JSON object with the three fields and `body_base64` holding the original bytes in padded Base64. See the [API definition](API.md#maintenance-events).

Subfloor checks [GitHub's delivery signature](https://docs.github.com/en/webhooks/using-webhooks/validating-webhook-deliveries), installation, repository, original item, timestamp and current project settings. Duplicate events cannot authorize more work. For a new or reopened Dependabot alert, a reviewed fix needs the same open alert and update time on GitHub, a known fix and no open bot PR on the same package. A qualifying event must be newer than the project's opt-in and no more than ten minutes old. An opened, reopened or updated PR can start verification only in a scope that includes PRs. A new commit needs its own successful source check. Repeated hints for an already attempted update cannot start another automatic Build, even on a later day.

Event-driven assignments run one at a time per project and three at a time per server, with no daily limit. An event that arrives meanwhile is held for you to prepare. An assignment can include REV, one grouped repair and a further review, plus Live drive when enabled. A manual request is a separate choice. The CLI prints a status only. Check **Last import** for the reason or choose **Open review** for the affected run. Inspect a held result before retrying. Changing the project, model, target, credentials or pairing can require re-enabling events. Turning events off prevents new automatic work and invalidates queued event authority. To stop active work, use the linked chat. You control integration and production.

## Get a private ntfy alert

This optional pilot is for the server owner. A new maintenance fix can send one short alert when it needs integration or when it blocks. Subfloor checks the viewer's access first. The alert opens the run’s private review. Opening a link cannot merge, deploy or start another fix.

1. [Pair the server owner with Tailscale](tailscale.md#pair-the-host-and-use-official-sign-in) and confirm that the phone can open the same server under that login. Review the [ntfy access controls](https://docs.ntfy.sh/config/#access-control) separately. Use a private HTTPS server that denies anonymous access. Limit publishing to a dedicated writer for one topic. Give the owner’s signed-in phone read access to that topic. Subfloor cannot verify those permissions.
2. Keep the ntfy access token on the server in a private, regular file outside all repositories, worktrees, shared directories and synced storage. Use a private parent directory, no symlinks, and mode `0600` owned by the runtime user. An illustrative profile follows. Replace all five values locally. Keep credentials out of chat, URLs, version control and command-line arguments.

```json
{
  "server": "https://notify.example.test",
  "topic": "owner-maintenance",
  "token": "REPLACE_IN_THE_PRIVATE_FILE",
  "host": "build.example.ts.net",
  "owner": "name@example.test"
}
```

3. Use an HTTPS origin for `server` with no path or trailing slash. The topic accepts 1–64 ASCII letters, digits, hyphens and underscores. Use a `tk_` access token of 16–256 characters with the same alphabet. Keep the whole JSON file within 4 KiB, with exactly those five fields and no other links to the file. Match `host` and `owner` to the current Subfloor pairing. Point `SF_NTFY_CONFIG` at the absolute file path in the server environment and restart the host when idle.
4. On the host, open **Admin → Maintenance**. Set the project to **Reviewed fixes** or **Fixes + Live drive** and opt in to ntfy for that project. Only new runs qualify. A mode change turns the option off. While any project has it on, you also hear when DevOps has a question; tapping it opens DevOps. If the pairing or destination changes, check the new details and explicitly turn it off and back on.

The [tap action](https://docs.ntfy.sh/publish/#click-action) reveals your private server hostname and an opaque run ID to the ntfy server and subscribers. The short message also reveals the outcome category. It includes no project name, advisory, diff, account credentials or model text. The link carries no access token. Consider your phone's lock-screen settings too.

**Accepted** records that ntfy acknowledged the request. Phone delivery can still fail. **Unconfirmed** means Subfloor did not verify an acknowledgement. It will not automatically retry. The maintenance record and evidence remain available in the app. Subfloor requests low priority, disables ntfy caching and asks ntfy to skip Firebase. Keep a live subscription open. A sleeping phone can miss the message.

## Keep a finished output

By default, published screenshots and videos last 72 hours. Markdown and standalone decks last seven days. Files of work on a feature follow [their own rule](#evidence-of-a-feature). The report keeps the result after proof expires. A downloaded offline report can preserve the proof it included at download time.

Open **Docs → My outputs**. Review sizes and upcoming expiries, filter the list or open a file from its original conversation. Use **Keep** on a finished image, video, Markdown file or deck you want to retain. The existing private link continues to work for your login while you have project access. Live drive proofs have no Keep. Download any you want. A packed deck includes its embedded files. A separate link in a Markdown document still follows the other file's own deadline.

**Release** returns the file to its original deadline. After that deadline, release immediately removes the stored file, so download first and confirm only when ready. The transcript and report stay intact. Removing a member blocks access while preserving their kept files. Those files still count against the allowance. For a planned handoff, the member should download wanted copies and release unneeded files before leaving.

The server allows 10 GB of published data, with at most 5 GB held by Keep across all projects. The server owner changes both in **Global settings → Server**. The server owner can [check disk usage](admin.md#check-disk-usage). This measures file payloads. PostgreSQL, local checkouts and provider sessions can take additional disk space. Cleanup releases expired bytes for reuse in the database. The size of database files on disk may remain unchanged.

## Evidence of a feature

A sprint, mini-sprint or Build on a feature publishes screenshots, videos and other files that show the feature does what its spec says. They stay while the work goes on. Seven days start when a sprint freezes the spec or the card is shipped or dropped, and then the files are deleted. Reopening the card before that clears the date. A frozen spec from an import, or a document that is no spec, starts nothing. Files of a chat, and of work on no feature, keep the times above.

Three days before, **Check in** lists the feature under **Files to be deleted** and the project gets an amber sign in the drawer. A day before, the sign turns red and the count in the header includes it. **Open** shows the files, their sizes and the date, as the feature and its spec do. Once they have a date, **Move all**, for the server owner, saves them to `~/Subfloor evidence/<project>/<feature>/` on the server, checks each copy and then releases the stored one. Nothing there is overwritten. Only moving saves a file: downloading does not stop the deletion, and there is no Keep. Members download what they want of their own files. Reports and receipts stay and say that a file has gone.

## Benchmarks

Agents save each result they test or measure as one Markdown file with `sc benchmark save search-20000-families.md --feature 62 --spec 45`. The file name is what was measured, the content is whatever the project needs, under headings. The answer names the number it is recorded under, or why it is not recorded. A check or a Live drive is no agent and has no such command. It leaves its results in the copy it runs in, as `benchmarks/feature-62/spec-45/search-20000-families.md`. The folder ignores itself, so Git never holds it. A project with its own `benchmarks` folder gets `.subfloor-benchmarks` instead.

The server reads them there when the check or the drive ends. Each result gets the commit, run and time. The newest result of a name is current. Earlier ones go seven days after the work that made them is done. The current one stays. When the card is dropped, the name falls back to the last result other work set.

Ask an agent "how are we on search": it reads the current results through the project records. There is no screen for them. Results measured before come in from a folder of the same layout, dated by each file's modification time; an older file never replaces a newer result.

```sh
./scripts/subfloor cli benchmarks import PROJECT_ID ~/old-benchmarks
```

## Create a presentation or video

In a local **Build**, try “$make-presentation Give the team three slides showing the fee bug, the verified change and what still needs deploying. Include the approved clip.” For a short recording, ask “$make-video Use the supplied dev capture. Trim it to the failing interaction and the fix. Remove private data. Check playback and link the finished MP4.”

The two skills load on request. Supply the brief, authorized local inputs and an editable source location. A simple presentation can be authored as standalone HTML. More involved work can use your own [ai-plugins checkout](https://github.com/jedbjorn/ai-plugins), with the [presentation](https://github.com/jedbjorn/ai-plugins/tree/main/plugins/arch-linux/presentation-pipeline) or [video](https://github.com/jedbjorn/ai-plugins/tree/main/plugins/arch-linux/video-pipeline) tools and dependencies available to the assignment. Check the actual environment before promising a format. Subfloor ships the instructions and a local packing helper. Installation, branding and authorization for the material remain with you.

```sh
# From the extracted release, inspect an explicitly selected local installation
./sc media check --plugins /path/to/ai-plugins

# Package a trusted, already built audience deck or stage a reviewed final cut
mkdir -p /path/to/new-output
./sc media pack-deck /path/to/deck/dist --output /path/to/new-output/slides.html
./sc media video /path/to/final.mp4 --output /path/to/new-output/demo.mp4
```

These commands create local files. Inside a turn the agent gives each file to the person with `sc output publish FILE` and links its name in the reply. The host saves it to your private run at once and answers with the name it has there, or why it was not taken. An Ask can hand over files as well. There is no limit on their number; the server's total for stored files applies, and Markdown has a 1 MiB limit. Allow room for base64 expansion of embedded media.

The deck packer reads a supported built folder with local assets. For fonts from the tested pipeline, the packer preserves recognized adjacent notices for embedded families in the HTML source. Look for `data-sc-font-notice`. A changed notice needs review. Verify notices for custom fonts and other assets yourself. Use a reviewed audience copy. The separate presenter window and network links are unavailable. Inspect the resulting HTML for confidential material and ensure you can redistribute every included asset. Play the packed deck in the sandboxed viewer, try the slide controls, check embedded clips and inspect legibility. The video helper checks type and size. Play the actual file and check the cut, audio, captions and redactions. Keep editable sources separately. Downloading an HTML file puts it outside the app’s viewer protections.

## Local server CLI

```sh
./scripts/subfloor cli run PROJECT_ID build 'Repair the calculation' --workload quick
./scripts/subfloor cli run PROJECT_ID build 'Repair the calculation' --review --repairs 1
./scripts/subfloor cli run PROJECT_ID build 'Repair the calculation' --live-drive --repairs 1
./scripts/subfloor cli run PROJECT_ID sprint 'Repair the calculation. Acceptance: the running form shows the sum.' --plan --live-drive --repairs 1
./scripts/subfloor cli run PROJECT_ID sprint 'Investigate the format, build the importer and preview its totals.' --plan --max-units 3
./scripts/subfloor cli show PROJECT_ID --conversation CONVERSATION_ID
./scripts/subfloor cli steer RUN_ID 'Also handle refunded line items' --unit 3 --round 1 --id MESSAGE_UUID
./scripts/subfloor cli steer RUN_ID 'Also handle the negative-input case' --round 2 --id MESSAGE_UUID
./scripts/subfloor cli models
./scripts/subfloor cli route RUN_ID --role REV --provider claude --model MODEL_ID
./scripts/subfloor cli route RUN_ID --role DEV --provider codex --model MODEL_ID --effort high --now
./scripts/subfloor cli limit RUN_ID continue --provider codex --model MODEL_ID
./scripts/subfloor cli limit RUN_ID wait
./scripts/subfloor cli patch RUN_ID --round 1 > original.patch
./scripts/subfloor cli patch RUN_ID > final.patch
./scripts/subfloor cli bundle RUN_ID --output reviewed.bundle
./scripts/subfloor cli report RUN_ID --output sprint-report.html
./scripts/subfloor cli timing PROJECT_ID
```

A full sprint needs a Small or Large team (`./scripts/subfloor cli team PROJECT small`). `--plan` includes independent review and planner stages. `--live-drive` includes independent review. Use `--review-provider`, `--review-workload`, `--review-model`, `--review-effort` or the corresponding `--plan-*` options to choose those roles, and the ordinary lead options for DEV. `--feature FEATURE_ID` links a new conversation to its saved scope. `--round` for steering is the intended one-based DEV candidate round (2 is the first repair). It is required for repairs when two are authorized. The web client also binds the stage in its live update request. Review the current stage before sending a CLI update. Save reports to a new file, as the CLI refuses to overwrite an existing file.

For a split build, pass `--unit` with the active unit's original plan number. During repair use the repair round alone. Each unit has its own live input window.

If the reply to a launch is lost, use **Retry original request** in the open browser tab. On the server, `run` and `admin` print a request UUID to standard error before submitting. Repeat the same command with `--request-id UUID` to recover the original assignment. Keep the scope, settings, project and user unchanged. Changing the request ID can start a second paid assignment. A steering update uses its own separate message UUID. See [API](API.md) and [model controls](models.md) for further details.
