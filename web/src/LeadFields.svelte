<script lang="ts">
  import { onMount, tick } from 'svelte'
  import type { Role } from './api'
  import { models, providers, type Provider, type Workload } from './models.svelte'
  import { optionText, updatedAgo } from './modelList'
  import { efforts } from './leadChoices'
  import LeadSearch from './LeadSearch.svelte'
  import { Field } from './lib/ui'
  let { role, provider = $bindable(), model = $bindable(''), effort = $bindable(''), inherited, source, alternate,
    search = false, workload, chat = false }:
    { role: Role | 'OPS'; provider: Provider; model: string; effort: string; inherited?: { model: string; effort: string };
      source?: string; /** What a fallback is called: its own fields, set apart. */ alternate?: string; search?: boolean; workload?: Workload; chat?: boolean } = $props()
  const id = $props.id()
  // Never a valid model ID, so it cannot collide with a listed one.
  const OTHER = ' other'
  let profile = $derived(models.opencode)
  let available = $derived(profile?.status === 'configured')
  let ids = $derived(profile?.models ?? [])
  let issue = $derived(models.issue(provider, model))
  let list = $derived(models.list(provider))
  let listed = $derived(list?.models ?? [])
  let trimmed = $derived(model.trim())
  let typing = $state(false)
  let custom = $derived(typing || (!!trimmed && !listed.some(m => m.id === trimmed)))
  let shown = $derived(models.listed(provider, custom ? '' : trimmed || inherited?.model || ''))
  let levels = $derived(efforts(provider, provider === 'opencode' ? model : trimmed || inherited?.model || ''))
  let inherit = $derived(inherited && (inherited.effort === 'default' || levels.includes(inherited.effort)))
  let loading = $derived(provider !== 'opencode' && models.listing[provider])
  let input = $state<HTMLInputElement>()

  onMount(() => { void models.loadAvailable() })
  // A provider change from outside, such as the fallback slot, starts over.
  let typedFor = provider
  $effect.pre(() => {
    if (provider !== typedFor) {
      typedFor = provider
      typing = false
    }
  })

  function choose(next: Provider, id = '', level = '') {
    provider = next
    model = id
    effort = level
    typing = false
  }

  /** "Model", or "Fallback 2 model". */
  function named(what: string) {
    return alternate ? alternate + ' ' + what : what.charAt(0).toUpperCase() + what.slice(1)
  }

  function first() {
    if (!inherited) return 'Choose a model'
    if (inherited.model === providers[provider] + ' default') return inherited.model
    const known = listed.find(m => m.id === inherited.model)
    return 'Inherit · ' + (known ? optionText(known) : inherited.model)
  }

  async function pick(value: string) {
    if (value === OTHER) {
      typing = true
      await tick()
      input?.focus()
      return
    }
    typing = false
    // A new ID needs a fresh effort choice, as when typing one.
    if (value !== trimmed) effort = ''
    model = value
  }

</script>

