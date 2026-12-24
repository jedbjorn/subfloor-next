import { api, ApiError, message } from './api'
import { answered, current, submission, type Question, type QuestionDraft } from './questions'
import { compact } from './viewport.svelte'

function stored<T>(key: string, fallback: T): T {
  try { return JSON.parse(localStorage.getItem(key) ?? '') ?? fallback } catch { return fallback }
}
function store(key: string, value: unknown) {
  try { localStorage.setItem(key, JSON.stringify(value)) } catch { /* private window: it lasts as long as the page */ }
}

/** Unsent answers on this device, whatever project or chat they belong to. */
class Drafts {
  user = ''
  all = $state<Record<string, QuestionDraft>>({})
  open(user: string) {
    if (user === this.user) return
    this.user = user
    this.all = stored('sf-answers/' + user, {})
  }
  set(q: Question, change: Partial<QuestionDraft>) {
    const next: QuestionDraft = { ...(current(q, this.all[q.id]) ?? { comment: '' }), ...change, project: q.project_id, version: q.version }
    if (next.way || next.choice !== undefined || next.comment) this.all[q.id] = next
    else delete this.all[q.id]
    this.save()
  }
  /** Let go of picks made on a question that was rewritten since. */
  follow(questions: Question[]) {
    let changed = false
    for (const q of questions) {
      const [old, now] = [this.all[q.id], current(q, this.all[q.id])]
      if (old === now) continue
      changed = true
      if (now) this.all[q.id] = now
      else delete this.all[q.id]
    }
    if (changed) this.save()
  }
  drop(ids: string[]) {
    for (const id of ids) delete this.all[id]
    if (ids.length) this.save()
  }
  private save() { store('sf-answers/' + this.user, this.all) }
}
export const drafts = new Drafts()

/** The person's questions in one project, or of server DevOps. */
export class Questions {
  items = $state.raw<Question[]>([])
  error = $state('')
  busy = $state(false)
  /** Everything from earlier chats was put off a moment ago; it is sent unless taken back. */
  undo = $state<{ items: Question[]; timer: ReturnType<typeof setTimeout> }>()
  /** On a phone the panel is out only while the person has it open. */
  private shown = $state(false)
  /** Folded per role: the newest question then. Only a newer one opens the panel again. */
  private folded = $state<Record<string, number>>({})
  /** The question to bring into view, set by a link to it. */
  goal = $state<string>()
  private scope = ''
  /** The role whose questions to show once the next project is read. */
  private wanted?: string
  private seen = ''
  private project?: string
  private request?: AbortController

  /** Read again when the server says that a question changed. */
  sync(user: string, project: string | undefined, mark: string) {
    drafts.open(user)
    const scope = user + '/' + (project ?? 'ops')
    this.project = project
    if (scope !== this.scope) {
      this.flush()
      this.scope = scope
      this.items = []
      this.shown = false
      this.error = ''
      this.folded = stored('sf-questions-folded/' + scope, {})
      this.seen = ''
      if (this.wanted) this.show(this.wanted)
      this.wanted = undefined
    }
    if (mark === this.seen) return
    this.seen = mark
    void this.read(project)
  }

  private async read(project?: string) {
    this.request?.abort()
    const request = this.request = new AbortController()
    try {
      const { questions } = await api<{ questions: Question[] }>('/questions?' + (project ? 'project=' + project : 'ops=true'),
        undefined, AbortSignal.any([request.signal, AbortSignal.timeout(15000)]))
      if (request.signal.aborted) return
      drafts.follow(questions)
      this.items = questions
      // What was settled elsewhere has no unsent answer any more. A deferred
      // one can still be answered from its flag.
      const open = new Set(questions.filter(q => q.status === 'open' || q.status === 'deferred').map(q => q.id))
      drafts.drop(Object.keys(drafts.all).filter(id => drafts.all[id].project === project && !open.has(id)))
    } catch {
      // The next change or reconnect reads again.
      if (!request.signal.aborted) this.seen = ''
    }
  }

  /** Open questions, without those that are being put off. */
  private away = $derived(new Set(this.undo?.items.map(q => q.id)))
  live = $derived(this.items.filter(q => !this.away.has(q.id)))

  private newest(role: string) {
    return Math.max(0, ...this.live.filter(q => q.role === role && q.status === 'open').map(q => q.number))
  }
  out(role: string) {
    if (compact.current) return this.shown
    const folded = this.folded[role]
    return folded === undefined || this.newest(role) > folded
  }
  fold(role: string) {
    this.shown = false
    if (compact.current) return
    this.folded[role] = Math.max(1, this.newest(role))
    store('sf-questions-folded/' + this.scope, this.folded)
  }
  show(role: string, goal?: string) {
    this.shown = true
    this.goal = goal
    if (compact.current) return
    delete this.folded[role]
    store('sf-questions-folded/' + this.scope, this.folded)
  }

  /** The open questions of one chat of this project. */
  showChat(conversation: string) {
    const q = this.live.find(q => q.conversation_id === conversation && q.status === 'open')
    if (q) this.show(q.role, q.id)
  }

  /** The same, from another project's screen. */
  showIn(role: string, project?: string) {
    if (!project || this.scope.endsWith('/' + project)) this.show(role)
    else this.wanted = role
  }

  private place(questions: Question[]) {
    const next = new Map(questions.map(q => [q.id, q]))
    this.items = this.items.map(q => next.get(q.id) ?? q)
  }

  /** Send answers and put the rest off. The same submission twice changes nothing. */
  async submit(send: Question[], defer: Question[], conversation?: string) {
    if (this.busy || !(send.length + defer.length)) return false
    const body = submission(send, defer, drafts.all, conversation)
    const post = () => api<{ questions: Question[] }>('/questions/submit', body, AbortSignal.timeout(20_000))
    this.busy = true
    this.error = ''
    try {
      const { questions } = await post().catch(e => {
        if (e instanceof ApiError && e.status < 500) throw e
        return post()
      })
      this.place(questions)
      drafts.drop(body.answers.map(a => a.id).concat(body.defer.map(d => d.id)))
      return true
    } catch (e) {
      this.error = e instanceof ApiError && e.status < 500 ? message(e) : 'Couldn’t confirm. Your answers are still here.'
      // It may have changed or been settled meanwhile: show how it is now.
      void this.read(this.project)
      return false
    } finally { this.busy = false }
  }

  /** Put off everything from earlier chats, with a moment to take it back. */
  deferAll(items: Question[]) {
    this.flush()
    this.undo = { items, timer: setTimeout(() => this.flush(), 9000) }
  }
  takeBack() {
    clearTimeout(this.undo?.timer)
    this.undo = undefined
  }
  /** Send what is being put off now: its time is over, or the page goes away. */
  flush(leaving = false) {
    const undo = this.undo
    if (!undo) return
    clearTimeout(undo.timer)
    if (leaving) {
      const body = JSON.stringify(submission([], undo.items, drafts.all))
      void fetch('/api/questions/submit', { method: 'POST', keepalive: true, body, headers: { 'Content-Type': 'application/json' } })
      this.undo = undefined
      return
    }
    void this.submit([], undo.items).finally(() => { if (this.undo === undo) this.undo = undefined })
  }
}

export const projectQuestions = new Questions()
export const opsQuestions = new Questions()

/** Unsent answers among these questions, for Check in. */
export const unsentAmong = (ids: string[]) => ids.filter(id => answered(drafts.all[id])).length
