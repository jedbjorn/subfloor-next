import { models, type Lead, type Provider } from './models.svelte'
import { effortChoices } from './modelList'

/** A lead as its fields hold it: empty is not chosen. */
export type ChosenLead = { provider: Provider; model: string; effort: string }
export const chosen = (lead: Lead): ChosenLead => ({ provider: lead.provider, model: lead.model ?? '', effort: lead.effort ?? '' })
export const asLead = (lead: ChosenLead): Lead => ({ provider: lead.provider, model: lead.model || null, effort: lead.effort || null })
/** A saved fallback from its fields, in order. */
export function asFallback([first, ...more]: ChosenLead[], allow_unknown: boolean) {
  return first ? { ...asLead(first), allow_unknown, more: more.map(asLead) } : null
}

export const codexEfforts = ['none', 'minimal', 'low', 'medium', 'high', 'xhigh']

// Starter suggestions can be broader than the exact release
// format accepted for automatic updates by models/presets/families.rs.
export function codexFamily(id: string) {
  const family = /^gpt-[1-9][0-9]{0,3}(?:\.(?:0|[1-9][0-9]{0,3})){0,2}-(astra|sol|luna)$/.exec(id)?.[1]
  return family && family[0].toUpperCase() + family.slice(1)
}

export const claudeEfforts = ['low', 'medium', 'high', 'xhigh', 'max']

// Levels the harness reports for this model, else the provider's full set.
// An empty or default ID uses what the harness reports for its default.
export function efforts(provider: Provider, id: string) {
  if (provider === 'opencode') return models.openLevels(id)
  const reported = models.listed(provider, id)?.efforts
  if (provider === 'claude') return effortChoices(reported, undefined, claudeEfforts)
  return effortChoices(reported, models.data?.cache?.data?.models.find(m => m.id === id)?.efforts, codexEfforts)
}

export function choiceIssue(provider: Provider, model: string, effort: string, inherited: { model: string; effort: string }) {
  if (provider === 'opencode') return
  const level = effort || inherited.effort
  if (level !== 'default' && !efforts(provider, model || inherited.model).includes(level)) {
    return 'Choose an effort this model supports.'
  }
}