{#if search}
  <LeadSearch {role} {workload} {chat} {provider} model={model.trim() || inherited?.model || ''}
    effort={effort || inherited?.effort || ''} {choose}/>
{/if}
<div class={['fields', { alternate: !!alternate, search }]}>
    <Field dense={search} label="Provider">
      <select aria-label={named('provider')} value={provider} onchange={e => choose(e.currentTarget.value as Provider)}>
        <option value="codex">{providers.codex}</option>
        <option value="claude">{providers.claude}</option>
        {#if profile || provider === 'opencode'}
          <option value="opencode" disabled={!available}>OpenCode{available ? '' : profile?.message ? ' · Check Connections' : ' · Add a key'}</option>
        {/if}
      </select>
    </Field>
  {#if provider === 'opencode'}
    {#if available}
      <Field dense={search} label="Model ID" class="model opencode">
        <select required aria-label={alternate ? named('model') : 'Model ID'} bind:value={model} onchange={() => { effort = '' }}>
          <option value="" disabled>Choose provider/model</option>
          {#each ids as value}<option value={value}>{value}</option>{/each}
          {#if model && !ids.includes(model)}<option value={model} disabled>{model} · Unavailable</option>{/if}
        </select>
        {#if model.length > 24}<small>{model}</small>{/if}
      </Field>
      {#if levels.length || effort}
        <Field dense={search} label="Reasoning effort">
          <select bind:value={effort} aria-label={alternate ? named('effort') : 'Reasoning effort'}>
            <option value="">Default effort</option>
            {#each levels as level}<option value={level}>{level}</option>{/each}
            {#if effort && !levels.includes(effort)}<option value={effort}>{effort}</option>{/if}
          </select>
        </Field>
      {/if}
    {/if}
    {#if issue && (model || !available)}
      <p class="small warn" role="status">{issue}</p>
    {:else if !alternate}
      <p class="small dim">No job wake.</p>
    {/if}
  {:else}
    {#snippet modelLabel()}Model{#if inherited && !trimmed && !typing && source}<small>{' · From ' + source}</small>{/if}{/snippet}
    <Field dense={search} label={modelLabel} for={id + '-model'} class="model">
      <select id={id + '-model'} aria-label={named('model')} required={!inherited}
        value={custom ? OTHER : trimmed} onchange={e => pick(e.currentTarget.value)}>
        <option value="" disabled={!inherited}>{first()}</option>
        {#each listed as m (m.id)}<option value={m.id}>{optionText(m)}</option>{/each}
        <option value={OTHER}>Other…</option>
      </select>
      {#if custom}
        <input bind:this={input} placeholder="Enter a model ID" required={!inherited} maxlength="128" bind:value={model}
          aria-label={named('model') + ' ID'}
          autocapitalize="off" autocomplete="off" spellcheck="false"
          onkeydown={e => { if (e.key === 'Enter') e.preventDefault() }}
          oninput={() => { effort = '' }}/>
        {#if trimmed.length > 24}<small>{trimmed}</small>{/if}
      {:else if shown?.description}
        <small>{shown.description}</small>
      {/if}
      <div class="status small" role="status">
        <span>
          {#if loading}Reading models from {providers[provider]}…
          {:else if !list}Model list not loaded.
          {:else if list.status === 'live'}From {providers[provider]} · {updatedAgo(models.age(list))}
          {:else if list.status === 'cached'}{list.reason} From {providers[provider]} · {updatedAgo(models.age(list))}
          {:else}{list.reason}{/if}
        </span>
        {#if !loading}
          <button class="link" type="button" aria-label={'Refresh ' + providers[provider] + ' models'}
            onclick={() => models.refreshAvailable(provider as 'claude' | 'codex')}>Refresh</button>
        {/if}
      </div>
    </Field>
    <Field dense={search} label="Reasoning effort">
      <select bind:value={effort} required={!inherit} aria-label={alternate ? named('effort') : 'Reasoning effort'}>
        <option value="" disabled={!inherit}>{inherit ? 'Inherit · ' + inherited!.effort : 'Choose effort'}</option>
        {#each levels as level}
          <option value={level}>{level}</option>
        {/each}
        {#if effort && !levels.includes(effort)}
          <option value={effort} disabled>{effort} · unavailable</option>
        {/if}
      </select>
    </Field>
  {/if}
</div>

<style>
  small { overflow-wrap: anywhere }
  .fields :global(.model label small) { color: var(--dim); font-weight: 400 }
  .status { display: flex; flex-wrap: wrap; align-items: baseline; gap: 2px 8px; color: var(--dim); line-height: 1.5 }
  .status .link { font-size: 12px; padding: 0 }
  .search { grid-template-columns: repeat(2, minmax(0,1fr)); gap: 10px 12px }
  .search :global(.model), .search p, .search:has(:global(.opencode)) :global(.field) { grid-column: 1 / -1 }
  .search :global(.model) { grid-row: 2 }
  .search select { padding-inline: 5px }
  @media (max-width: 600px) {
    .search input { font-size: 16px; padding-block: 5px }
    .search { gap: 8px }
  }
  .alternate { grid-template-columns: repeat(2, minmax(0,1fr)); gap: 12px }
  @media (max-width: 430px) { .alternate { grid-template-columns: minmax(0,1fr) } }
</style>
