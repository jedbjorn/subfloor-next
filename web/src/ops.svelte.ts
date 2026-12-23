import { api, ApiError, active, message, type Run } from './api'
import { type Lead } from './models.svelte'
import { workspace as ws } from './workspace.svelte'

export type Turn = Pick<Run, 'id' | 'conversation_id' | 'request_id' | 'prompt' | 'answer' | 'progress' |
  'status' | 'cancel_requested' | 'created_at' | 'finished_at' | 'question' | 'skills' | 'context_stats' |
  'role_messages' | 'resume' | 'resume_ms' | 'limited'> & Lead
/** One DevOps chat in the history list, with where its latest turn stands. */
export interface Chat {
  id: string
  title: string
  updated_at: string
  status?: Run['status'] | null
  /** Its latest turn waits on the owner. */
  question?: boolean
}
interface Page {
  conversation_id: string | null
  conversations: Chat[]
  turns: Turn[]
  choice: Lead
}
interface Submission {
  request_id: string
  conversation_id: string | null
  prompt: string
  expected_choice: Lead
  choice?: Lead
  save_choice?: boolean
  expected_default?: Lead
}
interface Draft {
  prompt: string
  expected?: Lead
  choice?: Lead
  saving?: Lead
  retry?: Submission
}

function lead({ provider, model, effort }: Lead): Lead {
  return { provider, model, effort }
}

function changed(expected: Lead | undefined, current: Lead) {
  return !!expected && (expected.provider !== current.provider ||
    expected.model !== current.model || expected.effort !== current.effort)
}

// DevOps drafts are private to the owner in this tab. The selected server
// conversation is separate from the workspace project and its role history.
class DevOps {
  private drafts = $state<Record<string, Draft>>({})
  private selected = $state<string>()
  private reading?: AbortController
  private visible = false
  private prefill = ''
  page = $state.raw<Page>()
  /** The chat list as last read, newest first. It stays while another chat loads. */
  chats = $state.raw<Chat[]>([])
  older = $state.raw<Turn[]>([])
  busy = $state(false)
  loading = $state(false)
  error = $state('')
  /** The chat in view: empty for a new one. */
  chat = $derived(this.selected ?? '')
  draft = $derived(this.drafts[this.selected ?? ''])
  turns = $derived(this.selected && this.page?.conversation_id === this.selected
    ? [...this.older, ...this.page.turns] : [])
  last = $derived(this.turns.at(-1))
  running = $derived(this.turns.some(t => active(t.status)))
  current = $derived(this.last ? lead(this.last) : this.page?.choice)
  model = $derived.by(() => {
    const choice = this.draft?.choice
    if (!choice) return this.draft?.expected ?? this.current
    if (choice.provider !== 'codex' || !ws.data) return choice
    return {
      ...choice,
      model: choice.model ?? (ws.data.model === 'Codex default' ? null : ws.data.model),
      effort: choice.effort ?? (ws.data.effort === 'default' ? null : ws.data.effort),
    }
  })
  drift = $derived(this.current && this.page && !this.draft?.retry &&
    (changed(this.draft?.expected, this.current) || changed(this.draft?.saving, this.page.choice)))

  visit(id: string) {
    if (!ws.data?.is_owner) return
    // Drop the previous transcript immediately, even when revisiting a
    // scrolled chat. Keep each draft with its original conversation.
    this.selected = id
    this.page = undefined
    this.older = []
    this.error = ''
    if (this.visible) void this.read()
    else ws.devOps()
  }

  /** Open DevOps with a fixed prompt, unless a draft is already there. */
  start(prompt: string) {
    if (!ws.data?.is_owner) return
    this.prefill = prompt
    if (this.visible) void this.read()
    else ws.devOps()
  }

  open() {
    this.visible = true
    void this.read()
    return () => {
      this.visible = false
      this.reading?.abort()
      this.older = []
      this.page = undefined
    }
  }

