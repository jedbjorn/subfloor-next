import type { Role } from './api'
import { models, workloads, type Lead, type Preset, type Provider, type Workload } from './models.svelte'
import { workspace as ws } from './workspace.svelte'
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

type Choice = { provider: Provider; model: string; effort: string; sources: string[]; label?: string }

// Use only the open project's personal presets and the selected chat.
// Usage.recent can include other projects, even projects with identical names.
export function leadChoices(role: Role | 'OPS', workload?: Workload, chat = false) {
  const options = new Map<string, Choice>()
  const profile = models.opencode
  const manual = profile?.status === 'configured' ? profile.models : []
  function add(lead: Lead, source: string) {
    const { provider, model } = lead
    if (!model || (provider === 'opencode' && !manual.includes(model))) return
    const effort = lead.effort && efforts(provider, model).includes(lead.effort) ? lead.effort : ''
    const key = [provider, model, effort].join(' ')
    const option = options.get(key)
    if (!option) options.set(key, { provider, model, effort, sources: [source] })
    else if (!option.sources.includes(source)) option.sources.push(source)
  }
  if (role !== 'OPS') {
    const rank = (p: Preset) => p.role !== role ? 2 : p.workload !== workload ? 1 : 0
    for (const preset of [...ws.data!.presets].sort((a, b) => rank(a) - rank(b))) {
      const source = preset.role + ' · ' + workloads[preset.workload]
      add(preset, source)
      if (preset.fallback) add(preset.fallback, source + ' fallback')
    }
    if (chat) for (const run of [...ws.runs].reverse()) add(run, 'This chat')
  }
  // Avoid a second row for a model already listed with a saved effort.
  function offer(provider: Provider, model: string, source: string) {
    const matches = [...options.values()].filter(o => o.provider === provider && o.model === model)
    if (!matches.length) add({ provider, model, effort: null }, source)
    else for (const option of matches) if (!option.sources.includes(source)) option.sources.push(source)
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
