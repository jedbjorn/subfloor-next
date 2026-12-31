<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus'
  import FileText from '@lucide/svelte/icons/file-text'
  import Flag from '@lucide/svelte/icons/flag'
  import Link2 from '@lucide/svelte/icons/link-2'
  import CirclePause from '@lucide/svelte/icons/circle-pause'
  import Columns3 from '@lucide/svelte/icons/columns-3'
  import Archive from '@lucide/svelte/icons/archive'
  import { workspace as ws } from './workspace.svelte'
  import { activeDocument, awaits, inRelease, type Feature, type FeatureStatus } from './planning'
  import { message } from './api'
  import { featureFor, openFeature, statuses, stages } from './planView'
  import { featureLabel, reference } from './references'
  import { groupByStream, groupLabel, labelled } from './streamGroups'
  import FeatureDetail from './FeatureDetail.svelte'
  import TeamWork from './TeamWork.svelte'
  import { teamStages } from './teammates'
  import { GroupLabel, Segmented, Status } from './lib/ui'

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
  // Every column reads the same way: streams by number, and inside a stream by feature number.
  let groups = $derived(groupByStream(
    features.filter(f => retired === (f.status === 'retired')).sort((a, b) => a.number - b.number),
    ws.plan.streams, f => f.stream_id))
  let named = $derived(labelled(groups, ws.route.stream))
  // In a stream only its own features' work, and there none without a feature.
  let team = $derived(ws.route.stream
    ? ws.data!.team_work.filter(w => features.some(f => f.id === w.feature?.id)) : ws.data!.team_work)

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
{#if !retired}<TeamWork items={team}/>{/if}
<div class={['board', { retired }]} aria-busy={busy}>
  {#each columns as status}
    {const inColumn = $derived(groups.map(group => ({ ...group, items: group.items.filter(f => f.status === status) }))
      .filter(group => group.items.length))}
    {const total = $derived(inColumn.reduce((sum, group) => sum + group.items.length, 0))}
    <section class={{ target: target === status && dragging?.status !== status }}
      aria-label={stages[status]} data-status={status}
      ondragover={e => { if (dragging) { e.preventDefault(); target = status } }}
      ondrop={e => drop(e, status)}>
      <div class="column row">
        <i></i>
        <h3>{stages[status]}</h3>
        <span class="grow mono">{total}</span>
        {#if !retired}
          <button class="icon" aria-label={'Add to ' + stages[status]} title={'Add to ' + stages[status]}
            onclick={() => { initial = status; openFeature('new') }}><Plus size={15}/></button>
        {/if}
      </div>
      <div class="cards">
        {#each inColumn as group (group.key)}
          {const label = $derived(named ? 'group-' + status + '-' + group.key : undefined)}
          <div class="group" role={named ? 'group' : undefined} aria-labelledby={label}>
            {#if named}
              <!-- Like the cards under it, the label leaves its kind unwritten: a column is narrow. -->
              <GroupLabel as="h4" id={label} count={group.items.length} title={group.stream?.purpose || undefined}>
                {#if group.stream}<span class="kind">{'Stream '}</span>{reference({ number: group.stream.number, title: group.stream.name })}{:else}{groupLabel(group)}{/if}
              </GroupLabel>
            {/if}
            <div class="stack">
              {#each group.items as feature (feature.id)}
                {const flags = $derived(ws.plan.flags.filter(f => f.feature_id === feature.id && !f.resolved))}
                {const docs = $derived(ws.plan.docs.filter(d => d.feature_id === feature.id && activeDocument(d)))}
                {const working = $derived(ws.data!.team_work.filter(w => w.feature?.id === feature.id))}
                {const blockers = $derived(feature.blockers.filter(id => featureFor(id)?.status !== 'shipped'))}
                <button class={['card surface',{ dragging: dragging?.id === feature.id }]} draggable={!busy}
                  ondragstart={e => {
                    dragging = feature
                    if (e.dataTransfer) {
                      e.dataTransfer.effectAllowed = 'move'
                      e.dataTransfer.setData('text/plain', featureLabel(feature))
                    }
                  }}
                  ondragend={clear} onclick={() => openFeature(feature.id)} aria-label={featureLabel(feature)} aria-describedby={label}>
                  <strong>{reference(feature)}</strong>
                  {#if feature.summary}<p>{feature.summary}</p>{/if}
                  {#if feature.release}<p class="left">{inRelease(feature)}</p>{/if}
                  {#if feature.delivered?.left}<p class="left">Left: {feature.delivered.left}</p>
                  {:else if feature.delivered}<p class="left"><Status state="waiting" label={awaits(feature)} size="dense" live={false} embedded written/></p>{/if}
                  {#each working as work, i (i)}
                    {const at = $derived(teamStages[work.stage])}
                    <span class="row team" title={work.by + ' · ' + at.label}>
                      <Status state={at.state} size="dense" live={false} decorative/><span class="truncate">{work.by}</span>
                    </span>
                  {/each}
                  {#if blockers.length || flags.length || docs.length || feature.decisions.length}
                    <small class="row wrap">
                      {#if blockers.length}<span class="row warn" title="Pending blockers"><CirclePause size={13}/> {blockers.length}</span>{/if}
                      {#if flags.length}<span class="row warn" title="Open flags"><Flag size={13}/> {flags.length}</span>{/if}
                      {#if docs.length}<span class="row" title="Documents"><FileText size={13}/> {docs.length}</span>{/if}
                      {#if feature.decisions.length}<span class="row" title="Decisions"><Link2 size={13}/> {feature.decisions.length}</span>{/if}
                    </small>
                  {/if}
                </button>
              {/each}
            </div>
          </div>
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
  .board { --head: 35px; flex: 1; display: grid; grid-template-columns: repeat(6,minmax(182px,1fr)); gap: 10px; padding: var(--section-gap) var(--gutter); overflow: auto }
  .retired { grid-template-columns: minmax(0,1fr) }
  /* Retired work flows across the page: a short stream takes the room of its cards, a long one wraps. */
  .retired .cards, .retired .stack { display: flex; flex-wrap: wrap }
  .retired .cards { column-gap: 22px; align-items: start }
  .retired .group { max-width: 100% }
  .retired .card { width: 220px }
  .retired .vacant { flex: 1 }
  section { min-width: 0; border-radius: 9px; transition: background .12s }
  section.target { background: var(--selection); outline: 1px solid var(--blue-edge) }
  .column { background: var(--canvas); height: var(--head); border-bottom: 1px solid var(--line); padding: 0 3px 4px; position: sticky; top: calc(-1 * var(--section-gap)); z-index: 1 }
  h3 { font-size: 13px; font-weight: 560 }
  .column .icon { width: 24px; height: 24px }
  i { width: 8px; height: 8px; border-radius: 3px; background: var(--faint) }
  [data-status=long_term] i { background: #ad95e8 }
  [data-status=near_term] i { background: #70bdbb }
  [data-status=next] i { background: var(--accent) }
  [data-status=in_progress] i { background: var(--amber) }
  [data-status=shipped] i { background: var(--green) }
  .mono { font-size: 11px; color: var(--faint) }
  .cards { display: grid; grid-template-columns: minmax(0,1fr); gap: 18px; padding-top: 10px }
  .group, .stack { display: grid; grid-template-columns: minmax(0,1fr); gap: 10px }
  /* In a long column the label of the stream being read stays under the column's heading. */
  .group :global(.group-label) { position: sticky; top: calc(var(--head) - var(--section-gap)); margin-block: -6px; padding: 8px 3px 6px; background: var(--bg) }
  .target :global(.group-label) { background: var(--selection) }
  .kind { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap }
  .card { display: grid; align-content: start; grid-template-columns: minmax(0,1fr); padding: 13px; text-align: left; overflow-wrap: anywhere; border-radius: 9px; gap: 8px }
  .card:hover { border-color: var(--blue-edge); background: var(--raised) }
  .card.dragging { opacity: .5 }
  .card strong { font-weight: 550; font-size: 13.5px }
  .card p { color: var(--dim); font-size: 12px; display: -webkit-box; line-clamp: 3; -webkit-line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden }
  .card .left { color: var(--soft) }
  .card small { gap: 14px; color: var(--dim); border-top: 1px solid var(--line); padding-top: 9px; font-size: 11.5px }
  .card small span { gap: 4px }
  .team { min-width: 0; gap: 6px; color: var(--dim); font-size: 12px }
  .vacant { font-size: 12px; color: var(--faint); border: 1px dashed var(--line); padding: 28px 4px; text-align: center; border-radius: 9px }
  @media (max-width: 680px) {
    .board { grid-template-columns: minmax(0,1fr) }
    .retired .group, .retired .card { width: 100% }
    .vacant { padding: 10px }
    .sub span { display: none }
  }
</style>
