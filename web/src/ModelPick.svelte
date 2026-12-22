<script lang="ts">
  import { onMount } from 'svelte'
  import { models, providers } from './models.svelte'
  import { optionText } from './modelList'
  import { efforts } from './leadChoices'

  // A sprint seat's model, picked from the lists the harness reports. Never
  // typed: what is not listed cannot be chosen.
  let { provider = $bindable('claude'), model = $bindable(''), effort = $bindable(''), label = 'Model' }:
    { provider: 'claude' | 'codex'; model: string; effort: string; label?: string } = $props()
  const id = $props.id()
  let list = $derived(models.list(provider))
  let listed = $derived(list?.models ?? [])
  let levels = $derived(model ? efforts(provider, model) : [])
  onMount(() => { void models.loadAvailable() })
</script>

<div class="pick" role="group" aria-label={label}>
  <select id={id + '-provider'} aria-label="Provider" value={provider}
    onchange={e => { provider = e.currentTarget.value as 'claude' | 'codex'; model = ''; effort = '' }}>
    <option value="claude">{providers.claude}</option>
    <option value="codex">{providers.codex}</option>
  </select>
  <select aria-label="Model" value={model} disabled={!listed.length}
    onchange={e => { model = e.currentTarget.value; effort = '' }}>
    <option value="">{models.listing[provider] ? 'Reading the list…' : listed.length ? 'Choose a model' : 'No list yet'}</option>
    {#each listed as m (m.id)}<option value={m.id}>{optionText(m)}</option>{/each}
  </select>
  <select aria-label="Effort" bind:value={effort} disabled={!model}>
    <option value="">Default effort</option>
    {#each levels.filter(l => l !== 'default') as level (level)}<option value={level}>{level}</option>{/each}
  </select>
</div>

<style>
  .pick { display: flex; flex-wrap: wrap; gap: 6px }
  .pick select { min-width: 0; flex: 1 1 9em }
</style>
