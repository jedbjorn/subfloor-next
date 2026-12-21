<script lang="ts">
  import { untrack } from 'svelte'
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw'
  import { active, api, message, timestamp } from './api'
  import { featureFor } from './planView'
  import { documentLabel, featureLabel, reference } from './references'
  import { reviewStatus, type PlanDoc, type SavedDoc, type SpecReview } from './planning'
  import { workspace as ws } from './workspace.svelte'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import MarkdownReader from './MarkdownReader.svelte'
  import ReviewSpec from './ReviewSpec.svelte'
  import SpecReport from './SpecReport.svelte'

  let { doc, launch, close, restore }: {
    doc: SavedDoc; launch: boolean; close: () => void; restore: (doc: SavedDoc) => void
  } = $props()
  const path = untrack(() => '/projects/' + ws.project!.id + '/docs/' + doc.id)
  let tab = $state(untrack(() => launch ? 'launch' : 'revisions'))
  let selected = $state<PlanDoc>()
  let report = $state<SpecReview>()
  let compare = $state(false)
  let current = $derived(ws.plan.docs.find(d => d.id === doc.id))
  let stale = $derived(current?.revision !== doc.revision || current.frozen)
  let revisions = $derived(api<{ number: number; revision: number; history: PlanDoc[] }>(path + '/history'))
  let reading = $derived(selected && api<SavedDoc>(path + '/history/' + selected.revision))
  // Only watch for turn transitions while this private list is open.
  let activity = $derived(ws.data!.conversations.filter(t => t.role === 'REV' && active(t.status)).map(t => t.id + t.status).join())
  let reviews = $derived.by(() => {
    activity
    return api<{ revision: number; reviews: SpecReview[] }>(path + '/reviews')
  })
</script>

{#snippet entry(item: PlanDoc, live = false)}
  <span class="row wrap small">
    <strong class="accent">v{item.revision}</strong>
    <time class="dim" datetime={item.updated_at}>{timestamp(item.updated_at, true)}</time>
  </span>
  <strong>{reference(item, item.kind === 'spec' ? 'Spec' : 'Doc')}{item.retired ? ' · Retired' : ''}</strong>
  {#if item.feature_id || item.feature_ref}
    <span class="dim small">{featureLabel(live && !stale ? featureFor(item.feature_id) : item.feature_ref)}</span>
  {/if}
{/snippet}

{#if tab === 'launch'}
  <ReviewSpec {doc} {close} reviews={() => tab = 'reviews'}/>
{:else}
  <Dialog title="History" {close} drawer>
    {#snippet actions()}
      <HelpLink page="delivery" section="review-a-spec-or-recover-an-edit"/>
    {/snippet}
    <div class="fields">
      {#if ws.project!.mode === 'team'}
        <div class="segments" role="group" aria-label="Document history">
          <button aria-pressed={tab === 'revisions'} onclick={() => tab = 'revisions'}>Saved revisions</button>
          <button aria-pressed={tab === 'reviews'} onclick={() => tab = 'reviews'}>My reviews</button>
        </div>
      {/if}
      {#if tab === 'reviews'}
        <div>
          <h3>{documentLabel(doc)}</h3>
          {#if doc.feature_id}<span class="dim small">{featureLabel(stale ? doc.feature_ref : featureFor(doc.feature_id))}</span>{/if}
          <p class="small dim">Your last 50 REV requests and replies · Private</p>
        </div>
        {#await reviews}
          <p role="status">Loading reviews…</p>
        {:then result}
          <div>
            {#each result.reviews as item (item.id)}
              <button class="entry row" onclick={() => report = item}>
                <span class="grow">
                  <span class="row wrap small">
                    <strong class="accent">v{item.revision}</strong>
                    {#if item.revision !== Math.max(current?.revision ?? 0, result.revision)}
                      <span class="warn">Historical</span>
                    {:else}<span class="dim">Current</span>{/if}
                    <span>{reviewStatus(item)}</span>
                  </span>
                  <strong>{reference(item, 'Spec')}</strong>
                  {#if item.feature_id || item.feature_ref}<span class="dim small">{featureLabel(item.feature_ref)}</span>{/if}
                  <time class="dim small" datetime={item.created_at}>{timestamp(item.created_at, true)}</time>
                </span>
                <ChevronRight size={16}/>
              </button>
            {:else}
              <p class="small dim">You haven’t requested a review yet.</p>
            {/each}
          </div>
        {:catch e}<p role="alert" class="alert">{message(e)}</p>{/await}
      {:else}
        <div>
          <p class="eyebrow">{stale ? 'Previously opened' : 'Current revision'}</p>
          <div class="current">{@render entry(doc, true)}</div>
        </div>
        {#await revisions}
          <p role="status">Loading revisions…</p>
        {:then result}
          {#if stale || result.revision !== doc.revision}
            <p class="warn small" role="status">This document changed. Reopen History.</p>
          {:else}
            <div>
              <p class="eyebrow">Previous revisions</p>
              <p class="dim small">Up to 20 revisions or 4 MiB of text.</p>
            </div>
            <div>
              {#each result.history as item (item.revision)}
                <button class="entry row" onclick={() => { selected = item; compare = false }}>
                  <span class="grow">{@render entry(item)}</span>
                  <ChevronRight size={16}/>
                </button>
              {:else}<p class="small dim">No earlier revisions available.</p>{/each}
            </div>
          {/if}
        {:catch e}<p role="alert" class="alert">{message(e)}</p>{/await}
      {/if}
    </div>
  </Dialog>
{/if}

{#if selected && reading}
  <Dialog title="Saved revision" large close={() => selected = undefined}>
    {#await reading}
      <p class="empty" role="status">Loading revision…</p>
    {:then old}
      <div class="revision">
        <div class="pane-bar wrap">
          <div class="segments" role="group" aria-label="Compare revisions">
            <button aria-pressed={!compare} onclick={() => compare = false}>v{old.revision}</button>
            <button aria-pressed={compare} onclick={() => compare = true}>{stale ? 'Opened' : 'Current'} v{doc.revision}</button>
          </div>
          {#if stale}
            <p class="warn small" role="status">This document changed. Reopen History before restoring.</p>
          {:else}
            <button class="btn" disabled={compare} onclick={() => restore(old)}><RotateCcw size={14}/> Restore v{old.revision}…</button>
          {/if}
        </div>
        {#key compare}
          <div class="preview">
            <div class="metadata">{@render entry(compare ? doc : old, compare)}</div>
            <MarkdownReader text={compare ? doc.body : old.body}/>
          </div>
        {/key}
      </div>
    {:catch e}<p class="empty bad" role="alert">{message(e)}</p>{/await}
  </Dialog>
{/if}
{#if report}
  <SpecReport review={report} close={() => report = undefined}/>
{/if}

<style>
  .fields, .metadata { overflow-wrap: anywhere }
  .fields .segments button { flex: 1 }
  .current, .metadata, .grow { display: grid; gap: 3px }
  .current { margin-top: 8px }
  .entry { width: 100%; padding: 14px 8px; border-top: 1px solid var(--line); text-align: left; font-size: 13px }
  .entry:hover { background: var(--selection) }
  .revision { display: flex; flex-direction: column; height: 100% }
  .pane-bar { justify-content: space-between }
  .preview { overflow: auto; flex: 1 }
  .metadata { padding: 14px var(--gutter); border-bottom: 1px solid var(--line) }
  @media (max-width: 380px) {
    .segments button { padding-inline: 8px }
    .btn { padding-inline: 8px }
  }
</style>
