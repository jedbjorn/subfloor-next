# Subfloor Next client contract

The daemon serves versioned assets and a same-origin HTTP API under `/api`. Use JSON POSTs unless indicated. IDs are UUID strings except numeric background job IDs and numeric legacy source IDs. Ordinary timestamps are ISO UTC strings, while `*_ms` values in timing records are integer Unix epoch milliseconds. Errors use `{"error":"message"}`. Changes can return 409 for stale revisions or conflicting requests.

On the loopback port the server owner sends `Authorization: Bearer` with the token in `$SF_STATE/owner/token`, or the cookie a link set. Without either, `GET /api/status` returns `{ready:true}`, `GET /api/server-update` returns `{running:{version,revision}}`, `GET /` is a page naming the command that prints a link, and everything else is 403. `POST /api/local/link {next?,seconds?,desktop?}` (the owner on loopback only) returns `{url,expires_in}`: `GET /open?code=…` works once, for at most 600 seconds, and sets the cookie. `next` is a path on this server to land on; `desktop` makes a session for the desktop client's webview on `127.0.0.1`. Remote clients reach the server through Tailscale Serve, which routes to a loopback proxy port, with the authenticated login. Current project membership governs access. Private runs, outputs, timing, jobs and reports require the originating operator as well. See [Tailscale](tailscale.md) and [delivery](delivery.md). The API and project IDs belong to one selected server.

## Stable item references

Use the UUID for identity and authorization. Show the type, human number and display name together. For example, **Spec #1 · Count sessions per project · revision 1** belongs to **Feature #1 · Subfloor Manager · Token analytics**. Numbers are positive and stable within their scope. Treat unknown historical values as unavailable.

- Each project has separate sequences for streams, features, documents, flags and decisions. Specs and docs share one sequence. The short decision title comes from the first line of the ruling. A decision names its `stream` (null for the whole project), the feature it was `made_on`, its `related` streams, every decision it `replaces` and the `features` a longer record is linked to. Its `mark` is `later`, `one_case`, `taken_back` or null. A feature includes `decision_refs` for its linked decisions.
- A saved document’s `feature_ref` identifies its current parent. Prior document versions and saved spec reviews use the reference captured with that version. A split proposal identifies its stream at launch. A reference is `{id,number,title}`. Stream records use `name`. Render all text as data.
- Builds and sprints use one sequence per project and operator. Their private `work_ref` identifies the root run, including on a job continuation. Its `label` is the name it was launched with: `Quick fix`, `Mini-sprint` or `Sprint`. An ordinary Ask has no work number. Scoped runs can carry `feature_ref` from launch, including Ask. Both references can also appear on conversation summaries, Check in, the sprint board and private timing records. They do not authorize a lookup across operators.
- Detailed delivery turns can include `delivery_documents` with `spec` and `doc`, and `delivery_flags`. Use the original published titles, plus the frozen spec revision. Migrated rows may lack an original title or a historical parent. The private HTML report pairs the sprint number with the frozen spec title so the export can omit private prompt text.
- Recent model usage for a named unit can include `unit_title` beside the `unitN` step. A maintenance item or latest event linked to a known assignment can include its `work_ref`. Only matched alerts with recorded facts can supply the latest event’s package and ecosystem.

## State and conversations

`GET /api/project-badges` returns one value per accepted project membership, keyed by project UUID. In descending priority the values are `attention`, `running`, `finished` and `idle`. Results cover the signed-in operator. Unresolved questions persist until answered or set aside. Recent failures and completions use a 24-hour window. The client requests this summary when the project drawer opens and, throttled to once per 15 seconds, for the drawer's notification dot.

