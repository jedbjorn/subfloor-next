import type { ChatGit, GitHubLink } from './gitWork'
import type { ItemRef, WorkRef } from './references'
import type { BotSource, Receipt } from './github'
import type { Preset, Fallback, Lead } from './models.svelte'
import type { TeamWork } from './teammates'
import type { DeliveryDefaults, DeliveryPolicies } from './deliveryDefaults'
import type { Timing } from './timing'
import type { HelperReceipt } from './mixed'
import type { ResearchReceipt } from './research'
import type { RecordWrite } from './records'
import type { Options } from './converter/options'
import type { LaunchProposal } from './launchOptions'
import type { AnswerCard } from './questions'
import type { Leak } from './releaseAudit'

export type Role = 'DEV' | 'ADM' | 'PLN' | 'REV'
export type Kind = 'ask' | 'build' | 'sprint'
export type Status = 'queued' | 'running' | 'complete' | 'verified' | 'failed' | 'cancelled' | 'blocked'
export type ProjectBadge = 'attention' | 'running' | 'finished' | 'idle'

export type Mode = 'solo' | 'small' | 'large'
export type SeatRole = 'PLN' | 'DEV' | 'REV'
export interface Seat { role: SeatRole; lane: number; state: 'open' | 'draining'; busy: boolean }

export interface Project {
  active_jobs: number
  plan_revision: number
  id: string
  name: string
  path: string
  mode: Mode
  /** Open and draining seats. A draining seat finishes its turn, then closes. */
  seats?: Seat[]
  dev: string
  dev_paused: boolean
  machine_id: string
  environment_revision: number
  verify: string
  check_labels?: string[]
  live_drive: string
  role: 'admin' | 'user'
  shared: boolean
  /** Where it stands with GitHub. */
  github: GitHubLink
  /** Command access for agents; null follows the global default. */
  commands: CommandMode | null
}

export type CommandMode = 'approve' | 'full'
/** The mode a run launched with, and why. */
export interface RunCommands { mode: CommandMode; source: 'project' | 'server' | 'yolo' }

export interface Invitation { id: string; name: string; role: Project['role']; invited_by: string }

export interface WorkRefs {
  /** `unit`: the unit of that sprint, where it has a run of its own. */
  work_ref?: WorkRef | null
  feature_ref?: ItemRef | null
}

interface AgentItem {
  id: string
  conversation_id: string
  title: string
  kind: string
}

export interface AgentTask extends AgentItem {
  subagents?: number
  kind: Kind | 'mini'
  stage?: string
}
export interface AgentWork {
  role: Role
  lane?: number
  queued: number
  paused: number
  work?: AgentTask
  next?: AgentTask
  pause?: AgentTask
  request?: AgentItem
  result?: AgentItem
  results?: number
}

export interface AgentHistory {
  role: Role
  lane?: number
  total: number
  latest: string
  current?: string
}

export interface Thread extends WorkRefs {
  subagents?: number
  activity?: import('./activitySignals').ChatActivity[]
  current?: true
  setup?: boolean
  id: string
  running_id?: string
  live_question_id?: string
  question?: string
  /** The person set the question of its last turn aside. */
  set_aside?: true
  /** Questions its agent has open with the person. */
  open_questions?: number
  title: string
  updated_at: string
  role: Role
  /** The agent assigned to this chat. Older transcripts may be unnumbered. */
  lane?: number | null
  /** Its last turn is paused at a usage limit. */
  paused?: true
  /** When that turn goes on by itself. */
  resume_ms?: number
  /** Its pull requests, and work without one. */
  git?: ChatGit
  status: Status
  kind: Kind
  preview: string
  /** The quick start it began with (starters.ts). */
  starter?: string | null
  /** In history, ready for a compatible next send. */
  closed_at?: string | null
  /** How many files people added to it. */
  pictures?: number
  files?: number
}

interface CheckTurn extends WorkRefs, Pick<Thread, 'title' | 'kind' | 'setup' | 'status' | 'paused' | 'resume_ms' | 'updated_at' | 'question' | 'live_question_id'> {
  expires_ms?: number
  id: string
  conversation_id: string
  progress: string
  cancel_requested: boolean
  escalation?: Escalation
  /** The seat a running turn holds, such as 2 for DEV 2. */
  lane?: number
  limit?: LimitPause
  /** Held at the usage reserve, for the person to let go over. */
  reserve?: boolean
  machine_wait?: true
  waiting_check?: string
  /** The role message that woke this turn, when it now needs the person. */
  role_message?: { from_role: string; kind: MessageKind; subject: string }
  /** A command stopped while the person was away: Allow or Deny it here. */
  command?: true
  /** The command may also be allowed from now on in this project. */
  command_always?: true
}

