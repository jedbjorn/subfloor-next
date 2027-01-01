import { api, message, type OpenCodeProfile, type Role, type Run } from './api'
import { workspace as ws } from './workspace.svelte'

/** A row of Model presets: a role, or the Release audit's own row, which nobody chats with. */
export type PresetRole = Role | 'AUD'

export const workloads = {
  big: 'Something big', medium: 'Medium feature', quick: 'Quick fix', question: 'Ask a question',
}
export type Workload = keyof typeof workloads
export type Provider = Run['provider']
export const providers = { codex: 'Codex', claude: 'Claude Code', opencode: 'OpenCode' }
export interface Lead { provider: Provider; model: string | null; effort: string | null }

export function describeLead(lead: Lead) {
  const provider = providers[lead.provider]
  if (lead.provider === 'opencode') return [provider, lead.model || 'Choose a model', lead.effort && lead.effort + ' effort'].filter(Boolean).join(' · ')
  return [lead.model ? provider : provider + ' default', lead.model, lead.effort && lead.effort + ' effort'].filter(Boolean).join(' · ')
}

/** `more`: the ones behind the first fallback, in order. `standard`: from a role's default models. */
export interface Fallback extends Lead { allow_unknown: boolean; more?: Lead[]; standard?: boolean }

/** Every model behind the first one, in order, by its short name. */
export function behind(fallback: Fallback) {
  return [fallback, ...fallback.more ?? []].map(l => (l.model ?? providers[l.provider]).replace(/^.*\//, ''))
}

export interface Preset extends Lead {
  role: PresetRole; workload: Workload; fallback: Fallback | null; follow_latest?: boolean
  /** The person's preset for every project. A project's own says nothing. */
  source?: 'global'
}
export interface FamilyRefresh {
  checked_at: string
  catalog_available: boolean
  following: number
  held: number
  changed: {
    project: string; name: string; role: Role; workload: Workload
    slot: 'primary' | 'fallback'; before: string; after: string; effort: string
  }[]
}
export interface Selection {
  workload: Workload
  provider?: Provider
  model?: string
  effort?: string
  back_to_first?: boolean
  previous?: Lead & { id: string; override: boolean; fallback: Fallback | null }
}
/** The person picked the model for this chat or seat, not a preset or the default. */
export function configured(selection: Selection) {
  return !!(selection.previous?.override || selection.provider || selection.model || selection.effort)
}
export type LeadRequest = Omit<Selection, 'previous'> & { continue_from?: string; expected: Lead; expected_fallback: Fallback | null }
export interface Limit {
  provider?: Provider; bucket: string; minutes: number | null; used: number | null; reset: number | null
  checked_at?: string
}
interface Usage {
  model: string | null
  effort: string | null
  input_tokens: number | null
  cached_input_tokens: number | null
  output_tokens: number | null
  reasoning_output_tokens: number | null
}
interface Models {
  opencode?: OpenCodeProfile | null
  family_refresh: FamilyRefresh | null
  cache: {
    checked_at: string | null
    data: { models: { id: string; efforts: string[] }[]; windows: Limit[] } | null
  } | null
  recent: {
    role: Role | 'OPS'; project: string; provider: Provider; workload: Workload | null; requested_model: string | null
    step?: string
    unit_title?: string | null
    requested_effort: string | null; finished_at: string; usage: Usage | null; route_reason: string | null
  }[]
}

// Read from each harness by the host. See src/models/catalog.rs.
export interface ListedModel { id: string; label: string; description?: string; efforts?: string[] }
export interface Listing {
  status: 'live' | 'cached' | 'fallback' | 'unavailable'
  fetched_at: number | null
  reason: string | null
  default: (Omit<ListedModel, 'id'> & { id?: string }) | null
  models: ListedModel[]
}
type Listed = 'claude' | 'codex'
interface Available {
  now: number; claude?: Listing; codex?: Listing
  opencode?: { efforts?: Record<string, string[]> } | null
}
interface RefreshResult {
  family_refresh: FamilyRefresh | null
  available: Available
  issues: { provider: Provider; message: string }[]
}

function storageKey(role: Role) {
  return ['subfloor.workload', ws.data?.user, ws.project?.id, role].join('/')
}

export function remember(role: Role, workload: Workload) {
  try { localStorage.setItem(storageKey(role), workload) } catch { /* Storage is optional. */ }
}

export function sameLead(a: Lead, b: Lead) {
  return a.provider === b.provider && a.model === b.model && a.effort === b.effort
}

export function initialSelection(role: Role, last?: Run, back = false): Selection {
  if (last && (!last.workload || Object.hasOwn(workloads, last.workload))) {
    const policy = last.lead_policy?.original ?? last.lead_policy
    const { provider, model, effort } = back && policy ? policy.primary : last
    let fallback = policy?.fallback ?? null
    // Mirror Policy::prefer: the previous turn's actual model goes first.
    if (!back && policy && fallback && !sameLead(policy.primary, last)) {
      const more = [fallback, ...fallback.more ?? []].filter(l => !sameLead(l, last))
        .map(({ provider, model, effort }) => ({ provider, model, effort }))
      fallback = { ...policy.primary, allow_unknown: fallback.allow_unknown, standard: fallback.standard, more }
    }
    return { workload: (last.workload ?? 'medium') as Workload, back_to_first: back || undefined, previous: {
      id: last.id, provider, model, effort, override: last.model_override, fallback,
    } }
  }
  let value: string | null = null
  try { value = localStorage.getItem(storageKey(role)) } catch { /* Private browsing. */ }
  return { workload: value && Object.hasOwn(workloads, value) ? value as Workload : 'question' }
}

class ModelSettings {
  data = $state.raw<Models>()
  error = $state('')
  refreshIssues = $state.raw<string[]>([])
  refreshing = $state(false)
  available = $state.raw<Available>()
  listing = $state<Record<Listed, boolean>>({ claude: false, codex: false })
  private version = 0
  private loaded = 0
  private skew = 0

  // One read per page view, or again after an hour, or after a minute while
  // a list is missing, as after signing in. The host answers from its cache
  // and reads a CLI only when its list is old or changed.
  async loadAvailable() {
    const incomplete = !this.available?.claude?.models.length || !this.available?.codex?.models.length
    if (this.listing.claude || this.listing.codex || Date.now() - this.loaded < (incomplete ? 60_000 : 3_600_000)) return
    this.loaded = Date.now()
    this.listing = { claude: true, codex: true }
    try {
      this.setAvailable(await api<Available>('/models/available'))
    } catch {
      this.loaded = 0
    } finally {
      this.listing = { claude: false, codex: false }
    }
  }

  async refreshAvailable(provider: Listed) {
    if (this.listing[provider]) return
    this.listing[provider] = true
    try {
      this.setAvailable(await api<Available>('/models/available', { provider }))
      if (provider === 'codex') await this.read()
    } catch { /* The previous list stays. */ } finally {
      this.listing[provider] = false
    }
  }

  private setAvailable(next: Available) {
    this.skew = Date.now() / 1000 - next.now
    this.available = { ...this.available, ...next }
  }

  list(provider: Provider) {
    return provider === 'opencode' ? undefined : this.available?.[provider]
  }

  /** What a person can choose from: the harness's own list, or the vault's OpenCode models. */
  offers(provider: Provider): ListedModel[] {
    if (provider !== 'opencode') return this.list(provider)?.models ?? []
    return this.opencode?.status === 'configured' ? this.opencode.models.map(id => ({ id, label: id })) : []
  }

  /** The effort levels OpenCode itself offers for a model, once read. */
  openLevels(model: string) {
    return this.available?.opencode?.efforts?.[model] ?? []
  }

  /** Seconds since the host read this list, by the host's clock. */
  age(listing: Listing) {
    return listing.fetched_at === null ? null : Math.max(0, Date.now() / 1000 - this.skew - listing.fetched_at)
  }

  /** A listed model, or the harness default for an empty or default ID. */
  listed(provider: Provider, id: string) {
    const list = this.list(provider)
    if (!id || id === providers[provider] + ' default') return list?.default ?? undefined
    return list?.models.find(m => m.id === id)
  }

  async read() {
    const version = ++this.version
    try {
      const data = await api<Models>('/models')
      if (version === this.version) {
        this.data = data
        this.error = ''
      }
    } catch (e) {
      if (version === this.version) this.error = message(e)
    }
  }

  async refresh() {
    if (this.refreshing) return
    this.refreshing = true
    this.error = ''
    this.refreshIssues = []
    try {
      const { family_refresh, available, issues } = await api<RefreshResult>('/models/refresh', { all: true })
      this.setAvailable(available)
      this.refreshIssues = issues.map(issue => providers[issue.provider] + ': ' + issue.message)
      await Promise.all([this.read(), family_refresh?.changed.length ? ws.refresh() : undefined])
      // Report this action even if the follow-up read of quotas failed or
      // another client has since requested a refresh.
      return family_refresh ?? undefined
    } catch (e) {
      ++this.version
      this.error = message(e)
    } finally {
      this.refreshing = false
    }
  }

  // `from`: the presets to look in. Without it, what the open project works
  // with: its own, else the global ones. Global settings passes the latter.
  saved(role: PresetRole, workload: Workload, from = ws.data?.presets) {
    return from?.find(p => p.role === role && p.workload === workload)
  }

  /** The preset a role uses: its own, or its default models, as `select` in src/models.rs does. */
  preset(role: PresetRole, workload: Workload, from?: Preset[]): Preset | undefined {
    const saved = this.saved(role, workload, from)
    if (saved) return saved
    const row = ws.data?.role_defaults?.roles[role]
    return row?.lead ? { role, workload, ...row.lead, fallback: row.fallback } : undefined
  }

  /** The preset a seat of new work starts from: the usual size, or the nearest one saved for the role. `seat` in src/models.rs. */
  seat(role: Role, usual: 'quick' | 'medium' | 'big'): Workload {
    return ([usual, 'big', 'medium', 'quick'] as const).find(size => this.saved(role, size)) ?? usual
  }

  /** Why a role without a saved preset has no model yet. */
  missing(role: PresetRole, workload: Workload, from?: Preset[]) {
    const defaults = ws.data?.role_defaults
    if (!defaults || this.preset(role, workload, from)) return
    return defaults.ready ? defaults.connect : 'Reading your models…'
  }

  get opencode() { return ws.data?.opencode }

  issue(provider: Provider, model: string | null) {
    if (provider !== 'opencode') return
    if (!this.opencode) return 'OpenCode is disabled on this server. Choose another lead.'
    if (this.opencode.message) return 'OpenCode is unavailable. Check Settings → Connections.'
    if (this.opencode.status !== 'configured') return 'Add a key with its models in Settings → Vault.'
    if (!model) return 'Choose an OpenCode model.'
    if (!this.opencode.models.includes(model)) return 'None of your keys lists this OpenCode model. Add it in Settings → Vault.'
  }

  host(provider: Provider) {
    if (provider === 'opencode') return { model: '', effort: 'default' }
    return provider === 'claude' ? { model: 'Claude Code default', effort: 'default' }
      : { model: ws.data!.model, effort: ws.data!.effort }
  }

  private resolveFallback(value?: Fallback | null): Fallback | null {
    if (!value) return null
    if (value.standard) return value
    const named = <T extends Lead>(lead: T): T => {
      if (lead.provider === 'opencode') return lead
      const host = this.host(lead.provider)
      return {
        ...lead,
        model: lead.model ?? (host.model === providers[lead.provider] + ' default' ? null : host.model),
        effort: lead.effort ?? (host.effort === 'default' ? null : host.effort),
      }
    }
    return { ...named(value), ...value.more?.length ? { more: value.more.map(named) } : {} }
  }

  resolve(role: PresetRole, selection: Selection, from?: Preset[]) {
    const saved = this.preset(role, selection.workload, from)
    const previous = selection.previous
    const missing = !previous && !selection.provider && this.missing(role, selection.workload, from)
    if (missing) {
      const expected: Lead = { provider: 'codex', model: null, effort: null }
      return { provider: expected.provider, model: '', effort: 'default', expected, alternate: null, issue: missing,
        label: ws.data!.role_defaults!.ready ? 'No model connected' : missing }
    }
    const manual = !!(selection.provider || selection.model || selection.effort)
    const provider = previous?.provider ?? selection.provider ?? saved?.provider ?? 'codex'
    const preset = saved?.provider === provider ? saved : undefined
    // A manual override must name a model. Only following a preset can inherit its ID.
    if (provider === 'opencode') {
      const model = previous ? previous.model : selection.provider ? selection.model : preset?.model
      // Its levels belong to one model: a manual choice brings its own.
      const effort = previous ? previous.effort : selection.provider ? selection.effort : preset?.effort
      const expected: Lead = { provider, model: model || null, effort: effort || null }
      const alternate = previous ? previous.fallback : manual ? null : this.resolveFallback(preset?.fallback)
      return { provider, model: model ?? '', effort: effort || 'default', label: describeLead(expected), expected, alternate,
        // With a fallback the next one runs instead, as `select` in src/models.rs allows.
        issue: alternate && expected.model ? undefined : this.issue(provider, expected.model) }
    }
    // A default model without effort levels runs without one.
    const own = !manual && !this.saved(role, selection.workload, from) && preset
    const host = own ? { model: preset.model ?? '', effort: preset.effort ?? 'default' } : this.host(provider)
    const fallback = providers[provider] + ' default'
    // Keep a CLI default distinct from a requested model ID in dispatches.
    const expected: Lead = {
      provider,
      model: previous ? previous.model : selection.model || preset?.model || (host.model === fallback ? null : host.model),
      effort: previous ? previous.effort : selection.effort || preset?.effort || (host.effort === 'default' ? null : host.effort),
    }
    const model = expected.model ?? fallback
    const effort = expected.effort ?? 'default'
    const label = model === fallback ? model : providers[provider] + ' · ' + model
    const alternate = previous ? previous.fallback : manual
      ? null : this.resolveFallback(preset?.fallback)
    return { provider, model, effort, label: label + ' · ' + effort + ' effort', expected, alternate }
  }

  request(role: Role, selection: Selection, from?: Preset[]): LeadRequest {
    const { previous, ...choice } = selection
    const { expected, alternate } = this.resolve(role, selection, from)
    return { ...choice, continue_from: previous?.id, expected, expected_fallback: alternate }
  }
}

export const models = new ModelSettings()
