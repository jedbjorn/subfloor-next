<script lang="ts">
  import { untrack } from 'svelte'
  import X from '@lucide/svelte/icons/x'
  import { api, message } from './api'
  import { modes, sourceLabel, type GitHubSettings, type CheckKey } from './github'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Field, Picker, Segmented } from './lib/ui'

  let { settings, checks = [], saved, cancel }: {
    settings: GitHubSettings; checks?: CheckKey[]; saved: (next: GitHubSettings) => void; cancel?: () => void
  } = $props()
  // The parent keys this editor by the saved revision.
  const original = untrack(() => settings)
  let ci = $state(original.ci)
  let required = $state.raw(original.required)
  let name = $state('')
  let issuer = $state('')
  let source = $state<CheckKey['source']>('check')
  let manual = $derived({ source, name, issuer: Number(issuer) })
  let busy = $state(false)
  let error = $state('')
  let changed = $derived(ci !== original.ci || (ci === 'required' &&
    (required.length !== original.required.length || !original.required.every(selected))))
  let tooLong = $derived(new TextEncoder().encode(name).length > 160)

  function selected(key: CheckKey) {
    return required.some(r => r.source === key.source && r.name === key.name && r.issuer === key.issuer)
  }
  function add({ source, name, issuer }: CheckKey) {
    required = [...required, { source, name, issuer }]
  }
  async function save() {
    busy = true
    error = ''
    try {
      const { revision, repository } = original
      saved(await api<GitHubSettings>('/projects/' + ws.project!.id + '/github', {
        revision, repository, ci, required: ci === 'required' ? required : [],
      }))
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<section class="fields" aria-label="Project CI">
  <div class="row wrap">
    <h3 class="grow">Project CI</h3>
    <Segmented label="CI mode" class="mode">
      {#each Object.entries(modes) as [key, label]}
        <button aria-pressed={ci === key} disabled={busy} onclick={() => ci = key as typeof ci}>{label}</button>
      {/each}
    </Segmented>
  </div>
  {#if ci === 'off'}
    <p>Skip CI when checking PRs.</p>
  {:else if ci === 'advisory'}
    <p>Show CI results without blocking handoff.</p>
  {:else}
    <p>PR and merge commit must both pass.</p>
    <div>
      <h3>Required checks · {required.length} of 16</h3>
      {#each required as key}
        <div class="row item">
          <div class="grow"><bdi>{key.name}</bdi> <small class="dim">· {sourceLabel(key)}</small></div>
          <button class="icon" aria-label={'Remove ' + key.name + ' · ' + sourceLabel(key)}
            disabled={busy} onclick={() => required = required.filter(r => r !== key)}><X size={15}/></button>
        </div>
      {/each}
      {#if checks.length}
        {#each checks.filter(key => !selected(key)) as key}
          <div class="row item">
            <div class="grow"><bdi>{key.name}</bdi> <small class="dim">· {sourceLabel(key)}</small></div>
            <button class="link" aria-label={'Require ' + key.name + ' · ' + sourceLabel(key)}
              disabled={busy || required.length >= 16} onclick={() => add(key)}>Require</button>
          </div>
        {/each}
      {:else}
        <p>{original.ci === 'off' ? 'Save Advisory, then check a PR.' : 'Check a PR to list checks.'}</p>
      {/if}
    </div>
    <details>
      <summary>Add a check manually</summary>
      <div class="manual">
        <Field label="Source">
          <Picker bind:value={source}><option value="check">Check run</option><option value="status">Commit status</option></Picker>
        </Field>
        <Field label={source === 'check' ? 'GitHub App ID' : 'Creator ID'}>
          <input inputmode="numeric" bind:value={issuer}/>
        </Field>
        <Field label={source === 'check' ? 'Check name' : 'Status context'} class="full">
          <input bind:value={name} spellcheck="false"/>
          {#if tooLong}<span class="warn">Use a name up to 160 UTF-8 bytes.</span>{/if}
        </Field>
        <div class="actions full">
          <Button disabled={busy || required.length >= 16 || !name || tooLong || name !== name.trim() ||
            !/^[1-9]\d*$/.test(issuer) || !Number.isSafeInteger(manual.issuer) || selected(manual)}
            onclick={() => { add(manual); name = issuer = '' }}>Add check</Button>
        </div>
      </div>
    </details>
  {/if}
  {#if changed}
    {#if ci !== 'off'}<p>Members see names, IDs and results.</p>{/if}
    <p class="warn">Saving invalidates PR and integration checks and queued or running fixes.</p>
  {/if}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  <div class="actions">
    {#if cancel}<Button disabled={busy} onclick={cancel}>Cancel</Button>{/if}
    <Button variant="primary" disabled={busy || ws.stale || !changed || (ci === 'required' && !required.length)}
      onclick={save}>{busy ? 'Saving…' : 'Save project CI'}</Button>
  </div>
</section>

<style>
  .fields { font-size: 13px; gap: 14px; color: var(--soft) }
  h3 { color: var(--ink); min-width: max-content }
  h3 + p { margin-top: 6px }
  .item { border-top: 1px solid var(--line); margin-top: 6px; padding-top: 6px }
  .item button { min-height: 32px }
  .manual { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; margin-top: 10px }
  .full, .manual :global(.full) { grid-column: 1 / -1 }
  summary { cursor: pointer; color: var(--accent) }
  @media (max-width: 600px) {
    .fields :global(.mode) { width: 100% }
    .fields :global(.mode button) { flex: 1; padding-inline: 5px; min-height: 32px }
  }
</style>