/** A step paused at a provider's usage limit. Nothing failed. */
export interface LimitPause {
  seat: 'PLN' | 'DEV' | 'REV'
  unit?: number | null
  step: 'plan' | 'develop' | 'unit' | 'review' | 'repair' | 'respec' | 'conclude'
  round: number
  lead: Lead
  provider?: string | null
  reset_at?: number | null
  choice?: 'wait' | 'continue' | 'reset' | 'fallback' | 'switch' | null
}

/** A pause after a stretch of review rounds without approval, or for a reply that lacks a piece. */
export interface Escalation {
  round: number
  objections: string
  rewrite: boolean
  /** The finished step whose reply lacks a piece. */
  step?: 'review' | 'verify' | 'plan' | 'conclude'
  /** That reply can be taken as it is. */
  accept?: boolean
  choice?: 'go' | 'stop' | 'rewrite' | 'again' | 'accept'
  /** YOLO said go without asking. */
  auto?: boolean
  /** PLN corrected the spec before it went on. */
  corrected?: boolean
}

export type CheckItem = CheckTurn & (
  { role: Role; project_id: string; project_name: string } | { role: 'OPS'; kind: 'ask'; project_id?: string; project_name?: string }
)

export type CheckGroup = 'questions' | 'active' | 'recent'
export interface StandstillItem {
  id: string; kind: string; since: string; href: string
  what: string; why: string; meanwhile: string; passes_at?: string
  buttons: Partial<Record<'go' | 'skip' | 'stop', string>>
}

export type CheckIn = Record<CheckGroup, CheckItem[]> & {
  standstills?: StandstillItem[]
  releases?: import('./releases').Release[]
  cli_updates?: { provider: string; revision: string }[]
  server_update?: boolean
  /** Everything that waits for the person, as the header counts it. */
  waiting?: number
  totals: Record<CheckGroup, number>; merges?: MergeWait[]; messages?: MessageWait[]
  /** What an audit found in a public repository. */
  leaks?: Leak[]
  exposures?: Exposure[]; refusals?: Refusal[]; cards?: WaitingCard[]
  /** Open questions, by the chat that asked. */
  asked?: AskedGroup[]
  /** Launch forms an agent filled in that the person has not seen. */
  launches?: WaitingLaunch[]
}
/** What one chat has open with the person. */
export interface AskedGroup {
  project_id?: string; project_name?: string; role: Role | 'OPS'
  /** Missing once the chat is deleted. */
  conversation_id?: string; title?: string
  count: number; ids: string[]
  /** The first three. */
  questions: string[]
  role_message?: { from_role: string; kind: MessageKind; subject: string }
  created_ms: number
}
/** How a secret reached the agent's context. */
export type ExposureDirection = 'file' | 'command' | 'person' | 'model' | 'host'
/** Where a person makes, replaces and deletes a provider's key. Null without one. */
export type KeyPage = { at: string; url: string }
/** No safe shape: only the same value matches. The fingerprint stays on the server. */
export type ExposurePattern = { rule: string; key?: string; shape?: string }
/** The lines around a secret. The server masked them; of the value only its length is known. */
export type ExposurePassage = { before: string; length: number; after: string }
/** One place a secret was seen. Never the value. */
export type ExposurePlace = {
  /** On the newest place of an open warning, when the lines could be kept. */
  passage?: ExposurePassage
  /** The chat is the reader's own, so it opens. */
  own?: boolean
  pattern?: ExposurePattern; excepted?: boolean
  at: number; surface: string; detail?: string; direction: ExposureDirection
  chat?: string; run?: string; role?: string; chat_title?: string
}
/** A secret seen in an agent's context: a vault value (rotate it) or a token shape (information). */
export type Exposure = {
  id: string; kind: 'vault' | 'shape'; rule?: string
  entry_id?: string; entry_name?: string; entry_exists?: boolean; entry_project?: string
  key_page?: KeyPage | null
  project_id?: string; project_name?: string
  count: number; first_seen: string; last_seen: string
  status: 'open' | 'handled'; handled_by?: string; handled_at?: string
  places: ExposurePlace[]
}
/** One value the check found in what would go to GitHub. Never the value. */
export type RefusalFinding = {
  place: string; line?: number | null; commit?: string | null
  /** What an unknown key looks like, or a private detail is. A vault value has none, and no Allow. */
  kind?: string | null; key?: string | null
  /** The vault entry, for the server owner. */
  name?: string | null
  /** What to write instead of a private detail. Secrets have none. */
  stand_in?: string | null
}
/** Private details the server replaced in a run's files and pull request. */
export type Replaced = { run_id: string; repository: string; findings: RefusalFinding[]; can_allow: boolean }
/** Approved work the secret check kept from GitHub. */
export type Refusal = {
  id: string; run_id: string; project_id: string; project_name: string; conversation_id: string
  repository: string; since: number; findings: RefusalFinding[]; can_allow: boolean; can_repair: boolean
  /** Why DEV left a private detail in, in its own words. */
  reason?: string | null
}
/** A thread where two roles went back and forth until waking stopped. */
export type MessageWait = {
  thread_id: string; subject: string; limit: number; roles: [string, string]
  project_id?: string; project_name?: string; conversation_id?: string; from_conversation?: string
  created_at: string; held: 'hops' | 'hourly' | 'failed'
}
export type MessageKind = 'request' | 'escalation' | 'info' | 'done'
/** A role's message on a turn: the one that woke it, ones it read, ones it sent. */
export interface RoleMessage {
  id: string; thread_id: string; place: 'woke' | 'sent' | 'read'
  kind: MessageKind; body: string; created_at: string
  from_role: string; from_seat?: number; to_role: string; to_seat?: number
  from_project?: string; to_project?: string
  held?: 'hops' | 'hourly' | 'gone' | 'failed'; woke?: boolean; pending?: boolean
  reply?: { kind: MessageKind; body: string; created_at: string; from_role: string }
}
/** A pull request whose merge waits on the person: on GitHub, or for their word here. */
export type MergeWait = {
  run_id: string; project_id: string; project_name: string; number: number; repository: string
  url: string; conversation_id: string; since: number
  wait: 'approval' | 'blocked' | 'yours'
  /** `yours`: why a merge allowed for the whole sprint still waits. */
  why?: 'overlaps' | 'answered' | null
}

