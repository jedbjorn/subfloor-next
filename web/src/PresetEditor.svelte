<script lang="ts">
  import { Button, Card, Checkbox, Status } from './lib/ui'
  import { untrack } from 'svelte'
  import Check from '@lucide/svelte/icons/check'
  import ListChecks from '@lucide/svelte/icons/list-checks'
  import Pencil from '@lucide/svelte/icons/pencil'
  import { api, ApiError, message, allRoles, roles, type Role } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { behind, models, initialSelection, workloads, providers, type Provider, type Workload } from './models.svelte'
  import { codexEfforts, codexFamily } from './leadChoices'
  import DeliveryDefaults from './DeliveryDefaults.svelte'
  import { devSetup } from './devSetup.svelte'
  import LeadFields from './LeadFields.svelte'
  import PresetChoices from './PresetChoices.svelte'
  import Dialog from './Dialog.svelte'

  const names = { DEV: 'Development', PLN: 'Planning', REV: 'Review', ADM: 'Project admin' }
  let workload = $derived(ws.route.preset && Object.hasOwn(workloads, ws.route.preset)
    ? ws.route.preset as Workload : untrack(() => initialSelection(ws.role, ws.runs.at(-1)).workload))
  let delivery = $state(!!devSetup.paused?.defaults)
  let suggesting = $state(false)
  let result = $state('')
  let editing = $state.raw<{ role: Role; workload: Workload; preview: ReturnType<typeof snapshot> }>()
  let provider = $state<Provider>('codex')
  let model = $state('')
  let issue = $derived(editing && models.issue(provider, model))
  let effort = $state('')
  let useFallback = $state(false)
  let alternate = $derived<Provider>(provider === 'codex' ? 'claude' : 'codex')
  let secondModel = $state('')
  let secondEffort = $state('')
  let unknown = $state(false)
  let codexId = $derived(provider === 'codex' ? model.trim() : provider === 'claude' && useFallback ? secondModel.trim() : '')
  let family = $derived(codexFamily(codexId))
  let canFollow = $derived(!!family && codexEfforts.includes(provider === 'codex' ? effort : secondEffort))
  let following = $state(false)
  let alternateFor = $state<Provider>()
  $effect(() => {
    // Editing an ID clears its effort. Require fresh consent for a new ID
    // or a move between primary and fallback.
    if (!canFollow) following = false
    if (provider !== alternateFor) {
      alternateFor = provider
      useFallback = false
      secondEffort = secondModel = ''
      unknown = false
    }
  })
  let busy = $state(false)
  let saved = $state<Role>()
  let error = $state('')

  function snapshot() {
    return { project: ws.project!.id, user: ws.data!.user, presets: ws.data!.presets }
  }

  function choose(preset: Workload) {
    saved = undefined
    ws.navigate({ settings: 'presets', preset })
  }

  function edit(role: Role) {
    // Without a saved preset the editor starts from the role's default.
    const kept = models.saved(role, workload)
    const row = models.preset(role, workload)
    const own = row?.fallback && [row.fallback, ...row.fallback.more ?? []].find(l => l.provider !== 'opencode' && l.provider !== row.provider)
    const preset = kept ?? (row && { ...row, follow_latest: false,
      fallback: row.provider !== 'opencode' && own ? { ...own, allow_unknown: true } : null })
    provider = preset?.provider ?? 'codex'
    alternateFor = provider
    useFallback = !!preset?.fallback
    secondModel = preset?.fallback?.model ?? ''
    secondEffort = preset?.fallback?.effort ?? ''
    unknown = preset?.fallback?.allow_unknown ?? false
    model = preset?.model ?? ''
    effort = preset?.effort ?? ''
    following = !!preset?.follow_latest
    saved = undefined
    error = ''
    result = ''
    editing = { role, workload, preview: snapshot() }
  }

  async function save(reset: boolean) {
    if (busy || !editing || (!reset && issue)) return
    busy = true
    error = ''
    const { role, workload, preview } = editing
    const project = preview.project
    try {
      await api('/projects/' + project + '/presets', { preview, role, workload, provider: reset ? 'codex' : provider,
        model: reset ? null : model.trim() || null, effort: reset ? null : effort || null,
        reset, follow_latest: !reset && canFollow && following,
        fallback: reset || !useFallback || provider === 'opencode' ? null : {
          provider: alternate, model: secondModel.trim() || null, effort: secondEffort || null, allow_unknown: unknown,
        } })
      if (project !== ws.project?.id) return
      await ws.refresh()
      saved = role
      editing = undefined
    } catch (e) {
      error = message(e)
      if (e instanceof ApiError && e.status === 409) await ws.refresh()
    } finally { busy = false }
  }
