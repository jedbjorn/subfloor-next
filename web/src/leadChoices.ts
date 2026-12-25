import { models, type Lead, type Provider } from './models.svelte'
import { effortChoices } from './modelList'

/** A lead as its fields hold it: empty is not chosen. */
export type ChosenLead = { provider: Provider; model: string; effort: string }
export const chosen = (lead: Lead): ChosenLead => ({ provider: lead.provider, model: lead.model ?? '', effort: lead.effort ?? '' })
export const asLead = (lead: ChosenLead): Lead => ({ provider: lead.provider, model: lead.model.trim() || null, effort: lead.effort || null })
/** A saved fallback from its fields, in order. */
export function asFallback([first, ...more]: ChosenLead[], allow_unknown: boolean) {
  return first ? { ...asLead(first), allow_unknown, more: more.map(asLead) } : null
}

export const codexEfforts = ['none', 'minimal', 'low', 'medium', 'high', 'xhigh']

// Manual IDs and starter suggestions can be broader than the exact release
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
  if (model.trim() && !/^[a-zA-Z0-9][a-zA-Z0-9_.:/~-]{0,127}$/.test(model.trim())) return 'Enter a valid model ID.'
  const level = effort || inherited.effort
  if (level !== 'default' && !efforts(provider, model.trim() || inherited.model).includes(level)) {
    return 'Choose an effort this model supports.'
  }
}

type Choice = { provider: Provider; model: string; sources: string[]; label?: string }

// What DevOps can choose from: the server's own models. No project's presets or chats.
export function leadChoices() {
  const options = new Map<string, Choice>()
  const profile = models.opencode
  const manual = profile?.status === 'configured' ? profile.models : []
  function offer(provider: Provider, model: string, source: string) {
    if (!model) return
    const key = provider + ' ' + model
    const option = options.get(key)
    if (!option) options.set(key, { provider, model, sources: [source] })
    else if (!option.sources.includes(source)) option.sources.push(source)
  }
  const host = models.host('codex')
  if (host.model !== 'Codex default') offer('codex', host.model, 'Host')
  // Each harness's own list. Before it arrives, the saved Codex catalog
  // and the documented Claude Code aliases.
  const codex = models.list('codex')
  for (const { id } of codex?.models.length ? codex.models : models.data?.cache?.data?.models ?? []) {
    offer('codex', id, codex?.status === 'live' ? 'Listed' : 'Cached')
  }
  const claude = models.list('claude')
  const listed = claude?.status === 'live' || claude?.status === 'cached'
  for (const model of listed ? claude.models.map(m => m.id) : ['opus', 'sonnet', 'fable']) {
    offer('claude', model, listed ? 'Listed' : 'Alias')
  }
  for (const model of manual) offer('opencode', model, 'Profile')
  for (const option of options.values()) {
    const label = models.listed(option.provider, option.model)?.label
    if (label && label !== option.model) option.label = label
  }
  return [...options.values()]
}