  async read(id = this.selected) {
    if (!this.visible || !ws.data?.is_owner) return
    this.reading?.abort()
    const request = this.reading = new AbortController()
    this.loading = true
    try {
      const result = await api<Page>('/ops' + (id ? '?conversation_id=' + id : ''), undefined,
        AbortSignal.any([request.signal, AbortSignal.timeout(15_000)]))
      if (request.signal.aborted) return
      let next = id ?? result.conversation_id ?? ''
      const retry = this.drafts[next]?.retry
      if (retry && result.turns.some(t => t.request_id === retry.request_id)) {
        this.drafts[next] = { prompt: '' }
        next = result.conversation_id!
      }
      if (next !== this.selected) this.older = []
      else if (this.older.length && this.page) {
        const first = this.page.turns.findIndex(t => t.id === result.turns[0]?.id)
        this.older = first < 0 ? [] : [...this.older, ...this.page.turns.slice(0, first)]
      }
      this.drafts[next] ??= { prompt: '' }
      if (this.prefill && !this.drafts[next].prompt.trim() && !this.drafts[next].retry) {
        this.drafts[next].prompt = this.prefill
        this.drafts[next].expected ??= result.turns.length ? lead(result.turns.at(-1)!) : result.choice
      }
      this.prefill = ''
      this.selected = next
      this.page = result
      this.chats = result.conversations
      this.error = ''
    } catch (e) {
      if (request.signal.aborted) return
      if (e instanceof ApiError && e.status < 500) {
        this.page = undefined
        this.older = []
        this.selected = undefined
        this.chats = []
      }
      this.error = message(e)
    } finally {
      if (!request.signal.aborted) this.loading = false
    }
  }

  async earlier() {
    const id = this.selected
    const before = this.turns[0]?.id
    const result = await api<Page>('/ops?conversation_id=' + id + '&before=' + before, undefined, AbortSignal.timeout(15_000))
    if (this.selected !== id || this.turns[0]?.id !== before) return
    this.older = [...result.turns, ...this.older]
    return result.turns.length
  }

  edit(prompt: string) {
    this.draft.prompt = prompt
    if (prompt.trim()) this.draft.expected ??= this.current
    else if (!this.draft.choice) this.draft.expected = undefined
  }

  /**
   * Put words into the draft without sending: a starting sentence on its own
   * line, or a name after what is already typed.
   */
  add(text: string, name = false) {
    if (!this.draft || this.draft.retry || this.busy) return false
    const typed = this.draft.prompt.trimEnd()
    this.edit(typed ? typed + (name ? ' ' : '\n') + text : text)
    return true
  }

  choose(choice?: Lead, save = false) {
    this.draft.choice = choice
    this.draft.expected = this.current
    this.draft.saving = save ? this.page!.choice : undefined
  }

  async send() {
    if (!this.visible || !ws.data?.is_owner || ws.stale || this.drift || this.busy || this.loading ||
      !this.current || this.running || !this.draft.prompt.trim()) return
    const origin = this.selected!
    const draft = this.draft
    const body = draft.retry ?? {
      prompt: draft.prompt.trim(), request_id: crypto.randomUUID(),
      conversation_id: this.selected || null, choice: draft.choice,
      expected_choice: draft.expected ?? this.current, save_choice: !!draft.saving, expected_default: draft.saving,
    }
    const post = () => api<{ conversation_id: string }>('/ops/runs', body, AbortSignal.timeout(20_000))
    this.busy = true
    try {
      const result = await post().catch(e => {
        if ((e instanceof ApiError && e.status < 500) || !this.visible || ws.stale) throw e
        return post()
      })
      this.drafts[origin] = { prompt: '' }
      // Check in can open another conversation while the POST is in flight.
      if (this.selected !== origin) return
      if (this.selected !== result.conversation_id) {
        this.selected = result.conversation_id
        this.older = []
        this.page = undefined
      }
      await this.read()
    } catch (e) {
      if (e instanceof ApiError && e.status < 500) {
        draft.retry = undefined
        if (this.selected !== origin) return
        if (e.status === 409) await this.read()
        if (this.selected === origin) this.error = message(e)
      } else {
        draft.retry = body
        if (this.selected === origin) this.error = ''
      }
    } finally { this.busy = false }
  }
}

export const ops = new DevOps()