export interface Output {
  result_id?: string
  id: string
  name: string
  kind: 'image' | 'video' | 'markdown' | 'deck' | 'archive'
  url: string
  /** Null for evidence of work that still goes on. */
  expires_at: string | null
  expired: boolean
  size: number
  /** A file of work on a feature: no Keep, it goes after the work ends. */
  evidence: boolean
  /** Where the server owner moved it, in their home folder. */
  moved_to: string | null
  kept_at: string | null
  drive_round: number | null
  can_keep: boolean
  deadline_passed: boolean
}

export type FileKind = 'picture' | 'text' | 'pdf' | 'raw'
export interface ChatFile {
  id: string
  name: string
  bytes: number
  kind: FileKind
  /** Its chat was closed: only the name is left. */
  deleted?: true
  /** For a picture and a model that cannot see: who described it, or nobody (''). */
  sight?: string
  /** A picture the person marked up, and the spec it is attached to. */
  redline?: true
  spec?: string
}

export interface LiveInput {
  id: string
  stage?: 'development' | 'repair' | null
  round?: number | null
  unit?: number | null
  provider?: Lead['provider'] | null
  body: string
  /** Sent with files and no words: `body` is the host's. */
  unspoken?: true
  files?: ChatFile[]
  status: 'pending' | 'sending' | 'accepted' | 'missed' | 'unconfirmed'
  created_at: string
  accepted_at: string | null
}

export interface QuestionField {
  header: string
  question: string
  options: { label: string; description: string }[]
  multiple: boolean
  custom: boolean
  min: number
  max: number
}

export interface QuestionAnswer { choices: number[]; text: string }

export interface LiveQuestion extends Pick<LiveInput, 'id' | 'stage' | 'unit' | 'round'> {
  run_id: string
  role: Role
  provider: Lead['provider']
  fields: QuestionField[]
  answers: QuestionAnswer[] | null
  status: 'pending' | 'submitted' | 'sent' | 'skipped' | 'expired' | 'interrupted'
  created_ms: number
  expires_ms: number
  submitted_ms: number | null
  sent_ms: number | null
}

export interface JobSummary {
  id: number
  label: string
  state: 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled' | 'timed_out' | 'lost'
  exit_code: number | null
  cancel_requested: boolean
  /** Times it started over after the server went down. */
  restarts?: number
}

