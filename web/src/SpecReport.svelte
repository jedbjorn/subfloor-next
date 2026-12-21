<script lang="ts">
  import { Status } from './lib/ui'
  import { untrack } from 'svelte'
  import { active, api, message, timestamp } from './api'
  import { reviewStatus, type SpecReview } from './planning'
  import { workspace as ws } from './workspace.svelte'
  import { documentLabel, featureLabel, reference } from './references'
  import { featureFor, openDoc } from './planView'
  import Dialog from './Dialog.svelte'
  import MarkdownReader from './MarkdownReader.svelte'

  type Report = SpecReview & { body: string; current_revision: number | null; answer: string }
  let { review, fromChat = false, close }: {
    review: Pick<SpecReview, 'id' | 'conversation_id' | 'status'>; fromChat?: boolean; close: () => void
  } = $props()
  let snapshot = $state(untrack(() => fromChat))
  const path = untrack(() => '/projects/' + ws.project!.id + '/spec-reviews/' + review.id)
  let status = $derived(active(review.status) && ws.data!.conversations.find(t => t.id === review.conversation_id)?.status)
  let reading = $derived.by(() => {
    status
    return api<Report>(path)
  })
</script>

<Dialog title="Private spec review" {close} large>
  {#await reading}
    <p class="empty" role="status">Opening review…</p>
  {:then report}
    {const doc = $derived(ws.plan.docs.find(d => d.id === report.document_id))}
    {const current = $derived(doc && report.current_revision && Math.max(doc.revision, report.current_revision))}
    <div class="report">
      <div class="pane-bar wrap">
        <div class="segments" role="group" aria-label="Review contents">
          <button aria-pressed={!snapshot} onclick={() => snapshot = false}>REV reply</button>
          <button aria-pressed={snapshot} onclick={() => snapshot = true}>Spec v{report.revision}</button>
        </div>
        {#if !fromChat}
          <button class="btn" onclick={() => ws.openThread(report.conversation_id)}>Open chat</button>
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
            <p class="empty" role="status">{active(report.status) ? 'Waiting for REV…' : 'No completed reply. Check the original chat for details.'}</p>
          {/if}
        </div>
      {/key}
    </div>
  {:catch e}<p class="empty bad" role="alert">{message(e)}</p>{/await}
</Dialog>

<style>
  .report { display: flex; flex-direction: column; height: 100% }
  .content { overflow: auto; flex: 1 }
  .metadata { padding: 14px var(--gutter); overflow-wrap: anywhere; border-bottom: 1px solid var(--line) }
  .link { max-width: 100%; text-align: left; white-space: normal; margin-top: 6px }
  h2 { margin-top: 5px }
  .pane-bar { justify-content: space-between }
  @media (max-width: 380px) {
    .segments button { padding-inline: 8px }
    .btn { padding-inline: 8px }
  }
</style>
