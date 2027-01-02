import { active, api, ApiError, message, allRoles, type Role, type State, type Kind, type Run, type RepairLimit, type UnitLimit, type QuestionAnswer } from './api'

import { merge, speak, Touched, type Change, type Live, type Subject } from './changes'
import { emptyPlan, type CardDelivery, type Feature, type FeatureStatus, type Plan, type PlanDoc } from './planning'
import { featureLabel, specLabel, streamLabel } from './references'
import type { LeadRequest, Selection } from './models.svelte'
import type { HelperChoice } from './mixed'
import { adminViews, type AdminView } from './environments'
import { compact } from './viewport.svelte'
import type { Launch, Policy } from './deliveryDefaults'
import type { SprintCommand } from './sprintGo'
import { moveAttachments } from './attach.svelte'
import { used } from './projectOrder'
import { sameAgent } from './team'

export const tabs = ['Chats', 'Sprints', 'Roadmap', 'Docs', 'Flags', 'Decisions', 'Admin', 'Settings'] as const
export type Tab = typeof tabs[number]
const globalPages = ['1', 'server', 'vault', 'defaults', 'analytics', 'connections', 'research', 'dependabot', 'machines'] as const
export type GlobalPage = typeof globalPages[number]
type Location = {
  tab: Tab
  project?: string
  conversation?: string
  turn?: string
  draft?: Role
  lane?: number
  review?: string
  output?: string
  ops?: '1'
  /** Global settings. The original '1' address opens General. */
  global?: GlobalPage
  /** A vault kind whose Add form opens (from Research or Server settings). */
  add?: string
  /** A vault entry whose Rotate opens (from an exposure finding). */
  rotate?: string
  research?: '1'
  /** A research run to open on the Research page, by number or id. */
  run?: string
  stream?: string
  feature?: string
  doc?: string
  outputs?: '1'
  decision?: string
  /** Decisions view preset: a link to an entry that is out of force. */
  filter?: 'retired'
  flag?: string
  context?: string
  inbox?: '1'
  settings?: 'presets' | 'skills' | 'members' | 'github' | 'connections' | 'tokens' | 'releases'
  preset?: string
  admin?: AdminView
  target?: string
}
export type Draft = {
  prompt: string; kind: Exclude<Kind, 'sprint'>; selection: Selection; last?: string
  target?: string; busy?: boolean; error?: string
  update?: { id: string; run: string; files: string[] }
  review?: BuildReview | null
  helpers?: HelperChoice[] | null
  /** The New chat card chosen for this draft (starters.ts). */
  starter?: string
  /** The feature whose spec a sprint was started on. */
  feature?: string
  snapshot?: string
  choseLead?: boolean
  /** The person picked the preset or model themselves: it no longer follows Ask or Build. */
  picked?: boolean
  literal?: boolean
  sprint?: { command: SprintCommand; snapshot: string }
  retryText?: string
}
export type BuildReview = {
  reviewer: LeadRequest; repairs: RepairLimit; live_drive: boolean; yolo?: boolean
}
export type Assignment = {
  launch?: Launch
  prompt: string; kind: Kind; role: Role; conversation_id: string | null; lane?: number; planner_lane?: number
  /** What the work has to meet, apart from its scope. */
  criteria?: string
  sprint_go?: { number: number; user: string; from_run?: string }
  spec_review?: Run['spec_review']
  mixed_helpers?: HelperChoice[]
  stream_split?: { stream_id: string }
  selection: LeadRequest; feature_id?: string | null
  /** The task a new chat begins with (starters.ts). */
  starter?: string
  /** Added to the message (attach.svelte.ts). */
  files?: string[]
  reviewer?: LeadRequest; planner?: LeadRequest; repairs?: RepairLimit; live_drive?: boolean; max_units?: UnitLimit
  yolo?: boolean
  /** Null leaves it to the project. Left out, nothing merges. */
  merge_approved?: boolean | null
  /** The stopped sprint whose finished units this one keeps. */
  continues?: string
  expected_environment_revision?: number; expected_plan_revision?: number
  expected_scope?: { title: string; summary: string; criteria: string; specs: Record<string, number>; blockers: Record<string, string> }
  /** The turn whose launch proposal the person confirmed. */
  proposal?: string
  spec?: number
  plan_reply?: string
}
export type Submission = Assignment & { request_id: string; labels: string[] }

type QuestionDraft = {
  id: string
  project: string
  scope: string
  answers: QuestionAnswer[]
  retry?: { id: string; skip: boolean }
  busy?: boolean
  submitted?: boolean
  error?: string
}

export function draftScope(data: State) {
  return [data.user, data.project_id, data.delivery_defaults?.grant].join('/') + '/'
}

