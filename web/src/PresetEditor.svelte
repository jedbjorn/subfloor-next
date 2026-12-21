<script lang="ts">
  import { untrack } from 'svelte'
  import Check from '@lucide/svelte/icons/check'
  import ListChecks from '@lucide/svelte/icons/list-checks'
  import Pencil from '@lucide/svelte/icons/pencil'
  import { api, ApiError, message, roles, type Role } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { models, initialSelection, workloads, providers, type Provider, type Workload } from './models.svelte'
  import { codexEfforts, codexFamily } from './leadChoices'
  import DeliveryDefaults from './DeliveryDefaults.svelte'
  import { devSetup } from './devSetup.svelte'
  import LeadFields from './LeadFields.svelte'
  import PresetChoices from './PresetChoices.svelte'
  import HelpLink from './HelpLink.svelte'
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
  let issue = $derived(editing && models.issue(editing.role, provider, model))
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
    const preset = models.preset(role, workload)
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
        follow_latest: !reset && canFollow && following,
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
      <button class="btn" onclick={() => suggesting = false}>Back</button>
    {/await}
  {:else}
    <div class="row heading wrap">
      <h2 class="grow">Model presets</h2>
      <button class="btn" onclick={() => delivery = true}>Delivery defaults</button>
      {#if ws.data!.presets.length < 16}
        <button class="btn" onclick={() => { saved = undefined; suggesting = true }}>
          <ListChecks size={15}/> Suggested presets
        </button>
      {/if}
    </div>
    {#if result}<p class="good small row" role="status"><Check size={15}/>{result}</p>{/if}
    <p class="page-note">Choose your leads for <strong>{ws.project!.name}</strong>. Existing chats keep their lead.</p>
    <PresetChoices selected={workload} {choose}/>
    <div class="surface roles">
      {#each roles('team') as role}
        {const lead = $derived(models.resolve(role, { workload }))}
        {const preset = $derived(models.preset(role, workload))}
        <div class="role">
          <div class="row"><b class="mono accent">{role}</b><h3>{names[role]}</h3>
            {#if !roles(ws.project!.mode).includes(role)}<small class="dim">{role === 'REV' ? 'Build reviews in Solo' : 'Team only'}</small>{/if}
          </div>
          <div class="lead">
            <strong>{lead.expected.model ?? providers[lead.provider] + ' default'}</strong>
            <small class="dim">{providers[lead.provider]}{lead.provider === 'opencode' ? ' · Manual' : ' · ' + lead.effort + ' effort'}
              {#if preset?.follow_latest && lead.provider === 'codex'} · Following latest{/if}
            </small>
            {#if lead.issue}<small class="warn">{lead.issue}</small>{/if}
            {#if lead.alternate}
              <small class="accent">At 90% → {providers[lead.alternate.provider]} · {lead.alternate.model ?? 'default'} · {lead.alternate.effort ?? 'default'} effort
                {#if preset?.follow_latest && lead.alternate.provider === 'codex'} · Following latest{/if}
              </small>
            {/if}
          </div>
          <div class="row buttons">
            {#if saved === role}
              <small class="good row" role="status"><Check size={14}/> Saved</small>
            {:else if !preset}
              <small class="dim source">Host defaults</small>
            {/if}
            <button class="btn" aria-label={'Edit ' + role + ' preset'} onclick={() => edit(role)}><Pencil size={14}/> Edit</button>
          </div>
        </div>
      {/each}
    </div>
    <p class="small dim">Delivery defaults set review, repairs, Live drive and delegation for Builds and Team sprints. Ask stays read-only.</p>
  {/if}
</section>
{#if delivery}
  <DeliveryDefaults close={ok => { delivery = false; if (ok) result = 'Delivery defaults saved' }}/>
{/if}
{#snippet follow()}
  <div class="follow">
    <div class="row wrap">
      <label class="row grow"><input type="checkbox" disabled={!canFollow} bind:checked={following}/>
        Follow latest {family || 'release'}
      </label>
      <HelpLink page="models" section="follow-the-latest-compatible-model" label="Details"/>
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
    {#snippet actions()}<HelpLink page="models" section={useFallback ? 'optional-90-reserve' : 'set-up-the-four-workloads'}/>{/snippet}
    <form class="fields" onsubmit={e => { e.preventDefault(); void save(false) }}>
      <LeadFields role={editing.role} bind:provider bind:model bind:effort inherited={models.host(provider)} source="the host"/>
      {#if provider === 'codex'}{@render follow()}{/if}
      {#if provider !== 'opencode'}
        <div class="fallback fields">
          <label class="row"><input type="checkbox" bind:checked={useFallback}/>
            Switch to {providers[alternate]} at 90% usage
          </label>
          {#if useFallback}
            <p class="small dim">New turns can share chat history and project context with {providers[alternate]}.</p>
            <LeadFields role={editing.role} provider={alternate} bind:model={secondModel} bind:effort={secondEffort}
              inherited={models.host(alternate)} source="the host" alternate/>
            {#if alternate === 'codex'}{@render follow()}{/if}
            <label class="row"><input type="checkbox" bind:checked={unknown}/> Allow fallback with unknown usage</label>
          {/if}
        </div>
      {/if}
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <button type="button" class="link reset" disabled={busy} onclick={() => save(true)}>Use host defaults</button>
        <button type="button" class="btn" disabled={busy} onclick={() => editing = undefined}>Cancel</button>
        <button type="submit" class="btn primary" disabled={busy || !!issue}>Save preset</button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  .heading, p.good { margin-bottom: 7px }
  .roles { margin: var(--section-gap) 0 12px }
  .role { display: grid; grid-template-columns: minmax(205px,.9fr) minmax(0,1.5fr) auto; align-items: center; gap: 12px; padding: 16px var(--panel-padding) }
  .role + .role { border-top: 1px solid var(--line) }
  .mono { font-size: 13px; margin-right: 6px }
  .lead { font-size: 13px; display: grid; gap: 3px; overflow-wrap: anywhere }
  .buttons { gap: 14px }
  .reset { margin-right: auto }
  .fallback { padding-block: 14px; border-block: 1px solid var(--line); gap: 10px }
  input[type=checkbox] { flex: none; width: 15px; height: 15px; margin: 0; accent-color: var(--accent) }
  .follow p { margin-left: 23px }
  @media (max-width: 720px) {
    .role { grid-template-columns: minmax(0,1fr) auto; gap: 7px }
    .role > .row:first-child { flex-wrap: wrap }
    .lead { grid-area: 2 / 1 / 3 / 2 }
    .buttons { grid-area: 1 / 2 / 3 / 3; flex-direction: column; gap: 4px }
    .source { display: none }
  }
</style>