`GET /api/attention` returns `{items,activity}`. The `items` array carries settings-level notifications for the signed-in operator, computed on the server. `area` is `connections`, `vault`, `research`, `devops` (owner: `trust-approval` or `devops-question`, amber) or `tokens` (with `project`, a project UUID); `level` is `amber` or `red`; `until` is the relevant end time in unix seconds. Sources are `claude-sign-in` (amber within 7 days of the end, red within a day, after it, or when the owner is signed out or the CLI is unavailable), `codex-sign-in` and `github-sign-in` (red when the owner's installed CLI is signed out), `vault-expiry` (amber within 14 days, red within a day or after), `vault-rotate` (amber: your reminder to rotate has come), `vault-rejected`, `vault-unreadable` and `vault-locked` (red), and `research-not-ready` (amber: the chosen research client's key is missing, rejected or locked away). Members receive their own `claude-sign-in` end and items for their own vault entries, never `vault-locked` or research items. Sign-in status is reused for up to five minutes (30 seconds after an unavailable check); `GET /api/connections` always checks again and refreshes it. See [notifications](workspace.md#notifications).

The private `activity` object maps project IDs to groups named `needs`, `failed`, `result`, `paused`, `running` and `queued`. Each present group has a `total` and up to 100 recent `items` with `detail`, plus `role`, `lane` and `stage` when known. This supplies the project rows independently of the notification dot.

`GET /api/projects/{id}/activity?state=result&offset=100` returns the next 100 items of that member's group in the same format. Use a group name and a nonnegative multiple of 100. An empty group returns `null`. Groups larger than a page include a `revision`. Restart from the first page when it changes. Reading a summary or a page leaves results unseen.

`GET /api/projects/{id}/repository` returns `{"url": string | null}` to members. A configured GitHub repository takes precedence over a supported Git origin. The host reads only local repository metadata. The URL excludes user information, query and fragment. If the result is null, use the project's checkout path from state.

`GET /api/state?project={id}&conversation={id}&review={run_id}` accepts optional selectors. It defaults to the first accessible project and most recently updated conversation. The selected conversation returns up to 50 runs oldest first. `review` can retrieve a specific authorized run via `linked_run` outside the current page. `GET /api/conversations/{id}/turns?before={run_id}` fetches the previous 50 turns in chronological order.

The private `agent_history` directory lists each agent with chats as `{role,lane?,total,latest,current?}`. The last two references are conversation IDs. The most recently updated conversation can differ from the one the operator entered. Reading history and previews leaves **Current** unchanged.

The private `agent_work` array includes outstanding requests, results, pauses and assignments across all chats in the project. Each visible conversation can also include `activity` in priority order, with the most recent item and count per state. A delivered file, saved spec receipt or finished work turn carries its own `result_id` while unseen.

`POST /api/conversations/{id}/seen` accepts `{"results":["<result_id>"]}` with 1 to 100 result UUIDs. Send only receipts visible in this chat in the foreground. The route requires the chat owner and an active project membership. A repeated ID or an ID from another chat changes nothing.

Open one `WS /api/events` connection per page. Refetch selected state on `refresh` and after reconnect. A login that loses access to the server receives `access-changed` and disconnects. Membership removal can invalidate one project while leaving access to other projects intact.

Optionally send the text `activity` on connection. The server then also sends two kinds of notification. Neither contains identifiers or message content.

- `activity` tells the owner's clients that the active run's text may have changed. Read `GET /api/runs/{id}/activity` for the running assignment, identified by the run itself or the conversation’s `running_id`. This returns only `id`, `conversation_id`, `input_open`, `progress` and `live_message`. A run that is waiting, stopping or finished answers `null`. The caller must still own the run and belong to the project; otherwise the answer is 404. Refresh full state on a mismatch or on `null`.
- `revalidate` signals an access change or a missed event. Discard outstanding reads and request fresh state before displaying newer activity.

```ts
type Kind = 'ask' | 'build' | 'sprint'
type Status = 'queued' | 'running' | 'complete' | 'verified' | 'failed' | 'cancelled' | 'blocked'
type Role = 'DEV' | 'ADM' | 'PLN' | 'REV'
type Project = {
  id:string, name:string, path:string, mode:'solo'|'small'|'large', role:'admin'|'user', shared:boolean,
  dev:string, machine_id:string, environment_revision:number, verify:string, live_drive:string,
  plan_revision:number, active_jobs:number, seats:Seat[], github:object
}
// Open and draining seats. A draining seat takes no new turns and closes once its work ends.
type Seat = { role:'PLN'|'DEV'|'REV', lane:number, state:'open'|'draining', busy:boolean }
type Thread = { id:string, title:string, updated_at:string, role:Role, lane:number|null, current?:true, closed_at?:string|null, status:Status, kind:Kind, preview:string, question?:string, live_question_id?:string, git?:object }
type State = {
  server_ms:number, is_owner:boolean, user:string, model:string, effort:string,
  projects:Project[], project_id:string|null, invitations:object[], presets:object[], questions:number,
  conversations:Thread[], conversation_id:string|null, runs:Run[], linked_run:Run|null,
  sprints:Run[], mini_sprints:Run[], decisions:Decision[], personal_preferences:Preference[], entry_receipts:EntryReceipt[],
  team_work:TeamWork[], preferences:Preferences
}
// Other members' open Builds and Sprints in the selected project, newest first, at most 100. Nothing from their chats.
type TeamWork = {
  by:string, kind:'build'|'mini-sprint'|'sprint', started_at:string,
  stage:'queued'|'planning'|'building'|'review'|'finishing'|'waiting'|'paused',
  feature:{id:string,number:number,title:string}|null
}
type Preferences = {
  profile:string, style:string, theme:'Light'|'Dark'|'System',
  converter_profile:'doc'|'deck', converter_style:string
}
type Run = {
  id:string, request_id:string|null, conversation_id:string, kind:Kind, feature_id:string|null,
  status:Status, created_at:string, finished_at:string|null, progress:string, live_message:string,
  prompt:string, answer:string, diff:string, diff_truncated:boolean, verification:string, question?:string, questions?:LiveQuestion[],
  check_advice?:string, plan_sprint?:{id:string,conversation_id:string},
  board?:{root:string,history:boolean,token?:string,request?:'question'|'answer'|'working'|'paused'|'merge',
          question_chat?:string,replaced_by?:{id:string,conversation_id:string,number:number}},
  provider:'codex'|'claude'|'opencode', workload:string|null, model:string|null, effort:string|null,
  model_override:boolean, lead_policy:{primary:Lead,fallback:Fallback}|null, route_reason:string|null,
  skills:string[], cached_input_tokens:number|null, context_stats:object|null,
  worktree:string, worktree_may_be_newer:boolean, git_handoff?:boolean, dev:string, machine_id:string,
  environment_revision:number, verify:string, packs:string[], cancel_requested:boolean,
  input_open:boolean, inputs:LiveInput[], delivery:Delivery|null, timing:Timing|null,
  outputs:Output[], jobs:JobSummary[],
  job_wake:'off'|'pending'|'queued'|'skipped', job_parent:string|null,
  job_followup:Pick<Run,'id'|'status'|'progress'|'input_open'|'live_message'|'timing'|'cancel_requested'>|null
}
```

`sprints` and `mini_sprints` each return up to 50 parent assignments of their kind, prioritizing pending wakes, active work, outstanding blockers and pending merges before history. Board records omit or truncate large fields, including prompt, reply, diff, findings, verification and drive logs. Use the private run for exact details. Ask has no timing projection. Automatic job follow-ups are represented with the source run.

Stopped work can include `board`. A linked successor and the operator's own filing count before the 50-row limit. Only a stopped failure or blocker eligible to move includes a `token`. New activity or an unanswered request takes precedence. A work link can still open the private run outside the board page. For a sprint that lacked a dev check at launch, display `check_advice` when present. Keep the original `progress` in the historical receipt.

A Build or sprint can send `spec` (the project document number) for the one saved spec it builds. A launch proposal can supply it while the scope is unchanged. The host records the target at launch for [notice cleanup](workspace.md#switch-projects); this does not change the linked context.

A plain sprint form can include `plan_reply`, the run UUID of the operator's completed PLN answer in this project, with its normal request ID and launch settings. A prepared form uses `proposal` instead. A successful start records the source in the launch transaction. To open the sprint, use the answer's `plan_sprint` or `launch.launched` with `kind:"sprint"`. A duplicate start under a new request ID returns 409.

| Method and path | Request and result |
| --- | --- |
| GET `/status` | `{running:number,action_needed:number}` for the operator's active/attention counts, including jobs. |
| GET `/check-in` | Returns `{questions,active,recent,totals}` for the operator’s latest turns across current memberships. The server owner also receives their private DevOps turns before or after creating a project. Each list has up to 100 entries with run, project and conversation IDs, project name, title, role, kind, status, progress, optional question, update time and cancellation request. For `role=OPS`, `project_id` and `project_name` are absent for the server's DevOps and set for a project admin's own. Use the `conversation_id` with `/ops`. The totals cover all matches. An optional separate `standstills` list contains open decisions visible to the caller, oldest first. Each has `id`, `kind`, `since`, `what` (including the time), `why`, `meanwhile`, `href` and `buttons` (labels in `go`, `skip`, `stop` order; absent places omitted), or empty buttons and `passes_at`. Add its length to the questions group. The header count in `/state` already includes it. Review questions remain in `questions` only. Recent issues cover the last 24 hours. Pull requests come from [`GET /pull-requests`](#github-handoff-and-ci). `merges` lists pull requests whose merge waits on the person: `wait` is `approval` or `blocked` (on GitHub) or `yours` (their word here), then with the sprint's `unit` and `starts`, the units that wait for it. |
| POST `/runs/{id}/history` | On `board.root`, send `{history:true,token}` to file or `{history:false,token}` to restore. Only the operator who owns the work and still belongs to the project can write. Returns `{ok:true}`, 409 on a stale stop or changed placement, or 404 for inaccessible work. Leaves Check in, questions, approvals and run receipts intact. |
| POST `/standstills/{id}/answer` | `{choice:"go"}`, `"skip"` or `"stop"` for a displayed button. Saves the first answer and wakes the worker; returns `{ok:true}`. An unavailable choice returns 400, an already settled card 409. Both list and answer check current membership and audience (runner, also project admins when specified, or the server owner for server decisions). An inaccessible card returns 404. |
| POST `/runs/{id}/set-aside` | `{}` hides this operator’s stopped question on the named run, or dismisses that run’s failed or blocked turn from Check in, including an owner’s OPS turn. Idempotent. It keeps the run and does not affect a newer question or failure, or dispatch work. |
| GET `/questions` | This operator's [questions](#questions) from agents. |
| POST `/questions/submit` | Answers, hands back or defers questions, once per submission ID. |
| GET `/held`, POST `/runs/{id}/held/{batch}` | Commands that wait for this operator, and the answer to one. |
| POST `/projects` | Server owner. `{path,name?,mode?,create?,verify?,target_id?,registration?}`. Absolute existing repository path or explicit creation in a missing directory. Without `mode`, the team set for new projects (Solo unless changed); defaults to Local. Returns the project. |
| POST `/projects/{id}` | Project admin. `{name,mode,verify,environment_revision?,dev?}`. The environment editor handles registered targets. Returns updated project. |
| POST `/preferences` | Partial `Preferences` changes for the authenticated operator. Omitted values remain saved. Renderer options and app theme are independent. An older client's `history_kib` is ignored: the history budget is a fixed 256 KiB. |
| GET `/conversations/{id}/context` | Chat owner. The status line: `last_message_at`, `context_tokens`, `cached_tokens`, `cache_write_tokens`, `context_window`, `limit`, `burn`, `model_activity_at`, `cache_minutes`, `idle_minutes`, `large`, `floor`, `compact:{supported,available,busy,pending}`, the latest 50 `compactions` and `server_time`. Sizes from another model before a switch read as null. |
| POST `/conversations/{id}/compact` | Chat owner. `{}` queues a manual compaction of the chat's saved session. 409 while a turn runs, while one is queued, with no saved session or under 100k tokens. |
| GET `/projects/{id}/history?role=DEV&lane=2` | Up to 200 conversation summaries for that agent and caller, newest first. Omit `lane` for unnumbered history. Pass `before` with the last conversation UUID for the next page. |
| POST `/conversations/{id}/current` | Mark the caller’s chat as Current for its project, role and lane. Requires a numbered PLN, DEV or REV chat. Returns `{ok:true}`. |
| POST `/projects/{id}/new-chat` | Member. Send `{role,lane?}` when opening a draft. Use the selected open seat for PLN, DEV or REV. Omit the lane for ADM. Returns `{ok:true}` while the preceding chat with that agent prepares a handoff. |
| GET `/projects/{id}/members` | Admin roster including invitations and current members. |
| POST `/projects/{id}/members` | Admin only `{login,role:'admin'|'user'|'remove'}`. Creates an invitation or changes/revokes membership. |
| GET `/projects/{id}/team` | `{mode,seats}` for a member. |
| POST `/projects/{id}/team` | Admin only `{mode:'solo'|'small'|'large'}`. Opens seats, or drains the extra ones: running and queued turns finish, then the seat closes. Returns `{mode,seats}`. |
| POST `/invitations/{id}` | Invitee `{action:'join'|'decline'}`. |
| POST `/runs/{id}/cancel` | `{}` requests cancellation. |
| GET `/runs/{id}/leftovers/{leftover}` | Binary Git patch of what was still in a merged run's worktree when the server removed it, on the approved tree, for 30 days. `Run.leftovers` lists them as `{id,saved,count,size,at_ms,files:[{path,size,dropped}]}`. A `dropped` file is not in a patch. |
| GET `/runs/{id}/patch` | Cumulative Git patch for latest saved candidate. `?round=1` etc chooses an individual reviewed candidate (one-based). |
| GET `/runs/{id}/bundle` | Download the approved final candidate as `subfloor-{id}.bundle` when the full run has `git_handoff:true`. The branch `refs/heads/subfloor-reviewed` has the final round's tree and requires its base commit. No round selector or remote operation. Access requires the original operator and active project membership. See [Git instructions](delivery.md#take-an-approved-result-into-git). |
| GET `/outputs/{id}` | Authorized media/Markdown/HTML download with range support for media. Expired bytes return 410. |
| GET `/projects/{id}/outputs` | A page of the caller's live files in this project, with personal totals and upcoming expiry. |
| GET, POST `/server/limits` | Server owner: `files_gb`, `kept_gb` and `reserve` (percent, 50 to 100 in steps of 5). |
| GET `/server/analytics` | Server owner: token analytics over all projects. Query `project` (an ID, `devops` or `none`), `harness`, `model`, `days` (7) and `tz` (the reader's time zone, UTC). Returns `project_count`, `projects`, `harnesses`, `models`, `older`, `favorites`, `panels` (`features`, `specs`, `docs`: `total` and the newest five) and `sessions`, one per seat, chat, harness and day, with `started`, `ended` and `spans` in milliseconds. Chat titles are only the owner's own. `continuity` gives `follow_ups`, `continued`, `share` and `reasons` per day and harness. First turns, switches and compactions are excluded from the share. Compactions still appear by cause in `reasons`; with no eligible follow-ups, `share` is null. |
| POST `/server/defaults` | Server owner: `draft_prs?` and `team?` (`solo`, `small`, `large`) for all projects; null goes back to the suggested value, a field left out stays. `GET /state` gives everyone `server_defaults:{draft_prs,team,sources:{draft_prs,team,commands}}`. |
| GET, POST `/server/commands` | Server owner: `mode` (`approve`, `full`) for projects without their own; `POST {mode:null}` goes back to Approve for me. |
| POST `/runs/{id}/over-reserve` | The person who sent it lets this one turn or launch go over the usage reserve. |
| POST `/outputs/{id}/keep` | Preserve a finished private output or release an existing hold. |
| GET `/outputs/usage` | Host owner only. Aggregate bytes and ceilings across projects. |
| POST `/outputs/disk` | On-demand disk report for the local server owner. Include a project ID for the owner’s largest worktrees there. |

## Submit work and select models

`POST /api/projects/{id}/runs` returns `{id,conversation_id}`. With the optional request header `X-Subfloor-References: 1` the receipt also supplies known `work_ref` and `feature_ref` values. This only changes the response. The CLI writes labels to stderr and keeps the original JSON on stdout. `conversation_id:null` opens a new chat. Only DEV can Build or Sprint, and Sprint requires a Small or Large team. Solo has PLN chats for planning and can use independent REV and a concluding PLN on Build. Ask stays read-only. The separate ADM Manage action uses the same message transport with explicit setup authority. Linked scope of a new feature conversation is fixed for follow-ups. A request can include expected feature and environment revisions. The host checks these before launch.

```ts
type Lead = {provider:'codex'|'claude'|'opencode', model:string|null, effort:string|null}
type Fallback = Lead & {allow_unknown:boolean}
type BuildSlot = 'quick'|'medium'|'big'
type DeliveryPolicy = {
  review:boolean, repairs:0|1, live_drive:boolean, max_units:1..10, helpers:BuildSlot[]
}
type DeliveryDefaults = Record<BuildSlot,DeliveryPolicy> & {
  grant:string, sprint:DeliveryPolicy|null
}
type Selection = {
  workload:'question'|'quick'|'medium'|'big', provider?:Lead['provider'], model?:string|null,
  effort?:string|null, expected_provider?:Lead['provider'], expected?:Lead,
  expected_fallback?:Fallback|null, continue_from?:string
}
type RunRequest = {
  request_id?:string, conversation_id?:string|null, prompt:string, kind:Kind, role?:Role, lane?:number,
  feature_id?:string, selection?:Selection, reviewer?:Selection, planner?:Selection,
  setup?:boolean, starter?:string, files?:string[], spec_review?:{ document_id:string, revision:number },
  launch?:{project:string, user:string, grant:string,
           expected:DeliveryPolicy|null, override?:boolean, from_run?:string} |
          {use_current:true, drive?:boolean},
  sprint_go?:{number:number, user:string, from_run?:string} |
             {number:number, use_current:true},
  mixed_helpers?:{workload:'quick'|'medium'|'big',expected:Lead,expected_fallback:Fallback|null}[],
  live_drive?:boolean, repairs?:0|1, max_units?:1..10, yolo?:boolean,
  expected_environment_revision?:number, expected_plan_revision?:number,
  expected_scope?:{title:string, summary:string, criteria:string,
                   specs:Record<string,number>, blockers:Record<string,string>}
}
```

An optional `request_id` binds an assignment's full submitted options within the project and login. Exact retries return the original receipt. Conflicting content under the same ID returns 409. Retry the original request with its preserved selections. The browser keeps an in-memory retry action for lost responses. A new request intentionally authorizes new work. Prompts are capped at 32 KiB.

`starter` begins a new chat with a role's task: `start-spec`, `mini-sprint` or `start-sprint` for PLN, `ui-fix` for DEV (a Build), `data-leak-audit`, `ram-audit` or `test-audit` for REV, `flag-sweep` for ADM; `add-machine`, `set-up-project`, `admin-work` or `read-instructions` for ADM and a project admin. It adds a procedure or names a skill and grants nothing. The prompt can then be empty. Any other use returns 400.

Files: `PUT /api/projects/{id}/files?name=NAME` takes the raw bytes, up to 25 MB, and `POST /api/projects/{id}/files/path` takes `{path}` on the server's computer and answers `{missing:true, near?}` for a path your agents could not read. Both return `{id,name,bytes,kind,mime}` with `kind` `picture`, `text`, `pdf` or `raw`. Send the IDs as `files` with a run or a live update, which can then go without words; the run or input carries `files` and `unspoken:true`. `GET /api/files/{id}` returns the bytes to the chat's owner, `DELETE` takes back an unsent one. Unsent files go after seven days. `POST /api/conversations/{id}/close` deletes sent files and keeps their names (409 while work needs them). At a usage-limit fallback offer it instead pauses the turn and keeps the files, like **Close** below. A chat also closes automatically when it has no work, actions or unseen results left. A deleted file has `deleted:true` and its URL returns 410 to the owner. The next send reopens a closed chat in the same transaction. Older clients may still call `/reopen`.

Redlines: `PUT …/files?name=NAME&redline=true` marks a picture the person marked up, and its `files` entry then carries `redline:true`. `POST /api/files/{id}/spec {spec_id}` attaches a sent one to a current spec of an open feature (409 otherwise), and the entry carries `spec`. An attached redline stays when its chat closes, and the owner's turns on that spec's feature get it in their turn folder. It is deleted, with its bytes, when the spec is frozen, retired or deleted, or the feature is shipped or retired. A sprint's conclusion deletes it only when the feature has one current spec and no other build or sprint queued, running or waiting to resume; a mini-sprint's never does. PLN attaches with `redlines` (file names) when it saves a spec.

A reviewer requires a saved check. Reviewed assignments default to automatic repair (`repairs:1`); `0` stops at the first request for changes. Repairs repeat until REV approves, stalls or fails; after the delivery default `review_rounds` (5) without approval the run blocks with a question until `POST /runs/{id}/escalation`. `planner` requires a reviewer. On a Sprint it plans and concludes; on a Build (a mini-sprint) the prompt is the agreed spec, `delivery.agreed` is true and PLN only concludes, saving the spec and docs. Live drive requires a reviewer and a saved scenario; `repairs:0` runs it without automatic repair. `merge_approved` applies to a sprint or mini-sprint: `true` and `null` merge the finished pull request. Where `merge_deploys` is true (`merge_waits` in the project's `merge-settings`) they allow nothing. `false` keeps it for the person. Left out, nothing merges until someone allows it. `continues`, on a new planned Sprint, is the run of an earlier sprint of yours whose spec was wrong: that one stops and its landed units are kept (`delivery.linked`). `yolo` requires a reviewed Build or Sprint: steps decide instead of asking, the round-5 check-in continues automatically (recorded in `escalations` with `auto:true`), and before settling a `liberties` step checks the declared liberties into `delivery.liberties`. Earlier submissions without reviewer retain direct-DEV behavior. Legacy review-only Sprint calls without the new options preserve their check-first review behavior. See [delivery options](delivery.md).

`max_units` defaults to 1. A higher limit requires a full Team sprint with PLN and REV. The planner can choose one build or a dependency-ordered set of build and report units within the allowance. Build units run side by side, each as a `build` run of its own with its own review cycle, listed in the sprint's `unit_runs`. Approved ones land on the sprint's local branch; once all have, the sprint's own run checks, reviews and verifies the whole and opens its one PR. In a sprint from before `flow:2` each unit had its own PR, or without GitHub each unit takes one DEV turn in the same isolated candidate, one review cycle covers the combined result and the sprint authorizes at most `max_units + 3 + 2 * repairs` role turns.

Choose a lead by requesting role-specific workload, compatible overrides and optionally the expected resolved lead/fallback. An existing chat can send `continue_from` with the latest run ID and same workload to keep its selection. A mismatch requires rereading the conversation. Runs without a selection use the role's default models. The provider session identifier stays on the server. Handoff and compaction indicators are per turn. Prompts, accepted live updates and final answers from answered turns can be shared within the fixed 256 KiB history budget. `GET /conversations/{id}/context` and `POST /conversations/{id}/compact` cover [chat compaction](models.md#compact-a-long-chat). Native sessions resume when compatible.

- `GET /models` reads host lead defaults, recent usage and the operator's last provider readings. `POST /models/refresh {}` probes that operator's Codex account. It starts no model generation. The POST returns `{ok:true,family_refresh}`. GET includes the most recent explicit receipt or null. A receipt contains `checked_at`, `catalog_available`, `following`, `held` and `changed` with `{project,name,role,workload,slot,before,after,effort}` per update. It covers the caller's enrolled presets across current project grants. A quota probe at launch leaves the catalog and receipt alone.
- `POST /models/refresh {all:true}` also reads the operator's Claude Code model list and usage limits. OpenCode is left out. It returns `{ok:true,family_refresh,available,issues}`; the receipt is null if Codex could not check the presets. `available` contains `now` and the model listings it refreshed, in the same format as `GET /models/available`. `issues` contains `{provider,message}` for each provider that could not finish. Successful readings are saved even when another provider fails. Read current usage with `GET /models`.
- `GET /models/next?leads=<JSON>` answers which model would run now, for up to 64 `{primary,fallback}` as a launch sends them (`expected`, `expected_fallback`). It takes the same decision as a starting turn from the sign-ins and usage the host already knows: it starts nothing. With `&fresh=true`, sent when someone opens a chat or picks a role, a Codex or Claude Code reading older than three minutes is taken again in the background, one at a time, without a model turn. The answer does not wait for it: the caller's clients are told to read again. Each answer is `{lead,passed,stopped,again}`: `lead` the model that runs, or null; `passed` the ones before it as `{provider,model,effort,why:"full"|"signed_out"|"unavailable"|"unread",used?,until?}` (`until` unix seconds or null); `stopped` what the turn would say when none can run; `again` seconds until time alone can change the answer. A `primary` without a fallback is always the `lead`, with its problem in `passed`.
- `GET /models/available` returns `{now,claude,codex}` for the caller's own CLI profile. Each provider has `{status:"live"|"cached"|"fallback"|"unavailable",fetched_at,reason,default,models}`. `models` holds `{id,label,description?,efforts?}` as the harness reports them, `default` the CLI default (its `id` is the model it resolves to, if reported) or null, `fetched_at` unix seconds or null, and `reason` a fixed message or null. `cached` keeps the last good list after a failed read. `fallback` lists built-in Claude Code aliases when the CLI gave no list. Lists are cached per login for six hours or until the CLI binary changes. `POST /models/available {provider:"claude"|"codex"}` reads that CLI again and returns `{now,<provider>}`. Neither starts a model turn. A signed-out or missing CLI returns `unavailable`, not an error. See [model lists](models.md#where-model-lists-come-from).
- `GET /state`, `GET /connections` and `GET /models` also include `opencode`. This is null when disabled. It is `{status:"configured"|"unavailable",models:string[],providers:string[],legacy:boolean}`: `providers` are the OpenCode provider ids with a vault key of the signed-in person (built-in ids or OpenAI-compatible aliases), `models` the `provider/model` IDs listed on those keys (`configured` when there is at least one), and `legacy` whether the owner's plaintext `account.json` from before the vault awaits import (always false for members). When OpenCode cannot run on this server, `status` is `unavailable` with a fixed `message`. Use an explicit selection such as `{"workload":"quick","provider":"opencode","model":"office/fast"}`. Every role can use this route. ADM on Manage keeps the same read-only file tools. `GET /models/available` adds `efforts` to it: the levels OpenCode reports for each model, empty for a model without any. Select one listed model and optionally one of its efforts. See [manual configuration](models.md#configure-opencode).
- `GET /state` includes `role_defaults`: what each role runs on [without a saved preset](models.md#the-default-models). It is `{ready,roles:{ROLE:{lead,fallback}},connect}` for PLN, DEV, REV, ADM and OPS, or null with `SF_DEFAULT_LEADS=host`. `fallback` has the second model with `standard:true` and any later ones in `more`; `lead` is null while nothing in the row is usable, and `connect` says what to connect. `ready` is false until the lists were read once. `POST /projects/ID/presets {role,workload,reset:true}` drops a saved preset.
- `POST /projects/{id}/presets` uses `{role,workload,provider,model,effort,fallback?:Fallback|null,follow_latest?:boolean}` to save the authenticated member's per-project preset. `fallback.more` lists further fallbacks in order, from any provider. To enroll or edit a [followed model](models.md#follow-the-latest-compatible-model), include `preview` with the inspected choices and `follow_latest` on the top-level preset. It applies to the Codex primary or the Codex alternate. `continue_from` refers to previous chat selection, while a new workload uses the current preset. Reserve routing takes place before authorized model dispatch. See [models](models.md) for unknown and stale readings.
- `GET /state` lists in `presets` what each role and workload runs on in the selected project: its own preset, else your global one, which carries `source:"global"`. `global_presets` are yours for every project without its own. `POST /defaults/presets {role,workload,provider,model,effort,fallback?,reset?}` saves or, with `reset:true`, drops one; they don't follow releases.
- `POST /projects/{id}/presets/fill` takes `{preview:{project,user,presets},additions}`. Use `project_id`, `user` and `presets` from the last state as the preview, without the global ones. The additions must cover exactly the role and workload combinations with neither a project nor a global preset. The host checks membership, rejects a changed preview with 409 and inserts all new choices atomically. New fallbacks require `allow_unknown:false`. Added choices start with following off. The response is `{added:number}`, including zero on exact replay. The single-preset endpoint also accepts `preview` to guard the edited slot against concurrent changes.

### Personal delivery settings

`GET /api/state` includes `delivery_defaults` for the caller's membership in the selected project, null without one, and `global_delivery` for every project without its own. Both are `{quick,medium,big,sprint,review_rounds,sources}`; `sources` says of each part `project`, `global` or `suggested`. Suggested is direct DEV, zero repairs, no Live drive, one unit and an empty helper list for each Build slot, a null `sprint` and 5 `review_rounds`. A saved sprint uses PLN and REV and can authorize up to ten DEV units. `review_rounds` (1–20) sets how many review rounds without approval pass before you are asked. A saved Quick or Medium preference applies to its own workload, including when another client connects. A saved policy with `live_drive:true` requires review. The CLI's one-off `--live-drive` keeps the saved repair choice.

Use `POST /api/projects/{id}/delivery-defaults` with `{project,user,expected,defaults}`. `expected` is `delivery_defaults` as read, with its `grant`, an opaque membership identifier. `defaults` holds only the parts the project sets itself, out of `quick`, `medium`, `big`, `sprint` and `review_rounds`; a part left out follows the global or suggested value. `POST /api/defaults/delivery` with `{user,expected,defaults}` does the same for `global_delivery`. A successful response is `{ok:true}`. An identical retry is safe. A concurrent change can return 409. Save only intentional defaults. Picking a model for this conversation, removing a review for one Build or answering a question leaves this endpoint untouched.

For a linked launch form, send `expected_scope` instead of `expected_plan_revision`: the saved feature text, active spec IDs mapped to revisions and unshipped blocker IDs mapped to titles. The host checks these values at submission. A mismatch returns 409. Flags do not invalidate this preview. Other callers that send a plan revision still check the whole plan.

For browser submissions, send `launch` alongside the ordinary work options and a fresh `request_id`. Include the actual role, each selected role's lead and fallback preview, and the appropriate environment and plan revisions. Send `launch.expected` with the original selected policy, including null for Ask or an untouched sprint. For an existing conversation, include `launch.from_run` with its most recent idle run. The separate source chat for a numbered feature is bound by `sprint_go.from_run`. A one-off delivery change sets `launch.override:true`. The host still checks the preview, role access, current model choices, scope and dev requirements. A supplied helper list authorizes those choices for the assignment only. A changed draft needs a fresh submission. Retry a lost receipt with its original payload.

The local CLI can use `launch:{use_current:true}` on a new Build or numbered sprint to resolve current personal settings during admission. A sprint can additionally set `drive` explicitly. Requests without `launch` keep their previous behavior. Admin setup, special review and planning requests and automatic work use their own explicit controls.

### Manage project dev setup

Send a goal to the [project's ADM](admin.md#give-adm-a-setup-goal) with `kind:"ask"`, an explicit `request_id` and either `role:"ADM"` or an existing ADM conversation. For a project admin the server binds the initiating membership grant on enqueue, and the turn can run setup operations, one after another, until the goal is done. Without a `request_id`, for a member, and for a turn the host or another role started, ADM answers and runs none. A change of role or removal and rejoining invalidates the grant. `setup:true` from older clients is accepted: it adds nothing except a 403 when the sender isn't an admin. In a conversation or turn, `setup` is true when the reply holds a host receipt. A lost acknowledgment uses the same retry protocol as ordinary chat.

A fresh inventory and one-use turn identity bound the available actions. The agent runs one operation at a time with `sc ops` and gets the host's receipt in the same turn. The host checks each one independently of the model. An answer has no effects. The setup path can register and attach an authorized target for an owner, test proposed checks and packs on committed HEAD and save settings only after success. The result uses the ordinary turn status, answer and progress fields. Partial receipts are retained. A client cannot supply an operation object to the chat API to bypass authorization or use the agent as a general host shell.

### Server DevOps

The [owner's OPS conversation](admin.md#give-devops-a-server-goal) is independent of projects. It uses the same queue and has no repository. The owner can use it with an empty project list.

An admin of a project who does not own the server uses the same routes with `project` (query on GET, field on POST): the [project's own DevOps](admin.md#devops-for-project-admins). Without `project` only the owner is served; the owner does not pass one. `save_choice` is refused there. Admin access is checked on every request, and a turn ends when the role does.

- `GET /api/ops` returns the default `choice` for new chats (with `standard:true` and its `fallback` while it is DevOps's [default model](models.md#the-default-models), null when none is usable), conversation summaries, selected `conversation_id` and recent `turns`. A turn's `started_by` is `owner` (the person), `message`, `box` or `request`. Each summary carries the `status` of its latest turn and `question`, true while that turn waits on the owner. Select a conversation by query parameter `conversation_id`. Add `before` with a run UUID to request older turns.
- `POST /api/ops/runs` takes `{prompt,request_id,conversation_id?,choice?,save_choice?,expected_choice?,expected_default?}` and returns `{id,conversation_id}`. A choice has `provider` set to `codex`, `claude` or `opencode`, optional `model` (required for OpenCode) and `effort`. `standard:true` in its place goes back to the default models. An existing chat continues its last lead. A supplied choice overrides it. Only `save_choice:true` changes the default for new chats; with `standard:true` it drops the saved one. The expectation fields protect the choices shown by a client. Reuse an identical submission with the original request UUID after a lost response.
- `GET /api/trust` (owner only) returns `{devices}`: machine connections DevOps proposed or the owner approved, with `id`, `name`, `platform`, `address`, `account`, `fingerprint` and `state` (`pending` or `approved`). `POST /api/trust/{id}` (owner only) takes `{action:"approve",fingerprint}` with the fingerprint shown, `{action:"decline"}` or `{action:"remove"}`. Approve reads the machine's tag and host key again and answers 409 when either changed.
- `POST /api/runs/{id}/cancel` uses the ordinary cancellation path. OPS has no project conversation entry, steering channel or live model text. Follow the run status and read the returned answer and operation receipts.

### Launch a numbered feature

Each card in `GET /api/projects/{id}/plan` has a stable, positive `number` within this project. See [Start a sprint from chat](delivery.md#start-a-sprint-from-chat). Only a structured `sprint_go` submission starts this action. The host builds the request from the saved title, summary and criteria. It never interprets Ask text as a command.

Use a fresh `request_id`, `kind:"sprint"`, `role:"DEV"`, `conversation_id:null` and `prompt:""`. A browser preview binds the number and feature UUID, user from state, project plan and environment revisions and the three expected big workload selections. Include `from_run` for the latest run in an idle source chat. Send each displayed allowance and the [personal launch policy](#personal-delivery-settings). Earlier clients omitting `launch` specify `repairs:1`, one unit and optional `live_drive`. The CLI variant uses the current choices in the same transaction. Omit the feature UUID, revisions and role selections with `use_current:true`. A fresh request for a feature with an active sprint is rejected. An exact retry with the same request ID returns the existing receipt.

### Subagent assignments and advice presets

For a Build or an Ask of any role, on any harness, include `request_id` and one to three distinct `mixed_helpers` slots. Each choice must match a saved DEV preset in the same project and login, fallback included. Omit the field for ordinary work.

On Codex, `context_stats.codex_presets` lists the workload names registered with the thread, not permission to use them. For an older thread without this field, only the workloads in its previous `mixed_helpers.choices` were registered. Other presets need a new chat.

The operator’s run includes `mixed_helpers:{choices,calls}` for direct assignments and preset consultations. Direct assignments have workload `read` or `edit` and need no saved choices. A call reports `workload,phase,status,provider,model,effort,reason,input_tokens,output_tokens` and, when reported, the resolved model in `resolved`. Its phase is `lead`, `repair` or `repair2`. Status is `queued`, `running`, `complete`, `held`, `failed` or `cancelled`. Receipts omit the question and reply.

A run, conversation preview or agent’s active work can include `subagents`, the positive count currently executing. The originating chat includes work on an agreed mini. The mini keeps a separate result link and contributes no numbered developer or reviewer assignment. See [subagents and independent review](models.md#subagents-and-independent-review).

## Questions

`GET /api/questions` returns `{questions}`: this operator's open questions, and those settled in the last day. `?project=ID` or `?ops=true` narrows it.

```ts
type Question = {
  id:string, number:number, version:number, project_id?:string, project_name?:string, role:Role, conversation_id?:string, chat?:string,
  run_id?:string, list:number, position:number, topic:string, question:string, was?:string,
  options:{label:string,description?:string,recommended?:boolean}[],
  status:'open'|'answered'|'deferred'|'withdrawn', choice?:number, comment?:string, handed_back?:boolean,
  reason?:string, missed?:boolean, flag?:{id:string,number:number,resolved:boolean}, delivered?:boolean,
  created_ms:number, closed_ms?:number
}
```

`POST /api/questions/submit` takes `{id,conversation?,answers,defer?}`. `id` is a fresh client UUID; the same submission again changes nothing. An answer is `{id,version,choice?,comment?}` with a zero-based choice, or `{id,version,agent:true,comment?}` to hand it back. `defer` is a list of `{id,version,comment?}`. `version` is the one the person saw; it goes up when the agent rewrites the question or its choices. If one differs, the reply is 409 and nothing is saved: read the questions again. `conversation` is the chat the operator is in. A question that is settled already returns 409, someone else's 404. The reply has the settled `questions`. A deferred question can still be answered, which resolves its flag. Display the text as plain text.

A run carries `asked:{count,open}` for what it asked and `answers:[{id,place,delivered,created_ms,items}]` for what was sent back to it. `place` is `live`, `woke` or `read`. `GET /check-in` adds `asked`, one entry for each chat with open questions.

`GET /api/held` lists stopped commands that wait for this operator while the agent holds. `POST /api/runs/{id}/held/{batch}` takes `{id,answers:[{choices:[n],text:""}]}` with the index of **Allow**, **Deny** or, where offered, **Always allow in this project**, or `{id,skip:true}`.

## Live steering and reviewed delivery

`POST /runs/{id}/steer` takes `{id,body,files?,stage?,round?,unit?}` with a client-generated UUID. For integrated DEV updates, stage is `development` or `repair` and the one-based round identifies the candidate (first build is 1). During a split build, include the current `active_unit` ID as `unit` when an editing turn has input open. Report units are read-only. Omit the unit during repair. From the second repair on, a repair update requires its round. Supply stage and round from the currently open run to reject a stale intent. After a lost HTTP response, repeat the same ID, body and ordered file IDs to retrieve the current receipt, even after input closes. Changing the body or attachments under that ID returns 409. Each run allows up to 64 updates, with up to 16 KiB per update and 64 KiB total. The initial result is `pending`. After a model switch, the same DEV stage and round accept input when DEV resumes. A closed or unsupported stage returns 409 for a new update. With `X-Subfloor-References: 1` a unit-specific receipt can include `unit_ref` with `number` and `title`, including on a retry. The CLI writes the unit label to stderr.

A `pending` update is queued for this run. It stays queued while Claude Code or OpenCode interrupts the current answer. A `sending` update is being dispatched and awaits acknowledgement. Only `accepted` updates enter history and review. An update the final answer cannot have seen (sent too late, refused by the provider, or without a receipt) goes back to `pending` and opens one more turn in the same session. The finished answer stays in `answer`, above the new one, and what the agent marked with `sc` stays marked. A run that ends before dispatch gives `missed`. If the run ends while an update awaits acknowledgement, or the turn that brings it fails, the receipt is `unconfirmed`: a question run still completes with its answer and says so in `progress`, but the host does nothing that answer asked for (a release's live drive ends `blocked`), and editing work stops as `blocked` with a `question`. Check the reply before resending. Restart can recover queued input for the same turn. It never automatically retries an unconfirmed update.

With Jev configured, REV can make a case for keeping or consolidating additions Jev questions in the build or latest repair. From review round 3, Jev can also advise on timing for high and medium findings. Both use a single follow-up REV turn. Only the final assessment supplies findings and flags. This adds no round and changes no approval or check-in rule.

`POST /runs/{id}/escalation` takes `{choice,round}` from the run's owner while it waits after `round` review rounds without approval (`delivery.stage:"escalated"`, the question in `question`, details in the last `delivery.escalations` entry). `go` requeues the same run to repair from the saved candidate and asks again 3 rounds later; `stop` ends it as `changes_requested`; `rewrite`, only when the entry has `rewrite:true`, cancels it and returns `{feature_id,round,objections,sprint}` for a PLN chat. When the entry has a `step` (`review`, `verify`, `plan` or `conclude`), that step ended twice without a mark: `again` repeats it, `accept`, only when the entry has `accept:true`, goes on with what is there, and `stop` ends the work. Nothing expires the wait. A stale round or an answered question returns 409.

`POST /runs/{id}/card` takes `{choice:"ship"|"keep"}` from the run's owner while its approved work finished the spec of its Roadmap card in a project without releases and waits for a word on it; otherwise 409. Runs carry `card:{state:"shipped"|"asked"|"built"|"kept"|"left",feature,left?,release?,waits?,pull_request?}` once they settled a card; `built` waits for the next release, `waits:{text,url?,run_id?,conversation_id?}` says what still keeps it out of that, with the chat only for its owner, `release` is the version that has this work, and `pull_request` is present while it is open. `GET /check-in` adds `cards` with those still asked, and a plan's feature has `delivered:{left?,built?,waits?}` while delivered work leaves it open, and `release:{version,parts}` once a release has work of it, `parts` being the titles of the specs in there. It adds `launches` with launch forms that wait to be seen; `POST /runs/{id}/launch-seen {}` marks one seen by its owner.

`POST /runs/{id}/route` takes `{role,unit?,provider,model,effort?,now?}` from the owner of reviewed work that is queued, running or waiting (`limited` or `escalated`). `role` is `PLN`, `DEV` or `REV`; `unit` (1–10) only with `DEV`. `provider` is `claude`, `codex` or `opencode`, and `model` and `effort` must be in that provider's current `GET /models/available` list. For `opencode` the list is `opencode.models`, the models on your own vault keys for the run's project; it takes the `DEV` seat only, with an `effort` from `opencode.efforts` or none, and a read-only report unit stays on the preset. The pick applies from the seat's next step for the rest of the work and outranks a planner's pick and the preset. With `now:true` and that seat's step running, the step stops and continues on the pick in the same checkout. The reply is `{ok,stopping}`. A finished run returns 409. Maintenance work keeps its lead.

`POST /runs/{id}/command` answers a command held for its owner: `{allow,always?}`. With `always`, that exact command is no longer held for them in the project. `GET /projects/{id}/allowed-commands` lists theirs as `[{id,command}]`; `POST /projects/{id}/allowed-commands/{command id}/remove {}` takes one back.

`POST /runs/{id}/hold` takes `{paused,unit?}` from the owner of unfinished reviewed work and returns `{ok,paused}`. A running step finishes and the next one waits; `Run.on_hold` says so. `unit` pauses one unit of a sprint whose units run side by side (`unit_runs[].paused`). Merges already allowed can still go through. Use `POST /runs/{id}/merges` with `{allow:false}` for the separate sprint merge permission.

`POST /runs/{id}/skip` takes `{unit}` from the owner of a sprint whose units run side by side: it goes on without that unit and what needs it, and returns `{ok,units}`, the units left out.

A step at a usage limit with no usable fallback blocks with `delivery.stage:"limited"`, the line in `question` and `delivery.paused` `{seat,unit?,step,round,lead,provider,reset_at?,choice?}`. `POST /runs/{id}/limit` takes `{choice:"continue",pick:{provider,model,effort?}}`, with the same rules as a route pick for the paused seat, which requeues it on the pick, or `{choice:"wait"}`. Either way it resumes by itself once `reset_at` passes, or tries again with growing gaps when none is known. A run that moves on, or is about to, shows `delivery.stage:"continuing"`. Each round, unit and planner step records `route_reason`, which includes `fallback after limit`, `switched by you` or `switched by planner`.

An Ask, unreviewed Build or DevOps request from the person pauses at a usage limit: `blocked` with `limited:{provider,reset_at,offer?}` and `resume_ms`. When a fallback is available, **Continue** sends `{choice:"continue",pick:limited.offer}` to the same endpoint. **Close** sends `{choice:"close"}`. It clears the offer and timer, leaves the run blocked with `limited.choice:"close"`, and closes the chat without removing sent files. DevOps pauses without closing its chat. Only a new message continues the conversation, in the same compatible session. With no click, the turn retries on its own model at the reset, or at increasing intervals if the reset is unknown. A manual pick of the same provider and model resumes the session without a switch. A new message or cancellation ends the wait. Host-started turns use their fallback automatically.

A run that went on after a break has `resume`: `restart`, `sleep`, `limit` or `switch`. Background jobs and research have `restarts`, the times they started over.

```ts
type LiveInput = {
  id:string, body:string, stage?:'development'|'repair'|null, round?:number|null, unit?:number|null,
  provider?:Lead['provider']|null, status:'pending'|'sending'|'accepted'|'missed'|'unconfirmed',
  created_at:string, accepted_at:string|null
}
type Finding = {severity:'high'|'medium'|'low',title:string,body:string}
type DriveReceipt = {
  passed:boolean, log?:string, omitted:boolean,
  proofs:{id:string,name:string,kind:string,sha256:string}[]
}
type Round = {
  developer?:Lead, dev_route_reason?:string|null, base:string, tree:string, has_patch?:boolean,
  binary_omitted?:boolean, check:'pending'|'passed'|'failed'|'blocked', verification?:string,
  drive?:DriveReceipt|null, reviewer?:Lead|null, route_reason?:string|null,
  verdict?:'approved'|'changes_requested'|'inconclusive'|'stalled'|'failed',
  findings?:Finding[], flags?:string[], evidence?:string, gaps?:string,
  // The default branch moved and made this round. carried: REV's approval of that round (from 1) stands.
  // checked: the passing check of that round stands, and `checks` holds its receipts with the tree they ran on.
  // sprint: the sprint branch made it, for a unit that shares files with one that landed first.
  // answered: nothing came in, the person answered a question after the approval and REV looks again.
  sync?:{conflicts?:string[], both?:string[], resolved?:boolean, carried?:number, checked?:number, sprint?:boolean, answered?:boolean},
  // Whether each failed check failed without the change too, and REV's word that it does not come from it.
  before?:{label:string, red:boolean}[], unrelated?:{title:string, why:string},
  // What was seen when the approved tree was used, before its merge.
  verified?:{lead:Lead, route_reason?:string|null, machines?:string[], summary:string,
    criteria:{criterion:string, result:'seen'|'failed'|'production'|'not_verified', note?:string}[]}
}
// Run.unit_runs, on a sprint whose units run side by side. Its delivery has parallel:true
// until every unit landed, then branch: the sprint branch, and merged: the commit of its merge.
// A unit's run has delivery.part. left_out: the person went on without it.
type UnitRun = {
  unit:number, order:number, title:string, kind:'build'|'report', state:'pending'|'active'|'done'|'stopped',
  waits?:string, left_out?:boolean, started_ms?:number, ended_ms?:number, run?:string, conversation_id?:string,
  status?:Run['status'], stage?:Delivery['stage'], progress?:string, question?:string, rounds?:number,
  check?:Round['check'], verdict?:Round['verdict'], seat?:string, lane?:number, lead?:Lead
}
type WorkUnit = {
  id:number, order:number, kind:'build'|'report', title:string, task?:string, verify?:string, requires:number[],
  state:'pending'|'active'|'done'|'stopped', developer?:Lead|null, route_reason?:string|null,
  before?:string|null, after?:string|null, summary?:string|null, resumed?:boolean,
  started_ms?:number|null, ended_ms?:number|null
}
type Delivery = {
  stage:'planning'|'development'|'checking'|'driving'|'review'|'repair'|'concluding'|
        'approved'|'changes_requested'|'blocked'|'stalled'|'failed'|'concluded'|'escalated'|'resuming'|
        'limited'|'continuing'|'liberties'|'verifying'|'merging'|'correcting',
  paused?:LimitPause|null,
  yolo?:boolean, liberties?:{checked:boolean, skipped?:string, checker?:Lead,
    items:{what:string, where?:string, why?:string, by:string, note?:string,
           mark:'confirmed'|'not_found'|'undeclared'|'unchecked'|'host'}[]}|null,
  repairs?:0|1|2, review_rounds?:number, continued_after?:number, escalations?:Escalation[], legacy?:boolean, scope?:string, live_drive?:string|null,
  max_units?:number, active_unit?:number|null, units?:WorkUnit[],
  flow?:2, parallel?:boolean, branch?:string, merged?:string,
  linked?:{run:string, number:number, tip:string, units:{title:string, summary?:string}[]}, part?:{sprint:string, unit:number, of:number},
  reviewer:Lead, fallback:Fallback|null, repairer:Lead|null, repair_route_reason:string|null,
  planner?:Lead|null, planner_fallback?:Fallback|null, rounds:Round[],
  plan?:{planner:Lead, route_reason?:string|null, tree:string, feasible:boolean, spec?:string,
         reason?:string, estimate_minutes?:[number,number]}|null,
  conclusion?:{planner:Lead, route_reason?:string|null, summary?:string, spec_id:string,doc_id:string}|null
}
```

Use terminal `Run.status` as well as `delivery.stage` and the final round's actual check, drive and verdict before labeling a result. An earlier green round cannot represent approval of a later changed tree. A verified sprint or mini-sprint has a private HTML report once PLN concludes it and saves the governing spec and guide. `GET /runs/{id}/report` serves private printable HTML. `?download=true` returns a standalone attachment with unexpired, attested round media embedded. Private work membership and author are checked on each open. Stalled, failed and incomplete results remain inspectable through Review. A changed target or later worktree has warnings. Old reports retain their original evidence and links when accessible. See [delivery](delivery.md#inspect-and-close).

## Private progress and timing

`server_ms` anchors the client display clock. Timestamps use epoch milliseconds. Durations use seconds except for `wait_ms`, the elapsed milliseconds spent waiting for a live answer since that run, step or forecast began. UI steps count finished durable phases, including attempts added on repair. A `done` phase means it ended. Consult the delivery and run status for outcome. The clock stops at finish and excludes queue time. While queued, `ahead` counts the running turn or integrated check plus earlier work in both queues. The server orders by creation time and ID. An exact tie between a turn and a check puts the check first. Outside the queue `ahead` is null. A stopped/restarted run can have incomplete timestamps. `initial` and `planner` forecasts preserve their original origin and range for calibration. `refined` is a newer comparable-stage forecast. A later forecast cannot overwrite the original. `mixed_routes` marks a broader model-route sample. See [timing](delivery.md#progress-and-private-timing).

During a pending question, `waiting_at_ms` records the snapshot through which the server counted the wait. `waiting_until_ms` caps any client-side extension at expiry. Keep the original estimate. Add waiting time to its projected finish. The run deadline stays fixed.

```ts
type Forecast = {at_ms:number,wait_ms?:number,low_seconds:number,high_seconds:number,samples:number,
  mixed_routes:boolean,actual_seconds:number|null,result:'early'|'within'|'late'|null}
type Step = {stage:'planning'|'development'|'checking'|'driving'|'review'|'repair'|'concluding'|'jobs'|'followup',
  round:number,unit?:number,kind?:'build'|'report',state:'done'|'active'|'pending'|'stopped'|'skipped',
  started_ms:number|null,ended_ms:number|null,wait_ms?:number}
type Timing = {queued_ms:number,started_ms:number|null,ended_ms:number|null,interrupted:boolean,
  wait_ms?:number,waiting_at_ms?:number,waiting_until_ms?:number,
  ahead:number|null,steps:Step[],samples:number,mixed_routes:boolean,last_seconds:number|null,
  initial:Forecast|null,planner:Forecast|null,refined:Forecast|null}
```

`GET /projects/{id}/timing` returns `{runs:TimedRun[]}` with up to 50 most recent eligible successes of each kind. Each row has `id`, `conversation_id`, `kind`, `workload`, `title`, `started_ms`, `ended_ms`, `seconds`, `initial`, `planner` and optional `wait_ms`, `work_ref`, `feature_ref`. Both `seconds` and forecast `actual_seconds` exclude answer waits after their respective origins. It uses the authenticated operator and selected project. The sampling excludes queue wait, cancelled/failed/stalled/interrupted work, separate continuations and missing timestamps. Samples and calibration cannot be read across memberships or from someone else's private work.

## Shared project records and environment

The following paths are relative to `/api/projects/{id}`. Project members can read and edit planning records according to role. A decision belongs to the member who made it, and only an imported proposal is accepted by an admin. Create a record without an ID or revision. For updates submit both and the edited record. Source types in the checkout are `web/src/planning.ts` and `web/src/environments.ts`. Frozen specs stay read-only, with editable successor drafts created as new records.

A Team member can start a fresh read-only consultation with `POST /runs` under this project. Send `kind:"ask"`, `role:"REV"`, an empty `prompt`, a `request_id`, the usual REV `selection` and `spec_review:{document_id, revision}`. Omit conversation and feature IDs. The server reads the exact saved, editable active spec. A very long one reaches REV as a file. Changed or inactive records are rejected. The original turn's `spec_review` marker points at the private review snapshot. Its source revision and reply stay readable after ordinary history pruning. Later replies use ordinary chat. This consultation has no effect on a delivery verdict.

| Method and path | Behavior |
| --- | --- |
| GET `/plan` | Streams, features, documents and flags plus private feature run references for the caller. `changed_by` names who changed a record last, with ` via ROLE` for an agent in their chat. It is null for a project's sole member and when nobody was recorded. |
| GET `/docs/{doc_id}` | Single document including the body, freeze and retirement metadata and `changed_by`. Each prior revision has its own. |
| POST `/docs` | Save Markdown up to 1 MiB. Send the current revision when editing. An unchanged save preserves the revision. Frozen records reject edits. |
| GET `/docs/{doc_id}/history` | `{number,revision,history}` returns the current revision and prior metadata newest first, up to 20 previous saves and 4 MiB of previous bodies. |
| GET `/docs/{doc_id}/history/{revision}` | Shared prior revision with body. Restore through an ordinary new save using the latest revision. |
| GET `/docs/{doc_id}/reviews` | Current revision and up to 50 spec review attempts by the current operator, newest first. |
| GET `/spec-reviews/{run_id}` | The operator’s exact reviewed version and answer, with the current revision when available. |
| POST `/features` | Save a card including blockers and decision links. The server rejects cycles. A decision recorded from chat belongs to a stream, not to cards, and is refused here. |
| POST `/flags` | Create, update, resolve or reopen an issue. `priority` is `high`, `medium` or `low`, `next_up` is `you`, `agent` or `outside`, and `stream_id` files a flag without a feature. Each one left out stays as it is (`medium`, `agent` and no stream for a new flag). `/plan` adds `reported`: `fixed`, `duplicate` or null. |
| POST `/streams` | Save a stream with name and purpose. |
| POST `/split` | Parent ID and children with name, purpose and feature ID array under `features`. Transaction moves every card once. |
| GET `/stream-splits/{run_id}` | The requesting operator’s planning result with `stream_id,number,name,stale,children`. A null draft leaves the recommendation in chat. |
| GET `/rules` | `{rules:[{id,body,proposed,changed_by,changed_at}]}`. `changed_by` is null for a project's sole member. |
| POST `/rules` | Admin: `{id?,body}` adds a [project rule](workspace.md#project-rules) or replaces its text, up to 4 KiB. The ID of a proposal accepts it. |
| POST `/rules/{rule_id}/remove` | Admin: `{}` removes a rule or dismisses a proposal. |
| GET `/instruction-files` | Admin: `{files:[name]}`, the repository's own instruction files nobody has gone through yet. |
| POST `/instruction-files/sorted` | Admin: `{}` says the instruction files need no more reading. |
| POST `/decisions` | A direct write by API or CLI (`sf decide`): `{body,supersedes?}`, up to 4 KiB. It is the caller's own decision, in force at once, for any member. `supersedes` names one of the caller's own decisions in force, which it replaces in the same place; another member's returns 403. A body over 280 characters or one line is a [long record](workspace.md#long-records). Returns `{ok,id,number,title}`. |
| POST `/decisions/accept` | Admin only, for proposals from a v1 import. `{ids}` accepts 1–500, each in its own savepoint. Returns `{ok,accepted:[id],skipped:[{id,error}]}`. A stale proposal or one from another project is skipped. |
| GET `/entries/retired` | The caller's own decisions and preferences that are no longer in force, newest first, up to 500 of each: `{decisions,preferences}`. Each says `retired_why` and `replaced_by`. |
| GET or POST `/skills` | Read catalog or save an admin-authored skill with trigger, audience and `roles` (PLN, DEV, REV, ADM; empty is every role; left out, an edit keeps them). Built-ins are read-only. |
| GET `/admin/overview` | Admin-only [local inventory](admin.md). |
| GET `/environments` | Attached environments with revision, availability observation, verify, named_checks, live_drive, active, packs, pack_versions, revit_year, readiness, paused, pause_note and catalog. |
| POST `/environments` | Register/attach (server owner), configure/detach (project admin). See actions below. |
| POST `/environments/{machine_id}/check` | `{}` refreshes the selected machine observation. |
| POST `/environments/{machine_id}/test` | `{pack,revision,machine_revision}` runs one built-in setup check for an enabled pack. Use the project's current settings revision. An occupied, paused or changed target can return 409. |

To request a split suggestion in Team, send `POST /runs` under the project with `kind:"ask"`, `role:"PLN"`, empty `prompt`, a UUID `request_id`, PLN `selection`, `expected_plan_revision` and `stream_split:{stream_id}`. Check the original run’s `stream_split.proposed` before opening the draft. Confirm the edited proposal through `POST /split` with `proposal_run_id` set to the original run UUID. A changed stream or changed card can invalidate the draft. A manual split requires no prior model call.

Environment mutations use `{action:'register',machine:Registration}`, `{action:'attach',id}`, `{action:'detach',id,revision}` or `{action:'configure',id,revision,verify,named_checks?,live_drive?,packs,activate,revit_year?,update_pack?}`. Machine registration includes `name`, `platform`, `address` (the device's Tailscale name or tailnet IP; any other address is refused) and `runner` (SSH alias). Every machine is a tailnet device: `kind` may be omitted and only accepts `tailscale`. Active settings change the project's environment revision. Omitted `live_drive` preserves existing settings. Saved check and scenario each have an 8 KiB text limit. `GET /api/machines` lists the owner-only fleet and bindings. `POST /api/machines/{id}` changes it with `{registration,revision,remove}`. `POST /api/machines/{id}/check {}` probes it. See [Admin](admin.md).

Token vault endpoints work on the caller's own entries: the server owner's, or a project member's own. Another person's entry is a 404, for the owner and admins too, and a login in no project gets 403. Members can create `openai`, `anthropic`, `deepseek`, `ollama-cloud`, `openai-compatible`, `brave` and `tavily` entries, also in a project they are in, and create, edit, rotate, test and delete them over Serve; their `openai-compatible` `base_url` must be HTTPS at a public address, checked again at every connection, and cannot be changed later. Reset, import and reveal are the owner's. The loopback rules below are for the owner's entries. `GET /api/vault[?project=ID]` returns `{state:"empty"|"ready"|"locked",lock,message,local,manage,entries,kinds}`; `manage` is whether the caller may delete entries and add `openai-compatible` ones from here, `kinds` lists what they may add; each kind and entry has `key_page` (`{at,url}`, the provider's page for its keys, or null); `lock` is null or `missing`, `not_private` or `different_key`, and `message` is the fixed remedy for it for global entries or one project's entries. Entries carry metadata only (`id,name,kind,project_id,alias,base_url,models,hint,fingerprint,note,expires_at,rotate_days,rotate_due,version,revision,locked,integrated,revealable,previous_hint,check_status,checked_at` and timestamps), never a value. `POST /api/vault/entries {name,kind,value,project_id?,note?,expires_at?,rotate_days?,models?,alias?,base_url?}` creates an entry (`openai-compatible` with `alias` and `base_url` is loopback-only). `POST /api/vault/entries/{id}/rotate {value,version,rotate_days?}` replaces the value and returns 409 for a stale `version`. `POST /api/vault/entries/{id} {revision,name?,note?,expires_at?,rotate_days?,models?,base_url?}` edits metadata, returns `{revision}` and answers 409 for a stale `revision` (any edit, rotate or reset moves it; `version` changes only on rotate); `expires_at` is a `YYYY-MM-DD` date and `""` clears it. `rotate_days` (1–3650, 0 for none) reminds that many days after the last rotation: `rotate_due` is then true. A `base_url` change (loopback only) re-seals the stored values and clears the check result. `POST /api/vault/entries/{id}/test {}` (also over Serve) checks the stored key with one GET from the daemon (8 s, no redirects: `/models` on the AI provider's base, GitHub `/user`, Cloudflare `/user/tokens/verify`, TypeSafe `/v1/models`, Tavily `/usage`, Brave one `web/search?q=subfloor&count=1`) and returns only `{check_status:"ok"|"rejected"|"unreachable"|"unsupported",checked_at}`; 2xx is `ok`, 401/403 (and Brave's 422) `rejected`, anything else `unreachable`, `custom` `unsupported`. `brave`, `tavily` and `typesafe` entries are global only (a project-scoped create returns 400). It is stored on the entry, recorded as a `test` audit event, cleared by a rotate, and answers 409 if the entry was rotated meanwhile. Loopback only: `POST /api/vault/entries/{id}/reveal {}` returns `{value}` for `custom` and `cloudflare` entries, `POST /api/vault/entries/{id}/delete {version}` and `POST /api/vault/reset {confirm:"reset"}`, which returns `{state,kept}` with the file name the previous key file was kept under (`vault.key.<time>.old`), or null. A locked vault, or an entry whose value a key reset dropped, returns 409 with a fixed message. `GET /api/vault/import` returns `{found}`: whether the owner's legacy plaintext OpenCode key file exists. `POST /api/vault/import {}` (loopback only, audited as `import`) moves that file into the vault and deletes it: a built-in kind when its provider is that kind's id at its canonical base URL, otherwise `openai-compatible` with the file's provider as `alias`, keeping `models`. It returns `{id,kind,provider,deleted,message}` with a fixed reminder to rotate the key; 404 without a file, 409 when the vault already has that kind and alias (the file is kept), and fixed 400/409 messages for a file it cannot use. The key is never returned or logged. Members' files are never read. See [token vault](workspace.md#token-vault).

`GET /api/research/settings` (any signed-in login) returns `{backend,revision,options:[{id,label,key,key_page}],ready,message?}`. `backend` is `native`, `ollama`, `brave` or `tavily`; `options` lists them in that order, and `key` is `present`, `missing` or `rejected` for the caller's own global vault entry (`ollama-cloud`, `brave`, `tavily`; null for `native`). `ready` is false with a fixed `message` when the chosen client's key is missing, rejected or the vault is locked; the choice is never changed automatically. `PUT /api/research/settings {revision,backend}` (owner only, also over Serve) returns the same shape, 409 for a stale `revision` and 400 with a fixed message for a client without a key. See [research web](workspace.md#research-web).

Research runs belong to the login that started them; another login gets 404, and project filters apply only to that login's runs. `POST /api/research {question,context?,project?,follow_up?,size?,request_id?}` queues a run and returns it. `question` and `context` are at most 128 KiB each; a brief that contains a vault value is refused with a fixed 400. `project` must be a project you can open. `follow_up` is an earlier run's id or number; that run must be complete, and its report and sources seed the new run. `request_id` (a UUID) makes a retry return the same run. Runs start in creation order while the computer has free memory and processor time for them. `GET /api/research[?project=ID][&active=true]` returns `{runs}` (newest first, at most 200, without reports); `active=true` keeps only queued and running runs. `GET /api/research/{id or number}[?wait=SECONDS]` returns one run with `report`, `sources`, `calls` and `hosts`, waiting up to 50 seconds for it to finish. `POST /api/research/{id}/cancel {}` stops a queued or running run (409 otherwise); `DELETE /api/research/{id}` stops it if needed and deletes it. A run is `{id,number,title,status,failure,message,question,context,project_id,conversation_id,parent_run_id,follow_up_of,follow_up_number,lead,mode,backend,counts:{searches,fetches,text_bytes,egress_bytes},tokens:{input,output},created_at,started_at,finished_at}`. `status` is `queued`, `running`, `complete`, `failed` or `cancelled`; a failed run has a fixed `failure` code and `message`. `mode` is `native` or `client`. It is decided when the run starts, from the current web setting; a client that is not ready fails the run and never falls back to native web tools. `sources` is `[{n,title,url,observed,read}]`, built from what the harness or the daemon's web tools actually returned. A source the model listed without it being observed is kept and marked "reported by the model". `report` is the whole report, up to 1 MiB, with vault values masked. Only the entries of the model's own source list are replaced by the host's list; other text below that heading stays. `hosts` lists the hosts of pages that were read; for a native Claude Code run, which goes through the server's egress proxy, it lists every destination the proxy connected to (`host`, or `host:port` off ports 80 and 443). Such a run also has one `calls` row per destination, `{tool:"egress",target,status:"ok",bytes}`, and `egress_bytes` is their total. `egress_bytes` stays 0 for Codex and client-mode runs. Page bodies are never stored. A server restart fails queued and running runs as `interrupted`; they never resume. The usual size is 60 searches, 120 page reads and 45 minutes; `size {searches,pages,minutes}` changes it for one run (1–500, 1–1000, 5–240).

`GET /api/research/leads` returns `{choice,selected,automatic,leads:[{id,label,provider,available,reason,requested,model,resolved,effort,models:[{id,efforts}]}],message?}` for the signed-in login. `models` lists the models that lead can pick, with their listed efforts. Leads are `flash` (DeepSeek Flash on OpenCode), `sol` (Codex) and `sonnet` (Claude Code), in the Automatic order; `model` is the latest listed match, resolved again when each run starts. `reason` is a fixed message, and `message` is the fixed no-lead message when nothing is available. `PUT /api/research/leads {choice:null|{lead,model?,effort?}}` sets the login's own pick; `null` means Automatic. A pick must be available and its `model` and `effort` listed (400 with the reason otherwise). A picked lead is used alone and never replaced by another. Each login's leads are its own accounts and vault keys.

Codex, Claude Code and OpenCode leads of every role, in Asks, Builds and every step of a sprint, and DevOps, get two tools. `research {question,size,context?,follow_up?}` (`size` is `quick`: 8 searches, 15 pages, 5 minutes; or `deep`: the usual size) starts a run as the lead's login, with that conversation and project, waits up to about 50 seconds and returns `{id,number,status,lead}` plus the report if it finished. `research_result {id,wait_seconds?,page?}` waits up to 240 seconds (default 60) and returns the status or the report. A turn starts at most 10 runs; a repeated call id gets its first answer. Reports come in pages of 12 KiB, the answer first, keep their numbered sources on each and are wrapped as untrusted research output. Runs keep going after the turn ends; cancelling the turn cancels its research. Each turn lists its research as `research:[{id,number,title,status,failure?,searches,fetches,lead?,mode}]`.

The OpenCode key proxy is not part of this API. OpenCode reaches it only through its forwarder (`subfloord opencode-forward`), its parent process, which listens on a free loopback port for this run. It listens on the owner-only unix socket `$SF_STATE/vault-proxy.sock` without app authentication and accepts only requests whose `Host` is `127.0.0.1` with a port, no `Origin`, and a live run token (`sfp_…`, as `Authorization: Bearer` or, for Anthropic, `x-api-key`) for that provider. A token opens only the keys of the person whose run it is, looked up per request while they are a member. Allowed: `POST /openai/responses`, `POST /anthropic/messages` (query string kept, forwarded to `/v1/messages`), `POST /deepseek/chat/completions`, `POST /ollama-cloud/chat/completions` and `POST /<alias>/chat/completions` for an OpenAI-compatible entry; `GET /openai/responses` (the WebSocket probe) gets a fixed 404 and is never forwarded. Errors are fixed JSON `{type:"error",error:{type:"subfloor_vault",message}}`: 401 bad token, 403 Host or Origin, 404 path, 405 OPTIONS, 413 over 32 MiB, 423 vault locked, 424 no usable key (none stored, value dropped by a key reset, unreadable, or an unusable base URL), 429 over 16 in flight, 502/504 provider unreachable or slow, 503 vault unavailable; a provider 401/403 keeps its status with the fixed "rotate it" message. Request headers forwarded: `content-type`, `accept`, and for Anthropic `anthropic-version` and `anthropic-beta`; response headers kept: `content-type`, `content-encoding`, `cache-control`, `retry-after`, `x-ratelimit-*`, `anthropic-ratelimit-*`, `request-id`, `x-request-id`.

Connection endpoints include `GET /api/connections` (redacted status; `claude_expires` is the Claude Code sign-in end time in unix seconds, or null when unknown; `key_pages`, the pages where the AI providers’ keys are made), local `POST /api/connections/open {service}` (`tailscale`, `codex`, `claude` or `github`; it opens the provider’s own sign-in in a terminal on the host), local `POST /api/connections/serve {enable,host,login}`, local `POST /api/connections/profile {login}` for accepted member CLI homes, and owner `GET /api/connections/devices` for visible `tag:sf-test` devices (`role:'test'`) and production devices (`role:'prod'`, never selectable). See [account setup](tailscale.md#2-connect-people-to-the-server).

### Decisions and preferences

An entry is a decision or a preference. It belongs to one person, is in force when it is saved and waits for no approval. See [what people see](workspace.md#decisions-and-documents). Nothing in the API proposes, scores or approves what was said in chat. The routes of earlier releases that put off a chat proposal or took feedback on a decision or a preference are gone and answer 404.

`GET /api/state` returns, by the read rule:

- `decisions`: the caller's own decisions of the selected project and, by name, their teammates', in force or proposed by a v1 import.
- `personal_preferences`: the caller's own preferences in force, this project's first, then the global ones. Nobody else's, ever.
- `entry_receipts`: the caller's receipts of the last 30 days, newest first.

The separate `preferences` object controls the app’s appearance and rendering. Plan docs use `task_list` for checklists made from v1 tasks.

```ts
type Ref = { id:string, number:number, name:string }          // a stream
type Decision = {
  id:string, kind:'decision', number:number, title:string, body:string, project_id:string,
  status:'active'|'proposed'|'superseded'|'obsolete', revision:number, created_at:string,
  mine:boolean, author:string|null,              // the owner; null for a project's sole member
  stream_id:string|null, stream:Ref|null,        // null: the whole project
  made_on:{id:string,number:number,title:string}|null,   // the feature it was said on; decides nothing
  related:(Ref & {by:'engine'|'person'})[],      // other streams it holds for
  mark:'later'|'one_case'|'taken_back'|null, later:boolean,
  by_hand:boolean, memory:boolean, imported:boolean,
  supersedes:string|null, replaces:object[], features:object[],
  retired_why:Why|null, retired_at:string|null, replaced_by:string|null,
  distil:'waits'|'rests'|null, distil_why:string|null,   // a long record in force
  distilled_from:{id:string,number:number}|null, distilled_into:{id:string,number:number}[]
}
type Preference = {
  id:string, kind:'preference', body:string, project_id:string|null, global:boolean,
  status:'active'|'retired', mark:'later'|'one_case'|'taken_back'|null, by_hand:boolean,
  revision:number, created_at:string, mine:true,
  retired_why:Why|null, retired_at:string|null, replaced_by:string|null
}
type Why = 'edited'|'retired'|'reworded'|'combined'|'replaced'|'repeat'|'distilled'|'limit'|'now_global'|'undone'
type Brief = { id:string, kind:'decision'|'preference', body:string, current:boolean, revision:number,
  number:number|null, stream:Ref|null }
type EntryReceipt = {
  id:string, at:string, undone:boolean, project_id:string|null,
  action:'reworded'|'combined'|'replaced'|'repeat'|'widened'|'placed'|'related'|'distilled'|'left'|'mark',
  entry:Brief, others:Brief[], streams:Ref[], mark:string|null, limit:number|null,
  conversation_id:string|null, held:boolean, run_id:string|null   // the reply it shows under
}
```

A decision's `distil` is `waits` for a long record that has not been distilled and `rests` when a pass left it as it is, with a reason code in `distil_why`, such as `separate`, `too_long`, `no_fit`, `secret`, `failed_twice`, `changed`, `timeout` or `undone`. A receipt with `held` belongs under the reply of the person's next own turn in that project; `run_id` is null until that turn exists. A teammate's decision carries no evidence and no receipt.

An agent files with `record_decision` `{body,project?}` or `record_preference` `{body,global?}` through `update_project_record`. `body` is one line of at most 280 characters. `project:true` is for the whole project; otherwise the decision takes the stream of the chat's card. `global:true` is for all of the person's projects. The host attaches the person's own messages of the turn as evidence: the tool takes no words of theirs, and an earlier client's `words` or `feature` is ignored. With nothing said by the person in that chat the call is refused and saves nothing. The receipt under the turn has kind `decision` or `preference`, action `noted` and the title **Decision recorded**, **Project preference recorded** or **Global preference recorded**. No model and no Jev is asked during the call.

| Route | Request and effect |
|---|---|
| GET `/api/entries/{id}` | An entry the caller may read: `{entry,from,now?,evidence?}`. `entry` is as recorded, `now` the entry that stands for it after a rewording, combining or edit, `from` what the current one was made from as `{id,kind,body,why,number}`. `evidence` is what the person said, for the owner only. 404 for another person's preference. |
| POST `/api/entries/{id}` | The owner's edit: `{revision,body?,kind?,place?,stream?,project?,lift_mark?,relate?,unrelate?}`. `kind` is `decision` or `preference`. `place` is `stream` or `project` for a decision, `project` or `global` for a preference. `stream` is a stream UUID, `project` the project a global preference goes to, `relate` and `unrelate` stream UUIDs for a stream decision. Saved as made and in force at once. A new `body` or `kind` makes a new entry (a decision gets a new number) and retires the earlier one. Returns the entry as it is now, as in GET. 403 for someone else's entry, 409 when `revision` is not the current one or the entry is no longer in force, 400 for a global decision. |
| POST `/api/entries/{id}/retire` | `{revision}` as owner. Out of force at once and still readable. Returns the entry as in GET. |
| POST `/api/entries/{id}/again` | `{revision}` as owner, on a long record with `distil:'rests'`. Starts one more pass. 409 otherwise. |
| POST `/api/entries/receipts/{id}/undo` | `{}` as the receipt's owner. Takes that one engine action back; what it restores counts as written by hand. Returns `{ok:true}`. 404 for someone else's receipt, 409 when it is undone already or an entry it names has changed since. |
| GET `/api/entries/log?project=UUID` | The caller's own log of the last 30 days: `{counts,rows,long_waiting}`. `counts` are `{event,action,reason,within,count}` with `within` `day`, `week` or null for how soon a person's change followed the engine's. `rows` are up to 500 log rows with their `scores` by question. `long_waiting` is `{count,since}`. Numbers and codes only: no line and no message. |
| POST `/api/decisions/{id}/accept` | `{}` as project admin, for a proposal from a v1 import only. It is in force and the accepter's, and retires the decision it replaces atomically. A stale replacement returns 409. |
| GET or POST `/api/server/decisions` | Server owner only. GET returns `{jev,limit,key,key_page}` with `key` set to `present`, `missing` or `rejected`. POST `{jev?:boolean,limit?:number}` turns Jev's work on entries on or off and sets how many entries each list holds, 5 to 50. With `jev` off entries are still recorded and in force. Lowering `limit` retires nothing in this call. |
| GET `/api/server/decisions/log` | Server owner only. `{totals:[{event,action,reason,count}]}` for the whole server over 30 days: numbers only, no entry and no name. |

Log `event` is `judged`, `action`, `refused`, `undone`, `edited`, `moved`, `retired`, `mark_lifted`, `related_added`, `related_removed` or `again`. A change to an entry sends `refresh` over `WS /api/events`: for a preference to its owner's clients, for a decision to every connected client, which then reads what the rule lets it read.

### Additional dev checks

`named_checks` holds up to 12 ordered `{label,script}` entries after the existing `verify` command. Include the current list when editing a configured environment, even if you are changing an unrelated field. Send `[]` to remove the additional steps. A nonempty list requires a primary verification command. A label must be unique ignoring case, 1–40 characters after trimming, and begin with a letter or digit. Letters, digits, spaces and `._+-()/` are accepted. Verification and Live drive are reserved. Each script is nonempty and at most 8 KiB. Only use trusted scripts.

Read `checks` on a direct run, a reviewed delivery round or an integration result. Each receipt has `label`, `status`, `checked_ms`, `duration_ms` and `tree`. The time is in milliseconds since the Unix epoch. Status can be `passed`, `failed`, `blocked` or `skipped`. A skipped check has no duration. The first result is Verification. Receipts share their parent target and round. A run with a single command or an interrupted sequence can have no additional receipts. Use the actual outcome and saved evidence. Output text cannot certify a pass. The combined log is capped at 64 KiB; a longer output is shortened there and says so.

### Test files

`GET /api/projects/{id}/test-files` returns `{files,notes,count,bytes}`; each file has `path`, `size`, `sha256`, `added_at` and `by`. `PUT` with `?path=` takes the file as the request body and returns `outcome`: `added`, `same` or `replaced`. Other content under an existing name needs `&replace=true` from a project admin. `DELETE ?path=` removes a file or folder (admin). `POST …/test-files/note` takes `{path,note}`; an empty note removes it. `GET …/test-files/content?path=` downloads one file. See [test files](admin.md#test-files).

### Versioned add-ons

The environment and server catalogs include each pack's version and the behavior its setup check covers. Enabling a pack records a version for the selected project and machine. Pass a pack ID in `update_pack` when you intend to move that one requirement to the bundled version. For Revit use a four-digit year to choose an installed release or an empty string to remove the year. Inspect the result after configuring.

Each enabled pack has a readiness state, detail and an optional setup result. States distinguish `unknown`, `stale`, `unsupported`, `missing`, `available`, `passed` and `failed`. A tool found on PATH can be available without a passing setup check. An older runner may omit version or test capabilities. Refresh the environment and machine lists after a check. The machine observation is shared. Each project retains its own version requirements.

`readiness[pack]` includes `state`, `detail` and an optional `test`. The test result includes `status`, `checked_at`, `machine_revision`, `version`, `runner_version`, `observed` and `detail`. Check the status even after a successful HTTP request. A probe that could not confirm the setup can return `unknown`. Baseline availability and the last setup result each have five minutes of freshness. Recheck after maintenance. The runner advertises its capabilities separately from the tools it detected.

### Harness updates

`GET /api/harness-updates` returns the local owner's saved status, with `busy,paused,providers`. Each provider includes its opaque revision, eligibility and reason, last known version and outcome, startup preference and any dispatch hold. A read launches no process.

`POST /api/harness-updates` accepts `{provider,action,revision}` for Codex or Claude. Use `check`, `update` or `cancel`. The host supplies the exact executable, flags and installation policy. A change returns the updated inventory. Reload on conflict. No account or model catalog is returned by this API. See [server setup](models.md#update-a-shared-cli).

### Shared test boxes

The project environment inventory includes `boxes`. Every project can borrow from this list, including a project using Local. A loan leaves its selected dev machine and saved checks alone. Eligibility requires the current Tailscale test tag. Each project sees a generic reason for any fault and only its own work details.

An unfinished cleanup from an older server reports `cleanup_status` as `queued`, `blocked` (waiting for a timed retry) or `running`. The `devops` flag alone means the host is handling the finding. New guest repairs run on the host without opening a chat.

The server owner can read findings in `GET /api/machines`. For a rolling box that needs attention, send the box's current `{revision}` to `POST /api/machines/{id}/test-box/recheck`. The host checks access, required capabilities and remaining changes. A clean result returns `{ok:true}` and makes the box available. If changes remain, it returns `{ok:false}`. Refresh the inventory on conflict. This action never starts a conversation.

On supported Ubuntu guests the host compares records from both sides of the loan to distinguish routine service changes from unexplained files. An older inventory without those records still uses the original comparison. After an interrupted command on a supported headless guest, the host checks for active work before cleanup. If it cannot confirm the guest is idle, the box stays unavailable.

An explicit request through ADM in Manage mode can also trigger a host recheck for a blocked rolling box with a saved inventory. The server owner can request it for any shared box and a project admin can request it for a box assigned to that project. ADM reports the outcome without returning private findings. The direct API remains owner-only.

For a returned rolling box, a recheck that finds only removed temporary directories marks `box.look.temporary_removals` and advances `box.revision`. Review the complete `residue` list, then send the new `{revision}` to `POST /api/machines/{id}/test-box/accept` only if all were deliberately discarded. This exception is limited to the direct server owner action and top-level generated temporary directories under `/tmp` or `/var/tmp` whose pre-loan inventory included children. The host requires the exact same removals in a fresh inventory. On conflict, refresh and review the current list. The owner’s latest cleanup receipt includes `box.cleanup.reviewed_revision` and `box.cleanup.temporary_removals`. DevOps and automatic return continue to withhold the box.

The server owner can queue one action with `POST /api/machines/{id}/test-box/upkeep`. Send the current box `revision` and a `task` of `prepare`, `update` (Linux packages), `reboot` (rolling Linux guest), or `cancel` (before the action starts). The response confirms scheduling. Check the owner inventory for pending `box.upkeep`, the current `box.look` or the verified `box.cleanup.upkeep`. The host waits until idle and checks access and readiness after the action. It never requests a model turn.

### Requests for a dev machine

Project admins read `request_revision` and `request` in the project environment inventory. A project can have one current request. The server owner sees pending requests in `GET /api/machines`. Neither read probes a machine.

Use `POST /api/projects/{id}/environments/request`. Supply `revision` from the request or the inventory's `request_revision` (initially 0). Success returns `{ok:true}`. Refresh after a change or conflict. Optional notes are single lines of at most 300 characters.

| Action | Who | Additional fields |
| --- | --- | --- |
| `request` | Project admin | `kind` (`vm` for a VM, `tailscale` for any other machine; both join the tailnet and match on platform), `platform` (`linux`, `windows` or `macos`), `packs`, optional `note`. Replaces an earlier request. |
| `cancel` | Project admin | None. Applies to a pending request. |
| `offer` | Server owner | Machine `id`, `machine_revision`, `pause_revision`, optional `note`. Attaches a matching existing machine with the requested packs. |
| `block` | Server owner | `note` explaining what is missing. |

The project sees the latest status, answer and offered machine ID when available. Owner-only `matches` use the machine ID, missing add-on IDs (null when unknown) and a recommendation from recent observations and observed work. A recommendation reserves no capacity. A shared connection leaves the current dev selection and commands untouched. An earlier offer can refer to an environment the project has since detached.

### Shared dev machines

The following paths are for the server owner. Project admins see their own request and attached environment data above. Members get `dev_paused` for their project's selected machine.

| Method and path | Behavior |
| --- | --- |
| GET `/api/machines` | Returns `{as_of,machines,requests,packs}`. Each machine includes its connection and pause revisions, `paused`, `pause_note`, `selected` project count, `in_flight`, `queued`, `follow_ups` and `projects`. Project rows give `attached`, `active` for selected dev, packs and the same three work counts. An earlier assignment can outlive a project attachment. |
| POST `/api/machines/{id}/pause` | Send `{revision,pause_revision,paused,pause_note?}`. A single-line note may have up to 200 characters. Stale versions return 409. Resume with `paused:false` to clear the note. Read the inventory again after a change. |

Pausing blocks new Builds and sprints with HTTP 409. Previously accepted work can finish, including automatic background job continuations. Repeating an accepted request with the same ID returns its receipt. A pause changes neither connection nor project revisions. See [machine maintenance](admin.md#prepare-a-machine-for-maintenance).

## GitHub handoff and CI

All reads of the local API use the current membership. Opening settings or a receipt reads only local state. Subfloor reads GitHub on an explicit check, for the pull requests it opened, for the open ones in Check in, and to connect a project.

- `GET /projects/{id}/github` returns `{revision,repository,ci,required,can_bind,can_edit}`. The server owner can connect a repository by `owner/repo`. A project admin can edit CI on a connected project. `POST` to the same route with the saved `revision`, `repository`, `ci` and `required`. Set the repository to an empty string, CI to off and requirements to an empty array to disconnect.
- CI modes are `off`, `advisory` and `required`. Required mode takes 1–16 distinct entries in `required`, otherwise leave it empty. Each has `source:"check"|"status"`, numeric `issuer` (app or creator ID) and exact `name`.
- A project whose checkout names a GitHub.com `origin` the server's sign-in may push to connects by itself, unless it was disconnected. Each project in `GET /state` has `github:{repository,adopted,found,reason?}`: the connected repository or an empty string, whether it came from the checkout, what the checkout names, and why there is no connection (`no_remote`, `no_access`, `signed_out`, `unreachable` or `disconnected`).
- `GET /pull-requests?project={id}` returns `{projects:[{id,name,github,work,pulls,more,read_at,reading,problem}]}`, without `project` for all of the caller's projects. `pulls` are the repository's open pull requests, up to 50, with `more` counting the rest: `number,title,url,author,state,draft,reviewed,head_moved,checks,mergeable,problem`, and `conversation_id` for one from the caller's own chat. `work` is the caller's approved work without a pull request. The answer comes from the server's cache; `reading` says a new read is under way, and `wait=true` waits for it. `problem` is `{kind,since}` while GitHub can't be read.
- A conversation in `GET /state` has `git:{pulls?,work?}` when its work changed files. `pulls` has the same fields plus `run`. `work` is `{run,stands}` for the latest finished work without a pull request: `changed`, `approved` or `merged` (its approved tree is on the default branch the checkout knows).
- `GET /runs/{id}/github` returns `{settings,base,tree,receipt,previous}` to the owner of the approved run. Base and tree are the approved local IDs. The last checked PR and an earlier one, when present, are private receipts.
- `POST /runs/{id}/github` accepts `{revision,number,expected}` with the project settings revision, PR number and displayed receipt ID (null on first use). Check or replace a PR explicitly. Refresh on a conflict. Receipts include `id,number,checked_ms,stale,ready,result,head,tree,base,ci,checks`. The time is in Unix milliseconds. Treat an old or interrupted check as historical. Readiness is an observation at the recorded time. It grants no merge authority.
- `GET /runs/{id}/github/open` returns `{pull_request,repository,blocked,watch}` to the owner of the approved run. `blocked` is a one-line reason when the repository isn't on GitHub or isn't connected. `POST` with `{}` pushes the approved tree to a new `sf/` branch and opens a draft PR, unless the server did so before review. `pull_request` holds `repository,number,url,branch,head,base,tree,draft,state,opened_at`. A second call returns the stored PR without calling GitHub. A refused push, a signed-out `gh` or a branch holding other commits returns 409 with one line and stores nothing.
- `replaced` in that answer is present when private details were replaced for a public repository: `{run_id,repository,findings:[{place,line,kind,stand_in,key}],can_allow}`, never a value. A refused finding with a `stand_in` is a private detail too, and `refused.reason` is why DEV left it in, or null. `POST /runs/{id}/github/allow` takes the `key` of either; project admins only. `key` is null once allowed.
- `GET /projects/{id}/github/words` returns `{words:[{word,stand_in}]}`, the words never to post, to project admins only. `POST` with the whole list replaces it. `stand_in` may be null, for `example`.
- `GET /runs/{id}/github/watch` returns what the server last read of the PR it opened for that run: `{number,state,draft,reviewed,head,head_moved,checks:{state,total,done,failing},mergeable,checked_at,next_check_at,problem,transitions}`. `reviewed` is true once REV approved exactly the tree at that head. `checks.state` is `pending`, `red`, `green` or `none`. `problem` is null or `{kind,since}` with kind `unreachable`, `rate_limited` or `access_lost`. Times are Unix milliseconds. `POST` with `{}` reads the PR now (Check now), also after access was lost or it was merged or closed; a rate-limit wait still holds. `GET /projects/{id}/pull-requests` returns `{pull_requests,notes}` keyed by run for the caller's own runs; a note is one line on why a draft PR isn't up to date. `GET /projects/{id}/merge-settings` returns `{github,draft_prs,draft_prs_source,follow_checkout,merge_deploys,merge_waits,can_edit}`; `draft_prs` is what applies and `draft_prs_source` is `project`, `global` or `suggested`; posting `draft_prs:null` follows the global default; `merge_deploys` is null until an admin says whether merging deploys to a server (publishing a release or package does not count), and `branch` then names the default branch where the checkout knows it. A project admin may `POST` `draft_prs`, `follow_checkout` or `merge_deploys`. While that is null, merges go as with false. While it is true, only a word on the pull request itself merges it, also under a sprint launched before; `POST /runs/{id}/merges` with `allow:true` returns 409. A delivery round lists the checks that failed for its tree in `ci:{failing,judged}`. CLI: `sf pr RUN --watch` and `sf pr RUN --check-now`.

## Production health summaries

The local server owner with current project admin access can request `GET /projects/{id}/diagnostics`. It returns `project_id,revision,server_time,age_seconds,source,current,previous,comparison,delta` with Unix seconds and source `imported`. Each nonempty snapshot follows the [strict aggregate schema](admin.md#bring-in-a-production-health-summary). A signed difference in counts exists only when `comparison` is `comparable`. Other comparisons are `empty`, `first`, `coverage`, `duration`, `gap` or `overlap`.

Use the local CLI for import. Clear both stored snapshots with `POST /projects/{id}/diagnostics/clear` and the current `{revision}`. A stale write requires a fresh read. Clearing summaries cannot remove copies a person already sent to a chat. The host keeps a maximum of 256 request records for up to seven days. The records cover the login, project, time, local connection flag, operation and outcome. They omit the input and the summaries.

## Verify the integrated commit

These routes belong to the operator who ran the approved Build or sprint and still has project access. The original review remains intact. No request in this group asks a model to merge, deploy or approve work.

- `GET /runs/{id}/acceptance` previews the local HEAD, reviewed base and tree, saved dev target, GitHub configuration and up to 20 recent checks. The opaque `revision` pins the inputs. A nonempty `blocked` explains why a new check is unavailable. Reading the preview never contacts GitHub.
- `POST /runs/{id}/acceptance` takes `{revision,commit,number,request_id}` for the displayed HEAD, a merged PR number or null and a fresh UUID. A local-only check omits the GitHub read. Required CI needs a PR. Choosing a PR authorizes reads of the merged result and any selected checks before and after the dev run. Retry the same request after a lost response. Refresh after a conflict.
- `POST /runs/{id}/acceptance/cancel` takes `{id}` for a specific check. A cancelled check cannot provide current proof.
- `POST /runs/{id}/acceptance/decision` records `{revision,commit,id,decision,request_id}` against the current successful check. Choose `needed`, `none` or `released`. This is a timestamped statement by the operator. A release entry alone gives no independent proof of a production deployment.

The check shows its own target, state, log, optional PR and CI snapshot, optional Live drive evidence and operator decisions. Check `current` before using a passing receipt. A historical receipt can still describe a successful check of a different version. The job statuses are `queued`, `running`, `passed`, `cancelled`, `blocked` and `failed`. See [the operator workflow](delivery.md#verify-the-integrated-commit-on-dev).

## Dependency maintenance

For project admins, from any device. Each sees the projects they administer and has their own lead. The admin who last set a project's mode runs its maintenance with their own accounts: `run_by` names them to the others, who take over by setting the mode. `events` and `notify` are for the server owner only. See [the operator workflow](delivery.md#maintain-dependencies-across-projects).

- `GET /maintenance/defaults` returns the caller's `{revision,mode,lead,projects}` for the projects they administer. The opaque revision covers this snapshot, including access, setup and event policy. A null default means suggested Off. Each row gives `id,name,repository,dev,checked,drive,paused,mode,pinned,managed,fresh,events,alerts`. Fresh connections remain Off. Pinned projects have overrides. Another admin controls a managed project.
- `POST /maintenance/defaults` takes `{revision,scope,mode,project?}`. A global scope applies the default only to the reviewed connected projects without a pin or other manager. A project scope requires its ID and sets an override. Modes are `off`, `track`, `prepare`, `drive` or `inherit`. Inheritance restores the suggestion globally or follows the admin's default on a project. The change is atomic and returns the new snapshot. Stale reviews return 409. A changed mode clears event and notification opt-ins. The endpoint performs no GitHub reads and launches no work.
- `GET /maintenance` returns the saved `{revision,roster_revision,lead,projects}` without contacting GitHub. `POST /maintenance` takes both displayed revisions and an explicit `lead:{provider,model,effort}` for Codex or Claude. This sets your DEV for the projects you run. REV follows the project's preset. A changed roster, including newly enabled events, invalidates the preview (409). Older clients may omit `roster_revision` only when first setting a lead with no event authorizations.
- Projects carry `id,name,repository,revision,github_revision,environment_revision,mode,run_by,dev,verify,live_drive,paused,pr_local,ci,checked_ms,alerts,prs,items`. Source coverage for `alerts` and `prs` is independently `never`, `complete` or `incomplete`. Old evidence can remain visible during a failed scan.
- Items have `id,source,number,checked_ms,state,can_prepare,can_verify,hold` and optional alert or PR facts, `run_id` and `conversation_id`. States are `open,queued,running,blocked,integration,closed,tracked`. On an alert, `covered_by` lists the open Dependabot PRs that may already update its package; `pickup` and automatic fixes skip it until they close. Integration means a reviewed candidate. For a bot PR the current snapshot must also match. Closed means an item left a complete list of open records.
- On a linked PR, `bot_pr` carries `number,package,from,to,base,head,tree,local,receipt`, and `ecosystem` where it is not npm. The version pair describes the locked dependency and is empty for an update of more than one direct npm package. `local` marks a repair with a different tree. A missing or stale receipt cannot establish readiness for the original PR. See [Verify a Dependabot PR](delivery.md#verify-a-dependabot-pr).
- `POST /projects/{id}/maintenance` includes the displayed project `revision,github_revision,environment_revision`, your lead's `model_revision`, a UUID `request_id` and one `operation`. Use `set` with `mode` of `off`, `track`, `prepare` or `drive`. Use `sync` for one read. Operations `prepare` for a security alert, `verify_pr` for one PR and `pickup` for an eligible alert authorize a fresh read and at most one reviewed Build. The first two need the selected `item` UUID. An unsupported PR can return a dashboard with a `hold` reason and no new assignment. Never retry under a new ID after a lost response. Reload the dashboard on a conflict.
- Successful posts return the current dashboard. A successful response alone does not establish complete GitHub coverage or a queued run. Check the returned project and item.

### Maintenance events

`GET /maintenance` includes each project's `events` object with an opaque `revision`, profile `availability`, `action`, installation and repository IDs, `today`, the automatic starts of the UTC day, and the last receipt when present. Profile states are `unconfigured`, `invalid`, `changed` or `ready`. Reading the dashboard makes no GitHub request.

Events and alerts belong to the server: only its owner turns them on, for projects whose maintenance they run.

`POST /projects/{id}/maintenance/events` takes the displayed `revision` and `action`. Use `off` to disable. Choose `sync` to track, `prepare` to allow eligible alert fixes, `verify_pr` for supported PRs or `prepare_and_verify` for both. The automatic choices run one assignment at a time per project. To enable any of these, also provide the decimal ID strings `repository_id` and `installation_id`. Re-read the dashboard after any conflict. The IDs are verified against the approved local profile and GitHub repository.

The owner's CLI sends `POST /maintenance/import` over loopback with `X-SF-Import: 1`. No Origin, browser fetch metadata, forwarding or URI query is accepted. Supply a JSON object with `delivery` (canonical lowercase UUID), `event` (`dependabot_alert` or `pull_request`), `signature` (`sha256=` followed by the lowercase signature) and `body_base64` (standard padded Base64 of the signed body). Only the header values and body from the same delivery belong together. The server verifies the original bytes and independently checks the authoritative source. Keep all raw input out of access logs. Neither event headers nor the webhook secret belong in a URL.

The receipt reports a status and a short reason. The CLI writes just the status (`synced`, `queued`, `held` or `duplicate`) in JSON. Inspect the new project state to see a queued assignment. [Operator instructions](delivery.md#respond-to-events-from-github) explain setting up the local receiver and limits.

### Private maintenance notifications

The owner's project entry in `GET /maintenance` includes `notify:{revision,enabled,availability,last}`. The profile, credential, destination and subscription are outside the API. `availability` is one of `unconfigured,unpaired,invalid,changed,ready`. Ready describes local setup. It makes no network request. An enabled destination can be paused if eligibility changes.

`POST /projects/{id}/maintenance/notify` takes the opaque notification `revision` and an `enabled` boolean. On success it returns the dashboard. Reload on conflict. Only eligible projects can enable delivery. Turning it off remains possible after configuration changes. The optional last attempt includes `kind,at_ms,status` with kind `integration`, `blocked` or `deployment` and status `accepted` or `unconfirmed`. An accepted publication cannot prove phone receipt. See [server setup](delivery.md#get-a-private-ntfy-alert).

## Media and MD Converter

`Output` includes `id`, `name`, `kind:'image'|'video'|'markdown'|'deck'`, authorized `url`, original `expires_at`, `expired`, byte `size` (0 after expiry), `kept_at` and `drive_round` (both nullable), `can_keep` and `deadline_passed`. Use `expired` to decide if the file is gone. A kept file can outlive its original deadline. The default lifetime is 72 hours for images and video, seven days for Markdown and standalone decks. Files of a sprint or Build on a feature carry `evidence:true`: `expires_at` is null while the work goes on and seven days after it is done, `can_keep` is false, and `moved_to` names the copy of a moved file. The browser sanitizes Markdown and runs decks in a network-disabled iframe. Live drive keeps a strict 24-hour limit on up to 8 supported files totaling 8 MiB per round. See [Admin](admin.md#live-drive).

`GET /projects/{id}/outputs` accepts optional `kind`, `status=kept|expiring|day`, `sort=recent|expires|size`, `offset` and `limit` (1–50, default 40). Omit status for all live files. Expiring covers all unkept files and day covers the next 24 hours. Results default to most recent run first. Other orders start with the next deadline or largest file.

- `GET /projects/{id}/features/{feature}/evidence` returns the caller's own `{feature,files,deletes_at,folder?}` for that feature; `folder` only for the server owner. Each file is an `Output` with its `run_id`, `conversation_id` and `ran_at`, when its run began. `POST` to the same path plus `/move` takes `{}` from the server owner and returns `{moved,failed,folder}`.
- `POST /projects/{id}/benchmarks` imports `{files:[{path,text,modified}]}` (base64 text, at most 100), for project admins. Agents read benchmarks through `project_records` with `kind:'benchmark'`.
- `items` extends each output with `run_id`, `conversation_id`, `run_kind` and `created_at` (run time). `total` is the filtered count before paging.
- `usage` covers the caller's whole selected project before filtering. It includes `count`, `bytes`, `kept_count`, `kept_bytes`, `day_count`, `day_bytes` and `next_expiry` (nullable).
- `GET /outputs/usage` returns `bytes`, `limit`, `kept_bytes` and `kept_limit` across the server. These include stored bytes waiting for the next cleanup.
- `POST /outputs/disk` accepts `{}` or `{"project_id":"uuid"}` from the local server owner. A remote request returns 403 even for a linked owner. A simultaneous scan returns 409. It reports the same totals plus `checked_at`, `count`, `kept_count`, `next_expiry` and the unkept groups `due`, `day` and `later` with `_bytes` and `_count` suffixes. These cover elapsed deadlines, the next 24 hours and later. Expired bytes count until the sweep. The next deadline, database allocation (`database_bytes`) and free space (`state_available_bytes`) can be null.
- The report's `worktrees` object gives the `count` that should be there, `measured`, regular-file allocated `bytes` and a `partial` flag. The scan budget covers 256 recent worktrees, 50,000 entries, 32 levels and 500 ms. Without a project, `largest` is empty. With one it lists up to five measured conversations belonging to this user in the requested project, each with `conversation_id`, `title`, `bytes` and `partial`. See [Check disk usage](admin.md#check-disk-usage).

Use `POST /outputs/{id}/keep` with `{"keep":true}` for a live, finished, non-drive output. To release it, set `keep` to false and supply the exact saved `kept_at`. Beyond the original deadline, first confirm with the operator that release immediately removes the file. Only then include `confirm_expired:true`. A deadline crossed in transit returns 409 and keeps the file. Success returns updated output metadata. Missing or inaccessible files return 404, expired files cannot be recovered (410) and conflicting state or quota returns 409.

`POST /markdown/views` accepts exactly `{document_id,revision}` for a shared document or `{output_id}` for a private Markdown output. Returns `{id,text}` from a private temporary `.md` handoff. Maximum 1 MiB, eight opens per member and 32 across the server. Uses usual 400/404/409/410/413/429 errors for invalid, unavailable, stale, expired, large or too many views. `POST /markdown/views/{id}/close {}` releases a view. Reclaim abandoned files after up to ten minutes plus maintenance cadence, also on restart, lost access or underlying source expiry. The local converter uses per-user `converter_profile` and `converter_style`. `POST /preferences` ignores the retired `converter_direct` field: Markdown always opens in the converter. The handoff refuses empty, non-UTF-8 or NUL-containing Markdown, and saving a document refuses the same with the reason. Its Document and Deck options read the original Markdown as locally bundled sanitized fragments without external content fetches. Fourteen style IDs are `editorial`, `bauhaus`, `terminal`, `atelier`, `dossier`, `risograph`, `almanac`, `neongrid`, `manuscript`, `expose`, `drafting`, `canopy`, `sorbet`, `riviera`. Each has a light and a dark palette; the document follows the app's Light or Dark appearance, also while it is open.

## Releases

`GET /projects/{id}/releases` returns `{releases,github,file,steps,deploys,can_edit,key}`: the last 20, what `.subfloor/release.json` says on the default branch and the public signing key. `POST` there with `{deploys}` (admin) says whether publishing deploys to a server. A release is `{id,version,tag,commit,prerelease,status,step,line,findings,url,files,by,at,can}` with status `waiting`, `running`, `held`, `failed`, `published` or `cancelled`. `step` is `check`, `build`, `files`, `test`, `drive` (REV’s live drive), `sign`, `upload`, `publish`, `compare` or `done`. A run has `live_drive:true` when it is that turn. `GET /releases/{id}` adds the end of its `log`. `POST /releases/{id}/stop`, `/continue`, `/publish` (admin) and `/allow` with `{key}` of a finding (admin) act on it. Only an agent's `sc release start` makes one. `GET /state` has the one under way or unfinished as `release`.

## Background jobs

`GET /projects/{id}/jobs` lists up to 100 recent owned jobs. Local-only `POST /projects/{id}/jobs` accepts `{label,argv:string[],timeout,request_key}` for a command on committed HEAD and returns the job. Agent-started jobs use the private chat-local command mailbox and current candidate snapshot. `GET /jobs/{id}` reads status and log, and `POST /jobs/{id}/kill {}` requests cancellation. Each record includes `id`, `label`, `state`, `exit_code`, `cancel_requested`, `tree`, `project_id`, optional `conversation_id` and `source_run`, timestamps, `timeout_seconds`, `log`, `expired`, `trouble` (`stalled` or `failing` while it runs, else null), `wake`, `follow_up` and `follow_up_status`. Job state is `queued`, `running`, `succeeded`, `failed`, `cancelled`, `timed_out` or `lost`. Logs retain up to 32 KiB, expiring 24 hours after finish. Eligible agent-started jobs can trigger one [automatic follow-up](jobs.md#inspect-jobs-and-continue-automatically) per source turn. Jobs started through the project jobs endpoint do not trigger a follow-up. See [jobs](jobs.md) for commands and execution boundaries.

## v1 knowledge transfer

Server owner only. A first import needs a clean personal project. A newer export of the same v1 project can follow at any time. Consult [transfer procedure](admin.md#transfer-v1-project-knowledge) and [format and field mapping](research/v1-transfer.md).

A receipt can include `next` with the target number and original title, plus the initial revision for a document or task checklist. Keep it separate from the v1 source number. A preview has no target yet. After undo, earlier numbers remain historical. Removed decisions no longer expose a ruling through the receipt, nor removed flags a title.

| Method and path | Behavior |
| --- | --- |
| POST `/projects/{id}/legacy/preview?activate=false` | Reviewed raw JSON file bytes, `Content-Type: application/json`, up to 16 MiB. Returns preview report and token. `activate=true` opts in to making current legacy decisions active. `decisions=again` in its place, on both steps, proposes the decisions removed by `clear-decisions` once more. |
| POST `/projects/{id}/legacy/import?activate=false` | Same bytes, same activate choice and `X-Legacy-Preview` token. Returns durable receipt. Exact retries are deduplicated. A changed project or payload requires a new preview. |
| GET `/projects/{id}/legacy/report` | `{receipt:Report|null}` with the most recent imported or undone receipt. |
| POST `/projects/{id}/legacy/undo` | `{id}` of receipt. Removes imported records while still pristine and returns an undone receipt. |
| POST `/projects/{id}/legacy/clear-decisions` | `{}` previews and `{confirm:token}` removes the imported decisions nobody touched in Next: `{state:'preview'|'removed',project,proposed,superseded,kept,own,linked,documents,token}`. `kept` counts imported decisions that stay, `own` the ones made in Next, `linked` the removed ones that named a feature, and `documents` the v1 numbers whose long text stays in a doc. `token` is null when there is nothing to remove. 409 without an import, or when the decisions changed since the preview. |
| POST `/projects/{id}/legacy/clear-flags` | `{keep?:[number]}` previews and `{confirm:token,keep?}` removes every imported flag, open or resolved, also those changed in Next, but for the ones in `keep`, named by their number in Next: `{state:'preview'|'removed',project,open,resolved,touched,keep:[{number,title,resolved}],own,active:[{number,title}],documents,token}`. `touched` counts the ones changed in Next, `own` the flags made in Next, which stay, `active` names features at work now that have an open flag among the ones to go, and `documents` the v1 numbers whose long text stays in a doc. `token` covers `keep` too and is null when there is nothing to remove. 400 for a number the project doesn't have. 409 without an import, or when a flag or `keep` changed since the preview. |

Report includes `state:'preview'|'imported'|'undone'`, receipt `id`, preview-only `token`, `imported_at`, `undone_at`, `activate`, `can_undo`, `project` identity, `source` label and backup SHA-256, `file_sha256`, `bytes`, `counts`, `skipped` and `items` for record identity/status/link metadata. Preview decision text is reviewable context. The receipt retains identity and metadata. No runtime assignments are imported.

With an import in place, a different file is a newer export. `activate=true` is refused, and an export of another v1 project returns 409. The report then has `topup:{new,updated,kept,unchanged,missing,undo,at}`, with `removed` and `removed_flags` when it left out decisions and flags removed in Next, and each changed item an `outcome` of `new`, `updated` or `kept`; its preview lists only those items. A preview also has `flagged`, the places the secret check found, and `flagged_skills`, the skills left out because of it. Neither holds a value.

Always bind the preview to the actual selected server/project and refresh after an ambiguous submit.
