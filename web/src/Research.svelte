<script lang="ts">
  import { Button, Card, Field, Picker, Status } from './lib/ui'
  import { onMount } from 'svelte'
  import Globe from '@lucide/svelte/icons/globe'
  import KeyLink from './KeyLink.svelte'
  import LeadFields, { type GroupedModel } from './LeadFields.svelte'
  import { automaticLeads, leadLabel, researchModelKey, researchModelName, type ResearchChoice, type ResearchLead, type ResearchPick } from './research'
  import { api, message, type KeyPage } from './api'
  import { providers, type Provider } from './models.svelte'
  import { attention } from './attention.svelte'
  import { workspace as ws } from './workspace.svelte'

  type Option = { id: 'native' | 'ollama' | 'brave' | 'tavily'; label: string; key: 'present' | 'missing' | 'rejected' | null; key_page: KeyPage | null }
  type Settings = { backend: Option['id']; options: Option[]; ready: boolean; message?: string }

  /** Opens the Vault add form for a client's kind. */
  let { addKey }: { addKey?: (kind: string) => void } = $props()
  const kinds: Record<string, string> = { ollama: 'ollama-cloud', brave: 'brave', tavily: 'tavily' }
  let data = $state.raw<Settings>()
  let choice = $state('')
  let busy = $state(false)
  let error = $state('')
  let owner = $derived(!!ws.data?.is_owner)
  let chosen = $derived(data?.options.find(o => o.id === data?.backend))
  // A member adds the key the chosen client needs; the owner may add any.
  let missing = $derived((data?.options ?? []).filter(o => o.key === 'missing' && (owner || o.id === data?.backend)))

  function show(next: Settings) {
    data = next
    choice = next.backend
  }
  async function load() {
    try {
      show(await api<Settings>('/research/settings'))
      error = ''
    } catch (e) { error = message(e) }
  }
  async function choose() {
    if (!data || choice === data.backend) return
    busy = true
    error = ''
    try {
      show(await api<Settings>('/research/settings', { backend: choice }, undefined, 'PUT'))
      attention.refresh(true)
    } catch (e) {
      error = message(e)
      choice = data.backend
    } finally { busy = false }
  }
  type Lead = ResearchLead & {
    label: string; provider: Provider; available: boolean; reason: string | null
    default_reason: string | null; default_efforts: string[]; efforts: string[]
    models: { id: string; efforts: string[]; reason?: string }[]
  }
  type Leads = { choice: ResearchChoice | null; selected: ResearchPick | null; automatic: ResearchPick | null; message?: string; leads: Lead[] }
  type Model = GroupedModel & { choice: ResearchChoice }
  let leads = $state.raw<Leads>()
  let model = $state('')
  let effort = $state('')
  let leadBusy = $state(false)
  let leadError = $state('')
  let shown = $derived(leads?.leads.filter(l => leads?.choice
    ? l.id === leads.choice.lead : automaticLeads.some(id => id === l.id)) ?? [])
  let groups = $derived.by(() => {
    const choices: Record<Provider, Model[]> = { claude: [], codex: [], opencode: [] }
    const saved = leads?.choice
    const savedKey = researchModelKey(saved)
    const add = (lead: Lead, choice: ResearchChoice, label: string, efforts: string[], reason?: string | null) => {
      const id = researchModelKey(choice)
      const current = id === savedKey
      const status = shown[0]
      choices[lead.provider].push({
        id, choice: current ? saved! : choice, label,
        efforts: current && status?.model ? status.efforts : efforts,
        reason: current ? status?.reason : reason,
      })
    }
    for (const lead of leads?.leads ?? []) {
      if (lead.id !== 'opencode') {
        add(lead, { lead: lead.id }, lead.label, lead.default_efforts, lead.default_reason)
      }
      if (lead.id === 'flash') continue
      for (const row of lead.models) {
        if (row.id === lead.id) continue
        const label = lead.id === 'opencode'
          ? researchModelName(row.id) + (row.id.startsWith('ollama-cloud/') ? ' · Ollama Cloud' : ' · DeepSeek')
          : lead.label + ' · ' + row.id
        add(lead, { lead: lead.id, model: row.id }, label, row.efforts, row.reason)
      }
    }
    if (saved?.model && shown[0] && !Object.values(choices).flat().some(m => m.id === savedKey)) {
      add(shown[0], saved, saved.model, [], shown[0].reason)
    }
    return (['claude', 'codex', 'opencode'] as const).map(provider => ({ label: providers[provider], options: choices[provider] }))
  })
  function showLeads(next: Leads) {
    leads = next
    model = researchModelKey(next.choice)
    effort = next.choice?.effort ?? ''
  }
  async function loadLeads() {
    try {
      showLeads(await api<Leads>('/research/leads'))
      leadError = ''
    } catch (e) { leadError = message(e) }
  }
  async function saveLead() {
    if (!leads) return
    const option = groups.flatMap(g => g.options).find(o => o.id === model)
    const choice = option ? { ...option.choice, effort: effort || undefined } : null
    leadBusy = true
    leadError = ''
    try {
      showLeads(await api<Leads>('/research/leads', { choice }, undefined, 'PUT'))
    } catch (e) {
      leadError = message(e)
      showLeads(leads)
    } finally { leadBusy = false }
  }
  function leadState(lead: Lead) {
    if (leads?.selected === lead.id) return 'In use'
    return lead.available ? 'Available' : lead.reason ?? 'Unavailable'
  }
  function suffix(option: Option) {
    return option.key === 'missing' ? ' · no key' : option.key === 'rejected' ? ' · key rejected' : ''
  }
  onMount(() => { void load(); void loadLeads() })