function readLocation(): Location {
  const params = new URLSearchParams(location.search)
  const tab = tabs.find(t => t.toLowerCase() === params.get('tab')) ?? 'Chats'
  const linked = !!(params.get('review') || params.get('output'))
  const draft = linked || params.has('conversation') ? undefined : allRoles.find(r => r === params.get('draft'))
  const settings = params.get('settings')
  return {
    tab, draft,
    lane: draft && draft !== 'ADM' && /^[1-9]$/.test(params.get('lane') ?? '') ? Number(params.get('lane')) : undefined,
    inbox: tab === 'Chats' && !linked && (params.get('inbox') === '1' ||
      (compact.current && !draft && !params.has('conversation'))) ? '1' : undefined,
    settings: settings === 'presets' || settings === 'skills' || settings === 'members' || settings === 'github' || settings === 'connections' || settings === 'tokens' || settings === 'releases' ? settings : undefined,
    preset: params.get('preset') || undefined,
    admin: adminViews.find(t => t === params.get('admin')),
    target: params.get('target') || undefined,
    stream: params.get('stream') || undefined,
    feature: params.get('feature') || undefined,
    doc: params.get('doc') || undefined,
    outputs: tab === 'Docs' && params.get('outputs') === '1' ? '1' : undefined,
    decision: params.get('decision') || undefined,
    filter: tab === 'Decisions' && params.get('filter') === 'retired' ? 'retired' : undefined,
    flag: params.get('flag') || undefined,
    context: params.get('context') || undefined,
    project: params.get('project') || undefined,
    conversation: params.get('conversation') || undefined,
    turn: tab === 'Chats' && !linked && !draft && params.get('conversation') ? params.get('turn') || undefined : undefined,
    review: params.get('review') || undefined,
    output: params.get('output') || undefined,
    ops: params.get('ops') === '1' ? '1' : undefined,
    global: params.get('ops') === '1' ? undefined : globalPages.find(p => p === params.get('global')),
    add: params.get('add') || undefined,
    rotate: params.get('rotate') || undefined,
    research: params.get('research') === '1' && params.get('ops') !== '1' && !params.get('global') ? '1' : undefined,
    run: params.get('research') === '1' ? params.get('run') || undefined : undefined,
  }
}

function href(route: Location) {
  const params = new URLSearchParams()
  for (const [key, value] of Object.entries(route)) {
    if (value) params.set(key, key === 'tab' ? String(value).toLowerCase() : String(value))
  }
  return '?' + params
}

/** The link the person opened the app with. A reload only shows again what was there, and
    the app fills in the address of the project the server fell back to. */
function openedLink() {
  if ((performance.getEntriesByType('navigation')[0] as PerformanceNavigationTiming)?.type !== 'navigate') return
  const route = readLocation()
  return route.project || route.conversation || route.review || route.output ? route : undefined
}

// A review or output can resolve to its owning chat without opening the transcript.
function transcript(route?: Location) {
  if (route?.tab !== 'Chats' || route.review || route.output || route.draft || route.global ||
      route.research || route.ops || (compact.current && route.inbox)) return
  return route.conversation
}

function viewParts(route: Location) {
  const parts = ['settings']
  if (!route.draft && (route.global === '1' || !route.global && !route.ops && !route.research &&
      route.tab === 'Settings' && !route.settings)) parts.push('dispatch')
  if (route.global || route.ops || route.research) return parts.join(',')
  if (route.tab === 'Chats' || route.output) parts.push('work')
  if (route.tab === 'Chats') {
    parts.push('board', 'release', 'entry_activity')
    if (!route.draft && !(compact.current && route.inbox)) parts.push('turns')
  }
  if (route.tab === 'Sprints') parts.push('board')
  if (route.tab === 'Decisions') parts.push('decisions', 'entry_activity')
  if (route.tab === 'Roadmap') parts.push('team')
  return parts.join(',')
}

type PlanPart = keyof Plan | 'feature_refs' | 'chat_features' | 'doc_refs' | 'flag_refs' | 'delivery'
function planParts(route: Location): PlanPart[] {
  if (route.research || route.global === 'research') return ['streams', 'doc_refs', 'feature_refs']
  if (route.global || route.ops) return []
  if (route.outputs || route.tab === 'Settings' || route.tab === 'Admin') {
    return route.output ? ['streams', 'feature_refs', 'doc_refs'] : []
  }
  const parts: PlanPart[] = ['streams', route.tab === 'Docs' || route.tab === 'Roadmap' ? 'docs' : 'doc_refs']
  if (route.tab === 'Chats' || route.tab === 'Roadmap') {
    parts.push(route.tab === 'Chats' ? 'chat_features' : 'features', 'runs', 'delivery')
  }
  else parts.push('feature_refs')
  if (route.tab === 'Flags') parts.push('flags')
  if (route.tab === 'Chats' || route.tab === 'Roadmap') parts.push('flag_refs')
  return parts
}

type PlanResponse = Partial<Plan> & { delivery?: CardDelivery[]; doc_refs?: PlanDoc[] }

class Workspace {
  data = $state.raw<State>()
  /** When the server said its time last (clock.svelte.ts). */
  receivedAt = $state(0)
  private heardOf = $state<Record<string, number>>({})

  /** Read again when this changed in the open project. Without a subject, when anything did. */
  here(...about: Subject[]) { return this.count('here', about) }
  /** The same over every project of the person. */
  anywhere(...about: Subject[]) { return this.count('anywhere', about) }

  private count(where: 'here' | 'anywhere', about: Subject[]) {
    return ['all', ...about.length ? about : ['any']].reduce((n, a) => n + (this.heardOf[where + ' ' + a] ?? 0), 0)
  }
  private tell(touched?: Touched) {
    const keys = !touched || touched.everything ? ['here all', 'anywhere all'] :
      [...[...touched.here].map(a => 'here ' + a), ...[...touched.anywhere].map(a => 'anywhere ' + a)]
    for (const key of keys) this.heardOf[key] = (this.heardOf[key] ?? 0) + 1
  }

