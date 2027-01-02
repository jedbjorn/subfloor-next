// Research runs as the server lists them. Every sentence an operator reads
// about a failure is fixed on the server; the receipt carries only its code.

export type ResearchStatus = 'queued' | 'running' | 'complete' | 'failed' | 'cancelled'

export type ResearchPick = 'flash' | 'sol' | 'sonnet' | 'luna' | 'haiku' | 'opencode'
export type ResearchChoice = { lead: ResearchPick; model?: string; effort?: string }

export type ResearchLead = {
  id: ResearchPick
  provider: string
  requested: string
  model?: string | null
  resolved?: string | null
  effort?: string | null
}

/** A run's receipt under the turn that started it. */
export type ResearchReceipt = {
  id: string
  number: number
  title: string
  status: ResearchStatus
  failure?: string
  searches: number
  fetches: number
  lead?: ResearchLead | null
  /** Times it started over after the server went down. */
  restarts?: number
  /** Queued until a usage limit resets, in seconds. */
  wait_until?: number | null
  /** What else it waits for, in the server's words. */
  held?: string | null
  mode: 'native' | 'client'
}

export type ResearchSource = { n: number; title: string; url: string; observed: boolean; read: boolean }

export type ResearchRun = Omit<ResearchReceipt, 'searches' | 'fetches' | 'failure'> & {
  failure: string | null
  message: string | null
  question: string
  context: string
  project_id: string | null
  conversation_id: string | null
  follow_up_number: number | null
  backend: string
  counts: { searches: number; fetches: number; text_bytes: number; egress_bytes: number }
  created_at: number
  finished_at: number | null
  report?: string | null
  sources?: ResearchSource[]
}

export const automaticLeads = ['flash', 'sol', 'sonnet'] as const
const leadNames: Record<ResearchPick, string> = {
  flash: 'DeepSeek Flash', sol: 'Sol', sonnet: 'Sonnet', luna: 'Luna', haiku: 'Haiku', opencode: 'OpenCode',
}

export function researchModelName(id: string) {
  const name = id.slice(id.indexOf('/') + 1)
  return name.replace(/^deepseek(?=-|$)/i, 'DeepSeek')
    .replace(/(^|-)([a-z0-9])/g, (_, separator, first) => (separator ? ' ' : '') + first.toUpperCase())
}

/** A stored Flash pin and a new OpenCode pick use the same model option. */
export function researchModelKey(choice?: ResearchChoice | null) {
  if (!choice) return ''
  const id = choice.lead === 'flash' && choice.model ? 'opencode' : choice.lead
  const alias = (id === 'sonnet' || id === 'haiku') && choice.model === id
  return choice.model && !alias ? id + ':' + choice.model : id
}

/** The server's fixed sentence for each failure code (src/research.rs). */
export const failures: Record<string, string> = {
  interrupted: 'The server went down three times in a row during this research.',
  no_lead: 'Research needs Codex, Claude Code or an OpenCode key. Ask DevOps.',
  lead_unavailable: 'Your chosen research lead is not available now.',
  member: 'Members can research only while the web setting is Native.',
  key_missing: "Research is paused until you add your key for the chosen client in Settings → Vault.",
  key_rejected: "Research is paused because the provider rejected the chosen client's key.",
  vault_locked: 'Research is paused because the vault is locked.',
  posture: 'The harness did not confirm the research settings, so nothing was sent.',
  budget: 'The research went past its search budget.',
  timeout: 'The research ran out of time.',
  empty: 'The research ended without a report.',
  harness: 'The research harness stopped with an error.',
}

export const statusLabels: Record<ResearchStatus, string> = {
  queued: 'Waiting', running: 'Researching', complete: 'Complete', failed: 'Failed', cancelled: 'Cancelled',
}

export function researchLabel(run: { status: ResearchStatus; restarts?: number; wait_until?: number | null; held?: string | null }) {
  if (run.status === 'queued' && run.wait_until) return 'Paused · usage limit'
  if (run.status === 'queued' && run.held) return run.held
  return statusLabels[run.status] + (run.restarts && activeResearch(run.status) ? ' · Restarted' : '')
}

export function activeResearch(status: ResearchStatus) {
  return status === 'queued' || status === 'running'
}

export function researchTitle(run: { number: number; title: string }) {
  return 'Research #' + run.number + ' · ' + run.title
}

/** "Sol · gpt-6.2-sol · medium", or '' before a lead is chosen. */
export function leadLabel(lead?: ResearchLead | null) {
  if (!lead) return ''
  const model = lead.resolved ?? lead.model
  const bare = model?.slice(model.indexOf('/') + 1)
  const flash = bare && /^deepseek-(?:v[0-9]+(?:\.[0-9]+)?-)?flash(?:-[0-9]+)?(?::[a-z0-9.-]+)?$/.test(bare)
  if (model && (lead.id === 'opencode' || lead.id === 'flash' && !flash)) {
    return [researchModelName(model), lead.effort].filter(Boolean).join(' · ')
  }
  return [leadNames[lead.id] ?? lead.provider, model, lead.effort].filter(Boolean).join(' · ')
}

/** "3 searches · 1 page" */
export function counts(searches: number, fetches: number) {
  const plural = (n: number, one: string, many: string) => n + ' ' + (n === 1 ? one : many)
  return plural(searches, 'search', 'searches') + ' · ' + plural(fetches, 'page', 'pages')
}

/** The fixed sentence for a finished run that has one. */
export function researchMessage(run: { status: ResearchStatus; failure?: string | null; message?: string | null }) {
  if (run.message) return run.message
  if (run.status === 'cancelled') return 'Research cancelled.'
  return run.failure ? failures[run.failure] ?? failures.harness : ''
}

/** The report's text without the host's source list, which the view lists itself. */
export function reportBody(report: string) {
  const at = report.lastIndexOf('\n## Sources\n')
  return (at < 0 ? report : report.slice(0, at)).trim()
}

/** The most of a report that opens at once. The rest is one click away. */
const PREVIEW = 64 * 1024

/** The start of a long report, up to the end of a paragraph; a shorter one whole. */
export function reportStart(body: string) {
  if (body.length <= PREVIEW) return body
  const at = body.lastIndexOf('\n\n', PREVIEW)
  return body.slice(0, at > 0 ? at : PREVIEW)
}
