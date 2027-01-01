<script lang="ts">
  import { untrack } from 'svelte'
  import X from '@lucide/svelte/icons/x'
  import { api, message } from './api'
  import { modes, sourceLabel, type GitHubSettings, type CheckKey } from './github'
  import { workspace as ws } from './workspace.svelte'
  import { merged } from './lastSave'
  import { Button, Field, Segmented } from './lib/ui'

  let { settings, saved }: {
    settings: GitHubSettings; saved: (next: GitHubSettings) => void
  } = $props()
  // The parent keys this editor by the saved revision.
  const original = untrack(() => settings)
  let ci = $state(original.ci)
  let required = $state.raw(original.required)
  let name = $state('')
  // The app that reports what GitHub Actions runs.
  let manual = $derived<CheckKey>({ source: 'check', name, issuer: 15368 })
  let busy = $state(false)
  let error = $state('')
  let changed = $derived(ci !== original.ci || (ci === 'required' &&
    (required.length !== original.required.length || !original.required.every(selected))))
  let tooLong = $derived(new TextEncoder().encode(name).length > 160)

  // What GitHub reported here. Typing a name is only for a project without any yet.
  let seen = $state.raw<CheckKey[]>()
  let unread = $state('')
  let offered = $derived(seen?.filter(key => !selected(key)) ?? [])
  $effect(() => {
    ws.here()
    if (ci !== 'required') return
    const controller = new AbortController()
    api<{ checks: CheckKey[] }>('/projects/' + ws.project!.id + '/github/checks', undefined, controller.signal)
      .then(next => { if (!controller.signal.aborted) { seen = next.checks; unread = '' } })
      .catch(e => { if (!controller.signal.aborted) unread = message(e) })
    return () => controller.abort()
  })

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
      const path = '/projects/' + ws.project!.id + '/github'
      const fields = ({ ci, required }: Pick<GitHubSettings, 'ci' | 'required'>) => ({ ci, required })
      const live = await api<GitHubSettings>(path)
      const save = merged(fields(original), { ci, required }, fields(live))
      saved(await api<GitHubSettings>(path, {
        revision: original.revision, repository: original.repository, ci: save.ci, required: save.ci === 'required' ? save.required : [],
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
    <p>Skip CI after a merge and on Dependabot PRs.</p>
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
    </div>
    {#if offered.length}
      <div>
        <h3>Seen on GitHub</h3>
        {#each offered as key}
          <div class="row item">
            <div class="grow"><bdi>{key.name}</bdi> <small class="dim">· {sourceLabel(key)}</small></div>
            <Button size="sm" aria-label={'Require ' + key.name + ' · ' + sourceLabel(key)}
              disabled={busy || required.length >= 16} onclick={() => add(key)}>Require</Button>
          </div>
        {/each}
      </div>
    {/if}
    {#if seen?.length === 0}<details>
      <summary>Add a check by name</summary>
      <div class="manual">
        <Field label="GitHub Actions job">
          <input bind:value={name} spellcheck="false"/>
          {#if tooLong}<span class="warn">Use a name up to 160 UTF-8 bytes.</span>{/if}
        </Field>
        <div class="actions">
          <Button disabled={busy || required.length >= 16 || !name || tooLong || name !== name.trim() || selected(manual)}
            onclick={() => { add(manual); name = '' }}>Add check</Button>
        </div>
      </div>
    </details>{/if}
  {/if}
  {#if changed}
    {#if ci !== 'off'}<p>Members see names, IDs and results.</p>{/if}
    <p class="warn">Saving stops queued or running fixes and checks after a merge.</p>
  {/if}
  {#if ci === 'required' && unread}<p class="alert" role="alert">{unread}</p>{/if}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  <div class="actions">
    <Button variant="primary" disabled={busy || ws.stale || !changed || (ci === 'required' && !required.length)}
      onclick={save}>{busy ? 'Saving…' : 'Save project CI'}</Button>
  </div>
</section>

<style>
  .fields { font-size: 13px; gap: 14px; color: var(--soft) }
  h3 { color: var(--ink); min-width: max-content }
  .item { border-top: 1px solid var(--line); margin-top: 6px; padding-top: 6px }
  .item button { min-height: 32px }
  .manual { display: grid; grid-template-columns: minmax(0, 1fr); gap: 12px; margin-top: 10px }
  summary { cursor: pointer; color: var(--accent) }
  @media (max-width: 600px) {
    .fields :global(.mode) { width: 100% }
    .fields :global(.mode button) { flex: 1; padding-inline: 5px; min-height: 32px }
  }
</style>