</script>

<div class="row wrap heading">
  <h2 class="row grow"><Globe size={18} class="accent"/> Research</h2>
</div>
<p class="page-note">Research uses each harness's own web tools unless you pick a client.</p>
{#if error}<p role="alert" class="alert">{error}</p>{/if}
{#if data}
  <Card as="section" pad class="research" aria-label="Research web">
    <div class="row wrap pick">
      <Field label="Web" class="grow">
        <Picker bind:value={choice} onchange={choose} disabled={!owner || busy}>
          {#each data.options as option (option.id)}
            <option value={option.id} disabled={option.key === 'missing' && option.id !== data.backend}>{option.label}{suffix(option)}</option>
          {/each}
        </Picker>
      </Field>
      <span class="state" role="status" aria-label="Research status">
        <Status state={data.ready ? 'done' : 'warning'} written
          label={data.ready ? (data.backend === 'native' ? 'Ready · harness web tools' : 'Ready · ' + chosen?.label) : 'Not ready'}/>
      </span>
    </div>
    {#if data.message}<p class="warn small">{data.message}</p>{/if}
    {#if addKey && missing.length}
      <ul class="keys" aria-label="Clients without a key">
        {#each missing as option (option.id)}
          <li class="row">
            <span class="grow">{option.label}</span>
            {#if option.key_page}<KeyLink page={option.key_page}>Get a key</KeyLink>{/if}
            <Button size="sm" aria-label={'Add ' + option.label + ' key'} onclick={() => addKey(kinds[option.id])}>Add key</Button>
          </li>
        {/each}
      </ul>
    {/if}
  </Card>
{/if}
{#if leadError}<p role="alert" class="alert">{leadError}</p>{/if}
{#if leads}
  <Card as="section" pad class="research" aria-label="Research lead">
    <fieldset disabled={leadBusy}>
      <LeadFields {groups} bind:model bind:effort changed={saveLead}/>
    </fieldset>
    <ul class="leads" aria-label="Research leads">
      {#each shown as lead (lead.id)}
        <li class="row">
          <span class="grow">{lead.available ? leadLabel(lead) : leadLabel({ ...lead, model: leads.choice?.model }) || lead.label}</span>
          <span class="state">{#if leads.selected === lead.id || !lead.available}<Status state={lead.available ? 'done' : 'warning'}
            label={leadState(lead)} size="dense" written/>{:else}<span class="dim">{leadState(lead)}</span>{/if}</span>
        </li>
      {/each}
    </ul>
    {#if !leads.choice && leads.message}<p class="warn small">{leads.message}</p>{/if}
  </Card>
{/if}

<style>
  .heading { margin-bottom: 8px }
  :global(.record.research) { margin-bottom: var(--section-gap) }
  .pick { align-items: flex-end; gap: 12px }
  .pick > :global(.field) { min-width: 220px }
  fieldset { min-width: 0; margin: 0; padding: 0; border: 0 }
  .state { white-space: nowrap; margin-bottom: 4px; font-size: 12px }
  .small { font-size: 13px }
  .keys { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; font-size: 13px }
  .keys li { gap: 12px; padding-top: 8px; border-top: 1px solid var(--line) }
  :global(.record.research) > p { margin-top: 10px }
  .leads { list-style: none; margin: 10px 0 0; padding: 0; display: grid; gap: 8px; font-size: 13px }
  .leads li { gap: 12px; padding-top: 8px; border-top: 1px solid var(--line); align-items: flex-start }
  .leads .state { white-space: normal; text-align: right; max-width: 60% }
</style>