  route = $state.raw<Location>(readLocation())
  private link = openedLink()
  private entering = transcript(this.link)
  private writing = Promise.resolve()
  plan = $state.raw<Plan>(emptyPlan)
  private listening = $state(false)
  stale = $state(false)
  connected = $derived(this.listening && !this.stale)
  syncMessage = $derived(this.stale ? 'Reconnecting · Showing last known activity' :
    this.listening ? '' : 'Live updates paused · Checking periodically')
  loading = $state(true)
  error = $state('')
  drafts = $state<Record<string, Draft>>({})
  project = $derived(this.data?.projects.find(p => p.id === this.data?.project_id))
  thread = $derived(this.route.draft ? undefined : this.data?.conversations.find(t => t.id === this.data?.conversation_id))
  private lastThreads = new Map<string, Pick<State['conversations'][number], 'id' | 'role' | 'lane'>>()
  private selectedAgent = $derived.by(() => {
    if (this.thread) return this.thread
    if (!this.data || this.route.draft || this.route.project !== this.data.project_id) return
    const last = this.lastThreads.get(draftScope(this.data))
    if (last?.id === this.route.conversation) return last
  })
  role = $derived(this.selectedAgent?.role ?? this.route.draft ?? 'DEV')
  lane = $derived(this.selectedAgent ? this.selectedAgent.lane ?? undefined : this.role === 'ADM' ? undefined : this.route.lane ?? 1)
  available = $derived(!this.lane || !!this.project?.seats?.some(s => s.role === this.role && s.lane === this.lane && s.state === 'open'))

  /** Quick starts stay on the selected agent for that role. */
  draftLane(role: Role) {
    return role === 'ADM' ? undefined : this.role === role ? this.lane ?? 1 : 1
  }

  /** When New chat was last pressed, for the moment the new chat opens with. */
  opened = $state(-Infinity)
  /** A person asked for a new chat: the model choice opens over it, once. */
  asked = $state(false)
  retainedFiles = $derived(this.data?.retained_files && new Set(this.data.retained_files))
  private older = $state.raw<Run[]>([])
  runs = $derived(this.thread ? [...this.older, ...this.data!.runs] : [])
  /** The last turn of the chat's own model. A release's live drive is REV's. */
  previous = $derived(this.runs.filter(r => !r.live_drive).at(-1))
  // Only the selected conversation carries the fields. Board rows can
  // identify the waiting run from the lightweight conversation index.
  question = $derived.by(() => {
    const run = this.runs.at(-1)
    if (run?.status !== 'running' || run.cancel_requested || !run.input_open) return
    return run.questions?.find(q => q.run_id === run.id && (q.status === 'pending' || q.status === 'submitted'))
  })
  questionRun = $derived(this.question?.run_id ?? this.data?.conversations.find(t => t.live_question_id)?.running_id)
  // One waiting lead. Keep unfinished replies in this tab across Check in,
  // review and project switches. Never restore one into another request.
  questionDraft = $state<QuestionDraft>()

  launch(expected: Policy | null, override = false, from_run?: string): Launch {
    const { user, delivery_defaults } = this.data!
    return { user, project: this.project!.id, grant: delivery_defaults!.grant,
      expected, override: override || undefined, from_run }
  }

  async loadOlder() {
    const cid = this.thread?.id
    const before = this.runs[0]?.id
    if (!cid || !before) return 0
    const page = await api<Run[]>('/conversations/' + cid + '/turns?before=' + before)
    if (this.thread?.id !== cid || this.runs[0]?.id !== before) return 0
    this.older = [...page, ...this.older]
    return page.length
  }
  // A deep link may reference a single turn outside the loaded transcript.
  // Keep the transcript and its pagination cursor contiguous.
  linkedRuns = $derived.by(() => {
    const linked = this.data?.linked_run
    return linked && linked.conversation_id === this.data?.conversation_id && !this.runs.some(r => r.id === linked.id)
      ? [linked, ...this.runs] : this.runs
  })
  outputGroup = $derived(this.linkedRuns.find(r => r.outputs.some(o => o.id === this.route.output))?.outputs)
  output = $derived(this.outputGroup?.find(o => o.id === this.route.output))

  private request?: AbortController
  /** What arrived since the last read began. */
  private waiting: Change[] = []
  /** Text that arrived while a read was under way: the answer may be older. */
  private spoken = new Map<string, Live>()
  private last = 0
  private moving = 0
  private dirty = false
  private resuming = false
  private later?: ReturnType<typeof setTimeout>
  private planView = ''
  private previousViews = new Map<string, Location>()
  private firstSubmission?: { origin: string; id: string }

  // Agents save in bursts, and every open screen hears each save. The first
  // one shows at once, the rest together a second later.
  private heard(change: Change) {
    if (document.hidden || this.resuming) {
      this.dirty = true
      return
    }
    this.waiting.push(change)
    this.next()
  }

