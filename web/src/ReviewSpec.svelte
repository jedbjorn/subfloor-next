<script lang="ts">
  import { untrack } from 'svelte'
  import Send from '@lucide/svelte/icons/arrow-up'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import ModelPicker from './ModelPicker.svelte'
  import RetrySubmission from './RetrySubmission.svelte'
  import { initialSelection, models } from './models.svelte'
  import { message } from './api'
  import { featureLabel, reference } from './references'
  import { featureFor } from './planView'
  import type { SavedDoc } from './planning'
  import { workspace as ws } from './workspace.svelte'

  let { doc, reviews, close }: { doc: SavedDoc; reviews: () => void; close: () => void } = $props()
  const key = untrack(() => [ws.data!.user, ws.project!.id, 'spec-review', doc.id].join('/'))
  const oversized = untrack(() => new TextEncoder().encode(doc.body).length > 32768)
  let selection = $state(initialSelection('REV'))
  let editing = $state(false)
  let busy = $state(false)
  let error = $state('')
  let pending = $derived(ws.pending[key])
  let current = $derived(ws.plan.docs.find(d => d.id === doc.id))
  let issue = $derived.by(() => {
    if (ws.stale) return ws.syncMessage
    if (pending) return
    if (ws.project!.mode !== 'team') return 'Spec review requires a Team project.'
    if (current?.revision !== doc.revision || current.retired || current.frozen || current.kind !== 'spec')
      return 'This spec changed or is unavailable. Reopen it.'
    if (oversized) return 'This spec exceeds 32 KiB. Shorten or split it before review.'
    if (editing) return 'Apply or cancel the model edit before sending.'
    return models.resolve('REV', selection).issue
  })

  async function send() {
    if (busy || issue) return
    busy = true
    error = ''
    try {
      await ws.send(key, pending ?? {
        kind: 'ask', role: 'REV', conversation_id: null, prompt: '', wake_on_jobs: false,
        selection: models.request('REV', selection), spec_review: { document_id: doc.id, revision: doc.revision },
      })
      close()
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
</script>

<Dialog title="Review spec" close={() => { if (!busy) close() }}>
  {#snippet actions()}
    <HelpLink page="delivery" section="review-a-spec-or-recover-an-edit"/>
  {/snippet}
  <div class="fields" inert={busy}>
    {#if pending}
      <RetrySubmission request={pending} disabled={busy || !!issue} changed={false} retry={send}
        discard={() => { delete ws.pending[key]; error = '' }}/>
    {:else}
      <div>
        <p class="eyebrow">Saved spec · v{doc.revision}</p>
        <h2>{reference(doc, 'Spec')}</h2>
        {#if doc.feature_id}<p class="dim small">{featureLabel(featureFor(doc.feature_id))}</p>{/if}
      </div>
      <div>
        <h3>REV · Read-only Ask</h3>
        <p class="dim small">Ask REV privately about gaps in this revision and how to test it.</p>
      </div>
      <ModelPicker role="REV" inlineChat bind:selection bind:editing/>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
    {/if}
    {#if issue}<p class="warn small" role="status">{issue}</p>{/if}
    <div class="actions">
      <button class="link" onclick={reviews}>My reviews</button>
      <button class="btn" onclick={close}>Cancel</button>
      <button class="btn primary" disabled={busy || !!issue || !!pending} onclick={send}>
        <Send size={14}/>{busy ? 'Sending…' : 'Send'}
      </button>
    </div>
  </div>
</Dialog>

<style>
  .fields { overflow-wrap: anywhere }
  h2 { margin-top: 5px }
  h3 { margin-bottom: 4px }
  .link { margin-right: auto }
</style>
