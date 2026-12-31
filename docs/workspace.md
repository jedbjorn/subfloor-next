# Work with Subfloor

## Start the server and connect an account

**Joining an existing server?** Open its address and accept your [project invitation](tailscale.md#invite-collaborators). Ask its owner about [your provider account](tailscale.md#connect-a-members-provider-account). You can also [switch servers](tailscale.md#switch-between-shared-servers).

**Starting your own server?** Use a trusted Linux dev machine. The account running Subfloor needs Git, PostgreSQL server tools, curl, Python 3, Bubblewrap with user namespaces and the official CLI for each provider you intend to use. Poppler (`pdftotext`) is optional: research reads PDFs with it. The desktop app needs GTK 3, WebKitGTK 4.1, a session D-Bus and a panel with AppIndicator support. Subfloor allows one install per computer. To replace an existing one, follow the [upgrade and backup steps](https://jedbjorn.github.io/subfloor-next/help/start.html#updating-an-existing-subfloor-next-installation) first.

1. Extract the Linux package to a permanent directory and run `./scripts/subfloor setup` there. Open the address it prints, or **Subfloor Next** from your applications. Local access acts as server owner.
2. On Welcome, **Ask DevOps** opens a chat that can walk you through setup. Choose **Check connections**. [Sign in to Codex or Claude Code](tailscale.md#pair-the-host-and-use-official-sign-in) on the host. Refresh until your chosen provider shows a connection. Claude Code warns when its sign-in ends within seven days. Choose **Sign in** on the host to renew it. Keep passwords, tokens and login codes out of chat.
3. For a first local project, [add the repository](#add-a-project) and ask ADM to prepare its checks. For a shared guest, [enable tagged access](tailscale.md#test-boxes). Subfloor discovers it and handles preparation, waiting and cleanup.

In [Chats](#find-the-right-conversation), the raised card is your selection. A glow behind an agent’s icon shows what it’s doing. A blue ripple means working, steady amber means queued and steady grey means paused. A sign at the right shows what needs you: a violet question mark, a red sign for blocked or failed work, or a green package for a new result.

Leave the server running during unattended work. Closing the desktop window hides it in the tray. The tray icon is the Subfloor mark, two blue tiles over an orange one. An amber dot means **Action needed**. Open the menu for counts or a connection warning. Choose **Check in** for waiting questions across your projects. Choose **Answer in chat** to reply. A waiting lead counts in both **Running** and **Action needed**. Check **Jobs** for failed background commands. Check the host with `./scripts/subfloor status` in the installation directory.

## Try Next on two small projects

Use your install from [Run the app](https://jedbjorn.github.io/subfloor-next/help/start.html#run-the-app). Start with one real change that you know how to verify. Use another project to check what the shared server should remember and what must stay separate. Your files and provider accounts are real. Use a separate clone or pause the old runtime for this project. A task can spend provider usage.

1. For the first project, start on Local and ask [ADM](admin.md#give-adm-a-setup-goal) to find and prove a check on the current commit. Set [Quality](delivery.md#delivery-defaults) for quick and medium work. Ask DEV for a small fix. Check the actual result, open the proof and send a follow-up.
2. On the other project, choose the actual dev environment. If it needs a machine, start with [DevOps](admin.md#give-devops-a-server-goal). Ask ADM to verify the target and required [add-ons](admin.md#test-a-shared-setup). Confirm a passing project check before relying on the machine.
3. Switch projects while DEV works. Check that project decisions, target and presets stay with their project. On a server you’ve already connected to your phone, open **Check in** there. On a server reachable only on this machine, use another browser tab. Try steering a running assignment or answering a question. Your MD Converter style should follow you.
4. For a larger test, use a Small team and [launch one ready feature from chat](delivery.md#start-a-sprint-from-chat). Compare the plan, review judgment, any repairs, proof, final documentation and remaining integration steps with what you expect from original Subfloor.

If a task feels harder than it did before, keep the prompt, the result you expected and the actual receipt. A screenshot or a short example helps. Keep credentials and raw logs private.

## Switch an existing project

**From original Subfloor.** Keep the original install and its private backup. Settle the open work you want to keep. Preserve uncommitted changes, outstanding branches and worktrees. Pause work in the old runtime for this project. Make a clean Next project for the same committed repository. [Preview and transfer selected knowledge](admin.md#transfer-v1-project-knowledge) before starting work chats, jobs or sharing; the ADM chat can help. Review the counts and sample a decision, spec and parent feature. Undo is available only while the project remains pristine.

Set the dev target, account and presets in Next. Recreate any local workflows you still need, including trusted runner setup and useful project skills. Old sessions, background jobs and hooks need separate attention. Only one runtime should direct an active checkout. Move the next project when the checks and review process are satisfactory.

To return to v1, let active Next work finish or stop it deliberately. Preserve candidate changes, proof and any new decisions you need. Check the repository and worktrees before restarting the original runtime. New work in Next does not sync back automatically.

**From an earlier Next release.** Save any decisions you need before upgrading from a version before alpha.30. The first upgrade clears them across all projects. As server owner, run `./scripts/subfloor update` in the install or choose **Global settings → Server → Update**. For a release without the update command, save drafts and let work finish, then run `./scripts/subfloor install` from the new directory. Install closes the tray and stops its idle local host and managed database. If it reports active work, wait and retry. Back up the stopped state before opening the app. Follow the [backup and rollback steps](https://jedbjorn.github.io/subfloor-next/help/start.html#updating-an-existing-subfloor-next-installation). Never point an old binary at a migrated database.

## Switch projects

Point at the rail on the left below the header, then click a project. The list slides out and slides back shortly after you move away. Your cursor stays in the message box while the list opens. You can also tap the **Subfloor logo** at the top left or focus it and press Enter. Press Escape or click away to close the list.

Search by project name, checkout path, **Personal** or **Shared**. In the same window, returning to a project brings back its last page and selected chat or draft. Save anything important before reloading or quitting.

Projects are listed by when you last used them on this device. **Star** one to keep it on top. Stars stay in this browser or app.

The signs beneath the project name summarize your own work. A number means two or more items of that kind. Point at a sign, focus it with Tab or tap it to see the details. For more than 100 items, use **Next** and **Previous** to see them all. This leaves the project, star and new results alone.

| Indicator | What it means |
| --- | --- |
| Amber question | An agent needs your answer or another action. Open [Check in](delivery.md#check-in-across-projects) to find a question. |
| Red alert | Recent work failed or stopped. Check **Jobs** for failed commands and **Review** for integration checks. |
| Green package | A saved spec, delivered file or finished work result awaits you in chat. |
| Purple pause | Work is paused. |
| Blue activity | Work is running. Look for its agent and stage in the details. |
| Clock | A turn is queued. |
| File, key and access reminders | Check [files about to expire](delivery.md#evidence-of-a-feature), **Settings → Tokens** or **Settings → GitHub**. Red needs attention now. |

A failed check drops off when its next round starts. In an Ask, starting a job with the same label in the same chat clears the previous failure, even on a later turn. A different label or chat leaves it alone.

Verification clears the work’s notices, including files from earlier attempts. Each sprint unit clears as soon as it passes. A saved spec and files from its saving turn clear when the work that builds it passes, not when one unit passes. A whole-feature sprint covers the specs in its launch scope.

To build just one spec, start the scope with `Build Spec #12`, using its number. A launch proposal can also name the spec or come directly from the turn that saved it. A mini-sprint or quick fix on the same feature alone doesn’t clear the notice. Later revisions stay visible. Clearing a notice this way doesn’t mark the result as read, close the chat or delete files. You can still find the results in chat and Review.

Bringing a result into view in the foreground chat still clears just that notice. For example, seeing one of two files from an Ask leaves the other waiting. A plain reply, a file you uploaded and a successful background command alone never count. The dot on the logo continues to summarize recent activity and reminders across the server.

Open the **Status** gauge for the current project's repository. **Repository** opens the linked remote. For a local checkout without a supported web address, choose **Copy path** to copy its path on the server.

Choose **Global settings** in the drawer to change your theme, Markdown defaults, [defaults for every project](#set-defaults-for-every-project) or connections across projects on this server. It also shows [chat history](models.md#history-and-provider-changes) for the selected chat. Use the project's **Settings** tab for model presets, members and skills.

**Global settings → Dependabot** lets a project admin [review and manage dependency maintenance](delivery.md#maintain-dependencies-across-projects) across projects. **Global settings → VM pool** shows [shared test boxes](admin.md#share-a-machine-across-projects) and each project's dev target. Only the server owner can change a shared machine. These changes can affect other people. Appearance and chat history are personal.

## Set defaults for every project

**Global settings → Defaults** sets how work runs once, for all projects, and needs no open project. Change only the projects that differ. Each value is looked up by itself:

1. the project's own setting, which **Use global default** clears;
2. the global default, which **Use suggested** clears;
3. what Subfloor suggests with this release.

The screens say which applies: **Project**, **Global** or **Suggested**. A change to a global value reaches every project without its own at once. Work already running keeps what it started with.

| Setting | Whose global value | What a project changes |
| --- | --- | --- |
| [Model presets](models.md#choose-a-lead) | Yours | One role and workload, under **Settings → Model presets** |
| [Delivery and sprint defaults](delivery.md#delivery-defaults) | Yours | One workload, the sprint, or the review rounds |
| [Draft PR before review](delivery.md#ci-and-review-at-the-same-time) | The server's, set by its owner | **Settings → GitHub** |
| Team for new projects | The server's, set by its owner | The new project form. Existing projects never change |
| [Commands](models.md#command-access) | The server's, set by its owner | **Settings → General** |

## Pick up where you left off

Start a new chat whenever you like and write **continue**. Your preceding chat with the same numbered agent leaves a short note of what was in hand, by record number. The new chat reads it with each record's current title and state, the work under way, what just finished, the questions still open for you and the flags that wait for you or are urgent. It opens the records your message needs.

The note is only a pointer. What is worth keeping belongs in the project's records. A chat still at work leaves its note when it is done, and the new chat gets it then. Without a note, such as at your provider's limit, a new chat starts with the project's facts alone. Only you and that agent get the note. For example, opening a new chat with PLN 2 never asks PLN 1 for a note. Selecting an agent or browsing an old chat uses no model turn.

## Find the right conversation

In **Chats**, select a numbered agent under **Planners**, **Developers** or **Reviewers**. The raised card shows your selection. Each heading shows free seats out of the team’s open seats. On a phone, the chat header shows the selected agent’s number, availability and queue. Tap the work title beneath it to open that agent’s other active chat. A card shows the agent’s icon and name. To read its state and the work’s title, point at the card for two seconds, move to it with the keyboard or tap it. **Working** names the current assignment. **Queued** counts your messages waiting to run. A shared seat in use by someone else shows **Busy** without their chat details. Its history includes closed chats, most recent first. Search and the count apply to that agent. On a phone, use **Back to chats**, pick an agent and open a conversation.

Selected or not, the glow behind each agent’s icon shows what it’s doing. A blue ripple means working, sprint stages included. A seafoam ripple means a teammate is using the shared seat. Steady amber means your turns are queued and steady grey means paused. A grey ripple means the seat is draining. An available agent has no glow. A pause shows first, and working shows before queued.

The sign at the right shows what needs you across your chats with that agent. A violet question mark is a request, a red stop sign is blocked work or a merge held back on GitHub, a red cross is a failure and a green package is a [new result](#switch-projects). One sign shows at a time, in that order. Answer a question and the next sign takes its place. A blocked sign stays until its chat continues, even after you read or close it. A failure sign goes when you dismiss the issue in **Check in** or after a day. Look in the chat list for the individual requests, results and stages.

**Current** marks the conversation you return to for that agent. It’s personal to you in this project. The highlighted row shows which transcript is open in this window. Enter an older chat or follow its result link to move **Current**. A search, preview, unsent draft or background reply leaves the marker in place.

Choose **New chat** and [a preset or a model](models.md#choose-a-lead) to start with the selected agent. A new chat knows [where the preceding one stopped](#pick-up-where-you-left-off). Drafts and unsent files stay with their chat or new-chat draft in this window. Returning to a closed transcript lets you write immediately. Sending a compatible follow-up resumes that chat's own session.

Each numbered agent handles one turn at a time. If PLN 2 is busy, your next message in another PLN 2 chat waits for PLN 2. A different agent can keep working. The steps of a sprint, mini-sprint or quick fix do not wait like that: when their agent is busy, any free agent of the same role takes the step, and the chat stays with its own agent. Each DEV chat has its own worktree. Older chats without a recorded number are under **Unnumbered**. **Draining** and **Former** agents keep their history. Choose an available agent for new work.

Use **Jobs** beside the title for background work. Open the **Status** gauge for your connection and model usage. **Codex** and **Claude Code** there link to each provider’s own usage page. The server keeps working if you close the app. **Check in** shows active work and questions across your projects. Choose [Answer in chat](delivery.md#answer-questions) for an agent's questions or **Reply in chat** if reviewed work stopped. To dismiss a recent issue, check its box or open it.

| What you need | Where to start |
| --- | --- |
| An explanation or investigation | **Ask** in the relevant role |
| A small change | DEV, then [your usual delivery preset](delivery.md#delivery-defaults) |
| A planned feature | Discuss it with PLN in a team, then [launch the sprint](delivery.md#start-a-sprint-from-chat) |
| A second opinion | REV in a team, or [review a spec](delivery.md#review-a-spec-or-recover-an-edit) |
| A working dev target | [ADM](admin.md#give-adm-a-setup-goal) as a project admin |
| A shared machine | [DevOps](admin.md#give-devops-a-server-goal) as the server owner, or your project's machines as [its admin](admin.md#devops-for-project-admins) |

Use the button by the message box for a [one-off change](models.md#choose-a-lead). **Settings → Model presets** is where you set a lasting preference for a project, and **Global settings → Defaults** for all of them. These choices belong to your account.

## Add files to a chat

Drop files on the message box, choose them with the paperclip, paste a screenshot, or type a path. A path means the computer the server and its agents run on, not the one with your browser. It reaches the project and what your agents can read there, never a sign-in, a key store or the server's own data.

- Pictures go to the model and open large in the chat. If the model cannot see, another of your connected models describes them and the chat says which.
- Agents read text, Markdown, code, data, logs and the text of a PDF. Anything else is passed on unread and says so.
- A file can be up to 25 MB. A larger one stays in the box with the reason until you remove it. The rest is sent.

A [live update](start.md#steer-while-work-is-running) can contain files alone. Check its receipt before sending them again. Only files from accepted updates carry over to later turns while the chat stays open.

Only you can open the files you send. **Keep a copy of anything you need later.** A chat closes automatically once its work and outstanding actions are clear. A plain reply can close it right away. Questions, unseen results, paused work, queued subagents, jobs and pending follow-ups keep it open. You can also choose **Close chat** when no work needs the files.

The server removes temporary working copies, including extracted PDF text, when a turn ends, fails or stops. If the server exits unexpectedly, it clears those copies at startup before work resumes.

Closing normally deletes sent attachments and their previews, except for redlines attached to a spec. At a [usage-limit fallback offer](models.md#usage-reserve), **Close** and **Close chat** pause the turn and keep the files instead. The original messages keep each filename marked **Deleted**. Old download links stop working. A closed chat can still be **Current**. Select it in history and write your next message to continue. Closing leaves your draft, compatible session and [worktree retention](delivery.md#worktrees-go-by-themselves) unchanged.

Unsent uploads expire after seven days. Generated outputs keep their [own expiry](delivery.md#keep-a-finished-output). Existing inactive chats keep their files on upgrade until you use or close the chat.

### Mark up a picture

On a computer, open a picture the agent made. Draw on it and add numbered comments. Choose **Add to chat**, review the draft, then send it. The agent gets a marked-up copy.

To keep the redline with the work, open the sent picture while the chat is still open. Choose **Attach to spec** and select a current spec on an open feature. Your agent can use it in later turns on that feature. It survives chat closure. Freezing, retiring or deleting the spec or shipping or retiring the feature removes it. Keep your own copy if you need it later.

## Find an item by number and name

Open **Roadmap** and search for the full number, such as **#2**, or a name. If titles match, compare the numbers. A number stays with the record when its name or stream changes. A revision identifies one save. **Spec #1 · Team filter defaults · revision 2** links to **Feature #2 · Filters / client & region (EU)**.

An agent can link a saved document or feature in a Markdown reply. Links copied from the address bar can include a chat, draft or stream selection. Opening a supported record link from the reply takes you to the item without carrying that context. Links to files in the reply use the private output viewer.

Each project numbers its own features, documents, flags, streams and decisions. Specs and docs share one sequence. Keep the project and record type in mind when sharing a number. During [v1 transfer](admin.md#transfer-v1-project-knowledge), use the Next number from the receipt after import.

Builds and sprints share a private sequence within your project. A job continuation keeps the original assignment number. For a common reference with another member, use the shared feature or spec. Agents receive the number and display name together. If an earlier record lacks its original name, check its history before relying on a newer one.

## Add a project

The server owner can add a project. Choose **Existing repo** and enter its path on the server. For **New project**, give an unused absolute path under an existing folder on the server. Subfloor creates the folder and initializes Git with an empty commit. Each new working conversation starts from committed code. Commit any local edits you want DEV to see.

Coming from original Subfloor? [Transfer your selected project knowledge](admin.md#transfer-v1-project-knowledge) before starting a conversation.

**Solo** includes one PLN, one DEV and one REV chat seat, ADM, direct work, mini-sprints and independent review. Each role has its own turn, so a question to PLN need not wait for DEV. A team adds more seats and full sprints, even for one person: **Small team** has 1 PLN, 2 DEV and 1 REV, **Large team** 2 PLN, 4 DEV and 3 REV. Each numbered seat, such as DEV 2, labels its chats. As a project admin, choose **Settings → General → Project mode**, then **Save changes**. Grow or shrink by switching mode. A new project starts with the [team set for new projects](#set-defaults-for-every-project). A smaller team lets running work finish before a seat closes, and chats stay. On desktop, select the mode at the bottom of the agent list to open project settings.

**Settings → General → Commands** chooses **Approve for me** or **Full access** for the project, or follows the [global default](#set-defaults-for-every-project). See [command access](models.md#command-access).

Choose **Local** to check work on the server, or use an assigned dev machine. A known verification command is helpful. You can also ask [ADM to find and test it](admin.md#give-adm-a-setup-goal) after adding the project.

## Share a project

A project is personal until you add another member. A project admin can invite a specific account in **Settings → Members**. The invited person joins through **Project invitations**. Follow the [connection steps](tailscale.md#2-connect-people-to-the-server) if they cannot reach the server.

Members share project knowledge and can run work with their own account. Chat history, personal preferences, model choices and personal output links stay private. A project admin manages membership, decisions, skills and assigned dev targets. The server owner manages the machines used across projects. Repository permissions still determine who can merge releases.

### What teammates see

- **Who decided.** Each decision names the person and the date, and the admin who accepted it when that was someone else. Decisions from a v1 import say **From v1**.
- **Who changed a record last.** Features, specs, docs and flags show the person and the time, streams who added them, and a document's **History** names each revision. A change an agent made in someone's chat is theirs, such as **ana@example.com via PLN**. Records last changed before this was kept name nobody.
- **What is in progress.** **Roadmap** lists teammates' open Builds, mini-sprints and sprints: the person, the linked feature, the stage and when it started. The feature shows them too. Work without a feature says only its kind.

Agents read the same: who decided and when on every turn, who changed a record when they look it up, and teammates' open work when PLN or ADM starts to plan.

Nobody sees a teammate's prompts, answers, chat titles or progress messages, and neither do their agents. A project with one member shows no names. Someone removed from the project sees none of this any more, and what they recorded keeps their name.

## Project rules

A few things must hold every time, whatever the task: "Keep mail of tracked contacts only." Admins write them at the top of **Decisions**, one rule per entry, in plain words. Everyone in the project sees them, with who saved each and when.

PLN, DEV and REV have the full text of all of them in every turn, in each step of a sprint too. A change reaches running chats with their next message. A rule comes before a decision, a spec and a request. When they conflict, the agent keeps to the rule and says so. Subfloor checks nothing against them by itself: PLN says in a spec how it stays true to them, DEV builds to them or stops, and REV reads the change with them in mind. You can also hold one with a test in your own CI.

An agent can propose a rule. It counts once an admin saves it. A new rule says nothing about code that is already there, so after saving you can have REV check it once.

## Decisions and documents

Tell the agent what you’ve settled in chat. With Jev enabled, the agent looks for choices that would change how someone works a month from now. A new approach, requirement, prohibition, constraint or strong preference can qualify. Tasks, tentative ideas, bugs and one-off instructions stay out. Keep implementation details and acceptance checks in the spec.

| What you say | Where it applies |
|---|---|
| “All exports must work offline.” | The project |
| “For the invoice export, always round only the final total.” | That feature |
| “I prefer short answers unless I ask for details.” | Your login across projects on this server |
| “Give me a short answer this time.” | This reply only |

The server owner can enable **Global settings → Server → Decisions → Use Jev for decisions and preferences** and add a global TypeSafe key in the [Vault](#token-vault). TypeSafe receives the proposed statement, your words and nearby chat context, its scope including the feature name when relevant, current items and recent feedback in that scope. Subfloor checks the source against your messages and screens for secrets before sending. Model calls can incur charges. If scoring is off or unavailable, chat continues without saving the new item.

### Review and combine decisions

- **Shared decisions** need a project admin’s approval. A member sees **Decision submitted**. An admin can **Approve**, **Reject** or **Defer** a proposal in their own chat. **Defer** leaves it under **Decisions → Proposed** with other members’ proposals. You can keep working either way. Approval puts the decision into effect and the chat shows **Decision logged**.
- **Private preferences** take effect automatically. Chat shows **Preference logged**. Open **Decisions → My preferences** to see yours. Your preferences leave project rules and settings unchanged.
- **Feedback is optional.** On **Decisions**, admins can mark an active shared decision **Useful** or **Reject** it. You can do the same for your own preferences. Rejecting a current item retires it immediately. Jev uses recent feedback to judge future submissions. To change the wording, tell the agent what changed in chat.

The same setting lets Jev question new additions from the first review. TypeSafe receives DEV’s reasons, paths and first comments from similar files, and project and feature decisions with your available source messages. For additions Jev questions, it also receives REV’s case and replies once. REV decides. The host discards the candidate list.

From review round 3, Jev can also advise REV on timing. TypeSafe receives the findings, requirements, spec, project and feature decisions, your own available source messages and earlier accepted steers in this project, check and Live drive results, DEV’s report and review history. It also learns which files a finding names outside the change. The host checks for secrets first. Only REV decides what to fix.

Jev checks each submission against the current items in its scope. It skips choices that add nothing or have low scores for lasting impact or accuracy. At 60% confidence or higher that a new choice changes an earlier one, the research model writes a single updated statement in one pass. It receives the affected statements and, where available, your own source messages with one message on either side. Other members’ private chats stay private.

For example, “Archive finished chats” followed by “Keep unread results visible” could become “Archive finished chats only after all results have been read.” The originals stay current until the replacement takes effect. If the rewrite fails, they stay in place. A **Later** decision guides planning for future work.

Each statement is at most 280 characters. Chat memory keeps up to 20 current decisions per project, 20 per feature and 20 private preferences per login. At capacity, a new independent item must outrank the lowest-impact item to displace it.

### Share a document

Use **Save to Docs** to share a selected answer or Markdown output. Read the text first. The resulting document is visible to the project. Keep credentials and personal information out of project knowledge. Attach a spec to a roadmap feature when it should govern delivery. You can [review a spec](delivery.md#review-a-spec-or-recover-an-edit) before committing to the work.

## What agents read and change

Every project role looks up the project's records itself when it needs them: streams, the roadmap, specs and docs including frozen and retired ones, decisions with their status, flags and concluded sprint reports. A proposed decision reads as a proposal, never as a rule. They read who decided or changed a record, and never another member's chat. Other projects stay out of reach.

In an Ask, Build or Sprint the agent can update project records with your permissions. It can open and update [flags](#flags), move the card it is working on, add a card, save a document you requested and capture [decisions and preferences](#decisions-and-documents). Changes appear under the turn. No agent can approve a shared decision. In an Ask, changes beyond flags and memory require your request. Frozen specs stay read-only. In a reviewed Build or Team sprint, agents only read records and the host records findings.

### Flags

A flag is a problem that outlives the task that met it. Its title says in plain words what goes wrong. It belongs to a stream, through its feature or on its own, and says who is next: you, an agent, or something outside the project. The **Flags** page opens on **For you**. Flags from before sit under **For agents**, those without a stream under **Unassigned**, and PLN files them as it meets them.

- When PLN plans in a stream, it gets the open flags there and takes in what fits. DEV gets the flags of the feature it builds in. Each checks first that the flag is still true.
- DEV, REV and ADM report a flag as fixed or as a duplicate, with the proof. PLN closes it, and at the end of a sprint settles what the review raised and what is left in the stream. You can close or reopen any flag yourself.
- Tell PLN “clear the flags in Billing” to have it close what is no longer true and propose mini-sprints for the rest.

### Audits and the flag sweep

Three skills run only when you ask for them, never as part of a sprint. Name one in a chat with its role.

| Role | Skill | What you get |
| --- | --- | --- |
| REV | `$data-leak-audit` | Attacks a throwaway copy with made-up data, first as a stranger, then as an ordinary user, and tries to break the [project rules](#project-rules). With an Ollama Cloud, DeepSeek or OpenRouter key in the Vault, up to three open-weight models attack: Kimi, DeepSeek and GLM. Otherwise REV does it with its own model and says so. |
| REV | `$ram-audit` | Repeats the same work on a throwaway copy until the memory settles or keeps growing, and names the place in the code. |
| ADM | `$flag-sweep` | Gathers the open data leak and memory flags of all streams and hands them to PLN for one spec. |

An audit fixes nothing. It ends in a short report and a flag for each proven finding.

## Ask an agent to use the docs

Tell the role what you want to get done. For example, ask ADM “How do I set up Live drive for this project?” As a project admin, tell ADM what to configure and it does it. DevOps handles shared machines. A role can look up a procedure even when another person has to perform it.

For a specific lookup, put `$subfloor-docs` and a topic or section on a line of their own. You can add the goal on the next line.

```text
$subfloor-docs admin#live-drive
Check what this project still needs before I can drive the checkout flow.
```

All roles have access to the six product manuals shipped with their server build. A matching request supplies the relevant excerpt for that turn. The manual lookup itself uses no network access. Links to the product manual open the corresponding section of the public Subfloor Next documentation. This works from a shared server as well as a local installation, without a GitHub account. The app supplies only the manual destination, without project records or account information. Project **Docs** holds your own specs and records separately. Looking up instructions grants no new access.

In new Codex sessions, in Claude Code and in OpenCode, the lead can also ask for a section during the turn. Each excerpt has at most 4 KiB, and it can read as many as it needs. OpenCode reaches the lookup and research through the key proxy below, with a separate token that works only for that run's tools. With an older Codex chat, put the lookup in your message. **Continue** can reuse a previous section the server selected for your request. For a different procedure, name the new topic.

From the Linux installation directory you can read the manual without signing in, starting the server, accessing the internet or spending model usage.

```sh
./scripts/subfloor cli docs
./scripts/subfloor cli docs "subagents"
./scripts/subfloor cli docs admin#live-drive
./scripts/subfloor cli docs --list
```

## Skills

Agents see the skills for their own role and load one when the task calls for it. Type `$skill-name` in a request to apply an available procedure yourself. For example, include `$make-presentation` in a Build and describe the audience and result. Open **Settings → Skills** to read the instructions. The completed turn lists which skills were included.

Project admins can create a skill for everyone or selected members, and choose which roles it is for. Other roles are not offered it; naming it with `$` still works. Choose **Manual** to invoke it by name, or choose **Ask**, **Build**, **Sprint** or **Every prompt** for an automatic trigger. Reserve automatic use for short instructions that matter on every matching turn. Skills up to 8 KiB, 32 KiB together, go to the agent whole. Of longer or further ones it gets the name and description, and opens what it needs.

Built-in skills are read-only. Add a project procedure under its own name to cover local practice. Disable it when it stops being useful. A skill supplies instructions. The role and current permissions still determine what the host can do.

## Notifications

The dot on the Subfloor logo is always there. Its colour is the most urgent thing inside the drawer: **red** needs attention now or something is broken, **amber** needs attention soon or is waiting on you, **blue** means work is running, **green** means work finished since it was last reported, and grey means nothing to report. Hover the logo, or use a screen reader, to hear the meaning.

Inside the drawer each project shows its own [activity and reminders](#switch-projects), and **Global settings** shows an amber or red triangle when a server setting needs you. The same triangle marks the section that holds the problem, such as **Connections**, **Vault** or **Research**, and the row there explains what to do. Notifications cover:

- **Claude Code sign-in**: amber in the last 7 days before it ends, red in the last day, after it ends or when the owner is signed out. Sign in again from **Connections**.
- **Codex signed out**: amber for the server owner.
- **GitHub signed out**: red for the server owner. A CLI that is not installed is not a notification.
- **Vault tokens**: amber when your reminder to rotate has come and in the 14 days before an expiry date, red in the last day, after it, when a check rejects the token, or while the vault is locked. Project tokens mark that project and its **Settings → Tokens** section.
- **Research**: amber when the chosen web client cannot be used: its key is missing, rejected, or the vault is locked.
- **Files to be deleted**: amber three days and red one day before a feature's [evidence](delivery.md#evidence-of-a-feature) goes. It marks the project, not Global settings, and **Check in** lists it.
- **Exposed secrets**: red for each secret seen in an agent's context until it is handled; the count in the header opens **Check in**. See [Exposure notices](#token-vault).

Members see only their own Claude Code sign-in ending and their own vault keys, never the owner's. Sign-in status is checked again at most every five minutes, or whenever you open **Connections**.

## Token vault

The server owner keeps provider keys and other secrets in one place: **Global settings → Vault** for keys every project shares, and **Settings → Tokens** in a project for that project only. A project entry replaces the global entry of the same kind. Members have the same two sections for [their own keys](#members-keys).

- **Add token** stores a value. AI provider keys (OpenAI, Anthropic, DeepSeek, Ollama Cloud, OpenAI-compatible), [research](#research-web) search keys (Brave Search, Tavily; global only), the TypeSafe key for [decisions](#decisions-and-documents) (global only) and a project's GitHub token are *integrated*: write-only, shown only by their last four characters. Cloudflare and **Other** values are *stash*: you can **Reveal** or **Copy** them on the server itself. A revealed value hides again after 30 seconds.
- **Rotate** is the one place to change a value. Paste the new one; for an integrated key the app reminds you to delete the old key at the provider. An expiry date shows a warning in the last 14 days.
- **Get a key** opens the provider's own page for keys in a new tab, where you make, replace and delete them: [OpenAI](https://platform.openai.com/api-keys), [Anthropic](https://platform.claude.com/keys/api-keys), [DeepSeek](https://platform.deepseek.com/api_keys), [Ollama Cloud](https://ollama.com/settings/keys), [GitHub](https://github.com/settings/personal-access-tokens/new?actions=read&contents=write&pull_requests=write&statuses=read&vulnerability_alerts=read&workflows=write), [Brave Search](https://api-dashboard.search.brave.com/app/keys), [Tavily](https://app.tavily.com/home), [TypeSafe](https://console.typesafe.ai/keys) and [Cloudflare](https://dash.cloudflare.com/?to=/:account/settings/profile/api-tokens). The link is beside the value when you add or rotate a key, on an [exposure notice](#token-vault) and wherever else the app asks for one. An OpenAI-compatible endpoint has none. GitHub's fine-grained tokens [cannot read check runs](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens#fine-grained-personal-access-tokens-limitations), so with **CI** on, leave the project without a token (the server's `gh` sign-in is used) or use a classic one.
- **Test** asks the provider whether a stored key still works, with one small read-only request from the server: the model list for AI providers and TypeSafe, your user for GitHub, token verification for Cloudflare, account usage for Tavily, and one single-result search for Brave (Brave counts it). The row then shows **Key works**, **Rejected by provider** or **Could not reach provider** with the time of the check. Only that outcome is kept; nothing the provider says is shown or stored. Rotating a key clears the result. **Other** values have no test.
- From a terminal: `./scripts/subfloor cli vault add "Deploy token" --kind custom` asks for the value with typing hidden, or reads it from a pipe such as `pass show deploy-token | ./scripts/subfloor cli vault add "Deploy token" --kind custom`. Then use `sf vault list`, `sf vault rotate NAME`, `sf vault test NAME`, `sf vault reveal NAME` and `sf vault rm NAME`. Values are read from standard input only, never from arguments, so they stay out of your shell history.
- Over Tailscale the owner can add, rotate, test and edit tokens. Reveal, delete, base URL changes and key reset work only on the server's own loopback address.

### How keys are handled

- **Stored:** sealed in the database under a key file kept outside it. Names, notes and the last four characters are the only readable parts.
- **Used:** by the server only, at the moment of the request, for the runs of the person who added the key. Agents are given a throwaway token or nothing, never the key, and never enter or rotate one for you. What this cannot stop is under [Members' keys](#members-keys) and **Redaction** below.
- **Rotated:** by you, in one place. The next request uses the new value; the old one stays hidden from agents' text for seven more days. After an [exposure notice](#token-vault), rotate first and look into it afterwards.
- **Reminded:** **Remind me to rotate it** counts 7, 30, 90, 180 or 365 days from each rotation, then shows **Time to rotate** and an amber mark. It is off unless you choose it, and the key keeps working. `sf vault rotate NAME --remind 90` sets it too.
- **Retired:** delete the key at the provider first, then here. A deleted entry leaves nothing to restore.

### Members' keys

Every project member can keep their own AI provider keys (for [OpenCode](models.md#configure-opencode)) and search keys (for [research](#research-web)) in the same screens, over their normal Tailscale access: add, **Test**, **Rotate** and **Delete**. GitHub tokens, the TypeSafe key and stash values stay the server owner's.

- An entry belongs to the person who added it. Nobody else lists, uses, tests, rotates or deletes it, including project admins and the server owner, and no one can show its value again.
- A run uses the entries of the person whose chat it is: their project key, else their global key. Without one it stops with a message that says what to add. It never uses someone else's.
- An OpenAI-compatible base URL must be a public HTTPS address. To change it, delete the entry and add it again with its key.
- Removing a member from a project ends their run tokens there at once, and their runs and research with them. Their entries stay sealed and unusable, like their chats and CLI sign-ins, and work again if they rejoin. Delete your keys before you leave if you want them gone.
- Redaction and the GitHub secret check (which also replaces [private details](delivery.md#private-details) for public repositories) cover everyone's values in every run and push. Only the key's owner is told its name.

The keys rest on the server under its key file. As with everything there, whoever runs the server's account can reach them, so use a server you trust.

Values are sealed with a key file, `vault.key` in the state directory (or `SF_VAULT_KEY_FILE`). **Back up `vault.key` separately from the database.** A database dump alone cannot open any value, but a backup holding both the key and the database can. Each value is also bound to its owner, project, provider id and base URL, so a database edit cannot move a key to another person, project or endpoint. When the vault is locked, the Vault page and `sf vault list` say why:

- **vault.key is missing:** restore the file and restart, or choose **Reset vault key** and paste each value again with Rotate.
- **vault.key is not private:** the file is fine but its permissions, owner or links are not. Run `chmod 600` on it and restart. Reset is not offered for this case.
- **vault.key does not match this database:** restore the matching key file and restart, or reset.

A reset never deletes the old key file: it is kept beside the new one as `vault.key.<time>.old`, so you can still restore it. Names and notes survive a reset.

The vault protects values in database dumps and keeps them out of the API, logs and the CLI except when revealed. It does not protect against another program running as the same user on the server, which can read the key file. Copy on a stash value clears the clipboard after 30 seconds if it still holds that value, where the browser allows it.

A project's **GitHub** token is used for everything the server does on GitHub for that project: pushes, pull requests and merges, [releases](delivery.md#make-a-release) with their tags, checks and Dependabot alerts. A fine-grained token needs these repository permissions, which **Get a key** fills in: **Contents**, **Pull requests** and **Workflows** to write, **Actions**, **Commit statuses** and **Dependabot alerts** to read. The server hands it to one short `gh` command or the push at a time, and never to an agent or another project. Without a GitHub token, or while the vault is locked, the server owner's `gh` login is used. The AI provider keys serve [OpenCode](models.md#configure-opencode) through the key proxy below, each for its owner's runs only.

**Redaction.** Every current vault value, and a rotated value for seven days after its replacement, is replaced with `[redacted secret]` wherever an agent's text is saved or shown: live progress, final answers, questions, check and Live drive logs, background job output and run errors. A new or rotated value counts from the moment it is saved. A diff or Markdown or HTML output that contains a vault value is refused instead, with "A vault value appears in the candidate. Rotate it.", because rewriting would corrupt the file. Redaction finds exact matches only. A value that is base64-encoded, reversed, split across lines, shortened or changed in any way passes, and so does a value shorter than 8 characters. Images, videos and Live drive screenshots are not scanned, and neither are notes or planning records written through `sf`. A project record an agent writes with its records tool is refused if it contains a vault value, and what it reads back is redacted. Treat redaction as a safety net, not a boundary, and rotate a value you think an agent saw.

**Exposure notices.** When a secret reaches an agent, the app tells you so you can rotate it; you do not depend on the agent mentioning it. Nothing is stopped, paused or changed: the turn finishes exactly as it would have, and redaction removes what it always removed. Two kinds of notice appear in **Check in** under **Exposed secrets**, on the red count in the header and as a small mark on the turn where it happened:

- **Key exposed to an agent. Rotate NAME.** A vault value appeared in a file an agent read, the output of a command it ran, its own words or a message you sent. **Rotate** opens that entry's Rotate. The notice closes by itself once the entry is rotated, or with **Mark handled**. Only the entry's owner sees these, since only they can rotate it.
- **Possible GitHub token seen in chat X (command output, …).** Text shaped like a known token (AWS, GitHub, `sk-` keys, Slack, Google, JSON web tokens, private keys, `password=` values) that is not in the vault. In files and command output only a key in its issuer's exact format counts, so example passwords in code stay quiet. Information only: **Mark handled** closes it. A project admin sees the project's notices; a member sees those from their own chats. Notices from DevOps chats and from server text that belongs to no project go to the owner and also show in DevOps.

The same secret seen again in a project adds to one notice with a count, first and last seen, and the last ten places; seen again after **Mark handled**, it opens again. The app never stores the value: only a 12-character fingerprint made with a salt kept in `exposure.salt` in the state directory, the kind or vault entry, and where it appeared (a path or the first words of a command, with secrets removed). Matching runs on the server, with no model and nothing sent anywhere. The same limits as redaction apply, and when the server is very busy some text may go unscanned; the turn is then marked **Partly unscanned**.

### Key proxy

OpenCode never holds a real AI provider key. Each run gets a throwaway run token instead, and a key proxy inside Subfloor swaps it for the current vault key on the way to the provider.

- It listens only on a private socket in the state directory (`vault-proxy.sock`, owner-only), not on a network port.
- A small forwarder (Subfloor's own program) starts OpenCode, listens on a free loopback port for that run alone and passes bytes to that socket. The rest of the run has the computer's network, as on the other harnesses.
- A run token works for one run, one provider and the keys of the person whose run it is (their project entry, else their global one). It stops working when the run ends or its time runs out, and any answer still streaming is cut off.
- The key is looked up for every request, so a rotated key applies to the next request without restarting anything.
- Only the one request path OpenCode uses for each provider is forwarded, to the provider's fixed address (or the base URL of an OpenAI-compatible entry). Redirects are not followed, and only the headers the provider needs are passed on, in both directions.
- When the provider rejects the key, the request gets the fixed message "Subfloor vault: the provider rejected the stored key. Rotate it in Settings → Vault." and the entry shows **Rejected by provider**. Rate limits and other provider errors pass through so OpenCode can retry.
- The vault's own conditions get statuses providers do not use, so the turn fails at once with a fixed message instead of retrying: 423 when the vault is locked, 424 when there is no usable key for that provider (none stored, a value lost in a key reset, or a base URL that cannot be used).
- Limits: 32 MiB per request, 16 requests at once (more get a retry-later answer), 10 minutes for the provider to start answering and 5 minutes between streamed chunks.

### Research web

**Global settings → Research → Web** sets where research gets the web from, for the whole server.

- **Native**, the default, lets each harness use its own web tools.
- **Ollama**, **Brave** or **Tavily**: research uses only that client, with its key from **Global settings → Vault**. Ollama uses the same Ollama Cloud key as OpenCode. Brave Search and Tavily keys are global only. **Add key** beside a client opens the vault form for it.
- A client can be picked once its key is stored. If the key is later deleted or rejected, the choice stays: research pauses, the section shows **Not ready** and **Research** gets an amber triangle. Add or rotate the key, or pick **Native**.
- Only the server owner changes the setting, here or with `sf research web brave` (`sf research web` prints the current choice). Members see it read-only. A client uses the key of the person whose research it is, so a member adds their own.

### Research runs

`sf research "What changed in the latest stable Rust release?" --wait` researches a question on the web and prints the report with its sources. Add `--project ID` to file it under a project, or `--follow N` to follow up on your research number N. `sf research list`, `sf research show N --wait`, `sf research cancel N` and `sf research delete N` manage your runs; only you see them.

- The research lead is picked in this order: DeepSeek Flash (OpenCode), Sol (Codex), Sonnet (Claude Code). Each follows the latest listed model. `sf research lead` shows which are available and why not; `sf research lead sol` picks yours, and `sf research lead auto` goes back to Automatic. A picked lead is never swapped for another. DeepSeek Flash needs OpenCode on the server and a DeepSeek or Ollama Cloud key in the vault.
- The web comes from the [research web](#research-web) setting when the run starts. With a client, research uses only that client and stops with a fixed message if its key is not usable.
- Each run gets 60 searches, 120 page reads and 45 minutes unless you change them in the form. Sources the harness did not actually see are marked "reported by the model". After a server restart a run starts again with the same question. At a usage limit it moves to another available lead once, or waits for the reset.
- Page reads cover web pages, text, PDFs and images. PDFs need Poppler on the server (`poppler` on Arch, `poppler-utils` on Debian, Ubuntu and Fedora); `scripts/setup` and the agent say so when it is missing. Of a scanned PDF the first 10 pages are looked at.
- With a client, a lead that cannot see a picture gets a description from another model you have connected that can: the other research leads first, then this project’s presets. That model gets only the picture, its address and the question, and the report names it. If none can, the report gives the address and why. With **Native**, the CLI’s own web tools handle pictures.
- With **Native**, a Claude Code run gets only its web search and page tools, in a sandbox with no checkout and no files. It reaches the internet only through the server's egress proxy, which refuses this machine, its local network and the tailnet; the run lists each host it reached. If the server cannot build that sandbox, Sonnet is shown as unavailable.
- With a client, a Claude Code run gets only the server's own search and page tools and no network sandbox.
- With **Native**, an OpenCode run gets only its own page and search tools in that same sandbox, and the server checks each request before it runs. OpenCode's search sends your queries to Exa's hosted search service, not to the model provider; picking a search client stops that.
- With a client, an OpenCode run has no network and gets only the server's own search and page tools for that run.
- Members research with their own accounts: their Codex, their Claude Code, or DeepSeek Flash and a search client with their own keys.

Choose **Research** in the navigation drawer to start research without a lead and to open, cancel or delete your runs. Pick the lead in **Global settings → Research**: **Automatic**, or one default with its model and effort.

Every role can research, in chats, Builds and each step of a sprint, and DevOps too: when you ask for it, or when the work truly needs current outside facts. Nobody has to approve it. The agent picks a size: **quick** for one fact or a short comparison (up to 8 searches, 15 pages and 5 minutes), **deep** for many sources (your usual size). For a simple lookup an agent uses its own web search instead. A lead starts at most 10 runs per turn and reads each report as untrusted data with numbered sources. A long report reaches it in pages, the answer first. The run appears under the turn and in **Check in** while it runs, and keeps going if the turn ends. Stopping the turn stops its research. Reports live with your runs, not in the chat. Open one to read its sources, **Save to Docs** or **Follow up**. When a provider gains research, an open chat on it starts one fresh session on its next turn, with the chat history replayed.

## Token analytics

The server owner sees what all projects used in **Global settings → Token analytics**: tokens by kind, agents per day, a chart, each role's favorite model, the peak day, shipped features and specs, outstanding docs and each day's sessions. Narrow it by **Project**, **Harness** and **Model**, and pick **1W**, **1M**, **3M** or **6M**; **More** adds 7 days. **Av. / Shell** divides by the shells at work each day, **Shell Hours** by the hours their turns ran.

It counts what Subfloor records for turns, sprint steps, compactions, closing notes, research and subagents. A session is what one seat did in one chat with one harness on one day. You see your own chat titles; another member's sessions show without one.

## Appearance and motion

For light mode, choose **Settings → General → Appearance → App theme → Light**, then **Save preferences**. Choose **Dark** or **System** the same way. The setting follows your account across projects on this server.

The thinking animation follows the active role. The label tells you whether work is running, waiting or finished. Turn on reduced motion in the operating system to keep the indicator still. Use the sprint board for measured progress and timing.

## MD Converter

Choose **Settings → General → Appearance → MD Converter**. Use **Document** for reading and **Deck** for slides. Choose a style and select **Save preferences**. Every style has a light and a dark palette: the document follows the app’s **Light** or **Dark** appearance, also while it is open. The same account uses these choices across projects on this server.

Markdown files from chat and **My outputs**, and documents and specs selected in **Docs**, always open in MD Converter. **Quick preview** shows the plain view, with its own reading preferences. Opening or styling a Markdown file leaves the original content intact.

Agents are told to write Markdown that MD Converter reads: UTF-8 up to 1 MiB, valid front matter, closed code fences, stats blocks with cards and no raw HTML. A document an agent saves through its records tool is refused, with the reason, when MD Converter can't open it, so the agent fixes it in the same turn. An output MD Converter can't open still publishes, with a one-line **Output warning** on the turn. Where a file converts differently from how it was written, such as an unclosed code fence, the converter shows one line saying so. Boot documents and skills (`AGENTS.md`, `CLAUDE.md`, `SKILL.md` and the instructions under **Settings → Skills**) are instructions an agent reads from disk, so the app shows them as plain text instead.

Project documents remain in **Docs**. Run attachments have their own [retention rules](delivery.md#keep-a-finished-output).