export interface Job extends JobSummary, WorkRefs {
  run_kind?: Kind
  project_id: string
  conversation_id: string | null
  source_run: string | null
  tree: string
  created_at: string
  started_at: string | null
  finished_at: string | null
  expired: boolean
  log?: string | null
  wake: Run['job_wake']
  follow_up: string | null
  follow_up_status: Status | null
}

/** Automatic repair: 1 on, 0 off. Records from before may hold 2 (on). */
export type RepairLimit = 0 | 1 | 2
export type UnitLimit = 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10

export interface WorkUnit {
  id: number
  order: number
  kind: 'build' | 'report'
  title: string
  task?: string
  /** How it is seen working, as PLN planned it. */
  verify?: string
  requires: number[]
  state: 'pending' | 'active' | 'done' | 'stopped'
  developer?: Lead | null
  route_reason?: string | null
  before?: string | null
  after?: string | null
  summary?: string | null
  resumed?: boolean
  started_ms?: number | null
  ended_ms?: number | null
}

/** A unit of a sprint whose units run side by side, with the run that builds it. */
export interface UnitRun {
  unit: number
  order: number
  title: string
  kind: 'build' | 'report'
  state: 'pending' | 'active' | 'done' | 'stopped'
  /** What it waits for, in a few words. */
  waits?: string
  /** The person went on without it. */
  left_out?: boolean
  started_ms?: number
  ended_ms?: number
  run?: string
  conversation_id?: string
  status?: Status
  stage?: Delivery['stage']
  progress?: string
  question?: string
  /** Paused at a usage limit: when it goes on. */
  resume_ms?: number
  rounds?: number
  check?: DeliveryRound['check']
  verdict?: DeliveryRound['verdict']
  /** The seat at work now. */
  seat?: string
  lane?: number
  lead?: Lead
}

export interface DriveReceipt {
  passed: boolean
  log?: string
  omitted: boolean
  proofs: { id: string; name: string; kind: string; sha256: string }[]
}

export interface CheckReceipt {
  label: string
  status: 'passed' | 'failed' | 'blocked' | 'skipped'
  checked_ms: number
  duration_ms: number | null
  tree: string
}

export interface Finding {
  severity: 'note' | 'low' | 'medium' | 'high'
  title: string
  body: string
}

export interface DeliveryRound {
  developer?: Lead
  dev_route_reason?: string | null
  base: string
  tree: string
  has_patch?: boolean
  binary_omitted?: boolean
  check: 'pending' | 'passed' | 'failed' | 'blocked' | 'unavailable'
  checks?: CheckReceipt[]
  /** The checks that failed, and whether each failed before this change too. */
  before?: { label: string; red: boolean }[]
  /** REV's word that the failed check does not come from this change. */
  unrelated?: { title: string; why: string }
  verification?: string
  drive?: DriveReceipt | null
  reviewer?: Lead | null
  route_reason?: string | null
  verdict?: 'approved' | 'changes_requested' | 'inconclusive' | 'stalled' | 'failed'
  /** REV gave no clear verdict and the person took the work as it is. */
  accepted?: boolean
  findings?: Finding[]
  flags?: string[]
  /** Checks GitHub reported red for this tree. */
  ci?: { failing: string[]; judged?: boolean }
  /** The default branch moved and made this round. `carried`: REV's approval of that round stands. `checked`: so does that round's check. */
  sync?: { conflicts?: string[]; both?: string[]; resolved?: boolean; carried?: number; checked?: number; sprint?: boolean }
  /** Its verification, once REV approved it. */
  verified?: Verified
  evidence?: string
  gaps?: string
}

/** What was seen when the finished work was used on a running copy (`src/delivery/verify.rs`). */
export interface Verified {
  lead: Lead
  route_reason?: string | null
  machines?: string[]
  summary: string
  criteria: { criterion: string; result: 'seen' | 'failed' | 'flagged' | 'noted' | 'production' | 'not_verified'; note?: string }[]
}

export interface Liberty {
  what: string
  where?: string
  why?: string
  /** The past decision it leaned on. */
  decision?: string
  /** How far it varies from the spec. */
  variance?: string
  /** The step that declared it, or Host, or Found in the code. */
  by: string
  mark: 'confirmed' | 'not_found' | 'undeclared' | 'unchecked' | 'host'
  note?: string
}

export interface LibertyReport { checked: boolean; skipped?: string; checker?: Lead; items: Liberty[] }

