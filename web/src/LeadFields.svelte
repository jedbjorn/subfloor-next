<script lang="ts" module>
  export type GroupedModel = { id: string; label: string; efforts: string[]; reason?: string | null }
  export type ModelGroup = { label: string; options: GroupedModel[] }
</script>

<script lang="ts">
  import { onMount } from 'svelte'
  import { models, providers, type Provider } from './models.svelte'
  import { optionText, updatedAgo } from './modelList'
  import { efforts } from './leadChoices'
  import { Field, Picker, Search } from './lib/ui'

  // The one set of fields that names a model: provider, model and effort, each from the list the
  // harness or the vault gives. A saved model that left its list stays, marked as not listed.
  let { provider = $bindable('codex'), model = $bindable(''), effort = $bindable(''), inherited, source, alternate,
    groups, plain = false, focus = false, changed }:
    { provider?: Provider; model: string; effort: string; /** What an empty choice stands for. */ inherited?: { model: string; effort: string };
      source?: string; /** What a fallback is called: its own fields, set apart. */ alternate?: string
      /** A model catalog grouped by provider, with the levels for each option. */
      groups?: ModelGroup[]
      /** The model dialog: no model description. */ plain?: boolean
      focus?: boolean; /** After each choice, for a screen that saves at once. */ changed?: () => void } = $props()
  const id = $props.id()
  let open = $derived(provider === 'opencode')
  let profile = $derived(models.opencode)
  let available = $derived(profile?.status === 'configured')
  let usual = $derived(open ? models.host(provider) : inherited)
  let offered = $derived(groups ? [] : models.offers(provider))
  let query = $state('')
  let matches = $derived(offered.filter(m => query.toLowerCase().trim().split(/\s+/).every(word => optionText(m).toLowerCase().includes(word))))
  let search = $state<HTMLInputElement>()
  let found = $state<HTMLDivElement>()
  let issue = $derived(models.issue(provider, model))
  let list = $derived(models.list(provider))
  let shown = $derived(models.listed(provider, model || usual?.model || ''))
  let levels = $derived(groups ? [...new Set(groups.flatMap(g => g.options).find(m => m.id === model)?.efforts)]
    : efforts(provider, model || usual?.model || ''))
  let inherit = $derived(usual && (usual.effort === 'default' || levels.includes(usual.effort)))
  let loading = $derived(!open && models.listing[provider as 'claude' | 'codex'])

  // The project header normally has the cache already. OPS can open before the first
  // project exists. The host reads a CLI's list only when its cached copy is old.
  onMount(() => {
    if (groups) return
    if (!models.data || models.error) void models.read()
    void models.loadAvailable()
  })
  // Also when a fallback moves up into this slot.
  $effect.pre(() => { provider; query = '' })

  function choose(next: Provider, id = '') {
    // An effort belongs to its model.
    if (next !== provider || id !== model) effort = ''
    provider = next
    model = id
    changed?.()
  }

  function navigate(event: KeyboardEvent, index: number) {
    // Enter in the search takes the first match and must not submit the form. Enter on a result uses its button.
    if (index === -1 && event.key === 'Enter') {
      event.preventDefault()
      if (!event.isComposing) found?.querySelector('button')?.click()
      return
    }
    if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return
    // One Tab to the results. Clear is one Shift+Tab back.
    const tab = index === -1 && event.key === 'Tab' && !event.shiftKey
    const step = event.key === 'ArrowDown' || tab ? 1 : event.key === 'ArrowUp' ? -1 : 0
    if (!step || !found) return
    const next = index + step
    const target = next === -1 ? search : found.querySelectorAll('button')[next]
    if (!target) return
    event.preventDefault()
    target.focus()
  }

  /** "Model", or "Fallback 2 model". */
  function named(what: string) {
    return alternate ? alternate + ' ' + what : what.charAt(0).toUpperCase() + what.slice(1)
  }

  let first = $derived.by(() => {
    if (!usual?.model) return 'Choose a model'
    if (usual.model === providers[provider] + ' default') return usual.model
    const known = offered.find(m => m.id === usual.model)
    return 'Inherit · ' + (known ? optionText(known) : usual.model)
  })
</script>