  // What arrives during a read waits for its end.
  private next() {
    if (document.hidden || this.resuming || this.request || this.later || this.moving || !this.waiting.length) return
    const wait = this.last + 1000 - performance.now()
    if (this.last && wait > 0) {
      this.later = setTimeout(() => { this.later = undefined; this.next() }, wait)
      return
    }
    this.last = performance.now()
    void this.refresh(this.waiting)
  }

  private speak(live: Live) {
    if (this.request) this.spoken.set(live.id, live)
    if (!this.data || !this.connected || live.project !== this.data.project_id) return
    const next = speak(this.data, live)
    if (next !== 'behind') this.data = next
    else this.heard({ project: this.data.project_id ?? undefined, about: 'work', chats: [live.conversation_id] })
  }

  /** Read the workspace: all of it, or what the events touched. */
  async refresh(changes?: Change[]) {
    this.request?.abort()
    this.waiting = []
    this.spoken.clear()
    const request = this.request = new AbortController()
    const signal = AbortSignal.any([request.signal, AbortSignal.timeout(15_000)])
    const params = new URLSearchParams()
    if (this.route.project) params.set('project', this.route.project)
    if (this.route.conversation) params.set('conversation', this.route.conversation)
    if (!this.route.conversation && this.firstSubmission?.origin === href(this.route)) {
      params.set('request_id', this.firstSubmission.id)
    }
    if (!this.route.global && !this.route.ops && !this.route.research) {
      if (this.route.review) params.set('review', this.route.review)
      if (this.route.output) params.set('output', this.route.output)
    }
    params.set('parts', viewParts(this.route))
    const plan = planParts(this.route)
    if (plan.length) params.set('plan', plan.join(','))
    const touched = changes && this.data && !this.loading && !this.stale ? new Touched(changes, this.data) : undefined
    const whole = !touched || touched.everything
    if (!whole) touched.ask(params, this.route.conversation)
    try {
      const answer = await api<Partial<State>>('/state?' + params, undefined, signal)
      if (request.signal.aborted) return
      const read = whole ? {
        conversations: [], runs: [], sprints: [], mini_sprints: [], linked_run: null, conversation_id: null,
        team_work: [], decisions: [], personal_preferences: [], entry_receipts: [], decision_clean_up: null,
        release: null,
        ...answer,
      } as State : merge(this.data!, answer, params)
      if (!read) { void this.refresh(); return }
      let data = read
      const receivedAt = performance.now()
      if (this.data && data.user !== this.data.user) {
        location.replace('/')
        return
      }
      const current = data.projects.find(p => p.id === data.project_id)
      const view = current && plan.length ? current.id + '/' + plan.join(',') : ''
      const reset = view !== this.planView || this.stale
      const changed = reset ? plan : plan.filter(part => {
        const key = part === 'flag_refs' ? 'flags' : part === 'doc_refs' ? 'docs' : part
        return data.plan_marks?.[key] !== this.data?.plan_marks?.[key]
      })
      if (view && current && changed.length) {
        const answer = await this.getPlan(current.id, changed, signal)
        if (request.signal.aborted) return
        this.plan = this.mergePlan(reset ? emptyPlan : this.plan, answer)
      } else if (reset) this.plan = emptyPlan
      this.planView = view
      this.error = ''
      this.stale = false
      if (this.data?.conversation_id !== data.conversation_id || !data.runs.length) this.older = []
      else if (this.older.length && this.data && data.runs[0]?.id !== this.data.runs[0]?.id) {
        const first = this.data.runs.findIndex(r => r.id === data.runs[0]?.id)
        this.older = first < 0 ? [] : [...this.older, ...this.data.runs.slice(0, first)]
      }
      for (const live of this.spoken.values()) {
        const next = speak(data, live)
        if (next === 'behind') this.heard({ project: live.project ?? undefined, about: 'work', chats: [live.conversation_id] })
        else data = next
      }
      // Refresh retained file metadata even if the linked turn is in older history.
      if (data.linked_run && this.older.length) {
        const linked = data.linked_run
        this.older = this.older.map(run => run.id === linked.id ? linked : run)
      }
      // A membership change rotates the grant. Keep only the operator's
      // unsent words when the same account stays in the same project.
      if (current && this.data?.project_id === current.id && draftScope(this.data) !== draftScope(data)) {
        const old = draftScope(this.data)
        this.lastThreads.delete(old)
        for (const [key, draft] of Object.entries(this.drafts)) {
          if (!key.startsWith(old)) continue
          if (draft.prompt.trim()) {
            this.drafts[draftScope(data) + key.slice(old.length)] = {
              kind: 'ask', literal: true, prompt: draft.prompt,
              target: 'access-changed', selection: { workload: draft.selection.workload },
              error: 'Project access changed. Check your draft before sending.',
            }
          }
          delete this.drafts[key]
        }
        for (const key of Object.keys(this.pending)) if (key.startsWith(old)) delete this.pending[key]
        moveAttachments(old, draftScope(data))
      }
      this.receivedAt = receivedAt
      if (!this.route.draft && !this.route.review && !this.route.output) {
        const selected = data.conversations.find(t => t.id === data.conversation_id)
        if (selected) {
          const { id, role, lane } = selected
          this.lastThreads.set(draftScope(data), { id, role, lane })
        }
      }
      this.data = data
      this.tell(touched)
      if (this.link) {
        // A link to a project that is not there lands on another one.
        const { project, conversation, review, output } = this.link
        if (data.project_id && (conversation || review || output || project === data.project_id)) used(data.user, data.project_id)
        this.link = undefined
      }
      if (this.previousViews.size) {
        const accessible = new Set(data.projects.map(p => p.id))
        for (const id of this.previousViews.keys()) if (!accessible.has(id)) this.previousViews.delete(id)
      }
      // An interrupted unsent reply remains available to copy until the
      // next question. Drop it on submission, changed access or removal.
      const local = this.questionDraft
      if (local && (!data.projects.some(p => p.id === local.project) ||
        (local.project === data.project_id && local.scope !== draftScope(data)) ||
        data.runs.some(run => run.questions?.some(q => q.id === local.id && q.submitted_ms !== null)))) {
        this.questionDraft = undefined
      }
      const project = data.project_id ?? undefined
      const conversation = this.route.draft ? undefined : data.conversation_id ?? undefined
      if (project !== this.route.project || conversation !== this.route.conversation) {
        this.route = { ...this.route, project, conversation }
      }
      history.replaceState(history.state, '', href(this.route))
      this.rememberEntry()
    } catch (e) {
      if (request.signal.aborted) return
      // Only a whole read says that the view itself is gone.
      if (!whole && e instanceof ApiError && e.status < 500) { void this.refresh(); return }
      // Keep the current chat (including the keyboard and draft) mounted
      // during a network failure. Never retain it on an access error.
      this.stale = !(e instanceof ApiError) || e.status >= 500
      if (!this.stale) {
        this.data = undefined
        this.previousViews.clear()
        this.lastThreads.clear()
        this.questionDraft = undefined
        this.older = []
        this.plan = emptyPlan
        this.planView = ''
      }
      if (!this.stale || this.loading || !this.data) this.error = message(e)
    } finally {
      if (!request.signal.aborted) {
        this.loading = false
        this.request = undefined
        this.next()
      }
    }
  }

