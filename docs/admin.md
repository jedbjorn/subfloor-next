# Project Admin

Open **Admin** as a project admin. It starts at **Environments**. A server owner can also open **Server machines** from the project drawer under the Subfloor logo. These sections configure dev verification and inspect project state.

## Give ADM a setup goal

In a new **ADM** chat choose **Set up this project**, **Add a machine** or **Admin work** and send. You can also use **Admin → Environments → Manage with ADM**. Edit the goal and send when ready. An existing ADM draft stays intact.

Open an **ADM** chat in Solo or Team and say what you want. ADM looks into it first: it reads the repository, runs commands and checks the saved status. When a project admin asks for a change to this project's dev setup, the host runs it from the same chat, with nothing to switch on. A question gets an answer and changes nothing. A project member's ADM investigates and says that a project admin can act. A project admin can manage existing assignments or request a new machine. The server owner can also connect an approved machine within that same request.

Ask “What is wrong with my dev setup?” ADM reads the saved status each turn. It can tell a missing check from a stale observation or an unverified add-on. Members see the active target. Project admins can also see up to eight assigned targets, including the active target and any current offer, plus the request status. A machine observation expires after five minutes. A previous passing check describes the revision it tested. A project admin can ask ADM to refresh the observation or run a check.

Try one of these goals.

| What you say | What to look for |
| --- | --- |
| “Set up local dev. Find the project's usual test command and prove it.” | A run on an isolated copy of the current committed revision. Inspect the check results and look for the saved Local settings. |
| “Set up Live drive for checkout. Prove that the totals include the shipping charge.” | ADM can propose a scenario using the project’s existing test tools. The host checks both the saved command and requested behavior before activating the settings. |
| “Check the dev machine. Is it online and ready?” | A current runner observation. This operation does not test the application's behavior. |
| “Move dev to Builder, enable PostgreSQL and run our checks.” | A project admin can use an existing target. For a shared guest the owner can set up project checks directly. The host checks the runner and configuration before switching targets. |
| “Request a Windows VM with Revit from DevOps.” | A real request under Environments. The owner can offer a suitable machine or explain the missing requirement. |
| “The runner is paired. Continue.” | ADM can check the current grant and machine again and finish the earlier goal. |

### How to read the result

ADM chooses an operation from an inventory scoped to your account. The host checks authority, runs it, records what happened and hands ADM the receipt for the next step, so one message carries the setup to its end. After a restart ADM goes on from the saved receipts and repeats no finished step. A turn that another role's message woke can't change setup. A reply with no receipt ran no operation. Enrollment, pairing and attachment can succeed before a later step stops. Read the receipt to see where to continue. A stopped service never automatically replays an interrupted change.

For **setup**, the host first tests the proposed settings. It checks supported add-ons, runs Verification and any named checks on a disposable copy of committed HEAD, and exercises a requested Live drive on the same revision. Uncommitted edits in the original checkout stay out of the test. The result identifies the commit and tree. The host verifies that the target, assignment, project, permissions and checkout still match before saving or activating. A passing baseline describes this revision only. Each subsequent Build or Sprint checks its own candidate.

If setup stops, check which step ran, which steps were skipped and the target and revision shown. A blocked runner, a missing command, a nonzero test result and a missing drive proof call for different fixes. ADM can help with setup. For an application defect, ask DEV to fix it, integrate the change, then tell ADM to continue. A failed baseline leaves the previous settings in place.

Omitted settings are retained. The agent can add packs and merge named checks by label. Use the environment editor to remove an existing check, make a manual exception or configure a machine before the repo has a meaningful test. A newly enrolled or attached machine can remain available and inactive after a failing test. For a real setup blocker, complete the one-time step outside chat and ask ADM to continue. Keep keys, tokens and raw production data out of prompts and test commands.

## Give DevOps a server goal

The server owner can use **DevOps** on the welcome screen before adding the first project. After that, use **Chats → OPS**, the project drawer under the Subfloor logo or **Admin → Server → DevOps**. DevOps operates the server for you: it carries a goal through every step its operations cover and checks each result. It hands you a step only when it needs a person, such as a sign-in or a password.

