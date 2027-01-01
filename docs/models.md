# Models, conversation history and usage

## The default models

A role without a saved preset runs on the first model in its row that you can use now. The rest of the row stands behind it. If a model or its provider becomes unavailable, the next one takes over. At a usage limit during a reply, [the chat asks first](#usage-reserve).

| Role | Models, in order | Effort |
| --- | --- | --- |
| PLN | Fable, Astra, Opus, Kimi K3 Pro | high |
| DEV | Sol, Opus, DeepSeek Flash | high |
| REV | Opus, Kimi K3 Pro, Astra | medium |
| DevOps | Opus, Astra, Kimi K3 Pro | medium |
| ADM | Sol, Sonnet, DeepSeek Flash | high |
| [Release audit](delivery.md#the-release-audit) | Sonnet, Sol, DeepSeek Flash, Kimi K3 Flash | medium |

- Astra and Sol run on Codex, Fable, Opus and Sonnet on Claude Code, Kimi and DeepSeek on [OpenCode with your key](#configure-opencode).
- Each name is the newest version your own lists offer, from Kimi K3.1 Pro, Kimi K3.2 Flash and DeepSeek 4.1 Flash up. For Kimi and DeepSeek that is what your vault keys list. Several keys with the same version: Ollama Cloud first, then the maker, then OpenRouter. A free variant is never chosen, because it may train on what it is sent.
- A model without the named effort takes its nearest one.
- **Settings → Model presets** shows each role's model and what stands behind it. **Edit** saves your own choice, which always wins, with its own fallbacks alone. **Use global default** drops it. Each row says whether it comes from the **Project**, your **Global** presets or is **Suggested**. DevOps has its own under its model. The release audit has one row, the same for every workload.
- With nothing connected, a role says what to connect.

To have every role run on Codex with `SF_MODEL` and `SF_EFFORT` instead, start the server with `SF_DEFAULT_LEADS=host`.

## Choose a lead

A new chat begins with [what the role can do](delivery.md#start-with-a-card). Each card picks the preset that fits its task. Change it with the button by the message box: that keeps the task and the mode you already selected. A Build uses the [delivery default](delivery.md#delivery-defaults) for its workload. Until you pick a preset yourself, a new chat uses **Ask a question** for an Ask and **Quick fix** for a Build.

That button names the preset and the model your next message runs on, `Quick fix · Opus high`, or the model alone when you picked one yourself. It opens the four presets: **Something big**, **Medium feature**, **Quick fix** and **Ask a question**. One click takes that preset with its fallback. **New chat** opens the same choice over the empty draft, with the usual preset focused: **Enter** takes it, **Escape** leaves it as it was. Taking the marked preset this way is not a pick of your own, so a Build or a quick start still chooses its preset.

Below, **or a specific model** has **Provider**, **Model**, **Effort** and **Use this model**, for this chat, build or sprint only. **Model** offers what Codex and Claude Code [list for your account](#where-model-lists-come-from) and compatible [OpenCode choices](#configure-opencode). Choose **Refresh** under the field for a model released after the list was read. A list of more than ten has a search box. Your installed harness and account determine which choices work.

When the first choice is at its limit or signed out, the button names the one that takes over. Point at it to see why. A model you picked yourself has no fallback: the button keeps it and says what is wrong. Opening a chat reads your usage of Codex and Claude Code again when the last reading is a few minutes old, without a model turn, so a limit you reached outside Subfloor shows here too. OpenCode reports no usage.

**Use this model** turns automatic fallback off for this choice. A preset card restores it. Neither changes your saved defaults. A model change while an agent is working takes effect on a future turn.

Open **Settings → Model presets**, pick a workload, then choose **Edit** beside DEV, ADM, REV or PLN. Select the lead and effort, and **Save preset**. Presets belong to your login. A project's preset wins for its role and workload. Without one, your preset under **Global settings → Defaults** applies, then the [default models](#the-default-models). The same goes for a chat another role's message opens. Existing chats keep their lead and routing policy until you choose a preset again. In reviewed builds and sprints, DEV, REV and PLN each resolve their own role selection. The launch captures these selections and their authorized reserve policies. Every controlled model dispatch respects the recorded choice, including repairs and conclusion. A live update stays with the current DEV recipient. **Use global default** resets the selected role and workload in the project, and **Use suggested** in **Global settings** goes back to [the default models](#the-default-models).

The host resolves the selection when a run is queued. Explicit overrides inherit compatible fields from the preset, then the host defaults. `SF_MODEL` and `SF_EFFORT` fill in a Codex choice that leaves them open. Claude Code uses its own defaults unless you choose a model or effort. The installed CLI checks support at turn startup.

## Where model lists come from

The **Model** field in presets, chat leads, DevOps and the maintenance lead lists what each installed harness reports for your login on this server. Reading a list starts no model turn and spends no tokens.

- Claude Code answers the stream-json `initialize` control request with its selectable models, display names, descriptions and effort levels. The host sends only that request to `claude -p`, with the cleared environment and restricted flags of a tool-less turn and no session persistence, then closes input before any message. The CLI's own default entry becomes **Claude Code default**.
- Codex answers app-server `model/list`. The host keeps visible entries with their display names, descriptions and the effort levels a lead accepts, and notes which one is the CLI default. A separate `account/read` only tells whether a login exists. The list goes into your private Codex cache, the same one **Refresh** updates.
- OpenCode models come from [your keys](#configure-opencode). The effort levels of each model are OpenCode's own: the host opens a session in its sandbox without a key, a network or a prompt and reads what each model offers. A model without levels shows no **Reasoning effort**.

Lists are cached per login and provider. The host reads one again after six hours, after the CLI binary changes, or when you choose **Refresh** under the field. A failed or signed-out reading is tried again after a minute. Members read their own profile. The line under the field names the source and age, says **Sign in under Connections to list models** when the CLI has no login, or that built-in names are shown when the CLI gave no list. A failed refresh keeps the last good list and says so.

Effort choices follow the levels the harness reports for the selected model, or for its default. Codex can also report levels such as `max` and `ultra`. Subfloor leads do not accept those yet, so they are left out. A saved model that is no longer listed stays selected, marked **Not listed**, and saving keeps it. **Claude Code default** and **Codex default** save no ID, so the CLI or `SF_MODEL` decides.

Local CLI assignments use `--workload question|quick|medium|big` and accept `--provider codex|claude|opencode`, `--model` and `--effort`. With a conversation ID and no new lead options, the CLI continues the previous selection.

## Update a shared CLI

Each server uses the same installed harness across projects. An update affects everyone on that server. The server owner can opt into native updates for [Codex](https://developers.openai.com/codex/cli/reference/) and [Claude Code](https://code.claude.com/docs/en/setup). OpenCode, package manager installs and unsupported layouts stay under the operator's usual update procedure.

1. Choose a trusted installation owned by the account that runs the server. Check the launcher and its target independently. The Linux pilot recognizes the native standalone layouts under that account's home. A matching path or version report alone cannot establish who published a binary. Version and capability checks currently cover Codex 0.x from 0.178.0 and Claude Code 2.x from 2.1.353. Other major versions need a compatibility review.
2. In the server's environment, set `SF_ALLOW_HARNESS_UPDATES` to `codex`, `claude` or `codex,claude`. Name the exact absolute launcher path in `SF_CODEX` or `SF_CLAUDE`. The usual native launchers are under `$HOME/.local/bin`. Expand the home path before passing it. Restart Subfloor when work is idle to apply a configuration change.
3. At the server, use **Settings → Connections → CLI updates**. Check the selected CLI's eligibility. **Check version** probes its version and capabilities. **Update when idle** requests one run of its own updater. The host waits for work across projects. You can cancel a pending request. Stop other clients sharing that installation first. If Claude Code replaces its own binary after a successful check, the host runs the same check by itself when idle. A failed check waits for you.
4. Read the observed version and outcome. **Unchanged** means the reported version stayed the same. A failed or interrupted update can require manual repair and another **Check version**. After a change, check the login in Connections and refresh the models in your project presets. Account access and model availability are separate checks.

For optional automatic updates at startup, also set `SF_STARTUP_HARNESS_UPDATES` to the allowed providers you want to include. After a successful manual check or update of the same installation, the server can request an update on the first idle opportunity following a restart, at most once per 24 hours. An installation or configuration change can require a new check. Remove this variable and restart when idle to stop startup updates. Native updater activity outside Subfloor is independent.

The native updater runs with a restricted view of the filesystem. It can write the installation, the account’s entire `~/.local/bin` launcher directory and temporary files. Use a dedicated runtime account. Version and help checks each have eight seconds. An update has 90 seconds. It cannot read per-account preferences or project profiles. Use your existing update procedure if your organization pins a release channel through user settings. The offline checks used local test programs at both expected launcher paths. No published release was installed during testing.

To inspect the same local controls from a terminal, run `./scripts/subfloor cli harness-updates`. For one explicit action, use `harness-updates check codex --revision REV`, `harness-updates update codex --revision REV` or `harness-updates cancel codex --revision REV` after the same CLI prefix. Replace `REV` with that provider's current revision. Inspect the result before requesting another action.

## Configure OpenCode

This Linux route uses [OpenCode ACP](https://opencode.ai/docs/cli/acp/) with AI provider keys from the [token vault](workspace.md#token-vault). OpenCode never holds a real key: each run gets a throwaway run token, and the vault's [key proxy](workspace.md#key-proxy) swaps it for the stored key on the way to the provider. Use a provider you trust with project work.

1. Install the standalone OpenCode executable on the server with OpenCode's official installer. Use OpenCode 2.x with ACP 1 and session resume. We tested 2.6.3. The host finds `opencode` on its PATH or in `~/.opencode/bin`, like Codex and Claude Code. The file must be owned by you or root and writable only by its owner. npm's launcher isn't supported. To use a different executable, set `SF_OPENCODE` to its absolute path before starting the host. Set `SF_OPENCODE=off` to hide OpenCode.
2. Add the key in **Global settings → Vault → Add token**. Choose OpenAI, Anthropic, DeepSeek or Ollama Cloud, or **OpenAI-compatible** for any other endpoint with a provider id of your choosing (up to 32 lowercase letters, digits or hyphens starting with a letter) and its API base URL. Use HTTPS for a remote endpoint; plain HTTP is limited to loopback. List the model IDs you want to choose under **Models**, without the provider prefix. Model IDs can include subpaths. The same works from a terminal, with the key typed hidden or piped on standard input:

```sh
./scripts/subfloor cli vault add "Office LLM" --kind openai-compatible --alias office \
  --base-url http://127.0.0.1:12345/v1 --models fast,large
```

3. Check **Settings → Connections**. The OpenCode row lists the providers that have a key and the models you can pick. Checking it reads only vault names and spends no model turn. Pick the full ID, for example `office/fast` or `openai/gpt-5.5`, under a supported chat lead or project preset. To submit an actual Ask from the local CLI, adapt this command.

```sh
./scripts/subfloor cli run PROJECT_ID ask 'Where are totals calculated?' --provider opencode --model office/fast
```

A project's own key of the same kind (**Settings → Tokens**) replaces the global key for that project's runs; the model list stays on the global entry. **Rotate** in the vault applies to the next provider request, even during a run. A rejected key fails the turn with "The provider rejected the API key. Rotate the … key in Settings → Vault" and the vault entry shows **Rejected by provider**. A locked vault, or a provider without a usable key, fails the turn at once with a message pointing to **Settings → Vault**.

**Earlier setups.** Before the vault, OpenCode read a plaintext key from `profiles/local/opencode/account.json` in the state directory. When that file is still there, **Connections** and **Vault** show **Plaintext OpenCode key found** with an **Import** button (on the server itself), and `./scripts/subfloor cli vault import` does the same. The import keeps your model IDs and provider id, so saved lead choices keep working, refuses to replace a key already in the vault, and deletes the file afterwards. The key was stored in plain text: rotate it at the provider, then **Rotate** it in the vault.

**Members.** Everyone in a project uses OpenCode with their own keys, added in the same **Vault** and **Tokens** screens over their normal Tailscale access. A run uses the keys of the person whose chat it is. It never falls back to the server owner's or anyone else's: without a key, the message says to add one in **Settings → Vault**. The model lists show the models on your own keys, so a preset or choice whose key you no longer have is shown as unavailable until you add one or pick another lead. An OpenAI-compatible endpoint a member adds must be a public HTTPS address. See [members' keys](workspace.md#members-keys).

| Use | Scope |
| --- | --- |
| Ask | PLN, DEV, REV and ADM, with a shell and no file edits. Project admins can have ADM run a [dev setup operation](admin.md#give-adm-a-setup-goal). Native session continuation, steering and [questions](delivery.md#answer-questions) are supported. |
| Build and sprint | DEV edits files in the conversation checkout, in one or several work units. The host still runs the saved check. |
| Review, planning, conclusion and read-only reports | A fresh session on the host's read-only copy of the candidate, with the shell and web of an Ask and [a writable copy for tests](#command-access). |
| DevOps | No files, shell or web, as on the other harnesses. The host carries out the operation it picks. |
| Effort | Pick one of the levels OpenCode reports for the model, or leave **Default effort**. A level belongs to its model, so another model starts from its own default. |
| Usage | An OpenCode model can be the first choice or a fallback, in a saved preset and in a role's default models. The host records token counts where supplied. It has no provider quota reading for this route. |

OpenCode can ask for one or more choices during eligible Ask, DEV and repair work. A skip or timeout with OpenCode 2.6.3 stops the attempt and leaves the decision in **Check in**. Continue with an explicit follow-up. A question that contains a secret, or a form that asks for one, is never displayed. That attempt also stops, with a note asking you to follow up in chat.

OpenCode runs on the server like Claude Code and Codex: in the chat's real checkout, with your tools and toolchains, the network, the project's Git history and the same [credential mask](#command-access). Your Claude Code and Codex sign-ins are hidden from it too, as each of those two is kept from the other's. Its settings name only the chosen provider, and its shell never sees the run token. An Ask or a review cannot write anything but its own temporary folders. A Build in **Approve for me** writes its checkout, not the Git data. To write elsewhere the agent asks for one folder, and you answer in **Check in**; that folder is open until the turn ends. Your own OpenCode settings, plugins and MCP servers, the project's OpenCode settings and automatic updates stay out. The shell follows the project's [command access](#command-access). For a provider or model change, follow the [handoff rules](#history-and-provider-changes).

## Set up the four workloads

1. If you use Codex, check that your Codex list is current: choose **Refresh** under a Codex model field or **Status → Refresh**. The suggestions use the saved list.
2. Open **Settings → Model presets → Suggested presets** in the project. The action appears while any choices are missing. It leaves a role and workload with a global preset alone. Choose **Codex**, **Claude Code** or **Both · usage reserve**. Check your login and the project name. [See the preview](preview/suggested-presets.png).
3. Check each model. Suggestions use the newest numbered Astra, Sol and Luna entries they recognize in your Codex list. Each field offers the models your harness lists. With Claude Code, the Opus, Sonnet and Fable aliases are filled in for you. The first choice in each field is that provider’s default. The installed harness checks support at launch.
4. Review the primary, effort and optional alternate in each cell. For **Something big** with both providers, PLN starts with the Claude planning choice at high effort and has Astra high as the alternate. DEV starts with Astra high, with Opus high as the alternate. REV starts with Opus high and can use Astra medium. With both providers, the suggested REV is always of another AI family than DEV. Codex effort can change to match reported support. Check the preview before saving.
5. Choose **Fill missing presets**. The update fills missing choices across all 16 combinations in one transaction. Existing choices marked **Kept** stay intact. If another tab changed a choice, review the updated preview first.

The setup leaves Solo or Team mode as it was. It starts no work and never changes queued work or the lead pinned to an existing chat. Reset or edit an individual slot at any time. The starter choices keep their concrete IDs unless you opt into [following a compatible model](#follow-the-latest-compatible-model). Provider aliases and inherited defaults can resolve differently as the provider or server changes.

## Follow the latest compatible model

Open **Settings → Model presets** in the project. Edit a role and workload, then choose a numbered Codex model and an explicit effort. With **Follow latest** you can follow a compatible release for the primary or the Codex alternate. The option starts off. Global presets don't follow. Saving keeps today's ID until you request a refresh.

Choose **Refresh** in **Status** or in an empty model catalog. Refresh checks your enrolled presets across projects on this server. From the server CLI, `./scripts/subfloor cli usage --refresh` checks Codex and your enrolled presets only. Reading the list for a model field updates the saved list but never moves a preset. Read the result for each upgrade, including its project, role, workload, previous ID and new ID. Another user's presets stay separate.

Only a newer numbered Astra, Sol or Luna in the same family qualifies. The account's returned model list must include your chosen effort. If the CLI returns only quota windows, the last model list keeps its original timestamp. Missing lists, older versions, unrelated models and releases with a different supported effort leave the choice in place. If an upgrade would interrupt automatic maintenance, the preset stays put. Check **Admin → Maintenance** before changing the reviewer.

New work can use the refreshed choice. Queued work, active assignments, saved retries and an existing chat's lead keep their original selections. A usage check at dispatch cannot promote a model. To keep the current ID, turn off following and save the preset. To use a different model for this chat, [choose a lead](#choose-a-lead).

## Usage reserve

When editing a preset, choose **Add fallback** and pick a model and effort. Add as many as you like, from any provider, also the same one. They are tried in order when usage reaches 90% (the server owner moves that percentage in steps of 5 in **Global settings → Server**) or a limit hits. A model you pick by hand for a chat or a launch has no fallback. **Use a fallback when its usage is unknown** is on for a new list; turn it off to go on only with a current reading. A fallback gets the chat's bounded history and project context. Each provider needs a connected account under your login on this server.

The host checks applicable reported quota windows at dispatch, including common provider windows and model-specific windows. It attempts a fresh Codex probe for presets using reserve routing. Readings less than five minutes old can establish available capacity. A window already at or above 90% is reserved until its reported reset, or for five minutes if it has no reset timestamp. Expired windows require fresh observations.

On each review round, the server rechecks the operator's account and captured reserve policy after the dev check and optional Live drive. If neither provider is eligible, the patch and available proof remain accessible and no review verdict is recorded for that round. A later change in usage cannot recall a turn already sent to a provider.

| Primary usage | Result with reserve enabled |
| --- | --- |
| Below 90% | Use primary. |
| Unknown | Keep the chosen primary and record that the reading was unavailable. |
| At or above 90% | Use the alternate if a recent applicable reading is below 90%. When alternate usage is unknown, the explicit unknown-usage option decides whether to proceed. |
| Both at or above 90%, or primary reserved and alternate usage unknown with the option disabled | Stop and offer **Go over 90%**, with a reason visible in chat and recent usage. |

An explicit chat override bypasses reserve routing for that selection. A blocked request offers **Use as draft** in chat to recover the text when available. **Go over** continues that turn or launch on its first choice; only you can choose it, never an agent. You can also choose another lead or wait for a reset. Quota readings are advisory snapshots and the provider still enforces its actual allowance.

If a provider reaches its limit while answering your message, the chat pauses without holding a seat. When another model can take over, you see **Limit reached for [provider] · chat switched to [fallback]**. Nothing goes to that model until you choose **Continue**.

- **Continue** sends the turn to the named model in a new session with recent chat history. Work on disk stays. Further messages use that model. When the first model is available again, **Switch back** beside the composer selects it for your next message. If the fallback hits a limit too, you get the same choice again.
- **Close** closes the chat and pauses the turn. It keeps the request, session, work on disk and sent files. Nothing retries, even at the reset. Open the **Closed** chat in history and send a message to continue in the same session. If the limit still applies, the chat asks again. In DevOps, Close pauses the request but leaves the chat in the list.
- **No click** leaves the turn on its own model. It resumes automatically at the reset, in the same session where available. With no known reset it retries at increasing intervals. If there is no fallback, **Continue…** lets you pick a model and **Stop waiting** cancels the turn.

This applies to your chat messages, including direct Builds and DevOps. Reviewed work and turns started by the host, such as a background job’s follow-up, still use their fallback automatically.

## History and provider changes

For a cross-provider switch, open [Choose a lead](#choose-a-lead), pick the model for the next turn and apply it to the chat. The running agent keeps any new steering. If you want a second opinion while DEV keeps control, use [Subagents](#consult-other-models-during-a-build).

[DevOps](admin.md#give-devops-a-server-goal) is a separate server conversation. Choose any model you can use for the chat. The optional **Also use for new DevOps chats** setting applies on the next send. The host gives the agent a short replay of recent conversation and the available machine inventory. Project presets and project history stay separate.

Open **Settings → General → Chat history** from the selected chat to inspect its last dispatch. The same panel is in **Global settings** under the Subfloor logo. Compatible native sessions resume with the next request. Recording, replacing, retiring or marking a decision **Later** does not restart the session or resend the decision list. A fresh session reads the current decisions. The panel shows whether the CLI reported native compaction and cached input tokens. See [Compact a long chat](#compact-a-long-chat). A cache hit depends on the provider.

Claude Code and Codex keep the same session across Ask, Build and reviewed work. Changes to a linked feature, spec, preferences, selected skills, command access, YOLO, tools, target, add-ons or working folder arrive at the end of the next message. A changed spec gets a short pointer with its revision, not another copy. Existing sessions adopt the current marks on their next turn. After compaction the session gets the current state again. Codex keeps its original tools; start a new chat to use a newly available tool.

A failed or cancelled turn stays in the conversation. The next message warns that files may be half edited and includes a stopped request the model had not started. Even after a stopped review, the chat can continue in DEV’s session when it contains all the work. If the harness fails before speaking, Subfloor retries that session once. If it still cannot open, send again or start a new chat. Only an explicit missing-session error makes Subfloor start once from saved text.

Changing membership, provider or model, or leaving independent work with no single DEV thread, starts a new session. OpenCode also needs a new session when the task type or folder changes. The handoff includes saved operator prompts, accepted live updates, [questions](delivery.md#answer-questions) with your answers, final answers and stopped turns marked as such. Native files and tool traces stay in the provider profile on the server.

The server owner can read `continuity` in the token analytics API. For each day and harness it shows how many follow-ups continued in their session and why others did not. First turns, model switches and compactions do not affect the share. Compactions are still listed by cause. If only compactions remain, the share is null.

In a [planned sprint with several DEV units](delivery.md#split-a-larger-build-into-work-units), compatible editing assignments can reuse the same native session. A read-only investigation has its own inspection session. If the primary reaches the reserve during the sprint, a permitted fallback receives a clean handoff, the current spec and the completed units’ findings. Use each unit’s detail to check the actual lead and any accepted correction.

A new session or model receives up to 256 KB of the chat (1,024 bytes per KB). There is no setting. Recent exchanges have priority and older ones may be excerpted or omitted. The panel shows byte usage and how many exchanges were included, excerpted or omitted. Your saved conversation remains intact.

## Compact a long chat

The line above the composer shows when the chat last spoke (hover for the exact time), its size against its compaction limit, such as **184k of 500k**, and the tokens the chat has used, cached reads included. Each reply's details show the size of its last request. DevOps chats show the same line without **Compact**, because every DevOps step starts a fresh session.

Compaction replaces the session's earlier turns with a summary, so later turns read less. The limits are fixed:

| | Claude Code | Codex |
| --- | --- | --- |
| Compacts at | 500k tokens or the smaller model window | 500k tokens or the smaller model window |
| Cache life | 60 minutes | 45 minutes |
| Idle compaction | after 50 quiet minutes | after 25 quiet minutes |

The 500k limit also applies to OpenCode. No model window is raised: a smaller window governs, and the harness compacts near its end. If a turn ends above the limit, Subfloor compacts before the next turn. A Claude Code or Codex chat of 125k tokens or more that sits idle is compacted before its cache expires, so your next message reads a short summary instead of the whole chat uncached. An expired cache is never compacted on its own: that would read the whole chat uncached anyway. Under 100k tokens nothing is compacted or suggested, because an agent usually reads back most of what it lost.

Near or after the cache's end, a large chat shows how much your next message would read uncached, with three choices: **Compact now**, **Continue here** or **New chat**. Choose **Compact** at any time on a chat over 100k. It waits for the current turn to finish and runs like a turn of the chat. The transcript shows the sizes before and after, for example **Compacted while idle · 182k → 41k** or **Compacted at limit · 500k → 96k**. Compactions you request are marked **Manual**. After a compaction the agent's next turn is told to re-read the project records and the checkout before answering. OpenCode works the same with Claude Code's numbers, except that it has no idle compaction: how long its cache lives depends on the provider behind it.

## Read usage

Choose the **Status** gauge beside **Check in** to see your server connection and account usage. **Refresh** checks models and limits for connected Codex and Claude Code accounts, as well as followed presets. It starts no model turn. OpenCode is not refreshed here. If a provider fails, Status names it, keeps its earlier usage readings and shows what the other provider returned.

**Your usage limits** shows the five-hour and weekly windows and any additional limits the providers report. The age beneath each value comes from the server clock. Usage turns amber at 75% and red at the reserve. Missing, stale or elapsed readings show **Unknown**. When the drawer shows **Last**, that percentage is historical. Check [the reserve rules](#usage-reserve) for the five-minute window and known reset times.

**Your recent usage** shows up to ten usage entries from finished assignments in your own chats in projects you can access. Reviewed assignments can contribute separate DEV, REV and PLN entries. Each displays the requested lead, any routing decision, reported model and effort, and provider token counts. A reported zero remains zero. Missing counts show **Unknown**. Cached reads have provider-specific semantics.

The ledger stores selected structured telemetry and limit fields. It is separate from billing information, credentials and native CLI transcripts. Member profiles have separate usage records. The same account configured in two profiles can still share a provider allowance, so use separate authorized accounts when configuring a reserve.

## Consult other models during a Build

Tell the agent in chat which subagents to use and what they should do. For example, “Use two subagents on the current model. Have one check the date parser and the other check its tests.” You can name another model on your own connected account or ask the agent to choose. The agent should ask about your model preferences once when agreeing on the work. Naming a model by itself does not start a turn or change the lead.

A planner needs no go for one thing: a question about the code. It asks a read-only subagent on your [research lead](workspace.md#research-runs), which answers with a short conclusion and the file and line. The project's code goes to that model, so choose the lead you want under **Global settings → Research → Lead**. Subfloor looks up every place the answer names and tells the planner which ones do not exist. When no research lead can run, no subagent starts and the planner reads for itself.

For **read-only advice** on a Build or Ask, open **Subagents** under the message box. Select the saved DEV presets you want from **Quick fix**, **Medium feature** and **Something big**. Review the provider, effort and fallback for each. Choose **Allow for this Build** or **Allow for this Ask**. To clear these choices before sending, reopen **Subagents → Clear presets**. For future Builds you can save the same advice presets in [Delivery defaults](delivery.md#delivery-defaults).

A consultation reads the same checkout under its [command restrictions](#command-access). The agent can follow up on the answer and remains responsible for checking it. Consulting a model cannot edit the candidate or approve a review. Changing advice presets keeps the session and tells the agent what is available on its next turn. Codex fixes its tools when a chat starts. New Codex chats support all three presets, but only those allowed for the current turn can run. In older chats, **Subagents** marks presets that need a new chat.

Each request can spend usage on your connected account. Expand **Subagents** in Chat, Review or **Status** to see a private receipt with each request’s model, status and reported input and output tokens. The receipt excludes the assignment and reply. A held request shows why it could not proceed. A directly requested model has no automatic substitute. Preset advice uses the [reserve policy](#usage-reserve) you selected.

On an interactive terminal, the CLI shows the saved advice presets and asks you to type `yes` before submission. Replace the sample project ID.

```sh
./scripts/subfloor cli run PROJECT_ID build 'Check the date parser with a second model and fix it.' \
  --consult quick,medium
```

## Command access

**Settings → General → Commands** sets how freely coding agents run commands in a project. A project admin picks one, or follows the [global default](workspace.md#set-defaults-for-every-project). The server owner sets that default under **Global settings → Defaults → Commands**. Without one it is **Approve for me**.

| Mode | What agents do |
| --- | --- |
| Approve for me | Run the commands the work needs. The harness's own reviewer stops risky ones and the host asks you in **Check in**: **Allow**, **Deny** or **Always allow in this project**. If you are away, the agent finishes what it can without the command after ten minutes, keeps the work in the chat's checkout and waits in **Check in** naming the command, with no expiry. **Allow** there continues the same chat to run it and finish; **Deny** closes it. |
| Full access | Run any command with no approvals and no harness sandbox. |

**Always allow in this project** counts for exactly that command, for your own agents. **Settings → General** lists what you allowed; remove one to be asked again.

Per harness: Claude Code uses `auto` mode in Approve for me and allows Bash, Edit and Write without asking in Full access, where a question can still reach you. Codex uses `workspace-write` with approvals on request through its `auto_review` reviewer, or `danger-full-access` with no approvals. OpenCode writes only the checkout in Approve for me, asks before it writes in a folder elsewhere and when the same call keeps failing, or allows everything. The network is open on all three, and every turn can search the web and read pages with the harness's own tools: Codex's live web search, Claude Code's WebSearch and WebFetch, and OpenCode's page reader and search, which sends its queries to Exa's hosted service.

Both modes apply to every turn with a shell: Ask, Build and every step of a sprint. In an Ask the agent runs the commands that find the answer, such as Git history, tests, tool versions and web requests, and the operating system keeps every project file read-only in both modes: only temporary folders and the agent CLI's own data can be written, and container sockets are out of reach.

In a sprint, review, planning, conclusion and read-only reports can do what an Ask can, on Codex, Claude Code and OpenCode alike. They get `candidate/`, which nothing they run can change, and `work/`, a writable copy with the project's Git history, where tests and builds can write their output. `work/` goes with the step, and the host confirms the candidate is unchanged afterwards. Nobody is asked to approve a command in these steps: what the harness's reviewer refuses, the step does without. The steps on a Dependabot pull request only read files, because its packages haven't been checked yet.

A change too long for the prompt counts as read only when the agent opened it or a command showed its text. A sprint started with YOLO runs every step with Full access whatever the project says, and the run detail shows **Full access · YOLO sprint**. In every mode the credential mask stays. It hides what would be a real exposure: SSH keys and agents, GPG keys, the password store, cloud CLI sign-ins (AWS, Azure, gcloud, Kubernetes), the GitHub CLI login, files holding passwords or publish rights (`.netrc`, `.git-credentials`, `.pypirc`, `.pgpass`), Git's saved and cached passwords, OpenCode's keys, the sign-ins of Claude Code and Codex from every harness but their own, the vault key, the owner token, browser profiles, Tailscale's control socket and other members' profiles. A run can start a browser of its own, with an empty profile. `~/.npmrc` and Docker's config stay readable because builds need them; a registry token in them can be read by the agent. Agents have no SSH of their own, yours included: `~/.ssh` is hidden and TCP connections to port 22 are refused (Linux 6.7 or later). MPTCP and SMC sockets are refused too. They reach the project's other machines [through the host](admin.md#let-agents-run-commands-on-a-machine) instead. A build that fetches a private Git dependency over SSH fails; fetch it yourself first, or run that step in your own terminal. OpenCode only sees run tokens. Agents walk you through sign-ins and never handle credentials. The run detail shows the mode next to the model. A mode change keeps the session and adds a short note to the next turn.

## What an agent starts with

Subfloor writes everything an agent is told: its role, the [project rules](workspace.md#project-rules), the project's decisions and records, and the skills under **Settings → Skills**. This is the same on Codex, Claude Code and OpenCode, in every kind of turn. The harness's own instruction files, memory, commands, agent roles and skills stay off, whether they are bundled, in your home folder or in the repository. Web search and compaction stay available. Subfloor coordinates subagents across harnesses. Nothing in your home folder is changed or deleted, so your own use of the CLIs is as before.

A repository's `AGENTS.md`, `CLAUDE.md` and similar files are no longer read into a chat. They stay in the repository as they are. When a project has some, its admins see one line about it in **New chat** with ADM and on **Decisions**. **Bring over what matters** starts a chat that reads them once and carries current guidance into the dev check, docs and proposed rules for an admin to save. File text alone cannot create a chat decision. **Set up this project** does the same first. **Not needed** closes the line.

What an agent writes for itself goes with the chat. New `AGENTS.md`, `CLAUDE.md`, memory and rules files, and new files in `.claude`, `.codex`, `.agents` or `.opencode`, stay out of a change, and the run's evidence names them. A file the repository already tracks is work like any other. When you ask for a new one, the agent lists it and it joins the change.

## Subagents and independent review

A subagent takes an assignment. A [job](jobs.md#execution-boundaries) runs a command. Ask and review keep the project read-only. DEV can delegate edits in an authorized Build or sprint. Those edits go into the same candidate for DEV to check. The lead can also delegate research in project records or on the web. Keep private details out of public searches.

Subfloor checks capacity before launching a subagent on Codex, Claude Code or OpenCode. The same limits cover direct assignments, advice, delegated research and temporary [mini-sprint](delivery.md#start-a-mini-sprint-from-chat) work. Up to four subagents run for one originating agent across its chats, and up to ten for the whole project across members. Server capacity, available memory, pressure and processor load may reduce new starts. Requests wait without model usage until there is room. Subagents cannot start further subagents.

Chats shows how many subagents are actually running on the linked work. Named agents, waiting requests, host checks and command jobs do not add to that count. In-turn assignments end with the turn. Web research can continue separately and keeps its place in the count while it runs.

Independent REV and PLN use fresh sessions with a read-only candidate, [a shell](#command-access), the agreed scope and evidence. Codex requires an inspection-compatible profile. If Codex still reports account instructions at inspection startup, such as a `model_instructions_file` in its `config.toml`, the host withholds the prompt and blocks that step. Use a dedicated Codex profile without it or explicitly select Claude Code for that inspection role. Connect the dedicated profile on the server through the official authentication flow described in [Tailscale](tailscale.md#connect-a-members-provider-account). Use the built-in role settings and project skills for ordinary chat.

Claude Code has file reading and the shell in Ask; Build adds file edits. Both follow the project's [command access](#command-access). The host runs its verification and any authorized Live drive using the configured target independently. Both require compatible installed CLI versions. Claude Code sign-ins expire. Settings → Connections warns seven days ahead and offers **Sign in** on the host. If a role is blocked by its profile, quota or a missing provider, review the saved evidence, refresh account status or choose a compatible lead and explicitly launch the next assignment. See [delivery](delivery.md).