  // Only an explicit transition into the foreground transcript can move
  // Current. Server refreshes, drafts, inbox previews and inactive windows
  // never compete with another window for that marker.
  private rememberEntry() {
    if (!this.entering || document.hidden) return
    const conversation = this.entering
    this.entering = undefined
    if (transcript(this.route) !== conversation || this.thread?.id !== conversation) return
    // A split can be waiting for its first available agent. Remember
    // that entry only while this very chat stays open.
    if (!this.thread.lane) {
      if (this.thread.role !== 'ADM' && active(this.thread.status)) this.entering = conversation
      return
    }
    this.writing = this.writing.then(async () => {
      await api('/conversations/' + conversation + '/current', {}, AbortSignal.timeout(10_000))
      if (!this.connected) this.heard({})
    }).catch(() => {
      if (this.route.conversation === conversation) this.heard({})
    })
  }

  private routeTo(next: Location, enter = true) {
    const changed = this.route.conversation !== next.conversation || this.route.project !== next.project ||
      this.route.tab !== next.tab || this.route.draft || this.route.inbox || this.route.review
    this.entering = enter && changed ? transcript(next) : undefined
    // Going to another project is the person using it.
    if (this.data && next.project && next.project !== this.route.project) used(this.data.user, next.project)
    // Remember the underlying page in this window. A project switch should
    // return to the selected chat or draft without reopening a dialog.
    if (!this.loading && !this.error && this.route.project && this.route.project !== next.project) {
      this.previousViews.set(this.route.project, { ...this.route, global: undefined, ops: undefined, research: undefined, run: undefined,
        output: undefined })
    }
    const newView = !!this.project && (viewParts(next) !== viewParts(this.route) ||
      planParts(next).join(',') !== planParts(this.route).join(','))
    const needsData = this.loading || !!this.error || next.project !== (this.data?.project_id ?? undefined) || newView ||
      (!next.draft && next.conversation !== (this.data?.conversation_id ?? undefined)) ||
      (next.review && !this.linkedRuns.some(r => r.id === next.review && r.kind !== 'ask')) ||
      (next.output && !this.linkedRuns.some(r => r.outputs.some(o => o.id === next.output)))
    const linkChanged = next.review !== this.route.review || next.output !== this.route.output
    this.route = next
    if (needsData) this.loading = true
    if (needsData || (linkChanged && this.request)) void this.refresh()
    else this.rememberEntry()
  }

  navigate(next: Partial<Location>) {
    // A denied deep link has no workspace to return to. The operator can
    // still open their personal settings without retrying that private link.
    if (next.global && this.error && !this.data) {
      this.openLocation({ tab: 'Chats', global: '1', inbox: compact.current ? '1' : undefined })
      return
    }
    const route = { ...this.route, output: undefined, add: undefined, rotate: undefined,
      ...('global' in next ? {} : { turn: undefined, review: undefined }),
      ...(next.global ? { ops: undefined } : {}),
      ...(next.tab || next.ops ? { global: undefined } : {}),
      ...(next.tab || next.ops || next.global || next.conversation || next.draft ? { research: undefined, run: undefined } : {}),
      ...(next.research ? { global: undefined, ops: undefined } : {}),
      ...(next.tab ? { ops: undefined, decision: undefined, filter: undefined, feature: undefined, flag: undefined, doc: undefined, inbox: undefined,
        settings: undefined, preset: undefined, admin: undefined, target: undefined, outputs: undefined } : {}), ...next }
    // A review's Chat button deliberately clears review. Leaving via a tab
    // instead restores the selection behind the preview, never its owner.
    if (!route.review && !route.output && !('conversation' in next) && !('review' in next) &&
        (this.route.review || this.route.output || history.state?.closedOutput)) {
      Object.assign(route, this.beforePreview())
    }
    if (!route.draft || route.draft === 'ADM') route.lane = undefined
    this.openLocation(route, !next.tab || !!next.conversation)
  }