The host prepares, lends and cleans shared test machines without starting a DevOps chat. The owner sees requests for a separate dev target in **Server machines**. They also cost no model turns. An explicit message to DevOps can also start a repair. When it has a question, **DevOps** in the project drawer shows it, and your phone gets “DevOps has a question” if you turned on [ntfy alerts](delivery.md#get-a-private-ntfy-alert) for a project.

Each step it sees the server as you do in the app: projects with their folder, mode, dev machine, open flags and imports; work that is queued, running, stopped or waiting on a person, with the host's reason; tailnet devices, test boxes and their leases, add-on versions; sign-ins, remote access, updates; and what needs attention. It never sees other people's chats or prompts, secret values or connection details. Its conversation is private and it has no project working directory. To configure one project's tests, use that project's ADM conversation.

| What the owner asks | What DevOps does |
| --- | --- |
| “Onboard my v1 projects in ~/Repos.” | Lists the Git folders and v1 data there, then for each v1 folder in turn adds the project, exports its v1 knowledge, checks the export for secrets and imports it. It stops at the first failure and says what failed. |
| “Help me connect a private Linux dev machine.” | Walks you through the [one-time steps](tailscale.md#let-devops-enroll-a-trusted-dev-machine) only a person can do, asks you to **Approve** the connection, then sets up and checks the machine by itself. |
| “Enroll Builder and check it.” | Use the approved connection, register the machine once, install and pair the Linux runner when authorized, then inspect the result. |
| “Offer Builder to the project asking for a Linux VM.” | Match a pending request, check the selected machine and offer the assignment. The project keeps its current active target until ADM proves the new one. |
| “Pause Builder for maintenance.” | Pause new assignments and report existing work. Accepted work can finish. Ask again to resume. |
| “Make box2 a test box from its VM's clean snapshot.” | Lists this server’s VMs and adopts the chosen snapshot for managed resets on an existing tagged box. |
| “Audit the server.” | Reads members and invitations, vault keys by name and age (never a value), machines, updates, disk use and stuck work, then offers the fixes it can make. |
| “What is blocked, and what is waiting on me?” | Answers across projects from the host's own reasons, questions and flags. It can cancel your own queued or running work and set a machine request aside. |
| “Update the server when it's idle.” | Checks for an update and schedules it. DevOps can do the same for Codex and Claude Code, whichever of your devices you ask from. |

### The DevOps screen

Your DevOps chats are listed down the left, newest first. Each shows its title, when it was last active and where it stands: working, a question for you, done or stopped. **New chat** starts another. On a phone, the control above the chat opens the list.

**Reference** on the right shows what DevOps works with, read live:

| Section | What it shows |
| --- | --- |
| Waiting on you | Questions, pull requests that need you and message threads that stopped. Press one to open it. |
| Waiting on DevOps | What a project admin sent DevOps and machine requests with no offer yet. |
| Machines | This server, each dev machine and test box, and tagged tailnet devices not yet added. Each has its role, system, projects and one status. Production devices are listed as off limits. |
| Projects | Each project, the machine it runs on and its folder. |
| Ask DevOps | Short examples that fit what the panel shows. |

Pressing an example, a machine or a project puts words in your message. Nothing is sent until you send it. On a narrower window, **Reference** in the bar opens the panel.

One request runs as many operations as it needs and has no time limit. Each receipt appears in the chat as it happens, and **Cancel** stops the request between or during steps. After a restart the request goes on by itself. A change that was under way is not repeated: the agent is told its result is unknown and checks first.

OPS shares the server's turns with project work. Close the client if needed. The owner can open [Check in](delivery.md#check-in-across-projects) on Welcome, from DevOps or in the Linux tray. Choose **Reply in chat** to open that specific conversation. Sending starts a new DevOps turn. **Set aside** clears a stopped question and preserves its history.

### DevOps for project admins

A project admin can open **Chats → OPS** or **DevOps** in the drawer to check project machines, request a dev target or write to the project’s ADM. The shared pool is visible to every project. Other projects’ records, member activity and connection details stay private. Server DevOps handles guest administration.

### Roles write to each other

Routine test VM work takes no role messages. The host chooses, reserves and returns a machine. It keeps waiting requests and checks the guest directly.

PLN, DEV and REV escalate to their project's ADM, ADM escalates to DevOps, and DevOps writes to the ADM of any project, so one issue across two projects is resolved in one place. The ADM of an admin who does not own the server reaches that admin's own DevOps; a plain member's ADM reaches the server's. Machine requests appear directly in the owner's inventory. ADM writes to DEV only after you choose **Let ADM tell DEV** in the ADM chat or type `allow adm dev` there: one message in the next 30 minutes. The host refuses every other direction and says whom the sender may write to.

An escalation or a request wakes the receiver's chat right away, behind your own turns. Info and done wait for its next turn. A woken turn edits no files, changes no setup and only answers on its thread. Each message shows as a small card in both chats, with the reply under it. Roles write only when the work needs it: they look up the current state in the project's records instead of asking, and say done only when a task they were sent is done. If a woken turn writes nothing on its thread, its answer goes there as a reply. A role can wake others 50 times an hour. Past that its message waits for the receiver's next turn and shows in Check in until then.

Live `tag:sf-test` access authorizes guest preparation and supported package repairs. The host waits for idle capacity. A missing guest account, an unreachable external VM or unavailable guest administrator rights can require action outside Subfloor. Only a separate pinned SSH connection needs host key approval. Server packages, VM creation, billing, keys and production stay outside guest maintenance.

The DevOps model button changes the current conversation. Choose **Also use for new DevOps chats** to save that model on the next send. The agent runs on any connected provider and can look up the product guides. It has no shell and opens no files itself: it picks typed operations and the host runs them. A repository read is a fixed Git query for branch, change counts and recent commit subjects. Folders must sit in the server account's home, outside hidden folders, Subfloor's state and credential stores. The host checks every operation against current authority and writes its receipt. Send a correction as a follow-up after the current turn.

The terminal can start and continue the same private conversations. Use the ID of the specific OPS chat when continuing.

```sh
./scripts/subfloor cli ops 'Help me set up my first Linux dev VM.'
./scripts/subfloor cli ops
./scripts/subfloor cli ops 'Enroll Builder.' --conversation CONVERSATION_ID
./scripts/subfloor cli ops 'Which dev machines are available?' --project PROJECT_ID
```

An explicit `--provider codex` or `--provider claude` selection, with optional `--model` and `--effort`, applies to the chat. Add `--save-choice` to use it for new DevOps chats as well. Project role presets stay independent.

## Check disk usage

On the server, open **Admin → Server → Output storage**. Choose **Check disk usage** for a fresh reading. Use **Show bytes** for exact figures. Only the local server owner can run this check. To use the terminal, run `./scripts/subfloor cli disk`. Add a project ID to include your largest conversation worktrees there.

- **Available space** measures the filesystem holding the server state. Another service, a backup or a provider cache on the same filesystem can use that space.
- **Database** includes stored outputs and space PostgreSQL can reuse. After proof expires, the output allowance recovers on cleanup. The database files may stay the same size. Adding these two readings would count data twice.
- **Outputs** shows what is kept, waiting for cleanup, expiring in the next day and due later. Choose **My kept outputs** to see your largest saved files in this project. [Check the original deadline](delivery.md#keep-a-finished-output) first. Download anything you still need.
- **Worktrees** estimates disk blocks used by regular files in the conversation worktrees that are there. They [go by themselves](delivery.md#worktrees-go-by-themselves). It skips linked directories and other mounted filesystems. Hidden paths and file contents stay out of the report. You can see names only for your own conversations in the project.

A warning means that under 64 MiB is left for outputs, or under 32 MiB for kept files. The server also warns below 64 MiB free on the state volume. Allow more space for PostgreSQL, tools and builds.

A partial reading covers only the work the server could finish within the scan limits. Concurrent writes can also change the totals. Check again when work is idle if a reading looks incomplete. The scan leaves every file and worktree in place.

## Update this server

**Before upgrading to 0.4.0-alpha.30 or later from an earlier version**, save any decisions you need to keep in a document or backup. The first upgrade clears existing decisions across all projects, including imports, proposals, links, decision receipts and prior feedback. It preserves project rules, chats, documents, roadmap features and saved evidence for past work. The new [chat memory](workspace.md#decisions-and-documents) starts empty.

**Global settings → Server** shows the running version and when it last checked for a newer one. It needs no project, so a fresh install can update too. The server checks once a day; choose **Check now** to ask again. When a newer version exists, Global settings is marked and its Server tab shows **Update available** once. Choose **Update**, or **Update when idle** to let running work finish first. The server restarts and every open page reconnects by itself and loads the new version; one with unsent text loads it later. How the update ended shows at the top of every page until you close it. On a busy computer a restart can take minutes: the page and the command say that it is still working, and wait. If the new version does not start, the update is undone and the previous version runs again; one that hangs is undone after 15 minutes. Only the server owner sees this. From the server terminal, `./scripts/subfloor update` does the same.

**Turns at once** on the same tab shows how much work runs together: the turn cap, checks and background jobs. They are sized from memory and processors: 4 turns, 1 check and 1 job on a 16 GB machine with 4 processors. The check number is for test machines: Local runs one check of its own beside them. A check takes no turn and no seat. The owner can pick 1 to 32 turns from **Turn cap**. Work beside your own turns also waits while memory or the processor is short. A team project runs one turn per open seat; Solo runs one per role. An update to a CLI waits only for that CLI's turns.

**Last 30 days** on that card counts the turns that ran, stalled and died. A turn stalled when it showed nothing new for two hours while its processes did next to nothing; a long command that keeps the processor busy is not a stall, but one that only waits for another machine looks like one. A turn died when its CLI ended before the turn did, or the server went down under it.

## Decisions and preferences on this server

What a person settles in chat is [recorded and in force at once, and theirs](workspace.md#decisions-and-documents). No admin approves, reviews or accepts it, and **Check in** shows nothing from it. A project admin's part is the [project rules](workspace.md#project-rules). The server owner's part is two controls under **Global settings → Server → Decisions**:

- **Use Jev for decisions and preferences.** With it on and a global TypeSafe key in the [Vault](workspace.md#token-vault), Jev works on each entry [after the chat has gone on](workspace.md#what-happens-after-an-entry-is-recorded). With it off, or without a key, entries are still recorded and in force. Nothing is reworded, combined, marked, placed or distilled, nothing fails and nothing waits. Switching it on later starts the [long records](workspace.md#long-records) that wait, oldest first.
- **Entries in each list.** A slider from 5 to 50, at 20 to start. It is [one number for every list](workspace.md#the-limit) of every person on this server. Lowering it retires nothing when you save: each list comes down the next time the engine works on it, with a receipt for its owner. Raising it brings nothing back. The limit holds without Jev: a marked entry leaves first, then the lowest score, and where nothing has a score the oldest.

The work on entries is no run, job or build. It takes no machine, no place in the queue and no model slot, shows on no agent card and never stops running work or ends a chat's session.

### What the upgrade changes

The release that brings this changes existing entries once and ends no session:

- A decision in force becomes the person's who accepted it, else who wrote it. Its text, number, card links and stream stay.
- A decision from chat that was waiting for an approval is in force for its author.
- A short decision made on a feature holds for that feature's stream. A long one stays in force as it is and is [distilled](workspace.md#long-records) once Jev is on.
- Every preference is global, since it applied in all of that person's projects before.
- Proposals from a v1 import stay proposals. Retired and replaced entries stay readable.

**In a project with several members** every member's agents were given each decision in force. Afterwards only its owner's agents are, and the others read it by name. Put what everyone's agents must follow in a [project rule](workspace.md#project-rules). For a project with one person nothing changes.

### See how it is going

Each person sees their own counts under **Decisions → How it is going**: what the engine did, what they undid or corrected soon after, what was left as it was and why, and how many long records wait. The server owner reads totals by reason for the whole server through the [API](API.md#decisions-and-preferences): numbers only, no entry and no name. The log holds numbers and codes, never a line or a message.

An Undo, or a hand edit soon after the engine wrote a line, means the engine got that kind of action wrong. **Left as it was** with a reason such as no key or no answer in time points to the setup.

### Try the cases against the real Jev

Automated tests use scripted scores. To see how the real Jev reads the cases the pipeline was built on, the server owner runs this on the server:

```bash
./scripts/subfloor cli jev-cases
```

- **It sends** the requests of the built-in cases, made by the same code as in the pipeline, through the server's own Jev client with the key the server already holds. The key is never an argument and is never printed. It sends fixture text only and no project data. The research model is not called.
- **It says first** how many requests it will send and sends nothing without your yes on the command line. Requests to TypeSafe can incur charges.
- **It prints** one Markdown table: the case, the request, the question, the score, the line the score is compared with, how the engine reads it, and whether that is the reading the case expects.
- **It changes** no entry and writes no receipt.

Read the scores beside the lines. A score close to its line decides by a hair.

## Choose a dev environment

The agent works on a local conversation worktree. The active dev target determines where the host runs the saved verification command on the candidate. A project can attach several environments and keep a different verification command, Live drive scenario and add-ons for each.

1. Under **Admin → Environments**, choose **Configure** on **Local** to set a saved verification command for the Subfloor server itself. Commands execute in a Bubblewrap sandbox rooted at `/workspace` with private storage and the server's network, so a check can install packages and call services. It has none of the server's credentials. A port a check opens is the server's own: choose a free one, not a fixed one. Like [background jobs](jobs.md#execution-boundaries), local checks can start nested test sandboxes. Checks of Dependabot pull requests stay offline, run no package scripts and cannot start nested sandboxes.
2. To save project checks on a shared guest, the server owner selects **Add environment** and chooses **Shared test machine** for the intended guest. It stays in the pool and your active target stays the same. Borrowing a guest for a test needs none of these steps.
3. On a tagged Linux or Mac guest the host can install and check the dev runner over Tailscale. For a separate SSH connection, use the [runner setup guide](tailscale.md#4-pair-the-dev-runner). Use a dedicated test account and keep private files and credentials off the guest.
4. **Check** the environment. **Available** reports whether the device is online on the tailnet. **Ready** requires a recent check, a working runner, all required add-on tools and a saved verification command. The observation becomes stale after five minutes. Start a stopped VM, connect an offline machine or repair its runner through your existing infrastructure tools, then check again.
5. Choose **Configure** to save the check, **Manage add-ons** to select tools, then **Use for dev** to switch the active environment. The switch applies to future builds and sprints. An assignment captures its environment and revision when queued. Renaming the machine or changing a Live drive scenario the run does not use leaves the check alone. Changing the connection, target, saved check or required add-ons can block a queued run or invalidate verification during a run. Review the settings and retry the check through a new turn when this happens.

Remote checks receive the exact candidate tree in a temporary Git checkout under the dedicated dev account and return bounded verification results. Configure dependencies and scripts for that machine. Remote verification requires the paired runner on the assigned machine. The host can repair a supported runner and checks that it works before continuing. If the runner remains unavailable, verification waits for that target. The local host still owns the worktree and patch. **Review changes** links to the run and its original settings. A green check reflects that candidate and command at the time of verification.

Verification, Live drive and review use copies of their own. Even the single command on a Direct Build starts from exactly the candidate's files. Local verification can find [compiled code of an earlier run](jobs.md#compiled-code-that-stays) beside them; the other copies are temporary. If your check needs a build artifact, create it inside the check and keep generated files in ignored paths. If the server stops unexpectedly, the next start recovers abandoned copies under its storage lock. A paired runner uses the dev account’s private `~/.config/subfloor-next/drive-workspaces` directory for both kinds of check. After a hard stop, choose **Check** on the environment. The next valid request that acquires the runner lock removes abandoned checkouts before it measures free space, and on Linux ends what they left running. On macOS, look for surviving add-on processes yourself. A busy runner or a request for the wrong machine leaves that directory alone. Cleanup keeps conversation worktrees and the saved review records.

### Let agents run commands on a machine

DEV, PLN, REV and ADM can run commands on the project's other machines, in a Build or an Ask. The agent names a machine and a command; the host checks access, connects and returns the output and exit code. The agent never gets a key, an address or a connection. Attaching the machine and pairing its runner is all the setup it needs.

- Members can use the project’s active machine and borrow from the shared pool. Project admins can also use configured dev environments. A guest needs an exclusive loan for test commands.
- This server, production devices and other projects' machines are always refused. So are a paused machine and one that is being set up.
- A sprint's planning, review and conclusion steps have no such tool. An Ask leaves this computer's project files unchanged, but a command it runs on another machine can change that machine.
- A command ends with its turn. **Stop**, detaching the machine or removing the person's access ends it too, as far as the connection reaches. If the connection drops, the result is reported as unknown and nothing is repeated.
- What a command started ends with it, background processes included. Exceptions: a process that `sudo` runs as root can stay, and so can a daemon in a session of its own on macOS, or on Linux if it also cleared its environment. What it hands to a service manager, such as `systemctl start` or `docker run -d`, keeps running until someone stops it.
- Commands run as the dev account, so they can change anything that account can. On a test VM all attached projects share the same bench account and its guest administration rights.

Every command is kept with who ran it, the project, the machine and the exit code; its output is not. Ask DevOps for an audit of machines to see the latest.

### Share a machine across projects

Open **Global settings → VM pool** to see the shared test boxes and the dev targets of projects you administer. **Environments** opens the selected project's target, verification commands and add-ons. A project admin can check availability and request a dev machine there.

The server owner can also filter the pool, compare outstanding requests and manage each machine, including pausing or resuming new work. Review the project assignments and counts before saving. Opening the pool and **Refresh counts** read saved information. Choose **Check** to contact a machine. **Admin → Server** still opens the same controls.

All projects can use the [shared test VM pool](#use-test-boxes). Each guest has one [test account and desktop](tailscale.md#baseline-for-every-test-vm). A project only needs separate settings when it uses a machine for dev verification.

A server-wide machine represents one connection and runner identity. **Edit machine** updates the connection for every attached project. Each project's command and add-ons belong to its own environment settings. The server owner manages registration, connection edits and machine removal. Project admins can configure and activate attached environments. They can **Detach** an inactive remote environment from the project. Local stays attached. The owner can **Forget machine** after its last project is detached and work has finished.

Configure legacy remote labels retained after an upgrade in **Server → Edit machine**, including the operating system, address and runner alias. Check and activate the intended target afterward.

### Request a dev machine

For a batch of tests, [borrow a shared box](#use-test-boxes). A project admin who needs a separate dev target can request one through **Admin → Environments**. Keep the current target while the request is open.

1. Choose **Request a dev machine** and select a VM or a machine, the operating system and the required add-ons. Include any setup details in a short note. The owner and project admins can read the request and its answer. Leave out credentials, private conversations and production details.
2. The owner reviews pending requests in **Admin → Server → Compare machines**. Compare matching machines, other projects using them, active and queued work, expected follow-ups and missing tools. A recent successful runner check can suggest an idle match. A match reserves no capacity.
3. The owner can choose **Offer machine** to attach an existing machine or **Needs setup** to explain a blocker. The project keeps its current dev selection. You can revise a pending request, cancel it or ask again when requirements change. **Ask ADM** opens an editable question about this request. Nothing is sent until you send the draft.
4. On an offered machine, configure the project’s own verification command, any Live drive scenario and add-ons. Recheck availability. Choose **Use for dev** when the environment is ready. Other projects retain their own commands and settings.

### Prepare a machine for maintenance

The server owner can open **Admin → Server** from any project. Check the observation time. For each machine, compare the projects that have selected it for dev with the work already assigned to it.

| What the count tells you | What it includes |
| --- | --- |
| Selected for dev | A project's current target. The machine can be idle. |
| In flight | An accepted Build or sprint is running. It could still be planning, implementing, checking or reviewing. |
| Queued | Accepted work is waiting for a free turn, a seat or memory on the host. |
| Follow-ups | An earlier run can still use this machine for an automatic continuation after background jobs finish. When the continuation enters the queue, it counts as queued. |

Assignments keep their original target. A project can remain in this view after a target switch or detachment until its outstanding work finishes. The inventory counts work across operators. It leaves out chat titles, prompts and account details. Project admins see their own environment and any maintenance note.

1. Select **Pause new work**. Use the optional note for a short explanation such as “Updating the Windows SDK”. Project admins can read it. Leave private details out.
2. Let accepted work finish. Pausing preserves active assignments, the queue and pending job follow-ups. A new Build or sprint on this machine stops at submission. Ask, ADM, setup, checking and review remain available. You can switch the project to another ready target for new work.
3. Before changing the machine, refresh the counts and confirm that all work has cleared. Check for use outside Subfloor separately. The pause remains in effect across a server restart.
4. Perform maintenance with your usual infrastructure tools. Check the connection, runner and required tools. Then **Resume** to accept new work. Pausing and resuming do not start an agent.

### Use test boxes

All projects, including those using only **Local**, can borrow from **Admin → Environments → Shared test boxes**. Borrowing leaves the active dev target, saved checks and project settings alone.

1. **Designate a guest.** The server discovers the live Tailscale `tag:sf-test` and uses [Tailscale SSH](tailscale.md#test-boxes) with the guest’s test account. The host excludes itself and production devices. Removing the tag withdraws access. There is no separate registration, project assignment or backup check.
2. **Ask for a capability.** The `test_box` tool takes a platform and required tools. The host reserves the first compatible free guest. If all matches are busy, it waits. One batch has the machine at a time. A waiting project gets its turn before the current borrower starts another batch. Other projects see only **Another project** and the remaining time.
3. **Run the checks.** The host checks unattended access, guest administration and basic tools. A graphical guest also needs automatic login. When the machine is a dev target, check its runner and add-ons separately. Only the saved verification on the intended candidate and settings proves the project passed.
4. **Keep the evidence.** The tool’s **send** operation brings a Git checkout with the current changes, and no connection credentials, to `~/work`. A later send writes only the files that differ and keeps ignored folders tagged with `CACHEDIR.TAG`, such as Cargo's `target`; other files not in Git go. Over 15 GB, or if that fails, the checkout starts over. Use the loan’s scratch directory or `$TMPDIR` for screenshots, recordings and notes. Save results in the project before release. Never put credentials on a shared guest.
5. **Return the machine.** The host also handles return on cancellation, failure, expiry or loss of the borrower. It checks for private inputs and workspace files left behind, including those of a paired runner. On a rolling guest a checkout with compiled code waits in `~/.cache/subfloor/kept` for the same project's next loan, unless it takes more than 15 GB or leaves less than 2 GB free. The host removes it before another project gets the machine. Server originals stay in Test files. An uncertain operation is never replayed automatically.

**Rolling** is the default. Keep working tools and OS updates across projects. Try installed versions first and isolate any temporary dependencies. Clean up the run’s own files, processes and settings. The next borrower does not need a reset or a new image. A recovery snapshot is a fallback. The owner manages external backups independently. Subfloor never asks for confirmation.

**Managed reset** is an explicit choice on a box the server can control. In **Admin → Server → Configure test box**, select **Snapshots** and a powered-off libvirt image. Subfloor checks the guest and saves a separate **Fresh** image, leaving the original untouched. It resets automatically on return and withholds the machine if the reset fails. A shared Fresh image contains system tools only. An optional **Ready** image is private to its project and tied to a Fresh generation. Each image costs disk space. Keep restricted inputs out of shared images.

**When something fails**, the host first checks the guest and attempts supported repairs. Other suitable machines can still serve the queue. An application assertion stays with the project. Open the machine on **Admin → Server** to see a remaining problem.

- If the first login to a rolling guest is refused, use **Change box account** to enter its dedicated user. The default is `sf-test`. The host verifies the new account and keeps the original request in the queue.
- For a rolling guest, use **Check again** after fixing a prerequisite. For a managed guest, **Reset now** restores Fresh and discards current guest changes.
- For leftover changes, **Review** shows what the host found. Remove saved sign-ins and private files before reuse. **Clean up with DevOps** opens a draft. Sending the draft starts a model turn.

After routine OS updates, ask ADM or server DevOps to recheck the blocked rolling guest by name. The server owner can ask for any shared guest. A project admin can ask ADM for a guest assigned to their project. The host checks the guest as soon as the request runs and returns it to the pool if it can account for the changes. If the box still needs a look, the server owner can see the details in **Admin → Server**.

**Returning a rolling guest.** A browser can leave a session service running briefly, even after a failed test. The host cleans up and checks every return, including stopped runs and paired dev checks. It retries a failed cleanup or inventory once. If changes remain, it holds the reservation and makes no connection for 15 seconds before checking again. A borrower still present gets one chance to clean up. On final return the host checks persistent changes again at about one minute. A stopped run alone does not count as a change.

If the guest still needs a look, the host checks again 1, 5 and 15 minutes after withholding it. A clean check puts it back in the pool without a model turn. After the last attempt use **Review** and **Check again**. A saved sign-in stops automatic recovery: the owner must remove it on the machine. The return history keeps up to 100 findings and 20 sign-in locations, not file contents, even when **Check again** clears the current list.

End your own services and keep temporary files in the loan’s scratch directories, including on failure or cancellation. Subfloor’s release suites run without the guest’s session bus address so Chromium does not start services there.

On all Linux guests, a systemd timer updating the timestamp on its empty, root-owned stamp does not count as a change. On Ubuntu, Subfloor also checks firmware catalog refreshes, manual-page cache markers and other known maintenance files against records from before the loan. It verifies the contents of the standard manual-page cache markers. Older inventories may lack the details needed to clear a finding.

If only expected system changes remain on a returned rolling guest, the server owner can review them and choose **Accept as normal**. This makes the current state the new reference. The host checks again first. Changes in the test account’s home, private temporary files and saved sign-ins still block acceptance.

If cleanup deliberately removed old disposable directories on a rolling Linux guest, choose **Check again**. The server owner can review the full list and choose **Accept listed removals** if every directory was deliberately discarded. The owner can reopen the list under **Accepted removals** until the next cleanup. The inventory records paths and aggregate metadata. It cannot tell who owned the files or what they were for. The host checks again before accepting. A recreated directory, another change or an incomplete list blocks this action.

**Guest maintenance** on the Server card runs once when the guest is idle. Choose **Prepare guest** to check and repair a new guest before its first loan. The host can also run Linux package updates or restart a rolling Linux guest. It leaves the current test alone and verifies the result. Cancel queued upkeep from the card before it starts. These controls spend no model turns.

### Use Admin from the server terminal

Run these commands from the installation directory on the server. They use the loopback owner connection. `cli admin` sends the project's ADM a question or a setup goal and spends a model turn. `--manage` is still accepted: it only refuses the request early when you aren't a project admin. Continue an existing ADM chat with `--conversation CONVERSATION_ID`. If a response was lost, repeat the same command with the original `--request-id`. The `cli machine` and `cli env` controls work directly with the same records as the browser.

```sh
./scripts/subfloor cli projects
./scripts/subfloor cli machine list
./scripts/subfloor cli machine devices
./scripts/subfloor cli env list PROJECT_ID
./scripts/subfloor cli admin PROJECT_ID 'What does the current dev environment need?'
./scripts/subfloor cli admin PROJECT_ID 'Set up local verification using our usual tests.'
```

Replace `PROJECT_ID` and `MACHINE_ID` with the UUIDs from these listings. For changes, read the current revision values and refresh after every change. The server rejects stale edits. A connection has `revision`, a maintenance pause has `pause_revision` and a project's settings on a particular machine have `settings_revision`.

| Action | Command after `./scripts/subfloor cli` |
| --- | --- |
| Ask for a Linux VM | `env request PROJECT_ID --revision REQUEST_REV --kind vm --platform linux --pack linux --pack postgres` |
| Cancel an open request | `env cancel-request PROJECT_ID --revision REQUEST_REV` |
| Offer a machine | `machine offer PROJECT_ID MACHINE_ID --request-revision REQUEST_REV --revision REV --pause-revision PAUSE_REV` |
| Explain a blocker | `machine block PROJECT_ID --request-revision REQUEST_REV --note "PostgreSQL still needs setup"` |
| Refresh the machine observation | `machine check MACHINE_ID` |
| Pause new work | `machine pause MACHINE_ID --revision REV --pause-revision PAUSE_REV --note "Updating the SDK"` |
| Resume | `machine resume MACHINE_ID --revision REV --pause-revision PAUSE_REV` |
| Update a shared connection | `machine edit MACHINE_ID --revision REV --runner new-alias` |
| Register a new dev machine | `env register PROJECT_ID --name "Linux dev" --platform linux --address devbox.example.ts.net --runner dev-alias` |
| Attach a registered machine | `env attach PROJECT_ID MACHINE_ID` |
| Test an attached environment | `env check PROJECT_ID MACHINE_ID` |
| Save checks and required packs | `env configure PROJECT_ID MACHINE_ID --revision SETTINGS_REV --verify "make test" --live-drive "./smoke" --pack linux --pack postgres` |
| Replace the extra checks in order | `env configure PROJECT_ID MACHINE_ID --revision SETTINGS_REV --check 'Lint=make lint' --check 'Types=make types'` |
| Return to one verification command | `env configure PROJECT_ID MACHINE_ID --revision SETTINGS_REV --clear-checks` |
| Test PostgreSQL setup without running a project check | `env test PROJECT_ID MACHINE_ID postgres --revision SETTINGS_REV --machine-revision REV` |
| Select an installed Revit year on a Windows target | `env configure PROJECT_ID MACHINE_ID --revision SETTINGS_REV --pack windows --pack revit --revit-year 2025` |
| Adopt the bundled version of an enabled pack | `env configure PROJECT_ID MACHINE_ID --revision SETTINGS_REV --update-pack postgres` |
| Select the dev environment | `env use PROJECT_ID MACHINE_ID --revision SETTINGS_REV` |
| Detach an inactive machine | `env detach PROJECT_ID MACHINE_ID --revision SETTINGS_REV` |
| Remove a registration with no attachments or assignments | `machine forget MACHINE_ID --revision REV` |

Omitted configuration options preserve the saved values. Specifying one or more `--pack` options replaces the list. Use `--clear-packs` to remove every requirement, `--live-drive ""` to clear the scenario or `--verify ""` to clear the check. Use `--revit-year ""` to clear the year. `env configure --activate` applies the change and selects that environment for dev.

## Test files

Some tests need files that do not belong in Git: Revit families and models, large samples, files under someone else’s licence. Keep them as the project’s **test files**. They stay until someone removes them. They are not evidence, they never expire, and Subfloor never commits, pushes or releases them.

Open **Admin → Test files** to add files or a folder, replace or download a file, write a note on a file or folder, and remove. For many files, use the server’s terminal. Adding a folder keeps its tree and skips what is already there, so it can be repeated:

```sh
./scripts/subfloor cli projects
./scripts/subfloor cli test-files add PROJECT_ID ~/families
./scripts/subfloor cli test-files list PROJECT_ID
./scripts/subfloor cli test-files get PROJECT_ID families --output .
./scripts/subfloor cli test-files note PROJECT_ID families "What the door tests open"
./scripts/subfloor cli test-files rm PROJECT_ID families
```

Replace `PROJECT_ID` with the project’s UUID from the first command.

Whatever is found and not added is named with the reason, and the command exits non-zero: a link, a name that is refused, a file or folder that cannot be read, or another file already there under the same name (remove that one first, or use **Replace** on the screen). The rest is added.

Members of the project can read and add; admins replace and remove. Agents list them with `sc test-files list` and add one with `sc test-files add FILE --note "..."`. They replace or remove one only when you ask in that chat. PLN, DEV and REV are told that the project has test files, how many and where.

Names are relative paths that also work on Windows: no `\ : * ? " < > |`, no reserved names, at most 200 characters. Links are not followed. Each content is kept once in the server’s state folder. **Admin → Server → Output storage** shows the space they take, and adding is refused when the disk would run nearly full. The database backup an update makes does not hold them; an update leaves them alone. Back them up with the state folder.

### Where tests find them

`SF_TEST_FILES` names the folder in an agent’s commands, in verification and Live drive on the server, on a paired dev machine and on a test box, and in release test steps. It is unset when the project has no test files. The files are the originals and read-only: a test that changes one copies it first.

A test box keeps copies of **Test files** only for the current loan, even for a paired dev check. A [rolling box](#use-test-boxes) can keep the checkout with [compiled code](jobs.md#compiled-code-that-stays) for the same project’s next loan. The host checks for leftover staging before handing the box out and on return. A failed cleanup or reset keeps it out of use. Server originals stay in Test files.

An ordinary private paired machine keeps its copy between runs and receives only new or changed files, by SHA-256. A paired machine keeps them in `~/.sf-tests`, close to the home folder so that long names fit on Windows. A paired machine checks each file against its SHA-256 before a check uses it, so a changed copy is replaced; an agent’s later commands in the same run do not check again unless the project’s files changed. Removed files leave the machine at its next run. A machine that cannot get them, because its runner is older than 1.7.0 or it has no room, is named before the check starts, and the check does not run. An agent’s own command on a paired machine still runs, and says first that `SF_TEST_FILES` is not set; a test box refuses the command and says why.

For a large set, track `.subfloor/test-files` in the repository with the folders the project’s checks need, one per line. Without it a machine gets all of them.

## Run several checks on one candidate

[Configure on a phone](preview/checks-configure-phone.png) · [Compare both rounds](preview/checks-build.png)

A single verification command is enough for most projects. To give lint, type checking or a build its own result, open **Admin → Environments → Configure → Additional checks · Advanced**. Choose **Add check**, enter a short name and a script, and choose **Save changes**. The first command is always **Verification**. Use **Move up** and **Move down** to arrange up to 12 additional checks. **Remove** takes one out of the list.

For a project with an existing Makefile, the order might look like this.

| Check | Command | Result if type checking fails |
| --- | --- | --- |
| Verification | `make test` | Passed |
| Types | `make types` | Failed |
| Build | `make build` | Skipped |

Each step starts from its own clean copy of the same candidate, with its own temporary add-on setup. Make every script self-contained. If a test needs the previous step's build output, put both operations in the same script. Steps run in order under the existing time budget. A failure or a missing prerequisite stops the sequence. Live drive remains a separate option on reviewed work. A script that edits the candidate or leaves a new file outside the project's ignore rules can invalidate the result. Direct temporary build files into scratch space, or configure the project's usual ignore rules before starting. For example, `python3 -B` avoids writing import caches while running Python tests.

Use plain names such as **Lint** or **Build**. Project members can see them. Keep credentials out of names, commands and output. For a paired target, update [the runner](tailscale.md#4-pair-the-dev-runner) before adding checks. Older runners support their existing single check. To remove the main verification command, clear the additional checks too.

In **Review**, read **Verification results** on the relevant round. Open **Verification log** for the combined output. On a repaired candidate, compare the new results with the earlier round. After a merge, **Git handoff → Integration** runs the selected dev checks again on the integrated revision and keeps separate results.

## Live drive

A project admin can ask [ADM](#give-adm-a-setup-goal), “Exercise checkout on dev and verify the shipping total after a discount.” Ask for the behavior you want to prove. ADM can inspect the repository, propose a scenario and run it against the committed version. A working development target and a runnable example are prerequisites. If the behavior is new, set a passing baseline for the existing flow first.

In **Admin → Environments → Configure**, save the **Verification command** and the optional **Live drive script** for the selected dev environment (up to 8,192 UTF-8 bytes each). A verification command can run the appropriate unit and integration tests. A Live drive scenario starts the real candidate, exercises a behavior, logs the observed result and exits nonzero when an assertion fails. Enable **Live drive** when launching a reviewed Build or full Sprint. See [delivery](delivery.md#live-drive-on-dev).

The local Linux runner uses `/bin/sh -e` with the candidate copied into `/workspace`, a private loopback network only, private scratch and selected add-ons. The remote runner uses a fresh checkout on the exact paired dev machine. Use the corresponding shell and installed tools, including PowerShell on Windows. The updated runner must advertise Live drive capability. Refresh/check the target after updating it. Live drive is optional for general readiness. Configure its script under project admin authority and keep production, private files and credentials outside the dev account.

The following example is adapted from the disposable calculator exercised by the Live drive tests. For that fixture `calculator.py` supplies `add`. The scenario starts a real HTTP server calling the candidate code, asks it to add 2 and 3, records the observed response and checks the expected result. Adjust the launch command and assertions for your own app. It requires Python 3 and curl.

```sh
python3 -B - <<'SERVER' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlsplit, parse_qs
from calculator import add

class App(BaseHTTPRequestHandler):
    def do_GET(self):
        query = parse_qs(urlsplit(self.path).query)
        result = add(int(query["x"][0]), int(query["y"][0]))
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(f"<h1>Live result: {result}</h1>".encode())

HTTPServer(("127.0.0.1", 8090), App).serve_forever()
SERVER
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
url='http://127.0.0.1:8090/add?x=2&y=3'
curl -fs --retry 5 --retry-connrefused --retry-delay 1 "$url" > "$TMPDIR/page"
grep -F 'Live result: 5' "$TMPDIR/page"
```

With the [Browser](#browser-testing) add-on, append the following to open the real page in Chrome and save a screenshot. The project's own `playwright` package drives the host's prepared browser; nothing is downloaded.

```sh
URL="$url" node <<'SHOT'
const { chromium } = require('playwright')
;(async () => {
  const browser = await chromium.launch({ executablePath: process.env.SF_CHROME })
  const page = await browser.newPage({ viewport: { width: 720, height: 320 } })
  await page.goto(process.env.URL)
  await page.screenshot({ path: process.env.SF_PROOF_DIR + '/answer.png' })
  await browser.close()
})().catch(e => { console.error(e.message); process.exit(1) })
SHOT
```

For a video, pass `recordVideo: { dir: process.env.SF_PROOF_DIR }` to `newPage` and close the page before the browser. Traces stay out of proof.

`SF_PROOF_DIR` (`$env:SF_PROOF_DIR` from PowerShell) points to a dedicated scratch directory for the round. The host captures the flat regular images and videos of a round, however many there are. Supported formats are PNG, JPEG, GIF, WebP, MP4 and WebM. Unsupported, linked or oversized files are omitted with a receipt indicator. Files expire 72 hours after capture unless you keep them. The issued receipt records exit result, transcript and media identity. A silent assertion can pass: exit 0 passes, a nonzero exit does not. Log the response or capture media if you want to show what happened. Linux loopback receipts can record accepted connections as additional evidence. REV receives the receipt and can judge the actual interaction. See the [verification record](verification.md) for what the disposable local and paired Linux tests established. Windows and macOS dev interaction require validation on their own targets.

## Add-ons

Ask ADM to add the tool to the project's assigned dev environment and prove the checks. For example, “Enable PostgreSQL for this project and run the integration tests.” A missing binary or license may need a person on the machine. Give the agent the machine's name after installing it so it can check again.

Open **Admin → Add-ons**, choose an attached environment and select **Add** on the required pack. Compatibility is determined by the machine OS. Adding a pack saves the tool requirements for this project and prepares the environment during verification. The operator installs the actual system tools on the target using their normal package and deployment procedures.

| Add-on | Requirements and check setup |
| --- | --- |
| Linux | Git and a POSIX shell. |
| Windows | Git and PowerShell on the paired Windows runner. The host installs and updates desktop control (dos-win-mcp) on every Windows dev machine. |
| macOS | Xcode command line tools on a paired Mac. |
| PostgreSQL (Linux/macOS) | The runner needs the PostgreSQL tools `initdb`, `pg_ctl`, `createdb` and `psql`. A disposable private database is created for the saved check, with `PGHOST`, `PGDATABASE` and `DATABASE_URL` set. |
| PM2 (Linux/macOS) | Node.js and pm2. The check receives a temporary `PM2_HOME` and its processes are cleaned up afterward. |
| Revit add-in (Windows) | Windows pack, .NET and Revit in its default Autodesk directory. Optionally select a specific installed year. The check receives `REVIT_EXE`. Include the actual add-in loading test in your saved check. |
| Browser testing | The host prepares Playwright's pinned Chrome for Testing on Linux, Windows and Macs with Apple silicon. On Linux the operator installs Chrome's system libraries. The check receives `PLAYWRIGHT_BROWSERS_PATH`, `PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1`, `SF_CHROME` and `SF_PLAYWRIGHT_VERSION`. |

Revit also enables its required Windows pack. Removing an add-on changes the selected project's requirements. Tool detection and a Ready environment report prerequisites. Actual test coverage and any application's behavior depend on the saved verification command. Keep dev-only systems and credentials in the selected environments.

### Browser testing

Each Subfloor release pins one Playwright version and its browser builds. The host downloads them once from `cdn.playwright.dev`, which redirects Chrome for Testing to Google's `chrome-for-testing-public` bucket and ffmpeg to `playwright.download.prss.microsoft.com`; no other host is followed. It checks every archive's SHA-256 against the pin and prepares them on Local, on dev machines and on Linux test boxes where a project uses the add-on. Each platform has its own builds, downloaded only when a machine of that platform needs them: about 360 MB for Linux, 480 MB for Windows and 310 MB for macOS. The line reads, for example, `Chrome for Testing · Playwright 1.66.1 · Ready`.

- If the project's lockfile, in its root or in a folder, names another Playwright, the first check or Live drive that needs it downloads that version's browsers and uses them. They are kept beside the prepared ones until no check has used them for 30 days. The first download records their hashes. Versions from before 1.57 bring Playwright's own Chromium. On a test box the agent installs another version itself.
- Playwright publishes no checksums for its browsers and there is no independent mirror to compare with. A release records the hashes of one download; a newer version the owner **Use**s is hashed on its first download and pinned from then on.
- **Use** takes a newer version for that machine's platform, as the one prepared ahead of checks.
- On Windows and macOS the setup test opens one blank page in the headless Chrome. On Linux it reads Chrome's libraries with `ldd`. Install what it names with the machine's package manager: nss, atk, cups, libdrm, mesa (gbm), libxkbcommon, pango and alsa-lib.
- A dev runner from 0.4.0-alpha.9 or earlier cannot prepare the browsers on Windows or macOS. Replace it with this server's `scripts/subfloor-dev-runner`, then check the machine.
- A dev runner before 1.6.0 keeps one version, so another project's download replaces it there. The server replaces such a runner by itself where it enrolled the machine.
- On Windows an update waits while one of these browsers is running.
- On a test box the browsers live in `/opt/subfloor/browser`. They are the host's: the cleanup check never counts them as the agent's leftovers.

### Desktop control on Windows

The host installs [dos-win-mcp](https://github.com/jedbjorn/dos-win-mcp) on every paired Windows dev machine and keeps it current. You install nothing. The **Windows** card in **Admin → Add-ons** and the machine in **Admin → Server** show one line, for example `Desktop control · dos-win-mcp 0.5.0 · Ready`.

- **Check** brings the machine to the pinned version in the background. The server downloads the release once from GitHub and keeps it only when the release's `SHA256SUMS.txt`, GitHub's digest and its own SHA-256 agree. It sends the installer over the runner's connection. The runner checks the SHA-256 and the publisher signature again, then runs setup in quiet mode. The Windows machine needs no internet access.
- A new patch release within the pinned minor (0.5.0 → 0.5.1) is adopted automatically. A new minor or major release waits: the owner sees `Newer: dos-win-mcp 0.6.0` and **Use** on the line, and an amber badge on **Server**. The next Check installs it.
- If a download fails or does not match, the installed version keeps working. The line or the Server badge says so in one sentence.
- A DEV or ADM agent that edits a project with a Windows machine can see and use its desktop: screenshots, clicks, typing and keys. One run holds the desktop at a time, and gives it back when its turn ends or after five minutes without a call. What it did is recorded with the machine's commands.
- Desktop control runs in the dev account's signed-in desktop session. On a VM, set up autologon for the dev account, turn off sleep and the lock screen, and use a display of at least 1920×1080. Do not leave the session on RDP: ending RDP disconnects the console session. Install desktop control from an unelevated session of that user.
- After updating Subfloor, update the paired Windows runner by hand to runner 1.1.0 and use **Review v2** then **Update** on the Windows add-on.

### Let an agent see your browser

With [FAI Browser](https://github.com/jedbjorn/fai-browser) set up on the server's computer, agents in your own project chats can look at a page in your Firefox, or use it, when you ask them to. There is nothing to turn on here: Subfloor finds FAI by itself.

FAI asks you in the browser to approve each tab and how much the agent may do in it. It does not sign in for the agent, and a payment needs your approval once more. The agent gives the tab back when its turn ends. Firefox runs on the server's computer, so approve there, not on your phone. Other members' agents never get it.

### Test a shared setup

[Linux setup](preview/packs.png) · [Two affected projects](preview/shared-drift.png) · [Choose a Revit year](preview/revit-preview.png)

1. Open **Admin → Add-ons** and select the target. Each enabled pack records the version that project expects. A runner version identifies the runner software. A pack version identifies how the runner sets up and tests one capability. PostgreSQL, PM2 and Revit have separate product versions.
2. Check the target. When supported, choose **Test setup** on a pack. The host runs a fixed exercise in a temporary environment. It uses no agent turn, project source or user-supplied command. A busy or paused target can require another attempt later.
3. Read the result and time. **Tools found** means the prerequisite was detected. **Test passed** means that particular setup exercise succeeded. Observations go stale after five minutes. A legacy runner without the test capability can still report tool availability. Check the runner setup instructions when you need newer behavior.
4. On the host, compare the affected projects in **Admin → Server**. One shared machine observation can satisfy matching requirements in several projects. A different pack version or Revit year can still need attention. Recheck after maintenance. Make project-specific version changes deliberately. Open **Add-ons** from the affected project row. Choose **Change year** and **Save year** for a different Revit installation. When a pack version changes, use **Review v…** to see what the project will adopt, then select **Update** for that pack.

On Linux the PostgreSQL test connects to a temporary database and reads a value back from a temporary table. It runs [psql without the user's startup files](https://www.postgresql.org/docs/current/app-psql.html). Keep the [connection variables](https://www.postgresql.org/docs/current/libpq-envars.html) from the current check when testing your app. The PM2 test runs a short Node process using a [separate PM2 home](https://pm2.keymetrics.io/docs/usage/specifics/). The host discards temporary state after the check. On macOS, Test setup covers Xcode tools. Use the project's saved verification command to exercise the PostgreSQL or PM2 setup on a Mac.

For a Revit project, select the installed year you expect to test. Without a year, the current paired runner chooses the newest detected installation. It can check .NET and read back a temporary manifest. Include a check for your own add-in and its [manifest registration](https://help.autodesk.com/cloudhelp/2026/ENU/Revit-API/files/Revit_API_Developers_Guide/Introduction/Add_In_Integration/Revit_API_Revit_API_Developers_Guide_Introduction_Add_In_Integration_Add_in_Registration_html.html) in the dev procedure. Finding the expected executable alone cannot demonstrate that the add-in loads. A Linux setup exercise cannot verify a Windows desktop session.

## Inspect the project

- **Worktrees** connects your latest Build or Sprint per conversation to its local Git registration. Filter by title, status, path, branch or commit. Select the conversation to open chat, or **Review run** to inspect the saved patch and verification. Previous results retain their original settings and review links.
- **Dependencies** lists direct requirements in supported npm, Cargo and Python manifests. Search by name, constraint or source file. The displayed versions are declarations from the checkout.
- **Services** lists declared Compose and Procfile processes, Dockerfiles, common npm scripts, explicit Cargo binaries and Python entry points.

**Refresh** takes a read-only snapshot. Manifests come from the source checkout, including uncommitted changes. The scanner considers the root, immediate subdirectories and one more level under `apps`, `packages`, `services` and `crates`. It skips hidden and common generated directories, nested repositories, links and nonregular files. Compose support covers ordinary block-style, unquoted service names. Unrecognized syntax may be absent. The snapshot omits script bodies, environment values and registry URLs.

The host limits each scan to 64 directories, 1,024 entries per directory, 64 manifest attempts, 256 KiB per manifest, 2 MiB of manifest text, 1,000 dependencies and 128 services. Git registration output is capped at 1 MiB. The list shows up to 100 worktrees from your 500 most recent conversations. Other operators' conversations and worktrees stay private in the app. Use your normal package manager and service tooling for installed version and health checks.

## Bring in a production health summary

An operator can compare two short observation windows without giving Subfloor access to production. Use your existing monitoring system to produce only the totals below. Keep logs, credentials, request details and identifiers in that system. This import accepts structured counts. It cannot safely redact a log for you.

On the Subfloor host, the server owner must also be an admin of this project. Replace the sample project ID and time in your export. Use the actual observation time, in Unix seconds UTC, at the end of the window.

```json
{
  "project_id": "9db2b930-f048-472f-a330-f9a2c0142ed8",
  "observed_at": 1767225600,
  "window_minutes": 15,
  "version": "2.4.0",
  "availability": "degraded",
  "coverage": "complete",
  "errors": {
    "timeout": 12,
    "upstream": 2,
    "database": 0,
    "application": 3,
    "other": 0
  }
}
```

- Supply all five counts as whole numbers from 0 to 1,000,000 for this specific window of 1–60 whole minutes. Select `up`, `degraded`, `down` or `unknown` for availability and `complete`, `partial`, `reset` or `unknown` for coverage.
- Use three numeric version components from 0 to 9,999, without leading zeroes. The reported version cannot prove that a particular commit reached production.
- The file must fit within 2 KiB. Extra fields, an observation in the future, a window ending 24 hours ago or earlier and an update older than or equal to the latest observation are rejected.

```sh
./scripts/subfloor cli diagnostics show PROJECT_ID
./scripts/subfloor cli diagnostics import PROJECT_ID --revision REVISION < safe-export.json
```

Open **Admin → Services → Production health** on the host. Subfloor can show two recent windows. An increase of three application errors, for example, means the newer window recorded three more than the earlier one. The comparison needs consecutive windows of equal length with complete coverage in both. Gaps, overlaps and counter resets suppress the difference. Review traffic volume and any release history in your monitoring system before assigning a cause.

**Ask ADM** prepares an editable question with the visible totals. Review the text and provider first. Choose **Send to ADM** only if you want to share that text with the selected model. The report alone starts no chat. If you have replaced the snapshot, refresh and check the new numbers. The age is calculated when you read the summary. Refresh to see the latest age. Clearing a summary cannot stop a message already in transit.

Summaries expire 24 hours after observation. To discard both earlier, choose **Clear summary** and confirm, or use the latest revision and `./scripts/subfloor cli diagnostics clear PROJECT_ID --revision REVISION`. Any text you sent to a chat persists with that chat. Remove the external export yourself when you finish with it.

## Transfer v1 project knowledge

See [switch an existing project](workspace.md#switch-an-existing-project) for the order of work and how to return to the original runtime.

When v1 runs on this server, ask DevOps: “Onboard my v1 projects in ~/Repos.” It runs the bundled exporter into Subfloor's private state, checks the export for likely secrets, and imports it with decisions as proposals. Accepting them stays with you, and so does anything the secret check flags: DevOps shows where and what kind, never the value. Undo works as below.

From another machine, transfer it yourself. The server owner can transfer reviewed knowledge from a v1 project into a fresh personal Next project. Pause the v1 project's work. On the machine that runs v1, run the exporter from the Next folder, naming the v1 project folder (the one with `.super-coder`):

```sh
./scripts/subfloor-v1-export --from ~/Repos/my-project v1-backup.db --output knowledge.json
```

The exporter finds the project's v1 database, copies it to the new private file `v1-backup.db` with SQLite's online backup, checks the copy and writes `knowledge.json`. Keep the backup for recovery. To use a backup you already have, such as a file from v1's `db_backups` folder, pass it instead: `./scripts/subfloor-v1-export BACKUP --output knowledge.json`. Without `--output` it only checks and prints counts. The supplied backup must be a standalone regular file. An empty `-wal` or `-shm` file beside it is fine; one with data is refused. The export is bounded to 16 MiB and retains original content and source IDs from supported knowledge tables. v1 put no limits on its records, so a value Next can't hold as it is gets changed without losing text: a title over 240 bytes is shortened with the full title at the top of the record's text, an empty one is named by its v1 number, and line breaks in a title become spaces. The exporter lists each change by record, and so does the preview. If the export still stops, the message names the v1 record and field to fix, and nothing is left behind, so run the same command again. Remove secrets and outdated instructions from the reviewable copy. **Choose JSON** reads the file from the computer running your browser, so copy `knowledge.json` there first if that is a different machine.

1. Open the desired Git repository in a clean Next project before work chats, jobs, invitations, sharing, skills or planning records exist. Its **ADM** chat can walk you through the transfer without blocking it. Keep v1's runtime paused for the project during transfer.
2. Open **Admin → Import from v1 → Choose JSON**. Check the target server, project, source identity, counts and record links. Inspect the feature, document and decision content. The preview creates no work assignments.
3. Current legacy decisions import as proposals by default. To enable them immediately, explicitly select **Activate all current decisions** after reviewing their contents. Future agents can receive active decisions and linked draft specs as context. Imports skip Jev scoring. The preview flags features with more than 20 active decisions. Review these before activating them. Choose **Import records** and confirm the preview. The import is atomic and saves a receipt. If a response is lost, **Refresh** the receipt before attempting a new import. Exact retries are deduplicated.
4. On the finish screen, **Review decisions** opens the imported proposals. Select all or a range with Shift, then accept them in one confirmed step. Accepting changes the project, so **Undo import** is gone afterward. An accepted decision is in force and yours. A long one is then [distilled](workspace.md#long-records) like any long record. **Docs** hides the checklists made from v1 tasks behind a count and a **Show** switch. Flags keep the v1 open or resolved state and their priority, so nothing needs sorting there. Check **Roadmap**, **Docs**, **Decisions** and **Flags**. An imported spec opens in MD Converter. Feature blockers, frozen and retired docs and superseded decisions carry over. Unfinished and finished tasks become linked checklist documents. A flag, purpose, summary or decision longer than 16 KiB keeps its full text in a linked doc, and Markdown over 1 MiB continues in numbered docs. Sort order, dates, flag parent links, document sequence and successors, and which decision replaced which stay in the import receipt. Use **Environments** to check your separately selected dev setup.
5. The receipt offers **Undo import** only before later activity, sharing or changes. Confirm to remove the imported records, with any later update from v1, while the project remains pristine. Choose the file again for a new preview afterward. Retiring v1, migrating hooks or old worktrees, and transferring operational authority to Next remain explicit operator tasks. Keep the original repository and backup intact, and use one active owning runtime per project.

### Bring in newer v1 records

If v1 changed after the import, export again and choose the new file under **Admin → Import from v1 → Bring in a newer export**, or ask DevOps to export and import the project again. The project can be shared and at work by now. The preview counts what is new, updated, kept and unchanged:

- A record that is new in v1 is added. New decisions always arrive as proposals.
- A record that changed in v1 is updated only if nobody changed it in Next. Otherwise Next's version is kept and listed. A decision you approved, rejected or retired is always kept.
- Nothing is deleted or added twice, and the same file again changes nothing. An export of another v1 project is refused.

Undo covers the whole import. A project that was still pristine can undo the import and its updates together. A project already in use has no undo, so read the preview first.

The server owner can do the same in a terminal on the server. The first command saves nothing and prints counts, never record text. The second imports exactly that preview:

```sh
./scripts/subfloor cli import-v1 PROJECT_ID knowledge.json
./scripts/subfloor cli import-v1 PROJECT_ID knowledge.json --confirm TOKEN
```

### Start without the old decisions

The server owner can remove the decisions an import brought, one project at a time, to start with none. The first command saves nothing and counts what would go. The second removes exactly that:

```sh
./scripts/subfloor cli clear-v1-decisions PROJECT_ID
./scripts/subfloor cli clear-v1-decisions PROJECT_ID --confirm TOKEN
```

- Only untouched v1 decisions still proposed or superseded can go. Approved, rejected or retired decisions stay, along with every decision made in Next.
- Streams, features, documents, flags, tasks and skills stay. That includes a doc named "V1 decision #…", which holds the full text of a decision over 16 KiB. The preview names these, so you can retire them in **Docs**.
- The feature each removed decision named in v1 is no longer linked by accepting it. Its number in Next isn't used again.
- Nothing counts as turned down, so what Jev learns from is unchanged.

There is no undo in Next. The decisions stay in v1, and a newer export doesn't bring them back. To propose them again, add `--decisions-again` to both `import-v1` steps. The last export file works too.

### Start without the old flags

The server owner can remove the flags an import brought too, one project at a time. Name the ones to keep by their number in Next. The first command saves nothing, counts what would go and lists the ones you keep. The second removes exactly that, with the same `--keep`:

```sh
./scripts/subfloor cli clear-v1-flags PROJECT_ID --keep 12,34
./scripts/subfloor cli clear-v1-flags PROJECT_ID --keep 12,34 --confirm TOKEN
```

- Every flag from v1 goes, open or resolved, also one you moved, resolved or added to in Next. The preview counts these.
- The flags you keep stay exactly as they are, and so does every flag made in Next. Leave `--keep` out to keep none from v1. A number the project doesn't have stops the command.
- Features, documents and everything else stay. That includes a doc named "V1 flag #…", which holds the full text of a flag over 16 KiB. The preview names these, so you can retire them in **Docs**.
- Remaining flags keep their numbers, and a removed one's number isn't used again. Work under way goes on, and the preview names its features.

There is no undo in Next. The flags stay in v1, and a newer export doesn't bring them back, so back up first if you may want them.

### Project skills

The export includes the skills your team wrote for the project, not the ones v1 shipped. They arrive switched off. Read each one under **Settings → Skills**, choose with **Edit** which roles it is for, and **Enable** it. A name is respelled when Next needs it, so `test_bench` becomes `test-bench`. A skill longer than 8 KiB is shortened and keeps its full text in a linked doc. One that looks like it holds a secret is left out and named in the preview: fix it in v1 and export again.

Conversations, sessions, old shell identities, jobs, wakes, operational settings, logins and credentials stay in the legacy archive. No legacy work is launched by the import. The [v1 transfer notes](research/v1-transfer.md) describe field mapping, supported backup shapes, validation limits and test evidence.
