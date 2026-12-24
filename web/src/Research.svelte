<script lang="ts">
  import { Button, Card, Field, Status } from './lib/ui'
  import { onMount } from 'svelte'
  import Globe from '@lucide/svelte/icons/globe'
  import KeyLink from './KeyLink.svelte'
  import { api, message, type KeyPage } from './api'
  import { attention } from './attention.svelte'
  import { workspace as ws } from './workspace.svelte'

  type Option = { id: 'native' | 'ollama' | 'brave' | 'tavily'; label: string; key: 'present' | 'missing' | 'rejected' | null; key_page: KeyPage | null }
  type Settings = { backend: Option['id']; revision: number; options: Option[]; ready: boolean; message?: string }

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
      show(await api<Settings>('/research/settings', { revision: data.revision, backend: choice }, undefined, 'PUT'))
      attention.refresh(true)
    } catch (e) {
      error = message(e)
      choice = data.backend
    } finally { busy = false }
  }
  type LeadId = 'flash' | 'sol' | 'sonnet'
  type Lead = {
    id: LeadId; label: string; available: boolean; reason: string | null
    model: string | null; resolved: string | null; effort: string | null
    models: { id: string; efforts: string[] }[]
  }
  type Choice = { lead: LeadId; model?: string; effort?: string }
  type Leads = { choice: Choice | null; selected: LeadId | null; automatic: LeadId | null; message?: string; leads: Lead[] }
  let leads = $state.raw<Leads>()
  let pick = $state<{ lead: LeadId | ''; model: string; effort: string }>({ lead: '', model: '', effort: '' })
  let leadBusy = $state(false)
  let leadError = $state('')
  let chosenLead = $derived(leads?.leads.find(l => l.id === pick.lead))
  let efforts = $derived.by(() => {
    if (!chosenLead) return []
    const rows = pick.model ? chosenLead.models.filter(m => m.id === pick.model) : chosenLead.models
    return [...new Set(rows.flatMap(m => m.efforts))]
  })
  function showLeads(next: Leads) {
    leads = next
    pick = { lead: next.choice?.lead ?? '', model: next.choice?.model ?? '', effort: next.choice?.effort ?? '' }
  }
  async function loadLeads() {
    try {
      showLeads(await api<Leads>('/research/leads'))
      leadError = ''
    } catch (e) { leadError = message(e) }
  }
  async function saveLead(reset: boolean) {
    if (!leads) return
    if (reset) { pick.model = ''; pick.effort = '' }
    if (pick.effort && !efforts.includes(pick.effort)) pick.effort = ''
    const choice = pick.lead ? { lead: pick.lead, model: pick.model || undefined, effort: pick.effort || undefined } : null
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
        <select bind:value={choice} onchange={choose} disabled={!owner || busy}>
          {#each data.options as option (option.id)}
            <option value={option.id} disabled={option.key === 'missing' && option.id !== data.backend}>{option.label}{suffix(option)}</option>
          {/each}
        </select>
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
    <div class="row wrap pick">
      <Field label="Lead" class="grow">
        <select bind:value={pick.lead} onchange={() => saveLead(true)} disabled={leadBusy}>
          <option value="">Automatic</option>
          {#each leads.leads as lead (lead.id)}
            <option value={lead.id} disabled={!lead.available && leads.choice?.lead !== lead.id}>{lead.label}</option>
          {/each}
        </select>
      </Field>
      {#if chosenLead && chosenLead.models.length}
        <Field label="Model" class="grow">
          <select bind:value={pick.model} onchange={() => saveLead(false)} disabled={leadBusy}>
            <option value="">Latest</option>
            {#each chosenLead.models as model (model.id)}<option value={model.id}>{model.id}</option>{/each}
          </select>
        </Field>
      {/if}
      {#if chosenLead && efforts.length}
        <Field label="Effort">
          <select bind:value={pick.effort} onchange={() => saveLead(false)} disabled={leadBusy}>
            <option value="">Default</option>
            {#each efforts as effort (effort)}<option value={effort}>{effort}</option>{/each}
          </select>
        </Field>
      {/if}
    </div>
    <p class="small dim">{pick.lead ? 'Research uses only this lead.' : 'Automatic uses the first lead that can run now.'}</p>
    <ul class="leads" aria-label="Research leads">
      {#each leads.leads as lead (lead.id)}
        <li class="row">
          <span class="grow">{lead.label}{#if lead.available && (lead.resolved ?? lead.model)}<span class="dim">{' · ' + (lead.resolved ?? lead.model) + (lead.effort ? ' · ' + lead.effort : '')}</span>{/if}</span>
          <span class="state">{#if leads.selected === lead.id || !lead.available}<Status state={lead.available ? 'done' : 'warning'}
            label={leadState(lead)} size="dense" written/>{:else}<span class="dim">{leadState(lead)}</span>{/if}</span>
        </li>
      {/each}
    </ul>
    {#if leads.message}<p class="warn small">{leads.message}</p>{/if}
  </Card>
{/if}

<style>
  .heading { margin-bottom: 8px }
  :global(.record.research) { margin-bottom: var(--section-gap); max-width: 640px }
  .pick { align-items: flex-end; gap: 12px }
  .pick :global(.field) { min-width: 220px }
  .state { white-space: nowrap; margin-bottom: 4px; font-size: 12px }
  .small { font-size: 13px }
  .keys { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; font-size: 13px }
  .keys li { gap: 12px; padding-top: 8px; border-top: 1px solid var(--line) }
  :global(.record.research) > p { margin-top: 10px }
  .leads { list-style: none; margin: 10px 0 0; padding: 0; display: grid; gap: 8px; font-size: 13px }
  .leads li { gap: 12px; padding-top: 8px; border-top: 1px solid var(--line); align-items: flex-start }
  .state { text-align: right; max-width: 60%; font-size: 12px }
</style>
