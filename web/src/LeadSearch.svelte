<script lang="ts">
  import { onMount } from 'svelte'
  import Search from '@lucide/svelte/icons/search'
  import Check from '@lucide/svelte/icons/check'
  import type { Role } from './api'
  import { models, providers, type FamilyRefresh as RefreshReceipt, type Provider, type Workload } from './models.svelte'
  import { leadChoices } from './leadChoices'
  import FamilyRefresh from './FamilyRefresh.svelte'
  import { compact } from './viewport.svelte'

  let { role, workload, chat, provider, model, effort, choose }: {
    role: Role | 'OPS'; workload?: Workload; chat: boolean; provider: Provider; model: string; effort: string
    choose: (provider: Provider, model: string, effort: string) => void
  } = $props()
  let query = $state('')
  let refreshed = $state.raw<RefreshReceipt>()
  let needsCatalog = $derived(!!models.error || !!models.data && !models.data.cache?.data?.models.length
    && !models.list('codex')?.models.length && !models.listing.codex)
  let search: HTMLInputElement
  let list: HTMLDivElement
  let options = $derived(leadChoices(role, workload, chat))
  let results = $derived.by(() => {
    const terms = query.toLowerCase().trim().split(/\s+/)
    return options.filter(option => {
      const text = [providers[option.provider], option.model, option.label, option.effort, ...option.sources].join(' ').toLowerCase()
      return terms.every(term => text.includes(term))
    })
  })

  // The project header normally has the cache already. OPS can open before
  // the first project exists. The host reads a CLI's list only when its
  // cached copy is old.
  onMount(() => {
    if (!models.data || models.error) void models.read()
    void models.loadAvailable()
  })

  function navigate(event: KeyboardEvent, index: number) {
    if (event.isComposing) return
    if (index === -1 && event.key === 'Enter') {
      event.preventDefault()
      list.querySelector('button')?.click()
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      const next = index + (event.key === 'ArrowDown' ? 1 : -1)
      if (next === -1) search.focus()
      else list.querySelectorAll('button')[next]?.focus()
    }
  }
</script>

<div class="catalog">
  <div class="search">
    <Search size={16}/>
    <input type="search" aria-label="Search models" placeholder={compact.current || role === 'OPS' ? 'Search models' : 'Search by model, provider or role'}
      bind:this={search} bind:value={query} data-focus={!compact.current || undefined}
      autocomplete="off" autocapitalize="off" spellcheck="false"
      onkeydown={e => navigate(e, -1)} oninput={() => { list.scrollTop = 0 }}/>
  </div>
  <div class="results" role="group" aria-label="Model choices" bind:this={list}>
    {#each results as option, i}
      {const selected = $derived(provider === option.provider && model === option.model && (!option.effort || effort === option.effort))}
      <button type="button" aria-pressed={selected} tabindex={i ? -1 : 0}
        onkeydown={e => navigate(e, i)} onclick={() => choose(option.provider, option.model, option.effort)}>
        <span class="grow">
          <strong>{option.model}</strong>
          <small>{[option.label, ...option.sources].filter(Boolean).join(' · ')}</small>
        </span>
        <span class="provider">{providers[option.provider]}
          {#if option.effort}<small>{option.effort} effort</small>{/if}
        </span>
        {#if selected}<Check size={16}/>{/if}
      </button>
    {:else}
      <p class="small dim" role="status">No matches</p>
    {/each}
  </div>
</div>
{#if needsCatalog || refreshed}
  <div>
    {#if needsCatalog}
      {#if models.error}<p class="alert" role="alert">{models.error}</p>{/if}
      <div class="row wrap small dim">
        <span class="grow">{models.error ? 'Codex list unavailable' : 'No cached Codex models'}</span>
        <button class="link" type="button" disabled={models.refreshing} onclick={async () => { refreshed = await models.refresh() }}>
          {models.refreshing ? 'Checking…' : 'Refresh Codex'}
        </button>
      </div>
    {/if}
    <FamilyRefresh disclose={needsCatalog} result={refreshed}/>
  </div>
{/if}

<style>
  .catalog { background: var(--canvas); border: 1px solid var(--edge); border-radius: 9px }
  .search { position: relative; border-bottom: 1px solid var(--line) }
  .search :global(svg) { position: absolute; left: 10px; top: 50%; transform: translateY(-50%); color: var(--dim); pointer-events: none }
  input { padding-left: 34px; border: 1px solid transparent; background: transparent }
  .results { max-height: min(262px, 32dvh); overflow: auto; overscroll-behavior: contain; border-radius: 0 0 8px 8px }
  .results button { width: 100%; padding: 7px 12px; text-align: left; font-size: 13px; overflow-wrap: anywhere }
  button + button { border-top: 1px solid var(--line) }
  button:focus-visible { outline-offset: -2px }
  .results button:hover { background: var(--hover) }
  button[aria-pressed=true] { background: var(--selection); color: var(--accent) }
  .provider { text-align: right; color: var(--soft); font-size: 12px }
  small { display: block; color: var(--dim) }
  p { padding: 10px }
  @media (max-width: 600px) {
    input { font-size: 16px }
    .results button { padding: 6px 9px }
  }
  @media (max-height: 640px) { .results { max-height: 100px } }
</style>