</script>

<section aria-label="Project model presets">
  {#if suggesting}
    {#await import('./SuggestedPresets.svelte')}
      <p class="dim small">Loading suggestions…</p>
    {:then suggested}
      <suggested.default {snapshot} close={(summary = '') => { suggesting = false; result = summary }}/>
    {:catch}
      <p class="alert" role="alert">Couldn’t load suggestions. Reopen Model presets to retry.</p>
      <Button onclick={() => suggesting = false}>Back</Button>
    {/await}
  {:else}
    <div class="row heading wrap">
      <h2 class="grow">Model presets</h2>
      <Button onclick={() => delivery = true}>Delivery defaults</Button>
      {#if ws.data!.presets.length < 16}
        <Button onclick={() => { saved = undefined; suggesting = true }}>
          <ListChecks size={15}/> Suggested presets
        </Button>
      {/if}
    </div>
    {#if result}<p class="good small row" role="status"><Check size={15}/>{result}</p>{/if}
    <p class="page-note">Choose your leads for <strong>{ws.project!.name}</strong>. Existing chats keep their lead.</p>
    {#if allRoles.some(role => models.missing(role, workload)) && ws.data?.role_defaults?.ready}
      <p class="small warn" role="status">{ws.data.role_defaults.connect}</p>
    {/if}
    <PresetChoices selected={workload} {choose}/>
    <Card class="roles">
      {#each allRoles as role}
        {const lead = $derived(models.resolve(role, { workload }))}
        {const preset = $derived(models.preset(role, workload))}
        <div class="role">
          <div class="row"><b class="mono accent">{role}</b><h3>{names[role]}</h3>
            {#if !roles(ws.project!.mode).includes(role)}<small class="dim">{'Reviews in Solo'}</small>{/if}
          </div>
          <div class="lead">
            {#if models.missing(role, workload)}
              <strong>{lead.label}</strong>
            {:else}
              <strong>{lead.expected.model ?? providers[lead.provider] + ' default'}</strong>
              <small class="dim">{providers[lead.provider]}{lead.provider === 'opencode' && !lead.expected.effort ? '' : ' · ' + lead.effort + ' effort'}
                {#if preset?.follow_latest && lead.provider === 'codex'} · Following latest{/if}
              </small>
            {/if}
            {#if lead.issue && !models.missing(role, workload)}<small class="warn">{lead.issue}</small>{/if}
            {#if lead.alternate?.standard}
              <small class="accent" title={'At ' + (ws.data?.reserve ?? 90) + '% usage, or when it is not available'}>Then {behind(lead.alternate).join(' → ')}</small>
            {:else if lead.alternate}
              <small class="accent">At {ws.data?.reserve ?? 90}% → {providers[lead.alternate.provider]} · {lead.alternate.model ?? 'default'} · {lead.alternate.effort ?? 'default'} effort
                {#if preset?.follow_latest && lead.alternate.provider === 'codex'} · Following latest{/if}
              </small>
            {/if}
          </div>
          <div class="row buttons">
            {#if saved === role}
              <small class="row" role="status"><Status state="done" label="Saved" size="dense" written/></small>
            {:else if !models.saved(role, workload)}
              <small class="dim source">{ws.data?.role_defaults ? 'Default' : 'Host defaults'}</small>
            {/if}
            <Button aria-label={'Edit ' + role + ' preset'} onclick={() => edit(role)}><Pencil size={14}/> Edit</Button>
          </div>
        </div>
      {/each}
    </Card>
    <p class="small dim">Delivery defaults set review, repairs, Live drive and delegation for Builds and Team sprints. Ask never edits files.</p>
  {/if}
</section>
{#if delivery}
  <DeliveryDefaults close={ok => { delivery = false; if (ok) result = 'Delivery defaults saved' }}/>
{/if}
{#snippet follow()}
  <div class="follow">
    <div class="row wrap">
      <Checkbox class="grow" disabled={!canFollow} bind:checked={following}>Follow latest {family || 'release'}</Checkbox>
    </div>
    <p class="small dim">
      {#if canFollow}Refresh Codex updates this preset for new work.
      {:else if family}Choose an explicit effort to follow {family}.
      {:else}Choose a numbered Astra, Sol or Luna model and effort.{/if}
    </p>
  </div>
{/snippet}
{#if editing}
  <Dialog title={editing.role + ' · ' + workloads[editing.workload]} close={() => { if (!busy) editing = undefined }}>
    <form class="fields" onsubmit={e => { e.preventDefault(); void save(false) }}>
      <LeadFields role={editing.role} bind:provider bind:model bind:effort inherited={models.host(provider)} source="the host"/>
      {#if provider === 'codex'}{@render follow()}{/if}
      {#if provider !== 'opencode'}
        <div class="fallback fields">
          <Checkbox bind:checked={useFallback}>Switch to {providers[alternate]} at {ws.data?.reserve ?? 90}% usage</Checkbox>
          {#if useFallback}
            <p class="small dim">New turns can share chat history and project context with {providers[alternate]}.</p>
            <LeadFields role={editing.role} provider={alternate} bind:model={secondModel} bind:effort={secondEffort}
              inherited={models.host(alternate)} source="the host" alternate/>
            {#if alternate === 'codex'}{@render follow()}{/if}
            <Checkbox bind:checked={unknown}>Allow fallback with unknown usage</Checkbox>
          {/if}
        </div>
      {/if}
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        {#if models.saved(editing.role, editing.workload)}
          <button type="button" class="link reset" disabled={busy} onclick={() => save(true)}>{ws.data?.role_defaults ? 'Back to default' : 'Use host defaults'}</button>
        {/if}
        <Button type="button" disabled={busy} onclick={() => editing = undefined}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={busy || !!issue}>Save preset</Button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  .heading, p.good { margin-bottom: 7px }
  :global(.surface.roles) { margin: var(--section-gap) 0 12px }
  .role { display: grid; grid-template-columns: minmax(205px,.9fr) minmax(0,1.5fr) auto; align-items: center; gap: 12px; padding: 16px var(--panel-padding) }
  .role + .role { border-top: 1px solid var(--line) }
  .mono { font-size: 13px; margin-right: 6px }
  .lead { font-size: 13px; display: grid; gap: 3px; overflow-wrap: anywhere }
  .buttons { gap: 14px }
  .reset { margin-right: auto }
  .fallback { padding-block: 14px; border-block: 1px solid var(--line); gap: 10px }
  .follow p { margin-left: 24px }
  @media (max-width: 720px) {
    .role { grid-template-columns: minmax(0,1fr) auto; gap: 7px }
    .role > .row:first-child { flex-wrap: wrap }
    .heading h2 { flex-basis: 100% }
    .lead { grid-area: 2 / 1 / 3 / 2 }
    .buttons { grid-area: 1 / 2 / 3 / 3; flex-direction: column; gap: 4px }
  }
</style>