  private beforePreview() {
    const saved = history.state?.beforePreview
    if (saved && saved.project === this.route.project && saved.user === this.data?.user) {
      const { conversation, draft, lane, context } = saved
      return { conversation, draft, lane, context }
    }
    // Standalone links have no local origin. Use this agent's Current chat.
    const thread = this.thread
    const current = thread && this.data?.agent_history?.find(h => sameAgent(h, thread))?.current
    return { conversation: current }
  }

  private openLocation(route: Location, enter = true) {
    if (href(route) === location.search) return
    const { project, conversation, draft, lane, context } = this.route
    const preview = (route.review || route.output) && project && route.project === project
    const beforePreview = preview ? { project, user: this.data?.user,
      ...(this.route.review || this.route.output || history.state?.closedOutput
        ? this.beforePreview() : { conversation, draft, lane, context }) } : undefined
    history.pushState(route.output || preview ? { viewer: !!route.output, beforePreview } : null, '', href(route))
    this.routeTo(route, enter)
  }

  /** Whose DevOps this person may chat with: the server's, or as an admin the open project's. */
  get opsPlace(): 'server' | 'project' | undefined {
    if (this.data?.is_owner) return 'server'
    return this.data && this.project?.role === 'admin' ? 'project' : undefined
  }

  /** `project`: for an admin's DevOps of a project that is not the open one. */
  devOps(project = this.route.project) {
    if (this.data?.is_owner) this.navigate({ ops: '1' })
    else if (project && project !== this.route.project) {
      this.navigate({ tab: 'Chats', project, conversation: undefined, draft: undefined, context: undefined, stream: undefined, ops: '1' })
    } else if (this.opsPlace) this.navigate({ ops: '1' })
  }

  switchProject(project?: string) {
    if (project && project === this.route.project && !this.error) {
      this.navigate({ global: undefined, ops: undefined, research: undefined, run: undefined })
      return
    }
    const previous = project && this.previousViews.get(project)
    if (previous && this.data?.projects.some(p => p.id === project)) {
      this.openLocation(previous)
      return
    }
    this.navigate({ project, tab: 'Chats', inbox: compact.current ? '1' : undefined, conversation: undefined,
      draft: undefined, context: undefined, stream: undefined })
  }

  showInbox() {
    this.navigate({ tab: 'Chats', inbox: '1' })
  }

  openThread(conversation: string, review?: string, project = this.route.project) {
    const same = conversation === this.route.conversation && this.route.tab === 'Chats' && !this.route.inbox && !this.route.review
    this.navigate({ tab: 'Chats', project, conversation, review, draft: undefined, context: undefined,
      stream: project === this.route.project ? this.route.stream : undefined })
    if (same && !this.loading && !review) {
      this.entering = conversation
      this.rememberEntry()
    }
  }

  /** Empty-agent navigation is passive, including on Back and reload. */
  selectEmpty(draft: Role, lane?: number) {
    this.opened = -Infinity
    this.asked = false
    this.navigate({ tab: 'Chats', draft, lane, conversation: undefined, context: undefined })
  }

  newChat(draft: Role, context?: string, lane = this.draftLane(draft)) {
    this.opened = performance.now()
    this.navigate({ tab: 'Chats', draft, lane, conversation: undefined, context })
    if (this.project) void api('/projects/' + this.project.id + '/new-chat', { role: draft, lane }).catch(() => {})
  }

  /** New chat as the person's own click. Quick starts, links and hand-offs bring their preset and use `newChat`. */
  askNewChat(draft: Role, context?: string, lane = this.draftLane(draft)) {
    this.newChat(draft, context, lane)
    this.asked = true
  }

  outputLink(output: string) {
    // A copied proof URL must resolve on its own, even from inside Review.
    // The server selects its owning project and chat after authorization.
    return href({ tab: 'Chats', output })
  }

  closeOutput() {
    if (history.state?.viewer) {
      history.back()
    } else {
      this.routeTo({ ...this.route, output: undefined }, false)
      history.replaceState({ closedOutput: true }, '', href(this.route))
    }
  }

  private getPlan(pid: string, parts: PlanPart[], signal?: AbortSignal, item?: string, details = false) {
    const params = new URLSearchParams({ parts: parts.join(',') })
    if (item) params.set('item', item)
    if (details) params.set('details', 'true')
    return api<PlanResponse>('/projects/' + pid + '/plan?' + params, undefined, signal)
  }

  private mergePlan(previous: Plan, { delivery, doc_refs, ...answer }: PlanResponse): Plan {
    const next = { ...previous, ...answer }
    if (doc_refs) next.docs = doc_refs
    if (delivery || answer.features) {
      const marks = new Map((delivery ?? previous.features).map(row => [row.id, row]))
      next.features = next.features.map(feature => ({
        ...feature, delivered: marks.get(feature.id)?.delivered, release: marks.get(feature.id)?.release,
      }))
    }
    return next
  }

