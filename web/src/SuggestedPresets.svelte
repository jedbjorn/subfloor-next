<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { api, ApiError, message, allRoles, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { models, providers, workloads, type Lead, type Preset, type Workload } from './models.svelte'
  import { families, suggest, suggestedIds, type Choice } from './suggestedPresets'
  import { Button, Card, Segmented, Status } from './lib/ui'

  let { snapshot, close }: {
    snapshot: () => { project: string; user: string; presets: Preset[] }
    close: (summary?: string) => void
  } = $props()
  const choices = { codex: providers.codex, claude: providers.claude, both: 'Both · usage reserve' }
  const list = $props.id()
  // Freeze both the cached list and the saved choices the operator reviewed.
  // A role and workload with a global preset is not missing.
  const global = untrack(() => ws.data!.global_presets)
  const cache = models.data?.cache
  const catalog = cache?.data?.models ?? []
  onMount(() => { void models.loadAvailable() })
  let preview = $state.raw(untrack(() => snapshot()))
  let ids = $state(suggestedIds(catalog))
  // What is connected, until the person picks.
  let picked = $state<Choice>()
  const lists = (key: 'codex' | 'claude') => ['live', 'cached'].includes(models.available?.[key]?.status ?? '')
  let choice = $derived<Choice>(picked ?? (lists('claude') ? lists('codex') ? 'both' : 'claude' : 'codex'))
  let busy = $state(false)
  let error = $state('')
  let stale = $state(false)
  const keys = Object.keys(workloads) as Workload[]
  let rows = $derived(allRoles.map(role => ({
    role, slots: keys.map(workload => {
      const current = preview.presets.find(p => p.workload === workload && p.role === role) ??
        global.find(p => p.workload === workload && p.role === role)
      return { kept: !!current, preset: current ?? suggest(role, workload, choice, ids, catalog, ws.data!.model) }
    }),
  })))
  let additions = $derived(rows.flatMap(row => row.slots.filter(s => !s.kept).map(s => s.preset)))
  let kept = $derived(rows.flatMap(row => row.slots).length - additions.length)

  async function reload() {
    busy = true
    await ws.refresh()
    if (ws.project?.id === preview.project && !ws.stale) {
      preview = snapshot()
      error = ''
      stale = false
    }
    busy = false
  }

  async function save() {
    if (busy || stale || !additions.length || ws.project?.id !== preview.project) return
    busy = true
    error = ''
    try {
      const { added } = await api<{ added: number }>('/projects/' + preview.project + '/presets/fill', { preview, additions })
      if (ws.project?.id !== preview.project) return
      await ws.refresh()
      close(added ? `Saved ${added} new preset${added === 1 ? '' : 's'} · ${kept} kept` : 'All presets already saved')
    } catch (e) {
      stale = e instanceof ApiError && e.status === 409
      error = message(e)
    } finally { busy = false }
  }
</script>

{#snippet lead(value: Lead)}
  {const host = $derived(models.host(value.provider))}
  {#if value.model}{providers[value.provider]} · {value.model}
  {:else if value.provider === 'codex' && host.model !== 'Codex default'}Codex host · {host.model}
  {:else}{host.model}{/if}{value.provider === 'opencode' && !value.effort ? '' : ' · ' + (value.effort ?? host.effort)}
{/snippet}

<Card as="section" class="suggested" aria-label="Suggested presets">
  <div class="row wrap">
    <div class="grow">
      <div class="row wrap">
        <h2>Suggested presets</h2>
      </div>
      <p class="small dim"><strong>{preview.user}</strong> · {ws.project!.name} · Existing chats keep their lead.</p>
    </div>
    <Segmented label="Providers" class="providers">
      {#each Object.keys(choices) as key}
        <button disabled={busy} aria-pressed={choice === key} onclick={() => picked = key as Choice}>{choices[key as Choice]}</button>
      {/each}
    </Segmented>
  </div>

  <div class="fields">
    {#each Object.keys(families) as provider}
      {#if choice === 'both' || choice === provider}
        {const key = $derived(provider as keyof typeof families)}
        <div class="mapping">
          <h3>{providers[key]}</h3>
          {#each families[key] as family}
            <label>{family}
              <input aria-label={family + ' model ID'} bind:value={ids[family]} maxlength="128" disabled={busy}
                list={list + key} placeholder={models.host(key).model}
                autocapitalize="off" autocomplete="off" spellcheck="false"/>
            </label>
          {/each}
        </div>
      {/if}
    {/each}
    <!-- Suggestions only. Each harness's own list, with its display names. -->
    <datalist id={list + 'codex'}>
      {#each catalog as m}<option value={m.id} label={models.listed('codex', m.id)?.label}></option>{/each}
    </datalist>
    <datalist id={list + 'claude'}>
      {#each models.list('claude')?.models ?? [] as m}<option value={m.id} label={m.label}></option>{/each}
    </datalist>
    <p class="small dim">
      {#if choice !== 'claude'}
        {catalog.length && cache?.checked_at ? 'Codex list from ' + timestamp(cache.checked_at, true) + '.' : 'No cached models. Use Refresh in Status.'}
      {/if}
      Blank IDs use host defaults.
    </p>
  </div>

  <table class="table" aria-label="Preset preview">
    <thead><tr><th>Role</th>{#each keys as key}<th>{workloads[key]}</th>{/each}</tr></thead>
    <tbody>
      {#each rows as row}
        <tr>
          <th scope="row"><span class="mono accent">{row.role}</span></th>
          {#each row.slots as { preset, kept }}
            <td>
              <strong>{workloads[preset.workload]}</strong>
              <div>
                {#if kept}<b>Kept ·</b>{' '}{/if}{@render lead(preset)}
                {#if preset.fallback}
                  <div class="dim">→ {@render lead(preset.fallback)}</div>
                  {#if preset.fallback.allow_unknown}<Status state="warning" label="Unknown usage allowed" size="dense" written/>{/if}
                {/if}
              </div>
            </td>
          {/each}
        </tr>
      {/each}
    </tbody>
  </table>

  {#if choice === 'both'}
    <p class="small dim">
      <strong>At {ws.data?.reserve ?? 90}% usage</strong>, the fallback provider may receive chat history and project context.
    </p>
  {/if}
  {#if error}<p role="alert" class="alert">{error}</p>{/if}
  <div class="actions">
    <p class="grow small">{additions.length} to fill · {kept} kept</p>
    <Button disabled={busy} onclick={() => close()}>{additions.length ? 'Cancel' : 'Close'}</Button>
    {#if stale}
      <Button variant="primary" disabled={busy} onclick={reload}>Reload preview</Button>
    {:else if additions.length}
      <Button variant="primary" disabled={busy} onclick={save}>Fill missing presets</Button>
    {/if}
  </div>
</Card>

<style>
  :global(.surface.suggested) { display: grid; grid-template-columns: minmax(0,1fr); gap: 14px; padding: var(--panel-padding) }
  .fields { gap: 8px }
  .mapping { display: grid; grid-template-columns: 100px repeat(3,minmax(0,1fr)); gap: 16px; align-items: center }
  label { display: grid; grid-template-columns: 48px minmax(0,1fr); align-items: center; gap: 8px; color: var(--soft); font-size: 12px }
  table { table-layout: fixed }
  th, td { vertical-align: top }
  th { background: var(--bg) }
  tbody th { font-weight: 550 }
  thead th:first-child { width: 62px }
  td strong { display: none }
  @media (max-width: 930px) {
    .mapping { grid-template-columns: repeat(3,minmax(0,1fr)); gap: 8px }
    h3 { grid-column: 1 / -1 }
    label { grid-template-columns: minmax(0,1fr); gap: 4px }
    table, tbody, tr { display: block }
    thead { display: none }
    th, td { display: grid; grid-template-columns: minmax(0,1fr) minmax(0,2fr); gap: 8px }
    td strong { display: block }
    .row .grow { flex-basis: 100% }
  }
  @media (max-width: 600px) {
    .row :global(.providers) { width: 100% }
    .row :global(.providers button) { flex: 1 1 auto; padding: 6px 4px }
    .mapping { grid-template-columns: minmax(0,1fr); gap: 5px }
    label { grid-template-columns: 54px minmax(0,1fr) }
    /* Keep the fallback wrap from the 13px preview with the 12px phone table text. */
    td { grid-template-columns: minmax(0,5fr) minmax(0,8fr) }
    .actions p { flex-basis: 100% }
  }
</style>
