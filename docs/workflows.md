# Illustrated workflows

[All documentation](README.md) · [Requirements](requirements.md) · [Verification](verification.md)

## Connect your first project

1. From the extracted Linux package, run `./scripts/subfloor setup` and open the address it prints, or the [Linux tray app](#use-the-linux-tray). See [Operate and upgrade the host](#operate-and-upgrade-the-host).
2. Open **Check connections**, sign in on the server and choose **Refresh**. Then choose **Ask DevOps** on Welcome. DevOps walks you through the rest of setup and can take over supported machine setup once Codex or Claude Code is connected.
3. Choose **Existing repo** and enter its absolute path on the server. For **New project**, enter a new folder name under an existing parent. Subfloor creates the initial Git commit.
4. Start with **Solo** and **Local · this server**. Enter a trusted verification command if you have one. Choose **Add project** or **Create project**. If you’re bringing over records from v1, [transfer them](#transfer-v1-knowledge) before starting a chat.

Checks I01 I02 A01 D01 U04 U05

![Welcome](preview/setup-welcome.png)
![First project on a phone](preview/setup-welcome-phone.png)
![Connections](preview/connections.png)
![First chat](preview/new.png)

## Use the Linux tray

1. Setup adds **Subfloor Next** to Applications when you have a desktop session on the machine. Open it from there. Keep the install in a permanent directory.
2. Close the window to hide it. Select **Show** in the tray or open the app again to restore it. The tray needs a session D-Bus and an AppIndicator-compatible panel.
3. Look for the Subfloor mark, two blue tiles over an orange one. An amber dot means **Action needed**. Open the menu for counts or a connection warning.
4. Choose [Check in](#check-in-across-projects) for questions. A lead waiting for a live answer counts in both **Running** and **Action needed**. Check **Jobs** for failed background commands.
5. **Switch server** changes the client’s destination. **Quit** leaves the host and its work running. When idle, `./scripts/subfloor stop` stops the local host.

Checks U04 S03 S04 U08 W06

![Regular app on KDE](preview/desktop-kde-regular.png)
![Tray needs attention](preview/desktop-kde-trial.png)
![Waiting for an answer](preview/desktop-trial-question.png)
![Check in from the tray](preview/desktop-trial-check-in.png)
![First launch](preview/desktop-trial-welcome.png)
![Before the first project](preview/desktop-trial-ops.png)
![Regular tray with sample counts](preview/desktop-tray.png)

## Switch projects from the drawer

1. Select the **Subfloor logo** at the top left. Search by project name or checkout path. Pick a project to switch. Return to it in this window to pick up your chat or draft.
2. Point at or tap a sign under a project to inspect it without switching. Amber means you have a request. A green package marks an [unread result](workspace.md#switch-projects). Verification clears notices for that work. You can also clear one by bringing its message into view in the foreground chat. [Check in](#check-in-across-projects) takes you to waiting work.
3. To open the current repository, choose **Status → Repository**. For a local checkout, **Copy path** gives you the path on the server.
4. Choose **Global settings** from the drawer for personal preferences and connections. Its **Defaults** set models, delivery, team size and command access once for every project. Change a project that differs in its **Settings**, where **Use global default** gives it back. **Commands** is **Approve for me** or **Full access**.
5. Keep your provider keys in **Global settings → Vault** and one project's in its **Settings → Tokens**. They serve your own runs; the server owner also keeps project tokens such as GitHub there. Use **Rotate** to change a value. See the [token vault](workspace.md#token-vault).
6. The server owner sees what all projects' agents used in [Global settings → Token analytics](workspace.md#token-analytics).

Checks S01 U15 U16 U17 U19 M10 M11 S11 U18 M21

![Personal project activity](preview/project-drawer.png)
![Project drawer on a phone](preview/project-drawer-phone.png)
![Names that share a prefix](preview/switcher-similar-320.png)
![Appearance and chat history](preview/global-settings.png)
![Status and the repository link](preview/status-repo.png)
![Project search in the Linux client](preview/desktop-project-search.png)

## Make the workspace yours

1. Open **Settings → General → Appearance**. Choose **Light**, **Dark** or **System** under **App theme**. Select **Save preferences**. Switch projects and check that your theme follows you.
2. In **Chats**, pick a numbered agent. Each group shows free seats. Search that agent’s history, including closed chats. **Current** marks where you’ll return. Opening an older chat moves the marker. Reading a preview leaves it in place.
3. On a phone, use **Check in** for open questions, **Chats** for a quick reply or **Docs** to read a spec. Read and change your own choices in [Decisions](#keep-project-knowledge). A theme or reader preset belongs to your login.

Checks U01 U02 U03 U07 P03

![Centered tabs and search](preview/workspace-chats.png)
![Light theme in chat](preview/light-chat.png)
![Sprints](preview/light-sprints.png)
![Reading project documents](preview/light-docs.png)
![Personal settings](preview/light-settings.png)

## Compare two projects in the Linux pilot

1. Open **Subfloor Next** from [Applications](#use-the-linux-tray). Use one local project in a separate clone or pause its original runtime. Tasks use your provider accounts. [Ask ADM to set up a check](#set-up-a-project-with-adm), then [save Quality](#set-up-quality-once) and deliver a quick feature. Check the evidence and send a follow-up.
2. On another project, choose the actual dev environment. Look at availability, the add-ons the project needs and a passing project check. Your two projects can use the same machine and still keep different settings.
3. Switch projects while DEV works. Check the active agent in another tab or on a paired phone. On a Team project, try a numbered sprint. Compare review, automatic repairs, the report and the final handoff with the original workflow.
4. Use the original Subfloor comparison from the documentation index to see the remaining differences. If something slows you down, keep a short example with the goal, the result and the missing step. Keep secrets out of the example.
5. For original Subfloor, [transfer project knowledge](#transfer-v1-knowledge) before starting a chat in each destination. For a previous Next build, use the [backup and upgrade procedure](#operate-and-upgrade-the-host).

Checks I01 I02 I03 I05 I07 Q01 S01 U04 U06

![Tray menu with counts](preview/desktop-trial-tray.png)

## Onboard a machine with DevOps

1. Give a disposable test guest a [shared test account and unattended access](tailscale.md#baseline-for-every-test-vm). Enable Tailscale SSH for that account and designate the guest with `tag:sf-test`. The host discovers it automatically.
2. Check the [shared test boxes](admin.md#use-test-boxes) in **Admin → Environments**. Every project can borrow a compatible guest. The host checks it before lending. To prepare it early, open **Admin → Server → Guest maintenance**, choose **Prepare guest** and select **Run when idle**.
3. For saved dev checks, use **Add environment** and choose the shared machine. Each project keeps its own checks. A loan leaves the current dev target unchanged.
4. Only for a separate pinned SSH connection, use **DevOps** and the [private connection steps](tailscale.md#let-devops-enroll-a-trusted-dev-machine). The approval and enrollment screens below cover that option.

Checks D19 D07 S07 A06 D03

![Before the first project](preview/ops-start-phone.png)
![Account setup](preview/ops-sign-in.png)
![DevOps pairs a Linux machine](preview/ops-enroll.png)
![Enrollment receipt on a phone](preview/ops-enroll-phone.png)

## Set up a project with ADM

1. As a project admin, choose **ADM → New chat → Set up this project** or **Admin → Environments → Manage with ADM**. Check any draft already open. There is no mode to switch: ADM answers a question and acts on a request.
2. Describe the outcome, such as “Use Builder with PostgreSQL, run the usual checks and exercise the checkout flow.” ADM inspects the repository and runs the setup. The server checks its authority before acting.
3. Look for the committed revision, check results and active target in the receipt. A failed baseline keeps the old settings. A machine that was attached during setup can remain available.
4. For a test on a shared guest, specify the platform and required tools. The host handles reservations and supported repairs. Only request a separate dev target if the project needs one.

Checks D18 D07 D05 D08 A06

![Setup draft for ADM](preview/adm-setup.png)
![Verified dev target](preview/adm-receipt.png)
![Read the result on a phone](preview/adm-receipt-phone.png)

## Open the manual

1. Ask DevOps or ADM first. Both read this manual, do the steps their role covers and hand you only what needs a person.
2. Where setup takes several steps, choose the circled **i** beside it. For example, open **Settings → Connections → Remote access → i**. The matching public manual opens in a browser. The circled **i** beside the **Settings** title opens the whole manual.
3. Follow the links or search the manual for another section. Return to the app. Your active dialog and draft are still there. Help links work the same from a shared server. For project documents, use the main **Docs** tab.

Checks U12 Q04 M16

![Subfloor Help](preview/help-workspace.png)
![Help for this feature](preview/help-models.png)
![Find a section](preview/help-search-phone.png)
![Delivery on a phone](preview/help-delivery-phone.png)
![Narrow display](preview/help-admin-small.png)

## Ask an agent for setup help

1. Give any role the goal. For example, ask “What do I need to use Live drive in this project?” The agent can use the current product docs and explain the next step.
2. To request an exact section, type `$subfloor-docs admin#live-drive` on its own line. Add your question below. Product help is separate from project Docs.
3. If you want ADM to change the dev setup, tell it the result you want. Check the host receipt before relying on the change. Use shared test boxes directly for a test.
4. For offline manual lookup before signing in, run `./scripts/subfloor cli docs` from the Linux installation. Try `./scripts/subfloor cli docs "subagents"` or use `--list` to see the available sections.

Checks M20 D20 U13

![DevOps names the relevant guide](preview/ops-docs.png)
![Look up setup steps on a phone](preview/ops-docs-phone.png)


## Ask, build and review

1. In **Chats → DEV → New chat → Ask**, try “Where does this project calculate the total?” Ask runs commands to find out and never edits files. For test suggestions, ask ADM.
2. For a quick change, select **DEV → Build**. Sending the request starts one DEV turn and any saved check. The first edit uses a separate worktree from committed HEAD. Follow-ups keep that worktree until the work is merged. Uncommitted edits stay in the source checkout.
3. To add a reviewer in Solo or Team, choose **Review & Live drive → Independent review with REV** before sending. Confirm the saved check and REV model. Optionally add [Live drive](#set-up-live-drive). Choose **Apply options**.
4. Send the message. It appears under **Sprints → Builds** as a numbered quick fix. If you want subagents, name the models and assignments in chat. Open **Review changes** to inspect the result.

Checks W01 W02 W03 W15 W17

![Build options](preview/build-live-drive.png)
![Chat result](preview/chat.png)
![Phone review](preview/phone-build-review.png)

## Read an agent's answer

1. Ask a role a question or give it an assignment. A short question can get a short answer. For a change, look for the result, what ran and anything still unverified.
2. Look for the item’s number and display name together. Open the linked feature and spec to check the scope. A result link can open a run attachment. A help link opens the relevant section of the public product docs in your browser. Keep your chat draft open while you read.
3. For a command, review the target and use **Copy**. A command in a reply is advice. When ADM acts, look for the separate host receipt and the result of the check.
4. Save useful instructions to project Docs if others should be able to read them. Temporary evidence can expire. Record the important observation in words.

Checks U13 U14 O01 O06 P05 P06 D18

![Feature and spec](preview/communication.png)
![Result with proof](preview/communication-phone.png)
![Copied links in chat](preview/communication-copied-links.png)
![Copy a check](preview/communication-check.png)
![Instructions on a phone](preview/communication-check-phone.png)

## Set up Quality once

1. In **Settings → Model presets → Delivery defaults** choose **Use Quality for quick and medium**. Add **Live drive** to either workload if it should exercise the running candidate. Select **Save defaults**. Your choice follows your account in this project.
2. In an empty DEV chat, choose **UI fix or bug**, or **Build** and then **Medium feature** from the button by the message box. The line below shows the delivery choice. Describe the change and send. The new quick fix appears on the board.
3. If a check or scenario is missing, choose **Open Admin**. Tell ADM what success looks like. Return to your draft once ADM has tested the settings. An existing ADM draft stays intact.
4. **Live drive** includes automatic repairs. You can change the delivery options for one request. For example, use **Direct this time** if you want to proceed without independent review.

Checks W23 V22 V16 W17 Q06

![Pick a card](preview/delivery-start.png)
![Personal settings](preview/delivery-defaults.png)
![Saved options on a phone](preview/delivery-defaults-phone.png)
![One choice to start](preview/delivery-start-phone.png)
![Open Admin from a draft](preview/delivery-drive-setup.png)
![Ready to send](preview/delivery-quality-phone.png)
![Sprint settings](preview/delivery-sprint.png)

## Let an agent consult another model

1. Save DEV choices in **Settings → Model presets**. Open a Build or an Ask with any role and any model, then open **Subagents**.
2. Select the saved presets the agent can ask. Check their providers, efforts and fallback rules. Choose **Allow for this Build** (or **Ask**). Review your request and send it.
3. Tell the agent which models to consult. Each subagent reads the project and gives read-only advice. Several can work at once, including during repairs. The agent integrates the advice and the usual verification still applies.
4. Open **Subagents** in chat or Review to see the calls, status and reported input and output tokens. **Status** shows the selected result in Review or the latest turn in chat. An unknown count can still represent paid usage.

Checks W03 M16 M05 M06 W07

![Allow presets](preview/helpers-choices.png)
![Phone choices](preview/helpers-phone-choices.png)
![320 pixel screen](preview/helpers-narrow-choices.png)
![Reserve rule](preview/helpers-reserve.png)
![Live steering](preview/helpers-phone-live.png)
![Call details](preview/helpers-phone-receipt.png)
![Status drawer](preview/helpers-usage.png)

## Ask another role about an answer

1. Under a completed reply, choose **Ask another role**. Pick a different role in this project. For example, take DEV’s proposed change to ADM to ask how to test it.
2. Enter your question. Choose whether to include a request and an answer excerpt. Check the preview. Quoted skill names stay inactive.
3. Choose **Draft for ADM** or the other role you selected. Review the message and model in the composer. If the role already has a draft, open it first or choose another role.
4. Choose **Send** to start a new private Ask. Use **Open source result** to revisit the original turn. The new role gets your message. Its session is separate from the original worktree. Use a reviewed Build when you need an independent verdict.

Checks W16 W13 W01 U09

![Choose a role](preview/roles-handoff.png)
![Edit the draft](preview/roles-composer.png)
![Solo on a phone](preview/roles-phone-solo.png)
![After a Build](preview/roles-phone-candidate.png)

## See which dev checks ran

1. A single verification command works on its own. For separate results, open **Admin → Environments → Configure → Additional checks · Advanced**. Choose **Add check**, enter a short name and a command, then **Save changes**. Update older paired runners first.
2. **Verification** always runs first. Add up to 12 checks. Move them into the order you want. Each starts from its own copy of the same candidate. A failed or blocked step skips those after it, unless it fails without the change too: then the next ones still run, and REV judges it.
3. In **Review → Verification results**, compare individual checks on the original and the repaired candidates. Each shows its time and outcome. Open **Verification log** for the combined output.
4. The sprint report keeps the results for each round. After integration, **Git handoff → Integration** checks the actual commit and keeps a separate record.

Checks V07 D12 D14 V05 V19

![Configure](preview/checks-configure.png)
![Start a sprint](preview/checks-sprint.png)
![Both rounds](preview/checks-build.png)
![First round](preview/checks-original-phone.png)
![After repair](preview/checks-repair-phone.png)
![Integrated commit](preview/checks-integration.png)

## Set up Live drive

1. As a project admin, choose **Admin → Environments → Configure** on the dev target. Save a **Verification command** such as `python3 -B -m unittest discover` for a Python suite. Local checks run in an isolated copy of the project with the server's network. CI is optional. Files the tests need that stay out of Git go under **Admin → Test files**; checks and the Live drive read them in `SF_TEST_FILES`.
2. Add a **Live drive script** or adapt **Use HTTP example**. Start the candidate, exercise a behavior, log the result and exit nonzero on failure. For example, compare the token totals in a running dashboard with the session records from two projects.
3. Write any proof images or videos directly into the directory named by `SF_PROOF_DIR`. The host collects them all after each round. Choose **Save changes**, then **Check** the environment.
4. **Live drive** includes REV and automatic repairs. A repairable failed interaction goes back to DEV. The host checks and drives the new candidate on the same dev target. REV needs a passing drive to approve it.

Checks D12 D14 V07 V08 V14 D21

![Live drive script](preview/live-drive-configure.png)
![Ask ADM to set it up](preview/delivery-drive-admin-phone.png)
![Return to the draft](preview/delivery-drive-return-phone.png)
![Included repairs](preview/delivery-drive-included.png)
![Repairs on a phone](preview/delivery-drive-included-phone.png)
![Interaction log](preview/sprint-evidence.png)
![Phone setup](preview/live-drive-configure-phone.png)

## Review a spec before building

1. In a Team project, open **Docs**, choose a saved active spec and select **Review spec**. Pick a REV model and choose **Send**. This starts one private read-only chat. A review is optional.
2. Open **History → My reviews**. Choose a request to switch between the reply and the saved spec REV read. **Historical** means the shared document has since changed. Choose **Open chat** to continue privately.
3. For any editable doc or spec, use **History** to compare earlier saves with **Current**. Choose **Restore** on a prior version, review the draft, then save as a new revision. History retains up to 20 earlier revisions within 4 MiB of prior bodies. Frozen specs stay fixed.

Checks V11 V23 P09 P10

![Review request](preview/phone-review-spec.png)
![Saved revisions](preview/spec-history.png)
![Review in chat](preview/spec-chat.png)
![Earlier version](preview/phone-review-source.png)
![Restore draft](preview/phone-restore-preview.png)

## Start a role on a task

1. Open **Chats → PLN → New chat** and choose **Start a mini-sprint**. Say what you want in a sentence, drop a screenshot, or just start.
2. PLN asks what would change the result, drafts a short spec and goes through it with you.
3. Once you agree, say **go**. It starts from that message, and the reply shows what started, on which models, with **Cancel**. Nothing runs before that.
4. DEV builds it in a new chat, REV reviews it, and PLN sums up the result and saves the spec and docs.
5. Try the other cards: PLN writes a spec or starts a sprint on one that is ready. DEV fixes what you show it. REV audits data leaks, memory or tests. ADM sweeps the flags, adds a machine or sets up the project.

You can also ignore the cards and write. Drop, choose or paste a file. Chats can close automatically after work and outstanding actions finish. Save a copy first because closing deletes ordinary attachments and keeps their names. On a computer you can also open a picture an agent made, mark it up and choose **Add to chat**; open that redline to **Attach to spec**, and it stays until that work is done: the spec frozen or retired, or the feature shipped.

Checks W25 W24 W17 W27

## Take new work to PLN

1. Tell DEV about something new, for example **add discount codes to invoices**. DEV says in a line that it needs a spec, and its reply gets **Take it to PLN**.
2. Choose it. A new PLN chat opens with a draft of what you and DEV worked out. Edit it and send. Nothing left the DEV chat before that.
3. To stay with DEV, write **just do it here**. DEV does it and does not offer again.
4. Ask REV why something is broken. When the fix is clear, its reply offers **Take it to DEV** as a quick fix.

Checks W26 W24

![Take it to PLN](preview/take-to-planner.png)

## Let a role open the launch form

1. In a chat, say what you want done. For example, tell DEV **the invoice total comes out one short, fix it**. Settle the details in a message or two.
2. The role's reply opens the launch form over the chat, filled in: **Quick fix** from DEV, **Sprint** from PLN, the scope, who runs it and the options you discussed. One line says what will happen. Anything the server changed is listed under it.
3. Check it and press **Enter**, or choose the Start button. Nothing runs before that. **YOLO** is on only if you asked for it in your own message; the form quotes your words. **Merge when verified** is on unless [merging deploys to a server](delivery.md#merge-a-pull-request-subfloor-opened); untick it to merge the pull request yourself.
4. **Escape** keeps the proposal on the reply as a card with **Open**. A later proposal replaces it. A form does not open over a message you are typing; use **Open** on the card.

A form from a Build or a turn you did not watch waits in **Check in**. A [mini-sprint](#start-a-role-on-a-task) has no form.

Checks W24 W05 W17 Q05

![Filled in by PLN](preview/launch-form.png)
![On a phone](preview/launch-form-phone.png)
![Left on the reply](preview/launch-form-card.png)

## Start a sprint from chat

1. In a Team project with a saved dev check, use the number on a Roadmap card. Without acceptance criteria PLN writes them first. The number stays with the feature when you move it.
2. In an idle chat, type **sprint. feature 42. go** with your number. **/sprint #42** works too. Add **with live drive** or **without live drive** for a one-off exception. The composer shows the feature, target, role presets, repair allowance and maximum turns. **Customize** lets you change this assignment.
3. Send once. The sprint opens in a new DEV chat. With GitHub connected its PR merges once it is approved, verified and its checks pass, unless [merging deploys to a server](delivery.md#merge-a-pull-request-subfloor-opened); choose **Pause merges** on the sprint card to keep it for yourself. It takes the scope from the feature, including linked decisions and specs. The original conversation stays separate. If the title matches several cards, choose the number first. A running agent still receives live steering.
4. To have it deliver without stopping to ask, turn on **YOLO** in **Start sprint** or a Build's review options. **Review run → Liberties taken** then lists the choices it made for you.

Checks W21 W22 W06 W07 Q05 V24

![One instruction](preview/sprint-go-chat.png)
![From a phone](preview/sprint-go-phone.png)
![Roadmap numbers](preview/sprint-go-roadmap.png)
![Matching titles](preview/sprint-go-ambiguous.png)

## Plan a Team sprint

1. An admin can choose **Settings → General → Project mode → Small team** or **Large team**, then **Save changes**. A team adds more seats and full sprints. It keeps existing conversations and memberships. Switching to a smaller team lets running work finish on the seats it drops.
2. Choose **Roadmap → Add feature**. Record acceptance criteria, or leave them to PLN, and link blockers. Your decisions for the card's stream follow it. On the card, use **New document → Spec** or **Link document**, then **Plan with PLN**. Use **Start sprint from plan** under one reply to adopt its editable text. The rest of the planning chat stays private.
3. You can also use **Sprints → Start sprint**, or [ask a role](#let-a-role-open-the-launch-form) and get the same form filled in. Confirm scope, acceptance criteria, **Linked scope** when present and the model for each role. Any number of linked specs and decisions can go to review; what does not fit the prompt reaches the agents as files.
4. With a saved check, a sprint plans with PLN and reviews with REV. For one DEV assignment keep **Single unit**. For several, choose a ceiling under **DEV work units**. **More options** holds **Plan and conclude with PLN**, **Independent review with REV**, automatic repair and the dev check. The bottom line shows the typical turn count. Nothing limits the whole sprint; a step that makes no progress for 2 hours stops. The examples use shorter limits for testing.
5. Choose **Start sprint** to authorize the work. PLN writes the spec and assesses feasibility. An infeasible plan stops before DEV.

Checks W04 W05 V01 V02 V12 V13

![Launch options](preview/delivery-launch.png)
![Roadmap](preview/light-roadmap.png)

## Follow dependent work

1. For a larger feature, authorize up to ten DEV units when you start a full Team sprint. PLN decides how many it needs. For example, an import feature could require an investigation of the file format, a parser and a screen to preview the results.
2. Open **Review run**. Each unit keeps its number in the plan. A prerequisite can run first even when it has a higher number. Select any unit to see its task, dependencies, actual model, time and result.
3. A **Read-only report** gives later units findings from an isolated copy. A **Build** edits the shared candidate. Steer an active editing unit with a specific correction. A draft for an earlier assignment stays with you until you decide where to use it.
4. The units run one at a time. After the last one, the host checks the combined change and runs any requested Live drive. REV judges the result once per round and the whole sprint shares one repair allowance. A blocking question stops further handoffs and appears in **Check in**.

Checks V03 V06 V10 W06 W18

![Unit limit](preview/units-launch.png)
![Dependent steps](preview/units-timeline.png)
![Unit result](preview/phone-units-result.png)

## Review and repair

1. Open **Sprints → Review run → Requirements**. DEV implements the agreed change. REV independently inspects the exact tree, patch, spec, accepted corrections and dev evidence in a fresh read-only session. DEV’s answer and private tool history stay out of that review.
2. REV can approve, request changes, reject or stall. A fix request groups high and medium findings into one DEV repair. High includes serious damage or a material spec failure. Medium covers concrete problems a user could encounter. Low findings become shared **Flags** of low priority.
3. Each repair gets fresh checks and another REV decision. Live drive always includes automatic repair; for other reviewed work you can turn it off. There is no fixed number of rounds. Most work takes 3 or 4. After 5 without approval, then every 3, **Check in** asks whether to keep going or stop. By round 8 the spec is the likely problem: a feature sprint can be cancelled and the spec rewritten with PLN. With **YOLO** on, the round-5 check-in goes on by itself and the work ends with a checked list of the [liberties taken](delivery.md#yolo-deliver-without-stopping-to-ask); at round 8 PLN corrects the spec and the work goes on. Sign-ins still ask.
4. **REV stalled** records the reviewer’s judgment. **Changes requested** can remain at the spending limit. A missing provider, unavailable runner or timeout has a separate explanation. Inspect the evidence before deliberately starting new work.

REV also looks for services doing the same work. A useful consolidation can go to **Flags** while the sprint closes. If two workers process the same job twice, REV can request a fix for the duplicate work.

Checks V04 V05 V15 V16 V17 V21 V23

![Repair](preview/delivery-repair.png)
![Review](preview/delivery-review.png)
![Stall](preview/sprint-stalled.png)

## Track progress

1. Open **Sprints → All**, **Builds** or **Sprints**. Builds are quick fixes from DEV and mini-sprints from PLN. Your private board shows each assignment once. A repair or background follow-up stays on its original card. Read-only questions stay in Chats.
2. Open **Review run → Timeline** for the current role, round, pending work and step durations. The bar counts completed steps. A new repair adds steps. A long DEV turn stays active until its actual handoff.
3. The layered mark moves during model work. Checks, Live drive, queues and job waits have their own indicators. Reduced motion keeps the phase labels. Leave the host running and reconnect from any client.
4. Open **Agent handoffs** in Review to see the numbered agent for each step. For a stopped failure or blocker, **Move to history** files the row under **Finished**. Use **Restore to Needs attention** in Review to bring it back. Filing leaves the result and merge permissions alone.
5. **Ahead** counts assignments and integrated dev checks sharing the worker. Queue wait is separate from execution time. The server clock measures elapsed work from dispatch. Cancellation, interruption and stalls preserve completed steps and show where work stopped.

Checks W06 W14 W17 W18 U10
Example thinking

![Board](preview/progress-board.png)
![Run limit](preview/phone-progress-board.png)
![Timeline](preview/progress-timeline.png)
![Phone timeline](preview/phone-progress-timeline.png)

## Check time estimates

1. On the board, look for a finish window or **Too little history**. A range uses at least five and up to 30 successful comparable runs from your login and project. It matches workload, target, unit limit and check setup, prefers similar model choices and trims the fastest and slowest fifths. A forecast for a specific unit also matches the sequence of reports and builds.
2. **History** measures from dispatch. **PLN** estimates remaining AI wall-clock minutes from the end of planning. Both include builds, checks, handoffs, repairs and conclusion. Concurrent work counts once. Queues, human staffing and deployment are excluded. While an agent waits for an answer, the estimate pauses. The timeline shows that wait separately. The run limit stays fixed.
3. Open **Sprints → Timing**. Filter by kind and workload. Select a run to compare its original window, any later estimate and actual time. The original prediction stays visible through overruns. On reviewed runs, a warning shows when the estimate crosses the execution limit.
4. Compare early, in-range and late totals across the last 50 eligible successes of each kind. Typical miss is the median distance from the predicted midpoint. After five comparisons from a source, the signed median tells you how much sooner or later work typically finishes. Unestimated runs count toward median AI time and history only. Failed, stalled or cancelled work and separate job follow-ups are excluded.
5. Choose **Download CSV** or **Copy CSV** to analyze the filtered rows. The export includes UTC timestamps and numeric seconds for the original forecasts and actual work, plus time spent waiting for answers. The CSV omits assignment text and leaves missing predictions blank.

Checks W19 W20

![Timing](preview/progress-timing.png)
![Estimate paused for a question](preview/phone-progress-question.png)
![Adjusted and original finish](preview/progress-answer.png)
![Filtered by workload](preview/progress-timing-filtered.png)
![Phone timing](preview/phone-progress-timing.png)

## Read the sprint report

1. **Check passed** means the saved command succeeded. **Review approved** adds REV’s judgment. **Sprint concluded** and **Mini-sprint concluded** mean PLN finished closeout and the private report is ready. A Roadmap card ships once its whole spec is built, with the next release if your project publishes them here. Otherwise choose **Ship it** or **Keep open** in chat or **Check in**.
2. Open the assignment in Review and choose **Open report**. Compare the candidate IDs, check logs and proof for each round. In this replay of Subfloor v1 Sprint #38, two projects share a session ID. The first dashboard drops a session. The repair restores all 4 sessions and 48,000 tokens. The role replies and data are simulated. The saved checks and Firefox captures are real.
3. Choose **Save offline** while proof is available. Media of a feature goes [seven days after its work is done](delivery.md#evidence-of-a-feature), other media after 72 hours unless you keep it. The server keeps the findings and receipts. Keep your downloaded copy private. **Project docs** and **Frozen spec** open the records PLN published to members.
4. Use **Download patch** and run `git apply --check change.patch` at its base with the downloaded filename. Request fresh checks if the target or tree has changed. You decide what to apply, merge and release.

Checks V06 V18 V19 V20 D16 U14 V25
Example sprint-sample

![PLN summary](preview/sprint-summary.png)
![First attempt](preview/sprint-proof-1.png)
![Repair result](preview/sprint-proof-2.png)
![Phone](preview/phone-sprint-summary.png)

## Take the reviewed change into Git

1. In **Review**, choose **Git handoff** for a reviewed Build or concluded sprint with an approved final change. With GitHub connected, the draft PR is usually there already: it opens when the work goes to review. If not, choose **Open pull request**. Otherwise select **Download bundle**. The private file contains one unsigned commit based on the original project commit. Later edits stay separate.
2. In a trusted local copy of the repository, use the commands in the panel. Set the path to your actual download. Git verifies that this repository has the required base and creates a new local branch. It leaves your checked-out files in place. If the branch name already exists, choose another.
3. Compare the tree and parent with the two recorded IDs. If your destination has moved on, verify the integrated result again on dev. Your usual process handles PRs, CI, merge and release.
4. For a PR Subfloor opened, choose **Merge when ready** or type `merge #12` in the project's chat. It merges once REV's tree is the PR head, the checks allow it and GitHub agrees. The line under the PR says what it waits on. Afterwards a clean checkout on the default branch moves forward and the integration check runs by itself.
5. An unreviewed Build still offers **Download patch**. Keep the patch, bundle and report private. The host needs the original base to reconstruct a bundle.

Checks V07 V09 D14 D15 D16

![Approved change](preview/git-review.png)
![Git handoff](preview/git-handoff-light.png)
![Phone handoff](preview/phone-git-handoff.png)

## Check in across projects

1. Select **Check in** from the header or Linux tray. The count covers questions across your projects on this server. Owners can also see their private DevOps chats here, even before adding a project.
2. Under **Questions for you**, a countdown and **Answer in chat** mean the lead is still waiting. **Reply in chat** opens a stopped assignment. Check its partial changes before starting another request.
3. Use **Set aside** for a stopped question. The original conversation stays available. Reading and setting aside questions use no model turns.
4. Open **Active** to follow or steer ongoing work. **Recent issues** links to the latest blocked and failed turns from the last 24 hours. Background commands are in **Jobs**.
5. **Pull requests** at the end lists every open pull request of this project or, with **All projects**, of all of yours, and finished work that has none. The [icons](delivery.md#whether-a-chats-work-is-merged) are those of the chat list.
6. Roles settle most questions between themselves, so you see an escalation only when a role needs you: its question is marked with who escalated it. A role that has already woken others 50 times in an hour wakes no one else until the hour has room, and one line names the receiver and the subject until the message is read. **Open chat** shows the thread; **Set aside** hides the line.

Checks S01 S08 U04 U07 U08 W12 D19

![Phone check-in](preview/checkin-phone.png)
![Similar project names](preview/checkin-similar-320.png)
![Reply in chat](preview/phone-reply.png)
![Desktop check-in](preview/checkin.png)
![First DevOps questions](preview/ops-checkin-welcome-phone.png)
![Reply in DevOps](preview/ops-checkin-reply-phone.png)
![DevOps and project admin](preview/ops-checkin-project.png)

## Answer an agent's questions

1. Open the chat, or **Check in → Questions for you → Answer in chat** on your phone or desktop. On Linux you can open **Check in** directly from the [tray](#use-the-linux-tray).
2. Choose an answer, add a comment, or both. Use **You decide** to hand a question back and **Defer** to put it off as a low-priority flag.
3. Choose **Submit**. It sends the section you see and defers what you left open there. You can answer the rest later: nothing expires and no agent sits waiting.
4. To answer a deferred question, open **Flags** and choose **Answer**.
5. At the terminal, run `./scripts/subfloor cli questions` on the server, then `answer Q57 2`. See [Answer questions](delivery.md#answer-questions).

Checks U04 U07 U08 U11 W07

![Questions beside the chat](preview/question.png)
![Folded above the message box](preview/question-folded.png)
![Questions on a phone](preview/question-phone.png)
![A deferred question answered from its flag](preview/question-flag.png)

## Check a pull request and CI

1. **Optional.** CI starts **Off**. A project whose folder has a GitHub `origin` the server may push to [connects by itself](delivery.md#how-a-project-connects). Otherwise the server owner opens **Settings → GitHub** locally, enters `owner/repo` and chooses **Connect repository**. Review the access this gives every member. GitHub reads use the server owner’s CLI account.
2. Open **Review → Git handoff → Existing PR** for an approved change. Enter the number of the PR you, your tools or Subfloor created. Choose **Check PR**. Subfloor compares the PR head’s tree and its place on the base with the reviewed tree and base, then checks that the PR stayed still.
3. For CI, a project admin can switch to **Advisory** first and choose **Save project CI**. Check a PR. Under **Edit project CI → Required**, choose **Require** beside each needed result. Check the source and issuing app or creator. Save the settings and choose **Refresh PR**.
4. Read the timestamp and any blockers. Required checks can prevent a ready handoff. Advisory checks remain visible. Refresh after changes. A matching snapshot grants no merge authority. Verify the merged result on dev.

Checks D13 D14 V09 P10

![Repository access](preview/github-connect.png)
![Select checks](preview/github-select.png)
![Matched tree](preview/github-ready-light.png)
![Missing evidence](preview/github-incomplete-phone.png)
![PR changed](preview/github-changed-light-phone.png)

## Verify the integrated commit

1. Integrate the reviewed change through your usual Git process. Make that commit the server repository’s HEAD. In the approved run, open **Review → Git handoff → Integration**. Compare HEAD, the approved tree, target, saved dev check and any Live drive scenario.
2. Choose **Check integration on dev**. A local check works without GitHub. Include the merged PR number for a GitHub comparison before and after the check. **Required** CI needs a PR and the selected checks on the integrated commit. **Advisory** shows failures and lets the dev check proceed.
3. Inspect the log, optional proofs and timestamp. Use **Cancel check** to stop. If HEAD or the target changes, review the new preview and **Check again**. Earlier receipts stay visible.
4. After a current pass, choose **Needs my deployment**, **No deployment needed** or **Released externally** under **Operator record** if useful. **Confirm record** saves your decision on this commit. You handle the production rollout.

Checks D15 D16 V09 R03 R04 R05

![Before integration](preview/integration-before-phone-dark.png)
![Check merged PR](preview/integration-required-preview-light.png)
![Advisory CI](preview/integration-advisory-phone-light.png)
![Required CI](preview/integration-required-failed-phone-light.png)
![Operator record](preview/integration-maintenance-decision-dark.png)
![Deployment reminder](preview/integration-maintenance-tap-phone-dark.png)

## Handle dependency updates

1. On the server, connect a repository under **Settings → GitHub**. Open **Admin → Maintenance** and change the project's mode from **Off** to **Track only**. Choose **Sync GitHub**. Review coverage for alerts and PRs. Incomplete results can miss open items.
2. To authorize fixes, use **Set lead** once for all participating projects. Save a dev check. Choose **Reviewed fixes** on this project or **Fixes + Live drive** for a saved scenario. Independent REV uses your Medium feature preset. At the usage reserve, DEV goes on with the lead's fallback, or stops without one and you can let it go over. Unknown usage still allows work.
3. Choose **Pick up one** for a new eligible alert or **Prepare fix** for a specific item. If the bot already opened a PR, [check the proposed update](#verify-a-dependabot-pr). Pickup skips an alert whose package an open Dependabot PR already updates. Confirm one Build with up to one repair. Ordinary sync and opening this screen never start the model.
4. Use **Open run** to steer or **View evidence** to inspect the result. **Ready for integration** means the local candidate passed. After merging, [verify the integrated commit](#verify-the-integrated-commit). You handle any production rollout.

Checks R01 R02 R03 R04 D15 M05

![Set the lead](preview/maintenance-lead.png)
![Project modes](preview/maintenance-mode-phone.png)
![Track updates](preview/maintenance-tracking.png)
![Coverage gap](preview/maintenance-incomplete-phone.png)
![Check overlap](preview/maintenance-overlap-phone.png)
![Reviewed result](preview/maintenance-integration-light.png)

## Verify a Dependabot PR

1. On **Local** Linux, use a clean checkout at the PR’s base commit. Save a dev check. The PR can be for npm, Python, Cargo, GitHub Actions or any other ecosystem Dependabot knows. A change to a link or a submodule waits for you.
2. Open **Admin → Maintenance**. Set a lead and a reviewed mode for the project. After **Sync GitHub**, choose **Verify PR** on the update. The check uses your provider accounts.
3. Check the package, its versions or files, verification and REV judgment. If Live drive needs a fix, one repair and another review are included. A different tree belongs to the local repair. It needs its own integration path.
4. Use **Git handoff** to refresh the comparison. Required CI must match the selected commit. After merging outside Subfloor, [check the integrated result](#verify-the-integrated-commit). You control production.

Checks R01 R02 R03 R04 R05 V09 D12 D13

![Confirm the Build](preview/maintenance-pr-confirm-320-dark.png)
![Required CI](preview/maintenance-pr-held-320-dark.png)
![Approved update](preview/maintenance-pr-owner-phone-dark.png)
![Repair review](preview/maintenance-pr-review-320-light.png)
![Separate PR](preview/maintenance-pr-separate-phone-light.png)
![Check integration](preview/maintenance-pr-integration-phone-light.png)

## Receive a GitHub update

1. This optional setup uses a GitHub App receiver you already operate. The server owner sets **SF_GITHUB_EVENTS_CONFIG** to the protected profile path on the host. Keep the delivery secret outside the project. Use **Sync GitHub** for manual checks.
2. In **Admin → Maintenance**, open **GitHub events · Off** for an enabled project. Check the installation, enter the numeric **Repository ID**, and use **Sync only** to update tracking from signed deliveries.
3. For automatic work, use **On import**. Choose **Reviewed fixes** for eligible alerts, **Verify Dependabot PRs** for its pull requests, or **Fixes + PR verification** for both. Confirm the lead, dev checks and costs. Choose **Turn on events**. Automatic work runs one at a time per project. An open PR on the same package holds a new alert fix.
4. The receiver supplies the original signed delivery on standard input to **sf maintenance import**. Check **Last import** and **Automatic starts today**. Select **Open review** when a run is available. Use **Turn off events** to prevent future starts.

Checks R01 R02 R03 R05 D16

![Enable](preview/events-enable-dark.png)
![Sync only](preview/events-sync-dark.png)
![Reviewed work](preview/events-review-phone-dark.png)
![Held event](preview/events-held-light.png)
![PR checks](preview/maintenance-pr-events-320-light.png)
![Both sources](preview/maintenance-pr-combined-320-light.png)
![Automatic review](preview/maintenance-pr-automatic-320-light.png)

## Get a private ntfy alert

1. Pair the server owner's phone through Tailscale. Open the same Subfloor server there. Subscribe to an owner-only topic on a trusted HTTPS ntfy server. The server and subscribers can see the outcome, your private hostname and an opaque run ID.
2. Follow **Get a private ntfy alert** in `docs/delivery.md` for the private host profile. On the host, go to **Admin → Maintenance**, enable reviewed fixes for this project and choose **Private ntfy alerts → Turn on alerts**. Only new runs qualify.
3. Keep the subscription connected. Tap a blocked or integration alert to open the exact run. The review requires your account. No project names or patch text travel in the message. Mark a successful integrated fix **Needs my deployment** to send a separate reminder. Tap it to inspect the operator record.
4. **Accepted by ntfy** confirms server receipt. If you see **Unconfirmed**, check **View evidence** directly. After changing the profile or pairing, review your settings and turn alerts off and on again.

Checks R05 R03 U07

![Opt in](preview/notify-opt-in-dark.png)
![Ready to integrate](preview/notify-integration-phone-dark.png)
![Blocked](preview/notify-blocked-phone-light.png)
![Unconfirmed](preview/notify-unconfirmed-phone-light.png)

## Steer from your phone

1. Open the same server with the same login. Choose **Chats → running conversation** or **Sprints → Steer DEV**. On a narrow screen, **More** holds Settings, Roadmap, Flags, Decisions and, for admins, Admin.
2. When **Live** appears, type the correction and choose **Steer**. Codex updates its active turn. Claude Code and OpenCode interrupt the current response and continue in the same session. During a repair, confirm **Use for repair** to redirect an earlier draft.
3. Check the **Live update** receipt. **Accepted** confirms delivery to the lead. REV receives accepted corrections. Read the result to see what changed. For **Delivery unconfirmed**, check the reply before using **Use as draft**.
4. If a launch response is lost, stay in the open tab, restore the original text and choose **Retry original request**. Reloading loses this option. From the server CLI, repeat the same command with `--request-id UUID` using the UUID printed before submission. A new ID can start a second paid assignment.

Checks U07 W07 W08 W09 W10 Q05

![Phone](preview/phone-steer.png)
![Desktop](preview/steering.png)
![Phone board](preview/phone-progress-board.png)

## Manage models and usage

1. The **Status** gauge beside **Check in** shows your connection and usage. For Codex, start with **Status → Refresh**. Open **Settings → Model presets → Suggested presets** and choose **Codex**, **Claude Code** or **Both · usage reserve**. Check the model IDs, then **Fill missing presets**. Existing choices marked **Kept** stay intact.
2. To change one role, pick a workload in **Model presets** and choose **Edit** beside DEV, ADM, REV or PLN. Set the provider, model and effort, then **Save preset**. These choices belong to your login on this project.
3. Optional fallbacks, tried in order, can switch a new turn when reported usage reaches the reserve, 90% unless the owner moves it. Past it, **Go over** lets one turn or launch continue. Check the age below each reading. **Unknown** keeps the primary. The preset says whether a fallback with unknown usage may run. The host can pause if neither provider is eligible.
4. Open **Settings → General → Chat history** to inspect the last dispatch. Compatible sessions continue without an eight-turn reset. Long handoffs may shorten older exchanges, and long chats [compact](models.md#compact-a-long-chat) on their own. Saved chat history remains available. Open **Status** for recent usage by role and any provider switch.
5. To try another lead in the current conversation, use the button by the message box.

Checks M01 M03 M04 M05 M06 M07 M09 M10 M11

![Suggestions](preview/suggested-presets-light.png)
![Fallback](preview/preset-fallback.png)
![Usage](preview/usage.png)
![Reserve in effect](preview/usage-reserve-phone.png)
![Expired readings](preview/usage-expired-phone.png)
![Phone](preview/suggested-presets-phone.png)

## Follow a model family

1. In **Settings → Model presets**, edit a role and workload. Pick a numbered Codex model and an effort. The examples below use a simulated catalog. Your CLI reports the models available on your account.
2. Select **Follow latest** for an eligible primary or alternate. Choose **Save preset**. Leave this off for a model you want to keep.
3. When you want to update, choose **Status → Refresh**. This checks your enrolled presets across projects on this server. Each replacement must be newer, in the same family and support the saved effort.
4. Open **Last refresh** to check each change. New assignments can use the updated choices. Ongoing chats keep their lead. You can still [change one chat](#change-the-model-for-one-chat).

Checks M04 M05 M06 M07 M19

![Follow the DEV preset](preview/families-primary-phone.png)
![Follow the PLN alternate](preview/families-fallback-phone.png)
![Review changes across projects](preview/families-updates-light.png)
![See the changes on a phone](preview/families-updates-phone.png)
![Reopen the last refresh](preview/families-reopened.png)
![A failed refresh](preview/families-failed.png)

## Change the model for one chat

1. Open a chat and select the button under the message box. It names the preset and model, and opens the four presets. **New chat** offers the same choice.
2. Take a preset with one click. For a specific model, choose **Provider**, **Model** and **Effort** under **or a specific model**, then **Use this model**. That choice sticks for later sends and suspends automatic fallback. Other chats keep their defaults.
3. You can choose a model while the old one is running. Steering still goes to the active lead. On the next send, a new provider receives the relevant chat history, including accepted corrections and final answers. Tool calls and private reasoning stay out of the handoff.
4. Choose a preset card to follow that preset and its fallback again. DevOps has its own server choice. Only tick **Also use for new DevOps chats** if you want to save it.

Checks M02 M07 M08 M19 W07 U07

![Presets, or a specific model](preview/model-picker.png)
![The same on a phone](preview/model-picker-phone.png)
![Change provider during a turn](preview/model-switch-phone.png)
![DevOps before the first project](preview/ops-model-phone.png)

## Update a shared CLI

1. On the server, open **Settings → Connections → CLI updates**. The circled **i** has setup instructions. Both providers start off. Enable only the native Linux installations you trust. Manage other installations yourself.
2. **Check version** inspects the installed version and CLI capabilities without a model turn. Stop other clients sharing the installation. **Update when idle → Confirm update** requests one native update for the whole server. Choose **Cancel request** while it is waiting.
3. Review the outcome. The examples below show an offline fixture changing its version. After a real change, check your provider connection and refresh available models. If the result is unknown, inspect the installation and use **Check version** again before resuming.
4. To opt into updates after restarts, enable **SF_STARTUP_HARNESS_UPDATES** on the host. A previously verified installation gets at most one attempt in 24 hours, when idle after startup. User profile settings are outside the updater’s sandbox. Manage a custom release channel separately.

Checks M12 M13 R06

![Setup](preview/updates-setup.png)
![Confirm scope](preview/updates-phone-confirm.png)
![Waiting](preview/updates-phone-waiting.png)
![Running](preview/updates-running.png)
![Fixture version](preview/updates-phone-changed.png)
![Interrupted](preview/updates-unknown.png)

## Choose a manual OpenCode model

1. The Linux operator installs the standalone OpenCode executable on the server, where the host finds it like Codex and Claude Code, then adds an AI provider key with its model IDs in **Global settings → Vault**. Use the instructions in the release’s `docs/models.md`. The key stays in the vault; OpenCode gets only a run token.
2. Open **Settings → Connections → Refresh**. When OpenCode shows **Configured**, the server can read your settings. This step sends no model request.
3. In **Settings → Model presets**, edit a role for the selected project and workload. Choose **OpenCode**, one of your models and **Save preset**. You can also switch the lead from a chat.
4. Ask a read-only question or start a DEV Build. You can steer the lead and resume a compatible session. OpenCode has no quota reading. A running or paused sprint can also move a seat to OpenCode with **Switch model** or **Continue…**.

Checks M02 M06 M07 M14 W07

![Profile](preview/opencode-connections.png)
![Quick fix preset](preview/opencode-preset.png)
![Live correction](preview/opencode-steering-phone.png)
![Usage](preview/opencode-usage.png)
![Team sprint](preview/opencode-sprint.png)

## Run a background job

1. In any Ask, Build or sprint, ask the agent to run a long test. It starts the test using `sc job` and ends its turn. The job runs locally on a snapshot of the candidate. A job started separately by the operator uses the source repository’s committed HEAD.
2. If an eligible turn leaves a job queued or running, or was not given the result of one that ended, one **Job follow-up** starts in the same chat after the turn and all its jobs finish. A step of reviewed work shows **Waiting for background jobs** and goes on with the results. Newer work, cancellation, lost jobs or changed environment settings can prevent a follow-up.
3. Open **Chats → Jobs** and choose a job to inspect the log. On a phone, use **Background jobs** in the inbox. **Stop job → Confirm stop** cancels the command. The output stays for 24 hours.
4. A passing job shows that its snapshot command succeeded. Check **Review changes** for the separate verification result on the assigned dev environment.

Checks W11 W12 W14

![Job log](preview/job-log.png)

## Make a release

1. Ask DEV “Release 1.4.0”, or “release this once it is merged”. The first time DEV writes `.subfloor/release.json`, which says how the project is built, tested and packaged. Review and merge that like any change.
2. Follow the one line on the chat page. The server builds, looks for secrets and tests. Then REV installs the result and uses it in the same chat. With its go the server signs, publishes on GitHub and compares what GitHub serves. **Stop** ends it before it is public. After a failure choose **Try again** or **Clean up**.
3. Open **Settings → Releases** for the log, the files and the signing key’s fingerprint. If publishing deploys to a server in your project, say so there: a finished release then waits for an admin’s **Publish**.

Checks R08

## Read documents and decks

1. Choose **Docs → document**. It opens in MD Converter; the eye button switches to Quick preview and **Open in MD Converter** switches back. Switch between **Document** and **Deck**. Use the contents or slide controls to navigate. The local, read-only viewer removes its temporary file on close and keeps the original in the database.
2. In **Settings → General → Appearance → MD Converter**, choose a profile and one of 14 styles. Choose **Save preferences**. Chat Markdown always opens in MD Converter. The settings follow your account across projects. Quick preview has separate reading preferences.
3. Open a chat attachment to zoom an image, seek a video or view a standalone HTML deck. By default, images and videos expire after 72 hours. Markdown and decks last seven days. Files of work on a feature [stay until that work is done](delivery.md#evidence-of-a-feature).
4. For a reply or Markdown file, choose **Save to Docs → Save document**. This publishes a durable copy to members. Chats, run outputs and usage remain personal in the app.

Checks O01 O02 O03 O04 O06 P05

![Deck](preview/converter-deck.png)
![Document](preview/converter-doc.png)
![Phone deck](preview/converter-phone-deck.png)
![Linux desktop](preview/desktop-converter-next.png)
![Settings](preview/converter-settings.png)

## Make a presentation or video

1. In a local Codex **Build**, ask “`$make-presentation` Show what shipped in three slides using the approved dev clip. Check playback and link the slides.” For a separate video, ask “`$make-video` Trim my supplied recording to the verified interaction, remove private data and link the final cut.”
2. Give the agent the audience, approved files and a place to keep editable sources. For a trusted local ai-plugins installation, check tools with `./sc media check --plugins /path/to/ai-plugins` from the extracted release. The agent can pack a supported built deck into one offline HTML file.
3. Open the links in chat and try slide navigation, video controls and seeking. Check privacy and licensing before sharing any exported copy. The deck carries its embedded clip even after a separate video link expires.

Checks O01 O05 O06

![Slide deck](preview/media-opening.png)
![Embedded demonstration](preview/media-clip.png)
![Standalone video](preview/media-video.png)

## Save a finished file

1. Open **Docs → My outputs**. These are your private files from the selected project. See how much is kept and how much expires in the next 24 hours. Filter by type, switch to **Kept** or sort **Largest first**. Open a filename to preview or use its run link to see how it was made.
2. Select **Keep** on a finished file you want to retain at the same link. Keep any separate files referenced by Markdown individually. A feature's files and Live drive proof have no Keep.
3. **Release** restores the original deadline. If it has passed, you’ll need to confirm permanent removal. Your messages and reports remain.
4. The owner can check totals in **Admin → Server**. Kept files share a 5 GB allowance inside the 10 GB server limit. Change both in **Global settings → Server**. Both measure stored data. Neither reserves disk space.

Checks O01 O02 O06 O07 O08

![Private files](preview/outputs.png)
![Phone storage](preview/phone-outputs.png)
![Keep in MD Converter](preview/phone-output-converter.png)
![Kept files](preview/outputs-kept-light.png)
![After expiry](preview/output-release.png)

## Check disk usage

1. From the local server as owner, open **Admin → Server → Output storage → Check disk usage**. You can also use `./scripts/subfloor cli disk`.
2. Read **Free on state volume** first. The database already includes stored outputs. Expired bytes become reusable after cleanup. Database files can stay the same size.
3. Check what will expire in the next 24 hours. Choose **My kept outputs** for your largest retained files here. [Review the deadline](#save-a-finished-file) before releasing one.
4. To investigate a large worktree, follow its chat link. A partial result can omit files or whole conversations. Nothing is deleted by this check. The server clears worktrees away [by itself](delivery.md#worktrees-go-by-themselves).

Checks O02 O06 O07 O08 S01

![Server space and the current project](preview/disk.png)
![Expiry windows on a phone](preview/disk-phone-light.png)
![Exact byte counts](preview/disk-bytes-small.png)

## Find a numbered item

1. Open a Roadmap card. Look for its number and name together, especially when two cards have the same title. **Feature #2 · Filters / client & region (EU)** has a blocker with the same name and a different number.
2. Open **Spec #1 · Team filter defaults**. Check its revision and the linked feature before asking REV to review it. An earlier review keeps the label and revision it reviewed.
3. Use **#2** in Roadmap search to find the numbered card. In chat, **sprint. feature 2. go** targets that card in this project. A blocking dependency needs attention first.
4. Builds and sprints have their own private numbers. The example report for **Sprint #1 · Count sessions per project** also names **Feature #1 · Subfloor Manager · Token analytics**. It keeps the original title if someone renames the card.

Checks U14 P05 P06 P08 V11 W21

![Two features with the same name](preview/references-feature-dark.png)
![Numbered sprints and a shared feature](preview/work-390-line-totals-light.png)
![Spec and parent feature on a phone](preview/references-document-390.png)
![The saved revision before review](preview/references-review-390.png)
![Earlier review and current record](preview/references-private-review-dark.png)

## Keep project knowledge

1. Use **Docs → New document** to write a project note or spec. In **Frozen docs and specs**, open a finished sprint’s immutable spec and choose **New draft** for future edits. Working drafts survive closeout.
2. On **Roadmap**, select a stream and use **Split stream** to distribute cards while preserving links. Choose **Raise flag** on a feature to track an issue. Say who is next: you, an agent or something outside. **Flags** opens on **For you**. Resolve or reopen one there. High priority comes first.
3. Tell the agent a lasting choice in chat. It is [recorded and in force at once](workspace.md#decisions-and-documents), and it is yours: nobody approves it. **Decision recorded**, **Project preference recorded** or **Global preference recorded** shows under the reply. Open the line to change its text, turn a decision into a preference or back, and choose its stream, the whole project or all your projects.
4. Keep working. After three more turns, or five minutes, Jev reads what you said before and after and judges the entry by your intent. If the engine reworded, combined, replaced, placed or marked something, **Decision updated** appears under a reply. Open it for **Edit** and **Undo** on each action. No line means nothing changed.
5. Open **Decisions** for your own entries by stream, your preferences, **Recent changes** and **How it is going**. Teammates' decision lines are there by name, read-only, and their preferences never. Each list holds 20 entries unless the server owner [moved the slider](admin.md#decisions-and-preferences-on-this-server). What every member's agents must follow goes into a [project rule](workspace.md#project-rules).
6. For repeatable instructions, admins can use **Settings → Skills → New skill**. Set a trigger, the audience and the roles it is for, then **Create skill**. Members can invoke an assigned skill by its dollar-prefixed name.

Checks P01 P02 P03 P06 P07 P08 M17 M18

![Frozen spec](preview/frozen-spec.png)
![Skills](preview/skills.png)

## Split an oversized stream

1. On **Roadmap → Add feature**, type a title. With **Unassigned** selected, look for a specific match or choose **Compare streams** to see purposes and examples. A card about provider fallback might belong in **Model routing**. You decide where it goes.
2. Select an existing stream. Choose **Split stream** to make groups by hand in either mode. In Team, use **Ask PLN to suggest a split** for one private planning turn. Review the selected model and scope, then choose **Send**. PLN reads the whole stream, a large one in batches, and proposes one split.
3. Read the reply. PLN may recommend keeping the stream together. If you have a proposal, choose **Preview split** to edit child names, purposes and card assignments. A later card change can invalidate the draft.
4. Choose **Split stream** to save. The parent stays as a summary. Each feature keeps its status, links and history. New features can use the more specific child streams.

Checks P06 P07 P08

![Find a match](preview/phone-stream-matches.png)
![Choose a stream](preview/stream-board.png)
![Ask PLN](preview/stream-ask.png)
![Recommendation](preview/stream-reply.png)
![Edit the draft](preview/stream-preview.png)
![Parent summary](preview/stream-summary.png)

## Share a project

1. On the host, open **Settings → Connections → Remote access**. The circled **i** explains pairing. Pair the trusted owner through **Pair Tailscale** and follow the private Serve instructions. Keep the local operator port private.
2. A project admin chooses **Settings → Members → Invite member**. Enter the exact Tailscale login, select User or Admin and choose **Create invitation**. Share the server address separately. Subfloor sends no email.
3. The invitee opens the server on an untagged personal device and selects **Join project**. The first accepted invitation changes Personal to Shared. Use **Manage** to change a role or remove access. Removing a member stops their active work on this project.
4. For another server, choose the **server address** in the project drawer or the desktop tray’s **Switch server**. Each server keeps its own queue. Give each trusted collaborator a separate CLI profile. Provider processes still share the host OS account.

Checks S02 S03 S04 S05 S06 S09 A02 A03 A05

![Members](preview/members.png)
![Servers](preview/servers.png)
![Device guide](preview/phone-guide.png)

## Manage dev machines

1. An admin sets each project’s verification command and optional Live drive script in **Admin → Environments → Configure**. Local means the Subfloor server.
2. To save project checks on a VM, the owner chooses **Add environment** and selects a shared machine. For a separate private connection, follow [runner setup](tailscale.md#4-pair-the-dev-runner).
3. In **Admin → Add-ons**, select the environment and choose **Add** for the required tools. Install prerequisites separately. Return to **Environments → Check**. Available describes reachability. Ready includes the saved command and tool checks.
4. Choose **Use for dev** to change the target for future work. A missing remote runner blocks verification. Inspect **Admin → Worktrees** for candidates, and **Dependencies** or **Services** for declarations from the checkout.
5. After a hard stop, restart the host and choose **Check** on the affected remote environment. The next valid request on an idle runner removes abandoned copies. Review records and conversation worktrees remain. Check the remote machine for surviving add-on processes.

Checks D02 D03 D04 D05 D08 D11 A03 A04

![Environments](preview/environments.png)
![Add-ons](preview/packs.png)
![Worktrees](preview/admin.png)

## Test an add-on on a shared machine

1. In **Admin → Add-ons**, choose an attached environment. Add the packs your project uses. For a Revit project, choose the installed year you need.
2. Run **Check** on the target and use **Test setup** for the selected pack. On Linux, PostgreSQL writes a value to a disposable database and reads it back. PM2 runs a short process in a private home.
3. Check what passed and when. A tool can be available before its setup has passed. A setup result expires after five minutes. Run your own verification command to check the application itself.
4. Open **Admin → Server** as owner to compare the projects using the machine. Repair shared prerequisites once. Test again and check which project-specific requirements still differ. Removing a pack from one project leaves other projects attached.

Checks D03 D04 D06 D09 D10 D11

![Linux checks](preview/packs.png)
![Project comparison](preview/shared-drift.png)
![Shared machine on a phone](preview/phone-shared-drift.png)
![Revit setup](preview/phone-revit-preview.png)
![Selected year](preview/revit.png)

## Request another dev machine

1. A project admin opens **Admin → Environments → Request a dev machine**. Select VM or Tailscale, the OS and required add-ons. Project admins and the server owner can read the note. The request starts no chat or provider.
2. As the server owner, open **Admin → Server → Compare machines**. Compare matching targets and their other projects. Check pause state, available tools and assigned work. A recent recommendation reserves no capacity.
3. Choose **Offer machine** or **Needs setup**. The project keeps its current target and checks. The project admin can open **Ask ADM** for an editable question about the next step. Only sending it uses a model.
4. Save the verification command on the added machine, run **Check** and choose **Use for dev** when ready. Earlier evidence keeps its original target.

Checks D03 D04 D06 D07 W16

![Request](preview/bridge-phone-request.png)
![Compare machines](preview/bridge-compare.png)
![Offer](preview/bridge-offer.png)
![Needs setup](preview/bridge-phone-needs-setup.png)
![Next step](preview/bridge-phone-offered.png)
![Ask ADM](preview/bridge-phone-adm-draft.png)

## Prepare a shared machine for maintenance

For [guest maintenance](admin.md#use-test-boxes), choose a task on the Server card and select **Run when idle**. The host waits for the current test, checks the result and updates the card. For other manual changes, pause new work first.

1. As server owner, open **Admin → Server** and select **Refresh counts**. **Selected for dev** tells you which projects currently use a machine as their target. **In flight**, **Queued** and **Follow-ups** show work assigned to the machine across all operators.
2. Select **Pause new work**. You can leave a maintenance note for project admins. Already accepted work can finish. Other people can still ask a question, use ADM or review a result.
3. Refresh until all three work counts are zero. Assignments from a project that switched targets may still need the old machine. Check for activity outside Subfloor separately.
4. After maintenance, check the connection, runner and tools. Choose **Resume** to accept new Builds and sprints. At the server terminal, use `./scripts/subfloor cli machine list` for the same counts and `./scripts/subfloor cli env list PROJECT_ID` for a project's settings.

Checks S07 D06 D07 A06

![Server machines](preview/fleet.png)
![Work still assigned](preview/fleet-paused-light.png)
![Member check-in](preview/phone-fleet-member.png)

## Compare production health summaries

1. On the host, open **Admin → Services → Production health**. Only the local server owner with project admin access has this option. Use **Copy example** to see the expected fields.
2. Use your existing monitoring system to export only the requested version, observation window, availability, coverage and five error counts. Choose **Copy import command** and run it with the export on standard input. Keep raw logs and credentials off the host.
3. Refresh the summary. Compare complete, consecutive windows of equal length. An increase can have several causes. The reported version comes from your export. Subfloor has no production connection.
4. **Ask ADM** opens an editable draft for a private read-only chat. Check the text and provider before **Send to ADM**. Summaries expire after 24 hours. **Clear summary** discards both snapshots. Text already sent stays in your chat.

Checks D16 D17 D08

![Health overview](preview/diagnostics-light.png)
![Two complete windows](preview/phone-diagnostics.png)
![Missing coverage](preview/phone-diagnostics-coverage.png)
![Review the draft](preview/diagnostics-draft.png)

## Transfer v1 knowledge

When v1 runs on this server, ask DevOps “Onboard my v1 projects in ~/Repos.” In one request it adds each v1 folder as a project, exports, checks for secrets and imports, and stops at the first failure with the reason. Accepting the imported decisions, and anything the secret check flags, stays with you. From another machine:

1. Pause the original project. Run `./scripts/subfloor-v1-export --from V1_REPO v1-backup.db --output knowledge.json` to take a private online backup and export it, or pass an existing completed backup as `BACKUP`. Keep the backup intact. Inspect the file and remove secrets and obsolete instructions.
2. As server owner, open **Existing repo** in a clean personal Next project. Before any chat, job, edit or invitation, use **Admin → Import from v1 → Choose JSON**. Check the server, source, destination, counts and linked records.
3. Current decisions become proposals unless you select **Activate all current decisions**. Choose **Import records** and confirm. If the response is lost, **Refresh** the receipt. Inspect Docs, Roadmap, task checklists, Decisions and Flags.
4. **Undo import** is available only before further activity, changes or sharing. Leave chats, sessions, jobs, wakes and credentials in v1. The project's own skills arrive switched off: read and enable them under **Settings → Skills**. Review machines and unfinished work separately. Switch runtime ownership manually and keep only one runtime active for this project.
5. If v1 changed later, export again and choose **Bring in a newer export**. It adds new records, updates those nobody changed in Next, and lists the rest as kept.

Checks I03 I04 Q01

![Preview](preview/legacy-preview.png)
![Receipt](preview/legacy-receipt.png)
![Phone receipt](preview/legacy-receipt-phone.png)

## Check the reasoning behind an agent handoff

1. Review the skills used in a run and the resulting work. A lookup shows what agents tried to read. It can’t tell you if the instructions helped.
2. Before building, ask REV about a specific saved spec. After a [sprint](#read-the-sprint-report), compare what DEV changed, which candidate REV inspected and whether the same check passed after repair.
3. Two independent reviewers tried five example cases with the role instructions. Both asked for a fix when a delayed response erased a new edit. Both accepted a repair despite an unrelated cosmetic issue. When a physical device was needed and went offline, both called a stall.
4. Open the original Subfloor comparison from the documentation index to compare the workflows with the source inventory. The verification record includes all five cases, unresolved work and the test commands.

Checks Q01 Q02 Q03 V04 V15 V17

![An independent reviewer for a saved revision](preview/spec-review.png)

## Operate and upgrade the host

1. Use a dedicated Linux account with Git, PostgreSQL tools including `psql`, curl, Python 3.9+, Bubblewrap with user namespaces and your chosen provider CLI. The desktop client also needs GTK 3 and WebKitGTK 4.1. Run `./scripts/subfloor setup` once: it installs, starts and pairs the one install this computer allows, then prints the address to open. Launch **Subfloor Next** from Applications or open that address.
2. To upgrade, run `./scripts/subfloor update` or choose **Update** in **Global settings → Server**. For a release without the update command, save drafts and let work finish, then run `./scripts/subfloor install` in the new directory. It closes the tray, stops the idle local host and private database, then updates Applications. If work is pending, wait and retry.
3. Back up the stopped state, database, repositories and provider configuration privately before opening the app. Preserve the host account, paths, database settings and PostgreSQL major version. Launch from Applications, refresh clients and check projects and remote runner assignments. Restoring an older release requires its pre-upgrade backup.
4. This Linux release handles one delivery candidate at a time. Multi-branch orchestration, automatic PR integration and CI dispatch remain open. Real subscription, remote machine and platform pilots are separate from the local test results. Keep production credentials off dev hosts and runners.

Checks U04 U06 I05 V09 D13 D16 R07
