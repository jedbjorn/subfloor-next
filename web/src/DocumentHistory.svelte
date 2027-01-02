<script lang="ts">
  import { Button, Dialog, Empty, SectionLabel, Segmented, Status } from './lib/ui'
  import { untrack } from 'svelte'
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw'
  import { api, message, timestamp } from './api'
  import { featureFor } from './planView'
  import { documentLabel, featureLabel, reference } from './references'
  import { reviewStatus, type PlanDoc, type SavedDoc, type SpecReview } from './planning'
  import { workspace as ws } from './workspace.svelte'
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
  let revisions = $derived.by(() => {
    current?.revision
    return api<{ number: number; revision: number; history: PlanDoc[] }>(path + '/history')
  })
  let reading = $derived(selected && api<SavedDoc>(path + '/history/' + selected.revision))
  let reviews = $state.raw<{ revision: number; reviews: SpecReview[] }>()
  let reviewsError = $state('')
  $effect(() => {
    if (tab !== 'reviews') return
    ws.here('work')
    const request = new AbortController()
    api<NonNullable<typeof reviews>>(path + '/reviews', undefined, request.signal)
      .then(result => { if (!request.signal.aborted) { reviews = result; reviewsError = '' } })
      .catch(e => { if (!request.signal.aborted) reviewsError = message(e) })
    return () => request.abort()
  })
</script>

{#snippet entry(item: PlanDoc, live = false)}
  <span class="row wrap small">
    <strong class="accent">v{item.revision}</strong>
    <time class="dim" datetime={item.updated_at}>{timestamp(item.updated_at, true)}</time>
    {#if item.changed_by}<span class="dim">{item.changed_by}</span>{/if}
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
    <div class="fields">
      <Segmented label="Document history" fill bind:value={tab}
        options={[{ value: 'revisions', label: 'Saved revisions' }, { value: 'reviews', label: 'My reviews' }]}/>
      {#if tab === 'reviews'}
        <div>
          <h3>{documentLabel(doc)}</h3>
          {#if doc.feature_id}<span class="dim small">{featureLabel(stale ? doc.feature_ref : featureFor(doc.feature_id))}</span>{/if}
          <p class="small dim">Your last 50 REV requests and replies · Private</p>
        </div>
        {#if reviewsError}<p role="alert" class="alert">{reviewsError}</p>{/if}
        {#if reviews}
          <div>
            {#each reviews.reviews as item (item.id)}
              <button class="entry row" onclick={() => report = item}>
                <span class="grow">
                  <span class="row wrap small">
                    <strong class="accent">v{item.revision}</strong>
                    {#if item.revision !== Math.max(current?.revision ?? 0, reviews.revision)}
                      <Status state="warning" label="Historical" size="dense" written/>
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
        {:else if !reviewsError}
          <p role="status">Loading reviews…</p>
        {/if}
      {:else}
        <div>
          <SectionLabel as="p">{stale ? 'Previously opened' : 'Current revision'}</SectionLabel>
          <div class="current">{@render entry(doc, true)}</div>
        </div>
        {#await revisions}
          <p role="status">Loading revisions…</p>
        {:then result}
          <div>
            <SectionLabel as="p">Previous revisions</SectionLabel>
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
        {:catch e}<p role="alert" class="alert">{message(e)}</p>{/await}
      {/if}
    </div>
  </Dialog>
{/if}

{#if selected && reading}
  <Dialog title="Saved revision" large close={() => selected = undefined}>
    {#await reading}
      <Empty role="status">Loading revision…</Empty>
    {:then old}
      <div class="revision">
        <div class="pane-bar wrap">
          <Segmented label="Compare revisions">
            <button aria-pressed={!compare} onclick={() => compare = false}>v{old.revision}</button>
            <button aria-pressed={compare} onclick={() => compare = true}>{stale ? 'Opened' : 'Current'} v{doc.revision}</button>
          </Segmented>
          {#if !current || current.frozen}
            <p class="warn small" role="status">This document is frozen or unavailable.</p>
          {:else}
            <Button disabled={compare} onclick={() => restore(old)}><RotateCcw size={14}/> Restore v{old.revision}…</Button>
          {/if}
        </div>
        {#key compare}
          <div class="preview">
            <div class="metadata">{@render entry(compare ? doc : old, compare)}</div>
            <MarkdownReader text={compare ? doc.body : old.body}/>
          </div>
        {/key}
      </div>
    {:catch e}<Empty class="bad" role="alert">{message(e)}</Empty>{/await}
  </Dialog>
{/if}
{#if report}
  <SpecReport review={report} close={() => report = undefined}/>
{/if}

<style>
  .fields, .metadata { overflow-wrap: anywhere }
  .current, .metadata, .grow { display: grid; gap: 3px }
  .current { margin-top: 8px }
  .entry { width: 100%; padding: 14px 8px; border-top: 1px solid var(--line); text-align: left; font-size: 13px }
  .entry:hover { background: var(--selection) }
  .revision { display: flex; flex-direction: column; height: 100% }
  .pane-bar { justify-content: space-between }
  .preview { overflow: auto; flex: 1 }
  .metadata { padding: 14px var(--gutter); border-bottom: 1px solid var(--line) }
  @media (max-width: 380px) {
    .fields > :global(.segments button), .pane-bar :global(.segments button), .pane-bar :global(.btn) { padding-inline: 8px }
  }
</style>