export interface Delivery {
  bot_pr?: BotSource
  bot_receipt?: Receipt
  stage: 'planning' | 'development' | 'checking' | 'driving' | 'review' | 'repair' | 'concluding' |
    'approved' | 'changes_requested' | 'blocked' | 'stalled' | 'failed' | 'concluded' | 'escalated' | 'resuming' |
    'correcting' | 'limited' | 'continuing' | 'merging'
  /** YOLO: delivered without stopping to ask. */
  yolo?: boolean
  /** What the team decided alone: YOLO liberties, or choices after a missed question. */
  liberties?: LibertyReport | null
  /** The step that stopped at a usage limit, or is about to continue after one. */
  paused?: LimitPause | null
  repairs?: RepairLimit
  review_rounds?: number
  continued_after?: number
  escalations?: Escalation[]
  max_units?: UnitLimit
  units?: WorkUnit[]
  /** 2: the units land on one sprint branch and go out in one pull request. */
  flow?: number
  /** That branch, once this run holds the joined work of its units. */
  branch?: string
  /** The units build side by side, each a run of its own (`Run.unit_runs`). */
  parallel?: boolean
  /** The commit of the default branch that has it. */
  merged?: string
  /** The unit of a sprint this run builds. */
  part?: { sprint: string; unit: number; of: number }
  active_unit?: number | null
  live_drive?: string | null
  legacy?: boolean
  planner?: Lead | null
  planner_fallback?: Fallback | null
  /** A mini-sprint: agreed before launch, so it is only built and reviewed. */
  agreed?: boolean
  plan?: {
    planner: Lead; route_reason?: string | null; tree: string; feasible: boolean
    spec?: string; reason: string; estimate_minutes?: [number, number]
  } | null
  conclusion?: {
    planner?: Lead | null; route_reason?: string | null; summary?: string; spec_id?: string; doc_id?: string
  } | null
  reviewer: Lead
  fallback: Fallback | null
  repairer: Lead | null
  repair_route_reason: string | null
  rounds: DeliveryRound[]
  scope?: string
}

interface HistoryStats {
  /** Workloads registered at thread start, not permission to use them. */
  codex_presets?: string[]
  turns: number
  compacted: number
  omitted: number
  bytes: number
  budget: number
  switched: boolean
  resumed: boolean
  native_compacted: boolean
  /** The reply's last request read this many tokens (`src/compaction.rs`). */
  context_tokens?: number
  context_window?: number
}
interface GuideReceipt {
  section: string | null
  source: string
  bytes: number
}

// A preflight may carry a guide receipt before any history was sent.
export function historyStats(stats?: Run['context_stats']) {
  return stats && 'bytes' in stats ? stats : undefined
}

type PublishedRecord = Omit<ItemRef, 'title'> & { title: string | null }

