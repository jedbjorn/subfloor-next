<script lang="ts">
  import type { Role } from './api'
  import { models, providers, supportsOpenCode, type Provider, type Workload } from './models.svelte'
  import { efforts } from './leadChoices'
  import LeadSearch from './LeadSearch.svelte'
  let { role, provider = $bindable(), model = $bindable(''), effort = $bindable(''), inherited, source, alternate = false,
    reviewed = false, search = false, workload, chat = false }:
    { role: Role | 'OPS'; provider: Provider; model: string; effort: string; inherited?: { model: string; effort: string };
      source?: string; alternate?: boolean; reviewed?: boolean; search?: boolean; workload?: Workload; chat?: boolean } = $props()
  const id = $props.id()
  let profile = $derived(!reviewed && role !== 'OPS' && supportsOpenCode(role) ? models.opencode : null)
  let available = $derived(profile?.status === 'configured')
  let ids = $derived(profile?.models ?? [])
  let issue = $derived(role === 'OPS' ? undefined : models.issue(role, provider, model))
  let catalog = $derived(provider === 'codex' ? models.data?.cache?.data?.models ?? [] : [])
  let levels = $derived(efforts(provider, model.trim() || inherited?.model || ''))
  let inherit = $derived(inherited && (inherited.effort === 'default' || levels.includes(inherited.effort)))

  function choose(next: Provider, id = '', level = '') {
    provider = next
    model = id
    effort = level
  }
</script>

{#if search}
  <LeadSearch {role} {workload} {chat} {provider} model={model.trim() || inherited?.model || ''}
    effort={effort || inherited?.effort || ''} {choose}/>
{/if}
<div class={['fields', {alternate, search}]}>
  {#if !alternate}
    <label class="field">Provider
      <select aria-label="Provider" value={provider} onchange={e => choose(e.currentTarget.value as Provider)}>
        <option value="codex">{providers.codex}</option>
        <option value="claude">{providers.claude}</option>
        {#if profile || provider === 'opencode'}
          <option value="opencode" disabled={!available}>OpenCode{available ? '' : ' · Check Connections'}</option>
        {/if}
      </select>
    </label>
  {/if}
  {#if provider === 'opencode'}
    {#if available}
      <label class="field model">Model ID
        <select required aria-label="Model ID" bind:value={model}>
          <option value="" disabled>Choose provider/model</option>
          {#each ids as value}<option value={value}>{value}</option>{/each}
          {#if model && !ids.includes(model)}<option value={model} disabled>{model} · Unavailable</option>{/if}
        </select>
        {#if model.length > 24}<small>{model}</small>{/if}
      </label>
    {/if}
    {#if issue && (model || !available)}
      <p class="small warn" role="status">{issue}</p>
    {:else}
      <p class="small dim">No shell, job wake or fallback.</p>
    {/if}
  {:else}
    <label class="field model">
      <span>Model ID{#if inherited && !model.trim() && source}<small> · From {source}</small>{/if}</span>
      <input list={search ? undefined : id} placeholder={inherited?.model ?? 'Enter a model ID'} required={!inherited} maxlength="128" bind:value={model}
        aria-label={alternate ? 'Fallback model ID' : 'Model ID'}
        autocapitalize="off" autocomplete="off" spellcheck="false"
        onkeydown={e => { if (e.key === 'Enter') e.preventDefault() }}
        oninput={() => { effort = '' }}/>
      {#if !search}
        <datalist {id}>
          {#each catalog as m}<option value={m.id}></option>{/each}
        </datalist>
      {/if}
      {#if (model.trim() || inherited?.model || '').length > 24}<small>{model.trim() || inherited?.model}</small>{/if}
    </label>
    <label class="field">Reasoning effort
      <select bind:value={effort} required={!inherit} aria-label={alternate ? 'Fallback effort' : 'Reasoning effort'}>
        <option value="" disabled={!inherit}>{inherit ? 'Inherit · ' + inherited!.effort : 'Choose effort'}</option>
        {#each levels as level}
          <option value={level}>{level}</option>
        {/each}
        {#if effort && !levels.includes(effort)}
          <option value={effort} disabled>{effort} · unavailable</option>
        {/if}
      </select>
    </label>
  {/if}
</div>

<style>
  small { overflow-wrap: anywhere }
  .search { grid-template-columns: repeat(2, minmax(0,1fr)); gap: 10px 12px }
  .search .model, .search p, .search:has(.model select) .field { grid-column: 1 / -1 }
  .search .model { grid-row: 2 }
  .search .field { gap: 4px }
  .search select { padding-inline: 5px }
  @media (max-width: 600px) {
    .search input { font-size: 16px; padding-block: 5px }
    .search { gap: 8px }
  }
  .alternate { grid-template-columns: repeat(2, minmax(0,1fr)); gap: 12px }
  @media (max-width: 430px) { .alternate { grid-template-columns: minmax(0,1fr) } }
</style>
