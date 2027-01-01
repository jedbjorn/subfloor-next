import type { Run, State } from './api'

// What the server says about a change, and the parts of the workspace it
// touches. The sending side is `src/changes.rs`.

export type About = 'work' | 'queue' | 'github' | 'records' | 'decisions' | 'settings' | 'machines' |
  'releases' | 'research' | 'server' | 'attention'
/** `chat`: work on the open one. `any`: whatever it is about. `all`: every
    subject at once. */
export type Subject = About | 'chat' | 'any' | 'all'

/** Whatever is left out counts as all of it. */
export interface Change { project?: string; about?: About; chats?: string[] }

/** The text of a running turn. It travels in its event: nothing is read for it. */
export interface Live {
  project: string | null
  id: string
  conversation_id: string
  input_open: boolean
  active_unit: number | null
  progress: string
  live_message: string
}

/** The events since the last read, as one question to `/state`. */
export class Touched {
  /** Null once one of them may have changed everything. */
  private abouts: Set<About> | null = new Set()
  private projects: Set<string> | null = new Set()
  private chats: Set<string> | null = new Set()
  /** What the screens hear: of the open project, and of all of them. */
  readonly here = new Set<Subject>()
  readonly anywhere = new Set<Subject>()

  constructor(changes: Change[], data: State) {
    for (const change of changes) this.add(change, data)
  }

  get everything() { return !this.abouts }

  private add({ project, about, chats }: Change, data: State) {
    const open = !project || project === data.project_id
    if (!about && open) { this.abouts = null; return }
    if (!project) this.projects = null
    else this.projects?.add(project)
    const subjects: Subject[] = about ? [about, 'any'] : ['all']
    if (about === 'queue' || about === 'github') subjects.push('work')
    for (const subject of subjects) this.anywhere.add(subject)
    // The queue moved in a project that is not open, or that this person is
    // not in. Each waiting turn here says how many are before it, and nothing
    // else of it shows.
    const elsewhere = about === 'queue' && (project ? !open : !!chats && !chats.length)
    if (elsewhere) this.here.add('queue')
    if (elsewhere ? !queued(data) : !open) {
      // Its row, and what the app shows of every project.
      this.abouts?.add('attention')
      return
    }
    this.abouts?.add(about!)
    if (!elsewhere) for (const subject of subjects) this.here.add(subject)
    // Research from its own page shows in no chat.
    if (!subjects.includes('work') && (about !== 'research' || !chats)) return
    if (!chats || (about === 'queue' && queued(data))) this.chats = null
    else for (const id of chats) this.chats?.add(id)
    if (!elsewhere && (!chats || chats.includes(data.conversation_id ?? ''))) this.here.add('chat')
  }

  /** What `/state` reads for it. `chat`: the open one, whose turns the answer may carry. */
  ask(params: URLSearchParams, chat: string | undefined) {
    if (!this.abouts) return
    params.set('about', [...this.abouts].join(','))
    if (this.projects) params.set('projects', [...this.projects].join(','))
    // Without an open chat the server chooses one, and that takes the whole list.
    if (chat && this.chats && this.chats.size <= 20) params.set('chats', [...this.chats].join(','))
  }
}

function queued(data: State) {
  return data.conversations.some(t => t.status === 'queued') ||
    [...data.sprints, ...data.mini_sprints].some(r => r.status === 'queued' || r.job_followup?.status === 'queued')
}

function byChat<T>(old: T[], next: T[] | undefined, chats: Set<string>, chat: (row: T) => string, order: (a: T, b: T) => number) {
  return next && [...old.filter(row => !chats.has(chat(row))), ...next].sort(order)
}

/** Put a part over what is there. Null when it belongs to another view: then everything is read. */
export function merge(data: State, part: Partial<State>, asked: URLSearchParams): State | null {
  if (part.user !== data.user || part.project_id !== data.project_id ||
      (asked.has('conversation') && part.conversation_id !== data.conversation_id)) return null
  const rows = new Map(part.projects!.map(p => [p.id, p]))
  const projects = asked.get('projects')?.split(',').filter(id => id)
  if (projects?.some(id => !rows.has(id)) || part.projects!.some(p => !data.projects.some(o => o.id === p.id))) return null
  const next = { ...data, ...part,
    projects: projects ? data.projects.map(p => rows.get(p.id) ?? p) : part.projects! }
  const chats = asked.get('chats')
  if (chats !== null && part.conversations) {
    const only = new Set(chats.split(','))
    const newest = (a: Run, b: Run) => b.created_at.localeCompare(a.created_at) || a.id.localeCompare(b.id)
    next.conversations = byChat(data.conversations, part.conversations, only, t => t.id,
      (a, b) => b.updated_at.localeCompare(a.updated_at) || b.id.localeCompare(a.id))!
    next.sprints = byChat(data.sprints, part.sprints, only, r => r.conversation_id, newest)!
    next.mini_sprints = byChat(data.mini_sprints, part.mini_sprints, only, r => r.conversation_id, newest)!
  }
  return next
}

/** Show a turn's newest text wherever it stands. 'behind' when the turn itself moved on since the last read. */
export function speak(data: State, live: Live): State | 'behind' {
  let [behind, shown] = [false, false]
  const fits = (row: Pick<Run, 'status' | 'input_open'>, unit: number | null | undefined) => {
    if (row.status !== 'running') return false
    if (row.input_open !== live.input_open || (unit ?? null) !== (live.active_unit ?? null)) behind = true
    return true
  }
  const said = { progress: live.progress, live_message: live.live_message }
  const put = (rows: Run[]) => {
    const at = rows.findIndex(row => row.id === live.id || row.job_followup?.id === live.id)
    const row = rows[at]
    const wake = row?.job_followup
    if (!row || !(row.id === live.id ? fits(row, row.delivery?.active_unit) : fits(wake!, live.active_unit))) return rows
    shown = true
    const next = [...rows]
    next[at] = row.id === live.id ? { ...row, ...said } : { ...row, job_followup: { ...wake!, ...said } }
    return next
  }
  const [runs, sprints, mini_sprints] = [put(data.runs), put(data.sprints), put(data.mini_sprints)]
  const chat = data.conversations.findIndex(t => t.id === live.conversation_id && t.status === 'running' && t.running_id === live.id)
  if (behind) return 'behind'
  let { conversations } = data
  if (chat >= 0) {
    const preview = [...(live.input_open && live.live_message || live.progress)].slice(0, 240).join('')
    conversations = [...conversations]
    conversations[chat] = { ...conversations[chat], preview }
    shown = true
  }
  return !shown ? data : { ...data, runs, sprints, mini_sprints, conversations }
}