export type Leftover = {
  id: string
  source: 'cleanup' | 'sync' | 'publication'
  saved: boolean
  count: number
  size: number
  files: { path: string; size: number; dropped: boolean }[]
  at_ms: number
}
export interface Run extends WorkRefs {
  subagents?: number
  result_id?: string
  /** Recorded on the turn itself. Never infer earlier turns from the current roster. */
  lane?: number | null
  assignments?: { role: SeatRole; lane: number; step: string; round?: number; unit?: number; status: Status }[]
  delivery_documents?: { spec: PublishedRecord & { revision: number }; doc: PublishedRecord | null } | null
  delivery_flags?: PublishedRecord[] | null
  setup?: boolean
  mixed_helpers?: HelperReceipt | null
  research?: ResearchReceipt[]
  records?: RecordWrite[]
  card?: DeliveryCard
  role_messages?: RoleMessage[]
  /** What the role proposed to start in this turn: the launch form opens with it. */
  launch?: LaunchProposal
  /** A sprint started from a plain planner reply without a proposal. */
  plan_sprint?: { id: string; conversation_id: string }
  /** Current next step when the recorded sprint had no dev check. */
  check_advice?: string
  /** Placement of a stopped assignment on this person's board. */
  board?: {
    root: string
    history: boolean
    token?: string
    replaced_by?: { id: string; conversation_id: string; number: number }
    question_chat?: string
    request?: 'question' | 'answer' | 'working' | 'paused' | 'merge'
  }
  /** The role it offered to take the work to (src/handoff.rs). */
  handoff?: { to: Role; what: string; notes: string; replaced: boolean }
  spec_review?: {
    document_id: string; revision: number; number?: number; title?: string
    feature_id?: string; feature_ref?: ItemRef
  }
  stream_split?: { stream_id: string; number?: number; name: string; proposed: boolean }
  git_handoff?: boolean
  question?: string
  /** The units of a sprint that run side by side. */
  unit_runs?: UnitRun[] | null
  /** Paused by the person, or by PLN on their word: the next step waits. */
  on_hold?: boolean
  request_id: string | null
  delivery: Delivery | null
  lead_policy: { primary: Lead; fallback: Fallback; original?: { primary: Lead; fallback: Fallback } } | null
  route_reason: string | null
  /** Command access the run launched with. Absent on runs before 0076. */
  commands?: RunCommands | null
  /** A single turn that met a usage limit. */
  limited?: { provider: string; reset_at: number | null; choice?: 'wait' | 'close'; offer?: Lead | null; first?: Lead } | null
  /** Why the turn went on after a break (src/resume.rs). */
  resume?: 'restart' | 'sleep' | 'limit' | 'switch' | null
  /** Paused at a usage limit: it goes on by itself then. */
  resume_ms?: number | null
  /** Stopped at the usage reserve; the person can let it go over. */
  reserve_held?: boolean
  input_open: boolean
  live_message: string
  inputs: LiveInput[]
  /** Commands that waited for the person, and questions from before `sf_question`. */
  questions?: LiveQuestion[]
  /** What the person sent back to its questions, and what it asked itself. */
  answers?: AnswerCard[]
  asked?: { count: number; open: number }
  jobs: JobSummary[]
  job_wake: 'off' | 'pending' | 'queued' | 'skipped'
  job_parent: string | null
  /** REV uses a release here before it is published. */
  live_drive?: boolean
  /** A release this chat started stopped or needs a person: that brought this turn. */
  release_ended?: boolean
  job_followup: Pick<Run, 'id' | 'status' | 'progress' | 'input_open' | 'live_message' | 'timing' | 'cancel_requested' | 'resume_ms' | 'job_wake'> | null
  timing?: Timing | null
  cancel_requested: boolean
  cached_input_tokens: number | null
  skills: string[]
  feature_id: string | null
  workload: string | null
  model: string | null
  effort: string | null
  provider: 'codex' | 'claude' | 'opencode'
  model_override: boolean
  // `receipt`: how much of the answer of a DevOps or machine setup turn the host wrote.
  // `asks_dev`: ADM's message to DEV waits for the person's permission.
  context_stats: (((HistoryStats & { docs?: GuideReceipt }) | { docs: GuideReceipt }) & { receipt?: number; asks_dev?: boolean }) | null
  id: string
  conversation_id: string
  kind: Kind
  prompt: string
  /** Sent without words: `prompt` is the host's. */
  unspoken?: boolean
  /** What the person added to this message. */
  files?: ChatFile[]
  status: Status
  created_at: string
  finished_at: string | null
  progress: string
  answer: string
  diff: string
  diff_truncated: boolean
  dev: string
  machine_id: string
  environment_revision: number
  verify: string
  verification: string
  checks?: CheckReceipt[]
  packs: string[]
  worktree: string
  worktree_may_be_newer: boolean
  /** What was still in the worktree when the server cleared it after the merge. */
  leftovers?: Leftover[]
  /** A spec of the feature changed after launch. The work keeps its launch scope. */
  spec_changed?: boolean
  outputs: Output[]
}

/** How the engine read an entry. A marked entry is not applied. */
export type EntryMark = 'later' | 'one_case' | 'taken_back'

/** Why an entry is out of force. */
export type RetiredWhy = 'edited' | 'retired' | 'reworded' | 'combined' | 'replaced' | 'repeat' | 'distilled' | 'limit' |
  'now_global' | 'undone'

export interface Preference {
  id: string
  kind: 'preference'
  body: string
  /** This project, or with `global` all of the person's projects. */
  project_id: string | null
  global: boolean
  status: 'active' | 'retired'
  mark: EntryMark | null
  by_hand: boolean
  /** The revision to send with an edit. */
  revision: number
  created_at: string
  retired_why: RetiredWhy | null
  retired_at: string | null
  /** The entry that took its place, of either kind. */
  replaced_by: string | null
}

/** One entry as `/entries/{id}` reads it: as it was recorded, the entry that stands for it now,
    what that one was reworded or combined from, and for its owner what they said. */
export interface EntryView {
  entry: Decision | Preference
  now?: Decision | Preference
  from: { id: string; kind: 'decision' | 'preference'; body: string; why: RetiredWhy | null; number: number | null }[]
  evidence?: string[]
}

