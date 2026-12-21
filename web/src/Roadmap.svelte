<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus'
  import FileText from '@lucide/svelte/icons/file-text'
  import Flag from '@lucide/svelte/icons/flag'
  import GitBranch from '@lucide/svelte/icons/git-branch'
  import Link2 from '@lucide/svelte/icons/link-2'
  import CirclePause from '@lucide/svelte/icons/circle-pause'
  import Columns3 from '@lucide/svelte/icons/columns-3'
  import Archive from '@lucide/svelte/icons/archive'
  import { workspace as ws } from './workspace.svelte'
  import { activeDocument, type Feature, type FeatureStatus } from './planning'
  import { message } from './api'
  import { featureFor, openFeature, statuses, stages } from './planView'
  import { featureLabel, reference, streamLabel } from './references'
  import FeatureDetail from './FeatureDetail.svelte'
  import { Segmented } from './lib/ui'

  let { features }: { features: Feature[] } = $props()
  let retired = $state(false)
  let dragging = $state.raw<Feature>()
  let target = $state<FeatureStatus>()
  let busy = $state(false)
  let error = $state('')
  let selected = $derived(ws.plan.features.find(f => f.id === ws.route.feature))
  let initial = $state<FeatureStatus>('brainstorm')
  let archived = $derived(features.filter(f => f.status === 'retired'))
  let active = $derived(features.length - archived.length)
  let columns = $derived(statuses.filter(s => retired === (s === 'retired')))

  function clear() { dragging = undefined; target = undefined }

  async function drop(e: DragEvent, status: FeatureStatus) {
    e.preventDefault()
    const card = dragging
    clear()
    if (!card || card.status === status || busy) return
    busy = true
    error = ''
    try {
      const { id, revision, title, summary, criteria, blockers, decisions, stream_id } = card
      await ws.savePlan('features', { id, revision, title, summary, criteria, blockers, decisions, stream_id, status })
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
  function close() {
    initial = 'brainstorm'
    ws.navigate({ feature: undefined })
  }
</script>

<div class="sub page-tools">
  <Segmented label="Roadmap view">
    <button aria-pressed={!retired} onclick={() => retired = false}><Columns3 size={14}/> Kanban · {active}</button>
    <button aria-pressed={retired} onclick={() => retired = true}><Archive size={14}/> Retired · {archived.length}</button>
  </Segmented>
  <span class="dim small">{#if retired}Open a feature to restore it.{:else}Drag or open a card to change its status.{/if}</span>
</div>
{#if error}<p class="alert" role="alert">{error}</p>{/if}
<div class={['board', { retired }]} aria-busy={busy}>
  {#each columns as status}
    {const cards = $derived(features.filter(f => f.status === status))}
    <section class={{ target: target === status && dragging?.status !== status }}
      aria-label={stages[status]} data-status={status}
      ondragover={e => { if (dragging) { e.preventDefault(); target = status } }}
      ondrop={e => drop(e, status)}>
      <div class="column row">
        <i></i>
        <h3>{stages[status]}</h3>
        <span class="grow mono">{cards.length}</span>
        {#if !retired}
          <button class="icon" aria-label={'Add to ' + stages[status]} title={'Add to ' + stages[status]}
            onclick={() => { initial = status; openFeature('new') }}><Plus size={15}/></button>
        {/if}
      </div>
      <div class="cards">
        {#each cards as feature (feature.id)}
          {const stream = $derived(ws.plan.streams.find(s => s.id === feature.stream_id))}
          {const flags = $derived(ws.plan.flags.filter(f => f.feature_id === feature.id && !f.resolved))}
          {const docs = $derived(ws.plan.docs.filter(d => d.feature_id === feature.id && activeDocument(d)))}
          {const blockers = $derived(feature.blockers.filter(id => featureFor(id)?.status !== 'shipped'))}
          <button class={['card surface',{ dragging: dragging?.id === feature.id }]} draggable={!busy}
            ondragstart={e => {
              dragging = feature
              if (e.dataTransfer) {
                e.dataTransfer.effectAllowed = 'move'
                e.dataTransfer.setData('text/plain', featureLabel(feature))
              }
            }}
            ondragend={clear} onclick={() => openFeature(feature.id)} aria-label={featureLabel(feature)} aria-describedby={'stream-' + feature.id}>
            <span class="row stream" title={stream?.purpose}>
              <GitBranch size={13}/><span id={'stream-' + feature.id}>{stream ? streamLabel(stream) : 'Unassigned'}</span>
            </span>
            <strong>{reference(feature)}</strong>
            {#if feature.summary}<p>{feature.summary}</p>{/if}
            {#if blockers.length || flags.length || docs.length || feature.decisions.length}
              <small class="row wrap">
                {#if blockers.length}<span class="row warn" title="Pending blockers"><CirclePause size={13}/> {blockers.length}</span>{/if}
                {#if flags.length}<span class="row warn" title="Open flags"><Flag size={13}/> {flags.length}</span>{/if}
                {#if docs.length}<span class="row" title="Documents"><FileText size={13}/> {docs.length}</span>{/if}
                {#if feature.decisions.length}<span class="row" title="Decisions"><Link2 size={13}/> {feature.decisions.length}</span>{/if}
              </small>
            {/if}
          </button>
        {:else}
          <div class="vacant">{retired ? 'No retired features' : dragging ? 'Drop here' : 'No features'}</div>
        {/each}
      </div>
    </section>
  {/each}
</div>

{#if ws.route.feature}
  {#key ws.route.feature}
    <FeatureDetail feature={selected} {initial} {close}/>
  {/key}
{/if}

<style>
  .sub { margin: var(--section-gap) var(--gutter) 0 }
  .board { flex: 1; display: grid; grid-template-columns: repeat(6,minmax(182px,1fr)); gap: 10px; padding: var(--section-gap) var(--gutter); overflow: auto }
  .retired { grid-template-columns: minmax(0,1fr) }
  .retired .cards { grid-template-columns: repeat(auto-fill,minmax(220px,1fr)) }
  section { min-width: 0; border-radius: 9px; transition: background .12s }
  section.target { background: var(--selection); outline: 1px solid var(--blue-edge) }
  .column { background: var(--canvas); height: 35px; border-bottom: 1px solid var(--line); padding: 0 3px 4px; position: sticky; top: calc(-1 * var(--section-gap)); z-index: 1 }
  h3 { font-size: 13px; font-weight: 560 }
  .column .icon { width: 24px; height: 24px }
  i { width: 8px; height: 8px; border-radius: 3px; background: var(--faint) }
  [data-status=long_term] i { background: #ad95e8 }
  [data-status=near_term] i { background: #70bdbb }
  [data-status=next] i { background: var(--accent) }
  [data-status=in_progress] i { background: var(--amber) }
  [data-status=shipped] i { background: var(--green) }
  .mono { font-size: 11px; color: var(--faint) }
  .cards { display: grid; grid-template-columns: minmax(0,1fr); gap: 10px; padding-top: 10px }
  .card { display: grid; align-content: start; grid-template-columns: minmax(0,1fr); padding: 13px; text-align: left; overflow-wrap: anywhere; border-radius: 9px; gap: 8px }
  .card:hover { border-color: var(--blue-edge); background: var(--raised) }
  .card.dragging { opacity: .5 }
  .stream { font-size: 11px; color: var(--accent); gap: 5px }
  .card strong { font-weight: 550; font-size: 13.5px }
  .card p { color: var(--dim); font-size: 12px; display: -webkit-box; line-clamp: 3; -webkit-line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden }
  .card small { gap: 14px; color: var(--dim); border-top: 1px solid var(--line); padding-top: 9px; font-size: 11.5px }
  .card small span { gap: 4px }
  .vacant { font-size: 12px; color: var(--faint); border: 1px dashed var(--line); padding: 28px 4px; text-align: center; border-radius: 9px }
  @media (max-width: 680px) {
    .board, .retired .cards { grid-template-columns: minmax(0,1fr) }
    .vacant { padding: 10px }
    .sub span { display: none }
  }
</style>
