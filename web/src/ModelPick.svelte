<script lang="ts">
  import { onMount } from 'svelte'
  import { models, providers } from './models.svelte'
  import { optionText } from './modelList'
  import { efforts } from './leadChoices'
  import { Picker } from './lib/ui'

  // A sprint seat's model, picked from the lists the harness reports. Never
  // typed: what is not listed cannot be chosen. OpenCode's list is the vault's,
  // as the preset editor shows it.
  type Pickable = 'claude' | 'codex' | 'opencode'
  let { provider = $bindable('claude'), model = $bindable(''), effort = $bindable(''), label = 'Model' }:
    { provider: Pickable; model: string; effort: string; label?: string } = $props()
  const id = $props.id()
  let profile = $derived(models.opencode)
  let openReady = $derived(profile?.status === 'configured' && profile.models.length > 0)
  let list = $derived(provider === 'opencode' ? null : models.list(provider))
  let listed = $derived(provider === 'opencode'
    ? (openReady ? profile!.models.map(m => ({ id: m, text: m })) : [])
    : (list?.models ?? []).map(m => ({ id: m.id, text: optionText(m) })))
  let levels = $derived(model ? efforts(provider, model) : [])
  let reading = $derived(provider !== 'opencode' && models.listing[provider])
  onMount(() => { void models.loadAvailable() })
</script>

<div class="pick" role="group" aria-label={label}>
  <Picker id={id + '-provider'} aria-label="Provider" value={provider}
    onchange={e => { provider = e.currentTarget.value as Pickable; model = ''; effort = '' }}>
    <option value="claude">{providers.claude}</option>
    <option value="codex">{providers.codex}</option>
    {#if profile}
      <option value="opencode" disabled={!openReady}>{providers.opencode}{openReady ? '' : profile.message ? ' · Check Connections' : ' · Add a key'}</option>
    {/if}
  </Picker>
  <Picker aria-label="Model" value={model} disabled={!listed.length}
    onchange={e => { model = e.currentTarget.value; effort = '' }}>
    <option value="">{reading ? 'Reading the list…' : listed.length ? 'Choose a model' : 'No list yet'}</option>
    {#each listed as m (m.id)}<option value={m.id}>{m.text}</option>{/each}
  </Picker>
  {#if provider !== 'opencode' || levels.length}
    <Picker aria-label="Effort" bind:value={effort} disabled={!model}>
      <option value="">Default effort</option>
      {#each levels.filter(l => l !== 'default') as level (level)}<option value={level}>{level}</option>{/each}
    </Picker>
  {/if}
</div>

<style>
  .pick { display: flex; flex-wrap: wrap; gap: 6px }
  .pick > :global(.picker) { flex: 1 1 9em }
</style>
