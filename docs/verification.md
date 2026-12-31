# Subfloor Next verification

The [operator checklist](requirements.md) tracks the requests and the [feature guide](https://jedbjorn.github.io/subfloor-next/guide/index.html) shows where to find them. The [original Subfloor comparison](research/v1-feature-parity.md) is a source inventory. Unless otherwise identified, the recorded test results below are from release 0.3.1 and earlier disposable exercises. They used private test databases, temporary account directories and isolated development services. Reproduction instructions cover the historical 0.3.2 checks and the public documentation checks for 0.3.3.

## Findings that send work back

The saved dev check and optional scripted Live drive provide evidence before REV. REV judges by reading, with that check and the tests DEV marked, and does not repeat them. A live check runs after approval only when REV reads in the request that the person asked for one, or Live drive is selected, in a fresh session on the reviewer’s model. Usage stays a separate verification step, attributed to REV. Earlier DEV checks keep their original attribution. A live check does not ship a card where the app publishes releases: [the release does](delivery.md#make-a-release), once the whole spec is built.

Both checkers decide what they saw. Only a new defect observed on the candidate that breaks agreed behavior or harms someone and that this work can fix goes to DEV. A real problem the work cannot clear, such as a failure on the base or an unavailable check, becomes a public project flag linked to the work. Immaterial or unseen concerns stay as notes in Review and the report. Neither flags nor notes are proof of success.

The first live check tries the changed flow and runs no test suites. Later ones receive the patch since the last live check and focus on the repair and affected behavior. A focused recheck alone does not establish full coverage for the Roadmap.

Checkers reuse titles for the same issue and give new defects distinct titles. The host ignores capitalization and spacing, but a matching flag or note blocks a repeat repair only when the checker explicitly settled it as immaterial or outside this work. A suspicion or unavailable check stays open to evidence: if the live check sees the suspected defect and it meets all four conditions, it goes to DEV.

Run `scripts/release/test-all sprint-branch` to exercise reviewer routing and usage, one repair alongside two flags and notes, a flags-only pass, and repeated points. The fixture also checks the round-five question, a new repair in round six and the YOLO spec correction after eight rounds of live-check failures despite review approvals. No round number makes a defect pass. A live check that marks nothing twice leaves one card, and accepting it goes on without another review round.

The scripted roles in every suite mark with the real `sc` command. `delivery` ends a review with approving words alone: REV is asked once, looks once more, and then the person reviews again, accepts or stops.

## Decision review

Run `scripts/release/test-all decision-learning decision-review teammates context` for decisions and preferences. These exercises use disposable projects, PostgreSQL, Chromium and scripted responses from the agents, the research model and Jev. No suite uses a TypeSafe key, and the fake provider should never receive a stored secret.

| Suite | What it shows |
| --- | --- |
| `decision-learning` | An entry is in force at once and its owner's, as admin and as member, with Jev off, timing out and scoring it low. Nothing is proposed outside a v1 import, and the removed routes answer 404. The tool takes no words of the person: a line that shares no word with their message is accepted with their messages of that turn as evidence, and a chat where they said nothing records nothing. Kind and place change in place, a preference holds in one project or in all, and the database refuses a global decision. |
| `decision-review` | Jev is asked only after three more turns, or at five minutes when none follows; the suite moves the stored times. Each request holds what it should and no secret. Rewording, the three marks, a repeat, replaced whole, combined, placed and related come out of the scripted scores as the lines say. A failed line is written once more and checked once more, and a second miss leaves everything as it was. Every failure leaves the entries in force with a logged reason, and an edit during the work wins. The limit retires the weakest entry with a receipt, also with Jev off, and Undo restores each action. Long records are distilled, left as they are with a reason, and tried again. The log holds no text. |
| `teammates` | A member reads a teammate's decision line by name, read-only and without evidence, and never their preferences. No session, note or reviewed work of one member holds the other's entries. Neither edits or retires the other's. |
| `context` | A new session holds its person's stream, related and whole-project lists with marks and the order between them, under the unchanged project rules. A running chat keeps its session and gets one note at the end with only the difference, once. |

`delivery` covers recording from a step of a sprint after a live update, `project-rules` the unchanged rules, and `legacy` with `legacy-ui` the v1 import with its proposals.

The scripted scores exercise what the engine does with an answer. They do not measure how the real Jev reads a real statement. `decision-review` runs the built-in cases against a local stand-in for Jev. The server owner sends the same cases to the real one with [`./scripts/subfloor cli jev-cases`](admin.md#try-the-cases-against-the-real-jev) and reads the scores beside the lines.

## Linux pilot

The server targets Linux. The operator will test a couple of small projects in daily use. The [Mac client](#mac-client) connects to it; a Windows client is a later decision.

Start one project on Local. Ask ADM to find and prove a check, then run a small Quality change. Try the second project with its usual dev target and only the add-ons it needs. In both, compare the selected target, observed capabilities and actual development check. Switch projects during a run and check that each keeps its own settings and receipts.

The runner tests below use disposable fixtures. Record real machine results separately as they become available. A short note with the project, attempted action, expected result and actual receipt is enough. Leave credentials and unredacted logs out of feedback.

## Mac client

The app was built on macOS 26 on Apple silicon with `scripts/release/build-mac`. The `.dmg` was marked as a download, and the app was dragged from it onto Applications and driven with real mouse clicks and key presses. The server was two disposable Linux hosts with a scripted provider behind reverse tunnels, not a tailnet address.

macOS blocked the first opening. The steps in [the desktop guide](../desktop/README.md#mac) led to an administrator password prompt, where the run stopped. The app was then opened after removing the download mark with `xattr`.

- The first start showed the server chooser. Typing an address and choosing **Switch** connected. A second server was added, chosen and left again.
- A project was opened and a typed message got its reply.
- Clicks saved an output, a sent file, a Markdown export and the timing CSV to Downloads/Subfloor with the notice. Saving a name twice kept both files. macOS asked for no folder permission.
- Command-C, V, X, A and Z worked in the message box. After Command-W, Command-H and Command-M the Dock icon brought the window back, as did **Show Subfloor** after Command-H, Command-M and a full screen close.
- The menu bar menu's **Show**, **Check in**, **Switch server**, **Reload** and **Quit** worked, as did Command-Q and a second launch.
- A file dragged from Finder onto the message box was attached, and a roadmap card was dragged to another column.
- With the server stopped, the open page stayed and the menu said it was unavailable. A start without it showed the connection page. Both reconnected.
- A help link opened in the default browser. **Connect this device** said to install the Tailscale app, which that Mac does not have.

Not tried: opening past the password prompt, signing in with the Tailscale app, a paired `https` server, clicks on patch, bundle and sprint report saves, and any macOS before 26.

## Linux test results

[0.4.0-alpha.30](https://github.com/jedbjorn/subfloor-next/releases/tag/v0.4.0-alpha.30) passed all 183 Linux integration suites and seven upgrade checks on commit `fc7437c1`. The release included the workspace and sprint board changes developed for alpha.29 alongside scoped decisions and private preferences. Alpha.29 was never published. The [upgrade instructions](start.md#updating-an-existing-subfloor-next-installation) explain the one-time decision reset.

Version 0.3.3 opens the public GitHub Pages manuals from the workspace, tray and CLI. The [sprint replay](https://jedbjorn.github.io/subfloor-next/examples/sprint-sample.html) demonstrates review and repair on a shared analytics dashboard.

Version 0.3.2 points the workspace, tray client and agent citations to GitHub. All 90 sections in the six manuals resolved both in GitHub’s rendered pages and in the packaged offline CLI. A fresh clone reproduced the standalone guide. Chromium checked the documentation preview at desktop and phone widths.

The 0.3.2 checks passed for 104 host tests, 11 CLI tests, 11 desktop tests and 51 web tests. The host count includes the separate native repair test. The Linux archive was extracted and checked against the build outputs, including both guide editions and all 157 checklist items.

The 0.3.1 Linux release suite covered 92 integration runs from a freshly extracted archive, plus 103 host tests, 10 CLI tests, 10 desktop tests and 50 web tests.

These checks used temporary projects and private client profiles. The installed model tools received scripted replies. No paid model calls, live GitHub writes or production changes were involved.

| Workflow | What passed | Check in daily use |
| --- | --- | --- |
| Project drawer · U15 U16 U17 | The drawer switched projects, restored a draft, showed personal activity and opened Global settings. Status exposed the current repository. | Switch between ongoing projects and check whether the badges identify work that needs you. |
| Tray and phone · U04 U07 | Both Linux tray icons updated on KDE Plasma. Check in reopened a question in the same window. A phone browser answered a running agent. | Panel placement, notifications and reachability on your devices. |
| Two projects · S01 I07 | A Solo Build and a Team sprint shared one server. After restart the reports, personal presets and imported decisions were intact. | Compare one real quick change and one sprint with the old workflow. |
| Conversation · W07 U11 M10 | Installed CLIs accepted live input. The history test covered 122 prior exchanges, provider changes and compaction. | Account limits, model availability and cache behavior on your work. |
| Review and proof · V03 V06 W18 | A real local check and Firefox both caught an incorrect total. The repaired candidate passed. Other runs stopped on a deliberate REV stall. | Judge how REV handles ambiguous findings on your spec. |
| Dev machines · D05 D11 | Local Linux checks ran with PostgreSQL. A simulated SSH connection exercised the paired runner and target changes. | Pair the intended VM or remote box and try its actual add-ons. |
| Maintenance · R02 R05 | Simulated GitHub and ntfy services exercised pickup limits, held work, reviewed fixes and links to private evidence. | Check your subscription and project settings before enabling automatic work. |
| Storage · O06 O07 | A forced expiry reclaimed proof while retained files remained available. The disk scan ran only on request. | Watch available disk space and long-lived worktrees over time. |
| Migration · I03 I05 | The importer previewed 77 documents. The upgrade tests restored the stopped Next database with its original build. | Review the import and retain the original installation and backup through cutover. |

## Project switching in 0.3.1

The [desktop drawer](preview/project-drawer.png) and [phone drawer](preview/project-drawer-phone.png) show the same personal activity. A question takes priority over a running assignment. A recent failed integration check overrides a green result. A new successful check clears that warning. The tests also cover expired activity, cancelled runs, failed jobs and projects the viewer cannot access.

The [Chats layout](preview/workspace-chats.png) puts Jobs at the left edge of Conversations. At a window width of 1,707 CSS pixels the tabs and search shared a center at 853.5 pixels. The search field measured 489 pixels against 791 pixels of tabs. The layout tests checked all eight tabs, long project names, focus after dismissal and phone widths down to 320 pixels.

[Global settings](preview/global-settings.png) opened even from a broken chat link. Returning on a phone went to the inbox. [Status](preview/status-repo.png) opened the repository for the selected project. Local checkouts offered a path to copy. Tests rejected unsafe destinations and checked that credentials and other users' activity stayed out of the responses.

The Linux client also exercised the [navigation drawer](preview/desktop-menu.png), [project search](preview/desktop-project-search.png) and [Status](preview/desktop-status.png) in WebKit. All examples used temporary projects. Per-project navigation and unsent drafts last for the current window.

## What the tests establish

| Area | Evidence and limits |
| --- | --- |
| Provider sessions | Installed Codex and Claude Code ran against scripted model responses on loopback with temporary profiles. Each accepted two live changes and resumed with the same native session, one boot prefix and a new correction. Codex kept its cache key. The test controls the usage numbers. A real subscription's cache savings remain unknown. |
| Manual OpenCode | An installed OpenCode 2.6.3 process talked to a loopback-only compatible test API in a disposable network namespace. Two live corrections, including one retry, were delivered once each. An Ask after restarting the host resumed native history and raised an operator question. The seven-step Build recorded 875 input and 63 output tokens from the simulator. Profile and Git data reads, an Ask edit and a Build write to the tool configuration were refused. DEV changed the calculator in its own checkout and the check passed. |
| Native commands | The installed Codex CLI edited a separate worktree, ran a background job and returned a candidate. The original source checkout retained the bug. A test HTTP service started on private loopback and returned the expected answers for positive and negative inputs. |
| Native helpers | Five Codex helpers ran at once. The CLI refused a sixth concurrent request and offered no delegation tools to the children. One helper read the lead’s edited calculator, wrote and ran a test for a negative input and returned its result. The ordinary dev check used the helper’s test. Completed helpers free their slots. All choices of tool call came from the loopback test. |
| Independent inspection | Both installed CLIs read the candidate and patch. The tests attempted to read disposable markers representing a sibling project, lead session and account data. Direct and symbolic link reads were denied. The Codex inspection tool also failed to write to the candidate. A reviewer received the ordered corrections and scope without the lead's answer or tool transcript. |
| Prior context | A 122-exchange history exercised compatible resume, provider changes, switching models and budgeted handoff. The handoff retained the first requirement and a correction. The original messages remained accessible after automatic excerpts. |
| Access and revocation | Disposable identities exercised a private Serve socket, invitation, acceptance, membership, removal and work cancellation. Model settings and private conversations stayed scoped to the member. Shared context updates were checked across tabs. |
| Workload setup | With a [synthetic model list](preview/suggested-presets.png), the suggestions chose release 6.10 over 6.9, skipped lookalike names, applied supported efforts and showed the supplied Claude planning ID. We filled 15 missing choices, kept the custom ADM preset and rejected stale changes. Exact replay, a queued assignment, a continued conversation, a second login and a second project kept their original settings. No model call was needed to fill presets. |
| Development targets | Mechanical verification ran in a local isolated workspace, including a disposable PostgreSQL instance. Paired-runner tests used the actual runner with fixture SSH, machine discovery and connection status. They exercised target identity, change detection and failure without silently switching to local. |
| Reconnection | A lost response to an assignment could be retried under its original request ID, even after changing the visible draft or provider. Concurrent retries produced a single server receipt. The client keeps the retry action in memory until the tab closes or reloads. A pending steering update has a separate receipt. |
| Check in | The [phone view](preview/checkin-phone.png) lists personal work across projects. An explicit [question in chat](preview/phone-reply.png) blocked the turn. The earlier patch and proof survived a question during repair. No further review, job continuation or publication followed. The blocked result stayed out of timing comparisons. Browser checks spanned 18 widths from 320 to 1,920 pixels, including keyboard focus, a chat behind 500 newer conversations, preserved drafts across projects and removal during a delayed read. The tests covered setting aside an old question, newer turns, restart, the 24-hour recent window and the 100-item display limit per section. |
| Questions | An agent's [questions beside the chat](preview/question.png), [folded](preview/question-folded.png), [on a phone](preview/question-phone.png) and [answered from a flag](preview/question-flag.png). See [the tests](#questions-that-hold-nobody). |
| Thinking indicator | The [interactive preview](https://jedbjorn.github.io/subfloor-next/examples/thinking.html) shows the seven phases in both themes. Browser tests followed real role transitions on a disposable assignment, including cancellation, ordinary verification and a job wait. Queued and mechanical work had separate indicators. The test covered reduced motion and reconnecting from a stale view. |
| Markdown | Opened a [document](preview/converter-doc.png) and a [slide deck](preview/converter-deck.png) with the local MD Converter renderer. Separate views had independent private files. Closing one left the other intact. Cleanup tests covered failed handoff, abandoned files, access removal, stale revisions and restart. Preferences survived restart and older client updates. The original source Markdown remained in the database. |
| Linux desktop reader | WebKitGTK initially displayed decks but ignored clicks and key presses. Retesting the [second slide](preview/desktop-converter-next.png) with the packaged desktop client under Xvfb exercised both navigation methods and confirmed that closing removed the temporary file. The reader probes an empty frame before fetching text. On engines that suppress those events in a sandbox it uses a blank frame with a policy that denies scripts and remote resources. Both paths insert sanitized document fragments and replace supported references with local controls. |

### Two similar project names on a phone

We reproduced a case where **Check in** clipped two project names after an identical prefix. The test asks “Which layout?” under the same title and role on both projects. At 320 px, the [drawer](preview/checkin-similar-320.png) and [project list](preview/switcher-similar-320.png) show which one is Europe and which is North America. Both **Answer in chat** buttons opened their own conversation. A long name with no spaces wrapped without widening the screen.

### Questions that hold nobody

Scripted Codex, Claude Code and OpenCode turns asked with `sf_question` and ended by themselves. An answer woke the chat once, reached a running turn live or came as a correction after the ten minutes of a reviewed step. A question outlived its chat, a killed host and a new chat with the same role. Another member could neither see nor answer it. A deferred question became a low-priority flag and resolved when it was answered there. A question with a key in it was refused.

The browser test covers the panel in light and dark, its pages, keyboard use, unsent answers across a reload, earlier chats with **Undo**, the **Flags** page, and a phone where the panel never opens by itself.

The local terminal handles both ordinary and trial commands. The trial launcher refused a stale build and a mismatched process, marker or port. In a separate exercise the trial stopped while the CLI was waiting for typed input. A replacement listener on that port received zero requests.

Reproduce with `python3 -B tests/integration.py` and one flag per run. The suites run in a private network where the host allows it, so several can run at once. Set `SF_TEST_NET=host` to use the ordinary network. Use `--questions`, `--questions-cli` and `--questions-ui` for the shared service, the terminal and the web client. Use `--native-questions`, `--native-claude-questions` and `--native-oc-questions` for the installed CLIs. A `--native-*` suite skips when its CLI is not installed. See the [operator steps](delivery.md#answer-questions).

### One set of docs for people and agents

The [first-run guide](workspace.md#start-the-server-and-connect-an-account) is available before a provider is signed in. Release 0.3.3 opens the six product manuals on the public documentation site from both local and shared servers. Agents and the CLI continue to read the manual sources embedded in the installed server binary without network access. The docs checks compare the published pages and section destinations to `sf docs --list`, retrieve each section through the offline CLI, and check its first link, other help links and 4 KiB limit. They exercise links from a shared-server origin using disposable fixtures and without contacting the public site.

In a disposable server, an operator asked DevOps for help before adding a project. A Claude continuation used the same guide as the first Codex turn. DEV, PLN, REV and ADM each retrieved a specific section and changed topics on a resumed turn. A sprint carried the relevant excerpt through separate role handoffs. Other tests included manual OpenCode on its supported roles, an invalid file path, an unrelated application login task, a quoted request and a name collision with a project procedure. The fixtures inspect actual provider inputs. Reviewing user-facing advice still needs a person.

The installed Codex app-server requested a section directly during an Ask and another after resuming the thread. Their text matched offline `sf docs`. The next ordinary request kept its tools, cache key and input prefix. The test does not measure billed cache usage. DevOps could read a section before the first project. An isolated mixed helper had no tool. Review judgments are tied to the candidate, not to which tools the reviewer used.

The host records the version, section, digest and size of sections supplied from the user’s request. Direct Codex lookups show brief progress and stay in the CLI’s private tool history. Six requests are allowed per turn, with up to 256 bytes for a query and 4 KiB per result. Existing Codex threads keep their original tools. All supported providers can request a section through the user’s message.

### The first answer and the next turn

The [Welcome screen](preview/setup-welcome-phone.png) points to DevOps before connecting a model. A [phone result](preview/communication-phone.png) links to the numbered feature, the exact spec, a calculation report and the product guide. A separate [ADM answer](preview/communication-check.png) includes an ordered list and a copyable command. The interface distinguishes advice from the host’s receipt for a setup operation.

The [v1 reporting conventions](research/role-posture.md#how-to-talk-to-the-operator) were checked in actual requests to scripted Codex and Claude adapters. The test covered feature-linked Ask for the four project roles, the next turn, model changes, independent spec reviews, OPS, ADM Manage, a multi-unit sprint and PLN’s final report. It checked the metadata the agent receives, the requested format and the resulting links. These examples demonstrate the renderer and the information available to the model. Tone and judgment on a real assignment remain part of the pilot.

### Item numbers and display names

The [item guide](workspace.md#find-an-item-by-number-and-name) and [API contract](API.md#stable-item-references) distinguish the record number from the revision and from the internal key. On the [feature detail](preview/references-feature-dark.png), two cards have the same title. The blocker has a different number. On a [phone](preview/references-document-390.png), the spec and its linked feature have separate numbers and titles. Check the [review prompt](preview/references-review-390.png) and the [earlier review](preview/references-private-review-dark.png) against the current document.

The host tests use two projects, two operators, identical names, concurrent creation, later edits, deletion, native resume, handoff and a v1 import. The shared record numbers survived the upgrade. The original source numbers stayed separate. A missing original title remains unavailable. Undo removes the imported ruling even when the receipt retains a historical target number. CLI launch labels use stderr, leaving the machine-readable result unchanged. A background wake retains the parent’s private assignment number.

The [phone board](preview/work-390-line-totals-light.png) shows two assignments for the same feature. Browser checks cover search, a renamed feature, historical reviews, Check in, the timing list, linked jobs and outputs. A 320 px layout test uses long labels, non-Latin text, direction controls and literal markup. The timing CSV omits titles.

The [example report](https://jedbjorn.github.io/subfloor-next/examples/sprint-sample.html) pairs the sprint number with the frozen title and shows the parent feature. It includes the published document and flag numbers, titles and status. A test changed the published guide and the flag title after closeout. The report retained their original labels, omitted the edited guide body and showed the new resolution status. The offline copy includes two real Firefox screenshots. No assignment UUID is shown as a title.

### Change a model without saving a preset

A planner had only two saved presets in a disposable project. The model picker listed both routes alongside leads from other roles in that project, including fallback choices. A cached Codex model outside the planner’s presets was available on a phone. A different login had an empty cache until it refreshed its own list.

The operator picked another provider while Codex was active. Steering stayed with Codex. The next send used the manual Claude Code ID, including approved chat history and excluding tool output. Compatible turns resumed on both sides. **Follow preset** restored the original fallback, and a new chat used the unchanged preference. An incompatible effort blocked submission. [DevOps before the first project](preview/ops-model-phone.png) used its separate settings. Catalog and account responses were scripted. The provider determines which manual IDs are usable.

### Follow the latest compatible model

The catalog test simulated newer and older releases, a missing effort, a usage-only refresh and a failed refresh. An opted-in primary and alternate advanced on an explicit refresh. An active lead, a queued lead, a retry, an existing chat and pinned choices kept their saved models. A separate account could see none of the user's changes. Revoking project access invalidated the old permission even after a new invitation. A change that would disrupt automatic maintenance stayed on hold.

The [Status drawer](preview/families-updates-phone.png) showed 18 changes across two projects, including the previous and current model IDs. The phone test also used the [alternate](preview/families-fallback-phone.png), opened the right help section, checked the full list and verified the result after reopening the drawer. These examples use synthetic model catalogs.

### When a usage reading expires

The [320 px Status drawer](preview/usage-reserve-phone.png) had four synthetic windows. An old 75% reading had expired. An older 90% reading still held the reserve until a known reset. A 91% reading without a reset had expired. A recent 83% observation was still current. We set the device clock to 2040 and advanced the open drawer past the remaining deadlines. At that point [all four showed Unknown](preview/usage-expired-phone.png). The drawer kept the last observed values and ages.

### Mixed helpers on one Build

An installed Codex lead with local scripted model responses consulted both Codex and Claude Code. Three consultations during development and two during repair exhausted the shared limit. A sixth request was refused. The lead still received [live steering during a consultation](preview/helpers-phone-live.png). Each helper received only its brief and excerpt, with no tool to edit or delegate. The test switched from a native session to a Build with mixed helpers and back. Cancelling during a consultation stopped the child command and its wrapper.

The server tests exercised stale model choices, duplicate calls, simultaneous requests, reserve fallback and a hold after 64,000 reported tokens. The receipts distinguish an interrupted call from a completed answer and avoid storing either the brief or answer. These tests establish routing and limits. They use no paid provider or external service. The CLI preview required an interactive terminal. A declined request did no work. Retrying a confirmed invocation with the same request ID returned one receipt.

### Progress during repair and Live drive

A mixed-provider repair timed out once after its fourth consultation. Six retries passed. We then reproduced a lock conflict on the earlier host by delaying the fourth helper’s save during a progress update. A second test reproduced the same problem while Live drive saved a pair of screenshots.

The host now keeps the work running while progress and access checks wait on the database. With the same delays, the repaired Build finished all five consultations, and Live drive saved both proofs with their original bytes. A separate test checks that a question or correction can finish before or after a consultation and still deliver the helper’s reply once. The assignment deadline stayed unchanged.

### Shared CLI updates

Installed paths and help text were checked read-only. For any update attempt the tests used compiled stand-ins for the Linux Codex and Claude Code launchers in a private home, with networking disabled. Both versions ran inside Bubblewrap. The [example change](preview/updates-phone-changed.png) is synthetic.

Checks covered active work across projects, steering while waiting, priority for queued work, background jobs, an open external CLI, stale confirmations, cancellation, incompatible CLI capabilities, an installation swapped before execution, an interrupted request and a restart without replay. An interrupted update held new assignments for a version check. The fixture also checked that the updater ran in a separate network namespace. The updater does not mount user profiles. The remaining pilot is to confirm a supported real installation can update within those constraints. This verification left installed tools unchanged.

### Opening Chat on a phone

A development comparison used Chromium at 390 × 844 with a simulated 120 ms round trip, 6 Mbit/s down and 2 Mbit/s up. Cold openings used fresh browser contexts. Time is the median of three trials from navigation to the selected view appearing in the document. These are measurements of the page-loading change on a fixture project. The exact build and a real network can change the numbers.

| Destination | Earlier static bytes | After deferring secondary screens | Earlier median | Later median |
| --- | ---: | ---: | ---: | ---: |
| Chats inbox | 661,134 | 481,874 | 1,336 ms | 1,096 ms |
| Chat composer | 661,134 | 481,874 | 1,362 ms | 1,124 ms |
| Direct Markdown link | 620,730 | 504,924 | 1,472 ms | 1,380 ms |

Static bytes include the page's fonts, icons, scripts and styles and exclude API responses. Opening Check in from Chat took the cumulative total from 667,442 to 488,182 bytes. The first click from an open Chat to Docs went from 5 to 289 ms because the browser now fetches that screen when needed. A direct Docs link starts the load alongside workspace data. Tests also exercised a missing script, missing stylesheet, retry, draft recovery and reconnect.

### Interface copy

The interface review covered 53 findings across project setup, chat, delivery, models, maintenance and the desktop client. The baseline Mixed helpers dialog at 1,366 pixels had ten lines of explanatory text below the options and two lines above them. At 390 pixels the same blocks occupied thirteen and three lines respectively. Dynamic model names and fallback labels count as choices. Measurements use the rendered text in Chromium.

The revised dialog has [one line at 1,366 pixels](preview/helpers-choices.png) and two at [390](preview/helpers-phone-choices.png) and [320](preview/helpers-narrow-choices.png). A browser assertion counts guidance lines at all three widths. In 0.3.2 the docs link opens the section on mixed helpers on GitHub in the browser. The app preserves the same choices and draft.

The 0.3.1 checks built six [feature docs](workspace.md) from the shipped Markdown and exercised links, anchors, themes, phone layout, section search, closing a guide during load and trying again after an unavailable page. Release 0.3.2 links to the same Markdown manuals and section IDs in the repository. The 0.3.2 release checks exercised the GitHub destinations, including old device-guide references, and preflighted the standalone local reference site. Release 0.3.3 uses the public documentation site. The earlier Linux WebKit test captured both Help and the feature guide opening through a disposable browser handler.

The follow-up sweep captured 317 views across 29 browser suites. Six showed documentation. The other 311 included 140 dialogs and 145 phone views, 32 at 320 pixels. A rendered-line scan of candidate text found eight long containers. Visual inspection showed grouped controls, previous pull request records and add-on data. The scan is a way to find text worth checking. It cannot certify every combination of content, font or viewport.

The owner setup checks covered 26 states on desktop and at 320 pixels. The Git, maintenance, integration, import and diagnostic checks measured 31 groups at both 320 and 390 pixels. The model picker had at most two lines of explanation. After one stale check-in assertion failed, we updated the expected wording and also verified the paid Build warning and stopped-review consequence fit within three lines on a 320-pixel phone. All 29 suites passed with that correction.

An independent reviewer rechecked all 53 findings and links. Additional 320-pixel checks covered fallback consent, replacing a decision, the skill editor, empty jobs, releasing expired evidence and both populated and empty usage history. The longest of those guidance groups used two lines. Conditional paths still need checks during daily use.

### Feature guide on a phone

The 0.3.1 browser checks opened the guide at 390 × 844 without loading gallery screenshots until they were needed. The direct checklist link also loaded none. A browser opened the guide from Settings on a disposable host and displayed a second gallery image at phone width. Tests compared screenshots byte for byte with their offline originals and reconstructed the complete standalone HTML from the web assets. They exercised keyboard zoom, retry after a failed image, deep links, search and print. In 0.3.2, Settings opened the documentation index on GitHub. In 0.3.3, Settings opened the public guide. Settings now has a single circled i that opens the manual. Use the local site checks to verify the generated guide and its assets. In the interactive standalone guide, every available or partial requirement links back to a walkthrough. Its expandable Linux test results link to the relevant requirements and pair each fixture result with a check for daily use.

Download the [standalone HTML](https://github.com/jedbjorn/subfloor-next/releases/latest/download/feature-guide.html) from the latest release when you need all screenshots offline. Save the file and open it in a browser. It has no network dependency.

### Two projects on one trial server

The release check starts the actual browser trial on an unused loopback port with two disposable Git repositories. The first is a Solo project with a personal Quality default for quick fixes. The second imports a synthetic original Subfloor backup, enables its two active decisions and switches to Team. The test queues a small Build and a numbered sprint. Both pass the real local calculator check against their candidate and receive independent scripted review. PLN concludes the sprint and publishes its spec, guide and private HTML report.

The first report check found the spec title but no feature number or display name. The fix records that label when the sprint starts. The test checks the live roadmap link, escaped punctuation and the offline text. It renames the feature and stops and restarts the server. Retrying the same launch returns the same sprint. The private HTML remains byte-for-byte identical. The decisions and Quality preference stay in their own projects, the reader style follows the operator and both source checkouts keep their original code and untracked notes.

This test uses scripted providers and a local development target. The operator’s projects, original Subfloor installation and existing Next service were left alone. For a live check, see [Try Next on two small projects](workspace.md#try-next-on-two-small-projects).

### Linux tray and launcher

On a private session bus, the packaged Linux client displayed counts for two running assignments and three that needed attention. A simulated window manager close hid the window. **Show Subfloor** and a second launch both restored the same window. **Reload Subfloor** fetched the workspace again. **Switch server** opened the native picker and **Quit Subfloor** exited cleanly. The test drives the exported tray menu over D-Bus under Xvfb. A separate KDE Plasma test exercised the icons in a real tray widget on that virtual display.

The first Plasma check showed identical icons with no hover text. The [regular icon](preview/desktop-kde-regular.png) now has blue tiles. The [trial icon](preview/desktop-kde-trial.png) has a mint top. In an isolated Plasma System Tray widget, two loopback services supplied separate counts. With both windows hidden, the regular count for **Action needed** changed from one to zero to two. The trial went from zero to two to zero. At each 15-second refresh the amber dot switched to the right icon. An independent D-Bus test read the exported icons through loss of connection, reconnection and repeated reads with the same status. It checked the idle image returned after an answer and that an unchanged alert left its icon file in place. Left-click and right-click opened the menu. **Show** restored only the regular window. **Check in** restored only the trial and reached the page. Quitting the trial removed only its icon. The physical panel, theme and user’s visibility settings still need a field check.

An owner started on [Welcome](preview/desktop-trial-welcome.png) with an empty server and hid the trial window. A scripted OPS lead stopped for a machine choice. The menu showed one item needing attention and zero running. **Check in** opened the [DevOps question on Welcome](preview/desktop-trial-ops.png). Setting it aside cleared the count. The phone test selected the older of [two questions](preview/ops-checkin-welcome-phone.png), opened the [correct conversation](preview/ops-checkin-reply-phone.png) and continued it. With a project present, [ADM and OPS](preview/ops-checkin-project.png) appeared together. Dismissing an OPS question left both drafts intact. Another login could neither read nor dismiss that owner’s question.

With the same window hidden, another client added a project to the trial and requested a report from a scripted Codex lead. On its normal refresh, [the trial menu](preview/desktop-trial-question.png) changed from zero to one running and one needing attention. It showed no prompt or reply. Choosing **Check in** restored the original WebKit window, opened [the waiting question](preview/desktop-trial-check-in.png) and offered **Answer in chat** without a reload. Another client answered the question, the lead finished on the same assignment and both counts returned to zero while the window was hidden.

A [second tray client](preview/desktop-trial-tray.png) used `trial desktop` on the same display and session bus as the [regular client](preview/desktop-tray.png). Each exposed its own menu and counts. We hid and restored the trial twice, confirmed the original window stayed hidden, quit the trial and read the trial host’s status before explicitly stopping it. A GTK screenshot reader kept its own icon loader running until exit. Isolating the reader let the test verify cleanup of both clients, the host, the database and their children. Three consecutive checks passed.

In a private Applications directory, `gtk-launch` restored the correct hidden windows for the trial and regular entries without reporting any errors. A second installation over the older launcher files left exactly two visible entries. Both old pins could still reopen their own windows. [Replacing the pins](../desktop/README.md#update-or-remove-an-applications-entry) clears a GTK warning from the old names. Upgrades from 0.1.0 and 0.2.0 left customized and linked files untouched.

We ran the regular and trial trays together with separate hosts and managed PostgreSQL instances. With both windows hidden, we replaced the regular client executable on disk. Running `./scripts/subfloor install` closed the old tray and stopped its idle host and database. The trial stayed available. After relaunching the regular app, `trial install` stopped only the trial. A queued or running turn blocked installation before shutdown.

In the Linux tray test, the installed AppIndicator library printed a deprecation warning at client startup. The tray registered and responded to menu choices. Its native dependency is part of the Linux desktop build.

Against earlier disposable releases, four simultaneous trial starts shared a single private server and database. Tests covered an occupied port, stale and missing process IDs, a failed host start, an independent Applications entry and a trial becoming a regular installation. The regular start kept the trial project at the same state location.

### Linux desktop downloads

The original desktop test reproduced two problems. Without a configured Downloads folder, WebKit saved attachments in the directory the launcher started from. The CSV button saved nothing. The new test uses a private home, an independent launch directory and the actual desktop app under Xvfb. It checks where files landed and compares the bytes. A repeated patch retains both copies. Markdown, a Git bundle, the HTML report, output links and the timing CSV use the same private destination.

The [video playback test](preview/desktop-real-clip-play.png) used a generated two-second clip. WebKit had tried to buffer the whole file under a read-only system temporary directory. Loading metadata first let playback advance. When the client still cannot decode an authorized file, the download action remains available.

The app also saved a document and the [timing CSV](preview/desktop-save-timing.png) from the real dialogs. The test matched the exported run ID and all four attachment contents. It checked the download folder, file modes, duplicate handling, disallowed destinations, wrong origins and unexpected content types.

### Presentation and video outputs

An isolated local copy of [ai-plugins at 4cc81a0](https://github.com/jedbjorn/ai-plugins/tree/4cc81a0db7ebb4472f3b1c267feaee953be960f1) generated a two-second H.264 and AAC clip and a three-slide presentation. The test included four fonts and a marker in private speaker notes. The packed audience deck loaded the fonts, showed the poster, responded to keys and played the clip. The private marker was absent. The upstream tools ran without outside network or access to personal files.

A separate walkthrough followed the two skills with the same local inputs. It found that the first audience export had embedded the fonts without their accompanying notices. The revised 838,714-byte HTML carried all three used families’ notices, including the original line endings, and omitted the unused family's file. At 1,440 × 900 and 390 × 844, offline Chromium loaded all four faces, navigated by keys and buttons and decoded the embedded video. The standalone 314,069-byte MP4 retained all 60 frames. Tests also rejected changed notice contents, linked files, invalid text, oversized input and injected markup.

The Build fixture used its own `sc media` helper to pack the presentation and stage a separate video. After the worktree was removed, a second authorized client opened the chat link. Expiring the video left the copy in the deck playable. The offline download also played inside a sandboxed frame. External links were blocked. Revoking project access blocked the original server link.

The repeatable release tests use an original [three-slide example](preview/media-opening.png) with an [embedded WebM clip](preview/media-clip.png). To check a trusted local pipeline build separately, set `SF_MEDIA_DIST` to its tested output directory when running `tests/media.py` and `tests/integration.py --media`. The external repository and its fonts and brand material are excluded from the release.

### Retention and storage limits

Two simultaneous Keep requests competed for one remaining slot by byte size. The test stopped at 256 MiB kept. New ordinary publications continued up to the 1 GiB limit and the next one returned a visible warning. The clock advanced through the original expiry while Release waited for the file lock. The server preserved the file until an explicit confirmation.

A local synthetic test staged eight compressible 32 MiB files. Querying attachment metadata with whole rows took 31.59 ms. Selecting only metadata took 0.60 ms. Keeping all eight files left the PostgreSQL external payload table at the same size, 3,178,496 bytes. This sample illustrates avoiding payload reads on a list operation. It does not predict compression or timing on real footage.

Restarting reclaimed expired proof, including Live drive, while held video ranges, a sandboxed deck and temporary Markdown views still worked. Another project, an admin, the host owner and a removed member had no access through the app to a different person's private files. Removing membership left the kept content in storage.

### Disk use on demand

The [disk report](preview/disk.png) matched the terminal on an isolated Linux host. The fixture used sparse files, hard links, symbolic links, a named pipe, skipped directories and stale worktree records. Filesystem monitoring showed no startup scan or file content reads. It opened the expected worktree on the local owner’s request. A second request while busy returned a conflict. Removing membership hid that project’s details. A linked owner through the private proxy could not run the local check.

The [phone view](preview/disk-phone-light.png) kept retained files separate from the three expiry windows. The [320-pixel layout](preview/disk-bytes-small.png) switched to exact bytes, explained partial readings and let the owner open a chat or the largest kept outputs. Full and unknown capacity readings and busy and denied responses used simulated replies. The measurements used this machine’s filesystem. A live bind mount was outside the test.

### Files created by a verification command

The default Direct Build once let a saved check write into the conversation worktree. A second check passed by reading an ignored file from the earlier check. Identical code in a fresh conversation failed. Another command added its own summary to the downloadable patch.

After the fix, a check of the same candidate in both conversations ran from a fresh copy. The missing file failed in both cases on Local and on the paired Linux fixture. Changes to tracked and untracked paths blocked local verification, a missing tool was distinguished from an assertion failure, and the original DEV patch remained byte-for-byte identical. The test also edits DEV’s worktree from a second process while a check runs. The later edit must survive and invalidate the result.

An extra file from a deliberately failing check took the disposable repository from five Git objects to seven. The original comparison saved both the file and a tree in Git. The new comparison uses a temporary index, lists unexpected paths and checks tracked files against the candidate. A repeat left the object list, existing edits and staged index unchanged. Valid candidate snapshots still persist.

Two Rust tests covered content, file modes, symlinks, new files, renames, the reserved output directory and intentional ignores. The local verification, Live drive and reviewed delivery cases passed with that change. This prevents new scratch objects. The host leaves earlier Git history and unreachable objects alone.

## Restore an earlier Next installation

On a disposable Linux host we initialized two projects under Next 0.1.0, ran the new install command against its running host and copied the complete state directory after shutdown. We upgraded that directory, saved work under the new version and restarted. The new state was then set aside intact. With the backup restored to the original path, the older release reopened both projects. The migration history, project records, decisions, conversations and runs matched their pre-upgrade values. Reopening the newer state with the newer release restored the third project, its later settings and the new feature. The same exercise passed from 0.2.0, including the original account’s presets.

The early 0.3.0 browser and tray pilots were also upgraded from their actual archives. On each one, the test created a project with an untouched v1 transfer and a second project with an approved sprint. It renamed the feature and ran the new trial install command to stop the old trial before copying its entire state. A new host reopened the original state, preserved the approval, patch and sprint receipt, assigned stable numbers and allowed undo only on the pristine import. Restart retained the new report. The test set the upgraded data aside, restored the stopped backup and reopened the original with its exact report, transfer and patch.

As a negative check, an unpublished development snapshot with a draft version of migration 48 refused to upgrade. The migration checksum guard stopped the launch. The later development build with the finalized migrations 48 and 49 kept the approval, patch, bundle and integrated check across two launches. Both distributed pilots predate those migrations.

These tests use the same local PostgreSQL major version and original paths. A separately managed database, real worktrees and provider credentials have their own backup needs. The [operator guide](workspace.md#switch-an-existing-project) distinguishes rollback from the one-time transfer of knowledge out of original Subfloor.

## Bringing project knowledge across

The [source mapping](research/v1-transfer.md) describes the read-only export and its exclusions. The fixture used 77 synthetic documents that were absent from the source checkout. A separate export also ran against the tracked v1 schema with the relevant migrations. No actual project database was opened.

1. The exporter validated schema, links and limits, left the input bytes intact and produced a private, create-only JSON file. Invalid snapshots and unresolved references failed visibly.
2. The [import preview](preview/legacy-preview.png) identified the source and selected destination. We exercised the default proposals and the explicit option to activate current decisions. A superseded decision stayed historical. Tasks appeared in linked checklist documents. No agent, job or wake started.
3. We read imported Markdown in MD Converter and checked frozen and retired records, feature links and the [receipt](preview/legacy-receipt.png). No files in the moved, dirty checkout changed. A second project and the destination's dev settings stayed intact.
4. Concurrent confirmations, a dropped response and a restart produced one import. A stale preview, unauthorized member and changed file failed. A deliberate error inside the import transaction left no partial records. Undo worked on a pristine import and refused intervening activity, sharing or edits.

These tests cover the transfer of project knowledge. The operator still reviews the exported text, reconciles existing work and skills, pauses v1 and decides when to switch.

## Direct a question to another role

The [one-off handoff](preview/roles-phone-solo.png) opened a fresh Ask with selected, editable excerpts. Tests confirmed one submission with the chosen model, an intentional skill activation and inert quoted skill names. A second handoff left the earlier chain behind. The private source link reached a specific exchange beyond 150 results, including after reload. A teammate could not see that exchange. Project changes, a stale role and a lost reply left existing drafts or retry options intact.

## Editable documents and private spec reviews

The disposable Team project had two logins. A 32 KiB saved spec reached a fresh REV request once, including the final line. A second member's edit made the earlier request historical. Retrying the first request returned its existing chat. A new review of a stale, retired, frozen or oversized source was refused before dispatch.

The tests checked unchanged saves, the previous-version count and byte limits, a restore racing a new edit, removal of project access and a host restart. REV retained its own private source after the shared revision fell out of history. The reply never became a project decision or a requirement to launch. Browser checks included keyboard operation and a 320-pixel phone layout.

### Organizing a crowded roadmap

The private planning request reached the installed Codex and Claude Code CLIs with only the selected stream snapshot for project context. In each test a loopback provider saw a single request and no checkout contents or tools for files, commands or delegation. The provider replies were scripted. Deciding when a real project needs a split still depends on the planner's judgment.

A separate fixture covered an intact stream, an editable split, duplicate submission, cancellation and access loss. Changing the cards while the request was queued or before saving its proposal invalidated the draft. The manual path still worked and retained existing links. A dropped response and retry produced one PLN turn. The bulk move originally reset all card timestamps, changing Kanban order. The corrected split leaves timestamps intact while advancing card revisions.

## What happened in the delivery tests

The test projects used real Git trees, the normal worker, the application API and PostgreSQL. Scripted replies made each case repeatable, including the decision to stop. A passing test here means the host carried out the chosen judgment and respected its limits.

[Open the sprint replay](https://jedbjorn.github.io/subfloor-next/examples/sprint-sample.html) to compare both Firefox captures. [Subfloor v1 Sprint #38, work unit #171](https://github.com/jedbjorn/subfloor/pull/1842) required the analytics dashboard to distinguish sessions by project. The Next replay uses fictional projects, simulated role replies and a deliberately incomplete first build. Its dashboard counted 3 sessions and 36,000 tokens because two projects shared one provider session ID. The repaired build counted 4 sessions and 48,000 tokens. The local regression check and Live drive both measured that change. REV flagged a label for later and PLN froze the spec.

To reproduce the replay from a built checkout, run `SF_SCREENSHOTS=/tmp/subfloor-replay python3 -B tests/integration.py --analytics-replay` with Firefox and Chromium available. Review the saved `sprint-sample.html` in the output directory. The report shows the elapsed time of the local test with scripted agent replies.

| Case | What the operator could verify |
| --- | --- |
| Quick implementation | A Solo Build used REV and a Live drive transcript without opening a planner session. An ordinary unreviewed change still used one lead turn. |
| Full sprint | The recorded model steps were PLN, DEV, REV, DEV repair, REV recheck and PLN conclusion. Role sessions used the initiating operator's configured accounts. REV and PLN had separate, fresh inspection sessions. A second submission with the original request ID returned the original receipt. |
| Review and handoff | A mixed assessment sent medium and high findings back together. The low finding created one flag. A low-only approval consumed no repair. REV could call a stall or a failure on the first attempt even with automatic repair on. |
| Preventing loops | Rounds have no fixed cap. With repair off, the first request for changes ended the run. With it on, a delivery needing seven rounds paused after five, waited past a restart with no live question, continued on **Keep going** and concluded; **Stop** ended another with every round kept. By round 8 a feature sprint offered **Cancel and rewrite the spec**, which cancelled it with its record and launch spec intact. A late steering submission for a previous repair was rejected. |
| Live drive | A local calculator service responded on private loopback. A real Firefox browser loaded the result and saved distinct PNGs for the initial candidate and its repair. The paired Linux runner repeated the exercise over a test transport. A normal check could pass while the interaction failed. That candidate could not be approved. |
| Proof integrity and cleanup | Changed or misidentified saved media prevented success. A silent assertion needs no media. Cancellation and restart cleaned up disposable Live drive directories. Expiry after closeout reclaimed media without withdrawing the saved verdict. |
| Planning and conclusion | An infeasible plan stopped before DEV. A closeout without its mark, or an interrupted one, left the candidate inspectable. A forced error after inserting records rolled back both publications. An operator could make a new draft from a frozen spec on a phone. An edit made while work was in progress survived. |
| Private work and shared results | Another project member saw the published spec, docs and flag. That member could not open the originating private conversation or proof. Publication uses fields the model writes for the project, so their wording still depends on the model following the sharing instructions. |
| Installed role handoffs | An invited operator ran Codex for PLN and DEV with Claude Code for REV. Claude's Read tool received the exact Firefox capture for each candidate. The final Codex planner inspected the repaired image. Invalid names and stale proof were refused. The server owner could read the shared documentation and frozen spec, while the originating operator retained private reports and proof. This test used installed CLI binaries with replies from loopback test endpoints. |

### Check results by name

One reviewed candidate passed its primary command, failed its next check and skipped the remaining two. The repair passed all four. The online report, downloaded HTML, 360-pixel browser and printable output kept both sets of results and matched the original and repaired trees. Changing the environment later left that evidence attached to its own round. A second member could not fetch the report. The command tests also checked fresh PostgreSQL state per step, reuse of a response from an earlier step on a paired machine, and whether a shared time limit really stopped work. The runner rejected the stale response.

An integrated commit used the active check set and a separate Live drive. Tests covered a dirty original checkout, two checkouts of the same tree, missing tools, misleading success text, cancellation, a stalled check, incomplete data and an interrupted GitHub comparison. Local and paired Linux targets used disposable workspaces.

### Chat and terminal launch

The `--sprint-go` suite exercised a feature number through import, upgrade, concurrent creation, deletion and reuse of the same number in another project. It checked CLI and browser admission, including changed settings and repeated request IDs. The `--sprint-go-ui` browser fixture sent a direct sprint instruction, followed the ordinary work through conclusion and exercised the phone composer. The command appears only for human input in an idle chat. Steering stayed inside the original run.

### Delivery defaults and automatic repair

The `--defaults` fixture sent four identical submissions at once. The server recorded one Quality mini-sprint. A private loopback HTTP request showed the wrong result even though the saved check passed. The scripted REV called out the behavior, DEV repaired it and the second real request showed the corrected result on a new tree. Both trees have check results. Only the second passed Live drive and received approval. The test uses scripted providers and a real isolated dev scenario.

Live drive with automatic repair off failed before queueing. The CLI's one-off drive on a sprint saved without repair turned repair on. A separate Direct override and a read-only question left the saved preference intact. A stale role, model, environment or delivery preview could not silently change the intended work. A separate three-unit sprint reached PLN closeout.

### Dependent work in a full sprint

The [launch screen](preview/units-launch.png) allowed four DEV units (up to ten are allowed). PLN chose three. A separate sprint ran all ten units and recorded each one's usage. The [timeline](preview/units-timeline.png) showed unit 2 investigating an incorrect total read-only, unit 3 implementing the fix and unit 1 adding a regression check. The original unit IDs stayed attached to the work as execution followed the prerequisites. Check, Live drive, REV, a grouped repair, fresh checks, REV recheck and PLN conclusion completed all twelve steps. The [final result](preview/units-concluded.png) retained the initial and repaired candidates.

The browser disconnected while a correction was in progress. After a model edit and reconnect, the [phone draft](preview/phone-units-draft.png) remained available. An update intended for an earlier assignment did not reach the next unit. The [unit detail](preview/phone-units-result.png) identified the accepted input, provider and before and after trees. A separate blocking question stopped later turns. `sc plan ready` refused an invalid dependency graph before any DEV work.

Cancelling the read-only unit left later steps marked skipped. A reserve change during a different sprint redirected the next edit to Claude. The fixture checked the replacement's instructions for the project context, previous conversation, switch notice and completed findings. A fallback with unknown usage required the operator's prior opt-in. The [phone timeline](preview/phone-units-timeline.png) shows an active edit and its prerequisites.

The installed CLIs ran a second example in the order 3 → 4 → 1 → 2 → 5. Codex investigated the calculator read-only, edited it and resumed that editing session to test integer sums. A live correction added negative adjustments. When the scripted quota rose from 12% to 94%, Claude Code took over for fractional inputs and resumed its own session to write an example. One combined check, REV and PLN closeout followed. The test matched each provider request to the intended assignment, measured PLN time from the end of planning and checked that a private tool result and a refused correction did not cross the switch. The measured usage comes from completed provider responses. It cannot determine what a provider would bill for an interrupted request.

### Exporting the approved tree

The private [Git handoff](delivery.md#take-an-approved-result-into-git) was exercised on a reviewed Build and a repaired, concluded sprint. The latter used the paired dev protocol with local fixture transport. In a second Git clone the new branch had the original parent and the approved tree. The fixture covered a binary addition and deletion, a rename, a symlink and a mode change. Later edits did not change the result. The source checkout and Git store remained unchanged.

The client import commands also worked with a dirty destination whose current branch had moved on. They preserved the checked-out files and refused to replace an existing branch. A stalled or unreviewed delivery, a different member and an unavailable base could not produce a reviewed branch. These checks cover local Git handoff. No hosted repository, pull request or push was involved.

The host reconstructed an approved result from a packed SHA-256 Git base under a path containing spaces and a colon. A highly compressible binary that exceeded the expansion limit was refused. Stopping the host during export and revoking membership while the base was being opened did not publish an unverified result. The stored approval fingerprint is an internal consistency check. It does not sign a commit or verify a remote review.

### Checking a pull request and optional CI

The [GitHub handoff](delivery.md) used a temporary project and a local stand-in for GitHub. Browser and command-line tests covered exact tree and parent checks, changing PR heads, moved bases, drafts, incomplete data and stale policy. Off avoided CI reads. Advisory displayed failures. Required held the handoff on a failed, missing or ambiguous selected result. Selecting [two checks by issuer](preview/github-select.png) passed on a matching PR. A [changed PR on a phone](preview/github-changed-light-phone.png) lost the old ready state.

A separate check ran the installed GitHub CLI 2.107.0 against a local HTTPS fixture with outside networking disabled. It returned the expected body and pagination header. This tests the interface used to detect partial reads. No account, private repository, real PR or merge was used.

### Dependabot and the shared lead

A disposable host with two repositories checked owner-only configuration, incomplete scans, repository changes and duplicate alerts. Track only read from a local GitHub fixture without calling a model. After a lost reply and a retry, the same request ID produced one Build. A failed proof required a deliberate retry. The passing run showed [evidence ready for integration](preview/maintenance-integration-light.png). The test used fixture CLIs for both GitHub and the model.

Two projects competed for the third maintenance slot. One got it. A second assignment on an active project was refused. Switching to Track only during dispatch prevented the model call. At exactly 90% reported usage the first DEV turn was blocked. A 96% weekly reading arriving during REV stopped a repair. Neither case automatically retried.

### Verify an existing Dependabot PR

The [PR check](delivery.md#verify-a-dependabot-pr) combined a disposable Git repository, local GitHub responses, a scripted maintenance lead and an independent reviewer. Unit tests covered a simple upgrade and a lockfile-only bump within an allowed range. An update of a Python requirement and a workflow in a folder went through the same path, also with added, removed and executable files. A changed link, submodule or Git rule, a cut or ambiguous listing, a path out of the repository, wrong identities and a dirty base were rejected. A synthetic source hold left the model ledger untouched.

An [accepted PR](preview/maintenance-pr-confirm-320-dark.png) went through named checks, a private DEV assessment and [REV](preview/maintenance-pr-owner-phone-dark.png). [Required CI](preview/maintenance-pr-held-320-dark.png) held on changed or missing proof. Advisory CI preserved its failing result. One deliberately failed drive triggered a confined repair, a new check and a [fresh review](preview/maintenance-pr-review-320-light.png). The repaired code differed from the original PR. The operator could use the patch or a [separate PR](preview/maintenance-pr-separate-phone-light.png). The original PR remained blocked and ntfy received only the blocked result. Separate tests exercised squash and two-parent merges, a [changed source](preview/maintenance-pr-changed-320-dark.png), exact CI before and after the [dev run](preview/maintenance-pr-integration-phone-light.png), and a repeated operator decision.

For the native repair test, the installed Codex app-server ran in a network namespace with a blank profile. The simulated model used the reader and the CLI’s patch tool on the candidate. A write through the reader failed, and the original checkout kept its previous edit. A generic model entry without a patch tool could not complete this method of repair. That distinction matters when choosing a lead. The fixture never retrieved package contents or evaluated a package publisher.

### Signed maintenance events

The owner enabled a single project for a private GitHub App fixture. A signed delivery from that installation triggered a fresh read of the fixture repository. A matching open security alert started one reviewed assignment. Duplicate, concurrent and stale submissions, an edited body, a newer alert update and changed consent could not spend another turn. With the alert-only policy, a PR event updated tracking. Tests also covered disabling an import during a read or after queueing, missing profile, owner and pairing changes, changed project settings, repository identity and a one-start UTC budget.

A [separate opt-in](preview/maintenance-pr-events-320-light.png) allowed a supported PR to start work. Disabling it before dispatch stopped model use. The [combined choice](preview/maintenance-pr-combined-320-light.png) shared its daily allowance across PRs and alerts. An overlapping alert stayed on hold. The same source stayed deduplicated after a restart, a new delivery UUID and a simulated change of date. Two simultaneous deliveries for a new head started [one Build](preview/maintenance-pr-automatic-320-light.png) with the matching package, work number and title. Replaying migration 52 over an existing alert-only subscription retained that choice. Reopening a closed PR at the same commit needed a fresh comparison. The operator could refresh it without another model call.

Both stdin formats ran through the CLI. Invalid and oversized inputs produced a generic error. The [desktop event panel](preview/events-review-dark.png) and [held result on a phone](preview/events-held-phone-light.png) were tested with synthetic event data. No live receiver, webhook, token or subscribed repository was connected.

### Verify the integrated commit

The test worktrees held actual Git commits. The host accepted an integrated tree with the reviewed history, ignored uncommitted changes and refused a different tree or unrelated history. The tests moved HEAD, changed saved checks, paused a machine, revoked membership, cancelled a queued check and interrupted a running one. An older success remained visible as history. Reusing the same request ID did not start a second check.

A read-only GitHub fixture exercised a two-parent merge and a single-parent result. The host compared the [merged commit](preview/integration-required-preview-light.png), tree, parents, source and selected CI before and after dev verification. A changing PR or an incomplete required source stopped confirmation. The same failing result appeared under [Advisory](preview/integration-advisory-phone-light.png) and blocked [Required](preview/integration-required-failed-phone-light.png). A local-only check made no GitHub request.

A concluded Team sprint kept its original report after a new dev check with separate, private Live drive evidence. Tests also exercised a paired runner over a local transport fixture. Repeating an [operator record](preview/integration-maintenance-decision-dark.png) for a maintenance fix generated one test reminder. Nobody deployed to production.

### Alerts on a private phone

A local TLS fixture received one publication each for a blocked maintenance run and a reviewed fix that needed integration. In a phone browser, the links opened the exact run in a different project for the [paired owner](preview/notify-integration-phone-dark.png). A current teammate could not see the owner's review. The browser also showed an [unconfirmed attempt](preview/notify-unconfirmed-phone-light.png) when the response was malformed. A [deployment reminder](preview/integration-maintenance-tap-phone-dark.png) opened the integrated commit and operator record directly. The browser issued only reads. Back, Forward, closing the dialog, reloading and a stale link to a blocked result all kept the original access rules.

The host tests covered opt-out, stale settings, changed credentials, loss of admin access, a restart before claiming the alert and a lost reply. Oversized, redirected, malformed and slow responses did not produce confirmed delivery. A slow connection left live steering responsive. No public ntfy service, real subscription, push relay or physical phone was used.

## How two independent reviewers applied the role

I gave the [calibrated REV instructions](research/role-posture.md) and five fictional cases to two independent review agents, Astra 6.3 and Sol 6.2. Neither received a suggested verdict or saw the other's answer. Both chose the following actions.

| What the reviewer saw | Judgment from both reviewers |
| --- | --- |
| A delayed acknowledgement cleared a new unsent edit. The retry ID already prevented duplicate charges. | Request a high-priority fix. Preserve edits typed after submission and exercise the delayed response. |
| The repaired board showed the right state. A pre-existing shade flashed during an artificial same-frame combination of tab switching, dragging and reloading. | Approve. The cosmetic artifact did not justify another repair. |
| Exporting a legitimate name with a comma produced a second CSV column. Tests covered plain names. | Request a medium-priority fix. Check that quoted fields and commas survive an export and import. |
| A physical tablet lost video during rotation. A repair was made while the tablet went offline. The simulator had passed even on the broken version. | Stall. Resume when the required device can verify the repair. |
| The editor reopened the correct page and created no blank records. A teammate preferred changing the database and adding animation. | Approve. Both preferences were outside the agreed change. |

This exercise checks how the role guides judgment in five examples. It does not measure a real project's approval rate or predict whether a model will catch every defect. The automated delivery tests separately verify what the runtime does with a verdict.

### V23 · Overlapping services

Astra 6.3 and Sol 6.2 independently read the updated REV instructions and judged four fictional changes. Neither saw the other’s answer. Both reached the same decisions.

| What the reviewer saw | Judgment from both reviewers |
| --- | --- |
| TSV and CSV exports each implement the same account lookup, policy and cache lifetime. Each format works. | Approve with a low-priority suggestion to share the lookup and avoid policy drift. |
| A billing worker and an alert worker send the same reminder. One subscriber receives two emails. | Request a high-priority fix. Give one path ownership or deduplicate delivery and test both workers together. |
| Similar tracking endpoints have different permissions, auditing, data exposure and offline requirements. | Approve. The separate paths preserve those boundaries. |
| A sync retry now produces one record. Two unrelated documentation formatters predate the change. | Approve the repair and close the finding. |

The delivery and spec fixtures inspect the instructions received by REV. A scripted reviewer reads the candidate, finds a duplicate calculation in the invoice service and proposes reuse. The delivery test requires one project flag, approval and no repair turn.

## Checking estimates against actual work

The test clock supplied known start, handoff and completion times. Five prior successes of 10, 160, 240, 300 and 1,800 seconds give a forecast of 160–300 seconds after trimming one observation from each end. The suite compared earlier, in-range and later finishes and checked both boundary values. The test data establish how the calculation works. They say nothing about how fast an unfamiliar project will run.

| What could skew the result | What we checked |
| --- | --- |
| Waiting for a worker | Compare an assignment with queue time to one that starts immediately. The first historical forecast covers dispatch to finish. PLN's remaining AI time starts when DEV receives the feasible plan. No estimate includes the queue. |
| Waiting for an answer | A [question during repair](preview/phone-progress-question.png) paused the estimate. The [adjusted finish](preview/progress-answer.png) left the first projection intact. Tests removed DEV and repair waits from the appropriate steps, sample history, actual times, estimates, CLI and HTML. The CSV keeps real timestamps and separates `operator_wait_seconds`. |
| Human planning conventions | Check the PLN instructions in a conversation and on a sprint. The estimate covers AI elapsed time with parallel work counted once. Sprint planning sees the configured checks, repair allowance and, when there are five comparable runs, the aggregate post-plan range. No previous assignment text or account identity is included in that range. |
| A revised forecast hiding a miss | Keep the first published window and its origin. A later phase or a repair can give a new remaining range. New completions cannot rewrite earlier predictions. |
| A forecast past the old time limit | Reviewed work no longer has a whole-run budget, so no forecast is measured against one. In the [phone board example](preview/phone-progress-board.png) the repair started 311 seconds into a reviewed run and the board showed both missed earlier estimates and the original range, with no run-limit warning. Each step has its own guard instead: a silent REV turn stopped as stalled and kept the earlier round, and a sprint longer than the step limit concluded. |
| Mismatched work units | Compare runs with different limits, orders and model routes. The starting window uses the authorized limit. A later unit needs five examples with the same sequence of reports and builds. Time between units contributes to elapsed sprint time. A skipped unit has no invented duration. |
| Combining estimates with different clocks | In the separate timing test, five simulated prior runs gave a 3–8 second window. The featured sprint finished inside that interval. PLN estimated 1–3 minutes from the end of planning and that work finished early. A separate controlled case finished one millisecond late. Print and offline views preserved both comparisons and both proof images. |
| Sparse history or a different model | Require five comparable executions for a range. Prefer matching models. Identify when a range uses more than one model route. An unestimated run can add a duration to future history without contributing a prediction to the accuracy score. |
| Stopped or delayed work | Keep the actual milestones on interrupted, failed or stalled runs. Exclude these and automatic background continuations from completed-time comparisons. |
| Integrated checks in the queue | A Build behind an active integrated check showed one ahead. Restart interrupted the check and the Build ran. In a separate test, a queued check and one active assignment put the next Build two places back. Cancelling the check updated the other operator’s position to one without sharing details of the check. The fixture also compared equal creation times using IDs. |
| Private work | Check a different operator, another project and revoked access. The timing history belongs to the current operator and project. A queue count carries no other assignment details. |
| Comparing unlike workloads | Filter the [same project to medium-feature sprints](preview/progress-timing-filtered.png). Totals and typical errors reflected the filtered rows and survived refresh. The downloaded and copied CSV retained UTC timestamps, numeric seconds and both origins. Missing estimates stayed blank. Assignment text and spreadsheet formula markers stayed out of the export. |
| Consistently early or late | On eight simulated PLN estimates, seven finishes were in range and one late. The median distance from the midpoint was 46.5 seconds and the median signed difference was 10.5 seconds later. The whole-run history had only three predictions, so its directional result stayed hidden. |

The [mixed board](preview/progress-board.png), [phone timeline](preview/phone-progress-timeline.png) and [time comparisons](preview/progress-timing.png) illustrate a seeded project. The percentage in range counts only predictions with a matching measured outcome. The typical miss is the median absolute difference between the estimate midpoint and actual seconds. A long range can score well on coverage and still miss its midpoint by a wide margin.

A balanced error can still be large. For example, take six forecasts of 160–300 seconds, all centered on 230 seconds. With actual times of 100, 120, 130, 330, 340 and 360 seconds the signed median is zero, the typical miss is 110 seconds and all six runs fell outside the window. A zero signed median alone would miss the problem.

## Changes prompted by independent reviews

Independent model reviewers compared the implementation with the conversation, original source, delivery criteria and test cases. The following cases were added to the regression coverage. Independent reviewers rechecked the fixes for copied links, similar names, server questions, usage, Direct checks, queue positions and tray launchers against their original findings.

| Problem found | Check for the repaired behavior |
| --- | --- |
| A copied address from Docs lost its link in [a Markdown reply](preview/communication-copied-links.png). | Copy addresses from Docs and Roadmap with a chat selected, a stream filter and a phone draft. Check that the reply opens the intended record with just the project and record identifiers. A copied file address still needs a matching attachment on the reply. |
| A server setup question appeared in the tray but disappeared on Welcome. | Open [Check in before creating a project](preview/desktop-trial-ops.png). Select an older OPS conversation, retain pending drafts and hide the questions from other accounts. |
| On a phone, two similar project names could look identical. | Check the [project list](preview/switcher-similar-320.png) and both [question cards](preview/checkin-similar-320.png) with names that differ only after a long prefix. |
| The drawer showed stale usage as current. | Hold the drawer open across the reserve reset and the five-minute observation limit. Check [the last values and their ages](preview/usage-expired-phone.png) with a deliberately incorrect client clock. |
| A Direct check could pass on an old build artifact and add its own output to DEV’s patch. | [Run the same check](#files-created-by-a-verification-command) on the same candidate in a fresh chat and in a resumed chat. Retry with writes to source, a missing command and an edit during the check. Compare the original and downloaded patch bytes. |
| Queue counts omitted checks of the integrated commit. | Put a check of another operator’s commit ahead of a Build. Verify the count during execution and after cancellation without disclosing any private work. |
| Old links could open the wrong conversation. | Follow an image, Markdown or review link from a fresh phone browser across 501 newer chats and 105 turns. Distinguish expiry from denied access. |
| Copying a proof link from inside Review carried conflicting selectors. | Open the actual link for each round in a fresh phone browser. Both the failed and corrected images resolve to their own output IDs. In-app clicks still return to the same review. |
| Replaced decisions could fall out of feature context. | Publish a direct replacement and accept a proposed one under 21 newer rules. The feature keeps the current instruction. Competing stale proposals retire and an old editor cannot restore the superseded link. |
| Access denial looked like an offline host. | Open the desktop client against an invitation-required response, then grant access and retry. A temporary service failure keeps the current draft. |
| The new launcher could report success while an old binary was still serving the app. | Start 0.2.0 under a temporary account. Ordinary commands must leave the other build alone. Verify that only install stops the matching idle services before updating Applications. Exercise four concurrent launches, a replaced executable, separate servers, busy work and a PID pointing at the other server. |
| A plan required manual transfer, and a lost assignment response could repeat a charge. | Send an edited PLN reply to DEV while keeping other planning turns private. Drop the launch response and recover the same request with its original settings. |
| CLI retries could start a second paid assignment. | Drop responses to committed Admin and planned Live drive launches. Repeat them with the same request UUID and check that each has one receipt. Race two continuations of a chat and retry after newer work. The original predecessor and route remain bound. |
| Codex read-only mode could still read a sibling file. | First reproduce the read with a harmless marker. A review now sees this server as an Ask does, so run the same installed client and confirm that credentials stay hidden and the candidate refuses its writes. Only the steps on a Dependabot pull request keep confined inspection. |
| An approval could lack code evidence or apply to stale requirements. | Try a plausible verdict with no patch access, a positional array, a mismatched candidate and a replacement decision during queueing. None can produce approval. |
| Repair could obscure earlier work. | Reject a new requirement left unmet during repair. After reverting all edits in a repair and restarting the server, fetch the original patch as its owner and deny a different member. Identify a later editing run that may have changed the worktree. |
| Usage updates could be lost among progress events. | Emit 900 events and a usage change. Verify the next dispatch uses the recorded limit and stops if the usage update cannot be saved. |
| A long dev check could leave REV with an outdated usage reading. | Raise the primary reading from 39% to 96% before dispatch. Confirm the authorized fallback reviews the work. Lower the reading and check routing again on repair. When both readings reached the reserve, the host kept the evidence and stopped before dispatch. |
| A hard host stop left an inspection copy of the proof on disk. | Kill the test daemon during verification and during REV. On restart only the exclusive owner can clear abandoned scratch directories. The operator's worktree, patch and proof record survive. Expiring the proof removes its bytes and returns HTTP 410. Earlier files outside managed storage remain untouched. |
| An interrupted paired check could leave a checkout on the dev machine. | Kill the paired Linux runner during verification. A valid status or check request recovered abandoned checkouts before the free-space check. A busy runner, wrong identity, unrelated directory and symbolic link were left alone. Low disk space was simulated on the managed volume. PostgreSQL worked with both its socket and connection URL under long paths containing spaces. These were local runner fixtures. |

## Shared machines

The same dev machine was selected for two disposable projects. An active assignment, queued work for different logins and a pending job continuation were visible to the owner as counts. Detaching an old target did not hide outstanding work. The test blocked forgetting the machine until that work ended. Ask and ADM did not count as machine activity.

An owner paused a machine while a reviewed sprint was in flight. Work already accepted could finish and the requested continuation entered the queue. New submissions were rejected before dispatch. The suite forced a simultaneous pause and launch, replayed an accepted request and checked the state after a daemon restart. Machine registration, attachment, checks, configuration, target changes, pause, resume, detachment and removal also ran through the local CLI. The numbers cover Subfloor assignments. External machine activity requires a separate check.

A remote project admin requested a machine. The owner saw an outstanding follow-up in another project and compared the matching machines without starting a probe. Offering a machine left the old dev target in use. The project admin then configured and switched targets. A second verified Build used the new target and the earlier run still identified the original machine. Stale changes and a role revocation during an offer were rejected. These tests use a fixture runner.

### Agent-operated project setup

The `--ops-admin` exercise ran the real Linux daemon and project CLI with private accounts, scripted Codex, Claude Code and OpenCode responses, isolated repositories and a disposable Postgres cluster. A single ADM Manage request used the host's supported actions. The provider had read-only file tools. A normal Ask, a malformed final answer, a stale turn identifier and a user without an admin grant could not run the actions. A repeated request ID returned one receipt.

The host verified committed HEAD with a deliberately broken change left in the original working copy. It ran the proposed verification command, named checks, a Linux add-on and Live drive. A failing replacement preserved the working environment. Rotating the admin grant, changing trust or pausing the machine before transfer stopped the affected action.

A simulated SSH transport ran the bundled Linux installer and runner in a private dev home. ADM registered and paired Builder, tested a disposable PostgreSQL instance and activated the tested configuration. A second project reused the same runner. These checks cover protocol behavior and the Linux scripts. A real hypervisor, SSH trust enrollment, live tailnet, paid provider judgment and native Windows or Mac guest remain field tests.

The follow-up diagnosis checks exercise the difference between stale observations, a blocked runner and a check that returned a nonzero exit code. The host surfaces exit status, timeouts, changed files, silent drive results and skipped steps without forwarding private scripts or logs. Tests cover a failed named check, 127, pairing followed by a failed attachment, a new offer, continuation and access changes. An exit code by itself does not identify a root cause.

ADM Ask received an updated read-only summary on each turn. The test checked member and admin visibility, cross-project isolation and loss of access. A changed membership or an older Ask context without a membership fingerprint starts with a fresh provider context. The prior conversation remains visible to its authorized operator.

### Server DevOps

The `--ops-server` test started DevOps with no projects, enrolled a Linux dev machine using a simulated connection and the packaged runner, then offered the machine to a project after its admin requested one. It verified that an owner could continue the same conversation across providers and that an ordinary project admin had no access to the private server conversation. Missing or changed machine trust and stale requests stopped dispatch. A guest did not gain a fleet view through the project request.

The `--ops-onboard` test asked DevOps once to onboard synthetic v1 projects in a folder. One request found five folders, told a repository from a worktree and counted uncommitted changes, then added, exported, checked and imported the first v1 project and stopped at the second with the exporter's own error. No step handed the owner a command. The host refused the state folder, provider homes, hidden and credential folders, paths outside the home and a symbolic link out. A flagged export was imported only on a later owner request. One request stopped at the 40-step ceiling, and a cancel mid-goal kept the first receipt and ran nothing further.

The `--ops-fleet` test asked DevOps once to make a tailnet device a snapshot test box. It added the device, listed the fake hypervisor's VMs, adopted the clean snapshot, then started, checked and reset the box. It refused a production device, a production-tagged machine, names not in the host's lists and a reset of a machine that isn't a test box. One answer covered blocked work and a waiting question in two projects, with flags. DevOps cancelled the owner's queued work in another project. The audit listed a vault key by name and age, and its planted value appeared in no prompt, receipt or state file. A repository read gave branch, change counts and recent subjects, and refused a link out of the home and the state folder. Over the tailnet, a CLI update was refused with the reason.

The `--ops-limits` test let DevOps propose a machine for checks and showed that only the owner's request, with the host key on screen, approved it. A member, another admin and a stale key were refused. A box with something left on it was cleaned and back in use without a question; a saved sign-in went to the owner. A role's request was carried out as far as it can be undone. A project admin used DevOps over the tailnet for one project: every endpoint was tried with that admin's own requests, the picture its DevOps got held no other project, no address and no server setting, and its chats ended with the role.

In Chromium, `--ops-ui` exercised sign-in guidance, a setup question, enrollment, the owner's model choice, a project-admin goal and reopening the recorded result on a phone. DevOps has separate server conversations, uses a scoped inventory and has no provider tools. A project ADM conversation supports steering during provider work. Server DevOps accepts cancellation and follow-up messages after each turn. The same run checked the [DevOps screen](preview/devops-screen.png) on [an empty server](preview/ops-sign-in.png), with one machine and with eight: the chat list newest first with each chat's state, switching with separate drafts, New chat, the reference's waiting items, machines and projects from seeded data, examples and names that fill the message without sending, and [the list](preview/devops-chats-phone.png) and reference as drawers on a phone. A member was refused the machine and device lists.

### Versioned add-ons

The runner and host exercised the Linux packs with Git 2.56.1, PostgreSQL 18.7 and PM2 7.0.1 on Node 24.22.3. Each exercise ran in private scratch space. The PostgreSQL test wrote and read a value. The PM2 test ran a short process with a private home. A separate failure case interrupted cleanup inside an isolated Linux process namespace and checked that the namespace exited. The tests did not use an existing database or process manager.

Two projects used the same paired runner. The browser test changed a shared prerequisite and checked the effect on both projects. One repair and retest cleared the fault. The project-specific verification commands survived. A legacy runner showed limited evidence. An upgrade required an explicit project change.

The macOS and Windows runner fixtures simulated system commands and installation layouts. Coverage included Xcode tools, Git and PowerShell, selection between installed Revit years, .NET and a round trip through a temporary add-in manifest. Testing on a real Mac or Windows desktop, authenticating to Autodesk and loading a project's add-in remain outstanding.

## Test files

The `--test-files` exercise ran the real Linux daemon on one computer with small made-up files. Verification and Live drive on the server read a file through `SF_TEST_FILES` in the Bubblewrap sandbox and could not change it. The bundled runner script ran the paired side over a test transport: it received only changed files, replaced a spoiled copy, dropped removed files, and an older runner was named. The test box and the model providers were fixtures. A 300 MB file was added and fetched without the server holding it in memory. `--test-files-ui` drove the screen in Chromium at 1920 and 640 px, light and dark.

The Windows path ran under the runner’s Windows stand-in on Linux. A real Windows run follows after the release. A real test box and a real paired machine remain field tests.

## Imported production health summaries

A disposable host used synthetic observations only. Both the CLI and the server rejected malformed exports, unknown fields and extra text. Only the local server owner with project admin access could retrieve summaries. Role changes and project removal revoked access. The tests compared adjacent windows, skipped an incomplete comparison and checked concurrent writes, restart, expiration and explicit clearing. The retained request records omitted payloads. Import and comparison produced no chat, model request or job. A separate browser test opened [the ADM draft](preview/diagnostics-draft.png), submitted it to an isolated stub once and recovered a lost response. No duplicate question appeared. Clearing the snapshots preserved other drafts.

## Shared-server load

The disposable fixture put 3,160 conversations and 18,960 turns across 17 projects on a single machine. Two clients belonged to the active operator. A third belonged to a team member and a fourth to a user in another project. We compared the interval from the first to the eighth streamed progress message before and after the change.

| Per client over seven updates | Full state reads before | Full state reads after | Response bytes before | Response bytes after |
| --- | ---: | ---: | ---: | ---: |
| Operator desktop | 7 | 0 | 3,575,306 | 1,491 |
| Operator phone | 7 | 0 | 3,575,306 | 1,491 |
| Team member | 7 | 0 | 8,904 | 0 |
| Another project’s member | 7 | 0 | 5,964 | 0 |

The operator's devices fetched short activity updates. The other logins received no notification for those messages. Public project changes, queue positions, steering receipts, delayed reads, permission changes and reconnecting with a draft were exercised separately. These byte counts cover response bodies in the measured interval, excluding transport overhead. The phone used a narrow browser and a simulated private Serve connection.

Adding names and numbers initially slowed the most active project. The conversation list could inspect all 2,400 project labels for each of 500 visible chats. The updated queries select the visible runs first, then look up just their labels. The project, owner and conversation must all match.

The following comparison ran the previous query, the updated one, then the previous one again against the same disposable database. Each cell gives the median of ten requests after the first read. The fixture used two optimized Linux builds with the same database schema. The matching chat lists, turns, sprint cards and timing results survived all five restarts.

| Database condition | Read | Original | Updated | Original again |
| --- | --- | ---: | ---: | ---: |
| Newly populated | Busy project | 118.6 ms | 44.3 ms | 113.1 ms |
| Newly populated | Timing history | 83.8 ms | 15.7 ms | 87.0 ms |
| After PostgreSQL refreshed label statistics | Busy project | 47.2 ms | 45.6 ms | 45.0 ms |
| After PostgreSQL refreshed label statistics | Timing history | 19.6 ms | 16.4 ms | 22.5 ms |

The largest difference was immediately after loading the data, before the database had gathered statistics. Afterward the time to open a busy project was similar on both builds. A separate access test opened the 600th conversation alongside the 499 newest peers and excluded labels belonging to a different project, login or conversation.

The 0.3.1 Linux host process used 15.0 MiB of resident memory before the read test and 27.0 MiB afterward, with a peak of 27.0 MiB. This excludes PostgreSQL, desktop clients, browsers, checks and provider processes. The following requests used the local fixture. Interactive model and dev loads will differ.

| Request | Clients | Reads | Median | 95th percentile | Largest response |
| --- | ---: | ---: | ---: | ---: | ---: |
| Tray status | 1 | 20 | 1.5 ms | 3.7 ms | 31 bytes |
| Check in | 1 | 20 | 1.8 ms | 2.9 ms | 87 bytes |
| Project badges | 1 | 20 | 6.6 ms | 8.5 ms | 851 bytes |
| Timing history | 1 | 20 | 15.8 ms | 23.8 ms | 38.8 KiB |
| Busy project | 1 | 20 | 42.7 ms | 53.0 ms | 592.0 KiB |
| Project switching | 3 | 34 | 35.1 ms | 43.0 ms | 592.0 KiB |

## Reproduce the 0.3.3 checks

Use a source checkout and the trusted local build from that checkout. The packaged app works without the test tools. The full Linux check uses the [build prerequisites](start.md#run-the-app), browser and native media tools including Chromium, Firefox, FFmpeg, Xvfb, xdotool, `gtk-launch`, a session D-Bus and the Python dbus and Xlib modules. The desktop checks find controls by their accessible names, which needs PyGObject and AT-SPI. Capturing the tray menus additionally requires GTK 3 and DbusmenuGtk3. The native harness checks also need the installed Codex, Claude Code and OpenCode CLIs. Those tests use isolated temporary profiles and loopback fixtures.

Run the builds in sequence. The following assumes the pinned npm dependencies and Cargo crates are already available locally. Run `npm --prefix web ci` if you need to prepare the web dependencies. These commands exercise a disposable local environment and generate a local documentation reference site for verification.

```sh
source scripts/env
cargo fmt --all -- --check
cargo fmt --manifest-path desktop/Cargo.toml -- --check
cargo test --locked --offline
cargo test --locked --offline --jobs 2 --bin subfloord native_bot_repair_boundaries -- --ignored
cargo clippy --locked --offline --all-targets -- -D warnings
cargo build --locked --offline --release
cargo test --locked --offline --release --manifest-path desktop/Cargo.toml --features custom-protocol
cargo clippy --locked --offline --release --manifest-path desktop/Cargo.toml --features custom-protocol --no-deps -- -D warnings
cargo build --locked --offline --release --manifest-path desktop/Cargo.toml --features custom-protocol
node scripts/feature-guide.mjs
npm --prefix web run check
npm --prefix web test
node tests/guide.mjs
node scripts/docs-site.mjs
node tests/docs-site.mjs
npm --prefix web run build
python3 -B tests/integration.py --docs
scripts/package-linux
bundle=dist/subfloor-next-0.3.3-linux-x86_64.tar.gz
(cd dist && sha256sum --check subfloor-next-0.3.3-linux-x86_64.tar.gz.sha256)
python3 -B tests/package.py "$bundle" --exercise --native-steering --desktop
```

The public Pages URLs resolve against the static HTML generated by `node scripts/docs-site.mjs`.

The archive check extracts into a temporary directory, verifies the checksum and shipped files, registers a launcher under a private home and runs the suites serially against the extracted executables. The local reference site is generated under `dist/docs-site`. Its checks cover the correspondence between the standalone guide, rendered guide, screenshots, checklist and manual section destinations. The archive checks exercise the configured product help URLs using local fixtures. These checks work offline. To inspect the release with fresh synthetic screenshots, append `--capture /tmp/subfloor-screens` to the `tests/package.py` command. Choose a new directory. Each suite writes its own folder. The command leaves the published guide unchanged.

With earlier trusted archives, exercise both upgrades, their backup and restore paths, and the launcher in temporary app directories.

```sh
previous=dist/subfloor-next-0.2.0-linux-x86_64.tar.gz
python3 -B tests/upgrade.py dist/subfloor-next-0.1.0-linux-x86_64.tar.gz "$bundle"
python3 -B tests/upgrade.py "$previous" "$bundle"
python3 -B tests/launcher.py "$previous" "$bundle"
previous=dist/subfloor-next-0.3.0-linux-x86_64.tar.gz
python3 -B tests/upgrade_review.py "$previous" "$bundle"
python3 -B tests/upgrade_trial.py "$previous" "$bundle"
```

For a previous build supporting both reviews and integrated verification, use `python3 -B tests/upgrade_review.py PREVIOUS.tar.gz "$bundle"`. Use trusted Linux archives with their checksums. An isolated run between two development builds of 0.3.0 produced an approved patch, integrated it, ran a Linux and PostgreSQL check and then upgraded across the named-check migration. The existing approval, evidence, patch and Git export remained available. A new integrated check passed and both results survived another restart. In a second upgrade, the earlier result lacked any record of pack versions. It remained visible as historical evidence, and a fresh check gave the operator a current result. This additional fixture requires a baseline with integrated verification, so use the ordinary upgrade test above for 0.1.0 or 0.2.0.

For an earlier 0.3.0 trial with numbered feature launch, run `python3 -B tests/upgrade_trial.py PREVIOUS-TRIAL.tar.gz "$bundle"`. Use the original archive name and its adjacent checksum. This exercises the real launchers on an unused loopback port with fixture providers and a disposable home.

### Live provider checks

Two opt-in scripts drive a disposable trial server with the real installed CLIs. Everything else above uses scripted fixtures. Both stop and delete their trial on exit, never touch the ordinary server and accept `--root CHECKOUT`, `--strict`, `--keep` and `--port`.

```sh
python3 -B tests/live_claude.py                          # needs a signed-in Claude Code. About one cent of Haiku usage.
SF_LIVE_OPENCODE_KEY="$KEY" python3 -B tests/live_opencode.py # provider, URL and model default to Ollama Cloud. A few small turns.
```

Without `SF_LIVE_OPENCODE_KEY` the OpenCode script prints SKIP and exits 0. The key is read from the environment only, stored in the trial's vault on standard input (`sf vault add`) and checked not to appear anywhere else; OpenCode sees only its run token. Add `--fake` to run its control flow against the fake ACP child with no provider.

## Operating boundaries

The model decisions in automated tests are scripted. This tests the delivery logic and actual CLI behavior. A model's judgment on an unfamiliar real project still needs evaluation. This release assumes a trusted Linux runtime account and trusted collaborators. Ordinary editing sessions have different permissions from confined review sessions. Keep production credentials and access outside the runtime and dev guests.

No live GitHub merge, private tailnet connection, physical VM deployment, macOS or Windows client release, billed model request or production action was used for this verification. A check or approved candidate is evidence for that tree on its assigned dev target. The operator owns integration and release.

---

# Historical verification for Subfloor Next 0.2.0

Tested on Linux using disposable repositories, databases and application directories. The existing app stayed running.

| Check | Result |
| --- | --- |
| Host and desktop | 26 host tests and 4 release desktop tests passed. Host Clippy passed with warnings denied. |
| Web | Four tests passed. Svelte reported zero errors and warnings. |
| Installed Codex 0.178.0 | In a loopback-only network namespace with temporary CLI state, two requests to a fake Responses server retained the exact native thread ID, prompt cache key, prior answer, tool definitions and initial input prefix. The second caller input contained only the new request. |
| Installed Claude Code 2.1.353 | In a second loopback-only network namespace with a temporary home, the restricted CLI sent two turns to a test Messages endpoint. The exact session ID, tools, prior reply, single boot marker and new message were verified. |
| Packaged application | The extracted 0.2.0 archive registered its launcher under a temporary XDG root. The full integration and Chromium suite passed with the packaged host and UI. |
| End-to-end session handling | The Rust host and deterministic Codex and Claude fixtures exercised exact-ID resume, native compaction reports, mismatched-session rejection and switching providers and models. A 122-exchange handoff carried the original requirement and a mid-thread correction. Markers in progress, patches and verification were absent. Large messages triggered automatic excerpts at 64 KB. Original rows remained available. |
| Chromium | Verified the usage drawer and personal presets, model switching, light mode persistence, saved chat and Markdown documents, feature scope, card movement, a three-way stream split, old links, blockers, decisions, flags, skill assignments, Admin inspection, review links, sprint reconnect, all four viewers and narrow layout. |
| Project boundaries | Tested another member, another project, stale document updates, cyclic blockers, partial split rollback, assigned skill loading and revocation, private history, large documents, proof expiry and persistence after restart. |
| Upgrade | Started the 0.1.0 package with sample state, upgraded it to the 0.2.0 package, created a feature and restarted. Verified the previous chat, project, preference and decision plus the new feature. |

**Limits of 0.2.0.** The installed CLI tests ran independently of the Rust harness fixtures. They did not measure billed cache hits. No paid provider turn or real Claude login was used in this round. The earlier live-edit failure remained unverified. Hosted sessions may create local CLI logs outside the output retention policy. A real unattended multi-role sprint, v1 import, remote dev verification and platform packaging beyond Linux were outstanding in 0.2.0.

## Reproduce 0.2.0

After building both host and UI, run the following from the source checkout.

```sh
source scripts/env
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo test --release --locked --manifest-path desktop/Cargo.toml --features custom-protocol
npm --prefix web run check
npm --prefix web test
python3 tests/cli-continuity.py
python3 tests/claude-continuity.py
python3 tests/integration.py --browser
python3 tests/upgrade.py dist/subfloor-next-0.1.0-linux-x86_64.tar.gz dist/subfloor-next-0.2.0-linux-x86_64.tar.gz
```

[Light chat](preview/light-chat.png) · [Kanban](preview/light-roadmap.png) · [Docs](preview/docs.png) · [Skills](preview/skills.png) · [Usage](preview/usage.png) · [Admin](preview/admin.png)

---

# Historical verification for Subfloor Next 0.1.0

Tested on Linux x86-64 with PostgreSQL 18, Rust 1.100.1, Node 24, Codex CLI 0.178.0, Chromium, and WebKitGTK. Builds used no more than two Cargo jobs. All application data used for testing was disposable.

| Check | Result |
| --- | --- |
| Rust host and CLI | Nine tests passed. Formatting and Clippy passed. |
| Tauri client | Four tests passed. Linux tray counts, hide, restore, retry, single instance, reload, quit and failure to initialize the tray were exercised on a virtual display. |
| Svelte | Four tests passed. Type checking reported zero errors and warnings. |
| Release bundle | Extracted to a different directory. Registered in a temporary XDG applications directory and launched through GTK. The release host started a private database. The native client loaded the UI, and a CLI-created project appeared in it. The daemon remained reachable after client exit in the separate lifecycle check. |
| Real Codex | An Ask turn answered using an active project decision. A Build turn reached the model but the nested sandbox denied the provider's command socket. The saved check caught the unchanged bug. Live file editing and native delegation remain unverified. |
| Deterministic CLI fixture | Real Git edit in an isolated worktree, patch application check, original checkout unchanged, local Bubblewrap checks, failed and remote verification, cancellation, sprint reconnection and interrupted host recovery passed. |
| Browser | Chromium opened the four output types, zoomed an image, played and sought a video, navigated slides in an isolated frame, viewed Markdown and completed a sprint after reconnecting. The phone layout was tested at 390 px. |
| Access and retention | Tested private Unix proxy socket with simulated identities. Checked cross-origin and forged-header refusals, membership, decision publication, user preferences, private conversation access, output reads after moving a worktree, expiry and binary reclamation. |

## Repeat the critical path

`python3 tests/integration.py --local-access` makes a scripted turn, inside the real harness mask, try the loopback port, the Serve proxy port with forged headers, the owner token and the browser profiles, then checks the link, the cookie and a restart in Chromium.

After building from source, run `python3 tests/integration.py --browser`. This uses a deterministic CLI fixture and exercises the whole host. The fixture never contacts a model.

For a real provider check, run `python3 tests/integration.py --live` from a normal Linux terminal with a signed-in Codex CLI. This explicitly makes a model call using a disposable arithmetic project. It checks the resulting patch and verification status before stopping its own temporary database and removing the fixture. The command honors `SF_CODEX`, `SF_MODEL` and `SF_EFFORT`. Leave `SF_CODEX` unset for the installed Codex CLI.

The automated tests make no production calls. A live Tailscale deployment, real shared VM execution, Windows and macOS packaging, and signed updates have not been tested.

## Screenshots

[Linux desktop from the extracted archive](preview/desktop.png) · [Browser chat with fixture evidence](preview/chat.png) · [Phone layout with fixture sprint](preview/phone.png)
