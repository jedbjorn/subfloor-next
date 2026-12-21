<script lang="ts">
  import { onMount } from 'svelte'
  import Globe from '@lucide/svelte/icons/globe'
  import { api, message } from './api'
  import { attention } from './attention.svelte'
  import { workspace as ws } from './workspace.svelte'

  type Option = { id: 'native' | 'ollama' | 'brave' | 'tavily'; label: string; key: 'present' | 'missing' | 'rejected' | null }
  type Settings = { backend: Option['id']; revision: number; options: Option[]; ready: boolean; message?: string }

  /** Opens the Vault add form for a client's kind; owner only. */
  let { addKey }: { addKey?: (kind: string) => void } = $props()
  const kinds: Record<string, string> = { ollama: 'ollama-cloud', brave: 'brave', tavily: 'tavily' }
  let data = $state.raw<Settings>()
  let choice = $state('')
  let busy = $state(false)
  let error = $state('')
  let owner = $derived(!!ws.data?.is_owner)
  let chosen = $derived(data?.options.find(o => o.id === data?.backend))
  let missing = $derived((data?.options ?? []).filter(o => o.key === 'missing'))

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
  function suffix(option: Option) {
    return option.key === 'missing' ? ' · no key' : option.key === 'rejected' ? ' · key rejected' : ''
  }
  onMount(() => { void load() })
</script>

<div class="row wrap heading">
  <h2 class="row grow"><Globe size={18} class="accent"/> Research</h2>
</div>
<p class="page-note">Research uses each harness's own web tools unless you pick a client.</p>
{#if error}<p role="alert" class="alert">{error}</p>{/if}
{#if data}
  <section class="surface record" aria-label="Research web">
    <div class="row wrap pick">
      <label class="field grow">Web
        <select bind:value={choice} onchange={choose} disabled={!owner || busy}>
          {#each data.options as option (option.id)}
            <option value={option.id} disabled={option.key === 'missing' && option.id !== data.backend}>{option.label}{suffix(option)}</option>
          {/each}
        </select>
      </label>
      <span class={['chip', data.ready ? 'good' : 'warn']} role="status" aria-label="Research status">
        {data.ready ? (data.backend === 'native' ? 'Ready · harness web tools' : 'Ready · ' + chosen?.label) : 'Not ready'}
      </span>
    </div>
    {#if data.message}<p class="warn small">{data.message}</p>{/if}
    {#if owner && addKey && missing.length}
      <ul class="keys" aria-label="Clients without a key">
        {#each missing as option (option.id)}
          <li class="row">
            <span class="grow">{option.label}</span>
            <button class="btn compact" aria-label={'Add ' + option.label + ' key'} onclick={() => addKey(kinds[option.id])}>Add key</button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
{/if}

<style>
  .heading { margin-bottom: 8px }
  section { margin-bottom: var(--section-gap); max-width: 640px }
  .pick { align-items: flex-end; gap: 12px }
  .pick .field { min-width: 220px }
  .chip { padding: 5px 9px; border-radius: 6px; font-size: 11px; font-weight: 550; background: var(--selection); white-space: nowrap; margin-bottom: 4px }
  .small { font-size: 13px }
  .keys { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; font-size: 13px }
  .keys li { gap: 12px; padding-top: 8px; border-top: 1px solid var(--line) }
</style>
