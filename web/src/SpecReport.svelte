<script lang="ts">
  import { Button, Dialog, Empty, Segmented, Status } from './lib/ui'
  import { untrack } from 'svelte'
  import { active, api, message, timestamp } from './api'
  import { reviewStatus, type SpecReview } from './planning'
  import { workspace as ws } from './workspace.svelte'
  import { documentLabel, featureLabel, reference } from './references'
  import { featureFor, openDoc } from './planView'
  import MarkdownReader from './MarkdownReader.svelte'

  type Report = SpecReview & { body: string; current_revision: number | null; answer: string }
  let { review, fromChat = false, close }: {
    review: Pick<SpecReview, 'id' | 'conversation_id' | 'status'>; fromChat?: boolean; close: () => void
  } = $props()
  let snapshot = $state(untrack(() => fromChat))
  const path = untrack(() => '/projects/' + ws.project!.id + '/spec-reviews/' + review.id)
  let loaded = $state.raw<Report>()
  let error = $state('')
  let finished = $derived(loaded !== undefined && !active(loaded.status))
  $effect(() => {
    if (finished) return
    ws.here('work')
    const request = new AbortController()
    api<Report>(path, undefined, request.signal)
      .then(result => { if (!request.signal.aborted) { loaded = result; error = '' } })
      .catch(e => { if (!request.signal.aborted) error = message(e) })
    return () => request.abort()
  })
</script>

<Dialog title="Private spec review" {close} large>
  {#if error}<Empty class="bad" role="alert">{error}</Empty>{/if}
  {#if loaded}
    {const report = $derived(loaded)}
    {const doc = $derived(ws.plan.docs.find(d => d.id === report.document_id))}
    {const current = $derived(doc && report.current_revision && Math.max(doc.revision, report.current_revision))}
    <div class="report">
      <div class="pane-bar wrap">
        <Segmented label="Review contents">
          <button aria-pressed={!snapshot} onclick={() => snapshot = false}>REV reply</button>
          <button aria-pressed={snapshot} onclick={() => snapshot = true}>Spec v{report.revision}</button>
        </Segmented>
        {#if !fromChat}
          <Button onclick={() => ws.openThread(report.conversation_id)}>Open chat</Button>
        {/if}
      </div>
      {#key snapshot}
        <div class="content">
          <div class="metadata">
            <div class="row wrap small dim">
              <strong>v{report.revision}</strong>
              {#if !current}
                <Status state="warning" label="Historical · Document unavailable" size="dense" written/>
              {:else if report.revision !== current}
                <Status state="warning" label={'Historical · v' + current + ' is current'} size="dense" written/>
              {:else}<span>Current</span>{/if}
              <span>{reviewStatus(report)}</span>
              <time datetime={report.created_at}>{timestamp(report.created_at, true)}</time>
            </div>
            <h2>{reference(report, 'Spec')}</h2>
            {#if report.feature_id || report.feature_ref}<p class="dim small">{featureLabel(report.feature_ref)}</p>{/if}
            {#if fromChat && doc && doc.revision === current}
              <button class="link" onclick={() => openDoc(report.document_id)}>
                Open {documentLabel(doc)}{doc.feature_id ? ' · ' + featureLabel(featureFor(doc.feature_id)) : ''}
              </button>
            {/if}
          </div>
          {#if snapshot}
            <MarkdownReader text={report.body}/>
          {:else if report.status === 'complete' && report.answered}
            <MarkdownReader text={report.answer}/>
          {:else}
            <Empty role="status">{active(report.status) ? 'Waiting for REV…' : 'No completed reply. Check the original chat for details.'}</Empty>
          {/if}
        </div>
      {/key}
    </div>
  {:else if !error}
    <Empty role="status">Opening review…</Empty>
  {/if}
</Dialog>

<style>
  .report { display: flex; flex-direction: column; height: 100% }
  .content { overflow: auto; flex: 1 }
  .metadata { padding: 14px var(--gutter); overflow-wrap: anywhere; border-bottom: 1px solid var(--line) }
  .link { max-width: 100%; text-align: left; white-space: normal; margin-top: 6px }
  h2 { margin-top: 5px }
  .pane-bar { justify-content: space-between }
  @media (max-width: 380px) {
    .pane-bar :global(.segments button), .pane-bar :global(.btn) { padding-inline: 8px }
  }
</style>
