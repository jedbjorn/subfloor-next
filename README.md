# Subfloor Next

Subfloor Next runs Codex, Claude Code and [manually configured OpenCode](https://github.com/jedbjorn/subfloor-next/blob/main/docs/models.md#configure-opencode) against Git repositories from a Linux host. The host owns the queue, database and conversation worktrees. Open the same workspace from the tray client, a browser or your phone on Tailscale. Closing a client leaves the work running.

[Documentation](https://github.com/jedbjorn/subfloor-next/blob/main/docs/README.md) · [Linux release](https://github.com/jedbjorn/subfloor-next/releases/latest) · [Requirements](https://github.com/jedbjorn/subfloor-next/blob/main/docs/requirements.md) · [Verification](https://github.com/jedbjorn/subfloor-next/blob/main/docs/verification.md)

## 0.3.2 · GitHub documentation

Open **Docs** beside a feature to jump to its manual on GitHub. Sign in with an account that can read this repository. Agents can still look up the same sections offline with `sf docs`.

### Workspace navigation

Select the Subfloor logo to [switch projects](https://github.com/jedbjorn/subfloor-next/blob/main/docs/workspace.md#switch-projects) and see which agents need you. The drawer also opens **Global settings** for appearance, chat history and connections. Project presets stay under **Settings**.

Page actions sit beside the title. Search appears below the centered tabs. Open the **Status** gauge beside **Check in** for your connection, model usage and the current repository.

**Linux pilot.** First time here? From the extracted archive, run `./scripts/subfloor trial desktop` to open a separate [tray app](https://github.com/jedbjorn/subfloor-next/blob/main/desktop/README.md#try-the-linux-app). This Linux package also includes the regular host, tray client and CLI. [Try two small projects](https://github.com/jedbjorn/subfloor-next/blob/main/docs/workspace.md#try-next-on-two-small-projects), then [switch an existing project](https://github.com/jedbjorn/subfloor-next/blob/main/docs/workspace.md#switch-an-existing-project) when you’re ready. Dev environments and add-ons are best validated with the actual tools those projects use. Native Windows and macOS clients come later.

[Feature guide](https://github.com/jedbjorn/subfloor-next/blob/main/docs/README.md) · [Sprint report example](https://github.com/jedbjorn/subfloor-next/releases/latest/download/sprint-sample.html) · [Operator checklist](https://github.com/jedbjorn/subfloor-next/blob/main/docs/requirements.md) · [Linux test results](https://github.com/jedbjorn/subfloor-next/blob/main/docs/verification.md#linux-test-results) · [Verification details](https://github.com/jedbjorn/subfloor-next/blob/main/docs/verification.md) · [How Subfloor should feel](https://github.com/jedbjorn/subfloor-next/blob/main/docs/interaction-posture.md) · [Feature help](https://github.com/jedbjorn/subfloor-next/blob/main/docs/workspace.md)

- **[Project delivery defaults](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#delivery-defaults)** let you set Quality once. Choose a quick or medium Build, type the goal and send. Your choices follow your account across devices.
- **[DevOps and project Admin](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md)** handle server enrollment, project requests and dev setup from chat or CLI. The host checks a proposed configuration before activation.
- **Reviewed delivery** brings optional independent REV to everyday Build and full PLN → DEV → REV → PLN Team sprints. Requested medium and high findings are repaired in bounded follow-ups. A successful full sprint produces project docs, frozen spec and a private printable report. [Delivery guide](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md) · [Progress board](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/progress-board.png)
- **Optional GitHub checks** compare a PR with the exact reviewed tree and base. [Choose Off, Advisory or Required CI](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#check-a-github-pull-request). GitHub handles approvals and merge permissions. After integration, [verify the exact committed revision on dev](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#verify-the-integrated-commit-on-dev) and record what you plan to release.
- **[Dependency maintenance](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#maintain-dependencies-across-projects)** lets the server owner track Dependabot across projects, choose one DEV model and request a reviewed fix or [verify a supported npm PR](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#verify-a-dependabot-pr) on dev. Scan on demand or opt into [signed event imports](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#respond-to-events-from-github) from an existing receiver. Opt into [private ntfy links](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#get-a-private-ntfy-alert) for the paired owner. Integration and deployment stay with the operator.
- **Document history** lets you recover earlier saves. An optional [spec consultation](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#review-a-spec-or-recover-an-edit) asks REV about one exact saved revision before implementation.
- **[Roadmap streams](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#keep-roadmap-streams-specific)** suggest specific matches when you add a card. In Team, ask PLN to propose how to split a crowded stream, then edit the moves before applying them.
- **[Optional named checks](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md#run-several-checks-on-one-candidate)** show what ran on each candidate. Compare the [original and repaired results](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/checks-build.png) in Review or in the sprint report. A single check still works.
- **Live drive** exercises the exact running candidate on its dev target, with an observed transcript and optional captured media. A fixable failure goes back to DEV for automatic repair and a fresh drive. [Sample report](https://github.com/jedbjorn/subfloor-next/releases/latest/download/sprint-sample.html)
- **Progress and timing** shows actual completed steps for mini-sprints and sprints, private execution time, estimated finish windows and estimate-vs-actual comparisons. [Timing preview](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/progress-timing.png)
- **[Check in](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#check-in-across-projects)** shows your agents across projects. [Answer a live question](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#answer-a-live-question) on your phone, steer ongoing work or inspect a stopped assignment. The panel itself uses no model turns.
- **MD Converter** restores the original styled Document and Deck reader for project Markdown and chat files, with per-user preferences. [Document preview](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/converter-doc.png)
- **Slides and videos** use on-demand `$make-presentation` and `$make-video` skills and a local helper for packing [offline decks and clips](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#create-a-presentation-or-video). [Example](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/media-clip.png)
- **Transfer from v1** previews and imports selected project knowledge from a reviewed export of a completed backup. [Transfer guide](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md#transfer-v1-project-knowledge)
- **Live steering** sends corrections to a running agent from chat, a sprint or the server CLI. Delivery receipts show which updates reached the agent. [Desktop preview](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/steering.png) · [Phone preview](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/phone-steer.png)
- **Multiple servers** can be saved and selected from the desktop server switcher. Invite collaborators to individual projects and connect separate provider profiles. See [desktop](https://github.com/jedbjorn/subfloor-next/blob/main/desktop/README.md) and [Tailscale setup](https://github.com/jedbjorn/subfloor-next/blob/main/docs/tailscale.md).
- **Admin** manages local, libvirt and Tailscale dev environments, shared machines, verification commands and [versioned add-ons](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md#test-a-shared-setup). Test PostgreSQL or PM2 setup once and see which projects share the result. [Request a dev machine](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md#request-a-dev-machine) as a project admin without changing the current target. The server owner can see work across projects and pause new assignments while a machine is being serviced. See [project administration](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md) and [terminal commands](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md#use-admin-from-the-server-terminal).
- **Model presets** belong to each user and project. In **Settings → Model presets → Suggested presets**, preview all four workloads across DEV, PLN, REV and ADM. Fill only missing choices with Codex, Claude Code or both. An optional 90% reserve can switch the next lead when the alternate provider has suitable capacity. Opt in to [follow a compatible model](https://github.com/jedbjorn/subfloor-next/blob/main/docs/models.md#follow-the-latest-compatible-model) on the next Codex refresh.
- **Background jobs** run long checks from immutable Git tree snapshots on the host. An unreviewed Codex build or sprint can request a single continuation after its jobs settle. See [jobs](https://github.com/jedbjorn/subfloor-next/blob/main/docs/jobs.md).

## Run the app

Use a trusted Linux development server under a dedicated account. The host needs Git, PostgreSQL tools (`initdb`, `pg_ctl`, `pg_isready`, `psql`), curl, Python 3.9+, Bubblewrap with user namespaces and a current CLI for each provider you intend to use. The Linux client needs GTK 3, WebKitGTK 4.1 and an AppIndicator-compatible desktop for the tray.

Download the [Linux archive and its checksum](https://github.com/jedbjorn/subfloor-next/releases/latest). From the download directory, run `sha256sum -c subfloor-next-*.tar.gz.sha256`, then extract the verified archive to a permanent directory. You can also build from the source checkout using stable Rust, Node 22.13+ and npm with `scripts/build` for the whole application or `scripts/build --host-only` for a browser and CLI host.

**Try it alongside another installation**

```sh
./scripts/subfloor trial desktop
```

For a separate application menu entry, run `./scripts/subfloor trial install` once. Open **Subfloor Next Trial** from Applications. It starts the trial host if needed and restores the trial window on repeat launch. The [trial tray](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/desktop-kde-trial.png) has a mint top tile. The [regular tray](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/desktop-kde-regular.png) is blue. Both can run together. An amber dot means **Action needed**. Choose **Check in** in the tray to [see waiting questions](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/desktop-trial-check-in.png). Quit closes that client. The host keeps running until you stop it.

You can also use the trial in a browser and check its status from a terminal.

```sh
./scripts/subfloor trial
./scripts/subfloor trial status
./scripts/subfloor trial cli questions
# When your trial work is idle
./scripts/subfloor trial stop
```

Use the printed loopback address, normally `http://127.0.0.1:39171`. The trial keeps its own managed database and app state in `${XDG_STATE_HOME:-$HOME/.local/state}/subfloor-next-trial`. Starting the trial again keeps your work. If the port is occupied, set `SF_TRIAL_PORT` to an unused port from 1024 through 65535 on each trial command, including install. Keep 39170 and your regular server’s port free for the regular installation. The separate trial launcher remembers the port and state location.

This is a second local server. Tasks still use your files and provider accounts. Use a separate clone or a project idle in the original runtime. Only give the trial access to a dev environment you want to use. Ordinary CLI and desktop commands still target their configured server. Run `./scripts/subfloor trial cli COMMAND` from the same build for [live replies](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#answer-a-live-question), jobs and other trial work. It checks the running trial first.

**Update an existing trial**

Save drafts and let trial work finish. From the **new** directory, keep the same `XDG_STATE_HOME` and any `SF_TRIAL_PORT` setting. Install closes the trial tray, stops its idle host and private database, and updates the trial launcher. Your regular server keeps running.

```sh
./scripts/subfloor trial install &&
  backup_dir="$HOME/subfloor-trial-backup-$(date +%Y%m%d-%H%M%S)" &&
  mkdir -m 700 "$backup_dir" &&
  cp -a -- "${XDG_STATE_HOME:-$HOME/.local/state}/subfloor-next-trial" "$backup_dir/state"
```

Check the copy before continuing. Keep your repositories and provider configuration at the original paths. Open **Subfloor Next Trial** from Applications or run `./scripts/subfloor trial desktop`. The first launch upgrades the managed database. Reload any old browser tabs. To roll back, first stop the newer trial, preserve its state elsewhere and restore the whole cold backup at the original path before opening the earlier build.

**Keep using a trial project**

Run the trial command again for the same projects. To make this state your regular Next server instead, wait for the trial queue and jobs to finish and quit the trial tray app. Use the same installation, state location and port. Back up the stopped trial first.

```sh
./scripts/subfloor trial stop
export SF_STATE="${XDG_STATE_HOME:-$HOME/.local/state}/subfloor-next-trial"
export SF_PORT="${SF_TRIAL_PORT:-39171}"
unset SF_DATABASE_URL SF_WEB SF_TAILNET_HOST SF_OWNER SUBFLOOR_URL
unset SF_ALLOW_HARNESS_UPDATES SF_STARTUP_HARNESS_UPDATES SF_GITHUB_EVENTS_CONFIG SF_NTFY_CONFIG
backup_dir="$HOME/subfloor-trial-backup-$(date +%Y%m%d-%H%M%S)"
mkdir -m 700 "$backup_dir" && cp -a -- "$SF_STATE" "$backup_dir/state"
```

Confirm the stop and copy both succeeded and the backup contains the expected projects and managed database. From the same shell, run

```sh
./scripts/subfloor start
```

A successful regular start retires trial mode for that directory. Regular server settings take effect again, including integrations you configure. Keep the chosen `SF_STATE` and `SF_PORT` in the environment of the server, CLI and desktop launcher for this installation. A desktop started from an app menu can have a different environment from a terminal. Confirm its server address. The two servers’ projects stay separate. Use the regular stop and backup instructions from now on. To run a fresh trial later, choose another absolute `XDG_STATE_HOME`. [Remove the **Subfloor Next Trial** entry](https://github.com/jedbjorn/subfloor-next/blob/main/desktop/README.md#update-or-remove-an-applications-entry) when you finish the switch.

**Install the regular launcher**

From the extracted directory, run the command below. If you have an earlier Next installation, save any unsent drafts first. Install closes the matching tray, stops the idle local host and its private database, then updates the launcher. [Back up the stopped state](#updating-an-existing-subfloor-next-installation) before opening the new build.

```sh
./scripts/subfloor install
```

Open **Subfloor Next** from Applications or run `./scripts/subfloor desktop`. The local desktop launch starts a private PostgreSQL instance and the host. Closing the window hides it. Launching again shows it. See [the desktop guide](https://github.com/jedbjorn/subfloor-next/blob/main/desktop/README.md) for switching servers or running a standalone client. You can also [update or remove the Applications entry](https://github.com/jedbjorn/subfloor-next/blob/main/desktop/README.md#update-or-remove-an-applications-entry).

For browser use, run `./scripts/subfloor start` and open the printed address, normally `http://127.0.0.1:39170`. Use `./scripts/subfloor status` to check your operator activity and `./scripts/subfloor stop` to stop the background host and its managed database. Keep the host awake during unattended work. Restart marks interrupted turns and jobs for inspection and resumes queued work.

### Updating an existing Subfloor Next installation

Keep the original host account, state, port, database settings and repository paths. Keep each independent local server on its own `SF_STATE` and `SF_PORT`.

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
4. Check your projects, conversations, decisions and pending work. Existing global model presets from 0.2.0 become per-project presets for your existing memberships. New projects start with host defaults. Legacy named remote dev targets keep their saved check and require connection setup in **Admin → Server**. Review the environment before verifying work.

An older release requires its pre-upgrade state and database backup. This migration covers Subfloor Next data. Original Subfloor v1 users can transfer project knowledge into an empty Next project through **Admin → Import from v1**. See [the transfer procedure](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md#transfer-v1-project-knowledge). Preserve the original archive and explicitly manage its runtime ownership while transferring one project at a time.

## Connect accounts and collaborators

On the local server, choose **Check connections** on the welcome screen or **Settings → Connections** in a project. **Sign in** opens an official CLI in a local terminal. Complete sign-in there, then **Refresh**. See [account setup and separate profiles](https://github.com/jedbjorn/subfloor-next/blob/main/docs/tailscale.md#2-connect-people-to-the-server) for Claude Code and headless server setup.

The local loopback connection acts as the server owner. To connect remotely, [pair the server and configure private Serve](https://github.com/jedbjorn/subfloor-next/blob/main/docs/tailscale.md#2-connect-people-to-the-server). Use **Settings → Members → Invite member** to invite a collaborator's Tailscale login. The collaborator opens the server on an untagged device and chooses **Join project**. The server owner can help connect their own model accounts. Chat histories, viewing preferences, model presets and usage are private to each member in the app. Project resources include shared settings, decisions, roadmap entries, flags and docs. User proposals enter agent context once an admin accepts them. **Save to Docs** publishes a copy of chat content to the project.

## Try it

1. Add a Git repository by absolute path on the server. **New project** creates a missing folder in an existing parent directory and makes an empty commit on `main`. Existing directories must be opened as repositories. If you need a Linux dev machine, the server owner can ask [DevOps](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md#give-devops-a-server-goal) for help even before this step.
2. Start in **Solo**. Ask DEV a read-only question or ask ADM to explain the dev environment. In **Decisions**, record a convention for later turns.
3. Choose **Build** to make a change. The first edit in a conversation starts a detached worktree from committed HEAD. Follow-ups use the same worktree. Uncommitted changes in the original checkout stay there. Codex uses its native sandbox and can use up to five concurrent native helpers when the CLI supports them. For one Build you can instead allow [up to five focused consultations](https://github.com/jedbjorn/subfloor-next/blob/main/docs/models.md#consult-other-models-during-a-build) with your chosen Codex and Claude Code presets. Claude Code Ask supports Read, Glob and Grep. Build adds Edit and Write. The host runs the saved verification for both leads. The host runs one lead turn at a time.
4. As a project admin, choose **Set up dev** and tell ADM to find and prove the usual project checks. Inspect the receipt. You can also configure verification under **Admin → Environments**. Local checks run in `/workspace` with system tools, a private home and temporary storage, and isolated loopback networking. For a Python project, try `python3 -B -m unittest discover`. For remote verification, pair a dedicated dev runner. See [Admin](https://github.com/jedbjorn/subfloor-next/blob/main/docs/admin.md).
5. Set **Quality** once in [Delivery defaults](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#delivery-defaults) for the workloads you want reviewed. For a single request you can change **Review & Live drive** in the composer. Live drive includes automatic repairs. If you need a saved scenario, choose **Open Admin**. Quick and medium implementations appear as mini-sprints on **Sprints**.
6. Switch to **Team** in **Settings → General** to add PLN and REV chats and launch a full sprint. For a ready Roadmap feature, send [sprint. feature 42. go](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#start-a-sprint-from-chat) with its number in chat. You can also enter scope and acceptance criteria in **Start sprint**. With a saved check the default flow includes PLN planning, DEV, independent REV and PLN conclusion. REV can approve, request grouped repairs, stall or reject. A successful full sprint saves the frozen spec, project docs and private report. See [delivery](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#how-each-role-works).

   For larger changes, raise **DEV work units** from **Single unit** to a maximum of five. PLN decides which investigations and edits belong together. Each unit waits for its prerequisites, works on the same candidate and records a result. REV judges the combined change. The sprint still has one repair allowance. See [work units](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#split-a-larger-build-into-work-units).
7. Inspect **Review changes** or **Review run** for the patch, round-specific evidence and actual verdict. Check passed reflects the saved check on the assigned candidate. Review approved adds REV judgment. Sprint concluded includes PLN closeout. Take an approved result into a new local branch with the [Git bundle](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#take-an-approved-result-into-git), or download a patch and run `git apply --check` against its base. Decide separately whether to release the change.

Use **Roadmap** to create features, record acceptance criteria, link decisions and blockers, then open a scoped chat or start a Team sprint from the card. **Split stream** distributes cards across capabilities while keeping feature IDs. **Docs** stores Markdown and specs, including frozen copies from concluded sprints and editable successor drafts. **Open in MD Converter** displays a styled document or deck. It uses locally bundled rendering with short-lived private Markdown files and independent user preferences. The settings under **Settings → General → Appearance → MD Converter** choose the profile, style and whether chat Markdown opens directly in the converter. **Flags** tracks issues and their resolution. Under **Settings → Skills**, project admins can assign procedures to everyone or individual members. Invoke an assigned skill by its dollar-prefixed name or let the context selector choose it. **Settings → General → Appearance** controls Light, Dark and System themes as well as independent Markdown reader preferences.

## Steer while work is running

Open your active conversation from Chats on the desktop or phone browser connected to the same server and identity. The composer displays **Live · Codex**, **Live · Claude Code** or **Live · OpenCode** when the provider is accepting input. Enter revised instructions and choose **Steer** (Enter). For a sprint, open its card under **Sprints** or choose **Steer DEV**. Live progress and receipts update across connected clients. On a small screen, Sprints is in the top navigation and Settings is under **More**.

Codex sends updates into the active turn. Claude Code and OpenCode interrupt the current response and continue in the same native session. Each uses a delivery receipt attached to the original Subfloor run and actual DEV round for a reviewed build or sprint. Provider acceptance confirms receipt. An accepted correction is supplied to independent REV. Inspect the final response and review to confirm the correction was applied.

| Receipt | Meaning |
| --- | --- |
| Waiting to send / Sending… | Subfloor queued the update or is awaiting the provider. |
| Accepted by Codex / Claude Code / OpenCode | The provider acknowledged the update. Accepted text joins later history of answered turns. |
| Not delivered | The update was rejected or the turn closed before dispatch. |
| Delivery unconfirmed | The provider connection or turn ended before Subfloor could establish delivery. Check the reply before resending. |

Use **Use as draft** on a failed or unconfirmed update to recover the text. If a turn ends while you are typing, the composer keeps your draft and asks whether to use it as the next message. If a different turn takes over, confirm **Use for this turn**. Queued and verification-stage work may have **Live input unavailable**. Model changes during active work apply to the next turn. Each update is limited to 16 KiB, with up to 64 updates and 64 KiB total per run. Use the conversation's **Cancel** control to stop the turn when needed.

The local CLI accepts the same live updates and prints the receipt. Use the IDs from `run` or `show`. Add `--round 2` to target the first repair and `--round 3` for the second repair. Repairs with two authorized follow-ups require the round. Reuse the same message UUID when retrying a request with an uncertain response.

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
| `SF_PORT` | `39170` on IPv4 loopback. |
| `SF_CLAUDE`, `SF_CODEX` | `claude` and `codex` on the host PATH. Use an absolute path for another installation. |
| `SF_OPENCODE` | Optional absolute path to the standalone Linux executable. [Supply compatible account settings and models](https://github.com/jedbjorn/subfloor-next/blob/main/docs/models.md#configure-opencode) per member. |
| `SF_ALLOW_HARNESS_UPDATES`, `SF_STARTUP_HARNESS_UPDATES` | Unset by default. Server owner opt-in for [native CLI updates when idle](https://github.com/jedbjorn/subfloor-next/blob/main/docs/models.md#update-a-shared-cli). |
| `SF_GH` | `/usr/bin/gh` for optional GitHub reads. Use a trusted GitHub CLI belonging to the server owner. |
| `SF_GITHUB_EVENTS_CONFIG` | Optional absolute path to the owner’s private [GitHub App webhook profile](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#respond-to-events-from-github). Enable individual projects separately. |
| `SF_NTFY_CONFIG` | Optional absolute path to the owner’s private [ntfy profile](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#get-a-private-ntfy-alert). Enable delivery per project. |
| `SF_MODEL`, `SF_EFFORT` | Codex lead defaults. Set an available model ID and effort such as `xhigh` to override. |
| `SF_TIMEOUT` | 3600 seconds per assignment including verification. |
| `SF_DATABASE_URL` | Optional dedicated local PostgreSQL database. The daemon applies migrations at startup. |
| `SF_TAILNET_HOST`, `SF_OWNER` | Optional managed Serve hostname and human Tailscale owner login. See [Tailscale](https://github.com/jedbjorn/subfloor-next/blob/main/docs/tailscale.md). |
| `SUBFLOOR_URL` | Optional loopback HTTP or trusted HTTPS origin for launching the desktop client. |

The default PostgreSQL database uses a private Unix socket. Diagnostic logs are in `$SF_STATE/daemon.log` and `$SF_STATE/postgres.log`.

### Boundaries

- Trust everyone who can connect to the loopback port or use the shared development account. Project roles, private profile directories and worktrees delimit application access and edits. The provider processes share the underlying server OS account. Ordinary Codex runs use its native sandbox and can read files accessible to that account. Independent review and planner use separate read-only inspection tools. Keep sensitive unrelated data and production credentials away from that account. For remote user access, use the private Tailscale Serve socket and invitation checks described in [Tailscale](https://github.com/jedbjorn/subfloor-next/blob/main/docs/tailscale.md).
- Native provider sessions persist in the CLI configuration directories on the server, separately from the Subfloor conversation record. Lead switches can share saved chat context with another selected provider. Review the [model settings](https://github.com/jedbjorn/subfloor-next/blob/main/docs/models.md) before authorizing fallback or a handoff.
- Feature context includes saved scope and acceptance criteria, up to 20 related flags or blockers, and up to eight active specs within a combined 32 KiB text allowance. Frozen and retired specs stay historical. Reviewed work requires all linked active specs and active linked decisions to fit the context budget. Narrow the feature if the launch rejects it. The history budget separately limits handoff text.
- The reader sanitizes Markdown and sandboxes self-contained interactive HTML decks with network fetches disabled. Images and videos expire after 24 hours, Markdown and decks after seven days. Keep selected finished outputs privately for longer. Live drive proof always expires. The report can save available proofs in an operator-owned offline copy. The host caps published outputs at 24 files and 64 MiB per turn, 32 MiB per file, 1 MiB per Markdown file and 1 GiB of stored output data, including at most 256 MiB kept. Expiry preserves the run summary.
- The board, timing receipts, private report and project resources reside on the server that owns the project. Moving or switching a client leaves the queue and worktrees on that server. Conversation worktrees, patches and history persist. Retain wanted changes before retiring any worktree using Git. Inspect the exported patch or approved Git bundle. Use separate tooling for merges, pushes, GitHub PRs and releases. Keep production access outside Subfloor.

## Release scope

Use this Linux MVP with trusted collaborators and dev-only targets. The [verification record](https://github.com/jedbjorn/subfloor-next/blob/main/docs/verification.md) documents deterministic local fixtures and installed CLI checks with fake provider endpoints. The sample report shows actual local interaction and Firefox proof with scripted model decisions. Windows and macOS native clients and dev machines, live tailnet routes and real provider judgment on your project need their own validation. Keep production credentials and deploy authority in separate tooling. A real subscription pilot and longer-term PR orchestration, CI dispatch, automatic release, broader deployment and multi-server federation are separate capabilities.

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

The docs command works offline. Other server commands use the loopback operator API. In chat, use [the shared docs skill](https://github.com/jedbjorn/subfloor-next/blob/main/docs/workspace.md#ask-an-agent-to-use-the-docs) for an exact section or setup advice. See [delivery commands](https://github.com/jedbjorn/subfloor-next/blob/main/docs/delivery.md#local-server-cli), [job subcommands](https://github.com/jedbjorn/subfloor-next/blob/main/docs/jobs.md) and [the client contract](https://github.com/jedbjorn/subfloor-next/blob/main/docs/API.md).

From the source checkout, use `source scripts/env` to pick up a checkout-local Rust toolchain if present. Run `cargo test --locked`, `npm --prefix web test` and `cargo test --locked --manifest-path desktop/Cargo.toml --features custom-protocol`. The `tests/cli-continuity.py` and `tests/claude-continuity.py` scripts exercise installed CLIs against loopback-only fake providers. After building, `python3 tests/integration.py --browser` runs database, process, API and Chromium tests on disposable data using deterministic Codex and Claude fixtures. It needs FFmpeg, Python 3 and Chromium. Set `CHROMIUM` to its executable as needed. `python3 tests/integration.py --native-steering` exercises native adapters against local fake endpoints. These checks use no paid model calls. The separate `tests/upgrade.py PREVIOUS.tar.gz [CANDIDATE.tar.gz]` exercises data migration with a disposable copy of a previous archive.

See [desktop packaging](https://github.com/jedbjorn/subfloor-next/blob/main/desktop/README.md#build-and-package). To make the Linux bundle, build the release host with `cargo build --release --locked`, build the release client with the custom protocol enabled, build the web UI, run `node scripts/feature-guide.mjs`, then run `scripts/package-linux`.

### Check documentation

The canonical destination is set in `docs/site-url.txt`. From a source checkout with the web dependencies available, generate the offline feature guide and validate the documentation links and static preview.

```sh
node scripts/feature-guide.mjs
node scripts/docs-site.mjs
node tests/docs-site.mjs
node tests/guide.mjs
```

The preview lives in `dist/docs-site/`. With GitHub CLI signed in, `node tests/docs-site.mjs --github` also checks the section anchors rendered by GitHub on `main`. The Linux archive includes a standalone copy of the illustrated guide in `docs/feature-guide.html`.