  async savePlan(kind: 'streams' | 'features' | 'docs' | 'flags' | 'split', body: unknown) {
    const project = this.project!.id
    const saved = await api<{ id: string }>('/projects/' + project + '/' + kind, body)
    if (project === this.project?.id) {
      await this.refresh(this.request ? undefined : [...this.waiting, { project, about: 'records' }])
    }
    return saved.id
  }

  /** Change a card or flag over what is saved right now, which an open screen may not have yet. */
  async editPlan<K extends 'features' | 'flags'>(kind: K, id: string, change: (live: Plan[K][number]) => object) {
    const project = this.project!.id
    const live = (await this.getPlan(project, [kind], undefined, id, true))[kind]?.[0]
    if (!live || project !== this.project?.id) throw new Error('This item is no longer there.')
    return this.savePlan(kind, { id, ...change(live) })
  }

  async getFeature(id: string, signal?: AbortSignal): Promise<Feature & { criteria: string }> {
    const project = this.project!.id
    const result = await this.getPlan(project, ['features'], signal, id, true)
    const feature = result.features?.[0]
    if (!feature || project !== this.project?.id) throw new Error('This item is no longer there.')
    return { ...feature, criteria: feature.criteria ?? '' }
  }

  async moveCard(id: string, status: FeatureStatus) {
    const project = this.project!.id
    const scope = draftScope(this.data!)
    this.moving++
    try {
      const { previous_stamp, ...card } = await api<Feature & { previous_stamp: string }>(
        '/projects/' + project + '/features', { id, status })
      if (!this.data || draftScope(this.data) !== scope || this.stale) return
      const old = this.plan.features.find(feature => feature.id === id)
      if (!old || old.revision > card.revision) return
      this.plan = { ...this.plan, features: this.plan.features.map(feature => feature.id === id ? card : feature) }
      const marks = this.data.plan_marks
      if (marks?.features && card.stamp && old.stamp === previous_stamp) {
        const [rows, links] = marks.features.split('/')
        // Replace only this card's contribution. Concurrent changes on
        // other cards and their links still invalidate the list.
        const next = BigInt(rows) ^ BigInt(previous_stamp) ^ BigInt(card.stamp)
        this.data = { ...this.data, plan_marks: { ...marks, features: next + '/' + links } }
      }
    } finally {
      this.moving--
      this.next()
    }
  }

  async searchCardCriteria(query: string, signal: AbortSignal) {
    const params = new URLSearchParams({ parts: 'criteria_matches', query })
    return (await api<{ criteria_matches: string[] }>('/projects/' + this.project!.id + '/plan?' + params, undefined, signal)).criteria_matches
  }

  getDoc(id: string) {
    return api<PlanDoc & {body: string}>('/projects/' + this.project!.id + '/docs/' + encodeURIComponent(id))
  }

  // Only unconfirmed submissions survive in this tab. Freeze the original
  // lead, reviewer and revisions across a reconnect or a preset change.
  pending = $state<Record<string, Submission>>({})

  // Keep the scope the operator saw before the first attempt. A later
  // refresh may rename a feature, move a spec or change a stream.
  private submissionLabels(request: Assignment) {
    const labels = []
    let feature = request.feature_id ?? (request.conversation_id ? this.previous?.feature_id : null)
    if (request.spec_review) {
      const { document_id, revision } = request.spec_review
      const doc = this.plan.docs.find(d => d.id === document_id && d.revision === revision)
      labels.push(specLabel(doc ?? { revision }))
      feature = doc?.feature_id
    }
    if (request.stream_split) {
      const stream = this.plan.streams.find(s => s.id === request.stream_split!.stream_id)
      labels.push(stream ? streamLabel(stream) : 'Stream unavailable')
    }
    if (feature) labels.push(featureLabel(this.plan.features.find(f => f.id === feature)))
    return labels
  }

  receipt(request: Submission) {
    const runs = request.kind === 'sprint' ? this.data?.sprints : this.data?.runs
    return runs?.find(run => run.request_id === request.request_id)
  }