/** The counts of a person's own log of the last 30 days, as `/entries/log?counts=true` reads them. Codes and numbers only.
    Without `counts` the answer also holds the rows with their scores, for an audit. */
export interface EntryLog {
  counts: { event: string; action: EntryReceipt['action'] | null; reason: string | null; within: 'day' | 'week' | null; count: number }[]
  /** Their long records that have not had their pass, and the date of the oldest. */
  long_waiting: { count: number; since: string | null }
}

/** What the engine did to a person's entries, or a clean-up with the planner, with the current text of each. */
export interface EntryReceipt {
  id: string
  action: 'reworded' | 'combined' | 'replaced' | 'repeat' | 'widened' | 'placed' | 'related' | 'distilled' | 'left' | 'mark'
    | 'retired' | 'preference' | 'moved' | 'mark_lifted'
  at: string
  undone: boolean
  held: boolean
  project_id: string | null
  conversation_id: string | null
  /** The reply it shows under, once there is one. */
  run_id: string | null
  entry: EntryBrief | null
  others: EntryBrief[]
  /** The stream it was widened from, placed in, moved to, or is or was related to. */
  streams: (StreamRef | null)[]
  mark: EntryMark | null
  limit: number | null
  /** The clean-up it is part of, with how many decisions its list held before and after. */
  clean_up: { id: string; before: number; after: number } | null
}
export interface StreamRef {
  id: string
  number: number
  name: string
}
export interface EntryBrief {
  id: string
  kind: 'decision' | 'preference'
  body: string
  current: boolean
  revision: number
  number: number | null
  /** A preference for all their projects. */
  global: boolean
  /** The stream of a decision. None: the whole project, or a preference. */
  stream: StreamRef | null
}

export interface Decision extends ItemRef {
  kind: 'decision'
  project_id: string
  /** One line from chat. A longer record can contain Markdown. */
  memory: boolean
  /** The reader's own. Only the owner edits or retires it. */
  mine: boolean
  mark: EntryMark | null
  by_hand: boolean
  revision: number
  /** The stream it belongs to. None: the whole project. */
  stream: StreamRef | null
  /** The feature it was made on. It is where it came from and decides nothing. */
  made_on: ItemRef | null
  /** The other streams it holds for, and who set each. */
  related: (StreamRef & { by: 'engine' | 'person' })[]
  /** A long record in force: it waits for its pass, or a pass left it as it is. */
  distil: 'waits' | 'rests' | null
  /** Why a pass left it as it is: a code such as separate, too_long, timeout or undone. */
  distil_why: string | null
  /** The long record this line was distilled from. */
  distilled_from: { id: string; number: number } | null
  /** The lines a retired long record was distilled into. */
  distilled_into: { id: string; number: number }[]
  features: ItemRef[]
  later: boolean
  body: string
  created_at: string
  /** Whose decision it is. Null for a project's sole member. */
  author: string | null
  supersedes: string | null
  /** In force or out of force. */
  status: 'active' | 'superseded' | 'obsolete'
  retired_why: RetiredWhy | null
  retired_at: string | null
  /** The entry that took its place, of either kind. */
  replaced_by: string | null
  /** The stream it belongs to. A longer record without one goes by its features. */
  stream_id?: string | null
}

export type DecisionSummary = Omit<Decision, 'body' | 'project_id' | 'later' | 'by_hand' | 'stream_id' | 'supersedes' | 'distilled_from'>
export type PreferenceSummary = Omit<Preference, 'body' | 'by_hand'> & { title: string }

/** What approved work meant for its Roadmap card. */
/** What keeps a built card out of the next release. The chat only where it is the reader's own. */
export interface CardWait { text: string; url?: string; run_id?: string; conversation_id?: string }
export interface DeliveryCard {
  state: 'shipped' | 'asked' | 'built' | 'kept' | 'left'
  feature: ItemRef
  /** What the card still lacks, in PLN's or REV's words. */
  left?: string
  /** The version of the release with this work in it. */
  release?: string
  /** Of a built one: why the next release does not ship it yet. */
  waits?: CardWait
  /** Its pull request, while that is open. */
  pull_request?: { number: number; url: string }
}

/** A whole spec built, in Check in: ship its card, or keep it open. */
export interface WaitingLaunch {
  run_id: string
  project_id: string
  project_name: string
  conversation_id: string
  role: Role
  created_at: string
  proposal: LaunchProposal
}

