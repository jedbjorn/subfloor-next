import { models, providers, type Fallback, type Lead, type Workload } from './models.svelte'

export type HelperChoice = {
  workload: Exclude<Workload, 'question'>
  expected: Lead
  expected_fallback: Fallback | null
}

export type HelperGrant = { lead: Lead; choices: HelperChoice[] }
export type HelperReceipt = {
  choices: HelperChoice[]
  calls: (Lead & {
    workload: HelperChoice['workload']
    phase: 'lead' | 'repair' | 'repair2'
    status: 'running' | 'complete' | 'held' | 'failed' | 'cancelled'
    reason: string | null
    input_tokens: number | null
    output_tokens: number | null
  })[]
}

export function helperChoices(): HelperChoice[] {
  const choices: HelperChoice[] = []
  for (const workload of ['quick', 'medium', 'big'] as const) {
    if (!models.preset('DEV', workload)) continue
    const { expected, expected_fallback } = models.request('DEV', { workload })
    if (expected.provider !== 'opencode' && expected_fallback?.provider !== 'opencode') {
      choices.push({ workload, expected, expected_fallback })
    }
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
export function matchesGrant(grant: HelperGrant, lead: Lead) {
  const saved = helperChoices()
  return sameLead(grant.lead, lead) && grant.choices.every(choice => saved.some(s => sameChoice(choice, s)))
}

export function helperLabel(lead: Lead) {
  return [providers[lead.provider], lead.model ?? 'default model', (lead.effort ?? 'default') + ' effort'].join(' · ')
}

export function fallbackLabel(lead: Fallback) {
  return 'Fallback · ' + helperLabel(lead) + (lead.allow_unknown ? ' · Unknown usage allowed' : ' · Reading required')
}
