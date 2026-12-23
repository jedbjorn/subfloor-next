<script lang="ts">
  import { onMount } from 'svelte'
  import { models, providers } from './models.svelte'
  import { optionText } from './modelList'
  import { efforts } from './leadChoices'

  // A sprint seat's model, picked from the lists the harness reports. Never
  // typed: what is not listed cannot be chosen. OpenCode's list is the vault's,
  // as the preset editor shows it; it takes DEV seats only and has no effort.
  type Pickable = 'claude' | 'codex' | 'opencode'
  let { provider = $bindable('claude'), model = $bindable(''), effort = $bindable(''), label = 'Model', opencode = false }:
    { provider: Pickable; model: string; effort: string; label?: string; opencode?: boolean } = $props()
  const id = $props.id()
  let profile = $derived(opencode ? models.opencode : null)
  let openReady = $derived(profile?.status === 'configured' && profile.models.length > 0)
  let list = $derived(provider === 'opencode' ? null : models.list(provider))
  let listed = $derived(provider === 'opencode'
    ? (openReady ? profile!.models.map(m => ({ id: m, text: m })) : [])
    : (list?.models ?? []).map(m => ({ id: m.id, text: optionText(m) })))
  let levels = $derived(model && provider !== 'opencode' ? efforts(provider, model) : [])
  let reading = $derived(provider !== 'opencode' && models.listing[provider])
  // A seat that cannot take OpenCode drops it.
  $effect(() => { if (provider === 'opencode' && !opencode) { provider = 'claude'; model = ''; effort = '' } })
  onMount(() => { void models.loadAvailable() })
</script>

<div class="pick" role="group" aria-label={label}>
  <select id={id + '-provider'} aria-label="Provider" value={provider}
    onchange={e => { provider = e.currentTarget.value as Pickable; model = ''; effort = '' }}>
    <option value="claude">{providers.claude}</option>
    <option value="codex">{providers.codex}</option>
    {#if profile}
      <option value="opencode" disabled={!openReady}>{providers.opencode}{openReady ? '' : profile.message ? ' · Check Connections' : ' · Add a key'}</option>
    {/if}
  </select>
  <select aria-label="Model" value={model} disabled={!listed.length}
    onchange={e => { model = e.currentTarget.value; effort = '' }}>
    <option value="">{reading ? 'Reading the list…' : listed.length ? 'Choose a model' : 'No list yet'}</option>
    {#each listed as m (m.id)}<option value={m.id}>{m.text}</option>{/each}
  </select>
  {#if provider !== 'opencode'}
    <select aria-label="Effort" bind:value={effort} disabled={!model}>
      <option value="">Default effort</option>
      {#each levels.filter(l => l !== 'default') as level (level)}<option value={level}>{level}</option>{/each}
    </select>
  {/if}
</div>

<style>
  .pick { display: flex; flex-wrap: wrap; gap: 6px }
  .pick select { min-width: 0; flex: 1 1 9em }
</style>