  async send(key: string, assignment: Assignment | Submission, { fromPreview = false } = {}) {
    const project = this.project!.id
    used(this.data!.user, project)
    // On the first chat in a project a live receipt can populate the
    // background conversation while the operator is still outside Chats.
    const dedicated = fromPreview || assignment.spec_review || assignment.stream_split
    const locationKey = () => dedicated ? href({ ...this.route, conversation: undefined }) : location.search
    const origin = locationKey()
    const { kind, role, conversation_id } = assignment
    const last = this.runs.at(-1)?.id
    const request = 'request_id' in assignment ? assignment :
      { ...assignment, request_id: crypto.randomUUID(), labels: this.submissionLabels(assignment) }
    // Display labels are local to this tab, never part of the idempotent POST.
    const { labels, ...payload } = request
    const opening = dedicated && !this.route.conversation ? { origin, id: request.request_id } : undefined
    if (opening) this.firstSubmission = opening
    const post = () => api<{ id: string; conversation_id: string }>(
      '/projects/' + project + '/runs', payload, AbortSignal.timeout(20_000))
    let result: { id: string; conversation_id: string }
    try {
      result = this.receipt(request) ?? await post().catch(e => {
        if (e instanceof ApiError && e.status < 500) throw e
        // A live receipt is conclusive. Otherwise retry the exact POST once.
        const receipt = this.receipt(request)
        if (receipt) return receipt
        // A private preview must recheck access and its source revision before every attempt.
        if (fromPreview || this.stale || locationKey() !== origin || (conversation_id && last !== this.runs.at(-1)?.id)) throw e
        return post()
      })
    } catch (e) {
      void this.refresh()
      if (e instanceof ApiError && e.status < 500) {
        delete this.pending[key]
        throw e
      }
      this.pending[key] = request
      throw new Error('Couldn’t confirm delivery.')
    } finally {
      if (this.firstSubmission === opening) this.firstSubmission = undefined
    }
    delete this.pending[key]
    if (project !== this.project?.id || locationKey() !== origin) return result.conversation_id
    if (kind === 'sprint') {
      // A sprint's envelope has its own chat. Launching it must not replace
      // the interactive draft or transcript the person returns to.
      this.navigate({ tab: 'Sprints' })
    } else if (dedicated || (role === this.role && conversation_id === (this.thread?.id ?? null))) {
      this.openThread(result.conversation_id)
    }
    if (!this.loading) void this.refresh()
    return result.conversation_id
  }

  start(onAttentionChange: () => void) {
    let socket: WebSocket
    let retry: ReturnType<typeof setTimeout>
    let probe: ReturnType<typeof setTimeout>
    let delay = 1000
    let started = false
    let hidden = document.hidden
    const disconnect = () => {
      clearTimeout(retry)
      clearTimeout(probe)
      clearTimeout(this.later)
      this.later = undefined
      socket.onopen = socket.onmessage = socket.onclose = null
      socket.close()
      this.listening = false
    }
    const ready = () => {
      clearTimeout(probe)
      this.resuming = false
      if (document.hidden) return
      if (this.dirty) {
        this.dirty = false
        this.last = 0
        this.heard({})
      } else {
        this.rememberEntry()
      }
    }
    const connect = () => {
      const protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
      socket = new WebSocket(protocol + '//' + location.host + '/api/events?details=true')
      socket.onopen = () => {
        this.listening = true
        delay = 1000
        // The server is subscribed before the upgrade. Changes during the
        // first read queue behind it, and a reconnect covers the gap.
        if (started) {
          this.dirty = true
          ready()
        } else {
          this.resuming = this.dirty = false
          void this.refresh()
        }
        started = true
      }
      socket.onmessage = ({ data }) => {
        if (data.startsWith('{')) {
          let change: Change & { live?: Live }
          try { change = JSON.parse(data) }
          catch { this.heard({}); return }
          if (change.live) {
            if (document.hidden || this.resuming) this.dirty = true
            else this.speak({ ...change.live, project: change.project ?? null })
          } else {
            if (change.about === 'attention') onAttentionChange()
            this.heard(change)
          }
        } else if (data === 'pong') {
          if (this.resuming) ready()
        } else if (data === 'revalidate' || data === 'access-changed') {
          // A read already in flight can predate a membership change.
          this.stale = true
          this.dirty = false
          if (data === 'revalidate') void this.refresh()
          else location.replace('/')
        } else this.heard({})
      }
      socket.onclose = () => {
        clearTimeout(probe)
        this.listening = false
        if (!started) {
          started = true
          void this.refresh()
        }
        retry = setTimeout(connect, delay)
        delay = Math.min(delay * 2, 15000)
      }
    }
    const resume = () => {
      if (document.hidden) {
        hidden = true
        this.dirty ||= this.waiting.length > 0
        this.waiting = []
        clearTimeout(this.later)
        this.later = undefined
        return
      }
      if (!hidden) return
      hidden = false
      this.resuming = true
      if (socket.readyState === WebSocket.OPEN) {
        // A suspended phone can still report OPEN on a dead socket.
        socket.send('ping')
        clearTimeout(probe)
        probe = setTimeout(online, 1500)
      } else if (socket.readyState !== WebSocket.CONNECTING) {
        online()
      }
    }
    const online = () => {
      disconnect()
      connect()
    }
    const offline = () => {
      // A read that was already in flight would report the lost connection as live.
      this.request?.abort()
      this.request = undefined
      this.stale = true
    }
    const check = setInterval(() => {
      if (!document.hidden && !this.listening && !this.request) {
        started = true
        this.dirty = false
        void this.refresh()
      } else if (!document.hidden && this.stale && !this.request) {
        void this.refresh()
      }
    }, 5000)
    const back = () => this.routeTo(readLocation())
    document.addEventListener('visibilitychange', resume)
    window.addEventListener('online', online)
    window.addEventListener('offline', offline)
    window.addEventListener('popstate', back)
    connect()
    return () => {
      window.removeEventListener('popstate', back)
      window.removeEventListener('offline', offline)
      window.removeEventListener('online', online)
      document.removeEventListener('visibilitychange', resume)
      this.request?.abort()
      clearInterval(check)
      disconnect()
    }
  }
}

export const workspace = new Workspace()
