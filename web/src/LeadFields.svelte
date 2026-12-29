<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { models, providers, type Provider } from './models.svelte'
  import { optionText, updatedAgo } from './modelList'
  import { efforts } from './leadChoices'
  import LeadSearch from './LeadSearch.svelte'
  import { Field, Picker, Search } from './lib/ui'
  let { provider = $bindable(), model = $bindable(''), effort = $bindable(''), inherited, source, alternate,
    search = false, plain = false }:
    { provider: Provider; model: string; effort: string; inherited?: { model: string; effort: string };
      source?: string; /** What a fallback is called: its own fields, set apart. */ alternate?: string
      /** DevOps: every model in one searchable list above the fields. */ search?: boolean
      /** The model dialog: no model description, and a long OpenCode list is searched in its field. */ plain?: boolean } = $props()
  const id = $props.id()
  // Never a valid model ID, so it cannot collide with a listed one.
  const OTHER = ' other'
  let profile = $derived(models.opencode)
  let available = $derived(profile?.status === 'configured')
  let ids = $derived(profile?.models ?? [])
  let query = $state('')
  let matches = $derived(ids.filter(id => query.toLowerCase().trim().split(/\s+/).every(word => id.toLowerCase().includes(word))))
  let modelSearch = $state<HTMLInputElement>()
  let matchList = $state<HTMLDivElement>()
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

  // The project header normally has the cache already. OPS can open before the first
  // project exists. The host reads a CLI's list only when its cached copy is old.
  onMount(() => {
    if (!models.data || models.error) void models.read()
    void models.loadAvailable()
  })
  // A provider change from outside, such as the fallback slot, starts over.
  let typedFor = provider
  $effect.pre(() => {
    if (provider !== typedFor) {
      typedFor = provider
      typing = false
    }
  })

  function choose(next: Provider, id = '') {
    provider = next
    model = id
    effort = ''
    typing = false
  }

  function navigateMatches(event: KeyboardEvent, index: number) {
    // Enter in the search must not submit the form. Enter on a result uses its button.
    if (index === -1 && event.key === 'Enter') { event.preventDefault(); return }
    if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return
    // Keep the old one-Tab path to the results. Clear is one Shift+Tab back.
    const tabToMatches = index === -1 && event.key === 'Tab' && !event.shiftKey
    const step = event.key === 'ArrowDown' || tabToMatches ? 1 : event.key === 'ArrowUp' ? -1 : 0
    if (!step || !matchList) return
    const next = index + step
    const target = next === -1 ? modelSearch : matchList.querySelectorAll('button')[next]
    if (!target) return
    event.preventDefault()
    target.focus()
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
  <LeadSearch {provider} model={model.trim() || inherited?.model || ''} {choose}/>
{/if}
<div class={['fields', { alternate: !!alternate, search }]}>
    <Field dense={search} label="Provider">
      <Picker aria-label={named('provider')} value={provider} onchange={e => choose(e.currentTarget.value as Provider)}>
        <option value="codex">{providers.codex}</option>
        <option value="claude">{providers.claude}</option>
        {#if profile || provider === 'opencode'}
          <option value="opencode" disabled={!available}>OpenCode{available ? '' : profile?.message ? ' · Check Connections' : ' · Add a key'}</option>
        {/if}
      </Picker>
    </Field>
  {#if provider === 'opencode'}
    {#if available}
      <Field dense={search} label="Model ID" class="model opencode" for={id + '-model'}>
        {#if plain && ids.length > 10}
          <Search aria-label="Search models" placeholder="Search models" bind:value={query}
            bind:element={modelSearch} autocapitalize="off" spellcheck="false" onkeydown={e => navigateMatches(e, -1)}/>
          {#if query}
            <div class="matches" role="group" aria-label="Matching models" bind:this={matchList}>
              {#each matches as value, i}
                <button type="button" aria-pressed={model === value} tabindex={i ? -1 : 0}
                  onkeydown={e => navigateMatches(e, i)} onclick={() => { if (model !== value) choose('opencode', value) }}>{value}</button>
              {:else}
                <p class="small dim" role="status">No matches</p>
              {/each}
            </div>
          {/if}
        {/if}
        <Picker id={id + '-model'} required aria-label={alternate ? named('model') : 'Model ID'} bind:value={model} onchange={() => { effort = '' }}>
          <option value="" disabled>Choose provider/model</option>
          {#each matches as value}<option value={value}>{value}</option>{/each}
          {#if model && !matches.includes(model)}<option value={model} disabled={!ids.includes(model)}>{model}{ids.includes(model) ? '' : ' · Unavailable'}</option>{/if}
        </Picker>
        {#if model.length > 24}<small>{model}</small>{/if}
      </Field>
      {#if levels.length || effort}
        <Field dense={search} label="Reasoning effort">
          <Picker bind:value={effort} aria-label={alternate ? named('effort') : 'Reasoning effort'}>
            <option value="">Default effort</option>
            {#each levels as level}<option value={level}>{level}</option>{/each}
            {#if effort && !levels.includes(effort)}<option value={effort}>{effort}</option>{/if}
          </Picker>
        </Field>
      {/if}
    {/if}
    {#if issue && (model || !available)}
      <p class="small warn" role="status">{issue}</p>
    {/if}
  {:else}
    {#snippet modelLabel()}Model{#if inherited && !trimmed && !typing && source}<small>{' · From ' + source}</small>{/if}{/snippet}
    <Field dense={search} label={modelLabel} for={id + '-model'} class="model">
      <Picker id={id + '-model'} aria-label={named('model')} required={!inherited}
        value={custom ? OTHER : trimmed} onchange={e => pick(e.currentTarget.value)}>
        <option value="" disabled={!inherited}>{first()}</option>
        {#each listed as m (m.id)}<option value={m.id}>{optionText(m)}</option>{/each}
        <option value={OTHER}>Other…</option>
      </Picker>
      {#if custom}
        <input bind:this={input} placeholder="Enter a model ID" required={!inherited} maxlength="128" bind:value={model}
          aria-label={named('model') + ' ID'}
          autocapitalize="off" autocomplete="off" spellcheck="false"
          onkeydown={e => { if (e.key === 'Enter') e.preventDefault() }}
          oninput={() => { effort = '' }}/>
        {#if trimmed.length > 24}<small>{trimmed}</small>{/if}
      {:else if shown?.description && !plain}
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
      <Picker bind:value={effort} required={!inherit} aria-label={alternate ? named('effort') : 'Reasoning effort'}>
        <option value="" disabled={!inherit}>{inherit ? 'Inherit · ' + inherited!.effort : 'Choose effort'}</option>
        {#each levels as level}
          <option value={level}>{level}</option>
        {/each}
        {#if effort && !levels.includes(effort)}
          <option value={effort} disabled>{effort} · unavailable</option>
        {/if}
      </Picker>
    </Field>
  {/if}
</div>

<style>
  small { overflow-wrap: anywhere }
  .matches {
    max-height: 120px; overflow: auto; overscroll-behavior: contain;
    background: var(--canvas); border: 1px solid var(--line); border-radius: var(--control-radius);
  }
  .matches button { width: 100%; justify-content: flex-start; text-align: left; padding: 5px 12px; overflow-wrap: anywhere }
  .matches button + button { border-top: 1px solid var(--line) }
  .matches button:hover { background: var(--hover) }
  .matches button[aria-pressed=true] { background: var(--selection); color: var(--accent) }
  .matches button:focus-visible { outline-offset: -2px }
  .matches p { padding: 5px 12px }
  .fields :global(.model label small) { color: var(--dim); font-weight: 400 }
  .status { display: flex; flex-wrap: wrap; align-items: baseline; gap: 2px 8px; color: var(--dim); line-height: 1.5 }
  .status .link { font-size: 12px; padding: 0 }
  .search { grid-template-columns: repeat(2, minmax(0,1fr)); gap: 10px 12px }
  .search :global(.model), .search p, .search:has(:global(.opencode)) :global(.field) { grid-column: 1 / -1 }
  .search :global(.model) { grid-row: 2 }
  @media (max-width: 600px) {
    .search input { font-size: 16px }
    .search { gap: 8px }
  }
  .alternate { grid-template-columns: repeat(2, minmax(0,1fr)); gap: 12px }
  @media (max-width: 430px) { .alternate { grid-template-columns: minmax(0,1fr) } }
</style>