export interface WaitingCard {
  run_id: string
  project_id: string
  project_name: string
  conversation_id: string
  created_at: string
  card: DeliveryCard
}

/** OpenCode as served from your own vault keys: provider ids (names only), `<id>/<model>`
 * choices, whether a legacy plaintext account.json awaits import, or the collaborator message. */
export type OpenCodeProfile = {
  status: 'configured' | 'unavailable'; models: string[]; providers?: string[]; legacy?: boolean; message?: string
}

/** What each role runs on without a saved preset. Null where the server uses the host default. */
export interface RoleDefaults {
  ready: boolean
  roles: Partial<Record<Role | 'OPS' | 'AUD', { lead: Lead | null; fallback: Fallback | null }>>
  /** What to connect while a role has no usable model. */
  connect?: string
}
/** Where a value comes from: the project's own, the global one, or what this release suggests. */
export type Source = 'project' | 'global' | 'suggested'
export const sourceNames: Record<Source, string> = { project: 'Project', global: 'Global', suggested: 'Suggested' }
/** What a project inherits of the settings only the server owner sets. */
export interface ServerDefaults {
  draft_prs: boolean
  /** The team a new project starts with. */
  team: Mode
  sources: Record<'commands' | 'draft_prs' | 'team', Source>
}
export interface State {
  server_ms: number
  questions: number
  live_board?: number
  plan_marks?: Record<string, string | null>
  chat_dispatch?: { title: string; context_stats: Run['context_stats']; cached_input_tokens: number | null; has_units: boolean } | null
  /** Changes with any of the person's questions (`/questions`). */
  questions_mark?: string
  mini_sprints: Run[]
  projects: Project[]
  invitations: Invitation[]
  project_id: string | null
  conversations: Thread[]
  agent_history?: AgentHistory[]
  agent_work?: AgentWork[]
  /** Still available in this chat, including earlier transcript pages. */
  retained_files?: string[]
  presets: Preset[]
  delivery_defaults: DeliveryDefaults | null
  /** The person's presets and delivery defaults for every project without its own. */
  global_presets: Preset[]
  global_delivery: DeliveryPolicies
  commands_default: CommandMode
  server_defaults: ServerDefaults
  opencode?: OpenCodeProfile | null
  role_defaults?: RoleDefaults | null
  conversation_id: string | null
  runs: Run[]
  linked_run: Run | null
  sprints: Run[]
  decisions: DecisionSummary[]
  personal_preferences: PreferenceSummary[]
  /** The owner's receipts of the last 30 days, the newest first. */
  entry_receipts: EntryReceipt[]
  /** The reader's list of decisions that a clean-up is offered for. */
  decision_clean_up: import('./starters').CleanUp | null
  /** Teammates' open Builds and Sprints. */
  team_work: TeamWork[]
  /** The project's release that is under way or did not finish. */
  release: import('./releases').Release | null
  user: string
  is_owner: boolean
  /** The version this server runs. */
  build: string
  /** How the last update ended, for the owner until they close it. */
  update_result: { ok: boolean; message: string } | null
  /** Percent of a plan's usage that holds new work. */
  reserve: number
  can_maintain?: boolean
  model: string
  effort: string
  preferences: {
    profile: string; style: string; theme: string
    converter_profile: Options['profile']; converter_style: Options['style']
  }
}

export function active(status?: Status | JobSummary['state']) {
  return status === 'running' || status === 'queued'
}

export const allRoles: Role[] = ['DEV', 'PLN', 'REV', 'ADM']

export function message(e: unknown): string {
  return e instanceof Error ? e.message : 'Something went wrong. Please try again.'
}

// A rejected request and a lost response require different retry advice.
export class ApiError extends Error {
  status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

export function timestamp(date: string, full = false) {
  const d = new Date(date)
  if (full) return d.toLocaleString()
  if (d.toDateString() === new Date().toDateString()) {
    return d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
  }
  return d.toLocaleDateString(undefined, { day: 'numeric', month: 'short' })
}

export async function api<T>(path: string, body?: unknown, signal?: AbortSignal, method: 'POST' | 'PUT' | 'DELETE' = 'POST'): Promise<T> {
  const response = await fetch('/api' + path, {
    signal,
    ...(body === undefined ? { cache: 'no-store' } : {
      method,
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  })
  if (!response.ok) {
    const data = await response.json().catch(() => null)
    throw new ApiError(response.status, data?.error ?? ('Subfloor returned ' + response.status + '. Please try again.'))
  }
  return response.json()
}
