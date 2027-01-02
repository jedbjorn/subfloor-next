<script lang="ts">
  import { workspace as ws } from './workspace.svelte'
  import type { sprintPreview } from './sprintPreview'
  import { workloads, type LeadRequest } from './models.svelte'
  import { repairText, turnText, workLabel } from './delivery'
  import { featureLabel, specLabel } from './references'
  import DevSetup from './DevSetup.svelte'
  import NextLead from './NextLead.svelte'
  import { openFeature } from './planView'
  import { openBlockers } from './sprintGo'
  import { mergeSettings } from './mergeSettings.svelte'
  import MergeQuestion from './MergeQuestion.svelte'

  let { preview, changed, refresh, busy }: {
    preview: ReturnType<typeof sprintPreview>; changed: boolean; refresh: () => void; busy: boolean
  } = $props()
  let { feature, issue, request, matches, occupied, specs } = $derived(preview)
  let project = $derived(ws.project!)
  $effect(() => { mergeSettings.load(project.id, true) })
</script>

{#snippet lead(role: string, route: LeadRequest)}
  <span><b>{role}</b> · <NextLead request={route}/></span>
{/snippet}

<div id="sprint-preview" class="preview small" role="status" aria-label="Sprint preview" aria-busy={preview.loading}>
  {#if feature}
    <button class="link title" disabled={busy} onclick={() => openFeature(feature!.id)}>
      {featureLabel(feature)}
    </button>
  {/if}
  {#if issue}
    <p class="warn">{issue}</p>
    <div class="row wrap">
      {#if occupied}
        <span>{workLabel(occupied)}</span>
        <button class="link" onclick={() => ws.openThread(occupied!.conversation_id, occupied!.id)}>Review run</button>
      {:else if project.mode === 'solo'}
        <button class="link" onclick={() => ws.navigate({ tab: 'Settings' })}>Project settings</button>
      {:else if !feature}
        {#each matches.slice(0, 5) as match}
          <button class="link" onclick={() => openFeature(match.id)}>
            {featureLabel(match)}{match.summary ? ' · ' + match.summary : ''}
          </button>
        {/each}
        <button class="link" onclick={() => ws.navigate({ tab: 'Roadmap', stream: undefined })}>Open Roadmap</button>
      {:else if preview.presetIssue === issue}
        <button class="link" onclick={() => ws.navigate({ tab: 'Settings', settings: 'presets', preset: 'big' })}>Edit presets</button>
      {:else if !project.verify.trim() || (preview.drive && !project.live_drive?.trim())}
        <DevSetup drive={preview.drive}/>
      {:else if project.dev_paused}
        {#if project.role === 'admin'}
          <button class="link" onclick={() => ws.navigate({ tab: 'Admin', admin: 'Environments' })}>Environments</button>
        {:else}
          <span>Ask a project admin about this dev target.</span>
        {/if}
      {:else}
        <button class="link" onclick={() => openFeature(feature!.id)}>Check feature</button>
      {/if}
    </div>
  {:else if request && feature}
    {#if changed}
      <p class="warn">The scope or settings changed. Check the latest preview.
        <button class="link" disabled={ws.stale || busy} onclick={refresh}>Use current settings</button>
      </p>
    {/if}
    <p>
      {project.dev} · {request.live_drive ? 'Checks + Live drive' : 'Checks'} · {request.max_units === 1 ? '1 DEV unit' : 'Up to ' + request.max_units + ' DEV units'} · {repairText(request.repairs, ws.data!.delivery_defaults?.review_rounds)} ·
      <strong>{turnText(request.repairs!, true, request.max_units)}</strong>
    </p>
    <div class="row wrap routes">
      <span>{workloads[request.selection.workload]}</span>
      {@render lead('PLN', request.planner!)}
      {@render lead('DEV', request.selection)}
      {@render lead('REV', request.reviewer!)}
    </div>
    {#each openBlockers(feature, ws.plan) as note}<p class="warn">{note}</p>{/each}
    {#if !(feature.has_criteria ?? feature.criteria?.trim())}<p>No acceptance criteria yet. PLN writes them first.</p>{/if}
    <MergeQuestion/>
    <details>
      <summary>Scope and checks · {specs.length} {specs.length === 1 ? 'spec' : 'specs'}</summary>
      {#if feature.summary}<p>{feature.summary}</p>{/if}
      {#if feature.criteria?.trim()}<p><b>Acceptance criteria</b> · {feature.criteria}</p>{/if}
      {#each specs as spec}<p>{specLabel(spec)}</p>{/each}
      <code>{project.verify}</code>
      {#if project.check_labels?.length}<p>{project.check_labels.join(' · ')}</p>{/if}
      {#if request.live_drive}<code>{project.live_drive}</code>{/if}
      <p>{!mergeSettings.github ? 'No merge or deployment.' : mergeSettings.merge_waits ? 'Leaves the finished PR for you to merge.' : 'Merges one PR, verified, when its checks pass · Pause merges on the sprint card.'}</p>
    </details>
  {/if}
</div>

<style>
  .preview { margin: 0 2px 8px; padding: 2px 2px 9px; border-bottom: 1px solid var(--line); display: grid; grid-template-columns: minmax(0,1fr); gap: 5px; max-height: min(32dvh, calc(var(--chat-height, 100dvh) * .32)); overflow: auto; overflow-wrap: anywhere; color: var(--soft) }
  .link { max-width: 100%; white-space: normal; text-align: left; justify-self: start }
  .title { font-size: 13px; font-weight: 580 }
  .routes { color: var(--dim); gap: 2px 14px }
  .routes b, strong { color: var(--ink); font-weight: 550 }
  summary { cursor: pointer; color: var(--accent) }
  details p, code { white-space: pre-wrap; display: block; margin-top: 5px }
</style>
