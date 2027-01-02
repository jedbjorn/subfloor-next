# Getting started with Subfloor Next

Subfloor Next runs Codex, Claude Code and [OpenCode](models.md#configure-opencode) against Git repositories from a Linux host. The host owns the queue, database and conversation worktrees. Open the same workspace from the tray client, a browser or your phone on Tailscale. Closing a client leaves the work running.

Start with [two small projects](workspace.md#try-next-on-two-small-projects) on the Linux pilot. Try an Ask and a direct Quick fix, then configure a check and enable independent review when you're ready. The [delivery guide](delivery.md#delivery-defaults) explains how to grow into a Team sprint and Live drive.

[Download the Linux release](https://jedbjorn.github.io/subfloor-next/#download) · [Illustrated feature guide](https://jedbjorn.github.io/subfloor-next/guide/index.html) · [Desktop client](https://jedbjorn.github.io/subfloor-next/help/desktop.html)

## Workspace navigation

Select the Subfloor logo to [switch projects](workspace.md#switch-projects) and see which agents need you. The drawer also opens **Global settings** for appearance, chat history and connections. Project presets stay under **Settings**.

Page actions sit beside the title. Search appears below the centered tabs. Open the **Status** gauge beside **Check in** for your connection, model usage and the current repository. Where setup takes several steps, a circled **i** opens the matching section of this manual. For anything else, ask DevOps or ADM. Agents can look up the same procedures with the `subfloor_docs` tool or the `$subfloor-docs` skill.

For an illustrated overview of these and other workflows, open the [feature guide](https://jedbjorn.github.io/subfloor-next/guide/index.html).

## Run the app

Use a trusted Linux development server under a dedicated account. From a fresh clone, or an extracted release, run

```sh
./scripts/subfloor setup
```

Setup takes the machine from clean to the address to open, in one run: it installs what's missing (Tailscale included), builds, adds **Subfloor Next** to Applications when you have a desktop session on the machine (also when setup runs over SSH), starts the host and pairs it with your tailnet, asking the questions of `./scripts/subfloor cli tailnet`. Everything that needs root is asked for once, with one sudo password. Every machine is on the tailnet: if this one isn't connected yet, setup leaves the server running and its last line says to run `sudo tailscale up`, then setup again. The last line is always the address or `Issue: …`. Run it again after pulling new code: it rebuilds, restarts an older running build after asking and keeps the pairing and port. It never stops a service it can't identify as this checkout's own. One install per computer: setup refuses a second one and names where the first one is. Arch-based systems are tested; Debian, Ubuntu and Fedora package names are included. Flags, exit codes, port changes and removal are in [INSTALL.md](https://github.com/jedbjorn/subfloor-next/blob/main/INSTALL.md); tags and the access policy in [Tailscale](tailscale.md).

Setup doesn't install provider CLIs. Install a current CLI for each provider you intend to use, then sign in from **Settings → Connections**. The tray needs an AppIndicator-compatible desktop.

To use a release, download the [Linux archive and its checksum](https://jedbjorn.github.io/subfloor-next/#download). From the download directory, run `sha256sum -c subfloor-next-*.tar.gz.sha256`, extract the verified archive to a permanent directory and run setup there. To build without setup, use `scripts/build`, or `scripts/build --host-only` for a browser and CLI host.

### Install the regular launcher

From the extracted directory, run the command below. If you have an earlier Next installation, save any unsent drafts first. Install closes the matching tray, stops the idle local host and its private database, then updates the launcher. [Back up the stopped state](#updating-an-existing-subfloor-next-installation) before opening the new build.

```sh
./scripts/subfloor install
```

Open **Subfloor Next** from Applications or run `./scripts/subfloor desktop`. The local desktop launch starts a private PostgreSQL instance and the host. Closing the window hides it. Launching again shows it. See [the desktop guide](https://jedbjorn.github.io/subfloor-next/help/desktop.html) for switching servers or running a standalone client. You can also [update or remove the Applications entry](https://jedbjorn.github.io/subfloor-next/help/desktop.html#update-or-remove-an-applications-entry).

For browser use, run `./scripts/subfloor start` and open the link it prints. The link signs that browser in: it works once, within ten minutes, and the browser stays signed in. `./scripts/subfloor link` prints another. The local port is normally 39170. If another app already uses it at the first start, Subfloor takes the next free port and keeps it in `$SF_STATE/port`. Use `./scripts/subfloor status` to check your activity (`--json` for scripts) and `./scripts/subfloor stop` to stop the background host and its managed database. Keep the host awake during unattended work.

When the server restarts, updates, crashes or loses power, work goes on by itself after it starts again: chats, DevOps requests, background jobs, research, saved checks and reviewed work. A chat continues in its own provider session and first looks at what is already done; the reply says **Resumed after a restart**. Messages you sent meanwhile are delivered in order, and cancelled work stays cancelled. The same happens when a sleeping computer cost a turn its connection. Work that takes the server down three times in a row stops and says so. Setup makes Subfloor start with the computer, before anyone signs in (`--no-autostart` turns that off).

### Updating an existing Subfloor Next installation

**Upgrading from before 0.4.0-alpha.30 clears existing decisions once across all projects.** Save any you need in a document or backup before [updating the server](https://jedbjorn.github.io/subfloor-next/help/admin.html#update-this-server).

As server owner, run `./scripts/subfloor update` in the install or choose **Global settings → Server → Update**. It keeps the server running while it prepares the new version, then backs up the database, restarts on the same ports and pairing and undoes the update if the new version does not answer. Add `--when-idle` to wait for running work. The steps below are for an install that predates the update command, or a separate `SF_DATABASE_URL`.

Keep the original host account, state, port, database settings and repository paths.

1. Save drafts and let work finish across all logins. Extract the new archive to a permanent directory and run `./scripts/subfloor install` there. It checks for the running app, stops the matching idle services and updates Applications. If work is pending, wait and retry. If the installer can’t verify the instance, follow its instructions. For a foreground `serve` process or a separate database, stop the host yourself when idle. Install leaves external databases alone.
2. Back up the entire `SF_STATE` directory while stopped, including its managed database, outputs and worktrees. Preserve the project repositories and the runtime account's provider configuration and session files. Keep the backup private and retain the same PostgreSQL major version for the managed database. For example, from the original server account, with the original `SF_STATE` exported if you customized it

   ```sh
   state_dir=${SF_STATE:-${XDG_STATE_HOME:-$HOME/.local/state}/subfloor-next}
   backup_dir="$HOME/subfloor-next-backup-$(date +%Y%m%d-%H%M%S)"
   mkdir -m 700 "$backup_dir"
   cp -a -- "$state_dir" "$backup_dir/state"
   ```

   If you configure a separate `SF_DATABASE_URL`, back up that dedicated database too. With its usual connection settings, use `pg_dump --format=custom --file="$backup_dir/database.dump" "$SF_DATABASE_URL"`. Check that your backups succeeded before starting the new version.
3. Open **Subfloor Next** from Applications or run `./scripts/subfloor start` for the browser. The first launch applies the database migrations. Reload old browser tabs and reconnect to the same server.
4. Check your projects, conversations and pending work. Existing global model presets from 0.2.0 become per-project presets for your existing memberships. New projects start with [each role's default models](models.md#the-default-models). Legacy named remote dev targets keep their saved check and require connection setup in **Admin → Server**. Review the environment before verifying work.

An older release requires its pre-upgrade state and database backup. This migration covers Subfloor Next data. To come from original Subfloor, see [bring a v1 project in](https://jedbjorn.github.io/subfloor-next/help/admin.html#bring-a-v1-project-in). Keep the original archive and move one project at a time.

## Connect accounts and collaborators

On the local server, choose **Check connections** on the welcome screen or **Settings → Connections** in a project. **Sign in** opens an official CLI in a local terminal. Complete sign-in there, then **Refresh**. See [account setup and separate profiles](https://jedbjorn.github.io/subfloor-next/help/tailscale.html#2-connect-people-to-the-server) for Claude Code and headless server setup.

On the server itself, the owner is whoever holds the token in `$SF_STATE/owner/token`, which only the server account can read and which is hidden from agent turns. `sf`, the scripts and the desktop client read it. A browser gets a cookie from the link instead, at an address of its own, `subfloor-….localhost`. To use the local app from another computer, forward the port with `ssh -L 39170:127.0.0.1:39170 SERVER` and open a link from `./scripts/subfloor link` there. If the browser cannot find the `.localhost` name (Safari may not), pair the server instead.

To connect remotely, [pair the server and configure private Serve](https://jedbjorn.github.io/subfloor-next/help/tailscale.html#2-connect-people-to-the-server). Use **Settings → Members → Invite member** to invite a collaborator's Tailscale login. The collaborator opens the server on an untagged device and chooses **Join project**. The server owner can help connect their own model accounts. Chat histories, viewing preferences, model presets and usage are private to each member in the app. Members do see [who decided, who changed a record and what is in progress](https://jedbjorn.github.io/subfloor-next/help/workspace.html#what-teammates-see). Project resources include shared settings, project rules, roadmap entries, flags and docs. Each member's decisions are their own: teammates read the lines by name, and only the owner's agents are given them. What every member's agents must follow is a project rule. **Save to Docs** publishes a copy of chat content to the project.

## Try it

1. Add a Git repository by absolute path on the server. **New project** creates a missing folder in an existing parent directory and makes an empty commit on `main`. Existing directories must be opened as repositories. If you need a Linux dev box, join it to your tailnet tagged `tag:sf-test`; the server owner can ask [DevOps](https://jedbjorn.github.io/subfloor-next/help/admin.html#give-devops-a-server-goal) for help even before this step.
2. Start in **Solo**. Ask DEV a read-only question or ask ADM to explain the dev environment. Tell DEV a project convention in chat. It is [recorded and in force at once](https://jedbjorn.github.io/subfloor-next/help/workspace.html#decisions-and-documents). Open **Decision recorded** under the reply to read or change it.
3. Choose **Build** to make a change. The first edit in a conversation starts a detached worktree from committed HEAD. Follow-ups use the same worktree, which [goes by itself](https://jedbjorn.github.io/subfloor-next/help/delivery.html#worktrees-go-by-themselves) after the merge. Uncommitted changes in the original checkout stay there. Tell DEV which subagents to use in chat. You can also let DEV [consult other models](https://jedbjorn.github.io/subfloor-next/help/models.html#consult-other-models-during-a-build). Ask runs commands and searches the web without changing files; Build adds edits. **Settings → General → Commands** picks **Approve for me** (risky commands come to **Check in**) or **Full access**. The host runs the saved verification. Several turns run at once, as the computer has room.
4. As a project admin, choose **Set up this project** in an ADM chat and tell ADM to find and prove the usual saved checks. Inspect the receipt. You can also configure verification under **Admin → Environments**. Local checks run in `/workspace` with system tools, a private home and temporary storage, and the server's network. For a Python project, try `python3 -B -m unittest discover`. For remote verification, pair a dedicated dev runner. See [Admin](https://jedbjorn.github.io/subfloor-next/help/admin.html).
5. Set **Quality** once in [Delivery defaults](https://jedbjorn.github.io/subfloor-next/help/delivery.html#delivery-defaults) for the workloads you want reviewed. For a single request you can change **Review & Live drive** in the composer. Live drive includes automatic repairs. If you need a saved scenario, choose **Open Admin**. Every implementation appears on **Sprints**.
6. Switch to **Small team** or **Large team** in **Settings → General** to add more seats and launch a full sprint. For a ready Roadmap feature, send [sprint. feature 42. go](https://jedbjorn.github.io/subfloor-next/help/delivery.html#start-a-sprint-from-chat) with its number in chat. You can also enter scope and acceptance criteria in **Start sprint**, or describe the work to a role in chat: its reply [opens the same form filled in](https://jedbjorn.github.io/subfloor-next/help/delivery.html#let-a-role-open-the-launch-form) and you press Start. With a saved check the default flow includes PLN planning, DEV, independent REV and PLN conclusion. REV can approve, request grouped repairs, stall or reject. A successful full sprint saves the frozen spec, project docs and private report. See [delivery](https://jedbjorn.github.io/subfloor-next/help/delivery.html#how-each-role-works).

   For larger changes, raise **DEV work units** from **Single unit** to a maximum of ten. PLN decides which investigations and edits belong together. Each unit that builds has its own checkout, check and review. Units that don't need each other [run side by side](https://jedbjorn.github.io/subfloor-next/help/delivery.html#side-by-side-on-one-branch), and REV then judges how they fit together. See [work units](https://jedbjorn.github.io/subfloor-next/help/delivery.html#split-a-larger-build-into-work-units).
7. Inspect **Review changes** or **Review run** for the patch, round-specific evidence and actual verdict. Check passed reflects the saved check on the assigned candidate. Review approved adds REV judgment. Sprint concluded includes PLN closeout. Take an approved result into a new local branch with the [Git bundle](https://jedbjorn.github.io/subfloor-next/help/delivery.html#take-an-approved-result-into-git), or download a patch and run `git apply --check` against its base. Decide separately whether to release the change.

Use **Roadmap** to create features, record acceptance criteria and link blockers. Your decisions for the card's stream follow it into a scoped chat or Team sprint. **Split stream** distributes cards across capabilities while keeping feature IDs. **Docs** stores Markdown and specs, including frozen copies from concluded sprints and editable successor drafts. A selected document opens in MD Converter as a styled document or deck. It uses locally bundled rendering with short-lived private Markdown files and independent user preferences. The settings under **Settings → General → Appearance → MD Converter** choose the profile and style. Chat Markdown always opens in the converter. **Flags** tracks issues and their resolution. Under **Settings → Skills**, project admins can assign procedures to everyone or individual members. Invoke an assigned skill by its dollar-prefixed name or let the context selector choose it. **Settings → General → Appearance** controls Light, Dark and System themes as well as independent Markdown reader preferences.

## Steer while work is running

Open your active conversation from Chats on the desktop or phone browser connected to the same server and identity. The composer displays **Live · Codex**, **Live · Claude Code** or **Live · OpenCode** when the provider is accepting input. Enter revised instructions and choose **Steer** (Enter). For a sprint, open its card under **Sprints** or choose **Steer DEV**. Live progress and receipts update across connected clients. On a small screen, Sprints is in the top navigation and Settings is under **More**.

Codex sends updates into the active turn. Claude Code and OpenCode interrupt the current response and continue in the same native session. Each receipt stays with the original run and, for reviewed work, the relevant DEV round. Provider acceptance confirms receipt. An accepted correction is supplied to independent REV. Inspect the final response and review to confirm the correction was applied.

When an update arrives too late for the answer, or the provider does not confirm it, the answer stays and the update opens one more turn in the same session. Its reply appears below the first.

| Receipt | Meaning |
| --- | --- |
| Queued for Codex | Subfloor has saved the update and will send it when the provider is ready. |
| Sending to Codex… | Dispatch has started. Subfloor is waiting for the provider to confirm receipt. |
| Accepted by Codex / Claude Code / OpenCode | The provider acknowledged the update. Accepted text joins later history of answered turns. |
| Not delivered | The turn ended before Subfloor could send the update. |
| Delivery unconfirmed | The provider connection or turn ended before Subfloor could establish delivery. Check the reply before resending. |

If the browser loses the submission response, check the transcript. If there is no receipt yet, retry the unchanged update in the same tab. Subfloor uses the original message ID to recover a submission that already reached the server.

**Not delivered** and **Delivery unconfirmed** stay with the original turn. Subfloor never resends them after the turn has ended. **Use as draft** copies the text into an empty composer for you to edit and send. It leaves existing drafts and uploads alone. Add files again yourself if needed. A files-only update has no text to recover.

If a turn ends while you are typing, the composer keeps your draft and asks whether to use it as the next message. If a different turn takes over, confirm **Use for this turn**. Queued and verification-stage work may have **Live input unavailable**. Model changes during active work apply to the next turn. Each update is limited to 16 KiB, with up to 64 updates and 64 KiB total per run. Use the conversation's **Cancel** control to stop the turn when needed.

The local CLI accepts the same live updates and prints the receipt. Use the IDs from `run` or `show`. Add `--round 2` to target the first repair, `--round 3` for the second and so on. From the second repair on, the round is required. Reuse the same message UUID when retrying a request with an uncertain response.

```sh
./scripts/subfloor cli show PROJECT_ID --conversation CONVERSATION_ID
./scripts/subfloor cli steer RUN_ID 'Use the smaller dataset' --id MESSAGE_UUID
./scripts/subfloor cli cancel RUN_ID
```

## Host configuration

Set variables before starting the host. Restart when idle to change them.

| Variable | Default and purpose |
| --- | --- |
| `SF_STATE` | `$XDG_STATE_HOME/subfloor-next` or `~/.local/state/subfloor-next`. Private, mode 0700, outside project checkouts. |
| `SF_PORT` | `39170` on IPv4 loopback, or the port stored in `$SF_STATE/port` when 39170 was taken at the first start. Setting it overrides both. |
| `SF_CLAUDE`, `SF_CODEX` | `claude` and `codex` on the host PATH. Use an absolute path for another installation. |
| `SF_OPENCODE` | Unset by default: the host finds `opencode` on PATH or in `~/.opencode/bin`. Set an absolute path to use another standalone executable, or `off` to hide OpenCode. [Add an AI provider key and its models in the vault](https://jedbjorn.github.io/subfloor-next/help/models.html#configure-opencode). Each person adds their own. |
| `SF_ALLOW_HARNESS_UPDATES`, `SF_STARTUP_HARNESS_UPDATES` | Unset by default. Server owner opt-in for [native CLI updates when idle](https://jedbjorn.github.io/subfloor-next/help/models.html#update-a-shared-cli). |
| `SF_GH` | `/usr/bin/gh` for optional GitHub reads. Use a trusted GitHub CLI belonging to the server owner. |
| `SF_GITHUB_EVENTS_CONFIG` | Optional absolute path to the owner’s private [GitHub App webhook profile](https://jedbjorn.github.io/subfloor-next/help/delivery.html#respond-to-events-from-github). Enable individual projects separately. |
| `SF_NTFY_CONFIG` | Optional absolute path to the owner’s private [ntfy profile](https://jedbjorn.github.io/subfloor-next/help/delivery.html#get-a-private-ntfy-alert). Enable delivery per project. |
| `SF_MODEL`, `SF_EFFORT` | Fill in a Codex choice that leaves its model or effort open. |
| `SF_DEFAULT_LEADS` | `roles`: a role without a preset runs on [its default models](https://jedbjorn.github.io/subfloor-next/help/models.html#the-default-models). `host`: on Codex with the two settings above. |
| `SF_TIMEOUT` | 7200 seconds. After this long without a sign of progress a chat says so. The work goes on; no clock ends it. |
| `SF_DATABASE_URL` | Optional dedicated local PostgreSQL database. The daemon applies migrations at startup. |
| `SF_TAILNET_HOST`, `SF_OWNER` | Optional managed Serve hostname and human Tailscale owner login. See [Tailscale](https://jedbjorn.github.io/subfloor-next/help/tailscale.html). |
| `SUBFLOOR_URL` | Optional loopback HTTP or trusted HTTPS origin for launching the desktop client. |

The default PostgreSQL database uses a private Unix socket. Diagnostic logs are in `$SF_STATE/daemon.log` and `$SF_STATE/postgres.log`.

### Boundaries

- Trust everyone who can use the shared development account. Project roles, private profile directories and worktrees delimit application access and edits. The provider processes share the underlying server OS account. Ordinary Codex runs use its native sandbox (none in **Full access**) and can read files accessible to that account, except what every Codex, Claude Code and OpenCode run has hidden in both command modes: the Codex and Claude Code sign-ins (each of the two keeps its own), the GitHub CLI sign-in, SSH private key files, GPG keys, cloud sign-ins, password and publish credential files, the vault key, the database socket, the owner token, browser profiles, Tailscale's control socket and other members' profiles (see [command access](https://jedbjorn.github.io/subfloor-next/help/models.html#command-access)). Reaching a loopback port gives an agent nothing: the app refuses it without the token. That is a limit on access, not a separate account. Code an agent runs can still change files this account later runs, such as shell startup files or this checkout, and it can use your SSH agent, so give it no key that signs in to this server or to one of your own tagged devices. Independent review, planning and reports run commands in a copy of their own; what they judge stays read-only. Keep sensitive unrelated data and production credentials away from that account. For remote user access, use the private Tailscale Serve proxy port and invitation checks described in [Tailscale](https://jedbjorn.github.io/subfloor-next/help/tailscale.html).
- Native provider sessions persist in the CLI configuration directories on the server, separately from the Subfloor conversation record. Lead switches can share saved chat context with another selected provider. Review the [model settings](https://jedbjorn.github.io/subfloor-next/help/models.html) before authorizing fallback or a handoff.
- Feature context includes saved scope and acceptance criteria, up to 20 related flags or blockers, and up to eight active specs within a combined 32 KiB text allowance. Frozen and retired specs stay historical. Agents [look up the rest of the project's records](https://jedbjorn.github.io/subfloor-next/help/workspace.html#what-agents-read-and-change) themselves. Reviewed work gives its agents every linked active spec and decision: what does not fit the prompt arrives as a file. A fixed 256 KiB history budget separately limits handoff text.
- The reader sanitizes Markdown and sandboxes self-contained interactive HTML decks with network fetches disabled. Images and videos expire after 72 hours, Markdown and decks after seven days; files of work on a feature [stay until that work is done](delivery.md#evidence-of-a-feature). Keep selected finished outputs privately for longer. The report can save available proofs in your own offline copy. The host caps a Markdown file at 1 MiB and all stored output data at 10 GB, including at most 5 GB kept. The owner changes the last two in **Global settings → Server**. Expiry preserves the run summary.
- The board, timing receipts, private report and project resources reside on the server that owns the project. Moving or switching a client leaves the queue and worktrees on that server. Patches and history persist, and the server [clears worktrees away](https://jedbjorn.github.io/subfloor-next/help/delivery.html#worktrees-go-by-themselves) after a merge or seven days without a turn. Inspect the exported patch or approved Git bundle. With GitHub connected, Subfloor can open a draft PR on an `sf/` branch before review and [merge it when authorized](delivery.md#merge-a-pull-request-subfloor-opened). Ask DEV or PLN to [prepare a signed GitHub release](delivery.md#make-a-release) from a merged commit. Keep production access outside Subfloor.

## Release scope

Use this beta with trusted collaborators and dev-only targets. The automated checks use local fixtures and installed CLIs with scripted answers. The sample report shows actual local interaction and Firefox proof with scripted model decisions. The [Mac client](https://jedbjorn.github.io/subfloor-next/help/desktop.html#mac) builds from source on Apple silicon and connects to the Linux server. A native Windows client remains planned. Validate your own dev boxes, tailnet routes and provider accounts before relying on them. Keep production credentials and deployment authority in separate tooling.

## CLI and checks

```sh
./scripts/subfloor cli docs
./scripts/subfloor cli docs "live drive"
./scripts/subfloor cli projects
./scripts/subfloor cli admin PROJECT_ID 'Where do we verify this project?'
./scripts/subfloor cli run PROJECT_ID ask 'Explain the entry point'
./scripts/subfloor cli show PROJECT_ID --conversation CONVERSATION_ID
./scripts/subfloor cli patch RUN_ID > change.patch
./scripts/subfloor cli report RUN_ID --output sprint-report.html
./scripts/subfloor cli timing PROJECT_ID
./scripts/subfloor cli usage --refresh
./scripts/sc job list --project PROJECT_ID
```

The docs command works offline. Other server commands use the local API with the owner token, so run them as the server account. In chat, use [the shared docs skill](https://jedbjorn.github.io/subfloor-next/help/workspace.html#ask-an-agent-to-use-the-docs) for an exact section or setup advice. See [delivery commands](https://jedbjorn.github.io/subfloor-next/help/delivery.html#local-server-cli), [job subcommands](https://jedbjorn.github.io/subfloor-next/help/jobs.html) and [the client contract](https://jedbjorn.github.io/subfloor-next/help/api.html).

From the source checkout, use `source scripts/env` to pick up a checkout-local Rust toolchain if present. Run `cargo test --locked`, `npm --prefix web test` and `cargo test --locked --manifest-path desktop/Cargo.toml --features custom-protocol`. The `tests/cli-continuity.py` and `tests/claude-continuity.py` scripts exercise installed CLIs against loopback-only fake providers. After building, `python3 tests/integration.py --browser` runs database, process, API and Chromium tests on disposable data using deterministic Codex and Claude fixtures. It needs FFmpeg, Python 3 and Chromium. Set `CHROMIUM` to its executable as needed. `python3 tests/integration.py --native-steering` exercises native adapters against local fake endpoints. These checks use no paid model calls. `tests/scenes.py` lists every suite and what it needs. Five scripts use a real provider on a server of their own, which they delete: `tests/live_claude.py` runs smoke turns on Claude Code, `tests/live_opencode.py` runs turns on OpenCode with the key in `SF_LIVE_OPENCODE_KEY`, `tests/live_codex.py` checks dynamic tool calls on Codex, `tests/live_research.py` runs one research turn on Claude Sonnet or OpenCode Flash, and `tests/live_position.py` times closing turns and checks what "continue" opens on Claude Code. The separate `tests/upgrade.py PREVIOUS.tar.gz [CANDIDATE.tar.gz]` exercises data migration with a disposable copy of a previous archive. For development only, `./scripts/subfloor trial [start|stop|status|cli|desktop]` runs a scratch server with its own state beside the real one; it is not a second install.

See [desktop packaging](https://jedbjorn.github.io/subfloor-next/help/desktop.html#build-and-package). `scripts/release/build` makes the Linux bundle in `dist/`, and `scripts/release/test-all` runs every suite. [Releasing](https://github.com/jedbjorn/subfloor-next/tree/main/scripts/release) has the steps of a release.

### Check documentation

The canonical destination is set in `docs/site-url.txt`. From a source checkout with the web dependencies available, generate the offline feature guide and validate the documentation links and static preview.

```sh
node scripts/feature-guide.mjs
node scripts/docs-site.mjs
node tests/docs-site.mjs
node tests/guide.mjs
```

The preview lives in `dist/docs-site/`. The site checks validate public Pages paths and anchors against the generated static pages. The Linux archive includes a standalone copy of the illustrated guide in `docs/feature-guide.html`.
