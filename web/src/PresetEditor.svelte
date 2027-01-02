<script lang="ts">
  import HelpLink from './HelpLink.svelte'
  import { Button, Card, Checkbox, Dialog, Status } from './lib/ui'
  import { untrack } from 'svelte'
  import Check from '@lucide/svelte/icons/check'
  import ListChecks from '@lucide/svelte/icons/list-checks'
  import Pencil from '@lucide/svelte/icons/pencil'
  import { api, message, allRoles, type Source } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { behind, models, initialSelection, workloads, providers, type PresetRole, type Provider, type Workload } from './models.svelte'
  import { chosenOver } from './lastSave'
  import { asFallback, asLead, chosen, codexEfforts, codexFamily, type ChosenLead } from './leadChoices'
  import DeliveryDefaults from './DeliveryDefaults.svelte'
  import { devSetup } from './devSetup.svelte'
  import LeadFields from './LeadFields.svelte'
  import Fallbacks from './Fallbacks.svelte'
  import PresetChoices from './PresetChoices.svelte'
  import SourceLine from './SourceLine.svelte'

  // In a project its own presets; in Global settings the person's presets for
  // every project without its own.
  let { global = false }: { global?: boolean } = $props()
  let presets = $derived(global ? ws.data!.global_presets : ws.data!.presets)
  /** The preset this screen itself saved, not one it inherits. */
  function own(role: PresetRole, workload: Workload) {
    const preset = models.saved(role, workload, presets)
    return preset && (global || preset.source !== 'global') ? preset : undefined
  }
  function source(role: PresetRole, workload: Workload): Source {
    if (own(role, workload)) return global ? 'global' : 'project'
    return models.saved(role, workload, presets) ? 'global' : 'suggested'
  }

  const names = { DEV: 'Development', PLN: 'Planning', REV: 'Review', ADM: 'Project admin', AUD: 'Release audit' }
  const rows: PresetRole[] = [...allRoles, 'AUD']
  // The Release audit has one row for every size.
  const size = (role: PresetRole) => role === 'AUD' ? 'medium' : workload
  let workload = $derived(ws.route.preset && Object.hasOwn(workloads, ws.route.preset)
    ? ws.route.preset as Workload : untrack(() => initialSelection(ws.role, ws.previous).workload))
  let delivery = $state(untrack(() => !global && !!devSetup.paused?.defaults))
  let suggesting = $state(false)
  let result = $state('')
  let editing = $state.raw<{ role: PresetRole; workload: Workload; preview?: ReturnType<typeof snapshot> }>()
  let provider = $state<Provider>('codex')
  let model = $state('')
  let effort = $state('')
  let fallbacks = $state<ChosenLead[]>([])
  let issue = $derived(editing && [{ provider, model }, ...fallbacks].map(l => models.issue(l.provider, l.model)).find(Boolean))
  let unknown = $state(false)
  // The latest release is followed for the first choice, or for the model right behind it.
  const followed = ([first, second]: ChosenLead[]) => first.provider === 'codex' ? first : second?.provider === 'codex' ? second : undefined
  const follows = (lead?: ChosenLead) => !!lead && !!codexFamily(lead.model) && codexEfforts.includes(lead.effort)
  let follower = $derived(followed([{ provider, model, effort }, ...fallbacks]))
  let family = $derived(codexFamily(follower?.model ?? ''))
  let canFollow = $derived(follows(follower))
  let following = $state(false)
  // Another model clears the effort. Require fresh consent for it.
  $effect(() => { if (!canFollow) following = false })
  let busy = $state(false)
  // The row just saved says so for a moment, beside where its value is from.
  let saved = $state<PresetRole>()
  let error = $state('')
  $effect(() => {
    if (!saved) return
    const timer = setTimeout(() => saved = undefined, 2500)
    return () => clearTimeout(timer)
  })

  // What the project itself has saved, and whose it is.
  function snapshot() {
    return { project: ws.project!.id, user: ws.data!.user, presets: ws.data!.presets.filter(p => p.source !== 'global') }
  }

  function choose(preset: Workload) {
    saved = undefined
    ws.navigate(global ? { preset } : { settings: 'presets', preset })
  }

  /** A preset as the form holds it. Without a saved one it starts from the role's default models. */
  function form(role: PresetRole, workload: Workload) {
    const preset = models.preset(role, workload, presets)
    const fallback = preset?.fallback
    return {
      lead: preset ? chosen(preset) : { provider: 'codex' as Provider, model: '', effort: '' },
      behind: { leads: fallback ? [fallback, ...fallback.more ?? []].map(chosen) : [],
        unknown: fallback ? fallback.standard || fallback.allow_unknown : true },
      following: !!preset?.follow_latest,
    }
  }
  let opened: ReturnType<typeof form>

  function edit(role: PresetRole) {
    const workload = size(role)
    opened = form(role, workload)
    ;({ provider, model, effort } = opened.lead)
    fallbacks = opened.behind.leads.map(lead => ({ ...lead }))
    unknown = opened.behind.unknown
    following = opened.following
    saved = undefined
    error = ''
    result = ''
    editing = { role, workload, preview: global ? undefined : snapshot() }
  }

  async function save(reset: boolean) {
    if (busy || !editing || (!reset && issue)) return
    busy = true
    error = ''
    const { role, workload, preview } = editing
    const project = preview?.project
    // The model and what stands behind it are two choices: one of them leaves the other as it is now.
    const live = form(role, workload)
    const lead = chosenOver(opened.lead, { provider, model, effort }, live.lead)
    const behind = chosenOver(opened.behind, { leads: $state.snapshot(fallbacks), unknown }, live.behind)
    const follow_latest = !reset && chosenOver(opened.following, following, live.following) && follows(followed([lead, ...behind.leads]))
    const choice = { role, workload, ...reset ? { provider: 'codex', model: null, effort: null } : asLead(lead),
      reset, fallback: reset ? null : asFallback(behind.leads, behind.unknown) }
    try {
      if (preview) await api('/projects/' + project + '/presets', { ...choice, preview, follow_latest })
      else await api('/defaults/presets', choice)
      if (project && project !== ws.project?.id) return
      await ws.refresh()
      saved = role
      editing = undefined
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<section aria-label={global ? 'Global model presets' : 'Project model presets'}>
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
      {#if !global && ws.data!.presets.filter(p => p.role !== 'AUD').length < 16}
        <Button onclick={() => { saved = undefined; suggesting = true }}>
          <ListChecks size={15}/> Suggested presets
        </Button>
      {/if}
    </div>
    {#if result}<p class="good small row" role="status"><Check size={15}/>{result}</p>{/if}
    {#if global}
      <p class="page-note">Your leads for every project without its own. Existing chats keep their lead.</p>
    {:else}
      <p class="page-note">Choose your leads for <strong>{ws.project!.name}</strong>. Existing chats keep their lead.</p>
    {/if}
    {#if rows.some(role => models.missing(role, size(role), presets)) && ws.data?.role_defaults?.ready}
      <p class="small warn" role="status">{ws.data.role_defaults.connect}</p>
    {/if}
    <PresetChoices selected={workload} {choose}/>
    <Card class="roles">
      {#each rows as role}
        {const workload = $derived(size(role))}
        {const lead = $derived(models.resolve(role, { workload }, presets))}
        {const preset = $derived(models.preset(role, workload, presets))}
        <div class="role">
          <div class="row">{#if role !== 'AUD'}<b class="mono accent">{role}</b>{/if}<h3>{names[role]}</h3>
          </div>
          <div class="lead">
            {#if models.missing(role, workload, presets)}
              <strong>{lead.label}</strong>
            {:else}
              <strong>{lead.expected.model ?? providers[lead.provider] + ' default'}</strong>
              <small class="dim">{providers[lead.provider]}{lead.provider === 'opencode' && !lead.expected.effort ? '' : ' · ' + lead.effort + ' effort'}
                {#if preset?.follow_latest && lead.provider === 'codex'} · Following latest{/if}
              </small>
            {/if}
            {const broken = $derived(models.missing(role, workload, presets) ? undefined : lead.issue ?? models.issue(lead.provider, lead.model))}
            {#if broken}<small class="warn">{broken}</small>{/if}
            {#if lead.alternate?.standard}
              <small class="accent" title={'At ' + (ws.data?.reserve ?? 90) + '% usage, or when it is not available'}>Then {behind(lead.alternate).join(' → ')}</small>
            {:else if lead.alternate}
              <small class="accent">At {ws.data?.reserve ?? 90}% → {providers[lead.alternate.provider]} · {lead.alternate.model ?? 'default'} · {lead.alternate.effort ?? 'default'} effort
                {#if lead.alternate.more?.length}, then {behind(lead.alternate).slice(1).join(' → ')}{/if}
                {#if preset?.follow_latest && lead.provider !== 'codex' && lead.alternate.provider === 'codex'} · Following latest{/if}
              </small>
            {/if}
          </div>
          <div class="row buttons">
            {#if saved === role}
              <small class="row" role="status"><Status state="done" label="Saved" size="dense" written/></small>
            {/if}
            <SourceLine source={source(role, workload)}/>
            <Button aria-label={'Edit ' + (role === 'AUD' ? names.AUD : role) + ' preset'} onclick={() => edit(role)}><Pencil size={14}/> Edit</Button>
          </div>
        </div>
      {/each}
    </Card>
    <p class="small dim">Set review and Live drive in Delivery defaults. <HelpLink page="delivery" section="delivery-defaults" label="How delivery defaults work"/></p>
  {/if}
</section>
{#if delivery}
  <DeliveryDefaults {global} close={ok => { delivery = false; if (ok) result = 'Delivery defaults saved' }}/>
{/if}
{#snippet follow()}
  <div class="follow">
    <div class="row wrap">
      <Checkbox class="grow" disabled={!canFollow} bind:checked={following}>Follow latest {family || 'release'}</Checkbox>
    </div>
    <p class="small dim">
      {#if canFollow}Refresh in Status updates this preset for new work.
      {:else if family}Choose an explicit effort to follow {family}.
      {:else}Choose a numbered Astra, Sol or Luna model and effort.{/if}
    </p>
  </div>
{/snippet}
{#if editing}
  <Dialog title={editing.role === 'AUD' ? names.AUD : editing.role + ' · ' + workloads[editing.workload]} close={() => { if (!busy) editing = undefined }}>
    <form class="fields" onsubmit={e => { e.preventDefault(); void save(false) }}>
      <LeadFields bind:provider bind:model bind:effort inherited={models.host(provider)} source="the host"/>
      {#if !global && provider === 'codex'}{@render follow()}{/if}
      <Fallbacks bind:leads={fallbacks} bind:unknown first={provider} inherit/>
      {#if !global && provider !== 'codex' && follower}{@render follow()}{/if}
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        {#if own(editing.role, editing.workload)}
          <button type="button" class="link reset" disabled={busy} onclick={() => save(true)}>{global ? 'Use suggested' : 'Use global default'}</button>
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
  .buttons :global(.source) { min-width: 64px; justify-content: flex-end }
  .reset { margin-right: auto }
  .follow p { margin-left: 24px }
  @media (max-width: 720px) {
    .role { grid-template-columns: minmax(0,1fr) auto; gap: 7px }
    .role > .row:first-child { flex-wrap: wrap }
    .heading h2 { flex-basis: 100% }
    .lead { grid-area: 2 / 1 / 3 / 2 }
    .buttons { grid-area: 1 / 2 / 3 / 3; flex-direction: column; gap: 4px }
  }
</style>
