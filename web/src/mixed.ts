import { models, providers, workloads, type Fallback, type Lead, type Preset, type Workload } from './models.svelte'

export type HelperChoice = {
  workload: Exclude<Workload, 'question'>
  expected: Lead
  expected_fallback: Fallback | null
}

/** A saved DEV preset, or one of the open-weight models a Data Leak Audit attacks with. */
type Helper = HelperChoice['workload'] | `attacker-${number}`

export function helperName(workload: Helper | 'read' | 'edit') {
  if (workload === 'read') return 'Read-only'
  if (workload === 'edit') return 'Candidate edits'
  return workload.startsWith('attacker-') ? 'Attacker ' + workload.slice(9) : workloads[workload as HelperChoice['workload']]
}

export type HelperReceipt = {
  choices: (Omit<HelperChoice, 'workload'> & { workload: Helper })[]
  calls: (Lead & {
    workload: Helper | 'read' | 'edit'
    resolved?: string
    phase: 'lead' | 'repair' | 'repair2'
    status: 'queued' | 'running' | 'complete' | 'held' | 'failed' | 'cancelled'
    reason: string | null
    input_tokens: number | null
    output_tokens: number | null
  })[]
}

export function helperChoices(from?: Preset[]): HelperChoice[] {
  const choices: HelperChoice[] = []
  for (const workload of ['quick', 'medium', 'big'] as const) {
    if (!models.saved('DEV', workload, from)) continue
    const { expected, expected_fallback } = models.request('DEV', { workload }, from)
    choices.push({ workload, expected, expected_fallback })
  }
  return choices
}

function sameLead(a: Lead | null, b: Lead | null) {
  return a?.provider === b?.provider && a?.model === b?.model && a?.effort === b?.effort
}

export function sameChoice(a: HelperChoice, b: HelperChoice) {
  return a.workload === b.workload && sameLead(a.expected, b.expected) &&
    sameLead(a.expected_fallback, b.expected_fallback) &&
    a.expected_fallback?.allow_unknown === b.expected_fallback?.allow_unknown
}

// Keep the exact models the caller saw. A live preset change requires another review.
export function stillSaved(choices: HelperChoice[]) {
  const saved = helperChoices()
  return choices.every(choice => saved.some(s => sameChoice(choice, s)))
}

export function helperLabel(lead: Lead) {
  return [providers[lead.provider], lead.model ?? 'default model', (lead.effort ?? 'default') + ' effort'].join(' · ')
}

export function fallbackLabel(lead: Fallback) {
  return 'Fallback · ' + helperLabel(lead) + (lead.allow_unknown ? ' · Unknown usage allowed' : ' · Reading required')
}