<div class={alternate || groups ? 'pair' : 'fields'}>
  {#if groups}
    <Field label="Model" class="model grow">
      <Picker label="Model" value={model} onchange={e => {
        const next = e.currentTarget.value
        const options = groups?.flatMap(g => g.options)
        if (!options?.find(m => m.id === next)?.efforts.includes(effort)) effort = ''
        model = next
        changed?.()
      }}>
        <option value="">Automatic</option>
        {#each groups as group (group.label)}
          <optgroup label={group.label}>
            {#each group.options as option (option.id)}
              <option value={option.id} disabled={!!option.reason} title={option.reason ?? undefined}>
                {option.label}{option.reason ? ' · ' + option.reason : ''}
              </option>
            {/each}
          </optgroup>
        {/each}
      </Picker>
    </Field>
  {:else}
    <Field label="Provider">
      <Picker aria-label={named('provider')} data-focus={focus || undefined} value={provider} onchange={e => choose(e.currentTarget.value as Provider)}>
        <option value="codex">{providers.codex}</option>
        <option value="claude">{providers.claude}</option>
        {#if profile || open}
          <option value="opencode" disabled={!available}>{providers.opencode}{available ? '' : profile?.message ? ' · Check Connections' : ' · Add a key'}</option>
        {/if}
      </Picker>
    </Field>
  {/if}
  {#if !groups && (!open || available)}
    {#snippet label()}Model{#if usual?.model && !model && source}<small>{' · From ' + source}</small>{/if}{/snippet}
    <Field {label} for={id + '-model'} class="model">
      {#if offered.length > 10}
        <Search aria-label="Search models" placeholder="Search models" bind:value={query}
          bind:element={search} autocapitalize="off" spellcheck="false" onkeydown={e => navigate(e, -1)}/>
        {#if query}
          <div class="matches" role="group" aria-label="Matching models" bind:this={found}>
            {#each matches as m, i (m.id)}
              <button type="button" aria-pressed={model === m.id} tabindex={i ? -1 : 0}
                onkeydown={e => navigate(e, i)} onclick={() => choose(provider, m.id)}>{optionText(m)}</button>
            {:else}
              <p class="small dim" role="status">No matches</p>
            {/each}
          </div>
        {/if}
      {/if}
      <Picker id={id + '-model'} aria-label={named('model')} required={!usual?.model} value={model} onchange={e => choose(provider, e.currentTarget.value)}>
        <option value="" disabled={!usual?.model}>{first}</option>
        {#each matches as m (m.id)}<option value={m.id}>{optionText(m)}</option>{/each}
        {#if model && !matches.some(m => m.id === model)}
          <option value={model}>{model}{!offered.length || offered.some(m => m.id === model) ? '' : ' · Not listed'}</option>
        {/if}
      </Picker>
      {#if shown?.description && !plain}<small>{shown.description}</small>
      {:else if model.length > 24}<small>{model}</small>{/if}
      {#if !open}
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
      {/if}
    </Field>
  {/if}
  {#if groups ? levels.length || effort : (!open || available) && (levels.length || effort || !open)}
    <Field label={groups ? 'Thinking' : 'Reasoning effort'}>
      <Picker value={effort} onchange={e => { effort = e.currentTarget.value; changed?.() }} required={!groups && !inherit}
        aria-label={groups ? 'Thinking' : alternate ? named('effort') : 'Reasoning effort'}>
        <option value="" disabled={!groups && !inherit}>{groups ? 'Default' : !inherit ? 'Choose effort' : usual!.effort === 'default' ? 'Default effort' : 'Inherit · ' + usual!.effort}</option>
        {#each levels as level (level)}<option value={level}>{level}</option>{/each}
        {#if effort && !levels.includes(effort)}<option value={effort}>{effort} · Not listed</option>{/if}
      </Picker>
    </Field>
  {/if}
  {#if !groups && open && issue && (model || !available)}<p class="small warn" role="status">{issue}</p>{/if}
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
  div :global(.model label small) { color: var(--dim); font-weight: 400 }
  /* Smaller text makes a phone zoom in on the box. */
  @media (max-width: 600px) { div :global(.search input) { font-size: 16px } }
  .status { display: flex; flex-wrap: wrap; align-items: baseline; gap: 2px 8px; color: var(--dim); line-height: 1.5 }
  .status .link { font-size: 12px; padding: 0 }
</style>
